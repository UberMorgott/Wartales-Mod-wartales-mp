//! bench-desktop GAME_DIR TIMEOUT_SECONDS [--opengl]. Redirect stdout/stderr to capture pid and exit.
//! Create LOCALAPPDATA\bench-close to request early shutdown. The caller owns this marker.
#![windows_subsystem = "windows"]

use anyhow::{Context, Result, ensure};
use std::ffi::OsStr;
use std::io::{self, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use std::{env, fs};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::{JobObjects::*, StationsAndDesktops::*, Threading::*};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
};

const ROOT: &str = r"D:\TMP\temp\perf-bench";

fn checked_dir(path: &Path) -> Result<()> {
    let root = fs::canonicalize(ROOT)?;
    let real = path
        .canonicalize()
        .with_context(|| path.display().to_string())?;
    ensure!(
        path.is_absolute() && real.is_dir() && real != root && real.starts_with(root),
        "expected a directory below {ROOT}"
    );
    Ok(())
}

fn muted(prefs: &str) -> bool {
    let mut fields = prefs.split("y9:globalVol").skip(1);
    let Some(field) = fields.next() else {
        return false;
    };
    let rest = field.strip_prefix('z').or_else(|| field.strip_prefix("d0"));
    fields.next().is_none() && rest.is_some_and(|s| s.is_empty() || s.starts_with(['y', 'R', 'g']))
}

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

struct Desktop(HDESK);

impl Drop for Desktop {
    fn drop(&mut self) {
        // SAFETY: only the launcher owns this desktop handle.
        unsafe {
            CloseDesktop(self.0);
        }
    }
}

unsafe extern "system" fn close_game(hwnd: HWND, pid: LPARAM) -> i32 {
    let mut owner = 0;
    // SAFETY: enumeration is restricted to the private desktop and this process.
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut owner);
        if owner == pid as u32 {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
    1
}

fn run(dir: &Path, marker: &Path, timeout: Duration, opengl: bool) -> Result<u32> {
    let exe_path = dir.join("Wartales.exe");
    let exe = wide(&exe_path);
    let mut cmdline = if opengl {
        Some(wide(format!("\"{}\" sdlboot.dat", exe_path.display())))
    } else {
        None
    };
    let cwd = wide(dir);
    let mut name = wide(format!("WartalesBench-{}", std::process::id()));
    // SAFETY: all buffers and the job handle remain live until CreateProcessW returns.
    let (desktop, job, process, pid) = unsafe {
        let access =
            DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_ENUMERATE | DESKTOP_WRITEOBJECTS;
        let existing = OpenDesktopW(name.as_ptr(), 0, 0, access);
        if !existing.is_null() {
            CloseDesktop(existing);
            anyhow::bail!("desktop already exists");
        }
        ensure!(
            GetLastError() == ERROR_FILE_NOT_FOUND,
            "cannot verify desktop isolation"
        );
        let desk = CreateDesktopW(name.as_ptr(), null(), null(), 0, access, null());
        if desk.is_null() {
            return Err(io::Error::last_os_error()).context("CreateDesktopW");
        }
        let desktop = Desktop(desk);
        let handle = CreateJobObjectW(null(), null());
        if handle.is_null() {
            return Err(io::Error::last_os_error()).context("CreateJobObjectW");
        }
        let job = OwnedHandle::from_raw_handle(handle);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        check(SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        ))
        .context("kill on job close")?;

        // Attach atomically, so a launcher crash cannot strand even a suspended game.
        let mut size = 0;
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &raw mut size);
        ensure!(size > 0, "cannot size startup attributes");
        let mut storage = vec![0_usize; size.div_ceil(size_of::<usize>())];
        let list = storage.as_mut_ptr().cast();
        check(InitializeProcThreadAttributeList(list, 1, 0, &raw mut size))?;
        let mut si = STARTUPINFOEXW::default();
        si.StartupInfo.cb = size_of_val(&si) as u32;
        si.StartupInfo.lpDesktop = name.as_mut_ptr();
        si.lpAttributeList = list;
        let mut pi = PROCESS_INFORMATION::default();
        let result = check(UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
            (&raw const handle).cast(),
            size_of::<HANDLE>(),
            null_mut(),
            null(),
        ))
        .context("attach job")
        .and_then(|_| {
            check(CreateProcessW(
                exe.as_ptr(),
                cmdline.as_mut().map_or(null_mut(), Vec::as_mut_ptr),
                null(),
                null(),
                0,
                CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT,
                null(),
                cwd.as_ptr(),
                &si.StartupInfo,
                &raw mut pi,
            ))
            .context("CreateProcessW")
        });
        DeleteProcThreadAttributeList(list);
        result?;
        CloseHandle(pi.hThread);
        (
            desktop,
            job,
            OwnedHandle::from_raw_handle(pi.hProcess),
            pi.dwProcessId,
        )
    };
    writeln!(io::stdout(), "pid={pid}")?;
    io::stdout().flush()?;
    let start = Instant::now();
    // SAFETY: handles stay owned while waiting. Only this job can be terminated.
    unsafe {
        let proc = process.as_raw_handle();
        loop {
            match WaitForSingleObject(proc, 250) {
                WAIT_OBJECT_0 => break,
                WAIT_TIMEOUT if start.elapsed() < timeout && !marker.try_exists()? => continue,
                WAIT_TIMEOUT => {
                    EnumDesktopWindows(desktop.0, Some(close_game), pid as LPARAM);
                    match WaitForSingleObject(proc, 10_000) {
                        WAIT_OBJECT_0 => break,
                        WAIT_TIMEOUT => {
                            eprintln!("WM_CLOSE timeout, terminating bench job");
                            check(TerminateJobObject(job.as_raw_handle(), 124))?;
                            ensure!(
                                WaitForSingleObject(proc, 5000) == WAIT_OBJECT_0,
                                "job did not exit"
                            );
                            break;
                        }
                        _ => return Err(io::Error::last_os_error()).context("wait for WM_CLOSE"),
                    }
                }
                _ => return Err(io::Error::last_os_error()).context("wait for game"),
            }
        }
        let mut code = 0;
        check(GetExitCodeProcess(proc, &raw mut code))?;
        Ok(code)
    }
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    ensure!(
        args.len() == 2 || (args.len() == 3 && args[2] == "--opengl"),
        "usage: bench-desktop GAME_DIR TIMEOUT_SECONDS [--opengl]"
    );
    let opengl = args.len() == 3;
    let seconds = args[1]
        .to_str()
        .context("invalid timeout")?
        .parse::<u32>()?;
    ensure!(seconds > 0, "timeout must be positive");
    let dir = Path::new(&args[0]);
    let local = PathBuf::from(env::var_os("LOCALAPPDATA").context("missing LOCALAPPDATA")?);
    checked_dir(dir)?;
    checked_dir(&local).context("LOCALAPPDATA")?;
    checked_dir(Path::new(
        &env::var_os("APPDATA").context("missing APPDATA")?,
    ))
    .context("APPDATA")?;
    let marker = local.join("bench-close");
    ensure!(!marker.try_exists()?, "stale bench-close marker");
    let required: &[&str] = if opengl {
        &["Wartales.exe", "prefs.sav", "sdlboot.dat"]
    } else {
        &["Wartales.exe", "prefs.sav"]
    };
    for file in required {
        let path = dir.join(file);
        ensure!(
            path.is_file() && path.canonicalize()? == dir.canonicalize()?.join(file),
            "invalid {file}"
        );
    }
    ensure!(
        muted(&fs::read_to_string(dir.join("prefs.sav"))?),
        "globalVol must be exactly zero"
    );
    let code = run(dir, &marker, Duration::from_secs(seconds.into()), opengl)?;
    println!("exit={code}");
    io::stdout().flush()?;
    std::process::exit(code as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_one_exact_muted_field() {
        for value in ["y9:globalVolzy3:foo", "y9:globalVold0g", "y9:globalVold0"] {
            assert!(muted(value));
        }
        for value in [
            "",
            "y9:globalVold0.65",
            "y9:globalVold01",
            "y9:globalVold0e2",
            "y9:globalVolzy9:globalVold1",
            "y9:globalVold1y9:globalVolz",
        ] {
            assert!(!muted(value));
        }
    }
}

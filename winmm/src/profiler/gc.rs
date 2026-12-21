//! The collector (+21E30) includes rendezvous, collection and bookkeeping.
//! +221F0 requests the stop, +22220 waits for every mutator, +22238 calls
//! +21910, +2223D..+22246 releases them. Time inside +21910 is a lower bound
//! on fully stopped time, excluding the wait and the release instructions.
//! Collect callers: +208B2 automatic, +20365 allocation retry, +2235B explicit
//! major, +23CEA live iteration, +247AC remapping. All share one event type.

use std::cell::Cell;
use std::ffi::{c_void, OsString};
use std::os::windows::ffi::OsStringExt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use windows_sys::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleW, GetProcAddress,
};

use super::{gc_result, now, shutting_down};
use crate::dll::shim_log;

const MARK: usize = 0x21910;
const COLLECT: usize = 0x21e30;
const STATS: usize = 0x231b0;
const FILE_SHA256: &str = "e1788d7f0e9a914fe00d2f2dc7118464d2ca84ef17839d0ac48d3aaeaa1f47b4";
type GcFn = unsafe extern "C" fn();
type StatsFn = unsafe extern "C" fn(*mut f64, *mut f64, *mut f64);
static REAL_COLLECT: AtomicUsize = AtomicUsize::new(0);
static REAL_MARK: AtomicUsize = AtomicUsize::new(0);
static READ_STATS: OnceLock<StatsFn> = OnceLock::new();

thread_local! {
    // +23588 and +24B28 can call mark outside a collection.
    static STOPPED: Cell<Option<i64>> = const { Cell::new(None) };
}

unsafe extern "C" fn collect() {
    // SAFETY: install publishes this exact trampoline before enabling the hook.
    let original: GcFn = unsafe { std::mem::transmute(REAL_COLLECT.load(Ordering::Acquire)) };
    if shutting_down() {
        // SAFETY: preserve the runtime's collection even after profiling stops.
        return unsafe { original() };
    }
    let previous = STOPPED.replace(Some(-1));
    let start = now();
    // SAFETY: both verified entries are void(void) on Win64.
    unsafe { original() };
    if shutting_down() {
        return;
    }
    let end = now();
    gc_result(start, end, STOPPED.replace(previous).unwrap_or(-1));
}

unsafe extern "C" fn mark() {
    // SAFETY: install publishes this exact trampoline before enabling the hook.
    let original: GcFn = unsafe { std::mem::transmute(REAL_MARK.load(Ordering::Acquire)) };
    if shutting_down() {
        // SAFETY: the runtime must still mark its live objects.
        return unsafe { original() };
    }
    let scope = STOPPED.replace(None);
    let start = now();
    // SAFETY: call the unmodified mark routine on its invoking thread.
    unsafe { original() };
    if shutting_down() {
        return;
    }
    let end = now();
    STOPPED.set(scope.map(|_| end - start));
}

/// Cumulative allocated bytes, cumulative allocation count, current page
/// bytes. Three separate reads, not an atomic snapshot or a live-object size.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(super) fn stats() -> Option<[u64; 3]> {
    let read = READ_STATS.get()?;
    let (mut bytes, mut count, mut pages) = (0., 0., 0.);
    // SAFETY: verified hl_gc_stats stores three doubles at RCX, RDX and R8.
    unsafe { read(&raw mut bytes, &raw mut count, &raw mut pages) };
    Some([bytes as u64, count as u64, pages as u64])
}

fn supported(file: &[u8]) -> bool {
    crate::wsx::hex(&crate::log::digest(crate::log::Alg::Sha256, file)) == FILE_SHA256
}

pub(super) fn install() -> (bool, bool) {
    // SAFETY: the game imports libhl for its entire lifetime.
    let module = unsafe { GetModuleHandleW(windows_sys::w!("libhl.dll")) };
    if module.is_null() {
        shim_log("profiler: libhl not loaded, GC disabled");
        return (false, false);
    }
    let mut path = [0u16; 1024];
    // SAFETY: writable path buffer, size in UTF-16 code units.
    let n = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), 1024) } as usize;
    let file = (0 < n && n < path.len())
        .then(|| std::fs::read(OsString::from_wide(&path[..n])).ok())
        .flatten()
        .filter(|bytes| supported(bytes));
    let Some(file) = file else {
        shim_log("profiler: unknown or unreadable libhl, GC disabled");
        return (false, false);
    };
    // SAFETY: loaded module, static NUL-terminated export name.
    let Some(read) = (unsafe { GetProcAddress(module, windows_sys::s!("hl_gc_stats")) }) else {
        shim_log("profiler: hl_gc_stats missing, GC disabled");
        return (false, false);
    };
    let base = module.cast::<u8>();
    // Check live code too, including the stop and release around the mark call.
    // This build's .text starts at RVA 0x1000, file offset 0x400.
    let matches = |rva: usize, len: usize| {
        // SAFETY: the pinned image maps both complete ranges as executable code.
        let code = unsafe { std::slice::from_raw_parts(base.add(rva), len) };
        code == &file[rva - 0xc00..rva - 0xc00 + len]
    };
    if read as usize != base as usize + STATS
        || !matches(MARK, 0x22346 - MARK)
        || !matches(STATS, 0x32)
    {
        shim_log("profiler: libhl GC code differs, GC disabled");
        return (false, false);
    }
    // SAFETY: the export RVA and its full body matched the pinned image.
    let stats_fn = unsafe { std::mem::transmute::<*const c_void, StatsFn>(read as *const c_void) };
    let _ = READ_STATS.set(stats_fn);
    // SAFETY: both starts are Win64 unwind entries. MinHook relocates the
    // 4+6 byte stack adjustment and RIP-relative load, and 2+1+4 byte pushes
    // and stack adjustment respectively. Neither target takes arguments.
    unsafe {
        let collect_ready = crate::hook::install(
            "libhl collect",
            base.add(COLLECT).cast(),
            collect as *const c_void,
            &REAL_COLLECT,
        )
        .is_some();
        let mark_ready = collect_ready
            && crate::hook::install(
                "libhl mark",
                base.add(MARK).cast(),
                mark as *const c_void,
                &REAL_MARK,
            )
            .is_some();
        (collect_ready, mark_ready)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use minhook::MinHook;
    use windows_sys::Win32::Foundation::FreeLibrary;
    use windows_sys::Win32::System::LibraryLoader::{LoadLibraryExW, DONT_RESOLVE_DLL_REFERENCES};

    #[test]
    fn rejects_unknown_image() {
        assert!(!supported(b"MZ"));
    }

    #[test]
    fn installed_libhl_matches() {
        let path = r"D:\Steam\steamapps\common\Wartales\libhl.dll";
        if !std::path::Path::new(path).exists() {
            return;
        }
        let mut file = std::fs::read(path).unwrap();
        assert!(supported(&file));
        // Map without initializing HashLink. Create and remove disabled trampolines only.
        let wide: Vec<_> = path.encode_utf16().chain([0]).collect();
        // SAFETY: pinned image and verified function entries, no code from it is run.
        unsafe {
            let module = LoadLibraryExW(
                wide.as_ptr(),
                std::ptr::null_mut(),
                DONT_RESOLVE_DLL_REFERENCES,
            );
            assert!(!module.is_null());
            for (rva, hook) in [
                (MARK, mark as *mut c_void),
                (COLLECT, collect as *mut c_void),
            ] {
                let ptr = module.cast::<u8>().add(rva).cast();
                let trampoline = MinHook::create_hook(ptr, hook).expect("relocatable GC prologue");
                assert!(!trampoline.is_null());
                MinHook::remove_hook(ptr).unwrap();
            }
            FreeLibrary(module);
        }
        assert_eq!(&file[MARK - 0xc00..][..7], b"\x40\x53\x57\x48\x83\xec\x38");
        assert_eq!(
            &file[COLLECT - 0xc00..][..10],
            b"\x48\x83\xec\x58\x8b\x05\x36\x52\x05\x00"
        );
        file[COLLECT - 0xc00] ^= 1;
        assert!(!supported(&file));
    }
}

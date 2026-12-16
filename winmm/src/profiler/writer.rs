//! Coalesce main-thread calls by frame. GC and delayed GPU results keep their own time/ID.
use super::{now, Event, DRAW, EVENTS, ZONES};
use serde::Serialize;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Performance::QueryPerformanceFrequency;
use windows_sys::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

#[derive(Default)]
struct Timeline {
    frame: u64,
    start: i64,
    last: i64,
    stats: Option<[u64; 3]>,
    lost: usize,
    incomplete: bool,
    stack: Vec<(usize, i64)>,
    // Calls, inclusive and exclusive wall time in QPC ticks.
    zones: [[i64; 3]; ZONES.len()],
}

fn line(out: &mut impl Write, row: &impl Serialize) -> io::Result<()> {
    serde_json::to_writer(&mut *out, row)?;
    out.write_all(b"\n")
}

#[derive(Serialize)]
struct Sample<'a> {
    frame: u64,
    tid: u32,
    start: i64,
    end: i64,
    valid: bool,
    dropped: usize,
    alloc: Option<[u64; 2]>,
    heap_bytes: Option<u64>,
    zones: &'a [[i64; 3]],
}

impl Timeline {
    fn advance(&mut self, at: i64) {
        if let Some(&(i, _)) = self.stack.last() {
            self.zones[i][2] += at - self.last;
        }
        self.last = at;
    }

    fn event(&mut self, out: &mut impl Write, event: Event) -> io::Result<()> {
        match event {
            Event::Hooks { collect, mark } => {
                line(out, &serde_json::json!({"gc_hook":collect,"stw_hook":mark}))?;
            }
            Event::Boundary {
                at,
                frame,
                tid,
                stats,
                draws,
                lost,
            } => {
                if self.frame != 0 {
                    self.zones[DRAW][0] = i64::from(draws);
                    let alloc = self.stats.zip(stats).and_then(|(a, b)| {
                        Some([b[0].checked_sub(a[0])?, b[1].checked_sub(a[1])?])
                    });
                    let valid = !self.incomplete
                        && self.stack.is_empty()
                        && self.lost == lost
                        && self.frame + 1 == frame;
                    line(
                        out,
                        &Sample {
                            frame: self.frame,
                            tid,
                            start: self.start,
                            end: at,
                            valid,
                            dropped: lost - self.lost,
                            alloc,
                            heap_bytes: stats.map(|s| s[2]),
                            zones: &self.zones,
                        },
                    )?;
                }
                self.frame = frame;
                self.last = at;
                self.start = at;
                self.stats = stats;
                self.lost = lost;
                self.incomplete = false;
                self.stack.clear();
                self.stack.push((0, at));
                self.zones.fill([0; 3]);
                self.zones[0][0] = 1;
            }
            Event::Zone { at, index, exit } => {
                self.advance(at);
                if exit {
                    if let Some(pos) = self.stack.iter().rposition(|&(i, _)| i == index) {
                        self.incomplete |= pos + 1 != self.stack.len();
                        if !self.stack[..pos].iter().any(|&(i, _)| i == index) {
                            self.zones[index][1] += at - self.stack[pos].1;
                        }
                        self.stack.truncate(pos);
                    } else {
                        self.incomplete = true;
                    }
                } else {
                    self.zones[index][0] += 1;
                    self.stack.push((index, at));
                }
            }
            Event::Gc {
                start,
                end,
                stopped,
            } => line(
                out,
                &serde_json::json!({"gc":start,"end":end,"stw_lower":stopped}),
            )?,
            Event::Gpu { frame, ns } => line(out, &serde_json::json!({"gpu":frame,"ns":ns}))?,
        }
        Ok(())
    }
}

fn threads() -> Option<u32> {
    // SAFETY: we own the snapshot until CloseHandle; dwSize matches the writable entry.
    unsafe {
        let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut p = PROCESSENTRY32W {
            dwSize: u32::try_from(size_of::<PROCESSENTRY32W>()).unwrap(),
            ..Default::default()
        };
        let mut ok = Process32FirstW(h, &raw mut p);
        while ok != 0 && p.th32ProcessID != std::process::id() {
            ok = Process32NextW(h, &raw mut p);
        }
        CloseHandle(h);
        (ok != 0).then_some(p.cntThreads)
    }
}

fn process() -> serde_json::Value {
    let mut handles = 0;
    let mut m = PROCESS_MEMORY_COUNTERS_EX {
        cb: u32::try_from(size_of::<PROCESS_MEMORY_COUNTERS_EX>()).unwrap(),
        ..Default::default()
    };
    // SAFETY: current process pseudo handle and correctly sized output buffers.
    unsafe {
        let h = GetCurrentProcess();
        let ok = K32GetProcessMemoryInfo(h, (&raw mut m).cast(), m.cb) != 0;
        let handles = (GetProcessHandleCount(h, &raw mut handles) != 0).then_some(handles);
        serde_json::json!({"process":now(),"working_set":ok.then_some(m.WorkingSetSize),
            "private_bytes":ok.then_some(m.PrivateUsage),"handles":handles,"threads":threads()})
    }
}

pub(super) fn run(file: File) -> io::Result<()> {
    let mut hz = 0;
    // SAFETY: writable frequency output.
    unsafe { QueryPerformanceFrequency(&raw mut hz) };
    let mut out = BufWriter::with_capacity(128 * 1024, file);
    line(
        &mut out,
        &serde_json::json!({"qpc_hz":hz,"pid":std::process::id(),"zones":ZONES,
        "build":option_env!("WARTALES_MP_BUILD"),"harness":cfg!(feature="harness")}),
    )?;
    let q = EVENTS.get().expect("queue initialized before spawn");
    let mut samples = Timeline::default();
    let mut next = Instant::now();
    loop {
        for _ in 0..q.slots.len() {
            // SAFETY: only start()'s single successful OnceLock initializer spawns this writer.
            let Some(event) = (unsafe { q.pop() }) else {
                break;
            };
            samples.event(&mut out, event)?;
        }
        if Instant::now() >= next {
            line(&mut out, &process())?;
            next = Instant::now() + Duration::from_secs(1);
        }
        out.flush()?;
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_deltas_nested_time_and_unwind_recovery() {
        let mut t = Timeline::default();
        let mut out = Vec::new();
        let boundary = |frame: u64| Event::Boundary {
            at: i64::try_from(frame * 100).unwrap(),
            frame,
            tid: 1,
            stats: Some([frame * 50, frame * 2, 512]),
            draws: 7,
            lost: 0,
        };
        let zone = |at, index, exit| Event::Zone { at, index, exit };
        for e in [
            boundary(1),
            zone(110, 1, false),
            zone(120, 2, false),
            zone(121, 1, false),
            zone(124, 1, true),
            zone(130, 2, true),
            zone(160, 1, true),
            zone(180, 0, true),
            boundary(2),
            zone(210, 1, false),
            zone(250, 0, true),
            boundary(3),
            zone(350, 0, true),
            boundary(4),
        ] {
            t.event(&mut out, e).unwrap();
        }
        let rows: Vec<serde_json::Value> = serde_json::Deserializer::from_slice(&out)
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert_eq!(rows[0]["zones"][1], serde_json::json!([2, 50, 43]));
        assert_eq!(rows[0]["zones"][2], serde_json::json!([1, 10, 7]));
        assert_eq!(rows[0]["zones"][DRAW][0], 7);
        assert_eq!(rows[0]["alloc"], serde_json::json!([50, 2]));
        assert_eq!(rows[0]["valid"], true);
        assert_eq!(rows[1]["valid"], false);
        assert_eq!(rows[2]["valid"], true);
        let os = process();
        assert!(os["threads"].as_u64().unwrap() > 0 && os["private_bytes"].as_u64().unwrap() > 0);
    }
}

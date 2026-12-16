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

type Counters = Option<[u64; 2]>;

fn delta(before: Counters, after: Counters) -> Counters {
    let [bytes, count] = before?;
    let [end_bytes, end_count] = after?;
    Some([end_bytes.checked_sub(bytes)?, end_count.checked_sub(count)?])
}

#[derive(Default)]
struct Timeline {
    frame: u64,
    start: i64,
    last: i64,
    stats: Counters,
    last_stats: Counters,
    lost: usize,
    incomplete: bool,
    stack: Vec<(usize, i64, Counters)>,
    // Calls, inclusive and exclusive wall time in QPC ticks.
    zones: Vec<[i64; 3]>,
    // Process-wide HL counters, attributed to main-thread intervals.
    allocations: Vec<[u64; 4]>,
    gpu_frame: u64,
    passes: Vec<(usize, u64, u32)>,
}

fn line(out: &mut impl Write, row: &impl Serialize) -> io::Result<()> {
    serde_json::to_writer(&mut *out, row)?;
    out.write_all(b"\n")
}

struct ZoneAlloc<'a>(&'a [[u64; 4]]);

impl Serialize for ZoneAlloc<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().enumerate().filter_map(|(index, &values)| {
            let [bytes, count, self_bytes, self_count] = values;
            (values != [0; 4]).then_some((index, bytes, count, self_bytes, self_count))
        }))
    }
}

#[derive(Serialize)]
struct Sample<'a> {
    frame: u64,
    tid: u32,
    start: i64,
    end: i64,
    valid: bool,
    dropped: usize,
    alloc: Counters,
    heap_bytes: Option<u64>,
    zones: &'a [[i64; 3]],
    zone_alloc: Option<ZoneAlloc<'a>>,
}

impl Timeline {
    fn zone(&mut self, at: i64, index: usize, exit: bool, stats: Counters) {
        if self.frame == 0 {
            return;
        }
        let change = delta(self.last_stats, stats);
        // A missing or regressing snapshot invalidates this frame's attribution.
        self.last_stats = change.and(stats);
        if let Some(&(i, _, _)) = self.stack.last() {
            self.zones[i][2] += at - self.last;
            if let Some([bytes, count]) = change {
                self.allocations[i][2] += bytes;
                self.allocations[i][3] += count;
            }
        }
        self.last = at;
        if !exit {
            self.zones[index][0] += 1;
            self.stack.push((index, at, stats));
            return;
        }
        let Some(pos) = self.stack.iter().rposition(|&(i, ..)| i == index) else {
            self.incomplete = true;
            return;
        };
        self.incomplete |= pos + 1 != self.stack.len();
        if !self.stack[..pos].iter().any(|&(i, ..)| i == index) {
            let (_, start, before) = self.stack[pos];
            self.zones[index][1] += at - start;
            if let Some([bytes, count]) = delta(before, self.last_stats) {
                self.allocations[index][0] += bytes;
                self.allocations[index][1] += count;
            }
        }
        self.stack.truncate(pos);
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
                let current = stats.map(|[bytes, count, _]| [bytes, count]);
                if self.frame != 0 {
                    self.zones[DRAW][0] = i64::from(draws);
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
                            alloc: delta(self.stats, current),
                            heap_bytes: stats.map(|s| s[2]),
                            zones: &self.zones,
                            zone_alloc: (valid && delta(self.last_stats, current).is_some())
                                .then_some(ZoneAlloc(&self.allocations)),
                        },
                    )?;
                }
                self.frame = frame;
                self.last = at;
                self.start = at;
                self.stats = current;
                self.last_stats = current;
                self.lost = lost;
                self.incomplete = false;
                self.stack.clear();
                self.stack.push((0, at, current));
                self.zones.clear();
                self.zones.resize(ZONES.len(), [0; 3]);
                self.allocations.clear();
                self.allocations.resize(ZONES.len(), [0; 4]);
                self.zones[0][0] = 1;
            }
            Event::Zone {
                at,
                index,
                exit,
                stats,
            } => self.zone(at, index, exit, stats),
            Event::Gc {
                start,
                end,
                stopped,
            } => line(
                out,
                &serde_json::json!({"gc":start,"end":end,"stw_lower":stopped}),
            )?,
            Event::GpuPass {
                frame,
                index,
                ns,
                calls,
            } => {
                if frame != self.gpu_frame {
                    self.passes.clear();
                    self.gpu_frame = frame;
                }
                self.passes.push((index, ns, calls));
            }
            Event::Gpu { frame, ns } => {
                // A lost total must not attach one frame's passes to another.
                if frame != self.gpu_frame {
                    self.passes.clear();
                }
                line(
                    out,
                    &serde_json::json!({"gpu":frame,"ns":ns,"passes":self.passes}),
                )?;
                self.passes.clear();
            }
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
        "zone_alloc_fields":["index","bytes","count","self_bytes","self_count"],
        "gpu_pass_fields":["index","self_ns","calls"],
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
        // Deep probes can fill the ring in a few frames.
        std::thread::sleep(Duration::from_millis(4));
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
            stats: Some([frame * 1000, frame * 100, 512]),
            draws: 7,
            lost: 0,
        };
        let zone = |at: u64, index, exit| Event::Zone {
            at: i64::try_from(at).unwrap(),
            index,
            exit,
            stats: Some([at * 10, at]),
        };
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
            zone(420, 1, false),
            Event::Zone {
                at: 430,
                index: 1,
                exit: true,
                stats: Some([4000, 420]),
            },
            zone(460, 0, true),
            boundary(5),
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
        assert_eq!(rows[0]["alloc"], serde_json::json!([1000, 100]));
        assert_eq!(
            rows[0]["zone_alloc"],
            serde_json::json!([
                [0, 800, 80, 300, 30],
                [1, 500, 50, 430, 43],
                [2, 100, 10, 70, 7],
            ])
        );
        assert_eq!(rows[0]["valid"], true);
        assert_eq!(rows[1]["valid"], false);
        assert!(rows[1]["zone_alloc"].is_null());
        assert_eq!(rows[2]["valid"], true);
        assert_eq!(
            rows[2]["zone_alloc"],
            serde_json::json!([[0, 500, 50, 500, 50]])
        );
        assert_eq!(rows[3]["valid"], true);
        assert!(rows[3]["zone_alloc"].is_null());
        let os = process();
        assert!(os["threads"].as_u64().unwrap() > 0 && os["private_bytes"].as_u64().unwrap() > 0);
    }

    #[test]
    fn delayed_passes_stay_with_their_gpu_frame() {
        let mut t = Timeline::default();
        let mut out = Vec::new();
        let pass = |frame| Event::GpuPass {
            frame,
            index: 17,
            ns: 80,
            calls: 2,
        };
        for event in [
            pass(2),
            Event::Gpu { frame: 3, ns: 300 },
            pass(4),
            Event::Gpu { frame: 4, ns: 400 },
        ] {
            t.event(&mut out, event).unwrap();
        }
        let rows: Vec<serde_json::Value> = serde_json::Deserializer::from_slice(&out)
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert_eq!(rows[0]["passes"], serde_json::json!([]));
        assert_eq!(
            rows[1],
            serde_json::json!({"gpu":4, "ns":400, "passes":[[17,80,2]]})
        );
    }
}

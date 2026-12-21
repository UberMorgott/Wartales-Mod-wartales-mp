//! Test DLL only. Producers never wait for file I/O or the collector thread.
mod gc;
mod gpu;
mod writer;

use std::cell::{Cell, UnsafeCell};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::OnceLock;
use wartales_tips::profiler::{DRAW, DRIVER_DISPOSE, ENGINE, MAGIC, PRESENT, SHUTDOWN, ZONES};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Performance::QueryPerformanceCounter;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;

use crate::dll::shim_log;

#[derive(Clone, Copy)]
enum Event {
    Hooks {
        collect: bool,
        mark: bool,
    },
    Boundary {
        at: i64,
        frame: u64,
        tid: u32,
        stats: Option<[u64; 3]>,
        draws: u32,
        lost: usize,
    },
    Zone {
        at: i64,
        index: usize,
        exit: bool,
        stats: Option<[u64; 2]>,
    },
    Gc {
        start: i64,
        end: i64,
        stopped: i64,
    },
    Gpu {
        frame: u64,
        ns: u64,
    },
    GpuPass {
        frame: u64,
        index: usize,
        ns: u64,
        calls: u32,
    },
}

struct Slot {
    ready: AtomicBool,
    value: UnsafeCell<Option<Event>>,
}

// SAFETY: a successful head CAS assigns a slot to exactly one producer. The
// consumer acquires ready and releases tail only after copying the value out.
unsafe impl Sync for Slot {}

struct Ring {
    slots: Box<[Slot]>,
    head: AtomicUsize,
    tail: AtomicUsize,
    lost: AtomicUsize,
}

impl Ring {
    fn new(n: usize) -> Self {
        assert!(n.is_power_of_two());
        Self {
            slots: (0..n)
                .map(|_| Slot {
                    ready: AtomicBool::new(false),
                    value: UnsafeCell::new(None),
                })
                .collect(),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            lost: AtomicUsize::new(0),
        }
    }

    fn push(&self, value: Event) {
        let h = loop {
            let h = self.head.load(Ordering::Relaxed);
            let tail = self.tail.load(Ordering::Acquire);
            if h.wrapping_sub(tail) >= self.slots.len() {
                // Another producer and the consumer may both have passed h.
                if self.head.load(Ordering::Relaxed) != h {
                    continue;
                }
                self.lost.fetch_add(1, Ordering::Relaxed);
                return;
            }
            if self
                .head
                .compare_exchange_weak(h, h.wrapping_add(1), Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
            {
                break h;
            }
        };
        let slot = &self.slots[h % self.slots.len()];
        // SAFETY: reserved by this producer, not yet published.
        unsafe { slot.value.get().write(Some(value)) };
        slot.ready.store(true, Ordering::Release);
    }

    /// # Safety
    /// Only the single writer may advance the tail.
    unsafe fn pop(&self) -> Option<Event> {
        let t = self.tail.load(Ordering::Relaxed);
        let slot = &self.slots[t % self.slots.len()];
        if !slot.ready.load(Ordering::Acquire) {
            return None;
        }
        // SAFETY: acquired ready; the producer cannot reuse this slot until tail advances.
        let result = unsafe { slot.value.get().read() };
        slot.ready.store(false, Ordering::Relaxed);
        self.tail.store(t.wrapping_add(1), Ordering::Release);
        result
    }
}

static EVENTS: OnceLock<Ring> = OnceLock::new();
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static MAIN: AtomicU32 = AtomicU32::new(0);
static EXITING: AtomicBool = AtomicBool::new(false);

// Native process exits can bypass HashLink's sys_exit. DLL_PROCESS_DETACH
// would be too late to protect callbacks from other DLLs' detach routines.
#[link(name = "ntdll")]
unsafe extern "system" {
    fn RtlDllShutdownInProgress() -> u8;
}

fn shutting_down() -> bool {
    // SAFETY: ntdll's parameterless BOOLEAN query takes no loader lock.
    EXITING.load(Ordering::Acquire) || unsafe { RtlDllShutdownInProgress() != 0 }
}

thread_local! {
    static DRAWS: Cell<u32> = const { Cell::new(0) };
    static FRAME: Cell<u64> = const { Cell::new(0) };
    static GPU_FRAME: Cell<u64> = const { Cell::new(0) };
}

fn now() -> i64 {
    let mut ticks = 0;
    // SAFETY: writable i64 on Windows.
    unsafe { QueryPerformanceCounter(&raw mut ticks) };
    ticks
}

fn gc_result(start: i64, end: i64, stopped: i64) {
    if let Some(q) = EVENTS.get() {
        q.push(Event::Gc {
            start,
            end,
            stopped,
        });
    }
}

fn gpu_result(frame: u64, ns: u64) {
    if let Some(q) = EVENTS.get() {
        q.push(Event::Gpu { frame, ns });
    }
}

type ProfileEvent = unsafe extern "C" fn(i32, *const u8, i32);

fn marker(id: i32, data: *const u8, len: i32) -> Option<(usize, bool)> {
    let n = usize::try_from(id.checked_sub(MAGIC)?).ok()?;
    (data.is_null() && len == 0 && n < ZONES.len() * 2).then_some((n / 2, n % 2 == 1))
}

unsafe extern "C" fn profile_event(id: i32, data: *const u8, len: i32) {
    if matches!(id, DRIVER_DISPOSE | SHUTDOWN) && data.is_null() && len == 0 {
        if !shutting_down() {
            if id == SHUTDOWN {
                EXITING.store(true, Ordering::Release);
            }
            gpu::dispose();
        }
        return;
    }
    let Some((index, exit)) = marker(id, data, len) else {
        // SAFETY: the hook publishes the original PiBi_v trampoline before enabling.
        let original: ProfileEvent =
            unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
        // SAFETY: forward the game's original arguments unchanged.
        return unsafe { original(id, data, len) };
    };
    if shutting_down() {
        return;
    }
    let Some(q) = EVENTS.get() else { return };
    if index == DRAW {
        DRAWS.set(DRAWS.get().saturating_add(1));
        return;
    }
    // SAFETY: no arguments or ownership transfer.
    let tid = unsafe { GetCurrentThreadId() };
    if index == 0 && !exit {
        let _ = MAIN.compare_exchange(0, tid, Ordering::Relaxed, Ordering::Relaxed);
        if MAIN.load(Ordering::Relaxed) != tid {
            return;
        }
        let frame = FRAME.get() + 1;
        FRAME.set(frame);
        q.push(Event::Boundary {
            at: now(),
            frame,
            tid,
            stats: gc::stats(),
            draws: DRAWS.replace(0),
            lost: q.lost.load(Ordering::Relaxed),
        });
    } else if MAIN.load(Ordering::Relaxed) == tid {
        if index == ENGINE && !exit && GPU_FRAME.replace(FRAME.get()) != FRAME.get() {
            gpu::begin(FRAME.get());
        } else if index == PRESENT && !exit {
            gpu::end();
        } else {
            gpu::pass(index, exit);
        }
        q.push(Event::Zone {
            at: now(),
            index,
            exit,
            stats: gc::stats().map(|[bytes, count, _]| [bytes, count]),
        });
    }
}

pub(super) fn start() {
    // SAFETY: libhl imports winmm and is loaded for the lifetime of the game.
    let module = unsafe { GetModuleHandleW(windows_sys::w!("libhl.dll")) };
    if module.is_null() {
        return;
    }
    // SAFETY: loaded module and static export name.
    let Some(target) = (unsafe { GetProcAddress(module, windows_sys::s!("hl_sys_profile_event")) })
    else {
        shim_log("WMP_PROFILER: missing hl_sys_profile_event");
        return;
    };
    let path = crate::applog::dir().join(format!("profile-{}.jsonl", std::process::id()));
    let file = match std::fs::File::create_new(&path) {
        Ok(file) => file,
        Err(e) => {
            shim_log(&format!("WMP_PROFILER: {}: {e}", path.display()));
            return;
        }
    };
    if EVENTS.set(Ring::new(65536)).is_err() {
        return;
    }
    if let Err(e) = std::thread::Builder::new()
        .name("wmp-profiler".into())
        .spawn(move || {
            if let Err(e) = writer::run(file) {
                shim_log(&format!("WMP_PROFILER: capture failed: {e}"));
            }
        })
    {
        shim_log(&format!("WMP_PROFILER: writer failed: {e}"));
        return;
    }
    // SAFETY: HashLink std@sys_profile_event has the PiBi_v signature.
    if unsafe {
        crate::hook::install(
            "libhl!hl_sys_profile_event",
            target as *const c_void,
            profile_event as *const c_void,
            &ORIGINAL,
        )
    }
    .is_some()
    {
        let (collect, mark) = gc::install();
        if let Some(q) = EVENTS.get() {
            q.push(Event::Hooks { collect, mark });
        }
        shim_log(&format!("WMP_PROFILER: {}", path.display()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserves_only_our_empty_events() {
        for id in [
            i32::MIN,
            -8,
            0,
            MAGIC - 1,
            MAGIC + i32::try_from(2 * ZONES.len()).unwrap(),
            i32::MAX,
        ] {
            assert_eq!(marker(id, std::ptr::null(), 0), None);
        }
        assert_eq!(marker(MAGIC, std::ptr::null(), 0), Some((0, false)));
        assert_eq!(marker(MAGIC + 3, std::ptr::null(), 0), Some((1, true)));
        assert_eq!(marker(MAGIC, c"x".as_ptr().cast(), 0), None);
        assert_eq!(marker(MAGIC, std::ptr::null(), 1), None);
    }

    #[test]
    fn concurrent_drain_with_spare_capacity() {
        let q = Ring::new(8192);
        std::thread::scope(|s| {
            for ns in 0..4 {
                let q = &q;
                s.spawn(move || {
                    for frame in 0..2000 {
                        q.push(Event::Gpu { frame, ns });
                    }
                });
            }
            let mut received = 0;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while received < 8000 && std::time::Instant::now() < deadline {
                // SAFETY: this test is the sole consumer.
                received += usize::from(unsafe { q.pop() }.is_some());
            }
            assert_eq!(q.lost.load(Ordering::Relaxed), 0);
            assert_eq!(received, 8000);
        });
    }

    #[test]
    fn bounded_concurrent_queue() {
        let q = Ring::new(16);
        std::thread::scope(|s| {
            for ns in 0..4 {
                let q = &q;
                s.spawn(move || {
                    for frame in 0..1000 {
                        q.push(Event::Gpu { frame, ns });
                    }
                });
            }
        });
        for _ in 0..5 {
            let mut last = [None; 4];
            for _ in 0..16 {
                // SAFETY: this test is the sole consumer.
                let Some(Event::Gpu { frame, ns }) = (unsafe { q.pop() }) else {
                    panic!("missing")
                };
                let previous = last[usize::try_from(ns).unwrap()].replace(frame);
                assert!(previous.is_none_or(|p| p < frame));
            }
            // SAFETY: this test is the sole consumer.
            assert!(unsafe { q.pop() }.is_none());
            for frame in 0..16 {
                q.push(Event::Gpu { frame, ns: 0 });
            }
        }
        assert_eq!(q.lost.load(Ordering::Relaxed), 3984);
    }
}

//! Render-thread D3D11 timestamps. The GPU interval can include gaps in CPU submission.
use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::ptr::null_mut;
use std::sync::{Once, OnceLock};

use wartales_tips::profiler::{GPU_PASSES, ZONES};
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleExW, GetProcAddress, GET_MODULE_HANDLE_EX_FLAG_PIN,
};

use crate::dll::shim_log;
use crate::steam::fn_ptr;

type Ptr = *mut c_void;
const DEPTH: usize = 8;
// An odd stride samples both phases of passes that run on alternate frames.
const PASS_STRIDE: u64 = 9;
const MAX_INTERVALS: usize = 64;
const PASS_INDEX: [Option<usize>; ZONES.len()] = {
    let mut indices = [None; ZONES.len()];
    let mut i = 0;
    while i < GPU_PASSES.len() {
        assert!(indices[GPU_PASSES[i]].is_none());
        indices[GPU_PASSES[i]] = Some(i);
        i += 1;
    }
    indices
};
const TIMESTAMP: u32 = 2;
const TIMESTAMP_DISJOINT: u32 = 3;
const DONOTFLUSH: u32 = 1;

// Both exports read the same driver global. Present then uses its swap chain at +16.
const GET_RVA: usize = 0x13a0;
const GET: &[u8] = &[0x48, 0x8b, 0x05, 0x21, 0xcd, 0, 0, 0xc3];
const PRESENT_RVA: usize = 0x1600;
const PRESENT: &[u8] = &[
    0x48, 0x83, 0xec, 0x28, 0x48, 0x8b, 0x05, 0xbd, 0xca, 0, 0, 0x44, 0x8b, 0xc9, 0x44, 0x8b, 0xc2,
    0x41, 0x8b, 0xd1, 0x48, 0x8b, 0x48, 0x10, 0x48, 0x8b, 0x01, 0xff, 0x50, 0x40,
];

// Slots from ID3D11DeviceVtbl / ID3D11DeviceContextVtbl in d3d11.h, including IUnknown.
unsafe fn method<F: Copy>(object: Ptr, slot: usize) -> F {
    // SAFETY: the caller supplies a live COM interface and its method's exact slot and ABI.
    unsafe { fn_ptr((*object.cast::<*const *const c_void>()).add(slot).read()) }
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
struct Driver {
    device: Ptr,
    context: Ptr,
}

fn warn_once(reason: &str, hr: i32) {
    static LOG: Once = Once::new();
    LOG.call_once(|| {
        shim_log(&format!(
            "profiler: GPU timing unavailable: {reason} ({hr:#010x})"
        ));
    });
}

type GetDriver = unsafe extern "C" fn() -> *const Driver;

fn resolve_driver() -> Option<GetDriver> {
    // SAFETY: pin the module for the cached export and validate the inspected x64 layout.
    unsafe {
        let mut module = null_mut();
        if GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_PIN,
            windows_sys::w!("directx.hdll"),
            &raw mut module,
        ) == 0
        {
            return None;
        }
        let Some(get) = GetProcAddress(module, windows_sys::s!("directx_get_driver")) else {
            warn_once("no directx_get_driver", 0);
            return None;
        };
        let Some(present) = GetProcAddress(module, windows_sys::s!("directx_present")) else {
            warn_once("no directx_present", 0);
            return None;
        };
        if (get as usize).wrapping_sub(module as usize) != GET_RVA
            || (present as usize).wrapping_sub(module as usize) != PRESENT_RVA
            || std::slice::from_raw_parts(get as *const u8, GET.len()) != GET
            || std::slice::from_raw_parts(present as *const u8, PRESENT.len()) != PRESENT
        {
            warn_once("unknown directx.hdll layout", 0);
            return None;
        }
        Some(fn_ptr(get as *const c_void))
    }
}

fn driver() -> Driver {
    static GET_DRIVER: OnceLock<Option<GetDriver>> = OnceLock::new();
    let Some(get) = GET_DRIVER.get_or_init(resolve_driver) else {
        return Driver::default();
    };
    // SAFETY: only the export is cached. The render callback owns the current driver.
    unsafe { get().as_ref().copied().unwrap_or_default() }
}

fn release(object: Ptr) {
    // SAFETY: each caller transfers one owned COM reference to IUnknown::Release.
    unsafe { method::<unsafe extern "system" fn(Ptr) -> u32>(object, 2)(object) };
}

struct Query(Ptr);

impl Drop for Query {
    fn drop(&mut self) {
        release(self.0);
    }
}

impl Query {
    fn create(device: Ptr, kind: u32) -> Result<Self, i32> {
        type CreateQuery = unsafe extern "system" fn(Ptr, *const u32, *mut Ptr) -> i32;
        let mut out = null_mut();
        // SAFETY: ID3D11Device::CreateQuery takes D3D11_QUERY_DESC { Query, MiscFlags }.
        let hr =
            unsafe { method::<CreateQuery>(device, 24)(device, [kind, 0].as_ptr(), &raw mut out) };
        if hr != 0 || out.is_null() {
            return Err(hr);
        }
        Ok(Self(out))
    }

    fn end(&self, ctx: Ptr) {
        // SAFETY: the immediate context and query belong to the same live device.
        unsafe { method::<unsafe extern "system" fn(Ptr, Ptr)>(ctx, 28)(ctx, self.0) };
    }

    fn read<T: Default>(&self, ctx: Ptr) -> Result<Option<T>, i32> {
        type GetData = unsafe extern "system" fn(Ptr, Ptr, Ptr, u32, u32) -> i32;
        let mut data = T::default();
        let size = u32::try_from(size_of::<T>()).unwrap();
        // SAFETY: callers pair the query type with its SDK payload (u64 or Disjoint).
        let hr = unsafe {
            method::<GetData>(ctx, 29)(ctx, self.0, (&raw mut data).cast(), size, DONOTFLUSH)
        };
        match hr {
            0 => Ok(Some(data)),
            1 => Ok(None), // S_FALSE: try again on another frame.
            _ => Err(hr),
        }
    }
}

#[repr(C)]
#[derive(Default)]
struct Disjoint {
    frequency: u64,
    disjoint: i32,
}

impl Disjoint {
    fn nanos(&self, start: u64, stop: u64) -> u64 {
        if self.disjoint != 0 || self.frequency == 0 || stop <= start {
            return 0;
        }
        let ns = u128::from(stop - start) * 1_000_000_000 / u128::from(self.frequency);
        u64::try_from(ns).unwrap_or_default()
    }
}

struct Mark {
    pass: usize,
    exit: bool,
    tick: u64,
}

// Attribute each interval only to its innermost pass. Reject the whole sample
// on missing markers, overflow or inconsistent timestamps.
fn pass_totals(marks: &[Mark], start: u64, stop: u64) -> Option<[(u64, u32); GPU_PASSES.len()]> {
    if marks.len() > MAX_INTERVALS * 2 {
        return None;
    }
    let mut totals = [(0_u64, 0_u32); GPU_PASSES.len()];
    let mut stack = [0_usize; MAX_INTERVALS];
    let mut depth = 0_usize;
    let mut last = start;
    for &Mark { pass, exit, tick } in marks {
        let delta = tick.checked_sub(last)?;
        if depth > 0 {
            totals[stack[depth - 1]].0 += delta;
        }
        if exit {
            depth = depth.checked_sub(1)?;
            if stack[depth] != pass {
                return None;
            }
        } else {
            *stack.get_mut(depth)? = pass;
            depth += 1;
            totals[pass].1 += 1;
        }
        last = tick;
    }
    (depth == 0 && last <= stop).then_some(totals)
}

// A single preallocated pool travels with the sampled frame until its
// disjoint query completes. No query reuse while that frame is in flight.
struct PassSample {
    queries: Vec<Query>,
    marks: Vec<Mark>,
}

impl PassSample {
    fn create(device: Ptr) -> Result<Self, i32> {
        Ok(Self {
            queries: (0..MAX_INTERVALS * 2)
                .map(|_| Query::create(device, TIMESTAMP))
                .collect::<Result<_, _>>()?,
            marks: Vec::with_capacity(MAX_INTERVALS * 2 + 1),
        })
    }

    fn stamp(&mut self, ctx: Ptr, pass: usize, exit: bool) {
        let pos = self.marks.len();
        if pos > self.queries.len() {
            return;
        }
        // Keep one extra marker to detect overflow instead of publishing a prefix.
        self.marks.push(Mark {
            pass,
            exit,
            tick: 0,
        });
        if let Some(query) = self.queries.get(pos) {
            query.end(ctx);
        }
    }

    fn publish(&mut self, ctx: Ptr, frame: u64, clock: &Disjoint, start: u64, stop: u64) {
        let Some(events) = super::EVENTS.get() else {
            return;
        };
        for (mark, query) in self.marks.iter_mut().zip(&self.queries) {
            // Never stall the whole-frame queue for an unavailable subquery.
            let Ok(Some(tick)) = query.read(ctx) else {
                return;
            };
            mark.tick = tick;
        }
        let Some(totals) = pass_totals(&self.marks, start, stop) else {
            return;
        };
        for (&index, (ticks, calls)) in GPU_PASSES.iter().zip(totals) {
            let ns = clock.nanos(0, ticks);
            if ns > 0 {
                events.push(super::Event::GpuPass {
                    frame,
                    index,
                    ns,
                    calls,
                });
            }
        }
    }
}

struct Slot {
    clock: Query,
    start: Query,
    stop: Query,
    frame: Option<u64>,
    passes: Option<PassSample>,
}

impl Slot {
    fn poll(&mut self, ctx: Ptr) -> Result<Option<u64>, i32> {
        let Some(clock) = self.clock.read::<Disjoint>(ctx)? else {
            return Ok(None);
        };
        let Some(start) = self.start.read(ctx)? else {
            return Ok(None);
        };
        let Some(stop) = self.stop.read(ctx)? else {
            return Ok(None);
        };
        let ns = clock.nanos(start, stop);
        if ns != 0 {
            if let (Some(frame), Some(sample)) = (self.frame, &mut self.passes) {
                sample.publish(ctx, frame, &clock, start, stop);
            }
        }
        Ok(Some(ns))
    }
}

#[derive(Default)]
struct Ring {
    driver: Driver,
    slots: Vec<Slot>,
    head: usize,
    pending: usize,
    open: Option<u64>,
    available: Option<PassSample>,
}

impl Ring {
    fn init(&mut self) -> Result<(), i32> {
        let device = self.driver.device;
        let mut immediate = null_mut();
        // SAFETY: GetImmediateContext on the game's live device returns one owned reference.
        unsafe {
            method::<unsafe extern "system" fn(Ptr, *mut Ptr)>(device, 40)(
                device,
                &raw mut immediate,
            );
        }
        if immediate.is_null() {
            return Err(0);
        }
        release(immediate);
        if immediate != self.driver.context {
            return Err(0);
        }
        for _ in 0..DEPTH {
            self.slots.push(Slot {
                clock: Query::create(device, TIMESTAMP_DISJOINT)?,
                start: Query::create(device, TIMESTAMP)?,
                stop: Query::create(device, TIMESTAMP)?,
                frame: None,
                passes: None,
            });
        }
        match PassSample::create(device) {
            Ok(sample) => self.available = Some(sample),
            Err(hr) => shim_log(&format!(
                "profiler: GPU pass queries unavailable ({hr:#010x})"
            )),
        }
        Ok(())
    }

    fn close(&mut self, presented: bool) {
        if let Some(frame) = self.open.take() {
            let slot = &mut self.slots[(self.head + self.pending) % DEPTH];
            slot.stop.end(self.driver.context);
            slot.clock.end(self.driver.context);
            slot.frame = presented.then_some(frame);
            self.pending += 1;
        }
    }

    fn begin(&mut self, frame: u64) -> Result<(), i32> {
        let current = driver();
        if current != self.driver {
            *self = Self {
                driver: current,
                ..Self::default()
            };
            if !current.device.is_null() && !current.context.is_null() {
                self.init()?;
            }
        }
        if self.slots.is_empty() {
            return Ok(());
        }
        self.close(false); // No Present marker in the previous iteration.
        let ctx = current.context;
        while self.pending > 0 {
            let slot = &mut self.slots[self.head];
            let Some(ns) = slot.poll(ctx)? else { break };
            if let Some(mut sample) = slot.passes.take() {
                sample.marks.clear();
                self.available = Some(sample);
            }
            if let Some(id) = slot.frame {
                super::gpu_result(id, ns);
            }
            self.head = (self.head + 1) % DEPTH;
            self.pending -= 1;
        }
        if self.pending < DEPTH {
            let slot = &mut self.slots[(self.head + self.pending) % DEPTH];
            if frame.is_multiple_of(PASS_STRIDE) {
                slot.passes = self.available.take();
            }
            // SAFETY: ID3D11DeviceContext::Begin on an idle TIMESTAMP_DISJOINT query.
            unsafe { method::<unsafe extern "system" fn(Ptr, Ptr)>(ctx, 27)(ctx, slot.clock.0) };
            slot.start.end(ctx);
            self.open = Some(frame);
        }
        Ok(())
    }
}

thread_local! {
    // Never release COM objects under the loader lock during TLS teardown.
    static RING: RefCell<ManuallyDrop<Ring>> = RefCell::default();
}

/// Release on the owning thread before driver teardown. Do not wait for
/// pending timestamps or hold a TLS borrow across COM releases.
pub(super) fn dispose() {
    let mut ring = RING.with_borrow_mut(|ring| std::mem::take(&mut **ring));
    if ring.open.is_some() && ring.driver == driver() {
        ring.close(false);
    }
}

pub(super) fn begin(frame: u64) {
    RING.with_borrow_mut(|ring| {
        if let Err(hr) = ring.begin(frame) {
            ring.slots.clear(); // Retry only for a new device or context.
            ring.available = None;
            warn_once("D3D11 query or immediate context", hr);
        }
    });
}

pub(super) fn pass(index: usize, exit: bool) {
    let Some(pass) = PASS_INDEX[index] else {
        return;
    };
    RING.with_borrow_mut(|ring| {
        if ring.open.is_none() {
            return;
        }
        let slot = (ring.head + ring.pending) % DEPTH;
        let current = ring.driver;
        if let Some(sample) = &mut ring.slots[slot].passes {
            if current == driver() {
                sample.stamp(current.context, pass, exit);
            } else {
                **ring = Ring::default();
            }
        }
    });
}

pub(super) fn end() {
    RING.with_borrow_mut(|ring| {
        if ring.open.is_some() {
            if ring.driver == driver() {
                ring.close(true);
            } else {
                **ring = Ring::default();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{pass_totals, Disjoint, Mark, GET, GET_RVA, MAX_INTERVALS, PRESENT, PRESENT_RVA};

    #[test]
    fn nested_and_repeated_passes_charge_each_tick_once() {
        let event = |pass, exit, tick| Mark { pass, exit, tick };
        let marks = [
            event(0, false, 5),
            event(1, false, 7),
            event(1, true, 10),
            event(0, true, 15),
            event(1, false, 20),
            event(1, true, 24),
        ];
        let totals = pass_totals(&marks, 1, 25).unwrap();
        assert_eq!(totals[0], (7, 1));
        assert_eq!(totals[1], (7, 2));
        let recursive = [
            event(1, false, 1),
            event(1, false, 2),
            event(1, true, 3),
            event(1, true, 4),
        ];
        assert_eq!(pass_totals(&recursive, 1, 4).unwrap()[1], (3, 2));
        assert!(pass_totals(&marks[..3], 1, 25).is_none());
        assert!(pass_totals(&marks[1..], 1, 25).is_none());
        assert!(pass_totals(&marks, 6, 25).is_none());
        assert!(pass_totals(&marks, 1, 23).is_none());
        let too_many: Vec<_> = (0..=MAX_INTERVALS)
            .flat_map(|_| [event(0, false, 2), event(0, true, 2)])
            .collect();
        assert!(pass_totals(&too_many, 1, 25).is_none());
    }

    #[test]
    fn gpu_tls_has_no_destructor() {
        fn check<T>(_: &T) {
            assert!(!std::mem::needs_drop::<T>());
        }
        super::RING.with(check);
    }

    #[test]
    fn dispose_releases_pending_queries_once_and_only_exit_stops_capture() {
        use super::{PassSample, Ptr, Query, Slot, RING};
        use crate::profiler::{profile_event, shutting_down, DRIVER_DISPOSE, EXITING, SHUTDOWN};
        use std::sync::atomic::{AtomicUsize, Ordering};

        static RELEASED: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "system" fn release(_: Ptr) -> u32 {
            RELEASED.fetch_add(1, Ordering::Relaxed);
            0
        }
        let table = [
            std::ptr::null(),
            std::ptr::null(),
            release as *const std::ffi::c_void,
        ];
        let mut vtable = table.as_ptr();
        let ptr = (&raw mut vtable).cast();
        for (event, count) in [(DRIVER_DISPOSE, 4), (SHUTDOWN, 8)] {
            RING.with_borrow_mut(|ring| {
                ring.slots.push(Slot {
                    clock: Query(ptr),
                    start: Query(ptr),
                    stop: Query(ptr),
                    frame: Some(1),
                    passes: Some(PassSample {
                        queries: vec![Query(ptr)],
                        marks: vec![],
                    }),
                });
                ring.pending = 1;
            });
            // SAFETY: empty lifecycle markers. The fake Release slot and its
            // object stay alive until all four references have been dropped.
            unsafe {
                profile_event(event, std::ptr::null(), 0);
                profile_event(event, std::ptr::null(), 0);
            }
            assert_eq!(RELEASED.load(Ordering::Relaxed), count);
            assert_eq!(shutting_down(), event == SHUTDOWN);
        }
        EXITING.store(false, Ordering::Release);
    }

    #[test]
    fn installed_directx_driver_matches() {
        let path = std::path::Path::new(r"D:\Steam\steamapps\common\Wartales\directx.hdll");
        if !path.exists() {
            eprintln!("skip: no {}", path.display());
            return;
        }
        let image = std::fs::read(path).unwrap();
        // The inspected .text section starts at RVA 0x1000, file offset 0x400.
        for (rva, code) in [(GET_RVA, GET), (PRESENT_RVA, PRESENT)] {
            let offset = rva - 0x1000 + 0x400;
            assert_eq!(&image[offset..offset + code.len()], code);
        }
    }

    #[test]
    fn invalid_gpu_intervals_are_missing() {
        let mut clock = Disjoint::default();
        assert_eq!(clock.nanos(1, 10), 0);
        clock.frequency = 10_000_000;
        assert_eq!(clock.nanos(0, 50_000_000_000), 5_000_000_000_000);
        assert_eq!(clock.nanos(10, 1), 0);
        clock.disjoint = 1;
        assert_eq!(clock.nanos(1, 10), 0);
    }
}

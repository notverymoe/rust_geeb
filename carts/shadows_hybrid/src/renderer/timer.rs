//! GPU timing: timestamp queries around the frame's passes, read back a
//! frame or more later and averaged until the next report. Frame-time
//! logging (backquote) reports every 2 seconds, and benchmarking once per
//! viewpoint.
//!
//! The GPU runs a frame some time after the CPU records it, so timing the
//! CPU's calls says nothing of the GPU's work. A *timestamp query* asks the
//! GPU itself to write its clock into a query set as a pass begins and
//! ends; the difference, times the queue's tick length, is the pass's GPU
//! time.
//!
//! Reading anything back from the GPU is asynchronous: a copy into a
//! mappable buffer is recorded with the frame, the buffer is mapped once
//! that frame has been submitted, and the map completes during a later
//! device poll. [`Readback`] walks one buffer through those states; the
//! occlusion queries use it too.

use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use geeb::wgpu;

/// The most passes timed in one frame, two queries each.
const MAX_TIMED_PASSES: u32 = 1024;

/// A buffer copied back from the GPU, one copy in flight at a time.
pub(super) struct Readback {
    pub(super) buffer: wgpu::Buffer,
    /// `IDLE`, `COPIED`, `MAPPING` or `MAPPED`. Shared with the map
    /// callback, which runs on whatever thread polls the device.
    state: Arc<AtomicU8>,
}

const IDLE: u8 = 0;
const COPIED: u8 = 1;
const MAPPING: u8 = 2;
const MAPPED: u8 = 3;

impl Readback {
    pub(super) fn new(device: &wgpu::Device, label: &str, size: u64) -> Self {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { buffer, state: Arc::new(AtomicU8::new(IDLE)) }
    }

    /// Whether the buffer is free for the next copy.
    pub(super) fn is_idle(&self) -> bool {
        self.state.load(Ordering::Acquire) == IDLE
    }

    /// Notes that a copy into the buffer has been recorded.
    pub(super) fn copied(&self) {
        self.state.store(COPIED, Ordering::Release);
    }

    /// Moves the readback on, once the frame holding the copy has been
    /// submitted: asks for the map after a copy, and after the map returns
    /// the buffer's first `len` bytes, freeing it for the next copy.
    pub(super) fn poll(&self, len: u64) -> Option<Vec<u8>> {
        match self.state.load(Ordering::Acquire) {
            COPIED => {
                self.state.store(MAPPING, Ordering::Release);
                let state = Arc::clone(&self.state);
                self.buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| {
                    state.store(if result.is_ok() { MAPPED } else { IDLE }, Ordering::Release);
                });
                None
            }
            MAPPED => {
                let bytes = self.buffer.slice(..len).get_mapped_range().ok().map(|range| range.to_vec());
                self.buffer.unmap();
                self.state.store(IDLE, Ordering::Release);
                bytes
            }
            _ => None,
        }
    }
}

/// What a timed pass does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Step {
    GBuffer,
    Count,
    Shade,
    Occlusion,
    PileMask,
    PileBake,
}

const STEPS: usize = 6;

/// Measurements since the last report.
#[derive(Default)]
struct Totals {
    /// Frames timed, and their GPU time from the first timed pass's start
    /// to the last's end, in nanoseconds.
    frames: u32,
    gpu: f64,
    /// Nanoseconds per `Step`, the moving lights' counting apart.
    steps: [f64; STEPS],
    count_moving: f64,
}

/// Timestamps around passes, read back a frame or more later.
///
/// Interior mutability, as passes are recorded through a shared borrow of
/// the renderer: each pass asks for its pair of queries as it begins.
pub(super) struct Timer {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readback: Readback,
    /// Nanoseconds per timestamp tick.
    period: f64,
    /// Per light, whether it moves, so the report can show what moving
    /// lights' counting costs.
    light_moves: Vec<bool>,
    /// Whether this frame is timed: only while the readback is free.
    timing: Cell<bool>,
    /// This frame's timed passes, each with its light: pass `i` writes
    /// queries `2i` and `2i + 1`.
    passes: RefCell<Vec<(Step, Option<usize>)>>,
    /// The passes of the frame being read back.
    in_flight: RefCell<Vec<(Step, Option<usize>)>>,
    totals: Totals,
}

impl Timer {
    /// Timestamp queries need `TIMESTAMP_QUERY`, which the cart requires.
    pub(super) fn new(device: &wgpu::Device, queue: &wgpu::Queue, light_moves: Vec<bool>) -> Self {
        let count = MAX_TIMED_PASSES * 2;
        let size = u64::from(count) * 8;
        Self {
            set: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("pass timestamps"),
                ty: wgpu::QueryType::Timestamp,
                count,
            }),
            resolve: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("pass timestamps resolved"),
                size,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            readback: Readback::new(device, "pass timestamps readback", size),
            period: f64::from(queue.get_timestamp_period()),
            light_moves,
            timing: Cell::new(false),
            passes: RefCell::new(Vec::new()),
            in_flight: RefCell::new(Vec::new()),
            totals: Totals::default(),
        }
    }

    /// Starts a frame, timed if the last one's timestamps are back.
    pub(super) fn begin(&self) {
        self.timing.set(self.readback.is_idle());
        self.passes.borrow_mut().clear();
    }

    /// Timestamps for a render pass doing `step`, for `light` if it's one
    /// light's, if this frame is timed and there's room.
    pub(super) fn pass(&self, step: Step, light: Option<usize>) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        let mut passes = self.passes.borrow_mut();
        if !self.timing.get() || passes.len() as u32 >= MAX_TIMED_PASSES {
            return None;
        }
        passes.push((step, light));
        let query = (passes.len() as u32 - 1) * 2;
        Some(wgpu::RenderPassTimestampWrites {
            query_set: &self.set,
            beginning_of_pass_write_index: Some(query),
            end_of_pass_write_index: Some(query + 1),
        })
    }

    /// Resolves this frame's timestamps and copies them for reading back.
    pub(super) fn finish(&self, encoder: &mut wgpu::CommandEncoder) {
        if !self.timing.replace(false) {
            return;
        }
        let passes = std::mem::take(&mut *self.passes.borrow_mut());
        if passes.is_empty() {
            return;
        }
        let queries = passes.len() as u32 * 2;
        encoder.resolve_query_set(&self.set, 0..queries, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.readback.buffer, 0, u64::from(queries) * 8);
        *self.in_flight.borrow_mut() = passes;
        self.readback.copied();
    }

    /// Adds a frame read back into the totals, if one has arrived. Call once
    /// the frames holding the copies have been submitted, after polling the
    /// device.
    pub(super) fn poll(&mut self) {
        let passes = self.in_flight.borrow();
        let Some(bytes) = self.readback.poll(passes.len() as u64 * 16) else {
            return;
        };
        let ticks: Vec<u64> = bytes.as_chunks::<8>().0.iter().map(|&b| u64::from_ne_bytes(b)).collect();
        let (mut first, mut last) = (u64::MAX, 0);
        let totals = &mut self.totals;
        for (&(step, light), pair) in passes.iter().zip(ticks.as_chunks::<2>().0) {
            let (begin, end) = (pair[0], pair[1]);
            if end < begin {
                continue;
            }
            first = first.min(begin);
            last = last.max(end);
            let ns = (end - begin) as f64 * self.period;
            if step == Step::Count && light.is_some_and(|light| self.light_moves[light]) {
                totals.count_moving += ns;
            } else {
                totals.steps[step as usize] += ns;
            }
        }
        if last > first {
            totals.gpu += (last - first) as f64 * self.period;
            totals.frames += 1;
        }
    }

    /// Drops the measurements since the last report, to start afresh.
    pub(super) fn restart(&mut self) {
        self.totals = Totals::default();
    }

    /// Logs the measurements since the last report, labelled `label`, and
    /// starts again.
    pub(super) fn report(&mut self, label: &str) {
        let totals = std::mem::take(&mut self.totals);
        if totals.frames == 0 {
            return;
        }
        let ms = |ns: f64| ns / f64::from(totals.frames) / 1e6;
        let step = |step: Step| ms(totals.steps[step as usize]);
        log::info!(
            "shadows: GPU {label}: {:.2} ms a frame over {} frames: g-buffer {:.2}, count {:.2} still + {:.2} \
             moving, shade {:.2}, occlusion {:.2}, pile mask {:.2}, pile bake {:.2}",
            ms(totals.gpu),
            totals.frames,
            step(Step::GBuffer),
            step(Step::Count),
            ms(totals.count_moving),
            step(Step::Shade),
            step(Step::Occlusion),
            step(Step::PileMask),
            step(Step::PileBake),
        );
    }
}

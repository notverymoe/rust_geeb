//! Times the GPU's work, step by step, with timestamp queries.
//!
//! WebGPU writes timestamps only where a pass begins and ends, so a step is
//! timed as the passes that make it up. It needs the optional
//! `TIMESTAMP_QUERY` feature; on a device without it, everything here does
//! nothing.
//!
//! A frame's timestamps take a few frames to come back, and one frame is in
//! flight at a time, so this samples frames rather than timing every one:
//!
//! 1. [`begin`](GpuTimer::begin) starts timing a frame, if the last is back.
//! 2. Each pass asks for its timestamps with [`render`](GpuTimer::render).
//! 3. [`finish`](GpuTimer::finish) copies them into a buffer the CPU can map.
//! 4. [`tick`](GpuTimer::tick) maps the buffer once GEEB has submitted the
//!    frame, and in a later run adds what it holds to the totals.
//!
//! Browsers coarsen timestamps, to 100 µs unless the page is cross-origin
//! isolated, so short steps mean little there.

use std::sync::{Arc, OnceLock};

use geeb::wgpu;

/// What a pass is timed as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// Drawing every surface: depth and the ambient term.
    Base,
    /// Counting volumes into the stencil and shading, every light together.
    /// One pass does both, so they can't be timed apart.
    Lights,
    /// The debug volumes and the edge overlay.
    Overlay,
    /// Resolving the multisampled frame.
    Resolve,
}

impl Step {
    /// Every step's name in the log, in the enum's order.
    const NAMES: [&str; 4] = ["base", "lights", "overlay", "resolve"];
}

/// Times frames while it's on, and reports their average.
pub(crate) struct GpuTimer {
    /// `None` if the device has no timestamp queries.
    queries: Option<Queries>,
    /// Whether frames are timed.
    on: bool,
    /// Whether the frame in flight is from before the timer was last turned
    /// on, so it isn't counted.
    stale: bool,
    totals: Totals,
}

/// The timestamps of one frame, on their way from the GPU.
struct Queries {
    /// Two for each pass: where it begins, then where it ends.
    set: wgpu::QuerySet,
    /// Where the queries are resolved. wgpu: a buffer that's resolved into
    /// can't be mapped, so they're copied from here into `readback`.
    resolved: wgpu::Buffer,
    readback: wgpu::Buffer,
    /// Milliseconds in a timestamp's unit.
    period_ms: f64,
    /// The most passes a frame can time. Any past it aren't timed.
    capacity: usize,
    /// The timed frame's passes, in order.
    passes: Vec<Step>,
    state: State,
}

/// Where the timed frame has got to.
enum State {
    /// Nothing is in flight.
    Idle,
    /// The frame is being recorded.
    Recording,
    /// The frame is recorded, and submitted by the next tick.
    Recorded,
    /// The buffer is being mapped. Holds whether that worked, once it's done.
    Mapping(Arc<OnceLock<bool>>),
}

impl GpuTimer {
    /// Creates a timer for frames of up to `capacity` passes, turned off.
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue, capacity: usize) -> Self {
        let queries = device.features().contains(wgpu::Features::TIMESTAMP_QUERY).then(|| {
            let count = capacity as u32 * 2;
            let size = u64::from(count) * u64::from(wgpu::QUERY_SIZE);
            let buffer = |label, usage| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size,
                    usage,
                    mapped_at_creation: false,
                })
            };
            Queries {
                set: device.create_query_set(&wgpu::QuerySetDescriptor {
                    label: Some("gpu timer"),
                    ty: wgpu::QueryType::Timestamp,
                    count,
                }),
                resolved: buffer(
                    "gpu timer resolved",
                    wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                ),
                readback: buffer("gpu timer readback", wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ),
                period_ms: f64::from(queue.get_timestamp_period()) / 1e6,
                capacity,
                passes: Vec::with_capacity(capacity),
                state: State::Idle,
            }
        });
        Self { queries, on: false, stale: false, totals: Totals::default() }
    }

    /// Returns whether the device can time the GPU.
    pub(crate) const fn is_available(&self) -> bool {
        self.queries.is_some()
    }

    /// Turns timing on or off. Turning it on starts the average afresh.
    pub(crate) fn set_on(&mut self, on: bool) {
        if on && !self.on {
            self.totals = Totals::default();
            self.stale = self
                .queries
                .as_ref()
                .is_some_and(|queries| matches!(queries.state, State::Recorded | State::Mapping(_)));
        }
        self.on = on;
    }

    /// Starts timing the frame about to be recorded, if timing is on and the
    /// last timed frame is back.
    pub(crate) fn begin(&mut self) {
        if let Some(queries) = &mut self.queries
            && self.on
            && matches!(queries.state, State::Idle)
        {
            queries.passes.clear();
            queries.state = State::Recording;
        }
    }

    /// Returns the timestamps for a render pass that's part of `step`, or
    /// `None` if this frame isn't timed.
    pub(crate) fn render(&mut self, step: Step) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        self.next(step).map(|(query_set, first)| wgpu::RenderPassTimestampWrites {
            query_set,
            beginning_of_pass_write_index: Some(first),
            end_of_pass_write_index: Some(first + 1),
        })
    }

    /// Takes the next pass's two queries, and returns the first's index.
    fn next(&mut self, step: Step) -> Option<(&wgpu::QuerySet, u32)> {
        let queries = self.queries.as_mut()?;
        if !matches!(queries.state, State::Recording) || queries.passes.len() == queries.capacity {
            return None;
        }
        let first = queries.passes.len() as u32 * 2;
        queries.passes.push(step);
        Some((&queries.set, first))
    }

    /// Ends the timed frame, after its last pass, copying its timestamps to
    /// be read back.
    pub(crate) fn finish(&mut self, encoder: &mut wgpu::CommandEncoder) {
        let Some(queries) = &mut self.queries else { return };
        if !matches!(queries.state, State::Recording) {
            return;
        }
        if queries.passes.is_empty() {
            queries.state = State::Idle;
            return;
        }
        encoder.resolve_query_set(&queries.set, 0..queries.passes.len() as u32 * 2, &queries.resolved, 0);
        encoder.copy_buffer_to_buffer(&queries.resolved, 0, &queries.readback, 0, queries.bytes());
        queries.state = State::Recorded;
    }

    /// Moves the frame in flight along. Call it once a tick, before drawing:
    /// GEEB has submitted the last frame by then, and a buffer can't be
    /// mapped until the work that fills it is.
    pub(crate) fn tick(&mut self) {
        let Some(queries) = &mut self.queries else { return };
        match &queries.state {
            State::Idle | State::Recording => {}
            State::Recorded => {
                let mapped = Arc::new(OnceLock::new());
                let done = Arc::clone(&mapped);
                queries.readback.slice(..queries.bytes()).map_async(wgpu::MapMode::Read, move |result| {
                    // Only this sets it, once.
                    let _ = done.set(result.is_ok());
                });
                queries.state = State::Mapping(mapped);
            }
            State::Mapping(mapped) => match mapped.get() {
                None => {}
                Some(false) => {
                    log::warn!("shadows: couldn't read the GPU's timestamps back");
                    queries.state = State::Idle;
                }
                Some(true) => {
                    let ticks = queries.read();
                    if !std::mem::take(&mut self.stale) {
                        self.totals.add(&queries.passes, &ticks, queries.period_ms);
                    }
                    queries.state = State::Idle;
                }
            },
        }
    }

    /// Logs the average of the frames timed since the last report, as
    /// `label`, and starts the next.
    pub(crate) fn report(&mut self, label: &str) {
        if let Some(summary) = std::mem::take(&mut self.totals).summary() {
            log::info!("shadows: {label}: {summary}");
        }
    }
}

impl Queries {
    /// How many bytes the timed frame's timestamps take.
    const fn bytes(&self) -> u64 {
        self.passes.len() as u64 * 2 * wgpu::QUERY_SIZE as u64
    }

    /// Returns the timestamps in the mapped buffer, and unmaps it.
    fn read(&self) -> Vec<u64> {
        let ticks = {
            let view = self.readback.slice(..self.bytes()).get_mapped_range().expect("the buffer is mapped");
            let (ticks, _) = view.as_chunks();
            ticks.iter().map(|&bytes| u64::from_le_bytes(bytes)).collect()
        };
        self.readback.unmap();
        ticks
    }
}

/// Timed frames added up, in milliseconds.
#[derive(Debug, Default, PartialEq)]
struct Totals {
    frames: u32,
    /// From each frame's first pass beginning to its last ending.
    frame_ms: f64,
    /// Each step's passes, in [`Step`]'s order.
    step_ms: [f64; Step::NAMES.len()],
}

impl Totals {
    /// Adds a frame whose `passes` began and ended at `ticks`, in pairs.
    ///
    /// Skips the whole frame if any pass ends before it begins, which WebGPU
    /// allows when the GPU's clock is reset.
    fn add(&mut self, passes: &[Step], ticks: &[u64], period_ms: f64) {
        let (pairs, _) = ticks.as_chunks::<2>();
        let (Some(first), Some(last)) =
            (pairs.iter().map(|&[begin, _]| begin).min(), pairs.iter().map(|&[_, end]| end).max())
        else {
            return;
        };
        if pairs.iter().any(|[begin, end]| end < begin) {
            return;
        }
        self.frames += 1;
        self.frame_ms += (last - first) as f64 * period_ms;
        for (&step, [begin, end]) in passes.iter().zip(pairs) {
            self.step_ms[step as usize] += (end - begin) as f64 * period_ms;
        }
    }

    /// Returns the average frame and its steps as text, leaving out steps
    /// that took no time, or `None` if no frame was timed.
    fn summary(&self) -> Option<String> {
        if self.frames == 0 {
            return None;
        }
        let average = |total: f64| total / f64::from(self.frames);
        let steps: Vec<String> = Step::NAMES
            .iter()
            .zip(self.step_ms)
            .filter(|&(_, ms)| ms > 0.0)
            .map(|(name, ms)| format!("{name} {:.2}", average(ms)))
            .collect();
        Some(format!(
            "{:.2} ms on the GPU ({}), over {} timed frames",
            average(self.frame_ms),
            steps.join(", "),
            self.frames
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Passes of one step add up, and the frame runs from the first pass's
    /// beginning to the last one's end, gaps included.
    #[test]
    fn passes_add_up_by_step() {
        let mut totals = Totals::default();
        let passes = [Step::Lights, Step::Base, Step::Lights];
        totals.add(&passes, &[100, 200, 200, 250, 300, 500], 0.01);
        totals.add(&passes, &[0, 100, 100, 150, 150, 350], 0.01);

        assert_eq!(totals.frames, 2);
        assert!((totals.frame_ms - 7.5).abs() < 1e-9, "{totals:?}");
        assert!((totals.step_ms[Step::Lights as usize] - 6.0).abs() < 1e-9, "{totals:?}");
        assert!((totals.step_ms[Step::Base as usize] - 1.0).abs() < 1e-9, "{totals:?}");
        assert_eq!(
            totals.summary().expect("frames were timed"),
            "3.75 ms on the GPU (base 0.50, lights 3.00), over 2 timed frames"
        );
    }

    #[test]
    fn a_frame_whose_clock_was_reset_is_skipped() {
        let mut totals = Totals::default();
        totals.add(&[Step::Lights, Step::Base], &[100, 200, 200, 50], 1.0);
        assert_eq!(totals, Totals::default());
        assert_eq!(totals.summary(), None);
    }
}

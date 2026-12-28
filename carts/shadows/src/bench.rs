//! Benchmarking, for comparing frame times without a person at the screen:
//! the cart holds each chosen viewpoint for a while, logs how long its
//! frames took, then exits. Native only, set up through environment
//! variables:
//!
//! - `SHADOWS_BENCH`: seconds to measure each viewpoint for, after
//!   `WARM_UP`. Turns benchmarking on, with a fixed framebuffer.
//! - `SHADOWS_BENCH_SIZE`: that framebuffer's size, as `WIDTHxHEIGHT`;
//!   3840×2160 by default.
//! - `SHADOWS_VIEWPOINTS`: which viewpoints to measure, numbered from 1 and
//!   separated by commas, as for capture. All of them by default.
//!
//! The moving light and the movers keep moving, as what moves is part of
//! what a frame costs. Frame times are the time between the cart's own
//! draws, not GEEB's average, which only covers the last second and doesn't
//! say which frame was slowest. They include waiting for the present, so
//! for GPU-bound comparisons the GPU must be the bottleneck at the chosen
//! size. Where the device has timestamp queries, the GPU's own time is logged
//! too, step by step (`gpu_timer.rs`), and doesn't include that wait.

use std::{collections::VecDeque, env, num::NonZeroU32};

use crate::capture::parse_viewpoints;
use geeb::{
    config::FramebufferSizing,
    time::{Duration, Instant},
};

/// How long each viewpoint draws before measuring starts: long enough for
/// clocks to rise and caches to fill after the jump.
const WARM_UP: Duration = Duration::from_secs(2);

/// The framebuffer's size without `SHADOWS_BENCH_SIZE`.
const DEFAULT_SIZE: (u32, u32) = (3840, 2160);

/// What to measure, read from the environment.
pub(crate) struct Settings {
    /// Viewpoint indices from 0, or `None` for all of them.
    viewpoints: Option<Vec<usize>>,
    /// How long to measure each viewpoint for, after `WARM_UP`.
    hold: Duration,
    /// The framebuffer to measure at.
    pub(crate) framebuffer: FramebufferSizing,
}

impl Settings {
    /// The settings, or `None` if `SHADOWS_BENCH` isn't set or isn't a
    /// positive number of seconds, which is reported.
    ///
    /// The cart's `prepare` reads these, before GEEB installs its logger, so
    /// problems go to standard error themselves.
    pub(crate) fn from_env() -> Option<Self> {
        let value = env::var("SHADOWS_BENCH").ok()?;
        let hold = value.parse::<f64>().ok().filter(|s| s.is_finite() && *s > 0.0);
        let Some(hold) = hold else {
            eprintln!("shadows: SHADOWS_BENCH isn't a positive number of seconds: {value:?}");
            return None;
        };
        let size = env::var("SHADOWS_BENCH_SIZE").ok().and_then(|size| {
            let parsed = parse_size(&size);
            if parsed.is_none() {
                eprintln!("shadows: SHADOWS_BENCH_SIZE isn't WIDTHxHEIGHT: {size:?}");
            }
            parsed
        });
        let (width, height) = size.unwrap_or(DEFAULT_SIZE);
        Some(Self {
            viewpoints: env::var("SHADOWS_VIEWPOINTS").ok().map(|list| parse_viewpoints(&list)),
            hold: Duration::from_secs_f64(hold),
            framebuffer: FramebufferSizing::Fixed {
                width: NonZeroU32::new(width).expect("parse_size rejects 0"),
                height: NonZeroU32::new(height).expect("parse_size rejects 0"),
            },
        })
    }
}

/// `WIDTHxHEIGHT` as a size, if both are positive whole numbers.
fn parse_size(size: &str) -> Option<(u32, u32)> {
    let (width, height) = size.split_once(['x', '×'])?;
    let width = width.trim().parse().ok().filter(|&w: &u32| w > 0)?;
    let height = height.trim().parse().ok().filter(|&h: &u32| h > 0)?;
    Some((width, height))
}

/// The benchmark in progress.
pub(crate) struct Bench {
    /// Viewpoints left to measure, next first.
    left: VecDeque<usize>,
    hold: Duration,
    /// The viewpoint being measured.
    current: Option<Run>,
}

/// One viewpoint's measurement.
struct Run {
    name: String,
    started: Instant,
    /// When each draw after the warm-up happened.
    draws: Vec<Instant>,
}

/// What [`Bench::tick`] wants of the cart.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Jump to this viewpoint, to be measured.
    Jump(usize),
    /// Keep drawing: a viewpoint is being measured.
    Wait,
    /// Every viewpoint is measured.
    Done,
}

/// One viewpoint's frame times.
#[derive(Debug, PartialEq)]
struct Report {
    frames: usize,
    average: Duration,
    slowest: Duration,
}

impl Bench {
    /// Starts measuring with `settings`, among `viewpoints` viewpoints.
    pub(crate) fn new(settings: &Settings, viewpoints: usize) -> Self {
        let left = match &settings.viewpoints {
            Some(chosen) => chosen.iter().copied().filter(|&v| v < viewpoints).collect(),
            None => (0..viewpoints).collect(),
        };
        Self { left, hold: settings.hold, current: None }
    }

    /// Says what to do next, at `now`. When a viewpoint's time is up, logs
    /// its frame times and moves on. `name` names viewpoint `index`.
    pub(crate) fn tick(&mut self, now: Instant, name: impl Fn(usize) -> String) -> Step {
        if let Some(run) = &self.current {
            if now.duration_since(run.started) < WARM_UP + self.hold {
                return Step::Wait;
            }
            let run = self.current.take().expect("just matched");
            match report(&run.draws) {
                Some(Report { frames, average, slowest }) => log::info!(
                    "shadows: bench {}: {:.2} ms a frame, {:.0} fps, slowest {:.2} ms, over {frames} frames",
                    run.name,
                    average.as_secs_f64() * 1e3,
                    1.0 / average.as_secs_f64(),
                    slowest.as_secs_f64() * 1e3,
                ),
                None => log::warn!("shadows: bench {}: too few frames to measure", run.name),
            }
        }
        match self.left.pop_front() {
            Some(index) => {
                self.current =
                    Some(Run { name: format!("{}-{}", index + 1, name(index)), started: now, draws: Vec::new() });
                Step::Jump(index)
            }
            None => Step::Done,
        }
    }

    /// Returns whether a viewpoint is being measured at `now`, past its
    /// warm-up.
    pub(crate) fn is_measuring(&self, now: Instant) -> bool {
        self.current.as_ref().is_some_and(|run| now.duration_since(run.started) >= WARM_UP)
    }

    /// Returns the current viewpoint's name if its time is up at `now`, so the
    /// next [`tick`](Self::tick) reports it and moves on.
    pub(crate) fn finishing(&self, now: Instant) -> Option<String> {
        let run = self.current.as_ref()?;
        (now.duration_since(run.started) >= WARM_UP + self.hold).then(|| run.name.clone())
    }

    /// Notes a draw at `now`, if it's past the current viewpoint's warm-up.
    pub(crate) fn draw(&mut self, now: Instant) {
        if let Some(run) = &mut self.current
            && now.duration_since(run.started) >= WARM_UP
        {
            run.draws.push(now);
        }
    }
}

/// The frame times between `draws`: their average, from the first draw to
/// the last over the frames between, and the slowest, or `None` with fewer
/// than two draws.
fn report(draws: &[Instant]) -> Option<Report> {
    let (first, last) = (draws.first()?, draws.last()?);
    let frames = draws.len().checked_sub(1).filter(|&n| n > 0)?;
    let slowest = draws.windows(2).map(|pair| pair[1].duration_since(pair[0])).max()?;
    Some(Report { frames, average: last.duration_since(*first) / frames as u32, slowest })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bench(viewpoints: usize, hold_secs: u64) -> Bench {
        let settings = Settings {
            viewpoints: None,
            hold: Duration::from_secs(hold_secs),
            framebuffer: FramebufferSizing::default(),
        };
        Bench::new(&settings, viewpoints)
    }

    fn name(index: usize) -> String {
        format!("view{index}")
    }

    /// Each viewpoint is jumped to, held through the warm-up and the hold,
    /// then stepped past; only draws after the warm-up count.
    #[test]
    fn each_viewpoint_is_warmed_up_held_then_stepped_past() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut bench = bench(2, 1);

        assert_eq!(bench.tick(at(0), name), Step::Jump(0));
        bench.draw(at(1000));
        assert!(bench.current.as_ref().is_some_and(|run| run.draws.is_empty()), "a warm-up draw counted");
        for ms in [2000, 2010, 2030] {
            bench.draw(at(ms));
        }
        assert!(!bench.is_measuring(at(1999)) && bench.is_measuring(at(2000)));
        assert_eq!(bench.finishing(at(2999)), None);
        assert_eq!(bench.tick(at(2999), name), Step::Wait);
        assert_eq!(bench.finishing(at(3000)).as_deref(), Some("1-view0"));
        assert_eq!(bench.tick(at(3000), name), Step::Jump(1));
        assert!(!bench.is_measuring(at(3000)), "the next viewpoint isn't warmed up");
        assert_eq!(bench.tick(at(6000), name), Step::Done);
    }

    #[test]
    fn the_report_averages_and_finds_the_slowest_frame() {
        let start = Instant::now();
        let draws: Vec<Instant> = [0, 10, 30, 40].map(|ms| start + Duration::from_millis(ms)).into();
        let report = report(&draws).expect("enough draws");
        assert_eq!(report.frames, 3);
        assert_eq!(report.slowest, Duration::from_millis(20));
        assert_eq!(report.average, Duration::from_millis(40) / 3);
        assert_eq!(super::report(&draws[..1]), None);
    }

    #[test]
    fn sizes_are_width_by_height() {
        assert_eq!(parse_size("3840x2160"), Some((3840, 2160)));
        assert_eq!(parse_size("1920×1080"), Some((1920, 1080)));
        for size in ["0x10", "10x", "4k", "10 by 10", ""] {
            assert_eq!(parse_size(size), None, "{size:?}");
        }
    }
}

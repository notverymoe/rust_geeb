//! The run's stages: what each spawns, and how its jobs are judged.

use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicUsize, Ordering},
};

use crate::gpu::GpuStage;
use geeb::{
    CartCtx,
    jobs::{JobCtx, JobHandle, RecvError, yield_if_due},
    time::{Duration, Instant},
};

/// What a job hands back: a count, such as the bytes it read, or an error's
/// message.
pub(crate) type Outcome = Result<usize, String>;

/// How many files are in `data/batch/`.
const BATCH_FILES: usize = 8;

/// The length of `data/same.txt`.
const SAME_LEN: usize = 4096;

/// How many sub-jobs the chain stage's job awaits, one after another.
const CHAIN_AWAITS: usize = 1000;

/// One step of a loader's work, between yields.
pub(crate) const STEP: Duration = Duration::from_micros(500);

/// Returns the length of `data/batch/<index>.txt`.
const fn batch_len(index: usize) -> usize {
    (index + 1) * 512
}

/// How a stage's jobs are judged.
pub(crate) enum Kind {
    /// Every result is taken, then checked together.
    Collect {
        /// The jobs' handles.
        handles: Vec<JobHandle<Outcome>>,

        /// Each job's result, once taken.
        results: Vec<Option<Outcome>>,

        /// Judges the results and the ticks they took, with a detail for the
        /// log either way.
        check: fn(&[Outcome], u32) -> Result<String, String>,
    },

    /// Every handle is dropped a tick after the spawn, which cancels its job;
    /// the stage passes once every job's future is gone.
    Cancel {
        /// The jobs' handles, until they're dropped.
        handles: Vec<JobHandle<Outcome>>,

        /// When the handles were dropped.
        dropped_at: Option<Instant>,
    },

    /// Compares a busy GPU's frames with and without jobs beside them.
    Gpu(GpuStage),

    /// Busy-loops on a job it just spawned, which hangs.
    #[cfg(feature = "busy-loop")]
    BusyLoop,
}

/// A stage being run.
pub(crate) struct Stage {
    /// What the stage tries, for the log.
    pub(crate) name: &'static str,

    /// How its jobs are judged.
    pub(crate) kind: Kind,

    /// When it started.
    pub(crate) started_at: Instant,

    /// How many ticks it has taken so far.
    pub(crate) ticks: u32,

    /// The longest time between two ticks while it ran: how badly its jobs
    /// held up the main thread, on web.
    pub(crate) worst_gap: Duration,
}

/// The jobs that count themselves, and when the last of them went: the time
/// itself, not the next tick that notices.
#[derive(Default)]
pub(crate) struct LiveJobs {
    /// How many are still live.
    count: AtomicUsize,

    /// When the last one's future was dropped.
    last_gone: Mutex<Option<Instant>>,
}

impl LiveJobs {
    /// Returns how many are still live.
    pub(crate) fn count(&self) -> usize {
        self.count.load(Ordering::Acquire)
    }

    /// Returns when the last one's future was dropped, if any has been.
    pub(crate) fn last_gone(&self) -> Option<Instant> {
        *self.last_gone.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Holds a job's place among the live jobs until the job's future is
/// dropped, finished or cancelled.
struct Live(Arc<LiveJobs>);

impl Live {
    /// Counts a new job in.
    fn new(live: &Arc<LiveJobs>) -> Self {
        live.count.fetch_add(1, Ordering::Relaxed);
        Self(Arc::clone(live))
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        // The time first, so it's set by the time the count shows none left.
        *self.0.last_gone.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
        self.0.count.fetch_sub(1, Ordering::Release);
    }
}

/// Starts stage `index`, or returns `None` once every stage has run. `live`
/// counts the cancelled stage's jobs.
pub(crate) fn start(index: usize, ctx: &CartCtx<'_>, live: &Arc<LiveJobs>) -> Option<Stage> {
    let (name, kind) = match index {
        0 => (
            "many reads at once",
            collect((0..256).map(|i| read(ctx, format!("/data/batch/{}.txt", i % BATCH_FILES))).collect(), check_batch),
        ),
        1 => (
            "the same path read at once",
            collect((0..64).map(|_| read(ctx, "/data/same.txt".to_owned())).collect(), check_same),
        ),
        2 => {
            let missing = (0..16).map(|i| read(ctx, format!("/data/missing/{i}.txt")));
            let invalid = ["/data/../escape.txt", "/nowhere/file.txt", "/data/back\\slash.txt", "/data/c:colon.txt"]
                .map(|path| read(ctx, path.to_owned()));
            ("missing files and invalid paths", collect(missing.chain(invalid).collect(), check_errors))
        }
        3 => {
            let handles = (0..64).map(|i| long_load(ctx, live, i)).collect();
            ("loads dropped mid-way", Kind::Cancel { handles, dropped_at: None })
        }
        4 => ("a chain of awaits in one job", collect(vec![chain(ctx)], check_chain)),
        5 => {
            ("a loader reading what its manifest names", collect((0..16).map(|_| nested(ctx)).collect(), check_nested))
        }
        6 => ("loads that yield between steps", collect((0..64).map(|_| stepped(ctx, 100)).collect(), check_all_ok)),
        7 => ("one 50 ms step without a yield (hitches on web)", collect(vec![unyielding(ctx)], check_all_ok)),
        8 => ("jobs beside a busy GPU", Kind::Gpu(GpuStage::new())),
        #[cfg(feature = "busy-loop")]
        9 => ("busy-looping on a job just spawned (hangs)", Kind::BusyLoop),
        _ => return None,
    };
    Some(Stage { name, kind, started_at: Instant::now(), ticks: 0, worst_gap: Duration::ZERO })
}

/// Returns a stage that takes every handle's result, then checks them.
fn collect(handles: Vec<JobHandle<Outcome>>, check: fn(&[Outcome], u32) -> Result<String, String>) -> Kind {
    let results = handles.iter().map(|_| None).collect();
    Kind::Collect { handles, results, check }
}

/// Spawns a job that reads `path` and hands back its length.
fn read(ctx: &CartCtx<'_>, path: String) -> JobHandle<Outcome> {
    // The read starts here; the job waits for it.
    let read = ctx.files().read_bytes(path);
    ctx.spawn(move |_| async move { read.await.map(|bytes| bytes.len()).map_err(|err| err.to_string()) })
}

/// Spawns a job that reads a file, then works through 400 steps, yielding
/// between them: long enough that it's still going when its handle drops.
fn long_load(ctx: &CartCtx<'_>, live: &Arc<LiveJobs>, index: usize) -> JobHandle<Outcome> {
    let live = Live::new(live);
    let read = ctx.files().read_bytes(format!("/data/batch/{}.txt", index % BATCH_FILES));
    ctx.spawn(move |_| async move {
        let _live = live;
        let len = read.await.map_err(|err| err.to_string())?;
        for _ in 0..400 {
            spin(STEP);
            yield_if_due().await;
        }
        Ok(len.len())
    })
}

/// Spawns a job that awaits many empty sub-jobs, one after another, and
/// counts them. Each has to run and wake it, where `yield_if_due` would
/// finish at once for as long as the job's slice has time.
fn chain(ctx: &CartCtx<'_>) -> JobHandle<Outcome> {
    ctx.spawn(|job| async move {
        let mut awaited = 0;
        for _ in 0..CHAIN_AWAITS {
            awaited += job.spawn(|_| async { 1 }).await;
        }
        Ok(awaited)
    })
}

/// Spawns a job that reads the manifest, then each file it names in turn,
/// as a loader with dependencies would, and hands back the bytes it read.
fn nested(ctx: &CartCtx<'_>) -> JobHandle<Outcome> {
    ctx.spawn(|job| async move {
        let manifest = read_lent(&job, "/data/manifest.txt").await?;
        let manifest = String::from_utf8(manifest).map_err(|err| err.to_string())?;
        let mut total = 0;
        for path in manifest.lines() {
            total += read_lent(&job, path).await?.len();
        }
        Ok(total)
    })
}

/// Reads `path` with the files the job's context lends, holding them only
/// to start the read.
async fn read_lent(job: &JobCtx, path: &str) -> Result<Vec<u8>, String> {
    let read = job.files().read_bytes(path);
    read.await.map_err(|err| err.to_string())
}

/// Keeps the CPU busy for `duration`, as one step of a decode would.
pub(crate) fn spin(duration: Duration) {
    let start = Instant::now();
    while start.elapsed() < duration {
        std::hint::spin_loop();
    }
}

/// Spawns a job that works through `steps` steps, yielding between them.
fn stepped(ctx: &CartCtx<'_>, steps: usize) -> JobHandle<Outcome> {
    ctx.spawn(move |_| async move {
        for _ in 0..steps {
            spin(STEP);
            yield_if_due().await;
        }
        Ok(steps)
    })
}

/// Spawns a job that works for 50 ms in one poll, as a decode that never
/// yields would.
fn unyielding(ctx: &CartCtx<'_>) -> JobHandle<Outcome> {
    ctx.spawn(|_| async {
        spin(Duration::from_millis(50));
        Ok(1)
    })
}

/// Every read gave its file's length.
fn check_batch(results: &[Outcome], _ticks: u32) -> Result<String, String> {
    for (index, result) in results.iter().enumerate() {
        let expected = batch_len(index % BATCH_FILES);
        if result != &Ok(expected) {
            return Err(format!("read {index} gave {result:?}, expected Ok({expected})"));
        }
    }
    Ok(format!("{} reads, each the right length", results.len()))
}

/// Every read of the one path gave the same, right length.
fn check_same(results: &[Outcome], _ticks: u32) -> Result<String, String> {
    match results.iter().find(|result| **result != Ok(SAME_LEN)) {
        Some(result) => Err(format!("a read gave {result:?}, expected Ok({SAME_LEN})")),
        None => Ok(format!("{} reads, all alike", results.len())),
    }
}

/// The 16 missing files weren't found, and the 4 invalid paths were refused.
fn check_errors(results: &[Outcome], _ticks: u32) -> Result<String, String> {
    let (missing, invalid) = results.split_at(16);
    if let Some(result) = missing.iter().find(|result| !matches!(result, Err(err) if err.contains("not found"))) {
        return Err(format!("a missing file gave {result:?}"));
    }
    if let Some(result) = invalid.iter().find(|result| !matches!(result, Err(err) if err.contains("can't be used"))) {
        return Err(format!("an invalid path gave {result:?}"));
    }
    Ok(format!("{} not found and {} refused, each with a clean error", missing.len(), invalid.len()))
}

/// The chain finished in fewer ticks than it has awaits, so it didn't wait a
/// tick for each.
fn check_chain(results: &[Outcome], ticks: u32) -> Result<String, String> {
    if results != [Ok(CHAIN_AWAITS)] {
        return Err(format!("the job gave {results:?}"));
    }
    let detail = format!("{CHAIN_AWAITS} awaits in {ticks} ticks");
    if (ticks as usize) < CHAIN_AWAITS { Ok(detail) } else { Err(detail) }
}

/// Every loader read the manifest's files in full.
fn check_nested(results: &[Outcome], _ticks: u32) -> Result<String, String> {
    let expected: usize = (0..BATCH_FILES).map(batch_len).sum();
    match results.iter().find(|result| **result != Ok(expected)) {
        Some(result) => Err(format!("a loader gave {result:?}, expected Ok({expected})")),
        None => Ok(format!("{} loaders, each reading the {BATCH_FILES} files its manifest names", results.len())),
    }
}

/// Every job finished.
fn check_all_ok(results: &[Outcome], _ticks: u32) -> Result<String, String> {
    match results.iter().find(|result| result.is_err()) {
        Some(result) => Err(format!("a job gave {result:?}")),
        None => Ok(format!("{} jobs finished", results.len())),
    }
}

/// Takes every result that's ready this tick, polling each handle once.
/// Returns whether all are in.
pub(crate) fn collect_ready(
    handles: &mut [JobHandle<Outcome>],
    results: &mut [Option<Outcome>],
    ctx: &CartCtx<'_>,
) -> bool {
    for (handle, result) in handles.iter_mut().zip(results.iter_mut()) {
        if result.is_some() {
            continue;
        }
        match handle.try_recv(ctx.tick()) {
            Ok(outcome) => *result = Some(outcome),
            Err(RecvError::NotReady) => {}
            Err(RecvError::Empty | RecvError::Cancelled) => *result = Some(Err("the handle gave no result".to_owned())),
        }
    }
    results.iter().all(Option::is_some)
}

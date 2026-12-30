//! The files exercise: reads from `/data/`, round trips through `/save/` and
//! NVRAM, and what the last run left, each checked and logged.
//!
//! It starts on the cart's first run and runs beside the script, as jobs.
//! Each `/data/` read is a job of its own; the rest is one job, since each
//! step needs the one before. Their handles are polled once a run, and each
//! job's checks are logged when its result shows.
//!
//! # What it checks
//!
//! 1. **`/data/` reads:** `hello.txt`; `with space #1.txt`, whose name needs
//!    escaping in a URL on web; `HELLO.txt`, a wrong-case read, which is
//!    `NotFound` with the right case as a hint natively, and `NotFound` with
//!    no hint on web, where the server decides; and `missing.txt`, which is
//!    `NotFound`.
//! 2. **Reads of part of a file:** of `hello.txt`, its middle, a range that
//!    runs past its end, one that starts there, and an empty one, each with
//!    the file's length. Part of `missing.txt` is `NotFound`. On web they go
//!    the same whether or not the server takes range requests.
//! 3. **What the last run left:** `/save/run.txt` and NVRAM both hold the
//!    last run's number. The first run finds neither; a later one should
//!    find the same number in both, so both survived the restart or reload.
//! 4. **NVRAM:** this run's number, written and read straight back.
//! 5. **This run's number,** written to `/save/run.txt` for the next run.
//! 6. **A write and a read started together:** `/save/race.txt` written and
//!    read, both started before either is awaited. `/save/` operations
//!    finish in the order they're asked, so the read sees this run's
//!    contents, not the last run's or none.
//! 7. **The round trip:** `/save/round trip/note.txt` written, then read
//!    back once the write has finished, whole and in part. Its directory
//!    doesn't exist until the first write creates it.
//!
//! Each check logs a line starting with `PASS files` or `FAIL files`, and a
//! summary follows once they've all finished.

use std::error::Error;

use geeb::{
    CartCtx,
    files::{Files, FilesError, FilesResult},
    jobs::{JobCtx, JobHandle, RecvError},
};

/// What `/data/hello.txt` holds.
const HELLO: &str = "hello from /data/";

/// What `/data/with space #1.txt` holds.
const SPACED: &str = "a name with a space and a #";

/// Where each run leaves its number for the next.
const RUN_PATH: &str = "/save/run.txt";

/// The file written and read in the same run.
const RACE_PATH: &str = "/save/race.txt";

/// The file written, then read back once written.
const ROUND_TRIP_PATH: &str = "/save/round trip/note.txt";

/// What a finished check found: `Ok` with what it saw if it passed, or `Err`
/// with what went wrong.
type Verdict = Result<String, String>;

/// What a job hands back: each of its checks, named, with its verdict.
type Checks = Vec<(&'static str, Verdict)>;

/// The files exercise's state.
pub(crate) struct FilesExercise {
    /// Whether the jobs have been spawned.
    started: bool,

    /// The jobs whose checks haven't shown yet.
    jobs: Vec<JobHandle<Checks>>,

    /// The number of checks that passed.
    passed: u32,

    /// The number of checks that failed.
    failed: u32,
}

impl FilesExercise {
    /// Creates the exercise, to start on the first poll.
    pub(crate) const fn new() -> Self {
        Self { started: false, jobs: Vec::new(), passed: 0, failed: 0 }
    }

    /// Returns whether every check has finished.
    pub(crate) const fn is_done(&self) -> bool {
        self.started && self.jobs.is_empty()
    }

    /// Moves the exercise on: starts its jobs on the first call, and logs the
    /// checks of each job whose result has shown. Call it on every run.
    pub(crate) fn poll(&mut self, ctx: &CartCtx<'_>) {
        if !self.started {
            self.start(ctx);
            return;
        }
        if self.jobs.is_empty() {
            return;
        }

        let mut finished = Vec::new();
        self.jobs.retain_mut(|job| match job.try_recv(ctx.tick()) {
            Ok(checks) => {
                finished.extend(checks);
                false
            }
            Err(RecvError::NotReady) => true,
            Err(RecvError::Empty | RecvError::Cancelled) => {
                finished.push(("a job", Err("it gave no result".to_owned())));
                false
            }
        });
        for (name, verdict) in finished {
            self.record(name, verdict);
        }

        if self.jobs.is_empty() {
            log::info!("files done: {} passed, {} failed", self.passed, self.failed);
        }
    }
}

impl FilesExercise {
    /// Spawns the `/data/` reads, one job each, and the job that checks what
    /// the last run left and then makes this run's writes.
    fn start(&mut self, ctx: &CartCtx<'_>) {
        log::info!("files: starting");
        self.started = true;
        self.jobs = vec![
            ctx.spawn(|job| async move {
                let read = job.files().read_string("/data/hello.txt");
                vec![("/data/ read", expect_contents(read, HELLO).await)]
            }),
            ctx.spawn(|job| async move {
                let read = job.files().read_string("/data/with space #1.txt");
                vec![("/data/ read of a name with a space and a #", expect_contents(read, SPACED).await)]
            }),
            ctx.spawn(|job| async move {
                let read = job.files().read_bytes("/data/HELLO.txt");
                vec![("/data/ wrong-case read", expect_case_hint(read).await)]
            }),
            ctx.spawn(|job| async move {
                let read = job.files().read_bytes("/data/missing.txt");
                vec![("/data/ missing file", expect_not_found(read).await)]
            }),
            ctx.spawn(|job| async move {
                let ranges = expect_ranges(&job.files(), "/data/hello.txt");
                let missing = job.files().read_range("/data/missing.txt", 0..4);
                vec![
                    ("/data/ reads of part of a file", ranges.await),
                    ("/data/ read of part of a missing file", expect_not_found(missing).await),
                ]
            }),
            ctx.spawn(saves),
        ];
    }

    /// Logs a finished check, and counts it.
    fn record(&mut self, name: &str, verdict: Verdict) {
        match verdict {
            Ok(saw) => {
                self.passed += 1;
                log::info!("PASS files {name}: {saw}");
            }
            Err(problem) => {
                self.failed += 1;
                log::info!("FAIL files {name}: {problem}");
            }
        }
    }
}

/// Checks what the last run left, then makes this run's writes, each step
/// after the one before: NVRAM, this run's number, the write and read started
/// together, and the round trip.
async fn saves(job: JobCtx) -> Checks {
    let mut checks = Checks::new();

    let nvram = job.files().read_nvram_string().map_err(|error| describe(&error));
    let read = job.files().read_string(RUN_PATH);
    let save = match read.await {
        Ok(text) => Ok(Some(text)),
        Err(FilesError::NotFound { .. }) => Ok(None),
        Err(error) => Err(describe(&error)),
    };
    let verdict = match (&save, &nvram) {
        (Ok(None), Ok(None)) => Ok("nothing saved yet, so this is the first run".to_owned()),
        (Ok(Some(save)), Ok(Some(nvram))) if save == nvram => {
            Ok(format!("run {save} left its number in both /save/ and NVRAM"))
        }
        (save, nvram) => Err(format!("/save/ holds {save:?}, NVRAM holds {nvram:?}")),
    };
    checks.push(("what the last run left", verdict));

    let last = save.ok().flatten().or_else(|| nvram.ok().flatten());
    let run = last.and_then(|last| last.trim().parse::<u32>().ok()).unwrap_or(0) + 1;
    log::info!("files: this is run {run}");

    let number = run.to_string();
    let verdict = match job.files().write_nvram(&number) {
        Ok(()) => match job.files().read_nvram_string() {
            Ok(Some(read)) if read == number => Ok(format!("wrote and read back {number:?}")),
            other => Err(format!("wrote {number:?}, read back {other:?}")),
        },
        Err(error) => Err(format!("the write failed: {}", describe(&error))),
    };
    checks.push(("NVRAM round trip", verdict));

    let write = job.files().write_bytes(RUN_PATH, number);
    checks.push(("/save/ write of this run's number", expect_written(write).await));

    // Both are queued here, one after the other, before either is awaited.
    let contents = format!("written and read in the same run by run {run}");
    let write = job.files().write_bytes(RACE_PATH, contents.clone());
    let read = job.files().read_string(RACE_PATH);
    let verdict = match write.await {
        Ok(()) => expect_contents(read, &contents).await,
        Err(error) => Err(format!("the write failed: {}", describe(&error))),
    };
    checks.push(("/save/ write and read started together", verdict));

    let contents = format!("round trip by run {run}");
    let write = job.files().write_bytes(ROUND_TRIP_PATH, contents.clone());
    let verdict = match write.await {
        Ok(()) => {
            let read = job.files().read_string(ROUND_TRIP_PATH);
            expect_contents(read, &contents).await
        }
        Err(error) => Err(format!("the write failed: {}", describe(&error))),
    };
    checks.push(("/save/ round trip", verdict));
    let ranges = expect_ranges(&job.files(), ROUND_TRIP_PATH);
    checks.push(("/save/ reads of part of a file", ranges.await));

    checks
}

/// Passes if `read` gives `expected`, ignoring trailing whitespace, so a
/// data file's final newline doesn't matter.
async fn expect_contents(read: impl Future<Output = FilesResult<String>>, expected: &str) -> Verdict {
    match read.await {
        Ok(text) if text.trim_end() == expected => Ok(format!("read {expected:?}")),
        Ok(text) => Err(format!("read {text:?}, expected {expected:?}")),
        Err(error) => Err(describe(&error)),
    }
}

/// Passes if reads of parts of the file at `path`, which is at least 10 bytes
/// long and under 1000, give those parts of what reading it whole does.
///
/// Every read starts here, so the future doesn't hold `files`.
fn expect_ranges(files: &Files, path: &'static str) -> impl Future<Output = Verdict> + Send + 'static {
    let whole = files.read_bytes(path);
    let ranges = [0..5, 6..10, 6..2000, 1000..2000, 3..3];
    let reads = ranges.map(|range| (range.clone(), files.read_range(path, range)));
    async move {
        let whole = whole.await.map_err(|error| describe(&error))?;
        for (range, read) in reads {
            let read = read.await.map_err(|error| format!("{range:?}: {}", describe(&error)))?;
            let [start, end] = [range.start, range.end].map(|at| (at as usize).min(whole.len()));
            if read.bytes != whole[start..end] || read.file_length != whole.len() as u64 {
                return Err(format!("{range:?} of {} bytes gave {read:?}", whole.len()));
            }
        }
        Ok(format!("each part of its {} bytes was right", whole.len()))
    }
}

/// Passes if `read` is `NotFound`.
async fn expect_not_found<T>(read: impl Future<Output = FilesResult<T>>) -> Verdict {
    match read.await {
        Err(error @ FilesError::NotFound { .. }) => Ok(format!("NotFound: {error}")),
        Ok(_) => Err("read a file that shouldn't exist".to_owned()),
        Err(error) => Err(describe(&error)),
    }
}

/// Passes if `read`, of `/data/HELLO.txt`, is `NotFound` with the right case
/// as a hint natively, or with no hint on web, where nothing checks case.
async fn expect_case_hint<T>(read: impl Future<Output = FilesResult<T>>) -> Verdict {
    let expected = (!cfg!(target_family = "wasm")).then_some("/data/hello.txt");
    match read.await {
        Err(FilesError::NotFound { hint, .. }) => {
            let hint = hint.map(|hint| format!("/{}", hint.as_str().trim_start_matches('/')));
            if hint.as_deref() == expected {
                Ok(format!("NotFound, with hint {hint:?}"))
            } else {
                Err(format!("NotFound, with hint {hint:?} where {expected:?} was expected"))
            }
        }
        Ok(_) => Err("read a file whose name differs in case".to_owned()),
        Err(error) => Err(describe(&error)),
    }
}

/// Passes if `write` succeeds.
async fn expect_written(write: impl Future<Output = FilesResult<()>>) -> Verdict {
    write.await.map(|()| "written".to_owned()).map_err(|error| describe(&error))
}

/// Returns `error`'s message followed by its sources', so a `Failed` shows
/// what the platform reported.
fn describe(error: &dyn Error) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(next) = source {
        message.push_str(": ");
        message.push_str(&next.to_string());
        source = next.source();
    }
    message
}

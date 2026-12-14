//! The files exercise: reads from `/data/`, round trips through `/save/` and
//! NVRAM, and what the last run left, each checked and logged.
//!
//! It starts on the cart's first run and runs beside the script. Each
//! operation is started in one run and polled in every run after, with
//! [`poll_once`], until it finishes.
//!
//! # What it checks
//!
//! 1. **`/data/` reads:** `hello.txt`; `with space #1.txt`, whose name needs
//!    escaping in a URL on web; `HELLO.txt`, a wrong-case read, which is
//!    `NotFound` with the right case as a hint natively, and `NotFound` with
//!    no hint on web, where the server decides; and `missing.txt`, which is
//!    `NotFound`.
//! 2. **What the last run left:** `/save/run.txt` and NVRAM both hold the
//!    last run's number. The first run finds neither; a later one should
//!    find the same number in both, so both survived the restart or reload.
//! 3. **NVRAM:** this run's number, written and read straight back.
//! 4. **The round trip:** `/save/round trip/note.txt` written, then read
//!    back once the write has finished. Its directory doesn't exist until
//!    the first write creates it.
//! 5. **A write and a read started together:** `/save/race.txt` written and
//!    read in the same run. `/save/` operations finish in the order they're
//!    asked, so the read sees this run's contents, not the last run's or
//!    none.
//!
//! Each check logs a line starting with `PASS files` or `FAIL files`, and a
//! summary follows once they've all finished.

use std::{error::Error, pin::Pin};

use geeb::files::{Files, FilesError, FilesResult, poll_once};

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

/// A file operation in progress.
type Op<T> = Pin<Box<dyn Future<Output = FilesResult<T>> + Send>>;

/// A check in progress.
struct Check {
    /// What it checks, for the log.
    name: &'static str,

    /// The operation, and the test of its result.
    future: Pin<Box<dyn Future<Output = Verdict> + Send>>,
}

/// The files exercise's state.
pub(crate) struct FilesExercise {
    /// Where the exercise is.
    stage: Stage,

    /// The checks in progress, in the order they started.
    checks: Vec<Check>,

    /// The number of checks that passed.
    passed: u32,

    /// The number of checks that failed.
    failed: u32,
}

/// Where the exercise is. The stages are the operations that have to finish
/// before the next ones can start.
enum Stage {
    /// Not started yet: the first poll starts it.
    NotStarted,

    /// Reading the last run's number from `/save/`.
    Previous {
        /// The read.
        read: Op<String>,

        /// NVRAM, read when the exercise started, or why it couldn't be.
        nvram: Result<Option<String>, String>,
    },

    /// Writing the round trip's file, to read it back once written.
    RoundTrip {
        /// The write.
        write: Op<()>,

        /// What it writes.
        contents: String,
    },

    /// Waiting for the remaining checks.
    Finishing,

    /// Every check has finished, and the summary is logged.
    Done,
}

impl FilesExercise {
    /// Creates the exercise, to start on the first poll.
    pub(crate) const fn new() -> Self {
        Self { stage: Stage::NotStarted, checks: Vec::new(), passed: 0, failed: 0 }
    }

    /// Returns whether every check has finished.
    pub(crate) const fn is_done(&self) -> bool {
        matches!(self.stage, Stage::Done)
    }

    /// Moves the exercise on: starts what the finished operations allow,
    /// and logs each check that finishes. Call it on every run.
    pub(crate) fn poll(&mut self, files: &Files) {
        self.stage = match std::mem::replace(&mut self.stage, Stage::Done) {
            Stage::NotStarted => self.start(files),
            Stage::Previous { mut read, nvram } => match poll_once(read.as_mut()) {
                Some(save) => self.write(files, save, nvram),
                None => Stage::Previous { read, nvram },
            },
            Stage::RoundTrip { mut write, contents } => match poll_once(write.as_mut()) {
                Some(Ok(())) => {
                    self.add("/save/ round trip", expect_contents(files.read_string(ROUND_TRIP_PATH), contents));
                    Stage::Finishing
                }
                Some(Err(error)) => {
                    self.record("/save/ round trip", Err(format!("the write failed: {}", describe(&error))));
                    Stage::Finishing
                }
                None => Stage::RoundTrip { write, contents },
            },
            stage => stage,
        };

        let mut finished = Vec::new();
        self.checks.retain_mut(|check| match poll_once(check.future.as_mut()) {
            Some(verdict) => {
                finished.push((check.name, verdict));
                false
            }
            None => true,
        });
        for (name, verdict) in finished {
            self.record(name, verdict);
        }

        if matches!(self.stage, Stage::Finishing) && self.checks.is_empty() {
            log::info!("files done: {} passed, {} failed", self.passed, self.failed);
            self.stage = Stage::Done;
        }
    }
}

impl FilesExercise {
    /// Starts the `/data/` reads, reads NVRAM, and starts reading the last
    /// run's number from `/save/`.
    fn start(&mut self, files: &Files) -> Stage {
        log::info!("files: starting");
        self.add("/data/ read", expect_contents(files.read_string("/data/hello.txt"), HELLO.to_owned()));
        self.add(
            "/data/ read of a name with a space and a #",
            expect_contents(files.read_string("/data/with space #1.txt"), SPACED.to_owned()),
        );
        self.add("/data/ wrong-case read", expect_case_hint(files.read_bytes("/data/HELLO.txt")));
        self.add("/data/ missing file", expect_not_found(files.read_bytes("/data/missing.txt")));

        let nvram = files.read_nvram_string().map_err(|error| describe(&error));
        Stage::Previous { read: Box::pin(files.read_string(RUN_PATH)), nvram }
    }

    /// Checks what the last run left, then starts this run's writes: NVRAM,
    /// this run's number, the write and read started together, and the
    /// round trip's write.
    fn write(&mut self, files: &Files, save: FilesResult<String>, nvram: Result<Option<String>, String>) -> Stage {
        let save = match save {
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
        self.record("what the last run left", verdict);

        let last = save.ok().flatten().or_else(|| nvram.ok().flatten());
        let run = last.and_then(|last| last.trim().parse::<u32>().ok()).unwrap_or(0) + 1;
        log::info!("files: this is run {run}");

        let number = run.to_string();
        let verdict = match files.write_nvram(&number) {
            Ok(()) => match files.read_nvram_string() {
                Ok(Some(read)) if read == number => Ok(format!("wrote and read back {number:?}")),
                other => Err(format!("wrote {number:?}, read back {other:?}")),
            },
            Err(error) => Err(format!("the write failed: {}", describe(&error))),
        };
        self.record("NVRAM round trip", verdict);

        self.add("/save/ write of this run's number", expect_written(files.write_bytes(RUN_PATH, number)));

        // Both are queued here, one after the other, before either is
        // polled.
        let contents = format!("written and read in the same run by run {run}");
        let write = files.write_bytes(RACE_PATH, contents.clone());
        let read = files.read_string(RACE_PATH);
        self.add("/save/ write and read started together", async move {
            if let Err(error) = write.await {
                return Err(format!("the write failed: {}", describe(&error)));
            }
            expect_contents(read, contents).await
        });

        let contents = format!("round trip by run {run}");
        Stage::RoundTrip { write: Box::pin(files.write_bytes(ROUND_TRIP_PATH, contents.clone())), contents }
    }

    /// Adds a check, to be polled from now on.
    fn add(&mut self, name: &'static str, future: impl Future<Output = Verdict> + Send + 'static) {
        self.checks.push(Check { name, future: Box::pin(future) });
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

/// Passes if `read` gives `expected`, ignoring trailing whitespace, so a
/// data file's final newline doesn't matter.
async fn expect_contents(read: impl Future<Output = FilesResult<String>>, expected: String) -> Verdict {
    match read.await {
        Ok(text) if text.trim_end() == expected => Ok(format!("read {expected:?}")),
        Ok(text) => Err(format!("read {text:?}, expected {expected:?}")),
        Err(error) => Err(describe(&error)),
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

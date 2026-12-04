//! The input script: raw input events fed in at set game times, so a run can
//! drive a cart without anyone at the machine.
//!
//! `GEEB_INPUT_SCRIPT` names a RON file, read once at startup, natively only.
//! It holds `events`, a list of pairs of a game time in seconds and a raw
//! [`BackendEvent`] written as its variants are named, such as
//! `(0.5, Keyboard(Input(source: KeyW, state: 1.0)))`; and optionally
//! `exit_at`, a game time in seconds at which GEEB exits. Events are sorted
//! by time, keeping the file's order for equal times.
//!
//! Game time is the sum of every tick's `dt` so far, so each event is fed
//! just before the first tick that starts at or after its time. With
//! `GEEB_FIXED_HZ` set, that's the same tick on every run.
//!
//! Once a script is loaded, the input manager takes events from it alone:
//! the real devices, the window's focus and the pointer grab are all
//! ignored, and the real pointer is never grabbed. A script that wants input
//! to reach the cart starts with `Focus(true)` and `Mouse(Grab(true))`.

use std::collections::VecDeque;

use geeb_core_input::{InputManager, backend::BackendEvent};
use winit::event_loop::ActiveEventLoop;

use crate::{Cart, runtime::Runtime, time::Duration};

/// A loaded input script: the events not yet fed, and when to exit.
pub(crate) struct InputScript {
    /// Events not yet fed, in time order, each with the game time it's due.
    events: VecDeque<(Duration, BackendEvent)>,

    /// The game time to exit at, until the exit is taken.
    exit_at: Option<Duration>,
}

impl InputScript {
    /// Feeds `manager` every event due by `game_time`, in order.
    fn feed(&mut self, game_time: Duration, manager: &mut InputManager) {
        while let Some((at, _)) = self.events.front()
            && *at <= game_time
        {
            if let Some((_, event)) = self.events.pop_front() {
                manager.on_script_event(event);
            }
        }
    }

    /// Returns whether the exit is due by `game_time`, once only.
    fn take_exit(&mut self, game_time: Duration) -> bool {
        let due = self.exit_at.is_some_and(|at| at <= game_time);
        if due {
            self.exit_at = None;
        }
        due
    }
}

impl<T: Cart + 'static> Runtime<T> {
    /// Feeds the input script's events due by the game time so far, and
    /// exits once the script's exit is due. Called before each run's input
    /// is processed.
    pub(crate) fn run_scripted_input(&mut self, event_loop: &dyn ActiveEventLoop) {
        let Some(script) = &mut self.script else { return };
        let game_time = self.cart.game_time();
        script.feed(game_time, &mut self.input_manager);
        if script.take_exit(game_time) {
            log::info!("The input script exits at {game_time:?} of game time");
            event_loop.exit();
        }
    }
}

#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
pub(crate) use file::requested_input_script;

/// Reading the script's file.
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
mod file {
    use std::collections::VecDeque;

    use geeb_core_input::backend::BackendEvent;
    use ron::{Options, error::SpannedError, extensions::Extensions};
    use serde::Deserialize;

    use super::InputScript;
    use crate::time::Duration;

    /// The environment variable naming the script's file.
    const SOURCE: &str = "GEEB_INPUT_SCRIPT";

    /// The script as written in its file.
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ScriptFile {
        /// Each event, with its game time in seconds.
        events: Vec<(f64, BackendEvent)>,

        /// The game time in seconds to exit at, if any.
        #[serde(default)]
        exit_at: Option<f64>,
    }

    /// Why the input script couldn't be loaded.
    #[derive(Debug, thiserror::Error)]
    pub(crate) enum ScriptError {
        /// The file couldn't be read.
        #[error("could not read the input script {path}")]
        Read {
            /// The path, as `GEEB_INPUT_SCRIPT` gave it.
            path: String,
            /// What went wrong.
            #[source]
            source: std::io::Error,
        },

        /// The file isn't a valid script.
        #[error("the input script isn't valid")]
        Syntax(#[from] SpannedError),

        /// A time isn't a non-negative, finite number of seconds.
        #[error("the input script's time {0} isn't a non-negative, finite number of seconds")]
        Time(f64),
    }

    /// Loads the script `GEEB_INPUT_SCRIPT` names, or returns `None` if it
    /// isn't set.
    ///
    /// # Errors
    ///
    /// Returns an error if the file can't be read or isn't a valid script.
    pub(crate) fn requested_input_script() -> Result<Option<InputScript>, ScriptError> {
        let Some(path) = std::env::var_os(SOURCE) else {
            return Ok(None);
        };
        let path = path.to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&path).map_err(|source| ScriptError::Read { path: path.clone(), source })?;
        let script = parse(&text)?;
        log::info!(
            "Input script {path}: {} events, exiting at {:?}; real input is ignored",
            script.events.len(),
            script.exit_at
        );
        Ok(Some(script))
    }

    /// Parses a script's text, with RON's implicit `Some` on, so `exit_at`
    /// takes a bare number.
    pub(super) fn parse(text: &str) -> Result<InputScript, ScriptError> {
        let file: ScriptFile = Options::default().with_default_extension(Extensions::IMPLICIT_SOME).from_str(text)?;
        let seconds = |at: f64| Duration::try_from_secs_f64(at).map_err(|_| ScriptError::Time(at));

        let mut events = file
            .events
            .into_iter()
            .map(|(at, event)| Ok((seconds(at)?, event)))
            .collect::<Result<Vec<_>, ScriptError>>()?;
        // A stable sort, so events at the same time keep the file's order.
        events.sort_by_key(|(at, _)| *at);

        Ok(InputScript { events: VecDeque::from(events), exit_at: file.exit_at.map(seconds).transpose()? })
    }
}

/// Without files on web, no script is ever requested.
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
#[expect(clippy::unnecessary_wraps, reason = "matches the native version, which can fail")]
pub(crate) const fn requested_input_script() -> Result<Option<InputScript>, std::convert::Infallible> {
    Ok(None)
}

#[cfg(test)]
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
mod tests {
    use geeb_core_input::backend::{BackendEvent, KeyboardEvent, MouseEvent};

    use super::{
        file::{ScriptError, parse},
        *,
    };

    /// A script's events, unpacked for comparison as time and a short
    /// description, since the raw event types don't implement `PartialEq`.
    fn timeline(script: &InputScript) -> Vec<(Duration, String)> {
        script.events.iter().map(|(at, event)| (*at, describe(event))).collect()
    }

    fn describe(event: &BackendEvent) -> String {
        match event {
            BackendEvent::Focus(focus) => format!("focus {focus}"),
            BackendEvent::Mouse(MouseEvent::Grab(held)) => format!("grab {held}"),
            BackendEvent::Keyboard(KeyboardEvent::Input { source, state }) => format!("{source:?} {state}"),
            other => format!("{other:?}"),
        }
    }

    const fn secs(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    #[test]
    fn a_script_reads_every_kind_of_event() {
        let script = parse(
            "(
                events: [
                    (0.0, Focus(true)),
                    (0.0, Mouse(Grab(true))),
                    (0.5, Keyboard(Input(source: KeyW, state: 1.0))),
                    (0.5, Gamepad(Input(device: (0), source: ActionSouth, state: 1.0))),
                    (0.75, Mouse(Input(source: MoveX, state: -12.5))),
                    (1.0, Gamepad(Connected((1), (name: Some(\"Pad\"), vendor: None, product: Some(4))))),
                ],
                exit_at: 2.5,
            )",
        )
        .expect("a valid script");
        assert_eq!(script.events.len(), 6);
        assert_eq!(script.exit_at, Some(secs(2500)), "a bare number, through implicit Some");
    }

    #[test]
    fn events_are_sorted_by_time_keeping_the_order_of_equal_times() {
        let script = parse(
            "(events: [
                (1.0, Keyboard(Input(source: KeyA, state: 1.0))),
                (0.0, Focus(true)),
                (1.0, Keyboard(Input(source: KeyB, state: 1.0))),
                (0.0, Mouse(Grab(true))),
            ])",
        )
        .expect("a valid script");
        assert_eq!(
            timeline(&script),
            [
                (secs(0), "focus true".to_owned()),
                (secs(0), "grab true".to_owned()),
                (secs(1000), "KeyA 1".to_owned()),
                (secs(1000), "KeyB 1".to_owned()),
            ],
        );
        assert_eq!(script.exit_at, None, "exit_at is optional");
    }

    #[test]
    fn bad_times_and_unknown_fields_are_rejected() {
        assert!(matches!(parse("(events: [(-1.0, Focus(true))])"), Err(ScriptError::Time(_))));
        assert!(matches!(parse("(events: [], exit_at: -0.5)"), Err(ScriptError::Time(_))));
        assert!(matches!(parse("(events: [], exit: 1.0)"), Err(ScriptError::Syntax(_))));
        assert!(parse("(events: [(0.0, Keyboard(Input(source: NoSuchKey, state: 1.0)))])").is_err());
    }

    #[test]
    fn events_are_fed_once_their_time_is_reached() {
        let mut script = parse(
            "(events: [
                (0.0, Focus(true)),
                (0.0, Mouse(Grab(true))),
                (0.5, Keyboard(Input(source: Space, state: 1.0))),
            ])",
        )
        .expect("a valid script");
        let mut manager = InputManager::default();
        manager.mark_ready();
        manager.start_script();

        script.feed(secs(0), &mut manager);
        manager.process();
        assert!(manager.has_focus(), "the events at zero, before the first tick");
        assert_eq!(script.events.len(), 1, "the key isn't due yet");

        script.feed(secs(499), &mut manager);
        assert_eq!(script.events.len(), 1, "still not due");
        script.feed(secs(500), &mut manager);
        assert!(script.events.is_empty(), "due exactly at its time");
    }

    #[test]
    fn the_exit_is_taken_once() {
        let mut script = parse("(events: [], exit_at: 1.0)").expect("a valid script");
        assert!(!script.take_exit(secs(999)));
        assert!(script.take_exit(secs(1000)));
        assert!(!script.take_exit(secs(2000)), "already taken");
    }
}

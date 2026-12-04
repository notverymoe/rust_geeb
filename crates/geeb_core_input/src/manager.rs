use std::time::Duration;

use glam::DVec2;

use crate::{
    Controller, ModularMode,
    backend::{BackendEvent, GamepadEvent, MouseEvent},
    mapping::PlayerMapping,
};

/// Receives every raw event, from every backend, and feeds each player's
/// mapping.
///
/// The runtime hands events over as they arrive: the window's keyboard,
/// mouse and focus events from its event handlers, and the pad backend's
/// when it polls, just before each run and before each focus change. They
/// are applied in that order, to every player. Each tick, every player's
/// [`Controller`] is built from what they've applied.
#[derive(Debug)]
pub struct InputManager {
    /// Whether the cart has been initialized, so input is accepted.
    ready: bool,

    /// The window's focus, as of the last focus event processed. Presses
    /// want the grab only while it's set.
    window_focused: bool,

    /// Whether the pointer is grabbed, as of the last grab event processed.
    /// The game is focused only while both are set.
    has_grab: bool,

    /// Events received since the last [`process`](Self::process), in
    /// arrival order.
    pending: Vec<BackendEvent>,

    /// Each player's mapping. There's one, taking every device, until
    /// device-to-player assignment is settled.
    players: Vec<PlayerMapping>,

    /// Whether a script drives input, so the real backends' events are
    /// dropped.
    #[cfg(feature = "diagnostics")]
    scripted: bool,

    /// Every event processed since the last [`integrate`](Self::integrate),
    /// in order.
    #[cfg(feature = "diagnostics")]
    raw_since_tick: Vec<BackendEvent>,

    /// Every event the last [`integrate`](Self::integrate) covered, in order,
    /// as [`raw_events`](Self::raw_events) returns them.
    #[cfg(feature = "diagnostics")]
    raw_for_tick: Vec<BackendEvent>,
}

impl Default for InputManager {
    fn default() -> Self {
        Self {
            ready: false,
            window_focused: false,
            has_grab: false,
            pending: Vec::default(),
            players: vec![PlayerMapping::with_default_layout()],
            #[cfg(feature = "diagnostics")]
            scripted: false,
            #[cfg(feature = "diagnostics")]
            raw_since_tick: Vec::new(),
            #[cfg(feature = "diagnostics")]
            raw_for_tick: Vec::new(),
        }
    }
}

impl InputManager {
    /// Starts accepting input, once the cart has been initialized. Until
    /// then, [`on_event`](Self::on_event) drops input.
    pub const fn mark_ready(&mut self) {
        self.ready = true;
    }

    pub fn set_stick_mode(&mut self, mode: ModularMode, player: usize) {
        if let Some(mapping) = self.players.get_mut(player) {
            mapping.request_mode(mode);
        } else {
            log::warn!("Attempt to set stick mode for player that doesn't exist: {player}");
        }
    }

    /// Queues one raw event for the next [`process`](Self::process).
    ///
    /// Before [`mark_ready`](Self::mark_ready), input is dropped, but focus
    /// changes and pad connections and disconnections are queued: the
    /// mappings start unfocused, and the pad backend reports the pads present
    /// at startup as connections.
    ///
    /// Once a script drives input, every event from here is dropped.
    pub fn on_event(&mut self, event: BackendEvent) {
        #[cfg(feature = "diagnostics")]
        if self.scripted {
            return;
        }
        self.queue(event);
    }

    /// Hands input over to a script for good: from now on, only
    /// [`on_script_event`](Self::on_script_event) queues events.
    #[cfg(feature = "diagnostics")]
    pub const fn start_script(&mut self) {
        self.scripted = true;
    }

    /// Returns whether a script drives input.
    #[cfg(feature = "diagnostics")]
    #[must_use]
    pub const fn is_scripted(&self) -> bool {
        self.scripted
    }

    /// Queues one scripted event, as [`on_event`](Self::on_event) queues a
    /// real one, before ready included.
    #[cfg(feature = "diagnostics")]
    pub fn on_script_event(&mut self, event: BackendEvent) {
        self.queue(event);
    }

    /// Queues `event`, unless it's input arriving before ready.
    fn queue(&mut self, event: BackendEvent) {
        let is_important = matches!(
            event,
            BackendEvent::Focus(_)
                | BackendEvent::Mouse(MouseEvent::Grab(_))
                | BackendEvent::Gamepad(GamepadEvent::Connected(_, _) | GamepadEvent::Disconnected(_))
        );

        if is_important || self.ready {
            self.pending.push(event);
        }
    }

    /// Processes every queued event in arrival order, leaving the queue
    /// empty.
    pub fn process(&mut self) -> bool {
        let mut wants_grab = false;
        for event in self.pending.drain(..) {
            let had_focus = self.window_focused && self.has_grab;

            if let BackendEvent::Focus(focus) = &event {
                self.window_focused = *focus;
            }

            if let BackendEvent::Mouse(MouseEvent::Grab(grabbed)) = &event {
                self.has_grab = *grabbed;
            }

            let now_focus = self.window_focused && self.has_grab;
            if had_focus != now_focus {
                for player in &mut self.players {
                    player.set_focus(now_focus);
                }
            }

            // Mask on focus so we ignore background grabs
            wants_grab |= self.window_focused && event.wants_grab();
            for player in &mut self.players {
                player.on_event(&event);
            }

            #[cfg(feature = "diagnostics")]
            self.raw_since_tick.push(event);
        }
        // We mask on focus one last time, incase we lost it at the end
        self.window_focused && wants_grab
    }

    /// Builds every player's [`Controller`] for a tick of `dt`, on a
    /// framebuffer `framebuffer` pixels in size. Events not yet
    /// [`process`](Self::process)ed aren't included.
    pub fn integrate(&mut self, dt: Duration, framebuffer: DVec2) {
        for player in &mut self.players {
            player.integrate(dt, framebuffer);
        }

        #[cfg(feature = "diagnostics")]
        {
            std::mem::swap(&mut self.raw_for_tick, &mut self.raw_since_tick);
            self.raw_since_tick.clear();
        }
    }

    /// Returns every raw event processed between the last two
    /// [`integrate`](Self::integrate)s, in arrival order, for debug controls
    /// that use keys outside the player's layout.
    ///
    /// These are the events as received, before any binding or focus: input
    /// from before ready and, while scripted, the real backends' events are
    /// the only ones left out.
    #[cfg(feature = "diagnostics")]
    #[must_use]
    pub fn raw_events(&self) -> &[BackendEvent] {
        &self.raw_for_tick
    }

    /// Returns the game's focus: the window focused and the pointer grabbed,
    /// as of the last events processed.
    #[must_use]
    pub const fn has_focus(&self) -> bool {
        self.window_focused && self.has_grab
    }

    /// Returns player `index`'s controller as of the last
    /// [`integrate`](Self::integrate), or `None` if there's no such player.
    #[must_use]
    pub fn controller_for(&self, index: usize) -> Option<&Controller> {
        self.players.get(index).map(PlayerMapping::controller)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Digital, Modular,
        backend::{GamepadId, GamepadInput, KeyboardInput, MouseInput, PadModel},
    };
    use glam::Vec2;

    /// One tick of a 60 Hz game.
    const TICK: Duration = Duration::from_micros(16_667);

    /// A small framebuffer, as a low-resolution cart would use.
    const FRAMEBUFFER: DVec2 = DVec2::new(320.0, 240.0);

    /// Space pressed (`true`) or released (`false`), the face's south on
    /// the default layout.
    const fn space(down: bool) -> BackendEvent {
        BackendEvent::keyboard_input_key(KeyboardInput::Space, down)
    }

    /// Pad 0's south button pressed (`true`) or released (`false`), also the
    /// face's south, and a press that wants the grab.
    const fn pad_south(down: bool) -> BackendEvent {
        BackendEvent::gamepad_input_key(GamepadInput::ActionSouth, down, GamepadId::new(0))
    }

    /// Pad 0's right stick's x at `value`.
    const fn right_stick_x(value: f64) -> BackendEvent {
        BackendEvent::gamepad_input(GamepadInput::RightStickX, value, GamepadId::new(0))
    }

    /// Mouse motion of `x` across.
    const fn mouse_x(x: f64) -> BackendEvent {
        BackendEvent::mouse_input(MouseInput::MoveX, x)
    }

    /// The grab gained (`true`) or lost (`false`).
    const fn grab(held: bool) -> BackendEvent {
        BackendEvent::Mouse(MouseEvent::Grab(held))
    }

    fn pad_connected(id: u32) -> BackendEvent {
        BackendEvent::gamepad_connect(PadModel { name: None, vendor: None, product: None }, GamepadId::new(id))
    }

    /// Queues the window's focus and the grab, so the game is focused from
    /// the next [`process`](InputManager::process).
    fn focus_and_grab(manager: &mut InputManager) {
        manager.on_event(BackendEvent::Focus(true));
        manager.on_event(grab(true));
    }

    /// A ready manager whose game is focused, with nothing yet processed.
    fn focused() -> InputManager {
        let mut manager = InputManager::default();
        manager.mark_ready();
        focus_and_grab(&mut manager);
        manager
    }

    /// Processes and integrates, then returns player `index`'s face south.
    fn tick(manager: &mut InputManager, index: usize) -> Digital {
        manager.process();
        manager.integrate(TICK, FRAMEBUFFER);
        manager.controller_for(index).expect("a player").face.south
    }

    /// Processes and integrates, then returns player 0's right analog.
    fn tick_right_analog(manager: &mut InputManager) -> Modular {
        manager.process();
        manager.integrate(TICK, FRAMEBUFFER);
        manager.controller_for(0).expect("a player").r_analog
    }

    #[test]
    fn before_ready_only_focus_the_grab_and_connections_are_kept() {
        let mut manager = InputManager::default();
        focus_and_grab(&mut manager);
        manager.on_event(pad_connected(0));
        manager.on_event(BackendEvent::gamepad_disconnect(GamepadId::new(0)));
        manager.on_event(space(true));
        assert_eq!(manager.pending.len(), 4, "the key press is dropped");

        assert_eq!(tick(&mut manager, 0), Digital::default());
        assert!(manager.has_focus(), "focus and the grab from before ready still count");

        manager.mark_ready();
        manager.on_event(space(true));
        assert_eq!(tick(&mut manager, 0), Digital { down: true, presses: 1, releases: 0 });
    }

    #[test]
    fn the_game_is_focused_only_with_both_the_window_and_the_grab() {
        let mut manager = InputManager::default();
        manager.on_event(BackendEvent::Focus(true));
        manager.process();
        assert!(!manager.has_focus(), "the window alone");

        manager.on_event(grab(true));
        manager.process();
        assert!(manager.has_focus(), "both");

        manager.on_event(BackendEvent::Focus(false));
        manager.process();
        assert!(!manager.has_focus(), "the grab alone");
    }

    #[test]
    fn focus_follows_the_last_focus_event_processed() {
        let mut manager = InputManager::default();
        focus_and_grab(&mut manager);
        assert!(!manager.has_focus(), "queued, not yet processed");

        manager.process();
        assert!(manager.has_focus());

        manager.on_event(BackendEvent::Focus(false));
        manager.on_event(BackendEvent::Focus(true));
        manager.on_event(BackendEvent::Focus(false));
        manager.process();
        assert!(!manager.has_focus());
    }

    #[test]
    fn events_are_applied_in_arrival_order() {
        let mut manager = focused();
        manager.on_event(space(true));
        manager.on_event(BackendEvent::Focus(false));
        manager.on_event(space(false));
        assert_eq!(
            tick(&mut manager, 0),
            Digital { down: false, presses: 1, releases: 1 },
            "pressed while focused, released by the focus loss, and its key-up dropped",
        );
    }

    #[test]
    fn every_player_gets_every_event() {
        let mut manager = focused();
        manager.players.push(PlayerMapping::with_default_layout());
        manager.on_event(space(true));

        let held = Digital { down: true, presses: 1, releases: 0 };
        assert_eq!(tick(&mut manager, 0), held);
        assert_eq!(manager.controller_for(1).expect("a second player").face.south, held);
        assert_eq!(manager.controller_for(2), None);
    }

    /// A ready manager with `events` queued, returning what `process` says
    /// about the grab.
    fn process_wants_grab(events: impl IntoIterator<Item = BackendEvent>) -> bool {
        let mut manager = InputManager::default();
        manager.mark_ready();
        for event in events {
            manager.on_event(event);
        }
        manager.process()
    }

    const fn click(down: bool) -> BackendEvent {
        BackendEvent::mouse_input_key(MouseInput::Left, down)
    }

    #[test]
    fn a_press_while_focused_wants_the_grab() {
        assert!(process_wants_grab([BackendEvent::Focus(true), click(true)]));
    }

    #[test]
    fn a_press_before_focus_in_the_same_batch_does_not_want_the_grab() {
        assert!(!process_wants_grab([click(true), BackendEvent::Focus(true)]));
    }

    #[test]
    fn a_press_then_focus_loss_in_the_same_batch_does_not_want_the_grab() {
        assert!(!process_wants_grab([BackendEvent::Focus(true), click(true), BackendEvent::Focus(false)]));
    }

    #[test]
    fn a_release_or_key_while_focused_does_not_want_the_grab() {
        assert!(!process_wants_grab([BackendEvent::Focus(true), click(false), space(true)]));
    }

    #[test]
    fn the_grab_is_wanted_once_per_batch() {
        let mut manager = InputManager::default();
        manager.mark_ready();
        manager.on_event(BackendEvent::Focus(true));
        manager.on_event(click(true));
        assert!(manager.process());
        assert!(!manager.process(), "nothing new since");
    }

    #[test]
    fn the_press_that_wants_the_grab_fires_nothing() {
        let mut manager = InputManager::default();
        manager.mark_ready();
        manager.on_event(BackendEvent::Focus(true));
        manager.on_event(pad_south(true));
        assert!(manager.process(), "the press wants the grab");

        // The runtime takes the grab before the next tick.
        manager.on_event(grab(true));
        manager.on_event(pad_south(false));
        assert_eq!(tick(&mut manager, 0), Digital::default(), "neither the press nor its release");

        manager.on_event(pad_south(true));
        assert_eq!(tick(&mut manager, 0), Digital { down: true, presses: 1, releases: 0 }, "the next press");
    }

    #[test]
    fn losing_the_grab_releases_everything_like_losing_the_window() {
        let mut manager = focused();
        manager.on_event(space(true));
        manager.on_event(grab(false));
        manager.on_event(space(false));
        assert_eq!(
            tick(&mut manager, 0),
            Digital { down: false, presses: 1, releases: 1 },
            "released by the grab loss, and its key-up dropped",
        );

        manager.on_event(space(true));
        assert_eq!(tick(&mut manager, 0), Digital::default(), "dropped until the grab returns");
    }

    #[test]
    fn tilt_reads_zero_without_the_grab() {
        let mut manager = focused();
        manager.on_event(right_stick_x(1.0));
        manager.on_event(mouse_x(40.0));
        assert_ne!(tick_right_analog(&mut manager), Modular::Tilt(Vec2::ZERO), "turning while grabbed");

        manager.on_event(mouse_x(40.0));
        manager.on_event(grab(false));
        manager.on_event(mouse_x(40.0));
        assert_eq!(
            tick_right_analog(&mut manager),
            Modular::Tilt(Vec2::ZERO),
            "the held stick released, and motion from before and after the loss dropped",
        );
    }

    #[test]
    fn stick_reads_zero_without_the_grab() {
        let mut manager = focused();
        manager.set_stick_mode(ModularMode::Stick, 0);
        manager.on_event(right_stick_x(1.0));
        let held = tick_right_analog(&mut manager).stick().expect("stick mode");
        assert_ne!(held.value, Vec2::ZERO, "held while grabbed");

        manager.on_event(grab(false));
        manager.on_event(right_stick_x(-1.0));
        let released = tick_right_analog(&mut manager).stick().expect("stick mode");
        assert_eq!(released.value, Vec2::ZERO, "released by the grab loss, and moved while ungrabbed");
    }

    #[cfg(feature = "diagnostics")]
    #[test]
    fn a_scripted_manager_drops_real_events_and_takes_scripted_ones() {
        let mut manager = InputManager::default();
        manager.mark_ready();
        manager.start_script();
        assert!(manager.is_scripted());

        focus_and_grab(&mut manager);
        manager.process();
        assert!(!manager.has_focus(), "the real focus and grab are dropped");

        manager.on_script_event(BackendEvent::Focus(true));
        manager.on_script_event(grab(true));
        manager.on_script_event(space(true));
        manager.on_event(space(false));
        assert_eq!(
            tick(&mut manager, 0),
            Digital { down: true, presses: 1, releases: 0 },
            "the real release is dropped"
        );
        assert!(manager.has_focus(), "the scripted focus and grab count");
    }

    #[cfg(feature = "diagnostics")]
    #[test]
    fn scripted_input_before_ready_is_dropped_like_real_input() {
        let mut manager = InputManager::default();
        manager.start_script();
        manager.on_script_event(BackendEvent::Focus(true));
        manager.on_script_event(space(true));
        assert_eq!(manager.pending.len(), 1, "only the focus change is kept");
    }

    /// The last tick's raw events, described for comparison, since the raw
    /// event types don't implement `PartialEq`.
    #[cfg(feature = "diagnostics")]
    fn raw(manager: &InputManager) -> Vec<String> {
        manager.raw_events().iter().map(|event| format!("{event:?}")).collect()
    }

    #[cfg(feature = "diagnostics")]
    #[test]
    fn raw_events_hold_everything_since_the_last_tick_in_order() {
        let mut manager = InputManager::default();
        manager.mark_ready();
        manager.on_event(BackendEvent::keyboard_input_key(KeyboardInput::F1, true));
        manager.process();
        manager.on_event(space(true));
        assert_eq!(tick(&mut manager, 0), Digital::default(), "unfocused, so the controller sees nothing");
        assert_eq!(
            raw(&manager),
            [format!("{:?}", BackendEvent::keyboard_input_key(KeyboardInput::F1, true)), format!("{:?}", space(true)),],
            "an unbound key and an unfocused press, across two processes",
        );

        tick(&mut manager, 0);
        assert!(manager.raw_events().is_empty(), "the next tick starts empty");
    }

    #[test]
    fn integrate_leaves_unprocessed_events_for_later() {
        let mut manager = focused();
        manager.on_event(space(true));

        manager.integrate(TICK, FRAMEBUFFER);
        assert_eq!(manager.controller_for(0).expect("a player").face.south, Digital::default());

        assert_eq!(tick(&mut manager, 0), Digital { down: true, presses: 1, releases: 0 });
    }
}

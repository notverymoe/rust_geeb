//! The pointer grab: taking it, releasing it, and knowing whether it's held.
//!
//! winit reports no grab events on any platform, so GEEB tracks the grab
//! itself. Natively, the grab is held from a request that succeeds until GEEB
//! releases it, which it does whenever the window loses focus. On web the
//! browser answers a pointer lock request later, and can end the lock on its
//! own (Esc, or leaving the page), so only its `pointerlockchange` event
//! counts.
//!
//! On web, a refused lock still counts as held while a pad is connected, so
//! a pad can drive the game where pointer lock fails, as in Firefox through
//! winit issue #4831. The browser only reveals a pad once one of its buttons
//! is pressed on the page, so the player has already asked for the game. The
//! cursor stays visible until the grab is released, which happens as usual
//! when the window loses focus.
//!
//! Each change is returned to the caller, which reports it to the input
//! manager as a raw grab event.

use winit::window::{CursorGrabMode, Window};

/// Whether GEEB holds the pointer grab and, on web, the browser's reports of
/// it.
///
/// [`Default`] starts with the grab not held and, on web, starts watching the
/// document's pointer lock.
pub(crate) struct PointerGrab {
    /// Whether the grab is held, as last returned to the caller.
    held: bool,

    /// The browser's pointer lock reports, or `None` if the document couldn't
    /// be watched, in which case pointer lock is never requested.
    #[cfg(all(target_family = "wasm", target_os = "unknown"))]
    lock: Option<web::LockWatch>,
}

#[cfg_attr(
    not(all(target_family = "wasm", target_os = "unknown")),
    expect(clippy::derivable_impls, reason = "on web, it starts watching pointer lock")
)]
impl Default for PointerGrab {
    fn default() -> Self {
        Self {
            held: false,
            #[cfg(all(target_family = "wasm", target_os = "unknown"))]
            lock: web::LockWatch::new(),
        }
    }
}

impl PointerGrab {
    /// Returns whether the grab is held.
    pub(crate) const fn held(&self) -> bool {
        self.held
    }

    /// Asks for the grab, and returns its new state if that changed.
    ///
    /// This hides the cursor and locks the pointer, confining it instead
    /// where locking isn't supported (X11). If both fail, the cursor is shown
    /// again and the grab stays released.
    #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
    pub(crate) fn try_acquire(&mut self, window: &dyn Window) -> Option<bool> {
        use winit::error::RequestError;

        window.set_cursor_visible(false);
        let result = match window.set_cursor_grab(CursorGrabMode::Locked) {
            Err(RequestError::NotSupported(_)) => window.set_cursor_grab(CursorGrabMode::Confined),
            other => other,
        };
        match result {
            Ok(()) => self.set_held(true),
            Err(e) => {
                log::warn!("Could not acquire cursor grab: {e}");
                window.set_cursor_visible(true);
                self.set_held(false)
            }
        }
    }

    /// Asks the browser for pointer lock, and always returns `None`: the
    /// answer arrives through [`poll`](Self::poll), and the browser hides the
    /// cursor itself while locked.
    ///
    /// Without a watch on the document, nothing is requested, since a lock
    /// GEEB can't see would never be reported or released.
    #[cfg(all(target_family = "wasm", target_os = "unknown"))]
    pub(crate) fn try_acquire(&mut self, window: &dyn Window) -> Option<bool> {
        self.lock.as_ref()?;
        log::debug!("Requesting pointer lock");
        if let Err(e) = window.set_cursor_grab(CursorGrabMode::Locked) {
            log::warn!("Could not request pointer lock: {e}");
        }
        None
    }

    /// Releases the grab and shows the cursor, and returns the grab's new
    /// state if that changed.
    ///
    /// If winit can't release it, the grab stays held, so the next focus loss
    /// tries again.
    pub(crate) fn release(&mut self, window: &dyn Window) -> Option<bool> {
        window.set_cursor_visible(true);
        if let Err(e) = window.set_cursor_grab(CursorGrabMode::None) {
            log::warn!("Could not release cursor grab: {e}");
            return None;
        }
        self.set_held(false)
    }

    /// Returns the grab's new state if the platform reported a change since
    /// the last poll. Natively, nothing reports the grab.
    #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
    #[expect(clippy::unused_self, reason = "only the browser reports the grab, on web")]
    pub(crate) const fn poll(&mut self, _pad_connected: bool) -> Option<bool> {
        None
    }

    /// Returns the grab's new state if the browser reported a change since
    /// the last poll.
    ///
    /// A refusal counts as the grab taken if `pad_connected` is set and the
    /// grab isn't already held.
    #[cfg(all(target_family = "wasm", target_os = "unknown"))]
    pub(crate) fn poll(&mut self, pad_connected: bool) -> Option<bool> {
        let lock = self.lock.as_ref()?;
        let held = held_after_poll(self.held, lock.take(), lock.take_refused(), pad_connected);
        self.set_held(held)
    }

    /// Records whether the grab is held, and returns the new state if it
    /// changed.
    const fn set_held(&mut self, held: bool) -> Option<bool> {
        if self.held == held {
            return None;
        }
        self.held = held;
        Some(held)
    }
}

/// Returns whether the grab is held after a poll on web, from `held` before
/// it, the browser's latest `lock_change` if there was one, and whether a
/// lock request was `refused` since the last poll.
///
/// The lock change applies first. A refusal then counts as the grab taken if
/// `pad_connected` is set and the grab isn't held; it never releases it.
#[cfg(any(test, all(target_family = "wasm", target_os = "unknown")))]
fn held_after_poll(held: bool, lock_change: Option<bool>, refused: bool, pad_connected: bool) -> bool {
    let held = lock_change.unwrap_or(held);
    if refused && pad_connected && !held {
        log::info!("Taking the game's focus without pointer lock, since a pad is connected");
        return true;
    }
    held
}

#[cfg(test)]
mod tests {
    use super::{PointerGrab, held_after_poll};

    #[test]
    fn the_grab_starts_released() {
        assert!(!PointerGrab::default().held());
    }

    #[test]
    fn only_a_change_of_state_is_returned() {
        let mut grab = PointerGrab::default();
        assert_eq!(grab.set_held(false), None);
        assert_eq!(grab.set_held(true), Some(true));
        assert!(grab.held());
        assert_eq!(grab.set_held(true), None);
        assert_eq!(grab.set_held(false), Some(false));
        assert!(!grab.held());
    }

    #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
    #[test]
    fn natively_a_poll_reports_nothing() {
        let mut grab = PointerGrab::default();
        assert_eq!(grab.poll(true), None);
        grab.set_held(true);
        assert_eq!(grab.poll(false), None);
    }

    #[test]
    fn a_refusal_with_a_pad_connected_counts_as_held() {
        assert!(held_after_poll(false, None, true, true));
    }

    #[test]
    fn a_refusal_without_a_pad_leaves_the_grab_released() {
        assert!(!held_after_poll(false, None, true, false));
    }

    #[test]
    fn a_lock_change_in_the_same_poll_applies_before_the_refusal() {
        // The lock ended, then a new request was refused: the pad takes over.
        assert!(held_after_poll(true, Some(false), true, true));
        // The lock started, so a refusal without a pad doesn't undo it.
        assert!(held_after_poll(false, Some(true), true, false));
        // The lock ended, and without a pad the refusal can't hold it.
        assert!(!held_after_poll(true, Some(false), true, false));
    }

    #[test]
    fn a_refusal_while_held_changes_nothing() {
        assert!(held_after_poll(true, None, true, true));
        assert!(held_after_poll(true, None, true, false));
    }

    #[test]
    fn a_poll_with_nothing_reported_keeps_the_state() {
        for held in [false, true] {
            for pad_connected in [false, true] {
                assert_eq!(held_after_poll(held, None, false, pad_connected), held);
            }
        }
    }
}

/// Watching the browser's pointer lock.
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
mod web {
    use std::{cell::Cell, rc::Rc};

    use js_sys::Function;
    use wasm_bindgen::{JsCast, closure::Closure};
    use web_sys::Document;

    /// The event the browser sends on the document whenever pointer lock
    /// starts or ends.
    const CHANGE_EVENT: &str = "pointerlockchange";

    /// The event the browser sends on the document when it refuses or fails a
    /// pointer lock request. winit never reports these on its plain request
    /// path (always the case in Chrome on Linux), so without this a refused
    /// lock is silent.
    const ERROR_EVENT: &str = "pointerlockerror";

    /// Listens for the document's `pointerlockchange`, keeping the latest
    /// state until it's taken, and for its `pointerlockerror`, logging each
    /// and keeping that one arrived until it's taken.
    ///
    /// The lock is read from `document.pointerLockElement` being set, rather
    /// than compared with the canvas, since the canvas is the only element
    /// GEEB ever locks.
    pub(super) struct LockWatch {
        /// The document the listeners are registered on.
        document: Document,

        /// Whether the pointer is locked, as of the latest change not yet
        /// taken.
        latest: Rc<Cell<Option<bool>>>,

        /// Whether a refusal arrived since it was last taken.
        refused: Rc<Cell<bool>>,

        /// The `pointerlockchange` listener, kept alive for as long as it's
        /// registered.
        on_change: Closure<dyn FnMut()>,

        /// The `pointerlockerror` listener, kept alive for as long as it's
        /// registered.
        on_error: Closure<dyn FnMut()>,
    }

    impl LockWatch {
        /// Starts listening, or returns `None`, with a warning, if there's no
        /// document or a listener can't be added.
        pub(super) fn new() -> Option<Self> {
            let Some(document) = web_sys::window().and_then(|window| window.document()) else {
                log::warn!("Could not watch pointer lock: no document");
                return None;
            };
            let latest = Rc::new(Cell::new(None));
            let on_change = {
                let latest = Rc::clone(&latest);
                let document = document.clone();
                Closure::<dyn FnMut()>::new(move || latest.set(Some(document.pointer_lock_element().is_some())))
            };
            // A refusal leaves the lock as it was, so it's kept apart from
            // the lock's state.
            let refused = Rc::new(Cell::new(false));
            let on_error = {
                let refused = Rc::clone(&refused);
                Closure::<dyn FnMut()>::new(move || {
                    log::warn!("The browser refused or failed pointer lock");
                    refused.set(true);
                })
            };
            let watch = Self { document, latest, refused, on_change, on_error };

            // If a listener can't be added, dropping the watch removes them
            // all, which does nothing for any never added.
            for (event, listener) in watch.listeners() {
                if let Err(e) = watch.document.add_event_listener_with_callback(event, listener) {
                    log::warn!("Could not watch pointer lock: {e:?}");
                    return None;
                }
            }
            Some(watch)
        }

        /// Returns whether the pointer is locked, if that changed since the
        /// last call.
        pub(super) fn take(&self) -> Option<bool> {
            self.latest.take()
        }

        /// Returns whether a refusal arrived since the last call.
        pub(super) fn take_refused(&self) -> bool {
            self.refused.take()
        }

        /// Returns each event watched, with its listener.
        fn listeners(&self) -> [(&'static str, &Function); 2] {
            [
                (CHANGE_EVENT, self.on_change.as_ref().unchecked_ref()),
                (ERROR_EVENT, self.on_error.as_ref().unchecked_ref()),
            ]
        }
    }

    impl Drop for LockWatch {
        fn drop(&mut self) {
            for (event, listener) in self.listeners() {
                if let Err(e) = self.document.remove_event_listener_with_callback(event, listener) {
                    log::warn!("Could not stop watching pointer lock: {e:?}");
                }
            }
        }
    }
}

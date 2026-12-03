# Input

**Status:** not built (B1). What's decided going into it; anything not here stays open.

**To revisit at B1:** the fixed virtual pad is likely too rigid; an intent-based design is the probable direction.

## The virtual pad

- **Buttons:** d-pad; A, B, X, Y; two clickable sticks; two shoulders; two analog triggers; start and select. There's no menu or home button (the OS or Steam owns it) and no gyro.
- **Pad first:** carts prompt with pad names or glyphs, not key letters.
- **Players:** any number, but single-player comes first.
- **Not for now:** mouse, a virtual cursor, text input. Each can be added later without breaking carts.

## Keyboard

The keyboard maps onto the part of the pad without sticks, by physical key. 3D carts therefore need a pad, unless they limit themselves to that part.

| Pad | Keys |
|---|---|
| D-pad | W, A, S, D |
| A (south), B (east), X (west), Y (north) | K, L, J, I |
| Left trigger, left shoulder | Q, E |
| Right shoulder, right trigger | U, O |

- **Each hand owns its side of the pad,** so combos that are two-handed on a pad stay two-handed on the keyboard.
- **Escape isn't bound:** browsers take it to leave fullscreen.
- **Opposite directions resolve last-input-wins,** so carts never see a d-pad state a real pad can't produce.

## Edges and analog

- **Presses and releases are counted since the previous tick,** saturating, so a tap that starts and ends between two ticks still registers. "Pressed" means "since the previous tick" everywhere, docs included.
- **Several sources on one button:** `down` is held while any source holds it, and edges come from that combined state, so pressing a second key while the first is held isn't a second press.
- **Triggers:** the larger of the button value and the axis (unmapped pads report axes only). Hysteresis gives the digital edges: down above 0.6, up below 0.4.
- **Sticks:** a 15% radial inner deadzone and a 5% outer one, rescaled so the output ramps from zero. Both are configurable, and can be zero.

## Backends

- **One `GamepadEvent` enum** (`Connected`, `Disconnected`, `Button`, `Axis`) is the backend boundary. Front-end state comes only from those events, so Android's backend can replace gilrs without touching it.
- **gilrs on desktop and web.** winit has no gamepad support.

## Open

- **Device-to-player assignment:** does every device drive player 1 by default, with carts opting into one device per player?

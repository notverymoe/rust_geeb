# Input

**Status:** built in B1 (2026-12-13). This is the design; the code wins where they disagree, and anything not here stays open. Parts moved after GEEB's MVP are marked *(later)*, with the feature request that holds them; other parts not built yet are marked *(not built)*.

**The boundary:** GEEB only adds features that change how hardware feeds the fixed controller. Carts never define actions: anything that would need one belongs in the cart. That's what keeps input simpler than per-cart action maps, as in leafwing-input-manager or UE4.

## The controller

Each player has one `Controller` snapshot per tick: a fixed core plus a modular right analog.

- **The core:** the d-pad, four face buttons (by compass direction), menu and pause, both stick clicks, the left stick, two shoulders and two analog triggers. There's no home button (the OS or Steam owns it).
- **Pad first:** carts prompt with pad names or glyphs, not key letters.
- **Players:** any number, but single-player comes first.
- **Why a core and a modular right analog:** a fixed virtual pad left keyboard players without mouse look or a pointer. Modes keep the controller fixed while the hardware behind the right analog changes, as one Wii Remote core takes different attachments.
- **Vectors are glam's `Vec2`:** sticks, Tilt's delta and Cursor's position. `geeb` re-exports glam, so carts never pick a version.

## The right analog

It's in one of three modes, which the cart requests. It starts in Tilt, and there's no empty mode: a cart that doesn't use the right analog doesn't read it.

- **`Tilt`:** look deltas, from raw mouse motion and the right stick integrated over the tick, summed. Gyro could join later. It's rotation since the previous tick, not a rate, so carts apply it without multiplying by `dt`: the stick is integrated before the sum, since a mouse delta is a displacement and a stick a rate, and multiplying the mouse by `dt` is a classic bug. It's in the world's rotation angles, ready to add to yaw and pitch: positive x turns left, positive y looks up.
- **`Cursor`:** a virtual cursor, moved by raw mouse motion and the right stick, summed and clamped to the framebuffer. It's centred on every request for it, even while already in Cursor, so carts can recentre it, and must request it once rather than every tick.
- **`Stick`:** the right stick as a position, like the left. The player's inversion for it is *(later: [player-preferences.md](../features/player-preferences.md))*.

- **The snapshot reports the requested mode,** from the snapshot after the request. There's no liveness: a mode with nothing behind it reads as unchanged, which is zero for Tilt and Stick and the last position for Cursor.
- **Cursor** reports framebuffer pixels (continuous, top-left origin, y down; carts floor them to draw) and NDC (−1 to 1, y up, ready to unproject). Its mouse sensitivity is in framebuffer pixels per count, and its stick speed in framebuffer pixels per second. It's stored in NDC, so a framebuffer reconfigured to another size keeps the cursor at the same relative spot, and window resizes never move it.
- **The OS cursor is hidden while the grab is held,** and carts draw their own. Without the grab it shows, so a player can find it to reach a dialog or click back in.

## Focus and the grab

- **The game is focused while the window is focused and the pointer grabbed,** in every mode. On Android, which has no pointer to grab, an open app counts as grabbed. Mixed input then needs no record of which device the player is using: every source feeds the controller while focused, and none does otherwise.
- **While unfocused, no input reaches the cart.** Everything held is released, with edges, every device's state is forgotten, and input is dropped until focus returns. Anything held from before then reads as up until pressed again, or for a key, until its next repeat, so `down` never changes without an edge. The cart's context carries the game's focus, the same for every player, and carts poll it to pause; there's no focus event. Audio follows visibility, not focus.
- **The grab is tried on entering fullscreen:** at boot when the window starts fullscreen, and later whenever GEEB switches it to fullscreen, once a fullscreen request exists *(not built)*. A window that isn't fullscreen leaves the mouse free until the player presses something. Natively the attempt usually takes it; on web the window never starts fullscreen, and pointer lock needs a gesture, so the first click does.
- **Returning to the window never grabs by itself.** While the window is focused but ungrabbed, the first press of a face button, d-pad direction, stick click, Select, Start or mouse button tries to grab. That press arrives while unfocused, so it's dropped, and its release counts nothing, so clicking back in doesn't fire. Key presses never grab, since the player may be partway through alt-tab or alt-F4, and stick motion doesn't either, or drift would grab on its own. Shoulders and triggers don't, since they're easily bumped and rarely what a player presses to get back in, and nor does the home button, which the OS or Steam owns.
- **The click that focuses the window** arrives after `Focus(true)` on Wayland (KWin) and in both browsers, so one click focuses and grabs, and the press is dropped. On X11 (XWayland) it's been seen both before and after; when it comes before, it can't grab, and the player clicks twice. That's accepted rather than letting a press just before focus grab.
- **On web, count on a click to grab:** pointer lock needs user activation. A pad press takes the lock in Chrome, except in the cooldown after Esc, but nothing relies on it ([web.md](../notes/web.md), "User activation").
- **On web, a refused lock still counts as the grab while a pad is connected,** so a pad drives the game where pointer lock fails, as in Firefox through winit issue #4831. The browser only reveals a pad after a press on the page, so the player has already asked for the game. The cursor stays visible, and the grab is released with the window's focus as usual. Mouse motion still turns the view without the lock (Firefox, 2026-12-13). In Chrome's cooldown after Esc, a refused click with a pad connected takes this grab too, so the mouse stays without the lock until the player leaves the window and clicks back in. A scripted run never takes the real grab ([loop.md](loop.md), "Scripted runs").
- **The grab is lost** with the window's focus, by Esc on web, or when the platform revokes it. A cart's pause menu doesn't release it, so native players free the mouse by leaving the window.

## Event layers

1. **Backends** emit raw events, tagged by source: a pad (in standard-layout names, with an ID), the keyboard (physical keys), the mouse (buttons, scrolling, relative motion whenever the platform reports it, grab), and focus. gilrs and Android translate pads; `geeb` translates winit's keys, mouse, grab and focus.
2. **A mapping stage per player** applies all configuration (bindings, deadzones, curves, the requested mode, the framebuffer's size, focus, and later ramps and preferences). Raw events are routed to a player by device first: each player's mapping takes input from a set of devices (the keyboard and mouse as one, and pads by ID), or from every device when it has no set. Within a player, sources are the keyboard, the mouse and the player's pads, each pad kept apart by its ID. It keeps each source's state against its binding's thresholds. Digital controls count the sources holding them, updated as each event arrives; analog ones are read from every source's state when the tick builds the snapshot. Right-analog values stay source-shaped (stick, mouse motion) until the tick integrates them with `dt`.
3. **An accumulator** builds the snapshot: digital edges counted as the combined state changes, and analog values read per tick.

Front-end state comes only from raw events, so a new backend touches nothing past the first layer.

## Keyboard and mouse

Keys are matched by physical position (`keyboard_types::Code`, which winit re-exports as `KeyCode`), so the layout stays in place on AZERTY and Dvorak. `geeb` passes winit's keys straight through and drops unidentified ones. The default layout is one-handed, and the same with or without a mouse:

| Controller | Keys |
|---|---|
| Left stick, its click | W, A, S, D; Left Shift |
| South, east, west, north | Space, C, R, F |
| Shoulders | Q, E |
| Triggers | Z, X; right and left mouse buttons |
| D-pad | 1, 2, 3, 4 |
| Select, start | Tab, Backquote |
| Right stick's click | V; middle click |

- **Esc is unbound,** since browsers take it to leave fullscreen and pointer lock. The layout leaves the other hand free for a second player.
- **The weak spots** are the triggers and the d-pad, so carts should accept the stick in menus as well as the d-pad.
- **Diagonals from keys:** the stick's vector is clamped to length 1, so full keys on a diagonal give 1 and the stick never goes beyond what a real one can.
- **The layout is a list of bindings,** one per source, each feeding one or two controller inputs.
- **Scrolling isn't bound by default.** A momentary binding makes each event a tap, a press and a release together, for a layout that binds it.
- **Overrides** *(later: [layout-overrides.md](../features/layout-overrides.md))*: a cart can replace the whole keyboard and mouse layout, but not pad mappings, which come from gilrs's SDL database. Player rebinding, once it exists, sits on top: the player's binding, then the cart's, then GEEB's default. Its constructor drops duplicate sources with a warning, the first binding for a target is the one prompts show, and reserved keys get a warning: Esc (fullscreen and pointer lock on web), Ctrl (its tab and window combinations can't be cancelled on web), Alt and Super (bound throughout the Linux desktops), and Print. On web, winit cancels the browser's default for every other key on the canvas, F11 and F12 included.
- **Key ramps** *(later: [input-shaping.md](../features/input-shaping.md))*: a stick driven by keys can ramp from a start magnitude to an end one while held. Its progress decays while released, so pressing again soon resumes partway up. There's no ramp by default, and focus loss zeroes them.

## Edges and analog

- **Presses and releases are counted since the previous tick,** saturating, so a tap that starts and ends between two ticks still registers. "Pressed" means "since the previous tick" everywhere, docs included.
- **Several sources on one control:** `down` is held while any source holds it, and edges come from that combined state, so pressing a second key while the first is held isn't a second press. Triggers take their largest source. Each stick direction takes its largest source too, and each axis is the difference of its two directions, so sources can mix across axes and the deadzone applies to the combined vector. Tilt sums its sources, unclamped, so a mouse flick is never cut short. Cursor sums them too, then clamps to the framebuffer.
- **Events are applied in arrival order.** `geeb` polls pads just before each run, so a frame's pad events follow its window events. Nothing is reordered past a focus change, and pads are drained just before one is handed over, so pad events land on the side of the change they arrived on.
- **Digital state settles per event, analog per tick,** since stick integration needs `dt`.
- **Stick directions** are each half of an axis, bound like a button: pressed past 0.5 and released below 0.4, before the deadzone. At full deflection, a push more than 30° off a cardinal also presses the neighbouring direction. Menus work on these as they are (tried by feel, 2026-12-13), so angle sectors, with the cardinals' arcs wider than the diagonals', are *(later: [input-shaping.md](../features/input-shaping.md))*.
- **Opposite directions cancel.** While both directions of a pair are held, on the d-pad or either stick, neither reads as down and the stick's axis is zero, so carts never see a state a real pad can't produce. Edges follow what reads as down. Face buttons aren't paired.
- **Triggers:** a pad's button value or its axis, whichever it reported last (unmapped pads mostly report axes only), and the larger of the two between devices. Hysteresis gives the digital edges: down above 0.6, up below 0.4.
- **Sticks:** a 15% radial inner deadzone and a 5% outer one, rescaled so the output ramps from zero. Both are settings ("Configuration"), and can be zero.
- **Losing focus releases everything,** the grab's loss included ("Focus and the grab"). Keys released while unfocused send no key-up, so without it a key held through alt-tab stays down.
- **Repeats and synthetic key events pass through.** A press on an input already held changes nothing. X11 and Windows can send a press for each key held through a refocus, just after it; the grab isn't back yet, so it's dropped, and the key's next repeat presses it once the grab is. X11 doesn't always send one (under KWin, seen after a click back but not after alt-tab), and Wayland sends nothing for those keys, repeats included.

## Configuration

- **GEEB's settings:** inner and outer deadzones for each stick and each trigger, Tilt's stick speed, curve and mouse sensitivity (per axis), and Cursor's mouse sensitivity, stick speed and curve. Every cart gets GEEB's defaults: there's no way for a cart to set them yet *(not built)*, so tuning by feel changes the defaults. Later: the cardinal directions' arc on each stick, key ramps, and the touchpad's notch distance ([input-shaping.md](../features/input-shaping.md)).
- **The player's preferences** are an overlay, so they survive the cart retuning its base values *(not built)*.
  - **With B4's saves:** invert-X and invert-Y for Tilt, and one look sensitivity scaling both the mouse's and the stick's turn, for Blackout.
  - **Later** ([player-preferences.md](../features/player-preferences.md)): Tilt's mouse and stick sensitivity separately and per axis, Cursor's mouse and stick sensitivity, overrides for the right stick's curve and both sticks' inner deadzones, inversion for Stick, and the anisotropic flag. Cursor is never inverted.

## Hotplug

Built: a pad that disconnects releases everything it held. Every device drives player 0, so a pad that comes back drives the game again with nothing to match. Claims are *(later: [local-multiplayer.md](../features/local-multiplayer.md))*:

- **A pad that drops out keeps its player.** Everything it held is released, and the player's claim stays until the pad returns or the cart releases the player.
- **A reconnect matches** the old ID first, then any pad of the same vendor and product, which covers a switch between USB and Bluetooth and web's shifting indices ([gilrs.md](../apis/gilrs.md), "Hotplug and reconnects"). An ID match counts only if the model agrees too, or either model is unknown: on web, a different pad taking a freed index inherits its ID. gilrs reports that pad's model as the old one's too, so on web this needs the browser's own `id` ([gilrs.md](../apis/gilrs.md), "Hotplug and reconnects").
- **Carts are told:** the snapshot carries the player's pad status (none, connected or disconnected), with a controller event for each change.

## Backends

- **`geeb-core-input`** holds the raw events, the mapping stage, the snapshot and the gilrs backend, with no winit dependency: `geeb` translates winit's events into raw ones. Android's input crate has to produce raw events without depending on `geeb`.
- **gilrs on desktop and web,** kept on web over a direct `web-sys` backend. winit has no gamepad support. Android gets gilrs's no-op backend, until its own backend arrives ([android.md](../notes/android.md)).
- **Facts and open questions** about gilrs are in [gilrs.md](../apis/gilrs.md).

## Open

- **Device-to-player assignment** ([local-multiplayer.md](../features/local-multiplayer.md)): every device drives player 1 until it's settled. Each mapping's device set is the mechanism; what's open is who sets it and when. The shmup's co-op builds on it.
- **A second keyboard player** (the same file): a mirrored right-hand map, core only, best-effort because of keyboard rollover.
- **Cursor's mouse sensitivity and window size:** whether it scales with the present's scale, so one movement covers the same visible distance at any window size. Open until a cart uses Cursor.
- **Stick modifier keys:** a held key that caps a key-driven stick's magnitude, so keyboard players can walk as well as run (or lifts a default cap, to run). It changes how keys feed the stick and defines no action, so it fits the controller's boundary. Raised, not decided.

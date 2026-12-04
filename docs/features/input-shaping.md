# Input shaping: key ramps, touchpad notches, stick sectors

**Summary:** three refinements to how raw input feeds the controller. Keys can ramp a stick up over time, touchpad scrolling can become notches, and stick directions can come from angle sectors.

## Motivation

None of these changes what a game can do, only how it feels.

- **Key ramps** suit games where a key standing in for a stick shouldn't jump to full deflection, such as a car's steering.
- **Touchpad notches** let a touchpad drive a layout that binds scrolling. Today a momentary binding makes each scroll event at most one tap, which suits a notched wheel but not a touchpad's stream of small steps: they tap nothing, or once per event if scaled up.
- **Stick sectors** step menus more predictably. Today each direction is one half of an axis, pressed past 0.5. At full deflection, a push more than 30° off a cardinal also presses the neighbouring direction.

## Proposal

The design is in [input.md](../design/input.md) ("Keyboard and mouse" and "Edges and analog").

- **Key ramps:** a stick driven by keys ramps from a start magnitude to an end one while held. Its progress decays while released, so pressing again soon resumes partway up. There's no ramp by default. Losing focus zeroes the ramps.
- **Touchpad notches:** pixel scrolling builds up and becomes one tap per notch distance, a setting. An event carrying several notches taps once per notch.
- **Stick sectors:** directions come from angle sectors past the press threshold, using `cardinal_arc` per stick. The cardinals' arcs can be set wider than the diagonals', and a diagonal sector holds both of its directions.

## Tasks

- [ ] Key ramps, with decay.
- [ ] Touchpad notches, and one tap per notch for a several-notch event.
- [ ] Stick directions by angle sector, on both sticks.

## Tests

- [ ] A key ramp's attack and decay, its diagonal length, and an opposite pair's decay.
- [ ] Touchpad scrolling into notches, and a several-notch event's taps.
- [ ] Sectors with a wide `cardinal_arc`, and a diagonal sector holding both directions.

## Runs

- [ ] **Ramps by feel** in a cart steered by keys.
- [ ] **Menus on the stick with sectors:** a default `cardinal_arc`, and whether sector edges flicker without angular hysteresis.

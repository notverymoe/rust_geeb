# The gamepad tester: a live view of every input

**Summary:** grow the `tester` cart from a log of controller changes into a live, on-screen view of every input.

## Motivation

`tester` logs each change in player 0's controller and in the game's focus. That was enough for checking the controller. Checking how each pad behaves, and trying out device-to-player assignment ([local-multiplayer.md](local-multiplayer.md)), is easier from a screen than from a log.

## Proposal

The plan is in [carts.md](../carts.md) ("Planned").

- Every input shown live, with press counts.
- Triggers with their hysteresis.
- Sticks with their values before and after the deadzones, and their directions.
- Pads appearing and disappearing as they connect and disconnect.
- Natively and in both browsers.

## Tasks

- [ ] The live view.
- [ ] carts.md moves the tester to "Built".

## Runs

- [ ] **The tester** with each pad, natively and in both browsers.

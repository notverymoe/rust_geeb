# Player preferences beyond invert and look sensitivity

**Summary:** the rest of the player's input preferences. The first three (invert-X, invert-Y and one look sensitivity) arrive with saves in B5, since a preference that can't be saved only changes a default.

## Motivation

A preference is an overlay on the cart's settings, so it survives the cart retuning its base values ([input.md](../design/input.md), "Configuration"). The extras cover players whose hardware or taste differs from the default: a worn stick that drifts, a mouse and a stick that need different speeds, or a player who wants Stick inverted.

## Proposal

- **Multipliers:** Tilt's mouse and stick sensitivity, each per axis, and Cursor's mouse and stick sensitivity.
- **Overrides:** the right stick's curve in Tilt and Cursor, and the inner deadzone on both sticks.
- **Inversion:** per axis for Stick, alongside Tilt's from B5.
- **Anisotropic:** on by default. Off replaces each of the cart's per-axis Tilt values with their geometric mean.

## Tasks

- [ ] Each preference above, applied over the cart's settings.

## Tests

- [ ] Inversion on each axis of Stick.
- [ ] Per-axis sensitivity.
- [ ] The anisotropic mean.
- [ ] The curve and deadzone overrides.

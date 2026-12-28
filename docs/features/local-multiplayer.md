# Local multiplayer: device assignment, hotplug claims, a second keyboard player

**Summary:** let more than one player share a machine. Each player gets their own devices, a pad that drops out returns to its player, and two players can share one keyboard.

## Motivation

Today every device drives player 0. That's right for a single-player game such as Blackout, but local co-op needs devices split between players. The shmup's co-op (S4) builds on this.

## Proposal

The design is in [input.md](../design/input.md) ("Hotplug" and "Open").

- **Device-to-player assignment.** Each player's mapping already filters by a set of devices: the keyboard and mouse as one device, and pads by ID. A mapping with no set takes every device. The mechanism exists; what's open is who sets the sets, and when (the cart, GEEB on a first press, or both).
- **Hotplug claims:**
  - A pad that drops out keeps its player. Everything it held is released, and the claim stays until the pad returns or the cart releases the player.
  - A reconnect matches the old ID first, but only if the model agrees or either model is unknown, since on web a different pad taking a freed index inherits its ID. There gilrs reports the old pad's model as well ([gilrs.md](../apis/gilrs.md)), so it needs the browser's own `id`, or a fix in gilrs. Failing that, it matches any pad of the same vendor and product, which covers a switch between USB and Bluetooth and web's shifting indices.
  - The snapshot carries the player's pad status (none, connected or disconnected), with a controller event for each change.
- **A second keyboard player:** a mirrored right-hand map (IJKL as the stick, no numpad), core controls only. Best effort, given keyboard rollover.

## Tasks

- [ ] Decide who assigns devices to players, and when.
- [ ] Hotplug claims, with the pad status and its event.
- [ ] The second keyboard player's map.

## Tests

- [ ] A reconnect matched by ID, and by model.
- [ ] An ID match with a different model rejected.
- [ ] An unknown model matched by ID alone.
- [ ] The pad status and its events.

## Runs

- [ ] **Hotplug:** two pads, a pad beside the keyboard, a pad replugged (back to its player, with the cart told both ways), a DualSense or similar switched between USB and Bluetooth, and the IDs pads get in each browser. Under Steam Input, whether the virtual pad disconnects with the real one. This feeds the assignment decision.
- [ ] **The second keyboard player** by feel.

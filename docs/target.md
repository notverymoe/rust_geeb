# Target: Blackout

**Set:** 2026-12-02. GEEB is built towards this cart, which sets the order of work and settles close calls. Something it doesn't need can still go in if it's cheap to build and to keep, or improves what's already being worked on. Large features wait until a cart needs them.

## What it is

One level of a game that doesn't exist, at game-jam scope: a small game with its own goal, not a gallery of tech demos. The maintainer writes it.

## What it demonstrates

- **Graphics:** HDR lighting, distance fog, basic skeletal animation, tonemapping, HDR and SDR output switchable by the player (a restart is acceptable), and 2D UI composited over the 3D scene.
- **Audio:** pitch-varied sound effects, and background music and ambience.
- **Files:** assets loaded from files; saves and preferences recorded.

## Platforms

- **Required:** Linux and web.
- **Secondary:** Windows (no test PC yet) and Android.

## The game

A prison escape during a storm. The player starts in a cell and reaches a ladder out.

- **Guards** patrol. One that detects the player gives chase; hiding makes it give up; being caught restarts the level. Their AI stays very simple: A* on the grid and a handful of states.
- **Progress:** time movement through guarded areas to collect items that open new areas. At most three gates between the start and the exit.
- **The player** can't fight and has no health.
- **Lights out:** the player can switch lights off (wall lamps, or a breaker per wing). Darkness hides the player, and a light going out draws guards to investigate, through the same state guards use after losing the player.
- **The storm:** lightning through barred windows gives brief, very bright spikes. Rain and thunder carry the ambience.
- **The finale:** the ladder leads onto the roof, into rain and fog under a sweeping searchlight.
- **Sound:** rats, dripping water, rain and thunder, and footsteps from guards and the player.

## Shape

- **First person:** no player model and no camera collision. Turning uses the mouse or the right stick.
- **A grid level:** collision is a circle against solid cells, pathfinding is A* on the grid, and line of sight is a DDA raycast. The level is a text layout plus a modular glTF kit.
- **Skeletal animation is the guards only:** one rig, with walk, run, look-around and idle clips, crossfaded. Rats are sound only, or rigid meshes.
- **It starts in 2D:** a top-down prototype on the minimap's renderer, so the grid, guards and line of sight are tried before any 3D.

## UI

- A visibility meter, the items held, a minimap, and alert markers over guards' heads (projected from 3D).
- **The minimap** is pixel-space 2D, north-up. It shows explored cells, items and gates; guards only while in line of sight; and a ping for a guard making noise within a set radius.
- **The end screen** shows the run time and the catch count, saved as bests alongside the preferences (HDR, its calibration of paper white and peak brightness, volumes, invert-X, invert-Y and look sensitivity).
- **In HDR,** the scene behind the UI can be brighter than UI white, so a translucent backing may not stay readable. Backings (opaque, or the scene darkened behind) are left to experiment with.

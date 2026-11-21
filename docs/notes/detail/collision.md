# Collision: parry (detail)

Researched 2026-11-21, with the glam requirements checked against the crates.io index and Kira's source.

## parry

- **0.31.1** (2026-09-18); 0.31.0 was yanked.
- **0.26.0 (2026-01-09) moved from nalgebra to glam,** through Dimforge's `glamx`. It broke almost every public API, and nalgebra is gone entirely. `Isometry` became `Pose`.
- **glam by version:** parry 0.27 used glamx 0.2 (glam 0.32). parry 0.28–0.31 use glamx 0.3, which needs glam `^0.33`.
- **Dependencies, always:** `glamx`, `simba` (still pulling `wide` and `num-complex`), `approx`, `arrayvec`, `bitflags`, `either`, `foldhash`, `log`, `num-derive` (a proc macro), `num-traits`, `ordered-float`, `static_assertions` and `thiserror`. Optional: `rayon`, `serde`, `rkyv`, `spade`, `rstar`, `hashbrown`, `encase`, `bytemuck`.
- **Crates per precision and dimension:** parry2d, parry3d, and the `-f64` variants. Feature names (`enhanced-determinism`, `simd-*`, `std`/`alloc`) need re-checking for 0.31.

## glam versions in the conflict

- Kira 0.12.4 and 0.12.5 need glam `0.33.0`.
- Kira 0.12.6 (2026-10-27) needs glam `0.34.1`. glam 0.34 is a breaking minor; the latest is 0.34.3.
- A lone dependency-bot bump in such a stack builds two glams and fails, so update the three together.

## Alternatives

- **GEEB's own collision code:** no dependencies and full control.
- Collision-only crates such as `collision` (stale, from the cgmath era) or `bvh`.

## Open

- `cargo tree -i glam` with Kira 0.12.6 and parry 0.31.1, to confirm the two copies.
- parry's compile time and wasm size.
- Whether Dimforge plans a glamx release on glam 0.34.

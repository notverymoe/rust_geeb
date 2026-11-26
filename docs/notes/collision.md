# Collision: parry, and the glam conflict

**Checked:** 2026-11-21. **For:** after the milestones; collision isn't on the milestone list. **Detail:** `detail/collision.md`.

- **parry2d/parry3d 0.31.1 is optional, feature-gated "batteries",** not the default path. The built-in route is GEEB's own 2D Minkowski casts, with GJK/EPA for 3D.
- **parry now uses glam, through `glamx`, not nalgebra** (since 0.26). Its API is glam types and `Pose`.
- **The glam conflict:** parry 0.31 needs glam `^0.33`, while Kira 0.12.6 needs glam 0.34.1. Together they put two copies of glam in the tree, which breaks GEEB's "one glam, on Kira's version" rule. Decide before adding parry:
  1. Pin Kira to `=0.12.5` (glam 0.33).
  2. **Wait for a parry release on glam 0.34.** This costs nothing now.
  3. Accept two glams behind the collision feature, with conversion code at the boundary.
- **Whichever is chosen,** update glam, Kira and parry together in one change, and consider a `cargo-deny` ban on multiple glam versions (later decisions, D9).
- **It's heavy:** about 3.4 MB of source, with `simba`, `wide`, `num-complex` and a proc macro. Expect noticeable compile times.

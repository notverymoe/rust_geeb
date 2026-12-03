# Collision: parry

**Checked:** 2026-11-21. **For:** later, as an add-on. Blackout's grid needs none.

- **parry2d and parry3d 0.31.1,** on glam through `glamx` since 0.26 (no nalgebra). The API is glam types and `Pose`.
- **The glam conflict:** parry 0.31 needs glam `^0.33`, and Kira 0.12.6 needs 0.34.1. Options: wait for a parry release on 0.34; pin Kira to 0.12.5; or accept two glams with conversions at the boundary. Update all three together.
- **Heavy:** about 3.4 MB of source, with `simba`, `wide`, `num-complex` and the `num-derive` proc macro.
- **GEEB's own route instead:** 2D Minkowski casts, and GJK/EPA in 3D.

# Learning shadow volumes from this cart

This guide is for someone learning stencil shadow volumes, using the cart as a worked example. It explains why each piece is there, not only what it does. The [README](README.md) is the reference: controls, the frame step by step, and a short record of each robustness decision. Read the guide first, then the code in the README's reading order.

It assumes you know what a depth buffer and a stencil buffer are, and how a triangle is rasterized. Everything about shadows is built up from there.

## 1. The idea: shadows as regions of space

A point is in shadow from a light when something blocks the straight line between them. Shadow mapping answers that question from the light's side, with a depth image. Shadow volumes answer it geometrically: for each caster, build the region of space it shadows (its **shadow volume**), then ask, for every visible pixel, whether its surface point lies inside any volume.

Pixel-exact answers are the attraction: no shadow-map resolution, no blur, no acne of the shadow-map kind. The costs are fill (volumes are large and drawn without colour, but they still cover many pixels) and geometry work whenever a light or caster moves.

## 2. Counting with the stencil buffer

The inside test runs on the GPU, per pixel, with no ray tracing.

1. Draw the scene once, which fills the depth buffer with the visible surface at each pixel.
2. Draw every shadow volume's faces, with depth testing on and depth and colour writes off. For each fragment, change the pixel's stencil value instead.
3. Read the stencil afterwards: zero means lit, anything else means shadowed.

**Z-pass.** Count only volume faces that pass the depth test, those in front of the visible surface: add one for a front face (the ray from the eye enters the volume there), subtract one for a back face (it leaves). Follow the ray from the eye to the surface point. A volume it passes clean through is entered and left, adding nothing. A volume that contains the surface point is entered but not left before the ray stops, adding one. So the count is the number of volumes containing the point.

That argument needs two things: the eye must start outside every volume, and every face in front of the surface must actually be drawn. If the eye is inside a volume, its entry was never seen; if the near plane cuts a volume, the faces it clips away are lost. Either way the count is off by one and whole areas flip between lit and shadowed.

**Z-fail** (known as Carmack's reverse) runs the same argument from the other end. Count faces that fail the depth test, those behind the surface: add one for a back face, subtract one for a front face. Follow the ray from the surface point outward to infinity instead: it leaves every volume containing the point exactly once more than it enters. That works wherever the eye is, as long as every volume is closed and nothing behind the surface is clipped. This cart's volumes are closed by construction (section 3), as long as their corners are welded with care (section 6), which tests check from thousands of light positions, and its projection has an infinite far plane, so nothing is clipped behind.

**One draw does both halves of the count** (the volume pipelines in `renderer.rs`). Culling is off, so a volume's faces rasterize whichever way they face. The GPU tells front from back by winding: a volume's triangles are wound counter-clockwise seen from outside, so a face seen from outside is a front face. The stencil state has separate operations for front and back faces, so one draw adds for one and subtracts for the other: on the depth test's pass for z-pass, on its fail for z-fail. Depth is tested but never written, so volumes hide neither each other nor the scene, and colour isn't written at all.

Z-pass is cheaper because volume fragments hidden behind the surface are rejected early, before they touch stencil, while z-fail has to process exactly those. So the cart uses z-fail only for the volumes that need it, and z-pass for the rest. Both add into the same count, since each volume contributes its own +1 or 0 independently.

Which volumes need it follows from where z-pass breaks: a volume containing the eye, or one the near plane cuts. Both mean the volume reaches into the pyramid from the eye to the near-plane rectangle, as the eye is its apex and the visible part of the near plane its base. A convex volume that doesn't touch that pyramid can't break z-pass. So the camera builds the pyramid as a convex hull of its own, slightly oversized (`near_pyramid` in `camera.rs`), and `touches` in `main.rs` tests each volume against it:

1. **Bounding boxes first.** Most volumes are nowhere near the eye, and two boxes overlap or don't in six comparisons.
2. **Then a separating-axis test** (`ConvexHull::intersects`). Two convex hulls are apart exactly when some axis separates their projections, and it's enough to try each hull's face normals and the cross product of every pair of their edges. It projects every vertex onto every such axis, which is why the box test goes first.

Details worth knowing:

- **Wrapping ops.** Volumes overlap and arrive in any order, so a back face can be counted before its front face and take the count below zero for a moment. Wrapping increment and decrement make that harmless. The stencil is 8 bits, so 256 volumes containing one point would wrap back to zero and read as lit; this scene never comes close.
- **Overlap is free.** A point inside three volumes reads three, which is as shadowed as one. Interpenetrating casters need no special case, and section 6 turns this into a tool.
- **One light at a time.** Each light clears the stencil, counts its own volumes, then shades its light where the count is zero, with a depth test of `Equal` against the base pass so only the visible surface is lit. A scissor rectangle around the light's box keeps both steps to the part of the screen the light can reach.

Try the **counts** debug view (C, twice): every light's count as a heatmap, added together. A point every light reaches reads zero, and each light it's shadowed from adds at least one. A stripe or speck whose count differs from its surroundings is a volume that's open, doubled, or losing a depth tie.

## 3. Building one volume as a plane set

The classic method finds a mesh's silhouette edges, extrudes them away from the light to infinity, and stitches caps on. This cart takes advantage of its casters being **convex brushes**, the way TrenchBroom and the Quake family describe level geometry: each brush is the intersection of a handful of half-spaces, given as planes.

For a convex brush and a point light, the shadowed region is itself convex, and it's the intersection of three groups of half-spaces (`shadow_volume` in `shadow.rs`):

1. **The front cap: behind every lit face.** A face is lit when the light is in front of its plane. A ray from the light enters a convex brush through a lit face and, past that point, is either inside the brush or behind it, so "behind every lit face" is exactly "past where the light's rays enter the brush".
2. **The sides: inside one plane per silhouette edge.** A silhouette edge is one between a lit face and an unlit face. The plane through it and the light bounds the cone of rays that hit the brush at all. Inside every such plane is inside that cone.
3. **The back cap: inside the light's box.** Every light in the cart has an axis-aligned box bounding its influence. Its six planes close the volume, so it's finite.

Because every piece is a half-space, the volume is just another plane set, and the same code that turns a brush's planes into polygons (`ConvexHull` in `hull.rs`) builds it. The result is a closed convex polyhedron with no infinite vertices and no stitching, which is why z-fail can be used anywhere. Floating point still needs care where planes nearly coincide, which sections 5 and 6 cover.

The volume includes the brush's own interior. That costs nothing, as nothing inside a solid brush is ever visible.

### The light's box

The back cap makes each light's box part of the algorithm, not only a way to save work:

- **It has to bound the light.** Volumes stop at the box, so a surface outside it lies in no volume, and its count would read zero: lit, whatever stands between it and the light. So the light pass masks its light to the box (`fs_light` in `scene.wgsl`), and nothing outside is lit at all.
- **Surfaces lying on its boundary need a little slack.** A ceiling that a shop lamp's box ends at has its position interpolated from vertices exactly on the box's boundary, and rounding puts each pixel a hair either side, so the light drops out in specks. The mask lets the light a centimetre past the box (`BOX_SLACK`). The price is a centimetre-thin band past the box where the light reaches but no volume does, which in practice holds only those boundary surfaces themselves.
- **Smaller is cheaper.** Everything a light does is confined to its box: the screen rectangle its passes are scissored to, the brushes that can cast for it, and how far their volumes reach. `PointLight::fitted` shrinks every box to the scene's bounds and to the reach of the light's falloff, past which it adds nothing, so fitting changes no pixel. Nothing in the construction needs the light inside its own box, so a fitted box may not even hold its light.
- **What's outside every light needn't cast.** The enclosure's walls (`enclosure` in `scene.rs`) receive light and cast nothing: every light is inside them, so their shadows would fall outside, where nothing is lit.

Why the front cap is the lit faces themselves, not pulled back inside the brush: an inset front cap drops the shadow wherever the brush is thinner than the inset, such as the thin end of the wedge where it meets the floor, leaving a lit gap at the contact. The price is that the cap is exactly coplanar with lit surfaces the camera sees, the first of several depth ties, which section 4 covers.

### From planes to polygons

Brushes and volumes alike arrive as planes, and drawing, silhouettes and stencil all need polygons. `ConvexHull`'s builder (`build` in `hull.rs`) gets them in four steps:

1. **One huge square per plane.** Each plane starts as a square lying in it, two million units across (`base_polygon`), wound counter-clockwise seen from outside, the side the normal points to.
2. **Clip it by every other plane** (`clip_polygon`, the Sutherland–Hodgman step). Walking the polygon's sides in order, a corner behind the clipping plane is kept, and where a side crosses the plane a new corner goes in at the crossing. The solid is behind every one of its planes, so what survives all the clips is exactly that plane's face. A plane whose square clips away to nothing bounds nothing, so it's redundant and gives no face. Points within 1e-6 of a plane count as on it, so a corner lying on a third plane isn't cut into two.
3. **Weld the corners** (section 5), so faces meeting at a corner index one shared vertex.
4. **Pair up the edges** (`build_edges`). Every face lists its corners counter-clockwise seen from outside, so two faces sharing an edge walk it in opposite directions: one from a to b, the other from b to a. Matching each side with its reverse finds every edge, and the two faces on it.

That pairing is what makes silhouettes cheap. A silhouette edge is one whose two faces disagree about the light, one lit and one not, so `shadow_volume` just walks the edge list. It's also the closedness check: in a closed hull every side finds its reverse, and the test `every_volume_is_closed` checks exactly that, with Euler's formula besides.

## 4. Depth ties, and the depth bias

A **depth tie** is a volume face lying exactly on a visible surface. The depth test then compares two equal values, and which side wins comes down to rounding, pixel by pixel. With z-pass, a front cap that wins the tie against its own lit face counts that face as inside the volume: the brush shadows itself in speckles.

The volume pipelines carry a **depth bias** that pushes every volume fragment slightly away from the camera, so a volume face lying on a surface consistently loses. With reversed Z, "away" means smaller depth, so the bias values are negative. It has three parts (`VOLUME_BIAS` in `renderer.rs`), each there because of a bug, and front caps get a variant:

- **A constant term**, in steps of the depth format's precision, for faces seen head-on.
- **A slope term**, which grows as a face turns edge-on, because the depth across one pixel of an edge-on face changes so fast that a fixed step isn't enough. Without it, distant floors seen at a grazing angle shadowed themselves through their own caps.
- **A clamp** on the total. Slope bias grows without limit as a face turns edge-on, and there it's very sensitive to tiny differences between nearly coplanar triangles. Two volumes meeting on a shared plane got visibly different offsets, and lit specks appeared where their shadows met, on the plate the brick wall shadows.

Front caps get the same bias without the clamp (`CAP_BIAS`), drawn by pipelines of their own: `shadow_volume` puts the cap's faces first in each volume, and the renderer draws that leading range separately. With the clamp, caps could win their tie again. Where a lit face gained corners from the T-junction step, or the light's box clipped its cap, the cap and the surface are different triangles in the same plane. Seen at a glancing angle, the face's depth changes by far more than the clamp across one pixel, their rounding differed by more than the clamp, and the brick wall's lit face showed dark specks.

Two arguments make the unclamped cap bias a fix rather than a tuned value:

- **It always covers the rounding.** Two triangulations of one plane differ only by rasterization rounding, and almost all of it comes from snapping vertex x and y to the subpixel grid. A vertex moves at most one subpixel step, and the depth there changes by at most the face's depth change per pixel, `m`, times that step; inside a triangle the error is interpolated from its vertices, so it's no larger anywhere. Vulkan guarantees at least 4 subpixel bits, so each triangulation is off by at most `m`/16, and the two differ by at most `m`/8. The slope term pushes by `m` itself, eight times that, at any angle, as long as no clamp caps it.
- **It can't break a correct count.** A cap never needs to win a depth test: any ray that reaches a point of the cap meets the caster's own surface at that point, so the cap can at most tie. Pushing caps back any distance changes no correct count.

Side faces keep the clamp. Its value is a tuned one, not derived like the caps' bias; section 8 shows what removing it does.

Bias is a blunt tool. Too much and shadows detach from the casters that make them, and it can't fix ties between two volumes, only between a volume and a surface. Worse, an unclamped bias can hide a cap that isn't on its surface at all: section 8, exercise 4, shows a broken design that the captures no longer reveal, and only the tests catch. So the next two sections are about making the geometry right, checked by tests on positions rather than by eye, so the bias only has to settle genuine ties.

## 5. Welding, and why caps must follow it

A hull builds each face by clipping a huge square on the face's plane against every other plane (`hull.rs`). Faces meeting at a corner each compute that corner separately, and in floating point they rarely agree to the last bit. A crack between two faces of one brush would let light through, so every corner is **welded**: all faces meeting there then share one exact vertex. There are two ways to weld, for two kinds of hull:

- **Authored brushes**, the level as a map gives it, snap every corner to a grid of 1/1024 units (`ConvexHull::authored`), as an editor like TrenchBroom places them on a grid.
- **Hulls built in the engine**, shadow volumes among them, merge corners closer than `WELD_DISTANCE`, a tenth of a millimetre, and keep their float positions. Nothing they're built from lies on a grid, so snapping would only move their corners. The weld distance is derived in `hull.rs`: the worst rounding a corner picks up, scaled by how nearly parallel two planes can be and still count as distinct.

Movers are authored at rest and then only translated (`ConvexHull::translated`), never rebuilt, so their shape is exact wherever they are.

Snapping moves corners by up to half a grid step. On an axis-aligned face authored on the grid nothing moves, but on a face at an angle, like the wedge's ramp or the octagonal pillar's faces, the snapped corners are no longer exactly on the face's authored plane. A face turned about one axis stays planar; one turned against every axis generally doesn't. The wedge's ramp is turned against every axis, yet happens to stay planar: its corners are symmetric about its centre, so they round by opposite amounts and its two level edges stay parallel. The surface you see is drawn through the snapped corners. Three rules keep the front cap on that drawn surface:

1. **Cap planes go through the drawn corners** (`cap_planes` and `ConvexHull::welded_plane`), not along the authored plane. An authored-plane cap floats in front of the drawn face by the snap offset. Worse, it meets the side planes, which pass through the drawn corners, away from those corners, by the offset divided by the angle between the planes. When this was found, half a grid step put a corner 6 mm out where a light grazed the lift; section 8, exercise 2, shows it today on a window bar.
2. **Corners near a caster vertex become that vertex exactly** (`from_planes_anchored`). A volume computes its cap corners afresh from its own planes, so they match the caster's vertices only to rounding: in this scene, under a micrometre. Anchoring makes them exact. A face the snap leaves non-planar has a cap plane that misses some of its corners, so its cap corners can land much further off; any volume corner within four grid steps of a caster vertex is taken to be that vertex. It costs a short search per corner.
3. **Caps are triangulated like surfaces.** Different triangulations of the same non-planar quad put different depths inside it, so both fan from the face's centre (`ConvexHull::triangles` and `SurfacePolygon::triangles`). That difference is geometric, and seen head-on no bias covers it. On a planar face, different triangles differ only by rounding, which `CAP_BIAS` covers (section 4), so caps can stay as they are where the T-junction step gave the surface extra corners.

A test, `caps_sit_on_their_casters`, checks from every light, along the moving light's path and along both movers' travel that no volume corner lands near a caster vertex without being exactly it, and that no squarely lit cap reaches past its caster.

## 6. The side tilt: overlap without moving the caps

### The problem: casters that meet

Two casters often share a face plane: a door closed in its doorway, a brick against its neighbour, a lift flush with a canopy. If the light lies in that shared plane, which grid-snapped maps make likely, neither touching face is lit, and both volumes get a side plane through the same edge. Their shadows on a receiver meet exactly along the line where that plane crosses it.

At those pixels the receiver is a depth tie with two volume faces at once: one volume's exit face and the other's entry face. If the rounding goes one way for the first and the other way for the second, the point counts as inside neither, and a thin lit crack runs through the shadow. Even when the two side faces lie in exactly the same plane, they're different triangles, so the rounding differs: the **seam** viewpoint, with the fix below turned off, shows a dotted lit line where the two shadows meet. With a mover against the world it's worse: the planes are never quite identical, so the gap between them is real, just rounding-sized.

### The fix: overlap, since overlap is free

Stencil only asks whether the count is zero, so making every volume slightly bigger costs nothing where volumes overlap. Two neighbours that overlap a little no longer share a boundary, so there's no tie to lose. The question is how to grow a volume.

### Pushing the planes out, and why it failed

The obvious way, and what the headless version this cart came from did, is to push each side plane outward by a small distance (1/1024 units). Overlap is then the same everywhere.

The trouble is where the push moves the front cap's corners. A cap corner is where the cap's planes meet the side planes. Push a side plane out, and the corner slides along the cap plane, away from the caster's vertex, by the push divided by the sine of the angle between the two planes. The headless version welded volumes to the grid too, so that corner was snapped on its own, separately from the caster's vertex, and on a face at an angle the two landed on different grid points. The cap's polygon is no longer the drawn face's polygon; it's tilted against it, standing in front of it by up to about a grid step, which was dozens of times what that version's depth bias covered. The brush shadowed itself: the wedge's whole ramp went dark, and a face of the octagonal pillar with it.

Snapping the corners back onto the vertices (rule 2 of section 5) did relight the ramp, but it treats the symptom. The slide grows as the angle shrinks, so at grazing angles a corner lands further out than any sensible snapping radius: with the push, the test still finds one 4.7 mm off, from the warm light. And a corner snapped back while its side plane stays pushed leaves that side face bent.

### Turning the planes instead

The cart **turns** each side plane outward about its own silhouette edge (`SIDE_TILT`, 1/1024 radians). Here is the construction, for a silhouette edge from corner a to corner b and a light at L:

1. Take the edge's direction, e, and the direction from the edge to the light within the side plane, t: the part of L − a perpendicular to e, normalized. Both e and t lie in the side plane.
2. Take the plane's outward unit normal, n, perpendicular to both and pointing away from the brush.
3. The turned plane passes through a with normal n + τ·t, for a small τ (normalized afterwards).

Why it works:

- **The edge stays on the plane.** For any point p on the edge, p − a is along e, and both n and t are perpendicular to e, so the turned plane still contains the whole edge. The cap's corners are the edge's endpoints, so they don't move at all: no sliding, no separate welding, nothing for the cap to tilt against.
- **The volume widens past the edge.** Take a point a distance s past the edge, away from the light, and a height h outside the original plane. Its distance outside the turned plane is h − τ·s (before normalizing), so it's inside whenever h < τ·s. The volume gains a thin wedge that opens at τ per unit of distance: a millimetre at a metre. Two neighbours that both turn overlap by twice that.
- **It narrows on the light's side, where nothing is lost.** Between the edge and the light, the turned plane cuts inward by τ per unit. But the lit face next to the edge, F, contains the edge and has the light in front of it, so that whole half of the side plane lies in front of F, outside the front cap. The volume was already bounded there by F, not by the side plane.
- **Shadows grow, invisibly.** Each shadow's edge moves out by about a thousandth of its distance from the caster's edge. A post's shadow 3 m long is 6 mm wider at its far end, 3 mm on each side.

### The limit on grazed faces

The last point assumes the turned plane stays on its side of F. Call the angle between the side plane and F θ. Turn by more than θ and the plane passes over F, cutting it out of the cap. That happens whenever the light only grazes F, like the fixture 2 mm under the canopy, or the lift rising to sit level with it. The cap's corners are then lost, and the volume's end near the caster is formed by nearly coplanar side planes meeting each other, at corners that are numerically ill-conditioned and drift off the caster.

The angle has a cheap closed form. The side plane holds the edge and the light; F holds the edge. If the light is a distance r from the edge's line and a height h above F's plane, then sin θ = h / r. The cart turns each edge by the smaller of `SIDE_TILT` and half of that sine. Half, rather than all of it, so the turned plane stays clearly apart from F, instead of coming so close to it that the two can't be told apart (below). A squarely lit edge, such as the door's, where F faces the light head-on, keeps the full turn.

### How the tilt interacts with duplicate planes

Before the tilt, a light lying in a face's plane gave every silhouette edge on that face the same side plane, and the hull builder had to merge such duplicates, or each copy became a face counted twice. Turned about different edges, those planes now differ by about the turn, a thousandth of a radian. The duplicate test was loose enough to merge them, and merging let the cap overhang its caster by several millimetres, so the hull builder now merges only planes that truly coincide (`PARALLEL` in `hull.rs`, within about 4.5e-5 radians), such as a light's box sharing a lit face's plane.

The turn also keeps those planes well apart. Untilted, a light just off an unlit face's plane gives its silhouette edges side planes that nearly coincide without quite doing so: where the moving light passes 50 micrometres under the lintel over the door, two came 6e-5 radians apart, just past `PARALLEL`. They met in a sliver thinner than the weld distance, welding collapsed it, and the volume was left open. Turned about their own edges, they're a thousandth of a radian apart.

The opposite case is a side plane that is nearly its own lit face's plane. It comes from a light grazing that face, where the limit above leaves almost no turn. Both planes hold the edge, so near the caster they are one plane, and keeping both leaves the same kind of sliver. `shadow_volume` drops such a side plane, comparing only the two normals, against `PARALLEL`. Comparing the planes' distances from the origin as well would be a mistake. Two planes through the same edge whose normals differ by δ have distances that differ by about δ times the edge's distance from the origin, so any tolerance on that difference holds near the origin and fails further out. `every_volume_is_closed` runs the whole scene again kilometres from the origin to catch exactly that.

## 7. What's still not solved

The tilt and the rules above fix every failure the tests and captures have found. These are the cases they don't cover, roughly from most to least likely to matter.

1. **The overlap vanishes at the edge.** It's τ times the distance past the edge, so a receiver crossing the shared plane right beside the casters gets almost none: at 1 cm past the edge, about 10 micrometres. The **seam** viewpoint is the harshest case in the scene: two thin slabs of different heights, flush, with a light exactly in their shared plane, so the floor just behind them sees the smallest overlap anywhere. Captured with the turn, it's clean; with no turn, it cracks (section 6), so even this smallest overlap is enough here. An earlier version of this cart, which snapped volume corners to the grid, showed no crack there even with no turn: a result that hangs on rounding can change when anything else changes, which is why the turn is there rather than relying on exactly matching planes. The case that could still crack is planes that only nearly match, such as a mover sliding past a wall, with a receiver within centimetres of the shared edge. A small push restricted to side planes would help there, but a push moves cap corners again (section 6), so it would need the anchoring of section 5 to hold. MSAA would turn a dropout into partial coverage.
2. **Grazed faces get less overlap.** The turn is limited to half the grazing angle, so where two casters meet along an edge of a face the light barely grazes, their overlap is that much smaller. The light those faces receive is just as small, but the receiver behind the seam may be lit squarely.
3. **Extremely grazed faces lose their side planes.** When the light grazes a lit face so closely that a side plane on its edge comes within `PARALLEL` of the face's plane, that side plane is dropped (section 6), and the volume gains a wedge past the edge no wider than that angle: about 45 micrometres per metre. Anything lying there is lit at a negligible angle.
4. **Turned faces with T-junctions.** Caps fan from the centre of their own corners; surfaces fan from the centre of theirs, which includes corners the T-junction step inserted (README, T-junctions). On a face that snapping has left non-planar and that also gained inserted corners, the two centres differ and the cap can stand slightly in front of part of the face. Every face in this scene stays planar, so nothing shows it. Fanning surfaces from their original corners' centre would close it.
5. **Movers only slide.** A mover is translated, never rebuilt, so its shape and its texture stay exactly as authored at rest (`movers_keep_their_rest_uvs`). A mover that turned would have to be rebuilt from its planes each time, welded by distance like any hull built in the engine, with its UVs taken in its own turned frame.
6. **Depth formats differ.** The cart asks for `Depth24PlusStencil8`, which is 24-bit fixed point on some GPUs and 32-bit float on others (README, depth format). The bias's constant term scales with the format, and fixed point loses reversed Z's even precision. Check the seam and the door on both kinds.
7. **A light in line with an edge** makes that edge's side plane undefined; it's skipped, and the neighbouring side planes bound the cone. **A light inside a brush** casts nothing from it; the test that keeps the scene's lights clear of every brush exists so this never happens by accident.
8. **Only convex casters.** Concave geometry has to be split into convex pieces first, which brush-based maps already are. Overlapping pieces are fine, as section 2 shows.

## 8. A tour, and things to break

The viewpoints (2 and 4 to step) are set up as exhibits, in this order:

1. **Overview.** The whole room. The wedge's ramp, at the front, is the face that used to shadow itself (section 6).
2. **In shadow.** The camera stands in the tall box's shadow. Switch to the volumes view (C): each volume adds green when counted with z-pass and red with z-fail. The tall box's volume from the warm light holds the eye, and so does the partition's from the corridor light, so those two are counted with z-fail, and their faces surround the eye: their red tints the whole screen, the walls included, under the green of every other volume.
3. **Fixture.** A light 2 mm under the canopy: the grazed-face case, with the canopy still casting.
4. **Above the fixture.** The top quarter of the column, above the fixture's plane, must stay unlit.
5. **Brick wall.** Run with `SHADOWS_EDGES` set, for the edge overlay, to see each brick, and the corners the T-junction step inserted.
6. **Wall's shadow.** Many bricks' volumes meet on the plate. In the counts view, no point inside the shadow should read zero. It isn't evenly shaded: the moving light reaches the plate as well, so its shadows of the bricks land there too, and the view adds every light's count, giving a patchwork.
7. **Window.** Strike lightning (Tab and F): 6 cm bars, a pixel or two wide, casting through the window.
8. **Door.** The corridor light lies in the plane where the closed door meets its jamb: the shared-plane case the tilt exists for.
9. **Lift.** It rises until it's flush with the canopy, a grazed face on a mover.
10. **Seam.** The tilt's weak spot, from section 7.

Each of these changes makes a test fail, which is the quickest way to see why each rule exists. Run `cargo test -p shadows` after each, and undo it afterwards.

1. **Loosen what counts as the same plane:** `PARALLEL` in `hull.rs` to 1e-6, and the distance planes may differ by, in `from_planes`' duplicate check, from `WELD_DISTANCE` to 1e-2. `caps_sit_on_their_casters` finds the canopy's cap overhanging its edge, from the warm light, which lies in the canopy's north face plane.
2. **Use the authored plane for caps,** in `cap_planes`. The test finds a window bar's cap reaching a millimetre past the bar's end, from the cool light, and `every_volume_is_closed` finds a brick's volume open, from the light on the wall.
3. **Remove the limit on grazed faces,** turning every edge by the full `SIDE_TILT`. The test finds a corner 6 mm from a vertex of the lift, where the moving light passes 4 mm below the level of its underside, and another volume is left open.
4. **Push the side planes out by 1/1024 instead of turning them.** The test fails at once, on the first static light, with a corner 4.7 mm from a caster vertex, and a volume is left open. Also use the authored cap planes and remove anchoring (`from_planes` in place of `from_planes_anchored`), which is how the headless version stood. It lost the wedge's whole ramp to self-shadowing, and before caps had their own bias this cart showed the octagonal pillar's near faces dark from viewpoint 2. Now frame capture (README) shows nothing wrong there: the unclamped cap bias pushes the misplaced caps behind their faces too. The geometry is just as broken, which is why the tests check positions rather than pictures.
5. **Drop the side-plane check against the lit face** in `shadow_volume`. A volume from the moving light is left open, where it grazes the underside of a window bar.
6. **Set `SIDE_TILT` to 0.** The door's overlap test fails, and a volume is left open where the moving light passes within a fraction of a millimetre of an unlit face's plane (section 6). Frame capture shows what the overlap is for: a dotted lit crack where the two slabs' shadows meet, from viewpoint 10, and a lit pixel where the door's and the jamb's meet, from viewpoint 8.

One change is subtler, which is a lesson of its own:

- **Removing anchoring alone** fails `caps_sit_on_their_casters` only because the test asks for exact vertices: no cap corner is a micrometre off, because every face in the scene stays planar after snapping (section 5, rule 2).

Two more fail no test and show only on screen, because what they break is rasterization, not geometry. Use frame capture to see them:

- **Give caps the clamp,** setting `CAP_BIAS` to `VOLUME_BIAS`. Dark specks appear on the brick wall's lit face seen at a glancing angle, the acne of section 4. Capture it with `SHADOWS_CAMERA=19.6352,-0.8637,2.5858,162.375,-4.345,55.0`.
- **Take the clamp off the side faces,** setting `VOLUME_BIAS`'s clamp to 0. Lit specks appear inside the bricks' shadow on the plate, from viewpoint 6, and shadow edges across the scene shift by a pixel.

## Further reading

- Cass Everitt and Mark Kilgard, *Practical and Robust Stenciled Shadow Volumes for Hardware-Accelerated Rendering* (2002): z-fail, infinite far planes, and why closed volumes matter.
- Doom 3 (id Software, 2004) shipped stencil shadow volumes for an entire game; its source release shows the classic extruded approach this cart replaces with plane sets.
- Brandon Lloyd, Jeremy Wendt, Naga Govindaraju and Dinesh Manocha, *CC Shadow Volumes* (2004): culling casters whose shadows land on nothing visible, and clamping volumes to the receivers, to cut the fill that dominates the cost.
- [shadows_hybrid](../shadows_hybrid/README.md): the same counting with the classic extrusion as well, built on the GPU for whatever moves, and deferred shading. Its [guide](../shadows_hybrid/guide.md)'s "Extruding on the GPU" walks through building a volume that way, to compare with section 3 here. [Shadow volumes](../../docs/notes/shadow-volumes.md) in the docs measures what each choice costs.

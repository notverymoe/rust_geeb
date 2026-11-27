# Milestone 2a: presentation paths

**Milestone 2's question:** does the virtual framebuffer look right on every platform and scale factor?

**This part's subgoal:** the framebuffer reaches every surface correctly encoded, and survives surface loss.

**Status:** done, 2026-11-27 to 2026-11-28. The answer is in the brief's "Measured results".

**Builds on:** 1.

**Dependencies:** none new.

Milestone 2 was split into 2a and 2b on 2026-11-27; 2b handles scaling and resizing. Both share `02-decisions.md` and `02-claude.md`.

## Done when

- The present state is split into the framebuffer and the presenter. The presenter's pipelines are rebuilt when the `PresentTarget` changes (D7). Its bind group is tagged with the framebuffer's generation, ready for replacement (`later-decisions.md`, D14), though nothing in milestone 2 changes the generation.
- The present sRGB-encodes the framebuffer's linear light onto 8-bit surfaces: through an `*Srgb` format where the surface offers one, and in the shader otherwise (D6). Checked on web (Firefox and Chrome) and native, with no banding or crushed darks.
- A texture uploaded before a surface recreation is drawn again afterwards.

The framebuffer stays a fixed 640×360 here, stretched over the surface as it is now. Scaling and letterboxing are 2b's.

Checking whether Firefox honours canvas `viewFormats` moved to `later-decisions.md` (D15) on 2026-11-27: D6 doesn't use them, so nothing in milestone 2 depends on the answer.

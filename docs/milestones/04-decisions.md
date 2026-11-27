# Milestone 4: decisions

Decisions not yet recorded in the brief or the plan. Outcomes only; delete an entry once it's recorded elsewhere. Numbers are never reused.

Next number: D6.

D1–D3 (Vulkan only, the hal path, scRGB on NVIDIA) are in `CLAUDE.md` and the brief, and D4 (the Wayland headroom default) is in the plan, 2026-11-25.

## D5: the framebuffer's primaries (2026-11-27)

- **The framebuffer's primaries are BT.709** (the sRGB primaries), in every output mode. Colours outside BT.709 are negative components, as in scRGB, so wide gamut stays reachable. Blending and primaries conversion are both linear, so the choice only matters where something is clipped or tonemapped.
- **The PQ path converts to BT.2020 before clipping and encoding:** scale to content nits, apply the BT.709 to BT.2020 matrix (ITU-R BT.2087), clamp at 0, then PQ-encode. Without the matrix, BT.709 values are read as BT.2020 and come out oversaturated. The brief's present formula leaves this step out.
- **scRGB needs no matrix:** negative values pass through to the compositor. **SDR** clamps to [0, 1] in BT.709.
- **Test:** milestone 4's white-patch test adds a saturated colour patch beside the white one, so a missing or wrong matrix shows at once.
- **Cart docs:** 8-bit sRGB textures can't hold wide-gamut colours, and a shader that saturates its output discards them.
- **To record at close:** the brief's "Framebuffer convention" bullet gets the primaries, and its present formula gets the matrix step.

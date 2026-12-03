# Tonemapping

**Checked:** 2026-11-27. **For:** B9, which ships one simple curve; the rest are compared later on Blackout's lit scene.

## Requirements

- **Input** is linear BT.709, with negatives for wide gamut.
- **Output** targets the headroom (1.0 on SDR), with one function for SDR and HDR.
- **As authored below a knee,** hue-preserving, with a path to white for bright, saturated light.
- **Scene peak,** where needed, is a smoothed high percentile (about the 99.9th) of maxRGB from the histogram, not the frame maximum, which pumps.

## Candidates

- **Knee with crosstalk** (the maintainer's): `out = M⁻¹ · knee(M · c)`.
  - `M` mixes a fraction α (about 0.05) of each channel into the others, as in BT.2446 Method C and AgX. `M⁻¹` comes from the CPU, since WGSL has no inverse.
  - `knee` is the identity up to the knee, then a soft roll-off (in PQ or log) to the headroom. Above the knee, compressing each channel inside the crosstalk whitens highlights.
  - To check: hue skew as α changes; a final clamp after `M⁻¹`.
- **GT7** (SIGGRAPH 2025, MIT sample of about 500 lines, used in BeamNG):
  - It works in ICtCp or Jzazbz and covers SDR, scRGB and HDR10.
  - It needs BT.709 ↔ BT.2020 conversions and a guard for negatives (its PQ encode makes NaN).
  - It's physically scaled (1.0 = 100 nits, a fixed 250-nit paper white).
  - It has a toe and a 40% per-channel blend: a look, not "as authored".
- **BT.2390 EETF on maxRGB** (libplacebo's default):
  - A Hermite roll-off in PQ, 1:1 below the knee.
  - maxRGB scaling keeps colour ratios, negatives included.
  - It needs a source peak and has no path to white.
- **Jzazbz shoulder** (drafted for GEEB):
  - Lightness: `j_out = j_peak − span² / (j − j_knee + span)`, with `span = j_peak − j_knee`. It has slope 1 at the knee and needs no measured peak. Knee about 0.75 × paper white.
  - Chroma: a and b scaled together (hue exact) by `j_out / j × 1 / (1 + whiten × lost)`, where `lost = (j − j_out) / span`. That whitens strongly on SDR and gently on HDR.
  - The back end clips gamut toward grey of the same luminance.
  - To check: bright blues (Jzazbz shifts the blue hue), the `whiten` strength, and f32 precision at low luminance.

## Set aside

- **Khronos PBR Neutral:** needs non-negative input; SDR only.
- **ACES 1.x:** hue skews.
- **ACES 2.0 and OpenDRT:** heavy to port.
- **SomewhatBoring:** blows up on negatives.
- **Tony McMapface:** an SDR LUT.
- **Frostbite:** no reference code.

## Related

- **MSAA in HDR:** a hardware resolve averages before the tonemap, so one bright sample dominates its pixel and the edge aliases again. A custom resolve weighting each sample by `1 / (k + maxRGB)` (Karis) fixes it. It needs the multisampled texture stored and bound, which gives up the on-chip resolve on tilers. So: the hardware resolve by default, the weighted one as an opt-in.

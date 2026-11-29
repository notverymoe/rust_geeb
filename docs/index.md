# GEEB docs index

The one place that maps the docs. Other docs refer to each other only where the reader needs it, and each fact lives in one doc.

**Source of truth, in order:** the code, then `CLAUDE.md`, then the brief, then the milestone files (plans, decisions, working notes), then the notes.

**Current milestone:** 2b (`milestones/02b-scaling.md`), from 2026-11-28. Milestone 2 was split into 2a and 2b on 2026-11-27; both share their to-do list, `milestones/02-claude.md`, and their decisions, `milestones/02-decisions.md`. 2a finished on 2026-11-28, and milestone 1 on 2026-11-26.

## Core

- **`CLAUDE.md`** (repo root): standing rules, and how the assistants work.
- **`design-brief.md`:** the design, scope, the milestone table with one line per milestone, measured results, and open questions.
- **`adapter-diagnostics-notes.md`:** milestone 1's diagnostic runs and results.

## Milestones

Each milestone can have three files:
- `NN-name.md`: the plan (question, dependencies, done-when, status);
- `NN-decisions.md`: decisions not yet in `CLAUDE.md`, the brief or the plan, including work handed over from other milestones, with the date and source. Entries are deleted once recorded elsewhere (handed-over tasks usually go straight into the plan, marked "from milestone N"), and numbers are never reused, so each file keeps its next number;
- `NN-claude.md`: the working notes and to-do list, for the current milestone only.

A milestone that grows splits into lettered parts (see the brief's "Milestone plan"): each part has its own plan, `NNx-name.md`, and the parts share `NN-decisions.md` and `NN-claude.md`.

Work with no milestone yet goes in `later-decisions.md`.

| # | Milestone | Plan |
|---|---|---|
| 1 | Runtime skeleton (done) | `01-runtime-skeleton.md` |
| 2a | Presentation paths (done) | `02a-presentation-paths.md` |
| 2b | Scaling and resizing | `02b-scaling.md` |
| 3 | Frame timing baseline | `03-frame-timing.md` |
| 4 | HDR output | `04-hdr-output.md` |
| 5 | Device loss | `05-device-loss.md` |
| 6 | Android bring-up | `06-android-bring-up.md` |
| 7 | Lifecycle events | `07-lifecycle-events.md` |
| 8 | WASM size baseline | `08-wasm-size.md` |
| 9 | Async loading | `09-async-loading.md` |
| 10 | Audio on web | `10-audio-on-web.md` |
| 11 (later) | Basis on WASM | `11-basis-on-wasm.md` |
| – | Carts after the milestones | `carts.md` |
| – | Later | `later-decisions.md` |

A milestone gets `NN-decisions.md` once it has had a decision. Open entries as of 2026-11-27: milestone 2 (shared by 2a and 2b), milestone 5 (when the DOM error hook shows), milestone 7 (cancelling a close) and "Later"; the other decisions files are stubs that only keep the next number.

## Notes

Outcomes from research, and the dependency notes: pinned versions, feature gotchas, the facts GEEB depends on, hazards and plans. Each note starts with the date it was checked. Notes for later milestones are short summaries, with the full detail in `notes/detail/`.

**Platform:**
- `notes/wgpu.md`: the wgpu 30.0.2 API facts GEEB relies on, colour spaces, and known bugs.
- `notes/winit.md`: winit beta.4's event loop, XWayland pacing, web behaviour, and Wayland frame pacing (milestone 3).
- `notes/web.md`: WebGPU support per browser, logging, clocks and user activation, and web saves (milestone 7).
- `notes/build.md`: the wasm size pipeline (milestone 8), native compile times, and cargo's unused-dependency lint.
- `notes/android.md`: Play requirements, the lifecycle and checkpoints, Back and pad input, and driver bugs (milestones 6 and 7).
- `notes/hdr.md`: HDR on Wayland and Windows through Vulkan, the luminance model, metadata, and the test matrix (milestone 4).
- `notes/hdr-platform-crates.md`: design notes for the planned `geeb_vk_hdr` and `geeb_wayland_color` crates (not written yet).

**Libraries (summary, plus detail):**
- `notes/audio.md`: Kira and cpal (milestone 10).
- `notes/images.md`: png (milestone 9).
- `notes/textures.md`: KTX2, Basis Universal, and choosing compressed formats (milestone 11).
- `notes/gamepads.md`: gilrs and the web Gamepad API.
- `notes/gltf.md`: model loading.
- `notes/collision.md`: parry and the glam version conflict.

**Summary only:**
- `notes/asset-tooling.md`: fonts, atlases and the offline pipeline.
- `notes/crates.md`: other useful crates.

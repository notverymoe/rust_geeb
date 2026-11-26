# Later: decisions

Work with no milestone yet. When it gets one, move the entry to that milestone's plan or decisions file. Numbers are never reused; D7 (the Basis format order) was resolved on 2026-11-21. Next number: D10.

## Added from milestone 1 (2026-11-25)

- **D1. Helpful WebGPU error messages,** and checking the `WebGpuUnavailable` variants. Put the hint in the top-level message, since the report prints sources after it. Draft hints, to re-check against current browsers:
  - not enabled: Firefox Nightly, or `dom.webgpu.enabled`; otherwise a recent Chrome;
  - insecure context: HTTPS, or localhost while developing;
  - null adapter on web: Firefox `gfx.webgpu.ignore-blocklist`; Chrome on Linux with AMD, the flags in `../notes/web.md`;
  - no Vulkan adapter on native: update the driver, install the distribution's Vulkan driver, check `vulkaninfo --summary`;
  - a software adapter (`DeviceType::Cpu`), a warning rather than an error: on Chrome on Linux with AMD, the flags in `../notes/web.md`. The diagnostic cart already logs this warning; GEEB doesn't yet *(added 2026-11-26, from milestone 1's third run)*.
- **D2. Whether every uncaptured error should be fatal** in release builds. Decide before the first public release.
- **D3. A separate memory-pressure cart** (a crate under `carts/`, since examples became carts on 2026-11-26), once there are carts to document for.
- **D4. The input-edge docs:** write the cart docs for "pressed means since the previous tick" (the brief's "Edges and relative input") once input exists.
- **D5. Eye adaptation can't rely on subgroups,** because Firefox doesn't offer them.
- **D6. Optional:** a wake-up closure in `WinitMailboxTx`, so the mailboxes can be unit-tested.

## Open suggestions, not yet decided

- **D8. MikkTSpace:** name one crate, either `bevy_mikktspace` or the pure-Rust `mikktspace` port.
- **D9. A `cargo-deny` ban on multiple `glam` versions,** to catch a Kira/parry split early.

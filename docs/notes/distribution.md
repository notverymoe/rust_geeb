# Distribution

**Checked:** 2026-11-21. **For:** before the first public release. Not legal advice; re-check before release.

- **Licence texts:** a game binary has to carry its dependencies' licences (MIT, Apache-2.0, BSD, Zlib and so on). GEEB should give carts an easy way to generate the notices, such as `cargo-about`.
- **Symphonia is MPL-2.0** (it comes in through Kira). Distributing it in a binary, even unmodified, means telling recipients where its source is (§3.2); a notice pointing at the published source is enough. Document this for carts.
- **Packaging:** a single executable, with assets in adjacent folders. On web, the wasm build with its assets.
- **Android:** Play's requirements are in [android.md](android.md).

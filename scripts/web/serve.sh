#!/usr/bin/env sh

# Builds a cart for the web and serves it on http://127.0.0.1:8000.
#
# Usage: scripts/web/serve.sh [cart] [profile]
#
# `cart` is a package under `carts/` (default `diagnostics`), and `profile`
# a cargo profile (default `dev`; `wasm-release` for size measurements).
# Extra cargo features can be passed in `FEATURES`. `SERVE=0` builds into
# `target/web` without serving, as `scripts/package.sh` does.
#
# The wasm-bindgen CLI must be the exact version `Cargo.lock` pins for the
# `wasm-bindgen` crate, or it refuses the module.

set -eu
cart="${1:-diagnostics}"
profile="${2:-dev}"

# Build the wasm module.
cargo build -p "$cart" --target wasm32-unknown-unknown --profile "$profile" \
    ${FEATURES:+--features "$FEATURES"}

# The dev profile builds into `debug`; every other profile uses its own name.
dir=$([ "$profile" = dev ] && echo debug || echo "$profile")

# Create the binding code. Cargo names the binary after the package.
wasm-bindgen --target web --no-typescript --out-dir target/web --out-name geeb \
    "target/wasm32-unknown-unknown/$dir/$cart.wasm"

# Deploy, then serve unless SERVE=0.
cp scripts/web/index.html target/web/
[ "${SERVE:-1}" = 0 ] && exit 0
python3 -m http.server --bind 127.0.0.1 --directory target/web 8000

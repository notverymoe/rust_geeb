#!/usr/bin/env sh

# Builds a cart for the web and serves it on http://127.0.0.1:8000.
#
# Usage: scripts/web/serve.sh [cart] [profile]
#
# `cart` is a package under `carts/` (default `diagnostics`), and `profile`
# a cargo profile (default `dev`; `wasm-release` for size measurements). The
# cart's `data/` folder, if it has one, is served at `data/`.
# Extra cargo features can be passed in `FEATURES`. `SERVE=0` builds into
# `target/web` without serving, as `scripts/package.sh` does. If
# `CARGO_TARGET_DIR` is set, it replaces `target` throughout. `ISOLATE=1`
# serves with the COOP and COEP headers that make the page cross-origin
# isolated, which browsers reward with finer timers, and which wasm threads
# need.
#
# The wasm-bindgen CLI must be the exact version `Cargo.lock` pins for the
# `wasm-bindgen` crate, or it refuses the module.

set -eu
cart="${1:-diagnostics}"
profile="${2:-dev}"
target="${CARGO_TARGET_DIR:-target}"

# Build the wasm module.
cargo build -p "$cart" --target wasm32-unknown-unknown --profile "$profile" \
    ${FEATURES:+--features "$FEATURES"}

# The dev profile builds into `debug`; every other profile uses its own name.
dir=$([ "$profile" = dev ] && echo debug || echo "$profile")

# Create the binding code. Cargo names the binary after the package.
wasm-bindgen --target web --no-typescript --out-dir "$target/web" --out-name geeb \
    "$target/wasm32-unknown-unknown/$dir/$cart.wasm"

# Deploy, then serve unless SERVE=0.
cp scripts/web/index.html "$target/web/"

# Link the cart's data folder, if it has one, where the page fetches `/data/`
# from. It's a link rather than a copy, so edits to the data show on a reload,
# and it's absolute because the target directory can be outside the repository.
# Every cart builds into `target/web`, so the last cart's link goes first.
rm -rf "$target/web/data"
if [ -d "carts/$cart/data" ]; then
    ln -s "$PWD/carts/$cart/data" "$target/web/data"
fi

[ "${SERVE:-1}" = 0 ] && exit 0

# `http.server` can't add headers from the command line, so this subclasses
# its handler. Every response says `no-cache`: without it, the server's
# `Last-Modified` alone lets browsers cache heuristically and skip the server,
# so Chrome kept reading data files that had been moved away. `no-cache` still
# stores, but revalidates every time, and an unchanged file costs a 304.
#
# With ISOLATE=1, the page loads nothing from another origin, so
# `require-corp` blocks nothing, and 127.0.0.1 counts as a secure context, so
# isolation works over plain HTTP.
ISOLATE="${ISOLATE:-0}" WEB_DIR="$target/web" python3 - <<'EOF'
import functools, http.server, os

isolate = os.environ["ISOLATE"] == "1"

class Handler(http.server.SimpleHTTPRequestHandler):
    def end_headers(self):
        self.send_header("Cache-Control", "no-cache")
        if isolate:
            self.send_header("Cross-Origin-Opener-Policy", "same-origin")
            self.send_header("Cross-Origin-Embedder-Policy", "require-corp")
        super().end_headers()

handler = functools.partial(Handler, directory=os.environ["WEB_DIR"])
print("Serving" + (" cross-origin isolated" if isolate else "") + " on http://127.0.0.1:8000")
http.server.ThreadingHTTPServer(("127.0.0.1", 8000), handler).serve_forever()
EOF

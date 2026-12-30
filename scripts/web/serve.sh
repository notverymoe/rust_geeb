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
# need. `RANGES=0` ignores requests for part of a file and sends all of it, as
# some servers do, to test that carts still load from them.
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
#
# `http.server` doesn't take range requests, which `Files::read_range` makes.
# So the reply it would send to one is turned into a reply with that part of
# the file as it's written, and everything else, such as a 304, stays as it is.
ISOLATE="${ISOLATE:-0}" RANGES="${RANGES:-1}" WEB_DIR="$target/web" python3 - <<'EOF'
import functools, http.server, os, re

isolate = os.environ["ISOLATE"] == "1"
ranges = os.environ["RANGES"] != "0"

class Handler(http.server.SimpleHTTPRequestHandler):
    # The first byte, the byte after the last, and the file's size.
    part = None

    def send_head(self):
        self.part = None
        path = self.translate_path(self.path)
        asked = re.fullmatch(r"bytes=(\d+)-(\d*)", self.headers.get("Range", ""))
        if not (ranges and asked and self.command == "GET" and os.path.isfile(path)):
            return super().send_head()
        # With `If-Range`, the browser has a part already, and wants the whole
        # file if it has changed since.
        known = self.headers.get("If-Range")
        if known and known != self.date_time_string(os.stat(path).st_mtime):
            return super().send_head()

        size = os.path.getsize(path)
        start = int(asked[1])
        end = min(int(asked[2]) + 1, size) if asked[2] else size
        if start >= size:
            self.send_response(416)
            self.send_header("Content-Range", f"bytes */{size}")
            self.send_header("Content-Length", "0")
            self.end_headers()
            return None
        if start < end:
            self.part = (start, end, size)
        file = super().send_head()
        if file and self.part:
            file.seek(start)
        return file

    def send_response(self, code, message=None):
        if self.part and code != 200:
            self.part = None
        super().send_response(206 if self.part else code, message)

    def send_header(self, keyword, value):
        if self.part and keyword == "Content-Length":
            start, end, size = self.part
            super().send_header("Content-Range", f"bytes {start}-{end - 1}/{size}")
            value = str(end - start)
        super().send_header(keyword, value)

    def copyfile(self, source, outputfile):
        if not self.part:
            return super().copyfile(source, outputfile)
        left = self.part[1] - self.part[0]
        while left > 0 and (data := source.read(min(left, 1 << 16))):
            outputfile.write(data)
            left -= len(data)

    def end_headers(self):
        self.send_header("Cache-Control", "no-cache")
        if ranges:
            self.send_header("Accept-Ranges", "bytes")
        if isolate:
            self.send_header("Cross-Origin-Opener-Policy", "same-origin")
            self.send_header("Cross-Origin-Embedder-Policy", "require-corp")
        super().end_headers()

handler = functools.partial(Handler, directory=os.environ["WEB_DIR"])
print("Serving" + (" cross-origin isolated" if isolate else "") + ("" if ranges else " without range requests") + " on http://127.0.0.1:8000")
http.server.ThreadingHTTPServer(("127.0.0.1", 8000), handler).serve_forever()
EOF

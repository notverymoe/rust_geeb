#!/usr/bin/env sh

# Builds a cart for native and web, and packs both into one archive that runs
# on another Linux machine without a Rust toolchain.
#
# Usage: scripts/package.sh [cart]
#
# `cart` is a package under `carts/` (default `diagnostics`). Both builds use
# the dev profile, like `cargo run` and `scripts/web/serve.sh`, so their results
# compare directly with runs on this machine.
#
# The archive is `target/package/<cart>.tar.gz`. Unpack it on the other
# machine and use the scripts inside:
#
# - `./run-native.sh`: runs the cart, and writes its log with Wayland's
#   protocol trace to `log-native.txt`.
# - `./serve-web.sh`: serves the web build on http://127.0.0.1:8000. Open it in
#   a browser on that same machine: WebGPU needs a secure context, and
#   localhost is the only plain-HTTP origin that counts as one.
#
# The other machine needs a Vulkan driver and the Vulkan loader, a Wayland or
# X11 session, and `python3` for the web build. The binary loads libwayland
# and libvulkan at runtime, so it needs nothing else from this machine.

set -eu
cart="${1:-diagnostics}"
target="${CARGO_TARGET_DIR:-target}"
out="$target/package/$cart"

# Build for native, then for web without serving it.
cargo build -p "$cart"
SERVE=0 scripts/web/serve.sh "$cart"

# Lay out the package. The data folder goes beside the binary, where native
# builds look for it. The web build's data is a link into `carts/`, so `-L`
# copies what it points to.
rm -rf "$out"
mkdir -p "$out/web"
cp "$target/debug/$cart" "$out/"
if [ -d "carts/$cart/data" ]; then
    cp -r "carts/$cart/data" "$out/"
fi
cp -rL "$target/web/." "$out/web/"

cat > "$out/run-native.sh" <<EOF
#!/usr/bin/env sh
# Runs the cart, writing its log and Wayland's protocol trace to log-native.txt.
cd "\$(dirname "\$0")"
echo "Running $cart. The log goes to log-native.txt."
WAYLAND_DEBUG=1 ./$cart 2> log-native.txt
EOF

cat > "$out/serve-web.sh" <<'EOF'
#!/usr/bin/env sh
# Serves the web build on http://127.0.0.1:8000. Open it in a browser on this
# machine, then save the console's messages as before.
cd "$(dirname "$0")"
python3 -m http.server --bind 127.0.0.1 --directory web 8000
EOF

chmod +x "$out/run-native.sh" "$out/serve-web.sh"
tar -czf "$target/package/$cart.tar.gz" -C "$target/package" "$cart"
echo "Packed $target/package/$cart.tar.gz"

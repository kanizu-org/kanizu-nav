#!/usr/bin/env sh
# Draws the synthetic interchange in headless browsers through the dev harness
# (`web/`) and compares every pixel with the native renderer: Chromium on
# WebGPU and on WebGL2 (SwiftShader for both), Firefox on WebGL2, and Chromium
# on WebGPU with the machine's own GPU when it has one. Each backend is its
# own wasm module. Fails on a wrong colour pipeline (the clear colour, sRGB
# encoding, blending of the translucent ghost and route x-ray), a missing
# frame, label records that do not match the DOM, a page that fetches a
# module it does not draw with (a WebGPU page fetching the WebGL2 module), a
# lost device or context the page does not come back from, a WebGPU attach
# that resolves despite a validation error, a failed WebGPU attach that does
# not reopen the package on the WebGL2 module and draw, or an older attach
# that wins over a newer one.
#
#   crates/knz-ffi/browser-smoke.sh [--skip-firefox] [--require-hardware] [--only RUN]
#
# Firefox is required unless --skip-firefox. With no hardware WebGPU adapter
# that run is skipped, loudly; --require-hardware makes that a failure.
#
# Needs wasm-pack 0.13, the wasm32-unknown-unknown target, node, a GPU adapter
# for the native reference (lavapipe will do), and Playwright, which is not a
# dependency of the repo:
#
#   (cd crates/knz-ffi/web && npm i --no-save playwright && npx playwright install chromium firefox)
#   # or: PLAYWRIGHT_MODULE=/path/to/dir-with-node_modules/playwright
#
# Builds `web/pkg-webgpu/` and `web/pkg-webgl2/` (gitignored); everything else
# goes to a temporary directory.
set -eu

cd "$(dirname "$0")/../.."
# rustup's own cargo first: a wrapper that forces a native linker (mold) cannot link wasm32.
cargo_bin=${CARGO_HOME:-$HOME/.cargo}/bin
[ -x "$cargo_bin/cargo" ] && PATH=$cargo_bin:$PATH

# The glue `web/knz-web.js` and the harness were written against this wasm-pack's output.
want_wasm_pack=0.13
have_wasm_pack=$(wasm-pack --version 2>/dev/null | awk '{print $2}') || true
case $have_wasm_pack in
    "$want_wasm_pack" | "$want_wasm_pack".*) ;;
    "") echo "browser-smoke: wasm-pack not found; install wasm-pack $want_wasm_pack (cargo install wasm-pack --version ~$want_wasm_pack)" >&2; exit 2 ;;
    *) echo "browser-smoke: wasm-pack $have_wasm_pack found, $want_wasm_pack.x expected (cargo install wasm-pack --version ~$want_wasm_pack)" >&2; exit 2 ;;
esac

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

size=640x400
cargo run --quiet -p knz-scene --features testkit --example knz_scene_fixture -- "$work/station.knznav"
cargo run --quiet --release -p knz-render --example knz_render_synthetic -- "$work/reference" --size "$size" >/dev/null
crates/knz-ffi/web/build.sh
node crates/knz-ffi/web/smoke.mjs --package "$work/station.knznav" --references "$work/reference" --size "$size" "$@"

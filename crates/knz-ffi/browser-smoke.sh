#!/usr/bin/env sh
# Draws the synthetic interchange in headless browsers through the dev harness
# (`web/`) and compares pixels with the native renderer: Chromium on WebGPU and
# on WebGL2 (SwiftShader for both), and Firefox on WebGL2 when Playwright has it.
# Fails on a wrong colour pipeline, a missing frame, label records that do not
# match the DOM, or a lost device or context the page does not come back from.
#
#   crates/knz-ffi/browser-smoke.sh
#
# Needs wasm-pack, the wasm32-unknown-unknown target, node, a GPU adapter for
# the native reference (lavapipe will do), and Playwright, which is not a
# dependency of the repo:
#
#   (cd crates/knz-ffi/web && npm i --no-save playwright && npx playwright install chromium firefox)
#   # or: PLAYWRIGHT_MODULE=/path/to/dir-with-node_modules/playwright
#
# Builds `web/pkg/` (gitignored); everything else goes to a temporary directory.
set -eu

cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

size=640x400
cargo run --quiet -p knz-scene --features testkit --example knz_scene_fixture -- "$work/station.knznav"
cargo run --quiet --release -p knz-render --example knz_render_synthetic -- "$work/reference" --size "$size" >/dev/null
crates/knz-ffi/web/build.sh
node crates/knz-ffi/web/smoke.mjs --package "$work/station.knznav" --reference "$work/reference/plan_2d_plain.png" --size "$size" "$@"

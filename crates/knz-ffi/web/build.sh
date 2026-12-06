#!/usr/bin/env sh
# Builds the map module for the browser into `crates/knz-ffi/web/pkg/`:
# both backends (WebGPU, with WebGL2 as the fallback), `--target web`.
#
#   crates/knz-ffi/web/build.sh [extra wasm-pack args]
#
# Needs wasm-pack 0.13 and the wasm32-unknown-unknown target.
set -eu

cd "$(dirname "$0")/../../.."
# rustup's own cargo first: a wrapper that forces a native linker (mold) cannot link wasm32.
cargo_bin=${CARGO_HOME:-$HOME/.cargo}/bin
[ -x "$cargo_bin/cargo" ] && PATH=$cargo_bin:$PATH

wasm-pack build crates/knz-ffi --release --target web --out-dir web/pkg --no-pack "$@" -- --no-default-features --features web-gpu,web-gl

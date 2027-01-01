#!/usr/bin/env sh
# Builds the map for the browser, `--target web`, as two modules, one per
# backend: the page loads only the one it draws with (`knz-web.js`).
#
#   crates/knz-ffi/web/pkg-webgpu/    features web-gpu (WebGPU)
#   crates/knz-ffi/web/pkg-webgl2/    features web-gl  (WebGL2, the fallback)
#
#   crates/knz-ffi/web/build.sh [webgpu|webgl2 ...] [-- extra wasm-pack args]
#
# Both unless backends are named. Needs wasm-pack 0.13 and the
# wasm32-unknown-unknown target.
set -eu

cd "$(dirname "$0")/../../.."
# rustup's own cargo first: a wrapper that forces a native linker (mold) cannot link wasm32.
cargo_bin=${CARGO_HOME:-$HOME/.cargo}/bin
[ -x "$cargo_bin/cargo" ] && PATH=$cargo_bin:$PATH

# The browser builds knz-core for size (`z`); native iOS / Android keep the
# `opt-level = 3` from Cargo.toml.
# (Cargo reads no environment override for a hyphenated package name.)
core_opt="profile.release.package.knz-core.opt-level=\"${KNZ_WASM_CORE_OPT_LEVEL:-z}\""
backends=
while [ $# -gt 0 ] && [ "$1" != -- ]; do
    case $1 in
        webgpu | webgl2) backends="$backends $1" ;;
        *) echo "build.sh: unknown backend '$1' (webgpu, webgl2)" >&2; exit 2 ;;
    esac
    shift
done
[ $# -gt 0 ] && shift
[ -n "$backends" ] || backends="webgpu webgl2"

for backend in $backends; do
    case $backend in
        webgpu) features=web-gpu ;;
        webgl2) features=web-gl ;;
    esac
    case ${KNZ_WEB_TRANSIT:-off} in
        off) ;;
        on) features="$features,transit" ;;
        demo) features="$features,transit,demo-transit" ;;
        *) echo 'Expected KNZ_WEB_TRANSIT=off|on|demo' >&2; exit 2 ;;
    esac
    wasm-pack build crates/knz-ffi --release --target web --out-dir "web/pkg-$backend" --no-pack "$@" -- --config "$core_opt" --no-default-features --features "$features"
done

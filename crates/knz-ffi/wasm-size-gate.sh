#!/usr/bin/env sh
# Size gate for the web modules: the `.wasm` as `wasm-pack build --release`
# writes it (after wasm-opt), compressed with brotli at quality 11, the way
# a CDN serves it. The map ships as one module per browser backend; a page
# fetches only the one it draws with (`web/knz-web.js`).
#
#   module   features   budget, brotli (bytes)   override
#   core     wasm       <=   400 000             KNZ_WASM_CORE_LIMIT_BYTES
#   webgpu   web-gpu    <=   650 000             KNZ_WASM_WEBGPU_LIMIT_BYTES
#   webgl2   web-gl     <= 1 100 000             KNZ_WASM_WEBGL2_LIMIT_BYTES
#
# The same with trains (`KnzTransit`), one module still, have budgets of their
# own; `transit` names all three:
#
#   core-transit     wasm,transit      <=   520 000   KNZ_WASM_CORE_TRANSIT_LIMIT_BYTES
#   webgpu-transit   web-gpu,transit   <=   770 000   KNZ_WASM_WEBGPU_TRANSIT_LIMIT_BYTES
#   webgl2-transit   web-gl,transit    <= 1 220 000   KNZ_WASM_WEBGL2_TRANSIT_LIMIT_BYTES
#
#   crates/knz-ffi/wasm-size-gate.sh                # the first three
#   crates/knz-ffi/wasm-size-gate.sh transit        # the three with trains
#   crates/knz-ffi/wasm-size-gate.sh webgpu webgl2  # only these
#
# Needs wasm-pack, the wasm32-unknown-unknown target and node (for brotli).
set -eu

cd "$(dirname "$0")/../.."
# rustup's own cargo first: a wrapper that forces a native linker (mold) cannot link wasm32.
cargo_bin=${CARGO_HOME:-$HOME/.cargo}/bin
[ -x "$cargo_bin/cargo" ] && PATH=$cargo_bin:$PATH
# The browser builds knz-core for size (`z`); native iOS / Android keep the
# `opt-level = 3` from Cargo.toml.
# (Cargo reads no environment override for a hyphenated package name.)
core_opt="profile.release.package.knz-core.opt-level=\"${KNZ_WASM_CORE_OPT_LEVEL:-z}\""
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

failed=0
gate() { # <module> <features> <limit>
    module=$1 features=$2 limit=$3
    wasm-pack --quiet build crates/knz-ffi --release --target web --no-pack --out-dir "$work/$module" -- --config "$core_opt" --no-default-features --features "$features" >&2
    wasm=$work/$module/knz_ffi_bg.wasm
    raw=$(wc -c <"$wasm" | tr -d ' ')
    br=$(node -e 'const z = require("node:zlib"); const b = require("node:fs").readFileSync(process.argv[1]); process.stdout.write(String(z.brotliCompressSync(b, { params: { [z.constants.BROTLI_PARAM_QUALITY]: 11, [z.constants.BROTLI_PARAM_SIZE_HINT]: b.length } }).length));' "$wasm")
    verdict=$([ "$br" -le "$limit" ] && echo PASS || echo FAIL)
    printf '%-14s %-15s raw %9d bytes   brotli %9d bytes  <= %9d  %s\n' "$module" "$features" "$raw" "$br" "$limit" "$verdict"
    [ "$verdict" = PASS ] || failed=1
}

core_limit=${KNZ_WASM_CORE_LIMIT_BYTES:-400000}
webgpu_limit=${KNZ_WASM_WEBGPU_LIMIT_BYTES:-650000}
webgl2_limit=${KNZ_WASM_WEBGL2_LIMIT_BYTES:-1100000}
core_transit_limit=${KNZ_WASM_CORE_TRANSIT_LIMIT_BYTES:-520000}
webgpu_transit_limit=${KNZ_WASM_WEBGPU_TRANSIT_LIMIT_BYTES:-770000}
webgl2_transit_limit=${KNZ_WASM_WEBGL2_TRANSIT_LIMIT_BYTES:-1220000}
[ $# -gt 0 ] || set -- core webgpu webgl2
[ "$*" != transit ] || set -- core-transit webgpu-transit webgl2-transit
for module in "$@"; do
    case $module in
        core) gate core wasm "$core_limit" ;;
        webgpu) gate webgpu web-gpu "$webgpu_limit" ;;
        webgl2) gate webgl2 web-gl "$webgl2_limit" ;;
        core-transit) gate core-transit wasm,transit "$core_transit_limit" ;;
        webgpu-transit) gate webgpu-transit web-gpu,transit "$webgpu_transit_limit" ;;
        webgl2-transit) gate webgl2-transit web-gl,transit "$webgl2_transit_limit" ;;
        *) echo "unknown module '$module' (core, webgpu, webgl2, each also with -transit)" >&2; exit 2 ;;
    esac
done
exit "$failed"

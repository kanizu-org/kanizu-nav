#!/usr/bin/env sh
# Size gate for the web modules: the `.wasm` as `wasm-pack build --release`
# writes it (after wasm-opt), compressed with brotli at quality 11, the way
# a CDN serves it.
#
#   module   features           budget, brotli (bytes)
#   core     wasm               <= 350 000
#   map      web-gpu,web-gl     <= 1 000 000   (both browser backends in one module)
#
#   crates/knz-ffi/wasm-size-gate.sh            # both
#   crates/knz-ffi/wasm-size-gate.sh map        # only this one
#
# A build with one backend is smaller than the map module measured here.
# Needs wasm-pack, the wasm32-unknown-unknown target and node (for brotli).
set -eu

cd "$(dirname "$0")/../.."
# rustup's own cargo first: a wrapper that forces a native linker (mold) cannot link wasm32.
cargo_bin=${CARGO_HOME:-$HOME/.cargo}/bin
[ -x "$cargo_bin/cargo" ] && PATH=$cargo_bin:$PATH
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

failed=0
gate() { # <module> <features> <limit>
    module=$1 features=$2 limit=$3
    wasm-pack --quiet build crates/knz-ffi --release --target web --no-pack --out-dir "$work/$module" -- --no-default-features --features "$features" >&2
    wasm=$work/$module/knz_ffi_bg.wasm
    raw=$(wc -c <"$wasm" | tr -d ' ')
    br=$(node -e 'const z = require("node:zlib"); const b = require("node:fs").readFileSync(process.argv[1]); process.stdout.write(String(z.brotliCompressSync(b, { params: { [z.constants.BROTLI_PARAM_QUALITY]: 11, [z.constants.BROTLI_PARAM_SIZE_HINT]: b.length } }).length));' "$wasm")
    verdict=$([ "$br" -le "$limit" ] && echo PASS || echo FAIL)
    printf '%-5s %-15s brotli %9d bytes  <= %9d  %s   (raw .wasm %d bytes)\n' "$module" "$features" "$br" "$limit" "$verdict" "$raw"
    [ "$verdict" = PASS ] || failed=1
}

core_limit=${KNZ_WASM_CORE_LIMIT_BYTES:-350000}
map_limit=${KNZ_WASM_MAP_LIMIT_BYTES:-1000000}
[ $# -gt 0 ] || set -- core map
for module in "$@"; do
    case $module in
        core) gate core wasm "$core_limit" ;;
        map) gate map web-gpu,web-gl "$map_limit" ;;
        *) echo "unknown module '$module' (core, map)" >&2; exit 2 ;;
    esac
done
exit "$failed"

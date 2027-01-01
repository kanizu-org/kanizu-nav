#!/usr/bin/env sh
# ADR-01 gate: the size of the linked, stripped `knz-ffi` library, per feature set.
#
#   variant         features           budget (bytes)
#   core            (default: c-abi)   <= 2 000 000
#   uniffi          uniffi             <= 2 000 000
#   render          render             <  6 000 000
#   render-uniffi   render,uniffi      <  6 000 000
#
# The same with trains, which have budgets of their own (`transit` names all four):
#
#   core-transit            transit                  <= 2 550 000
#   uniffi-transit          uniffi,transit           <= 2 550 000
#   render-transit          render,transit           <  6 550 000
#   render-uniffi-transit   render,uniffi,transit    <  6 550 000
#
# KNZ_CORE_LIMIT_BYTES, KNZ_RENDER_LIMIT_BYTES, KNZ_CORE_TRANSIT_LIMIT_BYTES
# and KNZ_RENDER_TRANSIT_LIMIT_BYTES override a budget for one run.
#
#   crates/knz-ffi/size-gate.sh                 # the first four
#   crates/knz-ffi/size-gate.sh transit         # the four with trains
#   crates/knz-ffi/size-gate.sh core render     # only these
#   KNZ_TARGET=aarch64-linux-android crates/knz-ffi/size-gate.sh
#
# What is measured is the shared library a client actually ships
# (`libknz_ffi.so`, or `.dylib`), after `strip`: the linker has dropped what
# nothing references, so the number is what the app's download grows by. The
# static library is printed for information only. It holds every object file
# of every dependency before the linker has seen any of them, and says little
# about what reaches the app.
#
# Builds for the host unless KNZ_TARGET names a triple; cross builds need
# that target's linker and `STRIP` set to its strip.
#
# A host has no CAMetalLayer or ANativeWindow to attach, so in a plain host
# build nothing reaches the renderer and the linker removes it: the `render`
# variants would weigh about half of what a phone ships. Off Android and
# Apple targets they are therefore built with `--cfg knz_size_gate`, which
# keeps the attach path linked (see `src/c_abi/map.rs`). The host number then
# carries the Vulkan and GLES backends, as an Android build does.
#
# No native binding reaches `transit` yet, so its variants get the same flag
# on every target: it exports one function that keeps the trains linked
# (`transit_probe` in `src/lib.rs`).
set -eu

cd "$(dirname "$0")/../.."
strip_tool=${STRIP:-strip}

target_dir=$(cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
out_dir=$target_dir/${KNZ_TARGET:+$KNZ_TARGET/}release
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT

stripped_size() { # <file> [strip flags]
    file=$1
    shift
    cp "$file" "$scratch/lib"
    "$strip_tool" "$@" "$scratch/lib"
    wc -c <"$scratch/lib" | tr -d ' '
}

failed=0
gate() { # <variant> <features> <limit> <inclusive: 1|0>
    variant=$1 features=$2 limit=$3 inclusive=$4
    probe=
    case "$features:${KNZ_TARGET:-host}" in
        *transit*) probe=1 ;;
        render*:*android* | render*:*apple*) ;;
        render*) probe=1 ;;
    esac
    # shellcheck disable=SC2086
    cargo rustc --release -p knz-ffi --lib ${KNZ_TARGET:+--target "$KNZ_TARGET"} ${features:+--features "$features"} ${probe:+-- --cfg knz_size_gate} >&2

    shared=
    for candidate in "$out_dir/libknz_ffi.so" "$out_dir/libknz_ffi.dylib"; do
        [ -f "$candidate" ] && shared=$candidate
    done
    [ -n "$shared" ] || { echo "$variant: no shared library in $out_dir" >&2; exit 2; }

    linked=$(stripped_size "$shared")
    archive=$(stripped_size "$out_dir/libknz_ffi.a" --strip-debug)
    if [ "$inclusive" = 1 ]; then
        relation="<=" verdict=$([ "$linked" -le "$limit" ] && echo PASS || echo FAIL)
    else
        relation="<" verdict=$([ "$linked" -lt "$limit" ] && echo PASS || echo FAIL)
    fi
    printf '%-21s linked %9d bytes  %s %9d  %s   (static archive, info only: %d bytes)\n' "$variant" "$linked" "$relation" "$limit" "$verdict" "$archive"
    [ "$verdict" = PASS ] || failed=1
}

core_limit=${KNZ_CORE_LIMIT_BYTES:-2000000}
render_limit=${KNZ_RENDER_LIMIT_BYTES:-6000000}
core_transit_limit=${KNZ_CORE_TRANSIT_LIMIT_BYTES:-2550000}
render_transit_limit=${KNZ_RENDER_TRANSIT_LIMIT_BYTES:-6550000}
[ $# -gt 0 ] || set -- core uniffi render render-uniffi
[ "$*" != transit ] || set -- core-transit uniffi-transit render-transit render-uniffi-transit
for variant in "$@"; do
    case $variant in
        core) gate core "" "$core_limit" 1 ;;
        uniffi) gate uniffi uniffi "$core_limit" 1 ;;
        render) gate render render "$render_limit" 0 ;;
        render-uniffi) gate render-uniffi render,uniffi "$render_limit" 0 ;;
        core-transit) gate core-transit transit "$core_transit_limit" 1 ;;
        uniffi-transit) gate uniffi-transit uniffi,transit "$core_transit_limit" 1 ;;
        render-transit) gate render-transit render,transit "$render_transit_limit" 0 ;;
        render-uniffi-transit) gate render-uniffi-transit render,uniffi,transit "$render_transit_limit" 0 ;;
        *) echo "unknown variant '$variant' (core, uniffi, render, render-uniffi, each also with -transit)" >&2; exit 2 ;;
    esac
done
exit "$failed"

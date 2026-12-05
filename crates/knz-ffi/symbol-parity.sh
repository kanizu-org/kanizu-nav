#!/usr/bin/env sh
# The header and the library agree: every `knz_*` symbol the built shared
# library exports is declared in `include/knz_ffi.h`, and every declaration
# has a symbol behind it. Checked for the default build against the header
# as is, and for `--features render` against the header with KNZ_FFI_RENDER.
#
#   crates/knz-ffi/symbol-parity.sh
#
# `cargo test -p knz-ffi` holds the same line at the source level; this one
# looks at what the linker actually exported. ELF hosts (uses `nm -D`).
set -eu

cd "$(dirname "$0")/../.."
header=crates/knz-ffi/include/knz_ffi.h
nm_tool=${NM:-nm}
target_dir=$(cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT

# Function names declared in the header: outside the KNZ_FFI_RENDER block
# always, inside it only when $1 is "render". Comments are skipped.
declared() {
    awk -v render="$1" '
        /^#ifdef KNZ_FFI_RENDER/ { inside = 1; next }
        /^#endif \/\* KNZ_FFI_RENDER \*\// { inside = 0; next }
        {
            line = $0; code = ""
            while (length(line) > 0) {
                if (comment) {
                    at = index(line, "*/")
                    if (at == 0) { line = "" } else { line = substr(line, at + 2); comment = 0 }
                } else {
                    at = index(line, "/*")
                    if (at == 0) { code = code line; line = "" } else { code = code substr(line, 1, at - 1); line = substr(line, at + 2); comment = 1 }
                }
            }
            if (inside && render != "render") next
            while (match(code, /knz_[a-z0-9_]+\(/)) {
                print substr(code, RSTART, RLENGTH - 1)
                code = substr(code, RSTART + RLENGTH)
            }
        }' "$header" | sort -u
}

exported() {
    "$nm_tool" -D --defined-only "$target_dir/debug/libknz_ffi.so" | awk '$2 == "T" && $3 ~ /^knz_/ { print $3 }' | sort -u
}

status=0
check() { # <label> <header variant> [cargo args]
    label=$1 variant=$2
    shift 2
    cargo build -p knz-ffi "$@" >&2
    declared "$variant" >"$scratch/declared"
    exported >"$scratch/exported"
    if diff "$scratch/declared" "$scratch/exported" >"$scratch/diff"; then
        echo "$label: $(wc -l <"$scratch/exported" | tr -d ' ') symbols, header and library agree"
    else
        echo "$label: header (<) and library (>) disagree"
        cat "$scratch/diff"
        status=1
    fi
}

check "c-abi" core
check "c-abi + render" render --features render
exit "$status"

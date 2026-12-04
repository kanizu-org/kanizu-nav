#!/usr/bin/env sh
# ADR-01 gate: the stripped release static library stays under 6 MB.
#
#   crates/knz-ffi/size-gate.sh                    # C ABI only (default features)
#   crates/knz-ffi/size-gate.sh --features uniffi  # with the Swift/Kotlin scaffolding
#
# Extra arguments go to `cargo build`. Builds for the host; cross targets
# are measured the same way on their own `libknz_ffi.a`.
set -eu

cd "$(dirname "$0")/../.."
limit=${KNZ_SIZE_LIMIT_BYTES:-6000000}

cargo build --release -p knz-ffi "$@"

target_dir=$(cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
stripped=$(mktemp)
trap 'rm -f "$stripped"' EXIT
cp "$target_dir/release/libknz_ffi.a" "$stripped"
"${STRIP:-strip}" --strip-debug "$stripped"

bytes=$(wc -c <"$stripped")
echo "libknz_ffi.a: $bytes bytes stripped (limit $limit)"
size -t "$stripped" | tail -n 1 | awk '{ print "linked code + data: " $1 + $2 " bytes" }'
[ "$bytes" -lt "$limit" ]

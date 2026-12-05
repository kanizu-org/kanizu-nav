#!/usr/bin/env bash
# Builds what the iOS app needs from the Rust workspace:
#
#   <out>/KnzFFI.xcframework          knz-ffi with feature `render` (release profile), one static
#                                     library per slice, with knz_ffi.h and a Clang module map
#   <out>/fixtures/*.knznav           the synthetic interchange of knz-scene's testkit, generated fresh
#
#   apps/ios/scripts/build-native.sh [out]      # default: apps/ios/build
#
# Run it before `xcodegen generate` and before building in Xcode (README.md).
# It needs macOS with Xcode (xcodebuild and the iOS SDK) and these Rust targets:
#   rustup target add aarch64-apple-ios aarch64-apple-ios-sim
# Environment:
#   KNZ_IOS_TARGETS              default "aarch64-apple-ios aarch64-apple-ios-sim"
#                                (add x86_64-apple-ios for an Intel Mac's simulator)
#   IPHONEOS_DEPLOYMENT_TARGET   default 17.0, the app's deployment target
#
# Only synthetic fixtures are written. Real station packages never go into the
# app bundle: copy them into the app's Documents folder instead (README.md).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
ios=$(cd "$here/.." && pwd)
repo=$(cd "$ios/../.." && pwd)
out=${1:-$ios/build}

if [ "$(uname -s)" != Darwin ]; then
    echo "build-native.sh: building the iOS XCFramework needs macOS with Xcode; this host is $(uname -s)." >&2
    echo "build-native.sh: without a Mac, push and let .github/workflows/ios.yml build it on a macOS runner." >&2
    exit 1
fi
command -v xcodebuild >/dev/null || { echo "build-native.sh: xcodebuild not found (install Xcode, then xcode-select -s)" >&2; exit 1; }
command -v cargo >/dev/null || { echo "build-native.sh: cargo not found (https://rustup.rs)" >&2; exit 1; }

targets=${KNZ_IOS_TARGETS:-aarch64-apple-ios aarch64-apple-ios-sim}
export IPHONEOS_DEPLOYMENT_TARGET=${IPHONEOS_DEPLOYMENT_TARGET:-17.0}

installed=$(rustup target list --installed 2>/dev/null || true)
for target in $targets; do
    case "$installed" in
        *"$target"*) ;;
        *) echo "build-native.sh: Rust target $target is missing: rustup target add $target" >&2; exit 1 ;;
    esac
done

mkdir -p "$out/fixtures"
out=$(cd "$out" && pwd)
cd "$repo"

# One cargo invocation for every target, so their crates build in parallel.
target_args=()
for target in $targets; do target_args+=(--target "$target"); done
cargo build --release -p knz-ffi --features render "${target_args[@]}"

target_dir=$(cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')

# Headers shared by every slice: the C ABI header as is, plus the module that imports it.
headers=$out/include
rm -rf "$headers"
mkdir -p "$headers"
cp crates/knz-ffi/include/knz_ffi.h "$headers/"
cp "$ios/native/KnzFFI.h" "$ios/native/module.modulemap" "$headers/"

# The simulator slices of one platform must be a single fat library.
device_libs=()
sim_libs=()
for target in $targets; do
    lib=$target_dir/$target/release/libknz_ffi.a
    [ -f "$lib" ] || { echo "build-native.sh: $lib was not built" >&2; exit 1; }
    case $target in
        *-ios-sim | x86_64-apple-ios) sim_libs+=("$lib") ;;
        *-apple-ios) device_libs+=("$lib") ;;
        *) echo "build-native.sh: unsupported target $target" >&2; exit 1 ;;
    esac
done

xcf_args=()
if [ ${#device_libs[@]} -gt 0 ]; then
    xcf_args+=(-library "${device_libs[0]}" -headers "$headers")
fi
if [ ${#sim_libs[@]} -eq 1 ]; then
    xcf_args+=(-library "${sim_libs[0]}" -headers "$headers")
elif [ ${#sim_libs[@]} -gt 1 ]; then
    mkdir -p "$out/sim"
    lipo -create "${sim_libs[@]}" -output "$out/sim/libknz_ffi.a"
    xcf_args+=(-library "$out/sim/libknz_ffi.a" -headers "$headers")
fi
rm -rf "$out/KnzFFI.xcframework"
xcodebuild -create-xcframework "${xcf_args[@]}" -output "$out/KnzFFI.xcframework" >/dev/null
echo "build-native.sh: wrote $out/KnzFFI.xcframework" >&2

# Both schema generations of the same invented station: v1.2 (parametric
# circulation, instanced props, meshopt) and v1.1 (baked circulation).
cargo run --quiet -p knz-scene --features testkit --example knz_scene_fixture -- "$out/fixtures/sample-interchange.knznav" 1.2
cargo run --quiet -p knz-scene --features testkit --example knz_scene_fixture -- "$out/fixtures/sample-interchange-v1_1.knznav" 1.1
echo "build-native.sh: wrote $out/fixtures" >&2

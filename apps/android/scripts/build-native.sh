#!/usr/bin/env bash
# Builds what the APK needs from the Rust workspace, for each Android ABI:
#
#   <jni-out>/<abi>/libknz_ffi.so   knz-ffi with feature `render` (release profile, cargo-ndk)
#   <jni-out>/<abi>/libknz_jni.so   the JNI glue (app/src/main/c/knz_jni.c), compiled by the NDK's clang
#   <assets-out>/fixtures/*.knznav  the synthetic interchange of knz-scene's testkit, generated fresh
#
#   apps/android/scripts/build-native.sh <jni-out> <assets-out>
#
# Gradle runs this before every build (task `knzNative`); it can also be run by hand.
# Environment:
#   ANDROID_NDK_HOME   the NDK; default $ANDROID_HOME/ndk/$KNZ_NDK_VERSION
#   KNZ_NDK_VERSION    default 29.0.14206865
#   KNZ_ABIS           default "arm64-v8a"; add x86_64 for an emulator (needs `rustup target add x86_64-linux-android`)
#   KNZ_MIN_SDK        default 29
#
# Only synthetic fixtures are written. Real station packages never go into the APK:
# push them to the app's external files directory instead (see README.md).
set -euo pipefail

jni_out=${1:?usage: build-native.sh <jni-out> <assets-out>}
assets_out=${2:?usage: build-native.sh <jni-out> <assets-out>}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)

ndk_version=${KNZ_NDK_VERSION:-29.0.14206865}
ndk=${ANDROID_NDK_HOME:-${ANDROID_HOME:-$HOME/Android/Sdk}/ndk/$ndk_version}
min_sdk=${KNZ_MIN_SDK:-29}
abis=${KNZ_ABIS:-arm64-v8a}
[ -d "$ndk" ] || { echo "build-native.sh: no NDK at $ndk (set ANDROID_NDK_HOME)" >&2; exit 1; }
export ANDROID_NDK_HOME=$ndk
case "$(uname -s)" in
    Linux) host_tag=linux-x86_64 ;;
    Darwin) host_tag=darwin-x86_64 ;;  # the NDK ships universal binaries under this name
    MINGW*|MSYS*|CYGWIN*) host_tag=windows-x86_64 ;;
    *) echo "build-native.sh: unsupported host $(uname -s)" >&2; exit 1 ;;
esac
toolchain=$ndk/toolchains/llvm/prebuilt/$host_tag/bin
[ -d "$toolchain" ] || { echo "build-native.sh: no NDK clang toolchain at $toolchain" >&2; exit 1; }

mkdir -p "$jni_out" "$assets_out/fixtures"
cd "$repo"

for abi in $abis; do
    case $abi in
        arm64-v8a) triple=aarch64-linux-android ;;
        x86_64) triple=x86_64-linux-android ;;
        *) echo "build-native.sh: unsupported ABI $abi" >&2; exit 1 ;;
    esac
    cargo ndk -t "$abi" -P "$min_sdk" -o "$jni_out" build --release -p knz-ffi --features render
    "$toolchain/clang" --target="$triple$min_sdk" -std=c11 -O2 -fPIC -shared \
        -Wall -Wextra -Werror \
        -I crates/knz-ffi/include \
        apps/android/app/src/main/c/knz_jni.c \
        -L "$jni_out/$abi" -lknz_ffi -landroid \
        -Wl,-soname,libknz_jni.so -Wl,--no-undefined -Wl,-z,max-page-size=16384 \
        -o "$jni_out/$abi/libknz_jni.so"
done

# Both schema generations of the same invented station: v1.2 (parametric
# circulation, instanced props, meshopt) and v1.1 (baked circulation).
cargo run --quiet -p knz-scene --features testkit --example knz_scene_fixture -- "$assets_out/fixtures/sample-interchange.knznav" 1.2
cargo run --quiet -p knz-scene --features testkit --example knz_scene_fixture -- "$assets_out/fixtures/sample-interchange-v1_1.knznav" 1.1

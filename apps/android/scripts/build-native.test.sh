#!/usr/bin/env bash
# Checks how build-native.sh handles KNZ_ABIS, with stand-ins for cargo, rustup and the
# NDK's clang: no Android SDK, NDK or Rust build is needed.
#
#   apps/android/scripts/build-native.test.sh
set -euo pipefail
script="$(cd "$(dirname "$0")" && pwd)/build-native.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# Stand-ins. Each appends its arguments to $log and writes the file the real tool would.
log=$tmp/log
mkdir -p "$tmp/bin"
cat > "$tmp/bin/cargo" <<'EOF'
#!/usr/bin/env bash
echo "cargo $*" >> "$KNZ_TEST_LOG"
if [ "$1" = ndk ]; then
    abi=$3 out=$7
    mkdir -p "$out/$abi" && echo ffi > "$out/$abi/libknz_ffi.so"
else
    echo fixture > "${@: -2:1}"
fi
EOF
cat > "$tmp/bin/rustup" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' $KNZ_TEST_RUST_TARGETS
EOF
for host in linux-x86_64 darwin-x86_64; do
    mkdir -p "$tmp/ndk/toolchains/llvm/prebuilt/$host/bin"
    cat > "$tmp/ndk/toolchains/llvm/prebuilt/$host/bin/clang" <<'EOF'
#!/usr/bin/env bash
echo "clang $*" >> "$KNZ_TEST_LOG"
echo jni > "${@: -1}"
EOF
done
chmod +x "$tmp/bin/"* "$tmp"/ndk/toolchains/llvm/prebuilt/*/bin/clang

jni=$tmp/out/jniLibs
assets=$tmp/out/assets
run() {
    : > "$log"
    PATH="$tmp/bin:$PATH" ANDROID_NDK_HOME="$tmp/ndk" KNZ_TEST_LOG="$log" \
        KNZ_TEST_RUST_TARGETS="${targets:-aarch64-linux-android x86_64-linux-android}" \
        "$@" bash "$script" "$jni" "$assets"
}
fail() { echo "FAIL: $*" >&2; cat "$log" >&2; exit 1; }
abis_built() { (cd "$jni" && ls -d -- */ 2>/dev/null | tr -d / | sort | xargs); }
expect_built() {
    [ "$(abis_built)" = "$1" ] || fail "built [$(abis_built)], expected [$1]"
    for abi in $1; do
        [ -s "$jni/$abi/libknz_ffi.so" ] && [ -s "$jni/$abi/libknz_jni.so" ] || fail "missing libraries for $abi"
    done
    [ -s "$assets/fixtures/sample-interchange.knznav" ] && [ -s "$assets/fixtures/sample-interchange-v1_1.knznav" ] ||
        fail "missing fixtures"
}
reject() {
    local abis=$1 message=$2 err
    if err=$(run env KNZ_ABIS="$abis" 2>&1); then fail "KNZ_ABIS=\"$abis\" was accepted"; fi
    grep -qF -- "$message" <<< "$err" || fail "KNZ_ABIS=\"$abis\": expected \"$message\", got: $err"
    [ ! -s "$log" ] || fail "KNZ_ABIS=\"$abis\" ran a build before failing"
}

# The default is arm64-v8a alone, as before.
run env -u KNZ_ABIS
expect_built arm64-v8a
grep -qx 'cargo ndk -t arm64-v8a -P 29 -o .* build --release -p knz-ffi --features render' "$log" || fail "cargo-ndk call"
grep -q -- '--target=aarch64-linux-android29 ' "$log" || fail "clang target for arm64-v8a"
grep -q 'x86_64' "$log" && fail "built x86_64 by default"
run env KNZ_ABIS=
expect_built arm64-v8a

# The emulator ABI, alongside arm64-v8a or alone; switching drops the libraries of the other.
touch "$jni/unrelated"
run env KNZ_ABIS="arm64-v8a x86_64"
expect_built "arm64-v8a x86_64"
grep -q -- '--target=x86_64-linux-android29 ' "$log" || fail "clang target for x86_64"
run env KNZ_ABIS=" x86_64 "
expect_built x86_64
[ -e "$jni/unrelated" ] || fail "removed a file that is not an ABI directory"
run env KNZ_ABIS=arm64-v8a
expect_built arm64-v8a

# Invalid selections fail before anything is built, with the supported list.
reject "   " "is empty. Use one or more of: arm64-v8a x86_64"
reject "armeabi-v7a" "names an unsupported ABI: armeabi-v7a"
reject "arm64-v8a,x86_64" "names an unsupported ABI: arm64-v8a,x86_64"
reject "*" "names an unsupported ABI: *"
reject "x86_64 arm64-v8a x86_64" "repeats an ABI"
targets=aarch64-linux-android reject "x86_64" "rustup target add x86_64-linux-android"
expect_built arm64-v8a  # a rejected run leaves the last build as it was

echo "Verified KNZ_ABIS: default, emulator and combined builds, stale ABI removal, and rejected selections."

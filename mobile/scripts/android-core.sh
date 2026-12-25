#!/usr/bin/env bash
# Cross-compile the Rust core for Android and place it in jniLibs (#1020, wave A).
#
#   mobile/scripts/android-core.sh              # arm64 (an emulator on Apple silicon, and every modern phone)
#   mobile/scripts/android-core.sh x86_64       # an emulator on an Intel host
#
# WHY THIS EXISTS. `mobile/core` reaches the ABI over JNA, and JNA loads a
# `.so` by name — so the Compose shell needs `libcentraid_core_ffi.so` for the
# device's own ABI inside the APK. Nothing built one: the app compiled, ran,
# drew Home and failed the first `centraid_open`, which is a failure nothing
# before a wired read could have reached.
#
# It also needs JNA's OWN native bridge, which comes from the Android AAR rather
# than the desktop jar — `mobile/core/build.gradle.kts` names the `@aar`
# extension explicitly and says why.
#
# RE-RUN THIS EVERY TIME `crates/core` CHANGES. The `.so` below is a COPIED
# file, so nothing in the Gradle build knows it is stale and nothing will tell
# you: the app builds, installs, runs, and answers with the core from whenever
# this script last ran. See `.agents/skills/land/mobile.md`.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
abi="${1:-arm64-v8a}"
if [ "$#" -gt 2 ]; then
  echo "usage: android-core.sh [arm64-v8a|x86_64] [--release]" >&2
  exit 2
fi
case "${2:-}" in
  "") profile=dev; output=debug ;;
  --release) profile=release; output=release ;;
  *) echo "usage: android-core.sh [arm64-v8a|x86_64] [--release]" >&2; exit 2 ;;
esac
api="${CENTRAID_ANDROID_API:-24}"
ndk_version="${CENTRAID_NDK:-27.0.12077973}"
sdk="${ANDROID_HOME:-/opt/homebrew/share/android-commandlinetools}"
host_os="$(uname -s)"
host_arch="$(uname -m)"
case "$host_os:$host_arch" in
  Linux:x86_64) host_tag=linux-x86_64 ;;
  Darwin:arm64)
    host_tag=darwin-arm64
    [ -d "$sdk/ndk/$ndk_version/toolchains/llvm/prebuilt/$host_tag" ] || host_tag=darwin-x86_64
    ;;
  Darwin:x86_64) host_tag=darwin-x86_64 ;;
  *) echo "unsupported Android NDK host: $host_os/$host_arch" >&2; exit 1 ;;
esac
toolchain="$sdk/ndk/$ndk_version/toolchains/llvm/prebuilt/$host_tag/bin"

case "$abi" in
  arm64-v8a) triple=aarch64-linux-android; cc_prefix=aarch64-linux-android ;;
  x86_64)    triple=x86_64-linux-android;  cc_prefix=x86_64-linux-android ;;
  *) echo "unknown abi '$abi' (arm64-v8a | x86_64)" >&2; exit 2 ;;
esac

if [ ! -d "$toolchain" ]; then
  echo "no NDK at $toolchain — install it with:" >&2
  echo "  sdkmanager --sdk_root=\"$sdk\" \"ndk;$ndk_version\"" >&2
  exit 1
fi

echo "==> building $triple ($profile)"
upper="$(echo "$triple" | tr 'a-z-' 'A-Z_')"
export "CARGO_TARGET_${upper}_LINKER=$toolchain/${cc_prefix}${api}-clang"
export "CC_${triple//-/_}=$toolchain/${cc_prefix}${api}-clang"
export "CXX_${triple//-/_}=$toolchain/${cc_prefix}${api}-clang++"
export "AR_${triple//-/_}=$toolchain/llvm-ar"
export "RANLIB_${triple//-/_}=$toolchain/llvm-ranlib"
# llama.cpp (the on-device chat's engine, `--features llama` below) is built by
# CMake against the NDK's own toolchain file, and its build script finds the NDK
# and the API level from these two — the linker/CC variables above are not what
# it reads. `cmake` must be on PATH.
export ANDROID_NDK="$sdk/ndk/$ndk_version"
export ANDROID_PLATFORM="android-$api"
# `--features llama`: a phone's library carries the engine, and the feature is off
# by default so the PR gate's workspace build compiles no llama.cpp (R-CHAT-10).
(cd "$root" && cargo build -p centraid-core-ffi --features llama --target "$triple" --profile "$profile")

# Cargo writes where CARGO_TARGET_DIR says (one target dir per worktree), and a
# relative one is read from the workspace root, where the build above ran.
target_dir="${CARGO_TARGET_DIR:-$root/target}"
case "$target_dir" in /*) ;; *) target_dir="$root/$target_dir" ;; esac

out="$root/mobile/androidApp/src/main/jniLibs/$abi"
mkdir -p "$out"
library="$target_dir/$triple/$output/libcentraid_core_ffi.so"
if [ "$profile" = release ]; then
  "$toolchain/llvm-strip" --strip-unneeded -o "$out/libcentraid_core_ffi.so" "$library"
else
  cp "$library" "$out/"
fi
echo "==> $out/libcentraid_core_ffi.so"

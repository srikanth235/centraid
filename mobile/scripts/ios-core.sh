#!/usr/bin/env bash
# Build the Rust core's static library for the iOS targets (#1135, lane C2).
#
#   mobile/scripts/ios-core.sh                 # all three slices
#   mobile/scripts/ios-core.sh aarch64-apple-ios-sim   # one triple
#   mobile/scripts/ios-core.sh --release aarch64-apple-ios   # what a Release app links
#
# The same cargo command `.github/workflows/lane-prebuilt-core.yml` runs for
# the release slices (`--features llama`, the engine a phone's library carries),
# writing where the Xcode project (`iosApp/project.yml`) reads: the dev profile
# at `target/<triple>/debug/libcentraid_core_ffi.a` for Debug, and with
# `--release` the dist profile at `target/<triple>/dist/` for Release. The header
# is the committed `crates/core-ffi/include/centraid.h`; `iosApp/CoreBridge` maps
# it to the Swift module `CentraidCoreC`. The fill extension links its own library,
# `libcentraid_fill_ffi.a`, through `iosApp/FillExtension/Bridge`.
#
# RE-RUN THIS EVERY TIME `crates/core` CHANGES: the archive is a built file and
# nothing in Xcode knows it is stale (.agents/skills/land/mobile.md).
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
profile=dev
triples=()
for arg in "$@"; do
  case "$arg" in
    --release) profile=dist ;;
    -*) echo "unknown option '$arg' (--release)" >&2; exit 2 ;;
    *) triples+=("$arg") ;;
  esac
done
if [ "${#triples[@]}" -eq 0 ]; then
  triples=(aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios)
fi

if [ "$profile" = dist ]; then
  # The dist profile keeps line tables, which llama-cpp-sys reads as a debug build and compiles at -O2.
  export LLAMA_LIB_PROFILE=Release
fi

for triple in "${triples[@]}"; do
  echo "==> building $triple ($profile)"
  (cd "$root" && cargo build -p centraid-core-ffi --features llama --target "$triple" --profile "$profile")
  (cd "$root" && cargo build -p centraid-fill-ffi --target "$triple" --profile "$profile")
done

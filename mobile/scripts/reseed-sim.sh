#!/usr/bin/env bash
# Start a simulator from the demo world: reinstall the app, seed the demo vault, enrol Face ID
# and launch it with the demo seed and Chat's mock model.
#
#   mobile/scripts/reseed-sim.sh <udid> <path/to/Centraid.app>
#
# The vault is staged in $CENTRAID_DEMO_DIR (default a fresh directory under $TMPDIR); the
# seeding log is kept beside it as seed.log.
set -euo pipefail

if [ "$#" -ne 2 ]; then
  echo "usage: reseed-sim.sh <udid> <path/to/Centraid.app>" >&2
  exit 2
fi
udid="$1"
app="$2"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
[ -d "$app" ] || { echo "error: no app bundle at $app" >&2; exit 1; }
staging="${CENTRAID_DEMO_DIR:-$(mktemp -d "${TMPDIR:-/tmp}/centraid-demo.XXXXXX")}"

xcrun simctl terminate "$udid" dev.centraid.Centraid 2>/dev/null || true
xcrun simctl uninstall "$udid" dev.centraid.Centraid 2>/dev/null || true
xcrun simctl install "$udid" "$app"

mkdir -p -- "$staging"
CENTRAID_SIMULATOR="$udid" CENTRAID_DEMO_DIR="$staging" \
  "$root/mobile/scripts/demo-vault.sh" ios > "$staging/seed.log" 2>&1 \
  || { cat "$staging/seed.log" >&2; exit 1; }

# demo-vault.sh launched the app with the seed before Face ID was enrolled, so enrol and relaunch.
xcrun simctl spawn "$udid" notifyutil -s com.apple.BiometricKit.enrollmentChanged 1
xcrun simctl spawn "$udid" notifyutil -p com.apple.BiometricKit.enrollmentChanged
seed="$(sed -n 's/^CENTRAID_DEMO_SEED=//p' "$staging/seed.log")"
# A simulator cannot hold the real model, so Chat answers from the core's mock engine unless
# CENTRAID_MOCK_MODEL=0 is set.
SIMCTL_CHILD_CENTRAID_DEV_SEED="$seed" SIMCTL_CHILD_CENTRAID_MOCK_MODEL="${CENTRAID_MOCK_MODEL:-1}" \
  xcrun simctl launch --terminate-running-process "$udid" dev.centraid.Centraid >/dev/null
echo "==> $udid seeded from $staging; CENTRAID_DEMO_SEED=$seed"

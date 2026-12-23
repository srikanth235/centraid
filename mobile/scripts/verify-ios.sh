#!/usr/bin/env bash
# Run after ios-core.sh for this Mac's simulator architecture. Saves diagnostic artifacts.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
artifacts="${CENTRAID_IOS_ARTIFACTS:-$root/target/ios-verification}"
mkdir -p -- "$artifacts"
artifacts="$(cd -- "$artifacts" && pwd -P)"
CENTRAID_IOS_DEPLOYMENT_TARGET="$(cat "$root/mobile/ios-deployment-target")"
export CENTRAID_IOS_DEPLOYMENT_TARGET
cd "$root/mobile/iosApp"
xcodegen generate
# The UI run reinstalls the app. Use the selected simulator as a hardware
# and runtime template only, so no test touches an existing vault.
sdk_version="$(xcrun --sdk iphonesimulator --show-sdk-version)"
profile="$(xcrun simctl list -j | python3 -c '
import json, sys
inventory = json.load(sys.stdin)
sdk = tuple(map(int, sys.argv[1].split(".")))
want = sys.argv[2]
runtimes = {
    r["identifier"]: tuple(map(int, r["version"].split(".")))
    for r in inventory["runtimes"]
    if r["identifier"].startswith("com.apple.CoreSimulator.SimRuntime.iOS-") and r.get("isAvailable")
}
for runtime in sorted(runtimes, key=runtimes.get, reverse=True):
    if runtimes[runtime] > sdk:
        continue
    if not want:
        print("com.apple.CoreSimulator.SimDeviceType.iPhone-17-Pro", runtime)
        break
    for d in inventory["devices"].get(runtime, []):
        if want in (d["udid"], d["name"]) and d.get("isAvailable"):
            print(d["deviceTypeIdentifier"], runtime)
            sys.exit(0)
else:
    sys.exit("No matching iOS simulator profile supported by selected Xcode")
' "$sdk_version" "${CENTRAID_IOS_SIMULATOR:-}")"
read -r device_type runtime <<< "$profile"
simulator="$(xcrun simctl create CentraidCI "$device_type" "$runtime")"
destination="platform=iOS Simulator,id=$simulator"
# WHAT THE APP LEFT IN ITS DOCUMENTS, for the log: the vaults the shelf adopted or founded.
documents_listing() {
  local container
  if container="$(xcrun simctl get_app_container "$simulator" dev.centraid.Centraid data 2>/dev/null)"; then
    echo "==> documents of dev.centraid.Centraid"
    (cd "$container" && find Documents -maxdepth 3 -not -name '*.sqlite3-*') | sed -n '1,60p'
  fi
}
staging=""
cleanup() {
  local status=$?
  documents_listing || true
  if [ -n "$staging" ]; then rm -rf -- "$staging" || status=1; fi
  xcrun simctl delete "$simulator" || status=1
  exit "$status"
}
trap cleanup EXIT
# THE UNIT TESTS FIRST, ON AN APP WITH NO VAULT, THEN THE ACCESSIBILITY AUDIT
# ON THE DEMO VAULT (#1202, S4). `UITests/` drives the real app through
# `performAccessibilityAudit()`, and an audit of a Home with nothing on it proves
# nothing, so the vault is seeded between the two runs.
xcodebuild -project Centraid.xcodeproj -scheme Centraid \
  -destination "$destination" -derivedDataPath "$artifacts/app-derived-data" \
  -resultBundlePath "$artifacts/CentraidTests.xcresult" \
  -skip-testing:CentraidUITests test \
  2>&1 | tee "$artifacts/centraid-tests.log"
if [ "${CENTRAID_IOS_UNIT_ONLY:-0}" = "1" ]; then
  exit 0
fi
# A CLEAN INSTALL FIRST: the unit tests launched the app, and whichever vault it
# opened is the one it would open again, so the demo vault would be placed beside
# a foreground vault that is not it.
# The unit-test run can leave a standing simulator shutting down: wait it out, then boot it.
while xcrun simctl list devices | grep "$simulator" | grep -q 'Shutting Down'; do sleep 2; done
xcrun simctl boot "$simulator" 2>/dev/null || true
xcrun simctl bootstatus "$simulator" -b >/dev/null
xcrun simctl terminate "$simulator" dev.centraid.Centraid || true
xcrun simctl uninstall "$simulator" dev.centraid.Centraid || true
xcrun simctl install "$simulator" "$artifacts/app-derived-data/Build/Products/Debug-iphonesimulator/Centraid.app"
# `demo-vault.sh ios` seeds the throwaway vaults, places them in the app's data
# container on this simulator, and prints the demo seed the Locker opens under;
# the UI test hands that seed to the app itself (`TEST_RUNNER_` is stripped).
seed_log="$artifacts/demo-vault.log"
staging="$(mktemp -d "$artifacts/demo-vault.XXXXXX")"
CENTRAID_SIMULATOR="$simulator" CENTRAID_DEMO_DIR="$staging" \
  bash "$root/mobile/scripts/demo-vault.sh" ios 2>&1 | tee "$seed_log"
CENTRAID_DEV_SEED="$(sed -n 's/^CENTRAID_DEMO_SEED=//p' "$seed_log")"
test -n "$CENTRAID_DEV_SEED"
demo_home="$(sed -n 's/^CENTRAID_DEMO_HOME=//p' "$seed_log")"
container="$(xcrun simctl get_app_container "$simulator" dev.centraid.Centraid data)"
test -f "$container/Documents/$demo_home/vault.db" || { echo "error: demo vault was not placed in the app container" >&2; exit 1; }
xcrun simctl terminate "$simulator" dev.centraid.Centraid || true
documents_listing
ui_status=0
mkdir -p "$artifacts/screenshots/pages"
TEST_RUNNER_CENTRAID_DEV_SEED="$CENTRAID_DEV_SEED" \
TEST_RUNNER_CENTRAID_UI_PROOF_DIR="$artifacts/screenshots/pages" \
  xcodebuild -project Centraid.xcodeproj -scheme Centraid \
  -destination "$destination" -derivedDataPath "$artifacts/app-derived-data" \
  -resultBundlePath "$artifacts/CentraidUITests.xcresult" \
  -only-testing:CentraidUITests test \
  2>&1 | tee "$artifacts/centraid-ui-tests.log" || ui_status=$?
# Export the durable XCTAttachment screenshots from the result bundle. Fail the job if the
# expected screenshot attachments were not actually written, rather than treating an empty
# output directory as visual proof.
mkdir -p "$artifacts/screenshots"
export_status=0
xcrun xcresulttool export attachments \
  --path "$artifacts/CentraidUITests.xcresult" \
  --output-path "$artifacts/screenshots" || export_status=$?
if ! find "$artifacts/screenshots" -type f -name '*.png' -print -quit | grep -q .; then
  echo "error: CentraidUITests produced no screenshot PNG attachments" >&2
  if [ "$export_status" -eq 0 ]; then export_status=1; fi
fi
# Keep the dedicated Reduce Motion run below even when the normal UI audit or
# screenshot export fails. Record export failure as part of the normal UI run's
# status so the final status precedence remains UI run, then Reduce Motion.
if [ "$ui_status" -eq 0 ] && [ "$export_status" -ne 0 ]; then ui_status=$export_status; fi
# UIKit does not report Bold Text in a simulator. The dedicated UI run
# verifies Reduce Motion after a restart.
xcrun simctl spawn "$simulator" defaults write com.apple.Accessibility BoldTextEnabled -bool true
xcrun simctl spawn "$simulator" defaults write com.apple.Accessibility ReduceMotionEnabled -bool true
xcrun simctl shutdown "$simulator" || true
xcrun simctl boot "$simulator"
xcrun simctl bootstatus "$simulator" -b >/dev/null
status=0
TEST_RUNNER_CENTRAID_DEV_SEED="$CENTRAID_DEV_SEED" \
TEST_RUNNER_CENTRAID_UI_SYSTEM_SETTINGS=reduce-motion \
TEST_RUNNER_CENTRAID_UI_PROOF_DIR="$artifacts/screenshots/pages" \
  xcodebuild -project Centraid.xcodeproj -scheme Centraid \
  -destination "$destination" -derivedDataPath "$artifacts/app-derived-data" \
  -resultBundlePath "$artifacts/CentraidSystemSettings.xcresult" \
  -only-testing:CentraidUITests/AccessibilityAuditTests/testRootsUnderReducedMotion test \
  2>&1 | tee "$artifacts/centraid-system-settings-tests.log" || status=$?
if [ "$ui_status" -ne 0 ]; then exit "$ui_status"; fi
exit "$status"

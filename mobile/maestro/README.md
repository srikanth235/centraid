# Maestro device flows

Use a **disposable device or simulator with no personal data**. First launch and onboarding clear app state. The default iOS sequence also resets the simulator’s keychain, which affects other apps on that simulator.

[Install a debug build](../README.md) and the Maestro CLI. Run from the repository root. Both scripts use `~/.maestro/bin/maestro` unless you set `MAESTRO` to the executable path. Pass a [flow name](flows) without `.yaml` to run one flow, for example `home-search`. Check its starting state first.

## Android

Choose an arm64 device with `adb devices` and use the same serial for ADB and Maestro. The [Android runner](run-android.sh) stages the flows with `org.centraid`, or `ANDROID_APP_ID` for a separate installation. The demo seeder targets `org.centraid`.

```sh
export ANDROID_SERIAL="your-device-serial"
export DEVICE="$ANDROID_SERIAL"
mobile/maestro/run-android.sh
mobile/scripts/demo-vault.sh android
mobile/maestro/run-android.sh --demo
```

The default group starts with first launch and onboarding. The demo group expects the seeded calendar and photos.

Chat answers from the core's test model on a debug build launched with `--es org.centraid.MOCK_MODEL 1` (and `--es org.centraid.MOCK_MODEL_PACE_MS <ms>` to slow the stream), the Android twin of iOS's `CENTRAID_MOCK_MODEL`. The device facts extra `org.centraid.DEBUG_FACTS` must carry `memory=`, or Chat reads "isn't available".

## iOS

Start with a fresh debug install on a booted simulator. Launch it once without making a personal vault. Use `xcrun simctl list devices booted` to find the UDID. The [iOS runner](run-ios.sh) expects the demo group first, the default group next and Health last.

```sh
export DEVICE="your-simulator-udid"
CENTRAID_SIMULATOR="$DEVICE" mobile/scripts/demo-vault.sh ios
mobile/maestro/run-ios.sh --demo
mobile/maestro/run-ios.sh
mobile/maestro/run-ios.sh --health
```

The iOS assistant flows need a local model and run separately. Keep Compose test tags and SwiftUI accessibility identifiers aligned with the [selectors](flows/selectors.md). Record the device, build, flow names and results. The [backup measurement protocol](backup-measurement.md) requires separate evidence. The [LeEco audit](leeco-audit.md) records observations from one device.

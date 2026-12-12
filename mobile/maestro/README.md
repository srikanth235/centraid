# Device flow operation

Use a disposable simulator or phone: onboarding flows clear app data. Install the app and rebuild its native core first ([mobile toolchains](../README.md)).

```sh
DEVICE=emulator-5554 mobile/maestro/run-android.sh
mobile/scripts/demo-vault.sh android
DEVICE=emulator-5554 mobile/maestro/run-android.sh --demo
maestro test mobile/maestro/flows
```

Run from the repository root. The Android wrapper stages flows with the Android app id; the authored flows name the iOS bundle. Set `ANDROID_APP_ID` for an isolated QA installation. Use the same Maestro CLI version as the runner (`MAESTRO_VERSION=2.6.1`) when comparing runs.

Real OS permission prompts, background windows and spoken accessibility output cannot be established by Rust snapshots or a Compose compile. Name the device, OS, build and actual failing step in issue/CI artifacts. [Backup measurement boundaries](backup-measurement.md).

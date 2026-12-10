# `mobile/maestro` — the device flows for the native shells

The flows under `flows/` — Home, search, onboarding and Agenda's three (`agenda-day.yaml`, `agenda-todo.yaml` and `agenda-task-from-search.yaml`, which cover Day, To-do and a task opened from search: [#1128](https://github.com/srikanth235/centraid/issues/1128)) — and the protocol for the backup measurement ([#1080](https://github.com/srikanth235/centraid/issues/1080)), `backup-measurement.md`: the first backup of a 2,000-asset library in one evening, a night's photos confirmed by morning with the app closed on iOS, and a fresh phone's full grid within minutes of the words. It supersedes the iOS background-transfer experiment of [#1020](https://github.com/srikanth235/centraid/issues/1020), whose question — which transport — #1080 ruling 2 answered.

## Running on Android

Use `mobile/maestro/run-android.sh` with `DEVICE` set to the intended emulator or test phone. The default package is `dev.centraid`. Set `ANDROID_APP_ID` for a separate QA installation. Use a disposable vault because the onboarding flows clear app data. Start the seeded demo before running `--demo`.

The repository gate reports device lanes as skipped unless a machine with attached devices supplies `CENTRAID_DEVICE_RUNNER`. Record actual Maestro results separately when running the scripts directly.

## The CLI is pinned

```
MAESTRO_VERSION=2.6.1
```

Driving a local simulator with a different CLI than the one a runner installs is how a flow passes on one machine and fails on the other.

## The selectors

Compose gets `Modifier.testTag`, SwiftUI gets `.accessibilityIdentifier`, and both use **the same string**, which is what lets one flow file drive both platforms. A room's ids are the ones its snapshot prints (`crates/screens/tests/rooms/*.txt`); `flows/selectors.md` lists the ids the shells add around them. An id no room draws selects nothing, so a flow may only name ids those two list; nothing checks that rule mechanically.

## Running it, when there is a device

```sh
# Android: the Rust core first (the APK carries a copied .so), then the build, then the flows.
# The flows name the iOS bundle id, so run-android.sh stages a copy with Android's `dev.centraid`.
export ANDROID_HOME=/path/to/sdk
mobile/scripts/android-core.sh
cd mobile && ./gradlew -Pcentraid.android=true :androidApp:installDebug
maestro/run-android.sh            # the made-vault flows, in order (an APK with no demo assets, so first-launch sees no vault)
mobile/scripts/demo-vault.sh android && maestro/run-android.sh --demo   # then the demo-vault flows

# iOS
cd mobile/iosApp && export CENTRAID_IOS_DEPLOYMENT_TARGET=$(cat ../ios-deployment-target)
xcodegen generate && xcodebuild -scheme Centraid -destination 'generic/platform=iOS' build
maestro test ../maestro/flows
```

## Android audit follow-up

[LeEco audit results](leeco-audit.md) record the current fixes, device checks, design comparisons and interaction measurements.

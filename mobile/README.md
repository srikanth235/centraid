# Centraid on Android and iOS

The Android app uses Jetpack Compose. The iOS app uses SwiftUI. Both render state from the [Rust core](../crates/core/README.md) and perform platform work such as requesting permissions, opening files and scheduling notifications.

**Build the Rust library for your target before running the app.** Repeat that step after changing Rust or the shared schema. Gradle can package an old copy of the library and Xcode can link a stale archive without reporting an error.

[Android build](#building-the-android-app) · [Install Android](#android-end-to-end) · [iOS build](#the-ios-hand-off) · [Device flows](maestro/README.md)

## The toolchain

Run the commands below from the repository root. Commands in parentheses change directory only for that step.

- **Both platforms** need the [pinned Rust toolchain](../rust-toolchain.toml), a C/C++ toolchain and CMake. Both phone scripts enable `llama` for on-device Chat.
- **Android and JVM tests** use JDK 21 and the [Gradle wrapper](gradle/wrapper/gradle-wrapper.properties). The [version catalogue](gradle/libs.versions.toml) pins Kotlin, the Android plugin, Wire and the test libraries.
- **Android builds** need the SDK, platform tools and NDK. Set `ANDROID_HOME` to your SDK root. The [Gradle settings](settings.gradle.kts) include the app only when `-Pcentraid.android=true` is set.
- **iOS** needs macOS, [the Xcode version used in CI](../.xcode-version), an installed iOS Simulator runtime, XcodeGen, `protoc` and `protoc-gen-swift`. The [deployment target](ios-deployment-target) sets the minimum iOS version.

## Building the Android app

The [app configuration](androidApp/build.gradle.kts) targets SDK 36 and supports API 24 and above. Release builds and the default debug build package **arm64-v8a** for an arm64 phone or emulator.

Install the SDK command-line tools first and put `sdkmanager` on your path. With `ANDROID_HOME` set, build the shared library and debug APK.

```sh
sdkmanager --sdk_root="$ANDROID_HOME" "platform-tools" "platforms;android-36" "ndk;27.0.12077973"
rustup target add aarch64-linux-android
mobile/scripts/android-core.sh arm64-v8a
(cd mobile && ./gradlew -Pcentraid.android=true :androidApp:assembleDebug)
```

The script builds the dev profile and copies `libcentraid_core_ffi.so` into the app’s debug `jniLibs` directory. Look for the APK under `build/outputs/apk/debug/` in the [Android app](androidApp). If compilation succeeds but the app cannot load the library, check the packaged ABI and rebuild the core before reinstalling.

For an **x86_64 emulator**, build the matching core and select that ABI for each debug Gradle command, including `:androidApp:installDebug` and `:androidApp:connectedDebugAndroidTest`.

```sh
rustup target add x86_64-linux-android
mobile/scripts/android-core.sh x86_64
(cd mobile && ./gradlew -Pcentraid.android=true -Pcentraid.android.debugAbi=x86_64 :androidApp:assembleDebug)
```

A **release build** links the optimised `dist` profile from the release `jniLibs` directory and fails if that library is missing. The script strips symbols from the packaging copy and keeps Cargo’s original library. Both profiles write to separate `jniLibs` directories.

```sh
mobile/scripts/android-core.sh --release arm64-v8a
(cd mobile && ./gradlew -Pcentraid.android=true :androidApp:assembleRelease)
```

The arm64 core is built for `armv8.2-a+dotprod`. On a phone without the dot-product instructions the app runs, but the Chat engine does not start.

Sign the unsigned APK with a local test key for device testing. Use the same signing key and application ID for updates to a disposable test install.

For a scrolling benchmark on API 28 or later, install the signed APK with its [Baseline Profile](https://developer.android.com/topic/performance/baselineprofiles/manually-create-measure). In the release output directory, use `output-metadata.json` to find the `.dm` for the device’s API level from that same build. Give both files the same base name. For example, with the signed files named `release.apk` and `release.dm` and the device serial in `ANDROID_SERIAL`, run `adb install-multiple -r release.apk release.dm`. Record the install method for both builds. Test a populated camera roll during indexing and again after it settles. Check the first swipe, reversing direction and scrolling into new rows separately.

## Android, end to end

Connect a disposable device or start an emulator matching the debug build. Check the device list and install the build. With multiple devices, select the intended target for ADB and the [device flows](maestro/README.md).

```sh
"$ANDROID_HOME/platform-tools/adb" devices
(cd mobile && ./gradlew -Pcentraid.android=true :androidApp:installDebug)
"$ANDROID_HOME/platform-tools/adb" shell am start -n org.centraid/org.centraid.android.MainActivity
```

Use a fresh installation to check first launch. To exercise populated screens instead, see [demo data](#demo-data-and-device-checks).

## The iOS hand-off

The commands below build for Simulator on Apple silicon. For an Intel Mac use `x86_64-apple-ios`. For a physical device use `aarch64-apple-ios` and configure signing in Xcode. The app and its fill extension both need App Groups, Keychain Sharing and AutoFill Credential Provider on their identifiers.

```sh
brew install cmake xcodegen protobuf swift-protobuf
rustup target add aarch64-apple-ios-sim
export IPHONEOS_DEPLOYMENT_TARGET="$(cat mobile/ios-deployment-target)"
export CENTRAID_IOS_DEPLOYMENT_TARGET="$IPHONEOS_DEPLOYMENT_TARGET"
mobile/scripts/ios-core.sh aarch64-apple-ios-sim
(cd mobile/iosApp && xcodegen generate)
open mobile/iosApp/Centraid.xcodeproj
```

Select the **Centraid** scheme, choose a simulator and run. Set the deployment target before the Rust build so the C++ engine uses the correct minimum OS. [XcodeGen](iosApp/project.yml) links the archive under the repository’s `target` directory: `debug` for the Debug configuration and `dist` for Release. Before a Release build or archive, run `mobile/scripts/ios-core.sh --release aarch64-apple-ios`. If you override `CARGO_TARGET_DIR`, keep Xcode’s `CENTRAID_CORE_TARGET` aligned with it.

Regenerate the project after adding source files or protobuf definitions. XcodeGen and the Xcode build phase call [the Swift protobuf generator](scripts/generate-swift-protos.sh). Android generates Kotlin through [Wire](core/build.gradle.kts). Edit the [schema](../crates/api-proto/README.md) and regenerate the bindings.

## Verification

| Check | Command from the repository root |
| --- | --- |
| Host FFI, JVM tests and generated design files | `cargo xtask gate --profile mobile-jvm` |
| Android compilation and unit tests | `(cd mobile && ./gradlew -Pcentraid.android=true :androidApp:compileDebugKotlin :androidApp:testDebugUnitTest)` |
| iOS unit tests after building the simulator core | `CENTRAID_IOS_UNIT_ONLY=1 bash mobile/scripts/verify-ios.sh` |
| iOS unit and UI tests with a demo vault | `bash mobile/scripts/verify-ios.sh` |

The [iOS verification script](scripts/verify-ios.sh) creates a temporary simulator for every run and saves logs and test results under `target/ios-verification/`. Set `CENTRAID_IOS_SIMULATOR` to an existing simulator’s name or UDID to use its device type and runtime. App installation, demo data and accessibility settings stay on the temporary simulator.

The [PR workflow](../.github/workflows/gate.yml) selects native jobs by changed paths. The JVM tests exercise the Kotlin binding against a host library. Use native builds and device checks to verify rendering, permissions and background behavior.

### Dependency locks

After an intentional Gradle dependency change, resolve both configurations and review the lockfile diffs. The [build configuration](build.gradle.kts) documents the exceptions for configurations shared between modes.

```sh
(
  cd mobile
  ./gradlew dependencies :core:dependencies --write-locks
  ./gradlew -Pcentraid.android=true dependencies :core:dependencies :androidApp:dependencies --write-locks
)
```

## Demo data and device checks

Start with a disposable debug installation. Run `mobile/scripts/demo-vault.sh android` or `mobile/scripts/demo-vault.sh ios`. The [seeder](../crates/demo/README.md) creates a real vault from synthetic data using public recovery words. Use the [Maestro guide](maestro/README.md) for the order of first-launch and demo flows on each platform.

The script marks its sample directory and supplies a development seed at launch. The app encrypts the plain sample files when it is given that seed.

- Compare changed screens with the [design boards](../design/mockups/README.md) in both themes. Check that actions reach the core, including after navigation and relaunch.
- Verify Locker and recovery-word protections on physical devices. Check capture, app switching, sheets and relocking. Use synthetic secrets only.
- For backup, [pair with a gateway](../deploy/gateway/README.md) and follow the [measurement protocol](maestro/backup-measurement.md). Check background transfers and recovery separately. Test notification actions after process restart and with the phone locked.

### Capturing boards

`mobile/scripts/capture-boards.sh <ios|android> <outdir> [Board...]` relaunches the debug app in the state each board draws, takes a screenshot and ranks the boards by distance from their images. Use the ranking to choose what to inspect. It is not a pass or fail. The [board map](../design/board-rooms.toml) names each board's room, events and demo world, and lists the boards that must be reached by hand. The [script header](scripts/capture-boards.sh) gives the setup and launch variables.

## Finding the implementation

Start at the [Android session](androidApp/src/main/kotlin/org/centraid/android/session/AppSession.kt) or [iOS shell](iosApp/Sources/ShellModel.swift). The [Kotlin binding](core/src/jnaMain) and [Swift binding](iosApp/Sources/Core.swift) call the same [C ABI](../crates/core-ffi/CONTRACT.md). Keep vault writes in Rust and platform-specific effects in the native app.

### Home Screen widgets

The phone gallery offers Today, Reminders, Health and Your widget. The first three need no choice: the phone asks for them by key, and [Rust](../crates/domain/src/apps/widgets/shipped.rs) decides what they show. For Your widget, use Settings → Widgets or choose Add as widget from a reminder list, saved filter, note, person, savings goal or album. The [room](../crates/screens/src/room/member_widgets) supplies the preview, controls and placement instructions. Saving a recipe updates its placed copies. Each phone keeps its own placements.

The [Rust widget protocol](../crates/core/src/device/member_widgets.rs) supplies the rendered rows, action tokens and refresh boundaries. The [Android provider](androidApp/src/main/kotlin/org/centraid/android/glance/WidgetReceivers.kt) runs private button broadcasts through the existing app session. Android launchers can disable widgets on force-stop. Open Centraid to resume updates. The [iPhone extension](iosApp/Widgets/YourWidget.swift) reads a protected display snapshot. Its [intents](iosApp/Shared/MemberWidgets.swift) hand the operation to the app. If a newly selected card has no current snapshot, Refresh asks the app for a fresh one.

Test button delivery with the app closed and a disposable vault. Confirm a single entry after repeating the same tap, cancellation of stale actions after a vault change, and removal of the last copy. Only the original token for a visible button can request a write. Never replay a failed gesture. Quick Add opens a draft.

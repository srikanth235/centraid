# Native toolchain boundaries

Linux can run the Rust/JVM binding gate, `cargo xtask gate --profile mobile-jvm`. That does not compile Compose, SwiftUI or run a phone. Android needs JDK 21 and an SDK; iOS needs macOS, the [pinned Xcode](../.xcode-version), XcodeGen, `protoc`, `protoc-gen-swift`, and CMake for the phone's engine build. Versions live in the [Gradle catalogue](gradle/libs.versions.toml).

## Building the Android app

From the repository root, with `ANDROID_HOME` set:

```sh
mobile/scripts/android-core.sh
cd mobile
./gradlew -Pcentraid.android=true :androidApp:assembleDebug
```

The Android core script accepts `x86_64` for an Intel emulator. If Gradle cannot discover Homebrew's JDK, set `JAVA_HOME` to its `libexec/openjdk.jdk/Contents/Home` or pass `-Dorg.gradle.java.installations.paths=<jdk>`.

## The iOS hand-off

From the repository root on macOS:

```sh
brew install protobuf swift-protobuf xcodegen cmake
bash mobile/scripts/select-xcode.sh
IPHONEOS_DEPLOYMENT_TARGET=$(cat mobile/ios-deployment-target) \
  mobile/scripts/ios-core.sh aarch64-apple-ios-sim
bash mobile/scripts/verify-ios.sh
```

After adding a Swift source or proto, regenerate the Xcode project from `mobile/iosApp` with `CENTRAID_IOS_DEPLOYMENT_TARGET=$(cat ../ios-deployment-target) xcodegen generate`. A generated project cannot notice a source it never listed. There is no `swift test` path: these sources import UIKit and link the app's C archive.

Separate simultaneous runs by simulator UDID and `CENTRAID_IOS_ARTIFACTS`/derived-data directories. Installing another UI-test runner on a shared simulator kills the active one even with separate build directories.

## Stale and mismatched native libraries

Gradle copies the Android `.so`; Xcode links the iOS archive by path. Neither necessarily rebuilds it when Rust changes. Rebuild the target slice before debugging a shell that behaves like older code. Phone builds include the `llama` feature while JVM checks omit it; `nm <archive> | grep -c llama_` distinguishes an engine-bearing archive from a library that can only answer `NO_ENGINE`.

Changing `IPHONEOS_DEPLOYMENT_TARGET` does not invalidate llama.cpp's Cargo build cache. Clean `llama-cpp-sys-2` for the target triple before rebuilding with a different floor.

JNA's desktop jar and Android AAR have the same Maven coordinates. Android needs the `@aar`: a desktop jar can install successfully yet lack `lib/<abi>/libjnidispatch.so` at the first ABI call. Inspect the APK with `unzip -l`. If only release fails on a class reached by name, inspect [R8 keep rules](androidApp/proguard-rules.pro); debug builds are not shrunk.

## Dependency locks

After a dependency change, resolve both Gradle modes from `mobile/`:

```sh
./gradlew dependencies :core:dependencies --write-locks
./gradlew -Pcentraid.android=true dependencies :core:dependencies :androidApp:dependencies --write-locks
```

The SDK-free and Android graphs differ. The IDE metadata aggregate configurations cannot share a lock across these modes; per-source-set configurations are locked in [build.gradle.kts](build.gradle.kts).

## Device-only evidence

Use a disposable demo vault from [demo-vault.sh](scripts/demo-vault.sh), never a member's live vault. [Maestro operation](maestro/README.md) and [backup measurements](maestro/backup-measurement.md) cover the external OS boundaries. Simulator screenshots do not prove physical iOS capture shielding; a sheet is a separate Android window, so an activity's `FLAG_SECURE` alone does not shield it. These boundaries are exercised in native tests but still need real-device evidence.

For [backup-fake](../crates/gateway/examples/backup_fake.rs), the iOS simulator shares the Mac network. An Android emulator reaches the machine at `10.0.2.2`; mDNS does not cross its NAT. Use `--announce 10.0.2.2` and the full pairing payload there, rather than expecting its short code to resolve by LAN browse.

A content-addressed image has no filename extension. `UIImage(contentsOfFile:)` may silently return nil for it; byte-sniffing `UIImage(data:)` avoids that platform trap. [ContentImage.swift](iosApp/Sources/ContentImage.swift) owns the implementation.

# `mobile/` — the ABI binding and the two native shells

The Rust core runs on the phone and decides everything a person sees ([`crates/screens`](../crates/screens)). A Compose shell and a SwiftUI shell draw the `ViewState` it pushes, send the `ScreenEvent`s a person causes and perform the generic `Effect`s it asks for ([#1020](https://github.com/srikanth235/centraid/issues/1020), [#1135](https://github.com/srikanth235/centraid/issues/1135)). There is no shared Kotlin layer above the ABI. `:core` targets Android and a host JVM for tests; iOS calls the Rust C ABI directly from Swift. `commonMain` holds the platform-free binding and screen transport, while `jnaMain` shares the JNA implementation between Android and the host JVM.

```
mobile/
├── core/        the C ABI binding — JNA on JVM and Android
├── androidApp/  Compose. Gated on -Pcentraid.android=true + ANDROID_HOME. Depends only on :core
├── iosApp/      SwiftUI + XcodeGen. Needs a macOS host. Links libcentraid_core_ffi.a directly
├── maestro/     the Home device flow, and the iOS transfer experiment's protocol
└── scripts/     the core's cross-builds (android-core.sh, ios-core.sh), the Swift proto generator
```

## What runs here, and what is a hand-off

The Linux `cargo xtask gate` proves Rust and JVM behavior. On a pull request that touches the shells, the `ios` job in `.github/workflows/gate.yml` builds the Rust simulator core, generates protobuf sources and the Xcode project, and runs the Centraid app’s XCTest bundle in Swift 6 mode on a hosted macOS simulator. Nightly, `.github/workflows/nightly.yml`'s `ios` job runs that suite and an unsigned generic iPhone build, and its `ios-a11y` job runs the accessibility audit (`mobile/iosApp/UITests`: `performAccessibilityAudit()` over Home, every app root and its More and Add sheets in light, dark and the largest text size, the VoiceOver reading order of four flows, and Reduce Motion) against the seeded demo vault. The audit's allowed issue counts are a ratchet in `UITests/audit-baseline.json`: they may fall and never rise. It retains and exports light/dark screenshot attachments for Calendar, the Notes editor, Photos, People and Money. Both nightly jobs upload compiler logs, screenshot PNGs and `.xcresult` bundles even on failure. The separate `android` job in the same workflow compiles the Compose shell's Kotlin against the Android SDK (`:androidApp:compileDebugKotlin`, no native core) and runs the fixture tests both shells read (`contracts/backup/check-controls.json`); it does not package or run the app. Simulator results do not establish physical-device behavior or performance; the remaining hand-offs are below.

| Provable on this machine (JVM and Rust) | An owner hand-off |
| --- | --- |
| the **real ABI round trip**: `open → call → next_event → free → close` from Kotlin over JNA against `libcentraid_core_ffi.so`, on a vault the Rust fixture binary founded (`:core:jvmTest`) | the same round trip through the direct Swift C binding on iOS, and through JNA on a device |
| the UI-thread assertion, the buffer accounting, the poison handling, the bounded-queue behaviour | a panic injected by the real library (it has no fault-injection point) |
| every screen's behaviour: `centraid_screens::testing::Driver` over the real core (`cargo test -p centraid-screens`) | the Compose screens and the SwiftUI views rendering |
| the emitted token table, catalogue and kit words match `design/tokens.toml` (`cargo xtask design --check`: the gate's `design` step, also run by the `mobile-jvm` step) | screenshot snapshots (none are committed; the boards in `design/mockups/` are the visual reference) |
| the pass service, the phone imports and the vault shelf's decisions (Rust tests in `crates/screens`) | the windows firing, the in-process iOS background passes (`beginBackgroundTask`, `BGContinuedProcessingTask`, `BGProcessingTask`), the PhotoKit and MediaStore walkers, the derivatives, the deletions — `maestro/backup-measurement.md` |
| `cargo xtask rules` over the shells' sources (no copy in a view, controls from the kit) | physical-device evidence for the flows the shells render |

Both shells have been seen running over the real core: the iOS shell compiles, links and runs its test bundle on a simulator ([#1080](https://github.com/srikanth235/centraid/issues/1080)'s device hand-off results), and the Android shell runs on an emulator against a seeded vault.

## The JVM gate

```sh
cd mobile && ./gradlew mobileJvm
```

`:core:jvmTest` and nothing else. It is the `mobile-jvm` step of `cargo xtask gate --profile mobile-jvm`, which `nightly.yml` runs; the step also runs the design drift check (`cargo xtask design --check`) and fails on drift.

**The gate builds the Rust cdylib, then `:core:jvmTest` creates a fresh Rust fixture.** Before running Gradle directly, build the cdylib yourself. Missing Cargo or a missing library fails the run:

```sh
cargo build -p centraid-core-ffi                                   # the cdylib
cargo run -p centraid-core-ffi --bin spike-fixture -- <build dir>  # a founded vault
```

**Both are built without `--features llama`**, so the cdylib the JVM tests load carries no engine: no Kotlin spec loads a model, `AssistRoundTripSpec` accepts the `NO_ENGINE` a present file reads as there. The JVM gate does not build llama.cpp. The two commands must stay in step: a different feature set on the second is a rebuild of the first.

The Gradle build resolves the library from `-Pcentraid.coreLibDir`, then `$CARGO_TARGET_DIR/debug`, then `<repo>/target/debug` — and **never** from the ambient loader path, because a test that silently loaded some other build of the core would be a test of whatever was installed on the machine.

There is no coverage report: the JVM target of `:core` is the one Kotlin module under test, and a number over it would say nothing about the shells.

## The toolchain

Current stable, pinned, and **not** the container's preinstalled versions (D-1020-E0-1):

|  |  |
| --- | --- |
| Gradle | **9.7.1**, via the committed wrapper, with `distributionSha256Sum` |
| Kotlin | **2.4.20** |
| AGP | **9.4.0** — the newest with no alpha/beta/rc suffix in Google's metadata |
| Wire | **7.0.1** (protobuf → Kotlin, over `crates/api-proto/proto`) |
| Kotest / Turbine / JNA | 6.2.5 / 1.2.1 / 5.19.1 |

**`org.gradle.warning.mode=fail`**: a deprecated Gradle feature is a red, not a line in the log. A Gradle or plugin upgrade therefore reds here first, which is the point. `mobile/gradle/libs.versions.toml` is the one place a version lives.

### Dependency locks

Every resolvable configuration of every project is locked (`dependencyLocking { lockAllConfigurations() }` in `mobile/build.gradle.kts`), in Gradle's default lock mode: a resolution that differs from the lock fails the build. The lock state is committed as `settings-gradle.lockfile` (the version catalogue) and one `gradle.lockfile` per project — `core/` and `androidApp/`. After changing a version or a dependency, rewrite them in **both** modes, no-flag first:

```sh
cd mobile
./gradlew dependencies :core:dependencies --write-locks
ANDROID_HOME=/path/to/Android/sdk ./gradlew -Pcentraid.android=true \
    dependencies :core:dependencies :androidApp:dependencies --write-locks
```

Each run rewrites the configurations it resolved and keeps the rest, so the second run adds the Android configurations beside the JVM ones rather than replacing them. After removing a target or source set, discard the obsolete configuration entries while regenerating the lockfiles.

Two things are not locked, on purpose:

- **The buildscript classpath**, where AGP arrives only under `-Pcentraid.android=true`; a lock of it would fail whichever mode did not write it. AGP's version is `libs.versions.toml`'s `agp`.
- **`allSourceSetsCompileDependenciesMetadata` and `allTestSourceSetsCompileDependenciesMetadata`**, the Kotlin plugin's IDE-import aggregates: with the flag they carry `:core`'s Android source set's AndroidX graph and without it they cannot, so no single lock fits both modes. No build task resolves them, and every per-source-set configuration they aggregate is locked.

## Building the Android app

```sh
export ANDROID_HOME=/path/to/Android/sdk
mobile/scripts/android-core.sh                                   # the Rust core into jniLibs, first and on every core change
cd mobile && ./gradlew -Pcentraid.android=true :androidApp:assembleDebug
```

Without the flag, `:androidApp` **is not in the build at all** and `mobile/settings.gradle.kts` says so once, on every configuration. With the flag and no `ANDROID_HOME`, it refuses with the sentence that names this section. It never skips silently. The `.so` in `jniLibs` is a copied file: nothing in Gradle knows it is stale (`.claude/skills/land/mobile.md`).

**A JDK 21 Gradle can find.** `:core` compiles with `jvmToolchain(21)`, and `:androidApp`'s unit tests run on JDK 21 for the same reason. Gradle looks for one where it is installed system-wide; a Homebrew `openjdk@21` is not there, and the build stops with "Cannot find a Java installation … matching languageVersion=21". Point `JAVA_HOME` at it (`export JAVA_HOME=$(brew --prefix openjdk@21)/libexec/openjdk.jdk/Contents/Home`), which the `mobile-jvm` gate needs as well, or pass `-Dorg.gradle.java.installations.paths=<that path>` to `./gradlew`.

A **release** build (`assembleRelease` or `bundleRelease`) is shrunk and obfuscated by R8; a debug build is not. The keep rules are `androidApp/proguard-rules.pro`, and they exist for JNA: its native dispatcher reaches back into `com.sun.jna` by name, and `CentraidLibrary`'s method names are the C symbols. A class reached by name that a debug run exercises and a release run crashes on is a missing rule there.

The AGP plugin is added to the build classpath **only** when the flag is set (`mobile/build.gradle.kts`'s `buildscript` block), so a machine with no SDK does not pay a download to reach a failure. The consequence is that `kotlin { androidLibrary { … } }` is configured **by name** rather than through typed accessors, and that block is therefore not type-checked here — the trade is stated in `mobile/core/build.gradle.kts` in full.

**JNA is one library in two packages and the package is the extension.** Same group, name and version — `net.java.dev.jna:jna` — published both as a jar and as an `.aar`. The jar bundles `libjnidispatch` for DESKTOP ABIs as ordinary resources; the aar carries the Android ones as real `lib/<abi>/libjnidispatch.so` entries, which is the only shape a packager installs and `System.loadLibrary` finds. Getting it wrong fails two ways and both were seen:

- **jar on Android** — the app builds, installs, runs, and the first `centraid_open` dies with `dlopen failed: library "libjnidispatch.so" not found`. A `@aar`-less catalogue alias resolves to the jar. `unzip -l` the APK: if you see `com/sun/jna/win32-x86-64/jnidispatch.dll` and no `lib/arm64-v8a/libjnidispatch.so`, this is what happened.
- **both** — `checkDebugDuplicateClasses` refuses out loud, because every `com.sun.jna` class is in each.

`mobile/core/build.gradle.kts` names the `@aar` extension explicitly and says why; the version still comes from the catalogue.

## The iOS hand-off

Everything on iOS needs a macOS host. In order:

```sh
# 0. THE RUST CORE, FIRST AND EVERY TIME IT CHANGES. The app links this archive
#    by PATH (iosApp/project.yml), so nothing but this step builds it, and a
#    stale one links with no error at all — see .claude/skills/land/mobile.md,
#    written after a byte door that compiled on every layer and ran as the
#    version from five hours earlier.
#    The core carries llama.cpp (the on-device chat's engine) when it is built
#    `--features llama` — every phone build says so, because the feature is off
#    by default (R-CHAT-10) and a core without it reports every model file as
#    NO_ENGINE. CMake builds llama.cpp from source: `cmake` must be on PATH, and
#    the deployment floor must be exported or the C++ is built for the SDK's own
#    version (27.0) and the device link fails on `___chkstk_darwin`. Cargo does
#    not rerun the llama build when the variable changes:
#    `cargo clean -p llama-cpp-sys-2 --target <triple>` after changing it.
#    `scripts/ios-core.sh` is this cargo command for the three slices, in the
#    dev profile; a simulator-only build passes its triple:
IPHONEOS_DEPLOYMENT_TARGET=$(cat mobile/ios-deployment-target) \
  mobile/scripts/ios-core.sh aarch64-apple-ios-sim

# 1. The generated Swift types: NO COMMAND. They are built, not carried.
#    `Sources/Generated` is protoc's output over `crates/api-proto/proto`
#    (gitignored), written by `mobile/scripts/generate-swift-protos.sh`, which
#    Xcode runs as the app target's PRE-BUILD phase and `xcodegen generate`
#    runs first through `options.preGenCommand` (the target globs `Sources`, so
#    the files must exist when the project is generated). The phase declares
#    every `.proto` as an input and every `.pb.swift` as an output, so editing
#    a `.proto` re-runs it on the next build and an untouched tree does not.
#    It needs `protoc` and `protoc-gen-swift`, and stops the build naming the
#    command when either is missing:
brew install protobuf swift-protobuf

# 2. The Xcode project. `project.yml` is the source; the `.xcodeproj` is NOT
#    committed (mobile/.gitignore). Re-run it after
#    ADDING a source file: the target globs a directory, and a new
#    `Sources/**.swift` is invisible until the project is regenerated. The same
#    goes for ADDING a `.proto`: the phase's file lists (`iosApp/.generated/`,
#    gitignored) are rewritten by this command.
brew install xcodegen
cd mobile/iosApp && export CENTRAID_IOS_DEPLOYMENT_TARGET=$(cat ../ios-deployment-target)
xcodegen generate

# 3. The tests: the fixtures decoded by SwiftProtobuf, the icon silhouettes,
#    the font registration. A SIMULATOR, and the only route: see the note below.
cd mobile/iosApp && xcodebuild -project Centraid.xcodeproj -scheme Centraid \
  -destination 'platform=iOS Simulator,name=iPhone 17 Pro' test
```

**Which steps a change needs.** Every step is silent when skipped, so the rule is by what changed, not by what failed:

| You changed | Re-run | Why it is silent otherwise |
| --- | --- | --- |
| anything under `crates/` the core links — a screen, a command, a query, a proto | 0 | the app links the Rust archive by path; a stale slice answers the old arm and nothing says so (`.claude/skills/land/mobile.md`) |
| `crates/api-proto/proto/**` — an edited message | 0; nothing for Swift | Xcode's pre-build phase regenerates `Sources/Generated` when a `.proto` is newer than its output |
| a NEW `crates/api-proto/proto/**/*.proto` file | 2 | the phase's input and output lists are written by `xcodegen generate`; a proto the project does not list is a type Swift does not have |
| a new `Sources/**.swift` file | 2 | the target globs a directory, and the project is generated |

Building beside other work on one Mac: give each `xcodebuild` its own `-derivedDataPath`.

The iOS app embeds a WidgetKit extension for Today and Health. The extension reads the app's finished snapshot from its App Group container; it never opens the vault. Today's intents and `centraid://agenda?open=<key>` links enter the app through the Rust core.

**THERE IS NO `swift test`, AND NO SWIFTPM PACKAGE.** `Sources/` imports **UIKit**, which is not a macOS framework, so a host build cannot compile it, and the app target links the core's C archive (`iosApp/CoreBridge` maps `crates/core-ffi/include/centraid.h` to the Swift module `CentraidCoreC`). SwiftProtobuf is a package dependency of the XcodeGen project (`project.yml`), resolved by Xcode.

The simulator bundle is the one route, and it is the right one: `FontRegistrationTests` asserts `UIFont(name:)` resolves, that `UIAppFonts` names every emitted file, and that the 400 register resolves to the derived 470 face rather than a plain 400 static — none of which means anything without a real app bundle, since the last one reads `familyName` and the CoreText weight trait back out of the registered bytes. The test target needs `GENERATE_INFOPLIST_FILE` (it has no `Info.plist`) and the app target `PRODUCT_MODULE_NAME: CentraidApp`, because `Tests/` says `@testable import CentraidApp` and XcodeGen names a module after its target.

**A decode that fails renders the screen's loading state**, never an empty one: an empty `.data` case would be a screen claiming an empty vault before it had read one.

**Xcode is pinned to `26.3`** in the root `.xcode-version`, shared by the PR simulator job and the mobile/prebuilt iOS release lanes. `mobile/scripts/select-xcode.sh` fails if that Xcode is unavailable; it never silently uses the runner default. The [macOS 15 ARM64 runner image manifest](https://github.com/actions/runner-images/blob/main/images/macos/macos-15-arm64-Readme.md) (image `20261028.0489.1`, checked 2026-11-02) lists Xcode 26.3 (`17C529`) and the iOS 26.2 SDK/runtime. The previous 26.6 pin was unavailable and its selector silently continued. Both XcodeGen projects use Swift 6 language mode.

To reproduce the CI verification after installing the tools and rebuilding the simulator Rust archive, run `bash mobile/scripts/verify-ios.sh` from the repository root. It creates its own simulator using an installed runtime supported by the selected SDK (or runs on an existing one named in `CENTRAID_IOS_SIMULATOR`, which it leaves standing) and writes logs/results under `target/ios-verification`. It requires a supported runtime and fails when none is installed.

Concurrent verification runs need separate simulator UDIDs and artifact/derived-data directories. Set a distinct `CENTRAID_IOS_ARTIFACTS` for each `verify-ios.sh` run and let it create its private simulator. An existing simulator supplied through `CENTRAID_IOS_SIMULATOR` must be used exclusively: installing another build of `CentraidUITests-Runner` on it terminates the active runner with SIGKILL, even when the builds use separate derived-data directories.

### What iOS performs

`Sources/Core.swift` (`actor Core`) is the Swift binding of the five symbols; `Sources/ScreenStore.swift` holds navigation, views and the effect performers; `Sources/RustScreenHost.swift` is the one place that maps `ViewState.kind` to a view. The platform work behind the effects lives beside them:

| Platform work | Where |
| --- | --- |
| secure stores: the Keychain over `kSecClassGenericPassword` with `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly` (a background task reads while locked, and a credential cannot ride an iCloud or encrypted-backup restore onto another device), and the synchronised seed, and each gateway writer grant (`gateway-pending.<vault>.<gateway>` during preparation and `gateway-token.<vault>.<gateway>` after confirmation, both device-only) | `SecretStores.swift` |
| the link (`NWPathMonitor`) and the charger (`UIDevice` battery monitoring) as the `LinkRead` and `PassFacts` facts | `PassFacts.swift` |
| the photo library: grant, pages, one resource streamed out of Photos (`requestDataForAssetResource`) into the stage door, tiers rendered from the current edit, the change watch | `PhoneLibrary.swift`, `PhotoEditRenderer.swift`, `StageDoor.swift` |
| the in-process background passes (`beginBackgroundTask`, `BGContinuedProcessingTask`, `BGProcessingTask` / `BGAppRefreshTask`) | `BackgroundPasses.swift` |
| the gateway browse (`NWBrowser`, `_centraid-gateway._tcp`) | `GatewayBrowser.swift` |

## Sensitive screens

Rust marks every Locker room `secure`; Android consumes that flag through `SecureWindow` (`FLAG_SECURE`) and sets the secure policy on each Room sheet's own dialog window and iOS wraps the room in `WordsShield` and marks it privacy-sensitive. The recovery flows also pass their own `secure` state to those shields: making or showing words protects the phase that displays them, and entering words protects the input grid. iOS covers secure content when captured or inactive and hosts it in the secure-text canvas to exclude screenshots. These protections are driven by view state independently of the legacy `ScreenshotShield` effect. Physical-device capture behavior still needs the checks below.

## The other hand-offs

| What | The command | The evidence it should produce |
| --- | --- | --- |
| The backup measurement | [`maestro/backup-measurement.md`](maestro/backup-measurement.md) — three claims on named reference devices: a first backup in an evening, a night's photos confirmed with the app closed, a restored grid in minutes | each claim's numbers and its pass or fail, recorded where that document says |
| The Maestro flow | `maestro test mobile/maestro/flows` (`home.yaml` first; the flows are written against the iOS bundle id, so an Android run uses a copy with `appId: dev.centraid`) with `MAESTRO_VERSION=2.6.1` — see [`maestro/README.md`](maestro/README.md) | a run ledger. **Add the `testTag`/`accessibilityIdentifier` values from `flows/selectors.md` first**, paired with the run that proves each selects exactly one thing |
| Android Macrobenchmark | `./gradlew -Pcentraid.android=true :androidApp:connectedBenchmarkAndroidTest` | the numbers that promote `../tests/journeys.json`'s parked Android ceilings (R-1020-20: a named device, never an emulator) |
| Store delivery | `.github/workflows/lane-release-mobile.yml` | Submission is not implemented: `submit=true` fails explicitly before building. Store signing/provisioning and a real uploader must be configured before delivery can succeed. Android builds also fail until the lane downloads and verifies matching native JNI libraries; the prebuilt lane publishes raw JNI slices, not an AAR. |
| The gateway browse (#1080, Q-1080-D3, #1152) | on a Mac and a simulator, then on an Android phone, each with a paired gateway: stop the gateway, start it on another port or address on the same network, open the app (or tap Back up now) and watch Backup read the gateway reachable again within one pass with no re-pair; `GatewayBrowseTests` (iOS) and `GatewayBrowseTest` / `GatewayBrowsingTest` (Android) cover the browse's decisions over fakes, and `dns-sd -R x _centraid-gateway._tcp local 17443 gw=<id>` plus a TCP listener on that port is a stand-in advertisement. On Android check an Android 14 or newer phone and an Android 13 or older one, because the resolve differs between them | a reached gateway after a move with no re-pair, on each platform |
| The first-launch deck on both phones (#1152) | `maestro test mobile/maestro/flows/first-launch.yaml` then `onboarding.yaml` with `MAESTRO_VERSION=2.6.1`, on an Android emulator with a cleared app (the `appId: dev.centraid` copy) and on a simulator; swipe, Skip and TalkBack's order by hand on Android | both flows green on each platform, or the failing step with a recording |
| Money's home, the People verb strip, the 18 pt margins, the file picker's types and the lightbox's media type on an Android phone (#1152) | open each by hand on an Android 13 and an Android 14+ phone | a screenshot per screen; Money's three tabs beside the simulator's |
| The Swift written without a compiler (#1152) | the simulator test command above, then the shield / scrub / recovery-key / Home checks and the search and picker checks | a green `CentraidTests` run and a line per check |
| Swift snapshots | the step-3 command with `-only-testing:CentraidTests/Snapshot*`, after adding `swift-snapshot-testing` | committed reference images, one per screen per scheme |

## The ABI, in one paragraph

`dev.centraid.core.CentraidCore` (Kotlin) and `Core` (Swift) are the only things that know the ABI exists. Each opens, runs the handshake, checks the artifact identity, and hands up an answer or a typed refusal, never `null`. Every buffer the library allocates is copied into the host language's bytes and freed in the same `finally`, on every path including the timeout; on the JVM, `buffersHandedOver == buffersFreed` is asserted after two hundred calls. `call` is `suspend` and hops to the core dispatcher before it touches the ABI, and it asserts it is not on the UI thread **after** the hop — because the realistic bug is a shell that passed `Dispatchers.Main` as the core dispatcher, and that is the case the assertion has to catch. Read [`crates/core-ffi/CONTRACT.md`](../crates/core-ffi/CONTRACT.md) before touching any of it: ten clauses, each with a Rust test, and a shell's memory safety depends on claims that are not visible in the signatures.

Above `:core`, Android's `dev.centraid.core.Screens` holds the screen runtime's `navigation`, `views` and `effects` as flows; iOS's `ScreenStore` holds the same over `Core`. `mobile/core` is the JVM binding spike (D-1020-D2-7) grown up. Android serializes screen requests before hopping to the core IO dispatcher, so an earlier keystroke cannot overtake a later one; applying its response happens under the same request lock. The native event reader and other core doors keep their existing concurrency.

## Generated files — do not edit

| File | Generator | The drift check |
| --- | --- | --- |
| `androidApp/src/main/kotlin/dev/centraid/android/design/{Tokens,Catalog,Words}.kt` | `cargo xtask design` from `design/tokens.toml` and `design/icons.toml` (the kit's words from `crates/screens/src/strings/shared.rs`) | `cargo xtask design --check`, the gate's `design` step |
| `iosApp/Design/{Theme,Catalog,Words,DesignScale}.swift` | the same | the same |
| `iosApp/Resources/Assets.xcassets/Colors/*.colorset` (the redesign's colours, light and dark built in), `iosApp/Resources/Fonts`, `androidApp/src/main/res/{values/colors.xml,values-night/colors.xml,values/dimens.xml,font}` | the same | the same |
| the Wire types | `crates/api-proto/proto`, by Gradle's `generateCommonMainProtos` | `buf lint` / `buf breaking`; the task is a build input, so a stale tree is not possible |
| `iosApp/Sources/Generated/**` (the SwiftProtobuf types) | `mobile/scripts/generate-swift-protos.sh`: Xcode's pre-build phase, and `xcodegen generate`'s `preGenCommand` | none needed: the phase re-runs when a `.proto` changes, and `Sources/Generated` is gitignored |

One generator (Rust, no formatter after it), N committed artifacts, one check that fails on drift. A hand-maintained Kotlin colour table would be a fourth lowering with no drift gate — and so would a hand-maintained app catalogue, icon set or kit word, which is why the generator carries them rather than eight app names and 139 silhouettes being typed into two languages. A view's other copy is the Rust `ViewState`'s: the words live in `crates/screens/src/strings`, and the [wording rules](../.claude/skills/design/wording.md).

## The shells, and what they hold

**Views decide nothing**: a label, sentence, chip, hue key, accessibility label, empty-state choice, enabled flag, grid packing or destination a view needs and the `ViewState` does not carry is a gap in the Rust view, never a computation in Swift or Compose. **Every value is a token or a stated geometry:** no `.secondary`, no SF Symbols, no Material icons. `Catalog.kt`/`Catalog.swift` carry the same 24×24 path data the web renderer draws; Compose reads it with `PathParser`, iOS with `Sources/Icon.swift`, and `Tests/IconSilhouetteTests.swift` asserts every emitted silhouette parses.

**Android** (`androidApp/src/main/kotlin/dev/centraid/android`). `session/AppSession.kt` opens the process's one core over `filesDir` (`{"shelf": dir}`) and its one `Screens`, counted so an activity and a WorkManager window share it. `session/ShellEffects.kt` and `kit/ScreenEffects.kt` handle their current native work. `session/LibraryRoll.kt` answers the camera-roll service from MediaStore, `session/Stage.kt` streams bytes through the stage door, `session/ImportsRelay.kt` tells the imports the two facts only the shell knows, `session/PhoneWatchers.kt` watches the phone's calendar and address book, `session/GatewayBrowsing.kt`, `session/GatewayBrowse.kt` and `session/NsdBrowse.kt` browse the LAN for a gateway, and `backup/PassWork.kt` maps Rust's windows onto WorkManager. `screens/RustRoot.kt` draws the route stack Rust holds; `MainActivity` names no screen and no destination. Agenda widgets, shortcuts and their deep links are not implemented.

**iOS** (`iosApp/Sources`). `ShellModel.swift` opens `Core` over the app's data directory with the same fronting config, `ScreenStore` holds what it pushes, and the platform work above answers its effects.

**Native shell verification** ([#1152](https://github.com/srikanth235/centraid/issues/1152)). `cargo xtask rules` runs `native-spells-no-screen-id`, `native-names-no-command`, `walker-platform-law`, `health-read-only`, `status-line-no-close-key`, `one-keyboard-toolbar`, `form-save-gate` and `skeleton-is-neutral`; `cargo xtask design --check` verifies shared tokens, icons and kit words; platform behavior and UI rendering are tested by the Kotlin JVM/Robolectric and XCTest/XCUITest suites.

**A route can be a sheet** (`Route.sheet`, set by the Rust route builder: Money's target, Photos' picker). The shell never names the screen to know. iOS holds it in `ShellModel.sheet` beside `path`, presented from `CentraidApp` with `.sheet(item:)`, on the stack of the place the member is in; Android draws the entry under it and the screen composes its own `ModalBottomSheet` (`SheetPage`). The X, a swipe down and a finished screen all close it the same way, and Rust is told the pop.

Adding an app screen is a Rust change: protos, a screen, strings, a registry entry. The shells then need a view for the new `ViewState` arm — one SwiftUI file and one Compose file under the app's folder, routed from `RustScreenHost.swift` and `screens/RustRoot.kt` — and nothing else: a route is whatever the row carries.

### Reads the shells perform for Rust

Rust decides what to read, when and what to do with it (windows, the zero rule, diffs, which vault rows change); the shell reads the phone and answers.


## Seeing it with real data: make a vault

**The phone is the vault** (#1029 §1). Nothing is paired and nothing is placed: the shell founds its own vault, in the app's own data directory, and that file is the authority. A device that holds no vault opens onto Welcome (Rust's `room/first.rs`: four rooms of the courtyard mark, `RoomGlyph.mark`) over **Get started** and **Restore backup**; both open `words.make` or `words.enter` rather than founding at the tap. A fresh vault then shows Connect your apps (one switch per phone store) before Home; a restored vault skips it. With a vault already held, the gear → **Vault** → **Make a vault on this phone** adds another. Onboarding asks the core for the teaching starter rows (`FOUND_CONTENT_STARTERS`, `crates/core/src/starters.rs`) and founds nothing else; `maestro/flows/onboarding.yaml` is the claim.

**A demo vault for app checks.** `mobile/scripts/demo-vault.sh ios|android|both` founds a demo vault from `mobile/scripts/demo-world.json`, a world drawn from the design boards (about 20 people, a week of events, reminders in coloured lists, notes, documents, 40-odd generated photographs, two months of rupee transactions with a budget, Locker items, trashed rows and earlier versions in every app, three chats), and places it in the simulator's or device's app data (`Documents/demo-vault/vault.db` on iOS, `files/demo-vault/vault.db` on Android). It prints `CENTRAID_DEMO_SEED=<hex>`, the seed of the public 24 demo words (23 × `abandon`, then `art`), which also restore a backed-up demo vault, which a DEBUG build takes as the iOS launch environment `CENTRAID_DEV_SEED` or the Android intent extra `dev.centraid.DEV_SEED` to key the vault. `CENTRAID_DEMO_DIR` names the staging directory and `CENTRAID_SIMULATOR` a simulator other than the booted one.

**Boards beside the app.** `mobile/scripts/reseed-sim.sh <udid> <Centraid.app>` reinstalls the app on a simulator, seeds the demo vault, enrols Face ID and launches with the demo seed. `mobile/scripts/verify-boards.sh <outdir> <Board>…` renders each light board (`cargo xtask design render`) to `<outdir>/<Board>.board.png`, leaves `<Board>.app.png` for the simulator shot (`xcrun simctl io <udid> screenshot …`) and writes `<outdir>/index.html` with the pairs side by side.

**Pairing is with a gateway the member runs, for its sealed backup** ([#1080](https://github.com/srikanth235/centraid/issues/1080), [#1212](https://github.com/srikanth235/centraid/issues/1212)). The gateway runs `centraid-gateway pair --data-dir <dir>`, which prints a `PairPayload` v3 as JSON/QR and an 8-character Crockford Base32 short pairing code (`XXXX-XXXX`, published via encrypted Pkarr with mDNS fallback); the phone's **Pair with your backup device** screen (`pair.laptop`) takes the scan or the short code in its main field, "Pairing code"; a quiet link, "Paste the full pairing text instead", opens a second field, "Pairing text", for a phone with no camera and a gateway that publishes no short code (`--relay off`). Pairing text pasted into the code field moves to that field, and no sentence shows the member JSON. `mobile/scripts/demo-vault.sh` seeds one vault at `demo-vault/vault.db` in the selected device or simulator's app data; the device has one active vault and no vault switcher.

## The 24 words, and pairing: what the views must do

The screens are Rust's (`words.make`, `words.enter`, `words.show`, `pair.laptop`); the views are `Sources/WordsViews.swift` and `PairLaptopPageView.swift` on iOS and `screens/words/` and `screens/pairing/` on Android. Three duties belong to the views while a screen's `secure` is set, because nothing in Rust can perform them:

- **Capture shielding, no clipboard, no autocorrect or keyboard learning on the cells.** **Android** sets `FLAG_SECURE` on the activity window **and** on the sheet's own dialog window (a `ModalBottomSheet` is a separate window, and the activity flag alone does not cover it); its word fields drop the text toolbar and the clipboard (`LocalTextToolbar`, `LocalClipboard`) and ask the keyboard for `IME_FLAG_NO_PERSONALIZED_LEARNING`, `NO_SUGGESTIONS` and `VISIBLE_PASSWORD` — Gboard ignores `NO_SUGGESTIONS` on plain text. **iOS** hosts the content in a secure text field's canvas and covers it while `UIScreen.isCaptured` or the scene is not active; `WordField` is a UIKit field with no edit menu, paste, drag or drop, and no autocorrection, spelling, prediction or content type. A simulator screenshot reads the framebuffer, so the iOS shield is verified only on a device). `NoAutofill` also keeps Android's autofill service off the Locker editor.
- **The scan is the shell's** (`ScanCode`): with no camera the effect answers a photo picker, and a refusal falls back to typing the code. iOS reads the square with AVFoundation (`AVCaptureMetadataOutput`, `.qr`) rather than VisionKit's `DataScannerViewController`, which needs an A12, and asks for camera access only when the scan is tapped. **Android** reads it with CameraX (`camera-camera2`, `-lifecycle`, `-view`) feeding ZXing's `MultiFormatReader` (QR only, inverted codes too, for a light-on-dark terminal) in `screens/words/PairScanner.kt` — pure Java, no Google Play services and no model download. The manifest declares `CAMERA` with `android.hardware.camera` and `camera.any` as `required=false`; because the permission is declared, Docs' Scan asks for it at the tap too and answers the `PickFile` effect `denied` on a refusal (`screens/docs/DocsFiles.kt`).
- **Recovered vault keys survive reopening.** Custody verifies the restored seed, then prepares each recovered vault's index and own-key mapping and waits for the native secret-store write acknowledgements and exact readback. All held-key restore targets are collected before one final adoption mounts the recovered vaults and brings one forward. The existing per-vault pending marker completes interrupted metadata persistence on the next launch. Navigation never carries an unfinished index batch away with the recovery screen.

- **Discovery** (#1080, #1212): the pairing payload carries the gateway's `EndpointId`, optional `relay` URL, and direct address hints, and the core keeps them in `state.db` (`CBS3`). `serve` advertises `_centraid-gateway._tcp`, and iOS declares it in `NSBonjourServices` beside `NSLocalNetworkUsageDescription`. **iOS browses** (`GatewayBrowser.swift`, `NWBrowser`) when Rust asks (`BrowseGateways`): each result carrying a TXT `gw` is resolved to `host:port` by one outbound connect per IP family and reported as `GatewaysSighted`; the match is by `gw` and never by name, and the core's `refresh_destination` keeps an address only if iroh QUIC authenticates the paired `EndpointId` and `RpcOp::Info` confirms that gateway. The phone never listens. **Android browses too** (`session/NsdBrowse.kt`, `NsdManager.discoverServices`, #1152): the same effect, answered the same way. A discovered service carries no TXT record until it is resolved, so Android resolves every advertisement of the type and drops the ones with no `gw` afterwards (iOS drops them before its connect); from Android 14 the service-info callback reports every address, below it `resolveService` gives one and runs one at a time. A multicast lock is held only while a window runs (`CHANGE_WIFI_MULTICAST_STATE`), and a browse ends on `on: false` or when the runtime closes the screen that asked (`session/GatewayBrowsing.kt` against `Screens.views`). The phone never listens on either platform, and the real-network check on a phone is a hand-off (above).

## Thumbnails, and the two traps between a byte and a pixel

The core answers a byte-door request with a **path**, never bytes: the platform opens the file, so decoding and caching stay where they belong (`ContentImage` on both shells). Two things will waste an afternoon if you do not know them:

- **`UIImage(contentsOfFile:)` leans on the path extension.** A content-addressed file is named by its digest and has none, so that initializer returns nil for every photograph in the store — silently. `UIImage(data:)` sniffs the bytes, and is the only thing that can be right when the name is a hash.
- **The Rust archive is linked by path** and nothing rebuilds it. See `.claude/skills/land/mobile.md` and step 0 above.

A cell stays a placeholder when the door says the bytes are not here, when it refuses to call them embeddable (`image/svg+xml` is executed by a renderer in the embedding page's origin), or when they are **not a still image** — a video's thumbnail is its poster derivative, and handing a mosaic an MP4 draws a blank that reads as a failed render.

## The backup plane, native half (#1080, #1212)

The pass service in Rust decides when a pass runs, over what, and what the Backup screen and Home's line say. The shells carry the platform's half:

- **Windows.** Rust sends the windows it wants (`ScheduleWindows`) and the shell maps each onto the OS, then reports `ShellFact.window` when one opens and answers `PassWindowDone`. iOS gives each window its own identifier (iOS keeps one pending request per identifier): the refresh window (`dev.centraid.sync-pass`), the night shift as a processing window that needs external power and a network (`dev.centraid.upload-pass`), and the one-off nudge as a processing window with a network and no charger (`dev.centraid.nudge-pass`), and resubmits after every pass because a `BGTaskRequest` is one-shot. Android enqueues WorkManager work (`backup/PassWork.kt`): a periodic window on Wi-Fi unless the rule lets photographs cross cellular, an hourly night shift on a charger and Wi-Fi, and a one-off nudge under the rule's floor.
- **In-process execution on both shells.** Both iOS and Android run backup passes in-process inside the Rust core over `iroh 1.5.0` QUIC (there is no `URLSession` background uploader, `BackgroundUploads.swift`, or `os_bundles` handoff). On iOS (`BackgroundPasses.swift`), foreground departure uses `beginBackgroundTask`, user-initiated `"Back up now"` uses `BGContinuedProcessingTask` (iOS 26+), and scheduled/overnight windows use `BGProcessingTask` / `BGAppRefreshTask`. On Android (`backup/PassWork.kt`, `backup/BackupNow.kt`), WorkManager runs passes in-process inside its worker window.
- **Back up now** is a run the platform keeps alive (Android's user-initiated job or a `dataSync` service, `backup/BackupNow.kt`; iOS's awake screen / `BGContinuedProcessingTask`); a second press while a run goes starts nothing. The battery sentence is Rust's; whether battery saving applies is the shell's to read and report.
- **The way back and free-up-space.** The download arrow on a grid cell or the lightbox is Rust's `fetch_original`; freeing space runs Rust's census/releasable/released flow and asks the shell only `LibraryDelete` (`backup/MediaStoreDeleter.kt`).

Backup per-app item totals count each visible record, including distinct Docs wrappers and a shared original shown in both Docs and Photos. Trashed records do not increase visible totals; intentionally excluded videos remain counted and are named separately. File coverage determines each app's confirmed/waiting/left-out item counts. Byte ownership stays separate: original/derivative bytes and global totals are counted once. A left-out note without bytes attributed to that app names the count alone.

People's item total counts its visible circle: it excludes the owner, pets and entities without a person row. Those hidden records remain in the snapshot and its raw record weights; item-count presentation never reallocates their backup bytes.

## Notifications: reminders and alerts (#1173)

The Rust notify service is implemented in `crates/core/src/notify/`; iOS and Android reconcile its notification set with the operating system. Its end-to-end behavior still needs the device checks listed below.

- **The diff.** The future set remains bounded at 48. A shell removes stale future alarms but keeps delivered cards until acted on or dismissed, unless Rust explicitly names them in `cancel_delivered_ids`. Each result returns actual delivered IDs and opaque source fingerprints. Rust validates those exact task/event sources, including past rows outside the future window, with at most one read per distinct returned source; a failed read preserves a card. Stored alert changes, deletion, a departed vault, or an expired/replaced action receipt permit cancellation; advancing the clock, a recurrence period, locale or display zone does not. Cards without fingerprints retain eligible sources until an action, dismissal or definite source invalidation. Switching vaults clears the departed owner’s notifications. Dismissed past cards are never reconstructed from a historical scan. The shell adds or replaces the remaining future requests; upstream `live_ids` also guards cached alarms, and backup notices retain their separate channel and permission facts. iOS reads what `UNUserNotificationCenter` holds and builds a calendar trigger from `fire_local` in `zone` (`Notifications.swift`). Android keeps its own record of the set in a versioned private preferences file and arms one `AlarmManager` alarm per item (`notify/Notify.kt`). The alarm is exact when the platform grants `SCHEDULE_EXACT_ALARM` and inexact otherwise. A receiver posts each notification through `NotificationManager` on one channel named by Rust, and a boot, time or zone receiver re-arms from the record and posts an eligible reminder once if its moment passed while the phone was off. Background windows refill the bounded 90-day horizon.
- **Permission** is asked only when the set first holds something that would fire (`ask_permission`); refused is quiet: nothing is held and nothing is said. Each answer reports permission, exact-alarm availability, native channel state and the held count (`NotificationsScheduled`). The editor can open the platform notification settings through the supplied effect. A foreground return reconciles even an unchanged set, so a grant changed in Settings is seen without editing a reminder.
- **The buttons.** Mark as done, Snooze 1 hour and Tomorrow, and a tap, come back as `ShellFact.notification_answered` with the id and verb as received and a stable `press_id`. The native outbox persists the press before consuming its card and drains after startup; retries keep the same invocation identity. Done and Snooze require no unlock. Snooze changes only `task.snoozed_until`, never the due date. Rust writes (`complete-task`, `edit-task`) and answers with a new set carrying a short receipt that offers Undo. The shell holds the app awake (iOS's delegate, Android's `goAsync`) until a performed schedule carries that exact `(notification_id, verb, press_id)` in `completed_answers`. Startup and permission-refresh schedules cannot acknowledge another action. A committed action is terminal only after its receipt write is acknowledged; Undo waits for the guarded inverse and acknowledged receipt removal, and a failed receipt write waits for partial-write cleanup. The iOS delegate uses explicit completion callbacks: it copies only the response id/action, awaits the answer on the main actor and completes the OS callback there, including after suspension. A repeating task offers Mark as done only, and an event offers no buttons; a tap opens it.
- **A receipt survives its process.** One bounded metadata envelope in the existing device-only secret store holds its identity, task, history cursor, original ten-minute deadline and stable Undo invocation key. It carries no copy of the task's words. The service waits for storage acknowledgement and the mounted foreground vault before scheduling or processing a cold action. A failed store read is not absence, and an unacknowledged write advertises no Undo. Restart never renews the deadline. An accepted Undo is acknowledged before its guarded inverse runs; a retry before expiry uses the same key, and an expired receipt is cleared without applying an inverse. One existing history page, bounded at 100 versions, guards against later touches of those fields; inability to establish that guard refuses the notification Undo. Other fields' later edits are preserved.
- **The phone's clock format.** Task and event bodies use the kit's 12/24-hour formatting. The format changes their words, never their identity or scheduled instant.

### Notification device checks still owed (#1188)

Nothing here runs a simulator or a device; each of these is unproven until someone does it.

- **Android:** an exact-alarm reminder sounds on time with the screen off; the lock screen shows Done and Snooze and each works without unlocking; with "show details" off the lock screen says only that a reminder or an event is due; power the phone off across a reminder's moment and the boot says it late, once; change the zone and the clock and see the set re-armed; switch the Reminders channel off and see the editor row say so with an Open Settings button that opens the app's notification settings.
- **iOS:** a locked-phone Done and Snooze press records without unlocking and without the app opening; the Open Settings button opens the app's Settings page; with the preview setting off the lock screen shows no titles; a zone change under a running app re-arms.
- **Both:** the 90-day horizon's paused notice appears when a day-91 reminder exists and a background window refills the set; a snoozed task keeps its due date and sounds again an hour later, and Undo brings the original reminder back.

## Android, end to end

```sh
mobile/scripts/android-core.sh                                   # the Rust core, first
cd mobile && ./gradlew -Pcentraid.android=true :androidApp:installDebug
```

The app screens are covered on Android by `:androidApp:assembleDebug` and its unit tests; the emulator is the hand-off for walking them, and `adb` hangs on some hosts — when it does, say so rather than claim a walk.

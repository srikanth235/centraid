// `:androidApp` — the Compose shell (#1020, D-1020-E1).
//
// INCLUDED ONLY UNDER `-Pcentraid.android=true` with an Android SDK present;
// `mobile/settings.gradle.kts` is the gate and it refuses loudly rather than
// skipping. Nothing in this module is compiled on the machines that run
// `cargo xtask gate`; the pull request's `android` job in
// `.github/workflows/gate.yml` compiles it (`compileDebugKotlin`), and
// `mobile/README.md` states the rest as an owner hand-off with the exact command.
//
// A `com.android.application` module over `:core`, the ABI binding, per the
// AGP 9 layout: the application plugin and the Kotlin Multiplatform plugin are
// incompatible in one module from AGP 9 on, so the binding stays a KMP library
// and everything above it is this module (#1135: the screens, the session and
// every decision are Rust's).

import com.android.build.api.variant.HostTestBuilder
import org.gradle.api.DefaultTask
import org.gradle.api.file.ConfigurableFileCollection
import org.gradle.api.file.DirectoryProperty
import org.gradle.api.file.FileSystemOperations
import org.gradle.api.tasks.InputFiles
import org.gradle.api.tasks.OutputDirectory
import org.gradle.api.tasks.PathSensitive
import org.gradle.api.tasks.PathSensitivity
import org.gradle.api.tasks.TaskAction
import javax.inject.Inject

plugins {
    id("com.android.application")
    alias(libs.plugins.compose.compiler)
}

abstract class FilterReleaseAssets : DefaultTask() {
    @get:InputFiles
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val sourceAssets: ConfigurableFileCollection

    @get:OutputDirectory
    abstract val filteredAssets: DirectoryProperty

    @get:Inject
    abstract val fileSystemOperations: FileSystemOperations

    @TaskAction
    fun filterFixtures() {
        fileSystemOperations.sync {
            from(sourceAssets)
            exclude("demo-vault.sqlite3", "work-vault.sqlite3")
            into(filteredAssets)
        }
        filteredAssets.get().asFile.mkdirs()
    }
}

val filterReleaseAssets = tasks.register<FilterReleaseAssets>("filterReleaseAssets") {
    sourceAssets.from(fileTree("src/main/assets"))
    filteredAssets.set(layout.buildDirectory.dir("generated/release-assets-filtered"))
}

val debugAbi = providers.gradleProperty("centraid.android.debugAbi").getOrElse("arm64-v8a")
require(debugAbi == "arm64-v8a" || debugAbi == "x86_64") { "Unsupported debug ABI: $debugAbi" }
if (debugAbi == "x86_64") {
    require(file("src/debug/jniLibs/$debugAbi/libcentraid_core_ffi.so").isFile) {
        "Build the emulator core with mobile/scripts/android-core.sh x86_64 first"
    }
}

val checkReleaseCore = tasks.register("checkReleaseCore") {
    val core = file("src/release/jniLibs/arm64-v8a/libcentraid_core_ffi.so")
    doLast {
        check(core.isFile) { "No release core. Run mobile/scripts/android-core.sh --release first" }
    }
}
tasks.configureEach {
    if (name == "mergeReleaseJniLibFolders") dependsOn(checkReleaseCore)
}

android {
    namespace = "org.centraid.android"
    compileSdk = 36

    defaultConfig {
        applicationId = "org.centraid"
        // The shipped floor; raising it drops devices, so it moves only by a
        // decision, not by a toolchain default.
        minSdk = 24
        targetSdk = 36
        versionCode = 1
        versionName = "1.0.0-alpha.0"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    compileOptions {
        isCoreLibraryDesugaringEnabled = true
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures { compose = true }

    // Robolectric needs the app's resources (the fonts, the night palette) to draw a screen.
    testOptions { unitTests.isIncludeAndroidResources = true }

    // A RELEASE BUILD IS SHRUNK AND OBFUSCATED BY R8. The libraries carry their
    // own consumer rules; what they cannot know is in `proguard-rules.pro` —
    // JNA, whose native dispatcher reaches back into Java by class and member
    // NAME, and `:core`'s `CentraidLibrary`, whose method names ARE the C
    // symbols. A debug build is unshrunk, so a rule missing there shows only in
    // a release build.
    buildTypes {
        // JNA also supplies ABIs for which this build has no Rust core.
        debug {
            ndk { abiFilters += debugAbi }
        }
        release {
            ndk { abiFilters += "arm64-v8a" }
            isMinifyEnabled = true
            // Nothing looks a resource up by name (`getIdentifier`): fonts are
            // `R.font`, the XML is named by the manifest.
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }

    // ALL APP DATA IS EXCLUDED FROM AUTO BACKUP AND DEVICE-TO-DEVICE TRANSFER.
    // In v0 this was written by `plugins/withCentraidAndroidPrivacy.cjs` into a generated project; here
    // it is source, which is the whole point of retiring the prebuild.
    // `mobile/scripts/demo-vault.sh` uses `src/main/assets` for local Debug fixtures. Release gets
    // a filtered copy of this directory; future variant-specific shipped assets belong in
    // `src/release/assets`.
    sourceSets {
        getByName("main").assets.directories.clear()
        getByName("debug").assets.directories.add("src/main/assets")
    }

    packaging {
        resources.excludes.add("META-INF/*")
    }
}

androidComponents {
    beforeVariants(selector().withBuildType("release")) { variant ->
        variant.hostTests.getValue(HostTestBuilder.UNIT_TEST_TYPE).enable = true
    }
    onVariants(selector().withBuildType("release")) { variant ->
        val assets = requireNotNull(variant.sources.assets) { "Release variant has no asset sources" }
        assets.addGeneratedSourceDirectory(filterReleaseAssets) { task -> task.filteredAssets }
    }
}

dependencies {
    coreLibraryDesugaring(libs.desugar.jdk.libs)
    implementation(project(":core"))
    // WHAT `:core`'s PUBLIC TYPES ARE MADE OF: the Wire messages it generates and
    // the coroutines its session speaks. Named here, not inherited.
    implementation(libs.wire.runtime)
    implementation(libs.kotlinx.coroutines.core)
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.material3)
    implementation(libs.haze)
    implementation(libs.androidx.compose.material.icons.core)
    implementation(libs.androidx.work.runtime)
    // Locker's unlock (#1047, D-5): `BiometricPrompt` needs a FragmentActivity,
    // which `MainActivity` is for this reason alone.
    implementation(libs.androidx.biometric)
    implementation(libs.androidx.credentials)
    // The secret stores' Block Store half (`kit/SecretStores.kt`) and the `Task.await` it uses.
    implementation(libs.gms.blockstore)
    implementation(libs.mlkit.text)
    androidTestImplementation(libs.androidx.test.runner)
    androidTestImplementation(libs.androidx.test.junit)
    implementation(libs.kotlinx.coroutines.play.services)
    // ...and a fragment runtime new enough to take Compose's request codes.
    implementation(libs.androidx.fragment)
    // Pairing's scan (#1047 E6): CameraX frames into ZXing's QR reader.
    implementation(libs.androidx.camera.camera2)
    implementation(libs.androidx.camera.lifecycle)
    implementation(libs.androidx.camera.view)
    implementation(libs.zxing.core)
    // Health (#1129): Health Connect's client, read only (R-1129-7).
    implementation(libs.androidx.health.connect)
    implementation(libs.androidx.media3.exoplayer)
    implementation(libs.androidx.media3.transformer)
    implementation(libs.androidx.media3.ui)
    // `debugImplementation`, NOT `androidRuntimeClasspath` (#1020, wave A).
    //
    // `androidRuntimeClasspath` is the accessor the AGP 9 KMP LIBRARY plugin
    // (`com.android.kotlin.multiplatform.library`) introduces in place of
    // `debugImplementation`. This module is `com.android.application`, where
    // that configuration does not exist and the debug variant accessor is still
    // the right one — the two halves of the AGP 9 migration, applied to the
    // wrong half. Invisible until a machine with an Android SDK compiled it.
    debugImplementation(libs.androidx.compose.ui.tooling)

    // VIRTUAL TIME for the gateway browse's window and cadence (`GatewayBrowseTest`).
    testImplementation(libs.kotlinx.coroutines.test)

    // ROBOLECTRIC AND ROBORAZZI for the Compose unit tests and the opt-in review capture
    // (`RustRoomReviewCaptureTest`). Robolectric needs an SDK jar to download.
    testImplementation(libs.robolectric)
    testImplementation(libs.roborazzi)
    testImplementation(libs.roborazzi.compose)

    // THE ACCESSIBILITY SUITE (#1202, S4): Compose UI tests under Robolectric. The manifest artifact registers the
    // empty activity the rule launches. (The Accessibility Test Framework cannot see inside a Compose view under
    // Robolectric; `a11y/A11y.kt` says what asks the same questions instead.)
    testImplementation(libs.androidx.compose.ui.test.junit4)
    debugImplementation(libs.androidx.compose.ui.test.manifest)
}

// THE UNIT TESTS RUN ON JDK 21. `:core` compiles with
// `jvmToolchain(21)`, so its classes are Java 21 bytecode; a test task left
// on the JVM that runs Gradle cannot load them where that JVM is older
// (`UnsupportedClassVersionError` on every test, seen on a JDK 17 Mac).
tasks.withType<Test>().configureEach {
    javaLauncher.set(javaToolchains.launcherFor { languageVersion.set(JavaLanguageVersion.of(21)) })
    System.getProperties().stringPropertyNames()
        .filter { it.startsWith("roborazzi.") }
        .forEach { key -> systemProperty(key, System.getProperty(key)) }
}

// THE ANDROID PLUGIN'S CLASSPATH, ADDED ONLY WHEN THE GATE IS OPEN.
//
// `plugins { alias(libs.plugins.android...) apply false }` would resolve AGP
// from `google()` on every configuration of this build, including on a machine
// with no Android SDK where nothing can use it — a download to reach a failure.
// A `buildscript` block is the one place Gradle lets that resolution be
// conditional, and subprojects inherit the classpath, which is what
// `mobile/{core,androidApp}/build.gradle.kts` then apply by id.
//
// The gate itself (the ANDROID_HOME check and its message) is in
// `settings.gradle.kts`, which runs first.
buildscript {
    dependencies {
        // The property, and the AGP version, read WITHOUT the version-catalogue
        // accessors: a `buildscript` block is compiled before them.
        // `gradle/libs.versions.toml` stays the single source of the version.
        if (gradle.startParameter.projectProperties["centraid.android"] == "true") {
            val agpVersion = file("gradle/libs.versions.toml")
                .readLines()
                .first { it.startsWith("agp = ") }
                .substringAfter('"')
                .substringBefore('"')
            classpath("com.android.tools.build:gradle:$agpVersion")
        }
    }
}

plugins {
    alias(libs.plugins.kotlin.multiplatform) apply false
    alias(libs.plugins.wire) apply false
}

val repositoryRoot: java.io.File = rootDir.parentFile

allprojects {
    extra["repositoryRoot"] = repositoryRoot

    // EVERY RESOLVED CONFIGURATION IS LOCKED (#1047). Each project's
    // `gradle.lockfile` is the reviewed answer to "which versions did this
    // build resolve", so a transitive bump or a range re-pick is a diff rather
    // than a silent change. The lock state is written in both modes (with and
    // without `-Pcentraid.android=true`) into one file per project; the
    // command is in mobile/README.md -> "Dependency locks".
    dependencyLocking {
        lockAllConfigurations()
    }
    // EXCEPT the Kotlin plugin's two IDE-import aggregates. They are the one
    // place a mode leaks into a non-Android configuration: with the flag they
    // carry `androidMain`'s AndroidX graph, without it they cannot (no Android
    // variant is resolvable), so a single lock state cannot fit both modes. No
    // compile, test or link task resolves them; the per-source-set
    // configurations they aggregate are all locked.
    configurations.matching {
        it.name == "allSourceSetsCompileDependenciesMetadata" ||
            it.name == "allTestSourceSetsCompileDependenciesMetadata"
    }.configureEach {
        resolutionStrategy.deactivateDependencyLocking()
    }
}

tasks.register("mobileJvm") {
    group = "verification"
    description =
        "What `cargo xtask gate`'s mobile-jvm step runs: the JVM-provable half " +
            "of the mobile tree. Everything else is an owner hand-off (mobile/README.md)."
    dependsOn(":core:jvmTest")
}

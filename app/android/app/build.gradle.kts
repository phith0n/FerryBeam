import java.util.Base64
import java.util.Properties

plugins {
    id("com.android.application")
    // The Flutter Gradle Plugin must be applied after the Android and Kotlin Gradle plugins.
    id("dev.flutter.flutter-gradle-plugin")
}

// Test hooks (debug launch options read from the `fb_args` intent extra) are
// compiled in only when the build passes --dart-define=FB_TEST_HOOKS=true,
// the same switch the Dart side reads (lib/dev/flags.dart). The Flutter
// tool hands dart-defines to Gradle base64-encoded in `dart-defines`.
val fbTestHooks: Boolean = (project.findProperty("dart-defines") as String?)
    ?.split(",")
    ?.map { String(Base64.getDecoder().decode(it)) }
    ?.contains("FB_TEST_HOOKS=true")
    ?: false

// The test-hooks build is a separate app: application ID app.ferrybeam.dev,
// shown as "FerryBeam Dev" with an amber icon (src/hooks/res). It has its own
// data directory, Keystore entries, notification channels and provider
// authorities (all derived from the application ID), so it installs next to
// the real FerryBeam and never touches it. Like the dev flavor on macOS and
// iOS: a build with hooks is always app.ferrybeam.dev, and app.ferrybeam
// never has hooks. The check at the end of this file refuses any other
// combination; FerryBeamApp.kt and lib/main.dart check again at run time.
// Only the application ID changes: the Kotlin package and `namespace` stay
// app.ferrybeam.
val fbApplicationId = "app.ferrybeam"
val fbDevApplicationId = "app.ferrybeam.dev"

// Release signing: one FerryBeam key shared by every development machine,
// so an APK built on the Mac can replace one built on Windows and back.
// `android/key.properties` (git-ignored, one per machine) names the
// keystore and its passwords: storeFile, storePassword, keyAlias,
// keyPassword. Without it release builds fall back to this machine's
// debug key. The keystore and a ready key.properties are kept outside the
// repository (docs/development/releasing.md, Android, "Signing"). Read as UTF-8: the keystore
// path can contain non-ASCII folder names, which Properties.load(InputStream)
// would decode as ISO-8859-1.
val releaseKey = Properties().apply {
    val f = rootProject.file("key.properties")
    if (f.exists()) f.reader(Charsets.UTF_8).use { load(it) }
}

android {
    namespace = "app.ferrybeam"
    compileSdk = flutter.compileSdkVersion
    ndkVersion = flutter.ndkVersion

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        applicationId = if (fbTestHooks) fbDevApplicationId else fbApplicationId
        // You can update the following values to match your application needs.
        // For more information, see: https://flutter.dev/to/review-gradle-config.
        minSdk = flutter.minSdkVersion
        targetSdk = flutter.targetSdkVersion
        // Uses the version code from pubspec.yaml. When using split APKs, 1000 * ABI_VERSION
        // is added automatically by Flutter. (https://developer.android.com/studio/build/configure-apk-splits#configure-APK-versions)
        // You can force using the value of versionCode by specifying the `-P force-version-code-ignoring-abi=true`
        // flag during build.
        versionCode = flutter.versionCode
        versionName = flutter.versionName
        buildConfigField("boolean", "FB_TEST_HOOKS", fbTestHooks.toString())
        buildConfigField("String", "FB_DEV_APPLICATION_ID", "\"$fbDevApplicationId\"")

        // Native code only for the ABIs Flutter is built for (`--target-platform`, e.g. the
        // release workflow's android-arm,android-arm64). The Flutter plugin sets every ABI it
        // supports, x86_64 included, so plugins' own x86_64 libraries (ML Kit) would end up in
        // lib/x86_64 next to no Flutter or Rust library, and an x86_64 device (Chromebook,
        // emulator) would pick that ABI and crash at launch instead of running the ARM code.
        // Set here, in defaultConfig, so it replaces the plugin's list instead of adding to it.
        val flutterAbis = (findProperty("target-platform") as String?)
            ?.split(",")
            ?.mapNotNull {
                mapOf(
                    "android-arm" to "armeabi-v7a",
                    "android-arm64" to "arm64-v8a",
                    "android-x64" to "x86_64",
                )[it.trim()]
            }
        if (!flutterAbis.isNullOrEmpty()) {
            ndk {
                abiFilters.clear()
                abiFilters += flutterAbis
            }
        }
    }

    // Name and icon of the test-hooks app. Build-type source sets win over
    // `main`, so these replace app_name and the icon background without
    // duplicate-resource errors; builds without hooks never see them.
    if (fbTestHooks) {
        sourceSets.matching { it.name in setOf("debug", "profile", "release") }.configureEach {
            res.srcDir("src/hooks/res")
        }
    }

    buildFeatures {
        buildConfig = true
    }

    if (!releaseKey.isEmpty) {
        signingConfigs {
            create("release") {
                storeFile = file(releaseKey.getProperty("storeFile"))
                storePassword = releaseKey.getProperty("storePassword")
                keyAlias = releaseKey.getProperty("keyAlias")
                keyPassword = releaseKey.getProperty("keyPassword")
            }
        }
    }

    buildTypes {
        release {
            signingConfig = if (releaseKey.isEmpty) {
                signingConfigs.getByName("debug")
            } else {
                signingConfigs.getByName("release")
            }
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

flutter {
    source = "../.."
}

// Build-time guard (see the top of this file): test hooks if and only if the
// application ID is app.ferrybeam.dev.
androidComponents {
    onVariants { variant ->
        val id = variant.applicationId.get()
        if ((id == fbDevApplicationId) != fbTestHooks) {
            throw GradleException(
                "FerryBeam: application ID $id with FB_TEST_HOOKS=$fbTestHooks. " +
                    "Test-hook builds must be $fbDevApplicationId and " +
                    "$fbApplicationId must never carry test hooks.",
            )
        }
    }
}

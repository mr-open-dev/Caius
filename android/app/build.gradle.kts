plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

// The interface is the one the desktop uses. Build it first: cargo xtask ui ../public/caius
val ui = layout.buildDirectory.dir("generated/ui")
val copyUi by tasks.registering(Sync::class) {
    from("../../public/caius") { exclude("icon.svg") }
    from("../../rust/apps/caius-ui/index.html")
    into(ui.map { it.dir("ui") })
    // The release job downloads the built interface into public/caius, which also has an index.html.
    // The newer file from caius-ui is the one we want, so duplicates are allowed and the last one wins.
    duplicatesStrategy = org.gradle.api.file.DuplicatesStrategy.INCLUDE
}

android {
    namespace = "dev.caius.android"
    compileSdk = 35
    defaultConfig {
        applicationId = "dev.caius.android"
        minSdk = 26
        targetSdk = 35
        versionCode = (System.getenv("CAIUS_VERSION_CODE") ?: "1").toInt()
        versionName = System.getenv("CAIUS_VERSION") ?: "0.1.2"
    }
    // One file per processor, and one that holds all of them.
    splits.abi {
        isEnable = true
        reset()
        include("arm64-v8a", "armeabi-v7a", "x86_64")
        isUniversalApk = true
    }
    val store = System.getenv("CAIUS_KEYSTORE")
    signingConfigs {
        if (store != null) create("release") {
            storeFile = file(store)
            storePassword = System.getenv("CAIUS_KEYSTORE_PASSWORD")
            keyAlias = System.getenv("CAIUS_KEY_ALIAS")
            keyPassword = System.getenv("CAIUS_KEY_PASSWORD") ?: System.getenv("CAIUS_KEYSTORE_PASSWORD")
        }
    }
    buildTypes.getByName("release") {
        // Rust calls Kotlin by name, so names stay as they are.
        isMinifyEnabled = false
        signingConfig = signingConfigs.findByName("release")
    }
    sourceSets["main"].assets.srcDir(ui)
    androidResources { noCompress += "wasm" }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
    lint { checkReleaseBuilds = false }
}

tasks.named("preBuild") { dependsOn(copyUi) }

dependencies {
    implementation("androidx.webkit:webkit:1.12.1")
    // Reads the QR code on the phone itself, without Google services. Apache-2.0.
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")
}

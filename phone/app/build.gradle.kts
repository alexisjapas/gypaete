plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.parcelize")
}

// Where `build-phone` puts the core, which is in Rust, and its Kotlin side.
val core = providers.environmentVariable("GYPAETE_PHONE_BUILD").get()

// The one version of the repository, which only its owner changes.
val gypaete = Regex("""(?m)^version = "(\d+)\.(\d+)\.(\d+)"""")
    .find(rootDir.resolve("../Cargo.toml").readText())!!
    .groupValues.drop(1).map(String::toInt)

android {
    namespace = "org.gypaete.phone"
    compileSdk {
        version = release(37) { minorApiLevel = 2 }
    }
    buildToolsVersion = "37.0.0"
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "org.gypaete.phone"
        minSdk = 29
        targetSdk = 36
        versionCode = gypaete[0] * 1_000_000 + gypaete[1] * 1_000 + gypaete[2] + 1
        versionName = gypaete.joinToString(".")
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard.pro")
            // It is installed by hand for now: with the key of who builds it. Nix
            // has no key, and leaves that to `install-phone`.
            if (!providers.gradleProperty("unsigned").isPresent) {
                signingConfig = signingConfigs.getByName("debug")
            }
            vcsInfo.include = false
        }
    }

    sourceSets.getByName("main") {
        kotlin.directories += "$core/kotlin"
        jniLibs.directories += "$core/jniLibs"
        // The fonts of the window, and the one of the terminals.
        assets.directories += "../../crates/gypaete-desktop/fonts"
        assets.directories += "$core/fonts"
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_21
        targetCompatibility = JavaVersion.VERSION_21
    }

    // What is in the file depends on the sources alone. This list is for the
    // store of Google, and encrypted differently each time.
    dependenciesInfo { includeInApk = false }

    buildFeatures { compose = true }
    packaging { resources.excludes += "META-INF/{AL2.0,LGPL2.1}" }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.12.00"))
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.13.1")
    implementation("androidx.lifecycle:lifecycle-process:2.11.1")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    // How the core is called, by what UniFFI writes.
    implementation("net.java.dev.jna:jna:5.19.1@aar")
    // The code of a computer: seen by the camera, and read on the phone.
    implementation("androidx.camera:camera-camera2:1.7.0")
    implementation("androidx.camera:camera-lifecycle:1.7.0")
    implementation("androidx.camera:camera-view:1.7.0")
    implementation("com.google.zxing:core:3.6.0")
}

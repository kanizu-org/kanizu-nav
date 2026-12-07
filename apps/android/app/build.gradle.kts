plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
}

// knz-ffi (with the renderer), the JNI glue and the synthetic fixtures, built from
// the Rust workspace into build/ by scripts/build-native.sh. Nothing here is checked in.
val knzJniLibs = layout.buildDirectory.dir("generated/knz/jniLibs")
val knzAssets = layout.buildDirectory.dir("generated/knz/assets")

val knzNative by tasks.registering(Exec::class) {
    group = "build"
    description = "Builds libknz_ffi.so + libknz_jni.so via cargo-ndk and writes the synthetic fixtures."
    val script = rootProject.file("scripts/build-native.sh")
    inputs.file(script)
    inputs.file("src/main/c/knz_jni.c")
    inputs.file(rootProject.file("../../crates/knz-ffi/include/knz_ffi.h"))
    outputs.dir(knzJniLibs)
    outputs.dir(knzAssets)
    // Cargo tracks the Rust sources itself and a no-op build takes a second: always ask it.
    outputs.upToDateWhen { false }
    commandLine(script.absolutePath, knzJniLibs.get().asFile.absolutePath, knzAssets.get().asFile.absolutePath)
}

android {
    namespace = "dev.kanizu.nav"
    compileSdk = 36
    // Used by AGP to strip the native libraries when packaging.
    ndkVersion = "29.0.14206865"

    defaultConfig {
        applicationId = "dev.kanizu.nav"
        // Android 10: Vulkan 1.1 is required of every 64-bit device launched with it,
        // and ANativeWindow / AHardwareBuffer behave the same on everything above.
        minSdk = 29
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0-b6.0"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        ndk {
            // arm64 only for B6.0. Add "x86_64" here and in KNZ_ABIS for an emulator.
            abiFilters += listOf("arm64-v8a")
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            // Signed with the debug key so that a release APK can be side-loaded for profiling.
            signingConfig = signingConfigs.getByName("debug")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_21
        targetCompatibility = JavaVersion.VERSION_21
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    sourceSets {
        getByName("main") {
            jniLibs.directories.add(knzJniLibs.get().asFile.absolutePath)
            assets.directories.add(knzAssets.get().asFile.absolutePath)
        }
    }

    androidResources {
        // Fixtures are copied out once and memory-mapped; keep them stored so openFd can size them.
        noCompress += "knznav"
    }

    packaging {
        jniLibs {
            // Stored uncompressed and page-aligned: the loader maps them straight out of the APK.
            useLegacyPackaging = false
        }
    }

    testOptions {
        unitTests.isReturnDefaultValues = true
    }
}

kotlin {
    jvmToolchain(21)
}

tasks.named("preBuild") { dependsOn(knzNative) }

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.ui)
    implementation(libs.compose.foundation)
    implementation(libs.compose.material3)
    implementation(libs.compose.ui.tooling.preview)
    debugImplementation(libs.compose.ui.tooling)
    debugImplementation(libs.compose.ui.test.manifest)
    implementation(libs.kotlinx.serialization.json)

    testImplementation(libs.junit)
    androidTestImplementation(platform(libs.compose.bom))
    androidTestImplementation(libs.compose.ui.test.junit4)
    androidTestImplementation(libs.androidx.test.runner)
    androidTestImplementation(libs.androidx.test.junit)
    androidTestImplementation(libs.junit)
    androidTestImplementation(platform(libs.compose.bom))
    androidTestImplementation(libs.compose.ui.test.junit4)
    debugImplementation(libs.compose.ui.test.manifest)
}

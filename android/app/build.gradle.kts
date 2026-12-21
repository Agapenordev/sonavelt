// one version for the whole project: the desktop's Cargo.toml, one folder up once this sits in the repo's android/
val version = rootProject.file("../Cargo.toml").takeIf { it.exists() }?.readLines()
    ?.firstOrNull { it.startsWith("version") }?.substringAfter('"')?.substringBefore('"') ?: "0.1.0"

// this version's lines of ../CHANGELOG.md, which the app shows under Notifications
val changes = rootProject.file("../CHANGELOG.md").takeIf { it.exists() }?.readText()?.let { log ->
    "\n$log".split("\n## ").drop(1).firstOrNull { it.trim().split(Regex("\\s+")).firstOrNull() == version }?.substringAfter('\n')
}.orEmpty()

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.serialization")
}

android {
    namespace = "app.sonavelt"
    compileSdk {
        version = release(37) { minorApiLevel = 1 }
    }

    defaultConfig {
        applicationId = "app.sonavelt"
        minSdk = 28
        targetSdk = 36
        // 0.5.5 -> 505: grows with every release, as Android requires for updates
        versionCode = version.split('.').map { it.toInt() }.let { (a, b, c) -> a * 10_000 + b * 100 + c }
        versionName = version
        buildConfigField("String", "CHANGES", "\"" + changes.replace("\\", "\\\\").replace("\"", "\\\"").replace("\n", "\\n") + "\"")
    }

    // the release key comes from the environment (CI secrets, or your shell); without it, the debug key
    signingConfigs {
        System.getenv("SONAVELT_KEYSTORE")?.let { path ->
            create("release") {
                storeFile = file(path)
                storePassword = System.getenv("SONAVELT_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("SONAVELT_KEY_ALIAS") ?: "sonavelt"
                keyPassword = System.getenv("SONAVELT_KEY_PASSWORD") ?: System.getenv("SONAVELT_KEYSTORE_PASSWORD")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            // updates install only over an app signed with the same key: publish with the release key only
            signingConfig = signingConfigs.findByName("release") ?: signingConfigs.getByName("debug")
        }
    }
    compileOptions {
        isCoreLibraryDesugaringEnabled = true // NewPipeExtractor uses newer java.* APIs
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }
    packaging { resources.excludes += "/META-INF/{AL2.0,LGPL2.1}" }
}

dependencies {
    val media3 = "1.11.1"
    implementation(platform("androidx.compose:compose-bom:2026.11.01"))
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.media3:media3-exoplayer:$media3")
    implementation("androidx.media3:media3-exoplayer-hls:$media3")
    implementation("androidx.media3:media3-session:$media3")
    implementation("androidx.media3:media3-datasource:$media3")
    implementation("androidx.media3:media3-database:$media3")
    implementation("com.github.TeamNewPipe:NewPipeExtractor:v0.27.1")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.13.0")
    implementation("fr.acinq.secp256k1:secp256k1-kmp-jni-android:0.26.0") // sync: Schnorr signatures and ECDH
    implementation("com.squareup.okhttp3:okhttp:5.5.1") // sync: websockets to Nostr relays
    implementation("com.journeyapps:zxing-android-embedded:4.3.0") // sync: scanning the pairing code without Google Play services
    implementation("com.google.zxing:core:3.5.3") // sync: drawing the pairing code
    coreLibraryDesugaring("com.android.tools:desugar_jdk_libs_nio:2.1.5")

    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20250517") // the real org.json; android.jar only has stubs
    testImplementation("fr.acinq.secp256k1:secp256k1-kmp-jni-jvm:0.26.0") // the same native secp256k1, for the JVM
    testImplementation("com.squareup.okhttp3:mockwebserver:5.5.1")
}

plugins { id("com.android.application"); id("org.jetbrains.kotlin.android"); id("org.jetbrains.kotlin.plugin.compose") }
val cargoVersion = Regex("(?m)^version\\s*=\\s*\"([^\"]+)\"").find(rootProject.file("../Cargo.toml").readText())?.groupValues?.get(1) ?: "0.1.2"
val bundledAssets = tasks.register<Copy>("bundleHushAssets") {
    from(rootProject.file("../assets/models/silero-vad-v6.2-F32.gguf")) { into("models") }
    from(rootProject.file("../assets/sounds")) { include("*.wav"); into("sounds") }
    into(layout.buildDirectory.dir("generated/hushAssets"))
}
android {
    namespace = "com.asterxsk.hush"
    compileSdk = 35
    defaultConfig { applicationId = "com.asterxsk.hush"; minSdk = 26; targetSdk = 35; versionCode = 12; versionName = cargoVersion; ndk { abiFilters += listOf("arm64-v8a") } }
    signingConfigs {
        if (!System.getenv("HUSH_KEYSTORE_PATH").isNullOrBlank()) create("release") {
            storeFile = file(System.getenv("HUSH_KEYSTORE_PATH")); storePassword = System.getenv("HUSH_KEYSTORE_PASSWORD")
            keyAlias = System.getenv("HUSH_KEY_ALIAS"); keyPassword = System.getenv("HUSH_KEY_PASSWORD")
        }
    }
    buildTypes { getByName("release") { isMinifyEnabled = true; signingConfig = signingConfigs.findByName("release") ?: signingConfigs.getByName("debug"); proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro") } }
    buildFeatures { compose = true; buildConfig = true }
    compileOptions { sourceCompatibility = JavaVersion.VERSION_17; targetCompatibility = JavaVersion.VERSION_17 }
    kotlinOptions { jvmTarget = "17" }
    sourceSets["main"].assets.srcDir(layout.buildDirectory.dir("generated/hushAssets"))
    packaging { jniLibs { useLegacyPackaging = false } }
}
tasks.named("preBuild").configure { dependsOn(bundledAssets) }
dependencies {
    implementation(platform("androidx.compose:compose-bom:2025.03.01"))
    implementation("androidx.activity:activity-compose:1.10.1")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.8.7")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.8.7")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.1")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20240303")
}

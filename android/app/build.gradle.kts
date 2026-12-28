plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
    id("com.google.devtools.ksp")
    id("androidx.room")
}

android {
    namespace = "nl.leon.food"
    compileSdk = 36
    defaultConfig {
        applicationId = "nl.leon.food"
        minSdk = 26
        targetSdk = 36
        // Elke uitgave heeft een hogere versionCode; zie docs/ANDROID.md.
        versionCode = (System.getenv("LFM_VERSION_CODE") ?: "1").toInt()
        versionName = "0.1.0"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }
    val store = System.getenv("LFM_KEYSTORE")
    signingConfigs {
        if (store != null) create("release") {
            storeFile = file(store)
            storePassword = System.getenv("LFM_KEYSTORE_PASSWORD")
            keyAlias = System.getenv("LFM_KEY_ALIAS") ?: "food"
            keyPassword = System.getenv("LFM_KEYSTORE_PASSWORD")
        }
    }
    buildTypes {
        release {
            isMinifyEnabled = false
            signingConfig = signingConfigs.findByName("release")
        }
    }
    compileOptions { sourceCompatibility = JavaVersion.VERSION_17; targetCompatibility = JavaVersion.VERSION_17 }
    buildFeatures { compose = true; buildConfig = true }
    sourceSets["test"].resources.srcDir("../../testdata")
    packaging { resources.excludes += "META-INF/{AL2.0,LGPL2.1}" }
}
kotlin { compilerOptions { jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17) } }
room { schemaDirectory("$projectDir/schemas") }

dependencies {
    val bom = platform("androidx.compose:compose-bom:2025.09.00")
    implementation(bom)
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.activity:activity-compose:1.11.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.9.4")
    implementation("androidx.room:room-runtime:2.8.0")
    implementation("androidx.room:room-ktx:2.8.0")
    ksp("androidx.room:room-compiler:2.8.0")
    implementation("androidx.work:work-runtime-ktx:2.10.5")
    // Scannen in een systeemvenster, dus zonder cameratoestemming voor deze app.
    implementation("com.google.android.gms:play-services-code-scanner:16.1.0")
    // Tekst op foto's lezen gebeurt volledig op de telefoon.
    implementation("com.google.mlkit:text-recognition:16.0.1")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20250517")
    androidTestImplementation(bom)
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test:core-ktx:1.7.0")
    androidTestImplementation("androidx.compose.ui:ui-test-junit4")
    debugImplementation("androidx.compose.ui:ui-test-manifest")
}

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "moe.svr.psvrp.input"
    compileSdk = 35
    sourceSets["main"].assets.srcDir(rootDir.resolve("notices"))
    sourceSets["main"].java.srcDir("../shared/src/main/kotlin")
    defaultConfig {
        applicationId = "moe.svr.psvrp.input"
        minSdk = 35
        targetSdk = 35
        versionCode = 3
        versionName = "0.1.0"
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin {
    jvmToolchain(21)
    compilerOptions.jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
}

dependencies {
    testImplementation("junit:junit:4.13.2")
}

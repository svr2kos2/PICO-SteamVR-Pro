import org.gradle.api.tasks.testing.Test

plugins {
    id("com.android.application") version "8.13.2"
    id("org.jetbrains.kotlin.android") version "2.1.20"
}

val probeFiles = listOf("pvs9.hex", "pos1.hex", "xrf2.hex", "frm9.hex")
val samples = files(probeFiles.map { rootDir.resolve("../protocol/fixtures/$it") })

abstract class StageProbeSamples : DefaultTask() {
    @get:InputFiles
    @get:PathSensitive(PathSensitivity.NAME_ONLY)
    abstract val fixtures: ConfigurableFileCollection

    @get:OutputDirectory
    abstract val output: DirectoryProperty

    @TaskAction fun stage() {
        val target = output.get().asFile
        fixtures.forEach { it.copyTo(target.resolve(it.name), overwrite = true) }
    }
}

androidComponents.onVariants { variant ->
    val stage = tasks.register<StageProbeSamples>("stage" + variant.name.replaceFirstChar { it.uppercase() } + "Samples") {
        fixtures.from(samples)
    }
    variant.sources.assets!!.addGeneratedSourceDirectory(stage, StageProbeSamples::output)
}

val legendBuild = providers.gradleProperty("legendPlus").orNull == "true"
android {
    namespace = "dev.svr2k.psvrp.headset"
    sourceSets["main"].java.srcDir("shared/src/main/kotlin")
    compileSdk = 35
    ndkVersion = "28.2.13676358"

    defaultConfig {
        applicationId = if (legendBuild) "dev.svr2k.psvrp.legend" else "dev.svr2k.psvrp.headset"
        manifestPlaceholders["appLabel"] = if (legendBuild) "PSVRP Legend+" else "@string/app_name"
        minSdk = 35
        targetSdk = 35
        versionCode = 1
        versionName = "0.1.0-dev"
        ndk { abiFilters += "arm64-v8a" }
        externalNativeBuild.cmake.arguments += listOf(
            "-DANDROID_STL=c++_static", "-DPSVRP_OFFLINE=${gradle.startParameter.isOffline}",
        )
    }

    externalNativeBuild.cmake {
        path = file("CMakeLists.txt")
        version = "3.22.1"
    }
    packaging.jniLibs.useLegacyPackaging = true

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

val videoPort = providers.gradleProperty("probePort")
val audioPort = providers.gradleProperty("audioProbePort")
tasks.withType<Test>().configureEach {
    inputs.files(samples)
    inputs.files("../protocol/fixtures/xhc1.hex", "../protocol/fixtures/xhi1.hex",
        "../protocol/fixtures/xhc2.hex", "../protocol/fixtures/xhi2.hex")
    systemProperty("psvrp.fixtures", rootDir.resolve("../protocol/fixtures").absolutePath)
    if (videoPort.isPresent || audioPort.isPresent) {
        if (videoPort.isPresent) {
            systemProperty("psvrp.probePort", videoPort.get())
            filter.includeTestsMatching("*.RustProbeTest")
        }
        if (audioPort.isPresent) {
            systemProperty("psvrp.audioProbePort", audioPort.get())
            filter.includeTestsMatching("*.RustAudioProbeTest")
        }
        // Each listener exits after its test. Never replay cached results.
        outputs.upToDateWhen { false }
        outputs.doNotCacheIf("live local TCP probe") { true }
        testLogging.showStandardStreams = true
    } else {
        filter.excludeTestsMatching("*.RustProbeTest")
        filter.excludeTestsMatching("*.RustAudioProbeTest")
    }
}

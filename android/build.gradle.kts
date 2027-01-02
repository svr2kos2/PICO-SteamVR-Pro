import groovy.json.JsonSlurper
import java.io.DataOutputStream
import org.gradle.api.tasks.testing.Test

plugins {
    id("com.android.application") version "8.13.2"
    id("org.jetbrains.kotlin.android") version "2.1.20"
    id("org.jetbrains.kotlin.plugin.compose") version "2.1.20"
}

val probeFiles = listOf("pvs9.hex", "pos1.hex", "xrf2.hex", "frm9.hex")
val samples = files(probeFiles.map { rootDir.resolve("../protocol/fixtures/$it") })

abstract class StageHeadsetAssets : DefaultTask() {
    @get:InputFiles
    @get:PathSensitive(PathSensitivity.NAME_ONLY)
    abstract val fixtures: ConfigurableFileCollection

    @get:OutputDirectory
    abstract val output: DirectoryProperty

    @TaskAction fun stage() {
        val target = output.get().asFile
        fixtures.forEach {
            val name = if (it.extension == "apk") "input.apk" else it.name
            it.copyTo(target.resolve(name), overwrite = true)
        }
    }
}

// Use the builder's installed SteamVR render model. No Valve assets live in source control.
val stationModel = "lh_basestation_valve_gen2"
val steamVrPath = providers.gradleProperty("steamVrPath").orElse(providers.environmentVariable("STEAMVR_PATH")).orNull
val stationFiles = run {
    val paths = System.getenv("LOCALAPPDATA")?.let { File(it, "openvr/openvrpaths.vrpath") }
    val installed = if (paths?.isFile == true && steamVrPath == null) runCatching {
        (JsonSlurper().parse(paths) as Map<*, *>)["runtime"] as List<*>
    }.getOrNull()?.filterIsInstance<String>() else null
    val runtimes = steamVrPath?.let(::listOf) ?: (installed.orEmpty() +
        "${System.getenv("ProgramFiles(x86)")}/Steam/steamapps/common/SteamVR")
    runtimes.map { File(it, "resources/rendermodels/$stationModel") }
        .map { listOf(it.resolve("$stationModel.obj"), it.resolve("$stationModel.png")) }
        .firstOrNull { it.all(File::isFile) }.orEmpty()
}

abstract class StageStation : DefaultTask() {
    @get:InputFiles
    @get:PathSensitive(PathSensitivity.NAME_ONLY)
    abstract val sources: ConfigurableFileCollection

    @get:OutputDirectory
    abstract val output: DirectoryProperty

    @TaskAction fun stage() {
        val dir = output.get().asFile.resolve("preview").also { it.mkdirs() }
        val mesh = dir.resolve("station.mesh")
        val texture = dir.resolve("station.png")
        if (sources.isEmpty) {
            listOf(mesh, texture).forEach { if (it.exists()) check(it.delete()) }
            logger.warn("SteamVR Gen 2 model unavailable. Anchor previews will show station markers only. Set STEAMVR_PATH to the SteamVR directory.")
            return
        }
        // Expand the OBJ's three independent index streams once, outside the XR frame loop.
        // OpenVR and OpenXR both use metres, +Y up and -Z forward. Android bitmaps start at the top.
        val positions = mutableListOf<FloatArray>()
        val normals = mutableListOf<FloatArray>()
        val uvs = mutableListOf<FloatArray>()
        val whitespace = Regex("\\s+")
        DataOutputStream(mesh.outputStream().buffered()).use { out ->
            fun emit(values: FloatArray) = values.forEach { out.writeInt(Integer.reverseBytes(it.toRawBits())) }
            sources.single { it.extension == "obj" }.forEachLine { line ->
                val fields = line.substringBefore('#').trim().split(whitespace)
                fun xyz() = FloatArray(3) { fields[it + 1].toFloat() }
                when (fields[0]) {
                    "v" -> positions += xyz()
                    "vn" -> normals += xyz()
                    "vt" -> uvs += floatArrayOf(fields[1].toFloat(), 1f - fields[2].toFloat())
                    "f" -> {
                        require(fields.size == 4) { "Expected a triangulated SteamVR station model" }
                        for (corner in fields.drop(1)) {
                            val (v, t, n) = corner.split('/').map { it.toInt() - 1 }
                            emit(positions[v])
                            emit(normals[n])
                            emit(uvs[t])
                        }
                    }
                }
            }
        }
        check(mesh.length() > 0)
        sources.single { it.extension == "png" }.copyTo(texture, overwrite = true)
    }
}

androidComponents.onVariants { variant ->
    val stage = tasks.register<StageHeadsetAssets>("stage" + variant.name.replaceFirstChar { it.uppercase() } + "Assets") {
        fixtures.from(samples)
        // Debug is signed by Gradle. Release embeds its signed companion in the signing job.
        if (variant.name == "debug") {
            fixtures.from(files("input/build/outputs/apk/debug/input-debug.apk").builtBy(":input:assembleDebug"))
        }
    }
    variant.sources.assets!!.addGeneratedSourceDirectory(stage, StageHeadsetAssets::output)
    val model = tasks.register<StageStation>("stage" + variant.name.replaceFirstChar { it.uppercase() } + "Station") {
        sources.from(stationFiles)
    }
    variant.sources.assets!!.addGeneratedSourceDirectory(model, StageStation::output)
}

android {
    namespace = "moe.svr.psvrp.headset"
    sourceSets["main"].java.srcDir("shared/src/main/kotlin")
    compileSdk = 35
    sourceSets["main"].assets.srcDir(rootDir.resolve("notices"))
    buildFeatures.compose = true
    ndkVersion = "28.2.13676358"

    defaultConfig {
        applicationId = "moe.svr.psvrp.headset"
        minSdk = 35
        targetSdk = 35
        versionCode = 3
        versionName = "0.1.0"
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

// PICO supplies the spatial variants of these Compose libraries.
configurations.configureEach {
    for (module in listOf("ui", "ui-graphics", "ui-text")) exclude(group = "androidx.compose.ui", module = module)
    exclude(group = "androidx.compose.foundation", module = "foundation")
}

dependencies {
    implementation("androidx.activity:activity-compose:1.10.1")
    implementation(platform("com.pico.spatial:bom:6.3.4"))
    implementation("com.pico.spatial.core:core")
    implementation("com.pico.spatial.ui:platform")
    implementation("com.pico.spatial.ui:foundation")
    implementation("com.pico.spatial.ui:design")

    testImplementation("junit:junit:4.13.2")
    // The device supplies org.json. JVM tests need a non-stub implementation.
    testImplementation("org.json:json:20180813")
}

val videoPort = providers.gradleProperty("probePort")
val audioPort = providers.gradleProperty("audioProbePort")
tasks.withType<Test>().configureEach {
    inputs.files(samples)
    inputs.files("../protocol/fixtures/xhc2.hex", "../protocol/fixtures/xhi2.hex")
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

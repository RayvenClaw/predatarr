plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.compose.compiler)
    alias(libs.plugins.serialization)
    alias(libs.plugins.roborazzi)
}

// 1.2.3 -> 1002003; Android installs an update only with a higher code
val version = providers.gradleProperty("appVersion").getOrElse("0.0.1")
val versionNumber = version.substringBefore('-').split('.').map(String::toInt).let { (a, b, c) -> a * 1_000_000 + b * 1_000 + c }

/** The licence texts the app shows, and the shaders, are the files of this repository, so that there is one copy of each. */
abstract class Licences : DefaultTask() {
    @get:InputFiles
    @get:PathSensitive(PathSensitivity.NAME_ONLY)
    abstract val texts: ConfigurableFileCollection

    /** The picture shaders of the web interface: the app runs the same ones. */
    @get:InputDirectory
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val shaders: DirectoryProperty

    @get:OutputDirectory
    abstract val into: DirectoryProperty

    @TaskAction
    fun copy() {
        val folder = into.get().asFile.resolve("licences").apply { deleteRecursively(); mkdirs() }
        for (file in texts.files) file.copyTo(folder.resolve(if (file.name == "LICENSE") "predatarr.txt" else file.name))
        val glsl = into.get().asFile.resolve("shaders").apply { deleteRecursively() }
        shaders.get().asFile.copyRecursively(glsl)
        // some carry their terms at their top
        fun top(name: String) = glsl.resolve(name).readLines().takeWhile { it.isBlank() || it.startsWith("//") && !it.startsWith("//!") }.joinToString("\n") { it.removePrefix("//").trim() }.trim()
        folder.resolve("anime4k.txt").writeText(glsl.resolve("anime4k/LICENSE").readText().trim() + "\n\n" + top("anime4k/Anime4K_AutoDownscalePre_x2.glsl") + "\n")
        folder.resolve("fidelityfx.txt").writeText(top("fsr.glsl") + "\n\n" + top("cas.glsl") + "\n")
    }
}

val licences = tasks.register<Licences>("licences") {
    texts.from(rootDir.resolve("../LICENSE"), fileTree(rootDir.resolve("licences")) { include("*.txt") })
    shaders = rootDir.resolve("../web/src/pages/watch/shaders/glsl")
}

android {
    namespace = "at.linuxio.predatarr"
    compileSdk {
        version = release(37) { minorApiLevel = 2 }
    }
    buildToolsVersion = "37.0.0"

    defaultConfig {
        applicationId = "at.linuxio.predatarr"
        minSdk = 29
        targetSdk = 37
        versionCode = versionNumber
        versionName = version
        // the licence wants whoever gets the app to be able to get its source code: the app says where
        buildConfigField("String", "SOURCE_URL", "\"${providers.environmentVariable("SOURCE_URL").getOrElse("https://github.com/RayvenClaw/predatarr")}\"")
    }

    buildTypes {
        // not signed here: scripts/sign-apk.sh does that, apart from everything that comes from the internet
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
        debug {
            applicationIdSuffix = ".debug"
        }
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_21
        targetCompatibility = JavaVersion.VERSION_21
    }

    // the list of dependencies that Google can read is not wanted in the APK
    dependenciesInfo {
        includeInApk = false
        includeInBundle = false
    }

    testOptions {
        unitTests {
            isIncludeAndroidResources = true
            all {
                it.maxHeapSize = "2g"
                it.systemProperty("robolectric.pixelCopyRenderMode", "hardware")
                // ./gradlew test -Pscreenshots=/some/folder makes a picture of every page
                val folder = providers.gradleProperty("screenshots").getOrElse("")
                it.systemProperty("screenshots", folder)
                it.systemProperty("roborazzi.test.record", folder.isNotEmpty().toString())
                // what ContractTest reads
                it.inputs.file(rootProject.file("../web/src/api/openapi.json"))
                // -Pserver=https://127.0.0.1:9797 -PserverUser=... -PserverPassword=... also asks a predatarr that runs
                it.systemProperty("server", providers.gradleProperty("server").getOrElse(""))
                it.systemProperty("serverUser", providers.gradleProperty("serverUser").getOrElse(""))
                it.systemProperty("serverPassword", providers.gradleProperty("serverPassword").getOrElse(""))
            }
        }
    }

    lint {
        abortOnError = true
        disable += listOf("OldTargetApi", "UnusedAttribute", "UseKtx", "GradleDependency", "NewerVersionAvailable", "AndroidGradlePluginVersion")
    }
}

androidComponents {
    onVariants { it.sources.assets?.addGeneratedSourceDirectory(licences, Licences::into) }
}

dependencies {
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.ui)
    implementation(libs.compose.foundation)
    implementation(libs.activity.compose)
    implementation(libs.lifecycle.compose)
    implementation(libs.core)
    implementation(libs.coroutines.android)
    implementation(libs.serialization.json)
    implementation(libs.okhttp)
    implementation(libs.media3.exoplayer)
    implementation(libs.media3.hls)
    implementation(libs.media3.okhttp)
    implementation(libs.media3.session)

    testImplementation(platform(libs.compose.bom))
    testImplementation(libs.junit)
    testImplementation(libs.androidx.junit)
    testImplementation(libs.robolectric)
    testImplementation(libs.compose.test)
    testImplementation(libs.roborazzi)
    testImplementation(libs.mockwebserver)
    testImplementation(libs.okhttp.tls)
    debugImplementation(libs.compose.test.manifest)
}

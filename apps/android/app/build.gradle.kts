plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

val phoneApp = projectDir.resolve("../../phone")

abstract class GenerateSeededSchemes : DefaultTask() {
    @get:InputFile
    @get:PathSensitive(PathSensitivity.NONE)
    abstract val schemes: RegularFileProperty

    @get:OutputDirectory
    abstract val destination: DirectoryProperty

    @TaskAction
    fun generate() {
        val text = schemes.get().asFile.readText()
        val seedLine = Regex("""^\s+(\w+): \{ seed: "(#[0-9A-Fa-f]{6})", light: \{ ([^}]*) \}, dark: \{ ([^}]*) \} \},?$""", RegexOption.MULTILINE)
        val pair = Regex("""(\w+): "#([0-9A-Fa-f]{6})"""")
        fun roles(body: String): String = pair.findAll(body).joinToString(", ") { "\"${it.groupValues[1]}\" to 0xFF${it.groupValues[2].uppercase()}" }
        val entries = seedLine.findAll(text).map { match ->
            val (name, seed, light, dark) = match.destructured
            "        \"$name\" to SeededScheme(0xFF${seed.drop(1).uppercase()}, mapOf(${roles(light)}), mapOf(${roles(dark)})),"
        }.toList()
        if (entries.size < 2) throw GradleException("found no seeded schemes in ${schemes.get().asFile}")
        val out = destination.get().asFile.resolve("com/ardia/android/theme")
        out.mkdirs()
        out.resolve("SeededSchemes.kt").writeText(
            buildString {
                appendLine("package com.ardia.android.theme")
                appendLine()
                appendLine("class SeededScheme(val seed: Long, val light: Map<String, Long>, val dark: Map<String, Long>)")
                appendLine()
                appendLine("object SeededSchemes {")
                appendLine("    val all: Map<String, SeededScheme> = linkedMapOf(")
                entries.forEach(::appendLine)
                appendLine("    )")
                appendLine("}")
            },
        )
    }
}

abstract class ShareLauncherIcon : DefaultTask() {
    @get:InputDirectory
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val source: DirectoryProperty

    @get:OutputDirectory
    abstract val destination: DirectoryProperty

    @get:Inject
    abstract val files: FileSystemOperations

    @TaskAction
    fun share() {
        files.sync {
            from(source) {
                include(
                    "mipmap-anydpi-v26/ic_launcher.xml",
                    "mipmap-anydpi-v26/ic_launcher_round.xml",
                    "drawable/ic_launcher_foreground.xml",
                    "drawable/ic_launcher_monochrome.xml",
                    "values/colors.xml",
                    "values-night/colors.xml",
                )
            }
            into(destination)
        }
    }
}

val shareLauncherIcon = tasks.register<ShareLauncherIcon>("shareLauncherIcon") {
    source.set(phoneApp.resolve("android/app/src/main/res"))
    destination.set(layout.buildDirectory.dir("generated/launcher"))
}

abstract class ShareReadingSources : DefaultTask() {
    @get:InputDirectory
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val source: DirectoryProperty

    @get:Input
    abstract val shared: ListProperty<String>

    @get:OutputDirectory
    abstract val destination: DirectoryProperty

    @get:Inject
    abstract val files: FileSystemOperations

    @TaskAction
    fun share() {
        files.sync {
            from(source) { include(shared.get()) }
            into(destination.dir("com/ardia"))
        }
    }
}

val shareReadingSources = tasks.register<ShareReadingSources>("shareReadingSources") {
    source.set(phoneApp.resolve("../../packages/phone/android/src/main/java/com/ardia"))
    shared.set(
        listOf(
            "research/ResearchAddressPolicy.kt",
            "research/ResearchFetch.kt",
            "research/ResearchSearch.kt",
            "research/ResearchDigest.kt",
            "research/ResearchAnswer.kt",
            "research/PageSummaryDigest.kt",
            "phone/OnDeviceWriter.kt",
            "phone/PagePinchWatcher.kt",
        ),
    )
    destination.set(layout.buildDirectory.dir("generated/reading"))
}

val generateSeededSchemes = tasks.register<GenerateSeededSchemes>("generateSeededSchemes") {
    schemes.set(phoneApp.resolve("src/lib/material/schemes.ts"))
    destination.set(layout.buildDirectory.dir("generated/schemes"))
}

android {
    namespace = "com.ardia.android"
    compileSdk = 37
    defaultConfig {
        applicationId = "com.shivamhwp.ardiarust"
        minSdk = 29
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0"
        ndk {
            abiFilters += listOf("arm64-v8a", "x86_64")
        }
    }
    buildTypes {
        getByName("debug") {
            isMinifyEnabled = false
        }
        getByName("release") {
            isMinifyEnabled = false
            signingConfig = signingConfigs.getByName("debug")
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }
    packaging {
        jniLibs {
            useLegacyPackaging = false
        }
    }
    lint {
        abortOnError = false
        checkReleaseBuilds = false
    }
    testOptions {
        unitTests.isReturnDefaultValues = true
    }
}

val mobileCore = project(":ardia-mobile")

tasks.withType<Test>().configureEach {
    systemProperty("jna.library.path", mobileCore.projectDir.resolve("core/host").path)
    dependsOn(mobileCore.tasks.matching { it.name == "buildArdiaHostCore" })
}

androidComponents {
    onVariants { variant ->
        variant.sources.java?.addGeneratedSourceDirectory(generateSeededSchemes, GenerateSeededSchemes::destination)
        variant.sources.res?.addGeneratedSourceDirectory(shareLauncherIcon, ShareLauncherIcon::destination)
        variant.sources.java?.addGeneratedSourceDirectory(shareReadingSources, ShareReadingSources::destination)
    }
}

dependencies {
    implementation(project(":design"))
    implementation(project(":engine"))
    implementation(project(":ardia-mobile"))
    implementation(platform("androidx.compose:compose-bom:2026.06.01"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.core:core-ktx:1.16.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.9.4")
    implementation("androidx.lifecycle:lifecycle-process:2.9.4")
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
    implementation("com.google.mlkit:genai-prompt:1.0.0-beta4")
    testImplementation("junit:junit:4.13.2")
    testImplementation("net.java.dev.jna:jna:5.19.1")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.10.2")
}

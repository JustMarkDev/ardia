import com.android.build.api.variant.HostTestBuilder
import groovy.json.JsonSlurper

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

val upgradeTarget = providers.gradleProperty("ardiaUpgradeTarget").orNull
require(upgradeTarget in listOf(null, "dev", "store", "play")) { "Expected ardiaUpgradeTarget=dev, store or play" }
val storeUpgrade = upgradeTarget == "store"
val playStore = upgradeTarget == "play"
val releaseTarget = storeUpgrade || playStore
val nativePackage = when (upgradeTarget) {
    "store", "play" -> "com.ardia.browser.android"
    "dev" -> "com.ardia.browser.android.dev"
    else -> "com.shivamhwp.ardiarust"
}
val phoneShared = projectDir.resolve("../../../packages/phone")

@Suppress("UNCHECKED_CAST")
val phoneTests = JsonSlurper().parse(phoneShared.resolve("android/test-modules.json")) as Map<String, List<String>>

apply(from = "../gradle/phone-tests.gradle.kts")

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
    @get:Input
    abstract val targetPackage: Property<String>

    @get:InputFile
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val shortcuts: RegularFileProperty

    @get:InputDirectory
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val systemResources: DirectoryProperty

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
                    "mipmap-anydpi-v26/ic_launcher*.xml",
                    "drawable/ic_launcher_*.xml",
                    "drawable-xxxhdpi/ic_launcher_*.webp",
                    "values/colors.xml",
                    "values-night/colors.xml",
                )
            }
            from(systemResources) {
                include(
                    "drawable/shortcut_*.xml",
                    "drawable/ic_shortcut_*.xml",
                    "drawable/widget_*.xml",
                    "drawable/ardia_logo*.xml",
                    "layout/widget_*.xml",
                    "xml/*_widget_info.xml",
                    "values/strings.xml",
                    "values/colors.xml",
                )
                rename("colors.xml", "system_colors.xml")
            }
            from(shortcuts) {
                into("xml")
                val target = targetPackage.get()
                filter { line: String -> line.replace("android:targetPackage=\"com.ardia.browser.android\"", "android:targetPackage=\"$target\"") }
            }
            into(destination)
        }
    }
}

val shareLauncherIcon = tasks.register<ShareLauncherIcon>("shareLauncherIcon") {
    val shared = phoneShared.resolve("android")
    source.set(shared.resolve("res-launcher"))
    shortcuts.set(shared.resolve("res-shortcuts/xml/phone_shortcuts.xml"))
    systemResources.set(shared.resolve("res-system"))
    targetPackage.set(nativePackage)
    destination.set(layout.buildDirectory.dir("generated/launcher"))
}

abstract class SharePhoneSources : DefaultTask() {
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

val sharePhoneSources = tasks.register<SharePhoneSources>("sharePhoneSources") {
    source.set(phoneShared.resolve("android/src/main/java/com/ardia"))
    shared.set(
        listOf(
            "sync/GoogleDriveClient.kt",
            "sync/core/SyncStorage.kt",
            "sync/SyncJoin.kt",
            "sync/core/RecoveryPhrase.kt",
            "sync/core/Wordlist.kt",
            "settings/SyncCodeReading.kt",
            "settings/SyncCodeCamera.kt",
            "chatgpt/ChatGPTAuth.kt",
            "chatgpt/ChatGPTResponses.kt",
            "research/EarListening.kt",
            "research/SpokenAnswer.kt",
            "talk/Phonon.kt",
            "talk/TalkAudioRoute.kt",
            "talk/TalkRecorder.kt",
            "talk/TalkSpeaker.kt",
            "talk/TalkSpeakerAndroid.kt",
            "talk/TalkToMe.kt",
            "talk/TalkToMeVoice.kt",
            "talk/TalkVoiceDownload.kt",
            "talk/TalkVoiceFiles.kt",
            "talk/TalkVoiceFolder.kt",
            "talk/TalkVoiceHttp.kt",
            "talk/TalkVoicePack.kt",
            "research/ResearchAddressPolicy.kt",
            "research/ResearchFetch.kt",
            "research/ResearchSearch.kt",
            "research/ResearchDigest.kt",
            "research/ResearchAnswer.kt",
            "research/PageSummaryDigest.kt",
            "phone/AppUpdateHandoff.kt",
            "phone/AppUpdateInstaller.kt",
            "phone/HostTrips.kt",
            "phone/OnDeviceWriter.kt",
            "phone/PagePinchWatcher.kt",
            "phone/LinkKey.kt",
            "appmodel/SystemLink.kt",
            "design/FaviconPixels.kt",
            "phone/AppIconChoices.kt",
        ),
    )
    destination.set(layout.buildDirectory.dir("generated/phone"))
}

val sharePhoneTests = tasks.register<SharePhoneSources>("sharePhoneTests") {
    source.set(phoneShared.resolve("android/src/test/java/com/ardia"))
    shared.set(phoneTests.getValue("app").map { it.removePrefix("com/ardia/") })
    destination.set(layout.buildDirectory.dir("generated/phone-tests"))
}

val generateSeededSchemes = tasks.register<GenerateSeededSchemes>("generateSeededSchemes") {
    schemes.set(phoneShared.resolve("src/materialSchemes.ts"))
    destination.set(layout.buildDirectory.dir("generated/schemes"))
}

abstract class GenerateMaterialSymbols : DefaultTask() {
    @get:InputFile
    @get:PathSensitive(PathSensitivity.NONE)
    abstract val symbolsJson: RegularFileProperty

    @get:InputFile
    @get:PathSensitive(PathSensitivity.NONE)
    abstract val sfSymbolNames: RegularFileProperty

    @get:OutputDirectory
    abstract val destination: DirectoryProperty

    @TaskAction
    fun generate() {
        @Suppress("UNCHECKED_CAST")
        val root = JsonSlurper().parse(symbolsJson.get().asFile) as Map<String, Any>
        @Suppress("UNCHECKED_CAST")
        val icons = root["icons"] as Map<String, Map<String, Any>>
        @Suppress("UNCHECKED_CAST")
        val jsToMat = root["javascript"] as Map<String, String>

        val sfText = sfSymbolNames.get().asFile.readText()
        val sfPair = Regex("""^\s*(\w+):\s*"([^"]+)"""", RegexOption.MULTILINE)
        val sfToMat = linkedMapOf<String, String>()
        for (match in sfPair.findAll(sfText)) {
            val jsName = match.groupValues[1]
            val sfName = match.groupValues[2]
            val matName = jsToMat[jsName]
            if (matName != null && matName in icons) {
                sfToMat[sfName] = matName
            }
        }
        val extraAliases = mapOf(
            "airplane" to "flight",
            "apps.iphone.badge.plus" to "add_to_home_screen",
            "archivebox.fill" to "archive_fill1",
            "arrow.down.right.and.arrow.up.left" to "close_fullscreen",
            "arrow.triangle.2.circlepath" to "sync",
            "arrow.up.forward.square" to "open_in_new",
            "arrow.up.left.and.arrow.down.right" to "open_in_full",
            "backward.fill" to "skip_previous_fill1",
            "camera" to "photo_camera",
            "checkmark.circle.fill" to "check_circle_fill1",
            "checkmark.icloud.fill" to "cloud_done_fill1",
            "checkmark.shield.fill" to "verified_user_fill1",
            "circle.lefthalf.filled" to "contrast",
            "desktopcomputer" to "desktop_mac",
            "ear" to "hearing",
            "ear.fill" to "hearing",
            "eye" to "visibility",
            "forward.fill" to "skip_next_fill1",
            "gear" to "settings_fill1",
            "gearshape.fill" to "settings_fill1",
            "hand.raised.fill" to "front_hand_fill1",
            "hand.wave.fill" to "waving_hand_fill1",
            "key.fill" to "key_fill1",
            "laptopcomputer.and.arrow.down" to "laptop_mac_fill1",
            "list.bullet.rectangle" to "list_alt_fill1",
            "macbook" to "laptop_mac",
            "macbook.and.iphone" to "devices",
            "paperplane.fill" to "send_fill1",
            "pause.fill" to "pause_fill1",
            "pip.enter" to "picture_in_picture_alt_fill1",
            "play.fill" to "play_arrow_fill1",
            "printer" to "print",
            "rotate.right" to "rotate_right",
            "sparkles" to "auto_awesome_fill1",
            "speaker.slash.fill" to "volume_off_fill1",
            "speaker.wave.2.fill" to "volume_up_fill1",
            "square.and.arrow.up.fill" to "share",
            "square.fill.on.square.fill" to "tab_group",
            "square.on.square.dashed" to "tab_group",
            "stop.circle.fill" to "stop_circle_fill1",
            "sun.max.fill" to "wb_sunny_fill1",
            "textformat.size.larger" to "add",
            "textformat.size.smaller" to "remove",
            "translate" to "translate",
        )
        for ((sf, mat) in extraAliases) {
            if (mat in icons) {
                sfToMat[sf] = mat
            }
        }
        for ((jsName, matName) in jsToMat) {
            if (matName in icons && jsName !in sfToMat) {
                sfToMat[jsName] = matName
            }
        }

        fun quote(value: String): String = "\"${value.replace("\\", "\\\\").replace("\"", "\\\"").replace("$", "\\$")}\""

        val out = destination.get().asFile.resolve("com/ardia/android/ui")
        out.mkdirs()
        out.resolve("MaterialSymbols.kt").writeText(
            buildString {
                appendLine("package com.ardia.android.ui")
                appendLine()
                appendLine("import androidx.compose.ui.graphics.Color")
                appendLine("import androidx.compose.ui.graphics.SolidColor")
                appendLine("import androidx.compose.ui.graphics.vector.ImageVector")
                appendLine("import androidx.compose.ui.graphics.vector.addPathNodes")
                appendLine("import androidx.compose.ui.unit.dp")
                appendLine("import java.util.concurrent.ConcurrentHashMap")
                appendLine()
                appendLine("private class MaterialIconData(val minX: Float, val minY: Float, val width: Float, val height: Float, val paths: List<String>)")
                appendLine()
                appendLine("object MaterialSymbols {")
                appendLine("    private val cache = ConcurrentHashMap<String, ImageVector>()")
                appendLine()
                appendLine("    private val icons: Map<String, MaterialIconData> = mapOf(")
                for ((name, data) in icons.toSortedMap()) {
                    val vb = (data["viewBox"] as String).trim().split(Regex("\\s+")).map { it.toFloat() }
                    @Suppress("UNCHECKED_CAST")
                    val pathList = (data["paths"] as List<String>).joinToString(", ") { quote(it) }
                    appendLine("        ${quote(name)} to MaterialIconData(${vb[0]}f, ${vb[1]}f, ${vb[2]}f, ${vb[3]}f, listOf($pathList)),")
                }
                appendLine("    )")
                appendLine()
                appendLine("    private val sfToMaterial: Map<String, String> = mapOf(")
                for ((sf, mat) in sfToMat.toSortedMap()) {
                    appendLine("        ${quote(sf)} to ${quote(mat)},")
                }
                appendLine("    )")
                appendLine()
                appendLine("    fun resolve(vector: ImageVector): ImageVector {")
                appendLine("        val key = sfToMaterial[vector.name] ?: return vector")
                appendLine("        return cache.computeIfAbsent(key, ::buildVector)")
                appendLine("    }")
                appendLine()
                appendLine("    private fun buildVector(key: String): ImageVector {")
                appendLine("        val icon = icons.getValue(key)")
                appendLine("        val builder = ImageVector.Builder(")
                appendLine("            name = \"material.\$key\",")
                appendLine("            defaultWidth = 24.dp,")
                appendLine("            defaultHeight = 24.dp,")
                appendLine("            viewportWidth = icon.width,")
                appendLine("            viewportHeight = icon.height,")
                appendLine("        )")
                appendLine("        builder.addGroup(translationX = -icon.minX, translationY = -icon.minY)")
                appendLine("        for (path in icon.paths) {")
                appendLine("            builder.addPath(pathData = addPathNodes(path), fill = SolidColor(Color.Black))")
                appendLine("        }")
                appendLine("        builder.clearGroup()")
                appendLine("        return builder.build()")
                appendLine("    }")
                appendLine("}")
            },
        )
    }
}

val generateMaterialSymbols = tasks.register<GenerateMaterialSymbols>("generateMaterialSymbols") {
    symbolsJson.set(projectDir.resolve("symbols/material-symbols.json"))
    sfSymbolNames.set(projectDir.resolve("symbols/sfSymbolNames.ts"))
    destination.set(layout.buildDirectory.dir("generated/material-symbols"))
}

android {
    namespace = "com.ardia.android"
    compileSdk = 37
    ndkVersion = "29.0.14206865"
    val architectures = providers.gradleProperty("ardia.core.abis").orElse("arm64-v8a,x86_64").get().split(",")
    val phonon = providers.gradleProperty("ardiaPhononDir").orNull?.let { file(it) }
    if (releaseTarget) requireNotNull(phonon) { "Build Talk to Me with scripts/phonon/build-phonon-android first" }
    if (phonon != null) {
        require(phonon.resolve("assets/phonon/THIRD_PARTY_NOTICES.txt").isFile())
        architectures.forEach { abi -> require(phonon.resolve("jniLibs/$abi/libptts_ffi.so").isFile()) }
        sourceSets.getByName("main") {
            jniLibs.directories.add(phonon.resolve("jniLibs").path)
            assets.directories.add(phonon.resolve("assets").path)
        }
        externalNativeBuild.cmake.path = file("CMakeLists.txt")
    }
    defaultConfig {
        applicationId = nativePackage
        val clientVariable = if (releaseTarget) "ARDIA_GOOGLE_DRIVE_ANDROID_CLIENT_ID" else "ARDIA_RUST_GOOGLE_DRIVE_ANDROID_CLIENT_ID"
        val client = providers.environmentVariable(clientVariable).orElse("").get()
        require(client.isEmpty() || client.matches(Regex("[0-9]+-[A-Za-z0-9_-]+[.]apps[.]googleusercontent[.]com"))) {
            "$clientVariable must be a Google OAuth client ID"
        }
        buildConfigField("String", "ARDIA_GOOGLE_DRIVE_ANDROID_CLIENT_ID", "\"$client\"")
        buildConfigField("boolean", "ARDIA_SELF_UPDATE_ENABLED", "$storeUpgrade")
        manifestPlaceholders["ardiaLabel"] = if (releaseTarget) "Ardia" else "@string/app_name"
        minSdk = 29
        targetSdk = 36
        versionCode = if (releaseTarget) providers.gradleProperty("ardiaVersionCode").get().toInt() else if (upgradeTarget == "dev") 2 else 1
        versionName = if (releaseTarget) providers.gradleProperty("ardiaVersionName").get() else "0.1.0"
        if (releaseTarget) {
            val commit = providers.gradleProperty("ardiaCommit").orNull
            require(commit != null && commit.matches(Regex("[0-9a-f]{40}"))) { "A release build needs -PardiaCommit=<the full commit it builds>" }
            resValue("string", "ardia_build_commit", commit)
            resValue("string", "ardia_release_version", versionName!!)
        }
        ndk {
            abiFilters += architectures
        }
    }
    if (storeUpgrade) {
        sourceSets.getByName("release") {
            manifest.srcFile("src/store/AndroidManifest.xml")
        }
    }
    if (upgradeTarget == "dev") {
        val sharedDevKeystore = phoneShared.resolve("android/debug.keystore")
        require(sharedDevKeystore.isFile()) { "Expected the shared development keystore at $sharedDevKeystore" }
        signingConfigs.getByName("debug") {
            storeFile = sharedDevKeystore
        }
    }
    buildTypes {
        getByName("debug") {
            isMinifyEnabled = false
        }
        getByName("release") {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            if (!releaseTarget) signingConfig = signingConfigs.getByName("debug")
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures {
        compose = true
        buildConfig = true
        resValues = true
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
        unitTests.isIncludeAndroidResources = true
    }
}

composeCompiler {
    stabilityConfigurationFiles.add(layout.projectDirectory.file("compose-stability.conf"))
}

val mobileCore = project(":ardia-mobile")

tasks.withType<Test>().configureEach {
    systemProperty("jna.library.path", mobileCore.projectDir.resolve("core/host").path)
    dependsOn(mobileCore.tasks.matching { it.name == "buildArdiaHostCore" })
}

androidComponents {
    beforeVariants(selector().withBuildType("debug")) { variant ->
        if (releaseTarget) variant.enable = false
    }
    onVariants { variant ->
        variant.sources.java?.addGeneratedSourceDirectory(generateSeededSchemes, GenerateSeededSchemes::destination)
        variant.sources.java?.addGeneratedSourceDirectory(generateMaterialSymbols, GenerateMaterialSymbols::destination)
        variant.sources.res?.addGeneratedSourceDirectory(shareLauncherIcon, ShareLauncherIcon::destination)
        variant.sources.java?.addGeneratedSourceDirectory(sharePhoneSources, SharePhoneSources::destination)
        variant.hostTests[HostTestBuilder.UNIT_TEST_TYPE]?.sources?.java?.addGeneratedSourceDirectory(sharePhoneTests, SharePhoneSources::destination)
    }
}

dependencies {
    implementation("androidx.profileinstaller:profileinstaller:1.4.1")
    implementation("com.google.android.gms:play-services-auth:21.5.1")
    implementation("androidx.glance:glance-appwidget:1.2.0")
    implementation("androidx.camera:camera-core:1.6.0")
    implementation("androidx.camera:camera-camera2:1.6.0")
    implementation("androidx.camera:camera-lifecycle:1.6.0")
    implementation("androidx.camera:camera-view:1.6.0")
    implementation("com.google.zxing:core:3.5.4")
    implementation(project(":design"))
    implementation(project(":engine"))
    implementation(project(":ardia-mobile"))
    implementation(platform("androidx.compose:compose-bom:2026.06.01"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3:1.5.0")
    implementation("androidx.navigation3:navigation3-ui:1.1.1")
    implementation("androidx.compose.material3.adaptive:adaptive-navigation3:1.3.0")
    implementation("androidx.compose.material3.adaptive:adaptive-layout:1.3.0")
    implementation("androidx.compose.material3.adaptive:adaptive-navigation:1.3.0")
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.core:core-ktx:1.16.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.9.4")
    implementation("androidx.lifecycle:lifecycle-process:2.9.4")
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
    implementation("com.google.mlkit:genai-prompt:1.0.0")
    testImplementation("net.java.dev.jna:jna:5.19.1")
    testImplementation("com.squareup.okhttp3:mockwebserver:4.12.0")
}

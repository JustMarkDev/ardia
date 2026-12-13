import org.jetbrains.kotlin.gradle.plugin.getKotlinPluginVersion

plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.plugin.compose")
}

val phoneNative = projectDir.resolve("../../../packages/phone")
val phoneMain = phoneNative.resolve("android/src/main")
val phoneScriptlets = phoneNative.resolve("ios/ArdiaKit/Sources/ArdiaBrowser/Blocking/Scriptlets")

abstract class SharePageEngine : DefaultTask() {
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
                    "com/ardia/browser/**",
                    "com/ardia/browsing/**",
                    "com/ardia/blocking/**",
                    "com/ardia/logins/**",
                    "com/ardia/sync/LoginSink.kt",
                    "com/ardia/sync/core/SyncKeys.kt",
                    "com/ardia/sync/core/Base32.kt",
                    "com/ardia/phone/PageGestures.kt",
                    "com/ardia/phone/MotionPlan.kt",
                    "com/ardia/phone/SitePermissionGate.kt",
                    "com/ardia/phone/SitePermissionStore.kt",
                    "com/ardia/phone/PictureInPicture.kt",
                    "com/ardia/phone/FullscreenHost.kt",
                    "com/ardia/phone/FullscreenGestures.kt",
                    "com/ardia/phone/FullscreenPlayerControls.kt",
                    "com/ardia/phone/InsetHold.kt",
                    "com/google/re2j/**",
                )
            }
            into(destination)
        }
    }
}

val sharePageEngine = tasks.register<SharePageEngine>("sharePageEngine") {
    source.set(phoneMain.resolve("java"))
    destination.set(layout.buildDirectory.dir("shared/java"))
}

android {
    namespace = "com.ardia.browser"
    compileSdk = 37
    defaultConfig {
        minSdk = 29
        consumerProguardFiles("consumer-rules.pro")
    }
    sourceSets {
        getByName("main") {
            res.directories.add(phoneMain.resolve("res").path)
            assets.directories.add(phoneMain.resolve("assets").path)
            assets.directories.add(phoneNative.resolve("ios/ArdiaKit/Sources/ArdiaShared/Scripts/PageMedia").path)
            resources.directories.add(phoneMain.resolve("resources").path)
            resources.directories.add(phoneScriptlets.path)
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures {
        compose = true
    }
    lint {
        abortOnError = false
        checkReleaseBuilds = false
    }
}

androidComponents {
    onVariants { variant ->
        variant.sources.java?.addGeneratedSourceDirectory(sharePageEngine, SharePageEngine::destination)
    }
}

dependencies {
    implementation(project(":design"))
    implementation("androidx.annotation:annotation:1.9.1")
    implementation("androidx.activity:activity:1.13.0")
    implementation("androidx.core:core:1.16.0")
    implementation(platform("androidx.compose:compose-bom:2026.06.01"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
    api("androidx.webkit:webkit:1.18.0")
    implementation("androidx.media3:media3-session:1.9.1")
    implementation("androidx.media3:media3-common:1.9.1")
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
    implementation("androidx.browser:browser:1.10.0")
    api("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
    compileOnly("com.google.guava:guava:33.3.1-android")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.9.0")
    implementation("com.google.re2j:re2j:1.8")
    add("kotlinCompilerPluginClasspath", "org.jetbrains.kotlin:kotlin-serialization-compiler-plugin-embeddable:${project.getKotlinPluginVersion()}")
}

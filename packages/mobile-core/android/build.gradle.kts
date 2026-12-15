import java.io.File
import java.util.Properties
import org.gradle.api.GradleException

plugins {
    id("com.android.library")
}

val coreProperties = Properties().apply { file("core.properties").inputStream().use(::load) }
val repoRoot: File = projectDir.resolve("../../..").canonicalFile
val coreScript: File = repoRoot.resolve("scripts/mobile/build-android-core.sh")
val coreDir: File = projectDir.resolve("core")
val coreAbis: List<String> = ((findProperty("ardia.core.abis") as String?) ?: coreProperties.getProperty("abis"))
    .split(',')
    .map(String::trim)
    .filter(String::isNotEmpty)
val corePrebuilt: Boolean = (findProperty("ardia.core.prebuilt") as String?).toBoolean()

android {
    namespace = "com.ardia.mobile"
    compileSdk = coreProperties.getProperty("compileSdk").toInt()
    ndkVersion = coreProperties.getProperty("ndkVersion")

    defaultConfig {
        minSdk = coreProperties.getProperty("minSdk").toInt()
        consumerProguardFiles("consumer-rules.pro")
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        buildConfig = false
    }

    sourceSets {
        getByName("main") {
            kotlin.directories.add(coreDir.resolve("kotlin").path)
            jniLibs.directories.add(coreDir.resolve("jniLibs").path)
        }
    }

    testOptions {
        unitTests.isReturnDefaultValues = true
    }
}

val ndkDirectory = androidComponents.sdkComponents.ndkDirectory

fun bashExecutable(): String {
    if (!System.getProperty("os.name").startsWith("Windows")) return "bash"
    val candidates = listOfNotNull(
        System.getenv("ARDIA_BASH"),
        System.getenv("ProgramFiles")?.let { "$it\\Git\\bin\\bash.exe" },
        System.getenv("ProgramFiles(x86)")?.let { "$it\\Git\\bin\\bash.exe" },
        System.getenv("LOCALAPPDATA")?.let { "$it\\Programs\\Git\\bin\\bash.exe" },
    )
    return candidates.firstOrNull { File(it).isFile }
        ?: throw GradleException("Git Bash was not found; install Git for Windows or set ARDIA_BASH to bash.exe")
}

val bash = bashExecutable()

val buildArdiaCore = tasks.register<Exec>("buildArdiaCore") {
    group = "build"
    description = "Builds libardia_mobile.so and the Kotlin bindings from crates/ardia-mobile."
    workingDir = repoRoot
    commandLine(
        listOf(bash, coreScript.path, "--abi", coreAbis.joinToString(",")) +
            if (corePrebuilt) listOf("--check") else emptyList(),
    )
    argumentProviders.add(CommandLineArgumentProvider { listOf("--ndk", ndkDirectory.get().asFile.path) })
}

val buildArdiaHostCore = tasks.register<Exec>("buildArdiaHostCore") {
    group = "verification"
    description = "Builds the core for this machine so JVM unit tests can load it."
    workingDir = repoRoot
    commandLine(
        listOf(bash, coreScript.path, "--host-only") +
            if (corePrebuilt) listOf("--check") else emptyList(),
    )
}

tasks.named("preBuild") { dependsOn(buildArdiaCore) }

tasks.withType<Test>().configureEach {
    dependsOn(buildArdiaHostCore)
    systemProperty("jna.library.path", coreDir.resolve("host").path)
}

dependencies {
    api("net.java.dev.jna:jna:5.19.1@aar")
    api("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.10.2")
    implementation("androidx.annotation:annotation:1.9.1")
    testImplementation("net.java.dev.jna:jna:5.19.1")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.10.2")
}

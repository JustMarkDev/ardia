import org.gradle.api.tasks.testing.logging.TestExceptionFormat

val repository = rootDir.resolve("../..").canonicalFile
val phonePackage = repository.resolve("packages/phone")
val syncFixtures = repository.resolve("packages/sync/tests/fixtures")
val stageRobolectricImages = rootProject.tasks.named<Sync>("stageRobolectricImages")

dependencies {
    add("testImplementation", "junit:junit:4.13.2")
    add("testImplementation", "org.json:json:20240303")
    add("testImplementation", "org.robolectric:robolectric:4.17")
    add("testImplementation", "org.jetbrains.kotlinx:kotlinx-coroutines-test:1.10.2")
}

tasks.withType<Test>().configureEach {
    dependsOn(stageRobolectricImages)
    maxHeapSize = "2g"
    testLogging.exceptionFormat = TestExceptionFormat.FULL
    maxParallelForks = (Runtime.getRuntime().availableProcessors() / 2).coerceAtLeast(1)
    systemProperty("robolectric.offline", "true")
    systemProperty("ardia.phonePackage", phonePackage.path)
    systemProperty("ardia.syncFixtures", syncFixtures.path)
    inputs.dir(syncFixtures).withPropertyName("syncFixtures").withPathSensitivity(PathSensitivity.RELATIVE)
    inputs.files(
        phonePackage.resolve("research-addresses.json"),
        phonePackage.resolve("ios/ArdiaKit/Sources/ArdiaBrowser/Blocking/Scriptlets"),
        phonePackage.resolve("ios/ArdiaKit/Sources/ArdiaShared/Scripts/PageMedia"),
        repository.resolve("apps/iphone/ArdiaRuntime/Sources/ArdiaRuntime/NightShade.swift"),
        repository.resolve("apps/iphone/ArdiaUI/Sources/ArdiaWeb/Summary/ReadableContent.swift"),
        phonePackage.resolve("android/src/main"),
        repository.resolve("packages/sync/src/companion"),
        repository.resolve("scripts/security/hostile-inputs.mjs"),
    ).withPropertyName("sharedTestSources").withPathSensitivity(PathSensitivity.RELATIVE)
    doFirst { systemProperty("robolectric.dependency.dir", stageRobolectricImages.get().destinationDir.path) }
}

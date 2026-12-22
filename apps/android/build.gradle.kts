plugins {
    id("com.android.application") version "9.3.1" apply false
    id("com.android.library") version "9.3.1" apply false
    id("org.jetbrains.kotlin.plugin.compose") version "2.2.10" apply false
}

val robolectricImages = listOf("12-robolectric-7732740-i7", "12.1-robolectric-8229987-i7", "14-robolectric-10818077-i7").map { image ->
    configurations.detachedConfiguration(dependencies.create("org.robolectric:android-all-instrumented:$image")).apply { isTransitive = false }
}

tasks.register<Sync>("stageRobolectricImages") {
    from(robolectricImages)
    into(layout.buildDirectory.dir("robolectric"))
}

providers.gradleProperty("ardiaBuildRoot").orNull?.let { root ->
    allprojects {
        layout.buildDirectory.set(file("$root/${path.trimStart(':').ifEmpty { "root" }.replace(':', '-')}"))
    }
}

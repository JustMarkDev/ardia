plugins {
    id("com.android.application") version "9.3.1" apply false
    id("com.android.library") version "9.3.1" apply false
    id("org.jetbrains.kotlin.plugin.compose") version "2.2.10" apply false
}

providers.gradleProperty("ardiaBuildRoot").orNull?.let { root ->
    allprojects {
        layout.buildDirectory.set(file("$root/${path.trimStart(':').ifEmpty { "root" }.replace(':', '-')}"))
    }
}

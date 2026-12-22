import com.android.build.api.variant.HostTestBuilder

plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.plugin.compose")
}

val phoneDesign = projectDir.resolve("../../../packages/phone/android/ardia-design/src/main")
val phoneDesignTests = projectDir.resolve("../../../packages/phone/android/ardia-design/src/test/java")

android {
    namespace = "com.ardia.design"
    compileSdk = 37
    defaultConfig {
        minSdk = 29
    }
    sourceSets {
        getByName("main") {
            manifest.srcFile(phoneDesign.resolve("AndroidManifest.xml"))
            res.directories.add(phoneDesign.resolve("res").path)
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures {
        compose = true
    }
    testOptions {
        unitTests.isReturnDefaultValues = true
    }
}

androidComponents {
    onVariants { variant ->
        variant.sources.java?.addStaticSourceDirectory(phoneDesign.resolve("java").path)
        variant.hostTests[HostTestBuilder.UNIT_TEST_TYPE]?.sources?.java?.addStaticSourceDirectory(phoneDesignTests.path)
    }
}

dependencies {
    implementation("androidx.annotation:annotation:1.9.1")
    api(platform("androidx.compose:compose-bom:2026.06.01"))
    api("androidx.compose.runtime:runtime")
    api("androidx.compose.ui:ui-graphics")
    api("androidx.compose.ui:ui-unit")
    api("androidx.compose.foundation:foundation")
    api("androidx.compose.material3:material3")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.10.2")
}

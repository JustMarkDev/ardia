# ardia-mobile (Android)

The Gradle library the Android app links to reach the shared Rust core in `crates/ardia-mobile`.

- `core/jniLibs/<abi>/libardia_mobile.so`: the core for `arm64-v8a` and `x86_64`, built with the `mobile` cargo
  profile, 16 KB page aligned, with a SONAME. AGP strips them when it packages the app.
- `core/kotlin/com/ardia/mobile/ardia_mobile.kt`: the Kotlin that UniFFI 0.33 generates from that library, loaded
  through JNA. `Core.close` and `EventStream.close` are `shutdown()` and `stop()` in Kotlin, because every UniFFI
  object already has `close()` to free its handle.
- `src/main/kotlin/com/ardia/mobile/ValidUnicode.kt`: replaces an unpaired surrogate with U+FFFD. UniFFI's Kotlin throws
  on one, so `ardia-uniffi-bindgen` puts this call in the single converter every string passes through, and fails the
  build if a UniFFI update changes that converter. Callers don't clean text for this themselves.
- `src/main/kotlin/com/ardia/mobile/kit`: `EventStream.asFlow()` and `LogcatCoreLogger`.

`core/` is a build product and is not committed. `preBuild` runs `scripts/mobile/build-android-core.sh`, which hashes
the Rust inputs (every local crate plus the files cargo's dep-info lists) and does nothing when they haven't changed.

```sh
scripts/mobile/build-android-core.sh            # both ABIs and the Kotlin
scripts/mobile/build-android-core.sh --host     # also this machine's library, for JVM unit tests
scripts/mobile/build-android-core.sh --check    # build nothing, fail when core/ is stale
```

Gradle properties: `-Pardia.core.abis=arm64-v8a` builds one ABI; `-Pardia.core.prebuilt=true` never runs cargo and
only checks `core/`. The NDK version, minSdk, compileSdk and default ABIs are pinned in `core.properties`, which both
Gradle and the script read.

Include it from an app's `settings.gradle.kts`:

```kotlin
include(":ardia-mobile")
project(":ardia-mobile").projectDir = file("../../packages/mobile-core/android")
```

Build and test it on its own (AGP 9 needs Gradle 9.5 or newer):

```sh
gradle -p packages/mobile-core/android assembleRelease testDebugUnitTest
```

The unit tests load the host build of the core through JNA and run against real SQLite in a temporary folder.

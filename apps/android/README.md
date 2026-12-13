# Ardia for Android (native)

A native Android build of the phone app: Kotlin and Jetpack Compose for the interface, the system WebView for pages,
and the shared Rust core (`crates/ardia-mobile`, through UniFFI) for tabs, history, bookmarks, downloads, settings and
the omnibox. It runs beside the production Expo app as its own app, `com.shivamhwp.ardiarust` ("Ardia Rust"), and
is never published to a store.

## Modules

| Module | What it is |
| --- | --- |
| `:app` | The Compose app: start page, page with the floating Material bar, search sheet, tab deck, Archive, Library, Settings. |
| `:engine` | The Expo app's page engine (`packages/phone/android`, packages `com.ardia.browser` and `com.ardia.browsing`, plus content blocking, `PageGestures` and `MotionPlan`), shared at build time, never copied into this folder. `PageFrame` wraps its gestures (edge swipes, pull to refresh) for Compose. Saved passwords are not wired, so `com.ardia.logins` here is the no-passwords variant. |
| `:design` | The phone's Compose design module (`apps/phone/android/ardia-design`): symbols, logo, profile looks. |
| `:ardia-mobile` | `packages/mobile-core/android`: `libardia_mobile.so` and the generated Kotlin (`com.ardia.mobile`). |

Colours come from `apps/phone/src/lib/material/schemes.ts` (generated into `SeededSchemes.kt` at build time) or the
wallpaper on Android 12 and later, the same choice the Expo app makes. The launcher icon is the phone app's.

## Trying the development build

Use a test profile. The separate application ID means this build starts with an empty store and cannot import the
installed Expo app's data. For Sync, enter a recovery phrase and choose a folder through the system file picker.
QR pairing, Google Drive transport and password filling are unavailable.

Onboarding and Site Settings control the same filters. The page menu can turn blocking off for one site. Private
exceptions last until the last private tab closes. Reader shows plain text. Browse for Me and Pinch to Summarize
use Gemini Nano when available and fall back to excerpts. ChatGPT sign-in and Talk to Me are unavailable.

## Build

```sh
cd apps/android
./gradlew :app:assembleDebug -Pardia.core.abis=arm64-v8a,x86_64
```

Use `-PardiaBuildRoot=<absolute-directory>` to redirect build output. The first build runs
`scripts/mobile/build-android-core.sh` for each ABI, which takes several minutes; later builds skip it when the Rust
inputs are unchanged. Release builds are signed with the debug key and are for side-loading only.

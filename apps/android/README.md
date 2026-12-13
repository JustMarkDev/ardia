# Ardia for Android

The native app uses Compose, WebView and the Rust mobile core. The default build installs as Ardia Rust
(`com.shivamhwp.ardiarust`) alongside Expo. The release workflow still ships Expo.

## Build

From the repository root, run `cd apps/android`, then
`./gradlew :app:assembleDebug :app:testDebugUnitTest :ardia-mobile:testDebugUnitTest`.
Use `-Pardia.core.abis=arm64-v8a` for a phone or `-Pardia.core.abis=x86_64` for an Intel emulator.
`-PardiaBuildRoot=<absolute-directory>` redirects Gradle output.

The engine and app share Kotlin sources from `packages/phone/android`. The design module, launcher artwork
and material palettes come from `apps/phone`. Keep those sources available when building without Expo.

## Test an upgrade

Use a disposable profile. Install an Expo development build as `com.ardia.browser.android.dev`, create
tabs, history and settings, then build with `-PardiaUpgradeTarget=dev` and install the APK as an update.
That build signs with the public Android debug key in `apps/phone/android/app/debug.keystore`, the same key
as the Expo development build, so Android accepts the update. Default and store builds don't use it.
Uninstalling first deletes the data under test.

The native app reads a staged copy of `files/SQLite/browser.db` and its journal. It imports open and
archived tabs, tab state, history and supported preferences. It also carries over blocking preferences
and copies tab pictures. A newer schema stops the upgrade. An interrupted import needs its source
to finish. A corrupt source can be retried after repair.

If Expo runs again, the next native launch checks the database and its journals for changes.
It recovers newer tabs, their saved state, visits and supported settings that still match the
previous import in the native app. It keeps native edits and ignores changes to older Expo tabs.
Recovery uses creation times and visit IDs, so a clock change or a restored older tab can leave
records behind. Native changes never flow back to Expo. Both apps can change WebView cookies and
site storage. Keep a separate copy of the original profile. A downgrade is not a supported backup.

A readable Expo pairing carries over its device ID, folder or Drive account, encrypted state and
pending journal. The native app keeps the original files and folder grants. If the two copies
diverge, the inbox has unapplied work or a safe handoff cannot be verified, sync pauses. The
browser remains usable. A lost key can require pairing again, which cannot recover unsent edits.
Use a disposable pairing to test this. Check the device list and pending changes after a restart.

With usage sharing enabled on a store release, compare `legacy_sync_migrated` with
`legacy_sync_held`, `legacy_sync_lost` and `legacy_sync_retiring` in the daily counts.
These count migration outcomes and retries, so they do not measure unique phones.

## Optional features

- Pair by scanning a Mac code or entering a recovery phrase. Select a sync folder or configure Drive with
  `ARDIA_RUST_GOOGLE_DRIVE_ANDROID_CLIENT_ID` for the development build. Register the exact package and
  signing certificate in the same Google project as the Mac client.
- Password filling requires a compatible WebView, synced logins and device authentication.
- Browse for Me and Pinch to Summarize can use a connected ChatGPT plan. Reader supports images, text
  sizes, typefaces and themes.
- To enable Talk to Me, run `apps/phone/scripts/build-phonon-android --abi arm64-v8a --print-dir` from
  the repository root. Pass the printed directory as `-PardiaPhononDir=<directory>` and select the same
  ABI when building. The APK includes the engine and its third-party notices.
- Usage sharing is optional. Only a release build with the store package can send reports. General
  settings lists the fields under What's Sent.

## Release candidate

`-PardiaUpgradeTarget=store` selects `com.ardia.browser.android` and disables debug builds and debug signing.
Pass `-PardiaVersionName` and `-PardiaVersionCode` from `apps/phone/scripts/android-version.ts`, the Phonon
directory, and the matching ABIs. This produces an unsigned release APK. For Drive use
`ARDIA_GOOGLE_DRIVE_ANDROID_CLIENT_ID`. Verify migration, pairing, rollback and the release certificate
before distributing an update.

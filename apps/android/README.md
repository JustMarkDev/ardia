# Ardia for Android

The native app uses Compose, WebView and the Rust mobile core. The default build installs as Ardia Rust
(`com.shivamhwp.ardiarust`) alongside Expo. The release workflow still ships Expo.

## Build

From the repository root, run `cd apps/android`, then
`./gradlew :app:assembleDebug :app:testDebugUnitTest :engine:testDebugUnitTest :design:testDebugUnitTest :ardia-mobile:testDebugUnitTest`.
Use `-Pardia.core.abis=arm64-v8a` for a phone or `-Pardia.core.abis=x86_64` for an Intel emulator.
`-PardiaBuildRoot=<absolute-directory>` redirects Gradle output.

The engine and app share Kotlin sources, the design module (`ardia-design`), the launcher, system and shortcut
resources (`res-launcher`, `res-system`, `res-shortcuts`) and the development key from `packages/phone/android`.
The seeded Material palettes come from `packages/phone/src/materialSchemes.ts`. The build reads nothing from
`apps/phone`.

## Shared tests

Tests of Kotlin shared from `packages/phone/android` stay in `packages/phone/android/src/test`.
`packages/phone/android/test-modules.json` says which module compiles each one: `app`, `engine`, or `uncompiled` when no
module compiles its subject. A test goes with the module that lists its subject. `engineSupport` names main sources only
the engine's tests need. Run one class with `./gradlew :engine:testDebugUnitTest --tests '*LoginStoreTest'`.
`scripts/ci/mobile-tests-run.test.mjs` fails when CI runs a Kotlin or Swift test file nowhere, and `boundaries.test.mjs`
fails when a boundary row cites a test CI doesn't run. Robolectric uses the Android images named in
`apps/android/build.gradle.kts`, so a new `@Config(sdk = ...)` level needs its image added there.

## Test an upgrade

Use a disposable profile. Install an Expo development build as `com.ardia.browser.android.dev`, create
tabs, history and settings, then build with `-PardiaUpgradeTarget=dev` and install the APK as an update.
That build signs with the public Android debug key in `packages/phone/android/debug.keystore`, the same key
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
- To enable Talk to Me, run `scripts/phonon/build-phonon-android --abi arm64-v8a --print-dir` from
  the repository root. Pass the printed directory as `-PardiaPhononDir=<directory>` and select the same
  ABI when building. The APK includes the engine and its third-party notices.
- Usage sharing is optional. Only a release build with the store package can send reports. General
  settings lists the fields under What's Sent.

## Tabs in use

A page counts as using the camera or microphone from the moment it is allowed to until its document ends, even
after a call is over, because WebView doesn't report when a page stops capturing (`PagesInUse`, #13855).

## System entry points

The share sheet, Quick Settings tiles, the Search and Mac Tabs widgets and `ardia://` links match the Expo app.
Links signed with the key in `no_backup/link-key` act right away. Unsigned `ardia://` links only open the search
field. The Mac Tabs widget and `ardia://mac-tabs` follow `ardia_sync_offered`. The share sheet and widgets read
`files/System/snapshot.json`. Sends the sheet couldn't finish stay in the `ardia-share-sends` preferences and retry
when sync next connects, for up to a day. Expo's snapshot, queue and pinned page shortcuts carry over.

## Release

Two distribution targets share `com.ardia.browser.android` and disable debug builds and debug signing:

- `-PardiaUpgradeTarget=store` builds the direct GitHub Releases APK (`--format apk`) with `REQUEST_INSTALL_PACKAGES`
  and the in-app GitHub updater (`AppUpdates`).
- `-PardiaUpgradeTarget=play` builds the Google Play App Bundle (`--format aab`) with `REQUEST_INSTALL_PACKAGES`,
  `AppUpdateInstallReceiver`, and the in-app GitHub updater stripped so Google Play owns updates.

Both need `-PardiaVersionName`, `-PardiaVersionCode`, `-PardiaCommit`, the Phonon directory and matching ABIs. For
Drive use `ARDIA_GOOGLE_DRIVE_ANDROID_CLIENT_ID`.

Releases go through the Android Release workflow (or the paired Mobile Release workflow for iOS + Android in parallel):

- `mode: dry-run` / `draft` builds, signs (`sign-release-apk`), checks (`--updater required` on draft) and attaches
  `Ardia-<version>.apk`, `.apk.txt` and `.apk.sha256` to a draft prerelease `android-v<version>`.
- `mode: play-dry-run` / `play-release` builds a stable Google Play `.aab`, signs (`sign-release-aab`), checks
  (`--updater forbidden`, verifying `REQUEST_INSTALL_PACKAGES` is absent) and uploads `android-play-<version>` as an
  artifact.
- `scripts/release-plan` turns the version into the versionName and versionCode with
  `apps/android/scripts/android-version.ts` and refuses any version at or below a published `android-v` tag.

To build and check a release locally, start from a clean checkout of the commit:

```sh
apps/android/scripts/build-release-apk /tmp/ardia-android --version 1.1.0
apps/android/scripts/sign-release-apk /tmp/ardia-android/android-1.1.0.apk /tmp/ardia-android/Ardia-1.1.0.apk
python3 -I apps/android/scripts/check-release-apk /tmp/ardia-android/Ardia-1.1.0.apk --commit "$(git rev-parse HEAD)" \
  --version 1.1.0 --signer <certificate SHA-256> --updater optional
```

Sign a local build only with a throwaway key, never the release key. Verify migration, pairing and rollback on a
disposable profile before publishing an update.

## In-app updates

Store builds update themselves the way the Expo app does. A build checks GitHub for a newer `android-v` release
when its `ardia_release_version` string is stamped and it isn't a debug build. A stable install only takes stable
releases. Settings › About shows the update. Tapping Download hands the APK to DownloadManager. Before installing,
Ardia checks the APK against the release's `.sha256` file and GitHub's digest, then asks Android's installer to
confirm. The download, checksum and install code is the Expo app's `AppUpdateHandoff.kt` and
`AppUpdateInstaller.kt`, shared from `packages/phone/android`. `REQUEST_INSTALL_PACKAGES` and the install receiver
are declared only in `src/store/AndroidManifest.xml`, so default and dev builds can't install packages.

With usage sharing on, the `app_update_*` daily counts are the same as the Expo app's.

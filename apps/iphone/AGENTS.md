# Native iPhone app

Rules and map for `apps/iphone`, `packages/mobile-core` and the `ardia-mobile*` crates. The root `AGENTS.md` still
applies (no comments in code, no attribution, issues first).

## What this is

This SwiftUI app runs alongside Expo. The native Android app in `apps/android` shares its Rust core.
Both shipping apps still use Expo. Use UIKit for features such as WKWebView hosting that need it.

Logic shared with the Mac lives in Rust and reaches Swift through UniFFI. UniFFI is pinned to `=0.33.0` and uses proc
macros. The app links a single Rust static library: `ardia-mobile`, which also re-exports the `packages/core-rs` C
functions. Toolchain: Swift 6 language mode, strict concurrency complete, MainActor default isolation, warnings as
errors, iOS 26 minimum, iPhone only.

## Layout

`apps/iphone`
- `Ardia.xcodeproj` is generated. Run `node apps/iphone/scripts/generate-project.mjs` and never edit
  `project.pbxproj` by hand. Targets: `Ardia`, `ArdiaShare`, `ArdiaOpen` (the Action extension) and `ArdiaWidgets`. They use
  file-system synchronized groups, so adding a source file needs no regeneration. Ids are content hashes, so the
  output is stable. `generate-project.mjs --check` writes nothing and fails when the checked-in project, schemes or
  test plan differ from the generator, or when its `IDENTITIES` table differs from `AppIdentity.swift`.
- `App/`: the app target. `ArdiaApp.swift` reads launch options and builds the model. `CoreBootstrap.swift` opens the
  core. `BuildFlags.swift` reads `ArdiaTestBuild` and `ArdiaDefaultBrowser` from Info.plist. App Intents and
  Shortcuts are here too.
- `Config/`: Info.plists and entitlements per target. `Ardia-DefaultBrowser.entitlements` adds
  `com.apple.developer.web-browser` when `ARDIA_DEFAULT_BROWSER=YES`. Bundle ids, the app group, the URL scheme,
  display names, background task ids and quick action types all come from `ARDIA_IDENTITY` (see App identity).
- `Extensions/Share`, `Extensions/Action`, `Extensions/Widgets`: each extension writes to the App Group outbox
  (`CoreOutboxWriter.swift`) and checks links with `CoreLinkGate.swift`. None of them opens the database.
- `ArdiaUI/`: a local Swift package with one module per feature. It builds for iOS and macOS, so most tests run with
  `swift test`.
  - `ArdiaDesign`: tokens, glass, motion, haptics, components, the cross-module contracts in `Contracts/` and
    `Identity/AppIdentity.swift`. It follows the desktop design system from #9328: 12 `SemanticColor` roles with
    `SemanticPair` contrast floors, five `CornerTier`s, a `TextRole` scale (`.textRole(_:)`), `ArdiaButtonStyle`
    kinds and a shared `.loading(_:)` busy state. `DesignTokenGuardTests` rejects raw colors and token radii outside
    `ArdiaDesign`, and ratchets raw `.system(size:)` fonts and hand-built controls (`onTapGesture`, plain button
    styles) against a per-file baseline that may only shrink.
  - `ArdiaShell`: `AppModel`, routes, the root view, toasts, link intake and the `CoreServices` protocol.
  - `ArdiaSystem`: App Group paths, outbox, share sheet views, widgets data, Spotlight, quick actions and debug screens.
  - `ArdiaIntegration`: the intent router, app link signer, Spotlight tab indexer and quick actions wiring.
  - `ArdiaWeb`: `WebTab` (one WKWebView per tab), navigation policy, page scripts, downloads, passwords, reader,
    summaries and tab snapshot storage. `Overlays/` holds the page views every browsing surface shows: the failure
    view, the request alerts, the password save banner and fill pill, and the summary stage.
  - `ArdiaBrowsing`: the browsing screen, its bar, gestures, overlays and reader root.
  - `ArdiaDuo`: the iPhone Duo surfaces. The wide and half-folded layouts (page card, toolbar, sidebar and its
    panel) and the open Duo's tab rail in the status strip. `ScreenSpace`, `ScreenLayout`, `DuoCanvas`, the hinge and
    division probes and `DuoMetrics` live in `ArdiaDesign/Screen` because search and the app read them too.
  - `ArdiaSearch`: the search stage, field, rows and voice.
  - `ArdiaStart`, `ArdiaDeck`, `ArdiaLibrary`, `ArdiaPageMenu`, `ArdiaSettings`, `ArdiaOnboarding`: one screen each.
  - Feature modules depend only on `ArdiaDesign` and `ArdiaShell`. Only three more edges exist: `ArdiaBrowsing` and
    `ArdiaDuo` to `ArdiaWeb`, and `ArdiaWeb` to `ArdiaSystem`. `ArdiaSystem` depends on `ArdiaDesign` for `AppIdentity`. Anything
    else goes through a contract.
- `ArdiaRuntime/`: an iOS-only package that implements the `ArdiaUI` protocols on top of the Rust core
  (`Live*Source`, `LiveServices`, `CoreRuntime`, `SyncCoordinator`, `KeychainItem`, `CorePaths`, the legacy import
  and pairing migration). It is the only Swift package that imports `ArdiaCoreKit`.
- `Ardia.xctestplan`: the app's test plan (ArdiaUI test targets, random order).

Rust and packaging
- `packages/mobile-core`: the Swift package `ArdiaMobileCore`. It contains `ArdiaMobileFFI.xcframework` (built, not
  committed), `Sources/ArdiaMobile/ArdiaMobile.swift` (generated, not committed) and the hand-written `ArdiaCoreKit`
  (`CoreClient`, `CoreEvents`, typed `throws(CoreError)`, cancellation). See its `README.md`.
- `crates/ardia-mobile`: the UniFFI facade (core, worker thread, events, library, omnibox, sync, content rules, logging).
- `crates/ardia-mobile-store`: the SQLite store (schema, migrations, tabs, history, bookmarks, downloads, outbox and the
  Expo import in `legacy.rs`).
- `crates/ardia-mobile-sync`: the phone's sync engine, a port of the TypeScript companion, checked against the
  vectors from `scripts/mobile/sync-vectors.mjs`.
- `crates/ardia-sync-merge`: the HLC and merge, shared with the Mac. `ardia-state` re-exports it.
- `crates/ardia-omnibox`: omnibox ranking and the single URL and input safety gate. `ardia-state` re-exports it.
- `crates/ardia-content-rules`: compiles filter lists into WKContentRuleList chunks.
- `crates/ardia-uniffi-bindgen`: the bindgen binary, built from the same pinned UniFFI.
- `scripts/mobile/build-core.sh`: builds the xcframework (`aarch64-apple-ios` and `aarch64-apple-ios-sim`, cargo
  profile `mobile`) and generates the Swift. It hashes its inputs and skips the build when nothing changed.
  `--force` rebuilds, `--device-only` skips the simulator slice, and `--check` builds nothing and fails when the
  framework is stale.
- `.github/workflows/mobile-core.yml`: fmt, clippy, tests and cargo-deny (a checksum-pinned binary) on Linux, then
  the xcframework build and the `ArdiaMobileCore` simulator tests on macOS.

## Build and test

Run these from the repo root. Keep `CARGO_TARGET_DIR`, `TMPDIR` and `-derivedDataPath` somewhere you own.

```sh
scripts/mobile/build-core.sh
xcodebuild build -project apps/iphone/Ardia.xcodeproj -scheme Ardia \
  -destination 'generic/platform=iOS Simulator' ARCHS=arm64 -derivedDataPath <dd>
cd apps/iphone/ArdiaUI && swift test
cd apps/iphone/ArdiaRuntime && xcodebuild test -scheme ArdiaRuntime -destination 'platform=iOS Simulator,name=<iPhone>'
cd packages/mobile-core && xcodebuild test -scheme ArdiaMobileCore -destination 'platform=iOS Simulator,name=<iPhone>'
cargo test -p ardia-mobile -p ardia-mobile-store -p ardia-mobile-sync -p ardia-omnibox -p ardia-sync-merge -p ardia-content-rules
node apps/browser/src/conventions.test.mjs
```

- The `Ardia` target's first build phase, "Check Mobile Core", runs `build-core.sh --check`. A missing or stale
  xcframework fails the build with a message to run `build-core.sh`. On a machine without `rustc` it only warns.
- Only arm64 slices are built. Intel simulators and `x86_64` are not supported, so always pass `ARCHS=arm64`.
- `swift test` covers the `ArdiaUI` modules that build on macOS. Some views compile only for iOS (`#if os(iOS)`).
- `ArdiaRuntime` and `ArdiaCoreKit` link the static library, so their tests run only on an iOS simulator.
- Sync changes must keep `packages/sync` (the TypeScript side, still used by Android) in step. Regenerate vectors with
  `node scripts/mobile/sync-vectors.mjs` and run the `packages/sync` tests.

## Decisions

Storage
- The database is `Application Support/Core`, file protection `completeUntilFirstUserAuthentication`, and included in
  backups. `Application Support/Sync` uses the same protection and is excluded from backups. `CorePaths.prepare` sets
  both.
- Tab snapshots and other caches live in `Caches`. Private tabs and history are never written to disk.
  `Documents` holds only Downloads. Incognito downloads go to `tmp/PrivateDownloads/<session>`, out of Files, and are
  deleted when the private session ends and at the next launch.
- Clear Data on Exit (`ClearOnLeaving`) runs when the scene enters the background, never on `inactive` (Control Center,
  the app switcher). It removes open, archived and Incognito tabs in every space, their groups, saved page state and
  pictures, history, all website data, cached icons, Night Shade's list of dark sites, and the tabs in widgets, Spotlight
  and Siri. It keeps bookmarks, the Reading List, downloads, passwords, per-site choices and settings. The rules and the
  `privacy.clearDataOnExitPending` mark live in the Rust core (`ardia-browsing-core/src/exit_clear.rs`, `ClearOnExit`):
  the mark is set while Ardia is in use and goes only when every part succeeded with no return in between. A launch that
  finds it clears in `CoreRuntime.open` before the core is installed, so no tab can show, for at most 15 seconds.
  Coming back stops a clear that is still running, so it never deletes what the new visit opens, and the next exit
  finishes it. A video in Picture in Picture holds the clear off until the next exit or launch. A new store of tab or
  history data must be added to `LiveServices.forgetStoredBrowsing`.
- Keychain items are `ThisDeviceOnly`, not synchronizable, and use the data-protection keychain. `KeychainItem.write`
  updates in place and falls back to add.
- A locked store waits for protected data. A damaged store is set aside once (`CoreClient.setAsideAndReopen`) and
  reopened; a second failure shows a message. A store written by a newer Ardia fails with its own message.

App identity
- `ARDIA_IDENTITY` picks one of three identities. Every target's bundle id, the app group in all five entitlements,
  the URL scheme, display names, `BGTaskSchedulerPermittedIdentifiers` and the static quick actions derive from it.
  Info.plists carry `ArdiaIdentity`, and `AppIdentity.current` maps that name to the same values at run time
  (app group, scheme, keychain services, background task ids, control kinds, quick action types, Darwin
  notifications, log subsystems). A missing or unknown name means `isolated`.

  | `ARDIA_IDENTITY` | Bundle root | App group | Scheme | Name |
  | --- | --- | --- | --- | --- |
  | `isolated` (default) | `com.shivamhwp.ardiarust` | `group.com.shivamhwp.ardiarust` | `ardiarust` | Ardia Rust |
  | `replacement` | `com.ardia.browser.ios` | `group.com.ardia.browser.ios` | `ardia` | Ardia |
  | `fixture` | `com.shivamhwp.ardiaupgrade` | `group.com.shivamhwp.ardiaupgrade` | `ardiaupgrade` | Ardia Upgrade |

- Isolated is the default for Xcode, CI and every command in this file. It installs beside Expo and cannot see the
  Expo container.
- Replacement is opt-in only: pass `ARDIA_IDENTITY=replacement` to `xcodebuild`. It matches the shipping Expo app
  the shipping identity: bundle ids `com.ardia.browser.ios` plus `.share`, `.open` and `.widgets`, products `Ardia.app`,
  `ArdiaShare.appex`, `ArdiaOpen.appex` and `ArdiaWidgets.appex`, team `U5L5T3NGVV`, app group
  `group.com.ardia.browser.ios`, `ardia://` links, the `com.ardia.browser.ios.sync` task and the
  `com.ardia.browser.ios.{in-app-logins,chatgpt,control.*}` names. Installing it over Expo keeps Expo's data
  container, app group and keychain, so the legacy import and pairing migration run for real. Never install it
  on a phone that holds someone's real Expo data until rollback is proven.
- Fixture uses its own ids and Expo's file layout. `scripts/seed-upgrade-fixture.sh seed` installs a fixture build on
  a booted simulator without launching it and copies an Expo-shaped tree into its data and app group containers.
  Launching it exercises the import in a fresh app container. `verify` then proves the Expo files kept their bytes, inode and mtime.
  Keychain items cannot be seeded, so the fixture covers the missing-key paths only.
- The app target's first build phase, "Check App Identity", fails unless the bundle id, app group and scheme match
  the chosen identity, and warns on every replacement build.
- The Expo database is never written. The import copies `Application Support/SQLite/browser.db` and its `-wal` and
  `-journal` into staging, reads the copy in bounded batches that resume after a kill, and records a baseline. If Expo runs
  again, the importer looks for new tabs and visits and carries changed settings over only when the native
  value still matches the original. It does not mirror Expo deletions or send native changes back. Proof:
  `crates/ardia-mobile-store/src/legacy.rs` tests and `ArdiaRuntimeTests/LegacyImportTests.swift` hold a live WAL
  connection open, import twice, reset a damaged native store, and compare bytes, inode, mtime and the folder listing.
- The Expo pairing in `Sync/sync.json` is only read (`LegacySyncPairing.swift`). The device id, folder bookmark,
  subfolder and `chainSeen` carry over, and the existing sync key is reused until the next sync start seals it behind
  Face ID and deletes Expo's readable copy, so a reinstalled Expo build has to pair again. The SHA-256 of the handled bytes goes to
  `sync.expo-handled`, so the same file is never carried over twice. If the key or folder is gone, the old device id
  goes on a retire list and Settings asks the user to connect again. `LegacySyncPairingTests` proves `sync.json`
  keeps its bytes, inode and mtime through every outcome.
- Saved passwords use their own Keychain accounts (`native-state`, `native-key`). The Expo `state` item is read only
  until the native app first writes its own, and nothing writes or deletes the Expo accounts.
- Reinstalling the Expo build has to bring the user's data back, except the sync pairing (see above). Keep that true.

Sync
- The wire format matches the Mac exactly, including the iPhone's `pws:` writes. `ardia-mobile-sync` tests run every
  vector in both directions against the Mac's Rust engine and the TypeScript folder.
- The clock lead rule is shared by Rust (`ardia-sync-merge/src/hlc.rs`, `scope.rs`) and TypeScript
  (`packages/sync/src/hlc.ts`, `scope.ts`). A stamp more than `MOST_CLOCK_LEAD` (30 days) ahead of the local clock
  stays unapplied. The file becomes eligible for retry when the stamp enters range or the replica reloads.
  Malformed stamps wait until reload. The clock ignores both, and compaction drops tombstones stamped beyond
  the lead. Change both sides together.
- Spaces belong to the Mac and are read-only on the phone. Bookmarks are add-only: the phone queues a SaveBookmark
  outbox item and never edits, moves or deletes.
- Not in this pass: Google Drive transport and compaction on the phone.

UI
- WKWebView, one per tab, hosted through UIKit in `ArdiaWeb/Host`. Unloaded tabs keep their interaction state and a
  snapshot.
- On every screen, `PageSideInsets` keeps the web view's scroll view on `.always` so UIKit folds both side safe
  areas (#4640) and software keyboard overlap into `adjustedContentInset` alongside `obscuredContentInsets`.
  `contentInset.top` subtracts `safeAreaInsets.top` from the wanted top clearance so the top clears the status bar
  or Duo toolbar exactly once, and `contentInset.bottom` stays `0` so keyboard insets are never clipped or offset.
  The exception is a page moving to or from Tabs, or during a bar swipe (`heldInsets`): its safe area shrinks as its
  top moves down the screen, and following it scrolls the page, so the insets stay fixed on `.never` until the page is
  at rest (#13310, #14014). In landscape nothing is held: there is no top band to lose, and the sides need `.always`.
- Stack puts the tab you used last on top, and bar swipes follow the same order, ignoring tab groups (`stack_order` in
  the shared core). `DeckModel` reads that order each time Tabs opens and keeps it until the next time, so picking a tab
  never reshuffles the cards on screen (#12910). Closing the current tab there makes the card under it current. Grid,
  keyboard tab switching and the Duo sidebar use the fixed tab order (#13307).
- The search morph is the system Liquid Glass morph (`glassEffectID` in a `GlassEffectContainer`). The UIKit
  SearchStage animation was not ported.
- Glass Clarity is a slider from Frosted (0) to Clear (1) in hundredths, like Expo, and the stored value is kept as is.
  Standard (0.5) uses `Glass.regular` with a black shade behind the controls (28% in dark mode, 8% in light).
  The shade fades to zero at both ends. Below Standard, `Glass.regular` gets a frost veil. Above Standard,
  `Glass.clear` gets a veil that thins to nothing at Clear. Use `clarityGlass` or `materializedGlass` in
  `ArdiaDesign` for app glass. Reduce Transparency disables the slider and drops both shade and veil.
- The paste row detects clipboard patterns without reading them and reads only on tap, so no paste banner appears.
- Settings search finds single settings as well as pages. `SettingsItem` (`ArdiaSettings/Model`) declares each one
  once: its page, title, tile, search keywords and when it is shown. Pages draw them with `SettingToggle`,
  `SettingPicker`, `SettingsActionRow(_:)` or `.setting(_:)`, and `SettingsSearchIndex` reads the same list, so the
  Settings search field and the main search bar agree. A result's route is `setting:<name>`; opening it pushes the
  item's page, scrolls to the row and flashes it once. `SettingsItemTests` fails when a page gains a raw `Toggle` or
  `Picker`; rows that are not app settings (per-site, rule editors, lists) stay in its `unindexedControls` baseline.
- Archive Inactive Tabs is saved but never runs (#13832). Its default has to become Never (#11137) before it does.
- Keep Playing in the Background defaults on. WebKit owns audio playback under the app's `audio` background mode.
  Leave the native audio session to voice search and Talk to Me. Setting its category to playback did not prevent
  WebKit from pausing inline video before the page went hidden (#4751). When Ardia resigns active, the isolated
  media script watches the playing inline video for 1.5 seconds. If it pauses in the 250 ms before the document
  goes hidden, the script requests playback once. Input, a pause command, an interruption, a lost audio route,
  turning Keep Playing off or returning to Ardia cancels the request. The page still receives visibility events.
  A site can pause playback and WebKit can refuse the request.
- Pop Out Video When Switching Tabs uses `media.autoPictureInPicture` and defaults on under Mini Player. It applies
  only to automatic pop-out inside Ardia. The bottom Mini Player controls audio only.
- On a tab switch, `MiniPlayerLayer` checks the browsing mode and space, then `WebPictureInPicture` takes the
  tab's WKWebView. The pager shows a snapshot until the page takes the view back and WebKit paints. Keep the
  floating tab loaded even while paused. The floating view crops the video and calls `requestPictureInPicture()`
  once. If the API is missing or WebKit declines, the in-app player stays visible. Returning to the tab or leaving
  the allowed scope cancels only that request in its original frame. Only manual pop-out can use the older
  `webkitSetPresentationMode` API because it gives no way to identify a late response.
- Page Zoom sets WebKit's view scale (`WKWebView.pageScale` in `ArdiaWeb/Host`, KVC `viewScale`, as Firefox and Brave
  for iOS do), not public `pageZoom`. On iOS `pageZoom` shrinks the page inside the width it already laid out, so
  zooming out leaves a blank strip on the right (#10426). The view scale lays the page out again at the new width.
  It is WebKit SPI, guarded by `responds(to:)` with a fallback to `pageZoom`.
- Leaving Ardia floats only a video playing full screen (video or element full screen). WebKit does that itself: its
  AVKit player exists only in full screen or full-screen standby, and it always lets AVKit start Picture in Picture on
  entering the background. An inline video has no such player, and asking it to float from the resign-active or
  scene-phase change races iOS (cancelled and paused, or a stuck mode with no window; #4845, #9637). Don't retry
  that. With Keep Playing off, leaving spares full-screen videos and pauses whatever hasn't floated 1.5 s later
  (`MediaDeparture`).
- Hide Distracting Items (#8667) runs `ElementZapScript` in its own content world. The page reports the tapped
  element's selector chain up to the child of `body`; Swift owns the Wider/Narrower ladder, the undo stack and
  persistence (`HiddenElementStore`, backed by the core's `hidden_elements` table). Selectors are ASCII, at most 512
  bytes and never contain braces, `;`, `<`, `>`, a backslash, a backtick, `@` or comment markers (`ElementZapSelector`, matching
  `ardia-mobile-store`). Hiding injects one `<style>`; when page CSP drops it, matches get an important inline
  `display: none` and `data-ardia-zapped`. Private tabs apply saved rules but never write or clear them. Duo layouts
  leave the row out until the Duo surfaces host the zap bar. Hide, Undo and Show Hidden Items write through one serial
  chain per tab (`zapWrites`); the navigation read waits for it and rereads when an edit lands meanwhile, and a failed
  read (`nil`) keeps the current selectors.

- Peek is the first item of a link's long-press menu. It opens the link live (scroll, taps, forms, alerts, downloads) in a
  card over the page (`PeekStage`, `WebSession+Peek.swift`); the page underneath never moves. The card is a real
  `WebTab` marked `isPeek`: it uses the source tab's data store, so a private Peek stays in the private session, and it
  commits nothing to history or saved state while it is a Peek. Close (×, the dim, a pull down on the header, Escape)
  discards it. Open as Tab grows the card to the page frame, opens a tab with its address and hands that same `WebTab`
  to the new tab id (`adoptPeek`), so the page keeps its state and does not reload; only then is its visit committed.
  Selecting another tab, closing the source tab, leaving the page surface or opening search closes it. A Peek's own
  link menu has no Peek item. On Duo the card sits inside the page card (`PeekMetrics.duoMargin`) and Open as Tab
  grows to that card; a fold change keeps the Peek and lays it out again.

Security (every external input is untrusted)
- Every URL from typing, pasting, links, intents, widgets, extensions or sync goes through `validate_external_url`
  in `ardia-omnibox`. Typed or pasted `data:`, `blob:` and `file:` are blocked at the top level, and `javascript:`
  is blocked everywhere.
- An unsigned `ardia://open` is external input. Unsigned links downgrade voice and Incognito to a plain search and
  never auto-submit, and cannot restore an archived tab or read the outbox. Private tabs refuse the `ardia:` scheme.
- Widget and intent links carry `sig`, an HMAC-SHA256 over host, path and query with the app group key
  `link-signing-key`. The old bare `key=` file is deleted on load, so links signed with it count as unsigned.
- Widget titles, hosts and site icons are `privacySensitive`, so the Lock Screen and StandBy redact them while the
  iPhone is locked.
- Site icons come from the site itself (`FaviconLoader`), never a third party. `Favicon` takes `isPrivate` with no
  default. Incognito requests and stores no icon and shows one only if a regular tab already loaded it. The core sends
  `IconsUnlisted` after every history delete, and both phones then drop the stored icons `History.listed_icons` no
  longer lists. It must list every row that draws a `Favicon`, so add new kinds of rows there. Icons and
  Reader images load only through `PageImageFetcher`, which allows public addresses on every redirect and DNS answer and
  caps sizes. `FaviconLoaderTests` fails on `URLSession.shared`, `AsyncImage` or a new file that opens a `URLSession`.
- Pasted and fetched sizes are capped. Research fetches check the resolved IP.
- `ardiaMedia` and the password scripts run in isolated content worlds. Password fill is main frame only, https
  only, origin checked, fills on tap, and is off in private tabs.
- Download names lose control, bidi and path characters and are length capped. https to http redirects are refused.
- Ids come from the system random source. Secrets are zeroized in Rust and never logged. The log bridge passes only
  static codes.
- Copy Link from a private tab writes a local-only pasteboard item that expires after two minutes.

## Release

The native app ships to the shipping Expo app's App Store record and replaces it in place, so a release build is
always the replacement identity.

- `Config/release-contract.json` is what existing users depend on: team, bundle ids, products, app group, URL
  scheme, display names, extension points, background task ids and modes, alternate icon names, widget and control
  kinds, purpose strings and the keys Apple refuses in a default browser. `retiredFromExpo` lists what the native app
  drops on purpose.
- `scripts/release-parity.test.mjs` (Conventions CI, Linux, no Xcode) resolves the generated project's Release
  settings and plists under `ARDIA_IDENTITY=replacement` and holds them to the contract. While the legacy iOS project
  exists it holds the Expo project to the same contract, and checks that purpose strings, extension `NSExtension`
  dictionaries, export options and `release-ios` arguments match Expo's. Change the contract only with the owner's
  agreement: a changed bundle id, app group, scheme, icon name or widget kind strands existing users' data, links,
  icons or placed widgets.
- `spec/feature-matrix.json` and `scripts/parity-check.mjs` (Conventions CI) track Desktop ↔ iPhone ↔ Android feature,
  setting, and command parity. When adding or wiring a mobile setting or capability through `crates/ardia-mobile`,
  update its status in `spec/feature-matrix.json` and run `node scripts/parity-check.mjs`.
- `scripts/release-ios <build> [--version] [--unsigned | --no-upload | --development [--lab]] [--no-default-browser]`
  takes the Expo script's arguments and runs its checks, plus the identity in every bundle, extension points,
  background tasks, alternate icons, privacy manifests, per-extension dSYMs, the built-in filter lists
  (`scripts/check-content-rules`) and the app group in every signature. It
  rebuilds the Rust core, requires a clean tree and the generator's project, and stamps `ArdiaBuildCommit`,
  `ArdiaBuildDirty` and `ArdiaBuildSource`. `--unsigned` needs no Apple account and sends nothing.
- The built-in ad, tracker and cookie banner lists come from a `ContentRules` folder in the app bundle
  (`LiveServices.bundledListIds`). The Ardia target's `Stage Content Rules` build phase runs
  `scripts/stage-content-rules`, which builds the pinned uBlock Origin Lite rules with
  `crates/ardia-app/resources/ubol-webkit.sh` (the Mac app's converter) and copies the `.rules` files of the lists it
  enables by default plus `annoyances-cookies`. A Release build fails without them, a Debug build warns, and without
  the folder Block Ads falls back to the few dozen hosts in `BuiltInBlockRules.swift`.
- `ios-release.yml` takes `app: native | expo` (default `native`) for `dry-run`, `upload`, `device`, `listing` and
  `app-store`. `release.yml` passes only `mode`, so the nightly and stable pipeline archives the native app by default
  (pass `app: expo` explicitly as a fallback).
- Both apps ship under one App Store record, so their release inputs live here and both `release-ios` scripts read
  them: `scripts/asc.mjs` (App Store Connect: next build, wait, public link, testers, certificates, preflight, listing,
  App Review) and its test, `scripts/check-privacy-keys`, `Config/release-version`, `Config/first-iphone-only-build`,
  `Config/TestFlight-WhatToTest.txt` and `store/`.
- `asc.mjs preflight`, `listing` and `app-store` take `--app native | expo` (default `native`, via `SHIPPING_APP`,
  with `--app expo` kept as an explicit fallback).
  `native` reads `Config/Ardia-Info.plist`, `App/PrivacyInfo.xcprivacy`, `Config/Ardia-DefaultBrowser.entitlements`
  and the app target's resolved `TARGETED_DEVICE_FAMILY`, and never an Expo file. The pins come from `Config/` for
  both apps.

## Contracts between modules

- `CoreServices` (`ArdiaShell/Core`): what the shell needs from the core. URL validation and display, tab snapshots
  and actions, outbox ingest, sync cycles, checkpoint, memory trim, close, the event stream and `omnibox`.
  `ArdiaRuntime.LiveServices` implements it. Previews and demos use in-memory fakes.
- `SearchAnchor` (`ArdiaDesign/Contracts`): where the search stage grows from. `SearchAnchorID` covers address,
  barPlus, startPlus and deckPlus. Each anchor reports its frame, shape and glyph, and the stage morphs out of it.
- `DeckTransition`: the pull from a page into the deck and opening a card back. Phases, progress and pose, with
  `beginPull`, `updatePull`, `endPull` (returns deck or page), `cancelPull`, `openCard` and `finish`. Injected through
  the `deckTransition` environment value.
- `PageCommands`: what the bar and page menu can ask of the current page (find, reload, stop, back, forward, share,
  reader, zoom, desktop site, print, summarize) plus `pageInfo`. `WebTab` implements it.
- `TabSnapshotProviding` (`TabSnapshots.swift`): `snapshot(for:)` and a `revision` that bumps on change. Injected as
  `tabSnapshots`. Backed by `TabSnapshotStore` in `Caches/TabSnapshots`. Private snapshots stay in memory.
- `TabGrouping` (`ArdiaShell/Contracts`): local tab groups and Tidy Tabs for the deck and the Duo sidebar, injected as
  `tabGrouping` and implemented by `DeckModel`. Groups live in the core (`tab_groups`, `tab_group_members`); private
  groups stay in memory, nothing syncs, and Tidy only files loose tabs into new groups or groups Tidy made earlier.
- `PageMenuSource` (`ArdiaShell/Contracts`): the page menu's data, implemented by `LivePageMenuSource`. `refresh()`
  runs when the sheet opens and loads what facts can't read synchronously (Reading List membership).

## Launch arguments for captures

These are read only when `ArdiaTestBuild` is YES (the Debug configuration). Release builds ignore them. Most are
`-Key value` pairs.

- `-ArdiaDemo YES`: demo data. `-ArdiaNoCore`: run without the Rust core. `-ArdiaLaunchTrace`: log launch timing. These two take no value.
- `-ArdiaSurface start|browsing|deck`, `-ArdiaColorScheme light|dark`, `-ArdiaOnboarding YES`, `-ArdiaToast <text>`
  (32 characters at most).
- `-ArdiaOpenSheet settings|settings:<page>|archive|spaces|history|bookmarks|readingList|downloads|pageMenu`.
- `-BrowseQuery <text>` and `-ArdiaSearchFrom address|plus|start|deck` open the search stage. `-BrowseIncognito YES`.
- `-ArdiaDeck <steps>` (comma list: `many[:n]`, `one`, `two`, `empty`, `incognito[:n]`, `grid`, `spaces`, ...) and
  `-ArdiaLibrary <steps>` script the demo deck and library. Read `DeckDemoPlan.swift` and `LibraryDemo.swift` for the
  full list.
- `-ArdiaPageURL <url>`, `-ArdiaFind <query>`, `-ArdiaPageOverlay <name>`, `-ArdiaBrowseDelay <0-60 s>` stage the
  browsing screen (`BrowsingLaunch.swift`).
- `-ArdiaTracePageFrames` logs timing only for ordinary foreground pages. For chart stalls, launch with
  `-ArdiaSurface browsing -ArdiaPageURL https://artificialanalysis.ai/ -ArdiaTracePageFrames`, scroll through the
  charts during the first 15 seconds and record the screen. Repeat on the same device with
  `-ArdiaSkipDataDetection` to isolate WebKit's automatic text linking. Alternate the two configurations.
  Compare response start, DOMContentLoaded, load completion, first sampled frame and longest callback gap in `ArdiaFrameTrace`
  with the recording. A zero load end means the event had not finished when sampled. Missing timing data is -1.
  Animation callbacks alone cannot verify tile painting. Hiding the document drops the sample.
- `-ArdiaDuoCanvas wide|split` forces the iPhone Duo's wide or half-folded layout. It draws in a 669 by 951 canvas
  when that fits the screen, and in the whole screen otherwise (the open Duo's 951 by 669 window).
- `-ArdiaSystemScreen share|share-many|share-mac|share-not-paired|share-offline|share-links|share-refused|action|widgets|lock-screen|design-system`
  shows the extension and widget screens inside the app. `design-system` opens the Design System gallery, which test
  builds also show under Settings → About → Debug.

## Known gaps and what is not verified

- Pairing with a real Mac end to end, the QR scanner and Face ID on a device, and widgets placed on a real Home Screen
  have not been tested on hardware. Only the simulator and unit tests cover them.
- Whether a reinstalled Expo build reads sync state that the native app has advanced (`chainSeen`, applied ranges) is
  not tested.
- A signed in-place upgrade over Expo and rollback to Expo have not been tested end to end on a real device.
- Expo's `com.ardia.browser.ios.share-outbox` processing task and `processing` background mode are not carried
  over. What iOS does with a request Expo had already scheduled is untested.
- `mobile-core.yml` builds the app and runs `ArdiaUI` on macOS and `ArdiaRuntime` on an iOS simulator.
- Intel and `x86_64` simulators are unsupported (arm64 slices only).
- The Search widget's `SearchWidgetConfiguration` moved from the widget extension's module into `ArdiaSystem`.
  Whether iOS keeps a placed Search widget's settings across the upgrade is untested.
- Swift releases the recovery phrase string without wiping its backing buffer; `pendingEntropy` bytes are zeroed before clearing.

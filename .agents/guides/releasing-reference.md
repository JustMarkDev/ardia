# Releasing

Releases are GitHub releases of `ardia-browser/ardia`, tagged `v<version>`, on two channels: **stable** (`0.2.37`, a full
release) and **nightly** (`0.2.37-nightly.1`, a GitHub prerelease: one fix, shipped the day it's made; "Channels" below).
Since the Release workflow (`.github/workflows/release.yml`, "CI releases" below) a release is built and published in
GitHub Actions. Each has these assets:

- `Ardia-<version>.dmg`: what people download (the app and an `/Applications` link, in a window with the
  site's poster behind them: `scripts/dmg`, where `render.sh` redraws the picture and `layout.sh` the layout).
- `Ardia-<version>.zip`: the archive Sparkle installs updates from.
- `Ardia<build>-<earlier build>.delta`, up to three: Sparkle deltas from the newest earlier builds ("Deltas" below), so
  an update downloads only what changed. The appcast lists each under the item's `sparkle:deltas`, EdDSA signed.
- `appcast.xml`: the Sparkle feed, both channels' items in one file. The latest stable release's appcast is the feed
  (a nightly rewrites that asset; "Channels" below). Builds after 0.2.13 poll
  `https://ardia.dev/appcast.xml` (`SUFeedURL`), which counts the check by version and day (and whether
  it's the copy's first) and redirects to
  `https://github.com/ardia-browser/ardia/releases/latest/download/appcast.xml`. 0.2.13 and earlier
  poll the same file under the repo's old name, `mantrakp04/ardia`, which GitHub redirects. The count can't block an update: see `infra/site/nginx.conf` and `apps/site/growth.md`
  › Installs.
- `ArdiaCore-<engine tree>.tar.xz` (and per-platform variants): published on its own `engine-<engine tree:12>`
  prerelease by Engine CI ("Engines" below), never packed inside an app release. `packages/ardiacore/prebuilt-engines*.tsv`
  (and `scripts/windows/engine/prebuilt.json` on Windows) maps each platform's engine key to the release and SHA-256;
  `packages/ardiacore/scripts/fetch-engine.sh` downloads it automatically for both CI and local builds.
- `ArdiaCore-<engine tree>-source.tar.xz`, with that archive when the engine is built on Helium (release.sh finds
  Helium's code in the framework): copies of the GitHub tags `engine/patches/build/env.sh` pins that aren't in this
  repo (`scripts/engine-source.sh`), and where Chromium's source is. See "Source and licenses" below.
- `ArdiaCore-<engine tree:12>-symbols.tar.xz` and `ArdiaCore-<engine tree:12>-uuids.txt`, only on an `engine-<tree:12>`
  prerelease: the dSYMs of the engine's unstripped build and the UUID of each image they name, which
  `scripts/symbolicate-crash.sh` reads to name the frames of a crash in Chromium Framework. See "Engines" below.
- `Ardia-<version>-symbols.tar.xz` and `Ardia-<version>-uuids.txt`, on every Mac release and nightly: the dSYM of the
  app's own executable, `Ardia.app.dSYM` from the release's `Ardia.xcarchive`, and the UUID of the `Contents/MacOS/Ardia`
  it names. `scripts/symbolicate-crash.sh` reads them to name the `Ardia + 0x…` frames of a crash. Unlike the build
  artifact that holds the archive, which expires after 3 days, they stay on the release. See "Engines"
  below.

Each version's notes are a file in the repo, `apps/site/src/content/release-notes/<version>.md` (how to write one:
`apps/site/src/content/release-notes/README.md`). The GitHub release, the update dialog and the website's
`https://ardia.dev/release-notes` all come from it. The first launch after an update opens
`/release-notes#<version>` in a new tab (`crates/ardia-app/src/ntp_extras.rs`, `crates/ardia-app/src/boot.rs`, `crates/ardia-app/src/coordinator.rs`), so the site has to be
deployed with the new entry by the time the update reaches people.

## Channels

Ardia is one app with two Sparkle channels. A stable item in the appcast has no channel; a nightly item carries
`<sparkle:channel>nightly</sparkle:channel>` (`generate_appcast --channel nightly`). Sparkle skips items on a channel the
app doesn't allow, and allows none by default, so every shipped build (all on Sparkle 2.9.6, which has channels) and
every copy on Stable sees only stable items. A copy on Nightly allows `nightly` (`crates/ardia-app/src/updater/channel.rs`) and so gets the newest of both.

- **Which channel a copy is on.** Settings › General › "Update channel" (Stable / Nightly), kept in the defaults key
  `ACUpdateChannel`. Until the user picks, it's the channel of the build that first ran: the `ACUpdateChannel` key in
  `Info.plist`, which `release.sh` sets to `nightly` for a `-nightly.<n>` version (the build setting `AC_UPDATE_CHANNEL`). It's
  written at the first launch, so a nightly copy stays on Nightly after it updates to a stable build. Switching to
  Stable never downgrades: Sparkle only offers a higher build number, so the copy waits for the next stable.
- **Versions.** Sparkle compares `sparkle:version`, the build number (`CURRENT_PROJECT_VERSION`), which goes up by one
  every release on either channel; the version string is only shown. A nightly is `<next stable>-nightly.<n>`, so
  0.2.36 (44) < 0.2.37-nightly.1 (45) < 0.2.37-nightly.2 (46) < 0.2.37 (47). Sparkle's comparator can't order the
  strings themselves (it reads `0.2.37-nightly.1` and `0.2.37-nightly.2` as equal), which is why it never sees them.
  `release.sh` refuses a build number that isn't above every build already in the feed, nightly or stable. About Ardia
  and Settings show a nightly as "0.2.37 Nightly 1".
- **The feed.** It stays where every shipped build reads it: `https://ardia.dev/appcast.xml` redirects to
  `releases/latest/download/appcast.xml`, and GitHub's "latest" skips prereleases, so it's always the newest stable
  release's `appcast.xml`. A stable release publishes the merged feed as its own asset and becomes latest; a nightly
  re-uploads the merged feed onto that same latest stable release (`gh release upload … --clobber`). Nothing moved:
  no new URL, no nginx change for the feed, and the copies from 0.2.13 and earlier that poll GitHub directly read the
  same file. Both flows build on the published feed (`release.sh` fetches it and refuses to go on without it), and
  `appcast.py merge` puts the new item onto the feed as published at that moment, so a nightly that shipped while a
  stable was being tested isn't dropped. `generate_appcast` keeps 3 items per channel.
- **Downloads.** Stable links one tag's DMG (`releases/download/v<version>/Ardia-<version>.dmg`, from
  `apps/site/src/data/release.json`), so the link never 404s while a newer release waits for the site. Nightly has one fixed link, `https://ardia.dev/nightly` (`infra/site/nginx.conf`),
  which redirects to the `nightly` prerelease's `Ardia-Nightly.dmg`; each nightly re-uploads that asset, so the site
  never redeploys for a nightly.
- **Intel Macs (`x86_64`).** A separate app, never a universal one (that would nearly double every Apple Silicon
  download), built with `ARDIA_ARCH=x86_64` on the `mac-x64` engine (`packages/ardiacore/prebuilt-engines-mac-x64.tsv`):
  `release.sh` writes `dist/<version>-x86_64` with `Ardia-<version>-x86_64.dmg`/`.zip`/`-symbols.tar.xz`/`-uuids.txt`,
  deltas named `Ardia<build>-<from>-x86_64.delta`, and its own feed `appcast-x86_64.xml` (the app's `SUFeedURL` is
  `https://ardia.dev/appcast-x86_64.xml`; Sparkle 2.9.6's `hardwareRequirements` can't hide Intel items from Apple
  Silicon, so one feed can't serve both). `ARDIA_ARCH=x86_64 publish.sh <version>` runs after the Apple Silicon publish:
  it adds those assets to `v<version>`, merges onto the newest stable release that carries `appcast-x86_64.xml` (the
  first Intel release starts the feed), puts the feed on the latest stable release like `appcast.xml`, and uploads
  `Ardia-Nightly-x86_64.dmg` behind `https://ardia.dev/nightly-intel`, then reruns `update-tap.sh <version>` so the cask
  gains the Intel DMG. It never touches the Apple Silicon assets, Linux or Windows. Before it uploads anything it checks that `ardia.dev/appcast-x86_64.xml` (and
  `/nightly-intel` for a nightly) redirect to GitHub, and a retry skips assets `v<version>` already has with the same
  SHA-256 (a different one stops it). An Intel stable whose `v<version>` is no longer the latest release stops before
  uploading. An Apple Silicon stable carries the latest release's `appcast-x86_64.xml` into its own assets, so Intel
  copies keep their feed as it becomes latest, as long as that feed downloads and reads as a whole appcast. When it
  doesn't, `publish.sh` warns ("doesn't carry over") and still publishes Apple Silicon, and
  `https://ardia.dev/appcast-x86_64.xml` 404s until the feed is back. To restore it, find the newest published, merged
  `appcast-x86_64.xml` that still reads as a whole appcast: download it from the newest stable release that carries
  one (`gh release download <tag> -R ardia-browser/ardia -p appcast-x86_64.xml`), check it with
  `node scripts/release/feed-check.mjs appcast-x86_64.xml <version>`, and go back a release if it fails. Then upload
  it to the new latest release with `gh release upload v<version> -R ardia-browser/ardia --clobber appcast-x86_64.xml`.
  When the only usable copy predates later Intel publishes, restoring it leaves their updates out of the feed: the
  next Intel publish merges onto it, but builds that only those missing items listed are gone from it. Never use
  the `intel-release` artifact: `intel-sign` makes it before `intel-publish` merges the live feed, so it lacks the
  updates published since. An
  Intel publish never falls back to an older stable's feed on its own: when the latest release has no
  `appcast-x86_64.xml` but an older stable does, it stops until the feed is restored there, or until
  `PUBLISH_FEED_FROM=<that tag>` says the older feed really is the newest. When none of the newest
  `FEED_SEARCH_LIMIT` (40) stables carries it, it stops unless `PUBLISH_NEW_FEED=1`. `symbolicate-crash.sh` searches both
  architectures' UUID sidecars. In the Release workflow `intel-build`/`intel-sign` run beside `build`/`sign` and
  `intel-publish` adds Intel assets after `publish` creates the release. A commit without a `mac-x64` engine ships for Apple Silicon only, and an Intel
  failure never blocks it. The launch check runs the Intel app under Rosetta 2 on the Apple Silicon runner, or, without
  Rosetta, checks the executable's `x86_64` slice instead (`SKIP` in the log).
- **Proof.** `.claude/skills/release/scripts/channel-test.sh dist/<stable>/export/Ardia.app` runs that build's own
  Sparkle against local feeds made by `generate_appcast`: on stable it isn't offered a nightly, and with a newer
  nightly in the feed it takes the stable; on nightly it takes the nightly, a newer stable, and the newest of both. It
  also checks the build-number order with Sparkle's comparator. `update-test.sh` does the stable-ignores-it half for
  every nightly's own item.
- **Switching.** Leaving Nightly drops a nightly Sparkle holds (staged for install on quit, downloading, or shown in
  its window) through Sparkle itself: the app answers Skip, and Sparkle's installer cancels and clears its own folder
  (`crates/ardia-app/src/updater/staging.rs`). Ardia never moves
  or deletes anything in Sparkle's folder or its cache. Quit waits for the drop, also while a switch is still in flight
  with Sparkle busy, and for a staged entry it can't read, which it asks Sparkle to resume so a live installer still
  gets the Skip; whatever happens, quit goes by 8 s. A copy nothing drops in time (a leftover with no installer, or
  an installer that doesn't answer) is left for Sparkle, and an answering installer can then still install it. The
  checks of Sparkle's folder run off the main thread, without following links, so the 8 s is a hard limit.
  The React Native app's `channel-switch-test.mjs`, which drove its switch over the app's JS channel, stays on
  `release/legacy-desktop`; the GPUI app runs no JS, so it isn't on `main`. Going back to Nightly inside Sparkle's own Nightly session (its window open) waits for the next
  scheduled check, while going back after a drop checks at once.

## Every platform

Desktop releases share a version across Mac, Linux and Windows. Ardia uses the Stable and Nightly channels. On the
phones a build that isn't a release says Dev.

- **Mac.** The channels above. Debug builds (local and agent builds) carry their own icon, `AppIcon-Dev.icon` (the sun
  over copper hills on a circuit board), so a dev copy in the Dock never looks like the real app. They share the real
  app's defaults, so a Debug build ignores the picked app icon variant and keeps its own in the Dock
  (`IconStyle.shown`); Settings still previews the variants. Release builds, which every release is, keep
  `AppIcon.icon`. A Debug build still shows the committed version in About and Settings, nightly or not.
- **iPhone.** TestFlight and the App Store use the version pinned in `apps/iphone/Config/release-version` (`1.0.1`
  now; after it reaches the App Store, TestFlight needs `1.0.2` or later), changed in a commit on the owner's word.
  App Store Connect supplies the next build number. Upload only when the owner asks for TestFlight. When it is part of a desktop release,
  `iphone=true` opts in to the same TestFlight version. The dry run signs the iPhone archive and the real run uploads
  to Internal after the desktop release publishes. The Public Testers submission is a separate `public-link` run.
  If the iPhone job fails after the desktop release publishes, rerun the failed job or dispatch iOS Release on the
  same commit. For a direct install on the owner's iPhone, use a local Xcode development build or the `device` IPA
  over USB or Xcode's paired wireless connection. See [iPhone release and direct installs](../../apps/phone/ARCHITECTURE.md#testflight-the-workflow-its-certificate-and-its-testers).
  The App Store is separate runs on the owner's word, once a TestFlight build has processed: `mode=listing` pushes
  the listing from `apps/iphone/store/` (the version's copyright, which Apple requires, is `copyright` in its
  `listing.json`, the holder in `NOTICE`), App Privacy is answered by hand in App Store Connect, then
  `gh workflow run ios-release.yml -f mode=app-store -f build=<number> -f notes=<file in the repo>`, with its own App
  Manager key (`ASC_APP_MANAGER_*`; the notary key stays Developer). It finds or
  makes the App Store version for the build's version, attaches the build, sets What's New, checks the listing and
  the App Review contact and notes, and submits for App Review. The release stays manual: the owner presses Release
  in App Store Connect once Apple approves it ([The App Store](../../apps/phone/ARCHITECTURE.md#the-app-store)).
- **Android.** The Expo app's release version is its versionName, and its versionCode is major × 100,000,000 + minor ×
  1,000,000 + patch × 1,000 plus the nightly number, or 999 for a stable (0.2.47-nightly.2 is 2047002, 0.2.47 is
  2047999; `apps/android/scripts/android-version.ts`). A build without one is Dev. It ships as an APK on GitHub Releases
  through `android-release.yml`, as a draft prerelease `android-v<version>` that only the owner publishes
  (`apps/phone/ARCHITECTURE.md` › Android release). No Play listing.
- **CLI.** It has its own version and releases in ardia-browser/plugins (`cli-v<version>`). Each Ardia release, nightly
  or stable, bundles the version pinned in `apps/browser/official-plugins.json` and signs it with the app
  (`spec/cli.md`); a new command reaches users when the pin moves and the next Ardia release ships.
- **Windows.** A release dispatched with `windows=true` (off by default while the GPUI Windows app is new) builds it in
  the Release workflow's `windows` job, attaches
  `Ardia-<version>-windows-<cpu>-setup.exe` for x64 and arm64 with the engine's source
  `Ardia-<version>-windows-source.tar.xz` (`scripts/windows/engine-source.sh`), each with its `.sha256`, to the
  versioned release. That is all it publishes: it doesn't refresh the `windows-alpha` feed the earlier Windows app's
  updater reads (`scripts/windows/windows.md` › Releases), so an installed Windows app doesn't update itself from it yet; an
  update feed for the GPUI Windows app, one per channel with the same Settings switch, is still to come. A failed `windows` job ships
  the release without Windows; never re-run the release's failed jobs for it. A `windows` job that passed but left an
  installer, the engine's source or a `.sha256` behind stops `publish` before it tags.

## Source and licenses

Every binary we publish (DMG, zip, engine archive, Windows installers) has its source next to it, and keeps it for as long as the binary
stays up. That's GPL-3.0 §6(d) for the GPL parts (uBlock Origin today), and it's how we work anyway.

- Every release's notes end with a Source section (`release.sh` writes it). It links the tag's tree: the app, the
  engine's patches, `gn_defines.sh`, the step scripts and this release flow. Once the engine is built on Helium, it
  also links the `ArdiaCore-<tree>-source.tar.xz` asset of the release that carries that engine (the `v<version>` that first shipped it, or its `engine-<tree:12>` prerelease)
  (`packages/ardiacore/prebuilt-engines.tsv`); `release.sh` refuses such an engine when it can't name that release.
- The `nightly` release's body names the nightly its `Ardia-Nightly.dmg` is and links that release
  (`publish.sh` rewrites it each time).
- Never delete or move a `v*` tag, or a release's source asset, while its release is up. A release can come down;
  its tag stays.
- About Ardia and Settings › Advanced › "Source and licenses" link the running version's tag. The app carries
  `LICENSE*` and `NOTICE` in `Contents/Resources/Licenses`.

## Once per machine

- The **Developer ID Application: mantra patel (U5L5T3NGVV)** identity in the login keychain, and Xcode
  signed in to the team: the export fetches the Developer ID provisioning profile
  (`-allowProvisioningUpdates`) that the keychain-group entitlements need.
- The **Sparkle EdDSA key**, as a file: `SPARKLE_KEY_FILE` (CI's `SPARKLE_ED_PRIVATE_KEY` secret). release.sh and
  appcast.sh stop without it and never read the login keychain, where a lookup puts a password prompt on the screen
  (`scripts/release/sparkle-key.test.mjs` fails on any script that runs `generate_keys` or `sign_update`, or
  `generate_appcast` without `--ed-key-file`; test scripts sign with a throwaway key from a temp file). Its public half
  is `SUPublicEDKey` in `crates/ardia-app/resources/release/Info.plist`. Every update must be signed with it, so keep a
  backup of the file.
- For notarization, an App Store Connect API key (Team Keys, Developer role). Keep `AuthKey_<id>.p8`
  outside the repo (e.g. `~/.private_keys/`, mode 600) and point `scripts/.notary.env` (untracked) at it:
  `NOTARY_KEY=<path>`, `NOTARY_KEY_ID=<id>`, `NOTARY_ISSUER=<issuer id>`. release.sh prefers it to the
  keychain profile below, which notarytool keeps in the data-protection keychain: that reads as
  missing while the screen is locked. Otherwise, a notarytool profile named `ardia`:
  `xcrun notarytool store-credentials ardia --apple-id <id> --team-id U5L5T3NGVV` (it asks for an
  app-specific password). Without either, release.sh stops before building unless `ALLOW_UNNOTARIZED=1` is set; then
  it builds and signs, but the release is unnotarized and Gatekeeper blocks the first launch.
- The engine: fetched automatically from the published CI prebuilt engine listed in
  `packages/ardiacore/prebuilt-engines.tsv` (or `prebuilt-engines-mac-x64.tsv` for Intel) for the commit's macOS engine
  key (`engine/engine-key.sh --platform macos`); no local Chromium checkout is required. To override with a locally built
  framework, pass both `ARDIACORE_FRAMEWORK` and `ARDIACORE_FRAMEWORK_ENGINE` (checked against HEAD's macOS engine key).

## Cutting a release

1. Bump `ARDIA_VERSION` (the version) and `ARDIA_BUILD` (the build number, which Sparkle compares: it must go up
   every release) in `version.env`. Linux, Windows, the phone and the Mac app all release from that version.
2. Write `apps/site/src/content/release-notes/<version>.md` from `git log v<previous>..HEAD` (`apps/site/src/content/release-notes/README.md`)
   and check it on the site: `pnpm -C apps/site build && pnpm -C apps/site preview`, then
   `http://localhost:4321/release-notes#<version>`.
3. Update `apps/browser/official-plugins-history.json` for `v<version>` as described in the release skill's bump checklist.
   Commit all three files ("Release <version>" or "Nightly <version>"), push, and dispatch the Release workflow ("CI releases"
   below), which runs the rest. Or run it here: `scripts/release.sh <version>` (a `-nightly.<n>`
   version is a nightly). It starts with `scripts/release/preflight.mjs <version>` (about a second, one request for the
   published appcast, which release.sh then builds the new feed on): it stops if the version fits no channel, the notes
   file is missing, empty or lacks its `date` and `headline`, `version.env` sets `ARDIA_VERSION`, `ARDIA_BUILD` or `ARDIA_MIN_MACOS` other than
   exactly once or the version isn't `<version>`, the GPUI app's `Info.plist` template doesn't take `@VERSION@` and
   `@BUILD@`, a pinned plugin's history is missing or mismatched, the feed can't be read or is empty (only `APPCAST_BASE=none`, or a 404
   with `RELEASE_FEED_MAY_BE_MISSING=1`, means there's no feed yet), the version is already in it, a stable isn't above the latest
   stable in it (`publish.sh` would refuse it), or the build number isn't above every other build in it, stable or
   nightly. The feed is one request with a 4-second limit and an 8 MB cap (counted in bytes as it streams, and on a feed file), parsed
   with Python's ElementTree (no DTD, one plain `<channel>` with its items directly in it, as `appcast.py` reads it). Every later step takes the version, build number and
   minimum macOS from the values it checked. Then it stops if the tree under `version.env`, `apps/browser`, `packages`, `engine` or `scripts/dmg` has uncommitted
   changes, if the fetched framework's Chromium version doesn't match `env.sh` or is older than the newest shipped
   release, or if `prebuilt-engines.tsv` (or `prebuilt-engines-mac-x64.tsv` for Intel) lists no published engine for
   HEAD's macOS engine key. Then it runs the stages in `scripts/release/` (`gpui-archive.sh`,
   `export-sign.sh`, `verify.sh`, `launch-check.sh`, `notarize.sh`, `package.sh`, `notes.sh`, `appcast.sh`; each
   prints its usage and runs alone). It writes `dist/<version>/`:
   - builds the GPUI app with `scripts/release/gpui-archive.sh` (below) and exports it with Developer ID through
     `RELEASE_PROVISIONING_PROFILE`: `scripts/lib/export-developer-id.sh` embeds that profile and re-signs inside out
     with Developer ID, the entitlements in `crates/ardia-app/resources/release/`,
   - leaves out what Ardia never loads (`packages/ardiacore/scripts/prune-bundle.sh`, after `strip-engine.sh`): Chrome's
     locales other than the ones the app declares (Chrome takes its locale from the app bundle's localizations, so
     `Info.plist`'s `CFBundleLocalizations` lists Chromium's 55 desktop locales, and the script stops when one has no
     `locale.pak`; together with their gendered variants they cost about 50 MB unpacked, 8 MB in the DMG), SwiftShader and its Vulkan
     loader (WebGL and WebGPU run on Metal; Chrome dropped SwiftShader's WebGL fallback), Chrome's first-run sounds
     and pictures inside `resources.pak` (blanked by hash, `first-run-resources.sha256`; Ardia always passes
     `--no-first-run`), uBlock Origin's locales that no declared locale or its language falls back to, React Native's `@3x` images (Macs draw at 1x or 2x) and hermes's
     local symbols. Each step has a kill switch: `ARDIA_PRUNE_LOCALES`, `ARDIA_PRUNE_SWIFTSHADER`,
     `ARDIA_PRUNE_FIRST_RUN`, `ARDIA_PRUNE_UBO_LOCALES`, `ARDIA_PRUNE_RN_3X`, `ARDIA_STRIP_HERMES` (or `ARDIA_PRUNE` for
     all) set to `off`. Chrome's opt-in software GPU modes are unsupported in a release build: with
     `--use-angle=swiftshader`, `--enable-unsafe-swiftshader --disable-gpu` or WebGPU's
     `requestAdapter({forceFallbackAdapter: true})` under `--enable-unsafe-webgpu`, WebGL and WebGPU are unavailable
     (chrome://gpu says Disabled, the adapter is null) while pages, video and the GPU process carry on, with no crash or
     restart. The prebuilt engine archive is packed from a copy taken before pruning, so a checkout that fetches it
     gets every locale, SwiftShader and the first-run resources, and the kill switches work there too,
   - signs Chrome's framework inside out as Chrome signs its own (`chrome/installer/mac/signing/parts.py`): the
     helpers under the hardened runtime with library validation, except the renderer and GPU ones (Aperitif's too),
     which get `allow-jit` (`packages/ardiacore/scripts/signing`) instead; then the framework, then the app again with
     the entitlements the export gave it,
   - checks what an in-place update depends on: bundle id `com.ardia.browser`, executable `Ardia`, the
     designated requirement (our team), the keychain groups, Sparkle's feed and key and the usage strings in
     `Info.plist`; that every piece of code is Developer ID with a timestamp and no `get-task-allow`; and that the app
     is signed with `com.apple.developer.web-browser.public-key-credential` exactly when its provisioning profile
     grants it. Apple hasn't granted it yet; once it has, a `RELEASE_PROVISIONING_PROFILE` downloaded again carries it
     and the export signs with `Ardia-ICloudPasskeys.entitlements` on its own (the Xcode-managed export still needs
     `CODE_SIGN_ENTITLEMENTS` switched to that file),
   - launches the app once in the background (throwaway data dir), waits for uBlock's rulesets to be indexed,
     quits it and checks the signature again: the app must never write into its own bundle,
   - notarizes and staples the app and the DMG,
   - packages the DMG (lzma in 4 MB chunks, `udif-chunk-size=8192`, hdiutil's largest; `ARDIA_DMG_CHUNK=off` goes back
     to its 1 MB default) and the zip, and signs `appcast.xml` (`generate_appcast` names the feed after the app's
     `SUFeedURL`, so release.sh passes it `-o`) with the Sparkle key. It starts from the
     published appcast, so earlier versions and the other channel's items stay listed; a nightly's item gets
     `<sparkle:channel>nightly</sparkle:channel>`. The new item embeds the notes' headline and body
     (Markdown, shown in Sparkle's update dialog) and links the page as its full release notes
     (`sparkle:fullReleaseNotesLink`: "You're up to date" › Version History opens it in a tab),
     and lists the Sparkle deltas `appcast.sh` built from the earlier builds' zips ("Deltas" below),
   - copies `LICENSE*` and `NOTICE` into `Contents/Resources/Licenses` before signing, and checks they're there,
   - writes `release-notes.md` (the notes' body, then the standard Install and Source sections) and
     `provenance.txt` (the commit and the engine build it shipped).

   `scripts/release.sh <version> --rc` builds a candidate into `dist/<version>-rc/` from the working tree, as
   `<version>` with the next build number, notarized but never published: no notes file or clean tree needed (it
   lists the uncommitted files it included). Its preflight runs as `--mode candidate`: the version already being in
   the feed only warns, a feed it can't read gives an appcast that starts from nothing, and the rest still fails it.
4. Tag and publish (the Release workflow does this itself): `git tag v<version> && git push origin main v<version>`,
   then `.claude/skills/release/scripts/publish.sh <version>` (`--dry-run` prints what it would do). It merges the
   appcast onto the feed as published right now (`appcast.py merge`), creates the release (a stable one as latest, a
   nightly as a prerelease that's never latest) with the DMG, zip, deltas and appcast,
   and checks the feed lists the version on GitHub and on ardia.dev. A nightly also re-uploads the merged feed onto the
   latest stable release and `Ardia-Nightly.dmg` onto the `nightly` release. A new engine tree is published before the release
   by Engine CI (`.github/workflows/engine-ci.yml` on `main`, which publishes `engine-<key:12>` / `windows-engine-<key:12>`
   and opens an `engine-tables/*` PR for `packages/ardiacore/prebuilt-engines*.tsv` and `scripts/windows/engine/prebuilt.json`;
   or manually via `scripts/publish-engine.sh`), never packed by release.sh. Last,
   `update-tap.sh <version>` points the Homebrew tap's `ardia` or `ardia@nightly` cask
   (https://github.com/ardia-browser/homebrew-tap) at the new DMG: it sets `version` and `sha256` from GitHub's
   digest of the published DMG and pushes the tap (`PUBLISH_TAP=0` skips it). When the release also has
   `Ardia-<version>-x86_64.dmg` it writes the two-architecture cask (`arch intel: "-x86_64"`, `sha256 arm:`
   and `intel:`, a `#{arch}` DMG URL, no `depends_on arch:`), and without it the Apple Silicon one (`depends_on arch:
   :arm64`).
5. Deploy the site so `/release-notes` shows the new version (for a nightly too: the updated app opens its entry on its first launch):
   `pnpm -C apps/site run deploy` builds `apps/site` with `SITE_URL=https://ardia.dev` and ships it
   (`infra/site/hexclave.deploy.ts`). For a stable, run `.claude/skills/release/scripts/site-version.mjs <version>`
   first so the download buttons and the README point at the new DMG. A stable with an Intel build gets its
   `Ardia-<version>-x86_64.dmg` from the Release workflow's `intel-publish` job. Run
   `site-version.mjs` once that job has finished, or again if it ran earlier, or the Intel download stays on the
   previous version. The owner has authorized releases to go all the way
   through, so an agent cutting a release deploys too; a site deploy outside a release needs the owner's OK.

Before publishing, `.claude/skills/release/scripts/gpui-smoke.sh dist/<version> <version>` must pass.
CI splits the checks across `gpui-smoke` and `gpui-update-smoke`. The `release` skill runs the whole flow.
The script checks the update against the newest published build of the release's channel. It verifies the
appcast item's channel, the identity Sparkle, the keychain and TCC compare (bundle id, feed, key, the previous build's
designated requirement, every entitlement, a higher build number), the published zip's EdDSA signature, Sparkle
actually updating a copy of the previous build (`update-test.sh`), the delta or the whole zip (`delta-test.sh`) and the
previous build's data opening in the new one (`carryover.sh --gpui` or `--gpui-update`). By hand, check the build the way the script can't: launch
`dist/<version>/export/Ardia.app` with `ARDIA_BACKGROUND=1`, a throwaway `ARDIA_DATA_DIR` and
`ARDIA_REMOTE_DEBUGGING_PORT`, and load a page over CDP. Afterwards `codesign --verify --deep --strict` must still
pass on it.

To check the after-update tab too: in that data dir, set `lastVersion` in `release-notes.json` to the
previous version (`{"version":1,"lastVersion":"<previous>","pending":null}`) and relaunch with
`ARDIA_INSTANCE=releaseNotes` added (test instances skip the tab without it). `curl localhost:<port>/json` must
list one `…/release-notes#<version>` page; a second launch opens none.

## Linux package

The Linux package ships on the same GitHub release. The Release workflow's `linux` job builds it with
`scripts/linux/release.sh <version> --engine exact`, and `publish.sh` attaches the assets when it creates the release:

- `Ardia-<version>-linux-x64.tar.xz` and its `.sha256`: the browser, with `lib/ardia/VERSION` and the bundled CLI.
- `ardia-cli-<version>-linux-x64.tar.gz` and its `.sha256`: the pinned `ardia` command (its own version inside), named
  for this release as the Linux package bundles it.
- `Ardia-<version>-linux-x64.deb` and `Ardia-<version>-linux-x64.AppImage`, each with its `.sha256`: the same build
  as a Debian package (setuid sandbox helper, polkit policy, AppArmor profile, computed `Depends`) and as an AppImage.
  The `.deb` is installed and purged in Debian 13 and Ubuntu 24.04 containers first; one that fails is left out and
  the rest ships ([linux-ci.md](../../scripts/linux/linux-ci.md) › Linux releases).
- `Ardia-<version>-linux-x64.rpm` and its `.sha256`: the same build as an RPM package for dnf and zypper (setuid
  sandbox helper, polkit policy without the self-update action, AppArmor profile, `Requires` from rpm's generator,
  `/etc/yum.repos.d/ardia.repo` and `/etc/zypp/repos.d/ardia.repo`), installed, upgraded and removed in Fedora 43,
  AlmaLinux 9 and openSUSE Tumbleweed containers first, then signed by the `linux-rpm-sign` job
  (`LINUX_RPM_GPG_PRIVATE_KEY`); one that fails to build, fails the smoke gate, fails to install or isn't signed is left
  out and the rest ships.
- On a stable release, `ardia-rpm-repodata-repomd.xml`, its `.asc` and the `ardia-rpm-repodata-<hash>-*.xml.gz` it
  lists: the signed dnf and zypper repository of that `.rpm`, which `https://ardia.dev/rpm/stable/` redirects to
  through `releases/latest`. A stable without a signed `.rpm` gets the previous stable's copied over, so installs keep
  that release on offer.
- `Ardia-<version>-linux-x64.flatpak` and its `.sha256`: the single-file Flatpak bundle of `dev.ardia.Ardia`, built
  from that tarball on Flathub's runtime and Chromium base app and installed and run in Ubuntu 24.04 and Fedora 43
  containers first; one that fails to build or install is left out. `scripts/linux/linux_formats.py flathub
  --version <version> --sha256 <tarball sha256> --out <folder>` writes the manifest that points Flathub at the
  published tarball; once Ardia is on Flathub, Flathub's bot opens the update pull request for each stable release
  itself (`scripts/linux/flathub.md`).
- `ardia-bin-<version>.src.tar.gz` and its `.sha256`: the Arch PKGBUILD and `.SRCINFO` pinned to that tarball, for
  `makepkg -si` without the AUR.

How users install each one: [linux-port.md](../../scripts/linux/linux-port.md#installing-on-linux).

After a stable release, the workflow's `aur` job moves the AUR package `ardia-bin` to the new tarball when the
`AUR_SSH_PRIVATE_KEY` secret is set ([linux-ci.md](../../scripts/linux/linux-ci.md) › The AUR). Nightlies never go to the AUR. The
one-time setup:

1. Make an account on aur.archlinux.org for the project.
2. Make a key for it and add the public half under My Account › SSH Public Key:
   `ssh-keygen -t ed25519 -N '' -C ardia-bin -f aur_ed25519`.
3. Store the private half as the repository secret, then delete both files:
   `gh secret set AUR_SSH_PRIVATE_KEY -R ardia-browser/ardia < aur_ed25519`.
4. Optionally set the commit author: `gh variable set AUR_GIT_NAME -R ardia-browser/ardia --body "<name>"` and the
   same for `AUR_GIT_EMAIL`.

The first stable release after that creates `ardia-bin` on the AUR. To create it sooner, run
`scripts/linux/arch/publish-aur.sh <the latest stable> --package <its tarball>` with `AUR_SSH_KEY_FILE` set to the key.

The script refuses what `release.sh` refuses: a missing notes file or one whose frontmatter doesn't read, a
`version.env`'s `ARDIA_VERSION` other than `<version>`, and uncommitted changes in its release inputs (`version.env`, `crates`, `third_party/gpui`, `Cargo.toml`, `Cargo.lock`, `packages/core-rs`, `engine`, `scripts/linux`, `apps/cli/install.sh`, `apps/browser/official-plugins.json`, `scripts/release/official-plugins.py`). It uses the exact Linux engine for HEAD's Linux engine key
(`engine/engine-key.sh --platform linux`), published by Engine CI in `ardia-browser/ardia` and pinned in
`packages/ardiacore/prebuilt-engines-linux.tsv` (`prebuilt-engines-linux-arm64.tsv` for arm64). Without one the `linux`
job fails and the macOS release ships alone; wait for Engine CI on `main` to publish the engine and merge its
`engine-tables/*` PR (or, to add Linux after the fact, run `scripts/linux/release.sh <version>` on a Linux machine at
the release commit and the `gh release upload` command it prints). A nightly and a stable go the same way.
See [linux-ci.md](../../scripts/linux/linux-ci.md) › Linux releases.

## CI releases

`.github/workflows/release.yml` is the release pipeline, run by hand only (Actions › Release › Run workflow, or
`gh workflow run release.yml -f version=<version> -f dry_run=false`). It
releases the commit it runs on, so first commit and push the version bump, plugin history and notes (steps 1–3), and confirm
Engine CI has published the engine and merged its `engine-tables/*` PR if `engine/` changed (below).

- **preflight**, on Ubuntu in a few seconds, runs `scripts/release/preflight.mjs` (above) and checks that `v<version>`
  isn't out yet. A real run fails on any of it. A dry run fails on all of it too, except a nightly that's already
  released, listed in the feed at the checkout's build and still the newest build, which only warns, since
  `publish.sh --dry-run` accepts that one and refuses an already released stable. The tag check follows the same rule:
  a published `v<version>` only warns in a dry run when the preflight confirmed exactly that (`already_released=nightly-newest`
  in its `--values-out`); with a feed that answers 404, or for anything else, it fails. A stable must also be above the
  latest stable release's tag (`gh release view`), which catches the order `publish.sh` checks even when there's no feed. Both lookups tell GitHub's "release not
  found" from a failed request, and a failed one stops the job instead of passing for "not published". So a dry run on a commit catches
  whatever would stop the real run on it.
- **checks** reuses the Ubuntu checks only when a successful main push of the exact dispatched commit ran
  typecheck and all three repository shards successfully. Missing coverage or an API error runs the full suite.
  **checks-macos** still runs sync and root tests in parallel. The GPUI workflow alone doesn't prove those ran.
- **build** and **intel-build** compile in parallel without signing credentials. Both upload the ad hoc
  archive and provenance with compression disabled. Main and alternate builds use separate Cargo caches.
- **port-sign** and **intel-port-sign** always sign on fresh runners, including for the dispatched main commit.
  These jobs never restore build caches, run Cargo or install project dependencies. They read the GPUI port
  commit as data. Each unpacks its archive outside the checkout with `.github/release/unpack-build.py`, which
  checks member types, paths, symlinks, bundle ID, executable and version. The workflow checks the port stamp, provenance,
  architecture and checkout before importing the certificate and profile with `signing.sh codesign`.
  `release.sh --phase codesign` verifies the engine against the published archive, signs, verifies the export and
  packs its dSYMs and UUIDs. The signed app in `notarize.zip` and the sidecars travel together in
  `signed-arm64` or `signed-x86_64`. Every identity import has an inline `always()` cleanup of the temporary
  keychain and files. The release identity is gone before upload. The smoke runners never receive it.
- **sign** and **intel-sign** check the signed bundle on fresh runners and run `release.sh --phase package`
  with the SHA-256 pinned Sparkle SDK. Both signing phases use dry-run preflight for candidates and allow a
  missing feed only on HTTP 404. Only dry runs may omit notary credentials, and those runs cannot be promoted.
  Apple [issues nested tickets](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow).
  Stapling a finished disk image cannot add a ticket to the app already inside it. Both jobs notarize and staple
  the app before packaging it. Intel builds its DMG alongside Sparkle updates on the same runner.
- **sign** has 150 minutes for the arm64 app and Sparkle updates. It sets `RELEASE_SKIP_DMG=1` and uploads
  `release-zip` and `release`. **dmg** and **gpui-update-smoke** then run in parallel. The **dmg** job has its
  own 45 minutes to unpack the stapled ZIP, build, sign and notarize the image with `--phase dmg`, verify it
  and upload `release-dmg`. It receives Developer ID and notary credentials. Only `sign` and `intel-sign`
  receive the Sparkle key.
  `check-packages.sh` verifies layout and validates tickets on the image and both extracted apps for notarized
  builds. `check-sparkle.sh` verifies lengths and EdDSA signatures against the app's public key for the ZIP and
  every listed delta, and refuses extra deltas.
- **gpui-smoke** runs the launch check, UX invariants and data carry-over against the signed copy while the
  package jobs run. **intel-launch** checks the Intel build under Rosetta or verifies its slice when unavailable.
  **gpui-update-smoke** tests the final ZIP, appcast and actual delta or full update. Both arm64 smokes gate
  publication. Promotion reuses the completed candidate's artifacts and checks their provenance.
- **publish** waits for the arm64 DMG, both smoke tests and checks, or a verified promotion. It tags the
  commit and runs `publish.sh` independently of Intel. **intel-publish** runs after **publish** and successful
  **intel-sign** and **intel-launch**, or after **publish** promotes a run with `intel-release`. The two jobs
  share the feed lock. An invalid Intel artifact fails dry-run validation. A failed Intel upload leaves the
  Apple Silicon release live. Before creating anything, `publish.sh` refuses a build that isn't
  above every other build in the merged feed, and a stable whose version isn't above the
  latest stable release, so a stale build never moves `latest` backward (locally too). Local and CI publishes share one
  lock, the branch `release-lock` (created atomically through GitHub's API, its commit message naming the holder and
  the time): `publish.sh` takes it before it reads the latest release and the feeds and gives it back on exit, so two
  publishes can't build on the same snapshot. A second publish meanwhile stops, naming the holder; a lock older than
  2 h (a publish that died) is broken only with `--break-lock`, and only when its holder and time can be read. Taking
  it creates the branch through a push that must find no branch there; breaking and releasing it are pushes that only
  succeed while the branch is still the commit they expect (`--force-with-lease`, checked by GitHub), so nobody can
  remove a lock someone else holds. Dry runs take it too, and write nothing else; `PUBLISH_LOCK` renames it for dry
  runs only. The staged-rollout step that opens a release to everyone (`rollout-everyone.sh`, in the release skill)
  takes the same lock. The Homebrew tap needs a token that can push
  to `ardia-browser/homebrew-tap` (`HOMEBREW_TAP_TOKEN`); without it, run `update-tap.sh <version>` here afterwards.
  The merge always starts from the live feed: when the latest stable release lists `appcast.xml` but it won't
  download (3 tries), `publish.sh` stops instead of merging onto the sign job's older copy, which would drop what
  shipped since. When the latest stable release has no usable `appcast.xml` (missing, or one that isn't a whole Sparkle
  appcast with items, by preflight's `feedFacts` through `scripts/release/feed-check.mjs`), a real publish stops too, unless
  `PUBLISH_NEW_FEED=1` says this release starts the feed; a dry run only notes it.

### Feed recovery

When `publish.sh` stops because the latest stable release has no usable `appcast.xml` (a nightly's `--clobber` re-upload
that deleted the old file and then failed, or an asset removed by hand), put the last good feed back and re-run the
publish (in CI, re-run the Release workflow's failed jobs):

```bash
gh run download <id of the last Release run that published> -R ardia-browser/ardia -n release -D /tmp/feed
gh release upload "$(gh release view -R ardia-browser/ardia --json tagName -q .tagName)" -R ardia-browser/ardia --clobber /tmp/feed/appcast.xml
```

The sign job's `appcast.xml` in that run's `release` artifact (kept 14 days) is the live feed of that moment plus its
release; when it's gone, take the latest stable release's own `appcast.xml` from the release before it
(`gh release download <tag> -p appcast.xml`) and accept that nightlies since then drop out of the feed until the next
publish. `PUBLISH_NEW_FEED=1` with a local `publish.sh` is only for a genuinely new feed (the first release on a new
repo), never to get past a lost one: it publishes a feed without any earlier release. A dry run only notes a missing
feed, so it can pass while the real run would stop.

### Deltas

`appcast.sh` reads the published appcast for the newest earlier zips (`appcast.py delta-bases`, 3 by default;
`APPCAST_DELTAS` changes it, the repository variable of the same name in CI, and 0 turns deltas off with a warning). A
stable builds deltas from earlier stables only, since stable copies only ever run a stable; a nightly from the newest
releases of either channel, since nightly copies run both. It downloads each from its GitHub release within one time
budget (`APPCAST_DELTA_FETCH_SECONDS`, 30 min: up to 3 attempts per zip, each given only what's left of it and started
only with at least `APPCAST_DELTA_FETCH_MIN_SECONDS` (30, 1 or more) left; a failed attempt pauses
`APPCAST_DELTA_FETCH_PAUSE_SECONDS` (5) before the next only while at least the minimum plus the pause remain; all three
are whole decimal seconds, at most a day), each into
its own folder, and keeps it only if its length matches the appcast's and the appcast's EdDSA signature (strict base64
of 64 bytes, or the zip is skipped unread) verifies with the exported app's own `SUPublicEDKey` (`ed25519.swift`). A zip
named like the new one, or one already staged, is skipped; without the app's key nothing is downloaded. It then builds
the deltas side by side with Sparkle's `BinaryDelta` (`scripts/release/sparkle-delta.sh`, one per earlier zip, in the
format that zip's own Sparkle reads, each applied to a scratch copy to prove it rebuilds the new app), printing a line
as each starts and ends: `APPCAST_DELTA_JOBS` at a time (default half the cores, at most one per 6 GB of memory, since
each takes about 3.5 GB). A delta that doesn't build or apply drops only its build, with a warning. A delta between
the React Native and the GPUI app (the bundle's `ArdiaMacApp` key) is built like any other, since it is still about a
fifth of the zip; `APPCAST_CROSS_APP_DELTAS=skip` (a repository variable in CI) leaves those out. Without `BinaryDelta`
beside `generate_appcast`, `generate_appcast` builds them itself, one after another. It runs
`generate_appcast --versions <new build> --maximum-deltas <kept>` on them with the new zip, which then only signs the
deltas already there; `--versions` keeps it from treating an earlier build that declares another minimum macOS as the
head of its own branch and building deltas to it that nothing ships. It runs under its own `HOME` cleared each run (a stale `.delta..ignore` in
`~/Library/Caches/Sparkle_generate_appcast` would suppress a delta), keeps only the new item (`appcast.py only`) and
merges it onto the published feed (`appcast.py merge`), so earlier items keep their own URLs. Each delta must sit
under `v<version>`'s release, be signed, verify with `sign_update --verify`, match its length and be smaller than the
zip.

Missing deltas never stop a release; they warn. When `generate_appcast` fails with the earlier zips, or lists a delta
that isn't signed, doesn't verify with the app's key or isn't right, `appcast.sh` warns and builds the appcast again
from the new zip alone; only that build failing stops the release (and `check-sparkle.sh`'s check of the zip's own
signature). That covers earlier zips that wouldn't download, didn't match the
appcast or ran out of time, no earlier release to build from (a note), and earlier zips that were there but
`generate_appcast` made no delta from (a warning on a stable as on a nightly: check the sign job's log, since every
update then downloads the whole zip). The run's summary says how many deltas shipped and from which builds.

Sparkle picks the delta whose `sparkle:deltaFrom` is the running build and falls back to the full zip if the delta
doesn't apply (an app bundle changed on disk), so a delta never blocks an update. Delta URLs are absolute GitHub
release URLs; `ardia.dev/appcast.xml` only redirects to the feed, and `AppUpdater`'s feed override changes the feed URL
alone. `appcast.py retarget` (the update test's local feed) drops the deltas, since the retagged test apps can't match
them.

`dry_run` (on by default) builds a release candidate (`release.sh --rc`, after a preflight as strict as a real run's
but for "already released"),
signed and notarized like a release, and runs `publish.sh --dry-run`: nothing is tagged or published. The site's `VERSION`, the landing page and the stable perf gate stay local (the release skill); the
site redeploys by itself when the notes are pushed (`.github/workflows/deploy.yml`).

Secrets (repository secrets, these names):

| Secret | What |
|---|---|
| `MACOS_CERTIFICATE_P12` | base64 of a .p12 with the Developer ID Application certificate and its key |
| `MACOS_CERTIFICATE_PASSWORD` | that .p12's password |
| `MACOS_PROVISIONING_PROFILE` | base64 of the Developer ID provisioning profile for `com.ardia.browser` (the keychain groups need it) |
| `NOTARY_KEY_P8` | base64 of the App Store Connect API key `AuthKey_<id>.p8` |
| `NOTARY_KEY_ID`, `NOTARY_ISSUER` | that key's id and issuer id |
| `ASC_APP_MANAGER_KEY_P8`, `ASC_APP_MANAGER_KEY_ID`, `ASC_APP_MANAGER_ISSUER` | iOS Release's `app-store` mode only: base64 of a second App Store Connect API key with the App Manager role, its id and issuer id (`apps/phone/ARCHITECTURE.md` › The App Store) |
| `SPARKLE_ED_PRIVATE_KEY` | the file `generate_keys -x` writes (as is) |
| `HOMEBREW_TAP_TOKEN` (optional) | a token that can push to `ardia-browser/homebrew-tap` |

A dry run without the notary secrets builds unnotarized; the others are required. `release.sh` reads the same
material from `RELEASE_PROVISIONING_PROFILE`, `SPARKLE_KEY_FILE` and `NOTARY_KEY`/`NOTARY_KEY_ID`/`NOTARY_ISSUER`, so
it can run that way here too; without the first and last it falls back to Xcode's export and the notary profile, but
the Sparkle key always comes from `SPARKLE_KEY_FILE`. Without
`--phase` it runs end to end. CI splits `--phase sign` into `--phase codesign` and `--phase package` so the launch
checks can run independently. On arm64, `--phase dmg` builds the image from the app extracted from the stapled ZIP.

### Engines

The app links a prebuilt Chromium Framework built and published by Blacksmith Engine CI
(`.github/workflows/engine-ci.yml`, `.agents/guides/engine.md`). On `main`, Engine CI builds all six desktop targets
(`mac-arm64`, `mac-x64`, `linux-x64`, `linux-arm64`, `win-x64`, `win-arm64`), publishes stripped, unpruned engine
archives with Helium source and symbols to `engine-<key:12>` (and Windows archives to `windows-engine-<key:12>`, never
latest, so the feed and download links never move to them), and opens an `engine-tables/*` PR adding the rows to
`packages/ardiacore/prebuilt-engines*.tsv` and `scripts/windows/engine/prebuilt.json`. Merge that PR before cutting a
release. Each platform uses its own engine key (`engine/engine-key.sh --platform macos|linux|win`), so a Linux-only
engine change needs no new Mac engine. A row may carry a fourth field, the key its engine was published under (its
archive is `ArdiaCore-<that key:12>.tar.xz`): such rows map engines published before the per-platform keys to the new
key of the commit they were built from. A release whose platform key has no engine row fails its build at once. Engine
CI invokes `scripts/publish-engine.sh` on macOS (which can still be run manually with `AC_CHROMIUM_BUILD` if a
contributor builds locally).

The same script uploads the engine's symbols: `ArdiaCore-<tree:12>-symbols.tar.xz`, the dSYMs the official build writes
beside the framework in `out/Release_GN_arm64` (`Chromium Framework.dSYM` and the helpers'; function names only, as
`symbol_level=0` builds no line tables), and `ArdiaCore-<tree:12>-uuids.txt`, a `<uuid> <arch> <DWARF file>` row per
image. It copies them with the framework under the chromium lock and refuses a framework whose own dSYM doesn't carry its
UUID. After its upload it runs `scripts/lib/engine-symbols-published.sh` on the release and the packed framework: the
release must carry both files, non-empty, the uuids file must name a DWARF file for each of the framework's UUIDs, and
that file in the archive must be a dSYM with that UUID and the build's full symbol table (over 100,000 names; the
stripped framework has a few thousand); otherwise it stops before the table line is written. The Release
workflow runs the same check on the engine `fetch-engine.sh` picked (its `engine-match` `version=`) before it builds,
so no app ships an engine whose crashes can't be named, as 0.2.45, 0.2.46 and the early 0.2.47 nightlies did (#2371).
The framework itself is already stripped, so strip-engine.sh's copies in `symbols/` name almost nothing. A crash's
"Chromium Framework + 0x2e2334" is named with `scripts/symbolicate-crash.sh <Chromium Framework UUID> 0x2e2334 …`: it
finds the engine release whose rows hold that UUID, downloads that dSYM into `dist/engine-symbols` and runs
`atos -arch arm64 -offset` on the offsets. `-offset` reads each one as relative to the image's `__TEXT` segment, which is
what a crash's `+ 0x…` is: `-l 0x0` only works for an image whose `__TEXT` starts at 0 (Chromium Framework, a dylib)
and leaves every frame of Ardia, an executable whose `__TEXT` starts at `0x100000000`, unnamed.

The app's own frames work the same way: a crash's "Ardia + 0x18828" is named with `scripts/symbolicate-crash.sh <Ardia
image UUID> 0x18828 …`, the UUID being the one the crash's `crash_images` lists for Ardia. The script searches the app
releases (`v<version>`, nightlies included) as well as the `engine-*` ones, newest first, and `--tag v<version>` goes
straight to one. `release.sh` packs `Ardia.app.dSYM` from the archive's `dSYMs` through `scripts/lib/pack-symbols.sh
--app` after `verify.sh`, and refuses an app whose executable's UUID no dSYM in the archive carries. `publish.sh`
uploads the two files and refuses a `dist` that lacks either one, dry runs included. A local release always has them. In
CI the build job's `build.tar` carries the whole `Ardia.xcarchive`, dSYMs included, `unpack-build.py` keeps them, the
codesign phase packs the pair, the sign job checks both exist and lists them in `release`, and the publish job checks them again
after the download, before it tags; `scripts/symbolicate-crash.test.mjs` fails if that chain loses them. Releases from
before the app's symbols were uploaded have none: the build artifact that held their archive has expired. Their
`Ardia + 0x…` frames can still be named from the shipped binary with `scripts/symbols/name-stripped-build.mjs`
(`.agents/guides/symbolication.md`). The dashboard names every published frame by itself through `scripts/symbolicate-frames.mjs`.

Engines published before the symbols were uploaded have none (Engine CI now uploads symbols automatically with every
engine build). To backfill an older engine from an optional local Chromium tree (`AC_CHROMIUM_BUILD`), rebuild its
engine key; if the framework comes back with the published UUID, copy the framework and its dSYMs out of `out/` under
the lock and upload the pair under the exact names `symbolicate-crash.sh` downloads (`key` is the release tag without
`engine-`):

```sh
key=<tree:12> dir="dist/engine-$key-backfill" release_out="${AC_CHROMIUM_BUILD:?}/chromium_git/chromium/src/out/Release_GN_arm64"
mkdir -p "$dir/dsyms"
scripts/agent/locked chromium -- bash -c 'cp -cR "$1/Chromium Framework.framework" "$2/" && cp -cR "$1"/*.dSYM "$2/dsyms/"' copy "$release_out" "$dir"
scripts/lib/pack-symbols.sh "$dir/Chromium Framework.framework" "$dir/dsyms" "$dir/ArdiaCore-$key-symbols.tar.xz" "$dir/ArdiaCore-$key-uuids.txt"
gh release upload "engine-$key" -R ardia-browser/ardia --clobber "$dir/ArdiaCore-$key-symbols.tar.xz" "$dir/ArdiaCore-$key-uuids.txt"
```

## The engine switch (0.2.21 → 0.2.22)

0.2.22 is the first release on ArdiaCore; 0.2.21 and earlier ran on CEF. It's the same app to macOS and Sparkle (bundle
id, executable, Developer ID team, designated requirement, feed and key), so Sparkle updates a CEF copy in place and
macOS keeps its permissions, keychain items and passkeys.

Nothing is migrated. A release build without `ARDIA_DATA_DIR` opens the CEF build's data where it is
(the React Native app's `InstalledDataDirectory`; the GPUI app keeps the same folder): Chrome's user data dir
`~/Library/Application Support/com.ardia.browser/Chromium` (profiles `Default` and `Profile <id>`), with the app's
own documents (session, settings) in the folder above. Both engines are Chromium 154.0.8037.58, so every store keeps its
format, and both read the same "Ardia Safe Storage" keychain item, which trusts the app by its designated
requirement. Only Developer ID builds use the login keychain; test instances (`ARDIA_DATA_DIR` or
`ARDIA_BACKGROUND`) and ad hoc builds use Chrome's mock keychain. `carryover.sh` checks it: the previous build makes
two profiles with tabs, persistent and session cookies, localStorage, saved passwords, bookmarks, history, an address,
a site permission, a zoom level and an unpacked extension, and the new build, started without `ARDIA_DATA_DIR`,
must find and read all of it. Saved passwords are shown only after macOS re-authentication, which a hidden instance
grants only as the `ARDIA_TEST` `reauth=granted` fake, and that counts only in a test instance (a scratch
`ARDIA_DATA_DIR`), so the new build reveals them in a second launch on the same folder named as `ARDIA_DATA_DIR`. Both run as test copies (bundle id `com.ardia.browser.carryover`, signed ad hoc) in
a fake home (`HOME` and `CFFIXED_USER_HOME`), so the real app's data, defaults and keychain are never touched.
`carryover.sh <previous app> <new app> --back` (not part of `gpui-smoke.sh`) checks going back on the same setup: the previous build,
then the new one adding a second session, then the previous one again must show both sessions' data without crashing
or resetting the profile. 0.2.21 → 0.2.22 → 0.2.21 keeps everything but session cookies, which 0.2.21 drops at every
launch anyway.

`update-test.sh` runs Sparkle itself: the previous build's `Sparkle.framework` (through `sparkle-host.swift`) reads a
local feed made of the release appcast's own item, downloads the zip, checks its EdDSA signature, extracts it and runs
Sparkle's installer, which swaps a scratch copy of the previous build for the new one, silently and without
relaunching it. The copies get a test bundle id and a throwaway key, so neither the real defaults nor the release key
are involved; the real identity and signature are what `gpui-smoke.sh`'s identity checks compare.

The framework and its helpers keep Chrome's names (`Chromium Framework`, `Chromium Helper (Renderer)`): they are
compiled in from the branding file, so renaming them is a full engine rebuild. Their bundle ids and team are ours,
and the keychain and most macOS permissions belong to the app itself, so only Activity Monitor shows the names. The
Alerts helpers are the exception: macOS names them in the notification permission prompt, so `build-gpui-macos.sh`
sets their `CFBundleName` and `CFBundleDisplayName` to the app's before signing and `verify.sh` checks it. Their
icon is Ardia's (the Alerts helpers' shows on every notification): `engine/chromium` replaces Chromium's logo.

## The rename (0.2.32 → 0.2.33)

Netnyahoo became Ardia. 0.2.32 and earlier are `com.netnyahoo.browser`, executable `Netnyahoo`, polling
`https://netnyahoo.com/appcast.xml`; 0.2.33 is `com.ardia.browser`, `Ardia` and `https://ardia.dev/appcast.xml`. What
Sparkle still needs stays: the EdDSA key, the Developer ID team and certificate, and a higher build number. Until
0.2.49 the update zip's top folder was `Netnyahoo.app`; from 0.2.50-nightly.1 it is `Ardia.app`, its deltas are
`Ardia<build>-<base>.delta` and the appcast's channel is titled Ardia (`appcast.py` sets it). Sparkle installs it over an
install of either name and keeps that name: it takes the archive's app by the installed file name, its CFBundleName, or
as the archive's only app (checked with 0.2.49's Sparkle over a `Netnyahoo.app` whose CFBundleName is Netnyahoo too);
`gpui-smoke.sh` runs `update-test.sh` over a scratch install of each name (the React Native `smoke.sh` did too). At its first
launch an old install renames itself to `Ardia.app` and moves its data, keychain items and settings across
(`packages/sync/ios/Core/LegacyMigration.swift`, the only Swift file that spells the old names). A Dock tile pinned under the old name is pointed at Ardia.app in place (or dropped when Ardia is pinned too) and the Dock restarted, once, by the installed copy only (`LegacyDockTile.swift` beside it; 0.2.35). The React Native
`smoke.sh` (now on `release/legacy-desktop`) checked both feeds lead to the same appcast and the designated
requirement holds under the new id; `update-test.sh` keeps the
bundle ids apart; `carryover.mjs` drives the old build in its own names. netnyahoo.com stays attached to the site for
good (`infra/site/hexclave.deploy.ts`).

## The GPUI app as the Mac app

The Mac app is the GPUI app (`crates/ardia-app`, built by `scripts/build-gpui-macos.sh`) on both channels: nightlies
since 0.2.50-nightly.1, and stable from 0.2.51, gated by `scripts/benchmarks/desktop/stable-gate.sh` against the
previous stable (the `release` skill, step 4b). To macOS and Sparkle it is the same app the React Native releases were: `com.ardia.browser`, executable `Ardia`, the same Developer ID team,
designated requirement, provisioning profile, entitlements, feed and EdDSA key, and a higher build number. So Sparkle
updates a React Native copy in place, and macOS keeps its permissions, keychain items and passkeys.

**Cutting one.** Dispatch the Release workflow with the version (a nightly, `<next stable>-nightly.<n>`, or a stable,
`<major>.<minor>.<patch>`, with its notes and `version.env` bumped) and `dry_run`. `gpui_ref` defaults to the dispatched commit. The preflight
requires a successful full GPUI run from a push to main or a release tag, with all crate tests, Clippy, formatting,
the schema, the bundle and platform harnesses. `gpui.yml` skips main pushes that touch none of its paths (a release
notes or `version.env` bump), so for those the preflight takes the run of the newest main commit before it whose
GPUI sources are the same. A failed or unfinished check on the commit blocks the release.
Use the same tested commit for the dry run and release. Locally, run `scripts/release.sh <version>` with
`RELEASE_PROVISIONING_PROFILE` set.

**What changes in the pipeline.** Only the build phase: `scripts/release/gpui-archive.sh` builds the port with
`build-gpui-macos.sh --release` against the prebuilt engine of the *port's* engine key (with `ARDIA_RELEASE_VERSION`
set, so `--version`, diagnostics and plugin compatibility report the release version), and lays the result out as
an `Ardia.xcarchive`, the layout the sign phase takes. It renames the executable to `Ardia`, adds Sparkle 2.9.6 (pinned SHA-256), stamps the version, build, channel, `ArdiaMacApp=gpui` and
`ArdiaGpuiCommit`, and copies the update and app keys (`SUFeedURL`, `SUPublicEDKey`, the `SU*` defaults,
`ACReleaseNotesURL`, the feedback keys, the calendar usage string, `CFBundleLocalizations`) from
`crates/ardia-app/resources/release/Info.plist`. It writes `dSYMs/Ardia.app.dSYM` (cargo's packed debug info, renamed) and
checks its UUID against the executable. It refuses:

- a port whose compiled-in `official-plugins.json` isn't this release's pin;
- entitlements the release isn't signed with (`crates/ardia-app/resources/release/Ardia.entitlements`; the main
  executable has no `allow-jit`; the renderer and GPU helpers carry their own);
- a bundler without the flags it uses;
- an engine whose Chromium version isn't the port's `env.sh`.

Both apps' releases also refuse an engine **older than the Chromium the newest published release actually shipped**:
`scripts/release/shipped-engine.py` reads the Chromium Framework's `Info.plist` out of that release's update zip with
range requests (a few hundred KB), so a GPUI nightly built from another tree, and the React Native release after it,
are both held to what people run (`RELEASE_ENGINE_FLOOR` overrides it offline). Opening people's profiles in an
older Chromium downgrades them.

The sign phase reads `ArdiaMacApp` from the archive and checks the build against the port commit preflight pinned
(`GPUI_PORT_SHA`, fetched into the release checkout). It reads that commit as data and never runs its code, since
the release keys are on the runner by then: the engine key is the release checkout's own `engine/engine-key.sh`
keying that commit, not the artifact's word, and must equal the one `provenance.txt` names; the framework's version
must be a Chromium version (four numbers) and the one `engine/patches/build/env.sh` names at that commit; and the
engine table is that commit's (`git show`; a candidate doesn't skip it). `scripts/release/engine-checks.sh` holds these
checks. `verify.sh` skips the dock tile plug-in the GPUI app doesn't
have and checks the feed and key match the React Native app's. Notarization, packaging, the appcast and deltas, the
launch check and publishing are the React Native path unchanged, and the GitHub notes' Source section names the port
commit. The workflow's two smoke jobs (bash with `pipefail`; an Apple Development certificate of the team (the
`SMOKE_CERTIFICATE_P12` and `SMOKE_CERTIFICATE_PASSWORD` secrets, through `signing.sh identity`, which refuses a
Developer ID one because the smoke runs the candidate while that keychain is unlocked) sign their test copies. Without
those secrets the copies are signed ad hoc (`SMOKE_ADHOC_FALLBACK`): Sparkle's update and the carry-overs still run, with
the EdDSA signature as Sparkle's only check, and only the real-keychain carry-over, which needs a team-signed copy, is
skipped; the pinned Sparkle release is its SDK) runs
`.claude/skills/release/scripts/gpui-smoke.sh` on the signed zip for **every** release, and publish waits for it.
A GPUI release is compared with the newest published build of its own channel (the build those users run): a nightly
with the newest nightly, a stable with the newest stable. A React Native release is compared with the newest nightly.
`GPUI_SMOKE_PLAN=1` prints which build each check would run on without running them.

- **A GPUI release:** it keeps that build's bundle id, feed, key, designated requirement and every entitlement
  (passkeys and keychain groups included), with a higher build, and its appcast item is on its own channel (none for a
  stable). `update-test.sh` has that build's own Sparkle update a copy of it; `delta-test.sh` (CI only, since it runs
  under the real bundle id) has an untouched copy install it from the delta the release built, and when the release
  built none from that build (a React Native to GPUI delta left out by `APPCAST_CROSS_APP_DELTAS=skip`, or one that
  didn't apply) it says so and the update serves the whole zip. `carryover.sh --gpui`: a React Native build (the build
  it replaces, else the newest React Native stable the feed still offers, told apart by each stable's Info.plist read with range
  requests (`shipped-engine.py --app-kind`): 0.2.50 for the
  first GPUI stable, 0.2.51, and for every release after it while the feed lists 0.2.50, whose users can skip 0.2.51;
  a stable also has that build's Sparkle update a copy of it) makes two profiles of data with a pinned tab; the GPUI app, started without
  `ARDIA_DATA_DIR`, keeps its backup, restores and loads the active tab, keeps the pin, opens a new tab with its own
  cookie and localStorage (`gpui-carryover.mjs`); then the React Native build reads every item back through its
  engine, the GPUI-era tab, cookie and localStorage included. `signed-carryover.sh` (CI only, since it makes a
  throwaway keychain the default) repeats it on the real keychain: both apps re-signed with the Developer ID identity
  under one test bundle id and started as installed copies, the React Native app creates the Ardia Safe Storage item
  and stores a cookie under it, and the GPUI app must decrypt it and send it back to the local server. Once the build it
  replaces and the newest stable are both the GPUI app, `carryover.sh --gpui-update` runs too: that build starts on a two-tab session and saves a persistent and a session cookie and
  localStorage in its active tab; this one restores that tab, reads them and adds its own; that build again restores
  it and reads everything back, each keeping both tabs in `session.json` and the persistent cookies in the engine
  profile (`gpui-update-carryover.mjs`, the same fake home and test bundle id), and neither crashes.
- **A React Native release while the newest nightly is the GPUI app (the way back):** the same identity checks the
  other way, the GPUI app's Sparkle updates a copy to it, and data it made, used in the GPUI app, reads back in it.
- **Neither:** nothing to check.

**The data.** Nothing is converted. The GPUI app reads the React Native formats (`session.json` v11, the sync store,
`plugins.json`, `live.json`, telemetry, the `Chromium` profiles) and, built as `com.ardia.browser`, opens them where
they are, `~/Library/Application Support/com.ardia.browser` (a dev build keeps `Ardia GPUI`; `--data-dir` naming the
installed folder is the installed run, with the real keychain). The React Native app locks nothing of its own: the
engine's process singleton (`Chromium/SingletonLock`) is the only lock, so the GPUI app uses the same one and writes
nothing into the engine folder (a stray lock would make a fresh profile look used and the Safe Storage check take its
recovery path). It refuses with an alert while that lock names a live Ardia process. When the React Native app wins
the race after that check, Chromium's own answer decides: `ChromeMain` returns `PROFILE_IN_USE` (21) or
`NORMAL_EXIT_PROCESS_NOTIFIED` (24), and the GPUI app then drops its unsaved session changes
(`BrowserStore::abandon_unsaved`) and quits without writing over the other app's.
**Owning the folder first.** The GPUI app reads and writes nothing in the shared folder until its engine holds the
profile. The Mac engine's `chromium-profile-acquired-hook.patch` calls the app right after Chromium takes the process
singleton (`SingletonLock`), before Local State, prefs or any profile is read; until then the app has only checked the
lock and decided whether the folder needs adopting. In that call, with Chromium paused, it first snapshots the React
Native documents, then loads the session and sets up the rest. A start whose engine hands the launch to the app
holding the folder never gets the call, so it reads and writes nothing. An engine without the hook, or the mock engine
on any folder that isn't scratch, is refused with an alert, so an installed profile is never opened without Chromium
holding it.

The snapshot, taken on the first run on a folder with a session (or only its daily backups), copies the top-level
documents (`*.json`, `*.nns`) and the engine's `Local State`, `Last Version` and each profile's `Preferences` and
`Secure Preferences` (a few hundred KB) into a new `Backups/.partial-react-native-<ms>/`, writing each file and folder
with a full fsync and recording every file's size and SHA-256 in the copy's `session-files.json`; then it renames the
copy to `Backups/react-native-<ms>/` and writes `gpui-adopted.json` naming it. A copy an interrupted start left, whose
manifest still matches the documents, is kept instead of copied again. It refuses a `Backups` that is a link or a file
before cleaning anything, creates every file it writes exclusively without following links, and opens what it reads
without following links and without blocking, checking it is a regular file, so a FIFO fails the check. A marker is
trusted only while every file in that manifest is there, regular, with its size and hash; otherwise the next start
makes a new backup. When the snapshot can't be made, the call answers nonzero: Chromium stops before opening anything,
the app shows an alert and exits 4, and nothing of the folder was opened.

The snapshot is what the React Native app could lose to the switch: its own documents and the engine's settings.
Chromium's own stores (history, passwords, cookies, bookmarks, extensions' data) are shared live by both apps and are
not in it, as they never were in the React Native app's own backups (its daily `session-backup-*.json` hold the
session documents only). The race is `handoff-race.sh` (in `gpui-smoke`), with `ARDIA_TEST_ADOPT=1` making its scratch
instance adopt like an installed one (honoured only by a debug build or a copy not bundled as `com.ardia.browser`). A prewarm run
(`ARDIA_PREWARM=1`, which the React Native app uses to warm a staged update) exits at once.

**Sync.** The GPUI app moves the React Native sync state into its own store (`sync/`), leaves `sync.json` as a stub
that names a newer version, and keeps the old files in `sync/legacy-g<generation>/`. The React Native app reads that
stub as "sync is off". Keeping React Native's journal written in step from the GPUI engine would mean a second writer
of its per-device sequence numbers and batch lists, and one drift would reuse a sequence number in the shared sync
folder and corrupt what other devices read. So the stub stays. A rollback lands with sync off and the sync folder
intact; turning sync on again joins as a new device (recovery phrase), which pulls everything the GPUI app had pushed.
The React Native rollback build should rejoin by itself from `sync/legacy-g*/sync.json` and the sync key in the
keychain, as a new device. That is the next change on the React Native side, and it isn't in this one.

**Going back.** Sparkle never offers a lower build, so switching Settings › General to Stable alone keeps the GPUI app
until a stable with a higher build ships (the next stable does: the build number is one counter for both). Three ways
back, from the least to the most work:

1. **For everyone (the kill switch).** Release the React Native app again from `release/legacy-desktop` (off the
   `mac-rn-final` tag, the last commit that has it; its own smoke test, ratchet and perf gate are there), as the next
   nightly (`<next stable>-nightly.<n+1>`) or, once stable is the GPUI app, as the next stable patch, with
   `version.env`'s build number above the GPUI build's: its higher build is offered to every GPUI user on that channel,
   and it opens the same folder. `gpui-smoke` checks the nightly way back before it publishes. Use it for a bug that
   reaches people's data.
2. **For one person.** Quit Ardia, download a React Native release whose Chromium isn't older than the GPUI nightly's
   (the release notes and `shipped-engine.py --zip <its zip>` say which; every release after a GPUI nightly passes the
   engine floor, so the kill-switch nightly and the next stable always qualify), drag it over the app in Applications
   and open it; then set Settings › General back to Stable, or the next GPUI nightly is offered again. Turn sync on
   again if it was on. An older Chromium would open the profiles the nightly upgraded: don't install one to go back.
3. **If the React Native app can't read what the GPUI app saved.** Quit it and copy the files in
   `~/Library/Application Support/com.ardia.browser/Backups/react-native-<ms>/` back into the folder above (its
   `Chromium/` files into `Chromium/`), **except the sync files** (`sync.json`, `sync-state*.nns`, `sync-journal*.nns`):
   the stub the GPUI app left keeps sync off, and an old sync state would reuse sequence numbers the GPUI app already
   wrote to the sync folder. Then open the React Native app and turn sync on again. That returns the tabs, pins,
   settings and the engine's protected preferences to the moment of the switch; cookies, passwords and history live in
   the shared engine profiles and keep everything since.

## Unnotarized builds

Releases are notarized since 0.2.1 (the `ardia` profile holds an App Store Connect API key; with an
Apple ID it's `--apple-id … --team-id …` and an app-specific password, which also works but locks the
Apple ID after repeated failures). If a build ever ships unnotarized, Gatekeeper refuses to open the download. Either open it once from System Settings › Privacy &
Security › Open Anyway, or run `xattr -dr com.apple.quarantine /Applications/Ardia.app`.

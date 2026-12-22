# Linux CI

The Linux engine builds in the engine workflows. The Linux engine fixture workflow exercises its native host and build fixtures.

## GPUI test runners

The Linux builder stores a pack of checked-out Git blobs on the main sticky disk. Import it with
`git index-pack --stdin` before expanding the sparse checkout. Git still uses the current commit's tree and
index and fetches any missing objects from origin. Only a successful main build writes the next pack.

Linux shards run prebuilt binaries. They still need the crate sources scanned by the telemetry and UI tests,
the app tests scanned by the control scope guard, and both font families referenced by `test-fonts.conf`.
Keep runtime reads in the shard checkout and its `workflow-paths.test.mjs` contract. Rust embeds stay on the builder.

The shards, script tests, RPM host setup and verification jobs set `ARDIA_APT_OFFLINE=1` for a single install. Every six days
a trusted run saves the requested package list and SHA-256 manifest alongside the archives. APT resolves the
request using only those local sources. A stale or incomplete cache falls back to the Ubuntu mirror.
Portable shards use `ARDIA_APT_CACHE_EXTRA` to match the full cache while omitting Mesa from the install.
Keep Mesa whenever `gpui_linux` runs, since its ordinary tests create headless WGPU renderers.
Packaging jobs with several installs keep the shared package lists instead.

## Native GPUI packages

The Release workflow calls Linux separately for x64 and arm64. Full CI runs both CPUs. To check one CPU
manually, dispatch Linux with `cpu=arm64` or `cpu=x64` (default). Leave the version empty for a smoke build.
Engine CI cross-compiles Linux arm64 on main and records its own SHA-256 in
`packages/ardiacore/prebuilt-engines-linux-arm64.tsv`. Wait for the row for the release commit's Linux
engine key. Releases require that exact key for each CPU. After a self-update policy change, wait for
Engine CI to publish both rows before tagging. An older engine may select the wrong update manifest.

On an aarch64 Linux host with the packaging dependencies installed, run
`scripts/linux/release.sh "$(sed -n 's/^ARDIA_VERSION=//p' version.env)" --cpu arm64`.
For local testing, `--engine nearest --allow-dirty` permits a previous engine or uncommitted changes.
Either makes the resulting build ineligible for signing. Check the tarball on both X11 and Wayland.
The Widevine test remains x64-only. The official CLI is bundled on arm64 when the plugins release
provides a native installer and the browser pin includes the verified `linux-arm64-standalone` archive.
Run `scripts/release/official-plugins.py pin cli <version>` and copy the matching installer to
`apps/cli/install.sh`. Pinning discovers both arm64 archives. Settings uses the separate `linux-arm64` plugin folder. Never use an x64 command in an arm64 package.

The arm64 output lives in `dist/<version>/linux-arm64`. Its packages use `-linux-arm64`, its signed
manifest uses `-linux-arm64-update.txt`, and the RPM repository uses `ardia-rpm-arm64-repodata-*`.
Use `scripts/linux/release-assets.sh <dir> <version> --cpu arm64` after signing. The publish job
combines both tarball digests into a single Arch source package when both builds succeed.
The existing x64 manifest, repository and filenames stay unchanged.

## Legacy desktop release procedures

Linux CI follows the Mac's prebuilt-engine model. Chromium is compiled only on a Linux builder. Hosted CI never runs
`gclient sync`, GN or a Chromium build.

## Pieces

| Piece | What it does |
| --- | --- |
| [`.github/workflows/linux-engine-fixtures.yml`](../.github/workflows/linux-engine-fixtures.yml) | Runs on pull requests and pushes to `main` that touch what the Linux build and its fixture suites read (not the Mac, iPhone, Android or Windows native code beyond the few files the parity fixtures compare against, which `scripts/ci/workflow-paths.test.mjs` checks), and by hand: a vouch `gate` job for pull requests from forks, then one free `ubuntu-24.04` job for scoped pull requests or five for the full suite |
| [`.github/actions/linux-setup`](../.github/actions/linux-setup/action.yml) | Ubuntu packages for the fixtures (clang, dbus, NSS tools, gnome-keyring, PyGObject), Node 24, pnpm and `pnpm install --frozen-lockfile`. Packages go through [`scripts/linux/apt-install.sh`](apt-install.sh): no Recommends, and the package lists and `.deb`s a run fetched are kept in the actions cache (one entry per job and package list, renewed weekly), so a run installs them without the Ubuntu mirror and updates the lists only when they no longer suffice. Node and pnpm setup overlap apt on the sync shard. Workspace installation and sandbox setup wait for apt. Pull requests and exact cache hits skip repacking the cache |
| [`scripts/engine/linux-fixtures.sh`](../engine/linux-fixtures.sh) | Runs the bootstrap test and the Python engine suites. `--shard I/N` selects a subset, and the suites and fixture modules share one `--jobs` pool, longest estimated task first. Split import tests by class because each class compiles a private binary. Keep the single Zen class intact. Shared desktop operations and the CLI sanitizer scenarios use a private directory per method, so each method can run separately. When updating weights, use the task timings in the fixture logs from a full matrix run. A Chromium-side test that compiles C++ scenarios under ASan/UBSan builds them through [`sanitized_scenarios.py`](../../engine/chromium/src/chrome/browser/ardia/tests/sanitized_scenarios.py): one object per source in parallel, each with its own 180 s budget, at `-O0` unless the scenario binary's runtime needs `-O1`, so no single serial `-O2` compile of many sources outruns its budget while it shares the runner with every other fixture module |
| [`scripts/linux/publish-engine.sh`](publish-engine.sh) | Builder side: stages, strips and archives an engine from a Chromium out dir; `--upload` publishes it and adds its table row |
| [`packages/ardiacore/prebuilt-engines-linux.tsv`](../packages/ardiacore/prebuilt-engines-linux.tsv) | `key<TAB>tag<TAB>sha256` for each Linux engine published in ardia-browser/ardia, and a fourth field, the key it was published under, when that engine's sources are this key's (rows carried over when the key changed) |
| `packages/ardiacore/scripts/fetch-engine.sh --arch linux-x86_64` | Dispatches to [`scripts/linux/fetch-engine.sh`](fetch-engine.sh); the Mac path is unchanged |
| [`scripts/linux/runtime_files.py`](runtime_files.py) | The one runtime allowlist used by publishing, fetching and packaging, and the safe archive unpacker |
| [`scripts/linux/smoke.mjs`](smoke.mjs) | Strict smoke gate for a packaged tarball |
| `scripts/linux/release.sh` on the legacy desktop release line | Builds a versioned Linux release with the CLI, smoke-tests it and prints the upload command; the Release workflow's `linux` job runs it |
| [`scripts/linux/linux_formats.py`](linux_formats.py) | Builds the `.deb` (its `Depends` read from the binaries), the `.rpm` (rpm's own dependency generator) and the AppImage from package.py's staged tree, and the Flatpak bundle and its Flathub manifest from the tarball |
| [`scripts/linux/deb-install-test.sh`](deb-install-test.sh) | Upgrades a `.deb` from a pre-rename build of itself while its browser runs, then purges it, in Debian 13 and Ubuntu 24.04 containers |
| [`scripts/linux/rpm-install-test.sh`](rpm-install-test.sh) | Signs an `.rpm` with a key made for the run, then installs it, upgrades to it from a pre-rename file and from its signed repository, refuses tampered metadata and a package signed by another key, and removes it, in Fedora 43 and AlmaLinux 9 (dnf) and openSUSE Tumbleweed (zypper) containers |
| [`scripts/linux/rpm/`](rpm) | The `.rpm`'s scriptlets and repository files (`ardia.repo` for dnf, `ardia-zypper.repo`), the public signing key `ardia.asc`, `new-signing-key.sh` (makes the key), `sign-release.sh` (signs the `.rpm` and builds and signs its dnf and zypper repository), `repodata.py` (checks that repository), `previous-repodata.sh` (what a stable carries of the last one's) and the install test's helpers |
| [`scripts/linux/release-assets.sh`](release-assets.sh) | Checks a Linux release folder can ship and lists its uploads: the packages and their `.sha256` files, the signed `.rpm` and, for a stable, its repository |
| [`scripts/linux/flatpak-install-test.sh`](flatpak-install-test.sh) | Installs, runs and uninstalls the Flatpak bundle, or CI's exported OSTree repository, in Ubuntu 24.04 and Fedora 43 containers; `--drm` also plays Widevine video in the first |
| [`scripts/linux/drm-check.mjs`](drm-check.mjs) | Proves a package plays Widevine video: the component updater installs the CDM, and after a restart [`widevine-check.html`](widevine-check.html) plays Shaka's "Angel One" stream |
| [`scripts/linux/reauth-check.mjs`](reauth-check.mjs) | Proves a package without the polkit policy asks for the login password before it shows the sync recovery phrase ([Reauth check](#reauth-check)) |
| [`scripts/linux/keyring-session`](keyring-session) | Runs a command in its own D-Bus session with a login keyring already unlocked by a throwaway password, as a desktop login leaves it. Both the X11 and Wayland smokes and the reauth check launch Ardia through it: in a bare `dbus-run-session`, gnome-keyring asks `gcr-prompter` to create the keyring, which can't open a display and holds Chromium's Secret Service lookup for 9 to 17 s (#12876) |
| [`scripts/linux/arch/`](arch) | The Arch package `ardia-bin`: PKGBUILD and `.SRCINFO`, `update-pkgbuild.sh` to point them at a release, `publish-aur.sh` to push them to the AUR |

## Engine archives

- **Key.** The engine is keyed by `engine/engine-key.sh --platform linux` (`engine/engine-key.py`), the Mac by
  `--platform macos`: one hash of every file the Linux build reads.
  - `engine/` without the `mac` lines of `engine/patches/series`, their patches and `engine/ardiacore`. The series is
    read with `engine/patches/series.py`'s own parser and validation, so the key and the build never disagree about a
    line (CRLF, comments, an unknown platform), and it counts as its lines for Linux: a new `mac` line changes nothing.
  - Without the translation units a `BUILD.gn` under `engine/` lists only inside `if (is_mac)`, such as
    `ac_external_apps.mm`. Headers there stay in both keys, since Linux code may include them.
  - Plus what `engine/ardiacore-linux/copies.tsv` lists (`<source><TAB><target>`, read by `apply.sh` and the key alike):
    a few `engine/ardiacore` headers, `packages/ardiacore/ios/page_script.js` and the logos.
  - Plus `apps/browser/assets/offline-game` and its pipeline, because the Linux build packs the offline game too
    (`game-resource.sh`).
  `engine/engine-key.sh --platform linux --paths` gives the git pathspecs of those inputs; uncommitted changes there
  stop the fetcher and the publisher, and a Mac-only edit doesn't.
- **Carried-over rows.** A row with a fourth field (`key<TAB>tag<TAB>sha256<TAB>built key`) serves an engine published
  under the built key: the fetcher downloads `ArdiaCore-<built key:12>-linux-x64.tar.xz` and checks its manifest names
  the built key. They map the engines published before the per-platform keys to the new keys of the commits they were
  built from, and the key after `copies.tsv` replaced the copies `apply.sh` spelled out to `engine-165962861895`: the
  old and new `apply.sh` write byte-identical trees.
- **Exact.** `scripts/linux/runtime_files.py serves --engine <dir> --key <key>` (used by `release.sh` and the `package`
  job) calls an engine dir this key's exact engine only when its `manifest.json` is format 2 for `linux`/`x64`, every
  required runtime file is a regular file (`locales` a directory), `chrome` is executable and matches the manifest's
  `chrome_sha256`, and the manifest names the key, or the key's row names the manifest's key as its built key. The
  row comes from the table (`--table`, default `ARDIACORE_PREBUILT_LINUX_TABLE`, else the checked-in one), and a row
  there that names another built key refuses the engine. With no row there, it is the row the fetcher verified: the
  second line of the cached engine's `.complete`, under the archive SHA-256, and it counts only for the cache folder
  named after its key and for the tag of its built key. So a row from the published table counts too, and the fetcher
  finds a cached engine again without its table.
- **Archive.** `ArdiaCore-<key12>-linux-x64.tar.xz` holds one directory, `ardiacore-linux-x64/`. It contains the
  allowlisted runtime files and a `manifest.json` (format 2): engine key, source commit, Chromium version, `args.gn` hash,
  chrome hash and build ID, and build and packaging times.
- **Where it's published.** It is attached to the `engine-<key12>` prerelease in ardia-browser/ardia, with a `.sha256`
  beside it; the Mac engine of the same key lives on the same prerelease. The scripts and workflows default to
  ardia-browser/ardia; `ARDIACORE_PREBUILT_REPO` (an environment variable, or a repository variable for the workflows)
  points them elsewhere. The engines published earlier on the contributor fork aren't used.
- **What it ships.** The allowlist ships only what Chromium loads at runtime. It leaves out `.so.TOC` files, the mock
  Vulkan driver, the Vulkan validation layer and `locales/*.pak.info`.
- **Stripping.** The publisher strips a staging copy. `chrome` shrinks from about 535 MB to about 300 MB, and the
  archive is about 110 MB.
- **Symbols.** Before stripping, the publisher keeps what each stripped file loses (`objcopy --only-keep-debug`) in
  `ArdiaCore-<key12>-linux-x64-symbols.tar.xz`, with its own `.sha256`, uploaded to the same prerelease. It holds
  `ardiacore-linux-x64-symbols/.build-id/<2>/<rest>.debug` per file, the layout gdb and debuginfod read, and a
  `symbols.json` naming each file's build ID. A `symbol_level=0` build has no debug info, so this is the symbol
  table: function names, no lines. Crash reports name the browser binary (`ardia` in a package, `chrome` in a raw build) by its build ID (`crash_images`) and give each frame as
  an offset; [`scripts/linux/symbolize.py`](symbolize.py) names them:
  `scripts/linux/symbolize.py --symbols ArdiaCore-<key12>-linux-x64-symbols.tar.xz --build-id <id> <offset>...`
  (crashing frame first; the others are return addresses). The fetcher never downloads the symbols.
- **Source commit.** The publisher doesn't trust `repo.commit` alone. It computes the engine key of the source copy the
  with `engine/engine-key.sh --platform linux` over a scratch tree of it and records `source_commit` only when that
  commit's key matches.
- **Out dir.** The publisher copies from the out dir while holding the chromium lock and never writes there.

Publishing an engine for the current build:

```bash
source engine/patches/build/env.sh
scripts/linux/publish-engine.sh \
  --out "$CB/chromium_git/chromium/src/out/$GN_OUT_CONFIGS" \
  --source <the Ardia checkout the engine was built from> --upload
git add packages/ardiacore/prebuilt-engines-linux.tsv
```

Without `--upload` it only writes the archive and the symbols archive and prints the table row.

The fetcher checks an archive in this order:

1. it verifies the SHA-256 before unpacking;
2. it rejects entries outside `ardiacore-linux-x64/`, links pointing outside it, and special files;
3. it checks the manifest's engine key and platform;
4. it moves the engine into `apps/browser/build-ardiacore/prebuilt-linux-x86_64/<key12>/`, and marks it complete
   last.

It reads the local table first, then the cache, then the published table on `main`, so CI on an older commit still
finds engines published later.

## Nearest engine for CI, exact engine for releases

The key's paths change in many commits, and many of those changes are Mac-only. Requiring an exact engine would leave the
package job red after almost every merge.

- **Nearest.** The workflow defaults to `--nearest`, the same option the Mac fetcher has. It uses the engine of the nearest
  earlier commit that changed the key's paths, within the last 200 such commits. The job warns, and the summary names
  both keys.
- **Exact.** Choose `exact` when a package must match its source. A Linux release requires it, and
  `scripts/linux/release.sh` defaults to it.
- **Keeping nearest close.** Publishing after each change to the key's paths on the builder keeps nearest builds close.

## Jobs

- **`checks`.** It needs no engine. It runs:
  - the `scripts/linux` unit tests and the ArdiaCore bootstrap test;
  - the Python and Node suites under `engine/patches/build/tests`, `engine/chromium/src/chrome/browser/ardia/tests` and
    `engine/ardiacore-linux/tests`.

  On failure it uploads every check's log.
- **`gpui-x64` and `gpui-arm64`.** The paid runners compile `libardia_app_host.so` and `ardia-update-verify`
  in parallel, then upload `linux-bins.tar.zst` as `linux-ci-bins-<cpu>`. Verification, install tests and both
  release packaging jobs extract the same archive. Each architecture starts its own consumers immediately.
  Unversioned builds use the `ci-package` profile. Versioned builds keep the separate `release` profile.
  Only the short smoke run sets `FAST_CI=1` to link against the host. Full CI and releases use cargo-zigbuild
  and enforce glibc 2.28 so the same library can run on AlmaLinux 9.
  Main writers use Cargo messages from both builds to prune superseded units. The disk budget can evict
  incremental state and inactive profiles while preserving the current host and target dependency graphs.
- **Releases.** On free native Ubuntu runners, `release-packages-<cpu>` and `release-flatpak-<cpu>` independently
  stage the same binaries, exact engine, pinned CLI and uBlock Origin with `release.sh`. The native matrix splits
  tarball, deb, RPM and AppImage across four lanes. Each lane and Flatpak export caches its own apt
  archives. Tar, deb and AppImage compression can start while the runtime installs if the packaging tools are present.
  Each check waits for installation and its format's completion marker before taking a browser slot or starting
  its timeout. X11 and Wayland use independent copies of one tar extraction. The deb smoke and Widevine checks
  share extraction in the same way. The x64 release also requires the parallel `gpui-scripts` suites, which
  install the RPM and Flatpak fixture tools. The x64 RPM runs separately so Fedora, AlmaLinux and openSUSE
  can install the smoke-tested artifact in parallel as soon as it uploads. Each returns the checksum it tested.
  On free x64 Ubuntu, `release-native-<cpu>` checks the install results and all four lanes' identities
  and checksums and merges provenance while Flatpak exports and bundles run independently.
  These 4-vCPU runners render every Ardia on llvmpipe, so the package smokes and the DRM check each run
  through [`browser_slot.py`](browser_slot.py), which lets half the CPUs' worth of Ardias run at once (two
  here) and queues the rest. Started all at once, six Ardias starve each other's control servers and page loads.
  `browser-slot.test.mjs` fails any background `smoke-gpui.mjs` or `drm-check.mjs` launch that skips it.
  Each export job sends its repository to `release-bundle-<cpu>`. Two more free x64 runners install the same
  x64 export on Ubuntu 24.04 with Widevine and on Fedora 43. Assembly requires both install steps to pass before
  accepting the x64 bundle and records its checksum or omission in provenance. The release caller checks the arm64 bundle before publishing.
- **Packaging and verification.** The free jobs run these checks according to the selected depth and CPU.
  1. Restore uBlock Origin and fetch the exact engine for a release or the nearest for CI.
  2. Run `scripts/linux/package.py --out <engine> --app-lib <libardia_app_host.so>
     --content-blocker <uBlock Origin> --update-verify <path> --deb <path>
     --rpm <path> --appimage <path> --fast` (a release runs `scripts/linux/release.sh`, which also adds `--version` and
     the pinned `ardia` command). `--fast` compresses every format at its quickest level (`xz -0`, a zstd `-1` `.deb`,
     AppImage and `.rpm`), since CI packages are tested and thrown away; `release.sh` never passes it, so releases keep
     `xz -6`, `dpkg-deb -Zxz`, zstd 19 squashfs and `w9T.zstdio`. package.py prints how long each format took.
  3. For unversioned CI, separate X11 and Wayland jobs package the same compiled binaries and run
     `scripts/linux/smoke-gpui.mjs` under Xvfb and headless sway (`--wayland`) respectively. Only X11 builds
     the AppImage, runs `scripts/linux/reauth-check.mjs` on the tarball and then the AppImage, one at a time beside the smoke, once the engine loads `libardia_app.so` (see
     [Reauth check](#reauth-check)). Each launch compiles uBlock Origin's lists on a fresh profile, and the smoke's first page waits for that, so three
     Chromiums at once pushed it past its 30 s load wait (#12876)
     and runs optional DRM verification. Each job checks the layout, then `hello`, `status`, a loaded tab,
     that tab's solid-colour page on the X screen (`scripts/linux/screen_color.py` reads the root window; a tab can
     finish loading while its page never draws) and `quit` over `ArdiaControl.sock` (layout only while the engine
     can't load `libardia_app.so`). An unpainted page fails the smoke unless the engine is the nearest published one
     rather than this commit's own (`runtime_files.py serves`), when it passes `--allow-unpainted` and only warns
     (releases smoke through `scripts/linux/release.sh`, which never passes it). Once the engine loads
     `libardia_app.so`, both runs pass `--record`: ffmpeg x11grab films the Xvfb screen to `x11-smoke.mp4` and
     wf-recorder films sway's headless output to `wayland-smoke.mp4`. The smoke drives Ardia only once the recorder
     has opened its MP4 (so its SIGINT handler is in place), never after a fixed settle. Each recorder gets SIGINT
     before `quit`, and the smoke fails unless the MP4 holds its `ftyp`, `mdat` and `moov` atoms; a failing smoke
     still stops the recorder and keeps what it filmed. A Wayland stage that aims the cursor after a layout change (leaving full
     screen) waits until grim shows the page back where it was, never only for the page's own viewport report: the
     hosted page reports its new size before the app's next commit moves its subsurface, and sway routes the warp,
     and the button that follows it, by the layout it shows at that moment.

     After its clean quit, the X11 smoke launches Ardia once more on the same data folder and compares what the main
     thread did before the first window with the ceilings in `scripts/linux/launch-work.json`
     (`scripts/linux/launch-work.mjs`). It counts work and never times it, since runners are too noisy. `strace`
     without `-f` follows `bin/ardia` through its `exec`s into the browser's main thread alone, and the first window is
     the first X11 `MapWindow` request that thread writes. A preloaded `pthread_join` marks each join in the trace,
     since a thread that already ended is joined without a system call. Joins at the end of a `thread::scope` and waits
     on a channel aren't counted. A lower count warns until its ceiling is lowered, and raising one needs a new reason
     under `justifications`. Releases, Wayland and arm64 skip it. Repeat the counts on a package with
     `node scripts/linux/launch-work.mjs --package <tar.xz> --out <dir> --launches 10`, and keep a new count only
     when every launch agrees. A count that only the app can know, such as GPU pipelines built, should come from a log
     line that nothing prints unless this check's `RUST_LOG` asks for it, never from telemetry.

     Headless sway can focus a window with no keyboard on the seat. The smoke keeps an idle `wtype -` connected
     across the input checks so the seat keeps a keyboard between chords. Before the first Ctrl+T it waits for
     sway to focus `ardia` and for GPUI to dispatch the initial modifiers to a focused window after binding the
     keyboard. The GPUI debug event carries no key or modifier values.
  4. On a full run or a release, write the Flathub files for that tarball (`linux_formats.py flathub`, screenshots
     pinned to the run's commit), lint the manifest with Flathub's `flatpak-builder-lint` (its image pinned by digest)
     and validate the metainfo offline with that image's `appstreamcli`; a failure fails a full run and only warns
     in a release, which doesn't ship these files.
  5. Install the `.deb` with `scripts/linux/deb-install-test.sh` in Debian 13 and Ubuntu 24.04 containers
     (dependencies resolve, every library is found, `chrome-sandbox` is setuid root, the AppArmor profile only where
     the 4.0 ABI is, `apt purge` leaves nothing); a failure blocks CI or drops the release .deb.
  6. Upload the packages, their SHA-256 files and `provenance.txt` as the `linux` artifact, and the smoke report,
     videos and recorder logs for 14 days. Unversioned CI keeps X11 results in `smoke-gpui-linux-<cpu>` and
     Wayland results in `smoke-gpui-linux-<cpu>-wayland` so both survive a failure. A re-run attempt uploads under
     the same name plus `-attempt-<n>`, so a passing re-run never replaces the failed attempt's logs, `sway.log` and
     video. A failed Wayland full-screen stage says whether sway still holds Ardia's window in full screen and lists
     the page's full-screen changes and viewports in order, with page-clock times.
- **Distribution packages.** On full non-release runs, the six `gpui-install` jobs start host apt after restoring
  its cache. Only that step passes eatmydata through sudo. Artifact downloads, other cache restores and container
  preparation overlap apt, and packaging waits for apt and the engine. The sparse checkout includes the files
  that `engine/engine-key.sh --platform linux --paths` reads from the working tree.
  The weekly AlmaLinux and Fedora RPM caches keep distribution repository metadata alongside the RPMs
  when both fit in 250 MiB. On an exact hit DNF tries the cached tools and dependencies first, then refreshes
  from mirrors if needed. The signed Ardia repository always refreshes for each test scenario.
  The Flatpak jobs use `package.py --fast --flatpak-repo` to export `dev.ardia.Ardia//stable` to a local
  `bare-user-only` OSTree repository. This skips archive compression, debug extension generation and the bundle's
  LZMA compression. Releases keep the default export format, including when `release.sh` defers bundling.
  The matrix runs `scripts/linux/deb-install-test.sh`,
  `scripts/linux/rpm-install-test.sh` (which signs the `.rpm` and its repository with a key made for the run; pull
  requests never see `LINUX_RPM_GPG_PRIVATE_KEY`) and `scripts/linux/flatpak-install-test.sh` in parallel. The Flatpak test launches Ardia on Xvfb with a scratch data folder
  and drives it over its control socket, as `smoke-gpui.mjs` does, since the GPUI app needs X11 and has no DevTools
  tabs, then removes the running Ardia's `SingletonSocket` and starts a second `flatpak run` with a link, in a sandbox
  and pid namespace of its own, which must hand that link over `ArdiaControl.sock`, exit 0 within 30 seconds and leave
  it open in the running Ardia (with the socket in place, Chromium's singleton would take the link, and a background
  instance leaves such links to Chromium). Each install test gates the workflow, so a change that breaks a package fails CI before a release: its PR
  when it touches `scripts/linux` or `linux.yml` (or has the `full-ci` label), otherwise its push to main.

  Its apt list covers the libraries `chrome` links (`readelf -d`) plus GTK and libsecret, which it loads at runtime.
- **Widevine.** A release build, a release candidate included, and a run dispatched with `drm` also prove DRM
  video plays, since the smoke tests launch without component updates or the network. `scripts/linux/drm-check.mjs`
  runs on the tarball, and `flatpak-install-test.sh --drm` in its Ubuntu container. See [Widevine check](#widevine-check).

The Ubuntu compatibility risk is small. The engine builds against Chromium's own sysroot (`use_sysroot=true`), and
`chrome` needs at most GLIBC 2.25.

## Smoke gate

`node scripts/linux/smoke.mjs --package <tar.xz|.deb|.rpm|.AppImage> --results <dir>` unpacks the package (`tar`,
`dpkg-deb -x`, `rpm2cpio | cpio` or `--appimage-extract`) and launches its launcher:

- with headless Ozone and SwiftShader;
- with `ARDIA_BACKGROUND=1`;
- with a throwaway profile;
- without `--ardia-ui-dir`.

It refuses any sandbox-disabling switch. Every check must run and pass:

1. `ldd` resolves every library.
2. The `chrome://ardia/` shell renders, and its assets are byte-identical to the packaged UI.
3. The bootstrap reports `appBuild=linux-host`.
4. A native tab loads a local HTTP fixture, paints it, and the page cannot see `__ardiaHost`.
5. Every renderer runs under seccomp in its own user and pid namespace.
6. The shipped uBlock Origin and its Linux bridge are present and the content blocker reports ready.
7. A clean quit and relaunch restores the tab.
8. `install.sh --destdir` stages the launcher, desktop entry, `ardia` binary, UI and polkit policy with the right modes, plus
   `lib/ardia/VERSION` and `lib/ardia/cli/` when the package has them. For a `.deb` it checks the control file, the
   maintainer scripts, root ownership, the setuid `chrome-sandbox`, the policy and the AppArmor profile; for an
   `.rpm` its name, architecture and version, root ownership, the setuid `chrome-sandbox`, the launcher link, the
   licence, the scriptlet that installs the AppArmor profile and a policy without the self-update action; for an
   AppImage the type 2 header, `AppRun` and that no setuid helper is inside.
9. `app-version`: `systemInfo.appVersion` is `lib/ardia/VERSION`.
10. `cli-install`: the bundled installer installs the bundled CLI the way the browser does
    (`--version <VERSION> --sha256 <digest>`, `ARDIA_CLI_URL=file://…`). `HOME`, `XDG_DATA_HOME`, `ARDIA_CLI_HOME` and
    `ARDIA_CLI_BIN_DIR` all point into the scratch folder. `ardia --version` must print the package version, and a
    second install must be a no-op.
11. `cli-control`: a third instance turns `cliControl` on. Then, with `--data-dir <profile>`, `ardia windows` must
    succeed, `ardia browse open <fixture>` (a background tab) then `get title` must read the fixture's title, and
    `ardia windows` must list that tab. Turning control off must make `ardia windows` exit 2. It doesn't use
    `open --show`: that switches Ardia to the tab, but on Linux the page can stay hidden, so the command fails (see
    [cli.md](../../spec/cli.md) › Linux).
    The app doesn't start its token server when `--remote-debugging-port` is set, so this instance is driven over
    `--remote-debugging-pipe` instead.
12. `cli-scripts`: a fourth pipe-driven instance, with extensions on, turns `cliControl` on. `ardia scripts install`
    of a userscript that prefixes the fixture's title must report the profile `loaded`, `ardia scripts list` must show
    it as reported by Ardia, and the fixture opened with `ardia browse` must read retitled. After
    `ardia scripts uninstall` it must report `removed`, and the fixture must open with its own title.
13. `window-state`: in the first instance, `ArdiaShell.windowButtonLayout` must answer `{ layout, desktop }` (a string
    or `null`, and a string), `ArdiaShell.windowState` for the shell's own window three booleans (`maximized`, `tiled`,
    `fullScreen`), and `windowState` for an unknown window the error `No such native window`.
14. `sync-core`: in the first instance, `ArdiaSync.core` must answer `rust`, and `ArdiaSync.enterPhrase` must run the
    Rust core: a valid phrase for a folder that doesn't exist answers `noData`, a broken checksum `checksum`, and a
    phrase with `zzzz` in it `unknownWord` naming `zzzz`. Nothing is saved: no folder matches, so no key is stored.

Checks 9 to 12 report `skip` and pass for a dev package without `VERSION` or `cli/`. Checks 9 to 14 can also report
`old` when the engine's host predates the feature: `appVersion` is Chromium's own version, the bootstrap advertises
none of `engine.setCliControl`, `ArdiaCli.install` and `ArdiaAutomation.start`, (for `cli-scripts`) not all four
`ArdiaUserScripts` methods, or (for `window-state`) neither `ArdiaShell.windowButtonLayout` nor
`ArdiaShell.windowState`, or (for `sync-core`) no `ArdiaSync.core`; an engine that advertises only one of the two
fails `window-state`. `old` fails the gate unless
`--allow-old-engine` is passed. CI and `release.sh` pass it only for an engine that isn't the commit's own.

It takes about 8 s without the CLI, and writes `results.json`, the launch logs and `cli.log`.

A headless smoke can't cover focus, GPU, keyring or desktop dialogs; the [reauth check](#reauth-check) covers the keyring and the login-password dialog.

## Reauth check

`node scripts/linux/reauth-check.mjs --package <tar.xz|.deb|.rpm|.AppImage> --out <dir>` proves that a package which
can't install `dev.ardia.linux.reauthenticate` (an AppImage, an extracted tarball) still asks before it shows the
sync recovery phrase, through the engine's login-password dialog ([linux-port.md](linux-port.md) › Passwords, cards
and system authentication). It launches Ardia in the foreground (a background instance never asks) under Xvfb, in its
own D-Bus session with an unlocked gnome-keyring (Sync's key store, from [`keyring-session`](keyring-session)) and `DBUS_SYSTEM_BUS_ADDRESS` pointing at a
missing socket, turns Sync on through Settings search and opens Connect Another Device. Then Show Code must open
"Confirm It's You" (`xwininfo -name`) three times: its Cancel button must log the engine's `Denied` and leave the
code's box dark; a wrong password must make it ask again in a new window, then Escape must log `Denied`; and with `ARDIA_LOGIN_PASSWORD`, the
password must log `Granted` and draw the code. CI gives its throwaway runner user a random password for that last case
(`chpasswd`); never set it for a real account, since it is typed for real. Without it the case reports `SKIP`. That case runs in a second launch with its own profile.

Engines without the fix for #13236 can drop an open question when their last page closes, and the app then refuses. CI passes
`--allow-lost-answer` for them: when the package's engine isn't this commit's own, or this commit's engine sources lack
`ac_linux_password_turn.h`, which the fix adds. The check then reports `GAP`, with a warning and a line in the job summary, only
if the log shows `ac_sync_owner_confirm: no reply` right before `Denied`, no code is drawn and it saw the dialog ask again. Only
a wrong password makes the dialog ask again, so a question dropped after Cancel or the right password fails. A fixed engine gets
no `GAP` whatever CI passes: the check looks for `FIX_MARKER`, a string the fix adds, in the packaged engine. Every step needs a
result line, or the run fails as incomplete.

With a fixed engine, the second dialog after a wrong password and the one for the right password must also stay open
for 20 s and still take an answer. The engine's last page, uBlock Origin's, closes 10 s after its last use, and engines without
the fix dropped the question 12.6 to 16.2 s after launch.

A Show Code that opens no window fails, saying whether the owner check answered without asking (the app asking
polkit alone, or an engine that can't show the dialog: #10233) or never ran (the click missed because the Settings
layout moved). It writes a capture per step, and with `--record` a video per launch, beside `reauth-check.md`, `results.json` and `ardia.log`. Not covered: a
system bus with polkit running but no policy, the polkit prompt of a `.deb` or `.rpm` install, closing the dialog
through a window manager, and a mounted AppImage (the check runs the extracted `AppRun`).

## Widevine check

`node scripts/linux/drm-check.mjs --package <tar.xz|.deb|.rpm|.AppImage> --out <dir>` proves a package plays
Widevine video as a new user gets it. Under Xvfb with a scratch data folder it:

1. launches Ardia with component updates on (`--component-updater=fast-update`) and waits, up to 10 minutes, until
   `Chromium/WidevineCdm/latest-component-updated-widevine-cdm` names a folder holding
   `_platform_specific/linux_x64/libwidevinecdm.so`;
2. quits and launches Ardia again on the same data folder, because Chromium loads a CDM that arrived while it ran
   only after a restart;
3. opens [`widevine-check.html`](widevine-check.html) from a loopback server. The page plays Shaka's Widevine stream
   "Angel One" (`cwip-shaka-proxy` licence) muted, with Shaka pinned by version and SRI hash. It titles itself
   `drm: pass ...` once a licence arrived and `currentTime` advanced 5 s, or `drm: fail ...` with Shaka's error
   (6001: no Widevine; 6002: the CDM didn't load);
4. quits and requires exit code 0.

It needs the network: Google's update and licence servers, `storage.googleapis.com` and `cdn.jsdelivr.net`. It
writes `drm-check.md`, `results.json` and each launch's logs.

`flatpak-install-test.sh --drm <bundle>` runs the same steps inside the Flatpak in its first image, before the
uninstall, with a Python driver in the sandbox. That also proves the launcher sets `ZYPAK_EXPOSE_WIDEVINE_PATH`,
without which the CDM downloads but can't load (#4800).

The check runs on release builds (release candidates included) and on a `linux.yml` run dispatched with `drm`. It
doesn't run on pull requests, because it depends on outside servers and takes a few minutes. When the tarball fails
it, the job fails, since every Linux package shares that engine, and the Flatpak skips its own Widevine run. When
only the Flatpak fails, the Flatpak is dropped like any other install test failure.

## Linux releases

`scripts/linux/release.sh <version>` is the Linux half of a release (`.agents/guides/releasing-reference.md` › Linux package). In order,
it:

1. checks the version's channel, `MARKETING_VERSION`, the notes file and a clean tree;
2. fetches the exact engine (`--engine nearest`, an engine dir or a Chromium out dir make test builds);
3. builds `apps/desktop/dist/linux`, the CLI and uBlock Origin;
4. packages `Ardia-<version>-linux-x64.tar.xz` with `--version` and `--cli`, and the same tree as
   `Ardia-<version>-linux-x64.deb` (which needs `dpkg-deb` and `readelf`) and `Ardia-<version>-linux-x64.AppImage`,
   then from the tarball `Ardia-<version>-linux-x64.rpm` (`rpmbuild`, `rpm`, `rpm2cpio` and `cpio`) and
   `Ardia-<version>-linux-x64.flatpak` (`flatpak` and `flatpak-builder`). Both are optional: one that can't be built
   gets a warning and an `rpm dropped` or `flatpak dropped` line in `provenance.txt`, and the rest goes on;
5. writes `ardia-bin-<version>.src.tar.gz`, the PKGBUILD and `.SRCINFO` pinned to that tarball by
   `scripts/linux/arch/update-pkgbuild.sh`;
6. writes the `.sha256` files and `provenance.txt` (version, channel, commit, engine key, Chromium version and the
   digests);
7. runs the smoke gate on the tarball, the `.deb`, the `.rpm` and the AppImage. A failure stops the build, except
   for the `.rpm`: it is deleted with its `.sha256`, `provenance.txt` says `rpm dropped`, and the tarball, the
   `.deb`, the AppImage and the update manifest still ship.

Everything goes to `dist/<version>/linux/`, or to `--out`. It never uploads. It prints the `gh release upload` command
for the tarball, the `.deb`, the `.rpm`, the AppImage, the Flatpak, the Arch source package, the CLI tarball (the pinned command, renamed for
this version) and their `.sha256` files, and for
a stable the AUR update. `--allow-dirty` builds from a dirty tree for testing.
The key's paths must still be clean for a fetched engine, so pass an engine dir then.

The Release workflow (`release.yml`) runs it in its `linux` job, beside the Mac build, with `--engine exact`, runs
the [Widevine check](#widevine-check) on the tarball, `deb-install-test.sh` on the `.deb`, `rpm-install-test.sh` on
the `.rpm` and `flatpak-install-test.sh --drm` on the Flatpak, and uploads the assets, their `.sha256` files and `provenance.txt` as the `linux` artifact. When an install
test fails (after the package managers' and the image pulls' retries), the job deletes that package and its
`.sha256`, adds a `deb dropped`, `rpm dropped` or `flatpak dropped` line to `provenance.txt` and reports an error, and still
succeeds: the other assets ship without it. An `.rpm` or Flatpak that `release.sh` already left out skips its install
test with a warning, or an error for the Flatpak. Only such a line lets `publish.sh` go on without the `.deb`, the `.rpm`
or the Flatpak.
The `linux-sign` job, the only one that sees the `LINUX_UPDATE_ED_PRIVATE_KEY` secret, downloads that artifact and
signs `Ardia-<version>-linux-update.txt` with `scripts/linux/sign-update.mjs`, which refuses a key that doesn't match
`scripts/linux/linux-update.pem`; it uploads the manifest and its `.sig` as the `linux-update` artifact. When signing
fails, `publish` warns and the release ships without them, so installed Linux apps fall back to the release page for it.
The `linux-rpm-sign` job, the only one that sees the `LINUX_RPM_GPG_PRIVATE_KEY` secret (the ASCII-armored private
half of `scripts/linux/rpm/ardia.asc`, no passphrase), installs `rpm`, `createrepo-c`, `gnupg` and `python3` from apt
and runs `scripts/linux/rpm/sign-release.sh` on the `linux` artifact: it signs the `.rpm`, verifies it against
`scripts/linux/rpm/ardia.asc` in a scratch rpmdb, rewrites its `.sha256` and the `rpm` line of `provenance.txt`, adds
`rpm signed <fingerprint> <sha256 of the signed .rpm>`, and builds and signs the repository metadata
(`ardia-rpm-repodata-*`, [linux-port.md](linux-port.md) › Packaging and installing › RPM package), adding
`rpm repo <sha256 of repomd.xml> <sha256 of repomd.xml.asc>`. It uploads those as the `linux-rpm` artifact, which
`publish` lays over the `linux` one only when the job succeeded, says it signed, and the artifact downloaded whole
(its download step may fail without failing `publish`). A missing secret, a key that isn't the committed one, a
signature that doesn't verify or an upload that fails ends the job in failure, and then `publish` deletes the
unsigned `.rpm`, adds `rpm dropped: the linux-rpm-sign job ended <result>, so it isn't signed` and warns: a release
never ships an unsigned `.rpm`. An `.rpm` that `linux` already dropped leaves the job nothing to sign.

`publish` puts those artifacts in `dist/<version>/linux/` and runs `scripts/linux/release-assets.sh` on it before it
tags; `publish.sh` runs it again to collect the uploads and attaches them to the GitHub release it creates.
`release-assets.sh` refuses a Linux folder whose provenance names an inexact engine or uncommitted changes, and an
`.rpm` whose sha256 isn't the one on the `rpm signed` line. A stable also ships the `ardia-rpm-repodata-*` files
(`https://ardia.dev/rpm/stable/` redirects to the latest stable release's), checked by `scripts/linux/rpm/repodata.py`
against the checksums `repomd.xml` lists and against the signed `.rpm`'s sha256 and version, with `repomd.xml` and
`.asc` the pair on the `rpm repo` line and, where gpg is installed, verified again against
`scripts/linux/rpm/ardia.asc`. A nightly's `.rpm` is signed but its metadata isn't attached, since `releases/latest`
never points at a prerelease.

For every stable, `publish.sh` runs `scripts/linux/rpm/previous-repodata.sh` on the latest stable's
`ardia-rpm-repodata-*` files. It keeps them only once every downloaded file matches the `digest` GitHub lists for
that asset, `repodata.py` finds them whole, the `.asc` verifies with `ardia.asc` (gpg: `publish` installs `gnupg` with
apt if it isn't on the runner; without it the pair is checked against the asset
digests only, and it says so), and the `.rpm` they offer is still on its release at the sha256 they give, by that
asset's `digest`. A stable without a signed `.rpm` (Linux not requested, or the `.rpm` dropped) carries them all
over, so the repository keeps offering that older release. A stable with its own repository keeps only the previous
stable's hashed metadata files (not its `repomd.xml` or `.asc`) beside its own: a client that fetched the old
`repomd.xml` just before `releases/latest` moved still finds the `<hash>-primary.xml.gz` it names. The `repomd.xml`
and `.asc` pair can still straddle the move for the seconds it takes, and then the signature doesn't match; dnf and
zypper skip the repository and get it right on their next refresh. Any check failing leaves the previous files behind
with a warning, never stopping the release: with no repository of its own, `https://ardia.dev/rpm/stable/` is then
empty until a stable ships a signed `.rpm`, which dnf skips and zypper warns about.

A dry run publishes nothing. When the `linux` job fails, usually because the release's engine key has no published
Linux engine, the Mac release still ships: `publish` warns and the release has no Linux assets until someone builds
them with `release.sh` and uploads them by hand. `release.sh` prints that upload without the `.rpm`, which it builds
unsigned, then the `sign-release.sh` step and a second upload of the signed `.rpm`, its `.sha256` and, for a stable,
the `ardia-rpm-repodata-*` files with `--clobber`, replacing the repository `publish.sh` carried over.

### The rpm signing key

The `.rpm` and its repository are signed with one RSA 4096 OpenPGP key. To make the first one:

1. run `scripts/linux/rpm/new-signing-key.sh`: it makes the key in a throwaway GNUPGHOME, writes the public key to
   `scripts/linux/rpm/ardia.asc` and `apps/site/public/rpm/ardia.asc`, and the private key to a new 0600 file whose
   path it prints. It never uploads anything;
2. `gh secret set LINUX_RPM_GPG_PRIVATE_KEY -R ardia-browser/ardia < <that file>`, then delete the file;
3. commit both public key files and deploy the site (`infra/site/deploy.sh`), so `https://ardia.dev/rpm/ardia.asc`
   serves the key dnf and zypper import.

Replacing it never adds or removes a URL: `https://ardia.dev/rpm/ardia.asc` serves every key that has ever signed
for Ardia, in one armored file, and every `gpgkey` any client was given keeps resolving. dnf5, dnf4 and zypper import
whichever key in that file signed what they fetch, and `rpm --import` of it imports all of them; checked in Fedora 43,
AlmaLinux 9 and Tumbleweed containers on 2026-11-30, for a fresh install with package and `repomd.xml` signed by the
old or by the new key, and for a system that installed from the old key alone and then upgraded once the file held
both and the release was signed by the new one. (A second `gpgkey` URL works too, but a URL that ever stops
answering makes dnf fail the whole repository, so there is only ever the one.) To rotate:

1. make the new key into scratch files, `new-signing-key.sh --public <scratch>/new.asc --private <file>`, and append
   it: `cat <scratch>/new.asc >> scripts/linux/rpm/ardia.asc`, the same to `apps/site/public/rpm/ardia.asc`;
2. commit both and deploy the site, so the one URL serves the old and the new key. Releases are still signed with the
   old key, which installs already trust;
3. set `LINUX_RPM_GPG_PRIVATE_KEY` to the new key. `sign-release.sh` signs with any key `ardia.asc` holds, so the
   next release is signed with the new key, and dnf and zypper fetch `gpgkey` and import it the first time they meet
   it (dnf asks once, or takes it with `-y`; zypper asks to trust it);
4. keep the old key in `ardia.asc` for good: older releases, and a repository `publish.sh` carries forward, stay
   signed with it. Remove a key from `ardia.asc` only when it is compromised so new installs never import it.
   Removing it from `ardia.asc` does not revoke trust on machines that already imported it: to revoke a compromised
   key on existing installs, publish an advisory instructing users to remove the key from both the RPM database
   (`rpm -qa 'gpg-pubkey*' --qf '%{NAME}-%{VERSION}-%{RELEASE} %{SUMMARY}\n'` then `sudo rpm -e gpg-pubkey-<id>`) and,
   for dnf's `repo_gpgcheck=1` repository-metadata keyring, dnf's per-repository cache
   (`sudo rm -rf /var/cache/dnf/ardia-*/pubring /var/cache/libdnf5/ardia-*/pubring`), then refresh the repository
   (`sudo dnf --refresh makecache` or `sudo zypper --gpg-auto-import-keys refresh ardia`) so only the replacement key
   remains trusted for both packages and repository metadata.

### Signed Arch repositories

[Installation and key verification](linux-port.md#installing-on-linux) cover both x86_64 channels.
After publishing a signed Linux release, Release dispatches [Arch repository](../../.github/workflows/arch.yml)
on `main`. Dry runs and releases without a signed Linux build skip dispatch. The Arch workflow has its own
status. Check its run before announcing pacman availability.

For the first publication or a retry, run `gh workflow run arch.yml --ref main -f version=0.2.51-nightly.7`
with the published version. Wait for the run and test the nightly repository before seeding stable with the
latest signed stable Linux release. This adds assets to the existing release without cutting a new app version.

1. An Arch container checks the Ed25519 signature, version, filename, digest and size before building from
   the pinned tarball as an unprivileged user. The build gets no signing credentials.
2. A separate offline container signs the package and both pacman databases with the Arch OpenPGP signing
   subkey. Retries reuse a previously signed package. A stable advances both channels where newer.
   A nightly advances only nightly. `vercmp` and the previous signed database prevent downgrades.
3. The workflow checks GitHub's digests of the uploaded package and signature before pushing all metadata
   in one fast-forward update to the `arch-repo` branch. Nginx serves stable URLs by redirecting to the
   branch and versioned release assets. Never delete packages still referenced by cached databases.
   If an upload leaves only one asset, verify the release and remove only that incomplete, unpublished
   pair before retrying. To correct a bad published package, publish a newer version.

The `engine-publish` environment allows only the `main` branch. Its separate `ARCH_SIGNING_SUBKEY` and
`ARCH_SIGNING_PASSPHRASE` secrets hold an armored `gpg --export-secret-subkeys` and its passphrase.
Keep the certification key and revocation certificate outside CI. Before the signing subkey expires,
extend or replace it with the certification key, deploy the updated [public key](../../apps/site/public/arch/ardia.asc),
have users refresh it after checking the fingerprint, and update the environment secrets before signing again.

The Arch PR test builds tiny packages with disposable keys and checks upgrades, channel ordering and tampering.
Run it locally in a disposable Arch container with `base-devel` installed and this checkout mounted read-only,
using `scripts/linux/arch/test-repo.sh`. The test changes the container's pacman keyring and installed packages.

### The AUR

Every release carries `ardia-bin-<version>.src.tar.gz`, so Arch users can `makepkg -si` from the release page without
the AUR ([linux-port.md](linux-port.md#installing-on-linux)). `ardia-bin` isn't on the AUR yet; once it is, it follows
stable releases only.

After a stable release publishes, the `aur` job moves `ardia-bin` on the AUR to it: `scripts/linux/arch/publish-aur.sh
<version> --sha256 <the tarball's digest>`, which checks the published tarball against that digest before it pushes,
and uploads the PKGBUILD and `.SRCINFO` it wrote as the `aur` artifact. It runs only when the `linux` and `publish`
jobs succeeded, and never for a nightly. It needs:

- the `AUR_SSH_PRIVATE_KEY` secret, the private half of an SSH key added to the AUR account that maintains
  `ardia-bin` (aur.archlinux.org › My Account › SSH Public Key). Without it the job warns, shows the commit and
  pushes nothing; run `publish-aur.sh` by hand then;
- optionally the `AUR_GIT_NAME` and `AUR_GIT_EMAIL` repository variables, the commit author on the AUR (default
  `github-actions[bot]`).

A dry run clones the AUR over HTTPS and shows the commit without pushing. The first real push creates the package.
The job has `continue-on-error`, so an AUR outage leaves the release run green; rerun it or run `publish-aur.sh` by
hand. The one-time setup is in [releasing.md](../../.agents/guides/releasing-reference.md#linux-package).

## Sandbox on Ubuntu

- **The restriction.** Ubuntu 24.04 limits unprivileged user namespaces through AppArmor
  (`kernel.apparmor_restrict_unprivileged_userns=1`). The engine builds `chrome_sandbox` and packages ship it as
  `chrome-sandbox`; `install.sh` (as root) and the `.deb` make it setuid root. The launcher decides before Chromium
  does ([linux-port.md](linux-port.md) › Packaging and installing).
- **In CI.** The workflow lifts the restriction on its throwaway runner before the smoke step and never passes
  `--no-sandbox`.
- **For users.** Users on Ubuntu 24.04 hit the same restriction. `sudo ./ardia/install.sh` installs and loads an
  AppArmor profile for the installed `ardia`, as Chrome's `.deb` does ([linux-port.md](linux-port.md) › Packaging
  and installing). An extracted tarball run in place says how to fix it and exits; an AppImage runs without the
  sandbox there and says so.

## Triggers and gating

- **When it runs.** On pull requests and pushes to `main` that touch what the Linux fixture suites read:
  `apps/browser`, `plugins`, `packages`, `engine`, `scripts/linux`, `scripts/lib`, `scripts/agent/locked`,
  `infra/feedback/lib`, `patches`, the workspace manifests and lockfile, the Linux setup action and the workflow itself.
  Mac-only changes elsewhere skip it. It can still be started by hand, with `exact` to require this commit's engine.
- **Gate.** Like `ios.yml`, `android.yml` and `gpui.yml`, a `gate` job runs `vouch.gate` first for a
  pull request from a fork, and both jobs need it. An unvouched author's pull request waits until a maintainer comments
  `vouch` or adds `run-ci`; `linux-engine-fixtures.yml` is in `GATED_WORKFLOWS` (`.github/vouch/vouch.cjs`), so that re-runs its
  skipped run. Pushes, manual runs and pull requests from a branch of this repository skip the gate and build at once:
  only people with write access push those branches, and the gate would only spend a runner to say so.
  A newer push cancels the run before it, on `main` too; manual runs are never cancelled.
- **Runner.** `checks` runs on GitHub's free `ubuntu-24.04` ([ci-runners.md](../../.agents/guides/ci-runners.md)).
- **No engine.** With no published engine for this commit's key or the 200 engine commits before it, `package` fails
  and says to publish one.

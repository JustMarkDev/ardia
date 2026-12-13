# Testing

`pnpm test` at the root runs every package's tests through Turbo, then the root's own `node --test` over
`extras/raycast-ardia/src/scripts.test.ts`, `scripts/**/*.test.mjs` and `apps/site/src/**/*.test.ts`. Turbo caches the
results; a cold run spends most of its time in `swift test`'s first build. Each package also runs its own:

| Package | Command | What runs |
| --- | --- | --- |
| `apps/browser` | `pnpm --filter @ardia/browser test` | Every `src/**/*.test.mjs` under the test loader (below) |
| `apps/phone` | `pnpm -C apps/phone test` | `node --test` over `src/**/*.test.ts` and `scripts/*.test.mjs`. Checks runs `typecheck` and `test` as `phone typecheck and node tests`. Screens, gestures, motion and looks are proven on a real phone or a simulator, not in tests |
| `packages/core` | `pnpm --filter @ardia/core test` | `apps/phone/scripts/bundle-shared.mjs --check`, then `src/**/*.test.ts` |
| `packages/sync` | `pnpm --filter @ardia/sync test` | `swift test`, `node --test`, the shared bundle check, the companion tests against that bundle (`test:bundle`), then the rename's launch migration end to end (`scripts/legacy-migration-e2e.mjs`) |
| `packages/import` | `pnpm --filter @ardia/import test` | `swift test` |
| `packages/shell` | `pnpm --filter @ardia/shell test` | `swift test` (the updater's channel switch among them) |
| `packages/shaders` | `pnpm --filter @ardia/shaders test` | `scripts/meadow.mjs --check` |
| `packages/ardiacore` | `pnpm --filter @ardia/ardiacore test` | `node --test` on the engine API table, page events and the WebKit page script, then the native programs in `tests/`, each compiled with `clang++` (the transfer ledger under ThreadSanitizer) |
| `extras/raycast-ardia` | `node --test extras/raycast-ardia/src/scripts.test.ts` | The AppleScript quoting and parsing |

`apps/browser` runs its TypeScript under plain Node, with the real `@ardia/shell` and `@ardia/ardiacore` code:
`src/test-loader.mjs` swaps only the native side. `expo-modules-core` becomes `src/test-native/expo.ts`, which hands
each package the fake of every native module it asks for (`src/test-native/shell.ts`, `src/test-native/ardiacore.ts`),
and `react-native` inert views: `View` renders its children and every `Pressable` a render passes is kept in
`pressables` so a test can press it (rendered with `react-dom/server`, `src/components/site/siteExtensionsManage.test.mjs`); the packages' `.tsx` files are transpiled with TypeScript on the way in (cached in
`node_modules/.cache/ardia-test-tsx`). The native surface is listed once per package, in `src/nativeModules.ts`
(`ShellNativeModules`, `ArdiaCoreNativeModules`), and the packages can only ask for modules listed there. Each fake is
typed against that list, so `pnpm -C apps/browser typecheck` fails when a native method is added, removed or changed
and the fake isn't. Tests drive the fakes through `src/test-native/index.ts` (`docs`, `chromeVisit`, `windows`,
`engineEvent`, …). One file: `node --no-warnings --import ./src/test-loader.mjs --test src/state/tabs/tabs.test.mjs` (from
`apps/browser`).

End-to-end checks need a built app and are run by hand. Each runs hidden instances through `scripts/lib/instance.mjs`
and prints one line per check (PASS/FAIL, ms), a failure's first lines, then a summary with the path of the log that
holds the rest.

| Check | Run | Guards |
| --- | --- | --- |
| Release smoke test | `.claude/skills/release/scripts/gpui-smoke.sh` (the `release` skill; CI's `gpui-update-smoke` job) | Every release, whole |
| Engine patches | `python3 engine/patches/series.py check` | The patch series reproduces the Chromium tree (`spec/engine/build.md`) |
| Native perf | `node scripts/benchmarks/desktop/native-bench.mjs --app <Release app> --out <dir>` | Launch, idle, memory, tab and window latency; the release perf gate (`scripts/benchmarks/perf/README.md`) |
| JS perf | `node apps/browser/scripts/perf/js-bench.mjs run --app <Release app> --bundle <main.jsbundle> --label <name>` | What each interaction costs the JS thread (`scripts/benchmarks/perf/README.md`) |

## CI

- `checks.yml` starts only on the paths one of its jobs reads, and a `which checks run` job (`dorny/paths-filter`)
  picks the jobs from the change: `typecheck and tests` (typecheck, the portable tests and the store
  simulator) for the workspace code; the browser's tests in six shares
  (`--test-shard=I/6`) for what those tests read, which reaches past `apps/browser` into every package, the engine
  sources, `scripts/{lib,security,windows}`, `tests/` and two docs; and `repository, vouch and
  stale tests` (`test:root`, no install) for `scripts/`, `engine/`, `.github/`, `.claude/`, the site, the release
  notes, `spec/dia-parity.md` and any test file (for the promises lock and the parity citations). A
  docs-only change (other than the parity doc), phone-app, dashboard or videos change starts none of them, unless it
  touches a test file. When the filter can't tell (an API error, a
  force push it can't diff, a pull request of 3,000 files or more) or the `which checks run` job fails, every job
  runs. `scripts/ci/workflow-paths.test.mjs` keeps the trigger paths and the filters in step, follows the meadow
  check's site imports, and fails when a Linux fixture or a root test names a file its job doesn't start on. Each share restores the TSX it transpiled last time (`ardia-test-tsx-I-of-6-…`); only pushes to
  `main` save it, so pull requests add no caches. A newer push cancels the run before it, on `main` too.
- `test:root` runs its files 12 at a time (`--test-concurrency=12` in `package.json`), so its wall time is the
  slowest file's. A root test file stays under about 30 s on a 4-vCPU runner: shrink a script's budgets through an
  environment variable it reads (`AC_LOCKED_SLICE` under `AC_LOCK_ROOT`, `APPCAST_DELTA_FETCH_PAUSE_SECONDS`) or an
  options field a module takes (`stageTimeoutMs` in the Wayland smoke's `runSmoke` options, set by `waylandOptions`),
  keeping one test on the production defaults, and split a file whose synchronous tests add up past that into
  several `*.test.mjs` files sharing a `*-fixtures.mjs` module (`guard-git`, `ci-status`, `smoke-gpui`). Node runs
  the tests in one file one after another, and a test that blocks on `spawnSync` never overlaps another even in a
  concurrent `describe`. Node sorts the files it runs by path, so their order in `test:root` doesn't decide which
  start first.
- `conventions.yml` runs the conventions check (`.agents/guides/conventions.md` › The check) on every pull request and every
  push to `main`, with no paths filter and no install, so a file in a folder no other workflow watches is checked
  too. `expiring-skips.yml` runs its expiry part every Monday and lists skips past their date, as warnings, in the
  run's summary.
- `ios.yml` runs ArdiaKit's tests with `LIBDISPATCH_COOPERATIVE_POOL_STRICT=1`, so Swift's cooperative pool never
  grows past the runner's cores. A test that blocks a pool thread (a lock wait, a sleep, a semaphore, coordinated
  file I/O, a JavaScriptCore run) or computes for seconds without suspending holds that thread from every other
  test, and their waits time out. Run blocking test work through the target's `OffMain` (a dispatch queue bridged
  back with a continuation), and mark a suite of long synchronous CPU tests `.offPool` (`ArdiaPasswordsTests`), which
  runs it on a task executor backed by its own dispatch queue. The main-actor sync suites keep their scaffolding
  (the fake Mac, the fake iCloud, the fill helper) on queues of their own for the same reason, since main is shared
  by every suite too. Check a change with the whole ArdiaKit suite under that variable and
  `--maximum-repetitions 20 --repeat-until fail`; `sample` of the `swiftpm-testing-helper` shows which test holds a
  thread.
- CI runs on GitHub's free hosted runners; only the GPUI macOS, Xcode 27, engine and release builds on the allowlist
  in [ci-runners.md](ci-runners.md) run on Blacksmith.
- `linux.yml` starts on what the Linux fixture suites read (the shared UI and the desktop
  packages' sources, the engine sources, its scripts, and the few Mac files the parity fixtures compare against,
  which `workflow-paths.test.mjs` finds in the suites and checks), not on the rest of the Mac, iPhone, Android or
  Windows native code; `windows-engine-inputs.yml` starts on the engine inputs `check_inputs.py` reads;
  `deploy.yml` starts on `main` only for paths one of its services deploys from.
- `gpui.yml` checks the GPUI workspace on Ubuntu and macOS, with native attached tests on macOS, Linux and
  Windows. The PR and release rules are in [GPUI CI](#gpui-ci).
- The heavy workflows (`ios.yml`, `android.yml`, `linux.yml`, `rust.yml`, `gpui.yml`, `engine-series.yml`) run their vouch
  `gate` job only for pull requests from forks. Pushes, manual runs and branches of this repository skip it and start
  the build at once. A newer push or pull request run cancels the one before it (`engine-series.yml` cancels only
  superseded pull request runs: each push runs on its own); manual and release runs each have their own
  group and are never cancelled.
- Jobs on Blacksmith keep their `actions/cache` entries in Blacksmith's cache (25 GB per repo, least recently used
  entries over 7 days old evicted; `blacksmith cache list` or the Blacksmith dashboard shows them). GitHub's cache
  REST API doesn't see those, so `caches.yml` prunes only what GitHub's runners and Blacksmith's macOS runners save. Caches that
  would fill a limit are saved on pushes to `main` only, and `caches.yml`'s sweep covers Gradle (`gradle-phone-`,
  which `--main-only` also deletes from every other branch), Xcode compilation caches (`xcode-cas-`), Pods (`phone-pods-`).

## iPhone password filling

Use a scratch sync chain and a development or simulator build made by
`scripts/agent/run -- apps/phone/scripts/build-sim-app <name> --commit <sha> --lab on` on a Mac. Enable simulated
Face ID through the device session, then turn on Settings › Passwords › Fill Passwords from Your Mac. Leave the
system's AutoFill providers off: the app's page-menu action must work without the old credential-provider route.
Keep all fixture data, recordings and build output in the task's temporary directory.

Focus a username or current-password field, choose Fill Password from Ardia's page menu, select the matching login
and authenticate. Record the empty form, selected origin/login, authentication, filled fields and the server's
acceptance of the exact submitted username and password. Do this in normal and Incognito tabs, after a fresh launch
and after switching tabs. A filled form or a script dispatch alone is not an authenticated login.

Refusal checks need unchanged fields: cancel authentication, navigate or reload the same URL during the attempt,
switch away and back, replace or hide a field, change its form or destination, focus a cross-origin frame, and use a
wrong host, port or HTTP origin. Stop Syncing, disable filling, Remove Passwords and Change Folder before dispatch
must invalidate the attempt; confirm a legitimate new attempt still works afterwards. Separately verify that vault
removal preserves an unrelated app Keychain item. Do not claim a dispatched WebKit call can be recalled: check its
original-document/field binding and count success only after the DOM acknowledgement.

Use the existing `ArdiaPasswordsTests` and sync-logins suites for storage, bounds and transition invariants, through
`scripts/agent/run --check` on the Mac with `LIBDISPATCH_COOPERATIVE_POOL_STRICT=1`. Follow the whole-suite and
repeat guidance above when those paths change. Screens and native input belong in the real app, not a replacement
picker or mocked fill sink. Record short action-only clips and decode them before reporting; align video timestamps
from the visible events, not input-dispatch logs alone. State the exact commit/build and which configurations passed,
failed or were not run. Simulator Face ID and Keychain checks do not prove hardware ACLs or signed-device behavior.

## The Mac app (GPUI)

The Mac app's tests are written in Rust. `scripts/gpui-checks.sh` runs the Rust checks locally, and
`scripts/check-fast.sh` runs the quick subset (`.agents/guides/gpui-checks.md`). View tests render
without a window (`ARDIA_SHOTS=<dir> cargo test -p ardia-ui --test shots`), the configuration matrix runs every layout
and mode (`scripts/agent/config-matrix`), and a hidden instance is driven through its control socket
(`spec/control-socket.md`; `ARDIA_TEST_INPUT=1` for real mouse and keys) and CDP for pages. The React Native Mac app's
harnesses (`apps/browser/scripts/*-test.mjs`, the ArdiaCore acceptance run) were deleted with it; git history keeps
them.

### Desktop state benchmarks and models

Measure history writes through `BrowserStore::dispatch_at` with earlier snapshots alive. Timing only
`History::record_visit` on an unshared value hides the copy cost of a real title update. Alternate the
same test binary source on the base and candidate builds, with one timing run at a time.

```sh
ARDIA_RUNTIME_BENCH=1 scripts/agent/run --local -- cargo test --release -p ardia-state --test hot_path_scale bench_history_store_snapshots -- --nocapture
ARDIA_RUNTIME_BENCH=1 scripts/agent/run --local -- cargo test --release -p ardia-state --test tab_membership tab_membership_scale -- --nocapture
z3 crates/ardia-state/tests/previously_active.smt2
z3 crates/ardia-ui/tests/store_link.smt2
z3 crates/ardia-app/tests/renderer_sleep.smt2
```

The Rust suite checks five-step history traces against an ordered map and bounded tab-close sequences
against the list-based selection rule. Z3 should return `unsat` for the separate model of candidate ranking.
It checks pairwise equivalence and associativity for arbitrary timestamps. Candidate filtering, window order
and special cases such as splits stay covered by the Rust tests.

The store link model should return `unsat` twice. While the receiver is live, each pending batch has
exactly one wake being sent, queued or received. Merging preserves the latest snapshot by revision,
including ties, and combines topics and progress flags independently of grouping. The Rust tests
exercise ID ordering, snapshot release, reentrant delivery and receiver shutdown.

The renderer sleep model should return `unsat` twice. It checks the four-request budget, that
fast follow-ups require progress and a backlog, and that a retry keeps its place between tabs
already waiting and later arrivals. The Rust lifecycle tests exercise real planning with a
mock engine. Measure group duplication with both idle and loaded sources. Count actual Chromium
processes, confirm only the selected copy opens, and measure its first paint separately.

Chromium reports each task group's process footprint on every task in that group. The legacy
`perf_memory.total_mb` adds task rows, so shared renderers can inflate the total. Use the native
benchmark's process tree footprint for before-and-after memory measurements.

## Test instances

Launch the Mac app hidden with `open -g -n --env ARDIA_BACKGROUND=1 --env ARDIA_DATA_DIR=<dir> <app>`, or a script
with `launch(app, { instance, test, trace, switches })` in `scripts/lib/instance.mjs`. `ARDIA_BACKGROUND=1` and a scratch `ARDIA_DATA_DIR` make an instance a test instance;
`ARDIA_INSTANCE`, `ARDIA_TEST` and `ARDIA_TRACE` carry the rest. Every variable, key and trace area is in
`.agents/guides/architecture.md` › Launch variables; what some of them do in more detail:

- **CDP and the profile gate.** CDP (`--remote-allow-origins=*`), argv and `chromiumSwitches` reach Chrome only on its
  mock keychain (a scratch `ARDIA_DATA_DIR`, or an ad hoc build). A team-signed build on its real data dir ignores
  them, and its browser process removes every switch that would open the profile to outside control, however it's
  spelled, at startup and again once chrome://flags have become switches, and unsets `SSLKEYLOGFILE`
  (`ac_main_delegate.cc` `kSwitchesThatOpenTheProfile`; `--trace profileGate` logs the parsed and gated command lines
  both times, `--test applyProfileGate` applies the gate on the mock keychain too).
- **`reauth=granted`** (engine `ac_reauth.cc`) grants macOS re-auth requests in background mode (otherwise refused,
  each reported as `reauth.requested`). Like every `ARDIA_TEST` key it counts only in a build that isn't signed for
  distribution, on a scratch data dir and Chrome's mock keychain, so it can never reveal what the real "Ardia Safe
  Storage" key encrypts; a Developer ID build refuses every request in background mode.
- **`contextMenu`**: context menus go to the host instead of the screen; the menu is written to
  `<data dir>/context-menu.json`, the pick read from `context-menu.json.pick` runs on the model that owns it, logged as
  `[ardiacore-menu]` in the system log.
- **`appMenu`**: the app's own menus (packages/shell `showMenu`: the sidebar's, the reload button's, the profile, bookmark,
  history, download and extension menus) are written to `<data dir>/menu.json` as the items JS built, and resolve with
  the id in `menu.json.pick` (read and deleted; an id that isn't an enabled item, or no file, resolves `null`, as a
  dismissed menu). Write the pick before the right-click (`windows.dev` `click:<x>,<y>,right`).
- **Interface size.** `--arg=-interfaceScale --arg=1.25` starts an instance at that scale: native reads it before the
  first window, and JS keeps it as long as the data dir never chose a size (once `interfaceScale` is chosen, the saved
  value wins and is pushed to native at launch). Live: `ac.store.getState().updateSettings({ interfaceScale: 1.25 })` (the setting's own path: JS, native and
  storage; calling `ArdiaApp.setInterfaceScale` directly changes native only and leaves JS at the old size), or
  through the Settings row with `--test appMenu`: write the percent (`125`) to `menu.json.pick` and
  `ac.shell.devClick("settings", { label: "Interface size" })`; `{ label: "Back to 100%" }` resets. `ac.interfaceScale`
  in the dev harness has the current scale, `pixelRatio` and `hairline`. For a real 1× backing scale (pixel checks),
  add `--arg=-AppleMagnifiedMode --arg=YES` (low resolution mode, `devicePixelRatio` 1). Dev clicks and `windows.dev`
  points are root points.
- **`applePasswordsPanel`** (macOS system Passwords panel test hook): background mode only logs
  `[ardiacore] system passwords panel (background mode, not shown)` for the key and Edit › AutoFill › Passwords…; with
  this key it sends AppKit's `_handleInsertFromPasswordsCommand:` for real and logs the first responder, the target and
  whether AppKit took it (`log show --predicate 'eventMessage CONTAINS "system passwords panel"'`). Apple's panel
  belongs to another process and can show on screen, so use it only with the screen locked or the owner's OK. After a
  send it logs `held=1`: AppKit's own show-or-hide pass is held for 1.5 s, since its delayed dismiss used to cancel a
  panel still opening. A pass skipped meanwhile runs once when the hold ends (`hold ended, replaying …`), and the hold
  ends at once if the send is refused or focus leaves the page (`hold ended early`). It then compares the Passwords
  panel windows on screen with those there before the send, at 0.6 s and again at 1.5 s, and logs `seen`, `missing`
  (reported as `noPanel`, which opens nothing in Ardia) or `unchecked` (another app's window names were hidden). Every
  refusal logs `refused reason=<reason> via=<badge|menu> field=<username|password|code|other>`.
- **`systemPanelRace`**: right after sending the Passwords command, runs AppKit's
  `_showOrHideAutoFillForCurrentTextInputContextIfAppropriate` at once, while Ardia is still active: the ordering that
  lost the panel before the hold. Use it with a visible instance to check the panel still shows.
- **`appDialog`**: `confirm` and `prompt` write their options (and `kind`) to `<data dir>/dialog.json` and answer from
  `dialog.json.pick` (deleted): `confirm` (with `,suppress` to tick the suppression box) or anything else to cancel; a
  prompt's answer is the text, empty to cancel. With no pick file they run as usual (background mode cancels).
  `apps/browser/scripts/menus-test.mjs` drives both.
- **`fakeFullScreenMs`**: length of the acted-out full-screen transition (the window takes the screen's frame as it
  starts and its old frame back on the way out, as AppKit does). Dev actions (`devWindow`): `fakeFullScreen:<1|0>[:<ms>]`,
  `fakeFullScreenMs:<ms>`, `fakeOcclusion:<visible|occluded|off>` (macOS's occlusion state; a test window otherwise
  counts as seen), `fakeFullScreenOcclusionMs:<ms>` (acted transitions occlude the window, visible again `<ms>` after
  they end, as a real Space animation), `pageCover:<1|0>` (the page's picture over it through transitions,
  `ArdiaPageCover`; 0 is 0.2.30's behaviour), `fullScreenProbe:<ms>` then `fullScreenProbe` (per display frame, what
  an in-process render of the window, all AppKit's transition shows, has in the page's place: an 8 × 6 colour grid,
  uniformity, covers; acceptance `fullscreen-transition-picture`).
- **`pipSelfTest`**: on the first PiP window, `close` / `backToTab` click Chrome's buttons (`pip-button-selftest.json`:
  closed, the prevents-activation tag, app activations), `hover` holds the controls up (`pip-hover.json`, `pipHover`),
  `style` runs the style self-test (`pip-selftest.json`), all in the data dir.
  `tabs.devPictureInPictureAction` also takes `alpha:<0–1>` (WindowServer alpha, so a hidden run's PiP window can be
  captured with `screencapture -l`), `mouse:<moved|down|dragged|up>:<x>,<y>[:<clicks>]` (top-left points; the click
  count defaults to 1), `stash` and `handle` (toggles the stash handle's hover), `skip` (JSON: the last click skip's
  seconds, point and click count, and how many there were) and `skip:<seconds>` (the click skip's own path),
  `pinch:<total factor>,<steps>,<hz>` (a pinch replayed through the stand-in), `pinchStats` (JSON: how many times the stand-in
  moved and how far apart), `standIn` (the stand-in's window number while one is up),
  `interactive` (test instances: shows a hidden run's PiP window and lets it take the pointer, for real-pointer checks with
  `peekaboo move`), `resizeCursor` (JSON: AppKit's resize direction at points along each edge and the cursor we'd show,
  with counters) and `resizeCursor:<on|off>` (turns the edge resize cursor on or off, for before/after runs).
- **`allowOcclusion`**: macOS posts no occlusion change for a window a band below normal, so minimizing and
  deminiaturizing post one for it (the page goes hidden as in a user's minimized window).
- **The `ardia` command** (`cliHome`, `cliBinDir`, `cliUrl` (`file://` works), test `cliInstallScript`, test
  `bundledPlugins`): on macOS a test instance links built-in plugins' programs only into `cliBinDir`, takes its program
  registry from the bundled manifests' `claim`s, and adopts an old install only from `cliHome`, so it never touches the real home; give it the plugin folder with
  `ARDIA_TEST bundledPlugins=<dir>` (`scripts/release/official-plugins.py bundle <dir>` for the pinned ones, or
`plugins/cli/build.sh <dir>` in ardia-browser/plugins for a local one), since a Debug build bundles none. On Linux a
  test instance installs or upgrades only with the first two set. Its
  `--remote-debugging-port` makes the "Let the ardia command control Ardia" setting stand aside; test that setting in an
  instance launched without one.

`ARDIA_BACKGROUND=1` changes:
- **Activation:** the process is BackgroundOnly and every activation path is refused and logged to
  `$ARDIA_DATA_DIR/activation.log` (`ArdiaActivation.mm`). File panels never show: they answer with the paths in
  `$ARDIA_DATA_DIR/file-chooser.txt` (one a line, consumed), or cancel. Context menus are reported, not shown.
  It reads as active all the same (`-[NSApplication isActive]`, the one fake), and AppKit's key window follows as in an
  active app: the window made key is key and its notifications go out, so focus runs production's path. A check
  plays the user leaving for another app with `devWindow(n, "fakeAppActive:0")`. Metal views act as in the key
  window too (the New Tab intro plays in it).
- **Clicks:** `devWindow(n, "mouse:<down|up|dragged|moved>:<x>,<y>[,<clicks>]")` posts one event to the queue as the
  window server would (x, y from the window's top left), so a text field's mouse tracking sees its own mouse-up; a
  script times the up itself. AppKit still keeps an inactive app's first click on unselected text or a page to
  itself: `devWindow(n, "fakeActiveClicks")` lets them through, as in the active app. `devWindow(n,
  "responderChanges")` lists the first-responder changes since the last call with their stacks (who took a field's
  focus). `devWindow(n, "hoverProbe:responderNil:1")` resigns the first responder (`:0` only reads it), and
  `"hoverProbe:check:<x>,<y>,click"` runs the hover probe as a click there; `"hoverProbe"` lists the episodes it emitted.
  `"hoverProbe:watch:1"` turns on the click and move watch in a hidden instance (`:0` turns it off), so a `devClick`
  after `responderNil:1` goes through the same path as a user's click.
  `"hoverProbe:cover:<how>:<x>,<y>"` lays a test view over the page at that point and answers with the class the window
  hit-tests there: `rn` is a React view at alpha 0 (it takes no hits, so the page answers), `rnShown` a React view at
  full opacity and `clear` a plain AppKit view at alpha 0 (both block the page), `off` removes it;
  `"hoverProbe:seeThrough"` lists every see-through view still covering the page.
- **Windows:** they stay behind every other app's windows: each window's level is set a band below normal (normal at
  CoreGraphics layer -1000000, floating at -999997…; `-level` answers the one asked for), so no ordering, activation
  attempt or AppKit reshuffle lifts one over the owner's, the app's own keep production's order, and Mission Control
  leaves them out (`ArdiaActivation.mm`). `[NSApp activateIgnoringOtherApps:]` and `activate` are refused and
  logged. With `ARDIA_INSTANCE` `allowOcclusion` a window the owner's cover is really occluded.
  Full screen is acted out (no new Space); windows answer NO to `-[NSWindow isOccluded]`, so a covered
  window shows a tab at once instead of after Chrome's 1 s delay, with `--disable-backgrounding-occluded-windows`;
  PiP windows stay at alpha 0 and click-through; the drag preview stays above its own window only.
- **Media:** `--mute-audio` (Chrome then reports no tab as audible, so the speaker never lights; the ArdiaCore
  acceptance run sets `allowAudio` with `--disable-audio-output`, so Chrome still hears its -60 dBFS fixtures and the speakers get nothing), no intro music, `--use-fake-device-for-media-stream` with the microphone kept on a fake
  input (`ac_fake_media.mm`), and `--disable-modal-animations` (a locked screen never ends a dialog's close animation).
- **Other:** macOS re-auth prompts never show; requests are refused unless `ARDIA_TEST` `reauth=granted` in a build that
  honours it (above). Nothing system-wide changes: Set as Default (onboarding, whose checkbox starts unticked, and
  Settings), Chrome's own default browser, scheme and file type setters, Add to Dock and Launch at Login are no-ops
  that log a line (`ArdiaSystem`, `chromium-background-instance-no-default-handlers.patch`).

A scratch `ARDIA_DATA_DIR` holds Chrome's user data and the app's documents, its defaults, keychain items and
Sparkle state; Chrome gets `--use-mock-keychain`; update checks are off without
`updateFeed`; a Release build's telemetry is tagged `test`, and the release-notes page stays closed
unless `releaseNotes`.

A Release or RC build starts the dev harness (`dev-eval.js`) only when `$ARDIA_DATA_DIR/perf-probe` exists in a
test instance (`src/state/app/perfProbe.ts`): `: > "$ARDIA_DATA_DIR/perf-probe"` before launch, as
the React Native `smoke.sh` on `release/legacy-desktop` does.

Input and capture hooks on `ac.shell`, from the `ArdiaDev` module (Debug builds only: in a Release build the module has no functions), for driving
the app as a person would rather than writing a new helper:

| Hook | What it does |
|---|---|
| `devKeyEquivalent(windowId, { key, keyCode, modifiers, focus, asKey })` | Presses one shortcut through the window's real key path |
| `devTypeKeys(windowId, text, interval)` | Types text into the focused field, a key every `interval` ms; resolves with per-key timings |
| `devMenuCommand(command, arg)` | Fires a menu command as if picked from the menu bar |
| `ArdiaDev.devMenuItems(title, path?, asTitleBar?)` | A menu bar menu's items as AppKit has them, its own included (Window › Fill, Move & Resize…); `"tiling:<windowId>"` is the window's green-button menu and whether AppKit tiles it; `path` picks an item; `asTitleBar` delivers it as the green button's menu does, `NSApp.sendAction` to the item's own target (a submenu's parent sends `submenuAction:` to its menu) |
| `ArdiaDev.devPostKey(windowId, key, keyCode, modifiers)` | Posts one key press to the app's event queue (`"menu:<key>"`: straight to the menu bar's key equivalents). System hot keys (fn-⌃ tiling) can't be posted |
| `devSnapshotWindow(windowId, path, transparent?)` | Writes the window's layers to a PNG in-process (works with the screen locked; `false` = failed) |
| `devRenderIntroMusic(cues, path)` | Renders the onboarding intro music to an audio file, for a video's soundtrack |

## Hover never moves anything

A control that shows on hover (a row's ✕, a live folder's refresh, Show in Finder) goes in a `HoverSlot`
(`components/ui/HoverSlot.tsx`): the slot keeps the width of what it shows at rest, at least the control's, and the control
lies over it. A slot that takes room only on hover (`reserve="hover"`) and shows nothing at rest mounts no view until the hover,
and the check counts it as opening from no width. `useHover` and `useRowHover` mark their handlers, and the dev harness's `ac.hoverShift.check({ scopes })`
(`src/components/ui/hoverShift.ts`) hovers each marked view inside the named components in turn, measures every view under its
parent before and while hovered, and returns what moved or resized; only a HoverSlot's inside may change.
`hover-shift-test.mjs` runs it on the sidebar (with groups, a live folder and its open items), the tab strip and the
downloads popover, and fails on any shift. Run it after changing anything a hover touches.

## What's kept, and why

The suite was cut from 412 unit cases to 82 on 2026-10-01. A case stays when breaking what it guards would
lose or leak data, or when the bug is invisible by eye and has shipped before.

| File | Kept | Why |
| --- | --- | --- |
| `apps/browser/src/state/browser/privacy.test.mjs` | Private windows and incognito: nothing in `session.json`, `downloads.json` or favicon files, no history, no closed-tab records, no dragging tabs across; history time-range clearing; profile deletion queues Chrome's data and keeps shared data | Privacy and data loss. 0.2.11 shipped private tabs saved to disk and a deleted profile's data left behind |
| `apps/browser/src/state/session/session.test.mjs` | v1 → v2 migration; `hydrate` repairing a damaged session; reopened windows keeping back/forward (0.2.12); shared profile data across a reload; `history.json`'s hand-written serializer; pinned tabs unloading on ⌘W, parking with a closed window, coming back once, surviving a relaunch (0.2.2, 0.2.8) | Session and history persistence |
| `apps/browser/src/state/tabs/tabs.test.mjs` | Opener placement and close → activate rules; group contiguity; broken splits dropped; clean-up and abandoned New Tab cleanup never closing a window or the shown tab; Chrome's echo of the app's own tab switch; an extension's default search engine; the mini player staying closed (0.2.12) | Core behaviour that's hard to see by eye |
| `apps/browser/src/state/tabs/navigation.test.mjs` | Back on a tab a link opened, with no history of its own, closes it and shows the opener (opened in front, and opened behind then switched to); back on the first of two links opened behind shows the opener, not the other link; a page with history, a pinned tab, a tab with no opener and a tab whose opener is gone all stay; back does nothing on a link-opened tab whose opener closed, even when the opener's opener adopts it, while a link opened in a split pane closes back to its opener like any other; a tab opened by hand beside the current one (nextToCurrent placement) offers no back-close once it has a page; back on a Peek with no history of its own ends the Peek and shows the tab it was opened from (a Peek whose page has history goes back in the page instead, a Peek opened from a pinned tab leaves the pin alone, and a Peek expanded into a tab closes back to its opener like any other link-opened tab) | #857: Back was a dead end on a tab a link opened |
| `apps/browser/src/components/omnibox/inline.test.mjs` | Every interleaving of typing and inline completion; stale completions never applied | 0.1.6: fast typing dropped or reordered letters |
| `apps/browser/src/state/sync/adapters.test.mjs`, `engine.test.mjs` | Bookmark delete-vs-add and move cycles, parked pinned tabs, passwords (newest wins); a crash right after a batch lands; nothing published before its journal is on disk | Sync data loss (0.2.11) |
| `apps/browser/src/state/sync/pairs.test.mjs` | Two in-memory Macs, every ordered pair of pinned-tab edits (pin, unpin, re-pin, row/tile, moves into groups, new groups, group unpin/re-pin/delete/restyle, rename, loaded pages, a member's page, a trip away and back, and a page copied to a new mirror before its window closes, profile moves) and lifecycle steps (park and reopen, a mirror window, a relaunch through the saved session, a snapshot collecting tombstones 46 days on) in six schedules (one after the other, concurrent, concurrent with a third Mac running the shipped 0.2.38 pinned adapter and scope from `fixtures`, either Mac's log delayed, a third Mac joining from the folder after B's delayed log, A's first log 44 days late while B compacts and a third Mac joins from that snapshot, without the ops that compact again), 7,402 runs in about 8 s: all Macs converge on the same pins, names, icons and group styles, every record names a group that exists, nothing pinned or kept regular is lost, the Mac that unpins a group keeps it, windows, splits and groups stay whole and ordered, each edit's outcome holds (renames, restyles, the page a Mac navigated to is sent, the later explicit choice), and nothing is sent once settled. Fourteen more cases: a member waiting for a group that never comes stands alone after 90 days on an idle Mac; seven page changes (a member navigated behind another window, copied to a new mirror whose window then closes, copied to a third window, a new group's mirror navigated before its first sync, navigated and unpinned then re-pinned elsewhere, a tile navigated then moved into a group, a mirror copy navigated in front), each with and without an edit from the other Mac, sent exactly as the shipped 0.2.38 adapter sends them, checked side by side; a Mac keeps the regular group it unpinned when the other restyles the pinned one; and, as documented in `packages/sync/sync.md`, two Macs showing a pin at different pages, the page-change-versus-unpin conflict and three compaction residuals. The settle checks let a pin two Macs show at different pages keep sending; anything else must go quiet | Concurrent pinned-tab sync (0.2.40) |
| `apps/browser/src/state/telemetry/sanitize.test.mjs` | URLs, hosts, paths, user names, quoted text, emails, dev hosts and NSException reasons never leave the Mac | Privacy: telemetry must never carry what the user browsed |
| `apps/browser/src/boundaries.test.mjs`, `hostileInputs.test.mjs`, `state/site/hidingRuleSink.test.mjs`, `packages/ardiacore/tests/page-script-synthetic-input.test.mjs` | Every place page, sync, other-app, plugin or socket data enters the browser is in the boundary table with its guard; one shared list of hostile inputs through each guard, checked at the sink; picked hiding rules compile under the pinned uBlock Origin to one plain cosmetic rule; the page script ignores made-up input (`scripts/security/security-testing.md`) | 0.2.48: a picked selector with a line break became an extra filter line |
| `packages/core/src/url.test.ts` | Typed text → URL (`resolveInput`, `fixupUrl`); IDN homograph spoofing stays punycode; tracking parameters stripped without touching the rest; `ardia://` shown, never `chrome://` | URL parsing and security |
| `packages/core/src/suggest.test.ts` | Inline completion never fills a long sign-in URL; free text never autocompletes; open tabs switchable; frecency ranking; a newer fetch aborts the older one | Omnibox ranking |
| `packages/sync` | The 9 convergence cases above, and the crypto's 5 (`packages/sync/sync.md` › Tests) | Sync correctness and encryption |
| `packages/import/tests/ImportTests.swift` | Importing never writes to the source profile, never leaves its data folder, decrypts logins only with the right key and only after consent | Another browser's data and secrets |
| `extras/raycast-ardia` | Tab and profile ids, and what's typed into New Tab, are quoted in the AppleScript it sends; its answer reads back into the right tabs and profiles; a profile name matches whole, then by a start only one profile has, ignoring case, and a start several share names them instead of picking one | Script injection; New Window opening the wrong profile |

## Promises: the tests that guard closed bugs

`scripts/ci/promises.lock` holds each regression test that guards a closed bug to what it was when the bug closed.
One tab-separated line per promise: the closed issue, a hash, the test file and the test's name (its describe path,
`outer › inner`, when the name alone isn't unique in the file; a name is found with its whitespace changed too). The
hash covers the test's source, a Swift test's attributes, and the head of every block it sits in: a loop and the
list it walks, a `describe.skip`, an `if` around it, a Swift `@Suite(.disabled())`. Also covered: a guard in front of the test
(`if (…) test(…)`), a suite's options (`describe("…", { skip: true }, …)`) and a Swift `#if` around it. Not
covered: data a test reads from outside those (a table defined above the loop), `before`/`beforeEach` hooks and
other setup, and the code that runs before a test registers (a `try` around it); an edit there needs no `--update`,
so a reviewer reads those changes by eye. Whitespace, comments, trailing commas and quote style don't
count, so reformatting is free; semicolons do, and a line break after `return`, `break`, `continue` or `throw`
counts as one. node:test `test(…)` and `it(…)` in JavaScript, TypeScript and TSX, XCTest `func test…` and Swift
Testing `@Test` functions can be locked.

`scripts/ci/promises.test.mjs` (the repository job, which runs on any test file change) fails when a locked test is
deleted, renamed or its body changes. To change one on purpose:

- the test still guards the bug: `node scripts/ci/promises.mjs --update <issue>` records the new hash, and the
  lock's diff shows the reviewer which promise moved;
- it moved or was renamed: fix its file or name in the lock, then `--update <issue>`;
- it no longer holds (the feature went): delete its line and say why in the pull request.

A fix for a bug adds its regression test with `node scripts/ci/promises.mjs --add <issue> <file> "<test name>"`
once the issue closes. The seed (2026-11-22) is 168 tests for 85 closed bugs: the #857 rows above, every test
whose name cites a closed bug's issue (the store simulator's #2175 case too, whose body also pins three open bugs
and so changes when they're fixed), and the tests a closing commit added for its bug, without the telemetry counts,
perf harnesses and incidental tests those commits also brought. `node scripts/ci/promises.mjs` checks
the lock in about 0.2 s.

`spec/dia-parity.md` cites tests the same checked way: a code span holding the test file's repo path, or
`path#test name` for one test in it (Python `test_*.py` files by path only). `scripts/ci/parity-tests.test.mjs` fails when a cited file or test is gone or a
test file is named any other way (a bare name, outside a code span), and `node scripts/ci/parity-tests.mjs --list`
prints each row with its tests.

## What went, and why

| Removed | Why |
| --- | --- |
| Spring, rubber-band, capsule and layout constants (`swipeMotion`, `stripGroups`), group naming and labels, numbered tabs, release-note postcard timing, favicon index bounds | Pin exact constants or formatting; a visual check catches these |
| Calculator, quick-create commands, Tab-to-search, text fragments, custom engine validation, most `appUrls` cases | Small pure helpers whose failure is visible the moment you use them |
| Live folders (GitHub, Meetings), Little Ardia, splits beyond integrity, organize beyond clean-up, OTLP encoding | Feature detail rather than data or security; covered by use |
| The rest of `pinnedClose`, `openers`, `idn`, `suggest`, `sanitize`, sync and import | Variations of a kept case |
| `profile-pager-race-test.mjs` | Loaded the pager's source with its dependencies mocked; `profile-swipe-test.mjs` runs the same races against the real app |
| `profile-motion-stall-test.mjs`, `profile-swipe-replay.mjs` (and the owner's trackpad recording) | One-off investigation harnesses for the native pager, done in 0.2.18 |
| `packages/import/src/index.test.ts`, Swift tests for file imports, Firefox and Chromium parsing (Dia tabs have tests again: `DiaTabsTests.swift`) | The JS wrapper is a thin bridge; parsing failures show in the importer's own result |


## GPUI CI

CI runs these checks on every PR, so running them locally before pushing is optional. When you have the
toolchain, `scripts/gpui-checks.sh --touched fmt lint clippy test` runs them for your Rust changes, and the
opt-in push guard records the Rust inputs and directly changed crates that Clippy and tests checked. Pass
`--crates all` for the complete local suite.

GPUI PR tests include changed crates and their workspace reverse dependents. Shared inputs such as
the workspace manifest, lockfile, vendored GPUI or workflow trigger the full suite. Formatting,
the pattern lint and Clippy run on each GPUI PR. The app bundle runs for packaging inputs. Linux and
Windows attached checks are skipped when every changed path is macOS-only. Pushes to main that touch
`gpui.yml`'s paths, and every release tag, run the full GPUI matrix; a newer main push cancels the run before it.
Release preflight requires a passing full run for the commit being built, or, when gpui.yml skipped that commit
because it touches none of those paths, for the newest main commit before it with the same GPUI sources.

Ubuntu and macOS jobs use nextest, one process per test. Windows lists each test binary and runs
its tests in process, in small exact-name libtest chunks dealt round-robin to one worker per core,
because a process per test costs about 60 ms there and cancels out the parallelism. Either way a
sweep that runs for a minute holds one core while every other test finishes around it. Split such a sweep into one test
per case or part, with a test that proves the parts still cover every case (`config_matrix`,
`nested_fold` and `command_routes` show the pattern). Windows runs `race_lab::` chunks first and two at a time.
The 4-vCPU Windows runner is the slowest GPUI lane, so `GPUI Windows (x64) build` compiles the test binaries
once (`gpui-tests.py windows-build`), packs every test, harness and non-test binary, workspace cdylib and
workspace build-script `OUT_DIR` (the `gpui_windows` debug shaders, the `fake_engine` DLL) into one zstd tar beside a
`manifest.json` of their repo-relative paths, then runs the doctests (after the pack, so a doctest rebuild can't
change a file tar is reading), uploads the archive as `gpui-windows-tests`, and saves the cache. The `GPUI Windows (x64) shard k` matrix jobs then run no Rust toolchain: each unpacks the archive
into the same `D:\a\ardia\ardia` checkout (the binaries carry compiled-in `CARGO_MANIFEST_DIR` and `OUT_DIR`
paths, so the manifest refuses any other root), lists the same chunks and runs chunk `k` of every `n`
(`--archive ... --shard k/n`). Shard 1 reports the build's doctests, the second shard (or a lone one) runs the
`gpui_windows` checks (window icon, foreign window shade, window frame, taskbar icon, file dialogs, shadow knockout,
`GPUI_WINDOWS_CHECKS` in `gpui-tests.py`, each with its exact passing count) from the built lib test binary
whenever `gpui_windows` is tested, and the last shard runs the attached harnesses. The `GPUI Windows shards` job
fails when the build or any shard failed, and checks the shard reports: one report from every shard, one shared
test inventory, and every listed test passed on exactly one shard. A chunk that takes a minute or more prints its
test names.
Linux already runs every portable test, so a pull request runs only the Windows tests its diff can change
(`windows_tests` from `scripts/ci/gpui-plan.py`). `all`, every test and harness of the Windows crates in scope
(four shards on `main`, release tags, and `full-ci`; one shard when a pull request changes Windows-specific files,
Windows-gated hunks, parent modules, `cfg!` fallbacks, or `build.rs` target branches so ungated behavior tests in
the affected crates run on Windows); `focused` (`--harnesses focused`), one shard of Windows-specific tests
(including `not(unix)` and `cfg!` fallback branches) plus `gpui_windows` and `attached_windows` when a shared PR
touches workspace, GPUI, or desktop harness files without Windows-specific code — focused runs skip doctests, while
full runs still run them on shard 1; `none`, no Windows runner and a passing `GPUI Windows shards`
notice, for the rest. `main`, release tags, explicit `--full` runs and a pull request labelled `full-ci` (read live on a re-run) run `all` across four shards; a workspace-wide PR plan (such as a `Cargo.lock` change) sets `full = true` for crate scope while keeping one `focused` Windows shard unless Windows-specific code changed.
`GPUI Linux (x64)` is one job on a 32-vCPU Blacksmith runner that builds the test binaries once, runs them with
nextest across every core, the doctests, the full-run shadow knockout and the attached harnesses, and saves the cache
(`--shard 1/1`; `gpui-tests.py` still takes `--shard k/n` with nextest's `--partition count:k/n`).
`GPUI Linux shards` checks its report the way the Windows job does, and the GPUI crates job needs it and reads the
report.
macOS runs `webkit_native`, `webkit_tab_stores` and each `scale` part (`ARDIA_SCALE_PART`: owner with
4x, auto-hiding sidebar, tabs on top) in a lane of its own beside nextest, runs the
other standalone harnesses after it one at a time, and runs Clippy beside the test build (after it on a runner
with fewer than 6 cores, and stopped at once when the build fails) into
`$RUNNER_TEMP/clippy-target`, cached under its own `gpui-macos-clippy-` key so the shared `target` cache stays
lean. Add a harness to a parallel lane only when it uses its own scratch dir and port and never
takes key focus. The GPUI crates
job checks the inventories against the passing reports. Tests already marked ignored are counted
separately. `GPUI Linux (x64)` and `GPUI lint (Linux)` run on `blacksmith-16vcpu-ubuntu-2404` and
`blacksmith-8vcpu-ubuntu-2404` with Blacksmith's cache; `GPUI lint (Windows)` cross-compiles on
`blacksmith-8vcpu-ubuntu-2404` with `cargo-xwin`, `GPUI Windows (x64) build` runs on
`blacksmith-8vcpu-windows-2025` with Blacksmith's per-commit cache, and its shards unpack the build archive on
free `windows-latest`. `GPUI macOS (native)` runs on `blacksmith-12vcpu-macos-27`
and the bundle on `blacksmith-6vcpu-macos-27`; those and the Windows test build skip a draft pull request unless it's labelled `full-ci` or `land`; marking it
ready for review runs them, and the Land gate refuses a draft. The Agent check workflow reads the macOS cache for
its Xcode version.

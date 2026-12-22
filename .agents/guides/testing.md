# Testing

`pnpm test` at the root runs every workspace package's tests through Turbo, then the root's own `node --test` (`test:root`
in `package.json`) over `extras/raycast-ardia/src/scripts.test.ts`, `scripts/**/*.test.mjs`, `engine/*.test.mjs`,
`packages/ardiacore/tests/*.test.mjs`, `apps/site/src/**/*.test.ts`, `apps/docs/scripts/*.test.mjs` and
`apps/browser/src/boundaries.test.mjs`. Turbo caches the results; a cold run spends most of its time in `swift test`'s
first build. Each area also runs on its own:

| Area | Command | What runs |
| --- | --- | --- |
| `crates/` (GPUI desktop) | `scripts/gpui-checks.sh --touched fmt lint clippy test` | Formatting, pattern lint, Clippy and Rust tests for touched crates (`.agents/guides/gpui-checks.md`) |
| Conventions & invariants | `node apps/browser/src/conventions.test.mjs` and `node --test scripts/gpui-invariants.test.mjs` | Repo-wide conventions, dead agent-doc path check, dated skips and GPUI/Rust static invariants (`.github/workflows/conventions.yml`) |
| Verus proofs (PDD Kit) | `pdd-kit tool verus trust --crate crates/ardia-sync-merge` | Verifies each crate with `[package.metadata.verus]`, its SPOTs and refuted twins, and requires a justified trust account (`.agents/guides/formal-verification.md`, `.github/workflows/verus.yml`) |
| `packages/core` | `pnpm --filter @ardia/core test` | `src/**/*.test.ts` |
| `packages/sync` | `pnpm --filter @ardia/sync test` | `swift test`, `node --test`, then the rename's launch migration end to end (`packages/sync/scripts/legacy-migration-e2e.mjs`) |
| `packages/shaders` | `node packages/shaders/scripts/meadow.mjs --check` | Generated meadow shader check |
| `packages/ardiacore` | `node --test "packages/ardiacore/tests/*.test.mjs"` | Engine wiring, uBlock Origin filters/scriptlets and Chromium helper tests |
| `extras/raycast-ardia` | `node --test extras/raycast-ardia/src/scripts.test.ts` | AppleScript quoting and parsing |

End-to-end checks need a built app and are run by hand. Each runs hidden instances through `scripts/lib/instance.mjs`
and prints one line per check (PASS/FAIL, ms), a failure's first lines, then a summary with the path of the log that
holds the rest.

| Check | Run | Guards |
| --- | --- | --- |
| Release smoke test | `.claude/skills/release/scripts/gpui-smoke.sh` (the `release` skill; CI's `gpui-update-smoke` job) | Every release, whole |
| Engine patches | `python3 engine/patches/series.py check` | The patch series reproduces the Chromium tree (`spec/engine/build.md`) |
| Native perf | `node scripts/benchmarks/desktop/native-bench.mjs --app <Release app> --out <dir>` | Launch, idle, memory, tab and window latency; the release perf gate (`scripts/benchmarks/perf/README.md`) |

For plugin restore measurements, add `--control <baseline app> --only launch --seed big --seed-plugin-journal` to the native benchmark. Both sides start each launch with an identical synthetic journal of 10,000 tab changes. Measure the regular one-tab template separately with `--only launch,idle --idle-one-tab --idle 15`. Run `--only launch --sample-startup --trace-startup startup,toplevel,loading,benchmark` separately to capture the first two seconds of native stacks from process discovery alongside the Chromium startup trace. Exclude instrumented launches from timing comparisons.

## CI

- **Just before a merge**, `node scripts/agent/merge-check.mjs <head>` merges the PR into the current `main` in a scratch
  checkout and runs the repository tests either side changed. Nothing else runs a finished PR again after `main`
  moves, which is how two green PRs broke `main` together (#13508). It took 9 to 32 s on a hosted runner. It doesn't
  compile Rust, so two PRs whose code clashes still need CI.
- `checks.yml` starts only on the paths one of its jobs reads. The `which checks run` job uses a local Git diff
  against the merge commit’s first parent on PRs and the previous tip on pushes. It selects `typecheck and tests`
  for workspace packages and `repository, vouch and stale tests` (`test:root`) for `scripts/`, `engine/`, `.github/`,
  `.claude/`, `packages/ardiacore/tests/`, the site, the release notes, `spec/dia-parity.md` and any test file
  (for the promises lock and the parity citations). Changes to `apps/docs/` also run the docs upload check.
  Every job runs if the diff is unavailable, the second parent differs from the PR head, a push is forced, a PR
  has at least 3,000 files, or `which checks run` fails. `scripts/ci/workflow-paths.test.mjs` keeps the
  trigger paths and the filters in step, follows the meadow check's site imports, and fails when a Linux fixture or a
  root test names a file its job doesn't start on. On a scoped PR, `select-root-tests.mjs --plan` and `--run` also add
  every root test whose source names a changed file or one of its folders (`namedPaths`), and every file
  `gpui-invariants.test.mjs` scans (its pub item corpus and AppKit sources) selects that test.
  `scripts/ci/select-root-tests.test.mjs` fails when a root test names or scans a file that doesn't run it or start
  Checks. List a root file a test only writes into a temporary repo in its `FIXTURE_NAMES`, and build a folder you
  only use as a fixture with a template (`${top}/${folder}/`) so it does not route.
  A newer push cancels superseded jobs on `main` too.
- Checks runs the full root suite on four Ubuntu shards. Scoped PRs use one or two. When changing the full count,
  update both coverage checks in `release.yml`. Refresh `HEAVY_SECONDS` in `scripts/ci/select-root-tests.mjs` from
  the median per-file timings in several full runs. Each shard computes the whole partition independently, so the
  shard 1 allowance uses fixed weights for four workers per runner, independent of local CPU availability.
- **Skipped root tests**: the root test job prints a `SKIP` line for every test that skips, and fails on one whose
  reason isn't about needing a Mac or listed in `scripts/ci/select-root-tests.mjs`. Always give a skip a reason. Get Chromium from
  `scripts/lib/test-chromium.mjs` and a built uBlock Origin from `patchedUblock` in `scripts/lib/ublock-pinned.mjs`.
- Local `test:root` runs its files 12 at a time (`--test-concurrency=12` in `package.json`), so its wall time is the
  slowest file's. A root test file stays under about 30 s on a 4-vCPU runner: shrink a script's budgets through an
  environment variable it reads (`AC_LOCKED_SLICE` under `AC_LOCK_ROOT`, `APPCAST_DELTA_FETCH_PAUSE_SECONDS`) or an
  options field a module takes (`stageTimeoutMs` in the Wayland smoke's `runSmoke` options, set by `waylandOptions`),
  keeping one test on the production defaults, and split a file whose synchronous tests add up past that into
  several `*.test.mjs` files sharing a `*-fixtures.mjs` module (`ci-status`, `smoke-gpui`). Node runs
  the tests in one file one after another, and a test that blocks on `spawnSync` never overlaps another even in a
  concurrent `describe`. Node sorts the files it runs by path, so their order in `test:root` doesn't decide which
  start first.
- `conventions.yml` runs `apps/browser/src/conventions.test.mjs` (`.agents/guides/conventions.md` › The check),
  `apps/videos/scripts/check-design.mjs`, and the parity, schema, App Store Connect and plugin tests on every pull
  request and every push to `main`, with no paths filter and no install, so a file in a folder no other workflow
  watches is checked too (`scripts/gpui-invariants.test.mjs` runs in `checks.yml` `repo` / `test:root`).
  It also runs `scripts/ci/test-files-run.test.mjs`, which fails when a C++ or Python test under `engine/`, `scripts/`
  or `crates/` isn't run by a workflow, by a script or test a workflow reaches, or by a Cargo target. A path filter, a
  sparse checkout, a compile whose binary never runs, `cargo test --no-run`, `py_compile`, or `python3 x_test.py` on a
  file without `unittest.main()` doesn't count as running it. Neither does a command form it doesn't know: the failure
  prints the forms it knows, and a new wrapper is added to `scripts/ci/test-files-run.mjs`. A script counts only where
  a `run:` step, or another script that runs, invokes or sources it: `paths:`, `hashFiles`, `echo`, help text and `[
  -f … ]` don't. For a C++ file that a Python or Rust test names, it checks that the naming test runs and starts a
  compiler, not that it executes the result. It also fails on a source in a test folder that git ignores (a stub under
  `build/`, say), since a test that reads it passes only in your checkout: write that file to a scratch folder from
  the test. Wire a new test up rather than adding it to that file's `NOT_RUN` list, which takes a reason per entry and
  rejects stale ones. `scripts/ci/apt-update.test.mjs` beside it wants `--allow-releaseinfo-change` on every `sudo
  apt-get update`.
  `expiring-skips.yml` runs its expiry part every Monday and lists skips past their date, as warnings, in the run's
  summary.
- CI runs on GitHub's free hosted runners; the [runner allowlist](ci-runners.md) names the Blacksmith exceptions.
  On fresh Mac releases, `gpui-smoke` and `gpui-invariants` consume the signed ZIP while `appcast-deltas` builds
  Sparkle updates on `macos-26`. Both `gpui-update-smoke` and `publish` require that feed.
  `intel-launch` stays on `blacksmith-6vcpu-macos-27` for Rosetta 2 (#10622). `engine-ci.yml` `main-mac` runs on
  `blacksmith-6vcpu-macos-27` and overlaps `publish.sh` (using `AC_LOCK_ROOT=$dest/.locks`) with `mac_tree.sh pack`.
  Linux x64 uses 8 vCPUs for all `ci-package` builds, including full CI, and 16 vCPUs for versioned releases.
  Each non-release Linux display smoke runs on its own free runner.
  Versioned Linux builds fan out to three free native packaging jobs per CPU. The tar lane runs X11 and
  Wayland and publishes Arch and CLI assets. On x64, Debian runs the Widevine and Debian smokes alongside
  its install test, while RPM and AppImage share the third runner. Keep each runner within two browser slots.
  To run `python3 -m unittest discover -s scripts/linux -p 'test_*.py'` on macOS, put Bash 5 and Python 3.12+
  on PATH for the container fixture's associative arrays and the tar extraction filter.
- `linux.yml` starts on what the Linux fixture suites read (the desktop packages' sources, the engine sources, its
  scripts, and the few Mac files the parity fixtures compare against, which `workflow-paths.test.mjs` finds in the
  suites and checks), not on the rest of the Mac, iPhone, Android or Windows native code; `windows-engine-inputs.yml`
  starts on the engine inputs `check_inputs.py` reads; `deploy.yml` starts on `main` only for paths one of its services
  deploys from.
- `gpui.yml` checks the GPUI workspace on Ubuntu and macOS, with native attached tests on macOS, Linux and
  Windows. The PR and release rules are in [GPUI CI](#gpui-ci).
- The heavy workflows (`mobile-core.yml`, `linux.yml`, `rust.yml`, `gpui.yml`, `engine-series.yml`) run their vouch
  `gate` job only for pull requests from forks. Pushes, manual runs and branches of this repository skip it and start
  the build at once. A newer push or pull request run cancels the one before it (`engine-series.yml` cancels only
  superseded pull request runs: each push runs on its own); manual and release runs each have their own
  group and are never cancelled.
- Jobs on Blacksmith keep their `actions/cache` entries in Blacksmith's cache (25 GB per repo, least recently used
  entries over 7 days old evicted; `blacksmith cache list` or the Blacksmith dashboard shows them). GitHub's cache
  REST API doesn't see those, so `caches.yml` prunes only what GitHub's runners and Blacksmith's macOS runners save.
  The sweep prefers main's mobile Gradle, Android and prebuilt caches under pressure. Each Rust runner and target
  keeps its newest toolchain. When prefixes overlap, the longest one wins so iOS device and simulator caches coexist.

## iPhone password filling

Use a scratch sync chain and a development or simulator build made by
Build and run `apps/iphone` on a Mac simulator (`apps/iphone/AGENTS.md`). Enable simulated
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
z3 crates/ardia-theme/tests/control_corners.smt2
z3 crates/ardia-ui/tests/suggestion_layout.smt2
z3 crates/ardia-ui/tests/chrome_layout.smt2
```

The three desktop geometry models should print one, two and five `unsat` results respectively.
They check bounded control corners, Split View row capacity for integral label heights from 0 to
255 points, query and result columns after snapping, Downloads pointer clearance, the bookmark
overflow gap, horizontal dock placement, sidebar and page corner alignment, and Page Unresponsive action placement in panes at least
22 logical points tall before pixel rounding. Keep the model dimensions in sync with the Rust helpers.
Run the corresponding GPUI tests when changing rendering, focus or input behavior. These models
do not verify the renderer.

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
with `launch(app, { instance, test, trace, switches })` in `scripts/lib/instance.mjs`. `ARDIA_BACKGROUND=1` and a
scratch `ARDIA_DATA_DIR` make an instance a test instance; `ARDIA_INSTANCE`, `ARDIA_TEST` and `ARDIA_TRACE` carry the
rest. Drive the running GPUI app through its control socket (`spec/control-socket.md`, with `ARDIA_TEST_INPUT=1` for
real mouse and keyboard input) and pages through CDP. See `.agents/guides/verification.md` for hidden-instance capture
and filming rules, and `.agents/guides/conventions.md` › Environment variables for the full variable list.

- **CDP and the profile gate.** CDP (`--remote-allow-origins=*`), argv and `chromiumSwitches` reach Chrome only on its
  mock keychain (a scratch `ARDIA_DATA_DIR`, or an ad hoc build). A team-signed build on its real data dir ignores
  them, and its browser process removes every switch that would open the profile to outside control, however it's
  spelled, at startup and again once `chrome://flags` have become switches, and unsets `SSLKEYLOGFILE`
  (`ac_main_delegate.cc` `kSwitchesThatOpenTheProfile`; `--trace profileGate` logs the parsed and gated command lines
  both times, `--test applyProfileGate` applies the gate on the mock keychain too).
- **`reauth=granted`** (engine `ac_reauth.cc`) grants macOS re-auth requests in background mode (otherwise refused,
  each reported as `reauth.requested`). Like every `ARDIA_TEST` key it counts only in a build that isn't signed for
  distribution, on a scratch data dir and Chrome's mock keychain, so it can never reveal what the real "Ardia Safe
  Storage" key encrypts; a Developer ID build refuses every request in background mode.
- **`contextMenu`**: context menus go to the host instead of the screen; the menu is written to
  `<data dir>/context-menu.json`, the pick read from `context-menu.json.pick` runs on the model that owns it, logged as
  `[ardiacore-menu]` in the system log.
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
- **`allowOcclusion`**: macOS posts no occlusion change for a window a band below normal, so minimizing and
  deminiaturizing post one for it (the page goes hidden as in a user's minimized window).
- **The `ardia` command** (`cliHome`, `cliBinDir`, `cliUrl` (`file://` works), test `cliInstallScript`, test
  `bundledPlugins`): on macOS a test instance links built-in plugins' programs only into `cliBinDir`, takes its program
  registry from the bundled manifests' `claim`s, and adopts an old install only from `cliHome`, so it never touches the
  real home; give it the plugin folder with `ARDIA_TEST bundledPlugins=<dir>`
  (`scripts/release/official-plugins.py bundle <dir>` for the pinned ones, or `plugins/cli/build.sh <dir>` in
  ardia-browser/plugins for a local one), since a Debug build bundles none. On Linux a test instance installs or
  upgrades only with the first two set. Its `--remote-debugging-port` makes the "Let the ardia command control Ardia"
  setting stand aside; test that setting in an instance launched without one.

`ARDIA_BACKGROUND=1` changes:
- **Activation and windows:** the process never steals focus or activates; windows stay behind every other app's
  windows, full screen is acted out without creating a Space (`crates/ardia-app/src/acted_full_screen.rs`), PiP windows
  stay hidden and click-through, and file panels/context menus never show on screen.
- **Media:** `--mute-audio`, `--use-fake-device-for-media-stream` with the microphone kept on a fake input
  (`ac_fake_media.mm`), and `--disable-modal-animations` (a locked screen never ends a dialog's close animation).
- **Other:** macOS re-auth prompts never show unless `ARDIA_TEST` `reauth=granted` in an eligible build. Nothing
  system-wide changes: default browser, scheme/file-type setters, Add to Dock and Launch at Login are no-ops
  (`chromium-background-instance-no-default-handlers.patch`).

A scratch `ARDIA_DATA_DIR` holds Chrome's user data and the app's documents, its defaults, keychain items and
Sparkle state; Chrome gets `--use-mock-keychain`; update checks are off without `updateFeed`; a Release build's
telemetry is tagged `test`, and the release-notes page stays closed unless `releaseNotes`.

## Hover never moves anything

Hover controls in the sidebar, tab strip and toolbar must never shift sibling layout when revealed.
The static check in `scripts/gpui-invariants.test.mjs` only checks that horizontal `flex_none` rows in
`crates/ardia-ui/src/sidebar` and `crates/ardia-ui/src/content` set a width constraint (`w`, `w_full`, `max_w`) or clip
horizontal overflow (`overflow_hidden`, `overflow_x_hidden`, `overflow_x_scroll`); it does not inspect hover children
or whether hover-revealed controls reserve space. Verify actual hover layout stability separately with `crates/ardia-ui`
view tests (measuring sibling bounds hovered vs. unhovered) or real before/after hover captures (`verify-ui`).

## Core test suites

High-value regression tests guard data loss, privacy, security boundaries and state/sync invariants:

| Suite | Covers |
| --- | --- |
| `crates/ardia-state/tests/integration/session_compat.rs`, `crates/ardia-state/tests/integration/react_native_rollback.rs`, `crates/ardia-state/tests/integration/state_invariants.rs` | Session persistence, v11 rollback compatibility, store invariants, tabs, groups, splits and pinned-tab lifecycle |
| `crates/ardia-state/tests/integration/sync_parity.rs`, `crates/ardia-app/src/sync_engine/pinned_tests.rs`, `packages/sync` | Concurrent pinned-tab sync convergence, wire interop and vault encryption (`packages/sync/sync.md`) |
| `crates/ardia-telemetry` | Consent-gated metrics with zero URLs, titles or free text |
| `apps/browser/src/boundaries.test.mjs` | Untrusted-input boundary table (`apps/browser/src/boundaries.json`) |
| `crates/ardia-omnibox/tests/safety_corpus.rs` | Shared hostile inputs (`scripts/security/security-testing.md`) against addresses from outside the app and file names |
| `apps/browser/src/conventions.test.mjs`, `scripts/gpui-invariants.test.mjs` | Repository-wide conventions, agent-doc path check, dated skips and GPUI/Rust static invariants |
| `crates/ardia-omnibox` (`tests/old_app_cases.json` holds the old app's cases) | URL fixup, IDN homograph protection, tracking-parameter stripping and omnibox suggestion ranking |
| `extras/raycast-ardia` | AppleScript quoting and profile matching |

Every `cargo nextest run` in a workflow passes `--profile ci` from the root `.config/nextest.toml` (jobs in
`packages/core-rs` add `--config-file ../../.config/nextest.toml`). That profile reports a test after each 60 s,
kills it after five periods, and stops the whole run at `global-timeout`, so a hang fails the step with the test's
name instead of cancelling the job at `timeout-minutes`, where GitHub drops the log. `scripts/ci/nextest-timeouts.test.mjs`
checks every workflow nextest run for the profile, the config in its sparse checkout and path filters, and a run
deadline at least 15 minutes under the job limit. GPUI shards write their own config in `scripts/ci/gpui-tests.py`.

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
once the issue closes. `node scripts/ci/promises.mjs` checks the lock in about 0.2 s.

`spec/dia-parity.md` cites tests the same checked way: a code span holding the test file's repo path, or
`path#test name` for one test in it (Python `test_*.py` files by path only). `scripts/ci/parity-tests.test.mjs` fails when a cited file or test is gone or a
test file is named any other way (a bare name, outside a code span), and `node scripts/ci/parity-tests.mjs --list`
prints each row with its tests.

## GPUI CI

CI runs these checks on every PR, so running them locally before pushing is optional. When you have the
toolchain, `scripts/gpui-checks.sh --touched fmt lint clippy test` runs them for your Rust changes. Pass
`--crates all` for the complete local suite.

GPUI PR tests include changed crates and their workspace reverse dependents. Shared inputs such as
the workspace manifest, lockfile, vendored GPUI or workflow trigger the full suite. Formatting,
the pattern lint and Clippy run on each GPUI PR. The app bundle runs for packaging inputs. Linux and
Windows attached checks are skipped when every changed path is macOS-only. Pushes to main that touch
`gpui.yml`'s paths, and every release tag, run the full GPUI matrix; a newer main push cancels the run before it.
Release preflight requires a passing full run for the commit being built, or, when gpui.yml skipped that commit
because it touches none of those paths, for the newest main commit before it with the same GPUI sources.

For warm macOS and Windows test builds, `gpui-tests.py` uses the extra unification scope to select
`ardia-test-features`. Inspect the actual Cargo package flags and dev-dependencies before trimming
`UNIFY_CRATES`. For example, `ardia-sync` tests use `ardia-mobile-sync` for phone interoperability.

macOS lists the compiled test binaries directly. Linux and Windows shards list the archived binaries.
All three run exact-name libtest chunks. macOS groups up to 24 tests per process, Linux and Windows up to four.
On macOS, keep tests that change process-wide state in `MACOS_ISOLATED_TESTS`. These and
`race_lab::` tests each get a fresh process. The `secret_service` and `bundle_script::` tests share
one serial lane across build batches. Focused macOS reports keep every test in each selected target
in the inventory so the coverage job catches any portable test missing from Linux.
The shard scheduler assigns heavier chunks first to the least loaded shard, accounting for serial tests
and Windows harnesses. A sweep that runs for a minute holds one core while every other test finishes
around it. Split such a sweep into one test per case or part, with a test that proves the parts still cover every case (`config_matrix`,
`nested_fold` and `command_routes` show the pattern). Windows runs `race_lab::` chunks first and two at a time.
On the 8-vCPU Windows runner, `GPUI Windows (x64) build` compiles the test binaries
once (`gpui-tests.py windows-build`), packs every test, harness and non-test binary, workspace cdylib and
workspace build-script `OUT_DIR` (the `gpui_windows` debug shaders, the `fake_engine` DLL) into one zstd tar beside a
`manifest.json` of their repo-relative paths, uploads the archive as `gpui-windows-tests`, and saves the cache.
Windows and Linux pack the built executables while Cargo runs doctests. Linux stages stripped copies as Cargo
reports linked test executables. The final archive list still comes from the selected tests, harnesses and shared
libraries. Both packing and doctests must finish before pruning the target or writing the manifest. Linux readers
unmount the disposable overlay during upload and check the unmount result before sticky disk post actions.
The `GPUI Windows (x64) shard k` matrix jobs run without a Rust toolchain. Each unpacks the archive
into the same `D:\a\ardia\ardia` checkout (the binaries carry compiled-in `CARGO_MANIFEST_DIR` and `OUT_DIR`
paths, so the manifest refuses any other root), lists the same chunks and runs chunk `k` of every `n`
(`--archive ... --shard k/n`). Shard 1 reports the build's doctests, the second shard (or a lone one) runs the
`gpui_windows` checks (window icon, foreign window shade, window frame, taskbar icon, file dialogs, shadow knockout,
`GPUI_WINDOWS_CHECKS` in `gpui-tests.py`, each with its exact passing count) from the built lib test binary
whenever `gpui_windows` is tested. With two shards, the first runs `attached_windows` and the second runs the
other harnesses. Larger matrices use `windows_shard_harnesses` to distribute them. The `GPUI Windows shards` job
fails when the build or any shard failed, and checks the shard reports: one report from every shard, one shared
test inventory, and every listed test passed on exactly one shard. A chunk that takes a minute or more prints its
test names.
Every test process `gpui-tests.py` starts prints `==> start <label>` (the chunk's test names, or the harness)
before it runs, and a heartbeat names each one still running every `GPUI_TESTS_HEARTBEAT` seconds (60). The
Windows and Linux shard test steps and the macOS test step set `GPUI_TESTS_DEADLINE` well below their job's
`timeout-minutes`. The budget counts from the job's first step (`GPUI_TESTS_JOB_STARTED`, set by the shared
`job-clock` step), so setup time is included. Ordinary timeouts report `TIMEOUT ... hung in <test>`, the process tree
and captured output. Independent timers dump Python stacks and active children ten seconds after the deadline
and force exit 124 after thirty seconds, even if cleanup stalls. Windows shards put Python in a kill-on-close
Job Object before creating children. Only Python owns its handle, so exiting also terminates surviving descendants.
The Windows step has its own 18-minute timeout covering shell setup and interpreter stalls.
nextest runs report slow tests by name and stop a test after five 60-second periods.
`gpui-tests.test.py` checks that each GPUI test step keeps its deadline at least 5 minutes under the job limit.
The planner compares the Windows and Linux crate sets for each run. In `focused` mode, Linux covers
all portable crates and Windows runs native tests, including `gpui_windows`. In `mixed` mode, Windows
also runs the full suite for the portable crates outside that run's Linux scope (`--portable-crates`).
In `all` mode, Windows covers every selected crate. In `none` mode the Windows runners skip the run.
The same split applies to doctests. Keep Cargo's package and feature flags identical to the library test
build, including packages added for cache compatibility. Narrowing the package list can change dependency
features and force a second build. When only some packages need doctests, `gpui-rustdoc.rs` forwards
just those packages to rustdoc. Cargo's explicit `--doc` can invoke rustdoc even for `doctest = false`.
Long Windows command lines can put `--test` inside an `@file`. Filter those invocations too. Keep rustdoc for
possible code blocks, included or generated docs, and sources outside the crate.
`GPUI Linux (x64) build` builds once, packs `gpui-linux-tests` and runs doctests. Full runs and scopes
containing `ardia-app` or `ardia-ui` use 12 free `ubuntu-24.04` shards. Other scopes use one shard for
one or two crates, then one per crate up to 12. The first shard reports doctests and the last runs the
attached harnesses. `GPUI Linux shards` verifies every listed test passed exactly once across all reports.
When tuning `LIBTEST_SINGLETON_WEIGHTS`, put specific names before broader prefixes. The log reports
elapsed time for the whole chunk. Split suspected outliers before attributing that time to one test.
The ten macOS app harnesses share one Cargo target. Run one with
`cargo test --locked -p ardia-app --test macos_harnesses -- <name>`. Each invocation starts a separate
process on its own AppKit main thread. A harness that relaunches itself must pass its name to the child.
As Cargo reports linked executables, finish `attached_macos` before starting any test lanes. During the
build, up to two workers draw from the same weighted libtest queue used after Cargo exits. Up to three
harness lanes run alongside them. Both engine harnesses stream after the attached barrier. Each runs in
its own process. `framework_load` never starts Chromium and `appkit_main_thread` orders its background
window behind other windows with activation prohibited. Move any future foreground checks to the serial lane.
Duplicate Cargo messages must never schedule a second run. Run `webkit_native`, `webkit_tab_stores` and
each `scale` part (`ARDIA_SCALE_PART` selects owner with 4x, auto-hiding sidebar or tabs on top)
in separate lanes alongside libtest and one sequential lane for the remaining foreground harnesses.
Reserve one core per foreground lane including WebKit, with at least one libtest worker.
Harness logs are buffered by lane, so their print order does not show when processes started.
macOS Clippy runs in its own scoped `GPUI lint (macOS)` job (`macos-lint`) on free `macos-26`, cached under
`gpui-macos-clippy-v2` so the shared native test cache stays lean. Add a harness to a parallel lane only when it uses
its own scratch dir and port and never takes key focus. The GPUI crates
job checks the inventories against the passing reports. Tests already marked ignored are counted
separately. `GPUI Linux (x64) build` runs on `blacksmith-8vcpu-ubuntu-2404`. Both lint jobs use
`blacksmith-4vcpu-ubuntu-2404` and `GPUI lint (Windows)` cross-compiles with `cargo-xwin`.
`GPUI Windows (x64) build` runs on
`blacksmith-8vcpu-windows-2025` with Blacksmith's per-commit cache, and its shards unpack the build archive on
free `windows-latest`. `GPUI macOS (native)` and `GPUI macOS bundle` both run on `blacksmith-6vcpu-macos-27`.
Both jobs and the Windows test build skip draft pull requests unless labelled `full-ci` or `land`. Marking a draft
ready for review runs them, and the Land gate refuses a draft. The Agent check workflow reads the macOS cache for
its Xcode version.

`crates/ardia-engine/tests/kept_panels.mm` opens real windows and file panels, because AppKit only drops a sheet that is really
on screen. It runs on CI and is skipped elsewhere: set `ARDIA_TEST_DESKTOP=1` on a Mac nobody is using to run it.

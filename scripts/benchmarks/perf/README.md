# Performance benchmarks

How to measure Ardia and gate a release on it. Every script prints its flags with `--help`, and its header
documents the same flags, so you don't need to read the rest of a script to run it. Results from past
comparisons: [0.2.19 → 0.2.20](0.2.19-to-0.2.20.md), [0.2.22 → 0.2.23](0.2.22-to-0.2.23.md), [0.2.23 → 0.2.24](0.2.23-to-0.2.24.md), [0.2.24 → 0.2.25](0.2.24-to-0.2.25.md), [0.2.25 → 0.2.26](0.2.25-to-0.2.26.md), [0.2.26 → 0.2.27](0.2.26-to-0.2.27.md).

## Core Browser Vitals

Run from the repository root on a quiet machine. Each browser gets a fresh profile per round, copied from its own prepared profile. Ardia launches in background mode. Use a dedicated desktop for rivals as they may activate. Linux needs a graphical session (Xvfb works in a container) and uses xdotool for native X11 window timing.

```sh
node scripts/benchmarks/desktop/vitals.mjs --dry-run
node scripts/benchmarks/desktop/vitals.mjs --out target/vitals
node scripts/benchmarks/desktop/vitals.mjs --browser ardia-control=/path/to/Control.app --browser ardia-next=/path/to/Candidate.app
node scripts/benchmarks/desktop/vitals.mjs --mode release --suite /path/to/Speedometer
```

Dev runs three rotated rounds. Each round measures launch, page and window actions, scrolling, memory and one quiet 20-tab interval (20 s settle, 30 s idle). Release adds installed rivals. Pass a local Speedometer 3.1 checkout with `--suite` in release or `--include-web --suite` in dev. The existing macOS `xbench.mjs run --fast` keeps the older fixture and uses one 20-tab idle interval. Use separate output directories for fast and full runs.

Read `vitals.md` for medians and paired changes relative to the first browser, and `vitals.json` for raw samples. Each 95% interval resamples paired round deltas 2,000 times. Incomplete pairs, a single pair or an interval spanning zero yield NOISE. An invalid close retains its footprint and counts for diagnosis, contributes nothing to the close median and causes exit 2. A valid close requires the original visible page in a single window.

Scroll gaps use animation callbacks at the page's measured cadence. Command bar timing measures focus transfer plus two page frames. Unavailable metrics show a dash. The fixture records which local mock ad and analytics scripts executed with each browser's default blockers. Compare memory and wakeups on the same platform. Linux uses PSS and scheduler switches as a wakeups proxy. If sandboxing blocks PSS, the affected checkpoint uses VmRSS across browsers and rounds. Shared pages can then count more than once. Missing process memory excludes that snapshot from scoring. macOS uses physical footprint and rusage and can report billed power with `--power`.

### Paired performance ratchet

Run two builds on the same quiet 120 Hz host. The first browser is the control. The gate writes its verdict to `vitals.json` under `ratchet`. The second command replays the raw samples against the current policy.

```sh
node scripts/benchmarks/desktop/vitals.mjs --ratchet --rounds 6 --suite /path/to/Speedometer --browser ardia-control=/path/to/Control.app --browser ardia-next=/path/to/Candidate.app
node scripts/benchmarks/perf-ratchet.mjs target/vitals/vitals.json
```

[The ceilings](../perf-ratchet.json) allow zero regression by default. They use Speedometer 3.1 score points lost, milliseconds added from a fresh process launch to its first visible window with a seeded profile, milliseconds added per tab switch, browser PID RSS growth at 20 tabs in decimal MB, extra idle wakeups/s across processes and percentage points of scroll frames dropped. Linux uses the Vitals scheduler-switch proxy. Dropped intervals are divided by delivered plus dropped intervals. The page cadence must measure within 2 Hz of 120 Hz to allow for timestamp rounding.

Exit 1 means a paired 95% interval lies entirely beyond the permitted loss. Exit 0 includes noise and exact ties. Incomplete rounds, changed process sets during idle and missing counters invalidate the run with exit 2. PR tests compare the policy to the merge commit’s first parent. Raising a ceiling requires a fresh explanation under the same metric in `justifications`.

## Files

Current desktop benchmarks live in `scripts/benchmarks/desktop/`. The table also documents retired React Native tools for reproducing historical results. Their source is in the legacy desktop snapshot.

| File | Bench | What it is |
|---|---|---|
| `native-bench.mjs` | native | Launch, idle CPU and wakeups, memory, tab and window latency, throttling, on a Release app in hidden instances. Its header maps every section and output row to the function that measures it. |
| `byte-ledger.mjs` | native | IP bytes sent and received by a fresh hidden GPUI instance during desktop startup or startup with one HTTPS page. See [Desktop network bytes](#desktop-network-bytes). |
| `native-summary.mjs`, `gate-verdict.mjs`, `stable-gate.sh` | native | The rows native-bench prints, the release gate's pooled verdict over its rounds, and the script that runs the whole GPUI stable gate under one perflab lock (below; the React Native era's `gate.sh` is on `release/legacy-desktop`). |
| `bench-sweep.mjs` | native, JS | Stops the app instances a gate's jobs launched with `open` (outside every process group, so no signal to a bench reaches them), found only by `ARDIA_DATA_DIR` or `HOME` in their environment naming a path inside the gate's own folders, never by executable or pid. The owner's Ardia never matches. |
| `template-cache.mjs`, `template-state.mjs`, `ubo-cache.mjs` | native, cross-browser | The data folder every run copies: what a finished one must hold (uBO's saved engine, the startup components), and the cache that keeps it between rounds and gates, keyed by the app's build and code, uBO's version, the bench bundle and the page port. |
| `acperf.swift` | native | Process probes (rusage, phys_footprint, window on screen, quit) and `postkeys` (real key events posted to one pid with `CGEventPostToPid`), built on demand with swiftc. |
| `acmark.m` | native | Injected into the bench's copy of the app: marks when a window's React content commits, and (`AC_BENCH_KEYLOG=1`) every key down the app's event loop sees. |
| `acframes.m`, `frames-phase.mjs`, `frames-phase.test.mjs` | native | The frame rig (`native-bench.mjs --only frames`, `framecounts`): `acframes.m` is injected like `acmark.m` and records display-link ticks, main- and JS-thread run-loop busy time and layout counters; `frames-phase.mjs` drives the interactions and reads them; the test checks the window arithmetic. Rows: [What the frame rows measure](#what-the-frame-rows-measure). |
| `scroll-frames.mjs` | native | Scroll smoothness on local pages that follow the scroll in script, rAF, canvas, scroll-driven animations, a smooth-scroll library and an inner scroller: real trackpad (phases and momentum, at 120, 90 or 60 events/s), wheel and key scrolls into a hidden instance (`acperf postscroll`, CDP keys), read from Chrome's trace. Rows: compositor draws, main frames, stale draws (a draw with no new main frame since the one before: script-placed content shows the old scroll position), rAF rate and gaps, per app. Its header has the details. |
| `strip-scroll.mjs`, `acstrip.m` | native | What a two-finger pan and a wheel over the top tab strip cost (25 or 80 tabs, 1 or 2 profiles, mid-strip, at either end, leaving and reaching its start): main- and JS-thread CPU and busy time, the longest main-thread iteration, the process's CPU, UI-manager layout passes and view updates, React commits and renders, and how far the strip moved, sides interleaved gesture by gesture. `acstrip.m` is injected like `acframes.m`: it finds the strip's scroll view, sets its offset, reads thread CPU, and makes the gestures in-process (precise phaseless deltas; `--driver acperf` posts real phased ones when the screen is unlocked). |
| `sidebar-scroll-bench.mjs` | native | What a flick and a wheel spin over the sidebar's tab list cost at 50, 150 and 300 tabs (pinned tiles and rows, groups, audible and loading tabs), 1 or 2 profiles, with the hover pointer resting over the list: main- and JS-thread CPU and busy time, frames and the longest gap, the process's CPU, root hit tests, view updates and layout passes, React commits and renders, JS tasks from scroll and hover events, and how far the list moved. Runs a production bundle on a Debug app through a stand-in packager; sides interleave with `--append`. `acframes.m` posts the gestures in-process (`gesture` op: phaseless precise pans and wheel notches, which a locked screen still routes) and reads or sets the scroll offset (`scrollpos`). Each gesture also reports the longest main run-loop iteration, how many ran over 8.3 ms (`mainOver`, with when and how long in `mainLong`), and, from the scroll offset `acframes.m` logs on every display-link tick, how many ticks moved the list and how many of those came over 12 ms late (`lateWhileMoving`: a frame dropped while the list moved, the one you see). Keep the display awake (`caffeinate -d -u`): with it asleep the display link stops and the frame columns read 0. |
| [`tab-actions.mjs`](https://github.com/ardia-browser/ardia/blob/74d73a9c2a6bd77466b49c2bb2dcdaf2653caee6/apps/browser/scripts/perf/tab-actions.mjs), `actabs.m` (legacy) | native | Tab actions from the AppKit event to the last paint, on a session that looks like a real one (60 tabs, 2 profiles, pinned tiles and rows, groups, audible and loading tabs, 2 windows): sidebar click, ⌃Tab, ⌘1–9, ⌘T, ⌘-click, ⌘W, the row's ✕, pin and unpin, ⌃⇧PgDn. `--extra-tabs N` adds N plain tabs to it, the many-tab session: J2 (⌘T) and J3 (⌃Tab) must cost the same at 0 and 100 extra (#1330). Sides (a bundle each, `--side-env` for extra environment) alternate launch by launch. Each action is split into event → store, React's commit, layout, the UI blocks on the main thread and AppKit's display + Core Animation commit, plus the shown page's frame, with React renders and commits per action. `actabs.m` is injected like `acmark.m`: it posts the key, mouse and menu events in-process and times every UI-manager flush to its Core Animation commit. Its `front` op logs which page is frontmost at a point of the window, every 2 ms, to `bench-tabs.jsonl`. |
| `soak.mjs`, `soak-app.js` | native, JS | A long session compressed into minutes (#3163): rounds of navigations (new pages and revisits), tab opens and closes and switches on js-bench's 200-tab seed in a hidden instance, sampled every few rounds for the JS heap after a forced collection, store slice sizes, live store listeners, module-event listeners, intervals and pending timeouts (the probe's `listeners` option counts them), native views, the browser process's memory, GC counts and time, the JS loop's lag, and switch, open and close JS time. `--sync 1` pairs a second instance through a scratch sync folder; `--history N` seeds a large history. `compare` prints the growth per 1000 navigations of two runs. |
| `sync-cycle-bench.mjs` | Node | One profile's sync cycle on the real history adapter and `syncScope`, two devices on an in-memory folder, at several history sizes: JS-thread CPU per idle cycle, per cycle after a local visit and after a visit on the other device. Run with `node --import ./src/test-loader.mjs scripts/perf/sync-cycle-bench.mjs` from apps/browser. |
| `launch-trace.mjs` | native | Where the engine's start goes, two sides compared: Chrome's startup traces (`native-bench.mjs --only launch --trace-startup <categories>`), milestones from the process's creation (ChromeMain, BrowserMain, each process's first event) and the browser main thread's slices by name. |
| `acsample.c`, `launch-samples.mjs` | native | The stretch the trace doesn't cover (ChromeMain → BrowserMain, ~100 ms): `acsample.c`, injected with `--env DYLD_INSERT_LIBRARIES`, samples the main thread every ~1 ms from before `main`; `launch-samples.mjs` symbolizes the samples against the unstripped framework (`dist/<v>/symbols`) and compares the functions in a window of two sides. How to run: its header. It found 0.2.31's +20 ms: the platform policy loader waiting on `/usr/bin/profiles`. |
| `bench-entry.js`, `bench-channel.js`, `bench-offline.js` | native | The JS entry of the bench bundle: the app's `index.js` plus the command channel (`ac.journeys()` is the field timing's own view). `bench-offline.js` answers every non-local `fetch` itself when the data folder holds a `bench-offline` file, so nothing is uploaded while sharing is on. |
| `js-bench.mjs` | JS | React commits, renders, store updates and JS tasks per interaction, on a production bundle. |
| `bench-app.js` | JS, render | The scenarios js-bench and render-bench run inside the app. **Not** part of native-bench. |
| `seed.mjs` | JS, render | The big profile those runs start from: 200 tabs, 5000 history entries, 1000 bookmarks. js-bench loads the two active tabs from `127.0.0.1` and the other tabs from `[::1]` (same port), so the active page's favicon can't reach the other rows through Chromium's same-host fallback partway through launch, and serves the active pages 400 ms late, so the address field's load fill (shown past 150 ms) is counted in every launch rather than in some. |
| `render-bench.mjs` | render | Wasted renders per interaction, using React's profiling build (`js-bench.mjs bundle <dir> --profiling 1`). |
| `census.mjs` | render | Per action of each journey (Cmd-T, keystroke, Cmd-L, tab switch, Enter, page load, hover): components rendered, wasted renders, hooks run, store subscriptions notified, selectors evaluated, native view updates, timers scheduled. Its results and fix list: [render-census.md](render-census.md). |
| `micro-bench.mjs` | Node | Store-side work that grows with a profile (sidebar entries, group names, omnibox) in Node. No app needed. Its `counts` and `instr` cases feed the ratchet. |
| `suggest-instr.mjs`, `suggest-hermes.mjs`, `bar-actions.json` | Node, Hermes | One command-bar keystroke on the seed profile (typing `github.com/net` and `react native perf`: site check, the bar's 46 actions, suggestions). `micro-bench.mjs suggest-keys` prints ops and time per key (`SUGGEST_BEFORE=1` runs the code as it was before the J2 hill-climb: the frozen spec `packages/core/src/suggest.reference.ts`); `suggest-instr.mjs` the instructions retired per round; `suggest-hermes.mjs` the same keys in the app's Hermes (the app's babel transform, the `hermes` CLI from Pods), per key, run under the perflab lock. `packages/core/src/suggest.property.test.ts` and `fuzzy.property.test.ts` hold the live code to the frozen spec on random profiles and typing sequences. |
| `session-save-bench.mjs` | Node | One session save on a large session (1500 tabs, pins, folders, closed windows; `--tabs N`, `--runs N`, `--json`): JS time to build `session.json` and hand it to the document store after a title, address or settings change and a dropped pin. Run from `apps/browser` with `node --import ./src/test-loader.mjs scripts/perf/session-save-bench.mjs`. No app needed. |
| `bookmark-move-bench.mjs` | Node | A Bookmarks page drag of a selection into another folder: CPU time of the store update and of the diff sent to Chrome, and how many ops it sends (`--each` and `--slice`/`--flat` time older code). No app needed. |
| `ratchet.mjs`, `ratchet.json` | ratchet | Ceilings on counts that can only go down, and the commands that check, lower and rebuild them. |
| `ratchet-app.js`, `ops.mjs` | ratchet | The `launch` scenario the ratchet adds to js-bench, and the builtin-call counter micro-bench uses. |
| `median.mjs`, `processes.mjs` | shared | The median the app benches and the gate report (session-save-bench keeps its own upper-middle sample), and the process-table helpers (a launched app's process tree, Chromium process kinds) the benches and the gate share. |

Every bench that runs a copy of the app (js-bench, render-bench, census, native-bench, tab-actions) makes it with
`prepareApp` in `scripts/lib/app-copy.mjs`: an APFS clone with the bundle swapped in, re-signed with the original's identity
and entitlements only when something changed (the bundle, or the dyld and library-validation entitlements the injected
`.m` tools need), and never from `/Applications`.

The app side of the JS benches is `apps/browser/src/state/app/perfProbe.ts`. It only turns on in an isolated instance
whose data folder holds a `perf-probe` file.

Each bench drives the app through files in the instance's `ARDIA_DATA_DIR`:

| Files | Used by | Written by |
|---|---|---|
| `bench-cmd.js` → `bench-result.json` | native-bench | bench-channel.js (first line `// <id>`; the result carries the same id) |
| `bench-boot.json` | native-bench | bench-channel.js as it loads (the "JS running" mark) |
| `bench-marks.jsonl` | native-bench | acmark.m (`content`/`committed` epoch ms per window; `keydown`/`made`/`window`/`char` per key with `AC_BENCH_KEYLOG`) |
| `telemetry.json`, `bench-offline` | native-bench `newtabkey`, `navigate` | the phase: diagnostics sharing on (the app times journeys only then) and the file that makes `bench-offline.js` guard `fetch` |
| `dev-eval.js` → `dev-eval-result.json` | js-bench, render-bench | the dev harness (`src/components/dev/devHarness.ts`) |
| `perf-probe` | js-bench, render-bench | the seed. Its contents turn on the probe's options: `selectors`, `renders`, `listeners` |

## Desktop network bytes

Run the desktop byte ledger on macOS with a [hidden scratch GPUI build](../../../.agents/guides/verification.md#driving-a-hidden-gpui-build), Node 22.1 or newer and Python 3.9 or newer. The ledger uses Apple tcpdump through `sudo -n /usr/bin/perl`. If needed, run `sudo -v` in the same terminal. Use the active physical `en*` interface from `route -n get default`. A VPN route cannot be used for this benchmark.

### Repeat a baseline

```sh
control_url=https://raw.githubusercontent.com/ardia-browser/ardia/17112c6a77b78e659257f83b093eb24b43a36239/Cargo.lock
node scripts/benchmarks/desktop/byte-ledger/run-pairs.mjs \
  --out "$scratch_root" --app "$scratch_app" --interface en1 \
  --revision "$app_commit" --url "$control_url" --pairs 12 --min-accepted 10 --seconds 30
```

The runner alternates blank and HTTPS launches with fresh profiles. Use the same host, interface, app setup and window across a comparison. The commit-pinned control document is 210,767 bytes with SHA-256 `6b0bc759a8300fb5950cce80811ca8f65aca3d221bacb55fe117c9e9520760d0`. Check it with `curl -fsSL "$control_url" | shasum -a 256`. Startup downloads and transport can still vary. A live URL measures what the deployment serves during the run.

Use 12 attempts with at least 10 accepted pairs to start a same-host comparison. Set both counts before measuring. The runner skips document or traffic misses after verified teardown and publishes only when it reaches `--min-accepted`. It stops on capture, attribution or cleanup errors. The `private/` directory keeps the original reports and profiles. A completed series publishes only redacted records and outcomes in `share/`. `series.json` lists accepted pair numbers and rejection reasons. `pair-accounting.json` compares adjacent accepted pairs with matching URLhaus mirror, encoding and body size. A `count` of zero means no pair matched.

For one capture, run `node scripts/benchmarks/desktop/byte-ledger.mjs` with the same app, output directory, interface, revision and seconds arguments. Include `--url` for the HTTPS scenario and `--net-log` to record Chromium response bytes. Supply the final URL if the document redirects.

### Coverage

The capture starts at launch and counts IP bytes and packets by process, remote address and five-second interval. It includes IP headers, ACKs and retransmissions visible at the capture point. The kernel must report zero drops. The ledger requires at least 1 KiB of attributed Chromium IP traffic each way and a completed document load for HTTPS. It keeps no packet capture. Raw report JSON contains remote addresses, and raw NetLog can include request URLs.

The ledger counts the app and observed direct Chromium helpers, including other processes when pktap supplies an attributed effective PID. It samples process ownership about every 250 ms and rejects observed PID reuse and packets after a helper's last verified sample. The timestamp is taken before reading the process table, so packets from a disappearing helper can be rejected while the last sample is being read. Helpers that exit before sampling and shared daemon traffic without app attribution can go uncounted. The `dnsPort53` and `viaEffectivePid` fields are subsets. Link-layer overhead and segmentation offload can make physical link totals differ.

NetLog counts Chromium URL-request response bytes, which cannot be assigned one-for-one to the IP totals. The app quits after capture. Use dedicated scenarios for exit beacons, telemetry uploads, file-provider sync, updates, engine downloads and phone traffic.

### Pinned startup baseline

The M6 Mini ran GPUI 0.3.0 from main commit `17112c6a77b78e659257f83b093eb24b43a36239` with engine `3745e112235d`, macOS 27.2.1 (`26B131`) and `en1`. The scratch executable matched the CI build after removing signatures from copies. This baseline used driver SHA-256 `9d241c8d463a43cefc7a099ecf4189c9c5a546eb72ae27ec67ccbfccb229f7ac`. The current driver retains the byte totals and adds stricter acceptance checks. [Source build](https://github.com/ardia-browser/ardia/actions/runs/47222218871)

| Pinned 30-second launch | Runs | Sent IP bytes, median (range) | Received IP bytes, median (range) |
| --- | ---: | ---: | ---: |
| Blank | 11 | 54,870 (28,507 to 70,649) | 3,769,299 (2,884,808 to 4,266,879) |
| HTTPS | 11 | 58,479 (46,552 to 70,811) | 4,258,486 (3,696,714 to 4,329,556) |

Eleven pairs passed the capture checks and 7 shared the URLhaus mirror, encoding and body size. The paired HTTPS increase had a median of 11,666 received IP bytes (-72,585 to 936,196). The most divergent pair included 809,618 additional logged response bytes from other uBlock Origin downloads. The reported range is the observed spread on this host. The rejected attempt had no request to the pinned document in NetLog.

### Measurement sensitivity

In three interleaved pairs, the ledger measured 51,335 and 50,968 gzip response bytes for two commit-pinned versions of Cargo.lock. Every pair showed the same 367-byte difference at the document level. The pinned document in the baseline is 210,767 bytes after decoding and 51,335 bytes in the captured gzip response. Use NetLog response counts for a document-sized change. For whole-startup IP bytes, report the run-to-run spread and compare the matched pairs. A difference inside the measured spread needs more repetitions or a quieter workload before calling it a regression.

The archived ardia.dev runs are the first live startup snapshot. They used driver commit `249943899569ab9826dbbeea893dc67a60166ce5`. The packet counting rules are the same as in the pinned baseline. The newer driver adds stricter failure reporting and teardown.

### Replay the evidence

[Download the figure and its embedded evidence](https://github.com/user-attachments/assets/7257c148-9f22-4bda-bf0d-dc81012b6a68). SHA-256 `bfe79ada6812d6c3219f78d293e2ded7bd97bb19adf21e4e11d0f727d46e8758`. Its files include the redacted captures, retained NetLog events, executable identity proofs, and tables by encoding, DNS coverage, 30-to-45-second tails and redacted failure traces. The hosted M5 Max validation used five accepted 45-second pairs and a separately built executable from the same source. Its live page responses differed from the Mini's. [Hosted run](https://github.com/ardia-browser/ardia/actions/runs/47245820246)

Save the download as `ardia-6485-byte-ledger.svg`. From the repo root, extract the files and replay them with the checked-in tools.

```sh
python3 - <<'PY'
import json
from pathlib import Path
from xml.etree import ElementTree

source = ElementTree.parse("ardia-6485-byte-ledger.svg")
metadata = source.find("{http://www.w3.org/2000/svg}metadata")
directory = Path("ardia-byte-ledger-proof").resolve()
for name, content in json.loads(metadata.text).items():
    output = (directory / name).resolve()
    if not output.is_relative_to(directory):
        raise ValueError(name)
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(content, encoding="utf-8")
PY
node ardia-byte-ledger-proof/verify-byte-ledger.mjs scripts/benchmarks/desktop/byte-ledger
```

## Gating a release

The previous stable release is the control and the new release candidate is the candidate. The gate passes when every
row is the same or better. Only stable releases are gated, and only against stable: a nightly is never a control, so
the control stays `dist/<previous stable>/export/Ardia.app` however many nightlies shipped in between.

The GPUI app's stable gate is one command, `scripts/benchmarks/desktop/stable-gate.sh <candidate .app, .dmg or .zip>`
(`--help` lists its options and exit codes; `.claude/skills/release/SKILL.md` › 4b). Under one perflab lock it
downloads the newest published stable below the candidate as the control (or takes `--previous`/`--control`), prepares
ad-hoc signed copies of both, runs `--rounds` (default 2) interleaved rounds of `native-bench --prepared --only
launch,session,windows --launch-runs 6 --runs 2` and reads them with `gate-verdict.mjs`. It refuses a nightly on either
side and a candidate that isn't the GPUI app. A React Native control (0.2.50, the first GPUI stable's) still needs its
own bench bundle (step 2, `--control-bundle`); a GPUI control takes none. The steps below are how the React Native
era's `gate.sh` ran the same gate; it, `smoke.sh` and `ratchet.mjs` now live on `release/legacy-desktop`, and steps 2,
3 and the template cache still describe what native-bench does under `stable-gate.sh`.

1. **Build the candidate with `scripts/release.sh <v> --rc`.** That gives you `dist/<v>-rc/export/Ardia.app`.
   A local Release build is a different app: it's unstripped (about 18 MB against 8.9 MB) and has no secure
   timestamp or notarization ticket, so its launch numbers don't stand for what ships.
2. **Give each app a bench bundle that matches its `NATIVE_API_VERSION`.** native-bench swaps its own bundle
   (`bench-entry.js`) into each app. That bundle has to match the app's native API (`apps/browser/src/platform/nativeApi.ts`
   against `apiVersion` in `packages/shell/ios/AppModule.swift`). On a mismatch, every command fails with
   "Native API skew".
   - When both apps share a version, run the candidate's bundle on both (the default for `--control`). Then only
     native code differs.
   - When the versions differ (0.2.21 is version 4, 0.2.22 is version 5, 0.2.23 is version 6), pass the control its own bundle with
     `--control-bundle`. Keep the bench bundle you gated a release with as `dist/<v>/bench/main.jsbundle`, so the
     next gate can use it as the control. `dist/0.2.21/bench/` and `dist/0.2.22/bench/` hold the bundles from the
     0.2.22 gate.
   - js-bench runs each app's own `Contents/Resources/main.jsbundle`.
   - 0.2.32 and earlier predate the rename: same version 8, but their native modules are `Netnyahoo*`, so the
     candidate's bundle can't run on them. Pass `--control-bundle dist/0.2.32/bench/main.jsbundle` (built from
     `git archive v0.2.32`). Both benches accept a pre-rename bundle's `nn`/`nnPerf` names.
3. **Interleave the two apps.** Run both in one native-bench process with `--control`. It alternates the apps run
   by run, putting the control first on even runs, so both see the same machine. Don't run the apps as two
   separate jobs. The 0.2.22 gate ran 0.2.21 and the RC 15 minutes apart and chased a launch "regression" that
   was only drift. For js-bench, alternate `run --runs 1 --append 1` between the two labels, in a fresh `--out`.
4. **Hold one lock for all of it.** `stable-gate.sh` (and `gate.sh` before it) runs the whole gate as one command under `locked perflab`, so
   no other agent's timing shares the Mac, nothing is left holding the lock after a ^C or a timeout, and it stops at
   once when the lock is busy past `GATE_LOCK_WAIT` seconds (default 3600). `--only prepare` builds the
   bench bundle, copies and signs both apps and makes both template data folders. None of that is a timing, so inside
   the lock `gate.sh` ran it beside `smoke.sh` and `ratchet.mjs`; `stable-gate.sh` runs it alone. The timed rounds then
   run the prepared copies with `--prepared`.
   - Templates are cached in `dist/<v>/bench/templates/` (`<out>/.templates/` for an app outside `dist`), keyed by
     the app's version, build and code signature hash, its bundled uBO, the bench bundle and the page port
     (`--page-port`, default 9476; a busy port falls back to any port and caches nothing). Runs with `--env` or
     `--control-env`, `--seed`, `profiles` or `coldprofiles` never use it. Each store is a new generation that is never changed; a
     run copies the generation it checked and checks the copy again: the same key, uBO's store and blobs within
     limits and unchanged since it was stored, the installed startup components the same versions it recorded, and
     under `--template-max-age` hours old (default 12; 0 turns the cache off). The age limit is there because the
     CRLSet and uBO's lists move: a template from the last gate, days ago, would download them inside every run's
     idle window.
   - The two sides' templates are made together, minutes apart, and used only as that pair, so both start from the
     same component versions and equally fresh uBO lists. When either side has no valid cached template, or the two
     weren't made together, both are made again. So in practice the cache saves the templates (60–90 s a side) on
     the second round and on every rerun of a gate, not across gates.
5. **Use a quiet machine.** Before starting, check `ps` for other agents' builds, benches and test instances. When
   the timing is what you're measuring, run one bench at a time.
   - Pick your own `--port`.
   - Keep the display awake (`caffeinate -d`).
   - If the screen locks or the display sleeps, macOS stops giving windows display-link frames. Pages then paint
     about once a second. native-bench leaves those switches and new tabs out (the visible page drew fewer than 5
     rAF frames in the 250 ms before) and counts them in the "samples left out" row. A nonzero count there means
     rerun with the screen awake; `gate-verdict.mjs` calls such a round invalid.
   - WindowServer captures fail while the screen is locked, but the bench doesn't need any.
   - The instances' windows are on screen, usually in front of everything: when the owner is using the Mac, their
     pointer moving over one wakes that app (hover, cursor updates), whichever version it is. The "idle windows:
     someone used the Mac" rows count the seconds of input during each run's idle windows. Don't call an idle
     regression from runs where they're nonzero. The 0.2.26 gate's idle spikes came in a round the owner was using the
     Mac and didn't come back in 16 more interleaved runs, 8 of them with the owner at work.
6. **Collect two rounds and read them pooled.** A round is one native-bench run with `--only launch,session,windows
   --launch-runs 6 --runs 2`: 6 launches, 2 session runs and 2 windows runs per app, interleaved. Run two rounds, back
   to back, each into a new empty folder, and score only when both exited 0. `gate-verdict.mjs` reads them (the rule
   the 0.2.47 and 0.2.48 gates used). It scores nothing and exits 2 when a round is incomplete: a phase or run
   missing, any run short of its samples (6 launches, 16 switches, 5 new tabs, 3 + 8 new windows, both idle windows),
   samples left out, or the rounds measuring different builds (version, build or code signature hash). A session run
   as its five parts (`--only idle,memory,switch,newtab,newwindow`) counts as the session. A row fails when:
   - the pooled ranges separate: the candidate's best run is worse than the control's worst, or
   - the candidate is worse in both rounds and its pooled median is worse by more than the control's own
     round-to-round spread of medians.
   Overlapping ranges are noise, and so is a row that's worse in one round only. A single round can only fail on
   separated ranges, which is why the gate runs two: one round on a busy Mac separates some row by a hair, a
   different one each time (0.2.47's three rounds did).
   - Compare runs made with the same `--only`: a sub-phase run settles less than a full session.
   - The `windows` phase stays in the gate: it times new windows at one settled tab, which the session's three (at 20
     tabs) don't cover, and it doubles each new-window row's runs. A regression only in one-tab windows failed all
     three window rows with it and none without it.
   - A round takes about 19 minutes, 16 of them the four session runs. Their waits (`--launch-settle 30`, `--idle 60`,
     `--close-settle 30`) are most of that, and each was checked against shorter ones (#3715: three interleaved
     rounds of 0.2.47 against 0.2.48, cumulative rusage and footprint read every 5 s in the same runs, so each
     shorter wait is compared with the full one run by run, 8–12 runs):
     - launch settle 10, 15, 20 or 25 s: the 1-tab idle window still holds startup work (browser wakeups +0.15 to
       +0.38/s, higher in 7/8 to 12/12 runs);
     - a 30 or 45 s idle window: periodic work beyond it goes missing or lands unevenly (20 tabs at 30 s: all-process
       wakeups −4.3/s and CPU −0.17 %, lower in 12/12; 1 tab at 45 s: wakeups +0.33/s, higher in 8/8);
     - close settle 10 s: memory reads 4–10 MB high; 20 s: 0–2 MB high in 7/8.
     So they stay. Don't shorten one without a run-by-run comparison like that.
7. **Clean up.** Afterwards, run `scripts/agent/unregister-builds` and delete your out dir (keep
   `dist/<v>/bench/`: the next gate's control bundle and templates).
8. **The GPUI app on either side.** native-bench tells the GPUI app by `ArdiaMacApp = gpui` in its Info.plist
   (`gpui-driver.mjs`) and drives it through its control socket instead of the JS bench channel, so the same rows
   mean the same user-visible thing on both apps:
   - Its data folder gets `cliControl` on, an approval for the node running the bench
     (`ArdiaControlApprovals.json`, the key the app shows for that binary) and an Air Traffic rule that opens links
     containing `bench-window` in a new window. It launches with `ARDIA_TEST_INPUT=1`, which only lets the socket's
     `input` method close the bench's extra windows (⌘⇧W): background instances refuse `run`.
   - Command rows start at `Date.now()` just before the socket request (the React Native app's start inside its JS):
     tab switch is `activate_tab`, new tab is `new_tab` with the URL, new window is `open_url` routed by the rule,
     a link from another app opening in a new window. The socket's round trip counts against the GPUI app.
   - "with its content" is acmark's `AC_MARK_METAL`: the first `-[CAMetalLayer nextDrawable]` of each window and the
     Core Animation commit after it, as the React Native app's is its first React content and that commit.
   - GPUI runs the phases `GPUI_PHASES` in `gpui-driver.mjs` lists (launch, session and its parts, windows,
     throttle, churn, sample, prepare). native-bench refuses any other phase against it before it prepares or
     launches anything, and every phase writes `results.json` as it ends, so a phase that fails later never
     loses the earlier timings. `--seed big` gets the same GPUI setup as the one-tab template.
   - "launch → JS running" and the JS heap rows are n/a: the GPUI app runs no JavaScript. `gate-verdict.mjs` prints
     n/a for that row and doesn't judge it.
   - The idle windows close the socket (the React Native app pauses its channel); "after an idle minute: command
     answered" is a new connection's `hello` and `status`.
   - A React Native control needs `--control-bundle`: there's no candidate bundle to borrow, and a shipped
     `main.jsbundle` has no bench channel. Build it in a worktree of the control's tag with a real
     `pnpm install --frozen-lockfile` (Metro can't bundle through `worktree-setup`'s linked folders), then
     `react-native-macos/scripts/bundle.js bundle --entry-file scripts/perf/bench-entry.js --platform macos --dev false`
     and `hermesc -emit-binary -O`, as `buildBundle` does.
   - Signing the copies needs the login keychain unlocked: over ssh it is locked (`errSecInternalComponent`), so make
     the copies where it is (`prepareApp` from `scripts/lib/app-copy.mjs`, with `INJECTION_ENTITLEMENTS`, plus a
     `prepared.json`), copy them to the bench Mac and run the rounds with `--prepared`.

```sh
scripts/release.sh 0.2.52 --rc
scripts/benchmarks/desktop/stable-gate.sh dist/0.2.52-rc/export/Ardia.app --out <your scratch dir>/sg   # exit: the verdict, or the step that failed
```

On `release/legacy-desktop`, `gate.sh --help` lists what it runs: `smoke.sh`, `ratchet.mjs run --own` and `native-bench --only prepare` side by
side, then two rounds (`native-bench --prepared --only launch,session,windows --launch-runs 6 --runs 2`, each in a new
`mktemp -d` folder), then `gate-verdict.mjs` on both. On a pass it keeps the candidate's bench bundle as
`dist/<v>/bench/main.jsbundle` (step 2: the next gate's `--control-bundle`, its default) before you delete the out dir.
Its exit status is the verdict's (0 pass, 1 a row fails, 2 invalid), or the step that failed (10 smoke, 11 ratchet,
12 prepare, 13 and 14 the rounds, 15 the verdict didn't run; 70 when it passed but couldn't keep the bundle; 71 when an
app instance it launched is still running after cleanup, whatever the verdict). None of
those is the lock's own 75-77, so a failed step is never retried or reported as a busy lock. INT, TERM or HUP to it or
its process group stops every job it started (INT, then TERM, then KILL), then stops the app instances its jobs launched, and the lock stays held until all of them have exited. Jobs run with
`TMPDIR` set to a scratch folder of the run's own (`/tmp/ac-gate.XXXXXX`, which also holds the ratchet's report in
`ac-ratchet/`), and the benches keep their data in `<out>/prep` and each round's folder, so every instance they launch
has `ARDIA_DATA_DIR` or `HOME` inside one of those. `bench-sweep.mjs` checks those markers again before each SIGTERM
and SIGKILL. It reads the environment from `/proc` on Linux and via `python3` and `KERN_PROCARGS2` on macOS.
Both preserve spaces in folder names. A process can disappear between checks. If the macOS helper fails or the
entire scan yields no readable environments, `bench-sweep.mjs` reports the error and exits 1. When some still run, the
gate exits 71, whatever the verdict. Each run's bookkeeping folder, `<out>/.run.XXXXXX` (the worker's pid, each job's
group marker, the marker folders), is removed at the end unless cleanup failed, and a second gate on the same `--out`
touches nothing of a running one before it holds the lock. A round also records each side's build identity and the
hash of the bench bundle inside the app copy it ran, and `gate-verdict.mjs` refuses rounds where either differs.

js-bench is triage, not part of every gate: the ratchet (`ratchet.mjs run --own`) already checks the same commits,
renders, store updates and timers on the candidate's own bundle, as counts that don't move with load. Run it when the
ratchet failed or a gate row needs explaining, alternating the apps one run at a time:

```sh
for i in 1 2 3; do for app in $PREV:dist/$PREV/export/Ardia.app rc:dist/$V-rc/export/Ardia.app; do
  node apps/browser/scripts/perf/js-bench.mjs run --app ${app#*:} --bundle ${app#*:}/Contents/Resources/main.jsbundle \
    --label ${app%%:*} --runs 1 --append 1 --out $OUT/js
done; done
node apps/browser/scripts/perf/js-bench.mjs compare $OUT/js/$PREV.json $OUT/js/rc.json
```

For a question that the phases don't answer, don't fork native-bench into a probe. Prepare the copies once with
`--only prepare`, then iterate on them:

- `--prepared` reuses the signed copies without rebuilding or re-signing.
- `--only switch`, `newtab`, `memory`, `idle` or `newwindow` runs one part of a session.
- `--only newtabkey,navigate` runs the J2 and J4 journeys from real key events (below). Add `--journey-n` (iterations per run, default 10) and `--page-port`.
- `--env K=V` passes extra environment, such as a trace switch or an extra `DYLD_INSERT_LIBRARIES`.
- `--hold <secs>` keeps each measured instance alive so you can attach `lldb -p`, `heap` or `vmmap`.

If you need a new measurement, add it as a phase and commit it.

### Against 0.2.17 (0.2.28's and 0.2.29's release notes)

`scripts/release-compare-0.2.17.sh <rc app> <out dir>` ran the comparison those notes' "Faster" tables came from, with
`scripts/release-compare-table.mjs` making the table; both are in git history (`git show 2713787d:<path>`).
0.2.17 is CEF-era: it has no native API version check, no field timing and no perf probe or dev harness in a release
bundle, so `--control-bundle` was a bundle built from 0.2.17's own tree with the legacy command channel
(`apps/browser/scripts/perf/legacy-bundle.mjs` and `scripts/perf/legacy/`, in git history: `git show f4c816d5^:<path>`). Comparable rows: launch (to
window with its content, to first page painted), first launch after an install (`--fresh-copy`), tab switch, new tab,
new window, idle CPU and wakeups at 1 and 20 tabs, memory. Not on 0.2.17 (kept in the table as "–"): the J2 and J4 journeys
(`newtabkey`, `navigate`), the frame rig, the js-bench and ratchet counts.

## The quick nightly gate

Every nightly is timed against the previous published nightly before it publishes, in about 15 minutes on mini
(`.claude/skills/release/SKILL.md` › The nightly loop):

```sh
.claude/skills/release/scripts/nightly-gate.sh <version> <dry-run id>          # from the release Mac: CI's candidate
scripts/benchmarks/desktop/quick-gate.sh <Ardia.app|.dmg|.zip> [--previous <v>]  # on the bench Mac itself
```

`quick-gate.sh` downloads the previous nightly's DMG (`--previous` names one; `--control` takes any app instead),
makes ad-hoc signed bench copies of both (scratch launches use Chromium's mock keychain, so nothing reads the login
keychain and it runs over ssh), seeds both templates with two profiles, then runs two rounds of
`native-bench --quick` under the perflab lock and reads them with `gate-verdict.mjs --quick`. A quick round is, per
side, interleaved: 4 launches, then one instance that settles 15 s, idles 20 s at 1 tab, opens 9 tabs, switches 8
times, swipes between the two profiles 6 times on the sidebar and opens 4 new windows.

| Row | Measures |
|---|---|
| launch → window shown with its content | as in the stable gate (acmark) |
| tab switch → shown | `activate_tab` → the page visible and 2 frames drawn, median of 8 |
| idle wakeups 1 tab, browser | the browser process's wakeups/s over the 20 s idle window |
| profile swipe → main-thread turn p99 | Main-thread turns starting within 700 ms of each successful swipe. The gate takes the slowest 1% rank rounded up over the smaller of the measured turn count and the expected frame count at the detected display rate. This limits dilution from idle turns. Six complete windows with enough turns use rank 3 at 60 Hz and rank 6 at 120 Hz. The summary also shows p99 over every measured turn. A missed profile switch invalidates the round. |
| new window → on screen | `open_url` routed into a new window → the window on screen, median of 4 |

Two more rows come from an `energy` run per side, with a visible window (launched with `open -g` and no background
mode, so it's on screen but never takes focus): 3 loaded tabs idle for 60 s, then a looping local H.264 video for
30 s. They read the process tree's billed energy (`ri_billed_energy`, as mW), CPU and wakeups, plus the GPUI app's
presented frames per second. A window only gets display-link frames on an awake, unlocked screen, so these rows count
only runs where `acperf display` said so, and video power only when the video played; otherwise they print "not
measured" and don't make the round invalid. mini's screen is usually locked, so on mini they need the owner to
unlock it first.

A quick row fails only when it's worse in both rounds and its pooled median moved by more than its limit (the larger
of a share of the control's median and an absolute floor, `QUICK_GATE_ROWS` in `gate-verdict.mjs`). With one session
a side a round, the stable gate's separated-ranges rule fails a build against itself about one row in six. Exit 0
pass, 1 a row fails, 2 a round is invalid; the publish waits for 0 unless the owner overrides.

## The ratchet

Wall-clock can't gate a release by itself: the same build moves ±20% between runs on a busy Mac, and a gate that cries
wolf gets ignored. Counts don't move: React commits, renders, store updates, native→JS tasks, timers and document writes
per interaction mostly come out to the digit in every run, and so do the builtin calls of the Node hot paths.
`ratchet.json` holds a ceiling for each count that proved steady; a ceiling is lowered when a change cuts the count and
raised only by hand, with the reason in the commit. Nothing runs in CI, so the check is a command:

```sh
node apps/browser/scripts/perf/ratchet.mjs run            # about 2 minutes: bundle the tree; the journeys, the one-tab launch and the Node counts side by side; check
node apps/browser/scripts/perf/ratchet.mjs run --instr    # the same, plus the instruction counter
node apps/browser/scripts/perf/ratchet.mjs run --own --app dist/<v>-rc/export/Ardia.app   # a release candidate's own bundle
node apps/browser/scripts/perf/ratchet.mjs check <report.json>          # a js-bench report you already have (several runs: the median run)
node apps/browser/scripts/perf/ratchet.mjs check <reports> --retry <retry report>   # a run's verdict again, its retry merged per scenario as run does
node apps/browser/scripts/perf/ratchet.mjs lower <report.json>          # lock in the counts a change cut; prints the diff (takes --retry too)
node apps/browser/scripts/perf/ratchet.mjs baseline       # rebuild ratchet.json (8 runs of each session in 4 hidden instances at once, about 5 minutes; --lanes <n>)
node apps/browser/scripts/perf/ratchet.mjs baseline --measure-only   # the runs only; then `init <the reports it prints> --adopt` merges them without raising a ceiling
```

`run` bundles the tree (about 6 s), then runs three things at once: the ten journeys in one hidden instance, the one-tab
launch in a second (its own test-server port, remote-debugging port, data folder, app copy and report,
`<label>-small.json`), and the Node counts. Test-server ports start at `--port` (default 47831) and remote-debugging
ports at `--cdp-port` (default 9700), one per run each instance actually makes; both are checked before anything
launches. On ⌃C or a SIGTERM the ratchet passes the signal to each js-bench, which quits the instances it opened as it
does on its own, waits up to 20 s for them, then SIGKILLs whatever is left of each js-bench's process group and exits
130 or 143. The bundler and the Node and instruction counters are killed at once.
The instruction counter (`--instr`) runs after them, alone. It exits 1 and prints a table of the counts over their
ceiling. A count over in the first run gets one more run, and only a count over in both fails: a real regression is in
both, a pointer moving over the hidden window or the window deactivating mid-scenario is in one. The second run is the
journeys in order up to the last one with a count over, not that scenario alone: a scenario's counts depend on the
ones before it (`openClose` straight after `startup` mounts 6 fewer components on close, `ContextMenuArea` included, than
after `pageLoad`, and `pageLoad` alone runs about 12% more tasks and timers). The one-tab launch runs again only when one
of its own counts is over, and `nodeChurn` never does: its worst run decides. `run` saves the Node counts
(`<label>-micro.json`) and ends by printing the `check` line, quoted for a shell, that gives the same verdict from the
saved reports: the reports, `--retry` for each retry report, `--micro` and, with `--instr`, the measured count. Passing a
retry report as a plain report instead would drop the scenarios it didn't rerun. A report of several runs is judged by its median run. Against the old serial flow (median of 3, interleaved, `--bundle` given): a run 143 → 126 s, and one with
a `pageLoad` count over 281 → 223 s; a count over in `launch` reruns only `startup,launch`.

`baseline` spreads the journeys' 8 launches (`--runs`) over 4 hidden instances (`--lanes`, default 4; both positive whole
numbers; each lane has its own label,
ports and data folders) and counts the Node hot paths alongside, then runs the 8 one-tab launches one at a time, alone,
and the instruction counts after. Journeys side by side don't move each other's counts: over 8 serial and 8
four-at-once runs (#3737), all 50 exact group totals were the same in every run and every gated count's range
overlapped. The one-tab launch does move: sampled four at once, `small.launch.storeKeys` came out 43 to 49 against 43 in
every serial run, so it isn't sampled in parallel.

Before a scenario measures, `settleWindow` (`bench-app.js`) saves the session and waits for it to land
(`ac.persistence.sessionSaved`: every changed document written, held pins landed; a bundle without it flushes
synchronously; a save that reports failure or throws fails the run rather than measuring on top of it, and a slow one
is bounded by the scenario's own deadline), then waits for 3 s with no document write and then for a 1 s window with no new one-shot timer (or the
same ones as the window before). Those waits, and the short sleeps the scenarios take before them, stay as long as they
were: shorter ones change what is counted. With 500 ms windows, or one 2 s wait, the reader-mode check
(`state/reader/reader.ts`: 250 ms after a tab shows, again 1.5 s later) for tabs the warm-up switches left unchecked ran
inside the measured switches in some runs (`switchTabs.timers.setTimeout:anonymous` 27 to 43, `switchTabs.subNotified`
4004 to 4046, against 27 and 4004 in every run with the 3 s wait). Tracking the app's pending timers, a 4 or 6 s floor
of short windows, and waiting for every tab to finish loading didn't stop it, and dropping the sleeps before a settle
moved `idle.timers` (5 to 6) and `open.timers` (−5%).

### What is steady

The scenarios run in a fixed order (`ratchet.mjs` header says why): `startup`, `launch` (all the launch's work, read
once it has stopped), `idle`, `typing`, `switchTabs`, `scroll`, `hover`, `pageLoad`, `openClose`, `nodeChurn`, with
`--options '{"seconds":5}'`, followed by a second launch from a one-tab session (`js-bench.mjs --seed small`, counts
prefixed `small.`). `launch.firstCommitMounts` (and `small.launch.firstCommitMounts`) is what the launch's first React
commit mounted (`acPerf.firstCommitMounts`): the first frame waits for all of it. `nodeChurn.nativeNodesLeft` is how many
of React Native's native animated nodes outlive a churn (20 tabs visited, then 60 tabs opened and closed and 120
switches): the probe counts `createAnimatedNode` against `dropAnimatedNode` (`acPerf.nativeNodes`), and anything above 0
is a node left behind for every tab or switch, for the life of the app. A tab stays open 60 ms (its 13 nodes are created
about 12 ms after the open, 27 ms at worst on a loaded Mac); the gaps after a close and between switches are 10 ms (a
close's drops land within about 13 ms, and the gap doesn't change what is left at the end). It still waits 1.5 s
before reading the start count and 2.5 s after the last switch: a shorter wait before sampled the start count before 13
late nodes of a cold launch arrived, and a shorter one after missed a node a deferred job leaks a second or two later. A
deliberate leak of one node per opened tab, one per switch, or one 1 s after the last switch comes out the same with
the old churn and this one. The census behind `ratchet.json` is 8 launches of 0.2.27's Release app with the tree's
bundle.

Group totals per scenario over the 16 baseline runs (two batches of 8): a bare number repeated in every run is gated
exact, `a–b~` moved and is gated as noisy (ceiling: the largest plus 10%), `a–b x` moved too much to gate. Each
scenario also has named exact counts (one component's renders, one store key, one task): 471 exact counts in all, 54
noisy totals, 15 Node counts and the instruction count.

| Journey / scenario | commits | renders | hostUpdates | storeUpdates | mounts | listenerCalls | tasks | timers | writes |
|---|---|---|---|---|---|---|---|---|---|
| J1 launch (all of it) | 37–60~ | 654–970~ | 340–516~ | 23–77~ | 5594–5684~ | 470–1942~ | 235–500~ | 394–593~ | 9–15~ |
| idle, 5 s | 0 | 0 | 0 | 0 | 0 | 0 | 25–28~ | 12–18~ | 0 |
| J2 typing, 30 keys | 122–150~ | 1825–2756 x | 1203–1789 x | 19–20~ | 106–187 x | 56 | 113–171 x | 177–198~ | 0 |
| J3 switchTabs, 12 | 24–36 x | 676–850~ | 336–430~ | 25–26~ | 1001–1041~ | 950 | 325–355~ | 575–591~ | 2–3 x |
| scroll | 0–142 x | 0–2116 x | 0–1208 x | 0–12 x | 0–469 x | 0–342 x | 364–651 x | 250–306~ | 0 |
| hover, 24 rows | 25 | 672 | 384 | 1 | 168 | 0 | 36–39~ | 55–64~ | 0 |
| J4 pageLoad, 3 loads | 46–58~ | 2172–2281~ | 1201–1253~ | 84–116~ | 33 | 2430–3380~ | 853–980~ | 1760–2058~ | 5–8~ |
| J2 openClose, 20 tabs open | 67–107~ | 1454–2366~ | 771–1282~ | 98–273 x | 2254–2306~ | 2122–7289 x | 894–1119~ | 1211–1460~ | 4 |
| J2 openClose, 20 tabs close | 43–80 x | 1114–1789~ | 580–958~ | 56–138 x | 1526–1636~ | 1335–3694 x | 687–819~ | 1154–1286~ | 4–5~ |

What repeats: everything `hover` does, the idle app's zeros (no commit, render, store update or write in 5 s), `typing`'s
56 store-listener calls, `switchTabs`' 950, `pageLoad`'s 33 mounts, `openClose`'s 4 writes, and 471 named counts (which
component renders how often, which store key changes, which task runs). What doesn't: anything that follows a page's
load progress (the launch's restore, `pageLoad`, `openClose`: a page reports progress at its own pace), and the
outliers that a stray window event makes in single runs (`scroll` had 3 runs of 16 with work in them, `typing` 4 with
extra commits). `switchTabs` commits, renders, hostUpdates and storeUpdates were identical in all 8 runs of two earlier
censuses on a calmer machine, and `typing` commits were 122 in 7 of 8; one run in 16 of the baselines above broke each,
which is why they are noisy here. The baselines were taken with the machine loaded (agents building: load average about
300), so they are the worst case; `ratchet.mjs baseline` on a quiet machine would move some of these `~` and `x` counts
to exact.

Re-based on `dcd3ce1f` (8 launches of each session, the machine quiet at the start: load average 4): the render cuts of
the sprint's first day came in as lower ceilings (`init --adopt` never raises one). The big ones: `pageLoad` renders
2172–2281 → 1182–1198, hostUpdates 1201–1253 → 644–648, listenerCalls 3380 → 2532; `typing` renders 1825–2756 → 1225–1321 and
hostUpdates 1203–1789 → 783–839, with commits steady at 122; `switchTabs` renders 676–850 → 676–697. The first commit of a
launch mounts 1150 components on the 200-tab session (2757 before `7184f7e8`) and 133 on the one-tab session, in every
run. Three exact counts came out higher than the 0.2.27 baseline and keep their ceiling, so `check` fails on them until
someone fixes the code or raises them by hand with a reason: `switchTabs.listenerCalls` 950 → 975 and
`typing.listenerCalls` 56 → 57 (one more store listener, and 25 more calls over 12 switches), and the launch renders
`ScrollView` 18 → 22 (two more `SidebarPage` renders). With the machine quiet, `typing` commits and listenerCalls,
`switchTabs` commits, hostUpdates, storeUpdates, listenerCalls and mounts, and `launch.firstCommitMounts` were identical in all 8
runs.

**Store fan-out counts** (`<scenario>.subNotified`, `<scenario>.selectorCalls`: subscriptions a store update woke, and
selectors evaluated, from the probe's `selectors` option; totals only, since the per-site names are call stacks). The big
session's runs carry the probe now (a tenth slower, no other count moves: 2 runs without it came out with the same counts as
3 with it). Over 6 runs on the 200-tab session: `switchTabs` 4052 and 6886, `hover` 10 and 202, `idle` and `scroll` 0, all
identical in every run, so exact; `pageLoad` 9115-9275 and 10118-10276, `typing` 205-219 and 1235-1245 and `launch` 4677-7313
and 9132-11877 wobble with load timing, so noisy (largest plus 10%). A sidebar row that subscribes to the global store
again shows up here at once: `switchTabs.subNotified` grows by the row count per switch. Ceilings for runs without the probe
(an app from before it) read as 0 and pass.

### Policy

- **exact**: a count that took the same value in every baseline run. Its ceiling is that value. Group totals are held to it
  exactly; named counts (one component's renders, one task's calls, one timer) are gated too, so a regression says where
  it is, but get 2 or 5% of room: a timer firing once more says nothing, and the total says whether the work grew.
- **noisy**: a group total that moves between runs because pages and timers finish at their own pace, with its median
  within 30% of its largest value. Its ceiling is the largest value plus 10%: it catches a regression, not a few
  percent. `lower` leaves these alone.
- **micro**: builtin-call counts of `micro-bench.mjs counts` (omnibox keystrokes on the seed profile, sidebar, strip and
  group entries at 500 and 1000 tabs, group names). Exact: Node runs them with nothing else going on.
- **instr**: instructions retired per round of `micro-bench.mjs instr`: the largest of 3 baseline measurements plus 4%.
- Not gated: counts that wobble beyond that, which are the ones driven by how fast a page loads: `openClose` (20 tabs
  loading), `startup` (a race against the rest of the launch; `launch` replaces it), and the byte count of the session
  writes. They stay in the js-bench report.
- A new component, task or timer that has no ceiling shows up in the group total's ceiling, not on its own: `check`
  lists the biggest counts without one.
- The ceilings are for probe revision 2 and bench revision 4 (`perfProbe.ts` `PERF_PROBE_REVISION`, js-bench
  `BENCH_REVISION`). `check` warns when a report has another; rebuild with `baseline` after a change that redefines a
  counter.

### In the release gate

On `release/legacy-desktop`, for a React Native release: `ratchet.mjs run --own --app dist/<v>-rc/export/Ardia.app`
must print `ratchet: ok` before publishing (the GPUI app runs no JavaScript, so `main` has no ratchet step). Counts need no perflab lock (they aren't timings), but run it on a Mac that isn't busy with someone's timing
run. After a release that cut counts, `ratchet.mjs lower` and commit.

### Node instruction counts

Valgrind doesn't run on macOS arm64, and `perf` doesn't exist. What works without root is the CPU's own counter through
`/usr/bin/time -l` (`instructions retired`, from `proc_pid_rusage`). Under `node --predictable` (one thread, no concurrent
compiler) a whole `micro-bench.mjs instr` process repeats within 0.3%, and the difference between a run of 10 rounds and
a run of none, divided by 10, within 0.5% on a quiet machine (289–292 million instructions a round in 6 runs) and 1.7%
with the machine loaded (295–300 million in 4 runs). That is too loose to detect a 2% change, so it gets a 4% tolerance, and the exact builtin-call counts (`ops.mjs`) are the sharper tool. `kpc`
and `xctrace` counters need root or Instruments and weren't tried.

### Do the counts track wall-clock?

`ratchet-proof.mjs` (deleted 2026-11-09; `git show 3737e1b79:apps/browser/scripts/perf/ratchet-proof.mjs`) ran one workload
on two revisions of the source, exported with `git archive` (nothing is checked out), and printed the exact builtin calls
and the median wall-clock side by side. The pair is `f3417151^` and `f3417151`,
the commit "Strip and sidebar entries look tabs' groups and splits up by index", which stopped `sidebarEntries` from
searching every split for every tab on a title change:

| tabs | builtin calls (exact) | median wall-clock |
|---|---|---|
| 200 | 2,691 → 861 (−68%) | 0.28–0.32 → 0.05–0.12 ms (−62 to −83%) |
| 1000 | 49,271 → 4,121 (−92%) | 19–66 → 0.47–0.60 ms (−97 to −99%); 3.1 → 0.16 ms (−95%) on a calmer machine |

(Five runs under the perflab lock with the load average at about 300, so the milliseconds are inflated and spread out;
the 3.1 → 0.16 ms line is one run on a calmer machine. The calls are the same in every run.)

Both fall, by more on the bigger window, as a quadratic-to-linear fix predicts, and the time falls further than the
calls because a call isn't weighted by what it costs (the old code's calls were array scans). **Proven:** builtin calls
for Node store work: a fix that cut the work cut the count by 68% to 92% and the time by 62% to 99% in every run. **Not proven:** the app-side counts (commits, renders, host updates) against
milliseconds. They are the same kind of count and `render-bench.mjs` times each component's renders, but no fix since the
probe existed has been timed by the native bench with the machine quiet enough to see it; the first one should be added
here with its before and after. Until then a drop in a React count is a drop in work, and a rise is a regression only in
the sense that something now renders, commits or stores more than it did.

**In-app proof (2026-10-06, the sprint audit):** `96fb0ab0` (sidebar rows wake only for their own tab), reverted on the
tree's bundle as the "before", against the tree as the "after", both on 0.2.27's Release app, js-bench `idle,switchTabs`
on the 200-tab seed (12 switches between loaded tabs; `steps` is the JS-thread time of each switch: the store update,
its listeners, every subscription it woke, React's render and commit). Counts (`--probe selectors`, one run each,
deterministic): subscriptions notified 19,551 → 4,052 (−79%), selectors run 22,437 → 6,886 (−69%), renders 676 → 676,
commits 24 → 24. Timing (no selectors probe, under the perflab lock, 5 runs each interleaved, 60 switches a side): median
14.22 → 14.28 ms a switch, mean 14.54 → 14.94 ms; run medians 12.1–17.6 before, 11.4–16.6 after. **No difference.** A 79%
cut in subscriptions notified (~1,300 fewer selector calls a switch) saved less than the run-to-run noise (~1 ms); the
same pair run with the selectors probe on did show 332 → 272 ms over 12 switches, but that probe times every selector,
so it made each one expensive. The store fan-out counts are **not** a proxy for time at this size.

Which counter families gate on proof:

| Family (ratchet / framecounts) | Status | Evidence |
|---|---|---|
| Node builtin calls (`micro`), instructions (`instr`) | **proven** | `f3417151` above (`ratchet-proof.mjs`) |
| Store fan-out: `subNotified`, `selectorCalls` | **unproven; failed its test** | `96fb0ab0` above: −79% notified, −69% selectors, no change in JS time per switch at 200 tabs |
| `renders`, `hostUpdates`, `mounts` | unproven | No fix that cut only these has been timed in-app yet (`099fc058`: page-load renders 414 → 134 is the candidate) |
| `commits` | unproven | No sprint fix moved commits alone |
| `storeUpdates`, `listenerCalls`, `tasks`, `timers`, `writes` | unproven | `e401203e`'s own A/B cut listener calls 6,524 → 5,086 with listener time 34.0 → 35.9 ms: a count that fell without the time |
| Frame rig layout passes, mount batches, UI blocks, view updates | unproven | Deterministic; not yet tied to a timed fix |

An unproven count still gates (a rise is more work), but a drop in one is not reported as a speed-up until it has a timed
before/after like the ones above.

### Complexity check (sprint audit, 2026-10-06)

Each sprint change's production lines (tests and frozen specs not counted) against what it saves per action. The bar:
a special case, cache or deferral that saves under 0.5 ms an action isn't worth its lines unless it is also simpler.

| Change | Prod lines +/− | Gain per action | Verdict |
|---|---|---|---|
| `96fb0ab0` sidebar rows on per-tab watchers | +294 −78 | none measurable: 14.22 → 14.28 ms median per switch at 200 tabs (above) | **out of proportion**; owner's call (revert, or keep for its scaling at 500+ tabs, untimed) |
| `3963c7f0` hidden panes stop following stores | +149 −39 | notified 3,270 → 878 per switch at 100 tabs: the family above, which showed no time | time it before keeping |
| `8def9b0b`, `cf07e5f6`, `5020c202` keystroke work | +286 −102 | 1.3 → 0.4 ms (URL), 2.4 → 0.85 ms (phrase) per key in Hermes | keep |
| `dca4bb3a` letter/digit masks in matchActions | +29 −5 | ~0.03–0.05 ms per key (+374 / +465 builtin calls a key without) | **removed** (`b968c4fd`) |
| `477ad6d7` history view copies once | +29 −17 | 13.4–16.5 → 6.7–8.8 ms JS per page load | keep |
| `db144ef6` history changes coalesced per event | +37 −7 | 1.5 store updates per background load (~0.3–0.5 ms) | borderline: kept, covered by `state/history/historyView.test.mjs` |
| `e401203e` store transactions for a flush | +101 −5 | none measured: a single load unchanged; 20 tabs at once 34.0 → 35.9 ms listener time | **should go**; not reverted because `state/pins/pinMirror.ts` (in progress) relies on its listener semantics |
| `861b3b73` pane list memos | +55 −16 | ~0.4–1 ms per switch at 100 tabs (probe-inflated) | keep; time it |
| `a3c9eff4` mounted set | +4 −1 | ~n²/2 string compares per switch | keep (simpler than before) |
| `33e88e6f` page progress out of the store | +84 −13 (incl. preload hunks swept in) | 2 fewer store updates per load | keep |
| `099fc058`, `cbfeb1ab`, `9b7eab76` narrower reads, memo leaves | +71 −51 | renders 414 → 134 per page load; 45 → 25 per key | keep (unproven family) |
| `7184f7e8`, `e261559a` deferred sidebar rows | +146 −90 | first commit mounts 2757 → 1150 | keep; `apps/browser/scripts/layout-shift-test.mjs` holds the no-shift rule |
| `d7e6372a`, `bdee6047` legacy-file launch work | +69 −10 | 400 ms of bundle evaluation, but only on a launch with an old history.json / bookmarks.json | see below |
| `be2ca8f7` update prewarm | +94 | 130–190 ms on an update's first launch | keep |
| `9947002f` field timing listener only when sharing | +9 −2 | µs per store update | keep (also correct: off means off) |

**The big seed measures a migration users don't run.** `seed.mjs` writes the session plus a legacy `history.json` and
`bookmarks.json`, and native-bench's `--seed big` template is written without launching, so every big-seed launch (js-bench,
the ratchet's `launch`, native-bench `--seed big`, the frame rig) moves 5,000 history entries and 1,000 bookmarks into
Chrome. Real users did that once, at 0.2.20. `d7e6372a` and `bdee6047` sped that path up (bundle evaluation 531–701 →
139–274 ms in the seed), which users almost never see. Until the seed is a migrated profile (a template launched once,
legacy files gone, then copied per run), read big-seed launch numbers as "launch plus a one-time migration".

## What the rows measure

### native-bench

Launch rows count from just before `open -g -n`. Command rows count from `Date.now()` in the app's JS as the
command starts.

Every run starts from a copy of one template, made by a seeding launch that also waits until uBlock Origin has saved
its compiled engine (the three `cache/selfie/static*` keys in its `chrome.storage.local`) and its storage has gone quiet
(`ubo-cache.mjs`, 90 s deadline). Without that wait every run was uBO's first launch with a stale cache: about 7 s in,
uBO wrote a 26 MB engine through the browser process, which peaked about 200 MB higher for under a second and, in a
third to half of runs, kept 60 to 70 MB until quit, so the memory rows swung by that much from run to run.

| Row | Measures |
|---|---|
| launch → window shown | The first on-screen window of at least 300×200 with alpha > 0 (CGWindowList) |
| launch → window shown with its content | The later of that and the commit of the Core Animation transaction carrying the first React content (acmark) |
| launch → JS running | The bench channel loading, after the app's `index.js` and its imports |
| launch → first page painted | The restored tab's first-contentful-paint |
| launch → first page's first frame | The restored tab's first `requestAnimationFrame` |
| idle CPU, idle wakeups/s | rusage over the whole process tree (or one process kind) across `--idle` seconds, with the channel paused, at 1 tab and at 20 tabs |
| seed tab loaded / active tab loading: wakeups/s, CPU | `--only loading`: the same rusage over `--idle` seconds with the seed tab loaded, then with a new active tab on `/hang` (headers and a first chunk, never the end), so the toolbar's stop button breathes the whole window. "runs where the app saw it loading throughout" checks `tabLive` before and after |
| memory (phys_footprint) | The tree's footprint at 1, 10 and 20 tabs, and 30 s after closing back to 1. The "browser process" rows count that process alone. |
| JS heap (Hermes), JS allocated (Hermes) | `HermesInternal.getInstrumentedStats()` right after each memory reading: `js_heapSize` (what the GC holds, which grows and shrinks in 4 MB segments, so a few hundred KB of live objects can move the browser process by 4 MB) and `js_allocatedBytes` (every allocated object, including garbage the GC hasn't collected yet, so it reads above the live set until a collection) (#3344) |
| idle windows: someone used the Mac (…with the pointer moving over the window) | Seconds of mouse, trackpad or keyboard input during the run's idle windows (HIDIdleTime polled every 250 ms), and of those, with the pointer moving over the instance's window |
| after an idle minute: command answered | The first command's latency after the 1-tab idle (catches App Nap) |
| samples left out | Switches and new tabs dropped because the page got fewer than 5 frames in 250 ms |
| tab switch → shown | `switchToTab` → the page turns visible and has drawn 2 frames (median of 16 among 20 tabs) |
| new tab → first paint / first frame | Store `newTab` → the page's FCP / first frame (median of 5) |
| new window → on screen / with its content / first paint / first frame | `openWindow` → the window on screen (2 ms polls) / the later of that and its content commit / its page's FCP / first frame |
| J2 ⌘T key → JS has the new tab / command bar committed / on screen / typeable | A real ⌘T posted to the instance's pid (acperf `postkeys`), from the key down's own timestamp (what the field journeys start from) to the app's field-timing marks: the store has the new tab, its command bar's layout effect, that commit's Core Animation transaction committed, its field focused and on screen. The last is the J2 total. Sharing is on in the instance's data folder and nothing is uploaded (`bench-offline.js`). |
| J2 keystroke → its suggestions on screen | One real key into the typeable bar → the commit with its suggestions on screen (the mark `suggest`) |
| J2 ⌘T key made → the app's event loop saw it | The key's timestamp → acmark.m's key monitor. Part of every J2 and J4 row. `acperf hands ⌘T over → the event's timestamp` is the poster's own lead (not in any row) |
| J4 Enter → engine asked to load / Chrome started / committed / first contentful paint | A URL of the bench's local page typed with real keys (25 ms apart) into a new tab's bar (⌘T) or a page's panel (⌘L), then a real Enter: the app's marks `request` (our side), `start`, `commit`, `fcp`. The page's own first contentful paint over CDP is the same number. `request → fcp` is the engine's and the network's share (a local server here) |
| journeys: iterations lost, load average | Iterations where a key never arrived (CGEventPostToPid sometimes drops a key; the app's key log catches it and the key is made again), a bar or panel never opened, or a page never painted; the 1-minute load average at each run's start and end |

### What the frame rows measure

`--only frames` (timings, run under the perflab lock) and `--only framecounts` (counts, no lock) run the app's own UI
interactions on the big seed (200 tabs in two profiles) and ask, per interaction, how many frames the main thread
delivered. `--frames-n` repetitions (default 8; `framecounts` at most 3) per run, `--runs` runs per app, interleaved
with `--control`. They need the display on: `acperf display` is checked before and after, a run on an asleep or
locked display is left out ("runs skipped"), because macOS stops giving windows display-link frames then.

The probe (`acframes.m`, loaded with `AC_BENCH_FRAMES=1`) links a `CADisplayLink` of the window's screen, asked for the
screen's maximum rate (`NSScreen.maximumFramesPerSecond`: 120 on a ProMotion built-in display, 60 on an external
one; the "screen ..., maximum refresh rate" row says which). A tick is the main thread getting to a vsync. Each
interaction's window starts at the interaction (a real key event for the command bar, the store call otherwise; the
scroll and hover are driven in-process from the display link's own ticks, so they are stepped by frames) and ends a
fixed time later.

The two "pointer on the rows" scrolls are the ones that stand for a person scrolling the sidebar: hover and the cursor
do their work only where the pointer is, and a hidden instance's pointer is elsewhere. The probe's `pointer` op answers
`+[NSEvent mouseLocation]` and the window under it with a point in the middle of the list until the repetition ends, and
on each scroll step it sends `mouseExited:` and `mouseEntered:` to the hover views that left and came under that point,
as AppKit does with a real pointer in the window (its own events never reach a hidden instance). One
scroll is the in-process flick again (4000 pt a second, the fast case); the other is `acperf postscroll`'s trackpad
flick, real scroll events with phases and momentum.

| Row | Measures |
|---|---|
| frames delivered | Display-link ticks in the window; the screen asked for window / refresh interval of them |
| dropped | Missed display-link intervals, calculated from each gap and the measured refresh period. A gap of three periods contributes two. |
| ticks over 8.33 ms / over 16.7 ms | Ticks that came more than 8.33 (16.7) + 2 ms after the one before: a 120 Hz (60 Hz) frame the main thread did not deliver. On a 60 Hz screen every tick is over 8.33: read that column only when the rate row says 120. |
| refresh intervals skipped (results.json) | Σ round(gap / refresh) − 1 over the window's gaps |
| worst frame | The longest gap between two ticks |
| main thread busy / longest stall | Main-thread run-loop iterations (AfterWaiting → BeforeWaiting, past Core Animation's commit observer): their sum, clipped to the window, and the longest one that started in it. One iteration over 8.33 ms always costs a frame. Includes the Core Animation commit but not the render server or GPU. |
| JS thread busy / longest task | The same on React Native's JS thread (`com.facebook.react.JavaScript`'s run loop) |
| layout passes, mount batches, UI blocks run, view updates sent by JS | **Deterministic**: `RCTUIManager`'s `_layoutAndMount` calls, `flushUIBlocksWithCompletion:` calls with work, the blocks in them, and `updateView:` calls. Taken in every frames run and in `framecounts`. |
| React commits, host updates, renders, store updates | **Deterministic**, `framecounts` only (the JS probe is on): the counts the ratchet takes from js-bench, per interaction |

What it does not see: the render server and the GPU. A frame the main thread delivered on time but the GPU drew late (an
offscreen pass for a shadow or blur) is not counted; the layout and mount counters and the code are where those are
looked for. Over-budget counts are noisy; the layout, mount and React counts repeat to the digit, which is why
`frames-ratchet.json` holds ceilings for those only (`node apps/browser/scripts/perf/frames-phase.mjs check <results.json>`).

**cpu-cap.** `scripts/agent/cpu-cap` puts our processes on background QoS (efficiency cores) and pauses the busiest while
the Mac is over its cap. Timings from a run it touched are not a user's: the table has a row that counts the runs under
cap and one for runs it paused the instance in (those timings are invalid; rerun). Compare apps run interleaved in the same
conditions and lean on the counts.

### js-bench

js-bench reports `<scenario>.<metric>` lines (medians across runs). The header of `js-bench.mjs` lists the report's
shape.

- `*.commits`, `renders`, `hostUpdates`: React's work.
- `storeUpdates`, `listenerMs`: the store and its subscribers.
- `taskMs`: JS time in native→JS tasks.
- `otherJsMs`: JS time outside the measured steps.
- `writes`, `writeKB`: document writes.
- `startup.*`: marks from the bundle's start to the first window.

## Profiles at launch (#801)

A launch loads only the profiles its windows show (`state/profiles/profileLoading.ts`, switch `lazyProfiles`, setting
Load profiles when opened). The deterministic count is the loaded profiles, `ac.engine.call("profiles.loaded")`, and the
`--extension-process` renderers (one uBlock Origin per loaded profile): with one window on Personal, N profiles give 1
and 1, against N and N with the setting off. Measured 2026-11-06 on a Release build, one window showing Personal, N
profiles of 3 restored tabs each, no other extensions, physical footprint of the process tree after a 60 s idle, the
setting off and on alternating launch by launch, two runs each (load average 3 to 10):

| Profiles | All at launch | When opened | Saved |
|---:|---:|---:|---:|
| 2 | 499 MiB | 363 MiB | 136 MiB (27 %) |
| 4 | 822 MiB | 351 MiB | 471 MiB (57 %) |
| 8 | 1492 MiB | 393 MiB | 1099 MiB (74 %) |

The first switch to a deferred profile, 8 profiles, 3 runs a side: the profile is loaded 2 ms after the switch, its
bookmarks, history and favicons answered after 50 to 75 ms (19 to 28 ms preloaded), and its page's first contentful
paint comes 2.1 to 2.2 s after the switch (0.1 to 0.3 s preloaded), nearly all of it the navigation hold until that
profile's uBlock Origin rulesets are ready (`held 1 navigations … the first 2060 ms` in the app log), the same on a data
folder where every profile had run before. Later switches cost what they did before.

## Profiles no window shows (#1367, #1371)

`native-bench.mjs --only profiles` measures what the profiles a window isn't showing cost, and what going back to one
costs. It seeds one window with `--profile-count` profiles of one local tab each (`profile-seed.mjs`), opens each
profile once, shows Personal again, and reads the loaded profiles (`profiles.loaded`) and the process tree's physical
footprint 60 s later and again after `--idle` seconds. Then it switches to the first other profile and times its page:
shown again when it was kept, first contentful paint when it had to load. `--setting K=V` and `--control-setting K=V`
put a setting in each side's seeded session, so one app is measured against itself (they also work with `--seed big`,
for a launch with a setting changed). The bench closes its DevTools sessions before idling: a page being debugged keeps
its profile loaded. `--profile-visits 0` opens no other profile, which measures what a launch loads.

```sh
node scripts/benchmarks/desktop/native-bench.mjs --app $APP --control $APP \
  --label unload-5m --control-label unload-never --only profiles --profile-count 4 --runs 2 --idle 450 \
  --setting unloadProfilesAfter=5m --control-setting unloadProfilesAfter=never --out $OUT/profiles
```

Unload inactive profiles (Settings › Advanced › Performance, off by default; `state/profiles/profileUnloading.ts`),
measured 2026-11-14 on a Release build, 4 profiles, 450 s on Personal, two runs a side, load average 45 to 60:

| | Never | After 5 minutes |
|---|---:|---:|
| Profiles loaded after the idle | 4 | 1 |
| Processes | 13 | 6 |
| Memory, process tree | 653 MB (644 to 662) | 311 MB (308 to 314) |
| Back to a profile → its page shown | 76 ms (one run; the page was kept) | 634 ms (455 and 813; the profile, its uBlock Origin and the page load again) |

Going back to an unloaded profile is a load, not a switch, which is why the setting is off unless chosen. In a Debug
build the same return took 0.93 to 1.14 s in three rounds, 0.8 to 1.0 s of it the navigation hold until that profile's
uBlock Origin rulesets are ready; the page came back at its URL, scroll position and back/forward list, with its
cookies (session cookies too) and local storage.

## Cold and warm profile swipes

`native-bench.mjs --only coldprofiles` (GPUI app) times the sidebar's profile swipe onto a profile nothing has opened
yet against a swipe back onto one already open, so an engine or startup change that moves the first switch shows in
one command. It seeds one window with `--profile-count` profiles (default 5) of `--profile-tabs` local tabs each
(default 5; `cold-profiles.mjs`), launches a hidden instance on a copy of that seed, and waits `--launch-settle`
seconds after Personal paints. The cold lap then swipes forward through every profile, each swipe landing on one no
window has shown; the warm lap swipes back to Personal. A swipe is a native phased scroll over the sidebar sent through
the control socket, and it is timed from just before that input to the landed profile's active page: its first
contentful paint when the page loaded (its first frame in a hidden instance, which reports no paint), its
`visibilitychange` and two frames when it was kept (two frames asked of the page once the swipe lands, in a hidden
instance, which sends no `visibilitychange`). A swipe that doesn't land on the next profile is counted, not timed, and ends
its lap; the warm lap starts from the profile the window is really on, so a miss never shifts later swipes onto the
wrong profiles. Each side's swipes are pooled over its runs into p50, p90 and the
slowest per lap. `--setting K=V` and `--control-setting K=V` work here as in `profiles`, so one app can be measured
against itself with, say, `loadProfilesWhenOpened` changed.

```sh
node scripts/benchmarks/desktop/native-bench.mjs --app $AFTER --control $BEFORE \
  --only coldprofiles --runs 3 --launch-settle 10 --out $OUT/coldprofiles
```

## GPUI app profiler (`crates/ardia-profile`)

The GPUI app profiles itself all the time, in release too. Every number lives in fixed atomic log-bucket histograms
(140 buckets, each at most a quarter as wide as its start, so p50/p90/p99 land within about 12%), about 48 KB in all;
recording a sample is four relaxed atomics, never an allocation or a lock held across a frame. A presented frame costs
about 26 ns of bookkeeping and an input sample about 6 ns, 0.0003% of an 8.3 ms frame (release, M4 mini:
`cargo test --release -p ardia-profile -- --ignored --nocapture`).

What it measures:
- **Frames**, per window kind (`main`, `settings`, `onboarding`, `little`), from GPUI's `Window::on_frame_presented`
  (subscribed once per window when it opens, dropped with it): `layout` (render + request layout), `prepaint` and
  `paint` straight from GPUI's draw phases, `draw` (all of `Window::draw`), `handoff` (draw end until the platform
  accepted the frame) and `frame` (draw start to hand-off); frames drawn, late and dropped. When the platform gives a
  target presentation time (macOS 14+ `CAMetalDisplayLink`), a frame is late when it was handed off after its target
  and drops are refreshes missed inside a run of frames, counted against the display's refresh as the targets show it
  (the shortest of the last 8 target intervals, so 120 Hz and 60 Hz both read right); without one, late is a frame
  over 16.7 ms and drops count 16.7 ms refreshes between hand-offs. `input_to_frame` runs from a click, scroll or key
  reaching the window to the hand-off of the next frame (samples over 250 ms are left out: those inputs changed
  nothing). Strict mode's 8 ms check reads the same `frame` time.
- **Input to present** (macOS 14+), per window kind and input (`scroll`, `momentum`, `magnify`), from GPUI's
  `Window::on_input_latency`: the platform's own time from the input event to the frame showing it reaching the
  display, with how many came late against their target and how many fell under 17 ms, 17–33, 33–50, 50–100 and
  over 100 ms.
- **Main thread**: every run-loop turn (CFRunLoop observers); a turn of 250 ms or more is a stall, named after the
  slowest span, frame, command or keyboard action that ran in it (`unattributed` when nothing measured did).
- **Spans**: `window.open.*` and `window.first_frame.*` (settings, main, onboarding, Little Ardia), `omnibox.query`,
  `session.restore`, `session.save`, `sync.cycle`, `sync.save`, `engine.reply` (every Chromium request to its reply),
  `webkit.reply`, `control.request` and `control.handler`, `favicon.decode`, `image.decode`, `settings.query`,
  `command` (menu and shortcut commands, named) and `action.key` (key bindings, named after the action).

Locally:
- `ARDIA_PROFILE=1` logs a summary every 10 s (target `ardia::profile`): frames per window with p50/p90/p99 of each
  phase, input to present per window and input kind, the 10 slowest spans by p99, stalls with what was running, and
  the slowest actions.
- `ARDIA_PROFILE=trace` also keeps the last 16,384 spans, frames (with their draw phases and hand-off), input-to-present
  samples and stalls in a ring (640 KB) and writes them every
  5 s and at quit to `<data>/profile-<unix seconds>.json`, a Chrome trace: open it in Perfetto (ui.perfetto.dev) or
  `chrome://tracing`.
- The control socket's read-only `profile` method returns everything as JSON, from any hidden instance, even while its
  main thread hangs (it is answered on the socket's thread):

      printf '%s\n' '{"id":1,"method":"profile"}' | nc -U <data>/ArdiaControl.sock | jq '.result.spans["window.first_frame.settings"]'

In the field (sharing on only): `perf_gpui` once an hour with each span's and frame phase's count and p50/p95/p99/max
in ms for that hour, `input_<window>_<scroll|momentum|magnify>_count`, `_late` and the five band counts
(`_under_17ms`, `_17_33ms`, `_33_50ms`, `_50_100ms`, `_over_100ms`; counts only), and the old app's `main_stall_*` fields; `perf_omnibox` with the old fields (`samples`, `p50_ms`,
`p95_ms`, `max_ms`); and `app_freeze` for a stall of 0.4 s or more (at most 5 a session) with `freeze_ms`,
`wait`, `cause`, `uptime` and `activity`, the name of what was running. Nothing from before sharing was turned on is sent.

To build without it, turn off `ardia-profile`'s default `enabled` feature; every call then compiles to nothing.

## GPUI strict mode (debug builds)

Debug builds of the GPUI app also check themselves while they run (`crates/ardia-profile/src/strict.rs`). It is on by
default in debug and `ARDIA_STRICT=0` silences it: each finding is logged once per call site (frames once per window,
again only when one is 1.5 times worse), so a normal session logs a handful of lines, and a check that has to be
switched on is a check nobody runs. Release builds compile it out: the only strict code left in a release
`ardia-profile` is the `profile` reply's stub (`strict::snapshot_json`, 860 bytes of text, answering
`{"compiled": false}`); every hook is an empty `#[inline(always)]` function and the counting allocator isn't built
(measured with `nm` and `size` on release `libardia_profile.rlib` with and without the module).

What it reports (target `ardia::strict`):
- **Main-thread blocking**, from wrappers at the app's own chokepoints rather than libc interposition: file reads and
  writes through `DataDir` (`read`, `read_json`, `write_atomic`, `create_new`), the keychain and the secrets file
  (`SecretStore::get/set/delete`, plus waits on its lock), HTTP through `net::HttpTransport::send` and the control
  socket's wait for the main thread's answer, engine replies waited on synchronously (`Reply::block`), favicon cache
  reads (`favicons::read_cached`) and image and favicon decodes (any `Span::ImageDecode` or `Span::FaviconDecode` span
  opened on the main thread). A call on the main thread is logged with its caller's file and line
  (`#[track_caller]`), the span it ran inside and a captured backtrace. Lock waits count only past 2 ms
  (`strict::lock(|| mutex.lock())`); the two locks the main thread takes most, the coordinator's `bridge` and the
  store's state, are `ardia_profile::strict::Mutex` and `strict::RwLock`, parking_lot locks whose `lock`, `read` and
  `write` time the wait (every other parking_lot method passes straight through).
  New chokepoints call `ardia_profile::strict::blocking(Blocking::File)` (or
  `Network`, `Ipc`, `Keychain`).
- **Frames over 8 ms**, from the same frame records as the profiler (`ProfiledRoot`): the window kind, the phase that
  took longest (layout, prepaint or paint) and the three slowest spans that ran during the frame.
- **Allocation-heavy frames**: a counting global allocator (debug only, in `ardia-app`'s `main.rs`) counts main-thread
  allocations; a frame making more than 5,000 is logged with its window kind and slowest phase.

The socket's read-only `profile` method gains a `strict` section: `compiled`, `enabled`, the limits, `findings` (kind,
`site` as file:line, count, worst wait, the span it ran inside) and `frames` (per window kind: slow frames, the worst
one's time, phase, spans and allocations, and allocation-heavy frames):

    printf '%s\n' '{"id":1,"method":"profile"}' | nc -U <data>/ArdiaControl.sock | jq '.result.strict'

The static checks that catch the same problems before a run are in [GPUI fast checks](../../../.agents/guides/gpui-checks.md).

## Freeze monitoring (#2479)

Every copy watches two threads for stalls: the app's main thread (AppKit, our native code and Chromium's browser UI
thread, which are one thread: `ChromeMain` runs in our process) and the Hermes JS thread that runs the interface.
`ArdiaFreezeWatch.mm` (packages/ardiacore) adds two `CFRunLoopObserver`s to each run loop in the common modes: one at
the lowest order for after-waiting (a busy stretch starts) and one at the highest for before-waiting (it ends). A
stretch of 250 ms or more is a stall. There is no timer: the observers run only when the loop wakes, so a sleeping app
pays nothing. On the JS thread the watch also reads Hermes's cumulative GC time (`HermesInternal.getInstrumentedStats()`
`js_gcTime`, through JSI, on the JS thread itself and only at its run loop's top level: as each busy stretch starts, and
again when a stall ends; a read costs about 0.6 µs) to say how much of each stall was collection. Each bridge owns its
JS-thread observers and its runtime pointer, so a reload's new bridge never reads the old runtime or the reverse. The release Hermes framework gives counts and totals only
(`js_numGCs`, `js_gcTime`, `js_gcCPUTime`, `js_heapSize`): no per-collection pause and no GC callback, so the longest
single pause isn't available; `js_stall_gc_longest_ms` is the most GC inside one stall.

Sent hourly in `perf_memory`, sharing on only (`state/telemetry/freezes.ts`), per thread (`main_` and `js_`):
`*_stall_250_500ms`, `_500ms_1s`, `_1_2s`, `_2_5s`, `_5_10s`, `_over_10s`, `*_stall_longest_ms`, `*_stall_input_waits`
and `*_stall_input_wait_max_ms` (a click or key that waited 50 ms or more behind the stall; main thread: an event handled
in the stalled stretch, JS thread: an event that arrived during it; measured from the input monitor that runs only while
sharing is on); for the JS thread `js_stall_gc_measured`, `js_stall_gc_ms`, `js_stall_gc_longest_ms` and
`js_stall_gc_bound` (stalls at least half GC); `js_gc_count` and `js_gc_ms` (all collections in the hour) and
`js_heap_mb_floor` (0, 64, 128, 256, 512, 1024 or 2048). Pages: `renderer_unresponsive` (Chrome's "Page Unresponsive",
counted when it ends), `renderer_unresponsive_exited` (Exit Page), and by how long it lasted `_under_5s`, `_5_30s`,
`_30s_2m`, `_over_2m`.

Consent: JS hands the native watch a random epoch for each sharing period (0 while off); a stall is tallied only when
the epoch at its start is still the current one, a new epoch empties the tallies, and `take(epoch)` answers only for the
current epoch, so nothing from while sharing was off is sent later. When #2455 lands, the epoch is its consent epoch.
The `freezeWatchOff` experiment (`ARDIA_SWITCHES=freezeWatchOff=on`) turns the watch off.

Dev commands: `expo.modules.ArdiaDev.devBlockMain(ms)` (Debug builds) spins the main thread and `ac.blockJs(ms, garbage)`
the JS thread (with `garbage`, allocating, so Hermes collects). `node apps/browser/scripts/freeze-watch-test.mjs <Debug
app> [--metro=<port>]` blocks each thread for 300 ms, 1.2 s and 6 s and checks each bucket, the GC share, that sharing
off counts nothing, and a page hung 22 s after a real click (Chrome ignores a hang while DevTools is attached to the
page, so the test clicks through AppKit).

Idle cost, 2026-11-17: native-bench `--only idle` on a Release build of this change against the same app with
`ARDIA_SWITCHES=freezeWatchOff=on`, interleaved run by run, 4 runs a side, 60 s idles, engine 2ebf9722fefc. Other agents'
builds kept the 1-minute load at 89–153, so the CPU rows are indicative only; wakeups are counts and hold up. The
browser-process wakeups row is the same rusage `perf_memory.browser_wakeups_per_s` reports.

| Idle, median (range) | Watch off | Watch on |
|---|---:|---:|
| Wakeups/s, browser process, 1 tab | 2.1 (1.9–2.8) | 1.9 (1.8–2.1) |
| Wakeups/s, browser process, 20 tabs | 3.2 (3.1–3.5) | 3.2 (3.2–3.4) |
| Wakeups/s, all processes, 1 tab | 7.2 (7.0–8.8) | 6.5 (6.3–6.9) |
| Wakeups/s, all processes, 20 tabs | 15.8 (13.3–19.9) | 16.0 (15.7–16.4) |
| CPU, browser process, 1 tab (load 89–153) | 0.46 % (0.33–0.62) | 0.31 % (0.28–0.33) |
| CPU, browser process, 20 tabs (load 89–153) | 0.34 % (0.26–0.49) | 0.26 % (0.25–0.37) |

### What caused a freeze (#2479 part 2)

When a busy stretch passes 400 ms while the app is active, a one-shot watchdog on a utility queue
(`ArdiaFreezeCapture.mm`) samples the stuck thread: up to 3 samples 100 ms apart, 24 frames each
(`ArdiaStackSample.c`: `thread_info` first and no sample if someone else holds the thread suspended,
`thread_suspend`, `thread_get_state`, a frame-pointer walk bounded to the thread's own stack, 16-byte aligned, strictly
upward, read with `mach_vm_read_overwrite` so a bad pointer fails instead of faulting, then `thread_resume`; nothing
between suspend and resume allocates, locks, logs or calls Objective-C, and a sample whose stretch ended meanwhile is
dropped). Never with a debugger attached (`P_TRACED`). The watchdog is armed at a loop's after-waiting (when no
earlier deadline is pending) and disarmed at before-waiting once neither loop is busy and no capture is running, so a
short stretch costs two timer updates and no wakeup (a wake's deadline check and arming take the same lock as idle
cancellation, so a loop that wakes while the other is being disarmed always ends up armed: `ArdiaFreezeArming.h`,
`tests/freeze-arming.test.cc` under ThreadSanitizer); it re-arms only for a stretch still running. Sampling and the
2-second write run on their own queue, apart from the queue that allocates (recovery, the JS event, annotations), so a
thread frozen holding the malloc lock can't stop the write; registration takes a small lock, never a queue.

Frames are resolved without `dladdr`: a table of our own images' `__TEXT` ranges and UUIDs (Ardia, Chromium Framework,
hermes) is built at start, the dyld shared cache's range is "system", anything else "other" with no offset. Two seconds
into a freeze the watchdog writes the record into one of 20 fixed 4 KB slots (frames stop short of the slot's last 640 bytes, so the images and end marker always fit) of `freezes.txt` in the data folder,
preformatted into a static buffer with `pwrite` to a file opened at start, so a force quit still leaves it; the frozen
thread's recovery rewrites the slot with its length, and JS adds the job that was running. Help › Copy Last Freeze
copies the latest; Copy Diagnostics carries one line (count today, longest, last cause). Hermes's offsets name GC
(`HadesGC::*`) or the interpreter (`Interpreter::interpretFunction`) from the release framework's own local symbols.

Idle cost of the watchdog, 2026-11-17: native-bench `--only idle` on a Release build with `ARDIA_TEST=freezeWatchActive=1`
on both sides (hidden instances are never active, so without it the watchdog never arms), against the same app with
`ARDIA_SWITCHES=freezeWatchOff=on`, interleaved, 4 runs a side, 60 s idles. Load ran from 38 to 730 during the run, so
only the wakeup counts mean anything.

| Idle, median (range) | Watch off | Watch and watchdog on |
|---|---:|---:|
| Wakeups/s, browser process, 1 tab | 2.1 (1.8–2.3) | 1.9 (1.8–2.0) |
| Wakeups/s, browser process, 20 tabs | 3.2 (2.9–7.4) | 2.8 (2.6–3.0) |
| Wakeups/s, all processes, 1 tab | 6.5 (6.5–7.0) | 6.8 (6.0–11.2) |
| Wakeups/s, all processes, 20 tabs | 15.0 (10.2–65.5) | 14.8 (9.2–19.0) |

The job: our own JS jobs mark what they run (`state/app/jobActivity.ts`: `sync`, `sessionSave`, `memoryTrim` (its forced
`gc()`), `omniboxSuggest`, `liveFolders`, `historyApply`, `import`, `siteDataCarry`), and a freeze is given the one it overlapped
most. A JS-thread freeze can be any of them. A main-thread freeze is given only a job that does its work on the main thread
(`holdsMainThread`: `sync`, `import`, `siteDataCarry`, whose Chromium cookie reads go through DevTools on the browser's UI
thread); the JS-only job it merely ran beside (a session save, whose disk write is already on a background queue) is
`js_activity`. Before #3669 every overlap counted, so a main-thread `activity` of `sessionSave` from 0.2.48 or older is
mostly a coincidence: the 0.2.48 rise came from the sign-in carry's whole-jar `Network.getAllCookies` reads (#2942), which
run on the main thread right after the same tab changes that schedule a save.

`app_freeze` (sharing on, and only for a freeze whose consent epoch at its start is still current): `freeze_ms`, `freeze_ongoing` (true on the report the watchdog sends while
the main thread is still stuck 10 s in, persisted and flushed at once so a hang that is force quit still arrives on the
next launch; at most 2 a session, apart from the 5 below; false on the report sent when a freeze ends, which a freeze
that was reported live still sends if it does end, so count `freeze_ongoing` = false for finished freezes, as the
dashboard's freeze count, freeze length and daily freezes do; its Freezes card keeps both, to show where a hang that
never ended was stuck), `input_wait_ms`, `gc_ms`, `gc_count`, `heap_mb_floor`,
`activity`, `js_activity` (main-thread freezes: the JS-only job alongside), `tabs_floor`, `windows`, `sync_on`, `layout`, `action_in_flight` (the journeys' pending new tab, switch,
navigation or launch), `memory_pressure`, `thermal`, `on_battery`, `uptime`, `signature` (`sig_` and the FNV-1a, in hex, of the top three frames
from our own images), `samples`, `leaf_samples`, `wait`, `cause`, `main_cpu_pct`, `machine_cpu_pct`, `page_ins`, `freeze_frames`, `freeze_late_frames` and `freeze_images` (`.agents/guides/symbolication.md`), and `freeze_system_cache` (the
dyld shared cache UUID that `system` frames are offsets into, from its base, or null without a system frame). At most 5 a session and
20 a UTC day, one per signature a day, counted in `freeze-sends.json` (the day, its send count and its signatures; apart from the 20-slot local ring, which wraps). The dashboard's Performance › Freezes card
ranks signatures over 7 days by people affected, then total time frozen.

## Rows that don't compare with CEF-era numbers (0.2.21 and older)

| Row | Why | Compare instead |
|---|---|---|
| launch → window shown, new window → on screen | CEF builds put a window on screen empty and fill it after. ArdiaCore keeps it transparent until its content commits. The same row times an empty window on one engine and a full one on the other. | the "with its content" rows |
| launch → first page painted, new tab → first paint, new window → first paint | CEF stamps first-contentful-paint with the start of the frame. Chrome (ArdiaCore) stamps it with the frame on screen, about a frame later. | the "first frame" rows |
| main-thread samples `engineWork` | The engine's main-thread work goes through different functions: CEF's `CefDoMessageLoopWork` against ArdiaCore's `RunWorkSource`. | treat as indicative only |
| js-bench `taskMs`, `tasks`, `otherJsMs`, `startup.*` task counts | Probe revision 1 (0.2.21) didn't time Expo module events as tasks. Revision 2 (6232fa43) does. | numbers from bundles of one probe revision |

The JS reports stamp `probeRevision` (from `PERF_PROBE_REVISION` in `perfProbe.ts`, inferred for older bundles)
and `benchRevision` (the seed and scenarios). `js-bench.mjs compare` prints a warning line when either differs
between the two reports. The native bench bundles also differ across a native API bump, so on those rows some of
the difference is the JS.

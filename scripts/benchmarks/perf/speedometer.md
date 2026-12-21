# Speedometer 3.1: Ardia against Chrome and Helium

Harness: `scripts/benchmarks/desktop/speedometer.mjs` (`--help`). Issue: #8733.

## Method

- The suite is a checkout of `github.com/WebKit/Speedometer` at `release/3.1`, served from `127.0.0.1` by the
  harness, so no network time enters a run. Official settings: every default suite, 10 iterations, `raf` timing.
- Every run is a fresh hidden instance with its own HOME and profile, started with `open -g -n` (never activated),
  `--disable-backgrounding-occluded-windows --mute-audio`. Chrome and Helium get a 1280x900 window (a 1280x813 and
  1272x830 viewport here). Ardia runs in its own background mode (`ARDIA_BACKGROUND=1`, `ARDIA_DATA_DIR`,
  `ARDIA_REMOTE_DEBUGGING_PORT`, `--no-onboarding`) in its default window (a 1161x801 viewport here); every
  viewport is above Speedometer's minimum, and its iframe is a fixed 800x600 in all three.
- The tab is opened blank over CDP, activated and navigated to the suite. The run waits 20 s after load and refuses
  to start unless the page is visible and at least 850x650 (Speedometer's 800x600 viewport + 50 px).
- Rounds are interleaved and rotated: each round runs every browser once, and the first browser moves each round.
- Per run it records Speedometer's own metrics (Score, per-suite means), the run's length from Speedometer's own
  completion callback (one awaited promise, so nothing polls the page while it runs), and the CPU time each process
  kind of the instance used during the run (`ps` cputime, before and after).
- Run it on a Mac mini, never the owner's working Mac. On any Mac other agents also use, pass `--max-load <n>`: each
  run then waits, after its settle, until the 1-minute load average is at most `n` (`--load-wait`, default 600 s),
  and the report prints the load every arm started under:

```
node scripts/benchmarks/desktop/speedometer.mjs run --suite <Speedometer checkout> --out <dir> --rounds 6 \
  --app ardia=<Ardia.app> --app chrome="<Google Chrome.app>" --app helium=<Helium.app>
node scripts/benchmarks/desktop/speedometer.mjs report --out <dir> --md <file>
```

### Isolating page scripts and content blocking

Use two names for the same scratch Helium app. The page script evaluates to a function. Invoke it with a
no-op host callback or the preload will measure only parsing. To test a specific baseline, set `BASE` to its
commit and `SCRATCH` to a short private directory outside the suite checkout.

```
git show "$BASE:crates/ardia-engine/src/page_script.js" > "$SCRATCH/preload.js"
printf '\n(() => {});\n' >> "$SCRATCH/preload.js"
node scripts/benchmarks/desktop/speedometer.mjs run --suite "$SUITE" --out "$SCRATCH/out" --rounds 6 \
  --app "ardia-main=$MAIN" --app "ardia-candidate=$CANDIDATE" --app "ardia-tier=$CANDIDATE" \
  --args 'ardia-tier=--js-flags=--invocation-count-for-maglev=200 --invocation-count-for-turbofan=1500' \
  --app "ardia-noubo=$NO_UBO" \
  --app "helium=$HELIUM" --app "helium-script=$HELIUM" --preload "helium-script=$SCRATCH/preload.js"
```

This prices script execution without native message handling or host replies. Measure the full path by
comparing the two Ardia builds with the same framework. For `NO_UBO`, make a separate disposable copy of
`MAIN` without `Contents/Resources/Extensions/ublock`. Verify the extension process is absent and check
extension CPU in the run report. Keep uBO in both shipping builds. The `ardia-tier` diagnostic halves the
[desktop V8 invocation thresholds](https://github.com/v8/v8/blob/ac27cdef9f6b34eb0df0842974001cc4fcca4dbc/src/flags/flag-definitions.h#L1124-L1148)
on the candidate only. Verify both flags on its renderer command line. Resuming a run checks the bundled
uBO files as well as the app and framework binaries.

### Sync and async time, a focused window and a lived-in profile

Every run keeps Speedometer's per-step `Sync` and `Async` means. The report prints whole-run and per-suite
sync and async medians. Sync time is the test's own JS and DOM work. Async time runs to the next frame's
layout. A gap in sync time points at the engine or page scripts. A gap in async time points at style,
layout and paint.

`--front <name>` launches that app activated, so its window is in front and key the way a person runs the
benchmark. Ardia also leaves background mode for it. `--front` steals focus, so use it only on a bench Mac nobody
is using. `--seed-tabs <name>=<n>` starts each Ardia instance from `seed.mjs`'s lived-in profile. That profile
has `n` lazily restored tabs across two profiles, plus groups, pins, history and bookmarks, and every tab points at
the suite's own server. The run records how many tabs the profile held when the instance quit (`sessionTabs`).

```
node scripts/benchmarks/desktop/speedometer.mjs run --suite "$SUITE" --out "$SCRATCH/out" --rounds 6 \
  --app ardia="$ARDIA" --app helium="$HELIUM" \
  --app ardia-fg="$ARDIA" --app helium-fg="$HELIUM" --front ardia-fg --front helium-fg \
  --app ardia-tabs="$ARDIA" --seed-tabs ardia-tabs=200 \
  --app ardia-fg-tabs="$ARDIA" --front ardia-fg-tabs --seed-tabs ardia-fg-tabs=200
```

## Results (2026-12-21, 0.2.53 against Helium 0.22.7.1, #12675)

The owner measured Ardia 0.2.53-nightly.1 at 47.4 ± 2.8 on its live profile and Helium 0.22.7.1 at 60.8 ± 4.1, one
run each, on mbp1 (MacBook Pro, Apple M5 Pro, 3024×1964 ProMotion). Both bundles here are scratch copies of mbp1's
`/Applications` apps: Ardia runs Chromium 159.0.8154.112, Helium 158.0.8127.107. Every session used WebKit
`release/3.1` `1386415`, the official 10 iterations and rotated rounds. Intervals are paired score differences, mean
[95 % t interval], within rounds.

### Three Macs, fresh profiles and a scrubbed copy of the real profile

| Mac, session | Helium | Ardia | Ardia − Helium |
|---|---:|---:|---:|
| mini (M4, 60 Hz, load 1.7–4.8), 8 rounds, hidden | 60.34 | 61.04 | +0.91 [+0.21, +1.62] |
| mini, focused window (`--front`) | 60.28 | 61.08 | +0.78 [+0.57, +1.00] |
| lubeman-1 (M6 VM, quiet), 8 rounds, hidden | 68.75 | 70.79 | +2.09 [+1.76, +2.42] |
| lubeman-1, focused window | 68.60 | 70.54 | +1.82 [+1.40, +2.25] |
| lubeman-1, focused, real profile copy | 68.60 | 70.95 | +2.39 [+1.87, +2.92] |
| mbp1 (AC, load 3–15), 6 rounds, hidden | 62.74 | 64.77 | +1.48 [−0.04, +3.00] |
| mbp1, real profile copy (its saved space) | 62.74 | 63.07 | −0.99 [−3.49, +1.50] |
| mbp1, the owner's Helium profile copy | 63.55 | — | +0.61 [−1.17, +2.39] vs fresh Helium |

Ardia's focused window on mini was faster than Helium's in 14 of 20 suites and level in one, by 1.77 ms in Editor-TipTap, 0.75 ms in
Perf-Dashboard and 0.63 ms in TodoMVC-jQuery. Its sync time was 274.0 ms against 275.8 ms and its async time 116.2 ms
against 119.8 ms. Its GPU process used 1.30 s of CPU per run against Helium's 1.73 s.

### What the owner's profile costs

The real profile was an APFS clone of `~/Library/Application Support/com.ardia.browser` with `Chromium/Singleton*`,
`ardia.lock` and the control socket removed (`--profile`). It restores 106 tabs across five profiles. Three extensions
live in its Personal profile: iCloud Passwords (an 855 KB content script on `*://*/*` in every frame, with a
`MutationObserver` on the whole document), ChatGPT and a YouTube Shorts blocker. Helium's profile holds only uBO.

| Arm, on top of Helium 0.22.7.1 or Ardia 0.2.53 | Effect |
|---|---:|
| iCloud Passwords + ChatGPT in Helium, mini, focused | −0.82 [−1.13, −0.51] |
| iCloud Passwords in Helium, lubeman-1 | −0.29 (medians, 8 rounds) |
| iCloud Passwords in Ardia, lubeman-1 | −0.04 (medians, 8 rounds) |
| iCloud Passwords in Ardia's Personal profile, mbp1, 8 rounds | −4.12 (median paired; mean −4.97 [−12.15, +2.21]) |
| ChatGPT in Ardia's Personal profile, mbp1 | −0.42 (median paired) |
| The whole profile without extensions against a fresh profile, mbp1 | −0.92 (median paired; mean +0.26 [−5.62, +6.14]) |

iCloud Passwords costs most on mbp1 because Apple's Passwords helper answers there, so its content script does more
work in every frame. In the rounds where mbp1's load was below 6, installing it cost Helium 3.13 points (one
round) and Ardia 3.58 and 3.56 (two rounds). The rest of the profile (106 restored
tabs, five profiles, plugins, the 4.5 MB `PluginsV3/event-journal.jsonl`) shows no cost.

### Why the owner's runs disagreed

mbp1 is also the Mac other agents build on. During these sessions `rustc` ran there at up to 850 % CPU and the
1-minute load ranged from 3 to 33. Across these sessions the same Helium build scored from 36.7 to 64.7 there, and
the same Ardia build from 34.5 to 68.4. Between rounds the whole Mac switched between a fast state (Ardia 63–68) and a slow one (53–56) at the
same load. A browser measured once in each state differs by more than the owner's 13.4 points. Within every round
Ardia stayed level with or ahead of Helium. Compare browsers only with interleaved rounds, and on a shared Mac pass
`--max-load`.

### Helium's runtime defaults and engine patches

Ardia disables three PartitionAlloc features that Chromium 159 enables on macOS (`PartitionAllocLargeThreadCacheSize`,
`PartitionAllocLargeEmptySlotSpanRing`, `PartitionAllocAdjustSizeWhenInForeground`), and also `AsyncLiveResize` and
`ScalableFrameEviction`. It enables `AlignWakeUps`, `TimerSlackMac`, `Canvas2dDeferredFlush`,
`PartitionAllocAdaptiveMemoryReclaimInterval`, `OnlyUseWindowResizeHelperOnResize` and the V8 concurrent Sparkplug
and high-priority thread features, and shortens V8's memory reducer delays. The `hflags` arm restored all of these to
Chromium's defaults, as Helium runs, through Ardia's own command line.

| Mac | Helium's defaults against Ardia's |
|---|---:|
| mini, hidden | +0.20 [−0.06, +0.46] |
| mini, focused | −0.12 [−0.35, +0.11] |
| lubeman-1, hidden | −0.22 [−0.92, +0.48] |

None of these is a speedup. Ardia keeps its defaults, which save memory and idle wake-ups. Of the 174 Chromium
patches in `engine/patches/series`, none touches V8, PartitionAlloc, `base/task`, `cc` or `content/renderer`. The
Blink patches add at most a null check or a flag read per event. The only per-frame Ardia work in Speedometer's
iframe is the macOS page script. Deferring it in subframes measured as a 0.8 % regression (#11564).

### Measuring a copied profile

- Make the copy with sync off: delete `Chromium/Singleton*`, `Chromium/ardia-profile-owner`, `ardia.lock` and the
  control socket. `--profile` refuses a template that still holds any of them. Every Ardia clone it makes also drops
  `sync/`, `sync.json` and `shared-folders.json` before launch, so a run can't reach the real sync or iCloud Drive
  folders.
- A copied profile brings its extensions, and those can reach the loopback DevTools port. The harness launches
  Ardia with `--remote-allow-origins` set to the port's own origin. Before it clones any profile, it starts each
  Ardia build that has a `--profile` arm once, on an empty profile with that arm's switches. It stops the session
  unless the port refuses a WebSocket from an extension origin, and it checks again in every run. Builds before #12745 always add `--remote-allow-origins=*`,
  so they can't run a copied profile. The sessions above ran before that guard, on Macs and copies nobody else used.
- Extensions stay installed only on the Mac whose profile it is. Chromium signs `Secure Preferences` with a
  machine-specific key, so on another Mac a copy loads with no user extensions and only uBO runs. To price an
  extension elsewhere, pass its unpacked folder with `--args <name>=--load-extension=<dir>` (Ardia keeps the switch
  in scratch, mock-keychain instances).
- A CDP tab opens in the profile of the restored window. The owner's copy saved its window in a profile without
  extensions. To measure the Personal profile, set every `windows[].profileId` and `lastProfileId` in the copy's
  `session.json` to `default`, and `profile.last_used` in `Chromium/Local State` to `Default`. Then check the page's
  isolated worlds (`Runtime.executionContextCreated`) before trusting the arm.
- On its first launch a copied profile restores its live tabs, opens the release notes after a version change and
  can take more than 20 s to settle. Use `--settle 30`.

```
node scripts/benchmarks/desktop/speedometer.mjs run --suite "$SUITE" --out "$SCRATCH/out" --rounds 8 --settle 30 \
  --max-load 6 --app helium="$HELIUM" --app ardia="$ARDIA" \
  --app ardia-real="$ARDIA" --profile ardia-real="$SCRUBBED_COPY" \
  --app ardia-fg="$ARDIA" --front ardia-fg --app helium-fg="$HELIUM" --front helium-fg
```

## Results (2026-12-20, 0.2.52 against Helium 0.22.7.1, #12461)

The owner measured Ardia 0.2.52 at 47.0 ± 3.0 and Helium 0.22.7.1 at 59.1 ± 3.8 on mbp1. Each browser ran its
live profile in a focused window while other agents loaded the Mac. This section reproduces that comparison under
controlled conditions. Both bundles were scratch copies of mbp1's `/Applications` apps on mini. mini is a Mac mini
(Mac16,10), with an Apple M4, 10 cores and 24 GB, running macOS 27.2.1 on a 1920×1080 60 Hz display. Ardia 0.2.52
runs Chromium 159.0.8154.112. Helium 0.22.7.1 runs Chromium 158.0.8127.107. Both sessions used WebKit
`release/3.1` `1386415`, the official 10 iterations, a 20 s settle and six rotated rounds. All 90 runs completed.
Other agents' cargo builds shared the Mac. The one-minute load ranged from 3.4 to 113 in session 1 and from 1.8
to 22 in session 2. Each comparison pairs runs within a round.

The intervals are paired score differences, mean [95 % t interval], n = 6 per session.

| Arm (what differs from shipped 0.2.52, hidden, fresh profile) | Session | Δ points vs `ardia` |
|---|---:|---:|
| Helium 0.22.7.1 | 1 | −1.49 [−2.12, −0.85] |
| Helium 0.22.7.1 | 2 | −1.49 [−4.66, +1.68] |
| No `--disable-backgrounding-occluded-windows` (Ardia `allowOcclusion`) | 1 | −0.11 [−1.13, +0.92] |
| Outside background mode, not activated | 1 | −0.38 [−1.19, +0.44] |
| PartitionAlloc `LargeThreadCacheSize`, `LargeEmptySlotSpanRing`, `AdjustSizeWhenInForeground` back on | 1 | −1.17 [−3.18, +0.84] |
| V8 memory reducer at V8's defaults (30 s start, 8 s delay) | 1 | −1.26 [−3.11, +0.59] |
| Both of the above | 1 | −0.98 [−2.98, +1.02] |
| No `--process-per-site` | 1 | −1.32 [−3.31, +0.68] |
| `--front` | 2 | +0.20 [−5.32, +5.72] |
| `--seed-tabs 200` | 2 | +0.31 [−4.03, +4.66] |
| `--front` and `--seed-tabs 200` | 2 | −1.05 [−4.62, +2.51] |
| Helium `--front`, vs Ardia `--front` | 2 | −2.26 [−5.30, +0.77] |

Pooled across both sessions, Ardia beat Helium by +1.49 points [+0.17, +2.81] and won 11 of 12 rounds. Medians
were 54.89 vs 53.19 in session 1 and 56.03 vs 55.07 in session 2. Session 2 split each run's time. Ardia's sync
median was 292.5 ms against Helium's 295.2 ms, and its async median 130.2 ms against 134.5 ms. Ardia's GPU process
used 1.6 s of CPU per run against Helium's 2.2 s. Renderer CPU was 15.7 s in both. No arm moved the score beyond its
interval. The occlusion and background-mode arms ran from a one-off harness copy without the shared switch. The
session 2 arms ran from a copy matching `--front` and `--seed-tabs`.

Session 2 per-suite medians (ms), Ardia against Helium, sorted by the gap:

| Suite | Ardia total | Helium total | Ardia sync / async | Helium sync / async |
|---|---:|---:|---:|---:|
| TodoMVC-jQuery | 51.57 | 50.46 | 48.43 / 3.06 | 47.29 / 3.17 |
| TodoMVC-JavaScript-ES5 | 19.13 | 18.94 | 14.99 / 4.19 | 14.70 / 4.24 |
| Charts-observable-plot | 25.96 | 25.81 | 19.32 / 6.65 | 19.30 / 6.44 |
| NewsSite-Next | 36.15 | 37.15 | 12.91 / 23.30 | 13.42 / 23.68 |
| Editor-TipTap | 33.52 | 36.29 | 31.25 / 2.23 | 33.37 / 2.88 |

TodoMVC-jQuery is the only suite slower by more than 0.2 ms, and all of that gap is sync time. It also showed the
largest gap on 2026-12-18 against a Helium on the same Chromium. Its cause isn't measured. The two candidates are
Ardia's main-world page script in the suite's frame (#11561) and the Chromium 158 to 159 change, which this session
can't separate. The `--preload` arms above price the first. Ardia is faster on 16 of the 20 suites.

None of these conditions reproduces a 12-point gap, or any gap in Helium's favour. Three things in the owner's
run sat outside these conditions. The owner's Ardia was running six extension renderers against Helium's one,
and was carrying their live tabs and windows. Each browser also ran once, at a different moment, on a Mac whose
load changed between the two runs. Comparing browsers on the owner's machine needs interleaved runs in fresh
profiles. To measure a live profile's own cost, run the same live profile with its extensions turned off.

## Results (2026-12-18, #11264)

Apple M6 Mac mini, 12 cores, 24 GB, macOS 27.2.1 (26B131), 1920×1080 at 60 Hz. WebKit `release/3.1`
`1386415be8`, Chromium 159.0.8154.107 on both sides. Ardia 0.3.0 release builds used the same prebuilt
framework `4cd9c1ed086c` and differed only in the embedded page script. Helium was 0.23.3.1. All 61 runs
completed on the first attempt. Compare within each session.

The final session used the harness at `89fb2fec14` and five rotated rounds. Replace the two diagnostic
Ardia arms above with a second Helium preload using the candidate script. Load ranged from 1.62 to 3.18.

| Build | Median | Mean ± SD | Paired points vs Helium, mean [95% t interval] |
|---|---:|---:|---:|
| Main `4f6f90f287` | 81.49 | 81.47 ± 0.11 | −0.27 [−0.38, −0.16] |
| Candidate `89fb2fec14` | 81.59 | 81.61 ± 0.12 | −0.13 [−0.44, +0.18] |
| Helium | 81.77 | 81.74 ± 0.17 | — |
| Helium with main script | 80.89 | 80.92 ± 0.15 | −0.82 [−1.02, −0.61] |
| Helium with candidate script | 81.12 | 81.10 ± 0.19 | −0.64 [−0.85, −0.43] |

The candidate was +0.14 [−0.13, +0.40] points against main. On Helium the script change was +0.18
[−0.13, +0.48]. Neither establishes a speedup. The 20% goal required 98.12. The largest median gaps against
Helium were TodoMVC-jQuery (38.43 vs 37.54 ms) and Editor-TipTap (23.88 vs 24.91 ms). Against main,
TodoMVC-Lit improved by 0.09 ms and Editor-CodeMirror slowed by 0.07 ms on average. These are exploratory
comparisons across 20 suites, with no correction for multiple testing.

The earlier six-round session used `4f2a038736` before the click listener change. Main, candidate and Helium
scored 81.13, 81.27 and 81.24 (medians). The main script on Helium cost 1.22 [0.17, 2.26] points. Main
with uBO scored +0.72 [−0.04, +1.48] points against the same build without it. Earlier V8 tiering lost
1.56 [0.98, 2.13] points against that candidate and raised median renderer CPU from 10.81 to 14.63 seconds.
Both diagnostic settings stayed out of the product.

## Results (2026-12-12)

mini2: Mac mini (Mac18,5), Apple M6, 12 cores, 24 GB, macOS 27.0 (26A425), 1920x1080 at 60 Hz, on AC. Three sessions
of six rounds each, no failed runs, 1-minute load average 2.1 to 5.1 during the runs (the browser under test
included). The table is the last session, run with this harness as merged; the first two ran earlier versions of it
(the first polled the page every 2 s for the result, the first two served the suite with `cache-control: no-store`).

| | Ardia 0.3.0 (`main` 633d22b627) | Google Chrome 159.0.8154.59 | Helium 0.23.1.1 |
|---|---|---|---|
| Chromium | 159.0.8154.58 | 159.0.8154.59 | 159.0.8154.58 |
| Score, median (n) | 81.15 (6) | **81.48** (6) | 80.33 (6) |
| Score, best | 81.58 | **82.10** | 81.23 |
| Score, mean ± sd | 81.04 ± 0.54 | 81.32 ± 0.69 | 80.40 ± 0.66 |
| Score, min–max | 80.31–81.58 | 80.40–82.10 | 79.37–81.23 |
| Session 1, median (mean ± sd) | **81.48** (81.45 ± 0.25) | 81.41 (81.47 ± 0.21) | 81.36 (81.32 ± 0.24) |
| Session 2, median (mean ± sd) | **80.20** (80.21 ± 0.25) | 80.16 (80.13 ± 0.07) | 79.90 (79.95 ± 0.20) |
| Run length, s (median) | 15.0 | 14.3 | 14.6 |
| CPU s per run: renderer | 10.8 | 10.5 | 10.8 |
| CPU s per run: browser | 2.5 | 3.8 | 2.3 |
| CPU s per run: GPU | 1.0 | 1.1 | 1.3 |
| CPU s per run: extensions | 1.2 (uBO) | – | 0.6 (uBO) |

No difference was detected, and equivalence is not established. Pairing each round's runs (the browsers ran back to
back in that round) gives these differences in score, mean and 95 % interval (t, n = 6):

| Session | Ardia − Chrome | Ardia − Helium | Helium − Chrome |
|---|---|---|---|
| 1 | −0.01 [−0.28, +0.25] | +0.13 [−0.01, +0.27] | −0.14 [−0.46, +0.18] |
| 2 | +0.08 [−0.21, +0.37] | +0.26 [−0.07, +0.59] | −0.18 [−0.37, +0.00] |
| 3 | −0.28 [−0.66, +0.10] | +0.63 [−0.42, +1.69] | −0.92 [−2.11, +0.28] |

Every interval contains zero. Sessions 1 and 2 put any difference between Ardia and either browser within about
±0.7 % of the score; session 3, with a busier Mac, only within about −0.8 % to +2.1 %. Smaller differences than that
would need more rounds to see. No suite stands apart either; the largest per-suite gaps (NewsSite-Next
24.9 / 25.8 / 25.5 ms, React-Stockcharts-SVG 29.2 / 28.1 / 29.5 ms, Ardia / Chrome / Helium) sit inside their own
run-to-run spread. The whole Mac scores up to 1.3 points differently from session to session; pairing within rounds
keeps that out of the comparison.

The 64.16 for Ardia 0.2.50 in the issue is the React Native app on Chromium 158, measured on another Mac. The GPUI
app on Chromium 159 no longer pays that host cost.

One cost does show, outside the score: a run takes Ardia 15.0 s against 14.3 s for Chrome and 14.6 s for Helium here,
and 15.1 against 14.1 and 14.3 s in session 2. That time falls between Speedometer's timed steps (suite setup and the
roughly 200 iframe loads a run makes), which the score leaves out, and where exactly it goes is not measured yet.
Helium bundles uBO too, so the likely suspects are Ardia's own work in each new frame: installing the page script and
ArdiaCore's script readiness waits. It deserves its own page-load measurement.

## What was ruled out

- **Ardia's page script.** ArdiaCore runs the host's page script (`crates/ardia-engine/src/page_script.js`, 128 KB)
  in the main world of every frame, and every Speedometer suite runs in an iframe. Priced by running the same
  script in every frame of Helium (`--preload`, a no-op `post`), six rounds interleaved on session 1's harness: 81.04 with it against
  81.01 without (sd 0.27 and 0.21), and the same renderer CPU. Its capture listeners return early for untrusted
  events, and its mutation observer starts only when the host turns on login or code scanning.
- **Host CPU.** The GPUI browser process uses 2.5 s per run against Helium's 2.3 s and Chrome's 3.8 s; the GPU
  process 1.0 s against 1.3 s and 1.1 s. These are totals over the run from `ps` before and after, so they show that
  Ardia's host does about as much work as Helium's, not when it ran or on which core; contention with the renderer
  wasn't measured directly. The renderer's own CPU (10.8 s against 10.8 and 10.5) and the paired scores above are
  what point away from it.
- **uBO.** Ardia's extension process uses 0.6 s more than Helium's over a run, all of it in uBlock Origin (the
  only extension), most likely its first compile of the filter lists in a fresh profile overlapping the run. It is a
  separate process, but the same `ps` totals can't say whether it ran alongside the renderer on a busy core; the
  paired scores show no difference from it at the resolution above.
- **Frame timing.** In `raf` mode a step's async time runs from the end of its sync work to a timeout queued in the
  same frame's second rAF callback, so the display link's phase doesn't enter the score; only main-thread work in
  the renderer does.
- **GN flags.** Apart from PGO, `engine/patches/build/gn_defines.sh` matches Helium's `flags.gn` +
  `flags.macos.gn` on everything that reaches the renderer: official build, ThinLTO (the official default),
  `disable_fieldtrial_testing_config=true` in both, no field trial seed for any fresh profile.
  `enable_swiftshader=false` only drops the software GL fallback.

## Testing an Ardia-trained PGO profile

Ardia's engine is built with Google's stock profile (`checkout_pgo_profiles` in `01-sync.sh`,
`chrome_pgo_phase=2`). Helium trains its own (`imputnet/helium` `devutils/pgo/`: an instrumented
`chrome_pgo_phase=1` build, crossbench workloads weighted 45 % Speedometer 3, 20 % JetStream 3, 25 % browsing,
5 % MotionMark, 5 % UI, merged with `llvm-profdata`) and publishes it per Chromium version at
`pgo.helium.computer/profiles/macos-arm64/index.json`; the one for 159.0.8154.58 has 1,114,069 functions. Helium,
built with that profile, shows no detectable difference from Chrome or Ardia, both built with Google's (Helium − Chrome
above: every interval contains zero), though the builds differ in more than their profile. Swapping in Helium's
profile alone is therefore not expected to show a win at this harness's resolution; a profile trained on Ardia's own binary with a heavier Speedometer share is the lever left. Every
profile change rebuilds every object file (about 5 hours on a Mac mini, beyond a pull request's 90-minute Engine CI
budget), and training needs a second, instrumented build.

### The pipeline

Three pieces, all run on a Mac mini (`mini`, or `mini2`), never on the owner's working Mac:

- `scripts/agent/engine-build --out-dir NAME --pgo-phase 1|2 [--pgo-data FILE]` builds a second out dir beside
  `out/Release_GN_arm64` under the chromium lock. It writes `out/NAME/args.gn` from `engine/patches/build/gn_defines.sh`
  (only when the args changed), so the release out dir is never touched: every `--pgo-phase` refuses a missing
  `--out-dir` and every `Release_GN_*` name, `--out-dir` refuses anything but one directory name (no `/`, no `..`) and
  another target's release out dir (`Release_GN_x64` on arm64), it only writes into out dirs it made itself (marked
  with `.ardia-engine-build`), a symlinked or aliased out dir is refused before the lock and again under it, and a new
  out dir needs 60 GB free (`AC_ENGINE_BUILD_MIN_FREE_GB`). `gn_defines.sh` refuses `AC_PGO_PHASE` for a `Release_GN_*` out dir too (in any letter case, since APFS
  folds it), so
  `engine/patches/build/02-gn-args.sh` can't write an instrumented `args.gn` there either. Phase 2 checks that
  `--pgo-data` exists, isn't empty and starts with the indexed-profile magic (a raw `.profraw` is refused) before gn or
  autoninja run. `--print-args` prints the `args.gn` a call would use without taking the lock or touching the tree.
- `scripts/benchmarks/desktop/pgo-train.mjs run` drives the instrumented Ardia through the training mix, each run a
  fresh hidden instance with `LLVM_PROFILE_FILE=<profraw-dir>/<workload>/default-%2m.profraw`, `--no-sandbox` and
  spare renderers and the hang watcher off (as Chromium's `tools/pgo/generate_profile.py` runs its benchmarks). It
  waits up to `--drain` (120 s) after the browser closes for every process to write its profile and exit before
  killing anything (a hidden Ardia 0.2.51-nightly.6 exits 144 ms after `Browser.close`, its helpers 170 ms after it,
  so nothing waits that long). In a hidden Ardia window, `requestAnimationFrame` can stop after a scripted scroll and
  CDP input events can go unanswered, so the browsing exercise waits at most 250 ms for a frame, input is best effort,
  and one `--timeout` deadline bounds the whole browsing run (3 tabs x 3 pages took 94 s there). After each workload it refuses a capture with no `.profraw`, an empty one or one without the raw
  profile magic, merges it (`llvm-profdata merge -failure-mode=any`) and checks that the workload's profile counts
  `HTMLDocumentParser`, which only renderers run: a sandboxed or killed renderer stops the run there, not hours later.
  The workload profiles are then merged with `-weighted-input` into one `.profdata`, and its function count, maximum
  counts and size are printed (and kept in `<profraw-dir>/summary.json` with each run's length).
- The mix (`--repeats` runs, `--weights` merge weight): Speedometer 3.1 x3, weight 6, through `speedometer.mjs` (Chromium
  weights its own mac-arm Speedometer profile 5); JetStream 3 x1, weight 1; MotionMark 1.3 x1, weight 1; and browsing
  x2, weight 2: built-in deterministic pages (article, grid, table, form, canvas, a small app) across 4 tabs, 12 pages
  each, with navigation, back and forward, wheel scrolling, typing, DOM building and sorting, style and layout churn,
  JSON, canvas and `history.pushState`, so the profile keeps real browsing hot too. A run's counts grow with its
  length, so check `summary.json`'s timings and retune `--weights` if JetStream's long run swamps the rest.

`pgo-train.mjs run --dry-run` checks everything (the app's frameworks carry `__llvm_prf_cnts`, the profraw dir is
new or empty, `--out` doesn't exist, the suites and llvm-profdata are there) and prints every command, launching
nothing; it exits 1 when the real run would stop. `pgo-train.mjs merge` merges an existing profraw dir by itself.

llvm-profdata has to read the raw profiles of Chromium's own clang, which Xcode's can't be relied on to do. The tree's
`third_party/llvm-build` doesn't ship it, and **never run `tools/clang/scripts/update.py --package=coverage_tools`
against the tree**: that dir carries `*_is_first_class_gcs` markers, and update.py then deletes the whole toolchain,
which only `gclient sync` brings back. `pgo-train.mjs fetch-llvm` runs it with `--output-dir ~/chromium-build/pgo/llvm`
(it refuses any dir inside the tree), and `run` and `merge` find it there. Here, the tree's clang 24 writes raw profile
format 11 and Xcode 27.2's llvm-profdata reads format 10, so `run` refuses to train with xcrun's unless it is passed
with `--llvm-profdata`; `merge` only warns.

### Runbook (mini)

```
cd ~/ardia && git pull --ff-only
mkdir -p ~/chromium-build/pgo/suites && cd ~/chromium-build/pgo/suites
git clone --depth 1 -b release/3.1 https://github.com/WebKit/Speedometer.git speedometer
git clone --depth 1 https://github.com/WebKit/JetStream.git jetstream
git clone --depth 1 https://github.com/WebKit/MotionMark.git motionmark
cd ~/ardia
SRC=~/chromium-build/chromium_git/chromium/src PGO=~/chromium-build/pgo

# 1. Instrumented engine (a full build, about 5 h; run it in the background)
scripts/agent/engine-build --out-dir PGO_Instrument_arm64 --pgo-phase 1 --print-args
scripts/agent/engine-build --out-dir PGO_Instrument_arm64 --pgo-phase 1

# 2. Instrumented Ardia, and the llvm-profdata that matches the tree's clang
scripts/build-gpui-macos.sh --release --out $PGO/apps/instrumented \
  --framework "$SRC/out/PGO_Instrument_arm64/Chromium Framework.framework"
node scripts/benchmarks/desktop/pgo-train.mjs fetch-llvm

# 3. Train and merge (the instrumented build runs slower than a release one; summary.json records each run's length)
node scripts/benchmarks/desktop/pgo-train.mjs run --dry-run --app $PGO/apps/instrumented/Ardia.app \
  --profraw-dir $PGO/raw-1 --out $PGO/ardia.profdata \
  --speedometer $PGO/suites/speedometer --jetstream $PGO/suites/jetstream --motionmark $PGO/suites/motionmark
node scripts/benchmarks/desktop/pgo-train.mjs run --app $PGO/apps/instrumented/Ardia.app \
  --profraw-dir $PGO/raw-1 --out $PGO/ardia.profdata \
  --speedometer $PGO/suites/speedometer --jetstream $PGO/suites/jetstream --motionmark $PGO/suites/motionmark

# 4. The release engine from this same checkout, then the optimized one with the profile (another full build,
#    about 5 h), and an Ardia for each
scripts/agent/engine-build --print-args
scripts/agent/engine-build
scripts/build-gpui-macos.sh --release --out $PGO/apps/main --local-engine
scripts/agent/engine-build --out-dir PGO_Optimized_arm64 --pgo-phase 2 --pgo-data $PGO/ardia.profdata
scripts/build-gpui-macos.sh --release --out $PGO/apps/optimized \
  --framework "$SRC/out/PGO_Optimized_arm64/Chromium Framework.framework"

# 5. Interleaved Speedometer 3.1: main's engine, the trained one, Chrome and Helium
node scripts/benchmarks/desktop/speedometer.mjs run --suite $PGO/suites/speedometer --out $PGO/sp-1 --rounds 10 \
  --app ardia-main=$PGO/apps/main/Ardia.app --app ardia-pgo=$PGO/apps/optimized/Ardia.app \
  --app chrome="<scratch copy of Google Chrome.app>" --app helium=<scratch copy of Helium.app>
node scripts/benchmarks/desktop/speedometer.mjs report --out $PGO/sp-1 --md $PGO/sp-1.md
```

Step 4 rebuilds `Release_GN_arm64` from the same checkout first, so the two Ardias differ only by profile. That
holds only while `out/Release_GN_arm64/args.gn` is still `gn_defines.sh`'s: `engine-build` never rewrites the release
args, so step 4 starts with `--print-args`, which must report that it matches `out/Release_GN_arm64/args.gn`. If it
says the file differs, refresh it with `engine/patches/build/02-gn-args.sh --apply` under the chromium lock before building, or
the comparison measures more than the profile. Ardia passes
`--no-sandbox` and `--disable-features` from its command line to the engine unchanged
(`crates/ardia-engine/src/launch.rs` refuses only `user-data-dir`, test-only and field-trial seed switches), and its
helpers inherit `LLVM_PROFILE_FILE`. Keep `ardia.profdata` where it is: `args.gn` names it by absolute path, so the optimized out dir rebuilds from it. The
trained engine ships only if `ardia-pgo` beats `ardia-main` beyond the paired run-to-run interval with no Speedometer
suite slower, no JetStream or MotionMark regression past their own spread, and no regression in the browsing perf
gates; then the profile is published beside the engine and `gn_defines.sh`'s `pgo_data_path` points release builds at
it. Until then `Release_GN_arm64` keeps Google's profile.

### Desktop release configuration (Chromium 159.0.8154.107)

Engine CI runs [the platform GN writers](../../engine/ci/tree.sh#L226-L239) before building. The
[shared arguments](../../../engine/patches/build/gn_defines.sh) and [Windows overlay](../../windows/engine/gn_defines.sh)
set `is_official_build=true`, `chrome_pgo_phase=2`, `is_debug=false`, `is_component_build=false` and
`dcheck_always_on=false` for all six desktop targets. Both sync scripts request Google's profiles.
[Chromium selects](https://github.com/chromium/chromium/blob/2a7b1f031fc4b877e64bbd3fd319b8ebe3d95db2/build/config/compiler/pgo/BUILD.gn#L61-L159)
`mac-arm` or `mac`, `win-arm64` or `win64`, and `linux` for either Linux CPU. An empty `pgo_data_path`
selects that stock profile. The official Clang builds inherit
[ThinLTO](https://github.com/chromium/chromium/blob/2a7b1f031fc4b877e64bbd3fd319b8ebe3d95db2/build/config/compiler/compiler.gni#L70-L94)
and [its optimization passes](https://github.com/chromium/chromium/blob/2a7b1f031fc4b877e64bbd3fd319b8ebe3d95db2/build/config/compiler/BUILD.gn#L118-L127).
The [release guard](../../windows/engine/check_inputs_test.py#L474) checks the expanded arguments and
rejects overrides that disable them. It does not inspect linked binaries.

Helium 0.23.3.1 uses [shared flags](https://github.com/imputnet/helium-chromium/blob/5c9af81ba70cb5e73c0030d39a55edf4b95bedc8/flags.gn)
with the same Blink and V8 symbol level (0). Its [Mac](https://github.com/imputnet/helium-macos/blob/d6a2a06c2554c94515d7b16badcbbc8d8ef192a5/devutils/shared.sh#L110-L114)
and [Windows](https://github.com/imputnet/helium-windows/blob/09d8303230ed702d73c9b6f5236c35f7e11be000/scripts/gn.py#L50-L67)
release scripts select a custom profile when available. Its [Linux script](https://github.com/imputnet/helium-linux/blob/83f1451d2e01c4ac05805efda5a3232b807dcd61/scripts/shared.sh#L133-L145)
can explicitly turn PGO off when a profile is unavailable. Only macOS was timed here.

### Other build flags (audit, Chromium 158/159, macOS arm64)

- `chrome_pgo_phase=1` already adds `-mllvm -vp-counters-per-site=6` on mac arm64 (more indirect-call targets per
  site), and `chrome_pgo_phase=2` already turns on lld's call-graph profile sort (`enable_call_graph_profile_sort`)
  and ext-TSP block placement under ThinLTO: both follow the profile, so a better profile improves them for free.
- ThinLTO (`use_thin_lto`, `thin_lto_enable_optimizations`) is on by default in an official mac build, as in Chrome
  and Helium. Nothing to add.
- Orderfiles are Android only (`chrome_orderfile_path` is declared under `is_android`); on mac,
  `chrome/app/framework.order` only orders exported symbols. Nothing to add.
- `temporal_pgo_profile` is marked experimental in `pgo.gni`; not adopted.
- `enable_separate_pgo` follows `enable_separate_renderer_binary`, false on mac. If it is ever turned on, phase 2 also
  needs `<name>_renderer.profdata` beside `pgo_data_path`, trained from the renderer's own raw profiles.

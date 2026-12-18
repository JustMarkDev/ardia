---
name: release
description: Cut and ship an Ardia release end to end, stable or nightly — write the Dia-style release notes from git log, bump the version, build/sign/package with scripts/release.sh, smoke-test the build in a hidden instance, publish the GitHub release (a prerelease for a nightly) + Sparkle appcast, and deploy ardia.dev with the release-notes entry, the new download link and the landing page's claims and screenshots brought up to date. Use this whenever the user asks to ship, release, cut/push a new version, a nightly or an update, publish a build, "ship it as a nightly", "get this to me", bump the version, or write release notes for Ardia — even if they only say "ship it", "nightly" or "new release" after a batch of fixes.
---

# Releasing Ardia

The Mac app on both channels, nightly and stable, is the GPUI app (`crates/ardia-app`), released from `main`. The
React Native app, its smoke test, JS ratchet and perf gate live only on the `release/legacy-desktop` branch (the
rollback path, below).

A release is: notes → version bump → `scripts/release.sh` → smoke test → GitHub release → site deploy.
The build and the publishing run in GitHub Actions: the **Release** workflow (`.github/workflows/release.yml`,
`.agents/guides/releasing-reference.md` › CI releases) runs `release.sh`, signs, notarizes and publishes.
Locally you write the notes, bump the version, confirm Engine CI's `engine-tables/*` PR is merged when `engine/` changed, smoke-test, run the
stable perf gate and the site's Ardia-only benchmarks, and update the site.
Users get it through Sparkle (Ardia › Check for Updates…), and the first launch of the new version
opens `https://ardia.dev/release-notes#<version>`. So the release isn't done until the site is
deployed with the new entry — otherwise that tab opens on a page that doesn't mention the update.

There are two channels (`.agents/guides/releasing-reference.md` › Channels):

- **Nightly** (`0.2.37-nightly.1`): fast iteration, one fix at a time. Only the focused checks for what changed run,
  plus the quick perf gate (5 rows against the previous nightly, step 5); no stable perf gate, no
  landing-page refresh. It's a GitHub prerelease, so the site's download,
  the README and fetch-engine (all on `releases/latest`) keep pointing at stable.
- **Stable** (`0.2.37`): everything below. From the candidate to publish, the checks take about 45 min: CI's
  `gpui-smoke` and `gpui-update-smoke` jobs (`gpui-smoke.sh` against the newest published stable), then the stable
  perf gate's preparation and two timed rounds (about 40 min), all in `scripts/benchmarks/desktop/stable-gate.sh`
  under one perflab lock. The site's benchmarks run on the Mac mini beside them or after publishing, never in front of
  it. Its perf is compared with the previous **stable** release, never a nightly.

When the owner asks for a nightly, or asks for a release without saying stable, run the nightly loop. A fix being
ready is not a request: never start a nightly or a stable unless the owner asks for a release in that request.

## The nightly loop

For each fix:

1. **Reproduce** it in a hidden instance (or the test that shows it) before touching code.
2. **Fix** it; commit straight to `main` (only your hunks).
3. **Verify** the fix the same way you reproduced it, once before and once after.
4. **Run the adjacent tests**: the checks for what changed (its acceptance checks, `packages/core` tests, the shortcut
   test, a `gpui-ux-invariants.mjs` check), not the full suite.
5. **Build and release it as a nightly**:
   ```bash
   prev="$(git describe --tags --abbrev=0 --match 'v*')"                          # the previous release, either channel
   stable="$(git describe --tags --abbrev=0 --match 'v*' --exclude '*-nightly*')"  # the previous stable
   ```
   - Version: `<next stable>-nightly.<n>`, where the next stable is `$stable` with the patch bumped and `<n>` counts up
     from 1 since `$stable` (`git tag -l "v<next stable>-nightly.*"`). The build number goes up by one, as always.
   - Notes: `apps/site/src/content/release-notes/<version>.md` with the usual frontmatter and headline
     (`apps/site/src/content/release-notes/README.md` › Nightlies). Source: `git log $prev..HEAD -- apps/browser packages engine`.
   - Bump and build: step 3 below, with `scripts/release.sh <version>` (the `-nightly.<n>` version makes it a nightly).
   - Smoke test: `.claude/skills/release/scripts/gpui-smoke.sh dist/<version> <version>` (CI's `gpui-smoke` and
     `gpui-update-smoke` jobs run it and the UX invariants on every release). Its update test runs the nightly's own
     appcast item twice: a copy of the previous nightly on Stable must not be offered it, one on Nightly must install
     it. All of it must pass, as for stable. To test CI's own build instead of a local one, see "Smoke-testing CI's
     build" in step 5.
   - Quick perf gate: commit and push the bump, plugin history and notes, dispatch a dry run
     (`gh workflow run release.yml -R ardia-browser/ardia -f version=<version> -f windows=true -f linux=true`, "Smoke-testing CI's build" below), and
     as soon as its `release-dmg` artifact exists start, with `run_in_background`:
     ```bash
     .claude/skills/release/scripts/nightly-gate.sh <version> <dry-run id>    # about 15 min on mini
     ```
     It runs `scripts/benchmarks/desktop/quick-gate.sh` on mini under the perflab lock: CI's signed candidate against
     the previous published nightly (both DMGs downloaded on the Mac running it and copied over, so mini never needs to reach GitHub), two interleaved rounds, five rows (launch → window with
     its content, tab switch → shown, idle wakeups at 1 tab in the browser process, profile swipe → main-thread turn
     p99, new window → on screen; `scripts/benchmarks/perf/README.md` › The quick nightly gate). The smoke test of the same
     candidate runs beside it. Exit 0 passes; 1 is a FAIL: don't publish, report the failing rows with both medians
     and the per-round deltas, and find the cause like any regression; 2 is an invalid round: run it again. Publish
     over a FAIL only when the owner says so in the thread ("publish over the gate"), and say in the report which rows
     failed and that the owner overrode them.
   - Publish: only after the quick gate passed (or the owner overrode it), promote that exact dry run rather than
     building again:
     ```bash
     gh workflow run release.yml -R ardia-browser/ardia --ref main -f version=<version> -f dry_run=false -f windows=true -f linux=true -f from_run=<dry-run id>
     ```
     and watch it (`gh run watch <id> --exit-status`, in pieces under 10 minutes). Pass the same `linux`, `windows`
     and `gpui_ref` the dry run had. It skips every build, sign and smoke job, downloads the gated candidate's
     artifacts from the dry run ("Promoting a dry run" in step 5), tags the commit the dry run built, and runs
     `.claude/skills/release/scripts/publish.sh <version>` (a prerelease with the DMG, zip, appcast and CLI
     tarball, plus the Linux and Windows files when their jobs passed; the merged feed onto the latest stable release;
     `Ardia-Nightly.dmg` behind https://ardia.dev/nightly; it checks all of them), then refreshes the Windows update
     feed (step 5e), and the Homebrew tap's `ardia@nightly` cask when the `HOMEBREW_TAP_TOKEN` secret is set
     (otherwise run `update-tap.sh <version>` yourself, step 5c). Locally the same is `git tag v<version> && git push
     origin main v<version>` and `.claude/skills/release/scripts/publish.sh <version>` after `release.sh`.
   - Intel Mac: the same run builds the `x86_64` app in `intel-build`, `intel-port-sign` and `intel-sign` when a `mac-x64` engine is published
     for the commit. After `intel-launch`, `intel-sign` and the independent Apple Silicon `publish` succeed,
     `intel-publish` adds `Ardia-<version>-x86_64.*`, `appcast-x86_64.xml` and
     `Ardia-Nightly-x86_64.dmg` (https://ardia.dev/nightly-intel) to the release and the Intel DMG to the tap's cask
     (the run summary says when it's skipped). Locally: `ARDIA_ARCH=x86_64 scripts/release.sh <version>`, then
     `ARDIA_ARCH=x86_64 .claude/skills/release/scripts/publish.sh <version>` after the Apple Silicon publish
     (`.agents/guides/releasing-reference.md` › Intel Macs).
   - Site: pushing the notes redeploys it (`.github/workflows/deploy.yml`), so the after-update tab finds the nightly's
     entry; check the deploy run finished (no claims or screenshots). The Mac nightly link and the Windows installers
     (`windows-alpha`) never change. The Linux download is versioned: once the release is published, run
     `.claude/skills/release/scripts/site-version.mjs <version>`. It points `release.json`'s `linux` at the nightly when
     the release carries `Ardia-<version>-linux-x64.tar.xz` and updates `nix/nightly.json` from that asset's SHA-256.
     Without the tarball both stay unchanged. Commit the nightly pin with the site change as
     "Site: Linux download <version>" and push (another deploy). The default Nix output stays on stable.
   - Report in two lines: the version, the fix, the smoke result and the quick gate's verdict.

**Batches, cut lines and freezes.**
- When the owner sets a cut line for a nightly, estimate every running task on a waterfall, ship whatever is finished
  by the line, and pull in anything that finishes earlier.
- In the last fix rounds before a cut, only data-loss, security or crash findings block. The rest go into one linked
  follow-up issue, each with why it doesn't block. A frozen release branch takes only blocker and red-CI fixes; new
  work goes on a side branch that merges after the release.
- When the owner wants to try a fix before the cut, put the candidate on `mbp1` on a fresh copy of their real profile
  (cookies included, its own bundle id; never the live profile) (Mac first),
  say which build it is, and cut only after their go.
- Never cancel, re-run or dispatch over a live Release run, and never push to its branch or tags while it runs.
- Never run Sparkle's `generate_keys`, `sign_update` or `generate_appcast` locally without `--ed-key-file` pointing at
  a throwaway key: without it they use, or create, the signing key in the login keychain.

**The Mac app is the GPUI app** (`.agents/guides/releasing-reference.md` › The GPUI app as the Mac app): dispatch the
loop above, or a stable, with `version` and `dry_run`; `gpui_ref` defaults to the dispatched commit, whose checks must
be green. CI builds `crates/ardia-app` as `com.ardia.browser`, refuses an engine older than the newest release's
Chromium, signs and notarizes it, and its `gpui-smoke` and `gpui-update-smoke` jobs (`gpui-smoke.sh` against the newest published build
of the release's own channel: the appcast item on that channel, Sparkle and, on CI, the delta from that build,
entitlement parity and data carry-over) must pass before publish. The carry-over is `carryover.sh --gpui` from
a React Native build (the build it replaces, else the newest React Native stable the feed still offers: 0.2.50 for
0.2.51 and after it), plus `carryover.sh --gpui-update` once the build it replaces and the newest stable are both the
GPUI app. Locally:
`RELEASE_PROVISIONING_PROFILE=<Developer ID profile> scripts/release.sh <version>`, then `gpui-smoke.sh dist/<version>
<version>` (`SPARKLE_SDK=<folder with the Sparkle release's Sparkle.framework>`, else `scripts/release/sparkle.sh`
fetches it; `SMOKE_SIGNING_IDENTITY=<hash>` without an Apple Development identity; `GPUI_SMOKE_PLAN=1` prints which
build each check would run on without running them). The rollback for everyone is the React Native app released again
from the `release/legacy-desktop` branch (off the `mac-rn-final` tag) with a higher build number, on the channel that
needs it.

Batch nightlies when fixes land close together; never hold a fix back for a stable. A stable release's notes cover
everything since the previous stable, nightlies included.

`.agents/guides/releasing-reference.md` is the reference for the machinery (keys, notarization, what release.sh checks);
`apps/site/src/content/release-notes/README.md` is the notes style guide. Read the style guide before writing notes.

## Ground rules (why they exist)

- **Use published CI prebuilt engines.** `release.sh` and the Release workflow fetch prebuilt engines automatically
  from `packages/ardiacore/prebuilt-engines*.tsv` and `scripts/windows/engine/prebuilt.json` (no local
  `~/chromium-build` checkout is required). When `engine/` changed, wait for Engine CI (`.github/workflows/engine-ci.yml`)
  on `main` to publish the new engines and merge its `engine-tables/*` PR before cutting the release.
- **Never launch or touch `/Applications/Ardia.app`** (`Netnyahoo.app` until the owner updates past the rename) —
  the user is using it. Test only the exported
  build in `dist/`, only hidden (`ARDIA_BACKGROUND=1`, throwaway `ARDIA_DATA_DIR`), never with
  plain `open`. The smoke and gate scripts do this for you.
- **Build from a clean tree.** release.sh archives the working tree, so another agent's half-finished
  edit would ship. Check `git status` first (below).
- **Commits** go to `main` with no attribution lines: no `Co-Authored-By: Claude…`, "Generated with …" or session
  links (`AGENTS.md` › No attribution lines).

## 1. Check the tree

```bash
git status --short
git log --oneline v<previous>..HEAD
```

Anything modified or untracked under `apps/browser`, `packages/`, `engine/` or `scripts/dmg` that isn't committed
would end up in the build (release.sh refuses to run with it). If it belongs to a running agent, wait for it or ask; don't commit
someone else's work in progress. Untracked files under `apps/videos`, `apps/site` or `output/` don't
affect the app.

For a stable release `<previous>` is the last stable tag (`git describe --tags --abbrev=0 --match 'v*' --exclude
'*-nightly*'`); nightlies in between don't count, for the notes range, the smoke test or the perf gate. The next version
bumps the patch (0.1.5 → 0.1.6) unless the user says otherwise.

## 2. Write the notes

Create `apps/site/src/content/release-notes/<version>.md` following `apps/site/src/content/release-notes/README.md`: frontmatter `date`
(today, `YYYY-MM-DD`) and `headline` (30–60 chars, one sentence, the only witty line: the most noticeable
change said dry and calm, true, no pun and no politics, with an open-country touch only where it fits, per
the README's Voice section), then `## New` / `## Faster` (the
perf-gate table, step 4b) / `## Fixed` / `## Smaller` bullets written from the user's side.

Source material: `git log --format='%h %s%n%b' v<previous>..HEAD -- apps/browser packages`. The commit
bodies already describe the user-visible symptom; translate them, don't paste them. Leave out the site,
the videos, docs and version bumps. Each bold lead says what the user can do or what stopped being
broken; no file names, flags or commit hashes. Items that came from an outside contributor's PR, or a
commit co-authored by one, end with `Thanks, [@handle](<PR url>).` (README step 5); check
`git log --format='%h %an %(trailers:key=Co-authored-by)' v<previous>..HEAD` and the merged PRs
(`gh pr list --state merged --search "merged:>=<previous release date>"`) so nobody is missed.

Check it renders: `pnpm -C apps/site build` and grep the headline in
`apps/site/dist/release-notes/index.html` (or preview it on port 4321, the "site" launch config).

## 3. Bump and build

First bring the content blocker up to date. uBlock Origin is bundled as a component extension, which
never updates itself, so its code is only as fresh as the last release that moved the pin (its filter lists
update themselves from the network, as uBO's do everywhere):

```bash
scripts/update-ubo.sh     # "uBO <x> is the latest release", or "uBO <old> -> <new> (sha256 …)"
git add packages/ardiacore/scripts/ubo.sh && git commit -m "Content blocker: uBlock Origin <new>"   # only if it moved
scripts/update-ubol.sh    # WebKit pages: uBlock Origin Lite's Safari rulesets, converted to WebKit content rules
git add packages/ardiacore/scripts/ubol.sh && git commit -m "WebKit content blocker: uBlock Origin Lite <new>"   # only if it moved
```

WebKit pages block with uBlock Origin Lite's rulesets (its Safari build), which, like uBOL everywhere, change only
with a new uBOL release, so they are as fresh as the last Ardia release that moved `UBOL_VERSION`.

It checks the zip against GitHub's SHA-256 digest and the manifest's version, rewrites the pin in
`packages/ardiacore/scripts/ubo.sh` and installs it into `packages/ardiacore/vendor/ubo`. Verify after release.sh
that the export carries it: `python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["version"])'
dist/<version>/export/Ardia.app/Contents/Resources/Extensions/ublock/manifest.json` prints the
pinned `UBO_VERSION` followed by ubo.sh's patch level as a fourth part (`1.75.0.8`: uBO refreshes its cached
scriptlets when that version changes, so our patches reach existing profiles), and the smoke test's "uBlock blocks an ad script" check passes. An error means
the release is odd (no digest, a version mismatch): keep the old pin and say so in the report.

For every stable and nightly bump, append a row to `plugins.<name>` in `apps/browser/official-plugins-history.json`
for each plugin with a published `macos-arm64` artifact in `apps/browser/official-plugins.json`, even when the pin
hasn't changed. Set `release` to `v<version>`, copy the plugin's `version`, and use `artifacts.macos-arm64.sha256`
for `artifact`. Commit the history with `version.env` and the notes.

```bash
sed -i '' 's/^ARDIA_VERSION=.*/ARDIA_VERSION=<version>/; s/^ARDIA_BUILD=.*/ARDIA_BUILD=<n+1>/' version.env
git add apps/site/src/content/release-notes/<version>.md version.env apps/browser/official-plugins-history.json
git commit -m "Release <version>"
scripts/release.sh <version>     # ~15–25 min with notarization; run it in the background and wait
```

For a nightly, set `ARDIA_VERSION` in `version.env` to `<version>` (`0.2.37-nightly.1`) the same way, commit as "Nightly <version>",
and run `scripts/release.sh <version>`: the version alone makes it a nightly.

Before any of that, check the commit in about a second:

```bash
scripts/release/preflight.mjs <version>    # --mode dry-run as the CI dry run checks it
```

It reads the published appcast once and fails on everything that would stop the release later: a version that fits
no channel, missing, empty or unreadable notes, `ARDIA_VERSION`, `ARDIA_BUILD` or `ARDIA_MIN_MACOS` set more than
once in `version.env` or a version that isn't `<version>`, a GPUI `Info.plist` template that stopped taking them from
the build (`@VERSION@`, `@BUILD@`), a missing or mismatched plugin history entry for `v<version>`, a stable
that isn't above the latest stable in the feed, and a build number that isn't above every build in it (stable and
nightly share one feed). `release.sh` and the
Release workflow's `preflight` job run it first, so a stale build number fails in seconds instead of after the engine
fetch and the build.

`release.sh` checks everything first, then runs the stages in `scripts/release/` in order: `gpui-archive.sh`,
`export-sign.sh`, `verify.sh`, `launch-check.sh`, `notarize.sh`, `package.sh`, `notes.sh`, `appcast.sh`. When one
fails, read its log in `dist/<version>/` and rerun that stage alone (each prints its usage); `notes.sh` prints the
GitHub notes without touching anything.

To release from CI instead, push the commit and dispatch the Release workflow (step 5): it runs this same `release.sh`
on GitHub's runner, so everything below about what it checks holds there too.
When `engine/` changed since the last published engine, wait for Engine CI (`.github/workflows/engine-ci.yml`) on
`main` to build and publish all six targets (`mac-arm64`, `mac-x64`, `linux-x64`, `linux-arm64`, `win-x64`,
`win-arm64`) and merge its `engine-tables/*` PR (`packages/ardiacore/prebuilt-engines*.tsv` and
`scripts/windows/engine/prebuilt.json`) before cutting the release, or CI has nothing to link. (Manual local fallback
only if building from `AC_CHROMIUM_BUILD`: `scripts/publish-engine.sh`.)

`ARDIA_BUILD` in `version.env` is the build number Sparkle compares — it must go up every release, nightlies included
(release.sh refuses one that isn't above every build in the published feed; read the current value with `grep ARDIA_BUILD version.env`). release.sh refuses to run
if `ARDIA_VERSION` doesn't match, the notes file is missing, the tree has uncommitted app or engine
changes, or `prebuilt-engines*.tsv` lacks a published engine for HEAD's engine key (`.agents/guides/releasing-reference.md` lists what it checks). It notarizes the app and the DMG with the
`ardia` notarytool profile (an App Store Connect API key in the login keychain, set up 2026-09-26) and
ends with "Notarized and stapled." If it says "NOT notarized.", the profile is gone or invalid
(`xcrun notarytool history --keychain-profile ardia` shows why): stop and tell the user rather than
shipping an unnotarized build. Never store or re-create the credential yourself; that's the user's step.
Notarization adds a few minutes per submission.

## 4. Smoke test the build

Every release, either channel, runs `gpui-smoke.sh` on its signed zip and appcast before publish: CI's
`gpui-smoke` runs launch, UX and carry-over on the signed app while Apple notarizes it.
`gpui-update-smoke` checks the final stapled ZIP, appcast and updates while `dmg` builds and notarizes the
Apple Silicon disk image from that ZIP. Both jobs must pass before `publish`. Locally, on a build from `release.sh`:

```bash
.claude/skills/release/scripts/gpui-smoke.sh dist/<version> <version>     # dist/<version>-rc for a candidate
```

It compares the release with the newest published build of its own channel (the newest nightly for a
`-nightly.<n>`, the newest stable for a stable), each zip checked against the published appcast's EdDSA signature:

- the appcast item is on the release's channel (`<sparkle:channel>nightly</sparkle:channel>` for a nightly, none for a
  stable);
- the identity Sparkle, the keychain and TCC compare: same bundle id, feed and EdDSA key, the build satisfies the
  previous build's designated requirement, keeps every entitlement it had (passkeys, keychain groups) and has a higher
  build number;
- `update-test.sh`: the previous build's own Sparkle updates a scratch copy of it to this build, installed as
  `Ardia.app` and as `Netnyahoo.app`, through a local feed made of the appcast's item (test bundle id and key; no
  relaunch, no UI); for a nightly, a copy on Stable must not be offered it;
- `delta-test.sh` (CI only, under the real bundle id): an untouched copy installs it from the delta the release built
  from that build; a release with no delta from it (a React Native to GPUI delta skipped or dropped) serves the whole
  zip, and the check says so (`INFO`) without failing;
- the data: `carryover.sh --gpui` from a React Native build, the build it replaces or else the newest React Native
  stable the feed still offers, each stable's Info.plist read with range requests (`shipped-engine.py --app-kind`) so
  only that one is downloaded (two profiles of tabs, a pin, cookies, localStorage, passwords;
  the GPUI app, started without `ARDIA_DATA_DIR`, keeps a backup, restores and reads them, then the React Native build
  reads every item back) and `signed-carryover.sh` on the real keychain (CI only); a stable also has that React Native
  stable's Sparkle update a copy of it, since its users can skip a release. Once the build it replaces and the newest
  stable are both the GPUI app, `carryover.sh --gpui-update` too (the previous GPUI build saves cookies and localStorage
  in a two-tab session, this one restores it, reads them and adds its own, the previous one restores it and reads them
  all back);
- no crash report from any of them.

Everything must pass before publishing. A failure is either a real regression (fix it, commit, rebuild; don't
publish) or the check itself going stale after an intended change (fix the check and say so). When a release fixes a
new class of bug that can be observed over CDP or the control socket, add a check for it to
`scripts/gpui-ux-invariants.mjs` or the carry-over so the next release guards it. The feed in the build's Info.plist
must answer too (`.claude/skills/release/scripts/feed.sh <version> --before-publish <app>`): a 404 means ardia.dev is
running a deploy without the feed endpoint (`infra/site/nginx.conf`), so deploy the site first, or copies of this
build never update.

**After a fix mid-release, test only the fix, except for the perf gate.** When the smoke test fails and you fix it,
rebuild and re-run only what covers that fix. A perf-gate failure is different: its verdict is read from whole rounds
pooled, so no partial run (a launch-only native-bench, say) stands in for it. Rerun `stable-gate.sh` in full and
publish only on its pass. Any fix that rebuilds the candidate also needs the full gate before publishing, because its
rounds measured the old build, and 4c again: the site's benchmarks must be the build that ships.

### 4b. Perf gate: the candidate against the previous stable release (stable only)

Every stable release is timed against the previous stable one before it publishes (never against a nightly), and
ships only when every row passes (`scripts/benchmarks/perf/README.md` › Gating a release). On the bench Mac, as soon as
the candidate exists (`run_in_background`; about 40 minutes), and start 4c on the Mac mini at the same time:

```bash
scripts/benchmarks/desktop/stable-gate.sh dist/<version>-rc/export/Ardia.app   # or CI's Ardia-<version>.dmg or .zip
```

It takes the perflab lock for the whole run, so no other agent's timing shares the Mac; while another job holds it, it
waits up to `GATE_LOCK_WAIT` seconds (default 3600), then gives up with exit 75 without starting anything. The control
is the newest published stable below the candidate (its DMG from GitHub; `--previous <version>` names one, `--control`
takes any app). It refuses a nightly on either side (a nightly takes `quick-gate.sh`) and a candidate that isn't the
GPUI app. Both copies are signed ad hoc and prepared once (`native-bench --only prepare`), then each round, in a new
folder, runs `native-bench --prepared --only launch,session,windows --launch-runs 6 --runs 2` on both, interleaved,
and `gate-verdict.mjs` reads the rounds pooled: a row fails when the pooled ranges separate, or when it's worse in
every round by more than the previous release's own round-to-round spread. Exit 0 pass, 1 a row fails, 2 a round is
invalid (a phase, run or sample missing, or the rounds measuring different builds: rerun it), 10 no candidate or
control, 12 prepare, 13, 14 and 16 to 22 the rounds, 15 no verdict, 64 usage, 75 the lock, and 130, 143 or 129 when
INT, TERM or HUP stopped it: it stops the running bench's whole process group and the app instances under `--out`
before it exits, so the lock is never given back while a bench still runs (`stable-gate.sh --help`).

**A React Native control (0.2.50, the control of 0.2.51).** The GPUI candidate brings no bench bundle to run on it and
a shipped `main.jsbundle` has no bench channel, so pass the control's own with `--control-bundle`, built from its tag
on `release/legacy-desktop` (`scripts/benchmarks/perf/README.md` › Gating a release, step 2). From 0.2.52 on both sides
are the GPUI app and no bundle is passed. The GPUI app runs no JavaScript, so "launch → JS running" is n/a.

A launch-only native-bench is for finding a failed row's cause, not for clearing the gate. Afterwards read
`scripts/agent/cpu-cap`'s log (`cpu-cap.log`): a pause of the bench or its instances during the run invalidates it, so
rerun. Put the verdict table and the rounds' tables in `scripts/benchmarks/perf/<previous>-to-<version>.md`.

The notes get a `## Faster` section only when the release is measurably faster: a short table of the rows that
moved (old, new, change) and one sentence naming the biggest win. A release that's the same within noise has no
Faster section.

### 4c. The site's benchmarks: Ardia again, rivals kept (stable only)

Measure the same build against the stored Dia and Helium rows, so ardia.dev's Benchmarks section and `/benchmarks`
show this release. Only Ardia runs; the rivals' figures, versions and dates come from `apps/site/src/data/bench.json`
(`scripts/benchmarks/perf/vs-browsers.md` › Running it). Nightlies skip it, as they skip the perf gate.

It never blocks the binary: publishing (step 5) doesn't wait for it. It has to run on the Mac mini, the machine
bench.json was measured on (xbench refuses any other), and it's a timing run, so it takes the mini's perflab lock
itself and never runs beside another timing on the same Mac. When the gate runs on the MacBook, start it on the mini
as soon as the candidate exists. When the gate is on the mini, run it there after publishing. Its template is cached
in `$X/apps/.templates` (`--template-cache`), so a rerun after exit 75 or a `clean` skips the 90 s settle. Step 6's site
deploy ships bench.json with the release notes when it's ready by then; otherwise deploy the notes without it and
ship it with the next site deploy. Never hold the notes for it.

```bash
V=<version>; A=dist/$V-rc/export/Ardia.app   # dist/$V/export without an rc
X=$HOME/ardia-scratch/xbench-$V-$(plutil -extract CFBundleVersion raw $A/Contents/Info.plist)-$(codesign -dvvv $A 2>&1 | sed -n 's/^CDHash=//p' | cut -c1-12)
mkdir -p $X/apps/ardia && { [ -e $X/apps/ardia/Ardia.app ] || cp -Rc $A $X/apps/ardia/; }
codesign --force --deep --sign - $X/apps/ardia/Ardia.app   # ad hoc, as the stored rows' Ardia and Helium ran
node scripts/benchmarks/desktop/xbench.mjs run --out $X/out --apps $X/apps --browsers ardia --rounds 3 --launches 2 \
  --gate off --deadline 60   # run_in_background, about 35 min; exit 75 means items are left: run it again
node scripts/benchmarks/desktop/xbench.mjs report --out $X/out --apps $X/apps --browsers ardia \
  --rivals-from apps/site/src/data/bench.json --json apps/site/src/data/bench.json --md $X/table.md
node scripts/benchmarks/desktop/xbench.mjs clean --out $X/out --apps $X/apps --browsers ardia && rm -rf $X
```

- The folder is named after the candidate's version, build and code signature hash, so running it again after exit 75
  resumes only that same candidate. A rebuilt candidate gets a new folder and starts over, never reusing the old
  build's samples.
- **Refused** (exit 65, bench.json untouched): this Mac's model or chip, or xbench's harness revision, differ from the
  stored file. Leave the site's numbers as they are and tell the owner a full rerun is needed; don't `--force` it.
- **`full rerun due: …`** in the report's output: a stored rival is over 60 days old, or Dia or Helium in
  `/Applications` is a new major or minor version (1.53 → 1.54, 0.19 → 0.20). Put the line in the release report so
  the owner can schedule the full rerun (`scripts/benchmarks/perf/vs-browsers.md` › Every browser: it needs Dia's sign-in). It
  never blocks the release.
- Check `git diff apps/site/src/data/bench.json`: Ardia's figures, `date`, `machine` and `best` change; no rival's
  figure, version or `measured` date does (the first merge also stamps `measured` on every entry). Read `$X/table.md` against the perf gate's numbers; a row that moved by more than the ranges deserves a look before
  it goes on the site.
- Commit it as "Site bench: <version> against the stored rivals", and step 6's `pnpm -C apps/site run deploy` ships it
  with the rest of the site.

## 5. Publish

Both channels publish with `publish.sh` (`.agents/guides/releasing-reference.md` › Cutting a release, step 4). From CI, after the smoke test
and, for a stable, the perf gate passed, promote the dry run that passed them ("Promoting a dry run" below):

```bash
gh workflow run release.yml -R ardia-browser/ardia --ref main -f version=<version> -f dry_run=false -f windows=true -f linux=true -f from_run=<dry-run id>
gh run list -R ardia-browser/ardia -w release.yml -L 1        # its id; then gh run watch <id> --exit-status, in pieces
.claude/skills/release/scripts/feed.sh <version>           # with a local dist/<version>/export, or curl ardia.dev/appcast.xml
```

The `publish` job pushes `v<version>` (on the dry run's commit when promoting) and runs `publish.sh`, which merges the appcast
onto the published feed, creates the release as latest with the DMG, zip and appcast (the `ardia` command is released from ardia-browser/plugins, `spec/cli.md`), checks
`releases/latest/download/appcast.xml` and `https://ardia.dev/appcast.xml` list the version, and updates the tap when it has `HOMEBREW_TAP_TOKEN` (else run `update-tap.sh <version>`). Locally:
`git tag v<version> && git push origin main v<version>`, then `.claude/skills/release/scripts/publish.sh <version>`.
The release also ships up to three Sparkle deltas (`Ardia<build>-<earlier build>.delta`) that `appcast.sh` builds
from the newest earlier zips; when none come out the sign job warns and the release goes on, so mention it in the
report (`.agents/guides/releasing-reference.md` › Deltas). `publish.sh` stops when the live feed is listed but won't download, and when the
latest stable has no `appcast.xml` unless `PUBLISH_NEW_FEED=1`. If it stops on a missing feed, re-upload the last good
`appcast.xml` (the last publishing run's `release` artifact) to the latest stable release with
`gh release upload <tag> --clobber`, then re-run the publish (`.agents/guides/releasing-reference.md` › Feed recovery).
`PUBLISH_NEW_FEED=1`, with a local `publish.sh`, is only for a genuinely new feed. A dry run only notes a missing feed.
It holds the `release-lock` branch while it publishes, so
it refuses to run alongside another publish, local or CI, naming the holder; `--break-lock` clears a lock older than
2 h left by a publish that died. Every Mac build hands off its archive to a fresh `port-sign` or
`intel-port-sign` runner. Developer ID stays off build runners on every ref, including main. Signing and packaging
jobs never restore build caches or run Cargo. Only `sign`, `intel-sign` and `dmg` use notary credentials.
The DMG runner never receives the Sparkle key.
Launch checks run on separate runners (`.agents/guides/releasing-reference.md` › CI releases).

**Smoke-testing CI's build.** Commit the bump, plugin history and notes first, then dispatch with `dry_run=true` (the default):
the same build as a release candidate (`release.sh --rc`, signed and notarized), published nowhere. Its preflight
fails on everything a real run would, except a nightly that's already released at the checkout's build and still the
newest build (the feed must list it; a published tag alone fails), which
only warns (`publish.sh --dry-run` refuses an already released stable anyway). Its `gpui-smoke` and
`gpui-update-smoke` jobs already ran the smoke test on it (step 4); to run it again locally, or to gate a stable on it:

```bash
gh run download <id> -R ardia-browser/ardia -n release -D dist/<version>-rc
gh run download <id> -R ardia-browser/ardia -n release-zip -D dist/<version>-rc
gh run download <id> -R ardia-browser/ardia -n release-dmg -D dist/<version>-rc
.claude/skills/release/scripts/gpui-smoke.sh dist/<version>-rc <version>
scripts/benchmarks/desktop/stable-gate.sh dist/<version>-rc/Ardia-<version>.dmg      # a stable only (step 4b)
```

**Promoting a dry run.** Once a dry run passed its smoke jobs and the perf gate, publish its exact artifacts with
`-f dry_run=false -f from_run=<dry-run id>` (and the same `linux`, `windows` and `gpui_ref`) instead of building again.
Leave `from_run` empty only to rebuild from scratch. Preflight (`scripts/release/promote-source.sh`) refuses unless
`from_run` is the numeric ID of a completed, successful `release.yml` dry run in this repository whose `publish` job
passed, built on the dispatched commit or one before it, whose `version.env` there is `<version>`, and whose
`release`, `release-zip` and `release-dmg` artifacts haven't expired (14 days). With `linux=true` it also needs
`linux` and `linux-update` and a passed `linux-sign`; with `windows=true`, the three `windows-release-*` artifacts,
`windows-update` and a passed `windows-sign`. Intel ships when the dry run has `intel-release` and a passed
`intel-launch`. Every build, sign and smoke job is skipped; `publish` checks the downloaded provenance names
`<version>`, the dry run's commit and the port, that the notes say it was notarized and carry the committed release
notes, and that the zip matches the appcast. Then it tags `v<version>` on the dry run's commit, not the newer one
dispatched, and `arch` and `aur` take the Linux files from the dry run too.

**iPhone TestFlight.** Add `-f iphone=true` to both desktop runs only when the owner asks for TestFlight as part of the
release. Both use the iPhone version pinned in `ios-release.yml`, and the real run uploads to Internal. Use the
separate `public-link` run for public testers. A request to get a build on the owner's phone means installing a local
Xcode development build or the iOS Release `device` IPA over USB or Xcode's paired wireless connection. See
`apps/phone/ARCHITECTURE.md` for both paths.

The engine is never packed by a release: when `engine/` changed since the last prebuilt engine, `release.sh` stops
until the new engine is published and pinned. Engine CI (`.github/workflows/engine-ci.yml`) on `main` publishes
`engine-<key:12>` (with the Helium source and unstripped symbols that `scripts/symbolicate-crash.sh` reads) and
`windows-engine-<key:12>`, and opens an `engine-tables/*` PR adding the rows to
`packages/ardiacore/prebuilt-engines*.tsv` and `scripts/windows/engine/prebuilt.json`; merge that PR before
cutting the release. Every release's notes end
with a Source section linking its tag, so never delete or move a published tag (`.agents/guides/releasing-reference.md` › Source and
licenses).

`appcast.py merge` puts this release's item onto the feed as it's published right now, so nightlies that shipped while
this release was being tested stay listed (it rewrites `dist/<version>/appcast.xml`, keeping `appcast.built.xml`).
Both must show the new version. Copies from 0.2.13 and earlier poll GitHub's URL directly; 0.2.14 to 0.2.32 poll
netnyahoo.com/appcast.xml and later ones ardia.dev/appcast.xml, both served by the site, which counts the check
(version, day, first check or not) and redirects to the same GitHub file. feed.sh reads the URL from the built
Info.plist, so it checks what this build will poll; the copies from before the rename poll the other host
(`curl -sI https://netnyahoo.com/appcast.xml` must redirect to the same file).

### 5b. Staged rollout (an ArdiaCore-sized or risky release)

Three steps, in this order. Nothing here publishes by itself; each needs the owner's go-ahead (the first is the standing
rule that a release which changes the engine or something users would notice publishes only after the owner has tested
the final RC and said ship).

1. **The owner tests the RC first.** Build `scripts/release.sh <version> --rc`, hand it over, and wait for "ship". Not
   for a JS-only fix that passed the smoke test.
2. **Phased appcast.** Build the release with `scripts/release.sh <version> --phased 86400`. The new appcast item then
   carries `<sparkle:phasedRolloutInterval>86400</sparkle:phasedRolloutInterval>` (check with
   `grep -c phasedRolloutInterval dist/<version>/appcast.xml`, which must print 1): Sparkle gives each copy a random
   group on that Mac (no ID, nothing sent) and offers the update to the first seventh of copies at once, a seventh more
   every interval, so everyone has it after a week. Someone who clicks Check for Updates… gets it at once. Publish as in
   step 5 and watch a day or two: `crash.log`, new `$exception`s in `telemetry.events` and errors in
   `telemetry.logs` (`.claude/skills/stats/queries.md`, Errors), `update_check` counts by version
   (`apps/site/growth.md`). A problem found: flip the release's kill switch (`.agents/guides/kill-switches.md`) if it has one, and
   publish a fixed build with a higher build number: copies that haven't updated yet go straight to it.
3. **Everyone.** Remove the interval from the published appcast, so every copy sees the update:
   ```bash
   .claude/skills/release/scripts/rollout-everyone.sh <version> --dry-run   # the diff it would upload
   .claude/skills/release/scripts/rollout-everyone.sh <version>
   ```
   It holds the publish lock (`release-lock`, the same one `publish.sh` takes), so a nightly published meanwhile can't
   be overwritten. It edits the feed on the latest stable release as it is at that moment (`appcast.xml`), drops the
   interval from `<version>`'s item only, uploads it and checks what GitHub serves. (The appcast isn't signed as a whole, only its zip's `edSignature`, so editing the line keeps it
   valid.) The next release's `release.sh` starts from this published appcast, so it doesn't bring the interval back.

A release without `--phased` goes to everyone at once, as before.

### 5c. Homebrew tap

https://github.com/ardia-browser/homebrew-tap holds `Casks/ardia.rb` (stable) and `Casks/ardia@nightly.rb`, so
`brew install ardia-browser/tap/ardia` installs the latest DMG. `update-tap.sh <version>` clones the tap into a temp dir,
sets the matching cask's `version` and `sha256` (GitHub's digest of the published DMG, checked against
`dist/<version>/`), and pushes; `--dry-run` prints the diff instead. When `v<version>` also has
`Ardia-<version>-x86_64.dmg` (checked against `dist/<version>-x86_64/`; with `RELEASE_DIST` set, both DMGs are looked
for only there), the cask becomes the two-architecture form
(`arch intel: "-x86_64"`, `sha256 arm:` and `intel:`, `Ardia-#{version}#{arch}.dmg`, no `depends_on arch:`);
without it, the Apple Silicon form with `depends_on arch: :arm64`, so a nightly that skips Intel never points Intel
Macs at a missing DMG. It refuses a version older than the cask's (an Intel publish, `ARDIA_ARCH=x86_64`, leaves the tap alone then), a digest that isn't 64 hex digits, a DMG
GitHub lists without a digest yet, a `gh` error other than a missing release, an Intel publish whose DMG isn't on the
release, and a cask laid out some other way, and does nothing when the cask is already there. `publish.sh` runs it for both channels and
both architectures, so `intel-publish` adds the Intel DMG after `publish` wrote the Apple Silicon one (in CI only with
the `HOMEBREW_TAP_TOKEN` secret; otherwise run it yourself after the workflow). `node --test
scripts/release/update-tap.test.mjs` runs it against fixture casks in a local tap. The casks have `auto_updates true`: Sparkle updates installed copies and `brew upgrade`
skips them, so a late tap push only delays new installs. Lint after a cask edit by hand (never `brew install` it: that
writes `/Applications/Ardia.app`): `brew audit --cask --online ardia-browser/tap/ardia` and `brew style ardia-browser/tap`.

### 5d. Linux package

The Release workflow builds it in its `linux` job (`scripts/linux/release.sh <version> --engine exact`, smoke gate
included, then the `.deb` installed and purged on Debian 13 and Ubuntu 24.04, the `.rpm` installed, upgraded and
removed on Fedora 43, AlmaLinux 9 and openSUSE Tumbleweed, and the Flatpak installed and run on Ubuntu 24.04 and Fedora 43), and
`publish.sh` attaches `Ardia-<version>-linux-x64.tar.xz`, `.deb`, `.rpm`, `.AppImage` and `.flatpak`,
`ardia-bin-<version>.src.tar.gz` (the Arch PKGBUILD), `ardia-cli-<version>-linux-x64.tar.gz` (the pinned `ardia`
command, renamed for this version) and their `.sha256` files to the release, nightly or stable. A `.deb`, `.rpm` or
Flatpak that fails its install test (or, for the `.rpm`, its build or smoke gate, and for the Flatpak, its build) is dropped (`deb dropped`, `rpm dropped`,
`flatpak dropped` in `provenance.txt`) and the rest still ships. The `linux-rpm-sign` job signs the `.rpm` with the
`LINUX_RPM_GPG_PRIVATE_KEY` secret and builds its dnf and zypper repository (`scripts/linux/rpm/sign-release.sh`); when
it fails, `publish` drops the `.rpm` rather than ship it unsigned, and `scripts/linux/release-assets.sh` refuses an `.rpm` whose
sha256 isn't the one on its `rpm signed` provenance line, or a `repomd.xml` and `.asc` that aren't the pair on its `rpm repo` line. A stable also carries the repository metadata (`ardia-rpm-repodata-*`, what
`https://ardia.dev/rpm/stable/` redirects to), or the previous stable's when it has no signed `.rpm` (`scripts/linux/rpm/previous-repodata.sh`; if carrying the previous metadata fails, `publish.sh` warns and still publishes without it, so check the log and upload it with `--clobber` if needed). That needs the Linux engine for the release commit's engine
key (`engine/engine-key.sh --platform linux`) published in ardia-browser/ardia. Without it the `linux` job fails, the Mac release
still ships, and `publish` warns that Linux was skipped. After a stable release the `aur` job moves the AUR package
`ardia-bin` to it (`scripts/linux/arch/publish-aur.sh`) when the `AUR_SSH_PRIVATE_KEY` secret is set; a dry run, or a
missing secret, only shows the commit it would push.

Linux engines (`linux-x64` and `linux-arm64`) are built and published on Blacksmith Engine CI
(`.github/workflows/engine-ci.yml`) on `main`, which publishes the `engine-<key12>` prerelease assets and opens an
`engine-tables/*` PR updating `packages/ardiacore/prebuilt-engines-linux.tsv` and
`packages/ardiacore/prebuilt-engines-linux-arm64.tsv`. Merge that PR before dispatching the release; fetches also read
the tables on `main`, so older commits find them.

To add Linux to a release that shipped without it: wait for Engine CI to publish the engine and merge its table PR,
then on a Linux machine at the release commit run `scripts/linux/release.sh <version>` and the `gh release upload` line
it prints, then for a stable `scripts/linux/arch/publish-aur.sh <version> --package <tarball>`. `--engine nearest` or
`--allow-dirty` make test builds, never releases (`scripts/linux/linux-ci.md` › Linux releases).

### 5e. Windows installers and update feed

Dispatched with `windows=true`, the Release workflow's `windows` job builds both installers and `windows-sign` writes
and signs `windows-update.json` (version, build from `Ardia.build.json`, and per CPU the installer's release URL,
SHA-256 and size) with the `LINUX_UPDATE_ED_PRIVATE_KEY` secret (the Windows and Linux feeds share one pinned key,
`scripts/windows/windows-update.pem`), checks it against both installers with `ardia-update-verify`, and wraps both in
one envelope, `windows-update.feed` ("ardia-windows-update 1" and a newline, the 64-byte signature, the manifest), so a
feed and its signature can never drift apart. `publish.sh` puts it on the latest stable release, where installed GPUI
Windows apps read it (`releases/latest/download/windows-update-<channel>.feed`, `crates/ardia-app/src/windows_updates.rs`):
a stable attaches it as `windows-update-stable.feed` and `windows-update-nightly.feed` (keeping the live nightly feed
instead when its build is newer), a nightly uploads it over `windows-update-nightly.feed` unless the live one's build
is already at or past it. A stable without Windows files carries both live feeds over, so `latest` never loses them.
A live feed that is listed but won't download, or that `scripts/release/windows-feed-check.mjs` refuses (not signed by
the pinned key, a manifest installed apps would refuse, or a nightly on the stable feed), stops the publish, and after
publishing `publish.sh` downloads each feed it put up and fails when the live bytes differ. Report whether both feeds moved.

When `windows-sign` failed, the release ships without the feed and installed apps keep offering the build before it.
Sign it by hand from the run's `windows-release-*` artifacts (each downloads into its own folder), holding the publish
lock (`publish-lock.sh`) so no publish moves the feeds meanwhile:

```bash
gh run download <run id> -R ardia-browser/ardia -p 'windows-release-*' -D /tmp/win-artifacts
mkdir -p /tmp/win && cp /tmp/win-artifacts/windows-release-*/* /tmp/win/
node scripts/windows/sign-update.mjs --release-dir /tmp/win --version <version> --key <pem> --verify-bin packages/core-rs/target/release/ardia-update-verify
scripts/release/restore-windows-feeds.sh <version> /tmp/win/windows-update.feed
```

`restore-windows-feeds.sh` first holds the feed to `windows-feed-check.mjs` (signed by the pinned key, or
`--public-key`, with a manifest installed apps of that channel accept), then compares each destination on the latest
stable release by itself: the feed goes over
`windows-update-nightly.feed`, and for a stable over `windows-update-stable.feed` too, each only when that live build
is older, so a stable restores an older stable feed while a newer live nightly feed stays. A feed the release
doesn't list counts as build 0 (the first Windows release), and a listed feed that won't download or open stops it
before anything uploads. Each destination uploads by itself, and it then downloads each one back and fails, printing
the command that puts it back, when the live bytes differ (an upload that errors but left the right bytes live is only
noted).

## 6. Deploy the site

The download buttons and the root `README.md` (the landing page on GitHub) link the DMG of one tag
(`releases/download/v<VERSION>/Ardia-<VERSION>.dmg`), so they keep working after a publish and only point at the
older version until this step. After a stable publish, point both at it:

```bash
.claude/skills/release/scripts/site-version.mjs <version>
```

It reads the published DMG's size from GitHub, writes `apps/site/src/data/release.json` (`VERSION` and `DMG_SIZE`
in `release.ts` come from it, `linux`, the Linux download, when the release has its tarball, and `intel`, the Intel Mac
download, when it has `Ardia-<version>-x86_64.dmg`) and rewrites the README's links, labels and sizes.
For a stable release with a Linux x64 tarball, it also writes `nix/stable.json` using GitHub's SHA-256 for that asset.
Commit the updated Nix pin with the site metadata and README. If GitHub hasn't published the digest yet, rerun
the command once it has.

The Intel DMG lands when the Release workflow's `intel-publish` job finishes. Run this once that job
is done, or run it again then, or the Intel download stays on the previous version. If a release changes a
claim on the landing page (below), change the README's matching line too.

**Bring the landing page's claims up to date.** The home page makes specific promises; a release can make
one of them stale or earn a new one. Read the new notes against:
- `Faq.astro` (Q&A), `Hero.astro` and `Closing.astro` (the fine print: macOS version, Apple Silicon,
  Notarized), and `Footer.astro`.

Then:
- **Something the page claims changed** (a new import source, a new requirement): fix the line.
- **Bug fixes and small changes:** leave the page alone.
- **Never claim anything the release doesn't do.** Anything unverified or behind a setting says so.

**Bring the landing page's pictures up to date too.** Every screenshot on the site claims "a screenshot,
not a mockup", so it has to look like the app people download today. Here is what shows which part of the
app (listed in `apps/site/README.md` › Screenshots):

| Asset | Shows |
|---|---|
| `src/assets/shots/window.webp` | the whole window: sidebar, pinned tiles, tabs, a page (Fig. 2, `Showcase.astro`) |
| `shots/address-sidebar.webp` | the address bar in the sidebar |
| `shots/split.webp`, `extensions.webp`, `privacy.webp` | split view, the Web Store, Settings › Privacy & Security |
| `src/assets/app-icon.png` | the header, the favicon source |
| `src/assets/game/crowd.webp` | the offline game; its hotspot is in `Game.astro` |
| `public/og.png` | the share card |

- **When:** if the release visibly changes something a shot shows (the sidebar, the tiles, the New Tab page,
  the logo or mark, the icon, a Settings pane, the window chrome), retake the affected shots from **this
  release's export** (`dist/<version>/export/Ardia.app`).
- **How:** use a hidden instance with the smoke test's rules (`ARDIA_BACKGROUND=1`, a throwaway
  `ARDIA_DATA_DIR`, never plain `open`, never `/Applications`).
  - Set up the same state as the old shot (the same sites, profiles, light or dark).
  - Take a real window capture at 2× with a transparent outside: `screencapture -l <windowID> -o`.
- **Screen locked:** WindowServer captures fail. Leave the old shot, and tell the user which shots are stale.
  An in-process snapshot is not a substitute: it drops glass and Metal views.
- **Replace in place:** save the new capture over the file with the same name, since Astro makes the sizes.
  Update the shot's `alt` text if what it shows changed, and check its phone crop (`focus` where the shot is used).
- **Don't touch the rest:** leave the painted logo (`ardia-mark.png`, from `assets/brand/ardia`) alone unless
  the brand changed.

Keep to the site's bar: few words, witty over wordy (see the existing lines). Build with `pnpm -C apps/site build`
and check the changed sections and shots render, on a phone width too (the "site" launch config, port 4321).

```bash
pnpm -C apps/site run deploy   # the upload can drop on a weak connection: rerun it until it succeeds
```

Then verify live: `https://ardia.dev/release-notes/` contains the new headline, the home page links
`Ardia-<version>.dmg`, that URL returns 200, and any claim you changed shows. Commit `release.json`, the README
and the claim changes ("Site: download <version>", plus what changed) and push.

The SEO data follows `release.json` and the notes by itself, with no extra step; check that it did:
- The home page's JSON-LD `softwareVersion` is the new version.
- `https://ardia.dev/release-notes/<version>/` exists (every notes file gets its own page, built from the
  `releaseNotes` collection), and its description reads well: it comes from the intro paragraph, or else the
  headline plus the bold leads, so a clear first line pays off.
- `https://ardia.dev/sitemap.xml` has today's `lastmod` and lists the new stable page. Nightly pages exist too,
  but stay `noindex` and out of the sitemap.
- If the release changed what Ardia is (a new headline feature, a new platform), update the home page's
  `description` in `src/pages/index.astro`: ~150 characters, and it is also the share text.
- If `og.png` changes, its URL's `?v=` hash changes with it, so X and others fetch the new card.

Deploying makes things public. Never cut or publish a nightly or stable release unless the owner explicitly asks for
a release in that request; scheduled and background jobs open a PR and stop there for the owner.
Once the owner has asked for the release, deploy the site as part of it; for site changes outside a release, ask
first.

### 6b. The before-and-after film (every release, nightlies included)

Start every nightly and stable film from the approved launch style in [the video design guide](../../../apps/videos/DESIGN.md#approved-launch-style).
Review the [nightly.6 reference](../../../apps/site/public/release-videos/fixes-0251n6.mp4) before planning the shot.
Keep one real browser window in the default plum glass theme against a painted landscape. Move continuously
between wide and detail views. Deliver a 4K60 master. Extend the shared system for new treatments and run
`pnpm -C apps/videos typecheck`. Show the same action on the previous release and then the current one at matching
framing. For every visual UI change show matched PNG crops side by side with prominent Before and After labels.
Never pair videos. Use `stillAt` for the PNG capture time and `showAction` to keep an interaction before the pair.
Use soft glow or clear glass for the cursor and active control, and show recorded shortcuts at keydown. For the painted version follow the
Painted nightly section of `apps/videos/README.md`. For Remotion use the paired recording workflow
(composition `fixes-<id>`, like `fixes-0245n3`; footage in `apps/videos/public/footage/fixes-<id>`, filmed in hidden
instances, captured by pid). A film is data, never a copied folder. In `apps/videos/scripts/fixes`:

1. `sessions-<id>.mjs` writes the sessions the scenes start from, with `writeSession` and the shared tabs, profiles and
   titles from `sessions-lib.mjs` and the stand-in sites in `stand-ins.mjs`.
2. `fixes-<id>.json` lists the segments (scene, title, body, cam, lead, tail; `dropEvents` for recorded event kinds the
   film shouldn't draw). Scenes are `scenes/<name>.mjs`; `gpui-run.mjs <scene>…` films them on both GPUI builds
   (`BEFORE_APP`, `AFTER_APP`, the DMGs' apps) with the frame tap, and `film-<id>.sh` runs the whole film
   (`film-0251n5.sh` is the model; `apps/videos/README.md` › Archived paired recordings).
3. `python3 gen.py fixes-<id>` writes `src/videos/fixes-<id>/segments.ts`. Run `pnpm -C apps/videos typecheck` after generation. A film that needs more than the shared
   overlays adds `hooks/fixes-<id>.py` with `clip(seg, side, clip, video_id)`.
4. `src/videos/fixes-<id>/index.tsx` calls `productChangelog({ id, release, before, channel, segments })` from
   `src/templates/ProductChangelog.tsx`, following `apps/videos/DESIGN.md` (continuous product demo changelog flow,
   Allo + Martian Mono, winter stages, zero slide cards, zero eyebrows/kickers/overlines). New shared drawing goes in
   `src/components/` or `src/templates/`, driven by segment data.

Once the release is published:

```bash
pnpm -C apps/videos render fixes-<id>
ffmpeg -i apps/videos/out/fixes-<id>.mp4 -an -c:v libx264 -preset slow -crf 26 -pix_fmt yuv420p -movflags +faststart \
  apps/site/public/release-videos/fixes-<id>.mp4
ffmpeg -ss 1 -i apps/site/public/release-videos/fixes-<id>.mp4 -frames:v 1 -vf scale=1600:-1 -q:v 4 \
  apps/site/public/release-videos/fixes-<id>.jpg
```

Keep the web copy under about 8 MB. Add `video: fixes-<id>` to the frontmatter of `apps/site/src/content/release-notes/<version>.md`
(and of any nightly the film also covers), commit the composition, the two files and the notes, and push: the site
redeploys and plays it above the notes. `release.sh` links it in the GitHub body only when `video:` was set before
the build, so for a film made after publishing add the same section by hand:

```bash
gh release view v<version> -R ardia-browser/ardia --json body -q .body > /tmp/body.md
printf '\n## Before and after\n\nThe fixes, filmed on the previous release and on this one: https://ardia.dev/release-videos/fixes-<id>.mp4\n' >> /tmp/body.md
gh release edit v<version> -R ardia-browser/ardia --notes-file /tmp/body.md
```

The section goes before `## Install` when release.sh writes it; appended at the end is fine by hand. Keep the footage
until the film is on the site: without it the film can't be rendered again.

## 7. Report

Tell the user, briefly: the version and headline, what's in it (from the notes), any landing-page claims changed, the smoke result
(N/N), that it's live (release URL, appcast, site), how to get it (Check for Updates…), anything not
verified (real trackpad/mouse input, notarization), and what they need to try by hand. For a stable, also whether the
site's benchmarks were refreshed, and any `full rerun due` line from step 4c.

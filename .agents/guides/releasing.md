# Releasing and Post-Release Checks

Never cut or publish a nightly or stable release unless explicitly requested. Scheduled and background jobs open a PR and stop there for review.

## Two Channels: Nightly and Stable

One app serves both channels (Settings > General picks the channel; nightly users also receive stable updates). On the Mac that app is the GPUI app (`crates/ardia-app`) for nightly and, from `0.2.51`, stable alike.

- **Nightly (`<ver>-nightly.<n>`)**: fast iteration. Reproduce, fix, verify, run adjacent tests, and run the quick 5-row perf gate against the previous nightly (`.agents/skills/release/scripts/nightly-gate.sh`, ~15 min alongside notarization; a FAIL holds publish unless overridden). Publishes as a GitHub prerelease and never reaches stable users.
- **Stable**: full release verification (~1.5 h): CI's GPUI smoke and update tests against the newest published *stable* (`gpui-smoke.sh`: appcast item on the stable channel, Sparkle update, delta or whole zip, data carry-over), then the GPUI stable perf gate against the previous *stable* release (`scripts/benchmarks/desktop/stable-gate.sh`, never against a nightly). The first GPUI stable, `0.2.51`, updates React Native `0.2.50` users: its carry-over is React Native to GPUI and its gate's control needs that release's own bench bundle (`--control-bundle`).
- **Desktop release branches**: the Release workflow on `main` packages GPUI on macOS for both channels; a React Native rollback release (and its smoke test, ratchet and perf gate) is cut from `release/legacy-desktop`.

## Release Flow

Follow `.agents/skills/release/SKILL.md`:

1. Write release notes (style guide in the release-notes folder).
2. Bump `version.env`, record the pinned plugins for `v<version>` in `apps/browser/official-plugins-history.json`, then commit and push all three files.
3. Dispatch `.github/workflows/release.yml` with `dry_run=true` to build (`scripts/release.sh`), sign, and notarize a release candidate.
4. Check CI's `gpui-smoke` and `gpui-update-smoke` jobs on that candidate (`gpui-smoke.sh`), and for a stable run `scripts/benchmarks/desktop/stable-gate.sh` on it.
5. **Dispatch publish from the gated commit**: for stable releases, push a `release/<version>` branch at the exact commit whose candidate passed the gate and dispatch `release.yml` with `dry_run=false --ref release/<version>` — never `--ref main`, which may have gained untested PRs while the gate ran.
6. Keep the perf-gate Mac clear of concurrent builds: the `perflab` lock blocks other timings, not cargo/xcodebuild runs. Check and log `sysctl -n vm.loadavg` every 30 s into the gate output dir so noisy runs are caught.
7. Point the site at the new version (`.agents/skills/release/scripts/site-version.mjs <version>`).

## Site Deploys, Perf Regressions, and Rollback Controls

- **Site deploys via CI**: `.github/workflows/deploy.yml` auto-deploys `ardia.dev`, `/docs`, dashboard, and telemetry on pushes to `main` touching their paths (~3–4 min). Check `gh run list --workflow Deploy -L 3` and curl the live page rather than deploying locally. Only fall back to `pnpm -C apps/site run deploy` if a release needs the site live while CI is backed up.
- **Release lags when dev doesn't**: before hunting code regressions, diff build settings and packaging first (Cargo profile, LTO, opt level, debug assertions, signing, entitlements, bundled assets). Re-profile at real user scale (~400 tabs/profile, interleaved against control under the `perflab` lock) whenever lag is reported.
- **Symbolication & kill switches**: crash/freeze frame symbolication requires published engine symbols (uploaded automatically by Engine CI via `scripts/publish-engine.sh`, `.github/workflows/symbolicate.yml`). App frames need the app's own symbols too: macOS releases ship `Ardia-<v>-symbols.tar.xz` (dSYMs), Linux `Ardia-<v>-linux-<cpu>-symbols.tar.xz` (`.build-id` layout), and Windows `Ardia-<v>-windows-<cpu>-symbols.zip` (`ardia_app_host.pdb` and `ardia_update_verify.pdb` in symstore layout from `scripts/windows/app-symbols.mjs`, both gated by its `check` at build time; extract it and add the folder with `.sympath+` in WinDbg/cdb). Emergency kill switches (`ARDIA_SWITCHES`, `platform/killSwitches.ts`) can disable risky paths without shipping a new binary.

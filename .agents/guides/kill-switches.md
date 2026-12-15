# Kill switches

**Remote back-out is not currently wired in the GPUI desktop app.** The legacy React Native desktop switch registry that fetched and applied `apps/site/public/switches.json` (`https://ardia.dev/switches.json`) was removed with that app (git history keeps it on `release/legacy-desktop`). No GPUI crate consumes `ArdiaShell.fetchKillSwitches` or `switches-cache.json`, and engine `SwitchOn` / `SwitchOverride` (`engine/ardiacore/src/ardia/core/ac_launch_switches.cc`, `engine/ardiacore-linux/src/ardia/core/ac_launch_switches_linux.cc`) reads only launch-time `--ardia-switches` / `ARDIA_SWITCHES` overrides, never the site file. Deploying `false` to `apps/site/public/switches.json` therefore does **not** disable a switch in the current desktop app until a GPUI consumer is implemented and wired up.

## Rules

When wiring a launch-time switch or reintroducing a remote kill-switch consumer:

- **Bounded count and expiry:** keep at most 9 live switches, each with an `owner`, an `about` line and a `removeBy` date. Delete a switch and its old path once its `removeBy` date arrives, or move the date and say why in the commit.
- Every switch is **on by default** and falls back to the behaviour from before the change when off, with tests covering both paths.
- A switch is **`live`** when it is read at each use rather than cached in state, so a fetched value applies immediately; otherwise it is read once at launch and applies on the next launch.
- Reads are synchronous and never trigger a re-render.

## The file and request (not yet consumed by GPUI)

`apps/site/public/switches.json` (served at `https://ardia.dev/switches.json`), the Linux host's `ArdiaShell.fetchKillSwitches` route (`engine/ardiacore-linux/src/ardia/linux/ac_linux_updates_policy.h`) and the disclosure in `crates/ardia-ui/src/settings/whats_sent.json` remain from the legacy registry design:

```json
{ "version": 1, "switches": { "exampleSwitch": false } }
```

Only names the app knows and booleans count; anything else is ignored. Leaving a switch out means on. Editing `apps/site/public/switches.json` is a site deploy (`pnpm -C apps/site run deploy`: an owner-approved public action like any other), and will have no effect on GPUI builds until the app fetches and applies it (at most once per launch while automatic update checks are on, plain GET with no cookies, custom headers, query string or ID, 5 s timeout, 4 KB cap, cached in `switches-cache.json`).

## For a bench or a test instance

`ARDIA_SWITCHES="name=off,other=on"` overrides switches for a launch. Engine launch code reads `--ardia-switches` / `ARDIA_SWITCHES` (`engine/ardiacore/src/ardia/core/ac_launch_switches.h`, `engine/ardiacore/src/ardia/core/ac_launch_switches.cc`, `engine/ardiacore-linux/src/ardia/core/ac_launch_switches_linux.cc`, `scripts/windows/engine/src/ardia/win/main.cc`), and benchmark harnesses forward it via `scripts/lib/launchEnv.mjs` and `scripts/benchmarks/desktop/launch-env.mjs`. Test instances never fetch remote switches.

## Experiments

An experiment under evaluation stays off by default until `ARDIA_SWITCHES` turns it on for a launch. Like switches, experiments carry an owner and `removeBy` date, and `apps/site/public/switches.json` never names them.

## Staged rollout

Because remote switch back-out is unavailable in the current GPUI app, use staged rollouts (`scripts/release.sh <version> --phased <seconds>` and the `release` skill's staged rollout steps) to limit blast radius for risky releases.

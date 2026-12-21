# CI runners

`ardia-browser/ardia` is a public repository, so GitHub's standard hosted runners cost nothing and have no minute cap.
Every job runs on one of them unless it is on the short Blacksmith allowlist below, which is for the heavy builds that
still need more cores, Xcode 27 or a sticky disk.

## Free GitHub runners (the default)

| Label | Machine | Used for |
| - | - | - |
| `ubuntu-24.04-arm` | Native arm64 | reserved for lightweight native ARM64 checks |
| `ubuntu-24.04` | 4 vCPU, 16 GB | the Land gate, vouch, CLA, stale, the PR shepherd, caches, every `gate`, `changes`, `plan`, `identity`, `coverage`, `tables` and verdict job, `checks.yml`, conventions, deploys, symbolication, the engine bots, `rust.yml`'s Linux jobs, `mobile-core.yml` `rust` and `android` (with `mobile-ci` fast profile and `prebuilt` cache), `gpui.yml`'s `linux-test` shards and `GPUI Linux shards` check, the `linux.yml` and `windows.yml` GPUI jobs of a pull request that skips the package build, the Android app and lab APK, Linux engine fixtures, the Windows source pack, the release's `preflight`, `checks`, `checks-macos`, `linux-sign`, `linux-rpm-sign`, `windows-sign`, `publish` and `aur`, the iPhone release's App Store Connect jobs, `scripts/agent/run --runner ubuntu` |
| `macos-26` | M1, 3 vCPU, 7 GB | `gpui.yml` `macos-lint` (scoped macOS Clippy with its own pruned cache), `core-rs (macos-latest)`, `release.yml` `sign-package` and `intel-sign-package` (signing, notarization, packaging and symbols), `appcast-deltas` and `intel-appcast-deltas` (Sparkle deltas and feed generation), `ios-release.yml` `upload` (App Store Connect TestFlight `.ipa` upload via `xcrun altool`), `macos-tests` (sync and four root shards when release preflight needs fresh coverage), `scripts/agent/run` on CI (its default `macos` runner) |
| `windows-latest` | 4 vCPU, 16 GB | `gpui.yml` `windows` shards (unpacks and executes the `windows-build` archive via an NTFS junction at the build root), `core-rs (windows-latest)`, `scripts/agent/run --runner windows` |
| `windows-11-arm` | 4 vCPU, 16 GB | the native Windows Arm64 installer verification (`windows.yml` `gpui-arm64`, downloading the cross-built installer from `gpui-arm64-build`), `scripts/agent/run --runner windows-arm` |

Linux jobs pin `ubuntu-24.04`, the release Blacksmith's `ubuntu-2404` image mirrors. `ubuntu-latest` is Ubuntu
26.04 now, whose system binaries link libraries the Linux packaging tests don't map (`libselinux.so.1`,
`libsystemd.so.0`). `ubuntu-latest` and `macos-15` stay allowed for a job that has been checked on them.

In `gpui.yml`, the scope job plans crates with `gpui-plan.py`, which parses the workspace `Cargo.toml` manifests
directly via Python's `tomllib` so `plan` does not install the pinned Rust toolchain. On pushes and pull requests
that change `crates/`, `scripts/ci/gpui-*` or `gpui.yml`, `GPUI planner tests` runs `gpui-tests.test.py` on
`ubuntu-24.04` alongside the builds. `GPUI crates` checks its result against the scope job's `run_planner_tests` output.
The test suite's Cargo cache probe builds an offline scratch workspace under the runner's temporary directory with the
runner's default Cargo.

Android's Gradle runs use the runner's core count (no fixed `--max-workers`). In `android.yml`, only GitHub-hosted
Ubuntu 24.04 runners run the shared tuning action and remove unused toolchains when free space falls below 25 GB.
The job checks each pinned SDK package's metadata and a required file. It installs missing components while the
dependency caches restore and waits for completion before Phonon and Gradle.
Jobs that moved from bigger Blacksmith machines have longer `timeout-minutes` to match.
The GPUI and Linux build jobs run `scripts/ci/free-disk.sh` first, which deletes unused toolchains only when `/` has
under 40 GB free (the image had 88 GB in December 2026). The GPUI macOS jobs stay on Blacksmith: on `macos-26`'s
three cores a cold run took 67 minutes, and the org's Team plan runs at most 5 GitHub macOS jobs at once. On
runners with fewer than 6 cores `gpui-tests.py` builds the test binaries before Clippy instead of beside it, and
`GPUI_TESTS_COMMAND_TIMEOUT` overrides its 40-minute limit per command.

## Blacksmith allowlist (paid)

| Label | Jobs |
| - | - |
| `blacksmith-32vcpu-ubuntu-2404` | `engine-ci.yml` `pr-tree` and `main-tree`, `engine-pgo.yml` `build` (Linux and Windows x64 cross-builds need the Chromium sticky disk), `engine-seed-tree.yml` `chunk`, `engine-series-base.yml` `pack-linux` |
| `blacksmith-16vcpu-ubuntu-2404` | `linux.yml` `gpui-x64` (x64) for releases only (`inputs.version != ''`), `android-release.yml` `release` |
| `blacksmith-16vcpu-ubuntu-2404-arm` | `linux.yml` `gpui-arm64` whenever it builds the packages (on arm64/engine/packaging `main` pushes, releases, `full-ci`, and `prebuilt-engines-linux-arm64.tsv` changes) |
| `blacksmith-8vcpu-ubuntu-2404` | `gpui.yml` `linux` (build-only with sticky disk + `CARGO_INCREMENTAL=1`, fanning shards to free `ubuntu-24.04`), `linux.yml` `gpui-x64` (all unversioned x64 `ci-package` builds with sticky disk, including full CI, with X11 and Wayland on separate free `ubuntu-24.04` runners) |
| `blacksmith-4vcpu-ubuntu-2404` | `gpui.yml` `lint` and `windows-lint` (sticky disks + `CARGO_INCREMENTAL=1`, finishing well ahead of the GPUI critical path at half the 8-vCPU rate) |
| `blacksmith-2vcpu-ubuntu-2404` | `engine-ci.yml` `keepalive` (Mon/Thu sticky-disk mount without repo checkout) |
| `blacksmith-8vcpu-windows-2025` | `gpui.yml` `windows-build` (compiles Windows GPUI test binaries once for free `windows-latest` shards), `windows.yml` `gpui-x64-build` (build-only; smoke/packaging/install verification runs on free `windows-latest`), and `windows.yml` `gpui-arm64-build` (cross-compiles `aarch64-pc-windows-msvc` before `gpui-arm64` runs native verification on `windows-11-arm`) |
| `blacksmith-12vcpu-macos-27` | `engine-ci.yml` `pr-mac`, `engine-pgo.yml` `build` (macOS and Windows arm64 need the Apple Silicon engine builder for the instrumented Chromium compile), `engine-seed-mac.yml` `chunk`, `engine-series-base.yml` `pack-mac`, `release.yml` `build` and `intel-build` (compile and hand off unsigned archives with dSYMs) |
| `blacksmith-6vcpu-macos-27` | `ios-release.yml` `release` (archives, signs and exports the `.ipa` on Xcode 27.1; TestFlight upload runs on free `macos-26` and App Store Connect polling runs on free `ubuntu-24.04`), `engine-ci.yml` `main-mac` (I/O-bound incremental main engine builds, overlapping `publish.sh` with `mac_tree.sh pack`), `gpui.yml` `macos` (gated on PRs to macOS-native/gpui/workspace diffs or `land`/`full-ci`), `mobile-core.yml` `xcframework` (Simulator-only `mobile-ci` + Debug Xcode CAS), `gpui.yml` `bundle` (PR/tag DMG only; skipped on `main` pushes), `release.yml` `intel-launch` (Rosetta 2 launch check: on free `macos-26` the `x86_64` app hung past 180 s with an empty `app.out.log` and an orphaned `Ardia` process, #10622) |

Keep arm64 deltas parallel with smoke and invariant checks. Serial `BinaryDelta` on `macos-26` previously
delayed both by 18–30 minutes (#11803). Update smoke and publication still require the verified feed.

The GPUI Linux jobs moved back to Blacksmith for pull request wall-clock time (#8732). On `ubuntu-24.04` the two
`GPUI Linux (x64)` shards each compiled every test binary (6m 47s apiece) and `GPUI lint (Linux)` took 10.3 minutes
with no cache hit, because GitHub's cache budget was full and read-only. `GPUI Linux (x64) build` now compiles the
test binaries once on an 8-vCPU Blacksmith runner with a sticky disk and fans shards out to free `ubuntu-24.04`
runners, while `lint` and `windows-lint` run on 4-vCPU Blacksmith runners with sticky disks; all link with mold
(`use_mold` in `rust-env`, which installs it with the dev packages) and keep their caches on Blacksmith instead of
GitHub's repository cache. `linux.yml` links through `cargo-zigbuild`'s zig, so it keeps lld.

`linux.yml` and `windows.yml` build the x64 app, package it and smoke test it on `main`, on a release, on a pull
request labelled `full-ci`, and on a ready-for-review pull request whose diff touches a packaging, platform, engine or dependency path
(each `identity` job's `BUILD` list: the platform's `scripts/`, its workflow, `engine/`, `crates/ardia-engine`,
`crates/ardia-app-host`, its `gpui_` backend, any `crates/**/*linux*` or `*windows*` file, `Cargo.lock`,
`rust-toolchain.toml`, `version.env` and the helpers those builds run). The installers and the multi-distro install
tests also need a `FULL` path: the platform's `scripts/`, its workflow or `engine/`. `Linux GPUI (arm64)` and `Windows GPUI (arm64)` build on
`main`, releases, and pull requests labelled `full-ci` (and `Linux GPUI (arm64)` when `packages/ardiacore/prebuilt-engines-linux-arm64.tsv` changes), and skip regular pull
requests. Any other pull request (or draft pull request without `full-ci` or `land`) runs `Linux GPUI (x64)`, `Windows GPUI (x64)` and `Windows GPUI (arm64)` on `ubuntu-24.04` as one notice step, so the
check names stay and pass while `GPUI lint`, `GPUI Linux` and `GPUI lint (Windows)` build and test what it changed.

`GPUI macOS (native)` uses 6 vCPU at $0.080/min. The earlier 12-vCPU choice (#8593) measured full-workspace
builds. With focused selectors and a smaller test cache, warm 12-vCPU runs took 114–124 seconds (#11898).
Cache restore and serial harnesses now account for most of that time. Compare elapsed time and rounded billed
minutes on 6 vCPU against that baseline. The bundle also uses 6 vCPU. In #8593, packaging on 6 vCPU cut
median billed units from 108 to 60 and added 0.3 minutes across eight runs per tier.

macOS 27 ships Xcode 27; the Mac and iPhone workflows pin Xcode 27.1 with `DEVELOPER_DIR`. The engine trees live on
Blacksmith sticky disks (`spec/engine/ci.md`). The release jobs move in their own PRs so a release never rides on a
runner change (#8419 moved `checks` and the Linux and Windows feed signing, and dropped `sign` and `intel-sign` to 6 vCPU). Issue #8413 tracks moving the rest.

## The check

`scripts/ci/runners.test.mjs` (run by `node --run test:root`) reads every workflow's jobs and fails when a job runs on
anything but a free GitHub label, unless `BLACKSMITH_ALLOWED` names that workflow, that job and that exact Blacksmith
label. A runner picked by an expression counts as every label it can pick; one it can't read (`${{ inputs.runner }}`, a
matrix with no listed runner, a runner group, `self-hosted`) fails. An allowlist entry whose job is gone or has moved
fails too, so the list only shrinks. Every job that calls `vouch.gate` (one per gated workflow, `engine-ci.yml`'s `vouch` included) must run
on `ubuntu-24.04`, so an unvouched fork PR starts no paid job. Moving a job onto Blacksmith means adding it there with the reason in the commit.

The privileged workflows (`land.yml`, `vouch-*.yml`, `cla.yml`, `stale.yml`, `engine-command.yml`, `engine-store.yml`)
run only on `ubuntu-24.04`: `.github/land/gate.test.cjs` (`REVIEWED_RUNNERS`) flags any other runner as a changed
execution environment.

## Caches that make it fast

- Turborepo's remote cache is on for the org (Blacksmith Settings › Caching) and reaches only Blacksmith jobs; on
  GitHub's runners `pnpm typecheck` and the turbo test tasks run in full.
- The Android job in `mobile-core.yml` runs Gradle with `--build-cache`. Successful pushes to `main` save dependencies
  and the wrapper once per build file hash, excluding local build outputs. Pull requests restore read-only.
- `core-rs` keeps its Cargo registry and `target` in the Actions cache, keyed by the toolchain and lockfiles.
- The GPUI jobs keep their Cargo registry and `target` through `.github/actions/rust-env` and `rust-cache-save`, keyed
  `<prefix>-rust-<toolchain>-{main-<lockfiles hash>-<UTC window or source tree> | pr-<N>-<lockfiles hash>}`.
  Pull requests first restore the newest matching `main-<lock>-*` cache. The unsaved `-latest` key forces a prefix
  match because an exact PR key would otherwise win even after main publishes fresher artifacts. Only a miss tries
  the PR's own immutable key, then main's newest same-toolchain cache, the legacy main key and any fallback job's
  main keys. Pushes, dispatches and reusable workflow runs keep one restore with a main key and only main prefixes.
  A matching main cache sets `main_lock_hit=true` even on a prefix hit. Neither that hit nor an exact PR hit saves
  a PR cache. Only same-repository PRs on Blacksmith can save their own key after both miss. Forks are read-only.
  Blacksmith saves each new main source tree by default, and its Linux, Windows, and macOS runners keep those
  caches in Blacksmith's own cache rather than GitHub's repository cache. GitHub-hosted runners use GitHub's
  repository cache (30 GB since December 2026), where pull requests only restore and `main` saves one cache per
  lockfile per UTC day by default. Setting `cache_window_hours` switches `main` to a fixed UTC window on both
  GitHub-hosted and non-Clippy Blacksmith runners (the window must divide 24; daily keys end in `YYYYMMDD` and
  shorter windows append their zero-padded starting hour, such as `-08` for 08:00 through 09:59 UTC). In `gpui.yml`,
  `macos-lint` (`gpui-macos-clippy-v2` on free `macos-26`, `components: clippy`) sets `cache_window_hours` to `"2"` so
  the first eligible save in each two-hour UTC window refreshes GitHub's repository cache without churning it on every
  `main` push, while `macos` (`gpui-macos-v3` on Blacksmith) rotates on the Rust source tree. The Windows GPUI
  tests compile once in `GPUI Windows (x64) build` on `blacksmith-8vcpu-windows-2025`, which alone restores and saves that cache; its shards unpack the build's archive on free `windows-latest`. The `Caches` workflow keeps only `main`'s newest copy of each, one prefix per architecture
  (`--main-only` and `--newest-only` in `caches.yml`, checked by `scripts/ci/prune-caches.test.mjs`), and deletes the
  GPUI Linux prefixes outright (`--drop-prefix`), since only Blacksmith saves those now.
  Paid Windows GPUI test and packaging builds set `cache_toolchain: "false"` so retried rustup runs alongside the
  Cargo restore. Launch the worker directly with Git Bash and `nohup`, redirecting all three standard streams so
  the launch step can return immediately. The worker writes its own log and atomically publishes the status that
  the join step checks. Keep the ARM64 target on the cross-build. The job log's `Cargo cache:` line explains the save decision.
- A mixed change can narrow macOS Clippy to native inputs. Keep the full affected set for native test
  discovery. Linux covers portable tests, but a portable dependency can also reach macOS-only tests
  in UI, WebKit, sync and import readers. Verification only sees the inventories the jobs actually list.
- On a warm macOS or Windows test build, select `ardia-test-features` alongside the requested packages.
  Focused Windows pushes also need it on a lockfile miss so the next full PR can reuse the saved dependency
  features. Keep fresh tests for packages used only for feature unification when pruning a scoped cache.
  Its manifest contributes dev-dependency features without a library or binary target. Focused
  Windows app builds enable `focused-windows` to compile the existing `attached_windows` source through
  this package when `gpui_platform` is outside the scope. Cargo applies `--lib` to every selected package.
  Keep the harness dependencies aligned with `gpui_platform` when dependencies change.
  Check a full build followed by a focused one in the same target directory using Cargo JSON artifacts.
  No third-party library should rebuild, and only requested packages should produce library tests.
- Native macOS, bundle and both release jobs defer Metal installation when the active profile contains a
  nonempty shader library and stamp and Xcode is known. The GPUI build script still checks the generated
  header and shader source. The first compiler or linker invocation installs under a job-local file lock.
  Missing outputs or an unavailable fallback require eager setup. Lint installs Metal during restore.
- On warm focused macOS builds, `attached_macos` runs while Cargo compiles the rest of the batch. Join it before
  running libtest chunks, WebKit, headless or foreground tests so Core Animation can service its run loop on time.
  Keep tests that can take focus or show foreground windows in the serial group.
  On macOS and Windows test cache saves, compare Cargo fingerprint stems with workspace metadata to retire
  deleted test and binary targets. Keep every selected unit and its transitive inputs. Before retaining
  untouched targets, propagate deleted and superseded inputs to inactive consumers. A different profile,
  feature set or source path can still be needed by another target. Cargo can also rebuild a library in
  place without changing its fingerprint. An inactive test older than a directly linked workspace rlib
  will relink anyway. Keep fresh integration tests warm and check Cargo JSON for extra rebuilds. A full
  macOS build can drop unselected tests in the packages it built. Cargo reports promoted binaries under
  `debug/` but needs the matching unhashed executable in `build/<crate>/<hash>/out/` to avoid relinking.
  On macOS, remove inactive promoted binaries only when the corresponding bin output matches byte for byte.
  Remove unhashed test copies only when the hashed original matches. Build scripts can generate files named
  like compiler scratch. Check the per-category MiB logs and the largest inactive binary names before
  treating inactive bytes as savings.
- `scripts/agent/run` on CI restores the Cargo cache the GPUI workflow saved on `main` for the same runner. On
  `ubuntu-24.04` the GPUI Linux job's cache now lives in Blacksmith's cache, out of its reach, so that run builds from
  scratch like it already relinked everything (the GPUI job's linker flag is part of every crate's fingerprint). The
  Mac one is keyed by Xcode build, and the GPUI macOS job runs Xcode 27 on Blacksmith, so a `macos-26` run builds from scratch. Windows runs skip Cargo cache restore because `gpui-windows-v4` lives on Blacksmith in `-tar-v1` / `-tar-zstd-v2` format.

## Cost

GitHub's standard runners are free for this public repository. Blacksmith bills the allowlisted jobs by the minute at
half GitHub's paid rate; larger machines use minutes in proportion to their vCPUs, and one 6-vCPU macOS minute counts
as 20. Usage is on the Blacksmith dashboard (app.blacksmith.sh).

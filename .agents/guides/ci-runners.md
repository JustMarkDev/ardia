# CI runners

`ardia-browser/ardia` is a public repository, so GitHub's standard hosted runners cost nothing and have no minute cap.
Every job runs on one of them unless it is on the short Blacksmith allowlist below, which is for the heavy builds that
still need more cores, Xcode 27 or a sticky disk.

## Free GitHub runners (the default)

| Label | Machine | Used for |
| - | - | - |
| `ubuntu-24.04-arm` | Native arm64 | reserved for lightweight native ARM64 checks |
| `ubuntu-24.04` | 4 vCPU, 16 GB | the Land gate, vouch, CLA, stale, the PR shepherd, caches, every `gate`, `changes`, `plan`, `identity`, `coverage`, `tables` and verdict job, `checks.yml`, conventions, deploys, symbolication, the engine bots, `rust.yml`'s Linux jobs, `gpui.yml`'s `GPUI Linux shards` check, the `linux.yml` and `windows.yml` GPUI jobs of a pull request that skips the package build, the Android app and lab APK, Linux engine fixtures, the Windows source pack, the release's `preflight`, `checks`, `linux-sign`, `linux-rpm-sign`, `windows-sign`, `publish`, `intel-publish` and `aur`, the iPhone release's App Store Connect jobs, `scripts/agent/run --runner ubuntu` |
| `macos-26` | M1, 3 vCPU, 7 GB | `core-rs (macos-latest)`, `scripts/agent/run` on CI (its default `macos` runner) |
| `windows-latest` | 4 vCPU, 16 GB | `gpui.yml` `windows` shards (unpacks and executes the `windows-build` archive via an NTFS junction at the build root), `core-rs (windows-latest)`, `scripts/agent/run --runner windows` |
| `windows-11-arm` | 4 vCPU, 16 GB | the native Windows Arm64 installer verification (`windows.yml` `gpui-arm64`, downloading the cross-built installer from `gpui-arm64-build`), `scripts/agent/run --runner windows-arm` |

Linux jobs pin `ubuntu-24.04`, the release Blacksmith's `ubuntu-2404` image mirrors. `ubuntu-latest` is Ubuntu
26.04 now, whose system binaries link libraries the Linux packaging tests don't map (`libselinux.so.1`,
`libsystemd.so.0`). `ubuntu-latest` and `macos-15` stay allowed for a job that has been checked on them.

In `gpui.yml`, the scope job runs `gpui-tests.test.py` and then plans crates with `gpui-plan.py`, which parses the
workspace `Cargo.toml` manifests directly via Python's `tomllib` so `plan` does not install the pinned Rust toolchain.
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
| `blacksmith-32vcpu-ubuntu-2404` | `engine-ci.yml` `pr-tree` and `main-tree`, `engine-seed-tree.yml` `chunk` |
| `blacksmith-16vcpu-ubuntu-2404` | `gpui.yml` `linux`, `linux.yml` `gpui-x64` (x64) whenever it builds the packages (see below), `android-release.yml` `release` |
| `blacksmith-16vcpu-ubuntu-2404-arm` | `linux.yml` `gpui-x64` (arm64) whenever it builds the packages (on `main`, releases, `full-ci`, and `prebuilt-engines-linux-arm64.tsv` changes) |
| `blacksmith-8vcpu-ubuntu-2404` | `gpui.yml` `lint` and `windows-lint` (cross-compiled with `cargo-xwin`), `mobile-core.yml` `rust` and `android` (8-core builds with Blacksmith Cargo/Gradle caches instead of cold 4-core GitHub-hosted runs, keeping mobile target/Gradle caches out of GitHub's 10 GB budget) |
| `blacksmith-8vcpu-windows-2025` | `gpui.yml` `windows-build` (compiles the Windows GPUI test binaries once and packs them for the free `windows-latest` shards, with Blacksmith per-commit Cargo caching), `windows.yml` `gpui-x64` whenever it builds the packages, and `windows.yml` `gpui-arm64-build` (cross-compiles `aarch64-pc-windows-msvc`, assembles, verifies PE imports, and builds the ARM64 installer with Blacksmith caching before `gpui-arm64` runs native installer checks on `windows-11-arm`) |
| `blacksmith-12vcpu-macos-27` | `gpui.yml` `macos` (skipped on a draft pull request like `bundle`), `ios-release.yml` `release` (App Store Connect wait/public-link polling offloaded to free `ubuntu-24.04`), `engine-ci.yml` `pr-mac` and `main-mac`, `engine-seed-mac.yml` `chunk`, `release.yml` `build` and `intel-build` (unified compile, sign, ULFO DMG, single notarization, and Sparkle deltas) |
| `blacksmith-6vcpu-macos-27` | `mobile-core.yml` `xcframework` (ArdiaUI tests require macOS 27 and the iPhone build uses Xcode 27.1), `gpui.yml` `bundle` (gated by `run_macos_bundle` on macOS packaging, resources, icons, Swift/ObjC++ bridges, build scripts, and manifest/lockfile paths, plus `main`, release tags, and pull requests labelled `full-ci`, rather than every Rust source edit; uploads a pull request's debug, mock-engine `Ardia-<head SHA>-macos-dmg` for 14 days, whose `README.txt` and job summary give the scratch-folder `open` command it needs to start; skipped with `macos` on a draft pull request unless it's labelled `full-ci` or `land`; `ready_for_review` runs them), `ios.yml` `app` and `packages` (on a pull request each only when `ios.yml`'s `changes` job, `scripts/ci/ios-changes.sh`, finds its inputs changed; pushes to `main` and pull requests labelled `full-ci` or `land` set `IOS_FULL=true` and run both), `release.yml` `checks-macos` (runs on free `ubuntu-24.04` when `checks.yml` already covered `main`), `intel-launch` (Rosetta launch in parallel with notarization) |
| `blacksmith-6vcpu-macos-26` | `release.yml` `gpui-smoke` and `gpui-update-smoke` (an unlocked desktop session for Accessibility and ScreenCaptureKit; Blacksmith's `macos-27` image boots with `CGSSessionScreenIsLocked=1`) |

The GPUI Linux jobs moved back to Blacksmith for pull request wall-clock time (#8732). On `ubuntu-24.04` the two
`GPUI Linux (x64)` shards each compiled every test binary (6m 47s apiece) and `GPUI lint (Linux)` took 10.3 minutes
with no cache hit, because GitHub's cache budget was full and read-only. One 16-vCPU job now compiles the tests once
and runs them under nextest, Clippy runs on 8 vCPU, both link with mold (`use_mold` in `rust-env`, which installs it
with the dev packages), and their caches live in Blacksmith's cache instead of GitHub's. `linux.yml` links through
`cargo-zigbuild`'s zig, so it keeps lld.

`linux.yml` and `windows.yml` build the release x64 app, package it and smoke test it on `main`, on a release, on a pull
request labelled `full-ci`, and on a ready-for-review pull request whose diff touches a packaging, platform, engine or dependency path
(each `identity` job's `BUILD` list: the platform's `scripts/`, its workflow, `engine/`, `crates/ardia-engine`,
`crates/ardia-app-host`, its `gpui_` backend, any `crates/**/*linux*` or `*windows*` file, `Cargo.lock`,
`rust-toolchain.toml`, `version.env` and the helpers those builds run). The installers and the multi-distro install
tests also need a `FULL` path: the platform's `scripts/`, its workflow or `engine/`. `Linux GPUI (arm64)` and `Windows GPUI (arm64)` build on
`main`, releases, and pull requests labelled `full-ci` (and `Linux GPUI (arm64)` when `packages/ardiacore/prebuilt-engines-linux-arm64.tsv` changes), and skip regular pull
requests. Any other pull request (or draft pull request without `full-ci` or `land`) runs `Linux GPUI (x64)`, `Windows GPUI (x64)` and `Windows GPUI (arm64)` on `ubuntu-24.04` as one notice step, so the
check names stay and pass while `GPUI lint`, `GPUI Linux` and `GPUI lint (Windows)` build and test what it changed.

`GPUI macOS (native)` stays on 12 vCPU because its Rust build doesn't scale down: on 6 vCPU its median run took
8.4 minutes instead of 3.5, which is 168 billed minute units instead of 140. The bundle is mostly packaging, so 6 vCPU
cuts it from 108 units to 60 for 0.3 minutes more (medians of 8 runs each, December 2026, #8593).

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
- The Android job runs Gradle with `--build-cache`. Successful pushes to `main` save Gradle caches and the wrapper
  once per build file hash per UTC day. Pull requests prefer the newest matching main cache after their own.
- Robolectric downloads its `android-all-instrumented` jars at test time, and `repo1.maven.org` answers GitHub-hosted
  runners' shared IPs with HTTP 429. So the Android job points it at Google's Maven Central mirror
  (`JAVA_TOOL_OPTIONS=-Drobolectric.dependency.repo.url=...`; Gradle doesn't pass `-D` to the forked test JVMs, but
  they inherit the environment) and caches `~/.m2/repository/org/robolectric` under `robolectric-android-all-<build
  files hash>`, restoring the newest one when the hash changes. Only pushes to `main` save it.
- `core-rs` keeps its Cargo registry and `target` in the Actions cache, keyed by the toolchain and lockfiles.
- The GPUI jobs keep their Cargo registry and `target` through `.github/actions/rust-env` and `rust-cache-save`, keyed
  `<prefix>-rust-<toolchain>-{main-<lockfiles hash>-<UTC day or commit> | pr-<N>-<lockfiles hash>}`. A run restores
  main's cache of its own lockfile first and then main's newest cache of the same toolchain (`<prefix>-rust-<toolchain>-main-`,
  never a pull request's), so a `Cargo.lock` bump rebuilds only the crates it changed. `rust-env` picks the save policy
  from `RUNNER_ENVIRONMENT`. Blacksmith runners (Linux, macOS and Windows x64) don't report `github-hosted`, so they save on every
  `main` push (keyed by commit) and on pull requests that change the lockfile. Blacksmith's Linux and Windows runners keep those in
  Blacksmith's own cache, and its macOS runners keep them in GitHub's repository cache (30 GB since December 2026).
  GitHub-hosted runners (`windows-11-arm`, `core-rs`) share that cache, so there pull requests only restore, and `main` saves one cache per UTC day and
  lockfile (keyed by day, so concurrent `main` runs race for one entry and the loser skips). The Windows GPUI
  tests compile once in `GPUI Windows (x64) build` on `blacksmith-8vcpu-windows-2025`, which alone restores and saves that cache; its shards unpack the build's archive on free `windows-latest`. The `Caches` workflow keeps only `main`'s newest copy of each, one prefix per architecture
  (`--main-only` and `--newest-only` in `caches.yml`, checked by `scripts/ci/prune-caches.test.mjs`), and deletes the
  GPUI Linux prefixes outright (`--drop-prefix`), since only Blacksmith saves those now. A full GitHub cache budget turns
  every save read-only ("Cache reservation failed: You have reached your configured budget"), which is why the
  `rust-toolchain-v1-Windows-X64` entry never saved; the Linux caches leaving it is what frees that room. The job log's
  `Cargo cache:` line says what was restored and why the run saves or not.
- `scripts/agent/run` on CI restores the Cargo cache the GPUI workflow saved on `main` for the same runner. On
  `ubuntu-24.04` the GPUI Linux job's cache now lives in Blacksmith's cache, out of its reach, so that run builds from
  scratch like it already relinked everything (the GPUI job's linker flag is part of every crate's fingerprint). The
  Mac one is keyed by Xcode build, and the GPUI macOS job runs Xcode 27 on Blacksmith, so a `macos-26` run builds from scratch.

## Cost

GitHub's standard runners are free for this public repository. Blacksmith bills the allowlisted jobs by the minute at
half GitHub's paid rate; larger machines use minutes in proportion to their vCPUs, and one 6-vCPU macOS minute counts
as 20. Usage is on the Blacksmith dashboard (app.blacksmith.sh).

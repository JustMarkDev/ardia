# CI Optimization Reference

## Runner pricing & specs

Blacksmith bills per started minute (`ceil(seconds / 60)`), with a 3,000 base-unit/month free tier (`$12/mo`; 1 base unit = 2-vCPU Linux x64 = `$0.004/min`).

| Runner label | Tier | Rate ($/min) | Base units/min | Notes |
| --- | --- | ---: | ---: | --- |
| `ubuntu-24.04` | GitHub free (4 vCPU, 16 GB) | `$0.000` | 0 | Default for all non-allowlisted Linux jobs & every vouch gate |
| `ubuntu-24.04-arm` | GitHub free (4 vCPU, 16 GB) | `$0.000` | 0 | Lightweight native ARM64 checks |
| `windows-latest` | GitHub free (4 vCPU, 16 GB) | `$0.000` | 0 | GPUI Windows test shards, `core-rs`, Defender active |
| `windows-11-arm` | GitHub free (4 vCPU, 16 GB) | `$0.000` | 0 | Native Windows ARM64 installer verification |
| `macos-26` | GitHub free (M1, 3 vCPU, 7 GB) | `$0.000` | 0 | `core-rs`, `gpui.yml` `macos-lint`, `release.yml` signing/appcast/smoke, `ios-release.yml` upload, `agent-check` (5 concurrent org macOS limit) |
| `blacksmith-2vcpu-ubuntu-2404` | Paid Linux x64 (2 vCPU) | `$0.004` | 1 | `engine-ci.yml` `keepalive` sticky-disk mount |
| `blacksmith-4vcpu-ubuntu-2404` | Paid Linux x64 (4 vCPU) | `$0.008` | 2 | `GPUI lint (Linux)` and `GPUI lint (Windows)` (`cargo-xwin`) with sticky disks |
| `blacksmith-8vcpu-ubuntu-2404` | Paid Linux x64 (8 vCPU) | `$0.016` | 4 | `GPUI Linux (x64) build`, unversioned `Linux GPUI (x64)` `ci-package` |
| `blacksmith-16vcpu-ubuntu-2404` | Paid Linux x64 (16 vCPU) | `$0.032` | 8 | Versioned `Linux GPUI (x64)` releases, Android release |
| `blacksmith-32vcpu-ubuntu-2404` | Paid Linux x64 (32 vCPU) | `$0.064` | 16 | Chromium `engine-ci.yml` / `engine-seed-tree.yml` / `engine-pgo.yml` / `engine-series-base.yml` |
| `blacksmith-16vcpu-ubuntu-2404-arm` | Paid Linux arm64 (16 vCPU) | `$0.020` | 5 | `Linux GPUI (arm64)` |
| `blacksmith-32vcpu-ubuntu-2404-arm` | Paid Linux arm64 (32 vCPU) | `$0.040` | 10 | Available if ARM64 compile becomes CPU-bound |
| `blacksmith-8vcpu-windows-2025` | Paid Windows x64 (8 vCPU) | `$0.032` | 8 | `GPUI Windows (x64) build`, `Windows GPUI (x64)` & `arm64-build` |
| `blacksmith-16vcpu-windows-2025` | Paid Windows x64 (16 vCPU) | `$0.064` | 16 | Use only when Rust compile dominates >70% of job wall time |
| `blacksmith-6vcpu-macos-27` | Paid macOS 27 (6 vCPU) | `$0.080` | 20 | `GPUI macOS (native)` & `bundle`, `engine-ci.yml` `main-mac`, iOS release, mobile XCFramework, `release.yml` `intel-launch` |
| `blacksmith-12vcpu-macos-27` | Paid macOS 27 (12 vCPU) | `$0.160` | 40 | Release builds, Engine CI macOS (`pr-mac`, `engine-pgo.yml`, `engine-seed-mac.yml`, `engine-series-base.yml`) |

Blacksmith also supports `;scheduling=flex` (40% discount, up to 24h queue) for non-urgent background jobs only.

## Workflow-to-test map

Whenever you modify a workflow or CI script, run and update the matching tests:

| Area modified | Tests to run & keep aligned |
| --- | --- |
| Any runner label (`runs-on`) | `scripts/ci/runners.test.mjs`, `scripts/ci/workflow-paths.test.mjs`, `.agents/guides/ci-runners.md`, `.agents/guides/testing.md` |
| `.github/workflows/gpui.yml`, `scripts/ci/gpui-plan.py`, `scripts/ci/gpui-tests.py` | `scripts/ci/gpui-tests.test.py`, `scripts/ci/workflow-paths.test.mjs` |
| `.github/workflows/linux.yml`, `.github/workflows/windows.yml` | `scripts/ci/workflow-paths.test.mjs`, `scripts/ci/gpui-tests.test.py` |
| `.github/workflows/mobile-core.yml`, `.github/workflows/checks.yml`, `.github/workflows/rust.yml` | `scripts/ci/workflow-paths.test.mjs`, `scripts/ci/runners.test.mjs` |
| `.github/actions/rust-env/**`, `scripts/ci/metal-toolchain.sh` | `scripts/ci/metal-toolchain.test.mjs`, `scripts/ci/cache-trust.test.mjs` |
| `.github/workflows/caches.yml` or any `actions/cache/save` | `scripts/ci/prune-caches.test.mjs`, `scripts/ci/cache-trust.test.mjs` |
| `.github/workflows/land.yml` or privileged workflows | `.github/land/gate.test.cjs` |
| Any modified file | `apps/browser/src/conventions.test.mjs` |

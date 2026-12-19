---
name: optimize-ci
description: Measure Ardia's GitHub Actions latency, cache health, and Blacksmith spend from live run data, identify the highest-ROI speed and cost levers, and land verified CI optimizations. Use whenever asked to speed up CI, cut CI or Blacksmith costs, estimate CI spend, investigate slow or regressed workflows, fix cache eviction, or audit runner sizing.
---

# Optimize Ardia CI

Measure first from live GitHub Actions data, target the largest dollar and critical-path bottlenecks, and land verified changes without weakening security, vouch gates, cache trust, or test coverage.

## Step 1: Measure live usage, cost, and bottlenecks

Run the audit script before reading or editing workflows:

```bash
python3 .agents/skills/optimize-ci/scripts/audit.py
```

Key modes:
- Default: exact 7-day UTC run counts across all paid workflows including `engine-seed.yml` (avoids GitHub's 2,500 `total_count` cap), all job attempts (`filter=all`, paginated), PR vs `main` per-run Blacksmith cost and median duration, cancelled-run waste, and GitHub's 30 GB repository cache usage (pruned to at most 7.5 GB by `.github/workflows/caches.yml`, with room for the largest observed save under the free 10 GB tier). Pass `--exclude-branch-prefix ci/` to exclude CI-workflow branches from both volume and sampled cost.
- Step drilldown for an exact PR commit, run ID, or recent runs:
  ```bash
  python3 .agents/skills/optimize-ci/scripts/audit.py --steps gpui.yml --sha "$(git rev-parse HEAD)"
  python3 .agents/skills/optimize-ci/scripts/audit.py --steps gpui.yml --event push --limit 1
  python3 .agents/skills/optimize-ci/scripts/audit.py --run-id <run-id>
  ```
- Cache budget only: `python3 .agents/skills/optimize-ci/scripts/audit.py --caches`
- Machine-readable JSON for charts: `python3 .agents/skills/optimize-ci/scripts/audit.py --json`

When reporting spend or before/after projections to the user, render a visual comparison chart (`html_preview` then `html_render`). Keep cost models strictly non-overlapping (multiply independent reductions per job rather than summing overlapping savings).

## Step 2: Diagnose the highest-ROI levers

Work top-down from the audit's Pareto table:

### Cost levers (Blacksmith spend)
1. **Free-runner offload**: Move unpack/test-only, verification, and light jobs onto free GitHub runners (`ubuntu-24.04`, `windows-latest`, `windows-11-arm`, `macos-26`). Example: compile Windows GPUI tests once on Blacksmith, then unpack and execute shards on free `windows-latest` via an NTFS junction at the build root.
2. **Coalesce `main` pushes**: Use `cancel-in-progress: ${{ github.event_name == 'pull_request' }}` on paid workflows. Stale PR pushes still cancel immediately, while active `main` runs finish saving caches and intermediate queued bursts drop at `$0`.
3. **Draft PR gating**: Skip heavy paid platform/packaging builds on draft PRs (trigger on `ready_for_review`; allow `full-ci` and `land` overrides) while keeping fast lint and Linux portable tests running for immediate feedback.
4. **Eliminate duplicate cross-OS coverage**: Never re-run portable test suites on expensive macOS (`$0.16/min`) when Linux already runs them in the same workflow and the coverage aggregator verifies the union (`macos_passed | linux_passed`).
5. **Scope triggers and architectures**:
   - Exclude test-only paths (`*/tests/*`) from app bundle/packaging triggers.
   - Exclude mobile-only crates (`crates/ardia-mobile*`, `crates/ardia-uniffi-bindgen`) from desktop GPUI plans.
   - Gate `arm64` packaging builds to `main`, releases, `full-ci`, and `arm64`-specific path edits.
6. **Right-size Blacksmith runners**: Match vCPU tier to actual parallelism. I/O-bound packaging, lint, and short builds rarely scale past 8–16 vCPU. Always check **billed-minute units** (`ceil(seconds / 60) * rate`), not just hourly rate—for example, `GPUI macOS (native)` Rust builds slow down more than 2x from 12→6 vCPU and cost more on 6 vCPU.
7. **Cache budget hygiene**: GitHub's repository cache (30 GB limit; pruned to at most 7.5 GB by `.github/workflows/caches.yml`, with room for the largest observed save under the free 10 GB tier) turns read-only when full, causing cold builds across all GitHub-hosted jobs. Keep Blacksmith Linux/Windows cache prefixes dropped from GitHub (`--drop-prefix` in `.github/workflows/caches.yml`) and save large Gradle/SDK caches only on `main`.

### Latency levers (wall-clock speed)
1. **Overlap serial setup**: Start independent downloads (`scripts/ci/metal-toolchain.sh`, `brew install`, `sdkmanager`, `rustup`, `docker pull`) in the background before `actions/cache/restore` and join before first use.
2. **Parallelize independent verification**: Run smoke tests, distro install tests (`deb`, `rpm`, `flatpak`, `flathub-lint`), and DMG packaging/notarization concurrently instead of serially.
3. **Shard long free-runner suites**: Split multi-minute CPU-bound suites across free `ubuntu-24.04` or `windows-latest` runners (`--shard i/N`) with a verification aggregator.
4. **Windows Defender exclusions**: Run `Add-MpPreference` before `actions/checkout` on GitHub-hosted `windows-latest` runners (Blacksmith Windows 2025 images do not ship Defender).
5. **Check cache hit lines**: Inspect `Cargo cache: restored ...` and `Cache not found` in logs. Cold hits usually mean aborted `main` saves, mismatched lockfile/Xcode keys, or a full GitHub repository cache.

## Step 3: Enforce repo invariants

Every CI change must preserve these guarantees:
- **Vouch gates stay on free `ubuntu-24.04`**: Never move a `vouch.gate` job off `ubuntu-24.04` or run paid jobs before vouch passes.
- **Cache trust**: Untrusted `pull_request` runs never write a cache key restored by `main` or another PR (`scripts/ci/cache-trust.test.mjs`).
- **Runner allowlist & docs**: Any Blacksmith runner label change must update `BLACKSMITH_ALLOWED` in `scripts/ci/runners.test.mjs`, `.agents/guides/ci-runners.md`, and `.agents/guides/testing.md`.
- **Zero comments in code/YAML**: Never add `#`, `//`, `/* */`, or `<!-- -->` comments (`apps/browser/src/conventions.test.mjs`).
- **`dorny/paths-filter` trap**: Defaults to `predicate-quantifier: some` (ORs patterns). Never mix positive and `!negated` globs in the same filter list; list explicit positive subpaths.
- **Bash `errexit` trap**: Calling a function under `fn || rc=$?` disables `set -e` inside `fn`. Guard intermediate commands inside such helpers with `|| return 1`.
- **Do not break release carry-over**: Keep `release.yml` preflight's `paths: &gpui` anchor intact and preserve `cancel-in-progress: false` on `release.yml` and `engine-ci.yml`.

## Step 4: Verify locally and land

1. File a GitHub issue first (`gh issue create -R ardia-browser/ardia ...`) and branch from `origin/main`.
2. Run verification before pushing (use `scripts/agent/worktree-setup "$PWD"` if the worktree lacks `node_modules`). The GPUI Python suite builds temporary crates with Cargo even outside CI. When local Cargo is prohibited, run that suite on an allowed build host or leave it to CI. The Node and actionlint checks run independently.
   ```bash
   scripts/agent/run --check -- python3 -IB scripts/ci/gpui-tests.test.py
   node --test \
     apps/browser/src/conventions.test.mjs \
     scripts/ci/runners.test.mjs \
     scripts/ci/cache-trust.test.mjs \
     scripts/ci/workflow-paths.test.mjs \
     scripts/ci/metal-toolchain.test.mjs \
     scripts/ci/prune-caches.test.mjs \
     .github/land/gate.test.cjs
   actionlint -ignore 'runner-label' .github/workflows/*.yml
   ```
3. Push with an explicit refspec (`git push -u origin HEAD:refs/heads/<branch>`) and open a PR with `Closes #<issue>` and no attribution lines.
4. Measure the live PR run's step timings with `audit.py --steps <workflow.yml> --sha "$(git rev-parse HEAD)"` (or `--run-id <id>`) to confirm expected latency and cache hits before merging.
5. Address CodeRabbit comments in one batched push, add `land` (plus `greptile-waived` if Greptile OSS credits are neutral) once all checks pass, and squash-merge when `Land gate` turns green.

## Reference

- Runner pricing, free runner specs, and workflow-to-test map: [reference.md](reference.md)
- Repo runner policy guide: `.agents/guides/ci-runners.md`

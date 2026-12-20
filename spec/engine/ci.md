# Engine CI

A change to what an engine is built from builds that engine incrementally on Blacksmith in minutes instead of a
2.5–5 hour local build. PR builds produce an engine that vouched contributors and maintainers can download. On `main`,
the same jobs publish the prebuilt engine, so neither releases nor updates wait on one person's Mac.

| Platform | Runner | Where the built tree lives between runs |
|---|---|---|
| Linux x64 | `blacksmith-32vcpu-ubuntu-2404` | Blacksmith sticky disk `engine-tree-linux-x64-<generation>` at `/home/runner/cb` |
| Windows x64 (cross-built) | `blacksmith-32vcpu-ubuntu-2404` | sticky disk `engine-tree-win-x64-<generation>` |
| macOS arm64 | `blacksmith-12vcpu-macos-27` (`pr-mac`, seed), `blacksmith-6vcpu-macos-27` (`main-mac`) | Actions artifacts `engine-mac-<generation>-<xcode build>-<sdk>-*` (macOS runners have no sticky disks, and their Actions cache is GitHub's own 10 GB one, too small for a Mac tree) |
| Windows arm64 | `blacksmith-6vcpu-macos-27` (`main-mac`, `blacksmith-12vcpu-macos-27` for seed; an arm64 host builds V8's arm64 snapshot natively) | Actions artifacts `engine-win-arm64-<generation>-<xcode build>-<sdk>-*` |
| Linux arm64 (cross-built, main only) | `blacksmith-32vcpu-ubuntu-2404` (Chromium's Debian arm64 sysroot, which `.gclient`'s `target_cpu` fetches; V8's `clang_x64_v8_arm64` snapshot toolchain) | sticky disk `engine-tree-linux-arm64-<generation>` |
| macOS x64 (cross-built, main only) | `blacksmith-6vcpu-macos-27` (`main-mac`, `blacksmith-12vcpu-macos-27` for seed; V8's `clang_arm64_v8_x64` snapshot toolchain) | Actions artifacts `engine-mac-x64-<generation>-<xcode build>-<sdk>-*` |

Pull requests build only Linux x64, Windows x64 and macOS arm64 (`plan.py`'s `PR_PLATFORMS`); Windows arm64, Linux
arm64 and macOS x64 build and publish on main.

Each platform's **generation** is the Chromium version plus a digest of everything its seed reads that a build doesn't
sync again (`scripts/engine/ci/plan.py --generation-only --only <platform>`): both `helium-pins.ini` files, step 1, step
3 with the resources it copies, and on Windows its own step 1, toolchain, step 3 and resource list. A change to any of
them starts a new, cold tree for the platforms it touches: a pull request leaves those platforms out with a notice
(build them locally), and main fails on them with "reseed it" until **Engine seed** has run for each. An unused
sticky disk is evicted after 7 days. Mac artifacts expire by themselves: base parts after 90 days, the rest after 30.
A generation that outlives its base needs a reseed.

## How a build stays incremental

siso decides what to rebuild from file mtimes. Everything here exists to change an mtime only when bytes change:

- **The tree.** On Linux and Windows, the sticky disk is the same ext4 image every run: same path, same mtimes, same
  siso state. On the Mac, `mac_tree.sh` saves the tree as nanosecond-mtime pax tars:
  - a base, split into up to six 3 GiB artifacts;
  - an overlay of what differs from the base;
  - `out/`;
  - a listing of every entry.

  Restore streams ranged ZIP downloads into the parts and checks every SHA-256 before unpacking the tars. New
  indexes sign the ordered list of base piece hashes so workers can verify the pieces independently. Older indexes
  still require SHA-256 over the concatenated base. Main records the piece hashes during that check and signs them
  for its next pack. Restore rebuilds the tree into an empty root, removes what was deleted since the base, and
  fails unless the result is exactly the saved listing.
  - The index naming the parts carries an HMAC keyed by the main-only secret. Main and the seed refuse an index they
    didn't sign, whether or not the cache backend scopes entries by branch.
  - Each part's key is looked up before its index is saved.
  - Seed checkpoints use their own `-seed-index-` prefix, so main never builds on an unfinished seed.
  - The signed index covers a compact record of siso file and symlink mtimes. `mtime_rescue.py` skips export only
    when the output path and state digest match and every present entry has its recorded mtime. Otherwise it
    exports the state, checks changed entries by content and restores mtimes or patches records for read-only files.
- **The series.**
  - `sync_tree.py` (macOS and Linux) materializes the whole series from the series base in a scratch dir. It writes into
    the tree only paths whose type, mode, link target or bytes differ, then runs `series.py check`.
  - It reads the series with `series_inventory.py`, which loads `series.py` as a module. A `series.py files --json`
    would have moved every platform's engine key, because `series.py` is a key input.
  - `sync_tree_win.py` runs `series_win.py rewind` and `04-series.sh`, then puts the old mtime back on every file that
    came out byte for byte the same.
- **The build.**
  - `tree.sh build` runs `gn gen` every time: unchanged inputs leave every command line alone.
  - It then runs the builders' own step scripts under the chromium lock.
  - It stops siso with SIGINT at its budget, never a kill.

## A branch keeps its own work

A pull request (or a maintainer's dispatch of Engine CI from any branch other than `main`) builds on main's sealed tree
mounted read-only, and keeps what it built as an overlay of its own (`overlay.py`): every entry that differs from main's
seal manifest, as a nanosecond-mtime pax tar, saved to the Actions cache as
`engine-overlay-<pr-n|ref-branch>-<platform>-<generation>-<run>` on every outcome but a hard kill, a failed build
included. Its next run applies the overlay only when it's the same branch's and main's tree still carries the seal it was
saved on, so a fix to a failed build rebuilds only what the fix changed and what never finished. A branch never applies
another branch's overlay, and after main moves the branch starts again from main's newer tree. The full design is #5081.

## Who can build, store and download

- **PR builds.** Only pull requests into `main` build. A PR's engine builds when its author is on `TEAM.td`, is a
  write collaborator, or is vouched, checked denounced-first. Otherwise a maintainer comments `/engine`. That sets the `engine-ci/approved` status on that exact
  head commit, and the next push needs a new one. The gate lives in `.github/vouch/engine.cjs`, not
  `GATED_WORKFLOWS`: it runs for every PR, not only forks, and it is stricter. Engine CI's own `checks` job sits
  behind the fork-only `vouch` job, the `vouch.gate` every `pull_request` workflow has, so an unvouched fork PR runs
  nothing but the two gates.
- **PR jobs never write anything main uses.**
  - Their sticky-disk mount has `commit: "false"`, and Blacksmith's sticky-disk branch protection discards any
    non-main clone anyway.
  - Their Actions cache scope is the PR's own.
  - They hold no secrets.
  - Their engine is encrypted to `.github/engine-ci/age-recipient.txt` before it becomes a one-day Actions artifact,
    which anyone signed in can download.
- **Engine store** (`engine-store.yml`, `workflow_run`) is the trusted half. It runs main's code and identifies the PR
  by head repository id, head sha and base branch. It re-decides the policy, takes the artifact of this exact run
  attempt, checks the zip directory before parsing it, decrypts, and checks each size and SHA-256.
  - It uploads to the private `ardia-browser/engines` repo as assets of the `pr-<n>` prerelease, under names that are
    never replaced. A retried store reuses what's already there.
  - While the PR still has that head, it adds an immutable `manifest-<platform>-<run>-<attempt>.json`. The downloader
    takes the newest one, so nothing is ever overwritten in place.
  - It writes with a GitHub App installation token limited to that one repo's contents. The App's key is only in the
    `engine-store` and `engine-access` environments, deployable from `main` only.
- **Download.** The private repo is the gate. **Engine access** syncs its read-only outside collaborators every day and
  on every change to `TEAM.td` or `VOUCHED.td`: team, vouched and write collaborators of this repo get read access.
  Denounced people are removed and their invitations withdrawn. Write grants are cut to read.
  - Revocations run first, each on its own, so one failure doesn't stop the rest.
  - `ENGINES_MAX_OUTSIDE_COLLABORATORS` caps only new invitations. Pending invitations count as seats.
  - If this repo's collaborators can't be listed, the run still revokes and adds from the lists and keeps everyone
    else's current access.
  - **Organization members** read every private repo through the organization's base permission. They are the team,
    and this sync can't take access from them: removing one from the organization is the only way.
- **Known limit: the cache backend's scoping.** `actions/cache` extracts an entry before any step can check it. The
  signed index stops main from building on a tree it didn't save. It can't stop a PR-saved entry from being unpacked
  into a main job if the backend ignored branch scope, which is why setup step 9 asks Blacksmith to confirm it.
- **Known limit.** A pull request's own workflow file runs, so an approved fork can always build and publish its own
  binary somewhere else. What this design guarantees is narrower: nothing from a pull request reaches the official
  store, main's trees or main's caches unless trusted code on `main` decides so. GitHub's "require approval for all
  external contributors" keeps unapproved forks from running at all.
- **The main tree.** Main mounts the sticky disk with commit on only when it will build. The **tripwire**
  (`tripwire.py`) keeps an HMAC over every byte of the tree, keyed by a secret only `engine-publish` holds, and binds
  it to the platform and generation.
  - A main build verifies it first. It refuses a disk anything else committed, a disk with files but no seal, and a
    seal for another platform or generation. Workers scan and hash disjoint subtrees in parallel. Format 1 JSON
    seals remain readable. The next seal writes format 2 with tab-separated rows in deterministic traversal order.
    Paths and link targets escape percent, tab and newline as `%25`, `%09` and `%0a`. The HMAC binds the format.
  - It seals again only after a build that ran to completion, whether it built or failed.
  - An interrupted main build leaves the old seal, so the next run refuses until the tree is reseeded.

## Release-eligible engines

Releases never build an engine: they fetch the prebuilt the engine table pins for their key. Only main publishes one
(Engine CI's `main-tree` and `main-mac` in the `engine-publish` environment, or `scripts/publish-engine.sh` from
`origin/main`), and only main adds table rows. Pull request engines live in the private `ardia-browser/engines` repo
as `ci-pr-<n>-<run>` and never reach the tables. The release's "The engine is release-eligible" step
(`scripts/engine/ci/release-eligible.sh`) refuses an adopted engine, a `ci-*` version, and an engine whose recorded
release isn't its table row. The full design, including the weekly clean-rebuild comparison, is #5081.

## Contributors

```
gh auth login                                        # once; accept the invitation to ardia-browser/engines
scripts/engine/fetch-ci-engine.sh --pr 1234          # this machine's platform, into ~/.cache/ardia/ci-engines
scripts/engine/fetch-ci-engine.sh --pr 1234 --install   # macOS, with the PR checked out: the next app build uses it
scripts/engine/fetch-ci-engine.sh --run 50472769997  # a branch dispatch's engine-dev-<platform> artifact (3 days)
```

No token goes anywhere but GitHub. `--install` calls `packages/ardiacore/scripts/fetch-engine.sh --adopt`, which
records the engine as `match=exact` with `version=ci-pr-<n>-<run>` (`ci-run-<run>-<attempt>` for `--run`) under this
checkout's macOS engine key.

## Maintainers

- `/engine` on a pull request approves its current head and re-runs its Engine CI run.
- **Engine seed** (dispatch from `main`, one platform at a time) builds a fresh tree in chained jobs that resume each
  other: up to 3 on Linux and Windows, which resume from the disk, and up to 4 on the Mac, which resume from the saved
  cache parts. Run it after a Chromium or Helium move or a change to another seed input, a tripwire failure (with `fresh` for Linux and Windows) or an
  interrupted main build.
- **Main publishes.** For macOS and Linux, main publishes to the `engine-<key12>` prerelease as `scripts/publish-engine.sh`
  and `scripts/linux/publish-engine.sh` do, and the `tables` job opens one pull request, with its issue, that adds the
  rows to `prebuilt-engines*.tsv`. Every macOS or Linux CPU of one key shares that release under asset names of its
  own, and each CPU has its own table: `prebuilt-engines.tsv` (`ArdiaCore-<key12>.tar.xz`, arm64),
  `prebuilt-engines-mac-x64.tsv` (`ArdiaCore-<key12>-mac-x64.tar.xz`), `prebuilt-engines-linux.tsv`
  (`ArdiaCore-<key12>-linux-x64.tar.xz`) and `prebuilt-engines-linux-arm64.tsv` (`ArdiaCore-<key12>-linux-arm64.tar.xz`).
  Windows x64 (`main-tree`) and arm64 (`main-mac`, on a Mac runner) both go to
  `windows-engine-<key12>`, and once that release holds both finished engines, `tables` rewrites
  `scripts/windows/engine/prebuilt.json` to pin them (`windows_pin.py`).
  - The CPUs of one key race to create their shared release. Whoever creates it tags the commit that built its engine
    (`--target`, never main's moving tip), and every publisher uploads only after checking the tag's commit has the same
    engine key (`engine_tag_has_key` in `scripts/lib/releases.sh`, `check_tag` in `scripts/linux/publish_engine.py`).
  - The Linux publisher checks the CPU of every ELF file it packs, `chrome_sandbox` included, not only the ones it strips.
  - That PR is opened with `GITHUB_TOKEN`, so its checks don't start by themselves: close and reopen it, or push to it.
  - Main's builds and publishing run on their own when the repository variable `ENGINE_MAIN_PUBLISH` is `true`, without
    waiting for the private engines repo, the App or the age key (which only PR engines need). `ENGINE_CI_ENABLED` turns
    them on too, so stopping main's automatic builds means neither variable is `true`; a dispatch by hand still runs.
    Only `main-tree`, `main-mac` and `tables` hold `contents: write`, each in the main-only `engine-publish`
    environment. Before writing, `publish.sh` requires the main ref and a HEAD on `origin/main`.
  - Main checks each missing table row on the free planner and again after acquiring the platform lock.
    A published prerelease qualifies when the tag commit matches the engine key, the archive and all companions
    finished uploading, and the final `<archive>.published.json` records the archive digest. The verified row goes
    straight to `tables`. An incomplete upload may still be in progress during planning, so the locked check
    decides whether to stop for inspection. Scheduled keepalive mounts still cover every live disk.
  - On a fresh publish, the macOS and Linux publishers package once. Windows uploads the ZIP from `tree.sh package`.
    The Mac framework uses xz preset 6 for releases and 1 for dry runs. `ARDIA_ENGINE_XZ_LEVEL` accepts 0 through 9.

## One-time setup

In order. The PR that added this lists the same steps. Until step 13, only Engine CI's own unit tests run on their own:
pull request builds, the store, `/engine` and the scheduled access sync wait for the repository variable `ENGINE_CI_ENABLED`,
and main's own builds and publishing run when either `ENGINE_CI_ENABLED` or `ENGINE_MAIN_PUBLISH` is `true`.

1. **Create the private repo.** Create `ardia-browser/engines` as a private repo with one commit (a README; a release
   needs a commit to tag), with Issues, Wiki, Projects and Actions off.
2. **Check seats.** Every outside collaborator on a private repo uses a paid Team seat: the vouched people who aren't
   organization members, about 22 today, at $4 each a month. Buy the seats. You can also set the repository variable
   `ENGINES_MAX_OUTSIDE_COLLABORATORS` to cap the sync.
3. **Create the GitHub App.** Create an organization-owned App, `ardia-engine-ci`, with no webhook.
   - Repository permissions: Contents read and write, Administration read and write, Metadata read.
   - Organization permissions: Members read.
   - Install it on `ardia-browser` for the `engines` repo only.
4. **Set up this repo's environments.** In this repo's Settings › Environments, create `engine-publish`, `engine-store`
   and `engine-access`. Under "Deployment branches and tags", set each to Selected branches: `main`.
5. **Add the App's ID and key.**
   - Add the repository variable `ENGINE_CI_APP_ID`, set to the App's ID.
   - Add the App's private key as the secret `ENGINE_CI_APP_KEY` in `engine-store` and `engine-access`.
6. **Add the tripwire key.** Generate it with `openssl rand -hex 32` and add it as `ENGINE_TRIPWIRE_KEY` in
   `engine-publish`.
7. **Set up the age key.**
   - Run `age-keygen -o engine-ci.age`.
   - Add the `AGE-SECRET-KEY-…` line as `ENGINE_AGE_IDENTITY` in `engine-store`.
   - Commit the `age1…` public line to `.github/engine-ci/age-recipient.txt` on `main`. PR builds fail with a clear
     message until it's there.
8. **Turn on sticky-disk branch protection.** In the Blacksmith dashboard, open the Settings page and turn on
   **Branch Protection** for sticky disks. Blacksmith's docs say only "the settings page of your Blacksmith dashboard"
   and don't name the exact toggle. With it on, only default-branch `push`, `schedule` and `workflow_dispatch` jobs
   commit a disk.
9. **Raise Blacksmith's cache limit and confirm its scoping.** Blacksmith runners keep `actions/cache` entries in
   Blacksmith's own cache, 25 GB per repo today. One Mac tree is about 17 GB, and a week of saves comes to about 40 GB
   with the repo's other caches. GitHub's own cache settings don't apply to Blacksmith runners. Ask Blacksmith support
   (support@blacksmith.sh) for two things:
   - raise ardia-browser/ardia's cache to 80 GB;
   - confirm that their cache keeps GitHub's branch scoping, so an entry a pull request run saves is never restored by
     a run on `main`.
10. **Require approval for outside contributors.** In this repo's Settings › Actions › General › "Approval for running
    fork pull request workflows from contributors", choose "Require approval for all external contributors".
11. **Run Engine access.** Run it with `dry_run`, read its summary, then run it again without.
12. **Seed the trees.** Run **Engine seed** once each for `linux-x64`, `win-x64`, `mac-arm64`, `win-arm64`,
    `linux-arm64` and `mac-x64`. Until a platform's seed finishes, main's leg for it fails with "a maintainer runs the
    Engine seed workflow" (or "reseed it") while the other platforms still publish.
13. **Switch it on.** Set the repository variable `ENGINE_CI_ENABLED` to `true`. Pull request and main builds, the
    store, `/engine` and the daily access sync start from then on; delete the variable to stop them all again.
14. **Prove it.** Open a pull request that changes one patch, and check its step count and download.

## Cost

| Item | Cost |
|---|---|
| A PR build | about $1–1.6 on Linux or Windows (32 vCPU at $0.064/min) and $4–6.4 on the Mac (12 vCPU at $0.16/min) |
| A main build | about $1.3–2.2 on Linux or Windows, $5.6–7.2 on the Mac |
| Sticky disks | about 110 GB at $0.50/GB-month, about $55 a month |
| Seats | about $88 a month |
| Blacksmith cache above 25 GB | ask Blacksmith; free up to 25 GB |
| A seed | about $12–15 per Linux or Windows tree and $40–48 for the Mac, at every Chromium or Helium move or seed-input change |

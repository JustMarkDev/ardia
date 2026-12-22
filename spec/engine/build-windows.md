# Building the engine for Windows

The Windows engine is the same tree as the Mac's (`spec/engine/build.md`): **Chromium 159.0.8154.112**, **Helium**
0.23.4 (helium-chromium) with **helium-windows** 0.23.4.1 in place of helium-macos, then our patch series. Both CPUs
build, seed and publish on Blacksmith Engine CI ([engine-ci.md](ci.md)): **x64** is cross-built on the Linux runner
([On a Linux host](#on-a-linux-host)), Chromium's supported host for Windows cross builds (`docs/win_cross.md` in the
tree), and **ARM64** on the arm64 macOS runner, because x86_64 hosts build V8's `mksnapshot` under the arm64 simulator
and its snapshots crash. No build machine of our own holds a Windows tree.

The scripts are in `scripts/windows/engine/`, not next to the Mac ones: nothing for Windows may live under `engine/`,
because `engine/engine-key.sh` hashes what is under `engine/` into the keys the Mac and Linux prebuilt engines are
fetched under, so a new file there would make Mac or Linux builds miss their prebuilt engine. Windows-only patches go in
`scripts/windows/engine/patches/` and their order in `scripts/windows/engine/series-win`. The scripts source the Mac's
`engine/patches/build/env.sh` through their own `env.sh` and call its `step-guard.sh`, `gn_defines.sh`,
`03-helium.py` and `game-resource.sh`; they change nothing the Mac scripts do. Everything lives in the tree
`AC_CHROMIUM_BUILD` names (Engine CI sets it in `scripts/engine/ci/tree.sh`; the scripts fall back to
`~/chromium-build-win`).

The Windows engine has its own key, `engine/engine-key.sh --platform win` (`windows` too), beside the Mac's and Linux's,
which it leaves as they were. It hashes what `scripts/windows/engine/key-inputs.json` declares this build reads: the
patches it applies, in order (the lines of `engine/patches/series` for every platform or naming `win`, then
`series-win`'s own; a commit from before platform sets, whose `key-inputs.json` still tags `mac` and whose `series-win`
skips and takes, is keyed as it was then), `engine/chromium/src`, `engine/patches/build` and `series.py`, the ArdiaCore headers and launch
switches it copies, the offline game, `scripts/windows/engine` (less `check_inputs.py` and its `accepted-*.txt`,
`syntax_check.py`, `*_test.py` and `prebuilt.json`, which no build step reads), the app's `EngineApi.h` and the files
the resource lists brand with, less what `engine/engine-key.test-paths` lists for every key. A Linux-only line, the Linux
layer or the rest of `engine/ardiacore` leaves it alone. The resource lists themselves are required and can't be
excluded. `check_inputs.py` proves the declaration covers the build by watching it. Under an audit hook that records
every repository file opened, folder listed and path handed to a subprocess, in a scratch tree it removes afterwards,
it runs `series_win.py apply` against an empty tree with the patching stubbed out, the offline game's packer
(`inline.py`), and `03-helium.py`'s resources stage with icon making and copying stubbed out. That stage names the
resource lists the branding reads, and `key-inputs.json` must list each one. It also follows each build step (`0?-*`,
`toolchain.sh`, `debuggers.sh`) through the scripts it sources and runs, named through `$AC_MAC_BUILD_DIR`,
`$AC_WIN_BUILD_DIR`, `$AC_REPO`, the script's own folder, or a variable the script sets to a repository folder with
`cd … && pwd`; other variables there point into the Chromium build tree. It fails on any path the key doesn't hash,
judged by `engine-key.py`'s own plan. `engine-key.sh` reads the declaration of the commit it keys as data and runs nothing from
that commit, so a later declaration never moves an older commit's key. A commit without `key-inputs.json` is read with
the first declaration, frozen in `engine/engine-key.win-v1.json`. That keys main from `991f98e9e`, the first commit
with `scripts/windows/engine`, on; older commits, and side-branch commits such as `5ecc45e58` from before the app's
`EngineApi.h`, have no Windows key. An input that is a symlink has no key either, since the build copies what it
points at. The key covers the toolchain's recipe (`toolchain.sh`, `env.sh`), not the
toolchain itself: the Visual Studio tools and Windows SDK it downloads from Microsoft can change under the same
recipe, so two builds under one key can still differ in the compiler they used. `prebuilt.json` pins it as `key` beside `source`, the commit the engine was built
from (the release source archive still follows `source`); `prebuilt_test.py` checks that `key` is the Windows key of
`source` as keyed with this checkout's `engine/engine-key.test-paths` and `source`'s own `key-inputs.json`, and that
`source` is the one pinned where HEAD meets the base branch, in HEAD's parents and, on a push, at the commit the push
replaced, or a commit after them, so a stale or mis-merged pull request that moves the pin back fails. On a push the
check runs after the branch has moved, so it reports a rollback rather than preventing it, and only from a run that
completes: a later push cancels an earlier push's run, and compares only against its own `before` commit. A pin whose
`key` is HEAD's own Windows key passes either way, as `commit-tables.sh` pins a reused release by that rule. A new
engine release sets both: `source` to the commit built and `key` to `engine/engine-key.sh --platform win <source>`. A
new test path moves `key` and keeps the release; a change to `key-inputs.json` moves HEAD's key but never the pin's,
since that file is itself a Windows input. HEAD's key differing from the pinned one means the prebuilt is older than
this tree's Windows inputs. The key `prebuilt_test.py` expects is `source`'s tree with this checkout's test paths put
in, keyed as a tree. The subshell drops its scratch index on exit, so the shell it runs in keeps its own index:

```sh
(
  export GIT_INDEX_FILE=$(mktemp -u)
  trap 'rm -f "$GIT_INDEX_FILE"' EXIT
  git read-tree <source>
  git update-index --add --cacheinfo 100644,$(git hash-object -w engine/engine-key.test-paths),engine/engine-key.test-paths
  engine/engine-key.sh --platform win "$(git write-tree)"
)
```

**State on 2026-11-10/11 (MacBook Pro, M5 Pro, 24 GB).** Proven: the toolchain zip is accepted by the cross build,
Helium and our series apply, `gn gen` passes, and `base_unittests.exe` and `chrome` link. `chrome.exe` (3.1 MB) and
`chrome.dll` (332 MB) are PE32+ x86-64; the output has 525 runtime files (472 MB of `.exe` and `.dll`), and
`helium-check-build.py`, run against `chrome.dll` and the paks, finds no Helium uBlock Origin, onboarding page, non-free
search data or Helium hosts (703,485 resources in 232 paks; 8 still say "Helium"). It runs: the app is hosted in it on
x64 and ARM64 (`scripts/windows/windows.md`, The engine in the app), and CI launches both from the published packages. The exe's product
name is "Chromium", as the Mac framework's is (`chromium-branding.patch`). Not built yet: the official configuration (below). The Windows side of
ArdiaCore is `//ardia/win` (`scripts/windows/engine/src/ardia/win`), not the Mac's `engine/ardiacore`. Packaged: `ardia-chromium-win-x64.zip` ([Packaging](#packaging)). ARM64 (for Windows on
ARM, where x64 runs emulated): `gn gen` passes and `chrome` was at 51,230 of 54,203 steps with no failures when the 2026-11-11 run ended at
02:37 IST, left running with its packaging queued behind it ([ARM64](#arm64)).

## Steps

Run them in the order 1, toolchain, 1 again (its hooks), 3, 4, 2, 5, 6. Run each with stdin closed (`< /dev/null`): gclient and CIPD can wait on a prompt otherwise. Each needs `--apply` and the chromium lock
(on Linux `flock $AC_LOCK_ROOT/ac-chromium.lockf <step> --apply`, on a Mac `lockf -k …`). Step 3 needs the pinned
Helium checkouts in `$AC_CHROMIUM_BUILD/helium` and `$AC_CHROMIUM_BUILD/helium-windows` ([On a Linux host](#on-a-linux-host)).
The times below are the first Mac build's; the Linux VM's are in its section.

| Step | Script | What it does | Time (M5 Pro, 2026-11-10) |
|---|---|---|---|
| 1 | `01-sync.sh` | Clones and bootstraps depot_tools if missing, writes `.gclient` with `target_os = ['win']` and `target_os_only = True` (else gclient adds the host, `mac`, and fetches the Mac target's deps too), fetches Chromium's tag at depth 1, `gclient sync --no-history` of its git and GCS deps, `cipd ensure` of `cipd.ensure` (below), then the hooks. The `win_toolchain` hook fails until the toolchain exists | first run about 2 h on a mobile link that swung between 60 KB/s and 15 MB/s; 19 min for the last pass (deps on disk, CIPD and hooks) |
| toolchain | `toolchain.sh` | Downloads Visual Studio 2026's C++ tools and Windows SDK 10.0.28000 from Microsoft, packs them as `package_from_installed.py` would, writes the two variables the hooks need | download 20 min (1.6 GB), pack under a minute |
| 3 | `03-helium.py` | The Mac step 3 with helium-windows (below) | 2 min 51 s |
| 4 | `04-series.sh` | Our patches (below), `engine/chromium`, ArdiaCore's hook headers, the offline game | 6 s |
| 2 | `02-gn-args.sh` | `out/Release_GN_win_$WIN_CPU/args.gn` from `gn_defines.sh` (`WIN_CPU` `x64`, the default, or `arm64`), then `gn gen` | 7 s (38,372 targets; arm64 39,189) |
| 5 | `05-build.sh` | `autoninja` on `TARGETS` (default `base_unittests`) with `JOBS` local jobs (default 8); for `chrome`, Blink's bindings generators first at `BINDINGS_JOBS` (default 3) | `base_unittests`: 3 min (7,852 steps); `chrome`: about 2 h from the first start (90,670 steps), 35 min of it lost to swap before the job count came down; the last pass at 16 jobs compiled 31,000 steps in 52 min, and `chrome.dll` linked in about 25 s (measured on the earlier non-official build, before ThinLTO and PGO were enabled) |
| 6 | `06-package.sh` | `ardia-chromium-win-$WIN_CPU.zip` and `SHA256SUMS` in `~/ardia-windows/out` ([Packaging](#packaging)) | under a minute |

Disk: 52 GB per tree: the checkout 42 GB with its 9.5 GB out dir, `win-toolchain/` 8.4 GB (the unpacked download 4.3 GB and the zip 4.4 GB; the toolchain unpacked in the tree's depot_tools is in the checkout's share).

**CIPD packages.** `cipd.ensure` lists the 11 a build uses, at this Chromium's DEPS versions: gn, ninja, siso, the host
Python, esbuild and TypeScript (DevTools and WebUI), 7-Zip, Go for the Mac host (Dawn's Tint generates sources with
it), the D3D12 Agility SDK, WebView2 and WTL. The other ~40 a Windows checkout asks for are test data, the updater's
and enterprise companion's prebuilt binaries, screen-ai, Apache, Go for other hosts, luci tools; on a slow link they
took hours. When the Chromium version moves, take the new versions from a full `gclient sync`'s ensure file (or DEPS).

## On a Linux host

x64 Windows engines are cross-built on Engine CI's Linux runner (`/dev/fuse` available; ~62–85 GB per tree). Nothing
from Microsoft's packages leaves the build host except inside the built engine. Engine CI seeds and builds the tree
through `scripts/engine/ci/tree.sh`; by hand on a Linux host, the setup is:

```
sudo apt-get install -y msitools librsvg2-bin python3-pil git curl unzip zip patch fuse3 libfuse2t64
git clone https://github.com/ardia-browser/ardia.git ~/winengine/repo   # at the commit to build
export AC_CHROMIUM_BUILD=~/chromium-build-win AC_LOCK_ROOT=~/winengine/lock WIN_CPU=x64   # or arm64
E=~/winengine/repo/scripts/windows/engine
for repo in helium-chromium:helium helium-windows:helium-windows; do
  section=${repo%%:*} dir=$AC_CHROMIUM_BUILD/${repo##*:}
  url=$(awk -F' *= *' -v s="[$section]" '/^\[/{c=$0} c==s && $1=="url"{print $2}' $E/helium-pins.ini)
  commit=$(awk -F' *= *' -v s="[$section]" '/^\[/{c=$0} c==s && $1=="commit"{print $2}' $E/helium-pins.ini)
  git init -q $dir; git -C $dir fetch -q --depth=1 $url $commit; git -C $dir checkout -q --detach FETCH_HEAD
done
```

Then the steps in their order, each as `flock $AC_LOCK_ROOT/ac-chromium.lockf $E/<step> --apply < /dev/null`, and for
step 5 `TARGETS=chrome JOBS=16 BINDINGS_JOBS=4`. `/dev/fuse` must exist: on Linux the `win_toolchain` hook mounts the
unpacked toolchain through Chromium's `ciopfs` (case-insensitive), because the SDK's includes are written with the case
Windows ignores.

What differs from a Mac host, all in the scripts:

| Where | On Linux |
|---|---|
| `01-sync.sh` | The standard checkout: `target_os = ['win']` without `target_os_only`, so gclient adds the host and the Linux sysroots and host tools come with it, and every CIPD package DEPS lists (no `cipd.ensure`: a datacenter link takes them in minutes). After the hooks, the 30 hard-linked files of the two Debian sysroots get their own copies: the tree guard (`pathguard.py`) refuses hard links in any tree but the real `~/chromium-build` |
| `toolchain.sh` | Asks for msitools (`msiextract`) instead of running brew |
| `package_toolchain.py` | Looks files up without regard to case: msvc-wine unpacks `VC/Redist` and friends in Microsoft's mixed case, which only matched `VC/redist` on a Mac's case-insensitive disk |
| `env.sh` | `AC_TARGET_OS=mac`: since the Linux port, the shared `env.sh`, `gn_defines.sh` and `series.py` pick their target from the host, and Linux's would give Windows the Linux GN args (`enable_cdm_storage_id=false`, `enable_rlz=false`, `use_vaapi` …) and a Linux series base. `mac` is the flavor every Windows build has used; `gn_defines.sh` replaces its `target_os` and `target_cpu` |
| `03-helium.py` | Passes `--platform mac` to the shared step (one platform repo, helium-windows as `--helium-macos`), which otherwise takes helium-linux and its skips on a Linux host. Icons are made with `rsvg-convert` and Pillow (Ubuntu's ImageMagick 6 has no `magick`) |
| `02-gn-args.sh` | Reads link counts with GNU `stat` |
| `05-build.sh`, `01-sync.sh` | Raise the open-file limit `ciopfs` runs with (it inherits 1024 otherwise, and 16 compiles ran out) |
| `package_win.py` | Matches the archive config's names to the built files without regard to case |

The Windows pins (`helium-pins.ini` here) are the Windows build's own: the Mac moved to Chromium .50 and Helium 0.21.2
on 2026-11-12 while the Windows engine stayed on 0.21.1, so `03-helium.py` no longer requires the two to match. Its guard
stage still fails on a shared skip the Windows series lacks.

The toolchain made on Linux is MSVC **14.52.37025** with SDK 10.0.28000 (hash `44da279f35`, 4.58 GB in 9,901 files):
Visual Studio's channel no longer offers 14.51.36231, the Mac's. Chromium's clang-cl takes only its headers and
libraries.

Times on 2026-11-16 (xlarge VMs, `windows-engine-20261116-10` to `-13`): step 1 6 min (the whole checkout and every CIPD
package), the toolchain 2 min (download and pack), step 1 again 2 to 6 min, step 3 2 min, steps 4 and 2 under a
minute, step 5 at `JOBS=16` about 85 min for x64 (78,800 steps) and 2 h 40 min for arm64 on a VM of its own, step 6
20 s. The first pass lost 57 x64 and 37 arm64 compiles to "Too many open files": `ciopfs` had inherited a limit of
1024 open files, which `01-sync.sh` and `05-build.sh` now raise. Load stayed at 17 with 13 GB of 32 GB in use, so
`JOBS=20` would fit. Disk: about 85 GB per VM with one out dir.

**ARM64 from a Linux host is broken (2026-11-16).** The arm64 engines built on the Linux VM (`windows-engine-20261116-10`
to `-13`) crash at start on CI's `windows-11-arm` runner, while the Mac-built `-4` runs: plain `chrome.exe --headless=new
--dump-dom` of a `data:` page hangs and Crashpad writes two dumps, every one an access violation reading `<cage>+0x80808083`
at `chrome.dll+0x2013db0`, with or without the sandbox, `--jitless` or the GPU. x64 from the same VM is fine. The likely
cause is V8's snapshot: an x64 Linux host builds `mksnapshot` for arm64 under V8's simulator (`clang_x64_v8_arm64`,
`snapshot_toolchain.gni`), where an arm64 Mac builds it natively; the two `snapshot_blob.bin` differ in 9,898 bytes.
Until that is fixed, Engine CI builds the arm64 engine on the arm64 macOS runner, where `mksnapshot` runs natively, and
any new arm64 engine runs on the `windows-11-arm` runner before it is pinned.

`06-package.sh` on Linux: Chromium's archive config says `D3DCompiler_47.dll`, the build writes `d3dcompiler_47.dll`,
and `make_zip.py`'s glob only ignores case on a Mac, so `package_win.py` rewrites each plain name to the built one
first (252 files, as from a Mac).

## The toolchain

`build/vs_toolchain.py` at this Chromium wants the package Google calls `3bfcb536c8` (`TOOLCHAIN_HASH`): Visual
Studio 2026 (18) with Windows SDK **10.0.28000** (`SDK_VERSION`; `setup_toolchain.py` checks the same). Outside Google
that package isn't downloadable, so a cross build supplies its own zip: `DEPOT_TOOLS_WIN_TOOLCHAIN_BASE_URL` names a
directory holding `<hash>.zip`, and `GYP_MSVS_HASH_3bfcb536c8=<hash>` maps Chromium's package to ours. The `win_toolchain`
hook (`vs_toolchain.py update --force`, then depot_tools' `get_toolchain_if_necessary.py`) unpacks it into
`depot_tools/win_toolchain/vs_files/<hash>` and checks the hash of the unpacked files.

`toolchain.sh` makes that zip with no Windows machine:

1. [msvc-wine](https://github.com/mstorsjo/msvc-wine)'s `vsdownload.py` (pinned at `fe512cf`) reads Visual Studio's
   own channel manifest (18.11.3 tonight) and downloads the packages straight from Microsoft's servers, accepting
   Microsoft's licence: MSVC 14.51.36231 (toolset v145) for x64, x86 and arm64 with ATL and the DIA SDK, and the
   `Win11SDK_10.0.28000` package (its MSIs unpacked with `msiextract`, from Homebrew's `msitools`). `--skip-patch`
   keeps Microsoft's headers unmodified. 1.6 GB downloaded, 4.3 GB unpacked, in `win-toolchain/msvc`.
2. `package_toolchain.py` lays the files out as `package_from_installed.py` does on Windows: `VC/Tools/MSVC/<ver>`
   (`bin`, `include`, `lib`, `atlmfc`, `crt`), `VC/redist`, `DIA SDK`, `Windows Kits/10` with only 10.0.28000's
   `Include`, `Lib`, `Source` and `bin`, the `sys32`/`sys64`/`sysarm64` runtimes and the UCRT DLLs, `VS_VERSION`
   ("2026"), and the `SetEnv.*.json` files, generated by depot_tools' own `GenerateSetEnvCmd`. It names the zip for
   the hash `get_toolchain_if_necessary.py` will compute (`CalculateHash`, first 10 characters). Tonight's:
   `5692d64547.zip`, 4.43 GB in 9913 files, stored uncompressed (it never leaves the machine).
3. It writes `win-toolchain/env.sh`, which `env.sh` sources:
   `DEPOT_TOOLS_WIN_TOOLCHAIN_BASE_URL=~/chromium-build-win/win-toolchain/zips` and
   `GYP_MSVS_HASH_3bfcb536c8=5692d64547`.

**Debuggers.** The SDK inside Visual Studio's packages has no "Debugging Tools for Windows", and `vs_toolchain.py`
copies `Windows Kits/10/Debuggers/<cpu>/dbghelp.dll` into every out dir (Chrome uses it to symbolize stacks); `gn gen`
fails without it. Microsoft also ships the debugger engine as the NuGet package `Microsoft.Debugging.Platform.DbgEng`
(`DBGENG_VERSION` in `env.sh`, 20260319.1511.0; Windows SDK licence), with `dbghelp.dll` and `dbgcore.dll` for x64, x86
and arm64. `toolchain.sh` now passes it to `package_toolchain.py --debuggers-from`, so a new zip has real debuggers for
every CPU (tested: hash `c6f0639b26`).

Tonight's zip, `5692d64547`, predates that: it has the SDK's own x64 `DbgHelp.dll` (from its App Certification Kit) as
`Debuggers/x64/dbghelp.dll`, and no arm64 or x86 ones. Repacking it changes the toolchain hash, which is in every
compile command (`/winsysroot:…/vs_files/<hash>`), so it would rebuild everything. Instead, `debuggers.sh` adds the
package's arm64 and x86 DLLs to the unpacked toolchain. `gclient runhooks` notices the changed files and unpacks the
zip again, which undoes that: run `debuggers.sh` after the hooks, or move to a new zip when a full rebuild is due
anyway.

macOS's file system is case-insensitive, so the SDK's mixed-case includes resolve as on Windows; Linux needs a
`ciopfs` mount for that, a Mac doesn't.

The fallback, packaging on a GitHub Windows runner with `package_from_installed.py`, wasn't needed. If it ever is,
the zip may only leave the runner encrypted to a key whose private half stays on the build machine: Microsoft's files
must not be published, and the repo is public.

## Helium for Windows

helium-windows 0.23.4.1 (`a2c0cdd`) is Helium's Windows packaging for 0.23.4; its `helium-chromium` submodule is exactly
the 0.23.4 tag we pin (`e90dedf`). No Windows engine has been built from it yet: the prebuilt in `prebuilt.json` is still Chromium 159.0.8154.107 (its `source` pins Helium 0.23.3, and the release source archive follows it). `prebuilt.json`'s `chromium` may lag the pins like this, never lead them (`upstream-pins.mjs --check`). The weekly Upstream pins workflow reports that lag as the Windows published engine behind ([engine-build.md](build.md#tracking-upstream)). Under 0.21.1.1 (`d6806de`) the submodule sat one commit past the tag (`42da6c5`, only `devutils/set_quilt_vars`), so
the patches are the same. `helium-pins.ini` pins both. Since 0.23 the Windows patches are in helium-chromium's own
series, which every platform applies whole (as Helium does), and helium-windows' series keeps only four WinSparkle
patches and a clang backport. The Windows patches are:

- ungoogled-chromium's Windows patches: build fixes (`windows-fix-*`, `windows-disable-reorder-fix-linking`,
  `windows-compile-mini-installer`), no RLZ in the installer, no event log, no machine id, no download-warning prompt,
  and checks against `third_party/win_build_output` turned into copies (only on a Windows host: a Mac host
  copies the checked-in MIDL and message-compiler outputs anyway);
- Helium's Windows branding, versioning, setup migration, the elevation service in the installer, SwiftShader behind
  its build flag (on top of the Mac's `respect-swiftshader-buildflag`), PlayReady support;
- WinSparkle as Helium's updater, and its remote build setup.

`03-helium.py` runs the Mac's `03-helium.py` (imported, so the stages, the guard, the omitted downloads, the
substitutions and the one skip list of helium-chromium patches are the same code) with helium-windows for
helium-macos. The Windows patches the shared list skips:

| Patch | Why |
|---|---|
| `ungoogled-chromium/windows/windows-disable-encryption` | a `--disable-encryption` switch that stores cookies and passwords unencrypted |
| `helium/windows/updater/*` (5 in helium-chromium's series) | WinSparkle; the app has its own updater |
| `helium/build/rbe-win-linux-workers` | Helium's remote build setup |

and helium-windows' own series skips its four `helium/windows/updater/winsparkle-*` patches (`WINDOWS_REPO_SKIP`,
in place of helium-macos' `sparkle-sources`).

The guard also watches Windows' key storage (`os_crypt`, `DPAPI`, `app_bound`, `elevation_service`). Its reviewed hits
(`WINDOWS_GUARD_ALLOWED`): Helium's sync backends, sync client (`helium/core/sync/provider/sync-client.patch`), and private sync coordinator take an `os_crypt_async::OSCryptAsync` / `Encryptor` (no key change; in
its copied `components/sync/service/sync_client.cc` and `chrome/browser/sync/private_sync/private_sync_coordinator.{h,cc}`), the event-log
patch edits the elevation service's build, the installer bundles the elevation service, and the Mac keychain patch
(`prevent-reset-on-keychain-unavailability`, applied everywhere since 0.23) edits its Mac files inside `IS_MAC`. On
0.23.4: 45 skips guarded, 421 applied patches and 315 Helium sources checked, 35 allowlisted hits.

Resources: Helium's (its icons made with `sips`), then `ardia_resources.txt` as on the Mac, then
`ardia_resources_win.txt`: the app's `Ardia.ico` as `chrome/app/theme/chromium/win/chromium.ico`. helium-windows'
generated `.ico` files aren't made; ours replaces the app icon and Chromium's document icons stay.

On the Windows tree (2026-11-10): `pins` and `guard` pass, 356 patches applied with no fuzz, 16 skipped; the uBlock patches go in without the omitted downloads' files, as on the Mac; `namesub` changed 2168 files; 56 Helium resources, 34 Ardia ones and the Windows icon. 2 min 51 s in all.

## Our series on Windows

`04-series.sh` applies every `chromium` line of `engine/patches/series` for every platform or naming `win`, in the
series' order, then the `chromium` lines of `scripts/windows/engine/series-win` (patches in `scripts/windows/engine/patches/`),
strictly with `git apply` and else with `patch`'s fuzz. It stops at the first patch that fails (the rest show as not
reached), so a tree always carries the plan's first patches and a retry resumes in order, and writes
`~/chromium-build-win/logs/series-win.tsv`. Each patch that goes in is recorded in `.series-win-applied` beside `src`
with its place in the plan and its sha256, and a copy goes to `.series-win-applied.d`. Before patching, every
recorded patch must still sit at the same place in the plan with the same content; a tree an earlier plan patched (a
remade Windows patch, a line newly naming `win` that moves the ones after it) is refused with the first entry that parts.
`series_win.py rewind` reverses the recorded copies back to that entry, and apply goes on from there. A ledger from
before the copies (names only) is kept when it is a prefix of the plan the tree still carries, and otherwise needs
the files the series touches restored from a fresh `03-helium.py` run. `03-helium.py` doesn't touch the ledger, so
remove `.series-win-applied` and `.series-win-applied.d` beside `src` too before applying again. `series_win_test.py` covers it. Today Windows applies 109 shared lines (81 for every platform, 24 `linux,win`, 4
`mac,win`) and the 20 Windows-only patches of `series-win` ([Windows-only patches](#windows-only-patches)): 129, the
list `accepted-patches.txt` keeps.
A shared `chromium` line names the platforms it is for when it isn't for all of them: `mac`, `linux` and `win` joined by
commas (`linux,win`, `mac,win`, `mac,linux`). Windows applies a line for every platform or one naming `win`; a line
Windows has no use for names the platforms that do (`mac`, `mac,linux`), and `series-win` holds only Windows' own
patches. A `layer` line Windows would
select (untagged, `all`, or naming `win`) is refused, here and by the Windows key, until `series_win.py` runs series
layers; `engine/chromium` and `engine/ardiacore-desktop` (`linux,win`) are the exceptions, since `series_win.py` copies
them itself. The layer's `BUILD.gn` conditions are
read the same way: `is_mac`, `is_linux` and `is_win` joined by `!`, `&&`, `||` and parentheses, read token by token, so
wrapped conditions, `else if` and `else`, and comments or strings holding braces are followed as GN reads them; any
other condition, `ardia_sources` changed by anything but a list of names (`=` replaces it, `+=` adds) or inside a call's block
(a scope of its own in GN), `sources` written inside a `foreach` loop (which may run any number of times), a source spelled
with `$` or `\`, brackets that don't pair, or a line holding a Mac-only entry and anything else stops the build.
The layers:

- `engine/chromium/apply.sh` runs as is. Its `chrome/browser/ardia` (the `ac_*` C API) then builds on Windows from a
  copy `series_win.py layer` makes: the shared sources as they are (paths go through `ardia::PathFromUTF8` and
  `PathToUTF8` in `ac_engine.h`, UTF-8 on Windows and the native bytes elsewhere, then `IsAbsolute`, and the few Windows differences, a card prompt string and the Windows password
  store's partial reads, sit behind `#if BUILDFLAG(IS_WIN)` in the source), Windows stand-ins for the three POSIX-only
  files in `scripts/windows/engine/src/chrome/browser/ardia` (among them `ac_scripts_policy.cc`, whose
  `RegisterManagementPolicyProviders` registers nothing on Windows), and a build file generated from the shared one: its shared sources less `.mm` and `pip/`, and from
  its Mac block the portable files in `WINDOWS_FROM_MAC_BLOCK` (`ac_reauth.cc`). The Ardia logos it replaces are
  OS-neutral and give the Windows build its branding.
- `series_win.py layer` also copies `//ardia/win` into the tree, with `EngineApi.h` from the app and a generated table
  of the `ac_*` exports, made only from the sources Windows compiles.
- `check_inputs.py` runs those same steps without a Chromium tree, on every pull request (the "Windows engine inputs"
  workflow), and fails, naming the file and line, when the shared inputs change in a way the Windows build can't take:
  a series line it can't read (a `skip` or `take` line in `series-win` included) or a patch that isn't there, a
  BUILD.gn it can't turn into the Windows one, a source or engine call Windows would build
  that isn't there. The patches Windows applies and the layer sources it compiles are recorded in
  `accepted-patches.txt` and `accepted-layer-sources.txt`; a change to either is taken on purpose with
  `check_inputs.py --accept`. `chrome.dll` depends on it.
- `series_win.py layer` copies to `//ardia/linux` the `engine/ardiacore-linux` files `//ardia/win/BUILD.gn` and
  `linux-hooks.gn` name: the WebUI shell (`--ardia-shell=webui`, `scripts/windows/windows.md`, WebUI pilot) compiles the first as
  they are, and `linux-hooks.gn` becomes `//ardia/linux/BUILD.gn` with the hook targets the taken patches depend on
  (`close_hooks` for `chromium-linux-document-close.patch`, the `content_hooks` header for
  `chromium-linux-media-player-pip.patch`). `check_inputs.py`
  keeps that list in `accepted-linux-sources.txt`, and `key-inputs.json` lists them, so a change to one of them moves
  the Windows key as well as the Linux one; the rest of the Linux layer doesn't. For the compile probe, run
  `04-series.sh` with `ARDIA_LINUX_COMPILE_PROBE=1`: the whole Linux layer is copied, with a `BUILD.gn` made from
  `linux-hooks.gn` followed by `linux-probe.gn`, loaded only with the GN arg `ardia_linux_compile_probe = true`. Append that arg to `args.gn`,
  `gn gen`, build `ardia/win:linux_compile_probe` with `-k 0`, then restore `args.gn`, `gn gen` again (no rebuild
  follows: no compile line changes) and run `04-series.sh` without the variable. On a tree whose siso state doesn't match its files
  (a tree copied in with `tar`, as on the MSI's WSL), that target schedules its whole closure (101,938 steps there on
  2026-11-24): stop it with SIGINT and check syntax instead, running each unit's `clang-cl` line from its target's
  `.ninja` file (`$:` unescaped, `/Fo` and the module flags dropped) with `-fsyntax-only`, which writes nothing under
  `out/`. `scripts/windows/engine/syntax_check.py` does exactly that, with the checkout's `//ardia/win`, Linux and
  desktop sources searched before the tree's copies, so it also checks a change on a tree whose series is behind the
  checkout (one `04-series.sh` would refuse until a long rewind): `syntax_check.py ardia/win/webui/<file>.cc …`, and
  `--as chrome/browser/…/<file>.cc <scratch copy>` for a Chromium file patched in a scratch copy (#4619: five units in
  about 30 s).
- `engine/ardiacore/apply.sh` doesn't run: it is Mac code. Only `ardia/core/ac_hooks.h`, `ac_content_hooks.h` and `ac_host_visibility.h`
  are copied, because the hook patches include them (`// nogncheck`) and they are OS-neutral. With nothing setting the
  hooks, Chrome behaves as stock.

"Touches" is from the patch's files (Mac only: `.mm`, `mac/`, `cocoa`, keychain, Apple-only); "Windows" says what
a Windows build needs.

| Patch | On the Windows tree | Touches | Windows |
|---|---|---|---|
| `chromium-helium-branding.patch` | applies | OS-neutral | The shared hunks hold on Windows (Helium's services off, its URLs emptied); check the literals helium-windows' `change-branding.patch` adds. Helium's flag renames are in `chromium-helium-branding-mac.patch`, a `mac` line Windows also takes |
| `chromium-helium-branding-mac.patch` | applies (`mac,win`) | Mac and shared | Helium's flag renames (`helium_flag_choices.h`, `helium_flag_entries.h`) are shared; its `_mac.mm` file isn't compiled on Windows |
| `chromium-helium-branding-linux.patch` | left out (`linux`) | OS-neutral | Linux only |
| `chromium-browser-tests-without-background-mode-mac.patch` | left out (`mac`) | Mac series | The Windows build takes the Linux and Windows variant at its own build-file offset |
| `chromium-browser-tests-without-background-mode-linux-win.patch` | applies (`linux,win`) | Linux and Windows | Gates the browser-test dependency on background mode at the line shared by the Linux and Windows bases |
| `chromium-private-profile-browser-lifetime.patch` | applies | OS-neutral | Keeps private-profile teardown with the Browser manager until destruction |
| `chromium-tab-strip-colors-without-active-tab.patch` | applies | OS-neutral | Gives empty strips a colour provider |
| `chromium-cef-carryover-mac.patch` | left out (`mac`) | Mac only | Remote Cocoa and Mac key conversion build only on macOS. Bubble placement is the same on Windows either way, and only the Mac host supplies a ResourceBundle delegate to `LoadLocalState` |
| `chromium-autofill-address-bubble-window.patch` | applies | OS-neutral | Shared; for ArdiaCore's windows and hooks, inert until a Windows ArdiaCore uses them |
| `chromium-device-chooser-hook.patch` | applies | OS-neutral | Shared; for ArdiaCore's windows and hooks, inert until a Windows ArdiaCore uses them |
| `chromium-media-access-hook.patch` | applies | OS-neutral | Shared; for ArdiaCore's windows and hooks, inert until a Windows ArdiaCore uses them |
| `chromium-cast-dialog-hook.patch` | applies | OS-neutral | Shared; for ArdiaCore's windows and hooks, inert until a Windows ArdiaCore uses them |
| `chromium-side-panel-hook.patch` | applies | OS-neutral | Shared; for ArdiaCore's windows and hooks, inert until a Windows ArdiaCore uses them |
| `chromium-page-prompt-hooks.patch` | applies | OS-neutral | `//ardia/win`'s `external_apps.cc` sets `g_ardia_external_protocol_dialog`, so a link to another app asks the app; the other three hooks stay null and Chrome shows its own prompts |
| `chromium-ntp-promo-without-side-panel.patch` | applies | OS-neutral | Shared; for ArdiaCore's windows and hooks, inert until a Windows ArdiaCore uses them |
| `chromium-storage-pressure-bubble-without-browser-view.patch` | applies | OS-neutral | Shared; for ArdiaCore's windows and hooks, inert until a Windows ArdiaCore uses them |
| `chromium-action-open-popup-without-active-tab.patch` | applies | OS-neutral | Handles an empty strip when resolving an extension popup |
| `chromium-initial-document-access.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-hidden-window-current-window.patch` | applies | OS-neutral | Shared; for ArdiaCore's windows and hooks, inert until a Windows ArdiaCore uses them |
| `chromium-devtools-redock-display.patch` | left out (`mac`) | Mac only | Updates the Mac renderer view and its Remote Cocoa bridge when DevTools docks |
| `chromium-devtools-window-title.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-global-trace-id-64bit.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-drag-start-event-id.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-devtools-control-token.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-drag-always-ends.patch` | applies | Mac and shared | OS-neutral; applies as on the Mac |
| `chromium-promised-file-drops.patch` | left out (`mac`) | Mac only | Changes only `WebContentsViewCocoa`; Windows already takes virtual-file drops (`FileGroupDescriptor`/`FileContents`) through `OSExchangeDataProviderWin` |
| `chromium-widget-presentation-callback.patch` | applies | OS-neutral | Shared; `ac_cli_screenshot_frames.cc` builds on Windows and calls `ForceRedrawAndNotifyPresentation`, and sharing it keeps `platform_widget.mojom`, `widget_base.*`, `render_widget_host*`, and `mock_widget.*` aligned for `chromium-blink-page-snapshot.patch` with zero hunk offsets |
| `chromium-copy-popup-output-scale.patch` | left out (`mac,linux`) | OS-neutral | Its fix places a popup or unbounded window in a copy whose output is scaled away from the device pixels, which only `tabs.screenshot`'s `maxEdge` asks for, and the Windows layer doesn't compile `ac_cli_screenshot.cc`, so taking it would move the Windows key and change nothing |
| `chromium-capture-wake-lock-awake-only.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-fullscreen-ignores-own-capture.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-device-emulation-size-reset.patch` | applies | OS-neutral | OS-neutral; applies as on the Mac |
| `chromium-devtools-find-detach-keeps-selection.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-devtools-device-mode-first-fit.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-extension-install-prompt-hook.patch` | applies | OS-neutral | Shared; for ArdiaCore's windows and hooks, inert until a Windows ArdiaCore uses them |
| `chromium-action-popup-hook.patch` | applies | OS-neutral | `g_ardia_open_action_popup` stays null on Windows, so `chrome.action.openPopup()` opens Chrome's own popup |
| `chromium-linux-settings-overrides.patch` | applies (`linux,win`) | OS-neutral | The manifest feature list gains `linux`; its `!IS_LINUX` blocks keep Windows exactly as stock |
| `chromium-linux-native-messaging-hosts.patch` | left out (`linux`) | OS-neutral | Linux only |
| `chromium-linux-extension-keybindings.patch` | applies (`linux,win`) | OS-neutral | Its keybinding changes sit behind `IS_LINUX`, so Windows compiles stock behavior; the WebUI host widens them when it owns extension shortcuts |
| `chromium-webstore-direct.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-extension-updates.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-component-updater-security-only.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-linux-widevine-component.patch` | left out (`linux`) | OS-neutral | Linux only |
| `chromium-no-clear-data-on-exit-flag.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-captive-portal.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-extension-omaha-attributes.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-extension-management-policy-hook.patch` | applies | OS-neutral | Calls `ardia::RegisterManagementPolicyProviders`, defined in the Mac-only `chrome/browser/ardia`: `chromium-win-ardia-layer-calls-mac-only.patch` leaves the call out on Windows until that layer builds there |
| `chromium-extension-sync-installer-hook.patch` | applies | OS-neutral | Shared; for ArdiaCore's windows and hooks, inert until a Windows ArdiaCore uses them |
| `chromium-unpacked-load-path-hook.patch` | applies | OS-neutral | Shared; for ArdiaCore's windows and hooks, inert until a Windows ArdiaCore uses them |
| `chromium-extension-window-hidden.patch` | applies | OS-neutral | Shared; for ArdiaCore's windows and hooks, inert until a Windows ArdiaCore uses them |
| `chromium-active-web-contents-without-active-tab.patch` | applies | OS-neutral | Skips empty strips when collecting active extension targets |
| `chromium-tpm-metrics-off.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-component-extension-restricted-urls.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-component-extension-disk-messages.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-helium-ublock-off.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-component-loader-parsed-manifest.patch` | applies (`linux,win`) | OS-neutral | Shared by `//ardia/desktop:host` (`ac_desktop_profile_ops.cc`) so Linux and Windows both load bundled component extensions from parsed manifests off the UI thread |
| `chromium-helium-onboarding-off.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-helium-services-page-off.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-helium-behavior-switches-off.patch` | applies | OS-neutral | OS-neutral; applies as on the Mac |
| `chromium-helium-search-assets-off.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-helium-bangs-off.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-helium-web-push-off.patch` | applies | OS-neutral | OS-neutral; applies as on the Mac |
| `chromium-helium-translate-providers-off.patch` | applies | OS-neutral | OS-neutral; applies as on the Mac |
| `chromium-spellcheck-dictionary-downloads.patch` | applies (`linux,win`) | OS-neutral | Lets Windows download Hunspell `.bdic` dictionaries from Chromium's server for languages the Windows OS spell checker lacks, matching Linux without moving the Mac engine key |
| `chromium-helium-rlz-for-cdm-storage-id.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-helium-ntp-third-party.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-helium-context-menu-cast.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-helium-devtools-inspect-shortcut.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-helium-canvas-noise-keeps-channel-limits.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-neterror-game.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-branding.patch` | applies | OS-neutral | The `BRANDING` file; its bundle and team ids are Mac's. Windows install names come from the same file and Helium's Windows branding |
| `chromium-safe-storage-name.patch` | left out (`mac`) | Mac only | Names the Mac Keychain item. Windows encrypts its Local State key with DPAPI |
| `chromium-safe-storage-no-silent-reset.patch` | left out (`mac`) | Mac only | Its context is helium-macos' `prevent-reset-on-keychain-unavailability`, which a Windows tree doesn't have. Windows still needs a counterpart: a DPAPI decrypt failure must not silently replace the key (`dpapi_key_provider.cc`, `os_crypt_win.cc`) |
| `chromium-safe-storage-one-key-for-every-data-dir.patch` | left out (`mac`) | OS-neutral | Its only change is the `KeychainKeyProvider` condition inside `#if BUILDFLAG(IS_MAC)` in `BrowserProcessImpl::PreMainMessageLoopRun`, and its trailing context comes from the Mac-only startup-error callback, so on Windows it went in only with fuzz and changed nothing that compiles |
| `chromium-pref-hash-safe-storage-key-change.patch` | applies | OS-neutral | OS-neutral; applies as on the Mac |
| `chromium-pref-hash-new-mac-waits-for-safe-storage.patch` | left out (`mac`) | OS-neutral | It changes `pref_hash_filter.{h,cc}`, which Windows builds, but the drop it fixes is the Mac's: a migrated Mac keeps its Safe Storage key in the login keychain, and Windows' DPAPI key doesn't move to another PC, so on Windows nothing set aside would verify and the patch would only move the engine key |
| `chromium-password-bubble-hook.patch` | applies | OS-neutral | Shared; for ArdiaCore's windows and hooks, inert until a Windows ArdiaCore uses them |
| `chromium-password-generation-local.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-password-string-erase.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-os-crypt-decrypt-erase.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-window-docked-devtools.patch` | applies | OS-neutral | Shared; for ArdiaCore's windows and hooks, inert until a Windows ArdiaCore uses them |
| `chromium-window-hosted.patch` | applies | OS-neutral | Keeps the Browser that owns a hosted Windows window open with no tabs |
| `chromium-window-hosted-mac.patch` | left out (`mac`) | Mac only | Changes AppKit hit testing in the Remote Cocoa content view |
| `chromium-linux-document-close.patch` | applies (`linux,win`) | OS-neutral | The close gate (`GateLinuxClose`, cancellation tokens) in `BrowserCloseManager`, `UnloadController` and `RenderFrameHostImpl`; its GN deps are `is_linux \|\| is_win`, and `linux-hooks.gn` gives Windows `//ardia/linux:close_hooks`. With no `g_ardia_linux_close_hooks.defer` registered, every gate answers no and closing runs as stock |
| `chromium-linux-devtools-authority.patch` | applies (`linux,win`) | OS-neutral | Its DevTools lease code is all behind `IS_LINUX` and its GN dep is `is_linux`, so Windows compiles stock DevTools; it rides along so `-devtools-open-tab` and `chromium-win-devtools-other-clients.patch` (content, no shared file) apply on the same tree |
| `chromium-extension-installed-bubble.patch` | applies | OS-neutral | Keeps install confirmations anchored in the hosted Windows browser |
| `chromium-pip-overlay-window.patch` | applies | OS-neutral | Windows doesn't build `chrome/browser/ardia/pip/` yet, so `VideoOverlayWindowViews::Create` keeps Chrome's own window there (`#if BUILDFLAG(IS_WIN)`); the methods it makes virtual are only overridden on the Mac and Linux |
| `chromium-tab-sharing-capturer.patch` | applies | OS-neutral | Shared; for ArdiaCore's windows and hooks, inert until a Windows ArdiaCore uses them |
| `chromium-desktop-capture-window-audio.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-desktop-capture-native-picker.patch` | left out (`mac`) | Mac only | The changed check is inside `#if BUILDFLAG(IS_MAC)`, and only macOS has `SCContentSharingPicker` |
| `chromium-video-super-resolution.patch` | applies (`mac,win`) | Mac and shared | Its compositor hunks are Mac only; a Windows version would sit in viz's Windows output surface |
| `chromium-keep-old-frame-on-swap.patch` | left out (`mac`) | Mac only | Retains the displayed frame in the Mac browser compositor during tab swaps |
| `chromium-keep-compositor-on-occlusion.patch` | left out (`mac`) | Mac only | Keeps the Mac browser compositor attached while its window is occluded |
| `chromium-hold-compositor-for-recent-tabs.patch` | left out (`mac`) | Mac only | Keeps the Mac browser compositor of recently hidden tabs, suspended, for instant tab switches |
| `chromium-mac-async-root-frame-sink-teardown.patch` | left out (`mac`) | Mac only | Its only change, the root frame sink's `maybe_wait_on_destruction` (#3688), is compiled for macOS alone, so taking it would move the Windows engine key and change nothing |
| `chromium-share-picker-finishes-once.patch` | left out (`mac`) | Mac only | Its only file, `content/app_shim_remote_cocoa/sharing_service_picker.mm`, is the macOS share sheet's delegate and isn't compiled on Windows |
| `chromium-windowless-page-screen-rects.patch` | applies (`mac,win`) | Mac and shared | Its `render_widget_host_impl.cc` half builds and stays inert until a host hides a page's widget; the `_mac.mm` half isn't compiled on Windows |
| `chromium-mac-soft-navigation-time-origin.patch` | left out (`mac`) | Mac only | Its only change widens `soft_navigation_heuristics.cc`'s `#if BUILDFLAG(IS_FUCHSIA)` to the Mac (#4318), so on Windows it would only move the engine key |
| `chromium-freeze-spares-live-connections.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-memory-saver-pinned-tabs.patch` | applies | OS-neutral | OS-neutral; applies as on the Mac |
| `chromium-embedder-discard-veto.patch` | applies (`mac,win`) | OS-neutral | `//ardia/win`'s `kept_pages.cc` sets `g_ardia_keeps_page` (`AskBeforeDiscards`), so Memory Saver's timer, urgent discards and the app's `sleepIfHidden` spare a page the app keeps (#3860); Windows sets no Memory Saver hook, so that timer is Chrome's |
| `chromium-mac-discard-keeps-pagehide.patch` | left out (`mac`) | OS-neutral | The Mac discard change preserves pagehide before non-urgent renderer shutdown. |
| `chromium-profile-acquired-hook.patch` | left out (`mac`) | OS-neutral | Its `g_ardia_profile_acquired` call in `ChromeMainDelegate::PostEarlyInitialization` is set only by the Mac layer, where the GPUI app opens the profile once its engine holds it; Windows sets nothing there, so the patch would do nothing but move the engine key |
| `chromium-temporary-tab-restore-hook.patch` | applies | OS-neutral | Shared; for ArdiaCore's windows and hooks, inert until a Windows ArdiaCore uses them |
| `chromium-hosted-browsers-no-session-service.patch` | applies | OS-neutral | Shared; for ArdiaCore's windows and hooks, inert until a Windows ArdiaCore uses them |
| `chromium-favicon-peek-without-recovery.patch` | applies | OS-neutral | Shared; the shared layer's `ac_favicons.cc` (compiled on Windows) calls the function it adds |
| `chromium-auto-pip-global-switch.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-linux-auto-pip.patch` | applies (`linux,win`) | OS-neutral | `g_ardia_linux_tab_shown`, `-auto_pip_requested`: null hooks in the auto picture-in-picture helpers; the feature switches it adds in `BasicStartupComplete` stay `IS_LINUX`, so Windows keeps Chrome's own |
| `chromium-linux-pip-placement.patch` | applies (`linux,win`) | OS-neutral | `PrepareArdiaPictureInPicture` stays `IS_LINUX` (the Linux layer defines it), so Windows compiles stock |
| `chromium-linux-page-status.patch` | applies (`linux,win`) | OS-neutral | Null hooks for the status URL, hang dialogs and drag end in `BrowserWebContentsDelegate`; inert until the desktop host sets them |
| `chromium-linux-wheel-zoom.patch` | applies (`linux,win`) | OS-neutral | `g_ardia_linux_wheel_zoom_off`, false unless the host sets it |
| `chromium-linux-private-links.patch` | applies (`linux,win`) | OS-neutral | `g_ardia_linux_off_the_record_navigation`, widened to `IS_LINUX \|\| IS_WIN`; null until the host sets it |
| `chromium-linux-devtools-open-tab.patch` | applies (`linux,win`) | OS-neutral | `g_ardia_linux_devtools_opened_tab`/`-open_url`, widened; with both null the open-in-tab path is stock |
| `chromium-desktop-devtools-lifecycle.patch` | applies (`linux,win`) | OS-neutral | Windows shares Linux's `DesktopTabObserver` hook for `devToolsChanged` and uses `DevToolsWindow::CloseWindow()` to close the inspected tab's docked or undocked tools |
| `chromium-media-session-main-frame-handler.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-pip-user-agent-ignores-page-opt-out.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-widevine-without-cdm.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-angle-metal-shader-cache.patch` | left out (`mac`) | Mac only | Adds ANGLE Metal shader data to the macOS framework bundle |
| `chromium-ungoogled-disable-default-extensions.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-ungoogled-disable-missing-key-warning.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-ungoogled-mime-util-ymp.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-background-instance-no-default-handlers.patch` | left out (`mac`) | Mac only | Suppresses default registration in `shell_integration_mac.mm` for background instances |
| `chromium-apple-passwords-host-skipped.patch` | left out (`mac`) | Mac only | Gates Apple Passwords on an Apple entitlement in the POSIX launcher. Windows builds a separate launcher |
| `chromium-extension-renderer-relaunch.patch` | left out (`mac`) | OS-neutral | Its only change is an `#elif BUILDFLAG(IS_MAC)` branch in `RendererStartupHelper::OnRenderProcessLaunched`, so on Windows it would do nothing but move the engine key; Windows keeps Chromium's CHECK there |
| `chromium-extension-tab-move-closing-window.patch` | applies | OS-neutral | Shared; nothing more |
| `chromium-extension-app-windows.patch` | left out (`linux`) | OS-neutral | Linux only for now; the Windows host has one `Browser` per tab too and can take the same registry once it reports parents and sends `extensionWindow` |
| `chromium-webstore-icon-optional.patch` | applies | OS-neutral | OS-neutral; applies as on the Mac |
| `chromium-enterprise-context-info.patch` | applies | OS-neutral | Shared; `getContextInfo` answers with the device's context in a build without cloud content analysis, which Windows is too (`enterprise_cloud_content_analysis` defaults to false in its tree), so Endpoint Verification gets an answer there as well. Applies strictly to the Windows tree's copy of the file (checked 2026-11-16) |
| `chromium-password-store-conditional-writes.patch` | applies | OS-neutral | Shared; `chromium-win-strict-login-list.patch` lands after it in two of the same files, at an offset |
| `chromium-mac-passkey-configured-cached.patch` | left out (`mac`) | Mac and shared | Only the macOS WebAuthn path uses the shared AuthenticationServices query. Windows keeps its native availability check. |
| `chromium-mac-token-watcher-shared.patch` | left out (`mac`) | Mac only | `crypto/apple/keychain_v2.mm` and CryptoTokenKit exist only on Apple platforms. |
| `chromium-mac-secure-enclave-token-watcher.patch` | left out (`mac`) | Mac only | `secure_enclave_helper_impl.mm`, `crypto/apple/keychain_v2.mm` and CryptoTokenKit exist only on Apple platforms. |
| `chromium-mac-window-restoration.patch` | left out (`mac`) | Mac only | Remote Cocoa handles AppKit window restoration only on macOS. |
| `chromium-zombie-dealloc-tagged-pointers.patch` | left out (`mac`) | Mac only | `components/crash/core/common/objc_zombie.mm` hooks the Objective-C runtime and is compiled only on Apple platforms. |
| `chromium-ardia-layer.patch` | left out (`mac`) | Mac only | Links Ardia exports from the macOS framework target in `chrome/BUILD.gn` |
| `chromium-session-ending-hook.patch` | left out (`mac`) | OS-neutral | Its `g_ardia_session_ending` call at the top of `BrowserProcessImpl::EndSession()` is set only by the Mac layer, for the GPUI app's drain when the session ends; Windows has no such app, so the patch would do nothing but move the engine key |
| `chromium-ardia-linux-layer.patch` | left out (`linux`) | OS-neutral | Linux only |
| `chromium-linux-background-windows.patch` | applies (`linux,win`) | OS-neutral | Its `--ardia-background` check stays `IS_LINUX`, so it is inert on Windows; its launch-config half is `chromium-linux-launch-config.patch`, a `linux` line Windows doesn't take |
| `chromium-linux-launch-config.patch` | left out (`linux`) | OS-neutral | Linux only |
| `chromium-linux-companion-browsers.patch` | applies (`linux,win`) | OS-neutral | Null hooks (`g_ardia_linux_companion_owner`, `-present_companion`, `-is_companion`, `-window_tab_count`) in `BrowserView`, the unload controller and permission prompts |
| `chromium-linux-page-agent.patch` | applies (`linux,win`) | OS-neutral | `//ardia/win:page_agent` installs link handling and main-frame theme sampling in `ISOLATED_WORLD_ID_ARDIA_PAGE`. The Windows host binds `PageLinksHost` through `g_ardia_linux_page_host_binder` for watched tabs |
| `chromium-linux-page-prompts.patch` | applies (`linux,win`) | OS-neutral | Null hooks for the autofill and password bubbles drawn by the shell; inert until the desktop host sets them |
| `chromium-linux-navigation-hold-hook.patch` | applies (`linux,win`) | OS-neutral | `g_ardia_linux_navigation_throttles`, widened; `Host::Start` sets it through `ardia::desktop::InstallDesktopNavigationHold` for the content blocker's 10 s ruleset hold |
| `chromium-linux-autoplay-policy.patch` | left out (`linux`) | OS-neutral | Linux only |
| `chromium-linux-web-store-uninstall.patch` | applies (`linux,win`) | OS-neutral | `g_ardia_linux_store_uninstall`, widened; null until the host sets it |
| `chromium-linux-media-player-pip.patch` | applies (`linux,win`) | OS-neutral | The content-side candidates and request calls (`ArdiaLinuxPictureInPictureCandidates`), widened; called only by the host. `linux-hooks.gn` copies `ac_linux_content_hooks.h` |
| `chromium-linux-shell-above-input.patch` | applies (`linux,win`) | OS-neutral | `g_ardia_linux_shell_passes_point` in `BrowserView::ShouldDescendIntoChildForEventHandling`; null until a BrowserView-hosted shell sets it |
| `chromium-linux-branding.patch` | left out (`linux`) | OS-neutral | Linux only |
| `chromium-linux-wayland-cursor-fallback.patch` | left out (`linux`) | OS-neutral | Linux only |
| `chromium-linux-pip-in-window.patch` | applies (`linux,win`) | OS-neutral | `g_ardia_linux_video_overlay`, `-auto_pip_allowed`, `-keeps_picture_in_picture`, widened; all null until the host sets them |
| `chromium-linux-glass-compositing.patch` | left out (`linux`) | OS-neutral | Linux only |
| `chromium-linux-open-urls.patch` | left out (`linux`) | OS-neutral | Linux only |
| `chromium-linux-thin-scroll-bars.patch` | applies (`linux,win`) | OS-neutral | `NativeTheme::SetArdiaLinuxThinScrollBars`, off unless the host calls it |
| `chromium-linux-unhandled-key.patch` | applies (`linux,win`) | OS-neutral | `g_ardia_linux_unhandled_key`, null until the host sets it |
| `chromium-linux-window-minimum-size.patch` | applies (`linux,win`) | OS-neutral | `g_ardia_linux_minimum_size`, null until the host sets it |
| `chromium-linux-frameless-utility-windows.patch` | left out (`linux`) | OS-neutral | Linux only |
| `chromium-linux-window-state.patch` | left out (`linux`) | OS-neutral | Linux only |
| `chromium-linux-borderless-frame.patch` | left out (`linux`) | OS-neutral | Linux only |
| `chromium-linux-geolocation.patch` | applies (`linux,win`) | OS-neutral | `OverrideSystemLocationProvider` → `g_ardia_linux_location_provider`, widened; with the hook null it returns `nullptr`, Chromium's own Windows provider. Its declaration no longer sits inside `-autoplay-policy`'s block, which Windows replaces with `chromium-win-autoplay-policy.patch` |
| `chromium-linux-ime-password-copies.patch` | left out (`linux`) | OS-neutral | Linux only |
| `chromium-linux-floating-windows.patch` | left out (`linux`) | OS-neutral | Linux only |
| `chromium-linux-hosted-browser-windows.patch` | left out (`linux`) | OS-neutral | Linux only |
| `chromium-linux-wayland-hosted-pages.patch` | left out (`linux`) | OS-neutral | Linux only |
| `chromium-linux-wayland-tab-drag.patch` | left out (`linux`) | OS-neutral | Linux only |
| `chromium-linux-accessibility-check-never-blocks.patch` | left out (`linux`) | OS-neutral | Linux only |
| `chromium-blink-page-snapshot.patch` | applies | OS-neutral | Shared; adds `CaptureArdiaPageSnapshot` and `RunArdiaHitProbe` to `blink.mojom.Widget` and `RenderWidgetHost` so Windows compiles the Blink Mojo patch and `ac_cli_mojo_hit_probe.{cc,h}`, while browser-side `ac_cli_mojo_snapshot.{cc,h}` follows `ac_cli_page_reader.cc` (`!is_win`) |
| `chromium-agent-tab-interceptors.patch` | applies | OS-neutral | Shared; hooks `BrowserWebContentsDelegate` and `WebContentsImpl::RunFileChooser` for `ac_cli_tab_interceptors.cc`, which Windows builds and registers in `ardia/win/main.cc` |
| `chromium-lean-mode-loader-hook.patch` | applies | OS-neutral | Shared; hooks `ChromeContentBrowserClient::WillCreateURLLoaderFactory` for `kDocumentSubResource` so `ardia/win/main.cc` installs `ardia::MaybeProxyLeanURLLoaderFactory` for `Ardia.setLeanMode` |
| `chromium-page-window-drag-listeners.patch` | left out (`mac`) | OS-neutral | The macOS GPUI shell uses this Blink listener check to classify blank page-header presses |
| `chromium-ardia-container-partitions.patch` | applies | OS-neutral | Shared; the Windows host advertises `tabContainers` through the shared `BuildHostInfo` and opens, restores and duplicates tabs into `ardia-container-*` partitions through the shared desktop handler, as Linux does; the default feature state it gives an early-committed frame in `RenderFrameHostImpl::SetPolicyContainerForEarlyCommitAfterCrash` applies there too |
| `chromium-adaptive-dark-web-content.patch` | applies | OS-neutral | Shared; `ac_adaptive_dark.cc` is a shared `chrome/browser/ardia` source Windows builds, and the app's `ac_adaptive_dark_set` engine service sets the hook there as on the Mac and Linux |
| `chromium-hidden-document-pip-focus.patch` | applies | OS-neutral | The shared navigator shows Document Picture-in-Picture from hidden tabs without activating its window on Windows too (#9219). |
| `chromium-pip-document-observer-ends-with-its-window.patch` | applies | OS-neutral | Windows uses the same Picture-in-Picture window manager (#7916). |
| `chromium-extension-tab-opener.patch` | applies | OS-neutral | Windows reads the opener from the same strip at insertion. |
| `chromium-extension-tab-activation.patch` | left out (`linux`) | OS-neutral | Linux only; the Windows host would need to set `g_ardia_show_tab_for_extension` and send the `activation` bridge event to use it |
| `chromium-user-script-listener-per-profile.patch` | applies | OS-neutral | Windows holds a navigation only for its own profile's content scripts, at the request as Linux does. |
| `chromium-hidden-window-navigate.patch` | applies | OS-neutral | Shared; keeps external navigations out of hidden internal windows when `g_ardia_hidden_from_extensions` is set (#8906), and stays a no-op while both hooks are null on Windows. |
| `chromium-hosted-link-preview.patch` | left out (`linux`) | OS-neutral | Linux only |
| `chromium-idle-timers-off.patch` | left out (`mac,linux`) | OS-neutral | `TerminationTargetPolicy` reads the process memory metrics the notifier's interest token keeps fresh, and Windows' HTTP cache is blockfile, so Windows keeps these timers |
| `chromium-isolated-world-trusted-events.patch` | applies (`linux,win`) | OS-neutral | Shared (`linux,win`); opts in the Windows `ardia-links` inspector isolated world under `#if BUILDFLAG(IS_WIN)` in `DOMWrapperWorld::EnsureInspectorIsolatedWorldWithName`. |
| `chromium-blink-memory-monitor-off.patch` | applies | OS-neutral | Shared; Windows renderers build `HighestPmfReporter` and `memory_usage_monitor_win.cc` like the Mac and Linux, so they stop the same 1 s ping |
| `chromium-lazy-subframe-input-hook.patch` | applies (`linux,win`) | OS-neutral | Shared (`linux,win`); invokes `WinPageAgent::PrepareSubframe` before trusted subframe `mousedown`, `click`, `keydown`, or `play` events so untouched subframes skip isolated-world creation until first interaction (#11419) |
| `chromium-link-to-copy.patch` | applies (`linux,win`) | OS-neutral | `g_ardia_link_to_copy`, null until `InstallHostedPageMenus` installs the shared `ardia::desktop::InstallDesktopLinkToCopy` hook (#8486) |
| `chromium-selector-token-collector-fast-path.patch` | applies | OS-neutral | Shared; fast-paths `HeliumSelectorTokenCollector` DOM mutation hooks in Blink on Windows as on macOS and Linux (#11415) |
| `chromium-html-fastpath-character-references.patch` | applies | OS-neutral | Shared; Blink’s fast HTML fragment parser follows the HTML tokenizer for character references on all three desktops (#13706) |
| `chromium-viz-compositor-hang-watchdog.patch` | applies | OS-neutral | Shared; the Windows GPU process runs the same viz compositor thread and `GpuWatchdog`, so it crashes and restarts on a compositor hang as on macOS and Linux, and skips the crash while a debugger is attached as `GpuWatchdog` does (#11744) |
| `chromium-regexp-interpreter-fallback.patch` | applies | OS-neutral | Shared; the same V8 regexp code runs on Windows x64 and arm64, so a full code area sends new regular expressions to the interpreter there too (#13719) |

The plan (`series_win.py`) applies the shared patches marked "applies" in series order, followed by the
[Windows-only patches](#windows-only-patches) in `series-win`. `test_patch_docs.py` fails when a
shared line has no row here or its row says otherwise than its platforms. The file classes come from paths, so a shared
file can still call into code Windows doesn't build: `chromium-pip-overlay-window.patch` keeps Chrome's own window
behind `#if BUILDFLAG(IS_WIN)`, and `chromium-extension-management-policy-hook.patch`'s call links against the Windows
stand-in `ac_scripts_policy.cc`.

### Windows-only patches

Each line of `series-win` is a `chromium` line that applies one of `scripts/windows/engine/patches/` after the shared
series; which shared lines Windows applies is their platforms in `engine/patches/series`, not this file.
`engine/patches/build/tests/test_patch_docs.py` fails when a line has no row here, a Removable when is empty, or a row
names a line `series-win` no longer has.

| Patch | What it does | Removable when |
|---|---|---|
| `chromium-win-rtl-unittest-domsub.patch` | Puts back the `base_unittests` literals Helium's domain substitution breaks | Helium's domain substitution leaves those literals alone |
| `chromium-win-mac-host-sdk-any-toolchain.patch` | `mac_sdk.gni` may be read from any toolchain when a Mac host builds for Windows; arm64 needs it ([ARM64](#arm64)) | Chromium reads `mac_sdk.gni` from any toolchain, or Windows engines stop being built on a Mac |
| `chromium-win-app-message-pump.patch` | The UI message pump offers each message to the app first (`ArdiaAppPreTranslateMessage`), so the GPUI app's windows get their keys and accelerators | Never while the app (`ArdiaApp.dll`) runs in the browser process |
| `chromium-win-hosted-browser-windows.patch` | The app path's hooks for every normal browser window, which `//ardia/win` sets at startup when `ArdiaApp.dll` (the GPUI app, `crates/ardia-app-host`) is beside the launcher: with `g_ardia_win_hosts_normal_windows` the window has no tab strip, toolbar or bookmark bar and is custom drawn with no system frame, and `g_ardia_win_frame_view` gives it the host's frameless frame view. (The app's main parts joining the browser's is `chromium-win-app-in-browser-process.patch`) | Never while the GPUI app hosts Chromium's page windows on Windows; the `--ardia-shell=webui` shell returns before `//ardia/win` sets them |
| `chromium-win-app-in-browser-process.patch` | `chrome.dll` links `//ardia/win` and calls it before Chrome's main and after it: with `ArdiaApp.dll` beside the launcher the browser process runs the app, and ends as soon as Chromium's shutdown returns, without running exit handlers (#1706). Its `g_ardia_win_add_main_parts` adds the host's parts to `ChromeBrowserMainParts`; the app path and the `--ardia-shell=webui` shell both set it | Never while Ardia's Windows host runs in the browser process, whichever shell it starts |
| `chromium-win-install-names.patch` | The install is named Ardia (`%LOCALAPPDATA%\Ardia\User Data`), and `ARDIA_DATA_DIR` moves Chromium's data | Never: Ardia's Windows names |
| `chromium-win-webui-user-data-dir.patch` | In the WebUI shell (`--ardia-shell=webui`, or since the cutover a browser process without `--ardia-shell=rnw` and with no `ArdiaApp.dll` beside the launcher; a `--type=` child never; the switch read as `base::CommandLine` reads it: any case, `--`, `-` or `/`), `install_static` picks `%LOCALAPPDATA%\Ardia WebUI\Chromium`, exits before Crashpad starts if the chosen folder (from any source) resolves into the React Native app's folders (their `User Data` included), can't be created, has any link inside it or a `UserDataDir` policy is set, then holds the folder open (`FILE_LIST_DIRECTORY`, no delete sharing) and hands Chromium its final path; `install_static_unittests` checks its parser against `base::CommandLine`, so neither the profile nor Crashpad ever lands there (`scripts/windows/windows.md`, WebUI pilot) | When the WebUI build gets its own install mode at the cutover |
| `chromium-win-data-dir-picks-profile.patch` | When the launch runs the GPUI app, `ARDIA_DATA_DIR` picks the profile over `--user-data-dir`, as `crates/ardia-app/src/hosted_desktop` reads it, so a test instance's crash dumps never land in another profile. A folder that can't be made, one whose path is too long, or a `UserDataDir` policy that names another ends the launch before Crashpad starts. With `ArdiaApp.dll` beside the launcher `BREAKPAD_DUMP_LOCATION` is ignored, so dumps always go to `Crashpad` in the profile the engine opens. `host.info` says so with `crashesStayInProfile`. `scripts/windows/engine/tests/test_crash_folder.py` compiles the rule out of this patch and runs it | Never while `ARDIA_DATA_DIR` names a launch's own data folder |
| `chromium-win-hosted-page-fills-window.patch` | A window the app path hosts (`g_ardia_win_hosts_normal_windows`) has no rounded page frame or insets: the page fills it | Never while the GPUI app hosts Chromium's page windows on Windows; the `--ardia-shell=webui` shell never sets the hook |
| `chromium-win-hosted-no-browser-shortcuts.patch` | Chrome's own accelerators are off in hosted windows, so Ctrl+L and the rest reach the app | Never while the app owns the shortcuts of hosted windows |
| `chromium-win-relaunch-to-app.patch` | A second launch's command line goes to `//ardia/win` instead of Chrome's startup, which would open nothing under `--no-startup-window` | Never while the app opens its own windows under `--no-startup-window` |
| `chromium-win-reauth-app-window.patch` | The app path's reauth hook (only its startup sets `g_ardia_win_prompt_window`; the `--ardia-shell=webui` shell doesn't). Password export's confirmation (Windows Hello, or the Windows Security prompt without it) opens over the app window the user is in, not over `GetLastActiveBrowser()`'s window, a page window that is often hidden. The legacy credential prompt waits on a pool thread instead of the UI thread, so other engine calls and quitting don't wait on it. At 110 s (the app gives up at two minutes) a confirmation still pending is refused, so nothing is written once the app has given up, and the patch attempts to close the credential dialogs (`Credential Dialog Xaml Host`) owned by that window | Upstream, all of: the prompt parented to a window the embedder names, the legacy prompt off the UI thread, and a deadline that refuses a late answer and attempts to close the dialogs it owns. Or the Windows host that opens the prompt gives the same four itself: the window the user sees, off the UI thread, the timeout and the dismissal attempt |
| `chromium-win-hosted-popups-and-menus.patch` | A page's sized `window.open` (`NEW_POPUP`) stays a tab of its window (`g_ardia_win_open_as_offer`) instead of a bare Chromium pop-up, and the page, link and image menus ask the host first, which leaves out what Windows can't do (split view, Cast, reading mode and the like; `g_ardia_win_context_menu`) | Never while the app owns tabs and windows on Windows |
| `chromium-win-strict-login-list.patch` | `GetAllLogins`, Sync's read, fails when one login can't be decrypted (`kKeychainError`) or the database errs (`kUncategorized`) instead of leaving logins out; the affiliation read Settings, export and autofill use stays lenient, and the affiliation prefetcher moves to it | Chromium's Windows store reports partial reads itself |
| `chromium-win-keep-every-login.patch` | Chromium never deletes or replaces a login this PC can't decrypt: `ShouldDeleteUndecryptablePasswords` answers false whatever `kClearUndecryptablePasswords` says, `LoginDatabase::DeleteUndecryptableLogins`, the one place that deletes such logins, deletes none for any caller (`kEncryptionUnavailable`), and Sync's merge never replaces an undecryptable local login with the server's copy (`kClearUndecryptablePasswordsOnSync` ignored). A login with an empty password reaches the engine as passwordless (`ac_passwords_logins.cc`, on every platform) | Never while a lost or changed DPAPI key must not cost the user their logins, through cleanup or Sync |
| `chromium-win-devtools-other-clients.patch` | `content::ArdiaHasOtherDevToolsClient` lets discard checks distinguish a user inspecting a tab from the engine's own DevTools calls | When the engine no longer needs a DevTools client for tab calls |
| `chromium-win-autoplay-policy.patch` | Per-site and global autoplay blocking, as on the Mac: a navigation commits with `ardia_autoplay_blocked`, which `//ardia/win` decides, Blink's autoplay policy reads it, and the host counts the plays Blink refused and the media commands that may start playback | Never: Ardia feature (autoplay blocking) |
| `chromium-win-hosted-theme-change.patch` | A window the app path hosts skips the frame regeneration Chrome does on every theme change (`RegenerateFrameOnThemeChange`): `PerformDwmTransition` CHECKs a system-drawn frame, and hosted windows are custom drawn, so resetting or changing the theme killed the browser process | Chromium stops assuming a DWM frame on a theme change; the `--ardia-shell=webui` shell never sets the hook |
| `chromium-win-renderer-efficiency.patch` | The launcher hands each renderer priority it applies, on its own thread, to `//ardia/win` (`g_ardia_win_renderer_priority`, and `g_ardia_win_renderer_gone` when the launcher helper is destroyed, fast shutdown included; both atomic, since `//ardia/win` installs them after startup), which lowers a best-effort renderer's memory priority and ignores its timer resolution requests, then puts both back. Running there serializes its throttling writes with Chromium's own EcoQoS writes and follows loading and other boosts (#3840) | Chromium applies memory priority and timer throttling to background renderers itself |
| `chromium-win-app-user-model-id.patch` | Every browser window, toast and profile shortcut uses the AppUserModelID `Ardia.Browser` (`ShellUtil::GetBrowserModelId`, with no per-user or per-profile suffix), the one the installer's Start Menu shortcut carries, so the taskbar groups the windows with it and notifications show as Ardia. Chromium's own Jump List is off (`JumpListFactory` builds none): on that shared ID, every profile and every separate data directory would overwrite one another's list, and its New incognito window task (`--incognito`) opens a regular window in the WebUI shell. Ardia can publish its own private-window-aware list later (#4206) | Never: Ardia's Windows identity |
| `chromium-win-companion-fullscreen.patch` | A hidden companion browser (a window's tabs of another profile, `chromium-linux-companion-browsers.patch`) is full screen exactly when its owning window is (`BrowserView::IsFullscreen` asks `g_ardia_linux_companion_owner`), and its `ProcessFullscreen` puts the owning window in or out of full screen and then finishes the companion's own transition (`FullscreenController::WindowFullscreenStateChanged`) instead of dropping the request. Before it, a page in another profile entering full screen left its controller waiting for a window change that never came: Esc and the page's exit button did nothing and later requests on that tab were ignored (#4619). When the owning window leaves full screen any other way, `ShellHostView::ReleasePageFullScreen` tells each of the window's browsers still holding tab full screen, its own and its companions, from weak pointers it rechecks before each one | Never: companions are Ardia's |
| `chromium-win-hot-cold-split.patch` | Passes `-mllvm:-hot-cold-split` and `-mllvm:-enable-cold-section` in `chrome_dll` `ldflags` on official non-debug Clang ThinLTO non-component phase-2 Windows builds so LLVM splits cold basic blocks out of hot renderer code paths into `__llvm_cold` (#11413) | Upstream Chromium enables LLVM hot-cold splitting on Windows official ThinLTO builds itself |

## GN args

`gn_defines.sh` takes the Mac list (`gn_defines.sh`) and changes it, so the two can't drift apart unnoticed:

The resulting `out/Release_GN_win_x64/args.gn`:

```
alternate_cdm_storage_id_key="968b476909da4373b08903c28e859454"
blink_symbol_level=0
branding_file_path="//chrome/app/theme/ardia/BRANDING"
chrome_pgo_phase=2
clang_use_chrome_plugins=false
dcheck_always_on=false
disable_fieldtrial_testing_config=true
enable_background_mode=false
enable_cdm_host_verification=false
enable_cdm_storage_id=true
enable_downgrade_processing=false
enable_hangout_services_extension=false
enable_iterator_debugging=false
enable_mse_mpeg2ts_stream_parser=true
enable_pdf_save_to_drive=false
enable_precompiled_headers=false
enable_remoting=false
enable_reporting=false
enable_resource_allowlist_generation=false
enable_rlz=true
enable_swiftshader=false
enable_updater=false
enable_webui_generate_code_cache=false
enable_widevine=true
exclude_unwind_tables=true
fatal_linker_warnings=false
ffmpeg_branding="Chrome"
forbid_non_component_debug_builds=false
google_api_key=""
google_default_client_id=""
google_default_client_secret=""
is_component_build=false
is_debug=false
is_official_build=true
optimize_webui=true
proprietary_codecs=true
safe_browsing_mode=0
safe_browsing_use_unrar=false
symbol_level=0
target_cpu="x64"
target_os="win"
treat_warnings_as_errors=false
use_official_google_api_keys=false
use_unofficial_version_number=false
v8_drumbrake_bounds_checks=true
v8_symbol_level=0
```

| Dropped or changed | Why | Notes |
|---|---|---|
| `target_cpu="arm64"` → `"${WIN_CPU:-x64}"`, `target_os="win"` | the target | `WIN_CPU=x64` or `arm64`, each in its own out dir |
| `enable_cdm_host_verification=true` → `false` | on Windows it signs `chrome.exe` and `chrome.dll` for Widevine at build time (`widevine_sign_file`, `signature_generator.py`), and `is_official_build=true` sets `ignore_missing_widevine_signing_cert=false` | back to `true` once Widevine VMP signing is wired |
| `enable_swiftshader=false` (added) | Helium's Windows flags; `honor-swiftshader-buildflag.patch` makes it hold | keep |

Inherited from the shared official configuration: `is_official_build=true` (which enables ThinLTO and official compiler optimizations) and `chrome_pgo_phase=2` (using `chrome/build/win64.pgo.txt` / `chrome/build/win-arm64.pgo.txt`, fetched by `checkout_pgo_profiles` in `01-sync.sh`). Windows PGO training is not wired into the step scripts (`env.sh` pins `GN_OUT_CONFIGS` to `Release_GN_win_$WIN_CPU`, so `gn_defines.sh` rejects `AC_PGO_PHASE` overrides on that release out dir). `exclude_unwind_tables=true` stays: it only changes POSIX targets' flags, so it does nothing on Windows.

Kept: proprietary codecs (`ffmpeg_branding="Chrome"`), Widevine, the CDM storage id and its
`alternate_cdm_storage_id_key` (never changes), RLZ for it, no Google API keys, Safe Browsing mode 0, no reporting,
no field-trial config, no updater, no background mode, `symbol_level=0`, not a component build, and
`branding_file_path` (`//chrome/app/theme/ardia/BRANDING`).

## Packaging

`06-package.sh` packs an out dir the way Chromium's CI packs its Windows snapshots, rather than from a file list of
ours: `chrome/tools/build/make_zip.py` with the `chrome-win.zip` archive of `infra/archive_config/win-archive-rel.json`
(`win-arm64-archive-rel.json` for arm64). The CI archive builders upload that zip as the runnable Chromium for
Windows. `chrome/tools/build/win/FILES.cfg` says it is obsolete for archiving and points at those configs.
`//chrome:mini_installer` would need `setup.exe` and the installer's archive, which this build doesn't make, and a
package that installs and registers itself is more than a throwaway test needs.

The configs' paths are written for a Windows host (`locales\*.pak`, `IwaKeyDistribution\manifest.json`) and
`make_zip.py` hands them to `glob` as they are, so on a Mac they match nothing. `06-package.sh` gives it a copy with
forward slashes. First `package_win.py` verifies that `out/Release_GN_win_<cpu>/args.gn` matches an official Windows
ThinLTO + PGO build for that CPU and that `.ardia-chrome-built.json` matches a completed `TARGETS=chrome` build
(`WIN_CPU=<cpu> 02-gn-args.sh --apply`, then `WIN_CPU=<cpu> TARGETS=chrome 05-build.sh --apply`) of those exact `args.gn`,
`chrome.exe` and `chrome.dll` files, then compares the zip with `gn desc out/Release_GN_win_<cpu> //chrome:chrome
runtime_deps` (case-insensitively, as Windows does: the config says `D3DCompiler_47.dll`, the build writes
`d3dcompiler_47.dll`), writes what differs to `~/chromium-build-win/package/<cpu>/missing-runtime-deps.txt`, and adds
`chrome-win/RUN.txt`: how to unblock, unzip and start it with a throwaway profile, and that nothing in it is signed.

x64 on 2026-11-11: `ardia-chromium-win-x64.zip`, 195 MB, 252 files (464 MB unpacked), SHA-256
`8c74a1aafb818c0a4e11d424e59a9a43b82b5c7810a4e3fdfa3c6290bbb60908`. What `runtime_deps` lists and the zip leaves out,
none of it needed to start the browser:

| Left out | Files | Why |
|---|---|---|
| `gen/third_party/devtools-frontend/src/…` | 8,475 | DevTools' unbundled front end, for DevTools' own tests; the browser uses the copy in `resources.pak` |
| `pyproto/google/…` | 37 | Python protobuf modules for test tooling |
| `VkICD_mock_icd.dll`, `VkLayer_khronos_validation.dll`, `angledata/*.json` | 6 | Vulkan's mock driver and validation layer, for ANGLE's tests |
| `dbghelp.dll`, `msdia140.dll` (and `dbgcore.dll`, not built) | 3 | Symbolizing crash stacks in-process; Windows has its own `dbghelp.dll` |
| `resources/accessibility/reading_mode_gdocs_helper_manifest.json` | 1 | The Reading mode Google Docs helper's manifest; the CI archive leaves it out too |

And what the CI archive lists that this build doesn't make: `chrome_renderer.dll` (a glob for a split-renderer
configuration), `eventlog_provider.dll` (helium-windows' `windows-disable-event-log`), `MEIPreload/*` (the Media
Engagement preload component, which this build doesn't download), `interactive_ui_tests.exe` and `setup.exe` (not
built), `vk_swiftshader.dll` and its `.json` (`enable_swiftshader=false`). `snapshot_blob.bin` stands in for
`v8_context_snapshot.bin`, as `make_zip.py` allows.

Not checked: that it starts. Nobody had a Windows machine; `RUN.txt` has the command.

## ARM64

The toolchain has everything an arm64 target needs: MSVC's `lib/arm64`, the SDK's `um`/`ucrt` arm64 libraries, the
`sysarm64` runtimes, and Chromium's clang has `clang_rt.*-aarch64.lib`. Chromium builds Rust's standard library from
source, so no prebuilt arm64 Rust is needed. `WIN_CPU=arm64` selects `target_cpu = "arm64"` and
`out/Release_GN_win_arm64`; everything else in the args is the same.

Two things stopped `gn gen`:

1. **`dbghelp.dll` for arm64** (`Debuggers/arm64`): see [Debuggers](#the-toolchain). Fixed by `debuggers.sh`.
2. **`mac_sdk.gni`'s assertion.** An arm64 Windows build also has an x64 toolchain, and on a Mac host Blink's
   `scripts.gni` imports `mac_sdk.gni` in every toolchain (`gperf` comes from Xcode). `mac_sdk.gni` asserts it is only
   read for macOS, the default toolchain or Android. `chromium-win-mac-host-sdk-any-toolchain.patch` (`series-win`)
   lets a Mac host building for Windows read it from any toolchain. x64 builds never hit it: their only Windows
   toolchain is the default.

While adding that patch, `04-series.sh` applied `chromium-extension-management-policy-hook.patch` a second time: once
`chromium-win-ardia-layer-calls-mac-only.patch` had edited the same lines, the reverse check that tells an applied
patch no longer recognised it. `chrome_extension_system.cc` was restored from the series base with its three patches
replayed, and `series_win.py` now records every patch it applies in `.series-win-applied` beside the tree and never
applies a recorded one again. The x64 build was linked before this and isn't affected.

## What failed and how it was fixed

In the order they happened on 2026-11-10:

1. **The network.** The MacBook was on a mobile link that swung between 60 KB/s and 15 MB/s. The first `gclient sync`
   fetched Chromium's tag and the git deps, then sat for an hour in `cipd ensure`, which downloads over one
   connection: a Windows checkout from a Mac host asks for ~95 CIPD packages, most of them test data, other platforms'
   tools and the updater's and enterprise companion's prebuilt binaries. Fixed: `target_os_only = True` (gclient
   otherwise adds the host, `mac`, to `target_os`: 43 packages left), and `gclient sync --ignore-dep-type=cipd`
   followed by `cipd ensure` on `cipd.ensure`'s 11.
2. **A prompt with no answer.** A detached `gclient sync` that inherited the launching script as stdin blocked
   reading it. Every step now runs with stdin from `/dev/null`.
3. **The toolchain's debuggers.** Visual Studio's SDK package has no Debuggers; `vs_toolchain.py` needs
   `Debuggers/x64/dbghelp.dll`. The SDK's own x64 `DbgHelp.dll` stands in (above).
4. **`gn` without a bootstrapped depot_tools** (`python3_bin_reldir.txt not found`): a fresh clone with
   `DEPOT_TOOLS_UPDATE=0` never bootstraps. `01-sync.sh` runs `ensure_bootstrap` once.
5. **`chromium-safe-storage-no-silent-reset.patch` doesn't apply**: its context is a helium-macos patch. It is Mac
   only, so its line is `mac` and Windows leaves it out; the Windows counterpart is still to write (the patch table).
6. **`base_unittests`: "hex escape sequence out of range"** in `base/i18n/rtl_unittest.cc`: Helium's domain
   substitution turned `L"\x202egoogle.com"` into `L"\x202e9oo91e.qjz9zk"`, and the escape took the `9`. Only a test;
   the Mac build never compiles it. `chromium-win-rtl-unittest-domsub.patch` (`series-win`) puts the literals back.
   With it, `base_unittests.exe` links: PE32+ x86-64, 41.6 MB.
7. **`chrome`: Dawn's Tint source generator runs Go** (`third_party/dawn/tools/golang/mac-arm64/bin/go`), which the
   first trimmed CIPD list left out. Added to `cipd.ensure`.
8. **Swap.** At siso's default parallelism (local jobs from the CPU count) on 24 GB, nine of Blink's
   `generate_bindings.py` ran at once, each with a worker per core loading the IDL database: 171 Python processes,
   13 GB of swap, load 127, and SSH stopped answering. `05-build.sh` now defaults to 8 local jobs. siso has no
   separate link pool (`SISO_LIMITS=link=…` is "unknown limits name"), so the job count bounds links too.
9. **`chrome.dll` doesn't link: two undefined symbols** from `chrome/browser/ardia`, which only the Mac builds:
    `ardia::RegisterManagementPolicyProviders` and `NewArdiaVideoOverlayWindow`. Fixed by
    `chromium-win-ardia-layer-calls-mac-only.patch`. With it, `chrome` builds.

## Moving to Chromium 158 (2026-11-18)

From 157.0.8103.38 with Helium 0.21.1 straight to 158.0.8127.36 with Helium 0.22.1, on a fresh xlarge Boat VM: sync and
toolchain 11 min (Visual Studio's channel now gives MSVC 14.52.37029, the hash stays `44da279f35`), step 3 2 min (372
patches, 16 skips, guard clean), and the x64 `chrome` build about 1 h 35 min at `JOBS=18` with no compile error.
Three Windows patches needed rebasing: `chromium-win-hosted-no-browser-shortcuts.patch` (`LoadAccelerators` now
`CHECK`s its focus manager; fuzz would have put the hook in another function), `chromium-win-reauth-app-window.patch`
(include context) and `chromium-win-autoplay-policy.patch` (158 added `can_use_device_bound_session_js_api` as the last
`CommitNavigationParams` field; `ardia_autoplay_blocked` follows it). In `//ardia/win`, `WindowOpenDisposition` values
are kCamelCase, and `TabEvents` asks for the live `PopupBlockerTabHelper` before each use: Chromium 158 made it a tab
feature that is freed before `WebContentsDestroyed`, as the Mac's TabBridge found.

## Resuming

Everything stays in the tree: the checkout, `win-toolchain/` (the unpacked download, the zip, `env.sh`), the
Helium checkouts and `out/Release_GN_win_x64`. With the scripts in a clone of this repo and a lock root
(`export AC_LOCK_ROOT=<dir>`; the Windows tree is not the protected `~/chromium-build`, so any lock root works):

```
lock() { lockf -k "$AC_LOCK_ROOT/ac-chromium.lockf" "$@" < /dev/null; }
WIN_CPU=x64 lock scripts/windows/engine/02-gn-args.sh --apply
WIN_CPU=x64 TARGETS=chrome lock scripts/windows/engine/05-build.sh --apply
WIN_CPU=x64 lock scripts/windows/engine/06-package.sh --apply
WIN_CPU=arm64 lock scripts/windows/engine/02-gn-args.sh --apply
WIN_CPU=arm64 TARGETS=chrome JOBS=16 lock scripts/windows/engine/05-build.sh --apply
WIN_CPU=arm64 lock scripts/windows/engine/06-package.sh --apply
```

16 jobs held on a 24 GB host once Blink's bindings generators were done (`05-build.sh` runs those first, at 3).

The build is incremental: a rerun compiles only what is left. Steps 1, 3 and 4 never need to run again on this tree;
step 3 refuses a second run (`.helium-stages-src`), and step 4 skips what is applied. Re-run step 2 (`02-gn-args.sh`)
and step 5 (`TARGETS=chrome 05-build.sh`) for each CPU whenever `gn_defines.sh` changes (including upgrading an existing
tree from an earlier non-official build to official ThinLTO + PGO); `02-gn-args.sh` and `05-build.sh` clear
`.ardia-chrome-built.json` before regenerating or rebuilding `chrome`, `05-build.sh` writes it only when a
`TARGETS=chrome` build finishes, and `package_win.py` refuses to pack an out dir whose `args.gn` or stamp does not
match. To start over on a new Chromium version,
follow the Mac's "Moving to a new Chromium version" (`spec/engine/build.md`) with the Windows tree, the pins in
`helium-pins.ini` here, a new `cipd.ensure` and, when `vs_toolchain.py` names a new SDK, `toolchain.sh` again.

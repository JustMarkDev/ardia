#!/usr/bin/env bash
# The engine build on a CI tree: the builders' own step scripts, pointed at the tree with AC_CHROMIUM_BUILD and
# CHROMIUM_SRC, each under the chromium lock.
#
#   tree.sh seed --platform <p> --root <dir> --generation <g>      a fresh tree: Helium at its pins, steps 1, 3 (with
#                                                                   its stamp and capture), 4, the series sync build
#                                                                   runs and 2; then writes the marker warm checks.
#                                                                   Steps 1, 3 and 4 leave a stamp in .ardia-ci-seed,
#                                                                   so a rerun skips them and the sync brings it to the
#                                                                   checkout's series before gn gen
#   tree.sh warm --platform <p> --root <dir> --generation <g>      fails fast when the tree is cold or another
#                                                                   generation
#   tree.sh build --platform <p> --root <dir> --budget-minutes <n> sync the series (sync_tree.py, sync_tree_win.py),
#                                                                   gn gen, build. Writes status= to $GITHUB_OUTPUT:
#                                                                   complete (siso ended by itself, built or failed),
#                                                                   stopped (the budget ran out and siso stopped on
#                                                                   SIGINT within 10 minutes) or killed
#                                                                   A Mac build that succeeds dates the framework now:
#                                                                   siso leaves it alone when a source changed only for
#                                                                   another OS, and engine-fresh.sh compares dates
#   tree.sh package --platform <p> --root <dir> --dest <dir>        packs as the publisher does, uploads nothing, and
#                                                                   writes <dest>/engine-key
#   tree.sh base --platform <p> --root <dir> --dest <dir>          a fresh mac or linux tree (never a seeded one):
#                                                                   Helium at its pins, steps 1, 3, the capture and 4,
#                                                                   then series-base-pack.py pack of its series base
#                                                                   into <dest>, for the Engine series base workflow
#   tree.sh release --root <dir>                                    unmounts the FUSE views the Windows build mounts
#                                                                   under the tree (the ciopfs toolchain), so neither
#                                                                   the seal nor the sticky disk's commit sees them
#
# Platforms: linux-x64, linux-arm64 and win-x64 (Linux runners, sticky disk; linux-arm64 cross-compiles against
# Chromium's Debian arm64 sysroot, which .gclient's target_cpu fetches), mac-arm64, mac-x64 and win-arm64 (macOS
# runners, Actions artifacts; a Mac host builds V8's arm64 snapshot natively, which an x64 host can't, and V8's
# clang_arm64_v8_x64 toolchain builds mac-x64's).
# gn gen runs every build (about a minute): unchanged inputs leave every command line, so nothing rebuilds, and changed
# graph inputs are picked up even when args.gn's bytes stay the same.
set -euo pipefail
cmd=${1:-}; shift || true
platform="" root="" generation="" budget=60 dest="" os="" cpu=""
while [ $# -gt 0 ]; do
  case "$1" in
    --platform) platform=$2; shift 2 ;;
    --root) root=$2; shift 2 ;;
    --generation) generation=$2; shift 2 ;;
    --budget-minutes) budget=$2; shift 2 ;;
    --dest) dest=$2; shift 2 ;;
    -h | --help) awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;;
    *) echo "tree.sh: unknown argument $1" >&2; exit 64 ;;
  esac
done
[ -n "$root" ] || { echo "tree.sh: --root is required" >&2; exit 64; }
repo=$(cd "$(dirname "$0")/../../.." && pwd)
here=$repo/scripts/engine/ci
export AC_CHROMIUM_BUILD=$root
export CHROMIUM_SRC=$root/chromium_git/chromium/src
export AC_LOCK_ROOT=$root/.locks
export DEPOT_TOOLS_UPDATE=0
export PYTHONDONTWRITEBYTECODE=1
mkdir -p "$AC_LOCK_ROOT"
case "$cmd:$platform" in
  release:*) platform=none ;;
esac
case "$platform" in
  none) ;;
  linux-x64) os=linux cpu=x64 base=$root/series-base-linux-x64 key_platform=linux out=out/Release_GN_linux_x64
    export AC_TARGET_OS=linux AC_TARGET_CPU=x64 ;;
  linux-arm64) os=linux cpu=arm64 base=$root/series-base-linux-arm64 key_platform=linux out=out/Release_GN_linux_arm64
    export AC_TARGET_OS=linux AC_TARGET_CPU=arm64 ;;
  win-x64) os=win base=$root/series-base key_platform=win out=out/Release_GN_win_x64
    export WIN_CPU=x64 ;;
  win-arm64) os=win base=$root/series-base key_platform=win out=out/Release_GN_win_arm64
    export WIN_CPU=arm64 ;;
  mac-arm64) os=mac cpu=arm64 base=$root/series-base key_platform=macos out=out/Release_GN_arm64
    export AC_TARGET_OS=mac AC_TARGET_CPU=arm64 ;;
  mac-x64) os=mac cpu=x64 base=$root/series-base-mac-x64 key_platform=macos out=out/Release_GN_x64
    export AC_TARGET_OS=mac AC_TARGET_CPU=x64 ;;
  *) echo "tree.sh: unknown platform $platform" >&2; exit 64 ;;
esac
cpus=$(getconf _NPROCESSORS_ONLN)
locked() { "$repo/scripts/agent/locked" chromium --wait 60 -- "$@"; }
command -v timeout >/dev/null || export PATH="$here/bin:$PATH"

pin() {
  awk -F' *= *' -v s="[$2]" -v k="$3" '/^\[/ { c = $0 } c == s && $1 == k { print $2 }' "$1"
}

depot_tools() {
  if [ ! -x "$root/depot_tools/gclient" ]; then
    rm -rf "$root/depot_tools"
    git clone -q --depth=1 https://chromium.googlesource.com/chromium/tools/depot_tools.git "$root/depot_tools"
  fi
  if [ ! -f "$root/depot_tools/python3_bin_reldir.txt" ] || [ ! -x "$root/depot_tools/.cipd_bin/luci-auth" ]; then
    "$root/depot_tools/ensure_bootstrap" </dev/null
  fi
  [ -x "$root/depot_tools/.cipd_bin/luci-auth" ] || { echo "tree.sh: depot_tools' CIPD tools didn't install" >&2; exit 1; }
  export PATH="$root/depot_tools:$root/depot_tools/.cipd_bin:$PATH"
}

clone_pinned() {
  local pins=$1 section=$2 dir=$3 url commit
  url=$(pin "$pins" "$section" url)
  commit=$(pin "$pins" "$section" commit)
  [ -n "$url" ] && [ -n "$commit" ] || { echo "tree.sh: $pins has no [$section] url and commit" >&2; exit 1; }
  if [ "$(git -C "$dir" rev-parse HEAD 2>/dev/null)" != "$commit" ]; then
    rm -rf "$dir"
    git init -q "$dir"
    git -C "$dir" fetch -q --depth=1 "$url" "$commit"
    git -C "$dir" checkout -q --detach FETCH_HEAD
    git -C "$dir" submodule update -q --init --depth=1 2>/dev/null || true
  fi
}

seed_step() {
  local name=$1; shift
  if [ -f "$root/.ardia-ci-seed/$name" ]; then echo "tree.sh: seed step $name already done"; return 0; fi
  "$@"
  mkdir -p "$root/.ardia-ci-seed" && touch "$root/.ardia-ci-seed/$name"
}

fresh_series_tree() {
  local pins=$repo/engine/patches/build/helium-pins.ini
  clone_pinned "$pins" helium-chromium "$root/helium"
  if [ "$os" = mac ]; then clone_pinned "$pins" helium-macos "$root/helium-macos"; else clone_pinned "$pins" helium-linux "$root/helium-linux"; fi
  depot_tools
  seed_step sync locked "$repo/engine/patches/build/01-sync.sh" --apply
  seed_step helium locked python3 "$repo/scripts/engine/run-step3.py" --platform "$os" --apply
  seed_step capture locked python3 "$repo/scripts/engine/run-capture.py" --platform "$os"
  seed_step series locked "$repo/engine/patches/build/04-series.sh" --apply
}

sync_series() {
  if [ "$os" = win ]; then
    python3 -I "$here/sync_tree_win.py" --src "$CHROMIUM_SRC" --build-root "$root"
  else
    python3 -I "$here/sync_tree.py" --src "$CHROMIUM_SRC" --base "$base" --platform "$os" --cpu "$cpu"
  fi
}

bounded() {
  local code=0
  timeout -s INT -k 600 "$((budget * 60))" "$@" || code=$?
  case "$code" in
    124) echo "status=stopped" >>"${GITHUB_OUTPUT:-/dev/null}"; echo "::warning::the build stopped at its ${budget}-minute budget"; exit 3 ;;
    137) echo "status=killed" >>"${GITHUB_OUTPUT:-/dev/null}"; echo "::error::siso didn't stop within 10 minutes of SIGINT and was killed"; exit 1 ;;
  esac
  echo "status=complete" >>"${GITHUB_OUTPUT:-/dev/null}"
  return "$code"
}

metal_toolchain() {
  "$repo/scripts/ci/metal-toolchain.sh" || exit 1
}
[ "$os" != mac ] || case "$cmd" in seed | base | build | instrument | package) metal_toolchain ;; esac

win_packages() {
  local package missing=0
  for package in msitools librsvg2-bin python3-pil fuse3 libfuse2t64; do
    dpkg-query -W -f '${Status}\n' "$package" 2>/dev/null | grep -x 'install ok installed' >/dev/null || missing=1
  done
  [ "$missing" = 1 ] || return 0
  sudo apt-get update -qq --allow-releaseinfo-change
  sudo apt-get install -y -qq msitools librsvg2-bin python3-pil git curl unzip zip patch fuse3 libfuse2t64 >/dev/null
}
[ "$platform" != win-x64 ] || case "$cmd" in seed | build | instrument | package) win_packages ;; esac

cross_binutils() {
  [ "$(uname -m)" != aarch64 ] || return 0
  command -v aarch64-linux-gnu-strip >/dev/null && command -v aarch64-linux-gnu-objcopy >/dev/null && return 0
  sudo apt-get update -qq --allow-releaseinfo-change
  sudo apt-get install -y -qq binutils-aarch64-linux-gnu >/dev/null
}
[ "$platform" != linux-arm64 ] || case "$cmd" in build | instrument | package) cross_binutils ;; esac

prune_win_toolchain() {
  [ -d "$root/win-toolchain" ] || return 0
  rm -rf \
    "$root/win-toolchain/cache" \
    "$root/win-toolchain/msvc" \
    "$root/win-toolchain/zips" \
    "$root/win-toolchain/dbgeng" \
    "$root/win-toolchain/msvc-wine" \
    "$root/win-toolchain/package.log"
}

case "$cmd" in
  seed)
    [ -n "$generation" ] || { echo "tree.sh: --generation is required" >&2; exit 64; }
    mkdir -p "$root"
    if [ -f "$root/.ardia-ci-tree.json" ]; then
      echo "tree.sh: $root is already seeded; build resumes it"
      exit 0
    fi
    case "$os" in
      mac | linux)
        fresh_series_tree
        sync_series
        locked "$repo/engine/patches/build/02-gn-args.sh" --apply
        ;;
      win)
        win=$repo/scripts/windows/engine
        clone_pinned "$win/helium-pins.ini" helium-chromium "$root/helium"
        clone_pinned "$win/helium-pins.ini" helium-windows "$root/helium-windows"
        depot_tools
        if [ ! -f "$root/.ardia-ci-seed/sync" ]; then
          if ! locked "$win/01-sync.sh" --apply </dev/null; then
            [ -d "$CHROMIUM_SRC/.git" ] || { echo "tree.sh: the first Windows checkout failed before its hooks" >&2; exit 1; }
            echo "tree.sh: the first checkout's toolchain hooks fail until toolchain.sh has run (01-sync.sh says so); running it next"
          fi
          locked "$win/toolchain.sh" --apply </dev/null
          seed_step sync locked "$win/01-sync.sh" --apply </dev/null
        fi
        prune_win_toolchain
        seed_step helium locked python3 "$win/03-helium.py" --apply </dev/null
        seed_step series locked "$win/04-series.sh" --apply </dev/null
        sync_series
        locked "$win/02-gn-args.sh" --apply </dev/null
        ;;
    esac
    python3 -I -c 'import json,sys; print(json.dumps({"platform": sys.argv[1], "generation": sys.argv[2]}))' \
      "$platform" "$generation" >"$root/.ardia-ci-tree.json"
    ;;
  base)
    [ -n "$dest" ] || { echo "tree.sh: --dest is required" >&2; exit 64; }
    case "$os" in mac | linux) ;; *) echo "tree.sh: base packs only mac and linux trees" >&2; exit 64 ;; esac
    [ ! -e "$root/.ardia-ci-tree.json" ] || { echo "tree.sh: $root is a seeded tree; base needs a fresh one" >&2; exit 64; }
    [ ! -e "$root/.ardia-ci-seed" ] || { echo "tree.sh: $root holds another run's steps; base needs a fresh one" >&2; exit 64; }
    mkdir -p "$root" "$dest"
    fresh_series_tree
    locked python3 "$repo/scripts/engine/series-base-pack.py" pack --platform "$os" --cpu "$cpu" --base "$base" --src "$CHROMIUM_SRC" --dest "$dest"
    ;;
  warm)
    marker=$root/.ardia-ci-tree.json
    [ -f "$marker" ] || { echo "::error::the $platform tree is cold: a maintainer runs the Engine seed workflow"; exit 1; }
    python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); sys.exit(0 if d.get("generation")==sys.argv[2] and d.get("platform")==sys.argv[3] else 1)' \
      "$marker" "$generation" "$platform" || { echo "::error::the $platform tree is another generation: reseed it"; exit 1; }
    ;;
  build | instrument)
    sync_series
    if [ "$cmd" = instrument ]; then
      export AC_PGO_PHASE=1 GN_OUT_CONFIGS=PGO_Instrument
    fi
    if [ "$os" = mac ] && [ "$cmd" = instrument ]; then
      bounded "$repo/scripts/agent/engine-build" --as ci --wait 60 --synced --out-dir "$GN_OUT_CONFIGS" --pgo-phase 1 chrome
    elif [ "$os" = mac ]; then
      bounded "$repo/scripts/agent/engine-build" --as ci --wait 60 --synced --write-args chrome_framework
      touch -c "$CHROMIUM_SRC/$out/Chromium Framework.framework/Versions/Current/Chromium Framework"
    elif [ "$os" = win ]; then
      if [ -f "$root/.ardia-ci-tree.json" ]; then
        prune_win_toolchain
        rm -rf "$root/package"
      fi
      locked "$repo/scripts/windows/engine/02-gn-args.sh" --apply </dev/null
      TARGETS=chrome JOBS=$cpus BINDINGS_JOBS=4 bounded "$repo/scripts/agent/locked" chromium --wait 60 -- \
        "$repo/scripts/windows/engine/05-build.sh" --apply </dev/null
    else
      locked "$repo/engine/patches/build/02-gn-args.sh" --apply
      bounded "$repo/scripts/agent/locked" chromium --wait 60 -- "$repo/engine/patches/build/05-build.sh" --apply
    fi
    ;;
  package)
    [ -n "$dest" ] || { echo "tree.sh: --dest is required" >&2; exit 64; }
    mkdir -p "$dest"
    "$repo/engine/engine-key.sh" --platform "$key_platform" >"$dest/engine-key"
    case "$os" in
      mac) "$repo/scripts/publish-engine.sh" --dry-run --cpu "$cpu" --out "$dest/publish" "$CHROMIUM_SRC/$out/Chromium Framework.framework"
        find "$dest/publish" -maxdepth 1 -type f \( -name '*.tar.xz' -o -name '*.sha256' -o -name '*.txt' \) -exec mv {} "$dest/" \;
        rm -rf "$dest/publish" ;;
      linux) "$repo/scripts/linux/publish-engine.sh" --out "$CHROMIUM_SRC/$out" --source "$repo" --cpu "$cpu" --dest "$dest/publish"
        find "$dest/publish" -maxdepth 1 -type f -exec mv {} "$dest/" \;
        rm -rf "$dest/publish" ;;
      win)
        (
          pkg_work=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/package-work.XXXXXX")
          trap 'rm -rf "$root/package" "$pkg_work"' EXIT
          rm -rf "$root/package"
          ln -s "$pkg_work" "$root/package"
          PACKAGE_DIR=$dest/publish locked "$repo/scripts/windows/engine/06-package.sh" --apply </dev/null
        )
        find "$dest/publish" -maxdepth 1 -type f \( -name '*.zip' -o -name SHA256SUMS \) -exec mv {} "$dest/" \;
        rm -rf "$dest/publish" ;;
    esac
    ;;
  release)
    [ "$(uname -s)" = Linux ] || exit 0
    awk -v r="$root/" 'index($2, r) == 1 && $3 ~ /^fuse/ { print $2 }' /proc/mounts | sort -r | while read -r mount; do
      fusermount -u "$mount" 2>/dev/null || fusermount3 -u "$mount" 2>/dev/null || sudo umount "$mount" || sudo umount -l "$mount"
      echo "tree.sh: unmounted $mount"
    done
    left=$(awk -v r="$root/" 'index($2, r) == 1 { print $2 }' /proc/mounts)
    [ -z "$left" ] || { echo "::error::still mounted under the tree: $left"; exit 1; }
    ;;
  *) echo "usage: tree.sh seed|base|warm|build|instrument|package|release (--help)" >&2; exit 64 ;;
esac

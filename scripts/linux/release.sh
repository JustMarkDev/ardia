#!/usr/bin/env bash
set -euo pipefail
usage='usage: scripts/linux/release.sh <version> [--cpu x64|arm64] [--engine exact|nearest|<dir>] [--app-lib <path>] [--ubo-dir <dir>] [--update-verify <path>] [--out <dir>] [--update-key <pem>] [--defer-flatpak-bundle <repo-dir> | --flatpak-only <repo-dir> | --external-flatpak] [--allow-dirty] [--skip-smoke]

Builds the Linux GPUI release of Ardia <version> (a -nightly.<n> version is
a nightly), the Linux counterpart of scripts/release.sh: it fetches the engine,
builds libardia_app.so from crates/ardia-app-host with ARDIA_RELEASE_VERSION,
fetches the pinned ardia CLI,
builds lib/ardia/ardia-update-verify (scripts/linux/update-verify.sh), prepares
uBlock Origin via crates/ardia-app/resources/ubo.sh, packages
Ardia-<version>-linux-<cpu>.tar.xz with lib/ardia/VERSION and the CLI, with
Ardia-<version>-linux-<cpu>-symbols.tar.xz (the app library'"'"'s symbols by build ID,
scripts/linux/app_symbols.py, from the .debug file beside --app-lib), and the
same build as Ardia-<version>-linux-<cpu>.deb and .AppImage and, from the
tarball, Ardia-<version>-linux-<cpu>.rpm (unsigned: scripts/linux/rpm/sign-release.sh
signs it and writes its dnf and zypper repository) and the Flatpak bundle
Ardia-<version>-linux-<cpu>.flatpak (dev.ardia.Ardia), writes
ardia-bin-<version>.src.tar.gz (the Arch PKGBUILD and .SRCINFO pinned to that
tarball), the .sha256 files and provenance.txt, runs scripts/linux/smoke-gpui.mjs
on the tarball, the .deb, the .rpm and the AppImage, and writes the self-update
manifest Ardia-<version>-linux-update.txt (scripts/linux/sign-update.mjs).

  --cpu x64|arm64      target CPU (default x64, build on the matching host)
  --engine exact       the published engine of this commit'"'"'s engine key (default)
  --engine nearest     the published engine of this commit'"'"'s engine key, or else the
                       nearest earlier one (only that fallback is a test build)
  --engine DIR         an engine dir or Chromium out dir, read only
  --app-lib FILE       prebuilt libardia_app_host.so (default: build crates/ardia-app-host)
  --ubo-dir DIR        prepared uBlock Origin directory (default: scripts/linux/fetch-ubo.sh)
  --update-verify FILE prebuilt ardia-update-verify (default: scripts/linux/update-verify.sh)
  --out DIR            where the assets go (default dist/<version>/linux)
  --update-key PEM     sign the manifest with this Ed25519 private key
  --defer-flatpak-bundle DIR
                       export the Flatpak OSTree repository to DIR instead of
                       running flatpak build-bundle synchronously
  --flatpak-only DIR   stage the same release inputs and export only the Flatpak repository
  --external-flatpak   package the other formats while a separate job builds the Flatpak
  --ci-lane tar|deb|rpm|appimage
                       build one native lane for external verification and assembly
  --allow-dirty        build with uncommitted changes (a test build, never a release)
  --skip-smoke         skip scripts/linux/smoke-gpui.mjs
  -h, --help           show this help'

die() { echo "release.sh: $*" >&2; exit 1; }
warn() { echo "warning: $*" >&2; }

bg_pids=()
srcpkg=""
stage_dir=""
start_bg() {
  local log="$1"
  shift
  python3 -I -c 'import os, sys; os.setsid(); os.execvp(sys.argv[1], sys.argv[1:])' "$@" >"$log" 2>&1 &
  bg_pid=$!
  bg_pids+=("$bg_pid")
}
clear_bg() {
  local drop="$1" pid kept=()
  for pid in "${bg_pids[@]+"${bg_pids[@]}"}"; do
    [ "$pid" = "$drop" ] || kept+=("$pid")
  done
  bg_pids=("${kept[@]+"${kept[@]}"}")
}
stop_bg_group() {
  local pgid="$1"
  kill -TERM -- -"$pgid" 2>/dev/null || kill -TERM "$pgid" 2>/dev/null || true
  for _ in $(seq 1 50); do
    pgrep -g "$pgid" >/dev/null 2>&1 || break
    sleep 0.1
  done
  if pgrep -g "$pgid" >/dev/null 2>&1; then
    kill -KILL -- -"$pgid" 2>/dev/null || kill -KILL "$pgid" 2>/dev/null || true
    for _ in $(seq 1 20); do
      pgrep -g "$pgid" >/dev/null 2>&1 || break
      sleep 0.1
    done
  fi
  wait "$pgid" 2>/dev/null || true
}
cleanup_linux_release() {
  local pid
  for pid in "${bg_pids[@]+"${bg_pids[@]}"}"; do
    stop_bg_group "$pid"
  done
  [ -z "$srcpkg" ] || rm -rf "$srcpkg"
  [ -z "$stage_dir" ] || rm -rf "$stage_dir"
}
trap cleanup_linux_release EXIT

cpu=x64
version=""
engine_mode=exact
app_lib=""
ubo_dir=""
update_verify=""
out=""
defer_flatpak_repo=""
flatpak_mode=all
lane=all
allow_dirty=0
skip_smoke=0
update_key=${LINUX_UPDATE_KEY_FILE:-}
while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help) echo "$usage"; exit 0 ;;
    --cpu) [ $# -ge 2 ] || die "--cpu needs x64 or arm64"; cpu=$2; shift 2 ;;
    --engine) [ $# -ge 2 ] || die "--engine needs exact, nearest or a directory"; engine_mode=$2; shift 2 ;;
    --app-lib) [ $# -ge 2 ] || die "--app-lib needs a file"; app_lib=$2; shift 2 ;;
    --ubo-dir) [ $# -ge 2 ] || die "--ubo-dir needs a directory"; ubo_dir=$2; shift 2 ;;
    --update-verify) [ $# -ge 2 ] || die "--update-verify needs a file"; update_verify=$2; shift 2 ;;
    --out) [ $# -ge 2 ] || die "--out needs a directory"; out=$2; shift 2 ;;
    --update-key) [ $# -ge 2 ] || die "--update-key needs a PEM file"; update_key=$2; shift 2 ;;
    --defer-flatpak-bundle|--flatpak-only|--external-flatpak)
      [ "$flatpak_mode" = all ] || die "choose one Flatpak mode"
      flatpak_mode=$1
      shift
      if [ "$flatpak_mode" != --external-flatpak ]; then
        [ -n "${1:-}" ] || die "$flatpak_mode needs a directory"
        defer_flatpak_repo=$1
        shift
      fi
      ;;
    --ci-lane)
      case ${2:-} in tar|deb|rpm|appimage) lane=$2 ;; *) die "invalid --ci-lane" ;; esac
      shift 2 ;;
    --allow-dirty) allow_dirty=1; shift ;;
    --skip-smoke) skip_smoke=1; shift ;;
    -*) echo "$usage" >&2; exit 64 ;;
    *) [ -z "$version" ] || { echo "$usage" >&2; exit 64; }; version=$1; shift ;;
  esac
done
[ -n "$version" ] || { echo "$usage" >&2; exit 64; }
if [ "$lane" != all ]; then
  [ "$skip_smoke" = 1 ] && [ "$flatpak_mode" = --external-flatpak ] && [ -z "$update_key" ] || die "--ci-lane requires external smoke, Flatpak and signing"
  [ -n "$out" ] && [ ! -e "$out" ] || die "--ci-lane requires a fresh --out directory"
fi
case $cpu in
  x64) suffix=""; engine_arch=linux-x86_64; arch_flag=--package ;;
  arm64) suffix=-arm64; engine_arch=linux-arm64; arch_flag=--arm64-package ;;
  *) die "--cpu needs x64 or arm64" ;;
esac
if [ -n "$update_key" ]; then
  [ -f "$update_key" ] || die "no update signing key at $update_key"
  update_key=$(cd "$(dirname "$update_key")" && pwd -P)/$(basename "$update_key")
fi
if [ -n "$app_lib" ]; then
  [ -f "$app_lib" ] || die "no app library at $app_lib"
  app_lib=$(cd "$(dirname "$app_lib")" && pwd -P)/$(basename "$app_lib")
fi
if [ -n "$ubo_dir" ]; then
  [ -d "$ubo_dir" ] || die "no uBlock Origin directory at $ubo_dir"
  ubo_dir=$(cd "$ubo_dir" && pwd -P)
fi
if [ -n "$update_verify" ]; then
  [ -x "$update_verify" ] || die "no executable ardia-update-verify at $update_verify"
  update_verify=$(cd "$(dirname "$update_verify")" && pwd -P)/$(basename "$update_verify")
fi

root=$(cd "$(dirname "$0")/../.." && pwd -P)
. "$root/scripts/lib/releases.sh"
channel=$(channel_of "$version") || exit 1
cd "$root"

project_version=$(app_version)
[ "$project_version" = "$version" ] \
  || die "version.env's ARDIA_VERSION is '$project_version', not $version: the Linux release follows the macOS release of the same version"
notes="apps/site/src/content/release-notes/$version.md"
[ -f "$notes" ] || die "no release notes: write $notes first"

release_inputs=(version.env crates third_party/gpui Cargo.toml Cargo.lock packages/core-rs engine scripts/linux
  scripts/lib/cargo-path.sh apps/cli/install.sh apps/browser/official-plugins.json scripts/release/official-plugins.py)
dirty=$(git status --porcelain -- "${release_inputs[@]}") || die "git status failed, so the release inputs can't be shown to be committed"
if [ -n "$dirty" ]; then
  echo "$dirty" >&2
  [ "$allow_dirty" = 1 ] || die "uncommitted changes in the release inputs (above): ${release_inputs[*]}"
  warn "building with the uncommitted changes above: a test build, never a release"
fi

for tool in node python3 sha256sum tar xz git dpkg-deb readelf; do
  command -v "$tool" >/dev/null || die "$tool is required"
done
node scripts/lib/release-note.mjs "$notes" headline >/dev/null \
  || die "$notes: its frontmatter doesn't read (above)"

release_output_entry() {
  case $1 in
    provenance.txt|.ardia-linux-release|app-lib-build.log|plugin-host-build.log|plugin-launcher-build.log|update-verify.log|ubo.log|package-build.log|rpm-build.log|flatpak-build.log|smoke|smoke-deb|smoke-rpm|smoke-appimage) return 0 ;;
    Ardia-*-linux-${cpu}.tar.xz|Ardia-*-linux-${cpu}.tar.xz.sha256) return 0 ;;
    Ardia-*-linux-${cpu}.deb|Ardia-*-linux-${cpu}.deb.sha256|Ardia-*-linux-${cpu}.AppImage|Ardia-*-linux-${cpu}.AppImage.sha256) return 0 ;;
    Ardia-*-linux-${cpu}.rpm|Ardia-*-linux-${cpu}.rpm.sha256|Ardia-*-linux-${cpu}.flatpak|Ardia-*-linux-${cpu}.flatpak.sha256) return 0 ;;
    ardia-bin-*.src.tar.gz|ardia-bin-*.src.tar.gz.sha256) return 0 ;;
    ardia-cli-*-linux-${cpu}.tar.gz|ardia-cli-*-linux-${cpu}.tar.gz.sha256) return 0 ;;
    Ardia-*-linux-${cpu}-symbols.tar.xz|Ardia-*-linux-${cpu}-symbols.tar.xz.sha256|.Ardia-*-linux-${cpu}-symbols.tar.xz.partial) return 0 ;;
    Ardia-*-linux${suffix}-update.txt|Ardia-*-linux${suffix}-update.txt.sig) return 0 ;;
    ardia-rpm${suffix}-repodata-*) return 0 ;;
  esac
  return 1
}

if [ "$flatpak_mode" = --flatpak-only ]; then
  [ -n "$out" ] && [ ! -e "$out" ] || die "--flatpak-only requires a fresh --out directory"
fi
out=${out:-$root/dist/$version/linux$suffix}
if [ -e "$out" ]; then
  [ -d "$out" ] || die "$out is not a directory"
  if [ -n "$(ls -A "$out")" ]; then
    [ -f "$out/provenance.txt" ] || [ -f "$out/.ardia-linux-release" ] || die "$out is neither empty nor an earlier Linux release output (no provenance.txt or .ardia-linux-release): choose another --out"
    while IFS= read -r -d '' entry; do
      release_output_entry "${entry##*/}" || die "$out holds ${entry##*/}, which a Linux release build never writes: move it away or choose another --out"
    done < <(find "$out" -mindepth 1 -maxdepth 1 -print0)
  fi
  rm -rf "$out"
fi
mkdir -p "$out"
: >"$out/.ardia-linux-release"
out=$(cd "$out" && pwd -P)
package_name="Ardia-$version-linux-${cpu}.tar.xz"
deb_name="Ardia-$version-linux-${cpu}.deb"
rpm_name="Ardia-$version-linux-${cpu}.rpm"
flatpak_name="Ardia-$version-linux-${cpu}.flatpak"
appimage_name="Ardia-$version-linux-${cpu}.AppImage"
cli_name="ardia-cli-$version-linux-${cpu}.tar.gz"
symbols_name="Ardia-$version-linux-${cpu}-symbols.tar.xz"
srcpkg_name="ardia-bin-$version$suffix.src.tar.gz"
update_name="Ardia-$version-linux${suffix}-update.txt"
export SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct)}

echo "==> Engine ($engine_mode)"
case "$engine_mode" in
  exact) engine=$(packages/ardiacore/scripts/fetch-engine.sh --arch "$engine_arch") || die "no published Linux engine for this commit's engine key: publish it with scripts/linux/publish-engine.sh --upload" ;;
  nearest) engine=$(packages/ardiacore/scripts/fetch-engine.sh --arch "$engine_arch" --nearest) || die "no published Linux engine near this commit's engine key" ;;
  "") die "--engine needs exact, nearest or a directory" ;;
  *) [ -d "$engine_mode" ] || die "--engine $engine_mode is neither exact, nearest nor a directory"; engine=$(cd "$engine_mode" && pwd -P) ;;
esac
head_key=$(engine/engine-key.sh --platform linux) || die "couldn't compute this commit's engine key (engine/engine-key.sh --platform linux)"
manifest_field() {
  python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1])).get(sys.argv[2]) or "")' "$engine/manifest.json" "$1" 2>/dev/null || true
}
engine_key=""
chromium_version=""
engine_commit=""
if [ -f "$engine/manifest.json" ]; then
  engine_key=$(manifest_field engine_key)
  chromium_version=$(manifest_field chromium_version)
  engine_commit=$(manifest_field source_commit)
elif [ -f "$engine/../../chrome/VERSION" ]; then
  chromium_version=$(awk -F= '{ v[$1] = $2 } END { print v["MAJOR"] "." v["MINOR"] "." v["BUILD"] "." v["PATCH"] }' "$engine/../../chrome/VERSION")
fi
exact=0
python3 -I scripts/linux/runtime_files.py serves --cpu "$cpu" --engine "$engine" --key "$head_key" && exact=1
engine_label=${engine_key:0:12}
engine_label=${engine_label:-"without a manifest"}
if [ "$exact" = 1 ]; then
  echo "    engine $engine_label (exact), Chromium ${chromium_version:-unknown}: $engine"
else
  [ "$engine_mode" = exact ] && die "the fetched engine names engine key '${engine_key:-none}', not this commit's $head_key"
  warn "the engine ($engine_label, Chromium ${chromium_version:-unknown}) isn't this commit's ${head_key:0:12}: a test build, not a release"
fi

if [ -z "$app_lib" ]; then
  echo "==> GPUI app library (crates/ardia-app-host)"
  app_lib=$(ARDIA_RELEASE_VERSION="$version" scripts/linux/build-gpui.sh app-lib --cpu "$cpu" 2>"$out/app-lib-build.log") \
    || { tail -40 "$out/app-lib-build.log" >&2; die "building libardia_app_host.so failed ($out/app-lib-build.log)"; }
  [ -f "$app_lib" ] || die "the build left no $app_lib"
fi

echo "==> ardia command (pinned in apps/browser/official-plugins.json)"
cli_args=()
python3 -I scripts/release/official-plugins.py check >/dev/null
if [ "$cpu" = arm64 ] && ! python3 -I scripts/release/official-plugins.py published cli linux-arm64-standalone; then
  warn "the pinned CLI has no Linux arm64 release yet"
else
  python3 -I scripts/release/official-plugins.py ${OFFICIAL_PLUGINS_FROM:+--from "$OFFICIAL_PLUGINS_FROM"} linux-cli --cpu "$cpu" "$version" "$out/$cli_name" \
    || die "the pinned ardia command couldn't be fetched and verified"
  cli_args=(--cli "$out/$cli_name")
fi

if [ -z "$update_verify" ]; then
  echo "==> ardia-update-verify (packages/core-rs)"
  update_verify=$(scripts/linux/update-verify.sh --cpu "$cpu" 2>"$out/update-verify.log") \
    || { tail -20 "$out/update-verify.log" >&2; die "building ardia-update-verify failed ($out/update-verify.log)"; }
fi

if [ -z "$ubo_dir" ]; then
  echo "==> uBlock Origin"
  ubo_dir=$(scripts/linux/fetch-ubo.sh 2>"$out/ubo.log") \
    || { tail -20 "$out/ubo.log" >&2; die "preparing uBlock Origin failed ($out/ubo.log)"; }
fi

echo "==> Package"
stage_dir=$(mktemp -d)
stage_root="$stage_dir/ardia"
stage_args=(
  --out "$engine"
  --app-lib "$app_lib"
  --content-blocker "$ubo_dir"
  --version "$version"
  --cpu "$cpu"
  --update-verify "$update_verify"
  --stage-only "$stage_root"
)
python3 scripts/linux/package.py "${stage_args[@]}" "${cli_args[@]}" >/dev/null
if [ "$flatpak_mode" = --flatpak-only ]; then
  python3 scripts/linux/linux_formats.py from-dir --cpu "$cpu" --dir "$stage_root" --version "$version" --flatpak-repo "$defer_flatpak_repo"
  exit 0
fi
pack=(python3 scripts/linux/package.py --from-stage "$stage_root" --version "$version" --cpu "$cpu")
if [ "$lane" != all ]; then
  pack+=(--ready-dir "$out")
fi
builds_lane() {
  [ "$lane" = all ] || [ "$lane" = "$1" ]
}
formats=()
built_names=()
if builds_lane tar; then
  formats+=(--destination "$out/$package_name")
  built_names+=("$package_name")
fi
if builds_lane deb; then
  formats+=(--deb "$out/$deb_name")
  built_names+=("$deb_name")
fi
if builds_lane appimage; then
  formats+=(--appimage "$out/$appimage_name")
  built_names+=("$appimage_name")
fi
pkg_pid=""
if [ "${#formats[@]}" -gt 0 ]; then
  start_bg "$out/package-build.log" "${pack[@]}" "${formats[@]}"
  pkg_pid="$bg_pid"
fi
rpm_dropped=""
drop_rpm() {
  rpm_dropped=$1
  rm -f "$out/$rpm_name" "$out/$rpm_name.sha256"
  warn "the .rpm is left out of this release: $1"
}
missing_rpm_tools=""
for tool in rpmbuild rpm rpm2cpio cpio; do
  command -v "$tool" >/dev/null || missing_rpm_tools+=" $tool"
done
rpm_pid=""
if [ -n "$missing_rpm_tools" ] && builds_lane rpm; then
  drop_rpm "building it needs${missing_rpm_tools}"
elif builds_lane rpm; then
  start_bg "$out/rpm-build.log" timeout -k 1m 10m "${pack[@]}" --rpm "$out/$rpm_name"
  rpm_pid="$bg_pid"
fi
flatpak_built=1
flatpak_pid=""
if [ "$flatpak_mode" = --external-flatpak ]; then
  defer_flatpak_repo="linux-flatpak-export-$cpu"
elif command -v flatpak >/dev/null && command -v flatpak-builder >/dev/null; then
  if [ -n "$defer_flatpak_repo" ]; then
    if [ -e "$defer_flatpak_repo" ]; then
      [ -d "$defer_flatpak_repo" ] || die "--defer-flatpak-bundle $defer_flatpak_repo is not a directory"
      if [ -n "$(ls -A "$defer_flatpak_repo")" ]; then
        [ -f "$defer_flatpak_repo/config" ] && [ -d "$defer_flatpak_repo/objects" ] \
          || die "--defer-flatpak-bundle $defer_flatpak_repo is neither empty nor a Flatpak OSTree repository"
      fi
      rm -rf "$defer_flatpak_repo"
    fi
    start_bg "$out/flatpak-build.log" timeout -k 1m 20m python3 scripts/linux/linux_formats.py from-dir --cpu "$cpu" --dir "$stage_root" --version "$version" --flatpak-repo "$defer_flatpak_repo"
  else
    start_bg "$out/flatpak-build.log" timeout -k 1m 20m python3 scripts/linux/linux_formats.py from-dir --cpu "$cpu" --dir "$stage_root" --version "$version" --flatpak "$out/$flatpak_name"
  fi
  flatpak_pid="$bg_pid"
else
  flatpak_built=0
  warn "flatpak or flatpak-builder is not installed: the release goes without the Flatpak"
fi
pkg_rc=0
if [ -n "$pkg_pid" ]; then
  wait "$pkg_pid" || pkg_rc=$?
  clear_bg "$pkg_pid"
fi
if [ "$pkg_rc" != 0 ]; then
  cat "$out/package-build.log" >&2
  die "packaging ${built_names[*]} failed ($out/package-build.log)"
fi
if builds_lane tar; then
  srcpkg=$(mktemp -d)
  scripts/linux/arch/update-pkgbuild.sh "$version" "$arch_flag" "$out/$package_name" --out "$srcpkg/ardia-bin" >/dev/null \
    || die "writing the Arch PKGBUILD for $package_name failed (above)"
  tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$SOURCE_DATE_EPOCH" -C "$srcpkg" -cf - ardia-bin \
    | gzip -n -9 > "$out/$srcpkg_name"
  rm -rf "$srcpkg"
  srcpkg=""
  built_names+=("$srcpkg_name")
fi
if [ -n "$rpm_pid" ]; then
  rpm_rc=0
  wait "$rpm_pid" || rpm_rc=$?
  clear_bg "$rpm_pid"
  if [ "$rpm_rc" != 0 ]; then
    tail -20 "$out/rpm-build.log" >&2
    if [ "$rpm_rc" = 124 ] || [ "$rpm_rc" = 137 ]; then
      drop_rpm "building it took over 10 minutes or was killed (rpm-build.log)"
    else
      drop_rpm "building it failed (rpm-build.log)"
    fi
  fi
fi
if [ -n "$flatpak_pid" ]; then
  flatpak_rc=0
  wait "$flatpak_pid" || flatpak_rc=$?
  clear_bg "$flatpak_pid"
  if [ "$flatpak_rc" != 0 ]; then
    { [ "$flatpak_rc" = 124 ] || [ "$flatpak_rc" = 137 ]; } && echo "release.sh: stopped after 20 minutes or killed" >>"$out/flatpak-build.log"
    flatpak_built=0
    rm -f "$out/$flatpak_name"
    [ -z "$defer_flatpak_repo" ] || rm -rf "$defer_flatpak_repo"
    tail -20 "$out/flatpak-build.log" >&2
    warn "building the Flatpak failed ($out/flatpak-build.log): the release goes without it"
  fi
fi
rm -rf "$stage_dir"
stage_dir=""
[ ${#cli_args[@]} -eq 0 ] || built_names+=("$cli_name")
symbols_dropped=""
if builds_lane tar; then
  if [ -f "$app_lib.debug" ]; then
    python3 -I scripts/linux/app_symbols.py pack "$out/$symbols_name" "$app_lib" >/dev/null \
      || die "packing the app library's symbols into $symbols_name failed (above)"
    built_names+=("$symbols_name")
  else
    symbols_dropped="no $app_lib.debug beside the app library (scripts/linux/build-gpui.sh writes it)"
    warn "$symbols_name is left out: $symbols_dropped"
  fi
fi
if builds_lane rpm && [ -z "$rpm_dropped" ]; then built_names+=("$rpm_name"); fi
[ "$flatpak_built" = 0 ] || [ -n "$defer_flatpak_repo" ] || built_names+=("$flatpak_name")
for built in "${built_names[@]}"; do
  (cd "$out" && sha256sum "$built" > "$built.sha256")
done

write_provenance() {
  {
    echo "version $version, $channel, linux-${cpu}, gpui"
    echo "commit $(git rev-parse HEAD)${dirty:+ + uncommitted changes}"
    echo "engine key ${engine_key:-unknown} ($([ "$exact" = 1 ] && echo "exact, this commit's $head_key" || echo "not this commit's $head_key")), from $engine"
    echo "engine source commit ${engine_commit:-unknown}"
    echo "chromium ${chromium_version:-unknown}"
    echo "app lib $(sha256sum "$app_lib" | cut -d' ' -f1)  libardia_app.so"
    if builds_lane tar; then
      echo "package $(cut -d' ' -f1 "$out/$package_name.sha256")  $package_name"
    fi
    if builds_lane deb; then
      echo "deb $(cut -d' ' -f1 "$out/$deb_name.sha256")  $deb_name"
    fi
    if builds_lane rpm; then
      if [ -z "$rpm_dropped" ]; then
        echo "rpm $(cut -d' ' -f1 "$out/$rpm_name.sha256")  $rpm_name"
      else
        echo "rpm dropped: $rpm_dropped"
      fi
    fi
    if builds_lane appimage; then
      echo "appimage $(cut -d' ' -f1 "$out/$appimage_name.sha256")  $appimage_name"
    fi
    if builds_lane tar; then
      if [ "$flatpak_built" = 1 ] && [ -z "$defer_flatpak_repo" ]; then
        echo "flatpak $(cut -d' ' -f1 "$out/$flatpak_name.sha256")  $flatpak_name"
      elif [ "$flatpak_built" = 1 ]; then
        echo "flatpak deferred: $defer_flatpak_repo"
      else
        echo "flatpak dropped: building it failed or tools unavailable (flatpak-build.log)"
      fi
      echo "arch $(cut -d' ' -f1 "$out/$srcpkg_name.sha256")  $srcpkg_name"
      if [ -z "$symbols_dropped" ]; then
        echo "symbols $(cut -d' ' -f1 "$out/$symbols_name.sha256")  $symbols_name"
      else
        echo "symbols dropped: $symbols_dropped"
      fi
    fi
    if [ ${#cli_args[@]} -eq 0 ]; then
      echo "cli dropped: no pinned Linux arm64 command"
    else
      echo "cli $(cut -d' ' -f1 "$out/$cli_name.sha256")  $cli_name, from $(python3 -I scripts/release/official-plugins.py describe | grep '^plugin cli ')"
    fi
  } > "$out/provenance.txt"
}
write_provenance

if [ "$skip_smoke" = 0 ]; then
  echo "==> Smoke (GPUI)"
  node scripts/linux/smoke-gpui.mjs --package "$out/$package_name" --out "$out/smoke" --expected-version "$version" --require-ubo &
  smoke_tar_pid=$!
  node scripts/linux/smoke-gpui.mjs --package "$out/$deb_name" --out "$out/smoke-deb" --expected-version "$version" --require-ubo &
  smoke_deb_pid=$!
  smoke_rpm_pid=""
  if [ -z "$rpm_dropped" ]; then
    node scripts/linux/smoke-gpui.mjs --package "$out/$rpm_name" --out "$out/smoke-rpm" --expected-version "$version" --require-ubo &
    smoke_rpm_pid=$!
  fi
  node scripts/linux/smoke-gpui.mjs --package "$out/$appimage_name" --out "$out/smoke-appimage" --expected-version "$version" --require-ubo &
  smoke_app_pid=$!
  smoke_tar_rc=0 smoke_deb_rc=0 smoke_rpm_rc=0 smoke_app_rc=0
  wait "$smoke_tar_pid" || smoke_tar_rc=$?
  wait "$smoke_deb_pid" || smoke_deb_rc=$?
  [ -z "$smoke_rpm_pid" ] || wait "$smoke_rpm_pid" || smoke_rpm_rc=$?
  wait "$smoke_app_pid" || smoke_app_rc=$?
  [ "$smoke_tar_rc" = 0 ] || die "the GPUI smoke gate failed ($out/smoke/results.json)"
  [ "$smoke_deb_rc" = 0 ] || die "the GPUI smoke gate failed for the .deb ($out/smoke-deb/results.json)"
  if [ -n "$smoke_rpm_pid" ] && [ "$smoke_rpm_rc" != 0 ]; then
    drop_rpm "it failed the GPUI smoke gate (smoke-rpm/results.json)"
    kept=()
    for built in "${built_names[@]}"; do
      [ "$built" = "$rpm_name" ] || kept+=("$built")
    done
    built_names=("${kept[@]}")
    write_provenance
  fi
  [ "$smoke_app_rc" = 0 ] || die "the GPUI smoke gate failed for the AppImage ($out/smoke-appimage/results.json)"
fi

release_build=1
[ "$exact" = 1 ] && [ -z "$dirty" ] || release_build=0
if [ "$lane" = rpm ]; then exit 0; fi
echo "==> Update manifest"
if [ -n "$update_key" ] && [ "$release_build" = 0 ]; then
  echo "    not signing $update_name: a test build (inexact engine or uncommitted changes) never gets a release signature"
  update_key=""
fi
if [ -n "$update_key" ]; then
  node scripts/linux/sign-update.mjs --cpu "$cpu" --key "$update_key" --dir "$out" --version "$version" >/dev/null \
    || die "signing $update_name failed (above)"
else
  node scripts/linux/sign-update.mjs --cpu "$cpu" --unsigned --dir "$out" --version "$version" >/dev/null \
    || die "writing $update_name failed (above)"
fi

if [ "$lane" != all ]; then
  exit 0
fi

echo
[ "$exact" = 1 ] || echo "NOT a release: built against engine $engine_label, not this commit's ${head_key:0:12}."
[ -z "$dirty" ] || echo "NOT a release: built with uncommitted changes."
du -sh "${built_names[@]/#/$out/}"
upload=()
for built in "${built_names[@]}"; do
  [ "$built" = "$rpm_name" ] || upload+=("$out/$built" "$out/$built.sha256")
done
echo
if [ "$release_build" = 0 ]; then
  echo "Self-update manifest: $out/$update_name, UNSIGNED (a test build)."
  echo "This is a test build: it can be installed and smoke-tested locally, and is never published or signed."
  exit 0
fi
if [ -n "$update_key" ]; then
  upload+=("$out/$update_name" "$out/$update_name.sig")
  echo "Self-update manifest: $out/$update_name, signed ($update_name.sig)."
else
  echo "Self-update manifest: $out/$update_name, UNSIGNED: installs refuse it until it has its .sig. Sign it with"
  printf '  node scripts/linux/sign-update.mjs --cpu %s --key <LINUX_UPDATE_ED_PRIVATE_KEY pem> --dir %q --version %s\n' "$cpu" "$out" "$version"
  printf 'and upload both with\n  gh release upload v%s -R %s %q %q\n' "$version" "$REPO" "$out/$update_name" "$out/$update_name.sig"
fi
[ -z "$rpm_dropped" ] || echo "Left out: the .rpm ($rpm_dropped)."
[ "$flatpak_built" = 1 ] || echo "Left out: the Flatpak (building it failed or tools unavailable)."
echo "Install-test the .deb, the .rpm and the Flatpak with scripts/linux/deb-install-test.sh, rpm-install-test.sh and flatpak-install-test.sh, then"
echo "publish it on the v$version release (made by the macOS release) with:"
printf '  gh release upload v%s -R %s' "$version" "$REPO"
printf ' %q' "${upload[@]}"
printf '\n'
if [ -z "$rpm_dropped" ]; then
  echo "The .rpm is UNSIGNED, so that command leaves it out. Sign it and build its dnf and zypper repository with"
  printf '  scripts/linux/rpm/sign-release.sh --cpu %s --dir %q --key <LINUX_RPM_GPG_PRIVATE_KEY file>\n' "$cpu" "$out"
  if [ "$channel" = stable ]; then
    echo "then upload the signed .rpm, its .sha256 and the repository, replacing the one publish.sh carried from the stable before:"
    printf '  gh release upload v%s -R %s --clobber %q %q %q/ardia-rpm%s-repodata-*\n' "$version" "$REPO" "$out/$rpm_name" "$out/$rpm_name.sha256" "$out" "$suffix"
  else
    echo "then upload the signed .rpm and its .sha256 (a nightly carries no repository):"
    printf '  gh release upload v%s -R %s %q %q\n' "$version" "$REPO" "$out/$rpm_name" "$out/$rpm_name.sha256"
  fi
fi
if [ "$channel" = stable ] && [ "$cpu" = x64 ]; then
  echo "then, unless the Release workflow's aur job did it, move the AUR package to it:"
  printf '  scripts/linux/arch/publish-aur.sh %s --package %q\n' "$version" "$out/$package_name"
fi

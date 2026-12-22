#!/usr/bin/env bash
set -euo pipefail

usage="usage: apt-install.sh <package>...
  Installs Ubuntu packages without their Recommends. With ARDIA_APT_CACHE (the linux-setup action's cache folder), it
  first puts back the package lists and .debs a run saved there, installs from them without touching the mirror, and
  runs apt-get update only when that isn't enough or the lists are older than ARDIA_APT_LISTS_MAX_DAYS (default 6), so
  they never outlive a week's cache key; afterwards it keeps the lists, when they were fetched and every .deb in the
  folder for the cache to save. Single-install jobs can set ARDIA_APT_OFFLINE=1 to cache just the verified archives
  and resolve dependencies from them without loading mirror indexes. On disposable CI hosts, ARDIA_APT_EATMYDATA=1
  uses eatmydata when installed. ARDIA_APT_NO_DOCS defaults to ARDIA_APT_EATMYDATA and skips documentation
  except copyright files when set to 1. Prints sizes and apt timings."
[ "$#" -gt 0 ] || { echo "$usage" >&2; exit 2; }
cache="${ARDIA_APT_CACHE:-}"
log="$(mktemp "${RUNNER_TEMP:-/tmp}/apt-install.XXXXXX")"
prev_debs=""
trap 'rm -rf "$log" ${prev_debs:+"$prev_debs"}' EXIT
archives=/var/cache/apt/archives
lists=/var/lib/apt/lists
apt_options=(
  -o Acquire::Retries=3
  -o Acquire::http::Timeout=30
  -o Acquire::https::Timeout=30
  -o APT::Keep-Downloaded-Packages=true
  -o Acquire::Languages=none
  -o Acquire::PDiffs=false
  -o Acquire::IndexTargets::deb::DEP-11::DefaultEnabled=false
  -o Acquire::IndexTargets::deb::DEP-11-icons::DefaultEnabled=false
  -o Acquire::IndexTargets::deb::DEP-11-icons-small::DefaultEnabled=false
  -o Acquire::IndexTargets::deb::DEP-11-icons-hidpi::DefaultEnabled=false
  -o Acquire::IndexTargets::deb::CNF::DefaultEnabled=false
)

package_command=(sudo DEBIAN_FRONTEND=noninteractive)
dpkg_options=(--force-unsafe-io)
offline=0
if [ -n "$cache" ] && [ "${ARDIA_APT_OFFLINE:-0}" = 1 ]; then
  offline=1
  package_command+=(NEEDRESTART_SUSPEND=1)
fi
if [ "${ARDIA_APT_NO_DOCS:-${ARDIA_APT_EATMYDATA:-0}}" = 1 ]; then
  dpkg_options+=(
    '--path-exclude=/usr/share/doc/*'
    '--path-include=/usr/share/doc/*/copyright'
    '--path-exclude=/usr/share/man/*'
    '--path-exclude=/usr/share/info/*'
  )
fi
for option in "${dpkg_options[@]}"; do
  apt_options+=(-o "DPkg::Options::=$option")
done
if [ "${ARDIA_APT_EATMYDATA:-0}" = 1 ] && [ -x /usr/bin/eatmydata ]; then
  package_command+=(/usr/bin/eatmydata)
fi

apt_timeout="${ARDIA_APT_TIMEOUT_SECONDS:-180}"
[[ "$apt_timeout" =~ ^[1-9][0-9]*$ ]] || { echo "ARDIA_APT_TIMEOUT_SECONDS must be a positive integer" >&2; exit 2; }
run_with_timeout() {
  if command -v timeout >/dev/null; then
    timeout "$apt_timeout" "$@"
  else
    "$@"
  fi
}

apt_get() {
  local action=$1 started=$SECONDS status=0 attempt=1 max_attempts=1 recovery_status=0
  shift
  if [ "$action" = update ] || [ "$action" = install ]; then
    max_attempts=2
  fi
  while :; do
    status=0
    { run_with_timeout "${package_command[@]}" apt-get "${apt_options[@]}" -q "$@"; } >"$log" 2>&1 || status=$?
    grep -E '^(Need to get|Fetched|E:|Err:|W: Failed)' "$log" | sed 's/^/    /' || true
    echo "  apt-get $action: $((SECONDS - started)) s (exit $status)"
    if [ "$status" = 124 ] && [ "$attempt" -lt "$max_attempts" ]; then
      echo "  apt-get $action timed out after ${apt_timeout}s, retrying"
      if [ "$action" = install ]; then
        recovery_status=0
        run_with_timeout "${package_command[@]}" dpkg --configure -a >/dev/null 2>&1 || recovery_status=$?
        if [ "$recovery_status" = 124 ]; then
          echo "  dpkg --configure -a timed out after ${apt_timeout}s"
          return 124
        fi
      fi
      attempt=$((attempt + 1))
      continue
    fi
    [ "$status" = 0 ] || tail -20 "$log" | sed 's/^/    /'
    return "$status"
  done
}
update() {
  local sources=()
  if [ -r /etc/apt/sources.list.d/ubuntu.sources ]; then
    sources=(-o Dir::Etc::sourcelist=/etc/apt/sources.list.d/ubuntu.sources -o Dir::Etc::sourceparts=-)
  fi
  apt_get update ${sources[@]+"${sources[@]}"} update --allow-releaseinfo-change || return
  grep -qE '^(Err:|W: Failed|W: Some index files failed)' "$log" || fetched_at="$(date +%s)"
}
install() { apt_get install install -y --no-install-recommends "$@"; }

max_age=$(( ${ARDIA_APT_LISTS_MAX_DAYS:-6} * 86400 ))
fetched_at=0
[ -z "$cache" ] || [ ! -f "$cache/lists-fetched" ] || fetched_at="$(cat "$cache/lists-fetched")"
[[ "$fetched_at" =~ ^[0-9]+$ ]] || fetched_at=0
archive_manifest() (
  cd "$cache/debs" || exit 1
  sha256sum ./*.deb
)

cache_archives_valid() {
  [ -d "$cache/debs" ] && [ -s "$cache/manifest" ] && archive_manifest | cmp -s - "$cache/manifest"
}

cache_matches() {
  local now
  now=$(date +%s)
  [[ "$fetched_at" =~ ^[1-9][0-9]{0,10}$ ]] && (( fetched_at <= now && now - fetched_at <= max_age )) || return 1
  [ -f "$cache/packages" ] && [ "$requested" = "$(cat "$cache/packages")" ] || return 1
  cache_archives_valid
}

seed_needed_archives() {
  local src_dir=$1 dst_dir=$2 use_sudo=$3 name="" needed=""
  shift 3
  command -v apt-get >/dev/null || return 0
  needed=$(apt-get "${apt_options[@]}" --print-uris -qq install -y --no-install-recommends "$@" 2>/dev/null | awk '{ print $2 }') || true
  [ -n "$needed" ] || return 0
  while IFS= read -r name; do
    [ -n "$name" ] && [[ "$name" != */* ]] && [ -f "$src_dir/$name" ] || continue
    if [ "$use_sudo" = 1 ]; then
      sudo cp -n "$src_dir/$name" "$dst_dir/" || true
    else
      mv "$src_dir/$name" "$dst_dir/$name" || true
    fi
  done <<< "$needed"
}

offline_dpkg_install() {
  [ -z "${ARDIA_APT_CACHE_EXTRA:-}" ] || return 1
  local started=$SECONDS status=0 package
  if [ "${ARDIA_APT_REPLACE_OSS:-0}" = 1 ] && compgen -G "$cache/debs/libasound2t64_*.deb" >/dev/null &&
      [ "$(dpkg-query -W -f='${db:Status-Status}' liboss4-salsa-asound2 2>/dev/null)" = installed ]; then
    sudo dpkg --purge --force-depends liboss4-salsa-asound2 || return 1
  fi
  { "${package_command[@]}" dpkg "${dpkg_options[@]}" --auto-deconfigure --refuse-downgrade --skip-same-version -i "$cache/debs/"*.deb; } >"$log" 2>&1 || status=$?
  echo "  dpkg offline: $((SECONDS - started)) s (exit $status)"
  [ "$status" = 0 ] || return 1
  for package in "$@"; do
    [ "$(dpkg-query -W -f='${db:Status-Status}' "$package" 2>/dev/null)" = installed ] || return 1
  done
}

offline_install() {
  offline_dpkg_install "$@" && return 0
  local deb sources=()
  for deb in "$cache/debs/"*.deb; do
    sources+=(--with-source "$deb")
  done
  apt_get offline -o Dir::Etc::sourcelist= -o Dir::Etc::sourceparts= \
    -o Dir::Cache::pkgcache= -o Dir::Cache::srcpkgcache= "${sources[@]}" \
    install -y --no-install-recommends --no-remove "$@"
}

if [ "$offline" = 1 ]; then
  read -ra cache_extra <<<"${ARDIA_APT_CACHE_EXTRA:-}"
  requested=$(printf '%s\n' "$@" ${cache_extra[@]+"${cache_extra[@]}"} | LC_ALL=C sort -u)
  if [ "${ARDIA_APT_REFRESH_CACHE:-false}" != true ] && cache_matches; then
    if offline_install "$@"; then
      exit 0
    fi
    if grep -q 'dpkg was interrupted' "$log"; then
      "${package_command[@]}" dpkg --configure -a || echo "apt: retrying configuration with mirror dependencies"
    fi
    set -- --fix-broken --no-remove "$@"
  fi
  echo "apt: offline cache unavailable or incomplete, refreshing from the mirror"
  prev_valid=0
  if cache_archives_valid; then
    prev_valid=1
  fi
  fetched_at=0
  update
  if [ "${ARDIA_APT_CACHE_READ_ONLY:-false}" = true ] || [ -n "${ARDIA_APT_CACHE_EXTRA:-}" ]; then
    if [ "$prev_valid" = 1 ]; then
      seed_needed_archives "$cache/debs" "$archives" 1 "$@"
    fi
    install "$@"
    exit 0
  fi
  rm -f "$cache/manifest"
  if [ "$prev_valid" = 1 ]; then
    prev_debs="$cache/debs.prev.$$"
    rm -rf "$prev_debs"
    mv "$cache/debs" "$prev_debs"
    mkdir -p "$cache/debs"
    seed_needed_archives "$prev_debs" "$cache/debs" 0 "$@"
    rm -rf "$prev_debs"
    prev_debs=""
  else
    mkdir -p "$cache/debs"
    rm -f "$cache/debs/"*.deb
  fi
  install -o "Dir::Cache::archives=$cache/debs" "$@"
  sudo chown -R "$(id -u):$(id -g)" "$cache/debs"
  printf '%s\n' "$fetched_at" > "$cache/lists-fetched"
  printf '%s\n' "$requested" > "$cache/packages"
  if compgen -G "$cache/debs/*.deb" >/dev/null; then
    archive_manifest > "$cache/manifest"
  fi
  exit 0
fi

cached_lists=0
if [ -n "$cache" ] && [ -d "$cache/lists" ] && [ -n "$(ls -A "$cache/lists" 2>/dev/null)" ]; then
  if [ $(( $(date +%s) - fetched_at )) -le "$max_age" ]; then
    sudo cp "$cache/lists/"* "$lists/"
    cached_lists=1
  else
    echo "apt: the cached package lists are over ${ARDIA_APT_LISTS_MAX_DAYS:-6} days old: updating them from the mirror"
  fi
fi
if [ -n "$cache" ] && [ -d "$cache/debs" ]; then
  find "$cache/debs" -maxdepth 1 -name '*.deb' -print0 | sudo xargs -0 -r cp -n -t "$archives/"
fi
echo "apt: $(find "$archives" -maxdepth 1 -name '*.deb' | wc -l | tr -d ' ') .debs on hand, package lists $([ "$cached_lists" = 1 ] && echo "from the cache" || echo "from the mirror")"

if [ "$cached_lists" = 1 ] && install "$@"; then
  :
else
  [ "$cached_lists" = 0 ] || echo "  the cached package lists weren't enough: updating them from the mirror"
  update
  install "$@"
fi

if [ -n "$cache" ] && [ "${ARDIA_APT_CACHE_READ_ONLY:-false}" != true ]; then
  sudo apt-get -qq autoclean
  rm -rf "$cache/debs" "$cache/lists"
  mkdir -p "$cache/debs" "$cache/lists"
  find "$archives" -maxdepth 1 -name '*.deb' -print0 | xargs -0 -r cp -n -t "$cache/debs/"
  sudo find "$lists" -maxdepth 1 -type f ! -name lock -exec cp -t "$cache/lists/" {} +
  sudo chown -R "$(id -u):$(id -g)" "$cache"
  echo "$fetched_at" > "$cache/lists-fetched"
  echo "apt: kept $(du -sm "$cache" | cut -f1) MB of package lists and .debs for the cache"
fi

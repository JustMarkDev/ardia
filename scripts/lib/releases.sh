REPO="ardia-browser/ardia"
REPO_URL="https://github.com/$REPO"
LATEST_DOWNLOAD_URL="$REPO_URL/releases/latest/download"
NIGHTLY_DMG_URL="$REPO_URL/releases/download/nightly/Ardia-Nightly.dmg"
RELEASE_NOTES_URL="https://ardia.dev/release-notes"
APPCAST_PY="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)/.claude/skills/release/scripts/appcast.py"

channel_of() {
  if [[ "$1" =~ ^[0-9]+\.[0-9]+\.[0-9]+-nightly\.[0-9]+$ ]]; then
    echo nightly
  elif [[ "$1" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo stable
  else
    echo "error: $1 is neither a stable (<major>.<minor>.<patch>) nor a nightly (<next stable>-nightly.<n>) version" >&2
    return 1
  fi
}

apple_version_of() {
  channel_of "$1" >/dev/null || return 1
  echo "${1%%-*}"
}

app_version_setting() {
  local root
  root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
  sed -n "s/^$1=//p" "$root/version.env"
}

app_version() { app_version_setting ARDIA_VERSION; }

appcast() { python3 -I "$APPCAST_PY" "$@"; }

engine_cpu_suffix() { case "${1:-arm64}" in arm64) ;; *) echo "-mac-$1" ;; esac; }
engine_symbols_name() { echo "ArdiaCore-${1#engine-}$(engine_cpu_suffix "${2:-}")-symbols.tar.xz"; }
engine_uuids_name() { echo "ArdiaCore-${1#engine-}$(engine_cpu_suffix "${2:-}")-uuids.txt"; }
engine_tag_has_key() {
  local root="$1" repo="$2" tag="$3" platform="$4" key="$5" tagged tagged_key
  tagged="$(gh api "repos/$repo/commits/refs/tags/$tag" --jq .sha)" && [[ "$tagged" =~ ^[0-9a-f]{40}$ ]] ||
    { echo "error: couldn't read the commit $tag points at in $repo" >&2; return 1; }
  if ! git -C "$root" cat-file -e "$tagged^{commit}" 2>/dev/null; then
    git -C "$root" fetch -q origin main || true
    if ! git -C "$root" cat-file -e "$tagged^{commit}" 2>/dev/null && [ "$(git -C "$root" rev-parse --is-shallow-repository 2>/dev/null)" = true ]; then
      git -C "$root" fetch -q --unshallow origin main || true
    fi
  fi
  git -C "$root" cat-file -e "$tagged^{commit}" 2>/dev/null ||
    { echo "error: $tag points at ${tagged:0:12}, which isn't a commit on main; check the tag by hand" >&2; return 1; }
  tagged_key="$("$root/engine/engine-key.sh" --platform "$platform" "$tagged")" || tagged_key=""
  [ "$tagged_key" = "$key" ] ||
    { echo "error: $tag points at ${tagged:0:12}, whose $platform engine key isn't ${key:0:12}: refusing to upload into it" >&2; return 1; }
}
mac_arch() {
  local arch="${1:-${ARDIA_ARCH:-arm64}}"
  case "$arch" in
    arm64 | x86_64) echo "$arch" ;;
    *) echo "error: the Mac architecture (ARDIA_ARCH) is arm64 or x86_64, got '$arch'" >&2; return 1 ;;
  esac
}
mac_arch_suffix() { case "$(mac_arch "${1:-}")" in x86_64) echo "-x86_64" ;; esac; }
mac_rust_target() {
  case "$(mac_arch "${1:-}")" in
    x86_64) echo "x86_64-apple-darwin" ;;
    arm64) [ "${ARDIA_HOST_ARCH:-$(uname -m)}" = arm64 ] || echo "aarch64-apple-darwin" ;;
  esac
}
mac_engine_cpu() { case "$(mac_arch "${1:-}")" in x86_64) echo x64 ;; *) echo arm64 ;; esac; }
mac_engine_table() { case "$(mac_arch "${1:-}")" in x86_64) echo "prebuilt-engines-mac-x64.tsv" ;; *) echo "prebuilt-engines.tsv" ;; esac; }
mac_engine_asset() { echo "ArdiaCore-${1:0:12}$(engine_cpu_suffix "$(mac_engine_cpu "${2:-}")")${3:-}.tar.xz"; }

extract_mac_engine() {
  local archive="$1" destination="$2"
  shift 2
  if [[ "${CI:-}" == true ]] && command -v xz >/dev/null; then
    xz -T0 -dc "$archive" | { tar -xf - -C "$destination" "$@" && cat >/dev/null; }
  else
    tar -xJf "$archive" -C "$destination" "$@"
  fi
}

mac_asset_stem() { echo "Ardia-${1#v}$(mac_arch_suffix "${2:-}")"; }
mac_feed_name() { echo "appcast$(mac_arch_suffix "${1:-}").xml"; }
mac_feed_url() { echo "${1%/appcast.xml}/$(mac_feed_name "${2:-}")"; }
mac_nightly_dmg_name() { echo "Ardia-Nightly$(mac_arch_suffix "${1:-}").dmg"; }
app_symbols_name() { echo "$(mac_asset_stem "$1" "${2:-}")-symbols.tar.xz"; }
app_uuids_name() { echo "$(mac_asset_stem "$1" "${2:-}")-uuids.txt"; }
release_symbols_name() { case "$1" in engine-*) engine_symbols_name "$1" ;; *) app_symbols_name "$1" ;; esac; }
release_uuids_name() { case "$1" in engine-*) engine_uuids_name "$1" ;; *) app_uuids_name "$1" ;; esac; }

latest_stable_tag() {
  local tag
  tag="$(gh release view -R "$REPO" --json tagName -q .tagName)"
  [[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || {
    echo "error: the latest release is $tag, not a stable one: the feed lives on the latest stable release" >&2
    return 1
  }
  echo "$tag"
}

live_feed_listed_tag=""
live_feed_listed_names=""
download_live_feed() {
  local tag="$1" dir="$2" name="${3:-appcast.xml}" mode="${4:-}" names
  if [ "$tag" = "$live_feed_listed_tag" ]; then
    names="$live_feed_listed_names"
  else
    if ! names="$(gh release view "$tag" -R "$REPO" --json assets -q '.assets[].name')"; then
      echo "error: couldn't list $tag's assets" >&2
      [ "$mode" = soft ] && return 2
      exit 1
    fi
    live_feed_listed_tag="$tag" live_feed_listed_names="$names"
  fi
  grep -qx "$name" <<<"$names" || return 1
  mkdir -p "$dir"
  local attempt
  for attempt in 1 2 3; do
    gh release download "$tag" -R "$REPO" -p "$name" -D "$dir" --clobber && return 0
    [ "$attempt" = 3 ] || sleep 5
  done
  echo "error: $tag lists $name but it wouldn't download: merging onto an older feed would drop what shipped since" >&2
  [ "$mode" = soft ] && return 2
  exit 1
}

latest_stable_tag_with() {
  local name="$1" limit="${FEED_SEARCH_LIMIT:-40}" tags tag names
  tags="$(gh release list -R "$REPO" --exclude-drafts --exclude-pre-releases --limit "$limit" --json tagName -q '.[].tagName')" \
    || { echo "error: couldn't list $REPO's releases" >&2; return 1; }
  while IFS= read -r tag; do
    [[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || continue
    names="$(gh release view "$tag" -R "$REPO" --json assets -q '.assets[].name')" \
      || { echo "error: couldn't list $tag's assets" >&2; return 1; }
    if grep -qx "$name" <<<"$names"; then
      echo "$tag"
      return 0
    fi
  done <<<"$tags"
  [ "$(grep -c . <<<"$tags" || true)" -lt "$limit" ] || return 2
}

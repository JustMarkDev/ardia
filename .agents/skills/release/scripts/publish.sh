#!/usr/bin/env bash
set -euo pipefail

usage="usage: [ARDIA_ARCH=arm64|x86_64] publish.sh <version> [--dry-run] [--break-lock]  (x86_64 adds the Intel app's assets to the published v<version> and its appcast-x86_64.xml feed)"
version="${1:?$usage}"
shift
dry=0
break_lock=0
for arg in "$@"; do
  case "$arg" in
    --dry-run) dry=1 ;;
    --break-lock) break_lock=1 ;;
    *) echo "error: unknown option $arg ($usage)" >&2; exit 1 ;;
  esac
done
here="$(cd "$(dirname "$0")" && pwd)"
root="$(git -C "$here" rev-parse --show-toplevel)"
. "$root/scripts/lib/releases.sh"
. "$root/scripts/release/windows-feeds.sh"
. "$here/publish-lock.sh"
work="$(mktemp -d "${TMPDIR:-/tmp}/ac-publish.XXXXXX")"
trap 'trap "" INT TERM HUP; wait || true; release_lock; rm -rf "$work"' EXIT
trap 'exit 130' INT TERM HUP

publish_arch() {
arch="$(mac_arch)" || exit 1
export ARDIA_ARCH="$arch"
stem="$(mac_asset_stem "$version" "$arch")"
feed_name="$(mac_feed_name "$arch")"
nightly_dmg_name="$(mac_nightly_dmg_name "$arch")"
arch_hint=""
[ "$arch" = arm64 ] || arch_hint="ARDIA_ARCH=$arch "
dist="${RELEASE_DIST:-$root/dist/$version$(mac_arch_suffix "$arch")}"
die() { echo "error: $*" >&2; exit 1; }
run() {
  echo "+ $*"
  [ "$dry" = 1 ] || "$@"
}

channel="$(channel_of "$version")"
dmg="$dist/$stem.dmg"
zip="$dist/$stem.zip"
feed="$dist/$feed_name"
windows_feed_build=""
windows_nightly_feed=()

assets=()
for file in "$dmg" "$zip" "$feed"; do
  [ -f "$file" ] || die "no $file (${arch_hint}scripts/release.sh $version first)"
  assets+=("$file")
done
app_symbols="$dist/$(app_symbols_name "$version" "$arch")"
app_uuids="$dist/$(app_uuids_name "$version" "$arch")"
for file in "$app_symbols" "$app_uuids"; do
  [ -f "$file" ] && [ -s "$file" ] || die "no $file: a release ships the app's symbols, or its crashes can't be named (scripts/release.sh packs them; in CI the sign job's release artifact carries them)"
  assets+=("$file")
done
echo "PASS  the app's symbols join the release"
built="$dist/appcast.built.xml"
[ -f "$built" ] || cp "$feed" "$built"
delta_lines="$(appcast deltas "$built" "$version")" || die "couldn't read $version's deltas from $built"
deltas=0
while read -r from url length signature; do
  [ -n "$from" ] || continue
  name="${url##*/}"
  delta="$dist/$name"
  [ "$url" = "$REPO_URL/releases/download/v$version/$name" ] || die "$version's delta from build $from points at $url, not at v$version's release"
  [ -f "$delta" ] || die "no $delta: the appcast lists it (in CI the sign job's release artifact carries the .delta files)"
  [ "$length" = "$(wc -c < "$delta" | tr -d ' ')" ] || die "the appcast's length for $name is $length, the file is $(wc -c < "$delta" | tr -d ' ')"
  assets+=("$delta")
  deltas=$((deltas + 1))
done <<<"$delta_lines"
echo "PASS  $deltas Sparkle delta(s) join the release"
if [ "${PUBLISH_PACKAGES_CHECKED:-0}" != 1 ]; then
  "$root/scripts/release/check-packages.sh" "$dist" "$version" || die "the update zip or the DMG isn't laid out as installs expect (scripts/release/check-packages.sh)"
fi
if [ "$arch" = arm64 ]; then
  if [ -d "$dist/linux" ]; then
    "$root/scripts/linux/release-assets.sh" "$dist/linux" "$version" --cpu x64 > "$work/linux" &
    x64_pid=$!
  fi
  if [ -d "$dist/linux-arm64" ]; then
    "$root/scripts/linux/release-assets.sh" "$dist/linux-arm64" "$version" --cpu arm64 > "$work/linux-arm64" &
    arm64_pid=$!
  fi
fi
collect_linux_assets() {
  new_repodata=()
  arm_repodata=()
  if [ "$arch" != arm64 ]; then
    echo "note: the $arch publish adds the Mac app's assets alone; the Apple Silicon publish carries Linux and Windows"
    return 0
  fi
  combined_arch=0
  for cpu in x64 arm64; do
    suffix=""
    [ "$cpu" = x64 ] || suffix=-arm64
    linux="$dist/linux$suffix"
    [ -d "$linux" ] || continue
    if [ "$cpu" = x64 ]; then pid=$x64_pid; else pid=$arm64_pid; fi
    wait "$pid" || die "the Linux build in $linux can't ship as $version (above)"
    if [ "$cpu" = x64 ] && [ -d "$dist/linux-arm64" ] && tar -xOzf "$linux/ardia-bin-$version.src.tar.gz" ardia-bin/.SRCINFO | grep -Fx $'\tarch = aarch64' >/dev/null; then
      combined_arch=1
    fi
    while IFS= read -r asset; do
      [ -n "$asset" ] || continue
      case "${asset##*/}" in
        ardia-rpm-repodata-*) new_repodata+=("$asset") ;;
        ardia-rpm-arm64-repodata-*) arm_repodata+=("$asset") ;;
        ardia-bin-*-arm64.src.tar.gz*) [ "$combined_arch" = 0 ] || continue ;;
      esac
      assets+=("$asset")
    done < "$work/linux$suffix"
    echo "PASS  the Linux $cpu assets join the release"
    linux_update="$linux/Ardia-$version-linux$suffix-update.txt"
    if [ -f "$linux_update" ] && [ -f "$linux_update.sig" ]; then
      assets+=("$linux_update" "$linux_update.sig")
      echo "PASS  the signed Linux $cpu self-update manifest joins the release"
    else
      echo "note: no signed $(basename "$linux_update") in $linux: installed Linux apps won't update themselves to $version"
    fi
  done
}
windows="$dist/windows"
if [ "$arch" != arm64 ]; then
  :
elif [ -d "$windows" ]; then
  windows_assets=()
  for cpu in x64 arm64; do
    windows_setup="Ardia-$version-windows-$cpu-setup.exe"
    for file in "$windows/$windows_setup" "$windows/$windows_setup.sha256"; do
      [ -f "$file" ] || die "$windows has no $(basename "$file") (the Release workflow's windows job makes them, or remove $windows to publish without Windows)"
    done
    windows_assets+=("$windows_setup")
    windows_symbols="Ardia-$version-windows-$cpu-symbols.zip"
    if [ -f "$windows/$windows_symbols" ] && [ -f "$windows/$windows_symbols.sha256" ]; then
      windows_assets+=("$windows_symbols")
    else
      echo "note: no $windows_symbols (and its .sha256) in $windows: Windows $cpu app frames in v$version stacks can't be symbolized"
    fi
  done
  windows_source="Ardia-$version-windows-source.tar.xz"
  for file in "$windows/$windows_source" "$windows/$windows_source.sha256"; do
    [ -f "$file" ] || die "$windows has no $(basename "$file"): the installers ship only beside their engine's source"
  done
  windows_assets+=("$windows_source")
  stamped_version="$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1]))["version"])' "$windows/Ardia.build.json" 2>/dev/null)" \
    || die "$windows has no readable Ardia.build.json"
  [ "$stamped_version" = "$version" ] || die "the Windows installers in $windows are Ardia $stamped_version, not $version"
  check_sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
      sha256sum -c --quiet "$1"
    else
      shasum -a 256 -c --quiet "$1"
    fi
  }
  (cd "$windows" && for file in "${windows_assets[@]}"; do check_sha256 "$file.sha256" || exit 1; done) \
    || die "the Windows files in $windows don't match their .sha256 files"
  for file in "${windows_assets[@]}"; do assets+=("$windows/$file" "$windows/$file.sha256"); done
  echo "PASS  the Windows installers and their engine's source join the release"
  if [ -f "$windows/windows-update.feed" ]; then
    windows_feed_build="$(windows_feed_field "$windows/windows-update.feed" build)" || die "$windows/windows-update.feed isn't a signed Windows update envelope"
    [ "$(windows_feed_field "$windows/windows-update.feed" version)" = "$version" ] || die "$windows/windows-update.feed isn't $version's"
    echo "PASS  the signed Windows update feed (build $windows_feed_build) is ready"
  else
    echo "note: no signed windows-update.feed in $windows: installed Windows apps won't update themselves to $version"
  fi
else
  echo "note: no $windows: the release ships without the Windows installers"
fi
item_channel="$(appcast channel "$built" "$version")"
[ "$item_channel" = "$channel" ] || die "$version's item in $feed is on the $item_channel channel, not $channel"
[ -f "$dist/release-notes.md" ] || die "no $dist/release-notes.md"
if ! git -C "$root" ls-remote --exit-code --tags origin "refs/tags/v$version" >/dev/null 2>&1; then
  [ "$dry" = 1 ] && echo "note: v$version isn't on origin yet (git tag v$version && git push origin main v$version)" \
    || die "push the tag first: git tag v$version && git push origin main v$version"
fi
if [ -z "$lock_sha" ]; then
  take_lock "$version" "$dry" "$break_lock"
fi
stable_tag="$(latest_stable_tag)"
if [ "$channel" = stable ]; then collect_linux_assets; fi
if [ "$channel" = stable ] && [ "$arch" = arm64 ]; then
  previous_repodata="$("$root/scripts/linux/rpm/previous-repodata.sh" --repo "$REPO" --tag "$stable_tag" --scratch "$work" ${new_repodata[@]+"${new_repodata[@]}"})" \
    || die "scripts/linux/rpm/previous-repodata.sh couldn't run (above)"
  while IFS= read -r asset; do
    [ -n "$asset" ] && assets+=("$asset")
  done <<<"$previous_repodata"
  previous_arm_repodata="$("$root/scripts/linux/rpm/previous-repodata.sh" --cpu arm64 --repo "$REPO" --tag "$stable_tag" --scratch "$work/arm64" ${arm_repodata[@]+"${arm_repodata[@]}"})" \
    || die "couldn't check the previous Linux arm64 repository"
  while IFS= read -r asset; do
    [ -n "$asset" ] && assets+=("$asset")
  done <<<"$previous_arm_repodata"
  intel_feed_name="$(mac_feed_name x86_64)"
  intel_status=0
  download_live_feed "$stable_tag" "$work/intel-feed" "$intel_feed_name" soft || intel_status=$?
  if [ "$intel_status" = 2 ]; then
    echo "warning: $stable_tag lists $intel_feed_name but it couldn't be read, so it doesn't carry over to v$version: once v$version is latest, put it back by hand (.agents/guides/releasing-reference.md › Intel Macs)" >&2
  elif [ "$intel_status" = 0 ]; then
    if node "$root/scripts/release/feed-check.mjs" "$work/intel-feed/$intel_feed_name" "$version" >/dev/null; then
      assets+=("$work/intel-feed/$intel_feed_name")
      echo "PASS  $stable_tag's $intel_feed_name carries over to v$version, so Intel copies keep their feed when it becomes latest"
    else
      echo "warning: $stable_tag's $intel_feed_name isn't a whole Sparkle appcast, so it doesn't carry over: the next Intel publish puts one on v$version" >&2
    fi
  fi
fi

merged="$feed"
[ "$dry" = 1 ] && merged="$work/$feed_name"
feed_tag="$stable_tag"
if [ "$arch" != arm64 ]; then
  search_status=0
  if ! live_feed_listed_names="$(gh release view "$stable_tag" -R "$REPO" --json assets -q '.assets[].name')"; then
    die "couldn't list $stable_tag's assets"
  fi
  live_feed_listed_tag="$stable_tag"
  if grep -qx "$feed_name" <<<"$live_feed_listed_names"; then
    feed_tag="$stable_tag"
  else
    feed_tag="$(latest_stable_tag_with "$feed_name")" || search_status=$?
  fi
  case "$search_status" in
    0) ;;
    2)
      searched="none of the newest ${FEED_SEARCH_LIMIT:-40} stable releases carries $feed_name, and older ones weren't searched"
      if [ "${PUBLISH_NEW_FEED:-0}" = 1 ] || [ "$dry" = 1 ]; then
        echo "note: $searched: $version starts the $arch feed"
      else
        die "$searched, so publishing could start a feed without every earlier $arch release: raise FEED_SEARCH_LIMIT, or set PUBLISH_NEW_FEED=1 if $version really starts the feed"
      fi
      ;;
    *) die "couldn't find which stable release carries $feed_name (above)" ;;
  esac
  if [ -n "$feed_tag" ] && [ "$feed_tag" != "$stable_tag" ] && [ "${PUBLISH_FEED_FROM:-}" != "$feed_tag" ]; then
    lost="the latest release $stable_tag has no $feed_name but the older $feed_tag does, so merging onto $feed_tag's would drop every $arch update published since: put the feed back on $stable_tag (.agents/guides/releasing-reference.md › Intel Macs), or set PUBLISH_FEED_FROM=$feed_tag if its feed really is the newest"
    [ "$dry" = 1 ] && echo "note: $lost" || die "$lost"
  fi
fi
if [ -z "$feed_tag" ]; then
  echo "note: no stable release carries $feed_name yet: $version starts the $arch feed"
  cp "$built" "$merged"
elif download_live_feed "$feed_tag" "$work/live" "$feed_name" && node "$root/scripts/release/feed-check.mjs" "$work/live/$feed_name" "$version"; then
  appcast merge "$work/live/$feed_name" "$built" "$version" "$merged"
elif [ "${PUBLISH_NEW_FEED:-0}" = 1 ] || [ "$dry" = 1 ]; then
  echo "note: $feed_tag has no usable $feed_name: $version starts the feed"
  cp "$built" "$merged"
else
  die "$feed_tag has no usable $feed_name (missing, empty or not a whole Sparkle appcast), so publishing would start a feed without every earlier release: put the last good one back (.agents/guides/releasing-reference.md › Feed recovery), or set PUBLISH_NEW_FEED=1 if $version really starts the feed"
fi
appcast check-above "$merged" "$version"
if [ "$arch" != arm64 ]; then
  if gh release view "v$version" -R "$REPO" >/dev/null 2>&1; then
    echo "PASS  v$version is published, so the $arch assets join it"
  elif [ "$dry" = 1 ]; then
    echo "note: v$version isn't published yet: the $arch assets join it once the Apple Silicon publish makes it"
  else
    die "v$version isn't published: publish the Apple Silicon $version first, then add the $arch assets to its release"
  fi
  if [ "$channel" = stable ] && [ "$stable_tag" != "v$version" ]; then
    [ "$dry" = 1 ] && echo "note: the latest release is $stable_tag, not v$version: a real $arch publish of $version waits for v$version to be latest" \
      || die "the latest release is $stable_tag, not v$version: $feed_name is served from the latest release, so a $arch $version published now would never reach Intel copies; ship the $arch build of $stable_tag instead (nothing was uploaded)"
  fi
  feed_redirect="$LATEST_DOWNLOAD_URL/$feed_name"
  redirects=("https://ardia.dev/$feed_name $feed_redirect")
  [ "$channel" = nightly ] && redirects+=("https://ardia.dev/nightly-intel $REPO_URL/releases/download/nightly/$nightly_dmg_name")
  for pair in "${redirects[@]}"; do
    read -r from to <<<"$pair"
    answer="$(curl -sS -o /dev/null --max-time 15 -w '%{http_code} %{redirect_url}' "$from" 2>/dev/null || true)"
    answer="${answer% }"
    case "$answer" in
      "301 $to" | "302 $to" | "307 $to" | "308 $to") echo "PASS  $from redirects to $to" ;;
      *)
        [ "$dry" = 1 ] && echo "note: $from answers '${answer:-nothing}', not a redirect to $to: deploy the site (infra/site/nginx.conf) before the real publish" \
          || die "$from answers '${answer:-nothing}', not a redirect to $to: deploy the site (infra/site/nginx.conf) first, so nothing is uploaded that Intel copies can't reach"
        ;;
    esac
  done
elif [ "$channel" = stable ]; then
  latest_version="${stable_tag#v}"
  [ "$version" != "$latest_version" ] && [ "$(printf '%s\n%s\n' "$latest_version" "$version" | sort -V | tail -1)" = "$version" ] \
    || die "$version isn't above the latest stable release ($latest_version): publishing it as latest would move every download and feed backward"
  echo "PASS  $version is above the latest stable release ($latest_version)"
fi

[ "$arch" != arm64 ] || plan_windows_feeds
if [ "$channel" = nightly ]; then collect_linux_assets; fi

if [ "$channel" = nightly ]; then
  release_flags=(--prerelease --latest=false)
else
  release_flags=(--latest)
fi
sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | awk '{ print $1 }'; else shasum -a 256 "$1" | awk '{ print $1 }'; fi
}
upload_parallel() {
  local tag="$1" clobber="$2" pids=() failed=0 file rc flag=() ordered=() max_jobs=10 use_wait_np=0 done_pid next_pids=() p
  shift 2
  [ "$clobber" = 1 ] && flag=(--clobber)
  if [ "${BASH_VERSINFO[0]:-0}" -gt 5 ] || { [ "${BASH_VERSINFO[0]:-0}" -eq 5 ] && [ "${BASH_VERSINFO[1]:-0}" -ge 1 ]; }; then
    use_wait_np=1
  fi
  if [ "$#" -gt 1 ]; then
    while IFS= read -r file; do
      [ -n "$file" ] && ordered+=("$file")
    done < <(
      for file in "$@"; do
        printf '%s\t%s\n' "$(wc -c < "$file" | tr -d ' ')" "$file"
      done | sort -rn -k1,1 | cut -f2-
    )
  else
    ordered=("$@")
  fi
  for file in "${ordered[@]}"; do
    gh release upload "$tag" -R "$REPO" ${flag[@]+"${flag[@]}"} "$file" &
    pids+=("$!")
    if [ "${#pids[@]}" -ge "$max_jobs" ]; then
      if [ "$use_wait_np" = 1 ]; then
        rc=0
        done_pid=""
        wait -n -p done_pid "${pids[@]}" || rc=$?
        [ "$rc" = 0 ] || failed=1
        next_pids=()
        for p in "${pids[@]}"; do
          [ "$p" = "$done_pid" ] || next_pids+=("$p")
        done
        pids=("${next_pids[@]}")
      else
        rc=0
        wait "${pids[0]}" || rc=$?
        [ "$rc" = 0 ] || failed=1
        pids=("${pids[@]:1}")
      fi
    fi
  done
  for p in "${pids[@]+"${pids[@]}"}"; do
    rc=0
    wait "$p" || rc=$?
    [ "$rc" = 0 ] || failed=1
  done
  [ "$failed" = 0 ]
}
upload_missing() {
  local tag="$1" listed file name missing=()
  shift
  if ! listed="$(gh release view "$tag" -R "$REPO" --json assets -q '.assets[].name' 2>/dev/null)"; then
    [ "$dry" = 1 ] || die "couldn't list $tag's assets"
    listed=""
  fi
  for file in "$@"; do
    name="${file##*/}"
    if grep -qxF "$name" <<<"$listed"; then
      rm -rf "$work/existing" && mkdir -p "$work/existing"
      gh release download "$tag" -R "$REPO" -p "$name" -D "$work/existing" >/dev/null 2>&1 || die "couldn't download $tag's $name to compare it with $file"
      [ "$(sha256_of "$work/existing/$name")" = "$(sha256_of "$file")" ] \
        || die "$tag already has a different $name (SHA-256 $(sha256_of "$work/existing/$name"), this build's is $(sha256_of "$file")): remove it by hand if it is a broken upload"
      echo "PASS  $tag already has this $name (same SHA-256), so it isn't uploaded again"
    else
      missing+=("$file")
    fi
  done
  if [ ${#missing[@]} -gt 0 ]; then
    if [ "$dry" = 1 ] || [ ${#missing[@]} -le 1 ]; then
      run gh release upload "$tag" -R "$REPO" "${missing[@]}"
    else
      echo "+ gh release upload $tag -R $REPO ${missing[*]}"
      upload_parallel "$tag" 0 "${missing[@]}"
    fi
  fi
}
if [ "$arch" != arm64 ]; then
  versioned=()
  for file in "${assets[@]}"; do [ "$file" = "$feed" ] || versioned+=("$file"); done
  upload_missing "v$version" "${versioned[@]}"
  run gh release upload "v$version" -R "$REPO" --clobber "$merged"
else
  if [ "$dry" = 1 ] || [ ${#assets[@]} -le 1 ]; then
    run gh release create "v$version" -R "$REPO" "${release_flags[@]}" --verify-tag --title "Ardia $version" \
      --notes-file "$dist/release-notes.md" "${assets[@]}"
  else
    echo "+ gh release create v$version -R $REPO ${release_flags[*]} --verify-tag --title Ardia $version --notes-file $dist/release-notes.md ${assets[*]}"
    gh release create "v$version" -R "$REPO" --draft "${release_flags[@]}" --verify-tag --title "Ardia $version" \
      --notes-file "$dist/release-notes.md"
    upload_parallel "v$version" 0 "${assets[@]}"
    gh release edit "v$version" -R "$REPO" --draft=false "${release_flags[@]}"
  fi
fi
start_feed_checks() {
  feed_urls=("$LATEST_DOWNLOAD_URL/$feed_name" "https://ardia.dev/$feed_name")
  for idx in "${!feed_urls[@]}"; do
    url="${feed_urls[$idx]}"
    (
      ok=0
      for _ in $(seq 1 45); do
        xml="$(curl -fsSL --max-time 20 "$url" 2>/dev/null || true)"
        if grep -q "<sparkle:shortVersionString>$version<" <<<"$xml"; then
          ok=1
          break
        fi
        sleep 2
      done
      if [ "$ok" = 1 ]; then
        echo "PASS  $url lists $version" > "$work/feed-check-$idx.out"
        exit 0
      else
        echo "FAIL  $url lists $version" > "$work/feed-check-$idx.out"
        exit 1
      fi
    ) &
    feed_pids+=("$!")
  done
}
feed_pids=()
if [ "$channel" = nightly ] && [ "$arch" != arm64 ]; then
  if ! gh release view nightly -R "$REPO" >/dev/null 2>&1; then
    [ "$dry" = 1 ] || die "there's no nightly release to carry $nightly_dmg_name: publish the Apple Silicon nightly first"
    echo "note: there's no nightly release yet: the Apple Silicon publish makes it"
  fi
  cp -c "$dmg" "$work/$nightly_dmg_name" 2>/dev/null || cp "$dmg" "$work/$nightly_dmg_name"
  if [ "$dry" = 1 ]; then
    run gh release upload nightly -R "$REPO" --clobber "$work/$nightly_dmg_name"
    run gh release upload "$stable_tag" -R "$REPO" --clobber "$merged"
  else
    echo "+ gh release upload nightly -R $REPO --clobber $work/$nightly_dmg_name"
    gh release upload nightly -R "$REPO" --clobber "$work/$nightly_dmg_name" &
    dmg_pid=$!
    run gh release upload "$stable_tag" -R "$REPO" --clobber "$merged"
    start_feed_checks
    wait "$dmg_pid"
  fi
elif [ "$channel" = nightly ]; then
  nightly_notes="The newest nightly, always as Ardia-Nightly.dmg (https://ardia.dev/nightly). Now $version: its notes and source are at $REPO_URL/releases/tag/v$version. Every nightly's notes: $RELEASE_NOTES_URL"
  if ! gh release view nightly -R "$REPO" >/dev/null 2>&1; then
    run gh release create nightly -R "$REPO" --prerelease --latest=false --title "Ardia Nightly" --notes "$nightly_notes"
  fi
  cp -c "$dmg" "$work/Ardia-Nightly.dmg" 2>/dev/null || cp "$dmg" "$work/Ardia-Nightly.dmg"
  if [ "$dry" = 1 ]; then
    run gh release upload nightly -R "$REPO" --clobber "$work/Ardia-Nightly.dmg"
    run gh release edit nightly -R "$REPO" --notes "$nightly_notes"
    run gh release upload "$stable_tag" -R "$REPO" --clobber "$merged"
    if [ ${#windows_nightly_feed[@]} -gt 0 ]; then
      run gh release upload "$stable_tag" -R "$REPO" --clobber "${windows_nightly_feed[@]}"
    fi
  else
    echo "+ gh release upload nightly -R $REPO --clobber $work/Ardia-Nightly.dmg"
    echo "+ gh release edit nightly -R $REPO --notes $nightly_notes"
    echo "+ gh release upload $stable_tag -R $REPO --clobber $merged"
    nightly_pids=()
    gh release upload nightly -R "$REPO" --clobber "$work/Ardia-Nightly.dmg" &
    nightly_pids+=("$!")
    gh release edit nightly -R "$REPO" --notes "$nightly_notes" &
    nightly_pids+=("$!")
    if [ ${#windows_nightly_feed[@]} -gt 0 ]; then
      echo "+ gh release upload $stable_tag -R $REPO --clobber ${windows_nightly_feed[*]}"
      upload_parallel "$stable_tag" 1 "${windows_nightly_feed[@]}" &
      nightly_pids+=("$!")
    fi
    gh release upload "$stable_tag" -R "$REPO" --clobber "$merged" || die "uploading nightly release assets failed"
    start_feed_checks
    nightly_failed=0
    for pid in "${nightly_pids[@]}"; do wait "$pid" || nightly_failed=1; done
    [ "$nightly_failed" = 0 ] || die "uploading nightly release assets failed"
  fi
fi

if [ "$dry" = 0 ] && [ "$channel" = stable ]; then start_feed_checks; fi
windows_feeds_live=1
[ "$dry" = 1 ] || [ "$arch" != arm64 ] || check_windows_feeds

tap() {
  [ "${PUBLISH_TAP:-1}" = 0 ] && { echo "note: the Homebrew tap is left alone (PUBLISH_TAP=0): run update-tap.sh $version"; return 0; }; "$here/update-tap.sh" "$@"; }
[ "$dry" = 1 ] && { tap "$version" --dry-run || true; echo "dry run: nothing published"; exit 0; }
status=0
[ "$windows_feeds_live" = 1 ] || status=1
tap "$version" || { echo "FAIL  the Homebrew tap's cask is $version"; status=1; }
intel_pid=""
if [ "$status" = 0 ] && [ "$arch" = arm64 ] && [ -n "${PUBLISH_INTEL_DIST:-}" ]; then
  (
    trap 'wait || true' EXIT
    trap 'exit 130' INT TERM HUP
    work="$work/intel"
    mkdir "$work"
    export ARDIA_ARCH=x86_64 RELEASE_DIST="$PUBLISH_INTEL_DIST"
    publish_arch
  ) &
  intel_pid=$!
fi
for idx in "${!feed_pids[@]}"; do
  wait "${feed_pids[$idx]}" || status=1
  cat "$work/feed-check-$idx.out"
done
if [ "$channel" = nightly ] && [ "$arch" != arm64 ]; then
  url="$REPO_URL/releases/download/nightly/$nightly_dmg_name"
  size="$(curl -fsSLI --max-time 30 "$url" | awk 'tolower($1) == "content-length:" { n = $2 } END { print n + 0 }')"
  [ "$size" = "$(wc -c < "$dmg" | tr -d ' ')" ] && echo "PASS  $url is $version's $arch DMG" \
    || { echo "FAIL  $url is $version's $arch DMG (size $size, expected $(wc -c < "$dmg" | tr -d ' '))"; status=1; }
  to="$(curl -s -o /dev/null --max-time 15 -w '%{redirect_url}' https://ardia.dev/nightly-intel || true)"
  [ "$to" = "$url" ] && echo "PASS  https://ardia.dev/nightly-intel leads there" \
    || { echo "FAIL  https://ardia.dev/nightly-intel leads there (goes to ${to:-nothing}: deploy the site, infra/site/nginx.conf)"; status=1; }
elif [ "$channel" = nightly ]; then
  url="$NIGHTLY_DMG_URL"
  size="$(curl -fsSLI --max-time 30 "$url" | awk 'tolower($1) == "content-length:" { n = $2 } END { print n + 0 }')"
  [ "$size" = "$(wc -c < "$dmg" | tr -d ' ')" ] && echo "PASS  $url is $version's DMG" \
    || { echo "FAIL  $url is $version's DMG (size $size, expected $(wc -c < "$dmg" | tr -d ' '))"; status=1; }
  to="$(curl -s -o /dev/null --max-time 15 -w '%{redirect_url}' https://ardia.dev/nightly || true)"
  legacy_nightly_dmg_url="https://github.com/mantrakp04/ardia/releases/download/nightly/Ardia-Nightly.dmg"
  [ "$to" = "$legacy_nightly_dmg_url" ] && to="$(curl -s -o /dev/null --max-time 15 -w '%{redirect_url}' "$legacy_nightly_dmg_url" || true)"
  [ "$to" = "$NIGHTLY_DMG_URL" ] && echo "PASS  https://ardia.dev/nightly leads there" \
    || { echo "FAIL  https://ardia.dev/nightly leads there (goes to ${to:-nothing}: deploy the site, infra/site/nginx.conf)"; status=1; }
fi
if [ -n "$intel_pid" ]; then
  intel_outcome=success
  wait "$intel_pid" || intel_outcome=failure
  if [ -n "${GITHUB_OUTPUT:-}" ]; then
    echo "intel_outcome=$intel_outcome" >> "$GITHUB_OUTPUT"
  elif [ "$intel_outcome" != success ]; then
    status=1
  fi
fi
exit $status
}

publish_arch

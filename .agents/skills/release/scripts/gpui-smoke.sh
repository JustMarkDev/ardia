#!/usr/bin/env bash
set -euo pipefail

usage="usage: gpui-smoke.sh <dist> <version>
  Checks a release in <dist> (Ardia-<version>.zip and appcast.xml, as the sign job leaves them) wherever it meets the
  GPUI app, against the newest published build of its channel (a -nightly.<n> version against the newest nightly, a
  stable against the newest stable: the build those users run), each zip checked against the published appcast's
  EdDSA signature:
  - the GPUI app as this release: its appcast item is on its own channel; it keeps the identity, feed, key,
    designated requirement and every entitlement of the build it replaces; that build's own Sparkle updates a copy
    of it (update-test.sh) and, on CI, the real identity installs it from its delta when the release built one
    (delta-test.sh; a release without one serves the whole zip); data a React Native build made opens in it and
    reads back in the React Native build (carryover.sh --gpui, from the build it replaces or else the newest React
    Native stable the feed still offers, found by reading each stable's Info.plist with range requests, which for a
    stable also updates a copy of it); once the build it replaces
    and the newest stable are GPUI builds, data the build it replaces made opens in it and reads back in that build
    too (carryover.sh --gpui-update);
  - the React Native app as this release while the newest nightly is the GPUI app (the way back): the GPUI app's
    Sparkle updates a copy to it, and data it made, used in the GPUI app, reads back in it;
  - neither: nothing to check.
  GPUI_SMOKE_PLAN=1 runs the identity and channel checks and prints each update, delta and carry-over check as a
  PLAN line naming the builds it would run on, without running them.
  GPUI_SMOKE_SCOPE=carryover checks migration from the signed notarize.zip before stapling.
  GPUI_SMOKE_SCOPE=updates checks the final appcast, zip and deltas. The default runs both.
  Test copies only, in a fake home; never the real data or /Applications/Ardia.app."
dist="${1:?$usage}"
version="${2:?$usage}"
here="$(cd "$(dirname "$0")" && pwd)"
root="$(git -C "$here" rev-parse --show-toplevel)"
. "$root/scripts/lib/releases.sh"
. "$root/scripts/lib/launchservices.sh"
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/ac-gpui-smoke.XXXXXX")" && pwd -P)"
trap 'ardia_ls_forget "$work"; rm -rf "$work"' EXIT
status=0
check() { if [ "$2" = 1 ]; then echo "PASS  $1${3:+  ($3)}"; else echo "FAIL  $1${3:+  ($3)}"; status=1; fi; }
info() { /usr/libexec/PlistBuddy -c "Print :$2" "$1/Contents/Info.plist" 2>/dev/null || true; }
kind() { [ "$(info "$1" ArdiaMacApp)" = gpui ] && echo gpui || echo react-native; }
die() { echo "error: $*" >&2; exit 1; }
step() {
  local tool="$1" arg shown=()
  shift
  if [ "${GPUI_SMOKE_PLAN:-0}" = 1 ]; then
    for arg in "$@"; do
      if [ -f "$arg/Contents/Info.plist" ]; then shown+=("$(info "$arg" CFBundleShortVersionString)($(kind "$arg"))"); else shown+=("${arg##*/}"); fi
    done
    echo "PLAN  $tool ${shown[*]}${UPDATE_TEST_INSTALLED_NAME:+ as $UPDATE_TEST_INSTALLED_NAME}"
    return 0
  fi
  TMPDIR="$work" "$here/$tool" "$@"
}

zip="$dist/Ardia-$version.zip"
feed="$dist/appcast.xml"
scope="${GPUI_SMOKE_SCOPE:-all}"
case "$scope" in
  carryover) [ -f "$dist/notarize.zip" ] && zip="$dist/notarize.zip" ;;
  updates | all) [ -f "$feed" ] || die "no $feed" ;;
  *) die "unknown GPUI_SMOKE_SCOPE $scope" ;;
esac
[ -f "$zip" ] || die "no $zip"
mkdir -p "$work/new" && ditto -x -k "$zip" "$work/new"
new="$(ls -d "$work/new"/*.app | awk 'NR == 1')"
[ -d "$new" ] || die "$zip holds no app"
swiftc -O "$here/ed25519.swift" -o "$work/ed25519" 2>/dev/null

new_kind="$(kind "$new")"
[ "$scope" = all ] || [ "$new_kind" = gpui ] || die "split smoke requires a GPUI candidate"
track="$(channel_of "$version")" || exit 1
against=nightly
[ "$new_kind" = react-native ] || against="$track"
feed_exit=0
feed_status="$(curl -sSL --retry 3 -o "$work/published.xml" -w '%{http_code}' "${GPUI_SMOKE_FEED:-$LATEST_DOWNLOAD_URL/appcast.xml}" 2>"$work/feed.err")" || feed_exit=$?
[ "$feed_exit" = 0 ] || die "couldn't fetch the published appcast (curl exit $feed_exit, HTTP ${feed_status:-none}): $(head -c 200 "$work/feed.err")"
case "$feed_status" in
  200 | 000)
    [ -s "$work/published.xml" ] || die "the published appcast came back empty"
    python3 -I - "$work/published.xml" <<'APPCAST' || die "the published appcast isn't an appcast (above), so it can't say whether a nightly exists"
import sys
import xml.etree.ElementTree as tree
try:
    root = tree.parse(sys.argv[1]).getroot()
except tree.ParseError as problem:
    sys.exit(f"it doesn't parse as XML: {problem}")
if root.tag != "rss" or root.find("channel") is None:
    sys.exit(f"its root is <{root.tag}>, not <rss> with a <channel>")
APPCAST
    ;;
  404)
    [ "$new_kind" = react-native ] || die "no published appcast to check the GPUI app against"
    echo "SKIP  no published appcast yet, so no GPUI app to check this React Native release against"
    exit 0
    ;;
  *) die "couldn't fetch the published appcast (HTTP $feed_status)" ;;
esac
pick_published() {
  python3 -I - "$work/published.xml" "$version" "$1" "${2:-newest}" <<'PICK'
import sys
import xml.etree.ElementTree as tree
SPARKLE = "{http://www.andymatuschak.org/xml-namespaces/sparkle}"
path, version, channel, which = sys.argv[1:5]
try:
    root = tree.parse(path).getroot()
except tree.ParseError as problem:
    sys.exit(f"the published appcast doesn't parse: {problem}")
rows = []
for item in root.iterfind("channel/item"):
    enclosure = item.find("enclosure")
    if enclosure is None:
        continue
    short = item.findtext(SPARKLE + "shortVersionString") or enclosure.get(SPARKLE + "shortVersionString")
    build = item.findtext(SPARKLE + "version") or enclosure.get(SPARKLE + "version")
    tag = item.findtext(SPARKLE + "channel") or "stable"
    if not short or not build or not build.strip().isdigit() or short.strip() == version:
        continue
    if tag.strip() != channel:
        continue
    row = (int(build), enclosure.get("url", ""), enclosure.get("length", ""), enclosure.get(SPARKLE + "edSignature", ""))
    if not all(row[1:]) or any(c.isspace() for c in "".join(row[1:])):
        sys.exit(f"build {build}'s enclosure lacks a url, length or signature, or has spaces in one")
    rows.append(row)
rows.sort(key=lambda row: row[0], reverse=True)
for row in rows if which == "all" else rows[:1]:
    print(*row)
PICK
}
fetch_published() {
  local as="$1" build="$2" url="$3" length="$4" signature="$5" cache_dir="${GPUI_SMOKE_ZIP_CACHE:-}" cached=""
  if [ -n "$cache_dir" ] && [ -f "$cache_dir/build-$build.zip" ]; then
    if [ "$(stat -f %z "$cache_dir/build-$build.zip")" = "$length" ] \
      && "$work/ed25519" verify "$cache_dir/build-$build.zip" "$signature" "$(info "$new" SUPublicEDKey)" >/dev/null 2>&1; then
      cp -c "$cache_dir/build-$build.zip" "$work/$as.zip" 2>/dev/null || cp "$cache_dir/build-$build.zip" "$work/$as.zip"
      cached=1
    fi
  fi
  if [ -z "$cached" ]; then
    curl -fsSL --retry 3 -o "$work/$as.zip" "$url" || die "couldn't download $url"
    [ "$(stat -f %z "$work/$as.zip")" = "$length" ] && "$work/ed25519" verify "$work/$as.zip" "$signature" "$(info "$new" SUPublicEDKey)" >/dev/null 2>&1 \
      || die "build $build's zip doesn't match the appcast's length and EdDSA signature"
    if [ -n "$cache_dir" ]; then
      mkdir -p "$cache_dir"
      cp "$work/$as.zip" "$cache_dir/build-$build.zip.tmp.$$" && mv -f "$cache_dir/build-$build.zip.tmp.$$" "$cache_dir/build-$build.zip"
    fi
  fi
  mkdir -p "$work/$as" && ditto -x -k "$work/$as.zip" "$work/$as"
  published_path="$(ls -d "$work/$as"/*.app | awk 'NR == 1')"
  [ -d "$published_path" ] || die "build $build's zip holds no app"
}

previous_row="$(pick_published "$against")" || die "couldn't read the published appcast"
if [ -z "$previous_row" ]; then
  [ "$new_kind" = react-native ] || die "the published appcast has no $against to check the GPUI app against"
  echo "SKIP  no published nightly, so no GPUI app to check this React Native release against"
  exit 0
fi
read -r previous_build previous_url previous_length previous_signature <<<"$previous_row"
fetch_published "$against" "$previous_build" "$previous_url" "$previous_length" "$previous_signature"
previous="$published_path"
previous_kind="$(kind "$previous")"
echo "      this release: $version, the $new_kind app; the newest $against: $(info "$previous" CFBundleShortVersionString) (build $(info "$previous" CFBundleVersion)), the $previous_kind app"
if [ "$new_kind" = react-native ] && [ "$previous_kind" = react-native ]; then
  echo "SKIP  neither this release nor the newest nightly is the GPUI app"
  exit 0
fi

same_identity() {
  local from="$1" to="$2" what="$3" same=1 key old_dr
  for key in CFBundleIdentifier SUFeedURL SUPublicEDKey; do
    [ "$(info "$to" $key)" = "$(info "$from" $key)" ] || { same=0; echo "      $key: $(info "$from" $key) → $(info "$to" $key)"; }
  done
  check "$what keeps the bundle id, feed and update key" $same
  old_dr="$(codesign -d -r- "$from" 2>&1 | sed -n 's/^designated => //p')"
  codesign --verify -R="$old_dr" "$to" 2>"$work/dr.log" && ok=1 || ok=0
  check "$what satisfies the designated requirement it replaces (Sparkle, the keychain and TCC trust it)" $ok "$(head -c 160 "$work/dr.log")"
  [ "$(info "$to" CFBundleVersion)" -gt "$(info "$from" CFBundleVersion)" ] && ok=1 || ok=0
  check "$what has a higher build number" $ok "$(info "$from" CFBundleVersion) → $(info "$to" CFBundleVersion)"
  python3 -I - "$from" "$to" > "$work/entitlements.log" 2>&1 <<'PY' && ok=1 || ok=0
import plistlib, subprocess, sys
def entitlements(app):
    out = subprocess.run(["codesign", "-d", "--entitlements", "-", "--xml", app], capture_output=True).stdout
    return plistlib.loads(out) if out.strip() else {}
before, after = entitlements(sys.argv[1]), entitlements(sys.argv[2])
lost = []
for key, value in before.items():
    now = after.get(key)
    if isinstance(value, list):
        lost += [f"{key}: {v}" for v in value if v not in (now or [])]
    elif now != value:
        lost.append(f"{key}: {value!r} → {now!r}")
print("; ".join(lost))
sys.exit(1 if lost else 0)
PY
  check "$what keeps every entitlement of the build it replaces (passkeys, keychain groups)" $ok "$(head -c 300 "$work/entitlements.log")"
}

if [ "$new_kind" = gpui ]; then
  update_from="$previous"
  same_identity "$update_from" "$new" "the GPUI app"
  if [ "$scope" != carryover ]; then
    item_channel="$(python3 -I "$here/appcast.py" channel "$feed" "$version")" || item_channel=""
    [ "$item_channel" = "$track" ] && ok=1 || ok=0
    check "the GPUI app's appcast item is on the $track channel" "$ok" "${item_channel:-no item}"
    if [ "${GPUI_SMOKE_PLAN:-0}" = 1 ]; then
      for installed_as in Ardia.app Netnyahoo.app; do
        echo "      an install named $installed_as"
        UPDATE_TEST_INSTALLED_NAME="$installed_as" step update-test.sh "$update_from" "$new" "$feed" "$version" || status=1
      done
      step delta-test.sh "$update_from" "$dist" "$version" || status=1
    else
      mkdir -p "$work/parallel-smoke"
      UPDATE_TEST_INSTALLED_NAME=Ardia.app UPDATE_TEST_BUNDLE_ID=com.ardia.browser.updatetest.ardia step update-test.sh "$update_from" "$new" "$feed" "$version" >"$work/parallel-smoke/ardia.log" 2>&1 &
      u_ardia=$!
      UPDATE_TEST_INSTALLED_NAME=Netnyahoo.app UPDATE_TEST_BUNDLE_ID=com.ardia.browser.updatetest.netnyahoo step update-test.sh "$update_from" "$new" "$feed" "$version" >"$work/parallel-smoke/netnyahoo.log" 2>&1 &
      u_net=$!
      step delta-test.sh "$update_from" "$dist" "$version" >"$work/parallel-smoke/delta.log" 2>&1 &
      u_delta=$!
      u_ardia_rc=0 u_net_rc=0 u_delta_rc=0
      wait "$u_ardia" || u_ardia_rc=$?
      wait "$u_net" || u_net_rc=$?
      wait "$u_delta" || u_delta_rc=$?
      echo "      an install named Ardia.app"
      cat "$work/parallel-smoke/ardia.log"
      echo "      an install named Netnyahoo.app"
      cat "$work/parallel-smoke/netnyahoo.log"
      cat "$work/parallel-smoke/delta.log"
      [ "$u_ardia_rc" = 0 ] && [ "$u_net_rc" = 0 ] && [ "$u_delta_rc" = 0 ] || status=1
    fi
  fi
  if [ "$scope" = updates ] && [ "$track" = nightly ]; then exit "$status"; fi
  react_native=""
  newest_stable_kind=""
  if [ "$previous_kind" = react-native ]; then
    react_native="$update_from"
  else
    stable_rows="$(pick_published stable all)" || die "couldn't read the published appcast"
    [ -n "$stable_rows" ] || [ "$track" = stable ] || die "the published appcast has no stable to carry data from"
    walked=0
    while read -r stable_build stable_url stable_length stable_signature; do
      [ -n "$stable_build" ] || break
      walked=$((walked + 1))
      if [ "$track" = stable ] && [ "$stable_build" = "$previous_build" ]; then
        stable_kind="$previous_kind"
      else
        stable_kind="$(python3 -I "$root/scripts/release/shipped-engine.py" --app-kind "${stable_url#file://}" </dev/null)" \
          || die "couldn't read which Mac app build $stable_build's zip holds (above)"
      fi
      [ -n "$newest_stable_kind" ] || newest_stable_kind="$stable_kind"
      if [ "$stable_kind" = react-native ]; then
        fetch_published "stable-$stable_build" "$stable_build" "$stable_url" "$stable_length" "$stable_signature" </dev/null
        [ "$(kind "$published_path")" = react-native ] || die "build $stable_build's Info.plist read as the React Native app, but its zip holds the GPUI app"
        react_native="$published_path"
        if [ "$walked" = 1 ]; then
          echo "      the newest nightly is a GPUI build: data comes from the newest stable, $(info "$react_native" CFBundleShortVersionString)"
        else
          echo "      the newest stable is a GPUI build: React Native data comes from the newest React Native stable the feed still offers, $(info "$react_native" CFBundleShortVersionString)"
        fi
        break
      fi
    done <<<"$stable_rows"
  fi
  if [ "$scope" != carryover ] && [ -n "$react_native" ] && [ "$react_native" != "$update_from" ] && [ "$track" = stable ]; then
    same_identity "$react_native" "$new" "the GPUI app over the React Native stable"
    UPDATE_TEST_INSTALLED_NAME=Ardia.app step update-test.sh "$react_native" "$new" "$feed" "$version" || status=1
  fi
  if [ "$scope" = updates ]; then exit "$status"; fi
  if [ "${GPUI_SMOKE_PLAN:-0}" = 1 ]; then
    if [ "$previous_kind" = gpui ] && [ "$newest_stable_kind" = gpui ]; then
      echo "      the newest $track$([ "$track" = stable ] || echo " and the newest stable") are GPUI builds: data also comes from the newest $track, $(info "$update_from" CFBundleShortVersionString)"
      step carryover.sh "$update_from" "$new" --gpui-update || status=1
    fi
    if [ -n "$react_native" ]; then
      step carryover.sh "$react_native" "$new" --gpui || status=1
      step signed-carryover.sh "$react_native" "$new" || status=1
    else
      echo "INFO  no React Native build among the published stables, so no React Native data to carry over"
    fi
  else
    mkdir -p "$work/parallel-carry"
    carry_pids=()
    carry_logs=()
    if [ "$previous_kind" = gpui ] && [ "$newest_stable_kind" = gpui ]; then
      echo "      the newest $track$([ "$track" = stable ] || echo " and the newest stable") are GPUI builds: data also comes from the newest $track, $(info "$update_from" CFBundleShortVersionString)"
      mkdir -p "$work/carry-gpui-update"
      TMPDIR="$work/carry-gpui-update" "$here/carryover.sh" "$update_from" "$new" --gpui-update >"$work/parallel-carry/gpui-update.log" 2>&1 &
      carry_pids+=("$!")
      carry_logs+=("$work/parallel-carry/gpui-update.log")
    fi
    if [ -n "$react_native" ]; then
      mkdir -p "$work/carry-gpui" "$work/carry-signed"
      TMPDIR="$work/carry-gpui" "$here/carryover.sh" "$react_native" "$new" --gpui >"$work/parallel-carry/gpui.log" 2>&1 &
      carry_pids+=("$!")
      carry_logs+=("$work/parallel-carry/gpui.log")
      TMPDIR="$work/carry-signed" "$here/signed-carryover.sh" "$react_native" "$new" >"$work/parallel-carry/signed.log" 2>&1 &
      carry_pids+=("$!")
      carry_logs+=("$work/parallel-carry/signed.log")
    else
      echo "INFO  no React Native build among the published stables, so no React Native data to carry over"
    fi
    for idx in "${!carry_pids[@]}"; do
      rc=0
      wait "${carry_pids[$idx]}" || rc=$?
      cat "${carry_logs[$idx]}"
      [ "$rc" = 0 ] || status=1
    done
  fi
else
  same_identity "$previous" "$new" "the way back to the React Native app"
  for installed_as in Ardia.app Netnyahoo.app; do
    echo "      an install named $installed_as"
    UPDATE_TEST_INSTALLED_NAME="$installed_as" step update-test.sh "$previous" "$new" "$feed" "$version" || status=1
  done
  step carryover.sh "$new" "$previous" --gpui || status=1
fi
exit $status

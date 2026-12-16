#!/usr/bin/env bash
set -euo pipefail

usage="usage: SPARKLE_BIN=<dir> SPARKLE_KEY_FILE=<file> [ARDIA_ARCH=arm64|x86_64] [APPCAST_DELTAS=<count, default 3>] [APPCAST_DELTA_JOBS=<deltas built at once>] [APPCAST_CROSS_APP_DELTAS=build|skip] scripts/release/appcast.sh <dist> <version> <headline> <notes body file> <published appcast or empty file> [<phased rollout seconds>]"
dist="${1:?$usage}"
version="${2:?$usage}"
headline="${3:?$usage}"
body="${4:?$usage}"
base_feed="${5:?$usage}"
phased="${6:-}"
sparkle="${SPARKLE_BIN:?$usage}"
key="${SPARKLE_KEY_FILE:?$usage}"
. "$(dirname "$0")/lib.sh"
sparkle_key_file_ok "$key" || exit 1
channel="$(channel_of "$version")"
default_deltas=3
[ "$channel" = nightly ] && default_deltas=1
delta_count="${APPCAST_DELTAS:-$default_deltas}"
case "$delta_count" in '' | *[!0-9]*) die "APPCAST_DELTAS is a whole number of deltas, got '$delta_count'" ;; esac
case "${APPCAST_CROSS_APP_DELTAS:-build}" in build | skip) ;; *) die "APPCAST_CROSS_APP_DELTAS is build or skip, got '$APPCAST_CROSS_APP_DELTAS'" ;; esac
now_ms() {
  if [ "${APPCAST_TEST_FRACTIONAL_SECONDS:-0}" = 1 ]; then
    perl -MTime::HiRes=time -e 'printf "%d\n", int(time()*1000)'
  else
    echo $((SECONDS * 1000))
  fi
}
fmt_seconds() {
  if [ "${APPCAST_TEST_FRACTIONAL_SECONDS:-0}" = 1 ]; then
    awk -v ms="$1" 'BEGIN { printf "%.3f", ms / 1000 }'
  else
    echo $((($1 + 500) / 1000))
  fi
}
parse_budget_ms() {
  local name="$1" fallback="$2" least="$3" most="$4" value ms
  value="${!name:-$fallback}"
  if [ "${APPCAST_TEST_FRACTIONAL_SECONDS:-0}" = 1 ]; then
    [[ "$value" =~ ^[0-9]{1,9}(\.[0-9]{1,3})?$ ]] || die "$name is a number of seconds from $least to $most, got '$value'"
    ms="$(awk -v v="$value" -v lo="$least" -v hi="$most" 'BEGIN { if (v + 0 < lo || v + 0 > hi) exit 1; printf "%d", int(v * 1000 + 0.5) }')" \
      || die "$name is a number of seconds from $least to $most, got '$value'"
    printf -v "$5" '%d' "$ms"
  else
    [[ "$value" =~ ^[0-9]{1,9}$ ]] && ((10#$value >= least && 10#$value <= most)) || die "$name is a whole number of seconds from $least to $most, got '$value'"
    printf -v "$5" '%d' "$((10#$value * 1000))"
  fi
}
min_budget_least=1
[ "${APPCAST_TEST_FRACTIONAL_SECONDS:-0}" = 1 ] && min_budget_least=0.001
parse_budget_ms APPCAST_DELTA_FETCH_SECONDS 1800 0 86400 fetch_seconds_ms
parse_budget_ms APPCAST_DELTA_FETCH_MIN_SECONDS 30 "$min_budget_least" 86400 fetch_min_ms
parse_budget_ms APPCAST_DELTA_FETCH_PAUSE_SECONDS 5 0 86400 fetch_pause_ms
case "${APPCAST_DELTA_JOBS:-1}" in '' | *[!0-9]* | 0) die "APPCAST_DELTA_JOBS is a whole number of deltas built at once, 1 or more, got '$APPCAST_DELTA_JOBS'" ;; esac

annotate() {
  local level="$1"
  shift
  if [ -n "${GITHUB_ACTIONS:-}" ]; then echo "::$level::$*"; else echo "$level: $*" >&2; fi
}
summary() { [ -z "${GITHUB_STEP_SUMMARY:-}" ] || echo "- $*" >> "$GITHUB_STEP_SUMMARY"; }
size_of() { wc -c < "$1" | tr -d ' '; }
is_signature() { [[ "$1" =~ ^[A-Za-z0-9+/]{86}==$ ]]; }

echo "==> Appcast"
arch="$(mac_arch)" || exit 1
arch_suffix="$(mac_arch_suffix "$arch")"
feed_out="$dist/$(mac_feed_name "$arch")"
zip="$dist/$(mac_asset_stem "$version" "$arch").zip"
zip_name="$(basename "$zip")"
download_prefix="$REPO_URL/releases/download/v$version/"
updates="$dist/updates"
tools="$dist/updates.tools"
rm -rf "$updates" "$updates.home" "$updates.fetch" "$tools"
rm -f "$dist"/*.delta "$dist/appcast.built.xml"
mkdir -p "$tools" "$updates.fetch"

fresh_updates() {
  rm -rf "$updates" "$updates.home"
  mkdir -p "$updates" "$updates.home"
  cp "$zip" "$updates/"
  { printf '**%s**\n\n' "$headline"; cat "$body"; } > "$updates/${zip_name%.zip}.md"
}

trusted_key() {
  python3 -I -c '
import base64, plistlib, sys
key = plistlib.load(open(sys.argv[1], "rb")).get("SUPublicEDKey", "")
if len(base64.b64decode(key, validate=True)) != 32:
    sys.exit(1)
print(key)
' "$dist/export/Ardia.app/Contents/Info.plist" 2>/dev/null
}

new_build() {
  python3 -I -c '
import plistlib, sys
build = plistlib.load(open(sys.argv[1], "rb")).get("CFBundleVersion", "")
if not build.isdigit():
    sys.exit(1)
print(build)
' "$dist/export/Ardia.app/Contents/Info.plist" 2>/dev/null
}

verifier() {
  if [ -n "${APPCAST_ED25519:-}" ]; then
    echo "$APPCAST_ED25519"
  else
    swiftc -O "$root/.claude/skills/release/scripts/ed25519.swift" -o "$tools/ed25519" 2>/dev/null && echo "$tools/ed25519"
  fi
}

release_build="$(new_build)" || die "the exported app ($dist/export/Ardia.app) has no numeric CFBundleVersion"
fresh_updates
problem=""
wanted=0
bases=()
base_zips=()
skipped_bases=()
public_key=""
ed25519=""
prefetch_dir="${APPCAST_PREFETCH_DIR:-}"
if [ "$delta_count" = 0 ]; then
  annotate warning "APPCAST_DELTAS=0: $version ships without Sparkle deltas, so every update downloads the whole zip"
elif [ ! -s "$base_feed" ]; then
  echo "note: no published appcast to build deltas from: $version ships without them"
elif ! public_key="$(trusted_key)" || ! ed25519="$(verifier)"; then
  annotate warning "no SUPublicEDKey in the exported app or no Ed25519 verifier, so earlier zips can't be checked: $version ships without deltas"
  problem="the earlier zips can't be checked"
else
  base_lines="$(appcast delta-bases "$base_feed" "$version" "$delta_count")" || die "couldn't read the published appcast for the zips to build deltas from"
  fetch_items=()
  seen_names=" $zip_name "
  while read -r base_build base_url base_length base_signature; do
    [ -n "$base_build" ] || continue
    wanted=$((wanted + 1))
    base_name="${base_url##*/}"
    if [[ "$seen_names" == *" $base_name "* ]]; then
      annotate warning "build $base_build's zip is named $base_name, like a file already staged: no delta from it"
      continue
    fi
    seen_names+="$base_name "
    fetch_items+=("$base_build"$'\t'"$base_url"$'\t'"$base_length"$'\t'"$base_signature"$'\t'"$base_name")
  done <<<"$base_lines"
  fetch_pids=()
  fetch_idx=0
  fetch_deadline_ms=$(($(now_ms) + fetch_seconds_ms))
  for item in ${fetch_items[@]+"${fetch_items[@]}"}; do
    IFS=$'\t' read -r base_build base_url base_length base_signature base_name <<<"$item"
    fetch_idx=$((fetch_idx + 1))
    staging="$updates.fetch/$fetch_idx"
    mkdir -p "$staging"
    (
      base_zip="$staging/$base_name"
      fetched=0
      if [ -n "$prefetch_dir" ] && [ -f "$prefetch_dir/$base_build/$base_name" ]; then
        cp "$prefetch_dir/$base_build/$base_name" "$base_zip"
        fetched=1
      else
        for attempt in 1 2 3; do
          budget_ms=$((fetch_deadline_ms - $(now_ms)))
          [ "$budget_ms" -ge "$fetch_min_ms" ] || break
          if curl -fsSL --connect-timeout 20 --max-time "$(fmt_seconds "$budget_ms")" -o "$base_zip" "$base_url"; then
            fetched=1
            break
          fi
          [ "$attempt" = 3 ] || [ $((fetch_deadline_ms - $(now_ms) - fetch_min_ms)) -lt "$fetch_pause_ms" ] || sleep "$(fmt_seconds "$fetch_pause_ms")"
        done
      fi
      if [ "$fetched" = 0 ]; then
        if [ $((fetch_deadline_ms - $(now_ms))) -lt "$fetch_min_ms" ]; then
          echo "timeout" > "$staging/.status"
        else
          echo "download" > "$staging/.status"
        fi
        exit 0
      fi
      if ! is_signature "$base_signature" || [ "$(size_of "$base_zip")" != "$base_length" ] \
        || ! "$ed25519" verify "$base_zip" "$base_signature" "$public_key" >/dev/null 2>&1; then
        echo "verify" > "$staging/.status"
        exit 0
      fi
      echo "ok" > "$staging/.status"
    ) &
    fetch_pids+=("$!")
  done
  for pid in ${fetch_pids[@]+"${fetch_pids[@]}"}; do
    wait "$pid" || true
  done
  fetch_idx=0
  for item in ${fetch_items[@]+"${fetch_items[@]}"}; do
    IFS=$'\t' read -r base_build base_url base_length base_signature base_name <<<"$item"
    fetch_idx=$((fetch_idx + 1))
    staging="$updates.fetch/$fetch_idx"
    status="$(cat "$staging/.status" 2>/dev/null || echo download)"
    case "$status" in
      ok)
        mv "$staging/$base_name" "$updates/$base_name"
        bases+=("$base_build")
        base_zips+=("$base_name")
        echo "    build $base_build's zip: downloaded and verified ($(( $(size_of "$updates/$base_name") / 1048576 )) MB)"
        ;;
      timeout)
        annotate warning "out of time for earlier zips (APPCAST_DELTA_FETCH_SECONDS): no delta from build $base_build"
        ;;
      download)
        annotate warning "couldn't download build $base_build ($base_url) to build a delta from"
        ;;
      verify)
        annotate warning "build $base_build's zip ($base_url) doesn't match the length and EdDSA signature the published appcast lists, checked with the app's SUPublicEDKey: no delta from it"
        ;;
    esac
  done
fi
rm -rf "$updates.fetch"

app_kind_of_zip() {
  python3 -I -c '
import plistlib, re, sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as archive:
    plists = [name for name in archive.namelist() if re.fullmatch(r"[^/]+\.app/Contents/Info\.plist", name)]
    if len(plists) != 1:
        sys.exit(1)
    info = plistlib.loads(archive.read(plists[0]))
print("gpui" if info.get("ArdiaMacApp") == "gpui" else "react-native")
' "$1" 2>/dev/null
}

skip_other_app() {
  local new_kind index kind kept=() kept_zips=()
  [ "${APPCAST_CROSS_APP_DELTAS:-build}" = skip ] || return 0
  new_kind="$(python3 -I -c 'import plistlib, sys; print("gpui" if plistlib.load(open(sys.argv[1], "rb")).get("ArdiaMacApp") == "gpui" else "react-native")' "$dist/export/Ardia.app/Contents/Info.plist")"
  for index in "${!bases[@]}"; do
    if kind="$(app_kind_of_zip "$updates/${base_zips[$index]}")" && [ "$kind" != "$new_kind" ]; then
      echo "    no delta: build ${bases[$index]} is the $kind app and this release the $new_kind app (APPCAST_CROSS_APP_DELTAS=skip)"
      skipped_bases+=("${bases[$index]}")
      rm -f "$updates/${base_zips[$index]}"
    else
      kept+=("${bases[$index]}")
      kept_zips+=("${base_zips[$index]}")
    fi
  done
  bases=(${kept[@]+"${kept[@]}"})
  base_zips=(${kept_zips[@]+"${kept_zips[@]}"})
}

delta_jobs() {
  local cpus memory jobs
  if [ -n "${APPCAST_DELTA_JOBS:-}" ]; then
    echo "$APPCAST_DELTA_JOBS"
    return
  fi
  cpus="$(sysctl -n hw.ncpu 2>/dev/null || echo 2)"
  memory="$(sysctl -n hw.memsize 2>/dev/null || echo 8589934592)"
  jobs=$((cpus / 2))
  [ $((memory / 6442450944)) -ge "$jobs" ] || jobs=$((memory / 6442450944))
  [ "$jobs" -ge 1 ] || jobs=1
  echo "$jobs"
}

prebuild_deltas() {
  local trees="$updates.trees" new_app jobs index build name state detail kept=() kept_zips=() started=$SECONDS first_build="" skip_apply_build=""
  if [ ! -x "$sparkle/BinaryDelta" ]; then
    echo "note: no BinaryDelta in $sparkle: generate_appcast builds the deltas itself, one after another"
    return 0
  fi
  jobs="$(delta_jobs)"
  [ "$jobs" -le "${#bases[@]}" ] || jobs="${#bases[@]}"
  ardia_ls_forget "$trees"
  rm -rf "$trees"
  mkdir -p "$trees"
  if [ -d "$dist/export/Ardia.app" ] && [ -f "$dist/export/Ardia.app/Contents/Info.plist" ]; then
    new_app="$dist/export/Ardia.app"
  else
    mkdir -p "$trees/new"
    ditto -x -k "$zip" "$trees/new" || die "couldn't unpack $zip_name to build deltas from it"
    new_app="$(find "$trees/new" -mindepth 1 -maxdepth 1 -name '*.app' -type d)"
    [ -n "$new_app" ] && [ "$(wc -l <<<"$new_app" | tr -d ' ')" = 1 ] || die "$zip_name doesn't hold exactly one app"
  fi
  for index in "${!bases[@]}"; do
    build="${bases[$index]}"
    ln "$updates/${base_zips[$index]}" "$trees/$build.zip"
    if [ -n "$prefetch_dir" ] && [ -f "$prefetch_dir/$build/.unpacked" ] && [ -d "$prefetch_dir/$build/unpacked" ]; then
      mv "$prefetch_dir/$build/unpacked" "$trees/$build.tree"
      touch "$trees/$build.tree/.preunpacked"
    fi
  done
  first_build="${bases[0]:-}"
  [ "${APPCAST_DELTA_SKIP_FIRST_APPLY:-0}" = 1 ] && skip_apply_build="$first_build"
  echo "    ${#bases[@]} delta(s) from build(s) ${bases[*]}, $jobs at a time"
  printf '%s\n' "${bases[@]}" | SPARKLE_BIN="$sparkle" APPCAST_DELTA_SKIP_APPLY_BUILD="$skip_apply_build" xargs -n 1 -P "$jobs" \
    "$root/scripts/release/sparkle-delta.sh" "$trees" "$new_app" "$zip_size" || true
  for index in "${!bases[@]}"; do
    build="${bases[$index]}"
    name="${base_zips[$index]}"
    read -r state detail 2>/dev/null < "$trees/$build.result" || { state=failed; detail="the delta from build $build left no result"; }
    case "$state" in
      built)
        mv "$trees/${detail%% *}" "$updates/"
        kept+=("$build")
        kept_zips+=("$name")
        ;;
      *)
        annotate warning "no delta from build $build: $detail"
        rm -f "$updates/$name"
        ;;
    esac
  done
  ardia_ls_forget "$trees"
  rm -rf "$trees"
  bases=(${kept[@]+"${kept[@]}"})
  base_zips=(${kept_zips[@]+"${kept_zips[@]}"})
  echo "    ${#bases[@]} delta(s) built in $((SECONDS - started)) s"
}

phased_args=()
[ -n "$phased" ] && phased_args=(--phased-rollout-interval "$phased")
[ "$channel" = nightly ] && phased_args+=(--channel nightly)
generate() {
  HOME="$updates.home" CFFIXED_USER_HOME="$updates.home" \
    "$sparkle/generate_appcast" --ed-key-file "$key" ${phased_args[@]+"${phased_args[@]}"} \
    --versions "$release_build" --maximum-deltas "$1" \
    --download-url-prefix "$download_prefix" \
    --embed-release-notes --full-release-notes-url "$RELEASE_NOTES_URL" \
    --link "$REPO_URL" -o "$updates/appcast.xml" "$updates" || return 1
  appcast only "$updates/appcast.xml" "$version" "$updates/built.xml" || return 1
}

zip_size="$(size_of "$zip")"
made=()
delta_files=()
check_deltas() {
  local lines from url length signature name file new_build
  made=()
  delta_files=()
  lines="$(appcast deltas "$updates/built.xml" "$version")" || { problem="couldn't read the deltas generate_appcast listed"; return 1; }
  new_build="$(appcast newest-build "$updates/built.xml")" || { problem="couldn't read the build generate_appcast listed"; return 1; }
  while read -r from url length signature; do
    [ -n "$from" ] || continue
    name="${url##*/}"
    file="$updates/$name"
    [ "$url" = "$download_prefix$name" ] || { problem="the delta from build $from points at $url, not at v$version's release"; return 1; }
    [ "$name" = "Ardia$new_build-$from.delta" ] || { problem="the delta from build $from is named $name, not Ardia$new_build-$from.delta"; return 1; }
    [ -f "$file" ] || { problem="the appcast lists $name, but generate_appcast didn't write it"; return 1; }
    is_signature "$signature" || { problem="$name has no well-formed sparkle:edSignature"; return 1; }
    [[ "$length" =~ ^[0-9]+$ ]] && [ "$length" = "$(size_of "$file")" ] || { problem="the appcast's length for $name is $length, the file is $(size_of "$file")"; return 1; }
    [ "$length" -gt 0 ] && [ "$length" -lt "$zip_size" ] || { problem="$name is $length bytes, not smaller than the $zip_size-byte zip"; return 1; }
    "$ed25519" verify "$file" "$signature" "$public_key" >/dev/null 2>&1 || { problem="$name's EdDSA signature doesn't verify with the app's SUPublicEDKey"; return 1; }
    made+=("$from")
    delta_files+=("$file")
  done <<<"$lines"
}

[ "${#bases[@]}" = 0 ] || skip_other_app
[ "${#bases[@]}" = 0 ] || prebuild_deltas
if [ "${#bases[@]}" -gt 0 ]; then
  generate_started=$SECONDS
  echo "    generate_appcast: signing the zip and ${#bases[@]} delta(s)"
  if ! generate "${#bases[@]}"; then
    problem="generate_appcast failed with the earlier zips"
  else
    check_deltas || true
  fi
  echo "    generate_appcast: done in $((SECONDS - generate_started)) s"
  if [ -n "$problem" ]; then
    annotate warning "$problem: $version ships without deltas, its appcast built again from the new zip alone"
    bases=()
    made=()
    delta_files=()
    fresh_updates
    generate 0 || die "generate_appcast failed on the new zip alone"
  fi
else
  generate 0 || die "generate_appcast failed"
fi
[ -z "$(appcast deltas "$updates/built.xml" "$version")" ] || [ "${#delta_files[@]}" -gt 0 ] \
  || die "the appcast built from the new zip alone lists deltas"
arch_named_delta() {
  local file="$1" name renamed
  name="${file##*/}"
  renamed="${name%.delta}$arch_suffix.delta"
  python3 -I -c '
import sys
path, old, new = sys.argv[1:]
xml = open(path).read()
quoted = "\"" + old + "\""
if xml.count(quoted) != 1:
    sys.exit(f"error: {path} names {old} {xml.count(quoted)} times, not once")
open(path, "w").write(xml.replace(quoted, "\"" + new + "\""))
' "$updates/built.xml" "$download_prefix$name" "$download_prefix$renamed" || die "couldn't give $name its $arch name in the appcast"
  mv "$file" "$dist/$renamed"
}
for file in ${delta_files[@]+"${delta_files[@]}"}; do
  if [ -n "$arch_suffix" ]; then arch_named_delta "$file"; else mv "$file" "$dist/"; fi
done
if [ -s "$base_feed" ]; then
  appcast merge "$base_feed" "$updates/built.xml" "$version" "$feed_out"
else
  mv "$updates/built.xml" "$feed_out"
fi
appcast item "$feed_out" "$version" >/dev/null || die "${feed_out##*/} has no single item for $version"

skipped_note=""
[ "${#skipped_bases[@]}" = 0 ] || skipped_note="; none from build(s) ${skipped_bases[*]}, the other Mac app (APPCAST_CROSS_APP_DELTAS=skip)"
if [ "${#made[@]}" -gt 0 ]; then
  echo "PASS  ${#made[@]} signed Sparkle delta(s) for $version, from build(s) ${made[*]}"
  summary "Sparkle deltas: ${#made[@]} (from builds ${made[*]}$skipped_note)"
  [ "${#made[@]}" -ge "${#bases[@]}" ] || echo "note: ${#bases[@]} earlier build(s) were there (${bases[*]}); generate_appcast skips a delta that isn't smaller than the zip"
elif [ -n "$problem" ]; then
  summary "Sparkle deltas: none ($problem)"
elif [ "${#bases[@]}" -gt 0 ]; then
  annotate warning "generate_appcast made no delta for $version from build(s) ${bases[*]}: every update downloads the whole zip"
  summary "Sparkle deltas: none, although builds ${bases[*]} were there to build them from"
elif [ "${#skipped_bases[@]}" -gt 0 ] && [ "$wanted" = "${#skipped_bases[@]}" ]; then
  echo "note: $version ships without deltas: every earlier build is the other Mac app (APPCAST_CROSS_APP_DELTAS=skip)"
  summary "Sparkle deltas: none (builds ${skipped_bases[*]} are the other Mac app, APPCAST_CROSS_APP_DELTAS=skip)"
elif [ "$wanted" -gt 0 ]; then
  annotate warning "none of the $wanted earlier zips to build deltas from could be used (above): $version ships without deltas"
  summary "Sparkle deltas: none (the earlier zips couldn't be downloaded or verified)"
else
  summary "Sparkle deltas: none (no earlier $channel release to build them from)"
fi
rm -rf "$updates" "$updates.home" "$tools"

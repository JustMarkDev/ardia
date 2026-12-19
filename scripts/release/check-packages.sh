#!/usr/bin/env bash
set -euo pipefail
usage="usage: [ARDIA_ARCH=arm64|x86_64] scripts/release/check-packages.sh <dist> <version> [--zip-only|--dmg-only]  (the update zip holds exactly Ardia.app with this build's id and version; the DMG holds exactly Ardia.app and the Applications link)"
dist="${1:?$usage}"
version="${2:?$usage}"
mode="${3:-all}"
case "$mode" in all | --zip-only | --dmg-only) ;; *) echo "error: unknown mode $mode ($usage)" >&2; exit 1 ;; esac
root="$(cd "$(dirname "$0")/../.." && pwd -P)"
. "$root/scripts/lib/releases.sh"
. "$root/scripts/lib/launchservices.sh"
. "$root/scripts/lib/hdiutil.sh"
stem="$(mac_asset_stem "$version")"
zip="$dist/$stem.zip"
dmg="$dist/$stem.dmg"
app_name="Ardia.app"
status=0
fail() { echo "FAIL $*"; status=1; }
if [ "$mode" != --dmg-only ]; then
  tops="$(zipinfo -1 "$zip" | cut -d/ -f1 | sort -u)"
  [ "$tops" = "$app_name" ] || fail "$zip's top-level entries are '$(echo $tops)', not exactly $app_name (an install named otherwise, /Applications/Netnyahoo.app included, takes it by its CFBundleName, Ardia)"
  plist="$(mktemp)"
  unzip -p "$zip" "$app_name/Contents/Info.plist" > "$plist" 2>/dev/null || fail "$zip has no $app_name/Contents/Info.plist"
  [ "$(plutil -extract CFBundleIdentifier raw "$plist" 2>/dev/null)" = com.ardia.browser ] || fail "$zip's app isn't com.ardia.browser"
  [ "$(plutil -extract CFBundleShortVersionString raw "$plist" 2>/dev/null)" = "$version" ] || fail "$zip's app isn't $version"
  rm -f "$plist"
  if [ "${REQUIRE_STAPLE:-0}" = 1 ]; then
    unpacked="$(mktemp -d)"
    ditto -x -k "$zip" "$unpacked" && xcrun stapler validate "$unpacked/$app_name" || fail "$zip lacks a stapled app"
    ardia_ls_forget "$unpacked"
    rm -rf "$unpacked"
  fi
fi
if [ "$mode" = --zip-only ]; then
  [ "$status" = 0 ] && echo "packages ok: $zip holds $app_name (com.ardia.browser $version)"
  exit "$status"
fi
mnt="$(mktemp -d)"
release_mnt() { hdiutil detach "$mnt" -force >/dev/null 2>&1 || true; }
hdiutil_retry release_mnt attach -nobrowse -readonly -mountpoint "$mnt" "$dmg" >/dev/null || fail "can't mount $dmg"
if [ "${REQUIRE_STAPLE:-0}" = 1 ]; then
  xcrun stapler validate "$dmg" || fail "$dmg lacks its ticket"
fi
codesign --verify --deep --strict "$mnt/$app_name" || fail "$dmg's $app_name signature doesn't verify"
shown="$(ls "$mnt" | sort | tr '\n' ' ')"
[ "$shown" = "Applications Ardia.app " ] || fail "$dmg shows '$shown', not exactly Ardia.app and Applications"
[ "$(plutil -extract CFBundleShortVersionString raw "$mnt/Ardia.app/Contents/Info.plist" 2>/dev/null)" = "$version" ] || fail "$dmg's Ardia.app isn't $version"
hdiutil detach "$mnt" >/dev/null 2>&1 || true
if [ "$status" = 0 ]; then
  if [ "$mode" = --dmg-only ]; then
    echo "packages ok: $dmg holds $app_name (com.ardia.browser $version)"
  else
    echo "packages ok: $zip holds $app_name (com.ardia.browser $version); $dmg holds Ardia.app"
  fi
fi
exit "$status"

#!/usr/bin/env bash
set -euo pipefail

usage="usage: [ARDIA_ARCH=arm64|x86_64] scripts/release/package.sh <dist> <version> <identity> [--zip-only|--dmg-only]  (the update zip and the signed DMG of <dist>/export/Ardia.app, named Ardia-<version>-x86_64 for the Intel app)"
dist="${1:?$usage}"
version="${2:?$usage}"
identity="${3:-}"
mode="${4:-all}"
[ "$mode" = --zip-only ] || : "${identity:?$usage}"
case "$mode" in all | --zip-only | --dmg-only) ;; *) echo "error: unknown mode $mode ($usage)" >&2; exit 1 ;; esac
. "$(dirname "$0")/lib.sh"
. "$root/scripts/lib/hdiutil.sh"
stem="$(mac_asset_stem "$version")"
app="$dist/export/Ardia.app"
dmg="$dist/$stem.dmg"

if [ "$mode" != --dmg-only ]; then
  echo "==> Package zip"
  ditto -c -k --keepParent "$app" "$dist/$stem.zip"
fi
if [ "$mode" = --zip-only ]; then
  exit 0
fi
echo "==> Package DMG"
staging="$dist/dmg"
mkdir -p "$staging"
rm -rf "$staging/Ardia.app"
cp -cpR "$app" "$staging/Ardia.app" 2>/dev/null || { rm -rf "$staging/Ardia.app"; ditto "$app" "$staging/Ardia.app"; }
ln -s /Applications "$staging/Applications"
cp "$root/scripts/dmg/background.tiff" "$staging/.background.tiff"
cp "$root/scripts/dmg/DS_Store" "$staging/.DS_Store"
cp "$app/Contents/Resources/AppIcon.icns" "$staging/.VolumeIcon.icns"
mkdir -p "$staging/.fseventsd" && touch "$staging/.fseventsd/no_log"
dmg_rw="$dist/dmg-rw.dmg" dmg_mnt="$dist/dmg-mnt"
rm -rf "$dmg_rw" "$dmg_mnt" && mkdir "$dmg_mnt"
drop_dmg_rw() { rm -f "$dmg_rw"; }
release_dmg_mnt() { hdiutil detach "$dmg_mnt" -force >/dev/null 2>&1 || true; }
drop_dmg() { rm -f "$dmg"; }
hdiutil_retry drop_dmg_rw create -volname Ardia -srcfolder "$staging" -format UDRW -ov "$dmg_rw" >/dev/null
ardia_ls_forget "$staging"
rm -rf "$staging"
hdiutil_retry release_dmg_mnt attach "$dmg_rw" -nobrowse -noautoopen -noverify -mountpoint "$dmg_mnt" >/dev/null
SetFile -a C "$dmg_mnt" || { release_dmg_mnt; die "couldn't flag the volume's icon"; }
dmg_mounted() { mount | grep -F " on $(cd "$dmg_mnt" && pwd -P) (" >/dev/null; }
for attempt in 1 2 3 4 5; do
  hdiutil detach "$dmg_mnt" >/dev/null 2>&1 || true
  dmg_mounted || break
  [ "$attempt" = 5 ] && { release_dmg_mnt; ! dmg_mounted || die "couldn't eject $dmg_mnt"; break; }
  sleep 2
done
dmg_chunks=(-imagekey udif-chunk-size=8192)
[ "${ARDIA_DMG_CHUNK:-on}" = off ] && dmg_chunks=()
hdiutil_retry drop_dmg convert "$dmg_rw" -format ULFO ${dmg_chunks[@]+"${dmg_chunks[@]}"} -ov -o "$dmg" >/dev/null
rm -rf "$dmg_rw" "$dmg_mnt"
sign_as "$identity" "$dmg"

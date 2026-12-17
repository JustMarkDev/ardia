#!/usr/bin/env bash
set -euo pipefail

usage="usage: scripts/release/export-sign.sh <dist> <archive> <identity> <provisioning profile>"
dist="${1:?$usage}"
archive="${2:?$usage}"
identity="${3:?$usage}"
provisioning_profile="${4:-}"
. "$(dirname "$0")/lib.sh"
arch="$(mac_arch)" || exit 1
app="$dist/export/Ardia.app"
[ -n "$provisioning_profile" ] || die "the GPUI app has no Xcode archive to export: set RELEASE_PROVISIONING_PROFILE to the Developer ID profile"

app_entitlements="$root/crates/ardia-app/resources/release/Ardia.entitlements"
grants_browser_passkeys "$provisioning_profile" && app_entitlements="$root/crates/ardia-app/resources/release/Ardia-ICloudPasskeys.entitlements"
echo "==> Export (Developer ID, $(basename "$provisioning_profile"), $(basename "$app_entitlements"))"
"$root/scripts/lib/export-developer-id.sh" "$archive/Products/Applications/Ardia.app" "$app" "$provisioning_profile" \
  "$app_entitlements" "$identity" com.ardia.browser > "$dist/export.log" 2>&1 || { cat "$dist/export.log" >&2; exit 1; }
[ "$(lipo -archs "$app/Contents/MacOS/Ardia")" = "$arch" ] || die "the app's executable is $(lipo -archs "$app/Contents/MacOS/Ardia"), not $arch"

echo "==> Official plugins (fetched on Install; the app carries only the pin and the program registry)"
plist="$app/Contents/Info.plist"
[ ! -e "$app/Contents/Resources/Plugins" ] || die "the export bundles plugins; official plugins are fetched on Install"
/usr/libexec/PlistBuddy -c "Delete :ArdiaBuiltInPlugins" "$plist" 2>/dev/null || true
signed_pin="$(python3 -I "$root/scripts/release/official-plugins.py" signed-pin)" || die "the official plugins' pin couldn't be read"
plutil -replace ArdiaOfficialPlugins -json "$signed_pin" "$plist" || die "couldn't write ArdiaOfficialPlugins into Info.plist"
registry="$(python3 -I "$root/scripts/release/official-plugins.py" registry)" || die "the pin's program registry couldn't be made"
plutil -replace ArdiaProgramRegistry -json "$registry" "$plist" || die "couldn't write ArdiaProgramRegistry into Info.plist"

echo "==> Licenses"
licenses="$app/Contents/Resources/Licenses"
mkdir -p "$licenses"
cp "$root"/LICENSE* "$root/NOTICE" "$licenses/"

echo "==> Sign Chrome's framework"
entitlements_dir="$ardiacore/scripts/signing"
fw="$app/Contents/Frameworks/Chromium Framework.framework"
fwv="$(cd "$fw/Versions/Current" && pwd -P)" || die "no Chromium Framework.framework in the export"
"$ardiacore/scripts/strip-engine.sh" "$app" "$dist/symbols"
"$ardiacore/scripts/prune-bundle.sh" "$app"
sign_pids=()
for lib in "$fwv"/Libraries/*.dylib; do
  sign_as "$identity" "$lib" &
  sign_pids+=("$!")
done
for helper in "$fwv"/Helpers/*.app; do
  case "$(basename "$helper")" in
    *"Renderer).app") sign_as "$identity" --options restrict,kill,runtime --entitlements "$entitlements_dir/renderer.entitlements" "$helper" & ;;
    *"GPU).app") sign_as "$identity" --options restrict,kill,runtime --entitlements "$entitlements_dir/gpu.entitlements" "$helper" & ;;
    *) sign_as "$identity" --options restrict,library,kill,runtime "$helper" & ;;
  esac
  sign_pids+=("$!")
done
sign_as "$identity" --options restrict,library,kill,runtime "$fwv/Helpers/chrome_crashpad_handler" &
sign_pids+=("$!")
sign_as "$identity" --options restrict,library,kill,runtime "$fwv/Helpers/app_mode_loader" &
sign_pids+=("$!")
if [ -e "$fwv/Helpers/web_app_shortcut_copier" ]; then
  sign_as "$identity" --options restrict,library,kill,runtime \
    --identifier com.ardia.browser.web_app_shortcut_copier "$fwv/Helpers/web_app_shortcut_copier" &
  sign_pids+=("$!")
fi
sign_failed=0
for pid in "${sign_pids[@]}"; do
  wait "$pid" || sign_failed=1
done
[ "$sign_failed" = 0 ] || die "signing Chrome's framework inner binaries failed"
sign_as "$identity" "$fw"
for shim in libardia_translate.dylib libardia_popovers.dylib; do
  shim_dylib="$app/Contents/Frameworks/$shim"
  [ ! -e "$shim_dylib" ] || sign_as "$identity" --options runtime "$shim_dylib"
done
sign_as "$identity" --preserve-metadata=entitlements,requirements,flags,runtime "$app"

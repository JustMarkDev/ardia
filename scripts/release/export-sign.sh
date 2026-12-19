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
  "$app_entitlements" "$identity" com.ardia.browser "$dist" > "$dist/export.log" 2>&1 || { cat "$dist/export.log" >&2; exit 1; }
[ "$(lipo -archs "$app/Contents/MacOS/Ardia")" = "$arch" ] || die "the app's executable is $(lipo -archs "$app/Contents/MacOS/Ardia"), not $arch"

#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
vendor="${UBOL_VENDOR_DIR:?set UBOL_VENDOR_DIR}"

UBOL_VERSION="2026.1214.1444"
UBOL_SHA256="c66ae43e4c222b148e861b2933f616be82e7be945a1c8af6c82deb7a08e80b18"
UBOL_CHROMIUM_SHA256="44d797ceb216896ee5bc61534f04fea7c147ab64b6fc216883499e92000c8fda"
ubol="$vendor"
stamp="$UBOL_VERSION-$(shasum -a 256 "$here/ubol-webkit.py" | cut -c1-16)"
installed() { [ -f "$ubol/.version" ] && [ "$(cat "$ubol/.version")" = "$stamp" ]; }
if ! installed && [ -z "${UBOL_LOCKED:-}" ]; then
  mkdir -p "$ubol"
  UBOL_LOCKED=1 exec lockf -k -t 600 "$ubol/.lock" "$0"
fi
fetch() {
  local zip="$ubol/uBOLite_$UBOL_VERSION.$1.zip"
  if [ ! -f "$zip" ]; then
    local url="https://github.com/uBlockOrigin/uBOL-home/releases/download/$UBOL_VERSION/uBOLite_$UBOL_VERSION.$1.zip"
    echo "Downloading $url" >&2
    curl -fL --proto '=https' --tlsv1.2 --connect-timeout 15 --max-time 300 --speed-limit 1024 --speed-time 30 --retry 3 -o "$zip.part" "$url" || return 1
    mv "$zip.part" "$zip" || return 1
  fi
  if ! echo "$2  $zip" | shasum -a 256 -c - >&2; then
    rm -f "$zip"
    echo "error: $zip doesn't match its pinned SHA-256; removed it so the next build downloads it again" >&2
    return 1
  fi
  echo "$zip"
}
if ! installed; then
  safari="$(fetch safari "$UBOL_SHA256")"
  chromium="$(fetch chromium "$UBOL_CHROMIUM_SHA256")"
  rm -rf "$ubol/unzip" "$ubol/unzip-chromium" "$ubol/rules.new"
  unzip -q "$safari" 'rulesets/*' manifest.json js/scripting/css-procedural-api.js -d "$ubol/unzip"
  unzip -q "$chromium" 'rulesets/*' -d "$ubol/unzip-chromium"
  python3 -I "$here/ubol-webkit.py" "$ubol/unzip" "$ubol/rules.new" "$UBOL_VERSION" "$ubol/unzip-chromium"
  rm -rf "$ubol/unzip" "$ubol/unzip-chromium" "$ubol/rules"
  mv "$ubol/rules.new" "$ubol/rules"
  echo "$stamp" > "$ubol/.version"
  find "$ubol" -maxdepth 1 -name 'uBOLite_*.zip' ! -name "uBOLite_$UBOL_VERSION.*" -delete
fi

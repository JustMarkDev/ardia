#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
vendor="${UBOL_VENDOR_DIR:?set UBOL_VENDOR_DIR}"

UBOL_VERSION="2026.1218.1630"
UBOL_SHA256="9d61f8c101a7f51cdaf2935d579fa047b9467f030924703d5f561a75406fb5dd"
UBOL_CHROMIUM_SHA256="2d2e82a714af645f79a7701dc145f4a0bbf75f966df007bc3830b123f62b14c7"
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

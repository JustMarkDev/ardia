#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
vendor="${HSTS_VENDOR_DIR:?set HSTS_VENDOR_DIR}"

CHROMIUM_TAG="158.0.8127.36"
HSTS_SHA256="d132107cad8e71df05e39b042a23843ea1eba648f8206f42ab59e070e2d2486c"
out="$vendor"
stamp="$CHROMIUM_TAG-$HSTS_SHA256-$(shasum -a 256 "$here/hsts-preload.py" | cut -c1-16)"
installed() { [ -f "$out/.version" ] && [ "$(cat "$out/.version")" = "$stamp" ]; }
if ! installed && [ -z "${HSTS_LOCKED:-}" ]; then
  mkdir -p "$out"
  HSTS_LOCKED=1 exec lockf -k -t 600 "$out/.lock" "$0"
fi
if ! installed; then
  json="$out/transport_security_state_static.$CHROMIUM_TAG.json"
  sources=(
    "base64 https://chromium.googlesource.com/chromium/src/+/refs/tags/$CHROMIUM_TAG/net/http/transport_security_state_static.json?format=TEXT"
    "raw https://raw.githubusercontent.com/chromium/chromium/$CHROMIUM_TAG/net/http/transport_security_state_static.json"
  )
  fetch_pinned() {
    local encoding=$1 url=$2
    rm -f "$json.part" "$json.download"
    echo "Downloading $url" >&2
    curl -fsSL --proto '=https' --tlsv1.2 --connect-timeout 15 --max-time 300 --speed-limit 1024 --speed-time 30 --retry 3 -o "$json.download" "$url" || return 1
    if [ "$encoding" = base64 ]; then
      base64 -d -i "$json.download" -o "$json.part" || return 1
      rm -f "$json.download"
    else
      mv "$json.download" "$json.part"
    fi
    if ! echo "$HSTS_SHA256  $json.part" | shasum -a 256 -c - >&2; then
      echo "warning: $url doesn't match the pinned SHA-256 of Chromium's HSTS preload list at $CHROMIUM_TAG" >&2
      return 1
    fi
  }
  if [ ! -f "$json" ] || ! echo "$HSTS_SHA256  $json" | shasum -a 256 -c - >/dev/null 2>&1; then
    fetched=
    for source in "${sources[@]}"; do
      if fetch_pinned "${source%% *}" "${source#* }"; then
        fetched=1
        break
      fi
    done
    rm -f "$json.download"
    if [ -z "$fetched" ]; then
      rm -f "$json.part"
      echo "error: no source served Chromium's HSTS preload list at $CHROMIUM_TAG matching its pinned SHA-256" >&2
      exit 1
    fi
    mv "$json.part" "$json"
  fi
  rm -rf "$out/hosts.new"
  python3 -I "$here/hsts-preload.py" "$json" "$out/hosts.new"
  rm -rf "$out/hosts"
  mv "$out/hosts.new" "$out/hosts"
  echo "$stamp" > "$out/.version"
  find "$out" -maxdepth 1 -name 'transport_security_state_static.*.json' ! -name "transport_security_state_static.$CHROMIUM_TAG.json" -delete
fi

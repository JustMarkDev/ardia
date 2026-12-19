#!/usr/bin/env bash
set -euo pipefail

secrets="${RUNNER_TEMP:?}/release-signing"
keychain="$secrets/release.keychain-db"
die() { echo "::error::$*" >&2; exit 1; }
. "$(cd "$(dirname "$0")/../.." && pwd -P)/scripts/release/keychains.sh"

decode() { printf '%s' "$1" | base64 -D > "$2"; }

setup() {
  local missing=() name
  for name in MACOS_CERTIFICATE_P12 MACOS_CERTIFICATE_PASSWORD MACOS_PROVISIONING_PROFILE "$@"; do
    [ -n "${!name:-}" ] || missing+=("$name")
  done
  [ ${#missing[@]} = 0 ] || die "missing secrets: ${missing[*]} (.agents/guides/releasing-reference.md › CI releases)"
  import_identity
  setup_profile
  setup_notary
}

import_identity() {
  rm -rf "$secrets"
  mkdir -p "$secrets" && chmod 700 "$secrets"

  local password
  password="$(openssl rand -hex 24)"
  echo "::add-mask::$password"
  security create-keychain -p "$password" "$keychain"
  security set-keychain-settings -lut 21600 "$keychain"
  security unlock-keychain -p "$password" "$keychain"
  local intermediate="$secrets/DeveloperIDG2CA.cer"
  curl -fsSL --retry 3 -o "$intermediate" https://www.apple.com/certificateauthority/DeveloperIDG2CA.cer
  [ "$(shasum -a 256 "$intermediate" | awk '{ print $1 }')" = f16cd3c54c7f83cea4bf1a3e6a0819c8aaa8e4a1528fd144715f350643d2df3a ] \
    || die "Apple's Developer ID G2 intermediate didn't match its pinned SHA-256"
  security import "$intermediate" -k "$keychain" -T /usr/bin/codesign >/dev/null || true

  local p12="$secrets/identity.p12"
  decode "$MACOS_CERTIFICATE_P12" "$p12"
  if ! security import "$p12" -k "$keychain" -f pkcs12 -P "$MACOS_CERTIFICATE_PASSWORD" -T /usr/bin/codesign -T /usr/bin/security >/dev/null 2>"$secrets/import.err"; then
    local openssl3
    openssl3="$(brew --prefix openssl@3 2>/dev/null)/bin/openssl"
    [ -x "$openssl3" ] || die "importing the certificate failed: $(cat "$secrets/import.err")"
    echo "the .p12 isn't in a format security reads; re-encoding it with OpenSSL 3's -legacy"
    PW="$MACOS_CERTIFICATE_PASSWORD" "$openssl3" pkcs12 -in "$p12" -passin env:PW -nodes \
      | PW="$MACOS_CERTIFICATE_PASSWORD" "$openssl3" pkcs12 -export -legacy -passout env:PW -out "$p12.legacy"
    security import "$p12.legacy" -k "$keychain" -f pkcs12 -P "$MACOS_CERTIFICATE_PASSWORD" -T /usr/bin/codesign -T /usr/bin/security >/dev/null \
      || die "importing the certificate failed, even re-encoded"
  fi
  rm -f "$p12" "$p12.legacy" "$secrets/import.err"
  security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$password" "$keychain" >/dev/null
  prepend_keychain "$keychain" || die "couldn't put $keychain first in the keychain search list"
  team_identity "$keychain" "${EXPECTED_IDENTITY:-Developer ID Application}" U5L5T3NGVV >/dev/null \
    || die "the keychain has no valid ${EXPECTED_IDENTITY:-Developer ID Application} identity whose certificate is team U5L5T3NGVV's (its OU): $(security find-identity -v -p codesigning "$keychain" | tail -1)"
}

setup_profile() {
  local profile="$secrets/ardia.provisionprofile"
  decode "$MACOS_PROVISIONING_PROFILE" "$profile"
  security cms -D -i "$profile" >/dev/null 2>&1 || die "MACOS_PROVISIONING_PROFILE isn't a base64 provisioning profile"

  echo "RELEASE_PROVISIONING_PROFILE=$profile" >> "$GITHUB_ENV"
}

setup_sparkle() {
  [ -n "${SPARKLE_ED_PRIVATE_KEY:-}" ] || die "missing secrets: SPARKLE_ED_PRIVATE_KEY"
  mkdir -p "$secrets"
  chmod 700 "$secrets"
  local sparkle="$secrets/sparkle-key"
  (umask 077 && printf '%s' "$SPARKLE_ED_PRIVATE_KEY" > "$sparkle")

  echo "SPARKLE_KEY_FILE=$sparkle" >> "$GITHUB_ENV"
}

setup_notary() {
  if [ -n "${NOTARY_KEY_P8:-}" ] && [ -n "${NOTARY_KEY_ID:-}" ] && [ -n "${NOTARY_ISSUER:-}" ]; then
    local notary="$secrets/AuthKey.p8"
    (umask 077 && decode "$NOTARY_KEY_P8" "$notary")
    grep -q 'BEGIN PRIVATE KEY' "$notary" || die "NOTARY_KEY_P8 isn't a base64 .p8 key"
    xcrun notarytool history --key "$notary" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER" >/dev/null \
      || die "notarytool refuses NOTARY_KEY_P8, NOTARY_KEY_ID and NOTARY_ISSUER"
    echo "NOTARY_KEY=$notary" >> "$GITHUB_ENV"
  elif [ "${ALLOW_MISSING_NOTARY:-0}" = 1 ]; then
    echo "::warning::no notary secrets: this dry run isn't notarized"
    echo "ALLOW_UNNOTARIZED=1" >> "$GITHUB_ENV"
  else
    die "missing secrets: NOTARY_KEY_P8, NOTARY_KEY_ID and NOTARY_ISSUER"
  fi
}

identity() {
  if [ -z "${SMOKE_CERTIFICATE_P12:-}" ] && [ -z "${SMOKE_CERTIFICATE_PASSWORD:-}" ]; then
    echo "::warning::no SMOKE_CERTIFICATE_P12 and SMOKE_CERTIFICATE_PASSWORD (an Apple Development certificate of team U5L5T3NGVV, never the Developer ID one): the smoke signs its test copies ad hoc and skips the carry-over on the real keychain"
    return 0
  fi
  [ -n "${SMOKE_CERTIFICATE_P12:-}" ] || die "SMOKE_CERTIFICATE_PASSWORD is set but SMOKE_CERTIFICATE_P12 isn't: set both or neither"
  [ -n "${SMOKE_CERTIFICATE_PASSWORD:-}" ] || die "SMOKE_CERTIFICATE_P12 is set but SMOKE_CERTIFICATE_PASSWORD isn't: set both or neither (a certificate is never exported without a password)"
  MACOS_CERTIFICATE_P12="$SMOKE_CERTIFICATE_P12" MACOS_CERTIFICATE_PASSWORD="$SMOKE_CERTIFICATE_PASSWORD" EXPECTED_IDENTITY="Apple Development" import_identity
  local hash
  if security find-identity -v -p codesigning "$keychain" | grep 'Developer ID Application' >/dev/null; then
    die "SMOKE_CERTIFICATE_P12 holds a Developer ID identity: the smoke must never hold the release identity"
  fi
  hash="$(team_identity "$keychain" "Apple Development" U5L5T3NGVV)" || die "SMOKE_CERTIFICATE_P12 holds no Apple Development identity of team U5L5T3NGVV"
  echo "SMOKE_SIGNING_IDENTITY=$hash" >> "$GITHUB_ENV"
}

cleanup() {
  if [ -f "$keychain" ]; then security delete-keychain "$keychain" || true; fi
  rm -rf "$secrets"
  printf '%s=\n' RELEASE_PROVISIONING_PROFILE SPARKLE_KEY_FILE NOTARY_KEY SMOKE_SIGNING_IDENTITY >> "$GITHUB_ENV"
  [ ! -e "$secrets" ] || { echo "::error::couldn't remove $secrets"; exit 1; }
  if security find-identity -v -p codesigning | grep 'Developer ID Application: .*(U5L5T3NGVV)' >/dev/null; then
    echo "::error::a Developer ID identity is still in the keychain search list"
    exit 1
  fi
  echo "signing keychain and key files removed"
}

case "${1:-}" in
  cleanup) cleanup ;;
  setup) setup SPARKLE_ED_PRIVATE_KEY; setup_sparkle ;;
  package) setup ;;
  sparkle) setup_sparkle ;;
  codesign) import_identity; setup_profile ;;
  dmg) import_identity; setup_notary ;;
  identity) identity ;;
  *) echo "usage: .github/release/signing.sh setup | package | sparkle | codesign | dmg | identity | cleanup" >&2; exit 64 ;;
esac

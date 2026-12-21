#!/usr/bin/env bash
set -euo pipefail
usage='usage: scripts/linux/rpm/test-repo-build.sh <new .rpm> <older .rpm> <out dir>

Builds what scripts/linux/rpm-install-test.sh serves, the way the release signs
it: two throwaway signing keys (new-signing-key.sh), the older and the new .rpm
signed with the first (sign-release.sh), and three versions of the repository
for the new one, each with its latest file naming the release it sits on:
  good      the new .rpm and its signed metadata
  tampered  the same, with a repomd.xml changed after it was signed
  foreign   the new .rpm signed with the second key, under metadata signed with
            the first
It needs gpg, rpm, rpmsign and createrepo_c (it runs in ubuntu:24.04, as the
Release workflow'"'"'s linux-rpm-sign job does).'

case "${1:-}" in -h|--help) echo "$usage"; exit 0 ;; esac
[ $# -eq 3 ] || { echo "$usage" >&2; exit 64; }
die() { echo "test-repo-build.sh: $*" >&2; exit 1; }
here=$(cd "$(dirname "$0")" && pwd -P)
new_rpm=$1
older_rpm=$2
out=$3
case "$(rpm -qp --qf '%{ARCH}' "$new_rpm")" in
  x86_64) cpu=x64; prefix=ardia-rpm-repodata- ;;
  aarch64) cpu=arm64; prefix=ardia-rpm-arm64-repodata- ;;
  *) die "unsupported package architecture" ;;
esac
version_of() {
  local version
  version=$(rpm -qp --qf '%{VERSION}' "$1" 2>/dev/null) || die "$1 doesn't read as an rpm"
  echo "${version/\~/-}"
}
new=$(version_of "$new_rpm")
wait_for_all() {
  local pid status=0
  for pid in "$@"; do wait "$pid" || status=1; done
  return "$status"
}
mkdir -p "$out/keys"
"$here/new-signing-key.sh" --public "$out/ardia.asc" --private "$out/keys/ardia.key" >/dev/null &
signing_key=$!
"$here/new-signing-key.sh" --public "$out/keys/foreign.asc" --private "$out/keys/foreign.key" >/dev/null &
wait_for_all "$signing_key" "$!"
cp "$here/ardia.repo" "$here/ardia-zypper.repo" "$out/"

sign() {
  local folder=$1 version=$2 source=$3
  shift 3
  mkdir -p "$folder"
  cp "$source" "$folder/Ardia-$version-linux-$cpu.rpm"
  "$here/sign-release.sh" --cpu "$cpu" --dir "$folder" "$@" >/dev/null
}
sign "$out/good/v$new" "$new" "$new_rpm" --key "$out/keys/ardia.key" --public-key "$out/ardia.asc" &
new_sign=$!
sign "$out/foreign/v$new" "$new" "$new_rpm" --key "$out/keys/foreign.key" --public-key "$out/keys/foreign.asc" &
foreign_sign=$!
if [ -n "${ARDIA_RPM_OLDER_STATUS:-}" ]; then
  deadline=$((SECONDS + 600))
  until [ -f "$ARDIA_RPM_OLDER_STATUS" ] || (( SECONDS >= deadline )); do sleep 0.1; done
  if [ ! -f "$ARDIA_RPM_OLDER_STATUS" ] || [ "$(cat "$ARDIA_RPM_OLDER_STATUS")" != 0 ]; then
    wait_for_all "$new_sign" "$foreign_sign" || true
    die "older build failed before signing"
  fi
fi
older=$(version_of "$older_rpm")
sign "$out/older" "$older" "$older_rpm" --key "$out/keys/ardia.key" --public-key "$out/ardia.asc" &
older_sign=$!
wait_for_all "$older_sign" "$new_sign" "$foreign_sign"
find "$out/older" -name "$prefix*" -delete
mkdir -p "$out/tampered"
cp -al "$out/good/v$new" "$out/tampered/v$new"
repomd="$out/tampered/v$new/${prefix}repomd.xml"
rm "$repomd"
sed 's|<revision>|<revision>0|' "$out/good/v$new/${prefix}repomd.xml" > "$repomd"
! cmp -s "$repomd" "$out/good/v$new/${prefix}repomd.xml" || die "the tampered repomd.xml is unchanged"
"$here/sign-release.sh" --cpu "$cpu" --dir "$out/foreign/v$new" --key "$out/keys/ardia.key" --public-key "$out/ardia.asc" --repo-only >/dev/null
for scenario in good tampered foreign; do echo "$new" > "$out/$scenario/latest"; done
echo "signed $older and $new; repositories: good tampered foreign"

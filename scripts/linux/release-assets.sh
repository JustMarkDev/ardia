#!/usr/bin/env bash
set -euo pipefail
usage='usage: scripts/linux/release-assets.sh <linux dir> <version> [--cpu x64|arm64]

Checks that a Linux release build in <linux dir> can ship as <version>: its
provenance.txt names this commit'"'"'s exact engine and no uncommitted changes,
every package the release carries is there with its .sha256 (a format
provenance.txt records as dropped is left out, and the app library'"'"'s
-symbols.tar.xz when provenance.txt names one), each .sha256 is one line naming
its own file, and every file matches its .sha256. A shipped .rpm must be the one
scripts/linux/rpm/sign-release.sh signed (the sha256 on provenance.txt'"'"'s
"rpm signed <fingerprint> <sha256>" line), and a stable (no -<channel>.<n>)
ships its dnf and zypper repository beside it: every ardia-rpm-repodata-* file
scripts/linux/rpm/repodata.py finds offering that .rpm, with the repomd.xml and
.asc sign-release.sh verified (provenance.txt'"'"'s "rpm repo <sha256> <sha256>"
line), the .asc verifying with scripts/linux/rpm/ardia.asc where gpg is
installed. On success it prints each asset to upload, one path per line. The
Release workflow runs it before it tags, and publish.sh runs it again to collect
the uploads.'
case "${1:-}" in
  -h|--help) echo "$usage"; exit 0 ;;
esac
cpu=x64
if [ $# -eq 4 ] && [ "$3" = --cpu ]; then cpu=$4; set -- "$1" "$2"; fi
case $cpu in x64) suffix="" ;; arm64) suffix=-arm64 ;; *) echo "$usage" >&2; exit 64 ;; esac
[ $# -eq 2 ] || { echo "$usage" >&2; exit 64; }
linux=$1
version=$2
here=$(cd "$(dirname "$0")" && pwd -P)
fail() { echo "release-assets.sh: $*" >&2; exit 1; }
[ -d "$linux" ] || fail "$linux is not a directory"
provenance="$linux/provenance.txt"
[ -f "$provenance" ] || fail "$linux has no provenance.txt"
grep -q '^engine key [0-9a-f]\{40\} (exact[,)]' "$provenance" && ! grep -q 'uncommitted changes' "$provenance" \
  || fail "$linux is a Linux test build (an inexact engine or uncommitted changes, $provenance), not a release"
files=("Ardia-$version-linux-${cpu}.tar.xz" "Ardia-$version-linux-${cpu}.AppImage" "ardia-bin-$version$suffix.src.tar.gz")
if [ "$cpu" = x64 ] || ! grep -q '^cli dropped:' "$provenance"; then
  files+=("ardia-cli-$version-linux-${cpu}.tar.gz")
fi
if grep -q '^symbols [0-9a-f]\{64\}  ' "$provenance"; then
  files+=("Ardia-$version-linux-${cpu}-symbols.tar.xz")
elif grep -q '^symbols dropped' "$provenance"; then
  echo "note: $(grep -m1 '^symbols dropped' "$provenance"): the release ships without the app library's symbols" >&2
fi
rpm_name="Ardia-$version-linux-${cpu}.rpm"
rpm_shipped=0
for format in deb rpm flatpak; do
  if grep -q "^$format dropped" "$provenance"; then
    echo "note: $(grep -m1 "^$format dropped" "$provenance"): the release ships without the .$format" >&2
  else
    files+=("Ardia-$version-linux-${cpu}.$format")
    [ "$format" != rpm ] || rpm_shipped=1
  fi
done
sums=()
for file in "${files[@]}"; do
  for asset in "$file" "$file.sha256"; do
    [ -f "$linux/$asset" ] || fail "$linux has no $asset (build with scripts/linux/release.sh first, or remove $linux to publish without Linux)"
  done
  awk -v name="$file" '{ hash = substr($0, 1, 64); named = (length(hash) == 64 && hash !~ /[^0-9a-f]/ && substr($0, 65, 1) == " " && substr($0, 66, 1) ~ /[ *]/ && substr($0, 67) == name) } END { exit !(NR == 1 && named) }' "$linux/$file.sha256" \
    || fail "$file.sha256 isn't one checksum line naming $file"
  sums+=("$file.sha256")
done
if command -v shasum >/dev/null; then
  checker=(shasum -a 256 -c --quiet)
else
  checker=(sha256sum -c --quiet)
fi
(cd "$linux" && "${checker[@]}" "${sums[@]}") >&2 || fail "the Linux assets in $linux don't match their .sha256 files"
digest_of() {
  if command -v shasum >/dev/null; then shasum -a 256 "$1"; else sha256sum "$1"; fi | cut -d' ' -f1
}
repodata=()
if [ "$rpm_shipped" = 1 ]; then
  signed_digest=$(sed -n 's/^rpm signed [0-9A-F]\{40\} \([0-9a-f]\{64\}\)$/\1/p' "$provenance" | tail -1)
  [ -n "$signed_digest" ] \
    || fail "$rpm_name isn't signed ($provenance has no \"rpm signed <fingerprint> <sha256>\" line): sign it with scripts/linux/rpm/sign-release.sh --dir $linux --key <LINUX_RPM_GPG_PRIVATE_KEY file>, or leave it out with an \"rpm dropped: <reason>\" line"
  [ "$(digest_of "$linux/$rpm_name")" = "$signed_digest" ] \
    || fail "$rpm_name isn't the .rpm that was signed (its sha256 isn't $signed_digest, the one provenance.txt recorded at signing): sign it again with scripts/linux/rpm/sign-release.sh"
  case $version in
    *-*) ;;
    *)
      listing=$(python3 -I "$here/rpm/repodata.py" check --cpu "$cpu" --dir "$linux" --version "$version" --sha256 "$signed_digest" --key "$here/rpm/ardia.asc") \
        || fail "$linux has no whole, signed dnf and zypper repository for the signed .rpm (above; scripts/linux/rpm/sign-release.sh writes it)"
      pair=$(sed -n 's/^rpm repo \([0-9a-f]\{64\}\) \([0-9a-f]\{64\}\)$/\1 \2/p' "$provenance" | tail -1)
      [ -n "$pair" ] \
        || fail "$provenance has no \"rpm repo <sha256> <sha256>\" line, the repomd.xml and .asc sign-release.sh verified: sign it again with scripts/linux/rpm/sign-release.sh"
      [ "$pair" = "$(digest_of "$linux/ardia-rpm${suffix}-repodata-repomd.xml") $(digest_of "$linux/ardia-rpm${suffix}-repodata-repomd.xml.asc")" ] \
        || fail "$linux's ardia-rpm-repodata-repomd.xml and .asc aren't the pair sign-release.sh verified ($provenance): sign it again with scripts/linux/rpm/sign-release.sh"
      while read -r kind value _; do
        [ "$kind" != file ] || repodata+=("$value")
      done <<<"$listing"
      ;;
  esac
fi
for file in "${files[@]}"; do
  printf '%s\n' "$linux/$file" "$linux/$file.sha256"
done
for file in ${repodata[@]+"${repodata[@]}"}; do
  printf '%s\n' "$linux/$file"
done

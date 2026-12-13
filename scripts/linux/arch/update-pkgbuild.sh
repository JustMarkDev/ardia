#!/usr/bin/env bash
set -euo pipefail
usage='usage: scripts/linux/arch/update-pkgbuild.sh <version> [--sha256 HEX | --package TARBALL] [--arm64-sha256 HEX | --arm64-package TARBALL] [--out DIR]
       scripts/linux/arch/update-pkgbuild.sh --check

Points the ardia-bin PKGBUILD at the release tarball(s) of Ardia <version>
(Ardia-<version>-linux-x64.tar.xz, and optionally Ardia-<version>-linux-arm64.tar.xz
on the v<version> GitHub release): it sets pkgver (a nightly'"'"'s -nightly.<n>
becomes nightly.<n>, which pacman sorts before its stable), resets pkgrel to 1,
pins sha256sums to HEX or to the digest of TARBALL, and writes the matching
.SRCINFO, as makepkg --printsrcinfo would, without needing makepkg.

  --arm64-sha256 HEX    also enable aarch64 with this Ardia-<version>-linux-arm64.tar.xz digest
  --arm64-package FILE  also enable aarch64 from this Ardia-<version>-linux-arm64.tar.xz tarball
  --out DIR             write PKGBUILD and .SRCINFO to DIR (the AUR checkout) instead of
                        updating scripts/linux/arch in place
  --check               exit 1 if scripts/linux/arch/.SRCINFO doesn'"'"'t match its PKGBUILD
  -h, --help            show this help'

die() { echo "update-pkgbuild.sh: $*" >&2; exit 1; }

here=$(cd "$(dirname "$0")" && pwd -P)

srcinfo() (
  set +eu
  source "$1"
  printf 'pkgbase = %s\n' "$pkgname"
  for attr in pkgdesc pkgver pkgrel epoch url install changelog; do
    [ -n "${!attr}" ] && printf '\t%s = %s\n' "$attr" "${!attr}"
  done
  per_arch=()
  for a in "${arch[@]}"; do
    per_arch+=("source_$a" "sha256sums_$a")
  done
  for attr in arch groups license checkdepends makedepends depends optdepends provides conflicts replaces \
    noextract options backup source validpgpkeys md5sums sha1sums sha224sums sha256sums sha384sums sha512sums b2sums "${per_arch[@]}"; do
    declare -p "$attr" >/dev/null 2>&1 || continue
    eval "values=(\"\${${attr}[@]}\")"
    for value in "${values[@]}"; do
      printf '\t%s = %s\n' "$attr" "$value"
    done
  done
  printf '\npkgname = %s\n' "$pkgname"
)

version=""
sha256=""
tarball=""
arm64_sha256=""
arm64_tarball=""
out=""
check=0
while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help) echo "$usage"; exit 0 ;;
    --sha256) [ $# -ge 2 ] || die "--sha256 needs a digest"; sha256=$2; shift 2 ;;
    --package) [ $# -ge 2 ] || die "--package needs a tarball"; tarball=$2; shift 2 ;;
    --arm64-sha256) [ $# -ge 2 ] || die "--arm64-sha256 needs a digest"; arm64_sha256=$2; shift 2 ;;
    --arm64-package) [ $# -ge 2 ] || die "--arm64-package needs a tarball"; arm64_tarball=$2; shift 2 ;;
    --out) [ $# -ge 2 ] || die "--out needs a directory"; out=$2; shift 2 ;;
    --check) check=1; shift ;;
    -*) echo "$usage" >&2; exit 64 ;;
    *) [ -z "$version" ] || { echo "$usage" >&2; exit 64; }; version=$1; shift ;;
  esac
done

if [ "$check" = 1 ]; then
  [ -z "$version$sha256$tarball$arm64_sha256$arm64_tarball$out" ] || { echo "$usage" >&2; exit 64; }
  if ! diff -u "$here/.SRCINFO" <(srcinfo "$here/PKGBUILD"); then
    die "scripts/linux/arch/.SRCINFO doesn't match its PKGBUILD (above): run update-pkgbuild.sh <version> --sha256 <digest>"
  fi
  exit 0
fi

[ -n "$version" ] || { echo "$usage" >&2; exit 64; }
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-nightly\.[0-9]+)?$ ]] \
  || die "$version is neither <major>.<minor>.<patch> nor <major>.<minor>.<patch>-nightly.<n>"
digest() {
  local cpu=$1 hash=$2 file=$3
  if [ -n "$file" ]; then
    [ -z "$hash" ] || die "pass either a digest or a tarball for $cpu"
    [ -f "$file" ] || die "no tarball at $file"
    [ "${file##*/}" = "Ardia-$version-linux-$cpu.tar.xz" ] || die "${file##*/} isn't Ardia-$version-linux-$cpu.tar.xz"
    hash=$(sha256sum "$file" | cut -d' ' -f1)
  fi
  [[ "$hash" =~ ^[0-9a-f]{64}$ ]] || die "pass the $cpu tarball's sha256 (64 lowercase hex digits)"
  echo "$hash"
}
[ -n "$sha256$tarball$arm64_sha256$arm64_tarball" ] || die "pass a digest or a tarball"
[ -z "$sha256$tarball" ] || sha256=$(digest x64 "$sha256" "$tarball")
[ -z "$arm64_sha256$arm64_tarball" ] || arm64_sha256=$(digest arm64 "$arm64_sha256" "$arm64_tarball")

out=${out:-$here}
mkdir -p "$out"
pkgbuild=$(mktemp)
trap 'rm -f "$pkgbuild"' EXIT
source_lines() {
  local arch=$1 cpu=$2 hash=$3 suffix="" name=""
  if [ -n "$sha256" ] && [ -n "$arm64_sha256" ]; then
    suffix="_$arch"
    name="-$cpu"
  fi
  printf 'source%s=("$pkgname-$pkgver%s.tar.xz::https://github.com/ardia-browser/ardia/releases/download/v${pkgver/nightly/-nightly}/Ardia-${pkgver/nightly/-nightly}-linux-%s.tar.xz")\n' "$suffix" "$name" "$cpu"
  printf "sha256sums%s=('%s')\n" "$suffix" "$hash"
}
arches=()
[ -z "$sha256" ] || arches+=("'x86_64'")
[ -z "$arm64_sha256" ] || arches+=("'aarch64'")
{
  sed -e "s/^pkgver=.*/pkgver=${version/-nightly/nightly}/" -e 's/^pkgrel=.*/pkgrel=1/' \
    -e "s/^arch=.*/arch=(${arches[*]})/" -e '/^source.*=/,$d' "$here/PKGBUILD"
  [ -z "$sha256" ] || source_lines x86_64 x64 "$sha256"
  [ -z "$arm64_sha256" ] || source_lines aarch64 arm64 "$arm64_sha256"
  echo
  sed -n '/^package() {/,$p' "$here/PKGBUILD"
} > "$pkgbuild"
grep -qx "pkgver=${version/-nightly/nightly}" "$pkgbuild" && grep -qx 'package() {' "$pkgbuild" \
  || die "the PKGBUILD lost its pkgver= or package() function"
srcinfo "$pkgbuild" > "$out/.SRCINFO"
cp "$pkgbuild" "$out/PKGBUILD"
chmod 0644 "$out/PKGBUILD" "$out/.SRCINFO"
echo "$out/PKGBUILD: ardia-bin ${version/-nightly/nightly}-1, sha256${sha256:+ x64 $sha256}${arm64_sha256:+ arm64 $arm64_sha256}"

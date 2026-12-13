#!/usr/bin/env bash
set -euo pipefail

die() { echo "build-package.sh: $*" >&2; exit 1; }

[[ $# == 2 && $2 == /* ]] || die "usage: build-package.sh VERSION /path/to/release"
version=$1
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-nightly\.[0-9]+)?$ ]] || die "invalid release version"
here=$(cd "$(dirname "$0")" && pwd -P)
cd "$2"
manifest="Ardia-$version-linux-update.txt"
tarball="Ardia-$version-linux-x64.tar.xz"
openssl pkeyutl -verify -pubin -inkey "$here/../linux-update.pem" -rawin -in "$manifest" -sigfile "$manifest.sig"
[[ $(head -n 2 "$manifest") == $'ardia-linux-update 1\nversion '"$version" ]] || die "unexpected manifest version"
digest=$(sha256sum < "$tarball")
sha256=${digest%% *}
size=$(stat -c %s "$tarball")
grep -Fxq "tarball $tarball $sha256 $size" "$manifest" || die "tarball does not match signed release"

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
pkgbase="ardia-bin-${version/-nightly/nightly}"
"$here/update-pkgbuild.sh" "$version" --sha256 "$sha256" --out "$work"
install -m 0644 "$tarball" "$work/$pkgbase.tar.xz"
chown nobody "$work"
(cd "$work" && runuser -u nobody -- env HOME="$work" makepkg --nodeps --noconfirm)
package="$pkgbase-1-x86_64.pkg.tar.zst"
install -m 0644 "$work/$package" "$package"

#!/usr/bin/env bash
set -euo pipefail

version=$1
release=$2
metadata=$3
public_key=$4
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-nightly\.[0-9]+)?$ ]]
pkgver=${version/-nightly/nightly}-1
package=$release/ardia-bin-$pkgver-x86_64.pkg.tar.zst
[[ -f $package && ! -L $package ]]

GNUPGHOME=$(mktemp -d)
export GNUPGHOME
trap 'gpgconf --kill gpg-agent; rm -rf -- "$GNUPGHOME"' EXIT
gpg --batch --dearmor -o "$GNUPGHOME/approved.gpg" "$public_key"
fingerprint=$(gpg --batch --with-colons --show-keys "$public_key" | awk -F: '$1=="fpr" && !seen++ {print $10}')
gpg --batch --import <<<"${ARCH_SIGNING_SUBKEY:?}"
unset ARCH_SIGNING_SUBKEY

verify() {
  gpgv --keyring "$GNUPGHOME/approved.gpg" "$1.sig" "$1"
}

if [[ -e $package.sig ]]; then
  verify "$package"
fi
[[ $(pacman -Qp "$package") == "ardia-bin $pkgver" ]]

gpg --batch --local-user "$fingerprint" --pinentry-mode loopback --passphrase-fd 0 \
  --detach-sign -o "$GNUPGHOME/package.sig" "$package" <<<"${ARCH_SIGNING_PASSPHRASE:?}"
unset ARCH_SIGNING_PASSPHRASE
if [[ ! -e $package.sig ]]; then
  install -m644 "$GNUPGHOME/package.sig" "$package.sig"
  verify "$package"
fi

for channel in nightly stable; do
  repo=ardia-nightly
  if [[ $channel == stable ]]; then
    [[ $version != *-nightly.* ]] || continue
    repo=ardia
  fi
  dest=$metadata/$channel/x86_64
  if [[ -f $dest/$repo.db ]]; then
    verify "$dest/$repo.db"
    current=$(bsdtar -xOf "$dest/$repo.db" '*/desc' | awk '/^%VERSION%$/ {getline; print}')
    [[ $current =~ ^[0-9]+\.[0-9]+\.[0-9]+(nightly\.[0-9]+)?-[0-9]+$ ]]
    if (( $(vercmp "$pkgver" "$current") <= 0 )); then
      echo "$channel already offers $current"
      continue
    fi
  fi
  repo-add --sign --key "$fingerprint" --include-sigs "$GNUPGHOME/$repo.db.tar.gz" "$package"
  for kind in db files; do
    verify "$GNUPGHOME/$repo.$kind"
    install -Dm644 "$GNUPGHOME/$repo.$kind" "$dest/$repo.$kind"
    install -Dm644 "$GNUPGHOME/$repo.$kind.sig" "$dest/$repo.$kind.sig"
  done
done

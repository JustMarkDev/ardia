#!/usr/bin/env bash
set -euo pipefail

[[ -f /.dockerenv || -f /run/.containerenv ]] || { echo "Run in a disposable Arch container" >&2; exit 1; }
here=$(cd "$(dirname "$0")" && pwd -P)
work=$(mktemp -d)
fresh_db=$(mktemp -d)
chmod 755 "$fresh_db"
trap 'rm -rf -- "$work" "$fresh_db"' EXIT
cd "$work"
mkdir -m 700 keys
export GNUPGHOME=$work/keys
export ARCH_SIGNING_PASSPHRASE=disposable
gpg --batch --pinentry-mode loopback --passphrase "$ARCH_SIGNING_PASSPHRASE" --quick-gen-key "Arch test" rsa2048 sign 1d
gpg --armor --export > key.asc
fingerprint=$(gpg --with-colons --list-keys | awk -F: '$1=="fpr" {print $10}')
ARCH_SIGNING_SUBKEY=$(gpg --batch --pinentry-mode loopback --passphrase "$ARCH_SIGNING_PASSPHRASE" --armor --export-secret-keys)
export ARCH_SIGNING_SUBKEY
gpgconf --kill gpg-agent
unset GNUPGHOME
mkdir -p linux/arch ardia
cp "$here"/{PKGBUILD,update-pkgbuild.sh,build-package.sh} linux/arch/
openssl genpkey -algorithm ed25519 -out private.pem
openssl pkey -in private.pem -pubout -out linux/linux-update.pem
printf '%s\n' '#!/bin/sh' 'mkdir -p "$4/usr/lib/ardia"' > ardia/install.sh
chmod +x ardia/install.sh

publish() {
  local version=$1 manifest=Ardia-$1-linux-update.txt tarball=Ardia-$1-linux-x64.tar.xz
  tar cJf "$tarball" ardia
  printf 'ardia-linux-update 1\nversion %s\ntarball %s %s %s\n' "$version" "$tarball" \
    "$(sha256sum "$tarball" | cut -d' ' -f1)" "$(stat -c %s "$tarball")" > "$manifest"
  openssl pkeyutl -sign -inkey private.pem -rawin -in "$manifest" -out "$manifest.sig"
  linux/arch/build-package.sh "$version" "$work"
  "$here/sign-repo.sh" "$version" "$work" "$work/repo" "$work/key.asc"
}

publish 1.0.1-nightly.1
[[ ! -e repo/stable ]]
publish 1.0.0
publish 1.0.1-nightly.2
"$here/sign-repo.sh" 1.0.1-nightly.1 "$work" "$work/repo" "$work/key.asc"
cp -r repo /tmp/arch-test
dir=/tmp/arch-test/nightly/x86_64
cp ./*.pkg.tar.zst* "$dir/"
pacman-key --init
pacman-key --add key.asc
pacman-key --lsign-key "$fingerprint"
printf '[options]\nArchitecture = auto\nSigLevel = Required TrustedOnly\n[ardia-nightly]\nServer = file://%s\n' "$dir" > pacman.conf
check() { pacman --config "$work/pacman.conf" --noconfirm "$@"; }
check -Udd ./ardia-bin-1.0.1nightly.1-*.zst
check -Syudd
[[ $(pacman -Q ardia-bin) == "ardia-bin 1.0.1nightly.2-1" ]]
publish 1.0.1
cp repo/nightly/x86_64/* ./ardia-bin-1.0.1-*.zst* "$dir/"
check -Syyudd
[[ $(pacman -Q ardia-bin) == "ardia-bin 1.0.1-1" ]]
{ cat /etc/pacman.conf; printf '[ardia-nightly]\nSigLevel = Required TrustedOnly\nServer = file://%s\n' "$dir"; } > resolve.conf
pacman --config resolve.conf --dbpath "$fresh_db" -Sy >/dev/null
pacman --config resolve.conf --dbpath "$fresh_db" -Sp --noconfirm ardia-nightly/ardia-bin >/dev/null \
  || { echo "ardia-bin depends on something no Arch repository provides (above)" >&2; exit 1; }
printf x >> "$dir/ardia-nightly.db"
if check -Syy; then exit 1; fi
printf x >> Ardia-1.0.1-linux-x64.tar.xz
if linux/arch/build-package.sh 1.0.1 "$work"; then exit 1; fi
cp ardia-bin-1.0.0-1-x86_64.pkg.tar.zst.sig ardia-bin-1.0.1-1-x86_64.pkg.tar.zst.sig
if "$here/sign-repo.sh" 1.0.1 "$work" "$work/repo" "$work/key.asc"; then exit 1; fi
echo "Arch repository checks passed"

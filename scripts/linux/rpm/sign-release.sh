#!/usr/bin/env bash
set -euo pipefail
usage='usage: scripts/linux/rpm/sign-release.sh [--cpu x64|arm64] --dir DIR --key FILE [--public-key FILE] [--repo-only]

Signs the one Ardia-<version>-linux-<cpu>.rpm in DIR and builds the dnf and
zypper repository that offers it, the step of a release that holds the
LINUX_RPM_GPG_PRIVATE_KEY secret (the Release workflow'"'"'s linux-rpm-sign job):

1. refuses a --key (the ASCII-armored private key, no passphrase) that isn'"'"'t
   an RSA key or whose fingerprint isn'"'"'t one of --public-key'"'"'s keys (default
   scripts/linux/rpm/ardia.asc, the committed key installs trust; during a
   key rotation it holds the old and the new key);
2. checks the .rpm against its .sha256, if it has one, and signs it with
   rpmsign --addsign (an rpm v4 RSA/SHA-256 signature);
3. verifies it against --public-key in a scratch rpmdb (rpm --import, rpm -K):
   a signature by any other key, or none, fails;
4. rewrites its .sha256, and in DIR/provenance.txt, if there is one, the rpm
   digest line, and adds "rpm signed <fingerprint> <sha256 of the signed .rpm>",
   which publish.sh checks the .rpm it ships against;
5. builds the repository metadata with createrepo_c over that .rpm, its
   location based at https://github.com/ardia-browser/ardia/releases/download/v<version>/
   so dnf and zypper download it straight from the GitHub release, signs
   repomd.xml with a detached armored signature (repomd.xml.asc), verifies it
   against --public-key, and writes every file as DIR/ardia-rpm-repodata-<name>
   (a release asset can'"'"'t hold a /), replacing any from an earlier run, once
   scripts/linux/rpm/repodata.py finds every file at the checksum repomd.xml
   gives and the package at the signed .rpm'"'"'s sha256; provenance.txt then gets
   "rpm repo <sha256 of repomd.xml> <sha256 of repomd.xml.asc>", the verified
   pair publish.sh checks the uploaded one against.
   https://ardia.dev/rpm/stable/repodata/<name> redirects to the latest
   stable release'"'"'s ardia-rpm-repodata-<name> (infra/site/nginx.conf).

  --repo-only        skip 2 to 4: build and sign the metadata over the .rpm as it
                     is (the install test uses it to offer a package signed by
                     another key)
  --public-key FILE  the public key the .rpm and the metadata must verify with
  -h, --help         show this help

The version is <major>.<minor>.<patch>[-<channel>.<n>], as package.py takes it.
It needs gpg, rpm, rpmsign and createrepo_c (apt install gnupg rpm createrepo-c,
dnf install gnupg2 rpm-sign createrepo_c), python3 and sha256sum.'

die() { echo "sign-release.sh: $*" >&2; exit 1; }

here=$(cd "$(dirname "$0")" && pwd -P)
dir=""
key=""
public=$here/ardia.asc
repo_only=0
cpu=x64
while [ $# -gt 0 ]; do
  case "$1" in
    --cpu) [ $# -ge 2 ] || { echo "$usage" >&2; exit 64; }; cpu=$2; shift 2 ;;
    -h|--help) echo "$usage"; exit 0 ;;
    --dir) [ $# -ge 2 ] || die "--dir needs a folder"; dir=$2; shift 2 ;;
    --key) [ $# -ge 2 ] || die "--key needs a file"; key=$2; shift 2 ;;
    --public-key) [ $# -ge 2 ] || die "--public-key needs a file"; public=$2; shift 2 ;;
    --repo-only) repo_only=1; shift ;;
    *) echo "$usage" >&2; exit 64 ;;
  esac
done
case "$cpu" in
  x64) prefix=ardia-rpm-repodata-; rpm_arch=x86_64 ;;
  arm64) prefix=ardia-rpm-arm64-repodata-; rpm_arch=aarch64 ;;
  *) echo "$usage" >&2; exit 64 ;;
esac
[ -n "$dir" ] && [ -n "$key" ] || { echo "$usage" >&2; exit 64; }
[ -d "$dir" ] || die "no folder $dir"
[ -s "$key" ] || die "no private key at $key"
[ -s "$public" ] || die "no public key at $public"
for tool in gpg gpgconf rpm rpmsign createrepo_c python3 sha256sum; do
  command -v "$tool" >/dev/null || die "$tool is required (apt install gnupg rpm createrepo-c, dnf install gnupg2 rpm-sign createrepo_c)"
done
dir=$(cd "$dir" && pwd -P)
mapfile -t rpms < <(find "$dir" -maxdepth 1 -type f -name "Ardia-*-linux-$cpu.rpm" | sort)
[ ${#rpms[@]} -eq 1 ] || die "$dir holds ${#rpms[@]} Ardia-<version>-linux-$cpu.rpm files, not one"
rpm_file=${rpms[0]}
name=${rpm_file##*/}
version=${name#Ardia-}
version=${version%-linux-$cpu.rpm}
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[a-z]+\.[0-9]+)?$ ]] || die "$name names version $version, neither <major>.<minor>.<patch> nor <major>.<minor>.<patch>-<channel>.<n>"
packaged=$(rpm -qp --qf '%{NAME} %{VERSION} %{ARCH}' "$rpm_file" 2>/dev/null) || die "$name doesn't read as an rpm"
[ "$packaged" = "ardia ${version/-/\~} $rpm_arch" ] || die "$name holds $packaged, not ardia ${version/-/\~} $rpm_arch"
provenance=$dir/provenance.txt
if [ "$repo_only" = 0 ] && [ -f "$provenance" ] && grep -q '^rpm dropped' "$provenance"; then
  die "$provenance says $(grep -m1 '^rpm dropped' "$provenance"), yet $name is there"
fi

work=$(mktemp -d "${TMPDIR:-/tmp}/ardia-rpm-sign.XXXXXX")
cleanup() {
  for home in "$work/gnupg" "$work/verify"; do
    [ ! -d "$home" ] || gpgconf --homedir "$home" --kill all >/dev/null 2>&1 || true
  done
  rm -rf "$work"
}
trap cleanup EXIT
mkdir -m 0700 "$work/gnupg" "$work/verify"
for home in "$work/gnupg" "$work/verify"; do
  printf '%s\n' 'trust-model always' 'no-auto-check-trustdb' > "$home/gpg.conf"
done
export GNUPGHOME=$work/gnupg
gpg --batch --quiet --import "$key" 2>"$work/import.log" || { cat "$work/import.log" >&2; die "gpg could not import the private key $key"; }
mapfile -t secrets < <(gpg --batch --with-colons --list-secret-keys | awk -F: '$1 == "sec" { print $4 ":" $3 }')
[ ${#secrets[@]} -eq 1 ] || die "$key holds ${#secrets[@]} secret keys, not one"
[ "${secrets[0]%%:*}" = 1 ] || die "the signing key's algorithm is ${secrets[0]%%:*}, not RSA (1): RHEL 9's rpm and zypper verify RSA"
[ "${secrets[0]#*:}" -ge 4096 ] || die "the signing key is RSA ${secrets[0]#*:}, under 4096 bits"
fingerprint=$(gpg --batch --with-colons --list-secret-keys | awk -F: '$1 == "fpr" && !seen { print $10; seen = 1 }')
mapfile -t trusted < <(gpg --batch --with-colons --show-keys "$public" 2>/dev/null | awk -F: '$1 == "pub" { primary = 1; next } $1 == "fpr" && primary { print $10; primary = 0 }')
[ ${#trusted[@]} -gt 0 ] && [[ "${trusted[0]}" =~ ^[0-9A-F]{40}$ ]] || die "$public holds no OpenPGP public key"
trusted_list=$(printf '%s\n' "${trusted[@]}")
grep -qx "$fingerprint" <<<"$trusted_list" || die "the signing key is $fingerprint, none of the keys installs trust ($public: ${trusted[*]})"
fingerprint_lower=$(tr 'A-F' 'a-f' <<<"$fingerprint")
key_id=${fingerprint_lower: -8}

if [ "$repo_only" = 0 ]; then
  if [ -f "$rpm_file.sha256" ]; then
    (cd "$dir" && sha256sum -c --quiet "$name.sha256") || die "$name doesn't match its .sha256 before signing"
  fi
  staged_rpm=$work/$name
  cp -p "$rpm_file" "$staged_rpm"
  rpmsign --define "__gpg $(command -v gpg)" --define "_gpg_path $GNUPGHOME" --define "_gpg_name $fingerprint" \
    --define '_gpg_digest_algo sha256' --addsign "$staged_rpm" >"$work/rpmsign.log" 2>&1 \
    || { cat "$work/rpmsign.log" >&2; die "rpmsign could not sign $name"; }
  mkdir "$work/rpmdb"
  rpm --dbpath "$work/rpmdb" --import "$public" || die "rpm could not import $public"
  checked=0
  report=$(LC_ALL=C rpm --dbpath "$work/rpmdb" -Kv "$staged_rpm" 2>&1) || checked=$?
  if [ "$checked" != 0 ] || ! grep -Eq "Signature, key ID $key_id: OK|signature, key fingerprint: $fingerprint_lower: OK" <<<"$report" || grep -Eq 'NOT OK|NOKEY|BAD' <<<"$report"; then
    echo "$report" >&2
    die "$name doesn't verify with $public after signing"
  fi
  mv -f "$staged_rpm" "$rpm_file"
  (cd "$dir" && sha256sum "$name" > "$name.sha256")
  digest=$(cut -d' ' -f1 "$rpm_file.sha256")
  if [ -f "$provenance" ]; then
    awk -v name="$name" -v digest="$digest" '
      $1 == "rpm" && $2 == "signed" { next }
      $1 == "rpm" && $3 == name && $2 ~ /^[0-9a-f]+$/ { print "rpm " digest "  " name; found = 1; next }
      { print }
      END { if (!found) exit 3 }
    ' "$provenance" > "$work/provenance" || die "$provenance has no rpm digest line for $name"
    echo "rpm signed $fingerprint $digest" >> "$work/provenance"
    cat "$work/provenance" > "$provenance"
  fi
  echo "signed $name with $fingerprint"
fi

mkdir "$work/repo"
ln "$rpm_file" "$work/repo/$name" 2>/dev/null || cp "$rpm_file" "$work/repo/$name"
createrepo_c --quiet --no-database --general-compress-type gz --revision "$version" \
  --baseurl "https://github.com/ardia-browser/ardia/releases/download/v$version/" "$work/repo" >"$work/createrepo.log" 2>&1 \
  || { cat "$work/createrepo.log" >&2; die "createrepo_c failed"; }
repodata=$work/repo/repodata
gpg --batch --yes --quiet --local-user "$fingerprint" --digest-algo SHA256 --armor --detach-sign \
  --output "$repodata/repomd.xml.asc" "$repodata/repomd.xml" || die "gpg could not sign repomd.xml"
gpg --homedir "$work/verify" --batch --quiet --import "$public" 2>/dev/null || die "gpg could not import $public"
gpg --homedir "$work/verify" --batch --quiet --verify "$repodata/repomd.xml.asc" "$repodata/repomd.xml" 2>"$work/verify.log" \
  || { cat "$work/verify.log" >&2; die "repomd.xml.asc doesn't verify with $public"; }
mkdir "$work/flat"
for file in "$repodata"/*; do
  base=${file##*/}
  [[ "$base" =~ ^[0-9A-Za-z][0-9A-Za-z._-]{0,127}$ ]] || die "createrepo_c wrote $base, outside the names https://ardia.dev/rpm/stable/repodata/ redirects"
  cp "$file" "$work/flat/${prefix}$base"
done
python3 -I "$here/repodata.py" check --cpu "$cpu" --dir "$work/flat" --version "$version" --sha256 "$(sha256sum "$rpm_file" | cut -d' ' -f1)" >/dev/null \
  || die "the repository metadata doesn't offer $name as signed (above)"
find "$dir" -maxdepth 1 -name "$prefix*" -delete
cp "$work/flat/$prefix"* "$dir/"
if [ "$repo_only" = 0 ] && [ -f "$provenance" ]; then
  repomd_digest=$(sha256sum "$dir/${prefix}repomd.xml" | cut -d' ' -f1)
  signature_digest=$(sha256sum "$dir/${prefix}repomd.xml.asc" | cut -d' ' -f1)
  grep -v '^rpm repo ' "$provenance" > "$work/provenance" || true
  echo "rpm repo $repomd_digest $signature_digest" >> "$work/provenance"
  cat "$work/provenance" > "$provenance"
fi
echo "repository metadata for $name, signed with $fingerprint:"
find "$dir" -maxdepth 1 -name "$prefix*" -printf '  %f\n' | sort

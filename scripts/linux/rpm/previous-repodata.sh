#!/usr/bin/env bash
set -euo pipefail
usage='usage: scripts/linux/rpm/previous-repodata.sh [--cpu x64|arm64] --repo OWNER/NAME --tag TAG --scratch DIR [<new ardia-rpm-repodata-* file>...]

Picks what a stable release carries of the latest stable'"'"'s (TAG'"'"'s) dnf and
zypper repository, the ardia-rpm-repodata-* files https://ardia.dev/rpm/stable/
redirects to through releases/latest, and prints each file to upload, one path
per line. publish.sh runs it for every stable.

It downloads TAG'"'"'s ardia-rpm-repodata-* files into DIR and keeps them only when
every file matches the digest GitHub lists for that asset, they make a whole
repository (scripts/linux/rpm/repodata.py), repomd.xml.asc verifies with
scripts/linux/rpm/ardia.asc where gpg is installed, and the .rpm they offer is
still on its release at the sha256 they give.

Without new files (the release ships no signed .rpm) it prints all of them, so
the repository keeps offering that .rpm. With the new release'"'"'s own
repository named, it prints only TAG'"'"'s hashed metadata files that aren'"'"'t
among them, so a client that fetched TAG'"'"'s repomd.xml just before
releases/latest moved still finds the files it names.

Nothing it finds stops the release: a check that fails is a warning on stderr
and it prints nothing. It needs gh and python3.'

repo=""
tag=""
scratch=""
new=()
cpu=x64
while [ $# -gt 0 ]; do
  case "$1" in
    --cpu) [ $# -ge 2 ] || { echo "$usage" >&2; exit 64; }; cpu=$2; shift 2 ;;
    -h|--help) echo "$usage"; exit 0 ;;
    --repo) [ $# -ge 2 ] || { echo "$usage" >&2; exit 64; }; repo=$2; shift 2 ;;
    --tag) [ $# -ge 2 ] || { echo "$usage" >&2; exit 64; }; tag=$2; shift 2 ;;
    --scratch) [ $# -ge 2 ] || { echo "$usage" >&2; exit 64; }; scratch=$2; shift 2 ;;
    -*) echo "$usage" >&2; exit 64 ;;
    *) new+=("${1##*/}"); shift ;;
  esac
done
case "$cpu" in
  x64) prefix=ardia-rpm-repodata- ;;
  arm64) prefix=ardia-rpm-arm64-repodata- ;;
  *) echo "$usage" >&2; exit 64 ;;
esac
[ -n "$repo" ] && [ -n "$tag" ] && [ -n "$scratch" ] || { echo "$usage" >&2; exit 64; }
here=$(cd "$(dirname "$0")" && pwd -P)

give_up() {
  echo "$1" >&2
  if [ ${#new[@]} -eq 0 ]; then
    echo "note: this release ships no .rpm and carries no repository: https://ardia.dev/rpm/stable/ is empty until a stable ships a signed .rpm (dnf skips it, zypper warns)" >&2
  else
    echo "note: this release's repository goes out without $tag's metadata files beside it: a client mid-refresh retries" >&2
  fi
  exit 0
}
run_with_deadline() {
  local seconds=$1
  shift
  python3 -I -c 'import subprocess, sys
try:
    raise SystemExit(subprocess.run(sys.argv[2:], timeout=int(sys.argv[1])).returncode)
except subprocess.TimeoutExpired:
    raise SystemExit(124)
' "$seconds" "$@"
}
digest_of() {
  if command -v shasum >/dev/null; then shasum -a 256 "$1"; else sha256sum "$1"; fi | cut -d' ' -f1
}
listed_assets() {
  run_with_deadline 120 gh api "repos/$repo/releases/tags/$1" --jq '.assets[] | "\(.name) \(.digest // "")"' > "$2" 2>/dev/null
}
digest_listed() {
  awk -v name="$1" '$1 == name { print $2 }' "$2"
}

work="$scratch/previous-rpm-repodata-$cpu"
rm -rf "$work"
mkdir -p "$work/files"
listed_assets "$tag" "$work/assets" || give_up "warning: couldn't list $tag's assets and their digests, so none of its dnf and zypper repository is kept"
grep -q "^$prefix" "$work/assets" || give_up "note: $tag has no dnf and zypper repository"
for attempt in 1 2 3; do
  run_with_deadline 120 gh release download "$tag" -R "$repo" -p "$prefix*" -D "$work/files" --clobber >/dev/null 2>&1 && break
  [ "$attempt" != 3 ] || give_up "warning: $tag's ${prefix}* files wouldn't download, so none of them is kept"
  sleep 5
done
for file in "$work/files/$prefix"*; do
  [ -f "$file" ] || give_up "warning: $tag's ${prefix}* files wouldn't download, so none of them is kept"
  name=${file##*/}
  listed=$(digest_listed "$name" "$work/assets")
  [ "$listed" = "sha256:$(digest_of "$file")" ] \
    || give_up "warning: $name doesn't match the digest $tag lists for it (${listed:-none}), so none of $tag's repository is kept"
done
listing=$(python3 -I "$here/repodata.py" check --cpu "$cpu" --dir "$work/files" --key "$here/ardia.asc") \
  || give_up "warning: $tag's ${prefix}* files aren't a whole repository signed with scripts/linux/rpm/ardia.asc (above), so none of them is kept"
files=()
package_url=""
package_digest=""
signature=""
while read -r kind value digest; do
  case "$kind" in
    file) files+=("$value") ;;
    package) package_url=$value; package_digest=$digest ;;
    signature) signature=$value ;;
  esac
done <<<"$listing"
package_tag=${package_url%/*}
package_tag=${package_tag##*/}
package_name=${package_url##*/}
listed_assets "$package_tag" "$work/package-assets" \
  || give_up "warning: couldn't list $package_tag's assets, so $tag's repository can't be checked against the .rpm it offers"
[ "$(digest_listed "$package_name" "$work/package-assets")" = "sha256:$package_digest" ] \
  || give_up "warning: $package_tag's $package_name isn't the sha256 $package_digest $tag's repository offers (or isn't there), so none of that repository is kept"
case "$signature" in
  verified) checked="its repomd.xml.asc verified with scripts/linux/rpm/ardia.asc" ;;
  *) checked="no gpg here, so its repomd.xml and .asc are checked only against $tag's asset digests" ;;
esac

if [ ${#new[@]} -eq 0 ]; then
  echo "PASS  $tag's dnf and zypper repository moves to this release unchanged ($checked; its .rpm is still on its release at the sha256 it offers): ${files[*]}" >&2
  for name in "${files[@]}"; do printf '%s\n' "$work/files/$name"; done
  exit 0
fi
kept=0
for name in "${files[@]}"; do
  case "$name" in ${prefix}repomd.xml|${prefix}repomd.xml.asc) continue ;; esac
  [[ " ${new[*]} " == *" $name "* ]] && continue
  printf '%s\n' "$work/files/$name"
  kept=$((kept + 1))
done
echo "PASS  $tag's $kept metadata file(s) stay beside this release's, for clients that fetched its repomd.xml before latest moved" >&2

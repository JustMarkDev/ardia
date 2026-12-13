#!/usr/bin/env bash
set -euo pipefail

version=$1
release=$2
metadata=$3
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-nightly\.[0-9]+)?$ ]]
package=ardia-bin-${version/-nightly/nightly}-1-x86_64.pkg.tar.zst
cd "$release"
if [[ ! -f existing ]]; then
  gh release upload "v$version" "$package" "$package.sig"
fi
assets=$(gh api "repos/{owner}/{repo}/releases/tags/v$version" --jq '.assets[] | [.name,.digest] | @tsv')
for file in "$package" "$package.sig"; do
  digest=$(sha256sum "$file" | cut -d' ' -f1)
  grep -Fxq "$file"$'\t'"sha256:$digest" <<<"$assets" || { echo "Release digest mismatch for $file" >&2; exit 1; }
done

cd "$metadata"
git add --all
if ! git diff --cached --quiet; then
  git -c user.name='github-actions[bot]' -c user.email='41898282+github-actions[bot]@users.noreply.github.com' commit -m "Arch: ardia-bin $version"
  git -c credential.helper= -c 'credential.helper=!gh auth git-credential' push origin HEAD:refs/heads/arch-repo
fi

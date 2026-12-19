#!/usr/bin/env bash
# Puts the rows main's engine jobs published into the prebuilt tables through one pull request: appends each row that
# isn't there yet (row-mac-arm64 to prebuilt-engines.tsv, row-mac-x64 to prebuilt-engines-mac-x64.tsv, row-linux-x64
# to prebuilt-engines-linux.tsv, row-linux-arm64 to prebuilt-engines-linux-arm64.tsv), and rewrites
# scripts/windows/engine/prebuilt.json once a key's windows-engine-<key:12> release holds finished x64 and arm64 engines
# (windows_pin.py; a row-win-x64 or row-win-arm64 alone only names the release), on the branch engine-tables/<run>,
# opens an issue for it and a pull request that closes it. Where the organization doesn't let Actions open pull requests,
# the issue says which branch a maintainer opens one from. A row already on main is skipped; nothing left to add opens
# nothing. Once the new issue is open, each earlier open one superseded_tables.py finds superseded (every row it names
# is on main, in the new branch, or no longer main's key) is closed with a pointer to the new issue, as is any open
# pull request from its branch; an earlier issue still holding a row main needs stays open, and a failed close only warns.
#
#   commit-tables.sh --rows-json <json of the jobs' outputs> --run <id> [--retries <n>]
set -euo pipefail
rows="" run="" retries=5
while [ $# -gt 0 ]; do
  case "$1" in
    --rows-json) rows=$2; shift 2 ;;
    --run) run=$2; shift 2 ;;
    --retries) retries=$2; shift 2 ;;
    -h | --help) awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;;
    *) echo "commit-tables: unknown argument $1" >&2; exit 64 ;;
  esac
done
[[ "$run" =~ ^[0-9]+(-[0-9]+)?$ ]] || { echo "commit-tables: bad --run" >&2; exit 64; }
repo=$(cd "$(dirname "$0")/../../.." && pwd)
gh_repo=${GITHUB_REPOSITORY:-ardia-browser/ardia}
: "${GH_TOKEN:?}"
parsed=$(python3 -I -c '
import json, re, sys
rows = {}
data = json.loads(sys.argv[1])
for outputs in (data.values() if isinstance(data, dict) else data):
    for name, value in (outputs or {}).items():
        if name.startswith("row-") and value:
            if not re.fullmatch(r"[0-9a-f]{40}\t[A-Za-z0-9._-]+\t[0-9a-f]{64}(\t[0-9a-f]{40})?", value):
                sys.exit(f"bad row {name}: {value!r}")
            rows[name[4:]] = value
for platform, row in sorted(rows.items()):
    print(platform + "\t" + row)
' "$rows")
[ -n "$parsed" ] || { echo "commit-tables: no rows"; exit 0; }
branch="engine-tables/$run"
git -C "$repo" config user.name "github-actions[bot]"
git -C "$repo" config user.email "41898282+github-actions[bot]@users.noreply.github.com"
for attempt in $(seq 1 "$retries"); do
  git -C "$repo" fetch -q origin main
  git -C "$repo" checkout -q -B "$branch" origin/main
  added=() windows="" pinned_windows=""
  while IFS=$'\t' read -r platform key tag sha built; do
    row=$(printf '%s\t%s\t%s' "$key" "$tag" "$sha")
    [ -z "$built" ] || row=$(printf '%s\t%s' "$row" "$built")
    case "$platform" in
      mac-arm64) table=packages/ardiacore/prebuilt-engines.tsv ;;
      mac-x64) table=packages/ardiacore/prebuilt-engines-mac-x64.tsv ;;
      linux-x64) table=packages/ardiacore/prebuilt-engines-linux.tsv ;;
      linux-arm64) table=packages/ardiacore/prebuilt-engines-linux-arm64.tsv ;;
      win-x64 | win-arm64)
        [ "$pinned_windows" != "$key" ] || continue
        [ "$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["key"])' "$repo/scripts/windows/engine/prebuilt.json")" != "$key" ] || continue
        main_key=$("$repo/engine/engine-key.sh" --platform win)
        if [ "$main_key" != "$key" ]; then
          echo "commit-tables: main's Windows key moved past ${key:0:12}; its pin would roll main back, so it's left out"
          continue
        fi
        windows="$tag"
        work=$(mktemp -d)
        gh api "repos/$gh_repo/releases/tags/$tag" >"$work/release.json"
        source=$(gh api "repos/$gh_repo/commits/refs/tags/$tag" --jq .sha)
        [[ "$source" =~ ^[0-9a-f]{40}$ ]] || { echo "commit-tables: invalid tag commit" >&2; exit 1; }
        git -C "$repo" cat-file -e "$source^{commit}" 2>/dev/null || git -C "$repo" fetch -q --no-tags --depth=1 origin "$source"
        for cpu in x64 arm64; do
          marker="ardia-chromium-win-$cpu.zip.published.json"
          : >"$work/release.json.$cpu"
          if jq -e --arg name "$marker" 'any(.assets[]?; .name == $name)' "$work/release.json" >/dev/null; then
            gh release download "$tag" -R "$gh_repo" -p "$marker" -O "$work/release.json.$cpu" --clobber
          fi
        done
        pinned=$(python3 -I "$repo/scripts/engine/ci/windows_pin.py" --key "$key" --tag "$tag" --release-json "$work/release.json" \
          --source "$source" --repo "$repo" --out "$repo/scripts/windows/engine/prebuilt.json")
        rm -rf "$work"
        if grep -qx 'written=true' <<<"$pinned"; then
          git -C "$repo" add scripts/windows/engine/prebuilt.json
          added+=("windows ${key:0:12}")
          pinned_windows=$key windows=""
        else
          echo "commit-tables: prebuilt.json waits: $(sed -n 's/^reason=//p' <<<"$pinned")"
        fi
        continue ;;
      *) echo "commit-tables: unknown platform $platform" >&2; exit 1 ;;
    esac
    awk -v k="$key" '$1 == k { found = 1 } END { exit !found }' "$repo/$table" && continue
    printf '%s\n' "$row" >>"$repo/$table"
    git -C "$repo" add "$table"
    added+=("$platform ${key:0:12}")
  done <<<"$parsed"
  [ ${#added[@]} -gt 0 ] || { echo "commit-tables: every row is on main already"; exit 0; }
  git -C "$repo" commit -q -m "Prebuilt engines: ${added[*]}" -m "Published by Engine CI run $run."
  if git -C "$repo" push -q origin "HEAD:refs/heads/$branch"; then
    break
  fi
  [ "$attempt" -lt "$retries" ] || { echo "commit-tables: couldn't push $branch" >&2; exit 1; }
  sleep $((attempt * 5))
done
note=""
[ -z "$windows" ] || note=$'\n\n'"A Windows engine is published in $windows; prebuilt.json waits for both architectures of that key."
issue=$(gh issue create -R "$gh_repo" --title "Prebuilt engine rows for ${added[*]}" \
  --body "Engine CI run $run published engines whose rows aren't in the prebuilt tables yet. The branch $branch adds them.$note")
number=${issue##*/}
pr_failed=0
pr_err=$(mktemp)
if ! gh pr create -R "$gh_repo" --head "$branch" --base main --title "Prebuilt engines: ${added[*]}" \
  --body "Closes #$number"$'\n\n'"Rows published by Engine CI run $run.$note" 2>"$pr_err"; then
  cat "$pr_err" >&2
  if grep -q 'not permitted to create or approve pull requests' "$pr_err"; then
    gh issue comment "$number" -R "$gh_repo" --body "GitHub Actions may not open pull requests in this organization, so a maintainer opens one: \`gh pr create --head $branch --base main --fill\` with \`Closes #$number\` in its description." >&2
    echo "::warning::opened #$number for $branch; Actions can't open its pull request here, so a maintainer does"
  else
    pr_failed=1
  fi
fi
close_superseded() {
  local listing verdicts old old_branch pull
  [[ "$number" =~ ^[0-9]+$ ]] || return 1
  listing=$(mktemp)
  gh issue list -R "$gh_repo" --state open --search 'in:title "Prebuilt engine rows for" author:app/github-actions' \
    --limit 200 --json number,title,body,author >"$listing" || return 1
  verdicts=$(python3 -I "$repo/scripts/engine/ci/superseded_tables.py" --issues "$listing" --new "$number" --repo "$repo") || return 1
  rm -f "$listing"
  while IFS=$'\t' read -r old old_branch; do
    [ -n "$old" ] || continue
    if ! gh issue close "$old" -R "$gh_repo" --reason "not planned" \
      --comment "Superseded by #$number: every row this issue adds is on main, in $branch, or no longer main's engine key."; then
      echo "::warning::couldn't close superseded #$old"
      continue
    fi
    echo "commit-tables: closed #$old, superseded by #$number"
    [ -n "$old_branch" ] && [ "$old_branch" != "$branch" ] || continue
    for pull in $(gh pr list -R "$gh_repo" --head "$old_branch" --state open --json number --jq '.[].number' || echo); do
      gh pr close "$pull" -R "$gh_repo" --delete-branch --comment "Superseded by #$number." ||
        echo "::warning::couldn't close #$pull from $old_branch"
    done
  done <<<"$verdicts"
}
close_superseded || echo "::warning::couldn't close the prebuilt engine row issues #$number supersedes"
exit "$pr_failed"

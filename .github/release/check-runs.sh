#!/usr/bin/env bash
set -euo pipefail

endpoint=$1
work=$(mktemp -d "$RUNNER_TEMP/check-runs.XXXXXX")
trap 'rm -rf "$work"' EXIT
gh api "$endpoint" > "$work/1.json"
count=$(jq -er '.total_count' "$work/1.json")
pages=$(((count + 99) / 100))
if (( pages > 1 )); then
  seq 2 "$pages" | xargs -P 4 -n 1 bash -ec 'gh api "$1&page=$3" > "$2/$3.json"' _ "$endpoint" "$work"
fi
jq -sr --argjson count "$count" '
  [.[].check_runs[]] as $runs |
  if all(.[]; .total_count == $count) and ($runs | unique_by(.id) | length) == $count and ($runs | length) == $count
  then $runs[] | "\(.id)\t\(.status)\t\(.conclusion)\t\(.name)\t\(.details_url)"
  else error("check runs changed during pagination") end
' "$work"/*.json

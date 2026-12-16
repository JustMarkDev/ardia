#!/usr/bin/env bash
set -uo pipefail
usage='usage: scripts/engine/linux-fixtures.sh [--shard I/N | --only FILE,FILE...] [--list] [--jobs N] [--logs DIR]'
jobs=$(nproc 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null || echo 4)
logs=""
only=""
list_only=0
shard=1
shards=1
while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help) echo "$usage"; exit 0 ;;
    --jobs) jobs=$2; shift 2 ;;
    --logs) logs=$2; shift 2 ;;
    --only) only=$2; shift 2 ;;
    --list) list_only=1; shift ;;
    --shard) case "$2" in */*) shard=${2%/*}; shards=${2#*/} ;; *) echo "$usage" >&2; exit 64 ;; esac; shift 2 ;;
    *) echo "$usage" >&2; exit 64 ;;
  esac
done
if ! [[ "$shard" =~ ^[0-9]+$ && "$shards" =~ ^[0-9]+$ ]] || [ "$shard" -lt 1 ] || [ "$shard" -gt "$shards" ]; then
  echo "$usage" >&2
  exit 64
fi
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root" || exit 1
export PYTHONDONTWRITEBYTECODE=1

mine() {
  awk -v shard="$shard" -v shards="$shards" '(NR - 1) % shards == shard - 1'
}

discover_desktop() {
  python3 -I -c '
import ast, pathlib, sys
root = pathlib.Path(sys.argv[1])
for path in sorted(root.glob("test_*.py")):
    tree = ast.parse(path.read_text(encoding="utf-8"), str(path))
    classes = [
        node.name
        for node in tree.body
        if isinstance(node, ast.ClassDef)
        and any(
            (isinstance(base, ast.Attribute) and base.attr == "TestCase")
            or (isinstance(base, ast.Name) and base.id == "TestCase")
            for base in node.bases
        )
    ]
    if classes:
        for name in classes:
            print(f"{path.stem}.{name}")
    else:
        print(path.stem)
' "$1"
}

if [ -n "$only" ]; then
  if [ "$list_only" = 1 ]; then
    tr ',' '\n' <<<"$only"
    exit 0
  fi
  [ -n "$logs" ] || logs=$(mktemp -d)
  mkdir -p "$logs"
  logs=$(cd "$logs" && pwd)
  failed=()
  names=()
  start() {
    local name=$1
    shift
    names+=("$name")
    (
      started=$(date +%s)
      timeout 900 "$@" >"$logs/$name.log" 2>&1
      echo "$? $(( $(date +%s) - started ))" >"$logs/$name.status"
    ) &
  }
  report() {
    wait
    local name status seconds
    for name in "${names[@]}"; do
      read -r status seconds <"$logs/$name.status"
      if [ "$status" -eq 0 ]; then
        echo "ok    ${seconds}s  $name"
      else
        echo "FAIL  ${seconds}s  $name (exit $status, $logs/$name.log)"
        tail -40 "$logs/$name.log" | sed 's/^/      /'
        failed+=("$name")
      fi
    done
    names=()
  }
  IFS=, read -ra picked <<<"$only"
  for file in "${picked[@]}"; do
    [ "${#names[@]}" -lt "$jobs" ] || report
    [ -f "$file" ] || { echo "no fixture module $file" >&2; exit 64; }
    name=${file//\//-}
    # shellcheck disable=SC2016
    case "$file" in
      engine/ardiacore-linux/tests/*.py) start "$name" bash -c 'cd "$1" && exec python3 -m unittest "$2"' bash "$(dirname "$file")" "$(basename "$file" .py)" ;;
      *.py) start "$name" python3 -m unittest discover -s "$(dirname "$file")" -p "$(basename "$file")" ;;
      *.mjs) start "$name" node --test "$file" ;;
      *) echo "$usage" >&2; exit 64 ;;
    esac
  done
  report
  if [ "${#failed[@]}" -gt 0 ]; then
    echo "failed: ${failed[*]}"
    exit 1
  fi
  echo "the ${#picked[@]} Linux engine fixture modules this change reaches passed"
  exit 0
fi

chromium_modules=""
if [ -d engine/chromium/src/chrome/browser/ardia/tests ]; then
  chromium_modules=$(cd engine/chromium/src/chrome/browser/ardia/tests && find . -maxdepth 1 -name 'test_*.py' -exec basename {} \; | sort | mine)
fi
patches_modules=""
if [ -d engine/patches/build/tests ]; then
  patches_modules=$(cd engine/patches/build/tests && find . -maxdepth 1 -name 'test_*.py' -exec basename {} \; | sort | mine)
fi
desktop_targets=""
if [ -d engine/ardiacore-desktop/tests ]; then
  desktop_targets=$(discover_desktop engine/ardiacore-desktop/tests | mine)
fi
modules=""
if [ -d engine/ardiacore-linux/tests ]; then
  modules=$(cd engine/ardiacore-linux/tests && find . -maxdepth 1 -name 'test_*.py' -exec basename {} .py \; | sort | mine)
fi
tasks() {
  local module target
  for module in $chromium_modules; do
    printf 'chromium chromium-ardia-%s %s\n' "${module%.py}" "$module"
  done
  for module in $patches_modules; do
    printf 'patches patches-build-%s %s\n' "${module%.py}" "$module"
  done
  for target in $desktop_targets; do
    printf 'desktop ardiacore-desktop-%s %s\n' "${target//./-}" "$target"
  done
  if [ "$shard" -eq 1 ] && [ -f engine/ardiacore-linux/tests/bootstrap.test.mjs ]; then
    printf 'node ardiacore-linux-bootstrap engine/ardiacore-linux/tests/bootstrap.test.mjs\n'
  fi
  for module in $modules; do
    printf 'module ardiacore-linux-%s %s\n' "$module" "$module"
  done
}

if [ "$list_only" = 1 ]; then
  tasks
  exit 0
fi

[ -n "$logs" ] || logs=$(mktemp -d)
mkdir -p "$logs"
logs=$(cd "$logs" && pwd)
failed=()
started=$(date +%s)
task_list=$(tasks)
results=""
if [ -n "$task_list" ]; then
  # shellcheck disable=SC2016
  results=$(printf '%s\n' "$task_list" | xargs -P "$jobs" -L 1 sh -c '
    logs=$1 kind=$2 name=$3 target=$4
    begun=$(date +%s)
    case "$kind" in
      chromium) timeout 900 python3 -m unittest discover -s engine/chromium/src/chrome/browser/ardia/tests -p "$target" ;;
      patches) timeout 900 python3 -m unittest discover -s engine/patches/build/tests -p "$target" ;;
      desktop) cd engine/ardiacore-desktop/tests && timeout 900 python3 -m unittest "$target" ;;
      node) timeout 900 node --test "$target" ;;
      module) cd engine/ardiacore-linux/tests && timeout 600 python3 -m unittest "$target" ;;
    esac >"$logs/$name.log" 2>&1
    status=$?
    echo "$status $kind $name $(( $(date +%s) - begun )) $(date +%s)"' sh "$logs")
fi

for name in $(awk '{ print $2 }' <<<"$task_list"); do
  if ! awk -v name="$name" '$3 == name { found = 1 } END { exit !found }' <<<"$results"; then
    echo "FAIL  $name reported no result, so it never ran or its runner died ($logs/$name.log)"
    failed+=("$name")
  fi
done

while read -r status kind name seconds _; do
  [ -n "$status" ] || continue
  if [ "$status" -eq 0 ]; then
    echo "ok    ${seconds}s  $name"
  else
    echo "FAIL  ${seconds}s  $name (exit $status, $logs/$name.log)"
    tail -40 "$logs/$name.log" | sed 's/^/      /'
    failed+=("$name")
  fi
done <<<"$(awk '$2 == "node"' <<<"$results")"

summarize_group() {
  local kind=$1 label=$2 prefix=$3 items=$4 suffix=$5
  [ -n "$items" ] || return 0
  local group_results expected reported failures finished name
  group_results=$(awk -v kind="$kind" '$2 == kind' <<<"$results")
  expected=$(wc -w <<<"$items" | tr -d ' ')
  reported=$(awk 'NF { count++ } END { print count + 0 }' <<<"$group_results")
  failures=$(awk '$1 != 0 { print $3 }' <<<"$group_results")
  if [ -z "$failures" ] && [ "$reported" -eq "$expected" ]; then
    finished=$(awk 'BEGIN { last = 0 } $5 > last { last = $5 } END { print last }' <<<"$group_results")
    echo "ok    $(( finished - started ))s  $label$suffix"
    sort -k4,4nr <<<"$group_results" | awk -v prefix="$prefix" 'NR <= 5 { sub("^" prefix, "", $3); print "        " $4 "s  " $3 }'
  else
    for name in $failures; do
      echo "FAIL  $label ${name#"$prefix"} ($logs/$name.log)"
      tail -40 "$logs/$name.log" | sed 's/^/      /'
      failed+=("$name")
    done
  fi
}

summarize_group chromium chromium-ardia-tests chromium-ardia- "$chromium_modules" ""
summarize_group patches patches-build-tests patches-build- "$patches_modules" ""
summarize_group desktop ardiacore-desktop-tests ardiacore-desktop- "$desktop_targets" ""
if [ -n "$modules" ]; then
  module_count=$(wc -w <<<"$modules" | tr -d ' ')
  summarize_group module ardiacore-linux-tests ardiacore-linux- "$modules" " ($module_count modules, shard $shard of $shards)"
fi

if [ "${#failed[@]}" -gt 0 ]; then
  echo "failed: ${failed[*]}"
  exit 1
fi
echo "all Linux engine fixtures passed (shard $shard of $shards)"

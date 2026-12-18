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

discover_shard_tasks() {
  python3 -I -c '
import ast, pathlib, sys

shard = int(sys.argv[1])
shards = int(sys.argv[2])
group_order = {"chromium": 0, "patches": 1, "desktop": 2, "node": 3, "module": 4}
weights = {
    "ardiacore-linux-test_import_zen": 102,
    "ardiacore-linux-test_import-ReaderTests": 50,
    "ardiacore-linux-test_import-FormatTests": 48,
    "ardiacore-linux-test_import-ScratchSweepTests": 48,
    "ardiacore-linux-test_import_followups-KeyringTests": 28,
    "ardiacore-linux-test_import_followups-TabTests": 28,
    "ardiacore-linux-test_import_followups-CookieAndAutofillTests": 28,
    "ardiacore-desktop-test_shared_ops-SharedDesktopOpsTests-test_window_tab_and_engine_ops_compile_and_pass_against_stubs": 67,
    "ardiacore-desktop-test_shared_ops-SharedDesktopOpsTests-test_desktop_tab_observer_media_session_with_sanitizers": 44,
    "chromium-ardia-test_cli_media_lean-CliMediaLeanTests-test_screenshot_fast_paths_compile_and_pass_under_sanitizers": 68,
    "chromium-ardia-test_cli_media_lean-CliMediaLeanTests-test_lean_mode_leases_respect_tab_and_frame_policy_under_sanitizers": 17,
    "chromium-ardia-test_cli_media_lean-CliMediaLeanTests-test_page_script_report_waits_for_commit_and_clears_on_release": 10,
    "chromium-ardia-test_cli_media_lean-CliMediaLeanTests-test_popup_lands_where_viz_copies_it_under_clip_and_max_edge": 7,
    "chromium-ardia-test_cli_agentic_track_b-CliAgenticTrackBTests-test_screenshot_som_ref_crop_and_hash_under_sanitizers": 35,
    "chromium-ardia-test_cli_agentic_track_b-CliAgenticTrackBTests-test_atomic_act_settle_observe_under_sanitizers": 30,
    "chromium-ardia-test_cli_agentic_track_b-CliAgenticTrackBTests-test_page_delta_and_ref_store_under_sanitizers": 17,
    "chromium-ardia-test_cli_agentic_track_b-CliAgenticTrackBTests-test_network_ring_and_page_signals_under_sanitizers": 13,
    "chromium-ardia-test_cli_fastpaths-CliFastpathsTests-test_page_reads_hit_probes_clicks_and_settles_take_their_fast_paths": 57,
    "chromium-ardia-test_cli_fastpaths-CliFastpathsTests-test_token_commands_dispatch_the_canonical_bytes_they_were_validated_as": 10,
    "chromium-ardia-test_cli_fastpaths-CliFastpathsTests-test_cdp_session_drops_events_without_copying_them_and_holds_a_queued_byte_budget": 10,
    "patches-build-test_linux_engine-FetcherTests": 23,
    "patches-build-test_linux_engine-PublisherTests": 16,
    "patches-build-test_linux_engine-RuntimeSelectionTests": 7,
    "patches-build-test_linux_engine-MacDispatchTests": 5,
    "patches-build-test_linux_engine-UploadTests": 4,
    "patches-build-test_linux_engine-CpuTests": 3,
    "ardiacore-linux-test_page_host_join": 52,
    "ardiacore-linux-test_document_close": 51,
    "ardiacore-linux-test_documents": 46,
    "ardiacore-linux-test_page_state": 31,
    "ardiacore-linux-test_hand_off": 29,
    "ardiacore-linux-test_utility_close": 29,
    "ardiacore-linux-test_sync": 27,
    "ardiacore-linux-test_dialogs": 20,
    "ardiacore-linux-test_media_policy": 20,
    "chromium-ardia-test_cli_track_c": 19,
    "ardiacore-linux-test_live": 18,
    "ardiacore-linux-test_launch_switches": 18,
    "ardiacore-linux-test_downloads": 16,
    "ardiacore-linux-test_calendar": 15,
    "ardiacore-linux-test_tab_glue": 15,
    "ardiacore-desktop-test_desktop_layer-StandaloneHeaderTests": 13,
    "patches-build-test_platform_tooling": 13,
    "ardiacore-linux-test_page_messages": 14,
    "chromium-ardia-test_cookies_import": 8,
    "chromium-ardia-test_site_storage": 11,
    "ardiacore-linux-test_config_core": 12,
    "chromium-ardia-test_container_partitions": 9,
    "chromium-ardia-test_passwords_logins": 7,
    "chromium-ardia-test_secret_reply": 5,
    "chromium-ardia-test_reauth_linux": 4,
    "chromium-ardia-test_passwords_replace": 7,
    "patches-build-test_browser_lifetime": 2,
    "ardiacore-linux-test_site_controls": 10,
    "ardiacore-linux-test_tab_sleep": 10,
    "chromium-ardia-test_passkey_defaults": 3,
    "patches-build-test_linux_distro_packages": 5,
    "ardiacore-linux-test_document_validation": 11,
    "ardiacore-linux-test_page_commands": 8,
    "chromium-ardia-test_linux_port": 2,
    "ardiacore-desktop-test_desktop_layer-WebUIProcessPolicyTests": 9,
    "ardiacore-desktop-test_desktop_layer-DesktopProfileOpsTests": 6,
}
toolchain_tasks = {"ardiacore-linux-test_sync", "ardiacore-linux-test_live"}

split_classes = {"ardiacore-linux-test_import", "ardiacore-linux-test_import_followups", "patches-build-test_linux_engine"}
split_methods = {
    "ardiacore-desktop-test_shared_ops",
    "chromium-ardia-test_cli_media_lean",
    "chromium-ardia-test_cli_agentic_track_b",
    "chromium-ardia-test_cli_fastpaths",
}

def targets(kind, name, path):
    if kind != "desktop" and name not in split_classes | split_methods:
        return [path.name if kind in ("chromium", "patches") else path.stem]
    tree = ast.parse(path.read_text(encoding="utf-8"), str(path))
    result = []
    for node in tree.body:
        if not isinstance(node, ast.ClassDef) or not any(
            (isinstance(base, ast.Attribute) and base.attr == "TestCase")
            or (isinstance(base, ast.Name) and base.id in ("TestCase", "ImportFixture"))
            for base in node.bases
        ):
            continue
        target = f"{path.stem}.{node.name}"
        if name in split_methods:
            methods = [
                f"{target}.{method.name}" for method in node.body
                if isinstance(method, (ast.FunctionDef, ast.AsyncFunctionDef)) and method.name.startswith("test")
            ]
            result.extend(methods or [target])
        else:
            result.append(target)
    return result or [path.stem]

tasks = []
for kind, prefix, directory in [
    ("chromium", "chromium-ardia", "engine/chromium/src/chrome/browser/ardia/tests"),
    ("patches", "patches-build", "engine/patches/build/tests"),
    ("desktop", "ardiacore-desktop", "engine/ardiacore-desktop/tests"),
    ("module", "ardiacore-linux", "engine/ardiacore-linux/tests"),
]:
    for path in sorted(pathlib.Path(directory).glob("test_*.py")):
        name = f"{prefix}-{path.stem}"
        for target in targets(kind, name, path):
            label = path.stem if target == path.name else target.replace(".", "-")
            tasks.append((kind, f"{prefix}-{label}", target))

bootstrap = pathlib.Path("engine/ardiacore-linux/tests/bootstrap.test.mjs")
node_task = ("node", "ardiacore-linux-bootstrap", str(bootstrap)) if bootstrap.is_file() else None

loads = [0] * shards
buckets = [[] for _ in range(shards)]
remaining = []

if shards > 1:
    pinned = [task for task in tasks if task[1] in toolchain_tasks]
    remaining = [task for task in tasks if task[1] not in toolchain_tasks]
    if pinned:
        has_sync = any(task[1] == "ardiacore-linux-test_sync" for task in pinned)
        loads[shards - 1] += 4 * (20 if has_sync else 15)
        for task in pinned:
            buckets[shards - 1].append(task)
            loads[shards - 1] += weights.get(task[1], 2)
else:
    remaining = list(tasks)

remaining.sort(key=lambda task: (-weights.get(task[1], 2), group_order[task[0]], task[1]))
for task in remaining:
    idx = min(range(shards), key=lambda i: (loads[i], i))
    buckets[idx].append(task)
    loads[idx] += weights.get(task[1], 2)

if node_task is not None:
    buckets[0].append(node_task)

chosen = sorted(
    buckets[shard - 1],
    key=lambda task: (-weights.get(task[1], 2), group_order[task[0]], task[1]),
)
for kind, name, target in chosen:
    print(f"{kind} {name} {target}")
' "$1" "$2"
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

task_list=$(discover_shard_tasks "$shard" "$shards") || exit 1
if [ "$list_only" = 1 ]; then
  [ -z "$task_list" ] || printf '%s\n' "$task_list"
  exit 0
fi

chromium_modules=$(awk '$1 == "chromium" { print $3 }' <<<"$task_list")
patches_modules=$(awk '$1 == "patches" { print $3 }' <<<"$task_list")
desktop_targets=$(awk '$1 == "desktop" { print $3 }' <<<"$task_list")
modules=$(awk '$1 == "module" { print $3 }' <<<"$task_list")

[ -n "$logs" ] || logs=$(mktemp -d)
mkdir -p "$logs"
logs=$(cd "$logs" && pwd)
failed=()
started=$(date +%s)
results=""
if [ -n "$task_list" ]; then
  # shellcheck disable=SC2016
  results=$(printf '%s\n' "$task_list" | xargs -P "$jobs" -L 1 sh -c '
    logs=$1 kind=$2 name=$3 target=$4
    begun=$(date +%s)
    case "$kind" in
      chromium|patches)
        dir=engine/patches/build/tests
        if [ "$kind" = chromium ]; then dir=engine/chromium/src/chrome/browser/ardia/tests; fi
        case "$target" in
          *.py) timeout 900 python3 -m unittest discover -s "$dir" -p "$target" ;;
          *) PYTHONPATH="$dir${PYTHONPATH:+:$PYTHONPATH}" timeout 900 python3 -m unittest "$target" ;;
        esac ;;
      desktop) cd engine/ardiacore-desktop/tests && timeout 900 python3 -m unittest "$target" ;;
      node) timeout 900 node --test "$target" ;;
      module) cd engine/ardiacore-linux/tests && timeout 600 python3 -m unittest "$target" ;;
    esac >"$logs/$name.log" 2>&1
    status=$?
    echo "$status $kind $name $(( $(date +%s) - begun )) $(date +%s)"' sh "$logs")
fi

while read -r name; do
  echo "FAIL  $name reported no result, so it never ran or its runner died ($logs/$name.log)"
  failed+=("$name")
done < <(awk 'NR == FNR { reported[$3] = 1; next } NF && !($2 in reported) { print $2 }' <(echo "$results") <(echo "$task_list"))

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

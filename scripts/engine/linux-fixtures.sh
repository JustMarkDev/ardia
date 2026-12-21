#!/usr/bin/env bash
set -uo pipefail
usage='usage: scripts/engine/linux-fixtures.sh [--shard I/N | --only FILE,FILE...] [--list | --pure-python] [--jobs N] [--logs DIR]'
jobs=$(nproc 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null || echo 4)
logs=""
only=""
list_only=0
pure_python=0
shard=1
shards=1
while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help) echo "$usage"; exit 0 ;;
    --jobs) jobs=$2; shift 2 ;;
    --logs) logs=$2; shift 2 ;;
    --only) only=$2; shift 2 ;;
    --list) list_only=1; shift ;;
    --pure-python) pure_python=1; shift ;;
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
    "ardiacore-linux-import-1": 56,
    "ardiacore-linux-import-2": 59,
    "ardiacore-desktop-test_shared_ops-SharedDesktopOpsTests-test_window_tab_and_engine_ops_compile_and_pass_against_stubs": 41,
    "ardiacore-desktop-test_shared_ops-SharedDesktopOpsTests-test_desktop_tab_observer_media_session_with_sanitizers": 21,
    "chromium-ardia-test_cli_media_lean-CliMediaLeanTests-test_screenshot_fast_paths_compile_and_pass_under_sanitizers": 32,
    "chromium-ardia-test_cli_media_lean-CliMediaLeanTests-test_lean_mode_leases_respect_tab_and_frame_policy_under_sanitizers": 10,
    "chromium-ardia-test_cli_media_lean-CliMediaLeanTests-test_page_script_report_waits_for_commit_and_clears_on_release": 4,
    "chromium-ardia-test_cli_media_lean-CliMediaLeanTests-test_popup_lands_where_viz_copies_it_under_clip_and_max_edge": 1,
    "chromium-ardia-test_cli_agentic_track_b-CliAgenticTrackBTests-test_screenshot_som_ref_crop_and_hash_under_sanitizers": 37,
    "chromium-ardia-test_cli_agentic_track_b-CliAgenticTrackBTests-test_atomic_act_settle_observe_under_sanitizers": 22,
    "chromium-ardia-test_cli_agentic_track_b-CliAgenticTrackBTests-test_page_delta_and_ref_store_under_sanitizers": 13,
    "chromium-ardia-test_cli_agentic_track_b-CliAgenticTrackBTests-test_network_ring_and_page_signals_under_sanitizers": 11,
    "chromium-ardia-test_cli_fastpaths-CliFastpathsTests-test_page_reads_hit_probes_clicks_and_settles_take_their_fast_paths": 54,
    "chromium-ardia-test_cli_fastpaths-CliFastpathsTests-test_token_commands_dispatch_the_canonical_bytes_they_were_validated_as": 4,
    "chromium-ardia-test_cli_fastpaths-CliFastpathsTests-test_cdp_session_drops_events_without_copying_them_and_holds_a_queued_byte_budget": 6,
    "patches-build-test_linux_engine-FetcherTests": 26,
    "patches-build-test_linux_engine-PublisherTests": 8,
    "patches-build-test_linux_engine-RuntimeSelectionTests": 1,
    "patches-build-test_linux_engine-MacDispatchTests": 1,
    "patches-build-test_linux_engine-UploadTests": 1,
    "patches-build-test_linux_engine-CpuTests": 1,
    "ardiacore-linux-test_page_host_join": 52,
    "ardiacore-linux-test_document_close": 32,
    "ardiacore-linux-test_page_state": 40,
    "ardiacore-linux-test_hand_off": 34,
    "ardiacore-linux-test_utility_close-UtilityCloseTests-test_request_targets_renderer_but_ack_and_reject_cannot_cross_windows": 24,
    "ardiacore-linux-test_utility_close-UtilityCloseTests-test_private_window_close_requests_only_come_from_the_window_or_its_opener": 25,
    "ardiacore-linux-test_documents": 36,
    "ardiacore-linux-test_sync": 44,
    "ardiacore-linux-test_dialogs": 11,
    "ardiacore-linux-test_media_policy": 15,
    "chromium-ardia-test_cli_track_c-CliTrackCTests-test_mojo_snapshot_and_hit_probe_parity_and_fallback": 38,
    "chromium-ardia-test_cli_track_c-CliTrackCTests-test_agent_tab_interceptors_policy_and_host": 4,
    "chromium-ardia-test_cli_track_c-CliTrackCTests-test_mac_close_uses_the_browser_dialog_until_the_user_answers": 2,
    "ardiacore-linux-test_live": 25,
    "ardiacore-linux-test_launch_switches": 18,
    "ardiacore-linux-test_downloads": 12,
    "ardiacore-linux-test_calendar": 8,
    "ardiacore-linux-test_tab_glue": 12,
    "ardiacore-linux-test_extensions": 8,
    "ardiacore-linux-test_app_host": 10,
    "ardiacore-linux-test_desktop_core": 7,
    "ardiacore-desktop-test_desktop_layer-RulesetHoldTests": 30,
    "ardiacore-desktop-test_desktop_layer-ExtensionWindowsTests": 15,
    "ardiacore-desktop-test_desktop_layer-StandaloneHeaderTests": 12,
    "ardiacore-desktop-test_desktop_layer-TabRevealTests": 5,
    "patches-build-test_platform_tooling": 14,
    "patches-build-test_viz_compositor_hang_watchdog": 21,
    "patches-build-test_blink_memory_monitor_off": 6,
    "ardiacore-linux-test_page_messages": 17,
    "chromium-ardia-test_cookies_import": 8,
    "chromium-ardia-test_site_storage": 11,
    "chromium-ardia-test_display_media_gestures": 4,
    "ardiacore-linux-test_config_core": 13,
    "chromium-ardia-test_container_partitions": 6,
    "chromium-ardia-test_passwords_logins": 4,
    "chromium-ardia-test_secret_reply": 5,
    "chromium-ardia-test_reauth_linux": 4,
    "chromium-ardia-test_passwords_replace": 9,
    "patches-build-test_browser_lifetime": 2,
    "ardiacore-linux-test_site_controls": 13,
    "ardiacore-linux-test_tab_sleep": 8,
    "chromium-ardia-test_passkey_defaults": 3,
    "patches-build-test_linux_distro_packages": 4,
    "ardiacore-linux-test_document_validation": 8,
    "ardiacore-linux-test_page_commands": 11,
    "chromium-ardia-test_linux_port": 1,
    "ardiacore-desktop-test_desktop_layer-WebUIProcessPolicyTests": 7,
    "ardiacore-desktop-test_desktop_layer-DesktopProfileOpsTests": 14,
}
shared_builds = {
    "ardiacore-linux-test_document_close",
    "ardiacore-linux-test_hand_off",
    "ardiacore-linux-test_page_host_join",
    "ardiacore-linux-test_page_state",
}
imports = {"ardiacore-linux-test_import", "ardiacore-linux-test_import_followups", "ardiacore-linux-test_import_zen"}

split_classes = {"patches-build-test_linux_engine"}
split_methods = shared_builds | imports | {
    "ardiacore-linux-test_documents",
    "ardiacore-linux-test_utility_close",
    "ardiacore-linux-test_sync",
    "chromium-ardia-test_cli_track_c",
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
import_methods = []
for kind, prefix, directory in [
    ("chromium", "chromium-ardia", "engine/chromium/src/chrome/browser/ardia/tests"),
    ("patches", "patches-build", "engine/patches/build/tests"),
    ("desktop", "ardiacore-desktop", "engine/ardiacore-desktop/tests"),
    ("module", "ardiacore-linux", "engine/ardiacore-linux/tests"),
]:
    for path in sorted(pathlib.Path(directory).glob("test_*.py")):
        name = f"{prefix}-{path.stem}"
        methods = targets(kind, name, path)
        if name in imports:
            import_methods.extend(methods)
            continue
        if name in shared_builds:
            tasks.append((kind, name, methods))
            continue
        for target in methods:
            label = path.stem if target == path.name else target.replace(".", "-")
            label = f"{prefix}-{label}"
            if name in split_methods and name in weights:
                weights[label] = weights[name] / len(methods)
            tasks.append((kind, label, target))

for i in range(min(2, len(import_methods))):
    tasks.append(("module", f"ardiacore-linux-import-{i + 1}", import_methods[i::2]))

def needs_toolchain(task):
    return task[1] == "ardiacore-linux-test_live" or task[1].startswith("ardiacore-linux-test_sync-")

bootstrap = pathlib.Path("engine/ardiacore-linux/tests/bootstrap.test.mjs")
node_task = ("node", "ardiacore-linux-bootstrap", str(bootstrap)) if bootstrap.is_file() else None

loads = [0] * shards
buckets = [[] for _ in range(shards)]
remaining = []

if shards > 1:
    pinned = [task for task in tasks if needs_toolchain(task)]
    remaining = [task for task in tasks if not needs_toolchain(task)]
    if pinned:
        has_sync = any(task[2].split(".")[0] == "test_sync" for task in pinned)
        loads[shards - 1] += 4 * (10 if has_sync else 4)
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
    if not isinstance(target, list):
        print(f"{kind} {name} {target}")
    elif sys.argv[3] == "1":
        for method in target:
            label = method.replace(".", "-")
            print(f"{kind} ardiacore-linux-{label} {method}")
    else:
        print(kind, name, *target)
' "$1" "$2" "$list_only"
}

if [ -n "$only" ]; then
  if [ "$pure_python" = 1 ]; then
    python3 -I -c '
import ast, pathlib, sys

PURE_MODULES = {
    "ast", "collections", "dataclasses", "functools", "itertools",
    "json", "os", "pathlib", "re", "string", "textwrap", "typing", "unittest",
}
PURE_SUPPORT = {
    "ROOT", "REPO", "SOURCE", "LINUX", "DESKTOP_SOURCE", "DESKTOP",
    "FIXTURES", "method", "between", "inline_body",
}
FORBIDDEN_NAMES = {
    "__import__", "compile", "eval", "exec", "execl", "execle", "execlp",
    "execlpe", "execv", "execve", "execvp", "execvpe", "fork", "forkpty",
    "popen", "posix_spawn", "posix_spawnp", "spawnl", "spawnle", "spawnlp",
    "spawnlpe", "spawnv", "spawnve", "spawnvp", "spawnvpe", "system",
}

def is_pure_file(path_str):
    path = pathlib.Path(path_str)
    if path.suffix != ".py" or not path.is_file():
        return False
    try:
        tree = ast.parse(path.read_text(encoding="utf-8"), str(path))
    except (OSError, UnicodeDecodeError, SyntaxError):
        return False
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                if alias.name not in PURE_MODULES:
                    return False
        elif isinstance(node, ast.ImportFrom):
            if node.level != 0:
                return False
            if node.module == "support":
                if not node.names or any(alias.name not in PURE_SUPPORT for alias in node.names):
                    return False
            elif node.module in PURE_MODULES:
                if any(alias.name == "*" or alias.name in FORBIDDEN_NAMES for alias in node.names):
                    return False
            else:
                return False
        elif isinstance(node, ast.Name) and node.id in FORBIDDEN_NAMES:
            return False
        elif isinstance(node, ast.Attribute) and node.attr in FORBIDDEN_NAMES:
            return False
    return True

paths = [item for item in sys.argv[1].split(",") if item]
sys.exit(0 if paths and all(is_pure_file(item) for item in paths) else 1)
' "$only"
    exit $?
  fi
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
      engine/ardiacore-linux/tests/*.py|engine/ardiacore-desktop/tests/*.py) start "$name" bash -c 'cd "$1" && exec python3 -m unittest "$2"' bash "$(dirname "$file")" "$(basename "$file" .py)" ;;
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
      module)
        shift 3
        cd engine/ardiacore-linux/tests && timeout 600 python3 -m unittest "$@" ;;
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

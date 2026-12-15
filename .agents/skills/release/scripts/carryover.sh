#!/usr/bin/env bash
set -euo pipefail
unset ARDIA_DATA_DIR ARDIA_INSTANCE ARDIA_TEST ARDIA_TRACE

usage="usage: carryover.sh <previous app> <new app> [--back | --gpui | --gpui-update]  (--gpui: the new app is the GPUI app, read by gpui-carryover.mjs, then the previous build reads it all back; --gpui-update: both are the GPUI app, the previous build makes the data, the new one reads and adds to it and the previous build reads it all back, each through gpui-update-carryover.mjs)"
old="${1:?$usage}"
new="${2:?$usage}"
back=0
gpui=0
gpui_update=0
case "${3:-}" in
  "") ;;
  --back) back=1 ;;
  --gpui) back=1 gpui=1 ;;
  --gpui-update) back=1 gpui_update=1 ;;
  *) echo "$usage" >&2; exit 64 ;;
esac
here="$(cd "$(dirname "$0")" && pwd)"
. "$here/lib/harness.sh"
if [ "$gpui_update" = 1 ]; then test_id="com.ardia.browser.gpuiupdatecarryover"; elif [ "$gpui" = 1 ]; then test_id="com.ardia.browser.gpuicarryover"; elif [ "$back" = 1 ]; then test_id="com.ardia.browser.rollback"; else test_id="com.ardia.browser.carryover"; fi
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/ac-carryover.XXXXXX")" && pwd -P)"
server=""
cleanup() {
  pkill -KILL -f "^$work/" 2>/dev/null || true
  [ -n "$server" ] && { kill "$server"; wait "$server"; } 2>/dev/null || true
  defaults delete "$test_id" >/dev/null 2>&1 || true
  rm -f "$HOME/Library/Preferences/$test_id.plist"
  ardia_ls_forget "$work"
  rm -rf "$work"
}
trap cleanup EXIT

copy() {
  ditto "$1" "$2"
  /usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier $test_id" "$2/Contents/Info.plist"
  /usr/libexec/PlistBuddy -c "Delete :SUFeedURL" "$2/Contents/Info.plist" 2>/dev/null || true
  /usr/libexec/PlistBuddy -c "Delete :SUEnableAutomaticChecks" "$2/Contents/Info.plist" 2>/dev/null || true
  /usr/libexec/PlistBuddy -c "Delete :SUAutomaticallyUpdate" "$2/Contents/Info.plist" 2>/dev/null || true
  /usr/libexec/PlistBuddy -c "Add :SUEnableAutomaticChecks bool false" "$2/Contents/Info.plist"
  /usr/libexec/PlistBuddy -c "Add :SUAutomaticallyUpdate bool false" "$2/Contents/Info.plist"
  codesign --force --deep --sign - "$2" 2>/dev/null
}
copy "$old" "$work/old/Ardia.app"
copy "$new" "$work/new/Ardia.app"
swiftc -O "$here/quit.swift" -o "$work/quit" 2>/dev/null
mkdir -p "$work/home" "$work/pages"
for page in page1 page2 page3 work; do
  printf '<!doctype html><title>Carryover %s</title><h1>%s</h1><form><input name="username" autocomplete="username"><input type="password" autocomplete="current-password"></form>\n' "$page" "$page" > "$work/pages/$page.html"
done
cp -R "$harness_root/packages/ardiacore/tests/fixtures/ext" "$work/extension"
serve_dir "$work/pages"
origin="http://127.0.0.1:$served_port"
export CARRYOVER_QUIT="$work/quit"
carryover() { timeout 480 node "$here/carryover.mjs" "$1" "$work/$2/Ardia.app" "$work/home" "$(free_port)" "$origin" "${@:3}"; }

crash_reports() {
  local reports
  reports="$(find ~/Library/Logs/DiagnosticReports -maxdepth 1 -newer "$work/start" -name '*.ips' -exec grep -l "$test_id" {} + 2>/dev/null || true)"
  if [ -z "$reports" ]; then echo "PASS  no crash report from either build"; else echo "FAIL  crash reports: $reports"; return 1; fi
}

if [ "$gpui_update" = 1 ]; then
  touch "$work/start"
  status=0
  gpui_step() { timeout 330 node "$here/gpui-update-carryover.mjs" "$1" "$work/$2/Ardia.app" "$work/home" "$(free_port)" "$origin" "$3" "$4"; }
  gpui_step create old - "$work/created.json" || status=1
  if [ -f "$work/created.json" ]; then
    gpui_step read new "$work/created.json" "$work/used.json" || status=1
  else
    echo "FAIL  the previous GPUI build left no data to carry over"
    status=1
  fi
  [ -f "$work/used.json" ] && { gpui_step back old "$work/used.json" "$work/back.json" || status=1; }
  crash_reports || status=1
  exit $status
fi

if [ "$back" = 0 ]; then
  carryover create old "$work/extension" "$work/created.json"
  carryover read new "$work/created.json" "$work/read.json"
  exit 0
fi

data="$work/home/Library/Application Support/$test_id"
state() {
  python3 - "$1" "$data" <<'PY'
import json, os, sys
who, data = sys.argv[1], sys.argv[2]
d = os.path.join(data, "Chromium")
ls = json.load(open(os.path.join(d, "Local State")))
last = open(os.path.join(d, "Last Version")).read().strip() if os.path.exists(os.path.join(d, "Last Version")) else "-"
print(f"      after {who}: Local State last_used {ls.get('profile', {}).get('last_used')}, profiles {sorted(ls.get('profile', {}).get('info_cache', {}))}, Last Version {last}")
for p in sorted(x for x in os.listdir(d) if x == "Default" or x.startswith("Profile ")):
    pr = json.load(open(os.path.join(d, p, "Preferences")))
    sessions = os.path.join(d, p, "Sessions")
    print(f"      {p}: exit_type {pr.get('profile', {}).get('exit_type')}, extensions.last_chrome_version "
          f"{pr.get('extensions', {}).get('last_chrome_version')}, Sessions {len(os.listdir(sessions)) if os.path.isdir(sessions) else 0} files")
print("      documents:", " ".join(sorted(f for f in os.listdir(data) if f.endswith(".json") and not f.startswith("dev-"))))
PY
}
touch "$work/start"
status=0
carryover create old "$work/extension" "$work/created.json"
state "the previous build"
if [ "$gpui" = 1 ]; then
  timeout 330 node "$here/gpui-carryover.mjs" "$work/new/Ardia.app" "$work/home" "$(free_port)" "$origin" "$work/created.json" "$work/read.json" "$work/used.json" || status=1
  [ -f "$work/used.json" ] || cp "$work/created.json" "$work/used.json"
else
  carryover read new "$work/created.json" "$work/read.json" > "$work/read.log" || { grep -v '^PASS' "$work/read.log"; status=1; }
  carryover use new - "$work/used.json" || status=1
fi
state "the new build"
carryover back old "$work/used.json" "$work/back.json" | sed 's/carried over:/kept going back:/' || status=1
state "the previous build again"
crash_reports || status=1
exit $status

#!/usr/bin/env bash
set -euo pipefail

usage="usage: token-smoke.sh <Ardia.app> <ardia command> [metro host:port]
Checks idle daemon CPU after ardia repl --close, then runs browse read, open, set viewport and cookies against a hidden
instance of <Ardia.app> over the real token connection (no DevTools port), with the given ardia command. A Debug
build needs its Metro as the third argument."
case "${1:-}" in -h | --help | "") echo "$usage"; [ -n "${1:-}" ] && exit 0 || exit 64 ;; esac
app="$(cd "$1" && pwd -P)"
cli="${2:?$usage}"
metro="${3:-}"
case "$app" in /Applications/*) echo "error: never an installed app" >&2; exit 1 ;; esac
root="$(cd "$(dirname "$0")/../.." && pwd -P)"
. "$root/scripts/lib/launchservices.sh"
work="$(cd "$(mktemp -d "${AC_SCRATCH_TMP:-/tmp}/ac-token.XXXXXX")" && pwd -P)"
data="$work/d"
mkdir -p "$data" "$work/bin"
export ARDIA_TELEMETRY=off
unset ARDIA_WS ARDIA_PORT ARDIA_CDP_URL AGENT_BROWSER_CDP BUN_GC_TIMER_INTERVAL
pid=""
server=""
cleanup() {
  [ -n "$pid" ] && "$cli" --data-dir "$data" browse --session smoke close >/dev/null 2>&1 || true
  [ -n "$pid" ] && { kill "$pid" 2>/dev/null; for _ in $(seq 1 50); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done; kill -KILL "$pid" 2>/dev/null; } || true
  [ -n "$server" ] && { kill "$server"; wait "$server"; } 2>/dev/null || true
  ardia_ls_forget "$app"
  rm -rf "$work"
}
trap cleanup EXIT

status=0
check() {
  if [ "$2" = 1 ]; then echo "PASS  $1"; else echo "FAIL  $1${3:+  ($3)}"; status=1; fi
}
field() {
  node -e 'let s = ""; process.stdin.on("data", (d) => (s += d)).on("end", () => { try { let v = JSON.parse(s); for (const k of process.argv[1].split(".")) v = v?.[k]; console.log(v ?? ""); } catch { console.log(""); } })' "$1"
}

(cd "$root" && node -e "import('./scripts/lib/instance.mjs').then(({ session }) => { const fs = require('fs'); fs.writeFileSync(process.argv[1] + '/session.json', JSON.stringify(session({ settings: { cliControl: true } }))); fs.writeFileSync(process.argv[1] + '/onboarding.json', JSON.stringify({ version: 1, completedAt: 1 })); })" "$data")
port="$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')"
mkdir -p "$work/pages"
printf '<!doctype html><title>Fixture Login</title><form><input name="user"><input name="password" type="password"><button>Sign in</button></form>\n' >"$work/pages/login.html"
python3 -m http.server "$port" --bind 127.0.0.1 --directory "$work/pages" >/dev/null 2>&1 &
server=$!
open -g -n --env ARDIA_BACKGROUND=1 --env "ARDIA_DATA_DIR=$data" --env "ARDIA_INSTANCE=cliBinDir=$work/bin${metro:+,jsLocation=$metro}" \
  --stdout "$data/app.out.log" --stderr "$data/app.out.log" "$app"
control="$data/Chromium/ArdiaControl.json"
for _ in $(seq 1 300); do [ -s "$control" ] && break; sleep 0.2; done
[ -s "$control" ] || { echo "FAIL  the ardia command's token server starts  (no $control after 60 s)"; exit 1; }
pid="$(field pid <"$control")"
browse() { "$cli" --data-dir "$data" browse --session smoke "$@" 2>&1 || true; }
page="http://127.0.0.1:$port/login.html"

ARDIA_SESSION=smoke "$cli" --data-dir "$data" repl --close -e '
  const p = await openTab("about:blank");
  await p.evaluate(() => { document.body.innerHTML = "<button>Test</button>".repeat(1000); });
  await snapshot(p, { interactive: true });
  await p.click("button:first-child");
  await closeTab(p);
'
if LC_ALL=C python3 -I - "$data/Browse" <<'PYTHON'
import json, pathlib, subprocess, sys

sessions = [json.loads(sock.with_suffix(".json").read_text()) for sock in pathlib.Path(sys.argv[1]).glob("*.sock")]
pids = [str(session["pid"]) for session in sessions if session["session"] == "smoke"]
if len(pids) != 1:
    sys.exit(f"Expected one smoke daemon, found {pids}")
pid = pids[0]
report = subprocess.check_output(["top", "-l", "4", "-s", "3", "-pid", pid, "-stats", "pid,cpu"], text=True, timeout=30)
samples = [float(row[1]) for row in map(str.split, report.splitlines()) if row and row[0] == pid]
if len(samples) != 4:
    sys.exit(f"Incomplete CPU samples for daemon {pid}: {samples}")
_, settling, *idle = samples
average = sum(idle) / len(idle)
print(f"Daemon {pid} used {settling}% CPU while settling and averaged {average:.2f}% while idle")
sys.exit(average >= 3)
PYTHON
then ok=1; else ok=0; fi
check "ardia-core averages under 3% CPU over six idle seconds after repl --close" "$ok"

read="$(browse read "$page" --json)"
[ "$(field success <<<"$read")" = true ] && [ "$(field data.pages.0.title <<<"$read")" = "Fixture Login" ] && ok=1 || ok=0
check "ardia browse read <url> reads a page over the token connection" $ok "$(head -c 300 <<<"$read")"
opened="$(browse open "$page" --json)"
[ "$(field success <<<"$opened")" = true ] && ok=1 || ok=0
check "ardia browse open <url> opens a tab over the token connection" $ok "$(head -c 300 <<<"$opened")"
again="$(browse read --json)"
[ "$(field success <<<"$again")" = true ] && ok=1 || ok=0
check "ardia browse read reads the session's tab" $ok "$(head -c 300 <<<"$again")"
shot="$work/shot.png"
browse screenshot "$shot" >/dev/null
[ "$(head -c 4 "$shot" 2>/dev/null | tail -c 3)" = PNG ] && ok=1 || ok=0
check "ardia browse screenshot pictures the session's background tab" $ok
viewport="$(browse set viewport 390 844 --json)"
sized="$(browse eval "innerWidth + 'x' + innerHeight" --json)"
if [ "$(field success <<<"$viewport")" = true ]; then
  [ "$(field data.result <<<"$sized")" = 390x844 ] && ok=1 || ok=0
  check "ardia browse set viewport sizes a tab it took off-screen" $ok "$(head -c 300 <<<"$sized")"
  browse set viewport reset >/dev/null
else
  [ "$(field code <<<"$viewport")" = viewport_needs_hidden_tab ] && [ "$(field data.result <<<"$sized")" != 390x844 ] && ok=1 || ok=0
  check "ardia browse set viewport is refused on a tab Ardia has shown" $ok "$(head -c 300 <<<"$viewport")"
fi
cookies="$(browse cookies --json)"
[ "$(field success <<<"$cookies")" = true ] && ok=1 || ok=0
check "ardia browse cookies reads cookies over the token connection, a full DevTools client" $ok "$(head -c 300 <<<"$cookies")"
exit $status

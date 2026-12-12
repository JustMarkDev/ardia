#!/usr/bin/env bash
# Quick nightly perf gate: a nightly candidate against the previous published nightly, five rows, two interleaved
# rounds of `native-bench --quick` under the perflab lock (about 12-15 minutes on mini).
#
#   scripts/benchmarks/desktop/quick-gate.sh <candidate: Ardia.app, .dmg or .zip> [options]
#     --previous <version>   the control nightly (default: the newest published nightly that isn't the candidate)
#     --control <app>        use this app as the control instead of downloading one
#     --out <dir>            work folder (default: $HOME/ardia-scratch/qg-<candidate version, -nightly. as n>); its
#                            deepest control socket path must fit macOS's 103-byte Unix socket limit
#     --port <n>             DevTools port for the instances (default 9387)
#
# Rows: launch → window shown with its content, tab switch → shown, idle wakeups/s at 1 tab (browser process),
# profile swipe → main-thread run-loop turn p99, new window → on screen. A row fails when the pooled ranges separate
# or the candidate is worse in both rounds by more than the control's own round-to-round spread (gate-verdict.mjs).
# Both copies are signed ad hoc (scratch launches use the mock keychain), so it runs over ssh with a locked keychain.
# INT, TERM or HUP (scripts/agent/locked passes them to this script alone) stops the running bench's whole process group
# (HUP reaches it as TERM, which native-bench quits its instances on), waits for it, stops the app instances under --out
# (bench-sweep.mjs) and exits 130, 143 or 129, so the perflab lock is never given back while a bench still runs.
# Exit: 0 pass, 1 a row fails, 2 a round is invalid, 10 no candidate or control, 12 prepare, 13 and 14 the rounds,
# 15 no verdict or it couldn't be saved, 64 usage or an --out too deep for the control socket, holding whitespace or one
# bench-sweep.mjs refuses to sweep (home, a shared temporary folder, or too shallow),
# 75 the perflab lock stayed busy (GATE_LOCK_WAIT seconds, default 1800).
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(git -C "$here" rev-parse --show-toplevel)"
usage() { sed -n '2,/^set /p' "$0" | sed '$d; s/^# \{0,1\}//'; exit "${1:-64}"; }
candidate="" previous="" control="" out="" port=9387
while [ $# -gt 0 ]; do
  case "$1" in
    -h | --help) usage 0 ;;
    --previous) previous="${2:?}"; shift 2 ;;
    --control) control="${2:?}"; shift 2 ;;
    --out) out="${2:?}"; shift 2 ;;
    --port) port="${2:?}"; shift 2 ;;
    -*) usage ;;
    *) [ -z "$candidate" ] || usage; candidate="$1"; shift ;;
  esac
done
[ -n "$candidate" ] || usage
if [ -z "${QUICK_GATE_LOCKED:-}" ]; then
  exec "$root/scripts/agent/locked" perflab --wait "${GATE_LOCK_WAIT:-1800}" -- python3 -I -c 'import os, signal, sys; signal.signal(signal.SIGINT, signal.SIG_DFL); signal.signal(signal.SIGPIPE, signal.SIG_DFL); os.execvp(sys.argv[1], sys.argv[1:])' env QUICK_GATE_LOCKED=1 "$0" "$candidate" \
    ${previous:+--previous "$previous"} ${control:+--control "$control"} ${out:+--out "$out"} --port "$port"
fi
info() {
  local value
  value="$(/usr/libexec/PlistBuddy -c "Print :$2" "$1/Contents/Info.plist" 2>/dev/null)" && printf '%s\n' "$value"
}
die() { echo "quick-gate: $*" >&2; exit "${code:-10}"; }
trap '"$root/scripts/agent/unregister-builds" >/dev/null 2>&1 || true' EXIT
unpack() {
  local from="$1" into="$2"
  rm -rf "$into" && mkdir -p "$into"
  case "$from" in
    *.app) ditto --noextattr --noqtn "$from" "$into/Ardia.app" ;;
    *.zip) ditto -x -k "$from" "$into" ;;
    *.dmg)
      local mount
      mount="$(mktemp -d /tmp/quick-gate-mount.XXXXXX)"
      hdiutil attach -nobrowse -readonly -mountpoint "$mount" "$from" >/dev/null || die "couldn't mount $from"
      ditto --noextattr --noqtn "$mount/Ardia.app" "$into/Ardia.app"
      hdiutil detach "$mount" >/dev/null 2>&1 || true
      rmdir "$mount" 2>/dev/null || true ;;
    *) die "the candidate is an .app, .dmg or .zip: $from" ;;
  esac
  local apps
  shopt -s nullglob
  apps=("$into"/*.app)
  shopt -u nullglob
  local app="${apps[0]:-}"
  [ -d "$app" ] || die "$from holds no app"
  xattr -cr "$app"
  echo "$app"
}
version=""
[[ "$candidate" == *.app ]] && [ -d "$candidate" ] && version="$(info "$candidate" CFBundleShortVersionString || true)"
work_name="${version:-$(basename "$candidate" | sed -E 's/\.(app|dmg|zip)$//; s/^[Aa][Rr][Dd][Ii][Aa]-//')}"
out="${out:-$HOME/ardia-scratch/qg-${work_name//-nightly./n}}"
refuse_spaced_out() {
  case "$out" in
    *[[:space:]]*) code=64 die "--out '$out' holds whitespace: bench-sweep.mjs finds a cancelled gate's app instances by the --out in their environment, which ps prints split on whitespace, so they would outlive a cancel; pass an --out without spaces" ;;
  esac
}
refuse_spaced_out
mkdir -p "$out"
out="$(cd "$out" && pwd -P)"
refuse_spaced_out
deepest_socket="$out/round2/candidate/data/launch-9/ArdiaControl.sock"
[ "$(printf %s "$deepest_socket" | LC_ALL=C wc -c)" -le 103 ] ||
  code=64 die "--out $out is too deep: $deepest_socket would pass macOS's 103-byte Unix socket path limit, so the bench could never reach the app; pass a shorter --out"
sweep_refusal="$(node --input-type=module -e 'const { pathToFileURL } = await import("node:url"); const { markerProblem } = await import(pathToFileURL(process.argv[2])); process.stdout.write(markerProblem(process.argv[1]) ?? "")' "$out" "$here/bench-sweep.mjs")" ||
  code=64 die "couldn't check --out $out against bench-sweep.mjs"
[ -z "$sweep_refusal" ] ||
  code=64 die "--out: $sweep_refusal, so bench-sweep.mjs would refuse to stop a cancelled gate's app instances there; pass a folder of the gate's own"
cand_app="$(unpack "$candidate" "$out/candidate")" || exit 10
version="$(info "$cand_app" CFBundleShortVersionString)"
if [ -n "$control" ]; then
  ctrl_app="$(unpack "$control" "$out/control")" || exit 10
else
  if [ -z "$previous" ]; then
    previous="$(curl -fsSL ${GH_TOKEN:+-H "Authorization: Bearer $GH_TOKEN"} "https://api.github.com/repos/ardia-browser/ardia/releases?per_page=40" |
      node -e 'let s="";process.stdin.on("data",d=>s+=d).on("end",()=>{const v=process.argv[1];const r=JSON.parse(s).filter(x=>!x.draft&&/-nightly\./.test(x.tag_name)&&x.tag_name.replace(/^v/,"")!==v&&x.assets.some(a=>a.name.endsWith(".dmg")));process.stdout.write(r.length?r[0].tag_name.replace(/^v/,""):"")})' "$version")" ||
      die "couldn't list the published nightlies"
    [ -n "$previous" ] || die "no published nightly other than $version to compare with"
  fi
  dmg="$out/Ardia-$previous.dmg"
  [ -s "$dmg" ] || curl -fsSL -o "$dmg" "https://github.com/ardia-browser/ardia/releases/download/v$previous/Ardia-$previous.dmg" ||
    die "couldn't download v$previous's DMG"
  ctrl_app="$(unpack "$dmg" "$out/control")" || exit 10
fi
control_version="$(info "$ctrl_app" CFBundleShortVersionString)"
echo "quick-gate: $version (candidate) against $control_version (control) in $out"
bench=(node "$here/native-bench.mjs" --port "$port" --quick --template-cache "$out/templates")
labels=(--label candidate --control-label control)
child="" launching="" pending_signal="" pending_code=""
# shellcheck disable=SC2329
stop_on() {
  local signal="$1" exit_code="$2" forward="$1"
  [ "$signal" != HUP ] || forward=TERM
  trap '' INT TERM HUP
  if [ -n "$child" ]; then
    for _ in $(seq 1 50); do
      [ "$(ps -o pgid= -p "$child" 2>/dev/null | tr -d ' ')" = "$child" ] && break
      kill -0 "$child" 2>/dev/null || break
      sleep 0.1
    done
    kill -"$forward" -- -"$child" 2>/dev/null || kill -"$forward" "$child" 2>/dev/null || true
    for _ in $(seq 1 150); do
      kill -0 -- -"$child" 2>/dev/null || kill -0 "$child" 2>/dev/null || break
      sleep 0.2
    done
    kill -KILL -- -"$child" 2>/dev/null || kill -KILL "$child" 2>/dev/null || true
    wait "$child" 2>/dev/null || true
  fi
  if node "$here/bench-sweep.mjs" stop --under "$out" >&2; then
    echo "quick-gate: stopped by SIG$signal; the bench and its app instances are gone" >&2
  else
    echo "quick-gate: stopped by SIG$signal; couldn't confirm all app instances under $out exited" >&2
  fi
  exit "$exit_code"
}
# shellcheck disable=SC2329
on_signal() {
  if [ -n "$launching" ]; then
    pending_signal="$1" pending_code="$2"
    return
  fi
  stop_on "$1" "$2"
}
trap 'on_signal INT 130' INT
trap 'on_signal TERM 143' TERM
trap 'on_signal HUP 129' HUP
in_own_group() {
  local log="$1" rc=0
  shift
  launching=1
  python3 -I -c 'import os, signal, sys; signal.signal(signal.SIGPIPE, signal.SIG_DFL); os.setsid(); os.execvp(sys.argv[1], sys.argv[1:])' "$@" > "$log" 2>&1 &
  child=$!
  launching=""
  [ -z "$pending_signal" ] || stop_on "$pending_signal" "$pending_code"
  wait "$child" || rc=$?
  child=""
  return "$rc"
}
code=12
in_own_group "$out/prep.log" "${bench[@]}" --adhoc --only prepare --app "$cand_app" --control "$ctrl_app" "${labels[@]}" --out "$out/prep" ||
  die "the prepare failed ($out/prep.log)"
rounds=()
for r in 1 2; do
  dir="$out/round$r"
  rm -rf "$dir"
  if ! in_own_group "$dir.log" caffeinate -d -i "${bench[@]}" --prepared --app "$out/prep/candidate/app/Ardia.app" \
    --control "$out/prep/control/app/Ardia.app" "${labels[@]}" --out "$dir"; then
    code=$((12 + r)) die "round $r failed ($dir.log)"
  fi
  echo "quick-gate: round $r done"
  rounds+=("$dir")
done
verdict="$(node "$here/gate-verdict.mjs" --quick --control control --candidate candidate --json "$out/verdict.json" "${rounds[@]}")"
status=$?
printf '%s\n' "$verdict"
grep -q '^gate: ' <<<"$verdict" || code=15 die "gate-verdict.mjs printed no verdict (exit $status)"
rm -f "$out/verdict.md"
printf '%s\n' "$verdict" > "$out/verdict.md" || code=15 die "couldn't save the verdict to $out/verdict.md"
exit "$status"

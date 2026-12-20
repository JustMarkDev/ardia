#!/usr/bin/env bash
# Step 5 (Windows): compile out/Release_GN_win_$WIN_CPU (WIN_CPU x64 or arm64, default x64). TARGETS defaults to
# base_unittests (proves the toolchain), then chrome. JOBS sets siso's local jobs, compiles and links alike (default 8).
# Blink's bindings generators run first, at BINDINGS_JOBS (default 3): each runs a worker per core, and on a 24 GB
# machine siso's default ran nine at once and swapped the machine. KEEP_GOING is -k (0: keep going past failures).
# On Linux it first mounts the toolchain's case-insensitive view when it is missing (toolchain-mount.sh).
# Usage: scripts/windows/engine/05-build.sh --apply | --help (under the chromium lock)
set -euo pipefail
source "$(dirname "$0")/build-env.sh"
source "$AC_MAC_BUILD_DIR/step-guard.sh" "$@"
CHROMIUM_SRC="$CB/chromium_git/chromium/src" "$AC_MAC_BUILD_DIR/game-resource.sh" --apply
cd "$CB/chromium_git/chromium/src"
"$AC_REPO/scripts/windows/engine/toolchain-mount.sh" "$PWD"
TARGETS="${TARGETS:-base_unittests}"
out_dir="out/$GN_OUT_CONFIGS"
set -f
set -- $TARGETS
set +f
[[ $# -gt 0 ]] || { echo "05-build.sh: TARGETS is empty" >&2; exit 64; }
builds_chrome=0
for _target in "$@"; do
  case "$_target" in
    -*)
      echo "05-build.sh: TARGETS must name build targets, not options: $_target" >&2
      exit 64
      ;;
    chrome | chrome:chrome | //chrome:chrome) builds_chrome=1 ;;
  esac
done
if [[ "$builds_chrome" -eq 0 ]]; then
  exec autoninja -j "${JOBS:-8}" -k "${KEEP_GOING:-0}" -C "$out_dir" "$@"
fi
for path in "$out_dir" "$out_dir/.ardia-chrome-built.json"; do
  if [[ -L "$path" ]] || { [[ -f "$path" ]] && [[ "$(stat -c %h "$path" 2>/dev/null || stat -f %l "$path")" -gt 1 ]]; }; then
    echo "05-build.sh: $path is a link: refusing to write through it" >&2
    exit 64
  fi
done
rm -f "$out_dir/.ardia-chrome-built.json"
active_pid=""
interrupted=0
interrupted_sig=""
on_signal() {
  interrupted=$1
  interrupted_sig=$2
  if [[ -n "$active_pid" ]]; then
    kill "-$2" "$active_pid" 2>/dev/null || true
  fi
}
run_step() {
  if [[ "$interrupted" -ne 0 ]]; then
    rm -f "$out_dir/.ardia-chrome-built.json"
    exit "$interrupted"
  fi
  "$@" &
  active_pid=$!
  if [[ "$interrupted" -ne 0 ]]; then
    kill "-$interrupted_sig" "$active_pid" 2>/dev/null || true
  fi
  local rc=0
  while true; do
    wait "$active_pid" && { rc=0; break; } || rc=$?
    if [[ "$interrupted" -eq 0 ]] || ! kill -0 "$active_pid" 2>/dev/null; then
      break
    fi
  done
  active_pid=""
  if [[ "$interrupted" -ne 0 ]]; then
    rm -f "$out_dir/.ardia-chrome-built.json"
    exit "$interrupted"
  fi
  [[ "$rc" -eq 0 ]] || exit "$rc"
}
trap 'on_signal 130 INT' INT
trap 'on_signal 143 TERM' TERM
trap 'on_signal 129 HUP' HUP
run_step autoninja -j "${BINDINGS_JOBS:-3}" -k "${KEEP_GOING:-0}" -C "$out_dir" \
  phony/third_party/blink/renderer/bindings/generate_bindings_all
run_step autoninja -j "${JOBS:-8}" -k "${KEEP_GOING:-0}" -C "$out_dir" "$@"
run_step python3 "$AC_WIN_BUILD_DIR/package_win.py" --write-build-stamp --src "$PWD" --out "$out_dir" --cpu "$WIN_CPU"

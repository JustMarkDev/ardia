#!/usr/bin/env bash
set -uo pipefail
usage='usage: scripts/linux/quit-hang-report.sh [PATTERN]

Prints every process whose command line matches PATTERN (an extended regular
expression, default: the Flatpak app, zypak, bwrap and Ardia'"'"'s own binaries)
with its parent, state and age, then each of its threads with the thread name
Chromium gave it, its state and the kernel function it waits in (wchan). The
install tests run it when Ardia is still running after a quit, so a hang names
the process and the thread that kept it alive instead of only "still running".
PROC_ROOT (default /proc) reads another proc tree, which the tests use.'

case "${1:-}" in
  -h|--help) echo "$usage"; exit 0 ;;
esac
pattern=${1:-'dev\.ardia\.Ardia|zypak|bwrap|/app/lib/ardia/|/app/bin/ardia'}
proc=${PROC_ROOT:-/proc}
self=$$

field() {
  local stat=$1 index=$2
  local rest=${stat##*) }
  local fields
  read -r -a fields <<<"$rest"
  echo "${fields[$((index - 3))]:-?}"
}

found=0
for dir in "$proc"/[0-9]*; do
  pid=${dir##*/}
  [ "$pid" != "$self" ] || continue
  args=$(tr '\0' ' ' <"$dir/cmdline" 2>/dev/null)
  [ -n "$args" ] || continue
  grep -Eq -- "$pattern" <<<"$args" || continue
  case "$args" in *quit-hang-report.sh*) continue ;; esac
  stat=$(cat "$dir/stat" 2>/dev/null) || continue
  found=$((found + 1))
  echo "process $pid parent $(field "$stat" 4) state $(field "$stat" 3) threads $(find "$dir/task" -mindepth 1 -maxdepth 1 2>/dev/null | wc -l | tr -d ' '): ${args:0:300}"
  for task in "$dir"/task/[0-9]*; do
    [ -d "$task" ] || continue
    tid=${task##*/}
    name=$(cat "$task/comm" 2>/dev/null || echo "?")
    tstat=$(cat "$task/stat" 2>/dev/null || echo "($name) ?")
    wchan=$(cat "$task/wchan" 2>/dev/null || true)
    echo "  thread $tid $name state $(field "$tstat" 3) waits in ${wchan:-?}"
  done
done
[ "$found" -gt 0 ] || echo "no process matches $pattern"

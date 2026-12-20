#!/usr/bin/env bash
set -euo pipefail

root=${2:?missing sticky disk root}
case "$1" in
  prepare)
    if [ "$3" = success ]; then
      scratch=$(mktemp -d "$RUNNER_TEMP/gpui-overlay.XXXXXX")
      mkdir -p "$scratch/upper" "$scratch/work" "$root"
      if sudo mount -t overlay gpui-disposable -o "lowerdir=$root,upperdir=$scratch/upper,workdir=$scratch/work" "$root"; then
        echo "Redirecting sticky disk writes to $scratch"
      else
        echo "::warning::OverlayFS unavailable, using the disposable sticky disk directly"
        printf '%s\n' CARGO_INCREMENTAL=0 APP_INCREMENTAL=0 >> "$GITHUB_ENV"
      fi
    elif mountpoint -q "$root" && (( $(df -B1 --output=used "$root" | tail -1) > 60 * 1024 ** 3 )); then
      python3 -I scripts/ci/gpui-tests.py prune-sticky "$root"
    fi
    ;;
  start-discard)
    mkdir "$RUNNER_TEMP/gpui-discard"
    nohup bash "$0" discard-worker "$root" >"$RUNNER_TEMP/gpui-discard/log" 2>&1 </dev/null &
    ;;
  discard-worker)
    rc=0
    bash "$0" unmount "$root" || rc=$?
    echo "$rc" > "$RUNNER_TEMP/gpui-discard/result"
    mv "$RUNNER_TEMP/gpui-discard/result" "$RUNNER_TEMP/gpui-discard/status"
    ;;
  discard|unmount)
    if [[ "$1" == discard && -d "$RUNNER_TEMP/gpui-discard" ]]; then
      status="$RUNNER_TEMP/gpui-discard/status"
      until [[ -f "$status" || $SECONDS -ge 120 ]]; do sleep 0.1; done
      cat "$RUNNER_TEMP/gpui-discard/log"
      [[ -f "$status" ]] || { echo "::error::Sticky disk unmount timed out"; exit 1; }
      exit "$(<"$status")"
    fi
    if findmnt -rn -M "$root" -t overlay -S gpui-disposable; then
      sudo umount -- "$root"
    fi
    ;;
  *) exit 2 ;;
esac

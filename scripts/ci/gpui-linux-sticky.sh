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
  discard)
    if findmnt -rn -M "$root" -t overlay -S gpui-disposable; then
      sudo umount -- "$root"
    fi
    ;;
  *) exit 2 ;;
esac

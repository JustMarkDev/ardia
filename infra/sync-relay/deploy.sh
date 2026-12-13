#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
app="$here/../../apps/sync-relay"
step="${1:-all}"
. "$here/../lib.sh"

case "$step" in
  all | build | deploy) ;;
  *) echo "usage: infra/sync-relay/deploy.sh [build|deploy]" >&2; exit 64 ;;
esac

if [ "$step" != deploy ]; then
  (cd "$app" && cargo test)
  node --no-warnings --test "$here/test/"*.test.mjs
  rsync -a --delete --exclude target --exclude tests "$app/" "$here/app/"
fi
if [ "$step" != build ]; then
  cd "$here"
  hexclave_deploy
fi

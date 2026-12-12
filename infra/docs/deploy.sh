#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
app="$here/../../apps/docs"
step="${1:-all}"
. "$here/../lib.sh"

case "$step" in
  all | build | deploy) ;;
  *) echo "usage: infra/docs/deploy.sh [build|deploy]" >&2; exit 64 ;;
esac

if [ "$step" != deploy ]; then
  node --test "$app/scripts/prepare-subpath.test.mjs"
  rsync -a --delete --exclude node_modules --exclude nextjs-app --exclude .next --exclude .env --exclude '.env.*' "$app/" "$here/app/"
fi
if [ "$step" != build ]; then
  cd "$here"
  hexclave_deploy
fi

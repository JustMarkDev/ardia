#!/usr/bin/env bash
set -euo pipefail
dev_dir="${DEVELOPER_DIR:-$(xcode-select -p 2>/dev/null || true)}"
version_plist="${dev_dir:+$(dirname "$dev_dir")/version.plist}"
build=""
if [[ -n "$version_plist" && -r "$version_plist" ]]; then
  build=$(plutil -extract ProductBuildVersion raw "$version_plist" 2>/dev/null || true)
fi
if [[ ! "$build" =~ ^[0-9A-Za-z]+$ ]]; then
  build=$(xcodebuild -version | awk '/Build version/ { print $3 }')
fi
[[ "$build" =~ ^[0-9A-Za-z]+$ ]] || {
  printf "::error::couldn't read Xcode's build version (got '%s'), which keys the build cache\n" "$build" >&2
  exit 1
}
printf 'build=%s\n' "$build" >> "$GITHUB_OUTPUT"

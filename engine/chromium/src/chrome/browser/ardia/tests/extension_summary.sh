#!/bin/bash
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../../../../../../.." && pwd)"
source "$repo/scripts/lib/launchservices.sh"
framework="${1:?pass the built Chromium Framework.framework directory}"
test -x "$framework/Chromium Framework"
scratch="$(mktemp -d "$HOME/ex9477-XXXXXX")"
app="$scratch/Ardia.app"
trap 'ardia_ls_forget "$app"; rm -rf "$scratch"' EXIT
mkdir -p "$app/Contents/MacOS" "$app/Contents/Frameworks"
ditto "$framework" "$app/Contents/Frameworks/Chromium Framework.framework"
cp /Applications/Ardia.app/Contents/Info.plist "$app/Contents/"
clang -fobjc-arc -framework AppKit \
  -I "$repo/engine/ardiacore/src/ardia/core/public" -I "$here/../public" \
  "$here/extension_summary.m" -o "$app/Contents/MacOS/Ardia"
codesign --force --deep --sign - "$app"
python3 - "$scratch" "${2:-3000}" <<'PY'
import json
import pathlib
import sys

for index in range(4):
    folder = pathlib.Path(sys.argv[1]) / f"ext{index}"
    folder.mkdir()
    hosts = int(sys.argv[2]) if not index else 1
    manifest = {
        "name": f"Fixture {index}", "manifest_version": 3, "version": "1.0",
        "action": {"default_title": "Host fixture"}, "permissions": ["sidePanel"],
        "host_permissions": [f"https://host{n}.example.test/*" for n in range(hosts)],
        "side_panel": {"default_path": "pane.html"}, "options_page": "pane.html",
    }
    (folder / "manifest.json").write_text(json.dumps(manifest))
    (folder / "pane.html").write_text("<title>Test</title>")
PY
ARDIA_BACKGROUND=1 ARDIA_DATA_DIR="$scratch" "$app/Contents/MacOS/Ardia" \
  --user-data-dir="$scratch/Chromium" --profile-directory=Default --ardia-background \
  --disable-sync --disable-background-networking --disable-features=MediaRouter \
  --use-mock-keychain --no-first-run --no-default-browser-check --mute-audio

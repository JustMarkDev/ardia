#!/usr/bin/env bash
set -euo pipefail

root="$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
pin="$root/packages/ardiacore/scripts/ubo.sh"
gpui_pin="$root/crates/ardia-app/resources/ubo.sh"
repo="$(sed -n 's/^UBO_REPO="\(.*\)"$/\1/p' "$pin")"
repo="${repo:-imputnet/uBlock}"
current="$(sed -n 's/^UBO_VERSION="\(.*\)"$/\1/p' "$pin")"
gpui_current="$(sed -n 's/^UBO_VERSION="\(.*\)"$/\1/p' "$gpui_pin")"
[ -n "$current" ] || { echo "error: no UBO_VERSION in $pin" >&2; exit 1; }
[ -n "$gpui_current" ] || { echo "error: no UBO_VERSION in $gpui_pin" >&2; exit 1; }

releases="$(curl -fsSL --retry 3 -H "Accept: application/vnd.github+json" "https://api.github.com/repos/$repo/releases?per_page=30")"
read -r latest url digest asset_id < <(python3 -I -c '
import json, re, sys
key = lambda v: tuple(int(p) for p in re.split(r"[.-]", v))
stable = [r for r in json.load(sys.stdin) if not r.get("prerelease") and not r.get("draft") and re.fullmatch(r"\d+(?:[.-]\d+)*", r["tag_name"])]
if not stable:
    sys.exit("error: no stable release found")
r = max(stable, key=lambda r: key(r["tag_name"]))
zips = [a for a in r["assets"] if a["name"] == "uBlock0_%s.chromium.zip" % r["tag_name"]]
if len(zips) != 1:
    sys.exit("error: the newest release %s has no single chromium zip" % r["tag_name"])
a = zips[0]
digest = (a.get("digest") or "").removeprefix("sha256:")
print(r["tag_name"], a["browser_download_url"], digest or "-", a["id"])
' <<< "$releases")

if [ "$latest" = "$current" ] && [ "$latest" = "$gpui_current" ]; then
  echo "uBO $current is the latest release"
  "$root/packages/ardiacore/scripts/ubo.sh"
  exit 0
fi
if ! python3 -I -c '
import re, sys
key = lambda v: tuple(int(p) for p in re.split(r"[.-]", v))
sys.exit(0 if key(sys.argv[3]) >= key(sys.argv[1]) and key(sys.argv[3]) >= key(sys.argv[2]) else 1)
' "$current" "$gpui_current" "$latest"; then
  echo "error: the latest release ($latest) is older than the pinned $current" >&2
  exit 1
fi
if [ "${1:-}" = "--check" ]; then
  echo "uBO $latest is out (bundled: $current)"
  exit 1
fi
[ "$digest" != "-" ] || { echo "error: GitHub gives no digest for $url; not updating" >&2; exit 1; }

ubo="$root/packages/ardiacore/vendor/ubo"
zip="$ubo/uBlock0_$latest.chromium.zip"
mkdir -p "$ubo"
echo "Downloading $url"
if ! status="$(curl -fL --retry 3 -o "$zip.part" -w '%{http_code}' "$url")"; then
  [ "$status" = 403 ] || exit 1
  curl -fL --retry 3 -o "$zip.part" -H 'Accept: application/octet-stream' "https://api.github.com/repos/$repo/releases/assets/$asset_id"
fi
sha="$(shasum -a 256 "$zip.part" | cut -d' ' -f1)"
[ "$sha" = "$digest" ] || { rm -f "$zip.part"; echo "error: $url has SHA-256 $sha, GitHub says $digest" >&2; exit 1; }
unzip -p "$zip.part" uBlock0.chromium/manifest.json | python3 -I -c '
import json, sys
m = json.load(sys.stdin)
want = sys.argv[1].split("-", 1)[0]
problems = []
if m.get("version") != want: problems.append("version %r, not %r" % (m.get("version"), want))
if m.get("manifest_version") != 2: problems.append("not MV2")
if "webRequestBlocking" not in m.get("permissions", []): problems.append("no webRequestBlocking")
if problems: sys.exit("error: manifest.json: " + "; ".join(problems))
' "$latest"
mv "$zip.part" "$zip"

old_pin="$(cat "$pin")"
old_gpui_pin="$(cat "$gpui_pin")"
restore_pin() {
  printf '%s\n' "$old_pin" > "$pin"
  printf '%s\n' "$old_gpui_pin" > "$gpui_pin"
  echo "error: uBO $latest didn't install; the pin stays at $current" >&2
  exit 1
}
sed -i '' "s/^UBO_VERSION=\".*\"$/UBO_VERSION=\"$latest\"/; s/^UBO_ASSET_ID=\".*\"$/UBO_ASSET_ID=\"$asset_id\"/; s/^UBO_SHA256=\".*\"$/UBO_SHA256=\"$sha\"/" "$pin" "$gpui_pin" || restore_pin
"$root/packages/ardiacore/scripts/ubo.sh" || restore_pin
[ "$(sed 's/-[^-]*$//' "$ubo/.version")" = "$latest" ] || restore_pin
echo "uBO $current -> $latest (sha256 $sha)"
echo "Commit it: git add packages/ardiacore/scripts/ubo.sh crates/ardia-app/resources/ubo.sh && git commit -m \"Content blocker: uBlock Origin $latest\""

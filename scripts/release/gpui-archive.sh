#!/usr/bin/env bash
set -euo pipefail

usage="usage: GPUI_TREE=<port checkout> scripts/release/gpui-archive.sh <dist> <framework> <cargo target dir> <version> <build number> <channel> <min macOS>
  Builds the GPUI app (crates/ardia-app) with the port's scripts/build-gpui-macos.sh and lays it out as
  <dist>/Ardia.xcarchive, the archive the React Native build makes: Ardia.app as com.ardia.browser with the
  executable Ardia, the release version and build number, Sparkle.framework and the update keys, and
  dSYMs/Ardia.app.dSYM. The sign phase (export-sign.sh, verify.sh) takes it unchanged.
  GPUI_TREE defaults to this checkout; GPUI_SKIP_BUILD=1 packages the binaries already in the target dir;
  SPARKLE_TARBALL names a local copy of the pinned Sparkle tarball instead of downloading it.
  ARDIA_ARCH=x86_64 builds the Intel app (--target x86_64-apple-darwin, the mac-x64 engine) whose SUFeedURL is
  appcast-x86_64.xml beside the release's appcast.xml; arm64, the default, is the Apple Silicon app. Every
  binary it bundles must have the build's slice."
dist="${1:?$usage}"
framework="${2:?$usage}"
target="${3:?$usage}"
version="${4:?$usage}"
build="${5:?$usage}"
channel="${6:?$usage}"
min_macos="${7:?$usage}"
. "$(dirname "$0")/lib.sh"
arch="$(mac_arch)" || exit 1
rust_target="$(mac_rust_target "$arch")"
release_dir="$target${rust_target:+/$rust_target}/release"

sparkle_version=2.9.6
sparkle_sha=52bf9e88cdd972fc0c81501377a880e90d47031bd8ca5462488f843e2609e192
gpui="$(cd "${GPUI_TREE:-$root}" && pwd -P)"
release_plist="$root/crates/ardia-app/resources/release/Info.plist"
release_entitlements="$root/crates/ardia-app/resources/release/Ardia.entitlements"
port_entitlements="$gpui/crates/ardia-app/resources/Ardia.entitlements"
archive="$dist/Ardia.xcarchive"
app="$archive/Products/Applications/Ardia.app"
work="$(mktemp -d "${TMPDIR:-/tmp}/ac-gpui-archive.XXXXXX")"
trap 'rm -rf "$work"' EXIT

[ -x "$gpui/scripts/build-gpui-macos.sh" ] && [ -f "$gpui/crates/ardia-app/Cargo.toml" ] \
  || die "$gpui holds no GPUI port (crates/ardia-app, scripts/build-gpui-macos.sh): set GPUI_TREE"
[[ "$target" == /* ]] || target="$PWD/$target"

echo "==> GPUI port"
port_commit="$(git -C "$gpui" rev-parse HEAD 2>/dev/null || echo unknown)"
port_dirty="$(git -C "$gpui" status --porcelain -- version.env crates Cargo.toml Cargo.lock engine third_party 2>/dev/null | awk 'NR <= 5' || true)"
echo "port $gpui at $port_commit${port_dirty:+ + uncommitted changes}"
if [ -n "$port_dirty" ] && [ "${GPUI_ALLOW_DIRTY:-0}" != 1 ]; then
  echo "$port_dirty" >&2
  die "the GPUI port has uncommitted changes (above): a release builds a commit (GPUI_ALLOW_DIRTY=1 for a local candidate)"
fi
cmp -s "$gpui/apps/browser/official-plugins.json" "$root/apps/browser/official-plugins.json" \
  || die "the port's apps/browser/official-plugins.json (compiled into the GPUI app) isn't this release's pin"
python3 -I - "$port_entitlements" "$release_entitlements" <<'PY' || die "the port's entitlements ask for something the release doesn't sign with (above)"
import plistlib, sys
port, *release = (plistlib.load(open(path, "rb")) for path in sys.argv[1:])
granted = {key for doc in release for key in doc}
missing = sorted(set(port) - granted)
if missing:
    sys.exit("error: the release isn't signed with these (crates/ardia-app/resources/release/Ardia.entitlements), so the GPUI app can't ask for them: " + ", ".join(missing))
PY

if [ "${ARDIA_WAIT_FOR_METAL:-}" = 1 ]; then
  . "$root/.github/release/mac-setup.sh"
  wait_bg metal
fi
echo "==> Build the GPUI app (release)"
build_args=(--release --brand release --framework "$framework" --out "$work/out")
[ "$arch" = arm64 ] || build_args+=(--arch "$arch")
[ "${GPUI_SKIP_BUILD:-0}" = 1 ] && build_args+=(--skip-build)
(cd "$gpui" && ARDIA_RELEASE_VERSION="$version" CARGO_TARGET_DIR="$target" CARGO_PROFILE_RELEASE_DEBUG=line-tables-only \
  CARGO_PROFILE_RELEASE_SPLIT_DEBUGINFO=packed "$gpui/scripts/build-gpui-macos.sh" "${build_args[@]}") > "$dist/gpui-build.log" 2>&1 \
  || { grep -E -A12 "^(error|warning: unused)" "$dist/gpui-build.log" | awk 'NR <= 80' >&2; tail -15 "$dist/gpui-build.log" >&2; die "the GPUI app didn't build ($dist/gpui-build.log)"; }
built="$work/out/Ardia.app"
[ -x "$built/Contents/MacOS/ardia" ] || die "build-gpui-macos.sh made no Contents/MacOS/ardia"
missing_resource() {
  grep -E "^(curl: |error: |build-gpui-macos: warning: )" "$dist/gpui-build.log" | awk 'NR <= 20' >&2 || true
  die "$1 ($dist/gpui-build.log)"
}
[ -f "$built/Contents/Resources/Extensions/ublock/manifest.json" ] || missing_resource "the GPUI app has no uBlock Origin (no network for ubo.sh?)"
[ -f "$built/Contents/Resources/ContentRules/rulesets.json" ] || missing_resource "the GPUI app has no WebKit content rules"
[ -d "$built/Contents/Resources/HSTS" ] || missing_resource "the GPUI app has no HSTS preload list"
[ -L "$built/Contents/Frameworks/Chromium Framework.framework" ] && die "the engine is linked, not bundled"
[ -x "$built/Contents/Frameworks/Chromium Framework.framework/Chromium Framework" ] || die "the GPUI app has no Chromium Framework"
for binary in "$built/Contents/MacOS/ardia" "$built/Contents/Frameworks/Chromium Framework.framework/Chromium Framework"; do
  slices="$(lipo -archs "$binary" 2>/dev/null || true)"
  [[ " $slices " == *" $arch "* ]] || die "${binary#"$built/"} is ${slices:-not Mach-O}, with no $arch slice for the $arch app"
done

clone_tree() {
  local src="$1" dst="$2"
  rm -rf "$dst"
  cp -cpRH "$src" "$dst" 2>/dev/null || { rm -rf "$dst"; ditto "$src" "$dst"; }
}

echo "==> Lay it out as the release archive"
rm -rf "$archive"
mkdir -p "$(dirname "$app")" "$archive/dSYMs"
clone_tree "$built" "$app"
mv "$app/Contents/MacOS/ardia" "$app/Contents/MacOS/Ardia"
rm -rf "$app/Contents/_CodeSignature"

echo "==> Info.plist"
plist="$app/Contents/Info.plist"
feed_suffix="$(mac_arch_suffix "$arch")"
python3 -I - "$release_plist" "$plist" "$version" "$build" "$min_macos" "$channel" "$port_commit" "$feed_suffix" \
  SUFeedURL SUPublicEDKey SUEnableAutomaticChecks SUAutomaticallyUpdate \
  SUScheduledCheckInterval ACReleaseNotesURL ACFeedbackURL ACFeedbackEmail ACVideoTourURL \
  NSCalendarsFullAccessUsageDescription CFBundleLocalizations <<'PY' || die "the update and app keys didn't carry over from crates/ardia-app/resources/release/Info.plist (above)"
import plistlib, sys
source_path, target_path, version, build, min_macos, channel, port_commit, feed_suffix, *keys = sys.argv[1:]
source = plistlib.load(open(source_path, "rb"))
target = plistlib.load(open(target_path, "rb"))
target.update({
    "CFBundleIdentifier": "com.ardia.browser",
    "CFBundleExecutable": "Ardia",
    "CFBundleName": "Ardia",
    "CFBundleDisplayName": "Ardia",
    "CFBundleShortVersionString": version,
    "CFBundleVersion": build,
    "LSMinimumSystemVersion": min_macos,
    "ACUpdateChannel": channel,
    "ArdiaMacApp": "gpui",
    "ArdiaGpuiCommit": port_commit,
})
for key in keys:
    if key not in source:
        sys.exit(f"error: the release Info.plist has no {key}")
    if "$(" in repr(source[key]):
        sys.exit(f"error: {key} in the release Info.plist is a build setting ({source[key]!r})")
    target[key] = source[key]
if feed_suffix:
    feed_url = target["SUFeedURL"]
    if feed_url.endswith(".xml"):
        target["SUFeedURL"] = feed_url[:-4] + feed_suffix + ".xml"
with open(target_path, "wb") as handle:
    plistlib.dump(target, handle)
PY
plutil -lint -s "$plist" || die "the GPUI app's Info.plist doesn't read"

echo "==> Symbols"
dsym_src="$release_dir/ardia.dSYM"
if [ ! -d "$dsym_src" ]; then
  dsymutil "$release_dir/ardia" -o "$work/ardia.dSYM" > "$dist/dsymutil.log" 2>&1 || die "no ardia.dSYM and dsymutil failed ($dist/dsymutil.log)"
  dsym_src="$work/ardia.dSYM"
fi
dsym="$archive/dSYMs/Ardia.app.dSYM"
clone_tree "$dsym_src" "$dsym"
mv "$dsym/Contents/Resources/DWARF/ardia" "$dsym/Contents/Resources/DWARF/Ardia"
plutil -replace CFBundleIdentifier -string com.apple.xcode.dsym.com.ardia.browser "$dsym/Contents/Info.plist" 2>/dev/null || true
{
  echo "mac app gpui"
  echo "gpui port $port_commit${port_dirty:+ + uncommitted changes}"
  echo "sparkle $sparkle_version"
  [ "$arch" = arm64 ] || echo "arch $arch"
} >> "$dist/provenance.txt"
if [ "${ARDIA_DEFER_SIGNING:-0}" != 1 ]; then
  echo "==> Sparkle $sparkle_version"
  tarball="${SPARKLE_TARBALL:-$work/Sparkle-$sparkle_version.tar.xz}"
  if [ -z "${SPARKLE_TARBALL:-}" ]; then
    curl -fsSL --retry 3 -o "$tarball" "https://github.com/sparkle-project/Sparkle/releases/download/$sparkle_version/Sparkle-$sparkle_version.tar.xz" \
      || die "couldn't download Sparkle $sparkle_version"
  fi
  [ "$(shasum -a 256 "$tarball" | awk '{ print $1 }')" = "$sparkle_sha" ] || die "$(basename "$tarball") doesn't match its pinned SHA-256"
  mkdir -p "$work/sparkle"
  tar -xJf "$tarball" -C "$work/sparkle" Sparkle.framework
  [ -f "$work/sparkle/Sparkle.framework/Versions/B/Sparkle" ] || die "the Sparkle tarball holds no Sparkle.framework"
  "$root/scripts/release/finish-archive.sh" "$archive" "$work/sparkle"
fi
echo "archived $app (GPUI, com.ardia.browser $version build $build, $channel${rust_target:+, $arch})"

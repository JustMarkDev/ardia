#!/usr/bin/env bash
set -euo pipefail

usage="usage: [ARDIA_ARCH=arm64|x86_64] scripts/release/launch-check.sh <exported Ardia.app>  (an x86_64 app on an Apple Silicon Mac runs under Rosetta 2; without Rosetta the check is skipped once the executable is shown to have the x86_64 slice)"
app="${1:?$usage}"
. "$(dirname "$0")/lib.sh"
arch="$(mac_arch)" || exit 1

echo "==> Launch check"
node "$root/scripts/release/gpui-premain-dylibs.mjs" "$app" || die "the app's executable loads a library from outside the OS before main(), which stalls a cold launch (scripts/release/gpui-premain-dylibs.mjs)"
host_arch="${LAUNCH_CHECK_HOST_ARCH:-$(uname -m)}"
features_timeout=90
launch_timeout=60
if [ "$arch" = x86_64 ] && [ "$host_arch" != x86_64 ]; then
  executable="$app/Contents/MacOS/$(plutil -extract CFBundleExecutable raw "$app/Contents/Info.plist" 2>/dev/null || echo Ardia)"
  slices="$(lipo -archs "$executable" 2>/dev/null || true)"
  [[ " $slices " == *" $arch "* ]] || die "$executable is ${slices:-not Mach-O}, with no $arch slice for the $arch app"
  if ! arch -x86_64 /usr/bin/true >/dev/null 2>&1; then
    echo "SKIP  launch: this $host_arch Mac has no Rosetta 2 to run the $arch app (softwareupdate --install-rosetta --agree-to-license); its executable has the $arch slice ($slices)"
    codesign --verify --deep --strict "$app" || die "the app's signature doesn't verify"
    exit 0
  fi
  echo "the $arch app runs under Rosetta 2 on this $host_arch Mac"
  features_timeout=180
  launch_timeout=180
fi
check_data="$(mktemp -d "${TMPDIR:-/tmp}/ac-release.XXXXXX")"
cleanup() {
  node --input-type=module -e '
import { pathToFileURL } from "node:url";
const { attach } = await import(pathToFileURL(process.argv[1]).href);
try { await attach(process.argv[2]).quit({ graceful: false }); } catch {}
' "$root/scripts/lib/instance.mjs" "$check_data" >/dev/null 2>&1 || true
  ardia_ls_forget "$app"
  rm -rf "$check_data"
}
trap cleanup EXIT
app_log_tail() {
  [ -s "$check_data/app.out.log" ] || return 0
  echo "==> last lines of $check_data/app.out.log" >&2
  tail -n 60 "$check_data/app.out.log" >&2
}
launched="$(node --input-type=module -e '
import { pathToFileURL } from "node:url";
const { launch } = await import(pathToFileURL(process.argv[1]).href);
const { seedSession } = await import(pathToFileURL(process.argv[2]).href);
seedSession(process.argv[4]);
const instance = await launch(process.argv[3], { data: process.argv[4], js: "none", ready: false, arch: process.argv[5], startTimeout: Number(process.argv[6]) * 1000 });
console.log(`pid ${instance.pid} port ${instance.port} data ${instance.data} log ${instance.log}`);
' "$root/scripts/lib/instance.mjs" "$root/scripts/verify-packaged-features.mjs" "$app" "$check_data" "$arch" "$launch_timeout")" || { app_log_tail; die "the app didn't start within ${launch_timeout} s"; }
check_port="$(sed -n 's/^pid [0-9]* port \([0-9]*\) .*/\1/p' <<<"$launched")"
features_out="${LAUNCH_CHECK_OUT:-${RUNNER_TEMP:-$check_data}/packaged-features-$arch}"
features_ok=0
if node "$root/scripts/verify-packaged-features.mjs" --attach-socket "$check_data/ArdiaControl.sock" --check-client --cdp-port "$check_port" --platform macos --app "$app" --out "$features_out" --timeout-seconds "$features_timeout"; then features_ok=1; fi
node --input-type=module -e '
import { pathToFileURL } from "node:url";
const { attach } = await import(pathToFileURL(process.argv[1]).href);
const instance = attach(process.argv[2]);
await instance.quit({ graceful: true });
' "$root/scripts/lib/instance.mjs" "$check_data" >/dev/null || die "the app quit before the check ended"
codesign --verify --deep --strict "$app" || die "running the app changed its bundle"
[ "$features_ok" = 1 ] || die "the exported app failed its packaged feature checks, uBlock Origin blocking among them ($features_out/features.md)"

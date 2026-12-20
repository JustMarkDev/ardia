#!/usr/bin/env bash
set -euo pipefail

usage="usage: [ARDIA_ARCH=arm64|x86_64] scripts/release/launch-check.sh <exported Ardia.app> | --prepare-client <fresh directory for LAUNCH_CHECK_PREP>  (an x86_64 app on an Apple Silicon Mac runs under Rosetta 2; without Rosetta the check is skipped once the executable is shown to have the x86_64 slice)"
app="${1:?$usage}"
. "$(dirname "$0")/lib.sh"
arch="$(mac_arch)" || exit 1

prepare_client() {
  mkdir "$1/data" "$1/client"
  node --input-type=module -e '
import { pathToFileURL } from "node:url";
import { realpathSync } from "node:fs";
import { join } from "node:path";
const [, , verifier, data, dir] = process.argv;
const { buildCheckClient, seedControlApproval, SOCKET_NAME } = await import(pathToFileURL(verifier).href);
seedControlApproval(data, buildCheckClient(join(data, SOCKET_NAME), realpathSync(dir)));
' prepare-client "$root/scripts/verify-packaged-features.mjs" "$1/data" "$1/client"
}
if [ "$app" = --prepare-client ]; then
  prepare_client "${2:?missing client directory}"
  exit 0
fi

echo "==> Launch check"
client_pid=""
prep="${LAUNCH_CHECK_PREP:-}"
cleanup_setup() {
  if [ -n "$client_pid" ]; then wait "$client_pid" || true; fi
  if [ -z "${LAUNCH_CHECK_PREP:-}" ]; then rm -rf "$prep"; fi
}
trap cleanup_setup EXIT
if [ -z "$prep" ]; then
  prep="$(mktemp -d "${TMPDIR:-/tmp}/ac-release.XXXXXX")"
  prepare_client "$prep" &
  client_pid=$!
fi
check_data="$prep/data"
client_dir="$prep/client"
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
if [ -n "$client_pid" ]; then wait "$client_pid" || die "could not prepare the signed feature check client"; fi
client_pid=""
cleanup() {
  node --input-type=module -e '
import { pathToFileURL } from "node:url";
const { attach } = await import(pathToFileURL(process.argv[1]).href);
try { await attach(process.argv[2]).quit({ graceful: false }); } catch {}
' "$root/scripts/lib/instance.mjs" "$check_data" >/dev/null 2>&1 || true
  ardia_ls_forget "$app"
  cleanup_setup
}
trap cleanup EXIT
app_log_tail() {
  [ -s "$check_data/app.out.log" ] || return 0
  echo "==> last lines of $check_data/app.out.log" >&2
  tail -n 60 "$check_data/app.out.log" >&2
}
features_out="${LAUNCH_CHECK_OUT:-${RUNNER_TEMP:-$check_data}/packaged-features-$arch}"
result=0
node --input-type=module -e '
import { pathToFileURL } from "node:url";
import { realpathSync } from "node:fs";
import { join } from "node:path";
const [, lib, verifier, app, data, arch, timeout, out, seconds, clientDir] = process.argv;
const { launch } = await import(pathToFileURL(lib).href);
const { seedSession, main, SOCKET_NAME, CHECK_CLIENT_NAME } = await import(pathToFileURL(verifier).href);
seedSession(data);
const start = Date.now();
const instance = await launch(app, { data, js: "none", ready: false, arch, startTimeout: Number(timeout) * 1000 });
console.log("Launch to owned DevTools port:", Date.now() - start, "ms");
try {
  const client = join(realpathSync(clientDir), CHECK_CLIENT_NAME);
  const code = await main(["--attach-socket", join(data, SOCKET_NAME), "--check-client", "--cdp-port", String(instance.port),
    "--platform", "macos", "--app", app, "--out", out, "--timeout-seconds", seconds], client);
  if (code !== 0) process.exitCode = 2;
} catch (error) {
  console.error(error);
  process.exitCode = 2;
}
' "$root/scripts/lib/instance.mjs" "$root/scripts/verify-packaged-features.mjs" "$app" "$check_data" "$arch" "$launch_timeout" "$features_out" "$features_timeout" "$client_dir" || result=$?
if [ "$result" != 0 ] && [ "$result" != 2 ]; then app_log_tail; die "the app didn't start within ${launch_timeout} s"; fi
node --input-type=module -e '
import { pathToFileURL } from "node:url";
const { attach } = await import(pathToFileURL(process.argv[1]).href);
const instance = attach(process.argv[2]);
await instance.quit({ graceful: true });
' "$root/scripts/lib/instance.mjs" "$check_data" >/dev/null || die "the app quit before the check ended"
codesign --verify --deep --strict "$app" || die "running the app changed its bundle"
[ "$result" = 0 ] || die "the exported app failed its packaged feature checks, uBlock Origin blocking among them ($features_out/features.md)"

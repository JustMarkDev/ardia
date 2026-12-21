#!/usr/bin/env bash
set -euo pipefail
usage='usage: scripts/linux/flatpak-install-test.sh [--cpu x64|arm64] [--drm] <Ardia-<version>-linux-<cpu>.flatpak | flatpak repository> [<image>...]

Installs the single-file Flatpak bundle with flatpak install --user --bundle, or
dev.ardia.Ardia//stable from an OSTree repository that package.py --flatpak-repo
exported (CI, which skips the bundle'"'"'s slow LZMA compression), in
fresh privileged containers (docker or podman; bubblewrap needs them), as an
ordinary user, and checks that its runtime comes from Flathub, it is
dev.ardia.Ardia on the stable branch at the package'"'"'s version, ardia --version
runs, the desktop entry, the hidden Little Ardia, Settings and Import entries
and the icon are exported under the app id and the entry opens links, cobalt.ini and zypak are there and chrome-sandbox is not setuid, the permissions hold the network,
display, sound, downloads, keyring and import grants and nothing of the home
folder beyond them, ardia-update leaves updates to Flatpak (kind: managed),
Ardia starts on an X server (Xvfb), loads a page and quits over its control
socket (as smoke-gpui.mjs drives it) with Chromium'"'"'s sandbox through zypak
(renderers without --no-sandbox), and flatpak uninstall --delete-data
leaves no app, export or data folder. The images default to ubuntu:24.04 and
fedora:43. Each image pull is tried 3 times. Images named in
ARDIA_PREFETCHED_IMAGES (space-separated, set by CI after it pulls them) are
not pulled again.

--drm also proves Widevine video plays in the Flatpak, in the first image
only, the way drm-check.mjs does natively: before uninstalling, Ardia runs on
a fresh data folder with --component-updater=fast-update until the component
updater installs the Widevine CDM, quits, starts again (Chromium loads a new
CDM only after a restart, and zypak exposes it to the sandbox only from
ZYPAK_EXPOSE_WIDEVINE_PATH) and must play widevine-check.html, served on
loopback inside the sandbox. It needs the network.'

drm=0
cpu=""
while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help) echo "$usage"; exit 0 ;;
    --drm) drm=1; shift ;;
    --cpu) [ $# -ge 2 ] || { echo "$usage" >&2; exit 64; }; cpu=$2; shift 2 ;;
    *) break ;;
  esac
done
case "$cpu" in
  "") case "${1:-}" in *-linux-arm64.flatpak) cpu=arm64 ;; *) cpu=x64 ;; esac ;;
  x64|arm64) ;;
  *) echo "$usage" >&2; exit 64 ;;
esac
arch=x86_64
[ "$cpu" != arm64 ] || arch=aarch64
case "${1:-}" in
  ""|-*) echo "$usage" >&2; exit 64 ;;
esac
page=$(realpath "$(dirname "${BASH_SOURCE[0]}")/widevine-check.html")
[ "$drm" = 0 ] || [ -f "$page" ] || { echo "flatpak-install-test.sh: no Widevine page at $page" >&2; exit 1; }
package=$(realpath "$1")
shift
if [ -d "$package" ]; then
  [ -f "$package/config" ] && [ -d "$package/objects" ] && [ -f "$package/refs/heads/app/dev.ardia.Ardia/$arch/stable" ] || { echo "flatpak-install-test.sh: $package is not an OSTree repository with app/dev.ardia.Ardia/$arch/stable" >&2; exit 1; }
  package_mount="$package:/pkg/ardia-repo:ro"
elif [ -f "$package" ]; then
  package_mount="$package:/pkg/ardia.flatpak:ro"
else
  echo "flatpak-install-test.sh: no file or repository at $package" >&2
  exit 1
fi
images=("$@")
[ ${#images[@]} -gt 0 ] || images=(ubuntu:24.04 fedora:43)
engine=$(command -v docker || command -v podman || true)
[ -n "$engine" ] || { echo "flatpak-install-test.sh: docker or podman is required" >&2; exit 1; }

setup='
set -euo pipefail
source /install-test-deps.sh flatpak
mkdir -p /run/dbus /tmp/.X11-unix
chmod 1777 /tmp/.X11-unix
dbus-daemon --system --fork
flatpak remote-add --system --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
useradd -m tester
export DISPLAY=:99
unset WAYLAND_DISPLAY
su tester -c "dbus-run-session -- bash -c \"\$CHECK\""
'

check='
set -euo pipefail
fail() { echo "FAIL $*"; exit 1; }
quit_hung() {
  echo "Flatpak instances still running:"
  flatpak ps --columns=instance,pid,child-pid,application 2>&1 || true
  echo "the run exited with: $(cat "$1" 2>/dev/null || echo "nothing yet, so the browser process itself has not exited")"
  bash /quit-hang-report.sh || true
}
Xvfb "$DISPLAY" -screen 0 1280x1024x24 -nolisten tcp >/tmp/xvfb.log 2>&1 &
for _ in $(seq 1 20); do [ -S /tmp/.X11-unix/X99 ] && break; sleep 0.5; done
[ -S /tmp/.X11-unix/X99 ] || { cat /tmp/xvfb.log; fail "Xvfb did not start"; }
app=dev.ardia.Ardia
exports=$HOME/.local/share/flatpak/exports/share
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
if [ -d /pkg/ardia-repo ]; then
  flatpak remote-add --user --no-gpg-verify --if-not-exists ardia-repo file:///pkg/ardia-repo
  install_args=(ardia-repo "$app//stable")
else
  install_args=(--bundle /pkg/ardia.flatpak)
fi
echo "Installing Flatpak and Flathub runtime"
for try in 1 2 3; do
  if [ "$try" = 1 ] && [ -d /pkg/flathub-sideload ]; then
    flatpak remote-modify --user --collection-id=org.flathub.Stable flathub
    flatpak install --user -y --noninteractive --sideload-repo=/pkg/flathub-sideload "${install_args[@]}" >/tmp/install.log 2>&1 && break
  else
    flatpak remote-modify --user --collection-id= flathub >/dev/null 2>&1 || true
    flatpak install --user -y --noninteractive "${install_args[@]}" >/tmp/install.log 2>&1 && break
  fi
  [ "$try" = 3 ] && { cat /tmp/install.log; fail "flatpak install ${install_args[*]}"; }
  sleep 10
done
info=$(flatpak info --user "$app")
grep -q "Ref: app/$app/$arch/stable" <<<"$info" || fail "the package is not app/$app/$arch/stable: $info"
grep -q "Runtime: org.freedesktop.Platform/$arch/" <<<"$info" || fail "no freedesktop runtime: $info"
flatpak list --user --runtime --columns=ref,origin | grep "^org.freedesktop.Platform/$arch/.*flathub" >/dev/null || fail "the runtime did not come from Flathub"
echo "ok   $(grep -m1 "Version:" <<<"$info" | xargs), runtime from Flathub, branch stable"
version=$(flatpak run "$app" --version 2>/tmp/version.log) || { status=$?; tail -20 /tmp/version.log; fail "ardia --version exited $status"; }
echo "ok   $version"
desktop=$exports/applications/$app.desktop
test -f "$desktop" || fail "no exported $app.desktop"
grep -q "^Exec=.*flatpak run .*--command=ardia .*$app @@u %U @@" "$desktop" || fail "the exported entry does not open links in $app: $(grep ^Exec= "$desktop")"
grep -q "^MimeType=.*x-scheme-handler/https;" "$desktop" || fail "the exported entry does not take https links"
grep -q "^Icon=$app$" "$desktop" || fail "the exported entry has no $app icon"
test -f "$exports/icons/hicolor/256x256/apps/$app.png" || fail "no exported icon"
for window in little settings import; do
  hidden=$exports/applications/$app.$window.desktop
  grep -q "^StartupWMClass=ardia-$window$" "$hidden" || fail "no exported $app.$window.desktop for the ardia-$window windows"
  grep -q "^NoDisplay=true$" "$hidden" || fail "$app.$window.desktop is not hidden"
  grep -q "^Icon=$app$" "$hidden" || fail "$app.$window.desktop has no $app icon"
done
echo "ok   desktop entries and icon exported, links open in $app"
flatpak run --command=sh "$app" -c "test -f /app/lib/ardia/chrome-sandbox && test ! -u /app/lib/ardia/chrome-sandbox && test -f /app/etc/cobalt.ini && test -x /app/bin/zypak-wrapper.sh" || fail "the Flatpak lacks cobalt.ini, zypak or a plain chrome-sandbox for zypak to stand in for"
permissions=$(flatpak info --user --show-permissions "$app")
for want in shared=network shared=ipc sockets=wayland sockets=x11 sockets=pulseaudio devices=all filesystems=xdg-download; do
  values=$(grep "^${want%%=*}=" <<<"$permissions" | cut -d= -f2-)
  [[ ";$values" == *";${want#*=};"* ]] || fail "the permissions lack $want: $permissions"
done
for name in org.freedesktop.secrets org.freedesktop.Notifications; do
  grep -qx "$name=talk" <<<"$permissions" || fail "the permissions don'"'"'t let it talk to $name: $permissions"
done
filesystems=$(grep "^filesystems=" <<<"$permissions" | cut -d= -f2-)
for grant in ${filesystems//;/ }; do
  case "$grant" in
    xdg-download|xdg-run/pipewire-0) ;;
    xdg-config/*:ro|"~/.mozilla/"*:ro|"~/.librewolf:ro"|"~/.zen:ro"|"~/.var/app/"*:ro|"~/snap/"*:ro) ;;
    *) fail "the Flatpak reaches $grant, beyond downloads, PipeWire and other browsers'"'"' data read-only" ;;
  esac
done
echo "ok   cobalt.ini, zypak and a plain chrome-sandbox; network, display, sound, devices, downloads, keyring and read-only import grants"
mkdir -p "$HOME/.config/google-chrome" "$HOME/.mozilla/firefox" "$HOME/.config/ungranted"
echo chrome > "$HOME/.config/google-chrome/Local State"
echo firefox > "$HOME/.mozilla/firefox/profiles.ini"
echo hidden > "$HOME/.config/ungranted/secret"
flatpak run --command=sh "$app" -c '"'"'
  set -e
  [ "$XDG_CONFIG_HOME" = "$HOME/.var/app/dev.ardia.Ardia/config" ] || { echo "XDG_CONFIG_HOME is $XDG_CONFIG_HOME"; exit 1; }
  grep -qx chrome "$XDG_CONFIG_HOME/google-chrome/Local State" || { echo "no host Chrome profile at \$XDG_CONFIG_HOME/google-chrome"; exit 1; }
  grep -qx firefox "$HOME/.mozilla/firefox/profiles.ini" || { echo "no host Firefox profile at ~/.mozilla/firefox"; exit 1; }
  ! touch "$XDG_CONFIG_HOME/google-chrome/written" 2>/dev/null || { echo "the Chrome profile is writable"; exit 1; }
  [ ! -e "$XDG_CONFIG_HOME/ungranted" ] && [ ! -e "$HOME/.config/ungranted" ] || { echo "an ungranted config folder is visible"; exit 1; }
'"'"' || fail "Import can'"'"'t read other browsers'"'"' profiles where the engine looks, or reaches more than them"
echo "ok   Import reads host browser profiles at \$XDG_CONFIG_HOME and ~/.mozilla read-only, and nothing else of ~/.config"
kind=$(flatpak run --command=/app/lib/ardia/ardia-update "$app" kind) || fail "ardia-update kind exited $?"
[ "$kind" = managed ] || fail "ardia-update kind says $kind, not managed"
echo "ok   updates are left to Flatpak (ardia-update kind: managed)"
marker=$(flatpak run --command=cat "$app" /app/lib/ardia/package-manager 2>&1) || fail "no package-manager marker in the Flatpak: $marker"
[ "$marker" = flatpak ] || fail "the app is not told Flatpak installed Ardia: $marker"
echo "ok   the update dialog is told Flatpak installed it"
if [ -f /usr/share/dbus-1/services/org.freedesktop.portal.Desktop.service ]; then
  gdbus wait --session --activate --timeout 90 org.freedesktop.portal.Desktop || fail "The desktop portal did not start"
fi
data=$HOME/.var/app/$app/scratch
socket=$data/ArdiaControl.sock
mkdir -p -m 700 "$data"
cat >"$data/session.json" <<"JSON"
{"version": 2, "profiles": {"default": {"id": "default", "name": "Personal", "color": "#007AFF", "icon": null, "createdAt": 1}},
 "profileOrder": ["default"],
 "windows": [{"id": "w1", "profileId": "default", "incognito": false, "sidebarOpen": true, "frame": [80, 80, 1080, 720], "createdAt": 1, "tabIds": [], "activeTabIds": {}}],
 "windowOrder": ["w1"], "focusedWindowId": "w1", "tabs": [], "groups": [], "splits": [], "closedTabs": [], "closedWindows": [], "closedGroups": [], "cleanedTabs": [],
 "settings": {"defaultProfileId": "default", "onboardingCompleted": true, "cliControl": true, "restoreSession": true, "warnBeforeQuitting": false, "warnBeforeClosingWindow": false, "warnBeforeClosingLastTab": false}}
JSON
box=$HOME/.var/app/$app/control
mkdir -p "$box"
echo "<title>ardia</title>" >"$box/page.html"
cat >"$box/control.py" <<"PY"
import json, os, socket, sys, time
box, path = sys.argv[1], sys.argv[2]
def report(name, text):
    with open(os.path.join(box, name + ".part"), "w") as out:
        out.write(text + "\n")
    os.replace(os.path.join(box, name + ".part"), os.path.join(box, name))
def until(what, check, seconds=30):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        found = check()
        if found:
            return found
        time.sleep(0.25)
    raise RuntimeError("timed out waiting for " + what)
def connected():
    try:
        conn = socket.socket(socket.AF_UNIX)
        conn.settimeout(20)
        conn.connect(path)
        return conn
    except OSError:
        return None
calls = 0
def call(method, params=None):
    global calls
    calls += 1
    conn.sendall((json.dumps({"id": calls, "method": method, "params": params or {}}) + "\n").encode())
    while True:
        line = replies.readline()
        if not line:
            raise RuntimeError("the control socket closed before answering " + method)
        reply = json.loads(line)
        if reply.get("id") == calls:
            break
    if reply.get("error"):
        raise RuntimeError(method + " failed: " + json.dumps(reply.get("error")))
    return reply.get("result")
def call_ready(method, params=None):
    try:
        return call(method, params)
    except RuntimeError as error:
        if "Ardia didn" + chr(39) + "t answer in time" in str(error):
            return None
        raise
try:
    conn = until("the control socket", connected, 60)
    replies = conn.makefile("rb")
    hello = until("hello", lambda: call_ready("hello", {"protocol": 4}), 60)
    if hello.get("app") != "Ardia":
        raise RuntimeError("hello answered " + json.dumps(hello))
    until("a started window", lambda: (lambda status: status and status.get("started") and status.get("windows", 0) >= 1)(call_ready("status")), 60)
    url = "file://" + os.path.join(box, "page.html")
    tab = call("new_tab", {"url": url})["tab"]
    loaded = until("tab " + str(tab) + " to load " + url, lambda: next((item for item in call("list_tabs") if item.get("id") == tab and item.get("title") == "ardia" and item.get("loading") is False), None))
    report("loaded", "Ardia " + str(hello.get("version")) + " loaded " + str(loaded.get("url")))
    until("the test to start a second launch", lambda: os.path.exists(os.path.join(box, "second")), 300)
    second = until("the second launch'"'"'s link in this browser", lambda: next((item for item in call("list_tabs") if item.get("title") == "second" and item.get("loading") is False), None))
    report("handed", "the running Ardia opened " + str(second.get("url")) + " from a second launch")
    until("the test to ask for a quit", lambda: os.path.exists(os.path.join(box, "quit")), 300)
    quit = call("quit")
    if not (quit or {}).get("quitting"):
        raise RuntimeError("quit answered " + json.dumps(quit))
    report("quitting", "quitting")
except Exception as error:
    report("failed", repr(error))
    sys.exit(1)
PY
flatpak run --env=ARDIA_BACKGROUND=1 --env=ARDIA_DATA_DIR="$data" --command=sh "$app" -c "ardia --ozone-platform=x11 --use-angle=swiftshader >\"\$0/run.log\" 2>&1 & ardia=\$!; python3 \"\$0/control.py\" \"\$0\" \"\$1\" >\"\$0/control.log\" 2>&1; wait \$ardia; echo \$? >\"\$0/exited\"" "$box" "$socket" >/tmp/run.log 2>&1 &
for _ in $(seq 1 240); do { [ -e "$box/loaded" ] || [ -e "$box/failed" ]; } && break; sleep 1; done
[ -e "$box/loaded" ] || { cat "$box/failed" "$box/control.log" 2>/dev/null || true; tail -n 40 "$box/run.log" /tmp/run.log 2>/dev/null || true; fail "Ardia did not load a page over its control socket on Xvfb in the Flatpak"; }
loaded=$(cat "$box/loaded")
processes=$(ps -eo args)
renderers=$(grep -c "^/app/lib/ardia/ardia --type=renderer" <<<"$processes" || true)
[ "$renderers" -gt 0 ] || { tail -40 "$box/run.log" || true; fail "no renderer process"; }
! grep "^/app/lib/ardia/ardia" <<<"$processes" | grep -- "--no-sandbox" >/dev/null || fail "a Chromium process runs with --no-sandbox"
grep -q "/app/bin/zypak-helper child .*/app/lib/ardia/ardia --type=zygote" <<<"$processes" || { grep -E "zypak|ardia/ardia" <<<"$processes" | cut -c1-200; fail "Chromium'"'"'s zygote does not run in zypak'"'"'s sandbox"; }
echo "ok   $loaded on Xvfb over its control socket, with the zygote in zypak'"'"'s sandbox, $renderers renderers, none with --no-sandbox"
echo "<title>second</title>" >"$box/second.html"
[ -L "$data/Chromium/SingletonSocket" ] || fail "the running Ardia has no SingletonSocket at $data/Chromium"
rm -f "$data/Chromium/SingletonSocket"
flatpak run --env=ARDIA_BACKGROUND=1 --env=ARDIA_DATA_DIR="$data" --command=ardia "$app" --ozone-platform=x11 --use-angle=swiftshader "file://$box/second.html" >"$box/second.log" 2>&1 &
second=$!
for _ in $(seq 1 60); do kill -0 "$second" 2>/dev/null || break; sleep 0.5; done
if kill -0 "$second" 2>/dev/null; then kill "$second" 2>/dev/null || true; tail -40 "$box/second.log" || true; fail "a second flatpak run with a link was still running 30 seconds later instead of handing it over"; fi
second_exit=0
wait "$second" || second_exit=$?
[ "$second_exit" = 0 ] || { tail -40 "$box/second.log" || true; fail "a second flatpak run with a link exited $second_exit"; }
touch "$box/second"
for _ in $(seq 1 40); do { [ -e "$box/handed" ] || [ -e "$box/failed" ]; } && break; sleep 1; done
[ -e "$box/handed" ] || { cat "$box/failed" "$box/control.log" 2>/dev/null || true; tail -40 "$box/second.log" "$box/run.log" 2>/dev/null || true; fail "the link from a second flatpak run never reached the running Ardia"; }
echo "ok   a second flatpak run, in a sandbox of its own, hands its link to the running Ardia and exits 0 ($(cat "$box/handed"))"
touch "$box/quit"
for _ in $(seq 1 30); do flatpak ps --columns=application | grep "$app" >/dev/null || break; sleep 1; done
[ -e "$box/quitting" ] || { cat "$box/failed" "$box/control.log" "$box/exited" 2>/dev/null || true; tail -40 "$box/run.log" || true; fail "Ardia did not take a quit over its control socket"; }
! flatpak ps --columns=application | grep "$app" >/dev/null || { tail -40 "$box/run.log" || true; quit_hung "$box/exited"; fail "Ardia was still running 30 seconds after quit"; }
exited=$(cat "$box/exited" 2>/dev/null || echo unknown)
[ "$exited" = 0 ] || { tail -40 "$box/run.log" || true; fail "Ardia exited with $exited after quit"; }
echo "ok   quits over its control socket and exits 0"
if [ "${DRM:-0}" = 1 ]; then
  drm=$HOME/.var/app/$app/drm
  mkdir -p -m 700 "$drm" "$drm/data"
  cp "$data/session.json" "$drm/data/session.json"
  cp /pkg/widevine-check.html "$drm/widevine-check.html"
  cat >"$drm/drm.py" <<"PY"
import http.server, json, os, socket, sys, threading, time
mode, box = sys.argv[1], sys.argv[2]
data = os.path.join(box, "data")
path = os.path.join(data, "ArdiaControl.sock")
marker = os.path.join(data, "Chromium", "WidevineCdm", "latest-component-updated-widevine-cdm")
started = time.monotonic()
def report(name, text):
    with open(os.path.join(box, name + ".part"), "w") as out:
        out.write(text + "\n")
    os.replace(os.path.join(box, name + ".part"), os.path.join(box, name))
def until(what, check, seconds, every=0.5):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        found = check()
        if found:
            return found
        time.sleep(every)
    raise RuntimeError("timed out after " + str(seconds) + " s waiting for " + what)
def connected():
    try:
        conn = socket.socket(socket.AF_UNIX)
        conn.settimeout(20)
        conn.connect(path)
        return conn
    except OSError:
        return None
calls = 0
def call(method, params=None):
    global calls
    calls += 1
    conn.sendall((json.dumps({"id": calls, "method": method, "params": params or {}}) + "\n").encode())
    while True:
        line = replies.readline()
        if not line:
            raise RuntimeError("the control socket closed before answering " + method)
        reply = json.loads(line)
        if reply.get("id") == calls:
            break
    if reply.get("error"):
        raise RuntimeError(method + " failed: " + json.dumps(reply.get("error")))
    return reply.get("result")
def call_ready(method, params=None):
    try:
        return call(method, params)
    except RuntimeError as error:
        if "Ardia didn" + chr(39) + "t answer in time" in str(error):
            return None
        raise
def installed_cdm():
    try:
        with open(marker) as text:
            folder = json.load(text)["Path"]
    except (OSError, ValueError, KeyError, TypeError):
        return None
    if not isinstance(folder, str) or not os.path.isfile(os.path.join(folder, "_platform_specific", "linux_" + os.environ["cpu"], "libwidevinecdm.so")):
        return None
    return os.path.basename(folder)
def verdict(title):
    for state in ("pass", "fail"):
        if title == "drm: " + state or title.startswith("drm: " + state + " "):
            return state, title[len("drm: " + state):].strip()
    return None
class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path.split("?")[0] != "/widevine":
            self.send_error(404)
            return
        with open(os.path.join(box, "widevine-check.html"), "rb") as page:
            body = page.read()
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *args):
        pass
try:
    conn = until("the control socket", connected, 90)
    replies = conn.makefile("rb")
    hello = until("hello", lambda: call_ready("hello", {"protocol": 4}), 60)
    if hello.get("app") != "Ardia":
        raise RuntimeError("hello answered " + json.dumps(hello))
    until("a started window", lambda: (lambda status: status and status.get("started") and status.get("windows", 0) >= 1)(call_ready("status")), 60)
    if mode == "fetch":
        version = until("the component updater to install the Widevine CDM", installed_cdm, 600, 1)
        result = "the component updater installed Widevine CDM " + version + " in " + str(round(time.monotonic() - started)) + " s"
    else:
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Page)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        tab = call("new_tab", {"url": "http://127.0.0.1:" + str(server.server_address[1]) + "/widevine"})["tab"]
        last = ["none"]
        def settled():
            item = next((entry for entry in call("list_tabs") if entry.get("id") == tab), None) or {}
            title = item.get("title") or ""
            if title.startswith("drm: "):
                last[0] = title[len("drm: "):]
            return verdict(title)
        try:
            state, detail = until("the Widevine page to pass or fail", settled, 150)
        except RuntimeError as error:
            raise RuntimeError(str(error) + " (last status: " + last[0] + ")")
        if state != "pass":
            raise RuntimeError("Widevine playback failed after a restart: " + detail)
        result = "after a restart, Shaka" + chr(39) + "s Angel One stream played: " + detail
    quit = call("quit")
    if not (quit or {}).get("quitting"):
        raise RuntimeError("quit answered " + json.dumps(quit))
    report(mode + ".ok", result)
except Exception as error:
    report("failed", mode + ": " + repr(error))
    sys.exit(1)
PY
  for phase in fetch play; do
    extra=""
    [ "$phase" != fetch ] || extra=--component-updater=fast-update
    timeout -k 30 900 flatpak run --env=ARDIA_BACKGROUND=1 --env=ARDIA_DATA_DIR="$drm/data" --command=sh "$app" -c "ardia --ozone-platform=x11 --use-angle=swiftshader $extra >\"\$0/$phase-run.log\" 2>&1 & ardia=\$!; python3 \"\$0/drm.py\" $phase \"\$0\" >\"\$0/$phase.log\" 2>&1; driver=\$?; [ \$driver = 0 ] || kill \$ardia 2>/dev/null; wait \$ardia; echo \$? >\"\$0/$phase.exited\"" "$drm" >"/tmp/drm-$phase.log" 2>&1 || true
    for _ in $(seq 1 30); do flatpak ps --columns=application | grep "$app" >/dev/null || break; sleep 1; done
    [ -e "$drm/$phase.ok" ] || { cat "$drm/failed" "$drm/$phase.log" 2>/dev/null || true; tail -n 40 "$drm/$phase-run.log" "/tmp/drm-$phase.log" 2>/dev/null || true; fail "Widevine $phase in the Flatpak"; }
    ! flatpak ps --columns=application | grep "$app" >/dev/null || { tail -40 "$drm/$phase-run.log" || true; quit_hung "$drm/$phase.exited"; fail "Ardia was still running 30 seconds after the Widevine $phase run"; }
    exited=$(cat "$drm/$phase.exited" 2>/dev/null || echo unknown)
    [ "$exited" = 0 ] || { tail -40 "$drm/$phase-run.log" || true; fail "Ardia exited with $exited after the Widevine $phase run"; }
    echo "ok   $(cat "$drm/$phase.ok")"
  done
fi
flatpak kill "$app" 2>/dev/null || true
for _ in $(seq 1 20); do flatpak ps --columns=application | grep "$app" >/dev/null || break; sleep 1; done
test -d "$HOME/.var/app/$app" || fail "no data folder under ~/.var/app/$app after a run"
flatpak uninstall --user -y --noninteractive --delete-data "$app" >/tmp/uninstall.log 2>&1 || { cat /tmp/uninstall.log; fail "flatpak uninstall"; }
test ! -e "$HOME/.local/share/flatpak/app/$app" || fail "the app folder is left behind"
test ! -e "$desktop" || fail "the desktop entry is left behind"
for window in little settings import; do
  test ! -e "$exports/applications/$app.$window.desktop" || fail "$app.$window.desktop is left behind"
done
test ! -e "$exports/icons/hicolor/256x256/apps/$app.png" || fail "the icon is left behind"
test ! -e "$HOME/.var/app/$app" || fail "the data folder is left behind after --delete-data"
echo "ok   flatpak uninstall --delete-data leaves nothing behind"
'

pull() {
  local attempt
  [[ " ${ARDIA_PREFETCHED_IMAGES:-} " != *" $1 "* ]] || return 0
  for attempt in 1 2 3; do
    if "$engine" pull -q "$1" >/dev/null; then return 0; fi
    echo "pull $1 failed (attempt $attempt of 3)"
    [ "$attempt" = 3 ] || sleep $((attempt * 10))
  done
  return 1
}

cleanup_dirs=()
trap '[ "${#cleanup_dirs[@]}" -eq 0 ] || rm -rf "${cleanup_dirs[@]}"' EXIT

sideload_repo=${ARDIA_FLATPAK_SIDELOAD_REPO:-$HOME/.local/share/flatpak/repo}
[ ! -d "$sideload_repo/.ostree/repo" ] || sideload_repo="$sideload_repo/.ostree/repo"
sideload_mounts=()
if [ -d "$sideload_repo" ] && [ -f "$sideload_repo/config" ] && [ -d "$sideload_repo/objects" ]; then
  sideload_repo=$(realpath "$sideload_repo")
  if [ -f "$sideload_repo/summary" ] && [ -d "$sideload_repo/refs/mirrors/org.flathub.Stable" ]; then
    sideload_mounts+=(-v "$sideload_repo:/pkg/flathub-sideload:ro")
  elif command -v ostree >/dev/null 2>&1; then
    runtime_refs=""
    if [ -d "$sideload_repo/refs/mirrors/org.flathub.Stable/runtime" ]; then
      runtime_refs="$sideload_repo/refs/mirrors/org.flathub.Stable/runtime"
    elif [ -d "$sideload_repo/refs/remotes/flathub/runtime" ]; then
      runtime_refs="$sideload_repo/refs/remotes/flathub/runtime"
    fi
    if [ -n "$runtime_refs" ]; then
      sideload_stage=$(mktemp -d)
      cleanup_dirs+=("$sideload_stage")
      mkdir -p "$sideload_stage/refs/mirrors/org.flathub.Stable/runtime" "$sideload_stage/refs/heads" "$sideload_stage/refs/remotes" "$sideload_stage/tmp"
      cp "$sideload_repo/config" "$sideload_stage/config"
      cp -a "$runtime_refs/." "$sideload_stage/refs/mirrors/org.flathub.Stable/runtime/"
      ln -s "$sideload_repo/objects" "$sideload_stage/objects"
      if ostree --repo="$sideload_stage" summary -u >/dev/null 2>&1 && [ -f "$sideload_stage/summary" ]; then
        rm -f "$sideload_stage/objects"
        mkdir -p "$sideload_stage/objects"
        chmod -R a+rX "$sideload_stage"
        sideload_mounts+=(-v "$sideload_stage:/pkg/flathub-sideload:ro" -v "$sideload_repo/objects:/pkg/flathub-sideload/objects:ro")
      fi
    fi
  fi
fi

run_image() {
  local image="$1" with_drm="$2"
  echo "== $image${with_drm:+ (with Widevine)}"
  if ! pull "$image"; then
    echo "FAIL $image: could not pull it"
    return 1
  fi
  local extra=(-v "${page%/*}/install-test-deps.sh:/install-test-deps.sh:ro" -v "${page%/*}/quit-hang-report.sh:/quit-hang-report.sh:ro")
  [ -z "$with_drm" ] || extra+=(-e DRM=1 -v "$page:/pkg/widevine-check.html:ro")
  [ "${#sideload_mounts[@]}" -eq 0 ] || extra+=("${sideload_mounts[@]}")
  if ! "$engine" run --rm --privileged -e arch="$arch" -e cpu="$cpu" -e CHECK="$check" ${extra[@]+"${extra[@]}"} -v "$package_mount" "$image" bash -c "$setup"; then
    echo "FAIL $image"
    return 1
  fi
}

if [ "${#images[@]}" -le 1 ]; then
  run_image "${images[0]}" "${drm#0}"
  exit $?
fi

logs=$(mktemp -d)
cleanup_dirs+=("$logs")
pids=()
idx=0
for image in "${images[@]}"; do
  with_drm=""
  [ "$idx" != 0 ] || with_drm="${drm#0}"
  run_image "$image" "$with_drm" >"$logs/$idx.log" 2>&1 &
  pids+=($!)
  idx=$((idx + 1))
done
status=0
idx=0
for pid in "${pids[@]}"; do
  wait "$pid" || status=1
  cat "$logs/$idx.log"
  idx=$((idx + 1))
done
exit $status

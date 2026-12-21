#!/usr/bin/env bash
set -euo pipefail

usage="usage: linux-guest-provision.sh [--node-major N]
  Runs inside an Ubuntu 24.04 arm64 test VM (Tart, Rosetta share mounted at /media/rosetta) as a sudoer. Registers
  Rosetta for x86_64 ELF binaries, adds amd64 multiarch, and installs X11 (Xvfb, XFCE, xdotool, scrot, ffmpeg,
  mesa-utils), native Wayland (sway, wl-clipboard, grim, wtype, seatd), the amd64 Chromium/GPUI runtime libraries an
  x64 Ardia package needs, and Node from nodejs.org (checksum-verified) so scripts/linux/smoke-gpui.mjs runs natively.
  Safe to rerun; prints a JSON readiness summary on its last line."
node_major=24
while [ "$#" -gt 0 ]; do
  case "$1" in
    --node-major) node_major="${2:?--node-major needs a value}"; shift 2 ;;
    -h | --help) echo "$usage"; exit 0 ;;
    *) echo "$usage" >&2; exit 2 ;;
  esac
done
[[ "$node_major" =~ ^[0-9]+$ ]] || { echo "--node-major is a number" >&2; exit 2; }
export DEBIAN_FRONTEND=noninteractive
[ "$(uname -m)" = aarch64 ] || { echo "this provisions an arm64 guest, found $(uname -m)" >&2; exit 1; }
. /etc/os-release

sudo mkdir -p /media/rosetta
grep -q '^rosetta ' /etc/fstab || echo "rosetta /media/rosetta virtiofs ro,nofail 0 0" | sudo tee -a /etc/fstab >/dev/null
mountpoint -q /media/rosetta || sudo mount -t virtiofs rosetta /media/rosetta || true
sudo apt-get update -qq --allow-releaseinfo-change
sudo apt-get install -y -qq binfmt-support >/dev/null
if [ -x /media/rosetta/rosetta ] && [ ! -e /proc/sys/fs/binfmt_misc/rosetta ]; then
  sudo /usr/sbin/update-binfmts --install rosetta /media/rosetta/rosetta \
    --magic "\x7fELF\x02\x01\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x02\x00\x3e\x00" \
    --mask "\xff\xff\xff\xff\xff\xfe\xfe\x00\xff\xff\xff\xff\xff\xff\xff\xff\xfe\xff\xff\xff" \
    --credentials yes --preserve no --fix-binary yes
fi

if ! grep -x amd64 >/dev/null <<<"$(dpkg --print-foreign-architectures)"; then
  sudo dpkg --add-architecture amd64
  if [ -f /etc/apt/sources.list.d/ubuntu.sources ] && ! grep -q '^Architectures: arm64' /etc/apt/sources.list.d/ubuntu.sources; then
    sudo sed -i '/^Types:/a Architectures: arm64' /etc/apt/sources.list.d/ubuntu.sources
  fi
  printf 'Types: deb\nURIs: http://archive.ubuntu.com/ubuntu\nSuites: %s %s-updates %s-security\nComponents: main universe restricted multiverse\nArchitectures: amd64\nSigned-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg\n' \
    "$VERSION_CODENAME" "$VERSION_CODENAME" "$VERSION_CODENAME" | sudo tee /etc/apt/sources.list.d/amd64.sources >/dev/null
  sudo apt-get update -qq --allow-releaseinfo-change
fi

native=(
  xvfb xauth x11-utils x11-xserver-utils xfce4 xfce4-terminal dbus-x11 xdotool scrot imagemagick ffmpeg mesa-utils
  xcompmgr sway swaybg wl-clipboard grim wtype seatd
  python3 xz-utils curl ca-certificates gdb gnome-keyring libnss3-tools openssl bubblewrap fonts-liberation fonts-noto-color-emoji
  mesa-vulkan-drivers vulkan-tools libgl1-mesa-dri
)
amd64=(
  libc6 libstdc++6 libgcc-s1 zlib1g libx11-6 libx11-xcb1 libxcomposite1 libxdamage1 libxext6 libxfixes3 libxrandr2
  libxcb1 libxkbcommon0 libxkbcommon-x11-0 libxshmfence1 libxi6 libxtst6 libxcursor1 libxss1 libasound2t64 libatk1.0-0t64
  libatk-bridge2.0-0t64 libatspi2.0-0t64 libcairo2 libcups2t64 libdbus-1-3 libexpat1 libgbm1 libdrm2 libglib2.0-0t64
  libnspr4 libnss3 libpango-1.0-0 libpangocairo-1.0-0 libudev1 libgtk-3-0t64 libsecret-1-0 libvulkan1
  mesa-vulkan-drivers libgl1-mesa-dri libegl1 libgl1 libgles2 libwayland-client0 libwayland-cursor0 libwayland-egl1
)
sudo apt-get install -y -qq --no-install-recommends "${native[@]}" "${amd64[@]/%/:amd64}" >/dev/null

if [ "$(sysctl -n kernel.apparmor_restrict_unprivileged_userns 2>/dev/null || echo 0)" != 0 ]; then
  echo "kernel.apparmor_restrict_unprivileged_userns=0" | sudo tee /etc/sysctl.d/60-ardia-test-lab-userns.conf >/dev/null
  sudo sysctl -q -w kernel.apparmor_restrict_unprivileged_userns=0
fi

have_node_major="$(node -p 'process.versions.node.split(".")[0]' 2>/dev/null || echo 0)"
if [ "$have_node_major" != "$node_major" ]; then
  work="$(mktemp -d)"
  base="https://nodejs.org/dist/latest-v$node_major.x"
  curl -fsSL --retry 3 -o "$work/SHASUMS256.txt" "$base/SHASUMS256.txt"
  tarball="$(awk '/linux-arm64\.tar\.xz$/ {print $2; exit}' "$work/SHASUMS256.txt")"
  [ -n "$tarball" ] || { echo "nodejs.org lists no linux-arm64 tarball for v$node_major" >&2; exit 1; }
  curl -fsSL --retry 3 -o "$work/$tarball" "$base/$tarball"
  (cd "$work" && grep " $tarball\$" SHASUMS256.txt | sha256sum -c --quiet)
  sudo tar -xJf "$work/$tarball" -C /usr/local --strip-components=1 --exclude CHANGELOG.md --exclude LICENSE --exclude README.md
  rm -rf "$work"
fi

python3 -I - "$node_major" <<'PY'
import json, os, shutil, subprocess, sys
def has(cmd): return shutil.which(cmd) is not None
def pkg(name): return subprocess.run(["dpkg", "-s", name], capture_output=True).returncode == 0
node = subprocess.run(["node", "--version"], capture_output=True, text=True).stdout.strip() if has("node") else ""
x11 = all(has(c) for c in ["Xvfb", "xvfb-run", "startxfce4", "xdotool", "scrot", "ffmpeg", "glxinfo"])
wayland = all(has(c) for c in ["sway", "swaymsg", "wl-copy", "grim", "wtype", "seatd"])
runtime = all(pkg(p + ":amd64") for p in ["libgtk-3-0t64", "libnss3", "libgbm1", "libasound2t64", "libvulkan1", "mesa-vulkan-drivers"])
rosetta = os.path.exists("/proc/sys/fs/binfmt_misc/rosetta")
ok = x11 and wayland and runtime and rosetta and node.startswith("v" + sys.argv[1] + ".")
print(json.dumps({"ok": ok, "x11": x11, "wayland": wayland, "amd64_runtime": runtime, "rosetta_binfmt": rosetta, "node": node}))
sys.exit(0 if ok else 1)
PY

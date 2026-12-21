#!/usr/bin/env bash
set -euo pipefail
runtime=0
archives=""
while [ $# -gt 0 ]; do
  case "$1" in
    --runtime) runtime=1; shift ;;
    -*) echo "usage: gpui-linux-dev-packages.sh [--runtime] <archives-dir>" >&2; exit 64 ;;
    *)
      if [ -n "$archives" ]; then
        echo "usage: gpui-linux-dev-packages.sh [--runtime] <archives-dir>" >&2
        exit 64
      fi
      archives=$1
      shift
      ;;
  esac
done
[ -n "$archives" ] || { echo "usage: gpui-linux-dev-packages.sh [--runtime] <archives-dir>" >&2; exit 64; }
mkdir -p "$archives/partial"
libraries=(libxcb1-dev libx11-dev libx11-xcb-dev libxkbcommon-dev libxkbcommon-x11-dev
  libwayland-dev libfontconfig-dev libfreetype-dev libasound2t64 libasound2-dev libssl-dev mold pkg-config)
if [ "$runtime" = 1 ]; then
  libraries+=(xvfb xauth libvulkan1 mesa-vulkan-drivers dbus gnome-keyring lld bubblewrap)
fi
options=(-o Acquire::Retries=1 -o Acquire::http::Timeout=20 -o Acquire::https::Timeout=20
  -o Acquire::Languages=none -o Acquire::PDiffs=false
  -o Acquire::IndexTargets::deb::DEP-11::DefaultEnabled=false
  -o Acquire::IndexTargets::deb::DEP-11-icons::DefaultEnabled=false
  -o Acquire::IndexTargets::deb::DEP-11-icons-small::DefaultEnabled=false
  -o Acquire::IndexTargets::deb::DEP-11-icons-hidpi::DefaultEnabled=false
  -o Acquire::IndexTargets::deb::CNF::DefaultEnabled=false
  -o "Dir::Cache::archives=$archives")
dpkg_cmd=(sudo DEBIAN_FRONTEND=noninteractive NEEDRESTART_SUSPEND=1)
if [ -x /usr/bin/eatmydata ]; then
  dpkg_cmd+=(/usr/bin/eatmydata)
fi
dpkg_options=(--force-unsafe-io --auto-deconfigure
  '--path-exclude=/usr/share/doc/*'
  '--path-include=/usr/share/doc/*/copyright'
  '--path-exclude=/usr/share/man/*'
  '--path-exclude=/usr/share/info/*')
installed() {
  local package
  for package in "${libraries[@]}"; do
    [ "$(dpkg-query -W -f='${db:Status-Status}' "$package" 2>/dev/null)" = installed ] || return 1
  done
}
install_cached() {
  if [ "$(dpkg-query -W -f='${db:Status-Status}' liboss4-salsa-asound2 2>/dev/null)" = installed ]; then
    "${dpkg_cmd[@]}" dpkg --purge --force-depends liboss4-salsa-asound2
  fi
  "${dpkg_cmd[@]}" dpkg "${dpkg_options[@]}" -i "${cached[@]}"
}
want=$(printf '%s\n' "${libraries[@]}")
shopt -s nullglob
stale=("$archives"/xvfb_*.deb "$archives"/mesa-vulkan-drivers_*.deb)
if [ -f "$archives/.packages" ] && [ "$(cat "$archives/.packages" 2>/dev/null || true)" != "$want" ]; then
  rm -f "$archives"/*.deb "$archives/.packages"
elif [ "$runtime" = 0 ] && (( ${#stale[@]} )); then
  rm -f "$archives"/*.deb "$archives/.packages"
fi
cached=("$archives"/*.deb)
if (( ${#cached[@]} )) && install_cached && installed; then
  printf '%s\n' "$want" > "$archives/.packages"
  exit 0
fi
if ! sudo apt-get "${options[@]}" install -y -qq --no-install-recommends --download-only "${libraries[@]}"; then
  sources=()
  if [ -r /etc/apt/sources.list.d/ubuntu.sources ]; then
    sources=(-o Dir::Etc::sourcelist=/etc/apt/sources.list.d/ubuntu.sources -o Dir::Etc::sourceparts=-)
  fi
  sudo apt-get "${options[@]}" "${sources[@]}" update -qq --allow-releaseinfo-change || true
  if ! sudo apt-get "${options[@]}" install -y --no-install-recommends --download-only "${libraries[@]}"; then
    sudo apt-get "${options[@]}" update --allow-releaseinfo-change
    sudo apt-get "${options[@]}" install -y --no-install-recommends --download-only "${libraries[@]}"
  fi
fi
cached=("$archives"/*.deb)
if (( ${#cached[@]} )); then
  install_cached
fi
installed
printf '%s\n' "$want" > "$archives/.packages"

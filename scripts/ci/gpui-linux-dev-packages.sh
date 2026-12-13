#!/usr/bin/env bash
set -euo pipefail
archives=$1
mkdir -p "$archives/partial"
libraries=(xvfb xauth libxcb1-dev libx11-dev libx11-xcb-dev libxkbcommon-dev libxkbcommon-x11-dev
  libwayland-dev libfontconfig-dev libfreetype-dev libvulkan1 mesa-vulkan-drivers libasound2t64 libasound2-dev libssl-dev dbus gnome-keyring pkg-config lld mold bubblewrap)
options=(-o Acquire::Retries=1 -o Acquire::http::Timeout=20 -o Acquire::https::Timeout=20
  -o Acquire::Languages=none -o Acquire::PDiffs=false
  -o Acquire::IndexTargets::deb::DEP-11::DefaultEnabled=false
  -o Acquire::IndexTargets::deb::DEP-11-icons::DefaultEnabled=false
  -o Acquire::IndexTargets::deb::DEP-11-icons-small::DefaultEnabled=false
  -o Acquire::IndexTargets::deb::DEP-11-icons-hidpi::DefaultEnabled=false
  -o Acquire::IndexTargets::deb::CNF::DefaultEnabled=false
  -o "Dir::Cache::archives=$archives")
installed() {
  local package
  for package in "${libraries[@]}"; do
    [ "$(dpkg-query -W -f='${db:Status-Status}' "$package" 2>/dev/null)" = installed ] || return 1
  done
}
install_cached() {
  if [ "$(dpkg-query -W -f='${db:Status-Status}' liboss4-salsa-asound2 2>/dev/null)" = installed ]; then
    sudo dpkg --purge --force-depends liboss4-salsa-asound2
  fi
  sudo dpkg --force-unsafe-io --auto-deconfigure -i "${cached[@]}"
}
shopt -s nullglob
cached=("$archives"/*.deb)
if (( ${#cached[@]} )) && install_cached && installed; then
  exit 0
fi
if ! sudo apt-get "${options[@]}" install -y -qq --no-install-recommends --download-only "${libraries[@]}"; then
  sources=()
  if [ -r /etc/apt/sources.list.d/ubuntu.sources ]; then
    sources=(-o Dir::Etc::sourcelist=/etc/apt/sources.list.d/ubuntu.sources -o Dir::Etc::sourceparts=-)
  fi
  sudo apt-get "${options[@]}" "${sources[@]}" update -qq || true
  if ! sudo apt-get "${options[@]}" install -y --no-install-recommends --download-only "${libraries[@]}"; then
    sudo apt-get "${options[@]}" update
    sudo apt-get "${options[@]}" install -y --no-install-recommends --download-only "${libraries[@]}"
  fi
fi
cached=("$archives"/*.deb)
if (( ${#cached[@]} )); then
  install_cached
fi
installed

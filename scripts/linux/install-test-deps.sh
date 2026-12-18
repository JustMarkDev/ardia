#!/usr/bin/env bash
set -euo pipefail

opensuse_source() {
  sed -i -E "s|https?://download(content)?\.opensuse\.org/|https://$1.opensuse.org/|g" /etc/zypp/repos.d/*.repo
}

refresh_opensuse() {
  local try
  for try in 1 2 3 4 5; do
    if (( try % 2 )); then opensuse_source downloadcontent; else opensuse_source download; fi
    if timeout -k 5 60 zypper -q -n --gpg-auto-import-keys refresh; then
      echo "openSUSE refresh succeeded on attempt $try at ${SECONDS}s" >&2
      return 0
    fi
    echo "openSUSE refresh failed (attempt $try of 5)" >&2
    [ "$try" = 5 ] || sleep "$try"
  done
  return 1
}

install() {
  if ! command -v zypper >/dev/null; then
    local options=(-y -q --setopt=keepcache=True --setopt=install_weak_deps=False --setopt=tsflags=nodocs)
    if command -v dnf5 >/dev/null; then
      options+=(--setopt=max_parallel_downloads=10)
    else
      options+=(--setopt=max_parallel_downloads=20 --setopt=timeout=10 --setopt=minrate=16384)
    fi
    if [ "${ARDIA_DNF_CACHE_HIT:-}" = true ]; then
      if dnf --cacheonly "${options[@]}" install "$@"; then
        echo "DNF installed from the distro cache"
        return 0
      fi
      echo "DNF cache incomplete, refreshing repositories"
      ARDIA_DNF_CACHE_HIT=false
      options+=(--refresh)
    fi
    dnf "${options[@]}" install "$@"
    return
  fi
  local try
  for try in 1 2 3; do
    if zypper -q -n --no-refresh install --no-recommends "$@"; then return 0; fi
    echo "openSUSE install failed (attempt $try of 3)" >&2
    if [ "$try" = 1 ]; then
      if grep -q downloadcontent.opensuse.org /etc/zypp/repos.d/*.repo; then opensuse_source download; else opensuse_source downloadcontent; fi
    elif [ "$try" = 2 ]; then
      refresh_opensuse || return 1
    fi
  done
  return 1
}

prepare_tools() {
  if command -v apt-get >/dev/null; then
    export DEBIAN_FRONTEND=noninteractive
    rm -f /etc/apt/apt.conf.d/docker-clean
    echo 'Acquire::Retries "5";' > /etc/apt/apt.conf.d/80-retries
    apt-get update -qq
    apt-get -o APT::Keep-Downloaded-Packages=true -o DPkg::Options::=--force-unsafe-io install -y -qq --no-install-recommends flatpak dbus libglib2.0-bin procps xvfb ca-certificates
  elif command -v zypper >/dev/null; then
    printf '%s\n' '[main]' 'download.max_concurrent_connections = 10' 'download.connect_timeout = 10' \
      'download.transfer_timeout = 20' 'download.max_silent_tries = 1' > /etc/zypp/zypp.conf
    zypper -q -n modifyrepo --keep-packages --no-refresh --all
    if [ -f /etc/zypp/repos.d/repo-openh264.repo ]; then zypper -q -n modifyrepo --disable repo-openh264; fi
    refresh_opensuse
    install findutils diffutils desktop-file-utils which apparmor-parser apparmor-abstractions
  else
    echo "retries=5" >> /etc/dnf/dnf.conf
    if [ "$1" = flatpak ]; then
      install flatpak dbus-daemon glib2 procps-ng util-linux shadow-utils xorg-x11-server-Xvfb
    elif command -v dnf5 >/dev/null; then
      install --setopt=optional_metadata_types=filelists findutils diffutils desktop-file-utils which dnf5-plugins
    else
      echo "deltarpm=False" >> /etc/dnf/dnf.conf
      install findutils diffutils desktop-file-utils which dnf-plugins-core
    fi
  fi
}

if [ "${ARDIA_TOOLS_READY:-}" != 1 ]; then
  trap 'tail -40 /tmp/tools.log' EXIT
  prepare_tools "$1" >/tmp/tools.log 2>&1
  trap - EXIT
  grep -E '^(openSUSE refresh|DNF )' /tmp/tools.log || true
  echo "Distro test tools installed in ${SECONDS}s"
fi

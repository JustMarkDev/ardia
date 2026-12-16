#!/usr/bin/env bash
# Tunes an ephemeral CI runner for throughput across Linux, macOS, and Windows:
# exports CPU- and RAM-saturating build defaults to GITHUB_ENV, enables parallel
# git checkout, disables online TRIM (nodiscard) and tunes Linux dirty-page and
# VM cache sysctls, and optionally preloads libeatmydata to turn fsync into a
# no-op on jobs that do not verify disk durability.
#
#   scripts/ci/tune-runner.sh [--eatmydata]
#   scripts/ci/tune-runner.sh -h
set -euo pipefail
case "${1:-}" in -h | --help) awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;; esac

eatmydata=false
while [ $# -gt 0 ]; do
  case "$1" in
    --eatmydata) eatmydata=true; shift ;;
    *) echo "tune-runner: unknown option '$1'" >&2; exit 64 ;;
  esac
done

os=$(uname -s)
sudo_cmd=()
if [ "${EUID:-$(id -u)}" -ne 0 ] && command -v sudo >/dev/null 2>&1; then
  sudo_cmd=(sudo -n)
fi

detect_cpus() {
  local count=""
  case "$os" in
    Linux)
      if command -v nproc >/dev/null 2>&1; then
        count=$(nproc 2>/dev/null || true)
      fi
      if [ -z "$count" ] && [ -r /proc/cpuinfo ]; then
        count=$(awk '/^processor[[:space:]]*:/ { n++ } END { if (n > 0) print n }' /proc/cpuinfo 2>/dev/null || true)
      fi
      ;;
    Darwin)
      count=$(sysctl -n hw.ncpu 2>/dev/null || true)
      ;;
    *)
      if command -v nproc >/dev/null 2>&1; then
        count=$(nproc 2>/dev/null || true)
      fi
      if [ -z "$count" ] && [ -n "${NUMBER_OF_PROCESSORS:-}" ]; then
        count="$NUMBER_OF_PROCESSORS"
      fi
      ;;
  esac
  count=$(printf '%s' "$count" | tr -d '[:space:]')
  case "$count" in
    ''|*[!0-9]*) echo 0 ;;
    *) echo "$count" ;;
  esac
}

detect_ram_mb() {
  local ram=""
  local mem_bytes=""
  local ps_cmd=""
  case "$os" in
    Linux)
      if [ -r /proc/meminfo ]; then
        ram=$(awk '/^MemTotal:/ { kb = $2 } END { if (kb > 0) printf "%d\n", int(kb / 1024) }' /proc/meminfo 2>/dev/null || true)
      fi
      if [ -z "$ram" ] && command -v free >/dev/null 2>&1; then
        ram=$(free -m 2>/dev/null | awk '/^Mem:/ { mb = $2 } END { if (mb > 0) print mb }' || true)
      fi
      ;;
    Darwin)
      mem_bytes=$(sysctl -n hw.memsize 2>/dev/null || true)
      ;;
    *)
      if [ -r /proc/meminfo ]; then
        ram=$(awk '/^MemTotal:/ { kb = $2 } END { if (kb > 0) printf "%d\n", int(kb / 1024) }' /proc/meminfo 2>/dev/null || true)
      fi
      if [ -z "$ram" ] && command -v wmic >/dev/null 2>&1; then
        mem_bytes=$(wmic computersystem get TotalPhysicalMemory 2>/dev/null | tr -d '\r' | awk '/^[[:space:]]*[0-9]+[[:space:]]*$/ { b = $1 } END { if (b > 0) print b }' || true)
      fi
      if [ -z "$ram" ] && [ -z "$mem_bytes" ]; then
        for ps_cmd in pwsh powershell.exe powershell; do
          if command -v "$ps_cmd" >/dev/null 2>&1; then
            mem_bytes=$("$ps_cmd" -NoProfile -NonInteractive -Command "(Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory" 2>/dev/null | tr -d '\r' | awk '/^[[:space:]]*[0-9]+[[:space:]]*$/ { b = $1 } END { if (b > 0) print b }' || true)
            if [ -n "$mem_bytes" ]; then
              break
            fi
          fi
        done
      fi
      ;;
  esac
  if [ -z "$ram" ] && [ -n "$mem_bytes" ]; then
    mem_bytes=$(printf '%s' "$mem_bytes" | tr -d '[:space:]')
    case "$mem_bytes" in
      ''|*[!0-9]*) ;;
      *) ram=$(awk -v b="$mem_bytes" 'BEGIN { if (b > 0) printf "%d\n", int(b / 1048576) }') ;;
    esac
  fi
  ram=$(printf '%s' "$ram" | tr -d '[:space:]')
  case "$ram" in
    ''|*[!0-9]*) echo 0 ;;
    *) echo "$ram" ;;
  esac
}

export_env_default() {
  local name="$1"
  local value="$2"
  if [ -z "${GITHUB_ENV:-}" ]; then
    return 0
  fi
  if [ -n "${!name+x}" ]; then
    return 0
  fi
  printf '%s=%s\n' "$name" "$value" >> "$GITHUB_ENV"
}

export_runner_env() {
  local cpus ram_mb node_mb
  cpus=$(detect_cpus)
  ram_mb=$(detect_ram_mb)

  export_env_default CARGO_HTTP_MULTIPLEXING true
  export_env_default CARGO_BUILD_PIPELINING true
  export_env_default ZSTD_NBTHREADS 0
  export_env_default XZ_OPT "-T0"

  if [ "$cpus" -gt 0 ]; then
    export_env_default MAKEFLAGS "-j${cpus}"
    export_env_default CMAKE_BUILD_PARALLEL_LEVEL "$cpus"
    export_env_default RAYON_NUM_THREADS "$cpus"
  fi

  if [ "$ram_mb" -ge 4096 ]; then
    node_mb=$((ram_mb / 2))
    if [ "$node_mb" -lt 4096 ]; then
      node_mb=4096
    elif [ "$node_mb" -gt 12288 ]; then
      node_mb=12288
    fi
    export_env_default NODE_OPTIONS "--max-old-space-size=${node_mb}"
  fi

  echo "tune-runner: os=$os cpus=$cpus ram_mb=$ram_mb"
}

configure_git() {
  if [ "$os" = Linux ] || [ "$os" = Darwin ]; then
    if [ ${#sudo_cmd[@]} -gt 0 ] && "${sudo_cmd[@]}" git config --system checkout.workers 0 2>/dev/null; then
      return 0
    fi
  fi
  git config --system checkout.workers 0 2>/dev/null || git config --global checkout.workers 0 2>/dev/null || true
}

configure_git
export_runner_env

if [ "$os" != Linux ]; then
  exit 0
fi

if [ ${#sudo_cmd[@]} -gt 0 ] || [ "${EUID:-$(id -u)}" -eq 0 ]; then
  ${sudo_cmd[@]+"${sudo_cmd[@]}"} mount -o remount,nodiscard / 2>/dev/null || true
  ${sudo_cmd[@]+"${sudo_cmd[@]}"} sysctl -q -w \
    vm.dirty_background_ratio=50 \
    vm.dirty_ratio=80 \
    vm.dirty_expire_centisecs=60000 \
    vm.dirty_writeback_centisecs=60000 \
    vm.swappiness=1 \
    vm.vfs_cache_pressure=10 2>/dev/null || true
fi

if [ "$eatmydata" != true ]; then
  exit 0
fi

if ! command -v apt-get >/dev/null 2>&1; then
  exit 0
fi

if ! command -v eatmydata >/dev/null 2>&1; then
  apt_opts=(
    -o Acquire::Retries=2
    -o Acquire::http::Timeout=20
    -o Acquire::Languages=none
    -o Acquire::PDiffs=false
    -o Acquire::IndexTargets::deb::DEP-11::DefaultEnabled=false
    -o Acquire::IndexTargets::deb::DEP-11-icons::DefaultEnabled=false
    -o Acquire::IndexTargets::deb::DEP-11-icons-small::DefaultEnabled=false
    -o Acquire::IndexTargets::deb::DEP-11-icons-hidpi::DefaultEnabled=false
    -o Acquire::IndexTargets::deb::CNF::DefaultEnabled=false
    -o DPkg::Options::=--force-unsafe-io
  )
  if ! ${sudo_cmd[@]+"${sudo_cmd[@]}"} env DEBIAN_FRONTEND=noninteractive apt-get "${apt_opts[@]}" install -y -qq --no-install-recommends eatmydata >/dev/null 2>&1; then
    sources=()
    if [ -r /etc/apt/sources.list.d/ubuntu.sources ]; then
      sources=(-o Dir::Etc::sourcelist=/etc/apt/sources.list.d/ubuntu.sources -o Dir::Etc::sourceparts=-)
    fi
    ${sudo_cmd[@]+"${sudo_cmd[@]}"} apt-get "${apt_opts[@]}" ${sources[@]+"${sources[@]}"} update -qq >/dev/null 2>&1 || true
    ${sudo_cmd[@]+"${sudo_cmd[@]}"} env DEBIAN_FRONTEND=noninteractive apt-get "${apt_opts[@]}" install -y -qq --no-install-recommends eatmydata >/dev/null 2>&1 || true
  fi
fi

library=$(dpkg -L libeatmydata1 2>/dev/null | awk '/\/libeatmydata\.so(\.1)?$/ && !found { print; found = 1 }' || true)
if [ -n "$library" ] && [ -r "$library" ] && LD_PRELOAD="$library" grep -q libeatmydata /proc/self/maps 2>/dev/null; then
  if [ -n "${GITHUB_ENV:-}" ] && [[ ":${LD_PRELOAD:-}:" != *":$library:"* ]]; then
    echo "LD_PRELOAD=${library}${LD_PRELOAD:+:$LD_PRELOAD}" >> "$GITHUB_ENV"
  fi
  echo "tune-runner: enabled eatmydata ($library)"
fi

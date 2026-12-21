#!/usr/bin/env bash
set -euo pipefail
usage='usage: scripts/linux/build-gpui.sh app-lib [--cpu x64|arm64] [--profile NAME] [--native] [--target-dir DIR]

Builds the GPUI Linux app library (crates/ardia-app-host, app-lib) natively for x64 (default) or arm64 Linux
against glibc 2.28 with cargo-zigbuild, so the packages install on every
distribution the engine supports (RHEL 9 has glibc 2.34; a plain build with cargo on
a newer distribution needs that distribution'"'"'s glibc). With FAST_CI=1 or --native
it skips cargo-zigbuild and builds natively with cargo and mold (defaulting to
--profile ci-package) for fast CI runs. Otherwise it fetches the pinned
zig and cargo-zigbuild into ~/.cache/ardia-zigbuild when they are missing and
runs that cargo-zigbuild with that zig, never a zig or cargo-zigbuild from PATH,
checks the binary needs no newer glibc (scripts/linux/glibc_baseline.py). Both
link with a GNU build ID and keep the symbol table, which
scripts/linux/app_symbols.py splits into shipped/libardia_app_host.so.debug
beside the stripped shipped/libardia_app_host.so whose path it prints.
ARDIA_RELEASE_VERSION passes through to the build.'
die() { echo "build-gpui.sh: $*" >&2; exit 1; }
cpu=x64
what=""
target_dir=""
profile=""
native=0
if [ "${FAST_CI:-0}" = 1 ]; then
  native=1
fi
while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help) echo "$usage"; exit 0 ;;
    app-lib) what=$1; shift ;;
    --cpu) [ $# -ge 2 ] || die "--cpu needs x64 or arm64"; cpu=$2; shift 2 ;;
    --profile) [ $# -ge 2 ] || die "--profile needs a profile name"; profile=$2; shift 2 ;;
    --native) native=1; shift ;;
    --target-dir) [ $# -ge 2 ] || die "--target-dir needs a directory"; target_dir=$2; shift 2 ;;
    *) echo "$usage" >&2; exit 64 ;;
  esac
done
[ -n "$what" ] || { echo "$usage" >&2; exit 64; }
if [ -z "$profile" ]; then
  if [ "$native" = 1 ]; then
    profile=ci-package
  else
    profile=release
  fi
fi
profile_dir=$profile
if [ "$profile" = dev ]; then
  profile_dir=debug
fi
root=$(cd "$(dirname "$0")/../.." && pwd)
case "$cpu" in
  x64)
    machine=x86_64
    zig_sha256=24aeeec8af16c381934a6cd7d95c807a8cb2cf7df9fa40d359aa884195c4716c
    zigbuild_sha256=32581c8e13f27a807bb244aaaac870522f5b51263c766cf77b1a99771ce9fa5c
    rustflags_var=CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS ;;
  arm64)
    machine=aarch64
    zig_sha256=f7a654acc967864f7a050ddacfaa778c7504a0eca8d2b678839c21eea47c992b
    zigbuild_sha256=70bb4c9cc71a6d16211b9079996e3cd588671053312adeff4d043499ed887601
    rustflags_var=CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS ;;
  *) die "--cpu needs x64 or arm64" ;;
esac
[ "$(uname -s)-$(uname -m)" = "Linux-$machine" ] || die "building for $cpu requires a Linux $machine host"
target=$machine-unknown-linux-gnu
target_dir=${target_dir:-${CARGO_TARGET_DIR:-$root/target}}
[[ "$target_dir" == /* ]] || target_dir="$root/$target_dir"
. "$root/scripts/lib/cargo-path.sh"
ardia_cargo_on_path cargo rustup
command -v rustup >/dev/null || die "rustup is required to add $target and build with the toolchain rust-toolchain.toml pins (https://rustup.rs)"
ardia_use_rustup_toolchain "$root" || die "rustup couldn't name the cargo of the toolchain rust-toolchain.toml pins"
current_flags=${!rustflags_var:-}
if [[ "$current_flags" != *"--build-id"* ]]; then
  export "$rustflags_var=${current_flags:+$current_flags }-C link-arg=-Wl,--build-id=sha1"
fi
profile_env=$(printf '%s' "$profile" | tr 'a-z-' 'A-Z_')
export "CARGO_PROFILE_${profile_env}_STRIP=none"
split_symbols() {
  python3 -I "$root/scripts/linux/app_symbols.py" split "$1" "$(dirname "$1")/shipped" || die "couldn't split the symbols out of $1"
}
if [ "$native" = 1 ]; then
  rustup target add "$target" >/dev/null 2>&1 || true
  current_flags=${!rustflags_var:-}
  if command -v mold >/dev/null && [[ "$current_flags" != *"-fuse-ld="* ]]; then
    export "$rustflags_var=${current_flags:+$current_flags }-C link-arg=-fuse-ld=mold"
  fi
  profile_args=(--profile "$profile")
  if [ "$profile" = release ]; then
    profile_args=(--release)
  fi
  build=(cargo build --locked "${profile_args[@]}" -p ardia-app-host --target "$target" --target-dir "$target_dir")
  if [[ -n ${ARDIA_CARGO_MESSAGES:-} ]]; then
    (cd "$root" && "${build[@]}" --message-format=json-render-diagnostics) >"$ARDIA_CARGO_MESSAGES"
  else
    (cd "$root" && "${build[@]}") >&2
  fi
  built="$target_dir/$target/$profile_dir/libardia_app_host.so"
  [ -f "$built" ] || die "cargo built no $built"
  split_symbols "$built"
  exit 0
fi
glibc=2.28
zig_version=0.14.1
zigbuild_version=0.24.1
cache=${XDG_CACHE_HOME:-$HOME/.cache}/ardia-zigbuild
zig_home="$cache/zig-$zig_version"
zigbuild_home="$cache/cargo-zigbuild-$zigbuild_version"
zig_bin="$zig_home/zig"
zigbuild_bin="$zigbuild_home/bin/cargo-zigbuild"
mkdir -p "$cache"
staging=$(mktemp -d "$cache/.staging.XXXXXX")
trap 'rm -rf "$staging"' EXIT
settle() {
  mv -T "$1" "$2" 2>/dev/null || [ -x "$3" ] || die "couldn't move $1 into $2"
}
if [ ! -x "$zig_bin" ]; then
  archive="$staging/zig.tar.xz"
  curl -fsSL --retry 3 -o "$archive" "https://ziglang.org/download/$zig_version/zig-$machine-linux-$zig_version.tar.xz" \
    || die "couldn't download zig $zig_version"
  echo "$zig_sha256  $archive" | sha256sum -c --quiet >&2 || die "zig $zig_version doesn't match its pinned SHA-256"
  mkdir "$staging/zig"
  tar -xJf "$archive" -C "$staging/zig" --strip-components=1
  settle "$staging/zig" "$zig_home" "$zig_bin"
fi
if [ ! -x "$zigbuild_bin" ]; then
  package="cargo-zigbuild-$target"
  archive="$staging/$package.tar.xz"
  curl -fsSL --retry 3 -o "$archive" "https://github.com/rust-cross/cargo-zigbuild/releases/download/v$zigbuild_version/$package.tar.xz" \
    || die "couldn't download cargo-zigbuild $zigbuild_version"
  echo "$zigbuild_sha256  $archive" | sha256sum -c --quiet >&2 || die "cargo-zigbuild $zigbuild_version doesn't match its pinned SHA-256"
  mkdir -p "$staging/zigbuild/bin"
  tar -xJf "$archive" -C "$staging/zigbuild/bin" --strip-components=1 "$package/cargo-zigbuild"
  chmod +x "$staging/zigbuild/bin/cargo-zigbuild"
  settle "$staging/zigbuild" "$zigbuild_home" "$zigbuild_bin"
fi
[ "$("$zig_bin" version)" = "$zig_version" ] || die "$zig_bin isn't zig $zig_version"
[ -x "$zigbuild_bin" ] && [ "$("$zigbuild_bin" --version)" = "cargo-zigbuild $zigbuild_version" ] \
  || die "$zigbuild_bin isn't cargo-zigbuild $zigbuild_version"
export CARGO_ZIGBUILD_ZIG_COMMAND="$zig_bin"
export CARGO_ZIGBUILD_ZIG_COMMAND_ARGS=""
export CARGO_ZIGBUILD_ZIG_PATH="$zig_bin"
rustup target add "$target" >/dev/null 2>&1 || true
profile_args=(--profile "$profile")
if [ "$profile" = release ]; then
  profile_args=(--release)
fi
(cd "$root" && "$zigbuild_bin" zigbuild --locked "${profile_args[@]}" -p ardia-app-host --target "$target.$glibc" --target-dir "$target_dir") >&2
built="$target_dir/$target/$profile_dir/libardia_app_host.so"
[ -f "$built" ] || die "cargo-zigbuild built no $built"
python3 -I "$root/scripts/linux/glibc_baseline.py" "$built"
split_symbols "$built"

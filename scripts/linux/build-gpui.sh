#!/usr/bin/env bash
set -euo pipefail
usage='usage: scripts/linux/build-gpui.sh app-lib [--cpu x64|arm64] [--target-dir DIR]

Builds the GPUI Linux app library (crates/ardia-app-host, app-lib) natively for x64 (default) or arm64 Linux
against glibc 2.28 with cargo-zigbuild, so the packages install on every
distribution the engine supports (RHEL 9 has glibc 2.34; a plain cargo build on
a newer distribution needs that distribution'"'"'s glibc). It fetches the pinned
zig and cargo-zigbuild into ~/.cache/ardia-zigbuild when they are missing and
runs that cargo-zigbuild with that zig, never a zig or cargo-zigbuild from PATH,
checks the binary needs no newer glibc (scripts/linux/glibc_baseline.py), and
prints its path. ARDIA_RELEASE_VERSION passes through to the build.'
die() { echo "build-gpui.sh: $*" >&2; exit 1; }
cpu=x64
what=""
target_dir=""
while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help) echo "$usage"; exit 0 ;;
    app-lib) what=$1; shift ;;
    --cpu) [ $# -ge 2 ] || die "--cpu needs x64 or arm64"; cpu=$2; shift 2 ;;
    --target-dir) [ $# -ge 2 ] || die "--target-dir needs a directory"; target_dir=$2; shift 2 ;;
    *) echo "$usage" >&2; exit 64 ;;
  esac
done
[ -n "$what" ] || { echo "$usage" >&2; exit 64; }
root=$(cd "$(dirname "$0")/../.." && pwd)
case "$cpu" in
  x64) machine=x86_64; zig_sha256=24aeeec8af16c381934a6cd7d95c807a8cb2cf7df9fa40d359aa884195c4716c ;;
  arm64) machine=aarch64; zig_sha256=f7a654acc967864f7a050ddacfaa778c7504a0eca8d2b678839c21eea47c992b ;;
  *) die "--cpu needs x64 or arm64" ;;
esac
[ "$(uname -s)-$(uname -m)" = "Linux-$machine" ] || die "building for $cpu requires a Linux $machine host"
target=$machine-unknown-linux-gnu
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
  cargo install --locked --quiet cargo-zigbuild --version "$zigbuild_version" --root "$staging/zigbuild" >&2 \
    || die "couldn't install cargo-zigbuild $zigbuild_version"
  settle "$staging/zigbuild" "$zigbuild_home" "$zigbuild_bin"
fi
[ "$("$zig_bin" version)" = "$zig_version" ] || die "$zig_bin isn't zig $zig_version"
export CARGO_ZIGBUILD_ZIG_COMMAND="$zig_bin"
export CARGO_ZIGBUILD_ZIG_COMMAND_ARGS=""
export CARGO_ZIGBUILD_ZIG_PATH="$zig_bin"
rustup target add "$target" >/dev/null 2>&1 || true
target_dir=${target_dir:-${CARGO_TARGET_DIR:-$root/target}}
[[ "$target_dir" == /* ]] || target_dir="$root/$target_dir"
(cd "$root" && "$zigbuild_bin" zigbuild --locked --release -p ardia-app-host --target "$target.$glibc" --target-dir "$target_dir") >&2
built="$target_dir/$target/release/libardia_app_host.so"
[ -f "$built" ] || die "cargo-zigbuild built no $built"
python3 -I "$root/scripts/linux/glibc_baseline.py" "$built"
echo "$built"

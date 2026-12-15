#!/bin/bash
# Builds the Android Rust core into packages/mobile-core/android/core: libardia_mobile.so per ABI and the Kotlin bindings.
# Usage: scripts/mobile/build-android-core.sh [--force] [--check] [--abi <abi>[,<abi>]]... [--host|--host-only] [--ndk <dir>]
# ABIs: arm64-v8a, x86_64, armeabi-v7a, x86 (default: the abis line of packages/mobile-core/android/core.properties).
# --host also builds this machine's library into core/host for JVM unit tests; --host-only builds just that.
# --check builds nothing and fails when an output is missing or older than the Rust inputs.
# Honors CARGO_TARGET_DIR, ANDROID_NDK_HOME, ANDROID_HOME and TMPDIR. One build at a time per checkout.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd -P)"
module="$root/packages/mobile-core/android"
out="$module/core"
properties="$module/core.properties"
force=0
check=0
host=0
host_only=0
ndk="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
requested=()

while (($#)); do
  case "$1" in
    --force) force=1 ;;
    --check) check=1 ;;
    --host) host=1 ;;
    --host-only) host=1; host_only=1 ;;
    --abi) shift; requested+=("${1:?--abi needs a value}") ;;
    --abi=*) requested+=("${1#--abi=}") ;;
    --ndk) shift; ndk="${1:?--ndk needs a directory}" ;;
    --ndk=*) ndk="${1#--ndk=}" ;;
    -h|--help) sed -n '2,7p' "$0"; exit 0 ;;
    *) echo "unknown option $1" >&2; exit 2 ;;
  esac
  shift
done

property() {
  sed -n "s/^$1=//p" "$properties" | tail -1
}

ndk_version="$(property ndkVersion)"
min_sdk="$(property minSdk)"
((${#requested[@]})) || requested=("$(property abis)")
abis=()
if [[ $host_only -eq 0 ]]; then
  for abi in $(printf '%s\n' "${requested[@]}" | tr ', ' '\n\n'); do
    abis+=("$abi")
  done
fi

triple_for() {
  case "$1" in
    arm64-v8a) echo aarch64-linux-android ;;
    x86_64) echo x86_64-linux-android ;;
    armeabi-v7a) echo armv7-linux-androideabi ;;
    x86) echo i686-linux-android ;;
    *) echo "unknown ABI $1" >&2; exit 2 ;;
  esac
}

clang_for() {
  case "$1" in
    armv7-linux-androideabi) echo "armv7a-linux-androideabi$min_sdk-clang" ;;
    *) echo "$1$min_sdk-clang" ;;
  esac
}

for abi in ${abis[@]+"${abis[@]}"}; do triple_for "$abi" >/dev/null; done

for bin in "${CARGO_HOME:-$HOME/.cargo}/bin" "$HOME/.cargo/bin"; do
  [[ -d "$bin" ]] && PATH="$bin:$PATH"
done
export PATH

if [[ -z "$ndk" ]]; then
  sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
  if [[ -z "$sdk" ]]; then
    case "$(uname -s)" in
      Darwin) sdk="$HOME/Library/Android/sdk" ;;
      *) sdk="$HOME/Android/Sdk" ;;
    esac
  fi
  ndk="$sdk/ndk/$ndk_version"
fi

windows=0
case "$(uname -s)" in
  Darwin) host_tag=darwin-x86_64 ;;
  Linux) host_tag=linux-x86_64 ;;
  MINGW*|MSYS*|CYGWIN*) host_tag=windows-x86_64; windows=1 ;;
  *) echo "error: building the Android core needs macOS, Linux or Windows (Git Bash)" >&2; exit 1 ;;
esac
exe=""
native_path() {
  if [[ $windows -eq 1 ]]; then cygpath -m "$1"; else printf '%s\n' "$1"; fi
}
if [[ $windows -eq 1 ]]; then
  if ! command -v cygpath >/dev/null 2>&1; then
    echo "error: building the Android core on Windows needs Git Bash" >&2
    exit 1
  fi
  exe=".exe"
  ndk="$(native_path "$ndk")"
fi
root_prefix="$(native_path "$root")"
toolchain="$ndk/toolchains/llvm/prebuilt/$host_tag"

ndk_revision=""
if [[ -f "$ndk/source.properties" ]]; then
  ndk_revision="$(sed -n 's/^Pkg.Revision *= *//p' "$ndk/source.properties")"
fi
clang_check="$toolchain/bin/clang$exe"
if [[ $check -eq 0 && ${#abis[@]} -gt 0 ]]; then
  if [[ ! -x "$clang_check" ]]; then
    echo "error: no Android NDK at $ndk. Install it with: sdkmanager \"ndk;$ndk_version\"" >&2
    exit 1
  fi
  if [[ "$ndk_revision" != "$ndk_version" ]]; then
    echo "warning: NDK $ndk_revision at $ndk is not the pinned $ndk_version; the libraries won't match CI byte for byte" >&2
  fi
fi

target_dir="${CARGO_TARGET_DIR:-$root/target}"
target_prefix_dir="$(native_path "$target_dir")"
work="${TMPDIR:-/tmp}/ardia-android-core.$$"
host_triple="$(rustc -vV | sed -n 's/^host: //p')"
case "$host_triple" in
  *-apple-darwin) host_lib=libardia_mobile.dylib; host_depfile=libardia_mobile.d ;;
  *-windows-*) host_lib=ardia_mobile.dll; host_depfile=ardia_mobile.d ;;
  *) host_lib=libardia_mobile.so; host_depfile=libardia_mobile.d ;;
esac
lock="$module/.core.lock"
locked=0
cleanup() {
  rm -rf "$work"
  if [[ $locked -eq 1 ]]; then rm -rf "$lock"; fi
}
trap cleanup EXIT

pidless_lock_grace=10

pid_alive() {
  [[ -n "$1" ]] || return 1
  kill -0 "$1" 2>/dev/null
}

stale_lock() {
  local dir="$1" holder modified
  holder="$(cat "$dir/pid" 2>/dev/null || true)"
  if [[ -n "$holder" ]]; then
    if pid_alive "$holder"; then return 1; fi
    return 0
  fi
  modified="$(stat -c %Y "$dir" 2>/dev/null || stat -f %m "$dir" 2>/dev/null || true)"
  if [[ "$modified" =~ ^[0-9]+$ ]] && (( $(date +%s) - modified >= pidless_lock_grace )); then return 0; fi
  return 1
}

try_acquire_lock() {
  if mkdir "$lock" 2>/dev/null; then
    printf '%s\n' "$$" > "$lock/pid" && return 0
    rm -rf "$lock" 2>/dev/null || true
    return 1
  fi
  stale_lock "$lock" || return 1
  if ! mkdir "$lock.break" 2>/dev/null; then
    if stale_lock "$lock.break"; then rm -rf "$lock.break" 2>/dev/null || true; fi
    return 1
  fi
  printf '%s\n' "$$" > "$lock.break/pid" 2>/dev/null || true
  if stale_lock "$lock"; then rm -rf "$lock" 2>/dev/null || true; fi
  rm -rf "$lock.break" 2>/dev/null || true
  if mkdir "$lock" 2>/dev/null; then
    printf '%s\n' "$$" > "$lock/pid" && return 0
    rm -rf "$lock" 2>/dev/null || true
  fi
  return 1
}

acquire_lock() {
  local waited=0 holder
  until try_acquire_lock; do
    holder="$(cat "$lock/pid" 2>/dev/null || true)"
    if ((waited % 30 == 0)); then echo "waiting for another Android core build (pid ${holder:-?})" >&2; fi
    if ((waited >= 1800)); then echo "error: gave up after 30 minutes waiting for $lock" >&2; exit 1; fi
    waited=$((waited + 1))
    sleep 1
  done
  locked=1
}

source_hash() {
  cd "$root"
  local crates
  crates="$(cargo tree --locked -p ardia-mobile -p ardia-uniffi-bindgen --target all -e normal,build --prefix none \
    --format '{p}' | tr '\\' '/' | sed -n "s|.*(\\($root_prefix/[^)]*\\).*|\\1|p" | sed "s|^$root_prefix/||" | LC_ALL=C sort -u)"
  if [[ -z "$crates" ]]; then
    echo "error: cargo tree listed no local crates for ardia-mobile" >&2
    return 1
  fi
  {
    rustc --version
    printf '%s\n' "$crates"
    shasum -a 256 Cargo.toml Cargo.lock rust-toolchain.toml scripts/mobile/build-android-core.sh \
      packages/mobile-core/android/uniffi.toml packages/mobile-core/android/core.properties
    printf '%s\n' "$crates" | while read -r crate; do
      find "$crate" -type f -not -path '*/target/*' -not -name '.DS_Store'
    done | LC_ALL=C sort | while read -r file; do
      shasum -a 256 "$file"
    done
    if [[ -f "$out/stamps/inputs" ]]; then
      while read -r file; do
        if [[ -f "$file" ]]; then shasum -a 256 "$file"; else echo "missing $file"; fi
      done < "$out/stamps/inputs"
    fi
  } | shasum -a 256 | cut -d' ' -f1
}

record_inputs() {
  local target_prefix="${target_prefix_dir#"$root_prefix"/}/"
  for depfile in "$@"; do
    head -1 "$depfile" | tr '\\' '/' | sed -E 's|^([A-Za-z]:/)?[^:]*: *||' | tr ' ' '\n' | sed -n "s|^$root_prefix/||p"
  done | grep -v "^$target_prefix" | LC_ALL=C sort -u > "$out/stamps/inputs.tmp" || true
  mv "$out/stamps/inputs.tmp" "$out/stamps/inputs"
}

stamp_ok() {
  [[ -f "$out/stamps/$1" && "$(cat "$out/stamps/$1")" == "$2" ]]
}

kotlin_file="$out/kotlin/com/ardia/mobile/ardia_mobile.kt"
if [[ $check -eq 0 ]]; then
  acquire_lock
fi
wanted="$(source_hash)"
ndk_stamp="$wanted ndk=$ndk_revision api=$min_sdk"

if [[ $check -eq 1 ]]; then
  stale=()
  stamp_ok kotlin "$wanted" && [[ -f "$kotlin_file" ]] || stale+=(kotlin)
  for abi in ${abis[@]+"${abis[@]}"}; do
    [[ -f "$out/jniLibs/$abi/libardia_mobile.so" && -f "$out/stamps/$abi" ]] \
      && [[ "$(cut -d' ' -f1 "$out/stamps/$abi")" == "$wanted" ]] || stale+=("$abi")
  done
  if [[ $host -eq 1 ]]; then
    stamp_ok host "$wanted" && [[ -f "$out/host/$host_lib" ]] || stale+=(host)
  fi
  if ((${#stale[@]})); then
    echo "error: the Android core is missing or older than the Rust sources (${stale[*]-}). Run scripts/mobile/build-android-core.sh." >&2
    exit 1
  fi
  echo "android core is up to date ($wanted)"
  exit 0
fi

todo=()
for abi in ${abis[@]+"${abis[@]}"}; do
  if [[ $force -eq 1 ]] || ! stamp_ok "$abi" "$ndk_stamp" || [[ ! -f "$out/jniLibs/$abi/libardia_mobile.so" ]]; then
    todo+=("$abi")
  fi
done
build_host=0
if [[ $host -eq 1 ]] && { [[ $force -eq 1 ]] || ! stamp_ok host "$wanted" || [[ ! -f "$out/host/$host_lib" ]]; }; then
  build_host=1
fi
build_kotlin=0
if [[ $force -eq 1 ]] || ! stamp_ok kotlin "$wanted" || [[ ! -f "$kotlin_file" ]]; then
  build_kotlin=1
fi

if [[ ${#todo[@]} -eq 0 && $build_host -eq 0 && $build_kotlin -eq 0 ]]; then
  echo "android core is up to date ($wanted)"
  exit 0
fi

cargo_home="${CARGO_HOME:-$HOME/.cargo}"
cargo_home_prefix="$(native_path "$cargo_home")"
export SOURCE_DATE_EPOCH=0
export CARGO_INCREMENTAL=0
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$root_prefix=/ardia --remap-path-prefix=$cargo_home_prefix=/cargo"
mkdir -p "$work" "$out/stamps"
cd "$root"
depfiles=()
stamped=()

for abi in ${todo[@]+"${todo[@]}"}; do
  triple="$(triple_for "$abi")"
  if ! rustup target list --installed 2>/dev/null | grep -Fx "$triple" >/dev/null; then
    scripts/ci/rustup.sh target add "$triple"
  fi
  if [[ $windows -eq 1 ]]; then
    linker="$toolchain/bin/$(clang_for "$triple").cmd"
    cc="$toolchain/bin/clang$exe"
    cxx="$toolchain/bin/clang++$exe"
    ar="$toolchain/bin/llvm-ar$exe"
    ranlib="$toolchain/bin/llvm-ranlib$exe"
    cflags="--target=${triple}${min_sdk} -ffile-prefix-map=$ndk=/ndk -ffile-prefix-map=$cargo_home_prefix=/cargo -ffile-prefix-map=$target_prefix_dir=/target -ffile-prefix-map=$root_prefix=/ardia"
  else
    linker="$toolchain/bin/$(clang_for "$triple")"
    cc="$linker"
    cxx="$cc++"
    ar="$toolchain/bin/llvm-ar"
    ranlib="$toolchain/bin/llvm-ranlib"
    cflags="-ffile-prefix-map=$ndk=/ndk -ffile-prefix-map=$cargo_home_prefix=/cargo -ffile-prefix-map=$target_prefix_dir=/target -ffile-prefix-map=$root_prefix=/ardia"
  fi
  upper="$(tr 'a-z-' 'A-Z_' <<<"$triple")"
  lower="${triple//-/_}"
  env \
    "CARGO_TARGET_${upper}_LINKER=$linker" \
    "CC_${lower}=$cc" \
    "CXX_${lower}=$cxx" \
    "AR_${lower}=$ar" \
    "RANLIB_${lower}=$ranlib" \
    "CFLAGS_${lower}=$cflags" \
    "CXXFLAGS_${lower}=$cflags" \
    cargo rustc --locked --profile mobile --target "$triple" -p ardia-mobile --lib --crate-type cdylib -- \
      -C link-arg=-Wl,-z,max-page-size=16384 -C link-arg=-Wl,-soname,libardia_mobile.so
  built="$target_dir/$triple/mobile/libardia_mobile.so"
  mkdir -p "$out/jniLibs/$abi"
  cp "$built" "$out/jniLibs/$abi/libardia_mobile.so.tmp"
  mv "$out/jniLibs/$abi/libardia_mobile.so.tmp" "$out/jniLibs/$abi/libardia_mobile.so"
  depfiles+=("$target_dir/$triple/mobile/libardia_mobile.d")
  stamped+=("$abi")
  echo "$abi libardia_mobile.so $(($(wc -c < "$built") / 1048576)) MiB"
done

if [[ $build_host -eq 1 ]]; then
  cargo rustc --locked --target "$host_triple" -p ardia-mobile --lib --crate-type cdylib
  mkdir -p "$out/host"
  cp "$target_dir/$host_triple/debug/$host_lib" "$out/host/$host_lib.tmp"
  mv "$out/host/$host_lib.tmp" "$out/host/$host_lib"
  depfiles+=("$target_dir/$host_triple/debug/$host_depfile")
  stamped+=(host)
  echo "host $host_lib"
fi

if [[ $build_kotlin -eq 1 ]]; then
  source_lib=""
  for abi in ${abis[@]+"${abis[@]}"}; do
    [[ -f "$out/jniLibs/$abi/libardia_mobile.so" ]] && { source_lib="$out/jniLibs/$abi/libardia_mobile.so"; break; }
  done
  if [[ -z "$source_lib" && $host -eq 1 && -f "$out/host/$host_lib" ]]; then
    source_lib="$out/host/$host_lib"
  fi
  if [[ -z "$source_lib" ]]; then
    echo "error: the Kotlin bindings need a built library; pass --abi or --host" >&2
    exit 1
  fi
  cargo build --locked -p ardia-uniffi-bindgen --bin uniffi-bindgen
  bindgen="$target_dir/debug/uniffi-bindgen$exe"
  bindgen_config="$(native_path "$module/uniffi.toml")"
  bindgen_out="$(native_path "$work/kotlin")"
  bindgen_lib="$(native_path "$source_lib")"
  "$bindgen" generate --language kotlin --no-format \
    --config "$bindgen_config" --out-dir "$bindgen_out" "$bindgen_lib"
  [[ -f "$work/kotlin/com/ardia/mobile/ardia_mobile.kt" ]] || { echo "error: uniffi-bindgen wrote no Kotlin" >&2; exit 1; }
  rm -rf "$out/kotlin"
  mv "$work/kotlin" "$out/kotlin"
  stamped+=(kotlin)
  echo "kotlin $(wc -l < "$kotlin_file" | tr -d ' ') lines"
fi

if ((${#depfiles[@]})); then
  record_inputs ${depfiles[@]+"${depfiles[@]}"}
  wanted="$(source_hash)"
  ndk_stamp="$wanted ndk=$ndk_revision api=$min_sdk"
fi
for name in ${stamped[@]+"${stamped[@]}"}; do
  case "$name" in
    host|kotlin) printf '%s\n' "$wanted" > "$out/stamps/$name" ;;
    *) printf '%s\n' "$ndk_stamp" > "$out/stamps/$name" ;;
  esac
done
echo "built $out ($wanted)"

#!/bin/bash
# Builds the Android Rust core into packages/mobile-core/android/core: libardia_mobile.so per ABI and the Kotlin bindings.
# Usage: scripts/mobile/build-android-core.sh [--force] [--check|--print-hash] [--abi <abi>[,<abi>]]... [--profile <name>] [--host|--host-only] [--ndk <dir>]
# ABIs: arm64-v8a, x86_64, armeabi-v7a, x86 (default: the abis line of packages/mobile-core/android/core.properties).
# --host also builds this machine's library into core/host for JVM unit tests; --host-only builds just that.
# --check builds nothing and fails when an output is missing or older than the Rust inputs; --print-hash prints their hash.
# Honors CARGO_TARGET_DIR, ARDIA_MOBILE_PROFILE, ANDROID_NDK_HOME, ANDROID_HOME and TMPDIR. One build at a time per checkout, under a kernel lock on packages/mobile-core/android/.core.lockf.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd -P)"
module="$root/packages/mobile-core/android"
out="$module/core"
properties="$module/core.properties"
force=0
check=0
print_hash=0
host=0
host_only=0
profile="${ARDIA_MOBILE_PROFILE:-mobile}"
ndk="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
requested=()

while (($#)); do
  case "$1" in
    --force) force=1 ;;
    --check) check=1 ;;
    --print-hash) print_hash=1 ;;
    --host) host=1 ;;
    --host-only) host=1; host_only=1 ;;
    --abi) shift; requested+=("${1:?--abi needs a value}") ;;
    --abi=*) requested+=("${1#--abi=}") ;;
    --profile) shift; profile="${1:?--profile needs a value}" ;;
    --profile=*) profile="${1#--profile=}" ;;
    --ndk) shift; ndk="${1:?--ndk needs a directory}" ;;
    --ndk=*) ndk="${1#--ndk=}" ;;
    -h|--help) sed -n '2,7p' "$0"; exit 0 ;;
    *) echo "unknown option $1" >&2; exit 2 ;;
  esac
  shift
done

case "$profile" in
  dev) profile_dir=debug ;;
  *) profile_dir="$profile" ;;
esac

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

. "$root/scripts/lib/cargo-path.sh"
ardia_cargo_on_path cargo rustc rustup

use_pinned_toolchain() {
  command -v rustup >/dev/null 2>&1 || return 0
  (cd "$root" && "$root/scripts/ci/rustup.sh" toolchain install --profile minimal --no-self-update) >&2 \
    || { echo "error: rustup couldn't install the toolchain in rust-toolchain.toml" >&2; exit 1; }
  ardia_use_rustup_toolchain "$root" || exit 1
}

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
if [[ $check -eq 0 && $print_hash -eq 0 && ${#abis[@]} -gt 0 ]]; then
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
case "$(uname -s)" in
  Darwin) host_lib=libardia_mobile.dylib ;;
  MINGW*|MSYS*|CYGWIN*) host_lib=ardia_mobile.dll ;;
  *) host_lib=libardia_mobile.so ;;
esac
cleanup() {
  rm -rf "$work"
}
trap cleanup EXIT

lock="$module/.core.lockf"

create_lock_file() {
  perl -MFcntl -e '
    sysopen(my $file, $ARGV[0], O_RDWR | O_CREAT | O_NOFOLLOW, 0644) or exit 3;
    exit(-f $file ? 0 : 3);
  ' "$lock"
}

hold_lock() {
  perl -MFcntl=:DEFAULT,:flock,:mode -e '
    my ($path, $wait, $pid) = @ARGV;
    open(my $held, "+<&=", 9) or exit 1;
    my @named = lstat $path;
    my @opened = stat $held;
    exit 3 unless @named && @opened && S_ISREG($named[2]) && S_ISREG($opened[2]);
    exit 3 unless $named[0] == $opened[0] && $named[1] == $opened[1];
    if ($wait == 0) {
      flock($held, LOCK_EX | LOCK_NB) or exit 75;
    } else {
      $SIG{ALRM} = sub { exit 75 };
      alarm $wait;
      flock($held, LOCK_EX) or exit($!{EINTR} ? 75 : 1);
      alarm 0;
    }
    truncate($held, 0) or exit 1;
    sysseek($held, 0, 0) or exit 1;
    syswrite($held, "$pid\n") or exit 1;
  ' "$lock" "$1" "$$"
}

acquire_lock() {
  local status=0 holder
  create_lock_file && exec 9<>"$lock" || status=3
  [[ $status -ne 0 ]] || hold_lock 0 || status=$?
  if [[ $status -eq 75 ]]; then
    holder="$(cat "$lock" 2>/dev/null || true)"
    [[ "$holder" =~ ^[0-9]+$ ]] || holder=""
    echo "waiting for another Android core build (pid ${holder:-?}) under $lock" >&2
    status=0
    hold_lock 1800 || status=$?
    [[ $status -ne 75 ]] || { echo "error: gave up after 30 minutes waiting for $lock" >&2; exit 1; }
  fi
  if [[ $status -eq 3 ]]; then
    echo "error: refusing the Android core build lock $lock: it isn't a regular file (a symlink, folder or other file type); move it aside and run again" >&2
    exit 1
  fi
  [[ $status -eq 0 ]] || { echo "error: couldn't take the Android core build lock $lock (perl exit $status)" >&2; exit 1; }
}

source_hash() {
  cd "$root"
  local crates rustc_version
  crates="$(cargo tree --locked -p ardia-mobile -p ardia-uniffi-bindgen --target all -e normal,build --prefix none \
    --format '{p}' | tr '\\' '/' | sed -n "s|.*(\\($root_prefix/[^)]*\\).*|\\1|p" | sed "s|^$root_prefix/||" | LC_ALL=C sort -u)"
  if [[ -z "$crates" ]]; then
    echo "error: cargo tree listed no local crates for ardia-mobile" >&2
    return 1
  fi
  rustc_version=$(ardia_rustc_version) || return 1
  {
    printf '%s\n' "$rustc_version" "$crates"
    shasum -a 256 Cargo.toml Cargo.lock rust-toolchain.toml scripts/mobile/build-android-core.sh scripts/lib/cargo-path.sh \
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
if [[ $print_hash -eq 1 ]]; then
  use_pinned_toolchain
  source_hash
  exit 0
fi
if [[ $check -eq 1 && "${ARDIA_MOBILE_PREBUILT:-0}" == "1" ]]; then
  stale=()
  [[ -f "$kotlin_file" ]] || stale+=(kotlin)
  for abi in ${abis[@]+"${abis[@]}"}; do
    [[ -f "$out/jniLibs/$abi/libardia_mobile.so" ]] || stale+=("$abi")
  done
  if [[ $host -eq 1 ]]; then
    [[ -f "$out/host/$host_lib" ]] || stale+=(host)
  fi
  if ((${#stale[@]})); then
    echo "error: the prebuilt Android core is incomplete (${stale[*]-}). Run scripts/mobile/build-android-core.sh." >&2
    exit 1
  fi
  echo "android core is prebuilt"
  exit 0
fi
use_pinned_toolchain
if [[ $check -eq 0 ]]; then
  acquire_lock
fi
wanted="$(exec 9<&-; source_hash)"
ndk_stamp="$wanted ndk=$ndk_revision api=$min_sdk profile=$profile"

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
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$root_prefix=/ardia --remap-path-prefix=$cargo_home_prefix=/cargo"
mkdir -p "$work" "$out/stamps"
cd "$root"
depfiles=()
stamped=()

for abi in ${todo[@]+"${todo[@]}"}; do
  triple="$(triple_for "$abi")"
  if ! rustup target list --installed 2>/dev/null | grep -Fx "$triple" >/dev/null; then
    scripts/ci/rustup.sh target add "$triple" 9<&-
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
    cargo rustc --locked --profile "$profile" --target "$triple" -p ardia-mobile --lib --crate-type cdylib -- \
      -C link-arg=-Wl,-z,max-page-size=16384 -C link-arg=-Wl,-soname,libardia_mobile.so 9<&-
  built="$target_dir/$triple/$profile_dir/libardia_mobile.so"
  mkdir -p "$out/jniLibs/$abi"
  cp "$built" "$out/jniLibs/$abi/libardia_mobile.so.tmp"
  mv "$out/jniLibs/$abi/libardia_mobile.so.tmp" "$out/jniLibs/$abi/libardia_mobile.so"
  depfiles+=("$target_dir/$triple/$profile_dir/libardia_mobile.d")
  stamped+=("$abi")
  echo "$abi libardia_mobile.so $(($(wc -c < "$built") / 1048576)) MiB"
done

if [[ $build_host -eq 1 ]]; then
  host_artifact="$(exec 9<&-; cargo rustc --locked -p ardia-mobile --lib --crate-type cdylib --message-format=json-render-diagnostics |
    python3 -I -c '
import json, os, sys
paths = [path for event in map(json.loads, sys.stdin)
         if event["reason"] == "compiler-artifact" and event["target"]["name"] == "ardia_mobile"
         for path in event["filenames"] if os.path.basename(path) == sys.argv[1]]
if len(paths) != 1:
    sys.exit(f"error: expected one host {sys.argv[1]} from Cargo, got {paths}")
print(paths[0])
' "$host_lib")"
  host_artifact="${host_artifact%$'\r'}"
  host_artifact="$(native_path "$host_artifact")"
  mkdir -p "$out/host"
  cp "$host_artifact" "$out/host/$host_lib.tmp"
  mv "$out/host/$host_lib.tmp" "$out/host/$host_lib"
  depfiles+=("${host_artifact%.*}.d")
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
  bindgen_config="$(native_path "$module/uniffi.toml")"
  bindgen_out="$(native_path "$work/kotlin")"
  bindgen_lib="$(native_path "$source_lib")"
  cargo run --locked -p ardia-uniffi-bindgen --bin uniffi-bindgen -- generate --language kotlin --no-format \
    --config "$bindgen_config" --out-dir "$bindgen_out" "$bindgen_lib" 9<&-
  [[ -f "$work/kotlin/com/ardia/mobile/ardia_mobile.kt" ]] || { echo "error: uniffi-bindgen wrote no Kotlin" >&2; exit 1; }
  rm -rf "$out/kotlin"
  mv "$work/kotlin" "$out/kotlin"
  stamped+=(kotlin)
  echo "kotlin $(wc -l < "$kotlin_file" | tr -d ' ') lines"
fi

if ((${#depfiles[@]})); then
  record_inputs ${depfiles[@]+"${depfiles[@]}"}
  wanted="$(exec 9<&-; source_hash)"
  ndk_stamp="$wanted ndk=$ndk_revision api=$min_sdk profile=$profile"
fi
for name in ${stamped[@]+"${stamped[@]}"}; do
  case "$name" in
    host|kotlin) printf '%s\n' "$wanted" > "$out/stamps/$name" ;;
    *) printf '%s\n' "$ndk_stamp" > "$out/stamps/$name" ;;
  esac
done
echo "built $out ($wanted)"

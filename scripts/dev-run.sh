#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: scripts/dev-run.sh [options]

Builds the dev Ardia and runs it from a persistent bundle, <target>/dev-app/Ardia.app, that is assembled
and signed once per key and then only has its executable swapped:
  cold (no bundle, or its .dev-bundle-key is stale): scripts/build-gpui-macos.sh --skip-build --dev-fast
       clones Chromium Framework.framework copy-on-write, caches the icons in <target>/gpui-app-icon and signs
       the bundle once; the key is <engine key>:<Info.plist sha256>:<entitlements sha256>
  warm (every run): Contents/MacOS/ardia is a hard link to the cargo binary, swapped in with ln and mv -f
       whenever it is another file, so current_exe() stays inside Ardia.app and the linker's ad hoc signature
       is kept; with --entitlements it is a copy-on-write clone signed with Ardia.entitlements instead
The key is rebuilt when Info.plist, Ardia.entitlements, scripts/build-gpui-macos.sh, the prebuilt engine table
or engine/patches/series is newer than it, when the bundled engine is gone, or with --rebundle.

Builds link with -C link-arg=-Wl,-no_deduplicate (dev only; release builds keep deduplication), use
[profile.dev-fast] when Cargo.toml has it and the ardia-app dev-dylib feature when it exists (ardia-app's
build.rs bakes the Frameworks, Rust toolchain and target rpaths), symlinking libardia_dev_dylib.dylib into
Contents/Frameworks.

Options:
  --hot-reload         Build with the dev-hot profile and GPUI hot reload (-export_dynamic, v0 mangling), as
                       scripts/dev-hot does
  --cranelift          Compile workspace crates with Cranelift and dependencies with LLVM
                       (cargo +nightly -Zcodegen-backend into <target>/cranelift); needs the nightly toolchain
                       with rustc-codegen-cranelift-preview
  --no-dylib           Link statically even when ardia-app has a dev-dylib feature
  --entitlements       Swap in a copy signed with Ardia.entitlements (camera, microphone, location prompts)
                       instead of the hard link
  --skip-build         Swap in the binary that's already built
  --rebundle           Assemble and sign the bundle again even when its key is current
  --out <dir>          Keep the bundle in <dir> (default: <target>/dev-app)
  --no-launch          Stop once the bundle is current
  --background         Launch hidden, without taking focus (ARDIA_BACKGROUND=1)
  --data-dir <dir>     Profile folder (default: ~/ardia-scratch/dev-run); never a live profile
  -h, --help           Print this help

Environment:
  CARGO_TARGET_DIR     Where cargo builds (default: target)
EOF
}

fail() {
  printf 'dev-run: %s\n' "$*" >&2
  exit 1
}

say() {
  printf 'dev-run: %s\n' "$*" >&2
}

hot_reload=0
cranelift=0
dylib=1
entitlements=0
skip_build=0
rebundle=0
launch=1
background=0
out=""
data_dir="$HOME/ardia-scratch/dev-run"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --hot-reload) hot_reload=1 ;;
    --cranelift) cranelift=1 ;;
    --no-dylib) dylib=0 ;;
    --entitlements) entitlements=1 ;;
    --skip-build) skip_build=1 ;;
    --rebundle) rebundle=1 ;;
    --no-launch) launch=0 ;;
    --background) background=1 ;;
    --out)
      [[ $# -ge 2 && -n "$2" ]] || fail "--out needs a folder"
      out="$2"
      shift
      ;;
    --out=*) out="${1#--out=}" ;;
    --data-dir)
      [[ $# -ge 2 && -n "$2" ]] || fail "--data-dir needs a folder"
      data_dir="$2"
      shift
      ;;
    --data-dir=*) data_dir="${1#--data-dir=}" ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      usage >&2
      fail "unknown option $1"
      ;;
  esac
  shift
done

script="${BASH_SOURCE[0]}"
while [[ -L "$script" ]]; do
  link="$(readlink "$script")"
  [[ "$link" == /* ]] || link="$(cd -P "$(dirname "$script")" && pwd)/$link"
  script="$link"
done
[[ "$script" == /* ]] || script="$PWD/$script"
scripts_dir="${script%/*}"
repo="${scripts_dir%/scripts}"
[[ "$repo" != "$scripts_dir" ]] || repo="$(cd "$scripts_dir/.." && pwd)"
target_dir="${CARGO_TARGET_DIR:-$repo/target}"
[[ "$target_dir" == /* ]] || target_dir="$repo/$target_dir"
build_target="$target_dir"
[[ $cranelift -eq 0 ]] || build_target="$target_dir/cranelift"
out="${out:-$target_dir/dev-app}"
[[ "$out" == /* ]] || out="$PWD/$out"
out="${out%/}"
app="$out/Ardia.app"
dst="$app/Contents/MacOS/ardia"
stamp="$out/.dev-bundle-key"
framework_record="$out/.dev-bundle-framework"
resources="$repo/crates/ardia-app/resources"
entitlements_file="$resources/Ardia.entitlements"

app_manifest_path="$repo/crates/ardia-app/Cargo.toml"
facts="$out/.dev-build-facts"
wanted="$hot_reload $dylib"
profile=""
use_dylib=0
hot_feature=gpui/hot-reload
if [[ -f "$facts" && ! "$repo/Cargo.toml" -nt "$facts" && ! "$app_manifest_path" -nt "$facts" ]]; then
  read -r cached_hot cached_dylib cached_profile cached_use_dylib cached_feature <"$facts" || true
  if [[ "$cached_hot $cached_dylib" == "$wanted" && -n "${cached_feature:-}" ]]; then
    profile="$cached_profile"
    use_dylib="$cached_use_dylib"
    hot_feature="$cached_feature"
  fi
fi
if [[ -z "$profile" ]]; then
  manifest="$(<"$repo/Cargo.toml")"
  app_manifest="$(<"$app_manifest_path")"
  if [[ $hot_reload -eq 1 ]]; then
    profile=dev-hot
  elif [[ "$manifest" == *"[profile.dev-fast]"* ]]; then
    profile=dev-fast
  else
    profile=debug
  fi
  [[ $dylib -eq 1 && "$app_manifest" == *$'\ndev-dylib ='* ]] && use_dylib=1
  [[ "$app_manifest" != *$'\nhot-reload ='* ]] || hot_feature=hot-reload
  [[ -d "$out" ]] || mkdir -p "$out"
  printf '%s %s %s %s\n' "$wanted" "$profile" "$use_dylib" "$hot_feature" >"$facts"
fi
bin="$build_target/$profile/ardia"
dylib_name=libardia_dev_dylib.dylib

framework=""
[[ -f "$framework_record" ]] && IFS= read -r framework <"$framework_record"

bundle_current() {
  [[ $rebundle -eq 0 && -f "$stamp" && -x "$dst" && -n "$framework" && -x "$framework/Chromium Framework" ]] || return 1
  [[ -x "$app/Contents/Frameworks/Chromium Framework.framework/Chromium Framework" ]] || return 1
  local input
  for input in "$resources/Info.plist" "$entitlements_file" "$repo/scripts/build-gpui-macos.sh" \
    "$repo/packages/ardiacore/prebuilt-engines.tsv" "$repo/engine/patches/series"; do
    [[ ! "$input" -nt "$stamp" ]] || return 1
  done
}

sha256() {
  local sum
  sum="$(shasum -a 256 "$1" 2>/dev/null)" || {
    printf 'none'
    return
  }
  printf '%s' "${sum%% *}"
}

build() {
  [[ "$(uname -m)" == arm64 ]] || fail "dev-run links for Apple Silicon; use scripts/build-gpui-macos.sh on an Intel Mac"
  local features=() cargo_cmd=(cargo) codegen=() unset_flags=() bootstrap=() link deployment="" line
  if [[ $hot_reload -eq 1 ]]; then
    features+=(--features "$hot_feature")
    link="-C link-arg=-Wl,-export_dynamic -C link-arg=-Wl,-no_deduplicate -C symbol-mangling-version=v0 -Z default-visibility=interposable -Z direct-access-external-data=no"
    bootstrap=(RUSTC_BOOTSTRAP=1)
  else
    link="-C link-arg=-Wl,-no_deduplicate"
  fi
  [[ $use_dylib -eq 0 ]] || features+=(--features dev-dylib)
  local profile_flags=()
  [[ "$profile" == debug ]] || profile_flags=(--profile "$profile")
  if [[ $cranelift -eq 1 ]]; then
    local installed
    installed="$(rustup component list --toolchain nightly --installed 2>/dev/null || true)"
    if ! grep -q '^rustc-codegen-cranelift' <<<"$installed"; then
      fail "--cranelift needs: rustup toolchain install nightly && rustup component add rustc-codegen-cranelift-preview --toolchain nightly"
    fi
    local section="${profile/debug/dev}"
    cargo_cmd=(cargo +nightly -Zcodegen-backend)
    codegen=(--config "profile.$section.codegen-backend=\"cranelift\"" --config "profile.$section.package.\"*\".codegen-backend=\"llvm\"")
    [[ $use_dylib -eq 0 ]] || codegen+=(--config "profile.$section.package.ardia-dev-dylib.codegen-backend=\"llvm\"")
  fi
  while IFS= read -r line; do
    [[ "$line" == ARDIA_MIN_MACOS=* ]] && deployment="${line#ARDIA_MIN_MACOS=}"
  done <"$repo/version.env"
  [[ -n "$deployment" ]] || fail "version.env has no ARDIA_MIN_MACOS"
  for flags_var in RUSTFLAGS CARGO_ENCODED_RUSTFLAGS; do
    if [[ -n "${!flags_var:-}" && $hot_reload -eq 1 ]]; then
      fail "$flags_var replaces the hot reload flags ($link), so the app couldn't be patched; unset it or put its flags in CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS"
    elif [[ -n "${!flags_var:-}" ]]; then
      say "warning: $flags_var overrides the dev link flags ($link)"
    elif [[ -n "${!flags_var+set}" ]]; then
      unset_flags+=(-u "$flags_var")
    fi
  done
  local slot=()
  [[ -z "${CI:-}" && -x "$repo/scripts/agent/locked" ]] && slot=("$repo/scripts/agent/locked" cargo --wait 1500 --)
  local described="$profile"
  [[ ${#features[@]} -eq 0 ]] || described="$described, ${features[*]}"
  [[ $cranelift -eq 0 ]] || described="$described, cranelift"
  say "building ardia-app ($described)"
  ${slot[@]+"${slot[@]}"} env ${unset_flags[@]+"${unset_flags[@]}"} \
    CARGO_TARGET_DIR="$build_target" ${bootstrap[@]+"${bootstrap[@]}"} \
    CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS="${CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS:+$CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS }$link" \
    ARDIA_LINK_CHROMIUM_FRAMEWORK="$framework/Chromium Framework" \
    MACOSX_DEPLOYMENT_TARGET="$deployment" \
    "${cargo_cmd[@]}" build -p ardia-app ${profile_flags[@]+"${profile_flags[@]}"} \
    ${features[@]+"${features[@]}"} ${codegen[@]+"${codegen[@]}"} --manifest-path "$repo/Cargo.toml"
}

assemble() {
  local engine_key bundler_flags=(--skip-build --dev-fast --framework "$framework" --out "$out")
  [[ $hot_reload -eq 0 ]] || bundler_flags+=(--profile dev-hot)
  say "assembling and signing $app once"
  CARGO_TARGET_DIR="$build_target" bash "$repo/scripts/build-gpui-macos.sh" "${bundler_flags[@]}"
  engine_key="$("$repo/engine/engine-key.sh" --platform macos HEAD 2>/dev/null)" || engine_key=unknown
  printf '%s\n' "$framework" >"$framework_record"
  printf '%s:%s:%s\n' "$engine_key" "$(sha256 "$resources/Info.plist")" "$(sha256 "$entitlements_file")" >"$stamp"
}

swap_binary() {
  [[ -x "$bin" ]] || fail "$bin isn't built; drop --skip-build"
  local tmp="$app/Contents/MacOS/.ardia.swap.$$" signed="$out/.dev-bundle-signed" wanted="" recorded=""
  if [[ $entitlements -eq 0 ]]; then
    [[ ! "$bin" -ef "$dst" ]] || return 0
  else
    wanted="$bin $(stat -f '%d %i %m %z' "$bin") $(sha256 "$entitlements_file")"
    [[ -f "$signed" ]] && IFS= read -r recorded <"$signed"
    [[ ! -x "$dst" || "$recorded" != "$wanted" ]] || return 0
  fi
  rm -f "$signed"
  if [[ $entitlements -eq 1 ]]; then
    cp -c -f "$bin" "$tmp" 2>/dev/null || cp -f "$bin" "$tmp"
    codesign --force --sign - --entitlements "$entitlements_file" "$tmp" 2>/dev/null || fail "couldn't sign $tmp with $entitlements_file"
  elif ! ln -f "$bin" "$tmp" 2>/dev/null; then
    cp -c -f "$bin" "$tmp" 2>/dev/null || cp -f "$bin" "$tmp"
  fi
  mv -f "$tmp" "$dst"
  [[ -z "$wanted" ]] || printf '%s\n' "$wanted" >"$signed"
}

link_dylib() {
  [[ $use_dylib -eq 1 ]] || return 0
  local linked="$app/Contents/Frameworks/$dylib_name" built="$build_target/$profile/$dylib_name"
  [[ -L "$linked" || ! -f "$built" ]] || ln -s "$built" "$linked"
}

if ! bundle_current && [[ -z "$framework" || ! -x "$framework/Chromium Framework" ]]; then
  framework="$(bash "$repo/scripts/build-gpui-macos.sh" --print-framework)" || fail "couldn't resolve Chromium Framework.framework"
fi
[[ $skip_build -eq 1 ]] || build
if ! bundle_current; then
  [[ -x "$bin" ]] || fail "$bin isn't built; drop --skip-build"
  assemble
fi
swap_binary
link_dylib

[[ $launch -eq 1 ]] || exit 0
safe_profile_dir() {
  local path="$1" existing rest="" resolved
  [[ "$path" == /* ]] || path="$PWD/$path"
  existing="$path"
  while [[ ! -d "$existing" ]]; do
    rest="/${existing##*/}$rest"
    existing="${existing%/*}"
    [[ -n "$existing" ]] || existing=/
  done
  resolved="$(cd -P "$existing" && pwd)$rest"
  case "$resolved/" in
    "$HOME/Library/Application Support/"* | "$HOME/Downloads/"* | "$HOME/Documents/"* | "$HOME/Desktop/"*)
      fail "$resolved looks like live user data; pick a scratch folder such as ~/ardia-scratch/dev-run"
      ;;
  esac
  mkdir -p "$resolved"
  printf '%s' "$resolved"
}
data_dir="$(safe_profile_dir "$data_dir")" || exit 1
running="$(ps -axo pid=,command= 2>/dev/null |
  EXE="$dst" awk '{ line = $0; sub(/^ *[0-9]+ /, "", line); if (line == ENVIRON["EXE"] || index(line, ENVIRON["EXE"] " ") == 1) found = $1 } END { if (found != "") print found }')"
if [[ -n "$running" ]]; then
  say "quitting the running dev Ardia ($running)"
  kill -TERM "$running" 2>/dev/null || true
  waited=0
  while kill -0 "$running" 2>/dev/null && ((waited < 100)); do
    sleep 0.1
    waited=$((waited + 1))
  done
  ! kill -0 "$running" 2>/dev/null || fail "the running dev Ardia ($running) didn't quit within 10 s, so a second copy wasn't opened; quit it, then run again"
fi
open_flags=(-n --env "ARDIA_DATA_DIR=$data_dir")
[[ $background -eq 0 ]] || open_flags=(-g -n --env ARDIA_BACKGROUND=1 --env "ARDIA_DATA_DIR=$data_dir")
open "${open_flags[@]}" "$app"

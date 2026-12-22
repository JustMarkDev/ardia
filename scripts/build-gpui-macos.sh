#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: scripts/build-gpui-macos.sh [options]

Builds the GPUI Ardia (crates/ardia-app) and packages it as a macOS app:
  <out>/Ardia.app/Contents/{MacOS/ardia,
                            Frameworks/Chromium Framework.framework,
                            Resources/{AppIcon.icns, Ardia.sdef, Extensions/ublock,
                                       Extensions/ublock-lite-settings, ContentRules, HSTS},
                            Info.plist, PkgInfo}
uBlock Origin is downloaded once at the pinned version, checked against its SHA-256 and
patched (crates/ardia-app/resources/ubo.sh); without network the app is built without it.
The WebKit content rules (uBOL, crates/ardia-app/resources/ubol-webkit.sh) and Chromium's
HSTS preload list (crates/ardia-app/resources/hsts-preload.sh) are built the same way.
The Chromium Framework is cloned (copy-on-write) into the bundle, never changed in
place, and the bundle is signed ad hoc so macOS launches it.

Options:
  --release            Build with the release profile (default: debug). An Apple Silicon build also takes
                       synchronous unwind tables (-C force-unwind-tables=no, as Apple's clang builds) and lets
                       LLVM give functions with Rust's personality compact unwind entries
                       (--emit-compact-unwind-non-canonical), so the executable keeps ~60 KB of DWARF
                       __eh_frame instead of ~9 MB: that much less for macOS to scan on the first launch
                       after an install or update (#8235)
  --profile <dev-hot|dev-fast>
                       Build with that Cargo profile (target/<profile>). dev-hot: opt-level 0 and 256 codegen
                       units for the workspace, opt-level 2 for dependencies, so ardia-hotpatch recompiles one
                       crate and relinks a few object files per edit (scripts/dev-hot). Not with --release
  --hot-reload         Turn on GPUI's hot reload (the ardia-app hot-reload feature, else gpui/hot-reload) and link
                       for patching: -C link-arg=-Wl,-export_dynamic -C link-arg=-Wl,-no_deduplicate
                       -C symbol-mangling-version=v0, and with RUSTC_BOOTSTRAP=1 -Z default-visibility=interposable
                       -Z direct-access-external-data=no, so the base exports its statics and patches reach
                       them through the GOT. Apple Silicon only; a dev build only, never --release
  --dev-fast           Link fast for a dev build: -C link-arg=-Wl,-no_deduplicate (ld-prime's dedup pass is half
                       of a dev link), the dev-fast profile when Cargo.toml has one, and no pre-main library
                       check (a dev-dylib build loads its own library). Release builds keep deduplication;
                       never with --release
  --brand <dev|release>
                       dev (the default) names the app "Ardia Dev" and gives it the old app's
                       Debug icon (crates/ardia-app/resources/AppIcon-Dev.icon), so a local
                       build never looks like the Ardia people install; release keeps "Ardia"
                       and AppIcon.icon (scripts/release/gpui-archive.sh passes it). Either icon
                       is compiled with actool into Assets.car, so it follows the Default, Dark,
                       Clear and Tinted icon styles
  --arch <arm64|x86_64>
                       The Mac CPU to build for (default: $ARDIA_ARCH, else this Mac's own build). x86_64
                       builds the Rust binaries with --target x86_64-apple-darwin (rustup adds the target),
                       bundles the Intel engine from packages/ardiacore/prebuilt-engines-mac-x64.tsv
                       (ArdiaCore-<key:12>-mac-x64.tar.xz; with --local-engine out/Release_GN_x64) and checks
                       that every binary it bundles has an x86_64 slice
  --runtime-shaders    Build GPUI's Metal shaders at run time (--features <dep>/runtime_shaders), for a Mac
                       without the Metal compiler; on by itself outside CI when `xcrun -sdk macosx metal`
                       fails, unless the build is strict (see --strict-engine), so a shipped build never
                       compiles its shaders at launch (GPUI_CHECKS_RUNTIME_SHADERS=1|0 forces it, as in
                       scripts/gpui-checks.sh)
  --require-ubo-seed   Fail unless the bundled uBlock Origin carries a precompiled filter seed the loader in
                       js/start.js takes (scripts/ubo/seed.mjs --check), so a new profile's first page
                       never waits for every default list to compile; ARDIA_REQUIRE_UBO_SEED=1 does the
                       same. Release CI restores the seed Linux CI makes (.github/actions/ubo-seed-restore)
  --test-build         Build with the test-build feature, so a scratch copy honours test answers
                       such as ARDIA_TEST_REFUSAL_ANSWER; never for a copy anyone installs
  --out <dir>          Put Ardia.app in <dir> (default: target/gpui-app)
  --framework <path>   Chromium Framework.framework to bundle (default: $ARDIACORE_FRAMEWORK,
                       then the published prebuilt engine for this tree's engine key)
  --strict-engine      Fail when the prebuilt engine for the engine key can't be fetched instead of
                       bundling the newest cached engine (always on with --release, --brand release,
                       CI, ARDIA_RELEASE, ARDIA_RELEASE_VERSION or ARDIA_STRICT_ENGINE=1)
  --engine-commit <rev>
                       Match the prebuilt engine to <rev>'s engine key instead of HEAD's
                       (default: $ARDIACORE_ENGINE_COMMIT, then HEAD). In a tree without .git (an rsync
                       copy) the engine key can't be computed, so a dev build takes the newest row of the
                       working tree's prebuilt-engines table, then the newest cached engine, as a nearest
                       match, and a strict build fails unless --framework is given
  --local-engine       Bundle the framework built in
                       ~/chromium-build/chromium_git/chromium/src/out/Release_GN_arm64 (Release_GN_x64 for x86_64)
  --print-framework    Resolve the framework (downloading the prebuilt once), print its path, and stop
  --link-framework     Symlink the framework instead of cloning it, and skip signing
                       (packaging checks only: the bundle can't be moved to another Mac, and it
                       can't launch, because Chromium's GPU helper can't reach the main process
                       and the engine quits with "GPU process isn't usable"; build without it
                       to run the app)
  --no-framework       Package without Chromium (the app runs on the mock engine)
  --skip-build         Package the binary that's already built
  --dry-run            Print every step without running it
  -h, --help           Print this help

Environment:
  CARGO_TARGET_DIR     Where cargo builds (default: target)
                       Outside CI the cargo builds take a build-lane slot (scripts/agent/locked cargo);
                       scripts/agent/run --artifact <out> sends the whole build to CI when every slot is busy
  ARDIACORE_FRAMEWORK  Framework to bundle when --framework isn't given
  ARDIACORE_ENGINE_COMMIT
                       Commit whose engine key picks the prebuilt (default HEAD)
  ARDIA_ARCH           The Mac CPU when --arch isn't given (arm64 or x86_64); arm64 on an Intel Mac builds
                       --target aarch64-apple-darwin
  MACOSX_DEPLOYMENT_TARGET
                       The macOS the binaries build and link for (default: ARDIA_MIN_MACOS in version.env,
                       the floor releases ship). Unset, rustc links x86_64-apple-darwin for 10.12, where the
                       linker names the Swift runtime @rpath/libswift*.dylib instead of the OS's
                       /usr/lib/swift (#8687), and cc compiles the engine's Objective-C++ for the SDK's own
                       macOS, so an API newer than the floor builds without an @available check
  ARDIACORE_ENGINE_TABLE
                       A prebuilt-engines table to read the engine key's row from first (the Release
                       workflow passes the table it found the Intel engine in)
  ARDIA_ENGINE_CACHE   Where prebuilt engines are kept, one folder per key (<key:12>-mac-x64 for Intel)
                       (default: ~/Library/Caches/ardia-engines)
  ARDIA_STRICT_ENGINE  1 for --strict-engine
  ARDIA_ENGINE_GH_DEADLINE
                       Seconds the gh fallback may take to download the engine after curl fails (default 1800)

The prebuilt engine is the row for the engine key (engine/engine-key.sh --platform macos) in
packages/ardiacore/prebuilt-engines.tsv, read from the commit, then the working tree, then
origin/main, then GitHub's main. It is downloaded once from its release, checked against its
SHA-256 and kept in ARDIA_ENGINE_CACHE/<key:12>. When no engine is published for the key, or it can't be
downloaded, a debug dev build bundles the newest complete engine in ARDIA_ENGINE_CACHE for its CPU instead,
warns which key it asked for and which it used, and records ArdiaEngineMatch "nearest"; a release, CI or
--strict-engine build fails.

Run it hidden, without taking focus:
  open -g -n --env ARDIA_BACKGROUND=1 --env ARDIA_DATA_DIR=/tmp/ardia-scratch <out>/Ardia.app
EOF
}

fail() {
  printf 'build-gpui-macos: %s\n' "$*" >&2
  exit 1
}

release=0
cargo_profile=""
hot_reload=0
dev_fast=0
arch="${ARDIA_ARCH:-}"
brand=dev
test_build=0
runtime_shaders=""
out=""
framework="${ARDIACORE_FRAMEWORK:-}"
engine_commit="${ARDIACORE_ENGINE_COMMIT:-HEAD}"
local_engine=0
print_framework=0
link=0
bundle_framework=1
skip_build=0
dry=0
strict_engine=0
require_ubo_seed="${ARDIA_REQUIRE_UBO_SEED:-0}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --release) release=1 ;;
    --require-ubo-seed) require_ubo_seed=1 ;;
    --profile)
      [[ $# -ge 2 && ( "$2" == dev-hot || "$2" == dev-fast ) ]] || fail "--profile needs dev-hot or dev-fast"
      cargo_profile="$2"
      shift
      ;;
    --profile=dev-hot | --profile=dev-fast) cargo_profile="${1#--profile=}" ;;
    --hot-reload) hot_reload=1 ;;
    --dev-fast) dev_fast=1 ;;
    --brand)
      [[ $# -ge 2 && ( "$2" == dev || "$2" == release ) ]] || fail "--brand needs dev or release"
      brand="$2"
      shift
      ;;
    --brand=dev | --brand=release) brand="${1#--brand=}" ;;
    --arch)
      [[ $# -ge 2 && -n "$2" ]] || fail "--arch needs arm64 or x86_64"
      arch="$2"
      shift
      ;;
    --arch=*) arch="${1#--arch=}" ;;
    --test-build) test_build=1 ;;
    --runtime-shaders) runtime_shaders=1 ;;
    --out)
      [[ $# -ge 2 && -n "$2" ]] || fail "--out needs a folder"
      out="$2"
      shift
      ;;
    --out=*) out="${1#--out=}" ;;
    --framework)
      [[ $# -ge 2 && -n "$2" ]] || fail "--framework needs a path"
      framework="$2"
      shift
      ;;
    --framework=*) framework="${1#--framework=}" ;;
    --engine-commit)
      [[ $# -ge 2 && -n "$2" ]] || fail "--engine-commit needs a commit"
      engine_commit="$2"
      shift
      ;;
    --engine-commit=*) engine_commit="${1#--engine-commit=}" ;;
    --local-engine) local_engine=1 ;;
    --strict-engine) strict_engine=1 ;;
    --print-framework) print_framework=1 ;;
    --link-framework) link=1 ;;
    --no-framework) bundle_framework=0 ;;
    --skip-build) skip_build=1 ;;
    --dry-run) dry=1 ;;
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

[[ "$(uname -s)" == "Darwin" ]] || fail "this packages a macOS app; run it on a Mac"

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
. "$repo/scripts/lib/releases.sh"
. "$repo/scripts/lib/runtime-shaders.sh"
if [[ -n "$arch" ]]; then
  mac_arch "$arch" >/dev/null 2>&1 || fail "--arch (or ARDIA_ARCH) is arm64 or x86_64, got '$arch'"
fi
rust_target=""
[[ -z "$arch" ]] || rust_target="$(mac_rust_target "$arch")"
crate="$repo/crates/ardia-app"
target_dir="${CARGO_TARGET_DIR:-$repo/target}"
[[ "$target_dir" == /* ]] || target_dir="$repo/$target_dir"
profile="debug"
cargo_flags=(build -p ardia-app)
target_flags=()
profile_dir="$target_dir"
if [[ -n "$rust_target" ]]; then
  target_flags=(--target "$rust_target")
  profile_dir="$target_dir/$rust_target"
fi
cargo_flags+=(${target_flags[@]+"${target_flags[@]}"})
release_rustflags=()
empty_rustflags_unset=()
if [[ $release -eq 1 ]]; then
  profile="release"
  cargo_flags+=(--release)
  compact_unwind="-C force-unwind-tables=no -C llvm-args=--emit-compact-unwind-non-canonical=true"
  release_rustflags=("CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS=${CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS:+$CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS }$compact_unwind")
  for rustflags_var in RUSTFLAGS CARGO_ENCODED_RUSTFLAGS; do
    if [[ -n "${!rustflags_var:-}" ]]; then
      printf 'build-gpui-macos: warning: %s overrides the release build'\''s compact unwind flags (%s), so the Apple Silicon executable keeps ~9 MB of DWARF __eh_frame for macOS to scan on a first launch\n' "$rustflags_var" "$compact_unwind" >&2
    elif [[ -n "${!rustflags_var+set}" ]]; then
      empty_rustflags_unset+=(-u "$rustflags_var")
    fi
  done
fi
if [[ $test_build -eq 1 ]]; then
  cargo_flags+=(--features test-build)
fi
if [[ -n "$cargo_profile" || $hot_reload -eq 1 || $dev_fast -eq 1 ]]; then
  [[ $release -eq 0 && "$brand" != release ]] || fail "--profile, --hot-reload and --dev-fast are dev builds; drop --release and --brand release"
fi
if [[ "$cargo_profile" == dev-fast ]] || [[ $dev_fast -eq 1 && -z "$cargo_profile" ]]; then
  if grep -q '^\[profile\.dev-fast\]' "$repo/Cargo.toml"; then
    cargo_profile=dev-fast
  elif [[ "$cargo_profile" == dev-fast ]]; then
    fail "Cargo.toml has no [profile.dev-fast]"
  fi
fi
if [[ -n "$cargo_profile" ]]; then
  profile="$cargo_profile"
  cargo_flags+=(--profile "$cargo_profile")
fi
dev_link=""
if [[ $hot_reload -eq 1 ]]; then
  [[ "$(mac_arch "${arch:-${ARDIA_HOST_ARCH:-$(uname -m)}}")" == arm64 ]] || fail "--hot-reload patches arm64 code; build it for arm64"
  if grep -q '^hot-reload *=' "$crate/Cargo.toml"; then
    cargo_flags+=(--features hot-reload)
  else
    cargo_flags+=(--features gpui/hot-reload)
  fi
  dev_link="-C link-arg=-Wl,-export_dynamic -C link-arg=-Wl,-no_deduplicate -C symbol-mangling-version=v0 -Z default-visibility=interposable -Z direct-access-external-data=no"
  release_rustflags+=(RUSTC_BOOTSTRAP=1)
elif [[ $dev_fast -eq 1 ]]; then
  dev_link="-C link-arg=-Wl,-no_deduplicate"
fi
if [[ -n "$dev_link" ]]; then
  case "$(mac_arch "${arch:-${ARDIA_HOST_ARCH:-$(uname -m)}}")" in
    x86_64) dev_rustflags_var=CARGO_TARGET_X86_64_APPLE_DARWIN_RUSTFLAGS ;;
    *) dev_rustflags_var=CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS ;;
  esac
  release_rustflags+=("$dev_rustflags_var=${!dev_rustflags_var:+${!dev_rustflags_var} }$dev_link")
  for rustflags_var in RUSTFLAGS CARGO_ENCODED_RUSTFLAGS; do
    if [[ -n "${!rustflags_var:-}" && $hot_reload -eq 1 ]]; then
      fail "$rustflags_var replaces the hot reload flags ($dev_link), so the app couldn't be patched; unset it or put its flags in $dev_rustflags_var"
    elif [[ -n "${!rustflags_var:-}" ]]; then
      printf 'build-gpui-macos: warning: %s overrides the dev link flags (%s), so the build links slower\n' "$rustflags_var" "$dev_link" >&2
    elif [[ -n "${!rustflags_var+set}" ]]; then
      empty_rustflags_unset+=(-u "$rustflags_var")
    fi
  done
fi
binary="$profile_dir/$profile/ardia"
out="${out:-$repo/target/gpui-app}"
[[ "$out" == /* ]] || out="$PWD/$out"
out="${out%/}"
app="$out/Ardia.app"
staging_root=""
framework_name="Chromium Framework.framework"
engine_cpu="$(mac_engine_cpu "${arch:-arm64}")"
default_framework="$HOME/chromium-build/chromium_git/chromium/src/out/Release_GN_$engine_cpu/$framework_name"
engine_cache="${ARDIA_ENGINE_CACHE:-$HOME/Library/Caches/ardia-engines}"
engine_cache_suffix="$(engine_cpu_suffix "$engine_cpu")"
prebuilt_repo="${ARDIACORE_PREBUILT_REPO:-ardia-browser/ardia}"
prebuilt_table="packages/ardiacore/$(mac_engine_table "${arch:-arm64}")"

prebuilt_row() {
  local key="$1" row=""
  if [[ -n "${ARDIACORE_ENGINE_TABLE:-}" ]]; then
    row="$(awk -v k="$key" '$1 == k && !found { print; found = 1 }' "$ARDIACORE_ENGINE_TABLE" 2>/dev/null || true)"
    [[ -n "$row" ]] && { printf '%s' "$row"; return; }
  fi
  row="$(git -C "$repo" show "$engine_commit:$prebuilt_table" 2>/dev/null | awk -v k="$key" '$1 == k && !found { print; found = 1 }')"
  [[ -n "$row" ]] || row="$(awk -v k="$key" '$1 == k && !found { print; found = 1 }' "$repo/$prebuilt_table" 2>/dev/null || true)"
  [[ -n "$row" ]] || row="$(git -C "$repo" show "origin/main:$prebuilt_table" 2>/dev/null | awk -v k="$key" '$1 == k && !found { print; found = 1 }')"
  if [[ -z "$row" ]]; then
    row="$(curl -fsL --retry 2 --max-time 30 "https://raw.githubusercontent.com/$prebuilt_repo/main/$prebuilt_table" 2>/dev/null \
      | awk -v k="$key" '$1 == k && !found { print; found = 1 }' || true)"
  fi
  printf '%s' "$row"
}

gh_download_within() {
  local seconds="$1" pid deadline
  shift
  gh release download "$@" >/dev/null &
  pid=$!
  deadline=$((SECONDS + seconds + 1))
  while kill -0 "$pid" 2>/dev/null; do
    if ((SECONDS >= deadline)); then kill "$pid" 2>/dev/null; break; fi
    sleep 1
  done
  wait "$pid"
}

download_prebuilt() {
  local key="$1" version="$2" sha="$3" built="$4" dest="$5"
  local tag asset partial
  case "$version" in
    engine-*) tag="$version" ;;
    *) tag="v$version" ;;
  esac
  asset="$(mac_engine_asset "$built" "${arch:-arm64}")"
  mkdir -p "$engine_cache"
  partial="$(mktemp -d "$engine_cache/.partial-${key:0:12}.XXXXXX")" || fail "couldn't make a download folder in $engine_cache"
  printf 'build-gpui-macos: downloading engine %s from %s\n' "${key:0:12}" "$tag" >&2
  if ! curl -fL --connect-timeout 15 --speed-limit 1024 --speed-time 60 --retry 3 --silent --show-error -o "$partial/$asset" \
    "https://github.com/$prebuilt_repo/releases/download/$tag/$asset"; then
    rm -f "$partial/$asset"
    if ! command -v gh >/dev/null || ! gh_download_within "${ARDIA_ENGINE_GH_DEADLINE:-1800}" "$tag" -R "$prebuilt_repo" -p "$asset" -D "$partial"; then
      rm -rf "$partial"
      fail "couldn't download $asset from $prebuilt_repo's $tag release"
    fi
  fi
  if [[ "$(shasum -a 256 "$partial/$asset" | awk '{ print $1 }')" != "$sha" ]]; then
    rm -rf "$partial"
    fail "$asset doesn't match its SHA-256 in $prebuilt_table"
  fi
  if ! extract_mac_engine "$partial/$asset" "$partial" || [[ ! -x "$partial/$framework_name/Chromium Framework" ]]; then
    rm -rf "$partial"
    fail "$asset holds no $framework_name"
  fi
  rm -f "$partial/$asset"
  printf '%s %s\n' "$key" "$tag" >"$partial/.complete"
  if ! mv "$partial" "$dest" 2>/dev/null; then
    rm -rf "$partial"
    [[ -f "$dest/.complete" ]] || fail "couldn't move the engine into $dest"
  fi
}

resolve_prebuilt() {
  local key="$1" row version sha built dest
  dest="$engine_cache/${key:0:12}$engine_cache_suffix"
  if [[ ! -f "$dest/.complete" || "$(awk '{ print $1; exit }' "$dest/.complete")" != "$key" ]]; then
    row="$(prebuilt_row "$key")"
    [[ -n "$row" ]] || fail "no prebuilt engine is published for $engine_commit's engine key ${key:0:12}; \
pass --engine-commit <a commit with a published engine, e.g. origin/main>, --framework <path> or --local-engine"
    read -r _ version sha built <<<"$row"
    built="${built:-$key}"
    if [[ $dry -eq 1 ]]; then
      printf '+ download engine %s (%s, %s) into %q\n' "${key:0:12}" "$version" "$(mac_engine_asset "$built" "${arch:-arm64}")" "$dest" >&2
    else
      [[ ! -e "$dest" ]] || rm -rf "$dest"
      download_prebuilt "$key" "$version" "$sha" "$built" "$dest"
    fi
  fi
  printf '%s' "$dest/$framework_name"
}

engine_strict() {
  [[ $strict_engine -eq 1 || $release -eq 1 || "$brand" == release ]] && return 0
  [[ "${ARDIA_STRICT_ENGINE:-0}" == 1 || -n "${ARDIA_RELEASE:-}" || -n "${ARDIA_RELEASE_VERSION:-}" ]] && return 0
  [[ -n "${CI:-}" && "${CI}" != false && "${CI}" != 0 ]]
}

newest_cached_engine() {
  local dir name newest=""
  for dir in "$engine_cache"/*; do
    name="${dir##*/}"
    [[ "${name:0:12}" =~ ^[0-9a-f]{12}$ && "${name:12}" == "$engine_cache_suffix" ]] || continue
    [[ -f "$dir/.complete" && -x "$dir/$framework_name/Chromium Framework" ]] || continue
    [[ "$(awk '{ print $1; exit }' "$dir/.complete")" == "${name:0:12}"* ]] || continue
    if [[ -z "$newest" || "$dir/.complete" -nt "$newest/.complete" ]]; then
      newest="$dir"
    fi
  done
  [[ -n "$newest" ]] || return 1
  printf '%s' "$newest"
}

prebuilt_match() {
  local picked head line
  local -a pathspecs=()
  picked="$("$repo/engine/engine-key.sh" --platform macos "$engine_commit" 2>/dev/null)" || { printf 'unknown'; return; }
  head="$("$repo/engine/engine-key.sh" --platform macos HEAD 2>/dev/null)" || { printf 'unknown'; return; }
  while IFS= read -r line; do
    [[ -n "$line" ]] && pathspecs+=("$line")
  done < <("$repo/engine/engine-key.sh" --platform macos --paths 2>/dev/null)
  [[ ${#pathspecs[@]} -gt 0 ]] || { printf 'unknown'; return; }
  if [[ "$picked" == "$head" && -z "$(git -C "$repo" status --porcelain -- "${pathspecs[@]}" 2>/dev/null)" ]]; then
    printf 'exact'
  else
    printf 'nearest'
  fi
}

newest_published_key() {
  awk '!/^#/ && $1 ~ /^[0-9a-f]{40}$/ { key = $1 } END { if (key == "") exit 1; print key }' "$repo/$prebuilt_table" 2>/dev/null
}

engine_match=""
if [[ $bundle_framework -eq 1 || $print_framework -eq 1 ]]; then
  engine_match="local"
  if [[ -z "$framework" ]]; then
    if [[ $local_engine -eq 1 ]]; then
      framework="$default_framework"
    else
      keyed_by_table=0
      if [[ "$(git -C "$repo" rev-parse --show-toplevel 2>/dev/null)" -ef "$repo" ]]; then
        [[ -x "$repo/engine/engine-key.sh" ]] || fail "engine/engine-key.sh is missing; pass --framework or --local-engine"
        engine_key="$("$repo/engine/engine-key.sh" --platform macos "$engine_commit" 2>/dev/null)" \
          || fail "couldn't compute the engine key of $engine_commit; pass --engine-commit, --framework or --local-engine"
      else
        engine_strict && fail "$repo has no .git, so its engine key can't be computed and a release, CI or --strict-engine build can't pick its engine; pass --framework <path>"
        engine_key="$(newest_published_key)" || engine_key=""
        keyed_by_table=1
        printf 'build-gpui-macos: WARNING: %s has no .git, so its engine key is unknown; bundling the newest engine in %s%s (a dev build only, never ship it)\n' \
          "$repo" "$prebuilt_table" "${engine_key:+ (${engine_key:0:12})} or the newest cached one" >&2
      fi
      if [[ -n "$engine_key" ]] && framework="$(resolve_prebuilt "$engine_key")"; then
        if [[ $keyed_by_table -eq 1 ]]; then
          engine_match="nearest"
        elif [[ $print_framework -eq 0 ]]; then
          engine_match="$(prebuilt_match)"
        fi
      elif engine_strict; then
        fail "a release, CI or --strict-engine build bundles only the engine for its own key ${engine_key:0:12}, never a cached one"
      else
        cached="$(newest_cached_engine)" \
          || fail "no engine is cached in $engine_cache to fall back to; pass --framework <path> or --local-engine"
        framework="$cached/$framework_name"
        engine_match="nearest"
        if [[ $keyed_by_table -eq 1 ]]; then
          printf 'build-gpui-macos: WARNING: bundling the cached engine %s\n' "$(awk '{ print substr($1, 1, 12) " (" $2 ")"; exit }' "$cached/.complete")" >&2
        else
          printf 'build-gpui-macos: WARNING: bundling the cached engine %s instead of %s, the engine key of %s\n' \
            "$(awk '{ print substr($1, 1, 12) " (" $2 ")"; exit }' "$cached/.complete")" "${engine_key:0:12}" "$engine_commit" >&2
        fi
        printf 'build-gpui-macos: WARNING: its engine may not match this tree; a dev build only, never ship it (--strict-engine refuses this)\n' >&2
      fi
    fi
  fi
  framework="${framework%/}"
  [[ "$framework" == /* ]] || framework="$PWD/$framework"
  if [[ -d "$framework" ]]; then
    framework="$(cd "$framework" && pwd)"
  fi
  if [[ ! -x "$framework/Chromium Framework" ]]; then
    if [[ $dry -eq 1 ]]; then
      printf 'build-gpui-macos: warning: %s has no Chromium Framework binary\n' "$framework" >&2
    else
      fail "$framework has no Chromium Framework binary; pass --framework or --no-framework"
    fi
  fi
  if [[ $print_framework -eq 1 ]]; then
    printf '%s\n' "$framework"
    exit 0
  fi
fi
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$repo/Cargo.toml" | awk 'NR == 1')"
version="${version:-0.0.0}"
build_number="$(git -C "$repo" rev-list --count HEAD 2>/dev/null || echo 1)"
icon_source="$crate/resources/AppIcon.appiconset"
icon_cache="$target_dir/gpui-app-icon/AppIcon.icns"
ubo_vendor="$target_dir/gpui-ubo"
ubol_vendor="$target_dir/gpui-ubol-webkit"
hsts_vendor="$target_dir/gpui-hsts-preload"
ubo_settings="$crate/resources/extensions/ublock-lite-settings"

run() {
  if [[ $dry -eq 1 ]]; then
    printf '+'
    printf ' %q' "$@"
    printf '\n'
  else
    "$@"
  fi
}

say() {
  printf '==> %s\n' "$*"
}

build_icon() {
  if [[ -f "$icon_cache" && "$icon_cache" -nt "$icon_source/Contents.json" ]]; then
    return 0
  fi
  local iconset
  iconset="$(mktemp -d "${TMPDIR:-/tmp}/ardia-icon.XXXXXX")/AppIcon.iconset"
  mkdir -p "$iconset" "$(dirname "$icon_cache")"
  local png name
  for png in "$icon_source"/icon_*_1x.png "$icon_source"/icon_*_2x.png; do
    [[ -f "$png" ]] || continue
    name="$(basename "$png" .png)"
    case "$name" in
      *_1x) cp "$png" "$iconset/${name%_1x}.png" ;;
      *_2x) cp "$png" "$iconset/${name%_2x}@2x.png" ;;
    esac
  done
  iconutil -c icns "$iconset" -o "$icon_cache"
  rm -rf "$(dirname "$iconset")"
}

stop_cargo() {
  if [[ -n "${cargo_pid:-}" ]]; then
    kill -TERM "$cargo_pid" 2>/dev/null || true
    wait "$cargo_pid" 2>/dev/null || true
    cargo_pid=""
  fi
}

cleanup() {
  [[ $dry -eq 1 ]] && return 0
  wait
  if [[ -n "$staging_root" && -d "$staging_root" ]]; then
    rm -rf "$staging_root"
  fi
}
trap cleanup EXIT
trap 'stop_cargo; exit 130' INT
trap 'stop_cargo; exit 143' TERM

ubol_command=(env UBOL_VENDOR_DIR="$ubol_vendor" bash "$crate/resources/ubol-webkit.sh")
ubol_pid=""
hsts_command=(env HSTS_VENDOR_DIR="$hsts_vendor" bash "$crate/resources/hsts-preload.sh")
hsts_pid=""
ubo_command=(env UBO_VENDOR_DIR="$ubo_vendor" bash "$crate/resources/ubo.sh")
ubo_pid=""

wait_or_prepare() {
  local pid="$1"
  shift
  if [[ -n "$pid" ]]; then
    wait "$pid"
  else
    "$@"
  fi
}

cargo_pid=""
if [[ $skip_build -eq 0 ]]; then
  say "building ardia-app ($profile${rust_target:+, $rust_target})"
  . "$repo/scripts/lib/cargo-path.sh"
  ardia_cargo_on_path cargo rustup
  if [[ $dry -eq 0 ]] && command -v rustup >/dev/null; then
    ardia_use_rustup_toolchain "$repo" || fail "rustup couldn't name the cargo of the toolchain rust-toolchain.toml pins"
  elif [[ $dry -eq 0 && -n "$rust_target" ]]; then
    fail "rustup is required to add $rust_target and build with the toolchain rust-toolchain.toml pins (https://rustup.rs)"
  fi
  if [[ -n "$rust_target" ]] && command -v rustup >/dev/null; then
    installed_targets="$(cd "$repo" && rustup target list --installed 2>/dev/null || true)"
    if [[ $dry -eq 1 ]] || ! grep -qx "$rust_target" <<<"$installed_targets"; then
      run bash -c 'cd "$1" && rustup target add "$2"' rustup-target "$repo" "$rust_target"
    fi
  fi
  slot=()
  [[ -z "${CI:-}" && -x "$repo/scripts/agent/locked" ]] && slot=("$repo/scripts/agent/locked" cargo --wait 1500 --)
  link_fw=""
  if [[ $bundle_framework -eq 1 && -n "$framework" && -x "$framework/Chromium Framework" ]]; then
    link_fw="$framework/Chromium Framework"
  fi
  shader_choice="${GPUI_CHECKS_RUNTIME_SHADERS:-}"
  [[ "$runtime_shaders" != 1 ]] || shader_choice=1
  [[ -n "$shader_choice" ]] || ! engine_strict || shader_choice=0
  if GPUI_CHECKS_RUNTIME_SHADERS="$shader_choice" runtime_shaders_needed; then
    shader_features="$(cd "$repo" && runtime_shader_features ardia-app)" \
      || fail "cargo metadata failed, so the runtime_shaders features of ardia-app are unknown"
    [[ -z "$shader_features" ]] || read -r -a shader_flags <<<"$shader_features"
    cargo_flags+=(${shader_flags[@]+"${shader_flags[@]}"})
    printf 'build-gpui-macos: building with %s, so GPUI compiles its Metal shaders at launch\n' "${shader_flags[*]:-no runtime_shaders feature}" >&2
  fi
  deployment_target="${MACOSX_DEPLOYMENT_TARGET:-$(app_version_setting ARDIA_MIN_MACOS)}"
  [[ -n "$deployment_target" ]] || fail "version.env has no ARDIA_MIN_MACOS for the binaries to link for"
  if [[ $dry -eq 0 ]]; then
    "${ubol_command[@]}" &
    ubol_pid=$!
    "${hsts_command[@]}" &
    hsts_pid=$!
    "${ubo_command[@]}" &
    ubo_pid=$!
  fi
  build_app() (
    if [[ -n "${ARDIA_SWIFT_SHIMS:-}" ]]; then
      export PATH="$ARDIA_SWIFT_SHIMS:$PATH"
    fi
    if [[ $dry -eq 0 && -n "${GPUI_BUNDLE_MESSAGES:-}" ]]; then
      cargo_flags+=(--locked --message-format=json-render-diagnostics)
      exec >"$GPUI_BUNDLE_MESSAGES"
    fi
    run ${slot[@]+"${slot[@]}"} env ${empty_rustflags_unset[@]+"${empty_rustflags_unset[@]}"} CARGO_TARGET_DIR="$target_dir" ${release_rustflags[@]+"${release_rustflags[@]}"} ARDIA_LINK_CHROMIUM_FRAMEWORK="$link_fw" MACOSX_DEPLOYMENT_TARGET="$deployment_target" cargo "${cargo_flags[@]}" --manifest-path "$repo/Cargo.toml"
  )
  if [[ $dry -eq 0 && ( ( $release -eq 1 && $brand == release && ${ARDIA_DEFER_SIGNING:-0} == 1 ) || ( $release -eq 0 && -n "${CI:-}" && "${CI}" != false && "${CI}" != 0 ) ) ]]; then
    build_app &
    cargo_pid=$!
  else
    build_app
  fi
fi

stage_binary() {
  if [[ $dry -eq 0 && ! -x "$binary" ]]; then
    fail "$binary isn't built; drop --skip-build"
  fi
  has_arch_slice() {
    [[ " $(lipo -archs "$1" 2>/dev/null) " == *" $2 "* ]]
  }
  if [[ $dry -eq 0 && -n "$arch" ]]; then
    has_arch_slice "$binary" "$arch" || fail "$binary has no $arch slice ($(lipo -archs "$binary" 2>/dev/null || echo "not Mach-O"))"
    if [[ $bundle_framework -eq 1 && -x "$framework/Chromium Framework" ]]; then
      has_arch_slice "$framework/Chromium Framework" "$arch" || fail "$framework has no $arch slice: pass the $engine_cpu engine"
    fi
  fi
  if [[ $dry -eq 0 && $dev_fast -eq 0 ]]; then
    if command -v node >/dev/null; then
      premain_status=0
      node "$repo/scripts/release/gpui-premain-dylibs.mjs" "$binary" || premain_status=$?
      [[ $premain_status -ne 1 ]] ||
        fail "$binary loads a library from outside the OS before main(), which stalls a cold launch (scripts/release/gpui-premain-dylibs.mjs)"
      [[ $premain_status -eq 0 ]] ||
        printf 'build-gpui-macos: warning: the pre-main library check could not read %s (exit %s)\n' "$binary" "$premain_status" >&2
    else
      printf 'build-gpui-macos: warning: no node, so the pre-main library check (scripts/release/gpui-premain-dylibs.mjs) was skipped\n' >&2
    fi
  fi
  if [[ $dry -eq 1 ]] || ! cp -c "$binary" "$contents/MacOS/ardia" 2>/dev/null; then
    run cp "$binary" "$contents/MacOS/ardia"
  fi
  for shim in libardia_translate.dylib libardia_popovers.dylib; do
    shim_dylib="$(dirname "$binary")/$shim"
    if [[ -f "$shim_dylib" ]]; then
      run cp "$shim_dylib" "$contents/Frameworks/$shim"
    fi
  done
}

swap_lock_for() {
  local canonical="$1"
  [[ -d "$canonical" ]] && canonical="$(cd "$canonical" && pwd -P)"
  printf '/tmp/ardia-app-swap-%s.lockf' "$(printf '%s' "$canonical" | shasum -a 256 | cut -c1-16)"
}

swap_in_app() {
  local status=0 swap_lock
  swap_lock="$(swap_lock_for "$out")"
  run lockf -s -k -t 60 "$swap_lock" /bin/sh -c 'rm -rf "$1" && mv "$2" "$1"' swap-in-app "$app" "$staging" || status=$?
  [[ $status -ne 75 ]] || fail "another build has been replacing $app for a minute under $swap_lock; let it finish, then run again"
  [[ $status -eq 0 ]] || fail "could not replace $app with $staging (exit $status)"
}

say "assembling $app"
run mkdir -p "$out"
if [[ $dry -eq 1 ]]; then
  staging_root="$out/.ardia-app-partial.XXXXXX"
  run mktemp -d "$staging_root"
else
  staging_root="$(mktemp -d "$out/.ardia-app-partial.XXXXXX")"
fi
staging="$staging_root/Ardia.app"
contents="$staging/Contents"
run mkdir -p "$contents/MacOS" "$contents/Frameworks" "$contents/Resources"
if [[ -z "$cargo_pid" ]]; then
  stage_binary
fi
embed_webkit_rules() {
  if ! wait_or_prepare "$ubol_pid" "${ubol_command[@]}"; then
    printf 'build-gpui-macos: warning: the WebKit content rules could not be built; WebKit tabs have no ad blocking\n' >&2
  elif [[ -f "$ubol_vendor/rules/rulesets.json" ]]; then
    rsync -a --delete "$ubol_vendor/rules/" "$contents/Resources/ContentRules/"
  fi
  if ! wait_or_prepare "$hsts_pid" "${hsts_command[@]}"; then
    printf 'build-gpui-macos: warning: the HSTS preload list could not be built; WebKit tabs upgrade only known hosts\n' >&2
  elif [[ -d "$hsts_vendor/hosts" ]]; then
    rsync -a --delete "$hsts_vendor/hosts/" "$contents/Resources/HSTS/"
  fi
}
if [[ $dry -eq 1 ]]; then
  run "${ubol_command[@]}"
  run rsync -a --delete "$ubol_vendor/rules/" "$contents/Resources/ContentRules/"
  run "${hsts_command[@]}"
  run rsync -a --delete "$hsts_vendor/hosts/" "$contents/Resources/HSTS/"
else
  embed_webkit_rules
fi
if [[ $dry -eq 1 ]]; then
  run sed -e "s/@VERSION@/$version/" -e "s/@BUILD@/$build_number/" "$crate/resources/Info.plist"
else
  sed -e "s/@VERSION@/$version/" -e "s/@BUILD@/$build_number/" "$crate/resources/Info.plist" >"$contents/Info.plist"
  plutil -lint "$contents/Info.plist" >/dev/null
  printf 'APPL????' >"$contents/PkgInfo"
fi
if [[ -n "$engine_match" ]]; then
  run plutil -replace ArdiaEngineMatch -string "$engine_match" "$contents/Info.plist"
fi
styled_icon_dir="$repo/crates/ardia-app/resources"
styled_icon_stamp() {
  local name=$1 src="$styled_icon_dir/$1.icon" sdk_ver="" actool_ver="" dev_dir file_hashes
  dev_dir="$(xcode-select -p 2>/dev/null || true)"
  if [[ -n "$dev_dir" && -f "$dev_dir/../version.plist" ]]; then
    sdk_ver="$(plutil -extract ProductBuildVersion raw "$dev_dir/../version.plist" 2>/dev/null || true)"
  fi
  if [[ -z "$sdk_ver" ]]; then
    actool_ver="$(xcrun actool --version 2>/dev/null || true)"
    if [[ -n "$actool_ver" ]]; then
      sdk_ver="$(printf '%s\n' "$actool_ver" | shasum -a 256 | awk '{ print $1 }')"
    fi
  fi
  [[ -n "$sdk_ver" ]] || return 1
  file_hashes="$(cd "$src" && find . -type f -print0 | LC_ALL=C sort -z | xargs -0 shasum -a 256)" || return 1
  [[ -n "$file_hashes" ]] || return 1
  printf 'xcode=%s\n%s\n' "$sdk_ver" "$file_hashes" | shasum -a 256 | awk '{ print $1 }'
}
compile_styled_icon() {
  local name=$1 cache_root cache_dir cache_stage stale stamp into
  cache_root="$target_dir/gpui-app-icon/styled/$name"
  stamp="$(styled_icon_stamp "$name" 2>/dev/null || true)"
  cache_dir="$cache_root/$stamp"
  if [[ -n "$stamp" && -f "$cache_dir/Assets.car" && -f "$cache_dir/$name.icns" ]]; then
    if cp "$cache_dir/Assets.car" "$cache_dir/$name.icns" "$contents/Resources/"; then
      return 0
    fi
  fi
  into="$(mktemp -d "${TMPDIR:-/tmp}/ardia-styled-icon.XXXXXX")" || return 1
  if xcrun actool --compile "$into" --app-icon "$name" --platform macosx \
    --minimum-deployment-target 12.0 --output-partial-info-plist "$into/partial.plist" \
    "$styled_icon_dir/$name.icon" >/dev/null 2>&1 &&
    [[ -f "$into/Assets.car" && -f "$into/$name.icns" ]] &&
    cp "$into/Assets.car" "$into/$name.icns" "$contents/Resources/"; then
    if [[ -n "$stamp" ]]; then
      mkdir -p "$cache_root"
      cache_stage="$(mktemp -d "$cache_root/.stage.XXXXXX" 2>/dev/null || true)"
      if [[ -n "$cache_stage" ]]; then
        if [[ ! -e "$cache_dir" ]] && cp "$into/Assets.car" "$into/$name.icns" "$cache_stage/" && mv -n "$cache_stage" "$cache_dir" 2>/dev/null && [[ ! -d "$cache_stage" ]]; then
          for stale in "$cache_root"/*; do
            if [[ -d "$stale" && "$stale" != "$cache_dir" ]]; then rm -rf "$stale"; fi
          done
        else
          rm -rf "$cache_stage"
        fi
      fi
    fi
    rm -rf "$into"
    return 0
  fi
  rm -f "$contents/Resources/Assets.car"
  [[ "$name" == AppIcon ]] || rm -f "$contents/Resources/$name.icns"
  rm -rf "$into"
  return 1
}
if [[ "$brand" == dev ]]; then
  styled_icon=AppIcon-Dev
  run plutil -replace CFBundleName -string "Ardia Dev" "$contents/Info.plist"
  run plutil -replace CFBundleDisplayName -string "Ardia Dev" "$contents/Info.plist"
  app_name="Ardia Dev"
else
  styled_icon=AppIcon
  app_name=Ardia
fi
run cp "$crate/resources/Ardia.sdef" "$contents/Resources/Ardia.sdef"
if [[ $dry -eq 0 ]]; then
  xmllint --noout "$contents/Resources/Ardia.sdef"
fi
if [[ -d "$icon_source" ]]; then
  if [[ $dry -eq 1 ]]; then
    run iconutil -c icns "<AppIcon.iconset from $icon_source>" -o "$icon_cache"
  else
    build_icon
  fi
  run cp "$icon_cache" "$contents/Resources/AppIcon.icns"
fi
if [[ $dry -eq 1 ]]; then
  run xcrun actool --compile "<a temporary folder>" --app-icon "$styled_icon" "$styled_icon_dir/$styled_icon.icon"
elif [[ -d "$styled_icon_dir/$styled_icon.icon" ]] && compile_styled_icon "$styled_icon"; then
  plutil -replace CFBundleIconFile -string "$styled_icon" "$contents/Info.plist"
  plutil -replace CFBundleIconName -string "$styled_icon" "$contents/Info.plist"
else
  printf 'build-gpui-macos: warning: %s.icon could not be compiled (actool); the app keeps a flat icon that ignores the Dark, Clear and Tinted icon styles\n' "$styled_icon" >&2
fi


embed_ublock() {
  local extensions="$contents/Resources/Extensions"
  if ! wait_or_prepare "$ubo_pid" "${ubo_command[@]}"; then
    [[ "$require_ubo_seed" != 1 ]] || fail "uBlock Origin could not be prepared, and --require-ubo-seed needs a seeded content blocker"
    printf 'build-gpui-macos: warning: uBlock Origin could not be prepared; the app has no content blocker\n' >&2
    return 0
  fi
  if [[ ! -f "$ubo_vendor/ubo/ext/manifest.json" ]]; then
    [[ "$require_ubo_seed" != 1 ]] || fail "$ubo_vendor/ubo/ext is not a prepared uBlock Origin, and --require-ubo-seed needs a seeded content blocker"
    return 0
  fi
  mkdir -p "$extensions"
  rsync -a --delete "$ubo_vendor/ubo/ext/" "$extensions/ublock/"
  if [[ "$require_ubo_seed" == 1 ]]; then
    command -v node >/dev/null || fail "--require-ubo-seed checks the seed with node, and node is not on PATH"
    node "$repo/scripts/ubo/seed.mjs" --check --blocker "$extensions/ublock" >/dev/null \
      || fail "the bundled uBlock Origin has no seed for this build; restore the seeded directory Linux CI saves (.github/actions/ubo-seed-restore) or seed it with scripts/ubo/seed.mjs"
  fi
  (cd "$extensions/ublock" && find . -type f ! -path './_metadata/*' -print0 | LC_ALL=C sort -z \
    | xargs -0 shasum -a 256 | shasum -a 256 | cut -d' ' -f1) >"$extensions/ublock.fingerprint"
  rsync -a --delete "$ubo_settings/" "$extensions/ublock-lite-settings/"
}

if [[ $dry -eq 1 ]]; then
  run "${ubo_command[@]}"
  run rsync -a --delete "$ubo_vendor/ubo/ext/" "$contents/Resources/Extensions/ublock/"
else
  embed_ublock
fi

if [[ $bundle_framework -eq 1 ]]; then
  if [[ $link -eq 1 ]]; then
    say "linking $framework"
    run ln -s "$framework" "$contents/Frameworks/$framework_name"
  else
    say "cloning $framework"
    if [[ $dry -eq 1 ]]; then
      run cp -cR "$framework" "$contents/Frameworks/$framework_name"
    elif ! cp -cR "$framework" "$contents/Frameworks/$framework_name" 2>/dev/null; then
      rm -rf "$contents/Frameworks/$framework_name"
      cp -R "$framework" "$contents/Frameworks/$framework_name"
    fi
    if [[ $dry -eq 0 ]]; then
      for helper in "$contents/Frameworks/$framework_name"/Versions/Current/Helpers/*"Alerts).app"; do
        [[ -f "$helper/Contents/Info.plist" ]] || continue
        plutil -replace CFBundleName -string "$app_name" "$helper/Contents/Info.plist"
        plutil -replace CFBundleDisplayName -string "$app_name" "$helper/Contents/Info.plist"
      done
    fi
  fi
fi

if [[ -n "$cargo_pid" ]]; then
  wait "$cargo_pid"
  cargo_pid=""
  stage_binary
fi

if [[ $dry -eq 1 ]] || ! otool -l "$contents/MacOS/ardia" | grep "@executable_path/../Frameworks" >/dev/null; then
  run install_name_tool -add_rpath "@executable_path/../Frameworks" "$contents/MacOS/ardia"
fi

if [[ ${ARDIA_DEFER_SIGNING:-0} == 1 && $brand == release && $release -eq 1 ]]; then
  say "deferring archive signing"
elif [[ $link -eq 1 && $bundle_framework -eq 1 ]]; then
  say "signing only the binary (the framework is linked, not bundled)"
  run codesign --force --sign - "$contents/MacOS/ardia"
else
  say "signing ad hoc"
  run codesign --force --deep --sign - "$staging"
  run codesign --force --sign - --entitlements "$crate/resources/Ardia.entitlements" "$staging"
  run codesign --verify --deep --strict "$staging"
fi

swap_in_app
run rmdir "$staging_root"
say "ready: $app"

#!/usr/bin/env bash
# Checks or lints the GPUI crates for Linux x64 or Windows x64 from a Mac, without linking or running anything.
#
#   scripts/gpui-cross-check.sh linux|windows [check|clippy] [cargo arguments]...
#
# check (the default) runs cargo check --workspace --all-targets; clippy runs the GPUI crates clippy step of
# scripts/gpui-checks.sh. Extra arguments go to cargo. CARGO_TARGET_DIR is honoured.
# Needs: rustup's llvm-tools component, cargo-xwin (Windows), zig and cargo-zigbuild (Linux).
# Tests still run only in CI (.github/workflows/gpui.yml), on real Linux and Windows runners.
set -euo pipefail
case "${1:-}" in -h | --help | "") awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;; esac
repo="$(cd "$(dirname "$0")/.." && pwd -P)"
cd "$repo"
platform="$1"
shift
step="check"
case "${1:-}" in check | clippy) step="$1"; shift ;; esac
crates=(-p ardia-app -p ardia-app-host -p ardia-state -p ardia-sync-merge -p ardia-omnibox -p ardia-content-rules -p ardia-engine -p ardia-engine-ipc -p ardia-ui -p ardia-theme -p ardia-telemetry -p ardia-profile -p ardia-shell -p ardia-import-readers -p ardia-fs -p ardia-platform -p ardia-sync -p ardia-webkit -p ardia-storage)
if [ "$step" = clippy ]; then
  args=(--locked --no-deps "${crates[@]}" --all-targets "$@" -- -D warnings)
else
  args=(--locked --workspace --all-targets "$@")
fi
need() { command -v "$1" >/dev/null || { echo "gpui-cross-check: $1 is missing ($2)" >&2; exit 69; }; }
tools="$(mktemp -d "${TMPDIR:-/tmp}/gpui-cross.XXXXXX")"
trap 'rm -rf "$tools"' EXIT
llvm_bin="$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | sed -n 's/^host: //p')/bin"
[ -x "$llvm_bin/llvm-ar" ] || { echo "gpui-cross-check: run rustup component add llvm-tools" >&2; exit 69; }
case "$platform" in
  windows)
    need cargo-xwin "cargo install cargo-xwin --locked"
    ln -s "$llvm_bin/llvm-ar" "$tools/llvm-lib"
    ln -s "$llvm_bin/llvm-ar" "$tools/llvm-ar"
    ln -s "$llvm_bin/rust-lld" "$tools/lld-link"
    printf '#!/bin/bash\nexec /usr/bin/clang --driver-mode=cl "$@"\n' > "$tools/clang-cl"
    printf '#!/bin/bash\nfor a in "$@"; do [ "$a" = "/?" ] && { echo "Resource Converter no-preprocess"; exit 0; }; done\nwhile [ $# -gt 0 ]; do [ "$1" = /fo ] && { : > "$2"; exit 0; }; shift; done\n' > "$tools/llvm-rc"
    chmod +x "$tools/clang-cl" "$tools/llvm-rc"
    PATH="$tools:$PATH" cargo xwin "$step" --target x86_64-pc-windows-msvc "${args[@]}"
    ;;
  linux)
    need zig "brew install zig"
    need cargo-zigbuild "cargo install cargo-zigbuild --locked"
    zigbuild="$(command -v cargo-zigbuild)"
    zig_env="export CARGO_ZIGBUILD_ZIG_COMMAND='$(command -v zig)' CARGO_ZIGBUILD_ZIG_VERSION='$(zig version)' CARGO_ZIGBUILD_RUSTC_VERSION='$(rustc -V | cut -d' ' -f2)'"
    printf '#!/bin/sh\n%s\nexec "%s" zig cc -- -g -fno-sanitize=all -target x86_64-linux-gnu "$@"\n' "$zig_env" "$zigbuild" > "$tools/zigcc"
    printf '#!/bin/sh\n%s\nexec "%s" zig c++ -- -g -fno-sanitize=all -target x86_64-linux-gnu "$@"\n' "$zig_env" "$zigbuild" > "$tools/zigcxx"
    printf '#!/bin/sh\n%s\nexec "%s" zig ar -- "$@"\n' "$zig_env" "$zigbuild" > "$tools/zigar"
    chmod +x "$tools/zigcc" "$tools/zigcxx" "$tools/zigar"
    RUST_FONTCONFIG_DLOPEN=1 CC_x86_64_unknown_linux_gnu="$tools/zigcc" CXX_x86_64_unknown_linux_gnu="$tools/zigcxx" \
      AR_x86_64_unknown_linux_gnu="$tools/zigar" cargo "$step" --target x86_64-unknown-linux-gnu "${args[@]}"
    ;;
  *) echo "gpui-cross-check: no platform '$platform' (linux, windows)" >&2; exit 64 ;;
esac

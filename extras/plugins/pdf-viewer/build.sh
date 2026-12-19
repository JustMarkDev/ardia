#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../../.." && pwd)"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$repo/target/opus-darkline-engine}"
profile="${ARDIA_DARKLINE_PROFILE:-release}"
profile_dir="$profile"
if [ "$profile" = "dev" ]; then
  profile_dir="debug"
fi

suffix=""
case "$(uname -s 2>/dev/null || true)" in
  MINGW* | MSYS* | CYGWIN*) suffix=".exe" ;;
esac
if [ "${OS:-}" = "Windows_NT" ]; then
  suffix=".exe"
fi
binary="ardia-darkline$suffix"

started=$(date +%s)
cargo build --manifest-path "$here/engine/Cargo.toml" -p ardia-darkline --profile "$profile" --locked
mkdir -p "$here/bin"
cp "$CARGO_TARGET_DIR/$profile_dir/$binary" "$here/bin/$binary.tmp"
mv -f "$here/bin/$binary.tmp" "$here/bin/$binary"
finished=$(date +%s)

size=$(wc -c < "$here/bin/$binary" | tr -d ' ')
printf 'ardia-darkline: %s (%s bytes, %ss)\n' "$here/bin/$binary" "$size" "$((finished - started))"

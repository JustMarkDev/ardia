#!/usr/bin/env bash
set -euo pipefail

archive="${1:?missing archive}"
sdk="${2:?missing Sparkle SDK}"
. "$(dirname "$0")/lib.sh"
arch="$(mac_arch)"
app="$archive/Products/Applications/Ardia.app"
dsym="$archive/dSYMs/Ardia.app.dSYM"
ditto "$sdk/Sparkle.framework" "$app/Contents/Frameworks/Sparkle.framework"
codesign --verify --deep --strict "$app/Contents/Frameworks/Sparkle.framework" || die "Sparkle.framework's own signature doesn't verify"

codesign --remove-signature "$app/Contents/MacOS/Ardia" 2>/dev/null || true
strip "$app/Contents/MacOS/Ardia" || die "strip failed on Contents/MacOS/Ardia"
if [ "$arch" = arm64 ]; then
  eh_frame="$(size -m "$app/Contents/MacOS/Ardia" 2>/dev/null | awk '/Section __eh_frame:/ && !found { print $3; found = 1 }')"
  [ "${eh_frame:-0}" -le $((1024 * 1024)) ] \
    || die "Contents/MacOS/Ardia carries ${eh_frame} bytes of DWARF __eh_frame, not compact unwind: build-gpui-macos.sh --release's unwind flags didn't apply (is RUSTFLAGS or CARGO_ENCODED_RUSTFLAGS set?), which leaves ~9 MB more for Gatekeeper to scan on the first launch after an update (#8235)"
fi
binary_uuids="$(dwarfdump --uuid "$app/Contents/MacOS/Ardia" | awk '{ print $2 }' | sort)"
dsym_uuids="$(dwarfdump --uuid "$dsym/Contents/Resources/DWARF/Ardia" | awk '{ print $2 }' | sort)"
[ -n "$binary_uuids" ] && [ "$binary_uuids" = "$dsym_uuids" ] || die "the dSYM ($dsym_uuids) isn't the executable's ($binary_uuids)"

[ "${3:-}" != --developer-id ] || exit 0
echo "==> Sign ad hoc (the sign phase signs it Developer ID)"
codesign --force --sign - "$app"
codesign --verify --strict "$app" || die "the archived GPUI app doesn't verify"

#!/bin/bash
set -euo pipefail
V=$(cd "$(dirname "$0")/.." && pwd)
R=$(cd "$V/../.." && pwd)
NM=$V/node_modules
[ -d "$NM/allo-font" ] && [ -d "$NM/@fontsource-variable/martian-mono" ] || (cd "$V" && pnpm install)
mkdir -p "$V/public/fonts" "$V/public/brand" "$V/public/shots"
cp "$NM/allo-font/fonts/webfonts/AlloVariableFriendly.woff2" "$V/public/fonts/allo-variable.woff2"
cp "$NM/@fontsource-variable/martian-mono/files/martian-mono-latin-wdth-normal.woff2" "$V/public/fonts/martian-mono-variable.woff2"
ICON="$R/crates/ardia-app/resources/AppIcon.icon"
ICTOOL="/Applications/Xcode.app/Contents/Applications/Icon Composer.app/Contents/Executables/ictool"
if [ -x "$ICTOOL" ]; then
  "$ICTOOL" "$ICON" --export-image --output-file "$V/public/brand/app-icon.png" --platform macOS --rendition Default --width 512 --height 512 --scale 2 --design-generation 27 >/dev/null
  "$ICTOOL" "$ICON" --export-image --output-file "$V/public/brand/app-icon-dark.png" --platform macOS --rendition Dark --width 512 --height 512 --scale 2 --design-generation 27 >/dev/null
else
  cp "$R/crates/ardia-app/resources/AppIcon.appiconset/icon_512x512_2x.png" "$V/public/brand/app-icon.png"
  cp "$R/crates/ardia-app/resources/AppIcon.appiconset/icon_512x512_2x.png" "$V/public/brand/app-icon-dark.png"
fi
cp "$ICON/Assets/back-light.png" "$V/public/brand/back.png"
cp "$ICON/Assets/front-light.png" "$V/public/brand/front.png"
cp "$ICON/Assets/sun-light.png" "$V/public/brand/sun.png"
cp "$ICON/Assets/back-dark.png" "$V/public/brand/back-dark.png"
cp "$ICON/Assets/front-dark.png" "$V/public/brand/front-dark.png"
cp "$ICON/Assets/sun-dark.png" "$V/public/brand/sun-dark.png"
cp "$R/apps/site/src/assets/ardia-mark.png" "$V/public/brand/mark.png"
cp "$R/apps/site/src/assets/ardia-mark.svg" "$V/public/brand/mark.svg"
cp "$R/apps/site/src/assets/shots/"*.webp "$V/public/shots/"
swift "$V/scripts/cursor.swift" "$V/public/brand" >/dev/null
ffmpeg -nostdin -v error -y -i "$V/public/launch/daybreak.mp4" \
  -vf "select='eq(n,520)+eq(n,590)+eq(n,660)',crop=2172:1560:522:20" \
  -fps_mode vfr -frames:v 3 "$V/public/shots/daybreak-%d.png"
echo "Prepared fonts, winter brand assets, captures, and cursors in $V/public"

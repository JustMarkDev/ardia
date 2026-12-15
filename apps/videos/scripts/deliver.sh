#!/bin/bash
set -euo pipefail
V=$(cd "$(dirname "$0")/.." && pwd)
cd "$V"
node scripts/check-design.mjs
id=$1
mkdir -p out
work=$(mktemp -d "$V/out/render.XXXXXX")
trap 'echo "Incomplete render kept in $work" >&2' EXIT
pnpm exec remotion render "${VIDEOS_ENTRY:-src/index.ts}" "$id" "$work/picture.mp4" \
  --scale=2 --image-format=png --color-space=bt709 --audio-codec=pcm-16 \
  --separate-audio-to="$work/mix.wav" --crf=14 --concurrency=6
duration=$(ffprobe -v error -select_streams v:0 -show_entries stream=duration -of csv=p=0 "$work/picture.mp4")
ffmpeg -nostdin -v error -i "$work/picture.mp4" -i "$work/mix.wav" \
  -map 0:v -map 1:a -c:v copy -c:a aac -b:a 256k -t "$duration" -movflags +faststart "$work/master.mp4"
ffmpeg -nostdin -v error -i "$work/master.mp4" -vf "scale=1920:1080:flags=lanczos" \
  -c:v libx264 -pix_fmt yuv420p -crf 15 -movflags +faststart -c:a copy "$work/web.mp4"
node scripts/check-delivery.mjs "$work/master.mp4" "$work/web.mp4"
mv "$work/master.mp4" "out/$id.mp4"
mv "$work/web.mp4" "out/$id-1080p.mp4"
trap - EXIT
rm "$work/picture.mp4" "$work/mix.wav"
rmdir "$work"

#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
mkdir -p out
node scripts/check-design.mjs
panorama=public/nocturne/impasto.jpg
name=nightly-0251n6
clip=public/nocturne/containers.mp4
export ARDIA_COMPARE=0
if [[ ${1:-} == compare ]]; then
  export ARDIA_COMPARE=1
  clip=public/nocturne/comparison.mp4
  name=$name-comparison
fi
work=$(mktemp -d out/nocturne.XXXXXX)
trap 'rm -rf "$work"' EXIT
swiftc -O scripts/nocturne/main.swift -o "$work/nocturne-render"
encode=(-c:v libx264 -preset veryfast -crf 15 -pix_fmt yuv420p -colorspace bt709 -color_primaries bt709 -color_trc bt709 -movflags +faststart)
ffmpeg -v error -i "$clip" -vf "select=eq(n\,535)" -frames:v 1 "$work/after.png"
ffmpeg -v error -i "$clip" -pix_fmt bgra -f rawvideo - |
  "$work/nocturne-render" 3840 "$panorama" "$work/after.png" |
  ffmpeg -v error -y -f rawvideo -s 3840x2160 -pix_fmt bgra -framerate 60 -i - -i public/launch/daybreak.wav -vf scale=out_color_matrix=bt709 "${encode[@]}" -c:a aac -b:a 256k -t 14.85 "$work/$name.mp4"
ffmpeg -v error -y -i "$work/$name.mp4" -vf scale=1920:1080:flags=lanczos "${encode[@]}" -c:a copy "$work/$name-1080p.mp4"
node scripts/check-delivery.mjs "$work/$name.mp4" "$work/$name-1080p.mp4"
ffmpeg -v error -y -ss 0.5 -i "$work/$name.mp4" -frames:v 1 "$work/$name.png"
[[ $(ffprobe -v error -select_streams v:0 -show_entries stream=nb_frames -of csv=p=0 "$work/$name.mp4") == 891 ]]
mv "$work/$name.mp4" "$work/$name-1080p.mp4" "$work/$name.png" out/

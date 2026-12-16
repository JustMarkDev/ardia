# Ardia Videos

Read [DESIGN.md](DESIGN.md) before planning a shoot.

```sh
pnpm -C apps/videos install
pnpm -C apps/videos prepare-assets
pnpm -C apps/videos typecheck
pnpm -C apps/videos render daybreak
pnpm -C apps/videos render winter-changelog
```

Run `pnpm -C apps/videos studio` to edit the Remotion compositions. Install FFmpeg with ffprobe for delivery. The renderer uses lossless PNG frames and writes two 60 fps Rec. 709 exports under `apps/videos/out/`.

- `<id>.mp4` is the 3840 × 2160 master.
- `<id>-1080p.mp4` is a 1920 × 1080 copy downsampled from the master for playback and review.

The delivery script renders a separate PCM mix and limits the AAC encode to the picture duration to avoid extra padding. It checks both files before replacing the previous exports. A failed export leaves its intermediates in the printed work directory. For a silent copy use `ffmpeg -i out/<id>.mp4 -c:v copy -an -movflags +faststart out/<id>-silent.mp4`.

## Painted nightly

Run `pnpm -C apps/videos render:comparison` for the .5 and .6 comparison film. Use `pnpm -C apps/videos render:nightly` for the .6 highlights on a Metal Mac with Swift and FFmpeg after preparing assets. The output is `out/nightly-0251n6-comparison.mp4` or `out/nightly-0251n6.mp4`, its 1080p copy and a PNG still. The continuous take uses the [Summit photograph](https://images.unsplash.com/photo-1483728642387-6c3bdd6c93e5) in a sample journal and a brush-painted treatment of the same landscape around the window. Music comes from Daybreak.

For a new edition update the recording, captions and release number together. From this directory regenerate the supplied title texture with `uv run --with pillow --with fonttools --with brotli scripts/nocturne/titles.py`. Adjust the camera and light in `scripts/nocturne/paint.metal`. The current timeline uses 891 frames at 60 fps with a 2720 × 1600 source. The title atlas uses Apple Symbols on macOS for shortcut glyphs. Record pointer samples in `public/nocturne/moves.json` as ordered triples of frame, x and y in window points. Save the old preview as `public/nocturne/before.png` using the source crop 660 × 270 at (670, 666). The renderer extracts the new preview from frame 535 as a PNG and samples that same region. Set the export name in `scripts/nocturne/render.sh`.

## Earlier launch films

[Daybreak](src/videos/daybreak/index.tsx) follows a search across open tabs, an expanding folder and a sidebar collapse. It uses [FilmCamera](src/components/FilmCamera.tsx) for continuous framing within a take. Each key sets a local frame, left, top and width. Repeat the position at two frames to hold the camera between them. Overlap sequences only for the frames needed by a transition.

The [Daybreak recording](public/launch/daybreak.mp4) uses a scratch window with sample pages and the same traffic light crop as the winter film. The three editorial panels come from frames 520, 590 and 660. Run `prepare-assets` after changing footage. The [score](public/launch/daybreak.wav) follows the typed letters, result selection, three entrances and the logo. Additional Unsplash photography includes [Nightfall](https://images.unsplash.com/photo-1519681393784-d120267933ba) and [Summit](https://images.unsplash.com/photo-1483728642387-6c3bdd6c93e5).

Use [winter-changelog](src/videos/winter-changelog/index.tsx) as the example. A folder with an `index.tsx` under `src/videos/` registers automatically. Pass one recording, a closing line and a shot list to `productDemoChangelog`. Source frames start at zero and the end is exclusive. Each pose specifies left, top and width on the 1920 × 1080 design canvas, then yaw and roll in degrees. A settle interval confines a move to those local frames. Omit the caption for uninterrupted footage.

[The winter recording](public/launch/winter.mp4) shows an isolated Ardia window with staged travel pages. The traffic lights come from the same take before macOS displayed its capture indicator. The edit trims the loading flash from Peek. Page photography comes from Unsplash under the [Unsplash License](https://unsplash.com/license) — [Field notes](https://images.unsplash.com/photo-1469474968028-56623f02e42e), [Winter walks](https://images.unsplash.com/photo-1477601263568-180e2c6d046e) and [Lake Braies](https://images.unsplash.com/photo-1470770841072-f978cf4d019e).

The optional `score` field accepts a local path under `public/` for both templates. The [original winter score](public/launch/winter.wav) uses soft keys, glass tones and a bass pulse. Its cues follow the tab change, Peek, Split View, the divider and the mark. Compose to the cut and leave room for the end of the last note.

## Archived paired recordings

`productChangelog` plays actions sequentially at the same crop. For every UI difference set `stillAt` in the capture spec to the number of seconds after each trimmed clip starts. Both generators extract matching PNGs using `cam` in window points. Set `showAction` to true to keep the sequential interaction before the three-second still comparison. Inspect both PNGs for the same interaction state before rendering. The historical fixes compositions need local footage. Set `BEFORE_APP` and `AFTER_APP` to the respective scratch builds and run the matching film script from `scripts/fixes/`, then run `python3 gen.py fixes-0251n6` with the matching ID. Keep `FIXES_SCRATCH` consistent across both commands. Generated captures go under ignored `public/footage/`. Check the session geometry against each scene’s input coordinates before filming.

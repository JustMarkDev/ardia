# Ardia launch films

## Approved launch style

Use the [nightly.6 comparison film](../site/public/release-videos/fixes-0251n6.mp4) as the visual reference for every Ardia demo, changelog and launch film. Review the tab switch at 4.8 seconds, shortcut at 6.2 seconds, hover at 7.9 seconds and still comparison at 10.2 seconds. The site copy is silent. Render the 4K60 master with sound using `pnpm -C apps/videos render:comparison`.

Start with a decision someone makes in Ardia and follow it through to the result. Frame one real browser window against an oil-painted landscape. Keep the default profile’s plum glass visible. Let the camera move from a wide view into a detail and back as the light changes around it. Leave out black stages, monitor hardware, title slides and overlines.

Vary the landscape, camera path and score to suit the feature. Carry forward the continuous window, glass cursor halo, soft focus glow and matched stills. Check new treatments against the reference at half size and add reusable improvements to the shared system.

## Capture

Use the shared demo look in `scripts/fixes/demo-look.json` and `DEMO_SETTINGS` in `scripts/fixes/sessions-lib.mjs`. These are the default profile’s appearance values saved for isolated shoots. The dark appearance gives the sidebar its muted plum grain, translucent tiles and warm graphite edge. Use the sidebar address field and the top New Tab row. Older regression scenes with fixed coordinates retain their original toolbar geometry.

Record a hidden scratch window at 2× with `scripts/demo-rec.swift`. Include the composited window for glass. A frame tap can lose the backdrop and leave the sidebar black. Inspect the first frame before continuing. Seed sample pages, tabs and folders. Never film personal data.

## Nightly films

Hold one browser window and one page in a continuous take. Move closer to the control and vary perspective between actions. Keep the camera steady during input. Let the surrounding painting move in parallax and change light with the theme. Keep paint off the browser. Leave out hardware, display bezels and reverse product shots.

Show one change at a time. Keep interactions at recorded speed. When slowing a detail for inspection, show the playback rate beside the version on both passes. Show behavior sequentially at matching coordinates. For every UI change, hold two PNG details side by side at identical scale, crop and interaction state. Put Before on the left and After on the right. Set the labels larger than the versions, outside the images. When a feature changes both behavior and appearance, show the action first and settle on the still pair. Never play moving footage side by side.

Track the recorded pointer hotspot in browser coordinates so the halo stays aligned through zoom and perspective. Let a clear glass rim catch the light around the cursor and diffuse a soft glow over the active control. Keep the text sharp. Avoid boxes around controls. Show the actual shortcut at keydown and fade it after the result.

Keep the same window visible through all motion. Avoid scene cuts, title cards, wipes and synthetic clicks. Let brief sentence-case Allo captions occupy the space beside the window. Use Martian Mono for the release number.

Check the latest published tag against the build in the recording. A pending release note can be ahead of the available build. In 0.2.51-nightly.6 the Work and Personal tabs share a URL and use separate container cookies. Switch at frames 201 and 297, hover Work from 394 to 535, then hover the address field from 626 to 713. The page and account names are fixtures. The glass, preview card and bookmark action come from the browser.

## Sound and resolution

Write down the frame of each action and result before scoring. A quiet pickup can lead the eye to a control. Reserve the strongest chord for the result. Keep the story readable on mute. Check the encoded mix for clipping and sync.

Render at 2× with PNG intermediates for Remotion or a raw 4K frame stream for Metal. Capture at the highest available native scale and frame close shots at capture time where possible. A 4K export preserves vector lettering and fine grain but cannot recover missing detail in an enlarged recording. Use the 1080p or 4K file for reviews.

## Review

Inspect the encoded MP4 at each cut and each interaction. Check the selected tab, popup contents, pointer alignment, divider motion and final frame. Reject loading flashes, doubled cursors, missing glass, clipped labels and transitions that cover the action. Check typography at half size.

## Evolving the system

Start every film from a shared template. The Remotion templates and the painted Metal renderer share the palette, frame radius, canvas and font sources in `src/design/system.json`. Keep timing helpers in `src/design/motion.ts` and reusable camera or typography behavior in a component or native renderer. Keep copy, captured actions and shot timing with the film.

When a release calls for a new treatment, add it to the system in the same change. Explain the visual problem here, update the example that uses it and check a previous film at the same time. Regenerate the native title atlas after a font or caption change. Review a wide frame, a close interaction and the return to the full window. Preserve the original recording and published exports unless replacing one intentionally.

The painted comparison changes from nightly.5 to nightly.6 at frame 238. At 352, Option–Command–Up selects the previous tab. The pointer settles on Work at 444. The preview expands into two stills held from frames 574 through 664, then returns to the same window. Omit a comparison if both builds behave and look the same.

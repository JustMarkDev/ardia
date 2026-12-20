<p align="center">
  <img src="apps/site/src/assets/app-icon.png" width="128" height="128" alt="Ardia's app icon">
</p>

<h1 align="center">Touch grass.</h1>

<p align="center">
  Arc’s sidebar and Dia’s polish on real Chromium.<br>
  Free and open source. Full uBlock Origin built in. Zero built-in AI — bring your own agent with <code>ardia</code> CLI.
</p>

<h3 align="center">
  <a href="https://github.com/ardia-browser/ardia/releases/download/v0.2.52/Ardia-0.2.52.dmg">Download Ardia 0.2.52 for Mac</a> · <a href="https://ardia.dev/downloads/">Windows, Linux, iPhone &amp; Android</a>
</h3>

<p align="center">
  196 MB DMG · macOS 14 Sonoma or later · Apple Silicon · Notarized by Apple<br>
  Like your paint wet? <a href="https://ardia.dev/nightly">The nightly</a> has every fix the day it’s made, smudges and all.<br>
  Homebrew: <code>brew install ardia-browser/tap/ardia</code> · nightly: <code>brew install ardia-browser/tap/ardia@nightly</code><br>
  Also on: <a href="https://ardia.dev/downloads/">Windows (x64 &amp; Arm64)</a> · <a href="https://ardia.dev/downloads/">Linux (x86-64 &amp; Arm64)</a> · <a href="https://testflight.apple.com/join/yXHasDmr">iPhone (TestFlight)</a> · <a href="https://github.com/ardia-browser/ardia/releases/download/android-v1.0.2/Ardia-1.0.2.apk">Android (APK)</a><br>
  <a href="https://ardia.dev">ardia.dev</a> · <a href="https://ardia.dev/arc/">Moving from Arc</a> · <a href="https://ardia.dev/cli/">CLI for Claude Code &amp; Codex</a> · <a href="https://ardia.dev/benchmarks/">Benchmarks</a> · <a href="https://ardia.dev/release-notes/">Changelog</a> · <a href="https://discord.gg/TdhuXrbcA6">Discord</a>
</p>

<p align="center">
  <img src="apps/site/src/assets/shots/window.webp" alt="The Ardia window in light mode: pinned tiles and tabs in the sidebar, and Wikipedia’s article on The Hay Wain open on the right.">
</p>

## Lose the toolbar.

Move the address bar into the sidebar and the page runs all the way to the top of the window.

<img src="apps/site/src/assets/shots/address-sidebar.webp" alt="Ardia with the address bar in the sidebar under the traffic lights and Wikipedia running to the top of the window.">

## Two pages, one window.

Drag a tab onto the page. Up to three panes, side by side or stacked.

<img src="apps/site/src/assets/shots/split.webp" alt="Ardia in split view: MDN on the left, Wikipedia on the right, both in one window.">

## Refuses to leave the picture.

Switch tabs mid-video and it floats along in the corner. Go back to its tab and it slips back into the page.

<img src="apps/site/src/assets/shots/pip.webp" alt="Ardia on Wikipedia’s article about Big Buck Bunny, while the film keeps playing in a small floating window at the bottom right.">

## Your extensions come along.

The Chrome Web Store just works, its button says Add to Ardia, and Sync takes them to your other Macs.

<img src="apps/site/src/assets/shots/extensions.webp" alt="Dark Reader’s page on the Chrome Web Store, open in Ardia, with an Add to Ardia button.">

## Ads and trackers stay out.

The full uBlock Origin is built in, cookie banners included. Google’s pings are compiled out. Crash reports are
opt-in and never carry your sites or searches.

## Also in there

- **Work stays at work.** Each profile keeps its own logins, history, extensions and colour. Swipe the sidebar to switch.
- **Little Ardia.** ⌥⌘N opens a small window with one page and no sidebar.
- **Groups on contact.** Drop a tab on a tab and they’re a group, named for you.
- **Moves in for you.** Bookmarks, history, passwords and logins from Chrome, Safari, Firefox, Arc, Dia and five more. Arc’s spaces, pinned tabs and themes too.
- **Paints like Arc.** Gradient themes per profile: up to three colours, some grain, some blur.
- **Syncs through your iCloud.** End-to-end encrypted, in a folder in your own iCloud Drive. No server of ours in the middle.
- **Command bar.** ⌘L finds tabs, history and bookmarks, does your sums, and knows doc.new and 16 friends.
- **Tidies up.** ⌥⌘K sweeps the tabs you haven’t touched into Recently Cleaned.
- **Clean links.** Copy a link and the tracking junk stays behind.
- **Naps when you do.** Background tabs past your latest five freeze, and sleep after half an hour.
- **Sits still.** Idles under half a percent of CPU with a tab open.
- **Updates itself.** Quietly, then shows you what changed.

## It’s actually Chromium.

Not WebKit. Not Electron. Every window is Chrome’s own, so sites, extensions and DevTools behave like they do in Chrome.

| Part | Details | Status |
| --- | --- | --- |
| Engine | Chromium 159, on Chrome’s own framework. | ✓ Yes |
| De-Googled | Google’s background services stripped out. | ✓ Yes |
| H.264 and AAC | The codecs Chromium leaves out. | ✓ Yes |
| DevTools | Docked, with device mode. Like Chrome. | ✓ Yes |
| Sync | End-to-end encrypted, through your own iCloud Drive. | ✓ Yes |
| Translate | On your Mac. Nothing leaves it. | ✓ macOS 26 |
| Passkeys | Touch ID and iCloud Keychain. | ~ Partly |
| Netflix and DRM | Streaming sites open in WebKit, where they play. Widevine in Chromium waits on Google. | ~ Partly |
| Intel Macs | Signed [Intel (x86_64) builds](https://ardia.dev/downloads/) on stable releases and [nightlies](https://ardia.dev/nightly-intel). | ✓ Yes |

<h3 align="center">
  <a href="https://github.com/ardia-browser/ardia/releases/download/v0.2.52/Ardia-0.2.52.dmg">Download Ardia 0.2.52</a>
</h3>

<p align="center">
  It’s 196 MB and one drag into Applications.<br>
  Find builds for other platforms on the <a href="https://ardia.dev/downloads/">downloads page</a>.
</p>

## Install on Linux

On [NixOS](nix/README.md) (x86-64), run `nix run github:ardia-browser/ardia` for Stable or
`nix run github:ardia-browser/ardia#nightly` for Nightly.

On [Arch Linux and Omarchy](https://ardia.dev/docs/linux#arch-linux) (x86-64), add Ardia's signed Stable or Nightly
repository to get `ardia-bin` with your system updates. See the [Linux install guide](https://ardia.dev/docs/linux)
for Debian, Ubuntu, Fedora, openSUSE, Flatpak, AppImage and the tarball.

---

# Build it yourself

A macOS browser that looks and feels like [Dia](https://diabrowser.com): Chrome's own framework from our
patched Chromium with our layer on top (ArdiaCore), and a native macOS app written in Rust on
[GPUI](https://www.gpui.rs), Zed's UI framework.

```
crates/
  ardia-app/          The Mac app: the ardia binary, windows, the control socket, plugins, sync, import, updates
  ardia-ui/           Its views
  ardia-state/        Its store and files
  ardia-engine/       The bridge to ArdiaCore (Chromium 158's framework with our layer)
engine/               ArdiaCore's own code and our Chromium patch series
apps/
  browser/src/        Shared React Native source used by the website demo
  phone/              Ardia for iPhone and Android
packages/
  ardiacore/src/      The engine API used by the website demo
  core/               Pure TS: omnibox input → URL, suggestions, Dia-style breadcrumbs (tested)
  core-rs/            The Rust cores (sync, import, updates) the Mac app and the phone link
```


## Run it

The macOS app requires Xcode 26+ (for the Metal toolchain) and the Rust toolchain pinned in `rust-toolchain.toml`
(rustup installs it on the first build). The scripts and the Linux and Windows UI need Node 24 (pinned in `.nvmrc`)
and pnpm 12.

The engine (Chrome's framework, built from our patched Chromium) comes prebuilt: the app's build downloads the one
matching your checkout's macOS engine key (`engine/engine-key.sh --platform macos`; about 110 MB, once; Apple Silicon
only) and checks it against `packages/ardiacore/prebuilt-engines.tsv`. Passkeys and saved cards need our team ID and
won't work in a build signed by anyone else.

To change the engine itself (anything under `engine/`), change it in-branch, check the patch series with
`scripts/engine/series-zero-fuzz.py --platform all`, and let Engine CI build it (`.agents/guides/engine.md`). Pull
requests build `mac-arm64`, `linux-x64` and `win-x64`; `scripts/engine/fetch-ci-engine.sh --pr <n> --install` adopts
the pull request's Mac engine for your next app build. The Chromium and Helium versions are pinned in
`engine/patches/build/env.sh`.

Build and launch the app on its own data:

```bash
scripts/build-gpui-macos.sh --out build
build/Ardia.app/Contents/MacOS/ardia --data-dir /tmp/ardia-dev
```

Other tasks: `scripts/gpui-checks.sh` (format, clippy, tests and bundle, as CI runs them), `scripts/check-fast.sh`
(the quick subset), and `pnpm typecheck` and `pnpm test` for the shared UI and the scripts.
Signed releases (DMG, Sparkle zip and appcast) are built by the Release workflow with `scripts/release.sh`, see
`.agents/guides/releasing-reference.md`.

Shortcuts: ⌘T new tab, ⌘L command bar, ⌘W close, ⇧⌘T reopen, ⌘S sidebar, ⌘[ / ⌘] back/forward,
⌘R reload, ⌘1–⌘9 select tab, ⌃Tab cycle.

## How Dia's New Tab light works

Dia 1.50 turns this light off along with its rebrand (a painted mark, a single-colour power-up band
and a halo around the bar; `spec/dia-spec.md` › "1.50 Sunglow"), and so does Ardia. The
reconstruction left the tree with it: `git show f2c0e251:packages/shaders/ios/AreaLightView.swift`.

These findings come from disassembling the Metal libraries in `Dia.app` (v1.49.1) with
`xcrun metal-objdump`. `BoostBrowser_PowerUp.bundle/default.metallib` contains
`breathingAreaLightFragment`, which the Swift class `NewTabPage.NewTabAreaLightView` hosts. The
reconstruction was `AreaLightView.swift` (above).

- **The command bar is a light source.** Dia models the bar as a rounded-rectangle area light floating
  `lift` points above the page. Each pixel receives the closed-form irradiance of that rectangle: the
  solid-angle formula, one `atan` term per corner, times 1/2π. Rounded corners subtract (1 − π/4) of
  each corner square. The result is a physically correct penumbra: a higher lift gives a softer, wider
  glow.
- **Falloff** is reshaped from inverse-square to `(h/d)^falloff`, where `d` is the distance to the
  emitter's rounded-rect surface rather than to its centre.
- **Colour** is Dia's brand spectrum (`ProgressBarColor2…7` in its asset catalog):
  blue `#0358F7`, steel `#5092C7`, lavender `#E1E1FE`, yellow `#FFD400`, orange `#FA3D1D` and magenta
  `#FD02F5`. It is laid out as a wrapping, slightly diagonal gradient that scrolls every 20 s. IQ's 2D
  simplex noise warps the gradient under the bar, and the warp fades out into the penumbra.
- **Dark mode** treats the light as HDR emission and applies the Hable/Uncharted-2 filmic tonemap
  (white point 11.2), with alpha set to Rec.709 luminance. **Light mode** keeps the flat palette
  colour and uses the irradiance as opacity.
- **Finishing:** alpha fades over the top 50 pt and bottom 200 pt of the view, and ±3/255 triangular
  dither (Dave Hoskins' `hash12`) prevents banding in the long soft falloff.
- **Animation:** the shader itself only scrolls the colours. The lift-off intro and the slow
  "breathing" come from the CPU, which animates `lift` and `intensity`. Those curves live in Dia's
  Swift code, so the ones here (quartic ease-out over 1.1 s, ±7% intensity on a 5.5 s sine) are my
  approximation.

The **window backdrop** comes from `ARC_WindowThemeUI.bundle`
(`gradientFragment` + `renderFragment`). Gradient stops are stored and mixed in **OKLab**, then
converted to linear sRGB and gamma-encoded in the shader. A tiled grain texture is then
multiply-blended on top. Ardia does the same with procedural grain.

Only math and colour values are reused. No Dia images, fonts or binaries are copied into this repo.

## Architecture notes

- **Chromium runs the process.** The app runs inside Chrome's run loop (`NSApp` is Chrome's
  `BrowserCrApplication`), and each tab is a real Chrome tab whose `WebContents` view is hosted in a GPUI window.
  `crates/ardia-engine` compiles the bridge against ArdiaCore's public header, so the app and the engine ship together.
- **Desktop UI.** GPUI replaced the legacy web UI. Legacy desktop releases are maintained on
  [release/legacy-desktop](https://github.com/ardia-browser/ardia/tree/release/legacy-desktop).

## Status

Feature parity with Dia (everything but its AI) is tracked row by row in
[spec/dia-parity.md](spec/dia-parity.md); releases and their notes are at
[ardia.dev/release-notes](https://ardia.dev/release-notes).

## Sponsors

Greptile reads every pull request before we do.

<a href="https://www.greptile.com/?utm_source=oss_badge&utm_medium=readme&utm_campaign=greptile_for_open_source"><img src="https://www.greptile.com/badge.svg" alt="Greptile: The War on Bugs"></a>

[Blacksmith](https://www.blacksmith.sh) runs our heaviest CI builds.

Monthly donors who asked to be listed are on [ardia.dev](https://ardia.dev/#sponsors). [Chip in](https://ardia.dev/#donate) to join them.

## License

Ardia as distributed is licensed under the [GNU General Public License v3](LICENSE), because its engine is built
with GPL-3.0 patches. Ardia's own source files are under the [Apache License 2.0](LICENSE.Apache-2.0). It builds on
Chromium, carries a few of the Chromium Embedded Framework's patches to Chromium (BSD-3-Clause), and bundles uBlock
Origin, each under its own license; see [NOTICE](NOTICE). Every release links its source.

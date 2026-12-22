# Ardia on Linux

The Linux port runs the same browser UI as the Mac app on the same Chromium and Helium pins
(`engine/patches/build/env.sh`, `engine/patches/build/helium-pins.ini`). It targets x86-64 and arm64 Linux on Wayland,
with Hyprland and Omarchy as the main desktop; X11 also works. It answers upstream issue #1, "Linux Support".

On the Mac, ArdiaCore is a framework that the React Native app hosts. On Linux there is no React Native: Chromium's own
`chrome` executable is the app. It serves Ardia's UI from `chrome://ardia/` inside each browser window and hands the
UI one privileged bridge, `window.__ardiaHost`. ArdiaCore is linked into `chrome`; there is no separate
`libardiacore.so`.

**Status (#5416).** No Linux app ships until Linux runs on the GPUI app. The web UI this document describes
(`apps/desktop`, the shell served from `chrome://ardia/`) was removed; the last tree that had it is `da91d83d26`. The
engine layer (`engine/ardiacore-linux`, the Linux patches) still builds on CI, and the sections on the shell stay as
the record of what the engine host serves until the GPUI port decides what it keeps. CI is in
[linux-ci.md](linux-ci.md).

## Where things live

| Path | What |
| --- | --- |
| `engine/ardiacore-linux` | The Aura host and every Linux-only native service (`src/ardia/linux/ac_linux_*`), the content blocker's bridge page, and their tests. It is the Linux patch-series layer. |
| `engine/chromium/src/chrome/browser/ardia` | The shared engine services (`ac_*`), the `ardia` command's token server (`ac_cli_control.cc`, `ac_cli_token_policy*`) included. Linux-only parts are `ac_reauth_linux.*`, `pip/ac_pip_linux.cc` and `pip/ac_pip_hyprland.*`, behind `is_linux` in `BUILD.gn`. |
| `engine/patches/chromium-linux-*.patch` | Chromium hooks the Linux host needs. They are selected with `linux` in `engine/patches/series`. |
| `scripts/linux` | Build, package, install, engine publish and fetch, smoke gate, CI checks, the polkit policy and the Arch `PKGBUILD`. |
| `.github/workflows/linux.yml` | The Linux workflow ([linux-ci.md](linux-ci.md)). |

### Data folders of the GPUI app

The web UI kept everything in Chromium's own folder, the earlier profile `$XDG_CONFIG_HOME/ardia`
(`~/.config/ardia` when `XDG_CONFIG_HOME` isn't an absolute path, as the launcher and `cli::linux_webui_profile` both
read it): `Local State` and the `Default`/`Profile <id>` folders at its root, and the app's documents in `Default/Ardia/` (`linux-session.json` and the
shared document names). The GPUI app keeps its documents in `${XDG_DATA_HOME:-~/.local/share}/ardia-gpui`
(`session.json` and the rest) and its config in `$XDG_CONFIG_HOME/ardia/config.json` (`~/.config/ardia` when
`XDG_CONFIG_HOME` isn't an absolute path; a Flatpak sets it to `~/.var/app/dev.ardia.Ardia/config`).

- **The Chromium profile stays where it is.** An installed launch (no `ARDIA_DATA_DIR`, no `--data-dir` other than the
  installed folder, no `--user-data-dir` or `-user-data-dir`) on a machine where `$XDG_CONFIG_HOME/ardia/Local State`
  is a regular file runs Chromium on `$XDG_CONFIG_HOME/ardia`, as the Windows app keeps the web UI's `User Data`.
  Logins, cookies, extensions, history and site settings carry over with nothing copied, and the web UI can still open the folder. `ardia-launch`
  passes that folder as `--user-data-dir`, and the app reaches the same answer (`cli::kept_engine_dir_for`), since the
  app refuses an engine folder it doesn't expect; both compare folders the way `readlink -m` does
  (`cli::resolved_folder` canonicalizes the longest part that exists and resolves the rest one component at a time),
  so a missing `ardia-gpui` behind a linked parent matches on both sides. A `--user-data-dir` naming that same folder (a relaunch carries it) keeps it;
  one naming any other folder turns the rule off on both sides. Launches the engine doesn't host the GPUI app in
  (`--headless`, `--type` and a last `--ardia-shell` of `webui`, matching `ShouldLoadAppLibrary`, each matched after
  trimming ASCII whitespace as Chromium does, a bare `--ardia-shell` clearing an earlier value) never get it, so
  headless keeps Chromium's throwaway profile. `--dump-dom`, `--print-to-pdf` and `--screenshot` without
  `--headless` still host the GPUI app, so they keep the earlier profile like any other launch. Without that profile,
  Chromium lives in `ardia-gpui/Chromium`.
- **The documents are imported once** (`crates/ardia-app/src/webui_import.rs`), before the store opens and after
  any backup of an earlier GPUI or React Native folder is decided and taken. A valid `linux-webui-imported.json`
  counts as adopted (`has_valid_marker`), so a folder only the import filled is never backed up, on that start or a
  later one.
  - Only listed document names are read (`importable`): the session, the shared documents the GPUI app reads and
    `pins-backup-<ms>[-<n>].json`, never `ardia.lock`, the marker or `Backups`. `Default` and `Default/Ardia` must be
    real folders and each document a regular file opened with `O_NOFOLLOW`, so nothing is read through a link. Each
    file is capped at 64 MiB and the import at 512 MiB and 512 files. A data folder that overlaps
    `$XDG_CONFIG_HOME/ardia` (after resolving links) imports nothing.
  - The files are copied into `ardia-gpui/.linux-webui-import/`, `linux-session.json` becoming `session.json` (same
    schema; a session without `version` is stamped 9, as the web UI read it). It must pass the loader's own
    primary-session check (`usable_session`), or nothing moves and the next start tries again. When the GPUI app
    already has a telemetry choice (`telemetry.json`), none of the earlier app's telemetry documents (the choice, its
    queue, its daily state) is carried over, so a choice made in the new app, an opt-out included, always stands.
  - Files the GPUI app already had under those names (a 0.2.50-nightly.5 start, which opened onboarding) move to
    `Backups/before-linux-webui-import-<ms>/`, the staged files move in, and `linux-webui-imported.json` is written
    atomically last. `linux-webui-import.moving` is made durable before the first move and removed after the
    marker. The web UI's folder is only read, so nothing is ever lost: a failure before anything moves leaves the
    folder as it was and the start goes on; a crash or failure after that stops the start, and the next start clears
    the staging folder and imports again, setting what is in the way aside once more. While the flag is there, a
    retry that can't stage stops the start too, so a half import is never opened, and the marker lands only once
    every document is in place, so a half import is never taken as done.
  - Counts: `linux_webui_imports`, `linux_webui_import_failures`.

## Architecture

### The shell and its bridge

- **Startup.** `chromium-ardia-linux-layer.patch` calls `ardia::StartLinuxHost()` from
  `ChromeBrowserMainParts::PostBrowserStart()`. Each browser window gets a `ShellHostView` (`ac_linux_host.cc`). It
  lays a WebView over Chromium's `BrowserView` client area and loads `chrome://ardia/` into it. Chromium keeps
  ownership of `Browser`, `BrowserWindow` and `TabStripModel`, and its normal browser delegates.
- **Assets.** These come from `lib/ardia/ardia-ui` beside the executable, or from `--ardia-ui-dir` during development.
  The data source serves them only to a host's own shell `WebContents`. An ordinary tab that navigates to
  `chrome://ardia/` gets nothing.
- **One shell renderer.** The shells of every regular window (Little Ardia and the settings and import windows
  included) share one renderer per profile instead of one each. Each host builds its shell `WebContents` itself
  (`CreateShellContents`) and gives it `PrivilegedParams` with Ardia's feature id when `SharedRendererFeature`
  (`ac_desktop_webui_process_policy.h`) allows it, which is never for a private window or an off-the-record profile.
  Chromium uses one process per site for privileged contents and keys that by profile, site (`chrome://ardia/`, the
  site Chromium derives for any shell URL) and feature id, and it never puts privileged and ordinary contents in the
  same process, so a private window's shell never joins the regular shells' renderer, even under the
  renderer-process limit. Private shells are ordinary WebUI contents, so at that limit Chromium may still put two of
  them in one ordinary renderer. No Chromium patch is involved. Each window still has its own document, `WebUI` and bridge (`Trusted`, `OwnsHandler` and
  the renderer generation belong to one `WebContents`). Privileged contents can't open windows (`window.open` returns
  null), which the shell never does.
- **Shell recovery.** One crash now blanks every regular window, so each window reloads its shell after an abnormal
  renderer exit (`ShellRecovery`, driven by `ShellRecoveryState`), at most 3 times a minute. A crash before the
  shell's first commit loads `chrome://ardia/` instead of reloading. A crash while a reversible close or an app quit
  is pending spends nothing and waits: a cancelled close resumes it, and so does a cancelled quit, seen at once when
  `chrome::AddClosingAllBrowsersCallback` reports `false` and otherwise within 250 ms by polling
  `IsTryingToQuit()` (Chromium can cancel a quit without that callback when no tab has a `beforeunload` handler); a
  finished close or a started shutdown drops it. A recovery navigation, or the shell's initial load, that ends without
  committing or commits an error page is retried within the same budget, whether or not an early-swapped frame looks
  live; only a real document commit ends a recovery. The first reload starts the new renderer and the rest join it. Only the launch window's first `host-bootstrap.js` says
  `startup: true` (`LaunchBootstrap`), and a recovery disarms it first, so a recovered or reloaded launch window,
  even one that crashed before it ever fetched its bootstrap, never boots as a fresh launch and never replaces the
  saved session.
- **Recovery telemetry.** The host counts, for the whole run, how many recovery reloads it started (`attempts`), how
  many windows came back with a committed shell (`recovered`) and how many it gave up on once the budget ran out
  (`exhausted`), and writes them to `shell-recovery.json` in the profile's `Ardia` documents folder
  (`ShellRecoveryTally`). At the next start, before any shell reads its bootstrap, it moves that file to
  `shell-recovery-previous.json` (`RotateShellRecoveryDocuments`), and `app_launched` reports it as
  `prev_shell_recovery_attempts`, `prev_shell_recovery_recovered` and `prev_shell_recovery_exhausted`, counts only and
  only while sharing is on. Pages can read both files but not write or remove them. Exhaustion is reported at the next
  launch because by then no shell is left to report it. On the dashboard, a session with `exhausted` above 0 is one
  that left windows blank.
- **What the tests cover.** `engine/ardiacore-desktop/tests/test_desktop_layer.py` runs the policy test
  (`webui_process_policy_test.cc`) and compiles each host's real `CreateShellContents` and `ShellRecovery` against
  stubbed content and base types to drive crashes, close and quit waits, cancellations, uncommitted recovery
  navigations and pre-commit crashes. Only a built
  engine shows the rest: three windows on one `chrome://ardia/` renderer, a private window on its own, and every
  window coming back after the renderer is killed.
- **Code cache.** `chromium-linux-auto-pip.patch` turns on Chromium's `WebUICodeCache`, so V8 keeps the shell's
  compiled scripts between launches. Chromium keys each entry by the script's URL and a hash of its source, so an
  updated bundle never runs old code. On an existing profile (Xvfb, llvmpipe, a shared box, median of 5 interleaved
  runs) the shell's first contentful paint went from 1.83 s to 1.46 s and its `DOMContentLoaded` from 1.51 s to 1.17 s.
- **Startup tab.** While the shell loads, the launch window reads the saved session on the file thread and starts the
  page it will restore (`ac_linux_startup_tab.*`): the active tab of the window `initialHostSession` restores (the
  saved `main`, or the first saved main window when `main` has no tabs), when restoring is on and isn't Keep tabs
  unloaded (`restoreTabsUnloaded`, which opens to an empty tab instead), the tab is idle and on
  the window's profile, and its address is `http` or `https`. It loads in the strip's blank first tab (Chrome's new
  tab page), or in a new background tab when there is none, and no binding owns it. The shell's first `tab.create`
  for that address takes it instead of opening another, whatever its page has redirected to since. Nothing starts for
  a utility, Little Ardia or private window, a launch that brought addresses from another app, or an empty session.
  A started page the shell hasn't taken after 30 s is closed, or turned back into a blank page when it is the strip's
  only tab, so the window never closes with it.
- **CSP.** The shell's policy is `default-src 'none'`, `script-src 'self'`, `connect-src 'none'`, `frame-src 'none'`,
  `object-src 'none'`, `form-action 'none'`, and `trusted-types ardia-symbols`. The UI can't reach the network.
  Search suggestions, live folders, favicons, import and telemetry all go through native services. The one Trusted Types policy
  renders the generated icon markup (`apps/desktop/src/shims/web/Symbol.tsx`).
- **The bridge.** `window.__ardiaHost` is defined by the generated `bootstrap.js` before any Vite module runs. Its
  bootstrap reports `appBuild: "linux-host"`. A request is accepted only when `ShellHostView::Trusted()` holds:
  - it comes from the host's own shell `WebContents`;
  - it comes from the live primary main frame;
  - that frame's committed origin is `chrome://ardia`.

  Pages never get the bridge. The native bridge resolves profile ids to loaded `Profile` objects and runs every call
  on the UI thread. The bootstrap rejects a native request after 30 s, and slow calls such as calendar and sync have
  longer deadlines.
- **Calls.** The shared UI keeps its domain calls (`engine.call(name, args)`) and events. On Linux a call takes the
  first of these that handles it:
  1. typed Linux handlers (credentials, site controls, Memory Saver, live folders, calendar, sync, import and others);
  2. the generated route table `linux_contract::kRoutes`;
  3. the additive `ac_engine_call(name, profile_dir, args_json, reply, context)` dispatcher in
     `public/ac_engine.h`.

  The dispatcher routes only generated, known service names, and `AC_ENGINE_ABI_VERSION` stays 2. Unknown names
  answer `ERR_UNKNOWN_CALL`. The bootstrap lists the capabilities a host serves, and Settings hides rows whose backend
  is absent rather than showing a control that fails.
- **Mac-only modules.** These answer from `apps/desktop/src/appModuleFallbacks.ts`, either with an honest empty value or
  with `ERR_UNAVAILABLE`.
- **Page options without a backend.** The shared UI mirrors a few settings to the engine at every launch
  (`webView.setVideoUpscaling`, `setCommandScrollZoom`, `setDisplayMediaPicker`, `setPeekOtherSiteTabs`,
  `setLittleArdiaOpensNewTabLinks`). While a host doesn't advertise one, the shell settles that call itself with
  `null` (`PAGE_OPTION_CALLS` in `hostModules.ts`) instead of sending it to be refused with `ERR_UNKNOWN_CALL`; its
  Settings row is hidden by the same capability. A host that advertises the call gets it. The current host
  advertises `setCommandScrollZoom`, `setPeekOtherSiteTabs`, `setLittleArdiaOpensNewTabLinks` and
  `setBlockAutoplayEverywhere`.
- **Block autoplay on every site.** As on macOS, a page's autoplay is blocked when its site's autoplay setting is Block,
  or when `webView.setBlockAutoplayEverywhere` is on and the site has no exception of its own (`ac_linux_autoplay.cc`).
  It covers web pages and local files (`http`, `https` and `file`); the shell and extension pages keep Chromium's
  own policy. Turning it on or off re-sends the config to open pages and updates Chromium's own autoplay policy for them.
- **Theme swatches.** `ThemeSwatch` (the Mac's `ThemeSwatchView`: the anonymous-ID avatar, the theme editor's
  swatches, preview and colour pad) is drawn by the shell (`shims/shaders.tsx`, `shims/web/gl/themeSwatch.ts`): the
  same 17 Oklab samples and start and end points as `ArcGradientLayer`, the third colour's overlay, the hue pad, and
  `GrainLayer`'s four tiles from the same generator.
- **Onboarding meadow.** `Meadow` (the intro's scene) runs ardia.dev's own meadow (`apps/site/src/scripts/meadow`,
  the source the Mac's `ios/Meadow/index.html` is built from) straight in the shell, since the shell CSP allows no
  frames (`shims/web/gl/meadow.ts`, imported as `@ardia-site/meadow/*` and compiled by `vite.config.ts` without the
  site's Astro tsconfig). It loads as its own chunk when the intro mounts, shows the Mac's dawn poster for the window's
  shape (morning with reduced motion, none at night) until the first frame, cross-fades in over 0.4 s, and reports
  the text tone and halo the same way. The scene draws at the display's rate, drops to 30 fps when idle, stops when
  the page is hidden or off screen, and the intro's unmount disposes it and loses its WebGL context. A software
  renderer (SwiftShader, llvmpipe) keeps the poster instead. Unlike the Mac's WebKit view, the scene gets the
  pointer, so the grass brushes and the sun can be dragged.
- **Intro music.** The shell plays the Windows app's `IntroMusic.wav` (rendered from the Mac's synthesis) with an
  audio element from its own assets (`introMusic.ts`; the shell CSP has `media-src 'self'`), starts it muted when the
  intro is, fades it on mute and stop, and keeps quiet in a hidden instance unless `allowAudio` is set. An engine
  without `media-src` refuses it, and `intros_music_failed` counts that.

### Tabs and viewports

- **Ownership.** Each real tab stays in Chromium's `TabStripModel`. Releasing a native tab detaches its viewport;
  only an explicit close ends the tab. Moving or remounting a UI view never closes its tab.
- **Reopened and duplicated tabs.** As on macOS, every tab of a regular profile is tagged with its key
  (`ac_tab_restore_tag`), so Chromium's `TabRestoreService` keeps the key with a closed tab's navigations. Tabs in
  private windows and temporary web views (a `WebView` with no tab id) aren't tagged. Reopening a closed tab or window
  (`restore:<key>`) reads them (`ac_tab_restore_take` with `keep`) and recreates the tab with `chrome::AddRestoredTab`,
  with its back and forward history. Only then does it drop the entry (`ac_tab_restore_forget`), so a restore that fails
  because its window or profile went away leaves the closed tab reopenable. Duplicating a tab (`clone:<key>`) clones
  its contents. Either falls back to loading the URL when nothing was saved. The host advertises this as
  `tab.adoptCopies`; without it the shell sends neither id, and the tab loads its URL instead of failing.
- **Placement.** Rectangles arrive in CSS viewport coordinates and the host converts them. `clippedRectOf` clips each
  page slot to its `overflow`-clipping ancestors (such as `TabPane`) for `tab.viewport`, `shell.inputRegions`, page
  holes and `clipRadii`, so an auto-hiding toolbar's tall page box never protrudes past the card's bottom or drops its
  rounded corners. When the unclipped box overflows its clip, `tab.viewport` also carries `contentRect` (gated on
  `tab.viewportClip`), and `ViewportView` clips the native page to `pane_bounds` (with its rounded corners) while
  keeping the `WebContents` at `contentRect`'s height until the glide settles, avoiding per-frame page resizes. Native
  pages hide beneath browser overlays and clip themselves.
- **Tracking.** `watchTabViewport` measures a page's rectangle, overlays and coverage only when something changes: a
  DOM mutation, a resize, scroll or visibility change, a CSS transition or animation, or a page's own presentation
  change (`refreshTabViewports`). It measures at most once per animation frame. It keeps measuring each
  frame only while a running animation targets the page's ancestors or an overlay. Idle windows run no measuring code;
  the earlier version polled every frame and used about 5% of a core. Mutation-triggered measures run in the next
  frame rather than in a later task, so a React commit and the animated transform that offsets it are never seen
  apart. Each tab keeps at most one `tab.viewport` request in flight; later rectangles replace the queued one, so a
  busy browser thread can't build up a backlog of stale positions.
- **Overlays.** The shell WebView sits above the page views and is transparent over them (`ShellHostView::Restack`,
  `ShellTransparency`), so menus, hover cards, popovers, the command panel and the sidebar peek draw straight over the
  live page, as on the Mac. Each overlay registers an input region (`useInputRegion`); the shell sends
  `shell.inputRegions` (page rects minus overlay rects) and the host passes input at those points through to the page
  below: Views and Aura targeting on the shell, plus `BrowserView::ShouldDescendIntoChildForEventHandling` for drag and
  drop (`chromium-linux-shell-above-input.patch`). An overlay that newly covers a page stays hidden until its region is
  acknowledged, so a press on its first frame can't reach the page. When a page takes the pointer from the shell, the
  host sends the shell a mouse leave (`LinuxPageChannel::ReleaseShellPointer`), so a sidebar hover card closes when the
  pointer moves straight from the sidebar into the page.
- **Peek.** The Peek card is a page overlay that hosts its own page (`PeekOverlay.tsx`, marked
  `data-ardia-page-stack`). The source page stays live and dimmed under the scrim: points of a page that fall on a
  page in a stack above it don't hide it, but one wholly under that page is hidden (full-screen Peek). Inside the
  stack, the shell elements painted before the peek page and under it (the scrim, the card's panel) are cut where the
  peek page shows, and a page below the stack doesn't cut the card's own surfaces. A page hole that overlaps an
  earlier one adds only the part outside it, so the even-odd clip never paints the shell back over the peek page.
- **Glass panels.** Menus, hover cards, the command panel, popovers and the extension popup's panel can be
  translucent over the live page. Every other panel, and every control, keeps the opaque fallback, and
  `isLiquidGlass` stays off. The sidebar peek's panel opts in too, but the peek covers it with the window's opaque
  gradient, which is never cut out of the page (see Upstream syncs, the two-tone strip).
  - **Native blur.** The shell sends the glass rects it wants (`shell.glassRegions`: id, rect, per-corner radii, blur
    24, opacity, in shell CSS px, with a generation). The engine draws one transparent layer per region with a backdrop
    blur and plain circular corners (`ShellGlassView`, `ac_linux_glass.cc`). It answers with the regions it applied and later reports `presented` for that generation. A shell
    renderer that goes away takes its regions and its pending `presented` reports with it, and the shell ignores a
    `presented` newer than anything it sent.
  - **Translucency is earned.** A panel starts opaque. It turns translucent only once its region for its current
    geometry has been stable for two frames, with no animation or transition running on it or an ancestor, and is
    presented. It goes opaque again the moment it moves, resizes, fades or an animation starts on it or an ancestor (not inside
    it), and the moment it falls past the region limit. A refused or
    never-presented region keeps it opaque, and so does the absence of the capability. A region that leaves the set
    the shell sends loses its acceptance, so coming back waits for a new answer and presentation. Panels mounted while
    glass was off register when it comes back.
  - **Who blurs what.** The native layers blur the pages, side panels and DevTools below the shell. Shell content
    behind a panel is blurred by the panel's own CSS backdrop filter. Native extension popups sit above everything
    and are never blurred.
  - **When it's off.** Glass needs GPU compositing, as content's own compositing
    state says (`--disable-gpu-compositing` and a runtime fallback to software both count; Chromium 158 dropped
    the per-compositor software switch).
    Software compositing, SwiftShader and llvmpipe advertise `glassPanels: false`, and a runtime fallback turns glass
    off at once.
  - **Video.** Glass over playing video, in a page, a side panel or the in-window player, stays live. Viz never
    promotes video to an overlay here: Wayland overlay delegation is off by default and needs a compositor without
    `wp_fractional_scale_v1` (sway and Hyprland both have it), the X11 overlay processor is a stub, and even forced
    overlays skip candidates covered by filtered quads, except ones that require an overlay (hardware-protected,
    required-priority or video-hole candidates; Linux can't produce protected buffers today, so revisit a guard if
    hardware-protected playback ever ships). Glass over video costs about 2 points of GPU-process CPU,
    with the same p95 frame interval and no dropped frames.
  - **Stacking.** `ShellHostView::Restack()` keeps one order: pages (page views, DevTools, side panels), then the views
    put in the under-glass slot (`SetStackSlot(view, StackSlot::kUnderGlass)`, in the order they were added), then
    the glass layers, then the shell, then native extension popups. The in-window picture-in-picture player is in
    the under-glass slot, so glass panels over it blur it; the slot forgets a view when it is deleted.
  - **Removal.** A translucent panel that disappears leaves a same-looking afterimage until the layer's removal is
    presented (250 ms at most), so the blur never shows without its panel.
- **Extension popups and side panels** are native views (`ac_linux_extension_views.cc`).
  - **Popups** sit above the shell. The shell sends where a popup hangs (`extensionView.place`: the anchor and the
    room, in shell CSS px). The engine sizes it from the extension's own auto-resize, capped by that room, places it on
    whole device pixels and rounds its corners. It reports the frame it actually composited (a `frame` event, in shell
    CSS px), and the shell draws the panel's border and shadow outside it, so the page never covers them.
  - **Reveal.** The content shows once the page has loaded and stopped resizing (best effort, 600 ms at most) and the
    shell has painted the decoration of its current frame. It then fades in and reports `shown`. A focus asked for
    earlier is handed over only after that, and whatever had focus before a popup or side panel took it gets it back
    when the surface hides or closes.
  - **Focus in an inactive window.** A popup or side panel takes focus only while its window is active
    (`SurfaceFocusFor`). In an inactive one it is only remembered as the view to focus at the next activation. Views
    activates an inactive window when one of its views asks for focus (`FocusManager::SetFocusedViewWithReason`), and
    `BrowserView` answers a window's first activation, and any activation after a tab switch made while inactive, by
    focusing the active tab's page. That page then reported `focus` and the shell closed the popup: the first click
    on a pinned extension in a background or headless instance opened its popup for half a second. A window the user
    clicks in is already active, so this never showed on a desktop, but an inactive window raised itself. With no room at all, the popup and its panel hide until there is room again.
  - **Side panels** sit with the pages below the shell. The shell sizes them (`extensionView.viewport`), rounded
    inward like the page input regions, with the corner radii of the card that clips them.
- **Split panes.** Each pane keeps its own stored focus. A click in the inactive pane activates it.
- **New Tab prewarming** is off on Linux (`newTabPrewarm` is forced false in `ac_launch_switches_linux.cc`). A
  prewarmed native tab took focus from the search field when it was activated. Linux creates the page when the user
  submits a destination.

### Sessions and documents

- **Session writes.** Each write carries a baseline and a proposed snapshot. The native file worker writes in order
  and merges local changes into the latest stored snapshot, so concurrent edits in other windows survive.
- **Canonical events.** These sync every renderer while keeping its pending edits. The renderer that sent a save gets
  its own snapshot as the next base; its peers get the previous canonical base.
- **Native window ids** are fixed after bootstrap. A new window doesn't reapply the launch restore policy.
- **Canonical documents.** `LinuxDocuments` (`ac_linux_documents.*`) keeps the canonical copy of shared documents
  such as live folders and calendar settings in `live.canonical.json`, one per regular profile. Each write carries a
  revision and is merged by identity, with tombstones. Private and isolated profiles fail closed. The store imports the
  old `live.json` once.
- **Window close.** A close request waits until pending writes are sealed on the worker. The 30 s native deadline
  cancels the close; it never forces it. A save failure leaves the window open for a retry. Killing the process
  bypasses all of this.
- **Little Ardia windows** aren't saved to the session, so the renderer of a new one can't learn its kind from it.
  The opener leaves the window and its tab in `localStorage` (`ardia.smallWindow.<id>`, `hostSmallWindows.ts`), which
  every regular shell shares; the new renderer takes it once at startup, within 60 s, and starts as that small
  window, on its command bar when its tab is blank. Once the native window has opened, the opener forgets its copy
  without closing the window, so the window lives in one store only and a tab it moves to the main window
  (Open in Ardia) arrives through the session like any other. The opener also sends the Mac's frame: the saved
  Little Ardia size, at least 420 by 300, centred in the work area. With an engine that advertises
  `ArdiaShell.smallWindows` the shell does neither: the opener passes the same window and tab as `smallWindow` in the
  `openWindow` options and no frame, and the new renderer reads `windowKind` and `smallWindow` from its bootstrap
  (a relayed window has no 60 s limit). A bootstrap whose `windowKind` isn't `"small"` takes no seed at all. See
  Small windows below.
- **Private data.** Private and transient state never reaches a persisted snapshot. `ValidLinuxSession` rejects a
  session that carries private data.
- **Closing the last window.** When the native close ends the session, the window stays in the saved session and comes
  back at the next launch; otherwise it moves to closed windows. Either way its tabs aren't lost, so closing the last
  regular window never shows the close-tabs warning, as on macOS. A launch that doesn't restore windows turns each
  saved window into a closed window the way `closedForLaunch` does (tab layout kept, macOS's last-window marks and
  empty entries dropped). The snapshot saves every field the shared session saves except the Mac's early launch tab,
  including which settings were chosen (`settingsMeta`); `session.test.mjs` fails when the shared session adds one.
- **One session format for both shells.** The React Native Mac app saves `windows`, `tabs`, `groups` and `splits` as
  lists; a WebUI shell's own file keeps them as tables keyed by row id, which the Linux engine's startup tab reads. Both
  readers take either form, row collection by row collection, so a mixed file loads whole. The Mac app lists tables
  before its migrations and its row checks (`sessionWithListedRows`), and the WebUI keys lists before shaping, so
  shaping a second time changes nothing.
- **Writing.** The native merges (`MergeLinuxSession` and `mergeSession`) only merge row by row when the base, the
  save and the file use the same form; otherwise the save replaces the collection. So the WebUI's writer sends each
  collection in the form the file holds it in, as last seen at launch, in a write reply or in a session event, and a
  WebUI window on a Mac list file keeps writing lists. Its first write after shaping changed the file merges against
  the file as read, so migrated, repaired or cleaned collections are written back whole. The Mac app saves a table
  file back as lists at launch, edited or not. A Mac app write that changes a collection's form while a WebUI window is
  running is the one case still replaced whole; the two shells don't run on one profile at once.
- **What the WebUI keeps for the Mac app.** A sleeping tab's `page.wake` restore handle (left out of the WebUI's live
  tab, written back while the tab keeps its address and the WebUI hasn't loaded it since launch) and the early launch hints (`launchTab`, `launchBackdrop`,
  `linkProfile`), kept while the focused window's profile, tabs and active tabs, the profiles, Restore Session and the
  engine mode are unchanged.
- **Rows the readers drop.** Rows that aren't objects, ids the object prototype holds (`__proto__`, `constructor`,
  `toString`), tabs without a string `windowId`, `profileId` and `url`, windows without a `profileId`, a `tabIds` list
  and `activeTabIds`, groups without a `windowId`, `profileId` and `tabIds` list, and splits whose `slots` don't
  read as slots are dropped by both readers; a valid row filed under a key that isn't its id is recovered only when no correctly keyed copy exists
  (the correctly keyed row wins), and the Mac app keeps any file with dropped or misfiled rows aside first.
- **Startup prewarm.** Native prewarm reads only its own form. `ArdiaSavedSession.mm` on the Mac needs every row
  collection as a list; `ac_linux_startup_tab.cc` on Linux needs `windows` and `tabs` as tables (list-shaped `groups`
  or `splits` alone don't stop it). A file that misses that finds no launch tab and is left to the JS session loader,
  which loads it losslessly.
- `sessionShells.test.mjs` (desktop and browser) round-trips Mac → WebUI → Mac and WebUI → Mac → WebUI. Telemetry
  counts launches whose file held collections in the other shell's form, before any migration, as
  `session_from_other_shell`.

### Pages

- **Page channel.** The page script runs in an isolated world with an opaque origin and CSP
  `script-src 'none'; object-src 'none'`. Its messages reach the host only through a bounded channel:
  - the sender comes from the target frame, never from the message;
  - message kinds are allowlisted;
  - a kind is at most 32 B and a payload at most 64 KiB;
  - each document gets 64 messages, 32/s and 512 KiB;
  - 256 refusals mute that document.
- **Evaluation.** `evaluate` runs only fixed, hash-pinned operations, and anything else gets
  `ERR_PAGE_EVALUATION_REFUSED`.
  - `apps/desktop/scripts/page-operations.mjs --write` generates the table (`ac_linux_page_operations.h`) from the shared
    sources; `--check` and `pageOperations.test.mjs` fail when it is stale.
  - Reader view uses six of them. `readerCheck`, `readerState` and `readerHide` are fixed texts. `readerToggle`,
    `readerOpen` and `readerSetLook` pin everything before the look and a fixed suffix after it. The host accepts only
    `{dark, size, font}` with exactly those keys, a boolean, a size index inside `READER_SIZES` and a font from
    `READER_FONTS`, and it writes its own canonical copy of the look into the script.
  - Every operation runs in the page's Ardia isolated world, so the reader's state on
    `window[Symbol.for("ardia.reader")]` lasts across calls for one document. Its overlay, `inert` and key listeners act
    on the shared DOM.
  - The element picker (Hide Element) uses five. `elementPickerCancel` is the shared text; `elementPickerApply` and
    `elementPickerUnhide` pin the shared call around its selectors, and the host accepts only a list of at most 512
    non-empty strings of up to 3072 bytes, which it re-escapes. The shared `start` waits on a promise the host can't
    await (Chromium runs isolated-world scripts without waiting), so the shell (`elementPickerHost.ts`) sends
    `elementPickerStart` instead, the shared start with a fixed suffix that leaves the pick on the picker, and then
    `elementPickerTake` every 120 ms until the pick settles or the page goes away. The host accepts `null` or two
    finite coordinates within a million pixels as the start's point.
  - `pageOperations.test.mjs` checks every operation, with its widest arguments, against the host's code cap.
- **Gestures.** Peek and split open only after a real left mouse-up. A dragged link opens only when it is dropped back
  on a page.
- **Page commands.** Find, Print, Save Page and DevTools (`ac_linux_page_commands`, `ac_linux_find`) act on the exact
  pane. DevTools docks inside the tab's pane and follows its tab across windows.

### Profiles and private windows

- **Profile ids.** `""`/`default` is the app profile. An isolated profile is
  `<letter>[A-Za-z0-9_-]{0,127}`, stored at `<user data>/Profile <id>`. Anything else is `ERR_PROFILE_INVALID`.
- **No fallback.** Nothing falls back to another profile: a tab runs in the engine profile it was created for, and a
  call names its profile explicitly.
- **One window, several engine profiles.** As on macOS, a regular window shows tabs of every regular profile, and
  switching profile pages the window in place. Profiles with Share data on have the same `dataId`, so they resolve to
  one engine profile and use one Browser; profiles with Share data off are separate engine profiles. Share data is
  chosen when a profile is created and can't be changed later, on macOS and Linux alike.
  - Chromium requires a tab's profile to match its Browser's, so each `ShellHostView` keeps member Browsers: the
    window's own Browser plus one hidden companion Browser per other engine profile its tabs use
    (`EnsureMember` in `ac_linux_host.cc`), the model of macOS's `WindowHost::BrowserFor`. A companion is created on
    demand with `omit_from_session_restore` and no session-restore trigger, and is refused while the window closes,
    during quit and when Chromium refuses a window for the profile. Its tabs stay in its own `TabStripModel`; the
    visible window shows them in its own viewports exactly like its own tabs.
  - A companion is a stock `BrowserView` whose widget is never shown. `chromium-linux-companion-browsers.patch` hands
    its `Show`, `ShowInactive` and `Activate` to the host, which focuses the visible window instead, drops its
    `Restore`, `Maximize`, `Minimize`, `SetBounds`, `Deactivate`, `FlashFrame` and fullscreen, synchronous or
    asynchronous (`RequestFullscreen`; Aura's `Restore`, and `Maximize` from minimized, show the window themselves), and hosts its tab-modal dialogs and permission prompts in
    the visible window's `BrowserView`, so no extension call (`chrome.windows.update` with any state, focus or bounds,
    `chrome.tabs.create`) maps a second toplevel. A
    widgetless `BrowserWindow` (as
    macOS's `ACBrowserWindow`) was the alternative; on Linux it would need the `BrowserWindowCreateParams::window`
    `CHECK_IS_TEST` lifted and the viewless accommodations `engine/ardiacore/apply.sh` makes for the Mac in about ten
    Chromium files, and `BrowserView::GetBrowserViewForBrowser` would resolve an adapter to the wrong Browser.
  - The companion `BrowserView` still attaches its active tab to its own contents view; after every change to any
    member's strip the host detaches every member's contents view before reattaching its viewports.
  - Companions aren't hosts: they get no shell, no window id, no focus ledger entry and no unclaimed-tab announcements
    of their own, `engine.info` doesn't count them, and Chrome keeps an empty one open while its window is open.
  - Each member reports its own strip (`tabs.strips`): its session id as `strip`, the visible window as `window` and
    `appWindow`, and its engine profile. Strip commands go to the member that owns the strip, and the tab-strip
    observer reads the strip that notified it.
  - A tab moved to another engine profile is recreated in the destination profile (`CreateTabIn` drops the old binding
    and its contents); a tab moved to another window keeps its contents only when the profile matches, and lands in
    the destination window's member for that profile.
- **Profiles load when opened.** As on macOS, a launch loads only the profiles its windows show. The others, with their
  extensions and uBlock Origin, load the first time a window shows one or a call needs their engine data.
  `startHostData` starts the shared `state/profiles/profileLoading.ts`, which also honours Settings › Advanced ›
  Performance › Load profiles when opened and the `lazyProfiles` kill switch. Native reports what `ProfileRegistry` has
  loaded through the `profiles.loaded` call, and a later load through the event of the same name, to every window. An
  engine without the call answers `ERR_UNKNOWN_CALL`, and every profile loads at launch.
- **Unloading idle profiles.** Settings › Advanced › Performance › Unload inactive profiles works as on macOS: the
  shared `state/profiles/profileUnloading.ts` calls `profiles.unloadIdle` for a profile no window shows. Only the
  window holding the tab-policy lock runs it (`startLinuxTabPolicies` in `hostPolicies.ts`), and only when the host
  answers the call, so one renderer checks every minute instead of each window racing the others. The host reports
  each tab it closes for the unload as the page's `windowClose`, before its reply, so the shell ignores that event
  for a profile whose `profiles.unloadIdle` call is in flight and for a tab it put to sleep for the unload
  (`closedByUnload`, checked by `pageAskedToClose`); the tabs stay in the sidebar and load again with their history. The host
  (`ac_linux_idle_profiles.cc`, Chrome glue in `ac_linux_idle_profile_engine.cc`) answers `busy` with `heldBy` when a
  tab of that profile has no binding (`tab`) or is visible, in its own window, capturing, in picture in picture or has
  DevTools open; when the profile is the app profile, has a private profile or a download (`profile`, `private`,
  `download`); when a window's own Browser or active profile is it (`window`); when a tab's history can't be kept
  (`history`); or when Chrome's discard policy keeps a page (`page`, its strip's active tab excepted). Otherwise it
  sleeps every tab of the companion Browsers and answers `sleeping` until all are discarded with their history
  saved, then closes each tab keeping its history (`KeepTabHistoryWhenClosed`, no closed-tab entry), closes the empty
  companions, drops the profile's first-window keep-alive and answers `released` (the profile is gone) or `pending`,
  with the unloaded tabs' keys in `tabs`. A profile that isn't loaded answers `released`. Test:
  `engine/ardiacore-linux/tests/test_idle_profiles.py`. When the profile opens again, `tab.create` for a tab of a
  regular profile with no adoption id reads the history the engine kept for its key (`Ardia Tab History/<hex key>`)
  on a background thread and recreates the tab from it when the file is version 1, its URL or virtual URL is the
  tab's (fragment aside) and its generation is the profile's (`ac_tab_history_generation`, else the
  `Ardia Tab History Cleared` marker), as macOS's `RestoreSavedHistory` does; otherwise the URL loads. Private
  profiles, temporary views and user navigations never read it (`ac_linux_saved_history.cc`, Chrome glue in
  `ac_linux_saved_history_engine.cc`). Test: `engine/ardiacore-linux/tests/test_saved_history.py`. As macOS's
  `loadURL:` does, the shell drops the first `loadUrl` of the URL a tab was created with when it comes within 2 s
  (`HostTab.repeatsCreate`), so it doesn't add a second entry after the restored ones.
- **The window's active engine profile.** The Linux shell tells the host which engine profile the window shows
  (`ArdiaShell.setActiveProfile`, sent by `watchActiveProfile` in `hostWindowProfiles.ts` whenever the window's engine
  profile changes, with a sequence number so a late reply can't win). The extension toolbar, popups, side panels and
  extension shortcuts follow it. While the window is active, the member Browser of the active profile is the one
  Chromium sees as active and every other member is told it isn't, the window's own Browser included, as macOS's
  `ActivateExclusively` does; switching back to the window's own profile makes its Browser the last active one again.
  A switch while the window is inactive still tells the member it leaves that it isn't active.
  The sequence belongs to one shell renderer: a reloaded shell starts again from 1, and a profile that resolves after
  the renderer changed is dropped. A switch between profiles that share data leaves all of this unchanged.
- **Extensions per engine profile.** Chromium scopes the extension APIs by profile, so an isolated profile's extensions
  see only that profile's tabs of the window and never the other profile's tabs. Companions are not hidden from
  extensions (`g_ardia_hidden_from_extensions` would also stop tab events, webNavigation and tab lookups for the
  profile's real tabs). A companion's id is the window's id for that profile's extensions, as each profile's Browser
  in a macOS `WindowHost` has its own id. `chrome.windows.update(…, {focused})` on it focuses the visible window, and
  a tab an extension opens in it is offered to the visible window with its engine profile
  (`ArdiaTabs.unclaimed` carries `profile`; `unclaimedTabs.ts` adopts it into a profile of that engine).
- **Closing.** The window's close covers its whole family. After the document seal, each companion's beforeunload
  handlers run (`UnloadController::RunBeforeUnloadForShutdown`, in turn); Stay on any of them cancels the window's
  close and resets every companion, including ones that already said Leave. When the visible Browser closes, each
  companion is closed through Chromium's normal close: a companion that said Leave goes straight to its tabs'
  `unload` handlers, others get a prompt-free beforeunload pass first, and Chromium waits for each tab's unload (or its
  timeout) before the companion goes away. A companion raises no download or multi-tab warning of its own; it is not
  closed with `force_skip_warning_user_on_close`, which would also skip the unload handlers. On quit Chromium's `BrowserCloseManager` drains every Browser,
  companions included. Companions are looked up by id at every use, so a closed one leaves no pointer behind.
  - Chromium's last-window count skips companions, and its `--close-confirmation` multi-tab warning counts the tabs of
    every member, so closing the only visible window asks once, in that window, for the whole family.
  - A companion never reaches `TabRestoreService`: neither its window nor the tabs it closes while closing, on a
    window close or on quit, so the profile's recently closed list never holds a hidden window that would reopen as a
    separate one. Ardia's own closed windows keep every profile's tabs.
- **Downloaded files.** Opening, showing, status and icons of a download accept a path of any profile the window
  shows; a private window still accepts only its own.
- **Private ids.** A private window is `incognito:<window>@<original>`, which resolves to the original profile's
  primary off-the-record profile.
- **Deleting a profile's data.** `profiles.deleteData` takes the engine profile as the call's profile and answers
  `{remaining}`, as on the Mac: an empty list when nothing is left.
  - The default profile answers `["data"]` and a private id answers an empty list; neither is touched. A private
    window gets `ERR_PRIVATE_SERVICE`.
  - A profile that is loaded, loading or still has a private profile answers `["loaded"]` and nothing changes.
    Closing its Browsers, as Chromium's own profile deletion does, would close a visible window whose own Browser is
    that profile, and Chromium itself leaves a loaded profile's files until the next startup. The shell keeps the
    profile in its list of data to delete and asks again at the next launch, before anything loads it.
  - Otherwise the id is marked deleted in `ProfileRegistry` (a later load answers `ERR_PROFILE_DELETED`), its entry
    leaves Chromium's profile list, and Chromium's `NukeProfileFromDisk` removes `<user data>/Profile <id>` and its
    cache folder on the thread pool, retrying as Chromium does. The answer is `["files"]` if the folder is still
    there. Calls for the same profile from several windows share one removal.
- **Private refusals.** These calls are refused for private windows: credentials, history, bookmarks, favicons,
  browsing-data clearing, extension management, sync and live folders. Content-blocker writes are refused too.
- **What private windows can use.** Site settings and zoom apply to the off-the-record session only. Find, Print, Save
  and DevTools work.
- **Session.** Private windows set `omit_from_session_restore`. A private window is visible to other windows only as a
  bare id they can focus.

### Launch configuration

`InitializeLinuxLaunchConfig` (`ac_launch_switches_linux.cc`) is the one place Linux reads the environment.
Command-line switches win over it.

| Variable | Effect |
| --- | --- |
| `ARDIA_BACKGROUND=1` | Becomes the background switch. Background instances never take focus, refuse print, save and DevTools and answer file choosers without a dialog. They never ask polkit. |
| `ARDIA_SWITCHES` | Feature switches. |
| `ARDIA_INSTANCE` | Read for the downloads folder only. |
| `HYPRLAND_INSTANCE_SIGNATURE`, `XDG_RUNTIME_DIR` | Become `--ardia-hyprland-instance` and `--ardia-hyprland-runtime-dir`, the only way the Hyprland socket reaches the PiP code. |
| `ARDIA_CLI_HOME`, `ARDIA_CLI_BIN_DIR`, `ARDIA_CLI_URL` | Passed to the `ardia` command's installer (absolute paths only for the first two). |
| `XDG_DATA_HOME`, `HOME` | Give the default CLI home, `${XDG_DATA_HOME:-$HOME/.local/share}/ardia/cli`. |
| `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_DATA_DIRS`, `HOME`, `PATH`, `XDG_CURRENT_DESKTOP` | Give the desktop folders (`LinuxDesktop()`): the autostart folder `${XDG_CONFIG_HOME:-$HOME/.config}/autostart`, the `applications` folders searched for `ardia.desktop` (the user's, then each of `${XDG_DATA_DIRS:-/usr/local/share:/usr/share}`), the folders searched for `xdg-settings`, `xdg-mime`, `env` and a link router's resolver (`omarchy-cmd-default-browser`), and the desktop names that pick how `xdg-settings` is run. Relative entries are dropped. |
| `ARDIA_PACKAGE_DIR` | Only with an explicit `--user-data-dir`: the folder read for `VERSION` and `cli/` instead of the one holding the browser binary. For tests of a raw build tree. |

It also reads `VERSION` beside the browser binary and appends `DevToolsAcceptDebuggingConnections` to `--disable-features`, as
the Mac app does: chrome://inspect's approval mode would replace the process's one DevTools handler, the `ardia`
command's token server.

`ARDIA_DATA_DIR` isn't read: pass `--user-data-dir`. Test hooks and authentication bypasses don't exist in this
build (`SignedForDistribution()` is true and `TestInstance()` false), with one exception: `--ardia-test-cast-sink`,
honoured only by the browser process of an instance started with its own `--user-data-dir`, registers Chromium's
test media route provider (`ac_test_media_route_provider.cc`, `TestFlag("mediaRouteProvider")`), which offers one
fake device, "Ardia Test Sink", and records routes without sending anything anywhere.

## How macOS stays unchanged

- **GN.** Linux sources are behind `is_linux` in `engine/chromium/src/chrome/browser/ardia/BUILD.gn` and in the
  `engine/ardiacore-linux` layer. The Mac layer (`engine/ardiacore`) is selected only for `mac`.
- **Patch series.** Manifest entries are `chromium <patch> [mac|linux|all]` and `layer <dir> [mac|linux|all]`; an
  omitted selector means shared. Apply, capture-base, materialize, files and check all use the same selection.
- **Series bases.** Mac arm64 keeps `series-base`. Other targets use `series-base-<os>-<cpu>`, and recorded platform
  metadata stops one target's base being reused for another.
- **Hosted windows.** The Linux Browser owns the shell window, so `chromium-window-hosted.patch`
  keeps it alive with an empty strip. Extension lookups and tab strip colours handle empty strips.
  `chromium-window-hosted-mac.patch` carries the Cocoa view behaviour.
- **Shared engine code.** Linux-only behaviour in shared `ac_*` files sits behind `BUILDFLAG(IS_LINUX)`:
  - the wiped secret reply (`Reply::SendSecret`, `SecretUTF8`);
  - card-number reauthentication;
  - the Linux reauth purpose strings.

  The macOS branches are the original lines.
- **Shared UI.** The changes there are seams whose default behaves as before:
  - `platform/windowClose.ts` (`managesWindowClose` returns false unless a platform registers a handler);
  - `platform/livePersistence.ts` (the default writes `live.json` with the same 800 ms debounce as before);
  - `decideWindowClose`/`decideLastTabClose` factored out of `state/windows/windowClose.ts`;
  - test ids on the extension popup.
- **Linux overrides.** Linux replaces shared modules through its own Vite aliases (`apps/desktop/vite.config.ts`).
  Its wording transforms (`src/platform/linux/wording/`: `linuxWording.ts`, `credentialWording.ts`, `syncWording.ts`, `calendarWording.ts`) rewrite
  exact strings at build time and fail the build when a shared string they replace changes. Mac wording can't ship on
  Linux, and the Linux copy can't drift silently.
- **Engine fetch.** `packages/ardiacore/scripts/fetch-engine.sh --arch linux-x86_64` dispatches to
  `scripts/linux/fetch-engine.sh`; without `--arch` the Mac path is unchanged.
- **Proof.** `pnpm --filter @ardia/desktop test:graph` asserts that the Linux production module graph loads nothing
  from `packages/demo` and only the Linux adapters it means to.

## Building on Linux

x64 Linux engine builds and development run in **`msi`'s WSL 2 Ubuntu**. For ARM64 Linux builds use
`AC_TARGET_CPU=arm64`. To use a prebuilt engine on an aarch64 machine, run
`packages/ardiacore/scripts/fetch-engine.sh --arch linux-arm64`. The package and release commands
default to x64, so pass `--cpu arm64` explicitly. See [Linux CI](linux-ci.md) for the release gates.

Use a dedicated build root, apart from any Mac Chromium tree. `01-sync.sh` is for a fresh tree and refuses to run
when an output directory exists; after that, builds are incremental.

Provision Chromium's Linux build dependencies first, along with Node 24, pnpm 12, Python 3, Git, util-linux `flock`,
and ImageMagick or Pillow. Helium's Docker build environment is a useful reference.

```bash
export AC_CHROMIUM_BUILD="$HOME/ardia-linux-build"
export AC_TARGET_OS=linux
export AC_TARGET_CPU=x64
export PYTHONDONTWRITEBYTECODE=1
mkdir -p "$AC_CHROMIUM_BUILD"

git clone https://chromium.googlesource.com/chromium/tools/depot_tools.git "$AC_CHROMIUM_BUILD/depot_tools"
git clone --depth 1 --branch 0.22.4 https://github.com/imputnet/helium-chromium.git "$AC_CHROMIUM_BUILD/helium"
git clone --depth 1 --branch 0.22.4.1 https://github.com/imputnet/helium-linux.git "$AC_CHROMIUM_BUILD/helium-linux"
git -C "$AC_CHROMIUM_BUILD/helium" fetch --depth 1 origin "$(sed -n 's/^helium_chromium_commit = //p' engine/patches/build/helium-pins.ini)"

source engine/patches/build/env.sh
scripts/agent/locked chromium -- engine/patches/build/01-sync.sh --apply
scripts/agent/locked chromium -- python3 scripts/engine/run-step3.py --platform linux --apply
scripts/agent/locked chromium -- python3 scripts/engine/run-capture.py --platform linux
scripts/linux/build.sh --apply --generate
```

- **Step 3 through the wrappers.** `run-step3.py` runs `03-helium.py` and stamps one full run on a fresh tree.
  `run-capture.py` runs `series.py capture-base` before step 4 and records the base it captured. Only a tree and base
  made that way can be packed into the series base the Engine series workflow checks against
  (`spec/engine/build.md`, "The series base archive").
- **Pins.** The tags must match `engine/patches/build/helium-pins.ini`. helium-linux's `helium-chromium` submodule
  may sit a few commits past the shared Helium tag; `03-helium.py` accepts that only when the two commits agree on
  everything the build reads (the patches, version files, lists and utils), which is why the `fetch` line brings in
  that commit.
- **Linux preparation.** It bootstraps `depot_tools`'s Python and replaces the Debian sysroot's hard-linked driver
  libraries with private copies (`normalize-sysroot.py`).
- **Build settings.** The build keeps the official configuration: phase-2 PGO, ThinLTO, CFI and the sandbox. The
  output is `out/Release_GN_linux_<cpu>/chrome`.
- **Build time.** A first build takes roughly five hours with six jobs on eight cores and 24 GB of RAM.
- **arm64.** Use `AC_TARGET_CPU=arm64`.

After that, rebuild incrementally (add `--generate` when GN arguments change):

```bash
scripts/linux/build.sh --apply
```

`build.sh` holds the chromium lock and runs `04-series.sh`, `02-gn-args.sh` (with `--generate`) and `05-build.sh`.
To inspect the configuration without touching a tree:

```bash
scripts/linux/build.sh --print-config
python3 engine/patches/series.py files --platform linux
```

## Installing on Linux

Every release with Linux on it, nightlies included, has these assets for x86-64 on its GitHub release page, each with
a `.sha256` file beside it (`sha256sum -c <asset>.sha256` checks a download):

- **Debian 13, Ubuntu 24.04 and later: the `.deb`.**

  ```bash
  sudo apt install ./Ardia-<version>-linux-x64.deb
  ```

  apt pulls in the libraries Ardia needs (NSS, GTK 3, ALSA, CUPS, libsecret, curl and the rest). The package makes
  `chrome-sandbox` setuid root, installs the AppArmor profile Chromium's sandbox needs on Ubuntu, and registers Ardia
  as an `x-www-browser` alternative. A newer `.deb` installs over an older one, and a nightly's version
  (`0.2.47~nightly.3`) sorts before its stable, so `apt install` of the stable upgrades it. `sudo apt remove ardia`
  removes it and `sudo apt purge ardia` leaves nothing behind outside your home folder, where your profile
  (`~/.config/ardia`) and the `ardia` command, if you turned it on (`~/.local/share/ardia`), stay.
- **Fedora, RHEL-family and openSUSE: Ardia's rpm repository.** Add the repository and install from it, so dnf or
  zypper checks the package's signature and the repository's. On Fedora 41 and later (dnf5), then on the RHEL 9 family
  (dnf4, with `dnf-plugins-core`), then on openSUSE:

  ```bash
  sudo dnf config-manager addrepo --from-repofile=https://ardia.dev/rpm/ardia.repo
  sudo dnf install ardia

  sudo dnf config-manager --add-repo https://ardia.dev/rpm/ardia.repo
  sudo dnf install ardia

  sudo zypper addrepo https://ardia.dev/rpm/ardia-zypper.repo
  sudo zypper install ardia
  ```

  dnf and zypper ask once to trust Ardia's RSA key, `https://ardia.dev/rpm/ardia.asc` (`scripts/linux/rpm/ardia.asc`),
  which signs every `.rpm` and the repository's metadata, and refuse a package or metadata it didn't sign. Or install
  the release page's `.rpm` from the file:

  ```bash
  sudo rpm --import https://ardia.dev/rpm/ardia.asc
  rpm -K ./Ardia-<version>-linux-x64.rpm
  sudo dnf install ./Ardia-<version>-linux-x64.rpm

  sudo rpm --import https://ardia.dev/rpm/ardia.asc
  sudo zypper install ./Ardia-<version>-linux-x64.rpm
  ```

  zypper checks a file's signature against the imported key and refuses it without one. dnf doesn't check a file
  you name (`localpkg_gpgcheck` is off), so `rpm -K` is what checks it there: it must say `digests signatures OK`.
  dnf and zypper pull in the libraries Ardia needs, computed from its binaries. The package makes `chrome-sandbox`
  setuid root and, where AppArmor reads the 4.0 ABI, installs the AppArmor profile. Installing the `.rpm` from its
  file also adds the repository (`/etc/yum.repos.d/ardia.repo` and `/etc/zypp/repos.d/ardia.repo`, both
  `https://ardia.dev/rpm/stable/` with `gpgcheck` and `repo_gpgcheck` on), the way Chrome's `.rpm` does, so
  `sudo dnf upgrade` and `sudo zypper update` bring each stable release with the rest of the system, checked; nightlies
  stay on the release page, and a nightly install moves to the next stable through the repository, which sorts after
  it (`0.2.47~nightly.3` before `0.2.47`). Ardia says when a release is out but leaves installing it to dnf or zypper.
  The repository files are `%config(noreplace)`, so an edit (`enabled=0`) survives upgrades, and Ardia's update
  dialog then points to the release page instead of dnf or zypper. `sudo dnf remove ardia`
  or `sudo zypper remove ardia` leaves nothing behind outside your home folder but an imported key, which stays in
  rpm's keyring, and a repository file you edited, which rpm keeps as `ardia.repo.rpmsave`.
- **Immutable distributions and any distribution with Flatpak: the `.flatpak`.**

  ```bash
  flatpak install --user ./Ardia-<version>-linux-x64.flatpak
  flatpak run dev.ardia.Ardia
  ```

  It is `dev.ardia.Ardia` on Flathub's `org.freedesktop.Platform` runtime and Chromium base app, which flatpak
  fetches from Flathub on the first install. Chromium's sandbox runs through zypak, so it needs neither user
  namespaces nor a setuid helper. Your profile lives in `~/.var/app/dev.ardia.Ardia`. Updates are the same command
  with the new release's `.flatpak`; Ardia says when one is out. Ardia isn't on Flathub yet: the submission is ready
  ([flathub.md](flathub.md)), and once it is live, `flatpak install flathub dev.ardia.Ardia` installs it and `flatpak update`
  keeps it current. `flatpak uninstall --delete-data dev.ardia.Ardia` removes it and its data. What works differently
  in the sandbox is under Packaging and installing › Flatpak.
- **Arch Linux (x86_64)**. The stable and nightly repositories both provide `ardia-bin`. An existing
  installation from a release's PKGBUILD upgrades in place. Choose one repository. Nightly also receives
  newer stable builds. Pacman uses this choice independently of the browser's update setting.

  Download the signing key and check the full primary fingerprint against this guide from a trusted checkout.
  Stop if you see more than one primary key or if the fingerprint differs from
  `A7B4 D285 1BB4 4561 DD10 C03B 4847 42F0 A39B 0332`. Trusting a key in pacman applies system-wide.

  ```bash
  curl -fLSs https://ardia.dev/arch/ardia.asc -o ardia.asc
  gpg --show-keys --fingerprint ardia.asc
  ```

  After verifying the fingerprint, add and locally sign that key.

  ```bash
  sudo pacman-key --add ardia.asc
  sudo pacman-key --lsign-key A7B4D2851BB44561DD10C03B484742F0A39B0332
  ```

  Append one of these sections to `/etc/pacman.conf`, after the distribution repositories.
  For stable use

  ```ini
  [ardia]
  SigLevel = Required TrustedOnly
  Server = https://ardia.dev/arch/stable/$arch
  ```

  For nightly use

  ```ini
  [ardia-nightly]
  SigLevel = Required TrustedOnly
  Server = https://ardia.dev/arch/nightly/$arch
  ```

  On Arch run `sudo pacman -Syu --needed ardia-bin`. On Omarchy run `omarchy update`, then
  `sudo pacman -S --needed ardia-bin` for a fresh install. Check the selected repository with
  `pacman -Si ardia-bin`. Future system upgrades pick up new versions. Restart Ardia after an upgrade.
  To leave the repository, remove its section, then remove the key with
  `sudo pacman-key --delete A7B4D2851BB44561DD10C03B484742F0A39B0332` if no other channel uses it.

  To install a specific release manually, download its Arch source package. The PKGBUILD pins the tarball's
  SHA-256 digest.

  ```bash
  tar xf ardia-bin-<version>.src.tar.gz
  cd ardia-bin
  makepkg -si
  ```

  `sudo pacman -R ardia-bin` removes it.
- **Any distribution, no install: the AppImage.**

  ```bash
  chmod +x Ardia-<version>-linux-x64.AppImage
  ./Ardia-<version>-linux-x64.AppImage
  ```

  It needs unprivileged user namespaces, which Ubuntu 24.04 and later restrict: there it refuses to start and says
  so; use the `.deb`.
- **Any distribution: the tarball.**

  ```bash
  tar xf Ardia-<version>-linux-x64.tar.xz
  sudo ./ardia/install.sh
  ```

  It installs under `/usr` (or `--prefix`), and no package manager knows about it: install the libraries yourself, and
  to remove it delete `<prefix>/lib/ardia`, `<prefix>/bin/ardia`, the desktop entry, the icon,
  `/usr/share/polkit-1/actions/dev.ardia.linux.policy` and, on Ubuntu, `/etc/apparmor.d/ardia`.

The `.deb`, a tarball installed with `install.sh` and the AppImage update themselves from each release's signed
self-update manifest (`lib/ardia/ardia-update`, under Packaging and installing). `ardia-bin` updates through pacman after
repository enrollment or by building the next Arch source package, the `.rpm` through dnf or zypper from Ardia's repository (`dnf upgrade`,
`zypper update`) and the Flatpak by installing the new `.flatpak`: Ardia tells you about a new release and leaves
installing it to you.

## Packaging and installing

```bash
app_lib=$(scripts/linux/build-gpui.sh app-lib)
source engine/patches/build/env.sh
python3 scripts/linux/package.py \
  --out "$CB/chromium_git/chromium/src/out/$GN_OUT_CONFIGS" \
  --app-lib "$app_lib" \
  --content-blocker "$(scripts/linux/fetch-ubo.sh)" \
  --destination "$CB/artifacts/ardia-linux-$AC_TARGET_CPU.tar.xz"
```

- **App library.** `--app-lib` is the GPUI app built from `crates/ardia-app-host`; it ships as
  `lib/ardia/libardia_app.so`, which the engine loads at start. `scripts/linux/build-gpui.sh` builds it
  with its pinned cargo-zigbuild and zig against glibc 2.28, and package.py reads its ELF
  version table (`scripts/linux/glibc_baseline.py`) and refuses a library that needs a newer glibc or
  any `GLIBC_*` tag that is not a plain version (`GLIBC_ABI_DT_RELR`, `GLIBC_PRIVATE`), so the packages install
  where the engine runs (RHEL 9 has glibc 2.34). The retired web UI (`--ui`, `lib/ardia/ardia-ui`) is refused.

- **Formats.** `--deb <path>`, `--rpm <path>` and `--appimage <path>` build a `.deb`, an `.rpm` and an AppImage from
  the same tree. The Flatpak is built from the finished tarball (`linux_formats.py from-tarball --flatpak <path>`).
  `release.sh` builds all five and smoke-tests the tarball, the `.deb`, the `.rpm` and the AppImage.
- **Launcher.** Every format starts through `lib/ardia/ardia-launch`, which decides the sandbox before it runs
  `ardia`: user namespaces when the kernel allows them and AppArmor doesn't restrict them (or a profile grants
  `userns` to this `ardia`), else the setuid-root `chrome-sandbox` beside it on a mount without `nosuid`. Otherwise it
  says why on stderr and exits 1, whatever the format: Ardia never runs without the sandbox on its own. A tarball run
  in place points at `sudo install.sh` or the `.deb`; an AppImage points at the `.deb` (the sandbox helper and the
  AppArmor profile) or at the `sysctl` that allows user namespaces for the reason it found. Only a user who passes
  `--no-sandbox` runs without it: the launcher adds `--ardia-sandbox-decision=Ardia was started with --no-sandbox`, and
  the shell says so once per launch and counts `launches_without_sandbox`. Before any of that, a first argument that
  is a command word goes to the `ardia` command: `$ARDIA_CLI_HOME/current/bin/ardia` when set, then
  `$ARDIA_DATA_DIR/ProgramsV3/cli/current/bin/ardia` when set, then the old install's
  `${XDG_DATA_HOME:-$HOME/.local/share}/ardia/cli/current/bin/ardia` (when `ARDIA_CLI_HOME` is unset), or else the
  Command Line plugin's copy at `${XDG_DATA_HOME:-$HOME/.local/share}/ardia-gpui/ProgramsV3/cli/current/bin/ardia`. Where this
  launcher is the system `ardia`, Ardia links `~/.local/bin/ardia` to the same launcher (`spec/cli.md`), so both
  PATH orders reach the launcher and the browser still opens bare, for URLs, files, `--incognito` and `--new-window`.
- **`.deb`.** Installs under `/usr` (`/usr/bin/ardia` links the launcher), with `chrome-sandbox` setuid root, the
  polkit policy and the AppArmor profile; details under Debian package below.
- **`.rpm`.** The `.deb`'s `/usr` tree with rpm's dependency generator; details under RPM package below.
- **Flatpak.** `dev.ardia.Ardia`, whose launcher hands Chromium to cobalt and zypak; details under Flatpak below.
- **AppImage.** AppImage's static type 2 runtime and `mksquashfs` (zstd) from a toolset pinned by SHA-256, cached in
  `~/.cache/ardia-appimage`. It carries no setuid helper and needs user namespaces. Where they're restricted
  (Ubuntu 24.04 and later) it refuses to start. Its `share/polkit-1/actions/dev.ardia.linux.policy` contains only
  the reauthentication action. The AppImage never installs it. On polkit 126 or later an administrator can
  [install it under `/etc`](../../apps/docs/docs/linux.mdx#use-polkit-for-appimage-password-prompts) when
  the login-password fallback is unavailable.

That makes a dev package. A release adds `--version <version>` and `--cli <ardia-cli-<version>-linux-x64.tar.gz>`, the
pinned `linux-x64-standalone` command renamed for this version (`scripts/release/official-plugins.py linux-cli <version>
<out>`); the pin's `linux-x64` artifact is the `cli/` plugin folder Settings › Plugins installs.
`scripts/linux/release.sh <version>` runs the whole release build, the smoke gate included, and prints the upload
command ([linux-ci.md](linux-ci.md) › Linux releases).

- **Version and CLI.** `--version` must match `<major>.<minor>.<patch>` or `<major>.<minor>.<patch>-<channel>.<n>`, and
  `--cli` needs it. package.py checks the CLI tarball before copying it:
  - its name must carry the same version and `linux-x64`;
  - its `.sha256` file, when one sits next to it, must match;
  - every entry must sit under `ardia-cli-<version>/`, including `bin/ardia`.
- **Content blocker.** `fetch-ubo.sh` prepares the same pinned, patched uBlock Origin build macOS embeds, by running
  `crates/ardia-app/resources/ubo.sh` with `flock` and `sha256sum` standing in for `lockf` and `shasum`. Without
  `--content-blocker` the package has no blocker, and Settings says so.
- **Blocker layout.** package.py copies the prepared blocker to `lib/ardia/Resources/Extensions/ublock` and writes
  `Resources/Extensions/ublock.fingerprint` beside it, the layout the GPUI app's content blocker reads on every
  platform.
- **Modes.** package.py sets every directory and executable to 0755 and every other file to 0644 before archiving,
  so a package built under a umask of 002, Ubuntu's default, matches one built under 022.
- **Compression.** package.py streams the tar through `xz -T0 -6`, every core at once (`xz -T0 -0` with `--fast`, which
  only CI's throwaway packages use).
- **Archive contents.**
  - `bin/ardia`;
  - `lib/ardia/ardia`, the engine's `chrome` renamed so the browser's processes are named `ardia`, and the Chromium
    runtime files from the allowlist in `scripts/linux/runtime_files.py`;
  - `lib/ardia/chrome`, a script that runs `ardia`, so a browser started before the rename finds its own path when it
    restarts after an update. It can go once no supported release predates the rename. Chromium's singleton and Mesa's
    per-application defaults still expect the name `chrome` ([known issue](../../spec/known-issues/linux-binary-name.md));
  - `lib/ardia/libardia_app.so`;
  - `lib/ardia/Resources/Extensions/ublock` and `Resources/Extensions/ublock.fingerprint`;
  - `lib/ardia/VERSION` (with `--version`), one line with the Ardia version (`0.2.44`, `0.2.44-nightly.3`);
  - `lib/ardia/ardia-update` (mode 0755), the self-update helper, `lib/ardia/ardia-update-verify` (0755, with
    `--update-verify`), the static `ardia-update-core` verifier it checks every manifest and package with
    (`scripts/linux/update-verify.sh` builds it for `x86_64-unknown-linux-musl` or `aarch64-unknown-linux-musl`; a package without it reports
    `unsupported noVerifier` and never updates itself), and `lib/ardia/linux-update.pem` (0644), the Ed25519 public
    key the manifests are signed for;
  - `lib/ardia/cli/` (with `--cli`): `ardia-cli-install.sh` (`apps/cli/install.sh`, the pinned installer from
    ardia-browser/plugins; `scripts/release/official-plugins.py check` holds it to the pin, mode 0755),
    `ardia-cli-<version>-linux-x64.tar.gz` and `ardia-cli.sha256` (the digest is its first token), the `ardia`
    command's installer, tarball and pinned digest. When the CLI is turned on, the browser installs from these files
    with `ardia-cli-install.sh --version <VERSION> --sha256 <digest>` and `ARDIA_CLI_URL=file://…`;
  - the desktop entry and icon;
  - `share/polkit-1/actions/dev.ardia.linux.policy`;
  - `share/apparmor.d/ardia`, the AppArmor profile `install.sh` installs on Ubuntu;
  - `install.sh`.
- **Running it.** Run the extracted `bin/ardia`. `node scripts/linux/smoke-gpui.mjs --package <tarball> --out <dir>`
  checks the layout, starts it under Xvfb and drives it over `ArdiaControl.sock`.
  On X11 and on Wayland it also loads a probe extension (`--load-extension`, with
  `--disable-features=DisableLoadExtensionCommandLineSwitch`), opens it from the page menu through Site Controls, and
  requires its popup over the page, a click inside it, its own `window.close()` and Ardia still running afterwards.
  With `--wayland` it runs on a headless sway instead (`WLR_BACKENDS=headless`, `WLR_HEADLESS_OUTPUTS=1`, pixman, a private
  `XDG_RUNTIME_DIR`, one 1280x1024 output, no Xwayland and no `DISPLAY`) and also proves the page reached the screen
  and takes input: `grim` must find the smoke page's magenta fill covering exactly the viewport the page reports, with
  its yellow field where the page put it (`wayland-page.png`); a click through `swaymsg seat - cursor` on the field
  must reach the page exactly once (the smoke holds a `zwlr_virtual_pointer_v1` so the seat has a pointer), and still
  exactly once after typing; `wtype` must type `ardiawayland42` into it exactly once; and `/proc/<pid>/maps` must show the browser process mapping only
  the packaged `lib/ardia/libwayland-client.so.0`. It needs `sway`, `grim` and `wtype`
  (`scripts/linux/apt-install.sh sway grim wtype`); a release fails when its engine has no shared libwayland or its `chrome` lacks the `ardia-shared-wayland-display` switch, and says which.
- **The shared libwayland contract.** When `chrome` has `DT_NEEDED libwayland-client.so.0`, the package can't start
  even on X11 without it, so `runtime_files.py` (and through it `package.py`, `publish-engine.sh` before and after
  stripping, `fetch-engine.sh` and `release.sh`) requires the file, its SONAME, `$ORIGIN` as the first entry of `chrome`'s
  RUNPATH (or RPATH when there is no RUNPATH), the client ABI the GPUI app calls exported as defined dynamic symbols, and glibc needs no newer
  than 2.28. A file `chrome` doesn't link is refused too; an engine with neither stays valid. On a build host of the
  library's CPU it also loads the library in a child process (`wayland_dispatch_probe.py`), gives a `wl_registry` a
  `wl_proxy` dispatcher, as GPUI's `wayland-backend` does for every proxy, and requires one event to reach it. Official
  builds turn on CFI, and a libwayland built with `cfi-icall` traps (SIGILL) on every call into a dispatcher or log
  handler from another library, so `wayland_client_shared` is built with `//build/config/sanitizers:cfi_icall_disable`
  (#7153).
  Test with a throwaway `--user-data-dir` and keep the sandbox on. The tarball has no setuid sandbox helper and the
  installed AppArmor profile does not cover a temporary extraction path, so the smoke run needs a host that lets the
  extracted `ardia` create unprivileged user namespaces. On Ubuntu 23.10 and later that means
  `kernel.apparmor_restrict_unprivileged_userns=0` (as the Linux workflow sets); otherwise the launcher refuses to
  start before `hello`.
- **Installing.** `sudo ./ardia/install.sh` installs under `/usr`. It also accepts `--prefix /opt/ardia` and
  `--destdir <staging root>`.
  - Without `--destdir` it must run as root and refuses otherwise, so it never leaves a partial install. Installed
    files are owned by root.
  - It copies `lib/ardia` whole, so `VERSION`, `cli/` and the update helper come along. It copies it to
    `<prefix>/lib/ardia.new-<pid>` first, then swaps it in with one atomic `mv --exchange` where coreutils has it
    (9.5 and later), or else two renames (the old tree to `ardia.old-<pid>`, the new one to `ardia`), and deletes the
    old tree, so a running Ardia keeps the files it has open and a failed copy
    leaves the old install whole. A failure between the renames puts the old tree back; leftovers of a run that died
    are removed by the next one.
  - It always installs the polkit policy at `<destdir>/usr/share/polkit-1/actions` (mode 0644), whatever the prefix.
    Without the policy Ardia tries the login-password fallback. The update action's `org.freedesktop.policykit.exec.path` names
    `/usr/lib/ardia/ardia-update`; for another prefix `install.sh` rewrites it to `<prefix>/lib/ardia/ardia-update`.
    Because that action runs the helper as root without a password, `install.sh` keeps it only when every folder from
    `/` down to `<prefix>/lib/ardia` is owned by root and writable by no one else and the helper is root's, mode 0755
    (with `--destdir`, only for `--prefix /usr`); otherwise it installs the policy without it, says so, and that
    install reports `unsupported noPolicy` and doesn't update itself.
- **Debian package.** `package.py --deb <path> --version <version>` (`scripts/linux/linux_formats.py`) builds it from
  the staged tree with `dpkg-deb`, so it needs `dpkg-deb` and `readelf` (`apt install dpkg binutils`, Arch:
  `pacman -S dpkg binutils`):
  - `/usr/lib/ardia` is the tarball's `lib/ardia`, with `/usr/bin/ardia` a link to its launcher, the desktop entry
    pointed at `/usr/bin/ardia`, the AppArmor profile at `/usr/share/ardia/apparmor/ardia` and
    `/usr/share/doc/ardia` (copyright, changelog). `DEBIAN/md5sums` lists every file;
  - its version is the Ardia version with `-` turned into `~` (`0.2.47~nightly.3`), so a nightly sorts before its
    stable. A `.deb` needs `--version`;
  - `Depends` comes from the binaries: every `NEEDED` library of the ELF files in `lib/ardia` (the Qt shims excepted:
    Chromium loads them only on Qt desktops) maps to its Debian package with the 64-bit-time name first
    (`libasound2t64 | libasound2`), `libc6`'s minimum is the highest `GLIBC_` symbol version, and the list adds what
    Chromium loads at run time (GTK 3, libsecret, Liberation fonts, xdg-utils) and `curl`, which the bundled CLI
    installer downloads with, and `openssl` (the update helper used it before `ardia-update-verify`; it stays until
    the packaging fixtures under `engine/patches/build/tests` drop it). A library with no
    package in `SONAME_PACKAGES` fails the build, so a new engine dependency can't ship unnoticed. The GPU stack is
    loaded with `dlopen`, so no `NEEDED` entry names it: `DEB_GPU_LOADED_AT_RUNTIME` adds `libegl1` and `libgl1`
    (ANGLE's EGL and GLX backends, and wgpu's GLES fallback), `libgl1-mesa-dri`, and `libvulkan1` with
    `mesa-vulkan-drivers | vulkan-icd` (wgpu's Vulkan renderer for the GPUI shell), so a minimal Ubuntu install gets a
    working GPU path instead of a blank window or SwiftShader. polkit and `pkexec` are `Recommends`;
  - it `Provides: www-browser`; `postinst` makes `chrome-sandbox` setuid root, copies the AppArmor profile to
    `/etc/apparmor.d/ardia` and loads it where `/etc/apparmor.d/abi/4.0` exists, as `install.sh` does, and registers
    `/usr/bin/ardia` as the `x-www-browser` and `gnome-www-browser` alternative (priority 100), also on dpkg's
    `abort-remove`, `abort-deconfigure` and `abort-upgrade` rollbacks; `prerm` unregisters it only on `remove`, so a
    deconfigure that dpkg rolls back keeps an admin's choice, and `postrm` unloads and deletes the profile (and its cache) on remove and purge.

  `scripts/linux/deb-install-test.sh <deb>` installs it with apt, without its Recommends, in `debian:13` and
  `ubuntu:24.04` containers (Ubuntu with the apparmor package): the dependencies resolve, `libEGL.so.1`, `libGL.so.1`,
  `libvulkan.so.1`, a Vulkan driver and a Mesa EGL/GL driver are installed, a build from before the rename (this `.deb` with the browser
  moved back to `lib/ardia/chrome` and the profile attached there) upgrades to it while its browser runs, and that
  browser relaunches through `lib/ardia/chrome` into `lib/ardia/ardia`, `ldd` finds every library, `ardia --version` runs,
  `chrome-sandbox` is setuid root, the browser alternatives and `curl` are there, the profile appears only with the
  4.0 ABI, and `apt purge` leaves the file system as it was before the install. apt retries each download and each
  image pull is retried, so a network flake doesn't fail it.
- **RPM package.** `package.py --rpm <path> --version <version>` (`linux_formats.build_rpm`) builds it with
  `rpmbuild` from the same `/usr` tree as the `.deb` (`apt install rpm cpio` on Ubuntu, `dnf install rpm-build`):
  - `/usr/lib/ardia`, `/usr/bin/ardia` (a link to the launcher), the desktop entry pointed at `/usr/bin/ardia`, the
    icon, the polkit policy, the AppArmor profile at `/usr/share/ardia/apparmor/ardia` and
    `/usr/share/licenses/ardia/copyright`, all owned by root, with `chrome-sandbox` setuid root (mode 4755 in the
    payload, so no scriptlet has to set it). It co-owns the polkit, icon and licence folders it puts files in, so
    removing it leaves no empty folder on a system without polkit or the hicolor theme;
  - its version is the Ardia version with `-` turned into `~` (`0.2.47~nightly.3`), which rpm sorts before
    `0.2.47`; release `1`, architecture `x86_64`, named `Ardia-<version>-linux-x64.rpm`;
  - `Requires` comes from rpm's own generator over the ELF files and scripts, minus every library `lib/ardia`
    bundles (`__requires_exclude`, built from the tree's `*.so*` names) and the Qt shims' libraries
    (`__requires_exclude_from`); it provides none of its bundled libraries. It adds what Chromium loads at run time
    (GTK 3, libsecret, `libEGL.so.1` and `libGL.so.1` by soname, `libvulkan.so.1` when `lib/ardia` doesn't bundle the
    loader, Liberation fonts, xdg-utils, ca-certificates), `curl` or
    `curl-minimal` for the CLI installer and `openssl`, and recommends polkit, `/usr/bin/pkexec`, and the Mesa GL and
    Vulkan drivers as `(Mesa-dri or mesa-dri-drivers)` and `(libvulkan_lvp or mesa-vulkan-drivers)`, openSUSE's names
    first since `rpm-install-test.sh` hands zypper the first alternative. No build-id links, debuginfo or brp scripts, so the
    binaries ship as built;
  - the policy leaves out the `dev.ardia.linux.update` action: rpm owns the files, so `ardia-update kind` says
    `managed` and Ardia never installs an update itself, and `lib/ardia/package-manager` says `rpm` so the update
    dialog gives the `.rpm`'s steps (Updates and kill switches); the build fails without `libardia_app.so`;
  - `%post` installs and loads the AppArmor profile where `/etc/apparmor.d/abi/4.0` exists and refreshes the desktop
    and icon caches; `%postun` takes the profile away only on removal (`$1` is 0), not on an upgrade;
  - `/etc/yum.repos.d/ardia.repo` (`scripts/linux/rpm/ardia.repo`) and `/etc/zypp/repos.d/ardia.repo`
    (`scripts/linux/rpm/ardia-zypper.repo`), both `%config(noreplace)`, subscribe the system to
    `https://ardia.dev/rpm/stable/` with `gpgcheck` and `repo_gpgcheck` on and `gpgkey=https://ardia.dev/rpm/ardia.asc`.
    Two files because dnf5's `config-manager addrepo` refuses zypper's `autorefresh`, and zypper refreshes a
    repository on its own only with it; the dnf one adds `skip_if_unavailable=1`, so ardia.dev being down never fails a
    system update. The package co-owns `/etc/yum.repos.d`, `/etc/zypp` and `/etc/zypp/repos.d`, so removing it from a
    Fedora system leaves no `/etc/zypp`. The key is fetched over HTTPS, not a `file://` path in the package, so the
    file served at `https://ardia.dev/rpm/ardia.repo` is the packaged one byte for byte (an install over a repository
    added by hand writes no `.rpmnew`), and the key can change with a release. The site serves both files and the key
    from `apps/site/public/rpm`, which `test_linux_distro_packages.py` keeps identical to `scripts/linux/rpm`.

  **Signing and the repository.** The `.rpm` `release.sh` builds is unsigned. `scripts/linux/rpm/sign-release.sh --dir
  <dir> --key <private key>` signs it (`rpmsign --addsign`, an rpm v4 RSA/SHA-256 header signature), refuses a key
  that isn't RSA or isn't `scripts/linux/rpm/ardia.asc`, checks the result with `rpm -K` against that key in a scratch
  rpmdb, rewrites the `.sha256` and the `rpm` digest line of `provenance.txt` and adds `rpm signed <fingerprint>
  <sha256>` there, the digest of the `.rpm` as signed. It signs with any key `ardia.asc` holds: the file keeps every
  key that ever signed for Ardia, so a key rotation ([linux-ci.md](linux-ci.md) › The rpm signing key) never changes a URL. It then builds the repository with `createrepo_c` (gzip
  metadata, no sqlite, revision = the version, every package located at
  `https://github.com/ardia-browser/ardia/releases/download/v<version>/` through `xml:base`), signs `repomd.xml` with a
  detached armored `repomd.xml.asc`, verifies it, and writes each file flat as `ardia-rpm-repodata-<name>`, since a
  release asset can't hold a `/`, once `scripts/linux/rpm/repodata.py check` passes: every file `repomd.xml` lists is
  there at its listed sha256, size and unpacked sha256, and the primary metadata offers exactly `ardia` at this
  version, at the signed `.rpm`'s sha256, located on this version's release. Versions follow `package.py`'s
  `<major>.<minor>.<patch>[-<channel>.<n>]` everywhere: `sign-release.sh`, `repodata.py`, nginx's package route and
  the test server, which `test_linux_distro_packages.py` checks against `package.py`. The key is one RSA 4096 signing key (RHEL 9's
  rpm and zypper don't take Ed25519), made with `scripts/linux/rpm/new-signing-key.sh`; its private half is the
  `LINUX_RPM_GPG_PRIVATE_KEY` secret.

  `https://ardia.dev/rpm/stable/` is nothing but redirects (`infra/site/nginx.conf`), like `appcast.xml`:
  `repodata/<name>` (`[0-9A-Za-z][0-9A-Za-z._-]{0,127}`) goes to the latest stable release's
  `ardia-rpm-repodata-<name>`, and `Ardia-<version>-linux-x64.rpm` to that release's `.rpm`, for zypper, which
  ignores `xml:base` and asks for the package beside the metadata (dnf follows `xml:base` straight to GitHub). Every
  answer is `Cache-Control: no-store`. A `repomd.xml` fetch also mirrors a counts-only telemetry event,
  `rpm_repo_check { client }` (`dnf`, `zypper`, `packagekit` or `other`, read from the User-Agent; nothing else is
  passed on), beside the Mac's `update_check`: watch its daily count by client for how many rpm installs check for
  updates. Only a stable release carries the metadata, because `releases/latest` skips prereleases; a stable that
  ships no `.rpm` (no Linux build, or the `.rpm` dropped) gets the previous stable's `ardia-rpm-repodata-*` copied onto
  it by `publish.sh` (`scripts/linux/rpm/previous-repodata.sh`), whose package locations still point at that older
  release, so the repository never empties; `previous-repodata.sh` first checks every file against the `digest` GitHub
  lists for it, runs `repodata.py`, verifies `repomd.xml.asc` with `scripts/linux/rpm/ardia.asc` where gpg is
  installed, and checks the `.rpm` it offers is on its release at the sha256 it gives; a failure leaves it behind with
  a warning. `scripts/linux/release-assets.sh`, which the Release workflow runs before it tags and `publish.sh` runs
  to collect the uploads, checks a shipped `.rpm`'s sha256 against the `rpm signed` line, and on a stable runs
  `repodata.py check` with the version and that sha256 and checks `repomd.xml` and `.asc` against the
  `rpm repo <sha256> <sha256>` line `sign-release.sh` writes after verifying the signature, so an `.rpm` rebuilt after
  signing, metadata from another build, or a signature that doesn't match never ships.

  `scripts/linux/rpm-install-test.sh <rpm>` signs it and an older build made from it (`--older`, by default the
  version before it with a file only it carries, and the browser at `lib/ardia/chrome` with the profile attached there,
  as before the rename) with a key made for the run, as `sign-release.sh` does in an
  `ubuntu:24.04` container like the release's, and installs them in `fedora:43` (dnf5, rpm 6) and `almalinux:9`
  (dnf4, rpm 4.16) with dnf (AlmaLinux keeps its `curl-minimal`, so a `curl` requirement would conflict there) and
  `opensuse/tumbleweed` with zypper (Tumbleweed with AppArmor's parser and ABI files, so its run covers the profile),
  side by side. Each image gets its own container network with a sidecar HTTPS server
  (`scripts/linux/rpm/test-repo-server.py`) answering as `ardia.dev`, `github.com` and GitHub's asset host behind a
  certificate authority made for the run, redirecting as nginx and GitHub do, so the packaged repository files are
  what is tested (`scripts/linux/rpm/install-check.sh` runs inside): `rpm -K` passes with the key and fails with
  another; with `https://ardia.dev/rpm/ardia.repo` (`dnf config-manager`) or `ardia-zypper.repo` (`zypper addrepo`)
  added by hand, `dnf install ardia` and `zypper install ardia` refuse a tampered `repomd.xml` and a package signed by
  another key and then install this one, dnf on a fresh system so it imports the key from `gpgkey` (zypper runs this
  last, after the key is imported); zypper refuses the `.rpm` until `rpm --import https://ardia.dev/rpm/ardia.asc` and then installs it
  without `--allow-unsigned-rpm`; the older build installed from its file subscribes the system and upgrades to this
  one through `dnf upgrade` or `zypper refresh` and `update`, while a `repomd.xml` changed after signing and the same
  package signed by another key are refused, over their signatures; the dependencies resolve, the older build
  upgrades to it from its file, its own file goes and `lib/ardia/chrome` becomes the relaunch script, `rpm --verify` passes, `rpm -qc` lists the two repository
  files, `ldd` finds every library, `ardia --version` runs, `chrome-sandbox` is setuid root, the desktop entries
  validate, the policy has no update action, `ardia-update kind` is `managed`, the package marker says `rpm`, and
  removing it leaves the file system
  as it was (the desktop and icon caches the distribution regenerates aside), but for an edited `ardia.repo`, which
  rpm keeps as `ardia.repo.rpmsave`.
- **Flatpak.** `linux_formats.py from-tarball --tarball <tarball> --version <version> --flatpak <path>` writes the
  manifest (`flatpak_manifest`) and builds it with `flatpak-builder --user` and `flatpak build-bundle`, fetching the
  runtime, SDK and base app from Flathub. It needs `flatpak` and `flatpak-builder`, and a system D-Bus where flatpak
  checks parental controls (Ubuntu's does).
  - **Manifest.** `dev.ardia.Ardia` on `org.freedesktop.Platform` and `org.chromium.Chromium.BaseApp`, both
    `FLATPAK_BRANCH`. Two modules: zypak, pinned by tag and commit, and `ardia`, whose source is the release
    tarball (an `archive` with its sha256). It copies `lib/ardia` to `/app/lib/ardia`, links `/app/bin/ardia` to the
    launcher, installs `/app/etc/cobalt.ini` and exports the desktop entry, icon and metainfo under the app id.
    `linux_formats.py flathub --version <version> --sha256 <tarball sha256> --out <folder> [--screenshots-ref <tag or
    commit>]` writes the same manifest with the published tarball's URL, its metainfo, `cobalt.ini` and
    `flathub.json` (x86_64 only): the files a Flathub submission needs ([flathub.md](flathub.md)). Only that manifest's
    tarball carries `x-checker-data`, a `json` checker on the latest GitHub release with `is-main-source`, so
    Flathub's bot opens one pull request per stable release that bumps the tarball and adds the metainfo `<release>`;
    zypak has a `git` checker on its `v*` tags.
  - **Metainfo.** One generator (`flatpak_metainfo`) for the bundle and Flathub: Flathub's quality guidelines'
    summary, a three-paragraph description, the screenshots in `scripts/linux/flathub/screenshots` (real captures of
    the Flatpak, pinned to a tag or commit on `raw.githubusercontent.com`, `v<version>` by default), light and dark
    brand colours from the site's `--golden` and `--forest`, homepage, bug tracker, source, contribute and donation
    URLs, keywords, keyboard, pointer and touch support, a 768 px display, an OARS rating (a daily anonymous
    opened-today count is sent with sharing off; other usage data is opt-in) and the last five stable releases, each with its `On Linux` lines from `apps/site/src/content/release-notes/<version>.md`
    and a link to its notes.
  - **Sandbox.** In a Flatpak (`/.flatpak-info` and `FLATPAK_ID`), `ardia-launch` execs `cobalt`, the BaseApp's
    launcher, which starts `/app/lib/ardia/ardia` through `zypak-wrapper.sh`: zypak stands in for the setuid
    `chrome-sandbox` (kept, not setuid) with Flatpak's own sandbox. cobalt reads extra switches from
    `~/.var/app/dev.ardia.Ardia/config/ardia-flags.conf`, one per line. `ExposePids` is optional, so a host without
    Flatpak's expose-pids still starts without a dialog.
  - **Permissions.** Network, IPC, Wayland with X11 as fallback, PulseAudio, CUPS, smart cards (FIDO keys), all
    devices (GPU, webcams, security keys), Downloads, PipeWire, notifications, the Secret Service and KWallet,
    the file manager, the screensaver inhibitor, UPower and Chromium's MPRIS name, and read-only access to every
    folder Import reads (Chromium-family profiles under `xdg-config`, Firefox, LibreWolf and Zen, and their Flatpak
    and Snap folders). A test reads the import table out of `ac_linux_import_readers.cc` and fails if a folder is
    missing from the grants.
  - **Updates.** `ardia-update kind` says `managed` inside a Flatpak, so Ardia only tells you about a release and
    offers its page, saying to install the new `.flatpak` (the build writes `flatpak` to
    `/app/lib/ardia/package-manager`, and fails without `libardia_app.so`). It names no `flatpak update` command: the bundle has no remote, so that command
    finds nothing. The Flathub manifest writes no marker, so a Flathub build gets the generic steps until it does
    ([flathub.md](flathub.md) › What changes in Ardia).
  - **Known limits.** Native messaging hosts (password managers' browser bridges) run outside the sandbox, so
    Flatpak Ardia can't start them (#3642). Setting Ardia as the default browser from Settings needs `xdg-settings`,
    which the runtime lacks: set it in the desktop's settings (#3643). The bundle has no remote, so `flatpak update`
    doesn't see new releases until Ardia is on Flathub (#3645, the submission kit is [flathub.md](flathub.md));
    existing bundle installs keep their disabled origin after publication and need to migrate to Flathub
    ([flathub.md](flathub.md) › What changes in Ardia) before `flatpak update` updates them. The polkit reauthentication action can't be installed
    from a Flatpak, so revealing saved passwords falls back to the login password.

  `scripts/linux/flatpak-install-test.sh <bundle>` installs the bundle as an ordinary user in privileged
  `ubuntu:24.04` and `fedora:43` containers: the runtime comes from Flathub, the ref is `app/dev.ardia.Ardia/x86_64/stable`
  at the release's version, `ardia --version` runs, the exported desktop entry opens links in the app and has its
  icon, `cobalt.ini` and zypak are there, the permissions hold the grants above and nothing more of the home folder,
  `ardia-update kind` is `managed`, the package marker says `flatpak`, Ardia starts on Xvfb with a scratch data folder, loads a page and quits over
  its control socket with renderers and no `--no-sandbox` through zypak, and `flatpak uninstall --delete-data` leaves no app, export or data folder.
  With `--drm` it also plays Widevine video in the first container ([linux-ci.md](linux-ci.md#widevine-check)).
- **Arch.** `scripts/linux/arch/PKGBUILD` is the package `ardia-bin`: it downloads
  `Ardia-<version>-linux-x64.tar.xz` from the `v<version>` release, checks its pinned sha256 and installs it with the
  tarball's `install.sh`, then makes `chrome-sandbox` setuid root, as Arch's own `chromium` does, for kernels without
  unprivileged user namespaces, and writes `pacman` to `/usr/lib/ardia/package-manager` for the update dialog. `scripts/linux/arch/update-pkgbuild.sh <version> --package <tarball>` (or `--sha256`) sets
  `pkgver` (`0.2.47-nightly.3` becomes `0.2.47nightly.3`, which pacman sorts before `0.2.47`), resets `pkgrel` and writes the matching `.SRCINFO` without makepkg;
  `update-pkgbuild.sh --check` fails when the committed `.SRCINFO` drifts from the PKGBUILD. The committed pair
  pins the 0.2.47-nightly.2 test build this was verified with, on purpose: its sha256 is a real tarball's, and every
  release writes its own pair with `--out` instead of moving it. The release preflight
  (`scripts/release/preflight.mjs`) checks the `pkgver` and tarball URL `update-pkgbuild.sh` derives for the version and
  that the committed `.SRCINFO` matches. `ardia-bin` isn't on the AUR yet: there's no AUR account or
  `AUR_SSH_PRIVATE_KEY`, so the publishing below only dry-runs until there is.
  `scripts/linux/arch/publish-aur.sh <version> --sha256 <digest>` clones `ssh://aur@aur.archlinux.org/ardia-bin.git`
  (host keys pinned in `aur_known_hosts`), refuses to go back a version (a nightly counts as older than its stable), checks that the release's tarball has the
  digest, commits and pushes; `--dry-run` clones over HTTPS and pushes nothing. The Release workflow runs it after
  each stable release, as a dry run while the key is missing ([linux-ci.md](linux-ci.md) › The AUR).
  `release.sh` also packs the PKGBUILD and `.SRCINFO` it pins to the release's tarball into
  `ardia-bin-<version>.src.tar.gz` (a folder `ardia-bin/`), which every release carries, nightlies included.
  To try a local tarball, write the pair with `update-pkgbuild.sh <version> --package <tarball> --out <folder>`, put
  the tarball beside them renamed `ardia-bin-<pkgver>.tar.xz` (makepkg then skips the download), and run
  `makepkg -si`. `pkaction --action-id dev.ardia.linux.reauthenticate` then lists the polkit action.
- **Ubuntu.** On a host whose AppArmor reads the 4.0 ABI (`/etc/apparmor.d/abi/4.0`, Ubuntu 24.04 and later), an
  install without `--destdir` also writes `/etc/apparmor.d/ardia` and loads it with `apparmor_parser -r`. The profile
  leaves `<prefix>/lib/ardia/ardia` unconfined and allows it user namespaces, which Ubuntu denies to unprivileged
  programs and Chromium's sandbox needs. A staged install writes no profile, and an older AppArmor never gets the
  file, which it couldn't parse.

- **Self-update helper.** `lib/ardia/ardia-update` (`scripts/linux/ardia-update`, bash) installs a release the
  browser downloaded. `ardia-update kind` prints one line: `appimage` (`$APPIMAGE` names a file whose folder the user
  can write, and when `$APPDIR` is set the helper runs from it), `managed` (inside a Flatpak, or pacman or rpm owns
  `lib/ardia/ardia`, or a dpkg package other than `ardia`), `deb` (dpkg's `ardia` owns it), `tarball`, or
  `unsupported <reason>`: `noVerifier` (no `lib/ardia/ardia-update-verify` that runs here), `noVersion`, `noKey`, and
  for deb and tarball `noPkexec` (no setuid pkexec) and
  `noPolicy` (the installed policy's update action doesn't name this helper, as for a tarball run in place).
  `ardia-update install <dir>` runs as root through `pkexec` for a `.deb` or tarball and as the user for an AppImage.
  It takes a lock (`/run/ardia-update.lock`, or the AppImage's folder), refuses a folder or file that isn't a regular,
  singly linked file owned by the calling user (`PKEXEC_UID`), copies the manifest (at most 4096 bytes) and its `.sig`
  (64 bytes) into a fresh 0700 folder, read by `dd iflag=nofollow,nonblock` running as the calling user (`setpriv`), so
  root never opens a path the caller controls. That reader only gets a pipe that root's `head` empties into the copy,
  never the copy or the lock itself, so a process of the caller that traces it can't change a file after it is
  verified. The helper parses nothing itself: `lib/ardia/ardia-update-verify manifest` (`packages/core-rs`'s
  `ardia-update-verify`, a thin command line over `ardia-update-core`) verifies the Ed25519 signature against
  `lib/ardia/linux-update.pem`, parses the manifest strictly (canonical format 1, each package name exactly
  `Ardia-<V>-linux-<cpu>.<deb|tar.xz|AppImage>` for the installed CPU and the `<V>` the file name gives), requires `<V>` to be newer than
  `lib/ardia/VERSION` (a nightly sorts before its stable) and a line for this kind, and answers one line,
  `ok <name> <sha256> <size>` or `failed <reason>`. The helper then copies the package (at most that size, the same
  way) and `ardia-update-verify package` checks the signature again and the copy's size and sha256. The verifier
  opens nothing through a symbolic link and reads nothing past its cap; `lib/ardia/VERSION` is checked with
  `ardia-update-verify version`, so no version rule lives in bash. Everything from its start to the post-install version check shares
  one 9-minute deadline, enforced with `timeout`, so the helper gives up before the browser's 10-minute deadline. Run
  through pkexec, it re-runs itself under a `timeout` watchdog 30 s past that deadline too, since the browser can't signal a root process,
  so a step outside that deadline (a `stat` that stalls) still ends. A `.deb` goes through `apt-get install --no-remove`, a
  tarball through its own `install.sh --prefix <the helper's prefix>`, and an AppImage is staged as
  `.ardia-update-XXXXXX` beside `$APPIMAGE` and renamed over it, unless `$APPIMAGE` changed after the browser that
  called the helper started (another instance already replaced it, so this one's version check is stale). PATH is its own and the prefix comes from its own
  location, never from the caller. The last line on stdout is `installed <V>` or `failed <reason>` (`usage`,
  `missing`, `manifest`, `signature`, `notNewer`, `kind`, `checksum`, `install`, `busy`, `timeout`).
- **polkit action `dev.ardia.linux.update`.** `allow_active` is `yes`, so the active local session installs with
  no password. `allow_any` and `allow_inactive` are `auth_self`: polkit counts a remote desktop (xrdp, VNC) as a
  remote session, so there the session's polkit agent asks for the user's password, and where such a session runs
  no agent (SSH) Ardia's own pkexec fails and it offers the release page. A user there can still run the helper by
  hand with pkexec's text agent; an admin who wants less can override the action with a polkit rule or
  local-authority file. `org.freedesktop.policykit.exec.path` limits it to the helper, which only installs a release
  signed with Ardia's key that is newer than the installed one.
- **Signed manifest.** Each CPU has a manifest, `Ardia-<V>-linux-update.txt` on x64 or `Ardia-<V>-linux-arm64-update.txt` on arm64 (`ardia-linux-update 1`, `version <V>`, then
  `deb`, `tarball` and `appimage` lines with file name, sha256 and size, for the formats on the release) and
  a matching `.sig` file with the raw Ed25519 signature. Pass `--cpu arm64` to sign the arm64 manifest.
  `node scripts/linux/sign-update.mjs --key <pem> --dir <assets> --version <V>` writes both, and refuses a key whose
  public half isn't `scripts/linux/linux-update.pem`; `--unsigned` writes only the manifest. `release.sh` writes the
  unsigned manifest unless `--update-key` (or `LINUX_UPDATE_KEY_FILE`) gives it the key. The Release workflow's
  `linux-sign` job signs the `linux` artifact with the `LINUX_UPDATE_ED_PRIVATE_KEY` secret (a PKCS#8 PEM from
  `openssl genpkey -algorithm ed25519`) in a job of its own, so the build never sees it; if it fails, the release
  ships without the manifest and warns. `node --test scripts/linux/sign-update.test.mjs` covers the script.
- **Testing the helper.** `scripts/linux/update-helper-test.sh` builds `ardia-update-verify` and two stand-in
  releases with package.py, signs them with a throwaway key it swaps into each test install, and in `debian:13` and
  `ubuntu:24.04` containers checks `kind` and its reasons (no OpenSSL needed, `noVerifier` without the verifier or
  with one that doesn't run), upgrades a `.deb`, a tarball (no `ardia.new`/`ardia.old` left, a process running from
  the old tree survives) and an AppImage as a user, and every refusal; in `archlinux` it installs the PKGBUILD and
  checks `kind` is `managed` and the package marker says `pacman`. The Rust workflow's `linux-update-helper` job runs it on every change to the helper,
  the verifier or the packaging it reads.

CI builds packages from a prebuilt engine instead of compiling Chromium; see [linux-ci.md](linux-ci.md).

## Tests

These checks need no Chromium tree. `scripts/linux/ci-checks.sh` runs all of them:

```bash
python3 -m unittest discover -s engine/patches/build/tests
python3 -m unittest discover -s engine/chromium/src/chrome/browser/ardia/tests
python3 -m unittest discover -s engine/ardiacore-linux/tests
node --test engine/ardiacore-linux/tests/bootstrap.test.mjs
```

- **Patch tooling tests.** These cover platform selection, separate bases, repeat application, materialization,
  drift and package layout.
- **Engine fixtures.** These compile the real Linux services against stub Chromium interfaces, under ASan and UBSan
  where they parse input. Examples:
  - the dispatcher;
  - credential routing and secret wiping;
  - polkit replies;
  - site controls and the blocker queue;
  - Live folders against fake providers;
  - the EDS calendar client against a fake EDS on a real `dbus-daemon`;
  - sync against macOS-produced vectors.

Against a built package:

```bash
node scripts/linux/smoke.mjs --package <ardia-linux-x64.tar.xz> --results <dir>
```

- **Smoke gate.** Twelve checks: libraries resolve; the shell renders the packaged UI; the bootstrap reports
  `linux-host`; a native tab paints and can't see the bridge; renderers run under seccomp; the blocker loads; a restart restores the tab; `install.sh --destdir`
  stages correctly; and, for a release package, the app version, the bundled CLI install, `ardia` control, and a
  userscript installed with `ardia scripts install` running on the fixture page ([linux-ci.md](linux-ci.md) › Smoke gate).
- **Shared changes.** A change to shared code also needs the Mac checks.

### The Rust sync core in the engine build

`packages/core-rs` builds inside the Chromium tree too, with Chromium's own Rust toolchain, so Chromium links a single
Rust standard library. `//ardia/linux` depends on `//ardia/core_rs:ardia_core`, and `ac_linux_sync_keys.cc` is the only
caller: sync keys, sealing and opening files and passwords, and the recovery phrase all go through `ardia_core.h`.

- **How it gets in.** `engine/ardiacore-linux/copies.tsv` copies `packages/core-rs` into `//ardia/core_rs`, with the same
  layout. Those files count toward the Linux engine key only, never the Mac's. `packages/core-rs/BUILD.gn` is the
  target. A Windows engine can copy the same files in and depend on the same target.
- **What it builds.**
  - `ardia_crypto` uses its `boringssl` backend over `//third_party/boringssl:bssl_crypto`. That feature is GN-only,
    since `bssl-crypto` isn't on crates.io.
  - `ardia_sync_core` and `ardia_core_rust`, the C ABI, use Chromium's vendored `base64`, `serde`, `serde_json` and
    `zeroize`.
  - `source_set("ardia_core")` adds `include/ardia_core.h`. C++ depends on that target.
- **Keeping it in step.** `cargo test -p ardia-ffi --test chromium_build` fails when a crate source is missing from
  `BUILD.gn`, or when `copies.tsv` and `BUILD.gn` list different files.
- **Running it.** Run this on a Linux builder with the series applied. The `//ardia/linux:core_rs_tests` group pulls
  the targets into the graph. The Rust vector tests read fixtures and the other platforms' wordlists at run time, from
  the checkout that the GN arg `ardia_core_rs_checkout` names. Without that arg they aren't defined. The first build
  of the targets took 1,083 steps and 57 s on a warm 16-core Boat VM.

  `AC_REPO` must be the absolute path of an Ardia checkout on the builder at the commit being built. On the Boat
  builder that's `/home/user/ardia`.

  ```bash
  export AC_REPO=/home/user/ardia
  echo "ardia_core_rs_checkout = \"$AC_REPO\"" >> out/Release_GN_linux_x64/args.gn
  autoninja -C out/Release_GN_linux_x64 ardia/core_rs:tests
  out/Release_GN_linux_x64/ardia_crypto_known_answers
  out/Release_GN_linux_x64/ardia_sync_vectors
  out/Release_GN_linux_x64/ardia_sync_vectors_phrase
  out/Release_GN_linux_x64/ardia_sync_vectors_password_reads
  out/Release_GN_linux_x64/ardia_core_rs_unittests --ardia-repo="$AC_REPO" --single-process-tests
  ```

  - `ardia_crypto_known_answers` runs `crates/ardia-crypto/tests/known_answers.rs` against BoringSSL, including
    the Ed25519 small-order refusals.
  - `ardia_sync_vectors*` are cargo's `ardia-sync-vectors` tests on the GN build. Their `FixtureCrypto` wraps the
    build's backend, which is BoringSSL here, and queues the fixture nonces. Every committed byte reproduces through the
    normal `seal`.
  - `ardia_core_rs_unittests` is a gtest. It drives C++ through `ardia_core.h` against `sync-vectors`, the Swift and
    Kotlin sets, `windows-interop`, `sealed-0.2.32.b64`, `phrase-cases.json` and `password-read-cases.json`. The
    public ABI has no way to choose a nonce, so this test opens the committed fixed-nonce files instead of resealing
    them. Passwords are deterministic, so it reseals those and compares every byte.
  - The tests read fixtures from a checkout, so editing a fixture never moves the engine key.

### Updates and kill switches

- **GPUI app (#7143, #4078).** The GPUI app's updater (`crates/ardia-app/src/updater/mod.rs`) runs on Linux through the shared
  desktop shell (`updater/desktop/mod.rs`, backed by `linux_update_kind.rs` and `linux_updates.rs`) in place of Sparkle, shared with Windows.
  Both run one session lifecycle (`updater/desktop/lifecycle.rs`: check, plan, stage with monotonic progress, staged slot
  per channel, worker gate), and `linux_updates.rs` only supplies its `UpdateInstaller` adapter,
  so the Mac's schedule (`update_cadence.rs`), the Update button, Check Now, the channel switch and the Settings status
  lines all apply. It is set up in a release build (`ARDIA_RELEASE_VERSION`) with a data folder, and in an isolated
  instance (`--data-dir <folder>` or `ARDIA_DATA_DIR`) only with `ARDIA_UPDATE_FEED=http://127.0.0.1:<port>/`, which
  serves `<feed>appcast.xml` and `<feed>v<V>/<name>` and follows no redirects. It never calls the engine's
  `ArdiaUpdates`, which only the retired web shell reached.
  - **Check.** It reads the latest release's `appcast.xml` (the Mac's Sparkle feed, which lists every release on both
    channels: `releases/latest/download/appcast.xml`, at most 8 MiB, redirects only over HTTPS to github.com and its
    release asset hosts) for its version strings, keeps those newer than this build on the channel (Stable takes only
    stable versions, Nightly both), and for the newest, then older ones up to ten versions in all, fetches
    the installed CPU’s manifest and its `.sig` from the `v<V>` release. The first one there is the offer, once
    `ardia-update-core` verifies it against the pinned `LINUX_UPDATE_PUBLIC_KEY` and it names the same version; a
    version without them (no Linux build) is skipped, a bad signature fails the check, and so does an appcast that doesn't end in `</rss>` outside a comment or more than ten newer versions without Linux files. It reads no GitHub API, so the
    release list's engine builds can't push a stable release off its first page and no API rate limit applies.
  - **Install kind.** It runs `<lib dir>/ardia-update kind` itself, the way the engine's `installKind` does (clean
    environment with `PATH`, `LC_ALL`, an absolute `APPIMAGE`/`APPDIR` and `FLATPAK_ID`, 10 s, cached unless it
    fails). For `managed` it reads `<lib dir>/package-manager`, a one-line marker beside `libardia_app.so` that the
    `.rpm` build (`rpm`), the release's Flatpak bundle (`flatpak`), the Arch `PKGBUILD` (`pacman`) and the Nix flake
    (`nix`) write. The tarball, `.deb`, AppImage and the Flathub manifest ship none. The `.rpm` and bundle builds fail
    without `libardia_app.so`. An unknown or missing marker gets generic package manager instructions.
  - **`.deb`, tarball and AppImage: like the Mac.** With "Download updates automatically" on (the default), a
    scheduled check downloads the package the manifest names for this kind into `<data folder>/Updates/<V>/` beside
    the manifest and its signature (a 0700 folder, files streamed to a `.partial` with create_new and mode 0600,
    refused past the signed size, renamed only at the signed size and SHA-256; other version folders are pruned, and
    a package already there is kept). Then the Update button lights with "Relaunch to update to <V>". Clicking it, or
    Update when it isn't downloaded yet (which downloads first), runs
    `pkexec --disable-internal-agent <helper> install <folder>` for a `.deb` or tarball, or the helper as the user with
    `APPIMAGE` and `APPDIR` for an AppImage, with a 10 min deadline, reading only its last line as the engine does. The
    helper verifies everything again as root (Self-update helper). No check or second install runs while it does.
    On `installed <V>` (or `notNewer`, when that version is already on disk) Ardia quits the way the Mac's Update
    does (`request_quit_to_relaunch`, so the usual close warnings apply), and `hosted_desktop::stop()`, once that quit
    reaches it, starts `<lib dir>/ardia-launch` (the AppImage file for an AppImage) through the same pipe-closed waiter
    the graphics fallback uses, so it opens after Ardia has exited. If that quit is cancelled, the button stays lit and
    Update only asks to quit again; no check runs until Ardia relaunches. A dismissed password prompt (pkexec exits
    126) changes nothing. Any other failure opens an alert that says why (Ardia couldn't get administrator permission, another
    update was installing, it timed out, the download didn't match or couldn't be read) with Open Release Page and
    Later; a `signature`, `checksum`, `manifest` or `notNewer` result deletes the download, any other keeps it for
    another try, as the engine's rule does. Other version folders are pruned only once a newer download is in place, so a
    failed newer download leaves the ready one installable. Nothing installs on
    quit: the password prompt needs the click.
  - **Package-manager installs.** A newer release lights the Update button; clicking it opens the alert with that
    install's steps and Later. Arch and Nix get View Update Instructions. Other packages get Open Release Page.
    - The [Nix flake](../../nix/README.md#updates-and-checks) packages Stable by default and Nightly through
      `#nightly`. The alert names the output for the offered version. The helper reports
      `managed` for `kind` and refuses installation. Update the flake input and rebuild once the pin advances.
    - Arch opens the [pacman guide](https://ardia.dev/docs/linux#arch-linux). Both repository and manual
      `ardia-bin` installs have the same marker, so the guide covers setup, system updates and manual builds.
      On aarch64 the alert points straight to manual builds because the repositories serve only x86_64.
    - `.rpm`: for a stable release, `sudo dnf upgrade ardia` when `/etc/yum.repos.d/ardia.repo` has the repository
      enabled and `sudo zypper update ardia` when `/etc/zypp/repos.d/ardia.repo` does (the `.rpm` installs both; enabled
      means an `[ardia]` section whose `enabled` isn't `0`, `false`, `no` or `off`), each named only for its own file and only where that command is installed (`/usr/bin/dnf`, `/usr/bin/zypper`);
      the release page for a nightly, which the repository doesn't carry, or when neither file has it enabled;
    - the Flatpak bundle: install the new `.flatpak` (the bundle has no remote, so no `flatpak update`);
    - any other managed install, a Flathub build included until it writes its own marker: its package manager or the
      release page. An `unsupported` install gets the release page.
  - **Telemetry.** `linux_update_checks`, `linux_update_check_failures`, `linux_update_downloads`,
    `linux_update_download_failures`, `linux_update_installs`, `linux_update_install_failures`,
    `linux_update_install_password_failures`, `linux_update_install_cancels`, `linux_update_relaunches`,
    `linux_update_offers_<pacman|rpm|flatpak|nix|package>` (counted once the alert with that install's steps has opened,
    under the consent its check began with), `linux_update_arch_instructions_opens`,
    `linux_update_nix_instructions_opens`, `linux_update_release_page_opens`
    and `linux_update_notices_dismissed`,
    plus the Mac's `update_checks_scheduled_*`, `update_button_shown` and `update_button_clicks`. Watch installs against
    downloads, the password failures, and `linux_update_offers_package` for managed installs with no marker.
    `rpm_repo_check` counts repository metadata fetches, which don't confirm an update was installed.
  - Settings it keeps (automatic checks and downloads, last check) go in `update-settings.json` in the data folder,
    written like the Windows updater's.

What follows describes the engine API and the retired web shell that used it; the engine's self-update code is no
longer reached from the GPUI app.

- **Check.** With an engine that serves `ArdiaUpdates.releases`, Settings › General shows Updates. The host reads
  GitHub's release list for ardia-browser/ardia (`ac_linux_updates.cc`: a cookieless GET of a fixed URL, at most
  4 MiB, no redirects, 20 s), and the shell (`hostUpdates.ts`, `updateReleases.ts`) keeps published releases that
  carry a Linux package and a github.com release page, newest per channel (a nightly build follows nightly).
- **What it does.** An automatic check runs 30 s after launch, then every 6 h, in one window, never in a hidden
  instance or a build without `lib/ardia/VERSION`. Where Ardia can update itself (below), a newer release is
  downloaded and installed in the background, with "Automatically update Ardia" on (the default), or on Check Now, the
  app menu's Check for Updates or the offer toast's Update when it's off. Then a sticky toast says the release is
  ready, and Check Now and the app menu read Restart to Update. Every update toast has Later, which only closes it:
  the same version isn't offered again, and a dismissed Restart toast isn't shown again by another window. Where it can't (an engine without the methods, or
  `unsupported`), Check Now asks before opening the release page and an automatic check offers it once as a toast, and
  the toggle is hidden. An install a package manager owns (`managed`: `ardia-bin`, the `.rpm`, the Flatpak) is
  offered the release page (Open Release Page, or the toast's View): a Flatpak to install the new `.flatpak`, the
  others the new `.rpm` or the new Arch source package to build with `makepkg -si`. No command is copied: an `.rpm`
  install updates through `dnf upgrade` or `zypper update` from Ardia's repository, but `ardia-update kind` says only
  `managed`, so the web shell's dialog couldn't tell an Arch install from an `.rpm` and name that command; the GPUI app
  reads the package marker for that (above). When Check Now runs in Settings and no regular window is open to show the page, a dialog gives
  its link with Copy Link instead. A failed download or install falls back to the release page once and isn't retried automatically.
- **Self-update.** `ac_linux_self_update.cc` serves `ArdiaUpdates.installKind`, `update(version)`, `status()`,
  `claimOutcome(run)` and `restart`; the rules are in `ac_linux_self_update_policy.h`. The engine owns each run, so it
  carries on whatever window started it or closes.
  - `installKind` runs `<lib dir>/ardia-update kind` once per browser process (10 s) and answers its line,
    `unsupported noHelper` without the helper, or `unsupported helperFailed` (not cached).
  - `status()` answers `{phase, version, reason, kind, run}`, phase `idle`, `downloading`, `installing`, `ready` or
    `failed`. `ready` lasts until the restart: no newer run starts after it.
  - `update(version)` starts a run unless one is busy or an update is ready, and answers the status at once. The run
    downloads the installed CPU’s manifest, its `.sig` and the package the manifest names for this kind from the `v<V>`
    release into `<user data dir>/Updates/<V>/` (cookieless, no cache, traffic annotation `ardia_linux_update_download`;
    `Updates` must be a real directory, and only version folders in it are pruned). Redirects go only to https on
    github.com, objects.githubusercontent.com and release-assets.githubusercontent.com. Caps: 4096 bytes for the
    manifest, 64 for the signature, the manifest's size (at most 512 MiB) for the package, and the package size plus
    64 MiB free. Then it runs `pkexec --disable-internal-agent <helper> install <dir>` for a `.deb` or tarball, or the
    helper as the user with `APPIMAGE` and `APPDIR` for an AppImage, with a clean environment and a 10 min deadline
    (the helper's own is 9). Without its text agent, pkexec never prompts on the terminal Ardia was started from (the
    helper's own process group would stop on SIGTTIN there): a session that has to ask for the password and has no
    polkit agent fails at once with `polkit`, and Ardia offers the release page. The active local session needs no
    agent.
    Failure reasons: `version`, `kind`, `network`, `manifest`, `tooLarge`, `busy`, `disk`, the helper's, `polkit`,
    `timeout`, `missing`. A successful install deletes the folder, and so does a `signature`, `checksum`, `manifest` or
    `notNewer` failure, so the next try downloads afresh.
  - `claimOutcome(run)` is true once for a finished run. Only that window counts it and says so: the window that
    started the run claims it as it finishes, otherwise the browser window that runs scheduled checks claims it on its
    second look (every 30 s). Settings claims a ready run only when the user restarts from it, so otherwise a browser window shows
    the ready toast.
  - `restart` restarts through Chromium's own restart; an AppImage relaunches `$APPIMAGE`.
  - The helper verifies the release's signature as root before it installs anything (Packaging and installing ›
    Self-update helper), so the browser is never trusted with what gets installed.
  - Test feed: in an isolated instance (`--user-data-dir` or `ARDIA_DATA_DIR`), `ARDIA_UPDATE_FEED=http://127.0.0.1:<port>/`
    serves the release list from `<feed>releases.json` and packages from `<feed>v<V>/<name>`.
- **Kill switches.** `ArdiaShell.fetchKillSwitches` fetches `ardia.dev/switches.json` (at most 16 KiB) once per
  browser process for every window, and the shared refresh runs under the Mac's rule (automatic checks on).
- **Telemetry.** `update_checks_asked`, `update_checks_automatic`, `update_check_failures`, `update_checks_found`,
  `update_release_page_opens`, `update_notices_dismissed`, `update_offers_managed_flatpak` and
  `update_offers_managed_package` (a release offered to an install Flatpak or another package manager updates),
  `kill_switch_refreshes`, `kill_switch_refresh_failures`, and for self-update `update_downloads_started`,
  `update_downloads_finished`, `update_download_failures_<reason>`,
  `update_installs_<deb|tarball|appimage>`, `update_install_failures_<reason>` and `update_restarts`. Watch installs
  against found updates, and the `signature`, `polkit` and `network` failures.

### System signals and location

- **Idle, sleep and wake.** `ArdiaSystemSignals.watchIdle` and `onSystemSignal` are served
  (`ac_linux_system_signals.cc`): sleep and wake from logind's `PrepareForSleep`, idle from Chromium's own idle time
  (`ui::CalculateIdleTime`), polled only while a window watches a threshold. Automation's `user.idle`, `user.active`,
  sleep and wake hooks fire.
- **Location.** Sites get positions from GeoClue 2 (`ac_linux_geoclue.cc`, hooked into
  `OverrideSystemLocationProvider` by `chromium-linux-geolocation.patch`): desktop id `ardia`, exact accuracy for
  high-accuracy requests and city level otherwise. Without GeoClue or a fix within 10 s a page gets "position
  unavailable". `ArdiaLocation.locationPermission` answers `servicesOff` when the desktop refuses Ardia.

## Platform notes

### Desktop integration in the GPUI app

- The default UI font follows GNOME, Cinnamon or MATE's `font-name` setting, or KDE's `[General]` font in
  `kdeglobals`. Ardia also checks GTK 4 and GTK 3 `settings.ini` for `gtk-font-name`. Restart Ardia to pick
  up a new desktop font. Fontconfig resolves aliases, substitutes missing families and handles generic names
  such as `monospace`. If lookup fails, Ardia tries `system-ui`, then IBM Plex Sans if installed. A theme
  can still select a specific family.
- When the chosen face has a variable weight axis, GPUI matches missing glyphs to the closest available
  weight in the script's preferred families. It keeps joining letters together so the shaper can select
  their connected forms. With a static primary face, cosmic-text selects the automatic script fallback.
  For either kind of primary face, GPUI matches explicitly configured fallback families at the requested
  weight and draws glyphs at the weight used for shaping. The `gpui_linux` desktop font tests cover both.
- Email Page Location opens a draft through `xdg-open`. The shared desktop opener accepts normalized
  `mailto`, `https` and `http` URLs and skips the handoff in background mode. The sync callback uses the
  same opener, but Google Drive sign-in is still limited to configured macOS builds.
- On Linux and Windows, Ctrl+H opens History, Ctrl+U shows page source, Ctrl+Shift+Delete opens the Clear
  Browsing Data dialog, and Ctrl+Shift+O opens Bookmarks. F3 and Ctrl+G find the next match. Add Shift for
  the previous match. Ctrl+Y is free for redo. These defaults apply in browser controls. A focused
  Linux page gets the first chance to handle them. On Windows, these keys stay with the focused web
  page so editors can use shortcuts such as Ctrl+U for underline.
- Right-click empty space in the top toolbar or docked sidebar header to request the window manager's menu
  when Ardia draws the titlebar. The floating sidebar keeps its New Tab menu.
  The New Tab menu stays available in the docked header in full screen, with a desktop titlebar, or when the window
  manager reports no menu support.
- File reveal actions say **Show in Files** on Linux. Shortcut hints use the desktop's key names. The tab
  reorder haptics setting requires a haptic feedback provider. The Linux onboarding preview shows traffic
  lights only if that button style is selected.
- Ardia reads `contrast` and `reduced-motion` from the settings portal's `org.freedesktop.appearance`
  namespace. Older portals can expose GNOME's `enable-animations` or KDE's `AnimationDurationFactor`.
  Ardia follows portal change signals. Desktops that omit a signal may require a restart.

### Windows, focus and input

- **Window controls.** Linux uses the Windows build's caption buttons, by default on the right: `…`, minimize, maximize
  (restore while maximized) and close, drawn by the shared `WindowControls.tsx` in the places Windows puts them (the toolbar
  row, the end of the top strip, a right sidebar's header, atop a left sidebar with the address bar in it, Little
  Ardia's bar, Settings and Import). They work on decorationless desktops such as Hyprland; Chrome's own caption
  buttons are hidden: opacity 0, no input, ignored by accessibility.
  - **The desktop's layout.** The native buttons follow the desktop's GTK button layout (`gtk-decoration-layout`,
    read by the engine as `ArdiaShell.windowButtonLayout` and sent again as its `windowButtonLayout` event when it
    changes): which of minimize, maximize and close show, in what order, on which side, live.
    `lib/windowButtonLayout.ts` parses it as GTK does (start`:`end, comma-separated, only the first colon splits, no
    colon puts everything at the start; `icon`, `spacer`, unknown and repeated tokens are dropped). The `…` always
    stays at the right, at the inner end of the right group, or alone where the Windows build puts its buttons when the
    right has none: `appmenu` and `menu` are read but don't move it, because upstream GNOME (`appmenu:close`) and
    Omarchy (`menu:close`) would otherwise hide the menu with the sidebar, and browsers keep it at the toolbar's right. An engine without the call, or a desktop that reports none, keeps
    `:minimize,maximize,close`, today's buttons. `desktopButtonLayout.ts` feature-detects the call, follows the event
    and remembers the last layout in `localStorage`, so a new window draws it at once. The layout is part of the
    native chrome (`nativeButtonsChrome`: `leadingButtons`, `trailingButtons` and widths from their counts, and the
    Windows title bar band, since the right always holds the `…`), so the right group sits where the Windows build puts its buttons, with
    room for its own count, and the left group (`LeadingWindowControls.tsx`, swapped in for the shared no-op) sits
    where the traffic lights would, 13 px before their first light's center (12 px from the edge at the default
    place), mirrored in a right sidebar, with the Mac's room after it (the sidebar header's tools, the top strip, Little
    Ardia's bar, Settings' sidebar). It holds only window buttons. Like the lights it slides away with a hidden sidebar
    and hides in full screen. Known limit: with the sidebar hidden, a desktop whose buttons are all at the left shows
    none until the sidebar peeks (the `…` stays at the right); giving the toolbar room at its left for them is a
    follow-up. The same holds for top tabs with auto-hide: the hidden strip parks the lights' place off the window
    and its peek is a floating strip that places none, so the left buttons don't come back while it peeks. The header's
    toggle takes the edge slot whenever the left buttons aren't in its row (`headerToggleXIn`): above an address bar
    sidebar, where both groups sit in the controls row, and while a full-screen page hides them.
    With the address bar in a left sidebar and both groups, the right group sits at the sidebar's right end of the row
    atop it (`windowControlsInset`). A change wakes every window-settings hook (`onWindowChromeChange`). Traffic
    lights and Hidden ignore the layout.
  - **Never on the page.** In the GPUI app no window button or `…` ever sits on the web page, on any desktop,
    button layout, style or title-bar owner. With the address bar in a hidden sidebar there is no row to hold them, so
    they leave with the sidebar and come back in its peek (as Traffic lights and Hidden always did); in the toolbar
    they fit inside its row (a compact or developer bar lifts them) and fade out with a toolbar that hides while
    scrolling, returning in its peek; a hidden top strip's peek then carries them. While the sidebar or top strip
    slides, its buttons are clipped to the chrome the page card leaves uncovered, measured before an extension side
    panel or a plugin dock rail takes its room (`ChromeLayout::unreserved_card`), so the sliding page, side panel and
    rails all pass over them. The toolbar's corner buttons move with the card when a right or top rail takes room.
    No plate cuts a hole in the page for them. Three tests in
    `crates/ardia-ui/src/tests/window_buttons.rs` check every combination:
    `linux_window_buttons_never_sit_on_the_page_on_any_desktop`,
    `linux_window_buttons_leave_the_page_with_an_auto_hiding_toolbar` and
    `linux_window_buttons_never_sit_on_a_side_panel_or_dock_rail`.
  - **Who draws the title bar.** The browser, Settings and Little Ardia ask for client decorations for Native and
    Traffic lights and server decorations for From the desktop (`hidden`). A setting change updates every open window
    (`wanted_decorations` and `follow_decorations` in `crates/ardia-ui/src/window/client_frame.rs`). From the desktop
    leaves the buttons entirely to the desktop. KDE Plasma can then draw one title bar, while GNOME on Wayland
    without xdg-decoration shows no buttons (#8768, #7352).
    On Wayland, xdg-decoration reports who owns the frame. Hyprland can answer `Server` without drawing any buttons.
    Ardia keeps Native or Traffic lights in that case (#11507). A compositor that forces its own visible title bar
    despite a client request can show two sets. Choose From the desktop there. On X11 without a compositor, GPUI
    falls back to a window manager frame and Ardia suppresses its own buttons. `WindowFrame` in
    `crates/ardia-ui/src/window/caption_buttons.rs` keeps layout and drawing in agreement. Resize edges and corner
    radii always follow the actual decorations. A decoration configure fires GPUI's appearance callback to redraw.
    On a tiling desktop (`XDG_CURRENT_DESKTOP`, the list in `client_frame.rs`) the outer corners stay square even in
    Ardia's own frame: niri grants the client frame Ardia asks for and then doesn't report the window as tiled. The
    desktop's own border radius then clips the window.
  - **Resize edges.** A window that draws its own frame, isn't maximized or full screen and can be resized gets
    resize edges: 5 pt along each side and 10 pt squares at the corners, inside the window, skipping any edge the
    compositor reports as tiled (`resize_edges`). A press starts the compositor's own resize
    (`window.start_window_resize`, counted as `window_resizes_native`), so it carries the press's serial. The edges
    don't block hover, so the top strip still reveals from the window's top edge. The default page frame (9 pt)
    keeps pages clear of them. A page frame under 5 pt sits wholly inside the band, so the window's margin then
    resizes rather than moves it (the toolbar and sidebar still move it). With the page frame at 0, Wayland gives the
    outer 5 pt of the page to the edges, because GPUI's input region takes every hitbox drawn above a page. X11 does the same: the page container's input
    shape follows the same input steps, so the edges take the press there too (#7595). There is no shadow or outside margin yet (`set_client_inset`).
  - **Traffic lights.** Settings › Appearance › Window buttons (`windowButtons`: `native` by default, `trafficLights`
    or `hidden`; kept on this device, in the config file and in the daily settings snapshot) brings back the
    Mac's lights at the top left instead, with the Mac's layouts: no `…` (the hamburger stays in the header), the
    sidebar header's tools after the lights, and nothing kept clear at the top right. `lib/platformChrome.desktop.ts`
    holds both chromes and `applyWindowButtonStyle` swaps the one `WINDOW_CHROME` object in place;
    `state/windows/windowButtons.ts` applies it after hydrate and on every store change, subscribed before anything
    renders, so every window, Settings included, switches at once without a relaunch. Shared code reads the chrome
    when it is used (`useControlsShown`, `profileIndicatorX()`, `HEADER_TOOLS.toggleX`, `layout.trafficLightsWidth`,
    Little Ardia's bar), and the components that read it subscribe to the setting. `TrafficLights.tsx` draws the
    lights where shared code places them (`setTrafficLightsCenter` in `shims/web/windowChrome.tsx`) and presses them
    through the same `captionControls.ts` as the native buttons; right-clicking them opens the window menu. The Mac
    and Windows offer no choice and hide the row.
  - **Hidden.** In the GPUI app `hidden` is labelled From the desktop and asks the desktop for its own title bar
    (Who draws the title bar above); the rest of this paragraph describes the old web UI. `hidden` draws neither the
    native buttons nor the traffic lights, on any desktop (#2157). Native
    already draws no window buttons on the tiling desktops it recognises (Tiling desktops above); Hidden is for the
    rest, such as a tiler Ardia doesn't recognise or anyone who closes, minimizes and tiles windows from the keyboard,
    and it also drops the `…`. Its chrome reserves nothing (`HIDDEN_BUTTONS_CHROME`: leading and trailing widths 0, no
    title bar band), so the sidebar header's tools, the top strip and Little Ardia's back button start at the leading
    edge and nothing is kept clear at the top right. The menu is the header's hamburger, the same one full screen
    uses, and the sidebar header never collapses while it is the menu's only home. Dragging empty chrome and
    double-clicking it work as with the other styles, through the shell's drag regions.
  - `lib/platformChrome.desktop.ts` starts from the Windows `WINDOW_CHROME`. `platform/windowControls.ts` is swapped for
    `hostWindowControls.ts`: minimize and maximize call `ArdiaShell.minimizeWindow` and `toggleMaximizeWindow`, and
    caption regions are a no-op because the shell's own drag regions move the window. Close goes straight to the
    shell's close coordinator (`captionControls.ts`, swapped in for `WindowControls.tsx`'s close), so a window with
    tabs to lose asks once, not first in the shared path and again in the coordinator.
  - `WindowControls.tsx` wraps the shared one: right-clicking the buttons opens the window menu (`linuxWindowMenu.ts`)
    except in Settings and Import, and the buttons hide while a page is in full screen.
  - The `…` opens the Linux app menu (Menu button below) under itself (`clusterAppMenu.ts`, swapped in for
    `BrowserWindowControls.tsx`'s `showAppMenu`): a pointer press anchors it to the pressed `…`, a key to the focused
    one, and an activation with neither (assistive technology) to the visible one. Pressing it, or Enter on it, while
    a menu is open closes the menu. The buttons take keyboard focus like any button (`focusable` on the shared
    `ControlButton`), and the `…` counts as a menu surface, so tabbing to it keeps the field Edit › Copy and Paste act
    on. There are never two menu buttons: the `…` while the right group that holds it is drawn, the header's hamburger
    otherwise (window or page full screen, traffic lights or hidden). Linux keeps the sidebar header the Windows rule
    would collapse whenever the hamburger has no other home (`sidebarHeaderLayout.ts`). The hamburger lives in the
    header's profile controls (`ProfileIndicator.tsx`), which the sidebar and the top strip mount even when minimalism
    or the theme hides the profile, so it stays there too. Little Ardia's bar gets the same hamburger at its trailing
    end (`HeaderAppMenu`, after the profile button) whenever its `…` isn't drawn. Clicking a traffic light leaves
    keyboard focus where it was, as the native buttons do, and lights slid off the window with a hidden sidebar are
    inert, so Tab never lands on them.
  - Desktop layout and window state: the engine answers two calls, each advertised in the bootstrap's capabilities
    (`ac_desktop_window_state.h`), and sends an `ArdiaShell` event of the same name when a value changes:
    - `ArdiaShell.windowButtonLayout` → `{ layout, desktop }`: `layout` is GTK's raw `gtk-decoration-layout` string
      (GNOME fills it from `org.gnome.desktop.wm.preferences button-layout`: Ubuntu `:minimize,maximize,close`, upstream
      GNOME `appmenu:close`, elementary `close:maximize`), or `null` without GTK's Linux UI; `desktop` is the browser's
      `XDG_CURRENT_DESKTOP` (`""` when unset). `chromium-linux-window-state.patch` keeps the string GTK parses, and the
      event follows Chromium's window-button-order observer, to every window. Subscribe to the event first, then call:
      the engine sends a layout only when it differs from the last one it saw, including changes no shell was open for,
      so a shell that loads later learns the current value from the call, not from an event.
    - `ArdiaShell.windowState` `[windowId]` → `{ maximized, tiled, fullScreen }`, the event adding `windowId` and going to
      that window's shell. Subscribe first, then call, as with the layout. `fullScreen` is the window's own full screen,
      the same signal as the `fullScreen` window event (`WindowFullScreen()`): a page's full screen (a video) is not it,
      and while a page is full screen `windowState` keeps `maximized` and `tiled` from the last state settled before
      the window went full screen, so they don't flip and no event fires; `fullScreen` still reads the window's own
      full screen, so it is `false` then. A window settles its state when its shell attaches, so
      that holds for a window that was already maximized. One exception: when the configure that enters page full
      screen also changes the tiled edges and Chromium defers applying it, one `tiled` change can surface during page
      full screen; it corrects itself when full screen ends. `maximized` is the platform's current state, so a maximized
      window reads `maximized: false` while it is minimized, and `true` again once restored. `tiled` means the
      compositor tiled all four edges (Wayland's xdg_toplevel `tiled_*` states), whatever else is set: a GNOME half
      tile is not tiled, but mutter also tiles all four edges of a maximized window, and Hyprland 0.56 sends
      `maximized` and all four edges to every tiled window, half-width ones too, and keeps sending them after the
      window is floated, so tell a tiling desktop from a maximized window with `desktop`, not with `tiled` alone. X11
      derives its edges from maximized, so there `tiled` is always false. Full screen wins over maximized. The patch keeps the
      edges on the browser widget and tells the host when they change, comparing each configure with the edges it last
      reported, not the ones the window last applied, so a configure the window never applied can't hide the next
      change. Bounds, show-state and edge changes in the same task coalesce, so one configure usually gives one event;
      a maximize can still give an intermediate one when its state and edges land in different tasks.
  - Restore: with an engine that answers `ArdiaShell.windowState` (feature-detected from the bootstrap's
    capabilities), each window listens for its `windowState` event and then reads it, the latest report winning, and
    its `maximized` flag feeds the shared `useMaximizedWindows` through `captionRegions.ts`'s `noteMaximized`
    (`windowMaximized.ts`), Settings and Import too; an event heard before the first read answers wins, and page full
    screen leaves it as it was. A half tile or a window that merely fills the work area keeps the maximize glyph.
    Older engines keep the frame guess: the window reads `ArdiaShell.windowFrame` at start and once per animation
    frame of resizing, and marks itself maximized when the frame fills the work area. Its known limits stay with those
    engines: a window that fills the work area without being maximized shows restore, and on Wayland, where
    `windowFrame` is null and the work area is the whole output, a maximized window beside a panel, a bar or gaps
    keeps the maximize glyph. Clicking toggles correctly either way.
- **Tiling window managers.** Little Ardia, Settings and Import float over the main window on niri, sway and i3 with
  no rule (tested on the Chromium 157 engine; other compositors that float fixed-size windows do the same), as the Mac
  floats them since #1905. The host opens them with their own window class, the Wayland app id and the X11 `WM_CLASS`
  instance `ardia-little`, `ardia-settings` and `ardia-import` (`linux_window::WindowClass`, through
  `g_ardia_linux_window_class` in `chromium-linux-floating-windows.patch`, at the end of `GetWindowClass()`), and maps
  them with their minimum size equal to their maximum (`g_ardia_linux_pins_window_size`,
  `BrowserWidget::GetMinimumSize` and `GetMaximumSize`), which those compositors float by default. The host releases
  the pin 400 ms after the window's first frame (3 s at most), so the window resizes like any other afterwards; a
  window restored to full screen lets go of it first. The pin isn't released on tiled edges: niri sends them to
  floating windows too when it draws their decorations. A window saved maximized opens unpinned. Main windows keep the
  `ardia` class and tile. Hidden desktop entries (`NoDisplay=true`, `StartupWMClass` set to the class, `Icon=ardia`)
  give the three classes Ardia's name and icon in bars and switchers; `install.sh` (so the tarball and the AUR
  package), the `.deb` and the `.rpm` install them (`linux_formats.desktop_entries`), and the Flatpak exports them as
  `dev.ardia.Ardia.little.desktop`, `.settings` and `.import`, since its entries must start with its app id; a bar
  matches those by `StartupWMClass` alone, and GNOME Shell groups a Flatpak's windows under its app id. The AppImage
  carries them but installs nothing, so there the bars show the bare class. Outside the Flatpak on GNOME, Little Ardia
  now shows in docks and switchers as its own app rather than grouped with Ardia, as Settings and Import already did.
  A compositor rule can still match the class, for niri
  `window-rule { match app-id="^ardia-little$"; open-floating false; }` to tile it again; Chromium holds such a window
  at its pinned size until the pin is released and the compositor configures it again (untested on the Chromium 158
  engine). Settings' app id was `chrome-ArdiaSettings-Default` before, so an existing rule naming it needs the new id.
  A window that the shell turns into Little Ardia after it opened, or back (`set_small`), keeps the class and the
  tiling it opened with: the host answers the class hook with the class the window opened with.
  `usage_counts.little_ardia_opened_floating` and `utility_windows_opened_floating` count windows that opened with
  Chromium reading the pin, once per window, in the first shell that loads in it.
  The GPUI app's windows advertise the same classes as their Wayland app id and X11 `WM_CLASS`
  (`WindowClass` in `crates/ardia-ui/src/window/mod.rs`): browser windows, onboarding, alerts and the plugin
  inspector `ardia`, or `FLATPAK_ID` (`dev.ardia.Ardia`) for the main class inside the Flatpak so GNOME Shell and
  Plasma match `dev.ardia.Ardia.desktop`; Little Ardia, Settings and Import `ardia-little`, `ardia-settings` and
  `ardia-import`. `gpui-invariants.test.mjs` keeps these equal to `linux_formats.py`'s `StartupWMClass` values and
  the host's classes, and fails on a titled window without a class app id (#9000).
- **Header drag and double-click.** Dragging the header moves the window (`DispatchHostWindowDragMovement`).
  Double-clicking it runs the desktop's titlebar action.
- **Outer frame.** The host overlays Chromium's client view, and what happens to Chromium's frame around it depends on
  who decorates the window, decided per window (`CompositorDecorates`, `ac_desktop_window_corners.h`). A window's own
  xdg-decoration answer wins: server-side means the compositor decorates it, client-side means Ardia does. Only with no
  answer (X11, or a compositor without the protocol) does `XDG_CURRENT_DESKTOP` decide: a tiling desktop (hyprland,
  sway, niri, i3, river, dwl, bspwm, awesome, qtile, xmonad, dwm, herbstluftwm, regolith; the window-buttons shell
  change keeps the same list) decorates, any other doesn't. Chromium asks for client-side decorations for these
  windows; measured on the test desktops, Hyprland 0.56 answers server-side anyway, and Mutter (GNOME) has no
  xdg-decoration at all. A compositor answers each toplevel on its own, so `chromium-linux-borderless-frame.patch`
  keeps the answer on each `XdgToplevel`, the host reads its own window's through
  `WaylandToplevelExtension::CompositorDecorationMode`, and a change of one window's answer reaches only that window's
  host (posted, not run inside the Wayland listener). A window the host doesn't own, such as the Task Manager, which
  asks for server-side, changes nothing. The frame hook answers with the decision the host last followed, so a
  toplevel Chromium recreates (its answer starts over) keeps its frame until the host follows the new answer.
  `ArdiaShell.windowDecorations` `[windowId]` answers `{ decoratedBy: "app" | "compositor", answer: "none" | "client" |
  "server", corners: { upperLeft, upperRight, lowerRight, lowerLeft } }` (the frame's corner radii in DIP), and an
  `ArdiaShell` event of the same name follows each change of any of them. Every window, Settings and Import too,
  counts itself once in `usage_counts` when its answer settles (a client or server answer at once, no answer after 5
  seconds): `linux_windows_app_decorated` or `linux_windows_compositor_decorated` for the decision at that moment, and
  `linux_decoration_answers_none`, `_client` or `_server`. `decoratedBy` is the decision the frame follows.
  - Where the app decorates (GNOME, KDE, other floating desktops): Chromium's frame stays, with the shadow, outline
    and corner shape its theme gives it (GTK's own decoration when the GTK frame is in use, which renders a sample to
    measure the radius once per frame provider). The host clips its UI to that shape, like `overflow: clip` with the
    frame's `border-radius`: `RoundWindowCorners` takes `GetWindowRoundedCorners()` from the frame view, which is
    square when the window is maximized, tiled or full screen, and is square too when an X11 window manager doesn't
    composite. It applies the corners to the `BrowserView`'s own layer (made when a corner is rounded, with
    `SetIsFastRoundedCorner` so the compositor clips each quad instead of drawing the window into an offscreen surface;
    it clips what Chromium still paints under the shell, such as the top container), the shell's native view, the
    curtain and, for Settings and Import, the background. While a glass panel is open cc gives the `BrowserView` its
    offscreen surface again for the glass's own rounded layers; the output is the same, only that saving pauses. Each
    page and DevTools view gets the window's corner where its own corner sits on a window corner; near one (closer than
    the window's radius R to both edges, inset by dx and dy) it gets a corner concentric with the window's,
    `max(own, R - min(dx, dy))`, so a page in a thin page frame never pokes out of the window's arc; elsewhere it keeps
    its own corner (`ClipToWindow`). A tab page's own corners are its card's: `tab.viewport` carries `radii`, the radius
    of each corner the page shares with the rounded pane around it (`clipRadii`, the shared `TabPane`'s `cardRadius`
    from `pageFrameOf`, in CSS px, turned into DIP with the shell's zoom), so a page with no page frame (Minimalism,
    page frame 0) is square, a page under a toolbar is square at the top, and a framed page's bottom corners match the
    pane's exactly. The engine gives the page and a docked DevTools view each the pane's radius only at the corners
    their bounds share with the pane, and 0 elsewhere (`CornersSharedWithPane`), so the page's corners against DevTools
    are square. A viewport without radii (an older shell) keeps 12 DIP; `radii` that isn't four finite, nonnegative
    corners rejects the viewport, and a corner over 4096 CSS px is clamped. An early tab switch keeps each page's hole
    radii (`setPage` keeps the getters it knows when called without them) and sends the hidden page's viewport without
    radii, as the page itself would. A refused visible viewport is counted, once per send
    (`linux_page_viewports_rejected` in `usage_counts`); read it as zero against non-zero, since any refusal means the
    shell sent a viewport the engine won't take. The pane paints `theme.card` behind the page, so a page rounder than
    its pane would show that colour in its corner. A page that fills the window (page full screen, no page frame) never
    shows rounded corners the window doesn't have. A page edge counts as on the window edge when it's within 1 DIP of
    it. The corners follow layout, window-state and frame changes. The shell follows the same rule for the holes it cuts
    over pages (`pageHoles.ts`, `windowCornerRadii`): it rounds the page's rectangle out to whole DIPs through the
    shell's zoom (`shellZoom` in the bootstrap) against the fractional viewport size (`visualViewport`), as the engine
    does, and takes the frame's radii from `windowDecorations`. A hole corner on a window corner is square, since the
    window's own clip rounds it, a near one is concentric, and every other corner keeps the page's own radius, so the
    shell paints no rounded cover over a page that fills the window.
  - Where the compositor decorates (Hyprland, …): `g_ardia_linux_borderless_frame` answers true for that window, and the
    frame view and its layout report no border, input or shadow insets and no corner radius and paint no frame, so the
    client area is the whole window and the compositor rounds, clips and shadows it. The host lays the frame out again
    (`RefreshEngineFrame`) when it attaches to a window the compositor decorates, and whenever a window's decision
    changes. Chromium sizes a window with no saved or copied size from the screen with its frame's margin counted in, so
    a borderless window whose bounds came from that default gives back the margin its frame would have, once, when its
    xdg-decoration answer arrives (at once on X11; `KeepDefaultVisibleSize`, `DefaultBoundsWithoutFrame`).
    `WindowSizerLinux` marks the browsers it gives the default size, and the host takes the mark when it attaches
    (`ArdiaLinuxTakeDefaultSizedBrowser`). It waits for the answer because the compositor's first configure sets the
    states the margin depends on: Hyprland calls a floating window tiled, so the margin is the 10 px resize border, not
    the shadow. The window opens at the same visible size as with Chromium's frame (925 × 1040 on a 1920 × 1080 screen
    rather than 945 × 1060, which ran under Omarchy's top bar and off the screen). Saved, copied and resized sizes are
    kept, even one that equals the default. Edge resizing stays on a floating window that can be resized: a thin band
    along the edges answers as a resize border (`NonClientHitTest`); a tiled window has none, and Import, which can't be
    resized, keeps its edges for its content. On X11 Chrome maps its startup window before the host starts and sets
    `_GTK_FRAME_EXTENTS` from the frame insets it had then; the host's `FrameTypeChanged` has X11 rewrite the property
    (`X11Extension::RefreshDecorationInsets`).
  - Known limits: sway and niri are expected to honour the client-side request (not measured here), so there Ardia
    keeps Chromium's frame. `windowCornerRadius` and `drawnWindowCornerRadius` still answer a fixed 19 on Linux
    (`apps/desktop/src/shellMethods.ts`): the shared page-card geometry reads them synchronously for every window, so the
    settings snapshot's `window_corner_radius` reports that, not the frame's radius.
- **Menu button.** Linux has no global menu bar, so a menu button stands in for the Mac one: usually the `…` beside the
  window buttons, and a hamburger in the header while they're hidden (full screen or the setting) or the traffic lights
  are chosen (Window controls above). It lists Ardia,
  File, Edit, View, Tabs, Bookmarks, History, Extensions, Window and Help as submenus built from the same menu
  state the Mac menu bar uses (checks, disabled commands, dynamic titles, bookmarks, recently closed entries, profiles
  and extensions), labelled with the effective Linux shortcuts (`apps/desktop/src/appMenu.ts`). Items run through the
  shared command path; Close Window, Minimize and Maximize call the native window operations. App commands Linux runs
  itself (`LINUX_APP_COMMANDS` in `appServices.ts`) are kept from the shared handler so they run once. Mac-only entries
  (Services, Hide, Spelling, Substitutions, Speech, Transformations, the WebKit page engine, JavaScript from Apple
  Events, Keep on Top, Delete and the spelling selectors) are left out.
  - **View › Enter Full Screen** (`std:toggleFullScreen:`, F11, remappable in Keyboard Shortcuts) sits where the Mac
    has it, reads Exit Full Screen while the window is full screen and calls `ArdiaShell.toggleFullScreen`. The
    entry, its shortcut and its Keyboard Shortcuts row exist only when the host advertises that call; until then F11
    is left to Chromium.
  - **Edit › Undo, Redo, Cut, Copy, Paste, Paste and Match Style, Select All**, in the Mac's order around Copy URL
    (`editCommands.ts`, `editTargets.ts`). They act on what had focus before the menu took it: a shell text field is
    edited with `document.execCommand` (a paste the engine refuses falls back to the clipboard's text), with Cut and
    Copy off without a selection; otherwise the window's page gets `tab.command` `edit`, which needs the host's
    `tab.edit`. With neither a field nor an editable page the entries are left out. Their shortcuts are Chromium's
    own and aren't registered or remappable.
  - **Paste and Go** and the address bar's paste read the clipboard through the host's `ArdiaShell.readText`
    (`ui::Clipboard`, plain text from the copy and paste buffer, as the Mac reads `NSPasteboard`). An older engine
    without it leaves the shell's `navigator.clipboard.readText()`, which answers empty in `chrome://ardia`.
  - **Back and forward swipes over a page.** A two-finger horizontal touchpad scroll the page doesn't consume
    (`ac_desktop_page_swipe.h`, from the page channel's gesture acks) is sent to the shell as
    `ArdiaShell`/`onPageSwipe` and drives the same swipe overlay as a swipe over the shell
    (`shims/web/motion/swipe.ts`). Chromium's own overscroll navigation is off in every bound tab. A swipe the page
    starts by scrolling stays with the page, and the momentum after the fingers lift ends the swipe. Untested on
    real touchpad hardware.
- **Report a Problem.** Help › Report a Problem… (and the New Tab check-in, the command bar and automation) goes
  through `reportProblem.ts`, swapped in for the shared report actions under `appCommands.ts`. It decides when the
  command runs:
  - With an engine that advertises both `report.files` and `report.send` it opens the Mac's report sheet (Problem
    reports below).
  - Otherwise it opens the repo's bug form (`issues/new?template=bug_report.yml`) in a tab with its fields filled:
    `what-happened` gets a short template and Copy Diagnostics' report, `version` the app version and `app` Windows or
    Linux (from `osBuild`). The form, not a blank issue, because the repo turns blank issues off. A host's own
    `feedbackURL` with `%s` gets the same text instead. Either address is kept under GitHub's 8,000-character limit by
    dropping the report's last lines first (`report_sheet_opened` `trimmed`). The shell's `connect-src 'none'` stops the sheet's
    own post, and `ArdiaReport` answers unavailable or empty values (`appModuleFallbacks.ts`).
- **Favicon accents.** `ArdiaDockSelection.iconAccent` (the command bar's scope pulse) runs in the shell: a port of
  the Mac's dominant-hue pick over a 32 px canvas copy of a `data:` or `blob:` favicon (`iconAccent.ts`). Other URLs
  answer no accent.
- **Settings and Import.** Each opens in its own utility window and reuses an open one. Settings
  opens from Ardia › Settings… in the menu or Ctrl+comma.
  - Settings starts at 820×640 with a 720×480 minimum.
  - Import starts at 640×600 and doesn't resize.
  - They never create browser tabs or windows. A utility close waits for its pending session writes.
  - Closing the last browser window closes them too, so Ardia quits instead of living on behind a lone Settings
    window.
- **Shortcuts.**
  - Linux owns its shortcut catalog (`apps/desktop/src/commandCatalog.ts`, `shortcuts.ts`). The same effective bindings
    fill Settings › Keyboard Shortcuts and drive the native key handler at the window's Aura root, so a focused page
    and the shell dispatch the same commands.
  - Bindings match physical key codes, with a logical fallback, so layouts such as German don't remap Ctrl+Z.
  - A modal dialog keeps its keys.
  - A menu item's alternate swaps in while its own extra modifier is held, as in an AppKit menu: Alt for a ⌥
    alternate (Copy Links → Copy Links as Markdown in the tab and multi-tab menus), Ctrl for a ⌘ one (a profile's
    New Window entry).
  - Quit is Ctrl+Shift+Q. Ctrl+Tab commits on release of the physical Control key.
  - Copy URL is Ctrl+Shift+C (and Copy URL as Markdown Ctrl+Alt+Shift+C), as ⇧⌘C is on the Mac and Ctrl+Shift+C in the
    Windows app. Inspect Elements is Ctrl+Alt+C, the Mac's ⌥⌘C, not Chrome's Ctrl+Shift+C (#4095). Ardia's bindings
    run before docked DevTools sees the key, so with DevTools focused Ctrl+Shift+C still copies the URL instead of
    toggling Select an Element (#4096, an engine change). Watch `usage_counts.url_copies` on Linux.
  - `--ardia-keyboard-diagnostics` with `--enable-logging=stderr` logs each key, its binding and the focused view.
- **Ctrl-scroll zoom.** Chromium zooms a tab when a page leaves a Ctrl-wheel event unhandled
  (`BrowserWebContentsDelegate::ContentsZoomChange`). `chromium-linux-wheel-zoom.patch` puts one gate there,
  `g_ardia_linux_wheel_zoom_off`, and `webView.setCommandScrollZoom {enabled}` sets it for every window and profile
  (`SetLinuxPageOption`), so Settings › Advanced › Browsing › Zoom pages with Ctrl-scroll works. The host advertises the call.
- **Typeahead.** Keys typed before a new window's UI is ready are held and replayed into the focused text field. The
  hold takes at most 512 events and lasts at most 10 s.
- **Wayland placement.** Wayland gives clients no global window position. `windowFrame` returns null there, only
  sizes are saved, and the compositor places windows.
- **Wayland focus.** Activation uses `xdg_activation_v1` and the compositor may refuse it (Hyprland may mark the
  window urgent instead). A Wayland client can't refuse focus when it maps, so `ARDIA_BACKGROUND=1` keeps focus only on
  X11.
- **Sidebar-edge peek** (#368). With the sidebar hidden, the native host watches the sidebar's edge itself
  (`ArdiaShell.watchSidebarEdge`, `ac_linux_sidebar_edge.h`), the way macOS's `SidebarEdgeWatcher` does: the left edge,
  or the right edge when Settings › Tabs › Sidebar position is Right. Before this the shell watched its own DOM. The native page covers everything from the card's 9 px inset, and the frame's resize border
  never reaches the shell, so only window x 4–10 revealed the sidebar on X11. No fast move ever revealed it (0 of
  15), and moving into the sliding panel re-hid it in 2 of 3 runs, because the pointer reached the page before the
  panel's cut-out did. A handler at the window's Aura root now sees every pointer event, over the page and the frame
  too.
  - The zone is 8 px from the client's edge, plus anything of the window beyond it (the resize border), up to
    24 px. The right edge mirrors the left pixel for pixel.
  - While the peek is out, the pointer counts as over anywhere in its column, 5 + sidebar width + 24 px wide, over the
    page too. Dismissal keeps the shared 120 ms delay.
  - Wayland has no global pointer, so the 24 pt reach macOS gives outside the window becomes this: when the pointer
    leaves through the sidebar's edge of the active window, the peek opens after 90 ms. If focus moves first
    (Hyprland's `follow_mouse` focusing the neighbouring window), it doesn't open. A peek that is already out stays out
    while the pointer is just past the edge, and closes when the window loses focus.
  - A peek that is out also stays out when the pointer leaves through the top or bottom over its column, up to 24 px
    past the window, as macOS's watcher allows while holding. On wlroots the pointer rests in the panel gap above the
    window, and treating that exit as leaving made the strip flicker at the top corner. Leaving through the top corner
    never reveals a hidden strip.
  - Switching the sidebar's side re-evaluates the last pointer position and drops a pending 90 ms settle.
  - No screen-edge crossing watch. macOS lets the pointer cross a screen edge another display shares, peeks when it comes
    straight back, and reports `screenEdge` (`crossed`, `returned`) for its telemetry. Linux peeks when the pointer leaves the
    window on the sidebar side, so a fast pointer that crosses to the other display still opens it; a Wayland client
    can't warp the pointer or know its global position anyway. The engine never sends `screenEdge`
    (`shellMethods.test.mjs`), so `sidebar_screen_edge_crossings` and `sidebar_screen_edge_returns` stay macOS only.
  - The watch takes the shared arguments (window id, on, hold, right, whilePressed) and reports the shared
    `sidebarEdge` window event, so the shared UI calls it directly. As on macOS, while a mouse button is held the
    edge isn't over unless the watch passed `whilePressed` (the shared UI passes it while the peek is held or a tab
    is dragged): a drag that crosses the edge doesn't reveal the sidebar, a held peek closes, and a pointer that
    leaves the window with a button down doesn't start the 90 ms settle. The buttons are read from each event; a
    release no longer counts its own button.
  - Older engines: one with only `ArdiaShell.watchLeftEdge` keeps the native watcher for a left sidebar and the
    shell-side watcher (`shims/web/motion/sidebarEdge.ts`) for a right one; its `leftEdge` events are renamed to
    `sidebarEdge`. An engine with neither uses the shell-side watcher on both sides.
- **Top-strip peek.** With Auto-hide tabs in the top-strip layout, the strip's hover zone and its peeked panel are a
  page overlay region (`TopStripPeekRegion.tsx`, swapped in for `App.tsx`'s import), so the host gives the shell the
  pointer where they cover a page: 2 px of the panel with the default toolbar, 15 px with the compact one. While the strip
  is hidden the window buttons and the `…` sit at the end of the toolbar row, as on Windows.
- **Toolbar peek.** With Hide toolbar while scrolling, the toolbar is a page overlay region while it peeks or shows
  (`AutoHideToolbarRegion.tsx`, swapped in for `TabPane.tsx`'s and `WindowToolbar.tsx`'s imports), not while it is
  collapsed. A peek lays the toolbar over the page's top edge, and without the region `plainViewport`'s top samples
  hit it and the page stopped drawing until the toolbar collapsed (#2390). `usage_counts.toolbar_peeks` counts peeks
  and `toolbar_peek_page_hides` counts a page that stopped drawing while its toolbar peeked; it should stay near 0. Both
  count in the telemetry leader window only, like `toolbar_scroll_hides`, so their ratio holds. When a peek folds
  away, the region stays for the fold's duration (`TOOLBAR_MOTION.hide`): the toolbar is still drawn at its peek
  position on the collapse's first frame, and dropping the region then hid the page for a frame (#3285). A collapse
  that cuts an opening short keeps it for the fold too; only a collapse from a toolbar that has finished opening
  (`TOOLBAR_MOTION.show`) drops it at once, so the fading buttons don't take clicks over the page. The window
  buttons (`WindowControls.tsx`) are an input region while they take input: when the toolbar opens they appear at full
  size before the page has moved down, and their bottom edge reached a top sample. `toolbar_motion_page_hides` counts a
  page that stopped drawing within two motion lengths of the toolbar opening or folding, while no peek is set (a hide
  while a peek is set, even one a menu or the address field holds open, counts in `toolbar_peek_page_hides` only); it
  should stay near 0 against `toolbar_scroll_hides`.
- **Sidebar peek.** The peeking sidebar is a page overlay region (`SidebarPeekMark.tsx`), reaching past the panel's
  edge over the half of the resize handle that sticks out. Its dock's outer box takes no hits itself (`box-none`): on a
  peek's first frame that box already sits over the page's edge while the panel is still off screen, and
  `plainViewport`'s samples hit it and hid the page for a frame, a white flash on every peek (#2736); the handle's
  overhang did the same on a frame where it crossed a sample. `usage_counts.sidebar_peek_page_hides` counts a page that
  stopped drawing while the sidebar peeked, in every window like `sidebar_peeks`; it should stay near 0 against it.
  It reads the same peek state that mounts the region, which is set in an effect after the commit that places the
  panel, so a hide in a frame between the two goes uncounted.
- **Header.** The menu button shows here whenever the window buttons are hidden (full screen or Window buttons ›
  Hidden) or the traffic lights are chosen; otherwise it is the `…` beside them. The profile name beside it follows
  the Mac's rule (`ProfileIndicator.tsx`): only in an Incognito window or with two or more profiles, cut when at least 52 px of it
  fit, a person icon below that, and nothing when not even the icon fits (a 190 px sidebar with the Downloads button).
  With the address bar in the sidebar the header holds no profile name, as on the Mac: the toggle at the left, back,
  forward and reload at the right edge, and in full screen the menu button in reload's slot with the three one pitch
  left of it.
- **Materials.** `VisualEffect`, `GlassEffect`, popover bubbles and the window's vibrancy take light or dark from the
  theme scope they render in (`useSurfaceDark`), not the app appearance, so an Incognito window is dark in a light
  app and a toast is light there.
  A custom profile theme draws in the window as the theme editor's preview does: the theme's grey underlay, its
  gradient at its layer alpha (Intensity and Pass-through blur), then its grain, with the theme's forced appearance.
- **Window controls with the sidebar on the right.** They sit in the right sidebar's header, at its outer edge, as on
  Windows.
- **Fullscreen restore.** A window saved fullscreen comes back fullscreen. On Wayland the saved output's name is kept
  in the profile pref `browser.app_window_placement.ArdiaLinuxWindowOutputs`. When exactly one display carries that
  name, the window goes fullscreen there.

### Picture in Picture and Hyprland placement

- **Automatic PiP.** Linux forwards the Tabs setting to Chromium's browser-initiated automatic PiP.
  - Explicit site blocks win, and the global setting off disables it even for allowed sites.
  - Returning to the source or turning the setting off closes the player without pausing.
  - Dismissing it uses up the departure; another visit and departure are needed to open it again.
  - Private windows never enter it.
  - Chromium keeps audio focus, URL safety, permissions and the single PiP owner.
  - The GPUI app gives every tab its own hidden `Browser`, so Chromium's tab strip never sees a switch. The app host
    (`ac_linux_app_host.cc`) answers `g_ardia_linux_tab_shown` from what it last showed (`ShownByHost`), departs a
    tab it hides or replaces once its page is hidden (`DepartWhenLinuxPageHidden`), and returns it when shown
    again. Closing or detaching a window never departs. With no in-window player in the GPUI app, the video opens in
    Chromium's real, Dia-styled PiP window.
- **Automatic PiP plays inside the window.** When a playing tab goes to the background (a tab switch, Ctrl+T, a new
  tab), its video keeps playing in a floating player drawn inside Ardia's window, over the content card. It never
  maps a toplevel: a Wayland compositor focuses every new toplevel and gives clients no portable way to refuse, so
  Chromium's inactive PiP window used to take the keyboard from the new tab's field. X11 plays it the same way.
  - Engine (`ac_linux_pip_player.{h,cc}`, hooks in `chromium-linux-pip-in-window.patch`): every video PiP window on
    Linux is a `Player`, the controller's `VideoOverlayWindow`. Each session start decides where it plays: in the
    window when the request is automatic (the auto-PiP hook records the intent), otherwise in Chromium's real,
    Dia-styled window (a page's own PiP button, Ardia's PiP command, site controls). The video is a `PlayerView`
    (`LAYER_SURFACE`, 6 pt corners) above the page views and below the shell; it takes no input, and the host keeps
    its rectangle out of the shell's page pass-through.
  - An automatic request with nowhere to play (the window hidden or minimized, its shell not attached, a site set to
    Ask) is declined before the page is asked.
  - Leaving a tab tells Chromium's automatic PiP only once the page is hidden (its `WebContents` no longer
    visible, then the next task), or after `kHiddenPageWaitMs` regardless, as the Mac does since #1793: Meet opens
    PiP only from a hidden page. Coming back before then cancels the departure.
  - Automatic document PiP (video calls such as Meet) opens Chromium's real document PiP window. It maps a toplevel,
    so on Wayland it takes focus as any new window does there. Not yet run against a real Meet call.
  - A PiP that opens reports `fullScreenSpaces: false` and `leftTab` (its tab wasn't shown), so the shared
    `pip_shown` count, which needs `fullScreenSpaces`, now counts Linux too, with `left_tab`.
  - Shell (`InWindowPlayer.tsx`, `pipPlayer.ts`, `pipGeometry.ts`): Dia's PiP controls and timings (the hover scrim,
    back to tab, close, play/pause, ±10 s, the progress bar), plus a pop-out button. A click that travels under
    3 px on the video's left or right side skips back or ahead 10 s through the same `seekBy` command, as on the Mac;
    the play button's column (40 px either side of the centre) does nothing, and each click of a double click skips
    again (`usage_counts.pip_click_skips_back` and `pip_click_skips_ahead`). Drags move it inside the
    content card, a fling throws it to a corner with Dia's spring, the edges resize it at the video's aspect, and
    its corner, offset and width are remembered in `pip-player.json`. Its messages carry the player's generation, so
    a late reply can't move or close a newer player.
  - Layering, bottom to top: the page, the player's video, the base shell UI clipped around the player, then the
    shell's overlays. `playerHoles.ts` clips each base subtree under the player that holds no overlay; the
    background of an element that does hold overlays is holed by `pageHoles` (`setFloating`, a floating hole merged
    with the page holes so overlapping holes don't cancel). Menus, the command panel, hover cards, popovers,
    prompts, the downloads bubble and the peek are never clipped and draw above the player.
  - The holes follow the player's acknowledged viewport, not its mount: a layout effect applies them once the native
    layer has taken the player's rect (only the overlap of the old and new rects while a move is in flight), and a
    re-apply queued for the next animation frame is cancelled with them. A clip left behind also blocks hit testing,
    and `plainViewport` hit-tests the page's corners, so a leftover hole under a sampled point hides the page in every
    tab.
- **Pop-out.** The pop-out button, or dragging the player past the window's edge, turns it into Chromium's real PiP
  window on the same surface, so playback continues without a reload, a pause or leaving picture in picture. The
  in-window player stays until the real window has presented a frame. On X11 the window opens at the pointer (a
  drag) or where the player was (the button); on Wayland the compositor places it, and it takes focus as any new
  window does there, which the user asked for. A popped-out window is a deliberate PiP: it stays open when you go
  back to the tab.
- **Manual PiP.** It picks a candidate from the whole primary page, iframes included, ranked by unmuted, main frame,
  playing, then size. It never grants the page user activation.
- **Corner throws.** The gesture (`packages/ardiacore/ios/ArdiaPiPController+Swipe.mm`) is Mac-only. Wayland's
  `xdg_toplevel` doesn't let a client place itself, so a throw would need compositor integration.
- **Hyprland placement.** Hyprland 0.56.2's floating layout evaluates a `window_w` rule against the initial client
  width. Omarchy's PiP rule (600×338 at `monitor_w-window_w-40`) can therefore place a PiP window off the right edge.
  `ac_pip_linux.cc` and `ac_pip_hyprland.cc` work around it:
  - each PiP window gets an unguessable `ardia-pip-<token>` app id;
  - for the first second after it maps, the host waits for two matching compositor geometry samples and checks that
    the window's process is the browser;
  - one bounded Lua IPC request (`hl.dispatch(hl.dsp.window.move…)`) then moves an off-screen floating window into
    the monitor's work area with a 10-point inset. The correction allows for scale, rotation and reserved panels.
  - A visible window is left alone. Hiding, dragging, resizing or input cancels the attempt.
  - It writes no rules or config and changes no focus.
  - Without compatible IPC, the compositor keeps control. Other compositors, X11 and macOS are unchanged.

### Screen sharing

- **The shared-tab bar's Switch and Stop** (`media.changeCaptureSource`, `media.stopCapture`) are served by
  `ac_linux_capture.cc`. Switch presses Chromium's own "Share this tab instead" on the target tab's tab-sharing
  infobar for that capturer, so it answers false when Chromium offers no such button (a window or screen capture, a
  capture of a different kind). Stop ends the capturer's display capture through Chromium's capture indicator. Both
  reach only tabs of the caller's own kind of session, regular or private. With an older engine the shell refuses
  them as before (`hostCast.ts`). Neither has run against a real capture on Linux yet.
- **Casting.** Chromium's media router finds Cast devices over mDNS (DIAL discovery is off in Helium). Its device
  picker is Ardia's own, as on the Mac: `ac_linux_cast.cc` fills `chromium-cast-dialog-hook.patch`'s two hooks, so a
  cast request from a tab an Ardia window holds (Cast in the menu, a page's `PresentationRequest.start()`, a video's
  remote playback) keeps Chromium's `MediaRouterUI` and its fullscreen blocker and sends `media.castDialog` (id, open,
  header, sinks with their state, modes and route, `tabId`) to the window holding the tab. The host serves the six
  calls: `media.showCastDialog {tabId}`, `media.startCasting {id, sink, mode}`, `media.stopCasting {id, route}`,
  `media.closeCastDialog {id}`, `media.watchCastRoutes` (regular profiles only) and `media.terminateCastRoute
  {route}`, and sends `media.castRoutes {profile, routes}` to every window that isn't private. The shell hands the
  calls to the engine only when it advertises all six (`castsTabs` in `hostCast.ts`), so an older engine keeps the
  "Casting Isn't Available" toast.

### ardia browse off-screen tabs

- **The automation window.** `engine.cliMoveOffscreen` moves a tab the ardia command opened, and that was never shown,
  into a hidden Browser per regular profile (`ac_linux_automation_window.cc`). The host treats it as a companion:
  it is never shown or mapped, never restored by the session, and doesn't count as a window when closing. Chromium's
  `IsAutomationWindow` and `InAutomationWindow` answer true for it and its tabs, so `ardia browse set viewport` and
  emulation are allowed there. The tab's binding is dropped before it leaves its strip, and the shell's release of
  it then succeeds. Private tabs are refused.
- `engine.cliOwnsTab` answers from Chromium's own ownership record and shown-slot note, and
  `engine.cliCloseOffscreenTabs` closes every off-screen tab; they also close when the last browser window closes,
  so they never keep Ardia running.
- `engine.cliTabTargets` answers each regular tab's DevTools target id (`DevToolsAgentHost::GetOrCreateFor`) and a
  page generation that rises when the id changes, as the Mac does; a tab without a committed page answers null.
- **Showing a background tab.** `ardia browse tab <id> --show` sends CDP `Target.activateTarget`, which reaches
  `BrowserView::Activate` on the hosted page's browser. While the GPUI app runs, `LinuxAppHost` answers that and
  `Show()` through `g_ardia_linux_present_companion`: it sends the app the `activation` bridge event for the active
  tab, the event macOS sends from `ActivateContents`, and never maps or activates the parked page window itself.
  The app selects the tab, raises its window and attaches the page at the window's page size. Calls that don't
  activate (`ShowInactive`, bounds, minimize, fullscreen) keep Chromium's behaviour.
- **Unverified.** None of it has run in a built engine. Whether a page in a never-mapped window paints for
  screenshots is unknown.

### Page prompts

- **What reaches Ardia's UI.** Permission requests, password save and update offers, save-address,
  update-address and local save-card offers, and external-app ("open in app") requests from a tab the window
  shows. A WebContents no window shows keeps Chromium's own UI. `chromium-page-prompt-hooks.patch`, which every
  platform takes, adds the hooks (the permission prompt factory, the File System Access restore dialog, the
  external-protocol dialog, PermissionRequestManager's tab activation); `chromium-linux-page-prompts.patch` forwards each
  `AutofillBubbleHandlerImpl::Show*Bubble` for those tabs, and tells Ardia when Chromium hides its password
  bubble. The engine side is `ac_linux_page_prompts*.cc`, a port of the Mac's `ac_permissions.mm`,
  `ac_password_prompt.mm`, `ac_autofill_prompt.mm` and `ac_external_apps.mm`.
- **Delivery.** Permission requests go to the window that shows the tab as `permissions.requested` and
  `permissions.dismissed`, and an open one is delivered again when its tab is bound to a page (shell reload,
  move to another window). The other prompts are page events on the tab's leased document channel
  (`passwordPrompt`, `autofillPrompt`, `externalApp`). An open one is part of the page snapshot, a password
  offer only on the document it was made on.
- **Answers.** `permissions.resolve` and `permissions.resolveExternalApp` are accepted only from the window that
  shows the prompt's tab. `resolvePasswordPrompt` and `resolveAutofillPrompt` are claim-checked tab commands. A
  password offer is answered only while it is still the pending one; a password never travels on that route,
  and the prompt carries only its length. Allow and Don't Allow are remembered and Dismiss isn't, as on the
  Mac. A quiet request Chromium would drop (abusive notifications) is dropped.
- **External apps.** The app name is Chromium's (the scheme handler's desktop entry). When Chromium can only
  say `xdg-open`, the engine asks `xdg-mime` for the default handler; with none, the prompt says no app opens
  the link and launches nothing. A request needs an active initiating document when shown and when launched.
  "Always allow" follows Chromium's dialog (`ExternalProtocolDialogShowAlwaysOpenCheckbox`, trustworthy origin)
  and is never offered in private windows. Settings lists and removes the remembered choices through
  `permissions.externalAppAllowances` and `permissions.removeExternalAppAllowance`.
- **Autofill suggestions** are Chromium's own dropdown, as on the Mac. The Autofill menu command asks
  `autofill.showSuggestions` to open it on the field autofill last saw focused.

### Site controls and the content blocker

- **Routing.** Site permissions, per-site data and browsing-data clearing go through
  `ac_linux_site_controls_service.cc`. It validates arguments and resolves the profile in one function,
  `SiteControlsProfile`, before calling the shared `ac_site_settings_*`, `ac_site_data_clear` and
  `ac_browsing_data_clear`.
  - Origins must be `http(s)://host[:port]`, at most 2,048 bytes.
  - Private ids get `ERR_PROFILE_PRIVATE`, and isolated profiles get their own settings.
  - A clear that fails for one type answers `ERR_CLEAR_INCOMPLETE`.

  | Call | Arguments |
  | --- | --- |
  | `sites.settings` | `{origin, engine?}` |
  | `sites.setSetting` | `{origin, type, value, engine?}` |
  | `sites.origins` | `{}` |
  | `sites.reset`, `sites.clearData` | `{origin}` |
  | `profiles.clearBrowsingData` | `{types, since?}`; `types` is 1–4 of history, siteData, cache, downloads |
  | `contentBlocker.state` | `{}` |
  | `contentBlocker.setEnabled` | `{enabled}` |
  | `contentBlocker.setListEnabled` | `{id, enabled}` |
  | `contentBlocker.addList` | `{url}`; answers `{id, custom, existed, filters, failed}` |
  | `contentBlocker.removeList` | `{id}` of a list added by address |
  | `contentBlocker.isAllowed` | `{host}` |
  | `contentBlocker.setAllowed` | `{host, allowed}` |
  | `contentBlocker.hiddenElements` | `{}` on the named profile; answers its hiding rules |
  | `contentBlocker.hideElements`, `contentBlocker.restoreElements` | `{filters}` on the named profile; at most 10,000 filters of 3 KiB |

  The event is `contentBlocker.changed`.
- **Hidden elements.** Hide Element, Hidden Elements on This Site and Settings' Hidden elements read and write the named
  profile's own uBlock Origin "My filters", as on macOS, so each isolated profile keeps its own; nothing copies them
  between profiles. Only `host##selector` rules are hidden or listed. The C++ side (`HidingRule`) and the bridge page
  (the Mac's `savedHidingRule`, then `querySelector`) each refuse on their own any rule the Mac refuses: a control
  character, NEL, U+2028 or U+2029, `/*`, braces, or a selector that starts with `+`, `^` or a space. Then the bridge
  appends the new ones and turns the My filters list on.
  Restoring drops the matching lines and reloads the lists. A private id reads and restores its original profile's rules,
  and hiding from a private window fails with `ERR_PROFILE_PRIVATE` (the shared UI keeps those rules in memory for the
  session). An empty `filters` answers `null` without reaching the blocker.
- **Your lists.** Lists added by address work as on macOS: the C++ side accepts an `http` or `https` address of at most
  2,048 printable ASCII bytes, and the bridge page checks it again and imports it through uBlock Origin, which keys the
  list by its address (so a list id is a plain id or such an address). Added lists show under `custom`, every list
  carries `failed`, and a private window can't add or remove one.
- **The blocker.** It is the same uBlock Origin component macOS loads, with the same id. Each regular profile loads
  it from `lib/ardia/extensions/ublock` (or `--ardia-content-blocker-dir`) through `ComponentLoader::AddOrReplace`
  once its extension system is ready.
- **The bridge page.** Calls run in a hidden `ardia-linux-bridge.html` page with a fixed set of operations; nothing is
  evaluated from a request.
  - Chromium refuses main-world script on extension pages, so the browser writes a DOM attribute from an isolated
    world and polls for the reply every 25 ms.
  - Each profile's queue gives a call a 20 s deadline, retries 40 times 250 ms apart and holds at most 64 calls.
  - The page holds a Web Lock so Helium's tab freezing never freezes it.
- **Restricted scripting.** `g_ardia_restricted_component_extension` is set in every process from
  `BasicStartupComplete`, so uBlock can't script `chrome://` pages, the shell, the Web Store or other extensions.
- **Isolated profiles.** These load their own copy. It follows the app profile's lists, exceptions and auto-update,
  copied on first load and after each change, along with the lists added by address (imported or removed to match).
  At most 512 lists and 10,000 directives of 2 KiB.
- **Navigation hold.** Until an isolated profile's blocker is ready on its first load in a run,
  `chromium-linux-navigation-hold-hook.patch` holds its page navigations for at most 2 s. Internal schemes aren't held.
  The app profile is never held, as on macOS. A new profile loads the packaged seed (see Seeded blocker), so its
  first pages wait only for the saved engine to load; without a seed uBlock Origin compiles its lists, about 12 s on
  a loaded Xvfb box, and the first page waits for it.
- **Seeded blocker.** `ubo.sh` patches `js/start.js` to copy `ardia-seed/storage.json` into an empty profile before
  uBlock Origin starts, when the seed is from the same build, was compiled in the same uBlock Origin environment
  (`vAPI.webextFlavor.env`, so no filter the runtime would compile is missing) and the profile's languages select no
  list the seed lacks; any other profile compiles its own lists. `scripts/ubo/seed.mjs` makes the seed: it runs the
  packaged engine headless and offline with a copy of the blocker and a non-headless user agent (a `HeadlessChrome`
  agent drops `chromium` from the environment), waits until all three engine parts are saved and listed in the asset
  cache registry (uBlock Origin ignores a cached entry the registry doesn't list), and keeps only what a new profile
  can't rebuild. CI's Linux X11 package job seeds the prepared blocker (`.github/actions/ubo-seed`) and caches it
  under the `ubo.sh` and `seed.mjs` hash for every Linux and Windows packaging job; `package.py` and
  `assemble-gpui.ps1` seed the staged copy themselves on a cache miss (`--if-unseeded` skips a valid seed), and
  `smoke-gpui.mjs --require-ubo` fails a package without one. `--no-ubo-seed` / `-NoUboSeed` opt out.
  macOS gets the same seed from the release run itself: `release.yml`'s `ubo-seed` job (`ubuntu-24.04`, the port
  commit) restores the `gpui-ubo-v2` entry at the path the Linux package job saved it from, seeds with the exact Linux
  engine only when `seed.mjs --check` rejects it, and uploads the seeded `ubo/` (with `ubo.sh`'s `.version` stamp) as
  the `ubo-seeded` artifact. Both macOS builds need that job, replace their `gpui-ubo/ubo` with the artifact, check it,
  and bundle with `ARDIA_REQUIRE_UBO_SEED=1`, so `build-gpui-macos.sh` fails a bundle whose blocker the check rejects.
  An `actions/cache` entry never crosses operating systems here: the macOS engine is a framework with no standalone
  browser to seed with, and the seed is the same on every platform (`chromium ipaddress native_css_has ublock webext`).
- **Saved engine.** `ubo.sh` makes uBlock Origin save its compiled engine (its selfie) 3 s after its lists change
  instead of 53 s. Without it, a launch that ended within about a minute of the first one left no selfie, and the next
  launch rebuilt the engine from the compiled lists (about 3.2 s here) while its page requests waited on uBlock's
  blocking listener: first tab paint was about 3.8 s instead of 2.0 s on an existing profile. The smoke test's
  `content-blocker` check fails a package whose `js/background.js` lacks this delay or the 600 s update delay after
  launch, or whose blocker has no seed that `js/start.js` loads.

### Memory Saver

- **Routing.** Chrome's Memory Saver replaces Ardia's own tab sleeping, driven by the shared `ac_memory_saver` call.
  On Linux, `engine.memorySaver` and `engine.validateKeepActiveSite` go through `ac_linux_memory_saver.cc`. Both
  routes are in the bootstrap capabilities.
- **Validation.** It accepts:
  - `state` (`on`/`off`);
  - `aggressiveness` (`moderate`/`balanced`/`maximum`);
  - at most 1,000 `sites`. It drops empty sites, sites over 2,048 characters and sites with control characters.

  It never passes the engine's `validate` key through a settings write.
- **Scope.** State and mode are app-wide local state. The site list goes to every loaded regular profile, and private
  profiles are refused.
- **Startup.** Helium's `memory-saving-by-default.patch` applies on Linux, and the app pushes its setting at launch.
- **Tests.** `engine/ardiacore-linux/tests/test_memory_saver.py` and `apps/desktop/src/hostCapabilities.test.mjs`.
- **Tab protection.** Unknown protection state counts as protected. `unsavedInput: null` protects a tab.
- **Loaded tab budget.** The shared budget (`state/tabs/loadedTabBudget.ts`) asks a hidden tab to sleep through its
  WebView handle's `sleepIfHidden(seconds)`, the `sleepIfHidden` tab command (`ac_linux_tab_sleep.cc`). As on the Mac,
  Chrome decides: `DiscardEligibilityPolicy` with the proactive reason and that hidden time, then
  `PageDiscardingHelper`'s own discard. The answer is `[]` when the tab slept, Chrome's `CannotDiscardReason` codes
  when something kept it, and `[-1]` when Chrome's performance manager has no page for it. The hidden time must be
  0 to 7 days. Test: `engine/ardiacore-linux/tests/test_tab_sleep.py`.
- **Memory pressure.** Read from PSI, falling back to `MemAvailable`. Power state comes from UPower and
  power-profiles-daemon signals.

### Calendar (Evolution Data Server)

Linux reads calendars from Evolution Data Server, which GNOME Online Accounts, GNOME Calendar and Evolution use.

- **Service.** One app-wide service (`ac_linux_calendar_service.cc`) runs every D-Bus call on its own GLib-pumped
  thread. Its EDS client (`ac_linux_calendar_eds.cc`) loads GIO at runtime and opens a private session-bus connection.
  GLib's shared connection would raise SIGTERM when the bus goes away.
- **Contract.** `ArdiaCalendar.status | requestAccess | sources | objects | timezones`. Status is one of
  `notDetermined`, `fullAccess`, `restricted` (no bus or no EDS) or `denied`.
  - `status` probes the bus without starting EDS.
  - Connect Calendar is the consent: `requestAccess` writes `linux-calendar.json`, and nothing is read before it.
  - Calls refuse with `ERR_CALENDAR_NOT_CONNECTED` until then.
- **Limits.**
  - 64 calendars, a 400-day range, 20,000 objects and 16 MiB per calendar, 32 MiB per reply.
  - One 90 s deadline per `objects` request.
  - A calendar that times out is skipped for two minutes.
  - Each calendar reports its own status, so one expired account doesn't hide the others.
- **Adapter.** `apps/desktop/src/platform/linux/hostCalendar.ts` and `calendarIcs.ts` parse iCalendar and expand RRULE, RDATE, EXDATE
  and RECURRENCE-ID in the event's zone. They resolve TZIDs from IANA names, embedded VTIMEZONEs or EDS
  `GetTimezone`. A rule stops at 50,000 periods, and one refresh shares a 750 ms expansion budget. Truncated events are
  reported, not dropped.
- **Without EDS or a session bus.** The calendar is `restricted`, and Settings › Calendar says how to set it up. It
  recovers by itself when EDS appears.
- **Connect Calendar's answer.** `requestAccess` answers the shared `CalendarAccessRequest` with `responsible: "self"`.
  There is no system privacy pane to open: `calendarWording.ts` turns every "Open System Settings" into Try Again,
  makes `openCalendarPrivacy` do nothing and rewrites `calendarRequestFailure` in EDS terms.

### Extensions

- **Extensions and bookmarks from a New Tab.** Linux has no menu bar with Extensions and Bookmarks menus, and the
  app-drawn New Tab draws no address field of its own, so its chrome carries them instead
  (`sidebar::empty_field_buttons`). With the address bar in the sidebar, the empty field reveals Bookmarks and the
  Extensions menu button on hover (`sidebar/empty_field.rs`). With it in the toolbar, the New Tab toolbar shows both
  at its trailing end beside the pinned extensions (`content/toolbar/new_tab.rs`): the first pinned extension keeps
  its slot, then the menu, then the other pinned ones, then Bookmarks, and in a private window the Incognito cue
  keeps `FIELD_MIN_WIDTH` before toolbar plugins or a pending update take room. The Mac keeps Dia's rule and shows
  neither.
- **Search providers.** Chromium allows `chrome_settings_overrides` only on Windows and macOS.
  `chromium-linux-settings-overrides.patch` adds Linux, so an extension's `search_provider` reaches `search.engines`
  and can become the default, as on macOS. The key's `homepage` and `startup_pages` stay off on Linux.
- **The page menu's search item.** Chrome's own page menu searches with Chrome's default engine, so
  GPUI sends `setDefaultSearchEngine` through `engine.op` at startup and when the search settings change.
  It carries the same `name`, `keyword` and `url` as the legacy shell's `search.setEngineName` and
  `ac_desktop_search_engines.cc` (shared with Windows) makes it Chrome's default in every regular profile, including ones loaded later.
  "Search … for" then names and uses the same engine as the command bar, custom engines included.
  - A Chrome search engine (one with a search-terms placeholder) with the same name and host is selected as is.
    Otherwise one Ardia-owned engine is added or updated, with `%s` turned into `{searchTerms}`, and it's removed
    once another engine is the default. It has a fixed sync GUID and a fixed keyword,
    `ardia-default-search-engine`: Chrome resolves the default engine's searches by keyword, so Ardia's own shortcut
    could otherwise send them to another engine that shares it, an extension's say.
  - GPUI sends the user's choice. Chromium preserves policy and extension overrides in each affected profile
    without copying them into other profiles. The desktop service accepts saved names, shortcuts and full
    HTTP(S) templates with `%s`, and rejects control characters. Only the legacy shell's `search.setEngineName`
    caps the name and keyword at 256 Unicode code points each and the template at 2048 bytes.
- **Suggestions from extension engines.** A provider's `suggest_url` gets suggestions, as on macOS. Besides the
  built-in engines' endpoints, `CanFetchSuggestions` (`ac_linux_suggest.cc`) accepts the suggestions endpoint (https
  origin and path, then `?`) of an engine an extension controls in a loaded regular profile's TemplateURLService.
  Omnibox-API keywords don't count, and an unloaded service allows nothing. The shell's `suggestionRequestAllowed`
  mirrors this from `settings.extensionSearchEngines`, and sends each request with its origin and path canonical
  (lowercase host, no default port, dot segments resolved) and its query as built, so a template written
  differently from Chrome's canonical form still matches. The fetch is the same as for built-in engines: no cookies, no
  redirects, the same reply checks and per-window slots.
- **Keyboard shortcuts.**
  - Each browser window keeps a `LinuxExtensionKeybindings` registry (`ac_linux_extension_keybindings.cc`), and
    `chromium-linux-extension-keybindings.patch` stops Chromium's own registry from registering accelerators.
  - Ardia's shortcut table is checked first. A key Ardia binds never reaches an extension, even in text fields.
  - `_execute_action` (and the MV2 aliases) sends `extensions.actionShortcut`, and the shared toolbar opens the popup
    or side panel. Named commands fire `chrome.commands.onCommand`, and global commands keep Chromium's listener.
  - In private windows only incognito-allowed extensions are registered.
  - Chromium 156 has no `_execute_side_panel`; it is an ordinary named command.
- **Tabs and windows extensions open.** A tab Chrome inserts by itself (`chrome.tabs.create`, an action's
  `onClicked`, a URL handed to the running instance that the shell didn't take, see Links from other apps) has no
  opener page to report it, so the host does.
  - Each window notes tabs inserted outside Ardia's own operations (`unclaimed_` in `ac_linux_host.cc`). It also notes
    tabs already in the window when it attaches, unless they're blank or look restored by Chromium (more than one
    history entry, or an entry marked restored). In a window Chrome made, an `about:blank` tab counts too, so a
    later `chrome.tabs.update` lands in a tab the sidebar shows; Chrome's New Tab page is left to Ardia's own first
    tab, which adopts it.
  - A tab a page already reported, or one bound in any window, is left alone. A blank URL gets 20 tries, 25 ms apart,
    to resolve.
  - The shell asks for its window's waiting tabs once it listens (`ArdiaTabs.unclaimedTabs`) and gets later ones as
    `ArdiaTabs`/`unclaimed` events. A new renderer has to ask again, and gets again any tab an earlier renderer was
    told about but never bound. After a shell crash that can add a second sidebar entry for a background tab the
    crashed shell had saved, which is preferred over a tab nobody can see.
  - `apps/desktop/src/unclaimedTabs.ts` opens each one in its own window, selected only if the extension asked for
    `active` and the tab is still Chrome's active tab.
  - A window Chrome makes (`chrome.windows.create`) is marked `chromeMade` in its bootstrap and lists its tabs in
    `adoptTabs`. `initialHostSession` seeds the window with them instead of a blank tab, and the window is saved like
    any other instead of waiting for an opener to save it.
- **Windows as extensions see them (GPUI app).** The GPUI app gives every tab its own hidden `Browser`, so without
  help `chrome.windows` and `chrome.tabs` would show one window per tab. `chromium-extension-app-windows.patch`
  adds a registry (`ardia_app_windows`) that `ac_linux_extension_windows.cc` turns on at start.
  - Extensions see one window per Ardia window and engine profile. Its tabs are listed in sidebar order, pinned
    first, and the active tab is the one on screen.
  - The app sends each changed window's tabs, focus and state as `window.op` `extensionWindow` and calls
    `extensionWindowClosing` before a whole window closes. The registry turns the differences into Chrome's tab and
    window events in Firefox's order.
  - `tabs.move`, `windows.create`, `windows.update` (`focused`, `state`) and `windows.remove` come back to the app
    as request events. Each call answers once a snapshot lists its id in `done`, except `windows.remove`, which is
    never listed there and answers once its window leaves the registry. A request the app refuses fails with the
    app's `extensionRequestFailed` message; one that gets no answer fails after 3 s.
  - Bounds requests are refused. `tabs.update({active: true})` doesn't yet switch the app's tab.
  - A host without the `ArdiaShell.extensionWindows` capability gets no new traffic. Protocol: `spec/engine/api.md`.
- **Install prompts.** These are never auto-accepted. They show in the window of the tab that asked and end with that
  tab. Nothing installs without Add Extension. Popups size between 25×25 and 800×600, within the window.
- **Native messaging hosts.** Ardia looks for `<name>.json` in this order:
  1. `<Ardia data dir>/NativeMessagingHosts` (by default `~/.config/ardia/NativeMessagingHosts`);
  2. `~/.config/google-chrome/NativeMessagingHosts` (Helium's base patch; honours `CHROME_CONFIG_HOME`);
  3. `~/.config/chromium/NativeMessagingHosts` for direct Chromium launches;
  4. `/etc/chromium/native-messaging-hosts`;
  5. `/etc/opt/chrome/native-messaging-hosts`.

  At GPUI launch, Ardia syncs usable manifests from `~/.config/chromium/NativeMessagingHosts` into its own
  user-data directory and watches both browser source directories for changes. The source honors absolute
  `CHROME_CONFIG_HOME` and `XDG_CONFIG_HOME` overrides, in that order. Ardia keeps
  manually installed manifests and lets the Chrome user directory win over the Chromium user directory.
  A temporarily unreadable source manifest keeps its previously synced copy.
  Chromium handles system manifests directly and applies its native messaging policies.

  Hosts installed for Chrome or Chromium, such as Bitwarden and KeePassXC, are found without changes, because Web
  Store installs keep their Chrome ids for `allowed_origins`. Two exceptions:
  - 1Password talks only to browsers it knows, so add Ardia's binary, `ardia`, to `/etc/1password/custom_allowed_browsers`;
  - Flatpak and Snap installs write manifests inside their sandbox, where Ardia doesn't look.

### Live folders

- **Native requests.** GitHub, Bitbucket, Notion, Confluence and Google Drive are reached from the browser process
  (`ac_linux_live.cc`, `ac_linux_live_service.cc`), never by renderer `fetch`. The shell keeps `connect-src 'none'`.
  - The Linux UI swaps the shared `state/live/sources.ts` and `net.ts` for `apps/desktop/src/liveSources.ts` and
    `liveNet.ts`. These ask for fixed operations through `ArdiaLive.request`, `connect`, `cancel` and `disconnect`.
  - Native code builds every URL and adds the credential.
  - A GitHub GraphQL query must be read-only.
- **Transport limits.**
  - HTTPS only, no redirects, no cookies, no cache.
  - 20 s per request and 8 MB per reply.
  - 8 requests in flight and 256 queued.
  - Confluence sites must be `https://`.
- **Tokens.** Connect verifies a token with the provider before storing it. Tokens are kept in the Secret Service as
  "Ardia Live Folder Token" items (schema `dev.ardia.linux.LiveToken`, account = source).
  - Background test instances with an explicit `--user-data-dir` use a 0600 file instead.
  - Tokens are cached natively, wiped when freed and never returned to a renderer.
  - Google Drive tokens are renewed natively, and concurrent renewals share one request.
  - A locked keyring answers `ERR_LIVE_KEYRING_LOCKED` and never deletes a stored token.
- **Ordering.** A per-source generation counter keeps a late renewal from bringing back a disconnected token. A
  cancelled connect restores the previous token.
- **Private windows** get `ERR_PRIVATE_SERVICE`.
- **Rate limits.** GitHub's secondary rate limit and Drive's documented usage-limit 403s read as rate limited, not
  signed out. The shared macOS mapping still reads them as signed out.

### Passwords, cards and system authentication

- **Storage.** Ardia stores no secret of its own. Passwords live in Chromium's `Login Data` and card numbers in
  `Web Data`, both encrypted by OSCrypt.
  - The key comes from the Secret Service, KWallet or the secret portal (`--password-store`).
  - `ArdiaPasswords.status` and `ArdiaAutofill.status` report which key encrypts new data. They read the
    ciphertext's provider tag (`v10` built-in, `v11` keyring, `v12` portal) and flag Chromium's silent fallback to the
    obfuscating v10 key (`protectionFallback`).
  - An unreadable store answers `ERR_PASSWORDS_UNAVAILABLE` or `ERR_AUTOFILL_UNAVAILABLE`, never an empty list.
- **Reauthentication.** `ardia::Reauth` (`ac_reauth_linux.cc`) asks polkit for `dev.ardia.linux.reauthenticate`. The
  browser's own bus name is the subject, with interaction allowed and a 120 s timeout.
  - The policy is `auth_self` for active sessions and `no` for inactive and remote ones.
  - Only `is_authorized && !is_challenge` grants. Everything else is `denied`, `cancelled`, `expired` or
    `unavailable`.
  - Off-the-record profiles and background instances are `unavailable` without asking.
  - There is no test grant.
  - Unlock, reveal and edit share Chrome's five-minute grant. Export and card numbers prompt every time.
  - A newer request cancels the older one, its login-password dialog included.
  - A pending request holds a `ScopedProfileKeepAlive` until it's answered. In the GPUI app the profile's last Chromium
    window can be uBlock Origin's hidden page, which closes 10 s after its last use, and Chromium then unloads the profile
    and every request on it (#13236). The origin is `kChromeViewsDelegate`: `kBrowserWindow` would clear the hold a profile
    without a window has, so the profile would unload as soon as it answered.
  - `ProbeReauth()` reports why authentication is unavailable without prompting: `notPermitted`, `policyMissing`,
    `noPolkit` or `background`.
  - Showing, copying or saving the sync recovery phrase asks through the same reauth, login-password fallback included:
    the app calls `ac_sync_owner_confirm` (`ac_sync_owner.cc`) for the last active profile, with no grant window
    of its own (the app keeps a 60 s one). A profile the engine has unloaded is loaded again first
    (`with_service_profile`). Only an engine without that service makes the app ask polkit itself.
- **Login password when polkit can't ask.** Where `dev.ardia.linux.reauthenticate` isn't installed (an AppImage, an
  extracted tarball) or polkit isn't running, reauth asks for the login password instead (from #1998): a native
  window-modal dialog over the profile's last active window (`ac_linux_password_prompt.cc`) whose password goes to
  the system's `unix_chkpwd` on stdin, never on a command line and never through a renderer
  (`ac_linux_password_check.cc`). Under the GPUI app the dialog is its own top-level window instead: the profile's
  Chromium browser windows are parked page hosts there, never the window the user sees.
  - The helper must be a root-owned executable no one else can write, in root-owned folders no one else can write,
    at `/usr/sbin`, `/sbin`, `/usr/bin` or NixOS's `/run/wrappers/bin`; without one, reauth stays unavailable.
  - As in PAM, the helper reads one NUL-terminated password from an anonymous pipe. Fedora's SELinux policy
    lets the helper read the inherited pipe but can deny access to a Unix socket, making even a correct password
    fail. Ardia writes the bounded password and closes the writer before starting the helper.
  - The helper runs with an empty environment and is killed after 15 s.
  - The password field isn't a Views `Textfield` (its model, edit history and `RenderText` keep copies that are freed
    without being overwritten). `PasswordField` (`ac_linux_password_field.cc`) keeps the typed text and any IME
    composition in `SecretText` (`ac_linux_secret_text.cc`): a fixed-size buffer in its own mapped page, left out of
    core dumps and forks, locked against swap where allowed, edited in place and zeroed before it's unmapped. It draws
    bullets from a character count, has no undo, refuses paste and copy, gives the IME no surrounding text and
    exposes no value to accessibility. On Confirm the text is encoded straight into another such page, which the
    helper's stdin write reads from; submit, cancel, closing the window, a superseding request and teardown all zero
    it. What it can't cover: each keystroke's own event, the IME's commit buffer for that keystroke, and the kernel's
    pipe buffer.
  - Text an input method commits or composes passes through Chromium's IME layer first.
    `chromium-linux-ime-password-copies.patch` zeroes that layer's copies before their memory is freed or reused: the
    text-input-v3 event strings, the Wayland and GTK contexts' conversions, and `InputMethodAuraLinux`'s composition
    and pending commit. Those conversions write into a buffer sized for the worst case up front, so none is grown or
    shrunk, which would free a partial copy (`base::UTF8ToUTF16` shrinks its result for non-ASCII text). On Wayland,
    `SurroundingTextTracker` sees a password client's text only as a same-length mask, which keeps delete-surrounding
    offsets right. Outside Chromium, libwayland's message buffers, the compositor and the input method itself still
    hold their own copies.
  - `scripts/linux/reauth-check.mjs` drives this dialog in CI's tarball and AppImage under the GPUI app
    ([linux-ci.md](linux-ci.md) › Reauth check). No check scans the browser's memory for copies of a typed password:
    `password-heap-check.mjs` drove the engine-hosted shell and was retired with it in #6112.
  - `PromptTurn` and `PendingPrompts` (`ac_linux_password_turn.h`) decide what each event does, and
    `password_turn_test.cc` walks every order of them. A wrong password only ever asks again. Cancel and closing the dialog
    are `cancelled`; a missing helper, one that fails or passes its deadline, or a dialog that can't open is `unavailable`.
    A reply for an earlier attempt or request is ignored.
  - Wrong passwords back off 2 s, 5 s, 30 s, then 60 s. The grant window and supersession are polkit's.
  - `ProbeReauth` reports such a system as available (`loginPassword`), and `reauth.requested` says which method ran.
- **Secret routes.**
  - Secrets travel only on typed calls (`ArdiaPasswords.reveal|save|update|export|unlock`,
    `ArdiaAutofill.cardNumber|saveCard`), as hex buffers sized exactly and wiped after use.
  - Generic `engine.call` refuses those names with `ERR_SECRET_ROUTE`. Generic payloads are rebuilt from allowlisted
    fields.
  - The engine's reveal and card-number replies are serialized into a pre-reserved buffer and cleansed (Linux only).
  - Export writes Chromium's CSV and sets mode 0600. A file the export created is deleted if the export fails.
  - The credential sources contain no logging, and a test enforces that.
- **What can't be wiped.** V8 strings in the UI renderer, and Chromium's own IPC and `base::Value` copies.
- **Private windows.** Credentials resolve their profile in one function, `ResolveCredentialProfile()`. A private
  window's renderer, or any off-the-record profile, gets `ERR_PROFILE_PRIVATE` for every credential call.

### Sync

- **Format.** Folder sync uses the macOS format byte for byte, so a Linux and a Mac install can share a Syncthing,
  Dropbox or NAS folder. The format is the shared Rust core (`packages/core-rs`, BoringSSL inside the engine), called
  through `ac_linux_sync_keys`; `ac_linux_sync_vault` keeps the files.
  - Linux splits a typed phrase into words as it always has (ASCII letters, a separator list), turns any word that
    can't be a list word into `x`, and hands the core those 24 words, so the core checks words, prefixes and the
    checksum and its unknown-word index points at the word the user typed.
  - The host tests (`tests/test_sync.py`, `tests/test_live.py`) build the core with cargo (RustCrypto) and link it;
    without cargo they skip, and in CI (`CI` set) they fail.
  - Failed opens travel back with the call that hit them: `ArdiaSync.read` adds `openFailures` (counts by reason)
    when a file in it didn't open, and a failed `openLocal` answers `{ openFailure: <reason> }`. `hostSync.ts` strips
    both before the shared engine sees the result (it gets the listing, or `null`) and counts them under the consent
    token taken when that call began, into `syncFileCounts.ts`, which the hourly usage counts drain. No count lives in
    the engine, so nothing from before opting in can be claimed later.
  - Every window asks `ArdiaSync.core` once at start, so whichever window leads telemetry sends `sync_core: "rust"`
    on `sync_toggled` even when another window holds sync. Toggles that arrive while that answer is pending, on and
    off alike, wait for it in order (`whenSyncCore`, `telemetry/syncToggles.ts`) and are sent under the consent token
    taken at each toggle, so they are dropped if sharing ended meanwhile; an engine without the call answers `native`.
  - HKDF-SHA256 key derivation.
  - `NNS1` files with AES-256-GCM and 1 KiB padding.
  - A 24-word BIP-39 phrase.
- **Writes.** Files are staged `O_EXCL|O_NOFOLLOW` at 0600, fsynced, then published with
  `renameat2(RENAME_NOREPLACE)`. Everything below the chosen folder is opened with `openat`.
- **Folder.** Linux has no cloud drive to default to, so Settings › General › Sync › Turn On… asks where the folder goes
  (`PLATFORM_FEATURES.defaultCloudDrive` is false): the chooser opens in the home folder, and the folder picked gets an
  `Ardia Sync` folder inside it unless it is already named that or already holds sync data
  (`state/sync/folderMove.ts` `syncFolderAt`). A picked folder that holds sync data goes to Enter Recovery Phrase
  instead of starting a second chain. The engine still reports `$HOME/Ardia Sync`, or `--ardia-sync-folder`, as
  `defaultPath`, which the chooser starts beside and nothing creates. Once a folder is chosen, Turn On uses it.
- **Moving.** While Sync is on, Settings › General › Sync › Sync Folder › Move… (also Advanced… › Move Sync Folder…) moves it
  (`PLATFORM_FEATURES.movesSyncFolder`). The sync window holds its cycles, then: a folder inside the current folder or
  holding it, or one with another phrase's data, is refused; so is a folder that can't be written; a folder that
  already holds this phrase's chain and every file of the old one is only pointed at; otherwise the files of this
  chain the new folder lacks are read and written into it through the native calls (into its existing chain, if it has
  one), the new folder is checked to hold every file of the old one, and only then does sync use it. A read of the new
  folder that fails is a failed move. The scopes copied are the ones known here plus every profile the old folder's
  own app scope names (`listedProfileScopes`), so a profile another device added since the last cycle moves too. A
  failed copy removes the files it wrote and keeps the new chain, empty: deleting a chain is recursive, so it could
  take a file another device wrote there after any check. A later move into that folder completes the chain instead of
  pointing at it, since it lacks the old folder's files. The cleanup is best effort: if a removal fails, part of the
  copy can stay in the new folder, which Sync doesn't use. Files still downloading into the current folder refuse the
  move whenever that folder can be read, before the new folder is compared, since the move can't tell yet whether the
  new folder holds them. Turning Sync off or Sync Now during a move waits for the move, then runs. The old folder
  stays as it was, because other devices may still sync through it. When the old folder is gone, a folder holding this
  chain with files in it is pointed at and an empty one refused. Pointing at the folder after moving it by hand in a
  file manager is that re-point, so Sync going offline after such a move is fixed from here too.
- **Key.** The sync key is a Secret Service item, "Ardia Sync Key" (schema `dev.ardia.linux.SyncKey`). Showing,
  copying or saving the recovery words asks polkit, then allows 60 s.
- **One authority.** Only one browser renderer syncs: it holds a Web Lock plus a native lease that expires 30 s after
  its last renewal. The other windows mirror its state. Utility and private windows are never the authority.
- **Passwords** sync sealed through a native path. Logins Linux can't hold are kept in `sync-held-logins.nns`.

### Import

- **Sources.** Chromium-family profiles under `$XDG_CONFIG_HOME`: Chrome, Chromium, Brave, Edge, Vivaldi, Opera and
  Helium, plus Flatpak and Snap variants. Also Firefox (native, Flatpak, Snap), LibreWolf and Zen (native and
  Flatpak). Firefox 147 and Zen follow the XDG layout: a new install lives in `$XDG_CONFIG_HOME/mozilla/firefox` or
  `$XDG_CONFIG_HOME/zen`, and an older one stays in `~/.mozilla/firefox` or `~/.zen`. Import reads the older folder
  when it holds a `profiles.ini`, which an install from before the change keeps using, and otherwise the XDG one; the Flatpaks have the
  same pair under `~/.var/app/<app id>/` (`.mozilla/firefox` or `.zen`, then `config/…`).
- **Kinds.** Bookmarks, history, passwords, cookies, addresses, cards, open tabs and favicons. Zen also brings its
  sidebar, as on the Mac and Windows (`ac_linux_import_zen.cc`): its spaces, Essentials, pinned tabs and folders, and
  each space's open tabs. It reads `zen-sessions.jsonlz4`, then `zen-sessions-backup/clean.jsonlz4`, then the dated
  backups newest first, then the Firefox session store, with `places.sqlite`'s `zen_workspaces` as the fallback for an
  older Zen. `importData` passes the chosen spaces as `spaceIds` (at most 256 ids of up to 256 bytes each). Tab icons
  come from the session's PNGs first, then from `favicons.sqlite`.
- **Copies.** Databases are copied `O_NOFOLLOW` into a private temporary folder. Copies older than an hour are swept.
  Source files are never written.
- **Passwords never reach the renderer.**
  - It sees only a token and a count. The token is 128 bits, bound to its window and single-use within 10 minutes.
  - Any reply that carries a password is refused.
  - Writes go through Chromium's `PasswordImporter`, and a conflict keeps the stored password.
- **Chromium keys.**
  - `v10` uses Chromium's built-in key.
  - `v11` is read from the Secret Service or KWallet. The keyring probe never unlocks it, and the consented read may
    raise the keyring's own unlock prompt.
  - `v12` (secret portal) data can't be read.
- **Firefox.** `key4.db` with or without a primary password, and `logins.json`/`logins.db`.
- **Files.** A file import uses only a path the native chooser returned to the same window, once.
- **Refreshing open windows.** Imported bookmarks and history reach open windows without a relaunch.

### The `ardia` command

It works as on the Mac ([cli.md](../../spec/cli.md), [automation.md](../../spec/automation.md)); what differs:

- **Version.** `systemInfo.appVersion` is the content of `lib/ardia/VERSION` when it is one well-formed line (a digit
  first, then digits, letters, `.`, `-` or `+`, at most 64 characters), else Chromium's version as before. `hello`, the
  release-notes bookkeeping and the CLI upgrade check all read it. The first launch with a `VERSION` file counts as an
  update, but Linux sets no release-notes page or `isolatedInstance: false`, so no tab opens; only a postcard shows,
  and only when the shared notes have that exact version. A dev build without the file keeps reporting Chromium's
  version.
- **Token server.** `ac_cli_control.cc` and the token policy are shared code now, unchanged. `ArdiaControl.json` is
  `<user data dir>/ArdiaControl.json` (0600). `engine.cliControlStatus`, `engine.setCliControl` and
  `engine.setCliActiveTab` are typed host calls (`CliControlCall` in `ac_linux_host.cc`), and the `cliControl` topic is
  sent to every window as `engine.cliControl`. Each window's renderer reports its own shown page. The tab
  `/ardia/active` names is kept by the last window that resolved a tab of its own (never an incognito one), and a null
  from another window doesn't clear it. `--remote-debugging-port` makes the status `external` and the server never
  starts. Tests reach the token path with `--remote-debugging-pipe`, which leaves it alone.
- **Control socket** (`ac_linux_automation.cc`, `ac_linux_control_core.cc`). It is a port of `ControlSocket.swift`,
  `ControlConnection.swift` and `ControlOutput.swift` with the same limits, framing, dropped-event marking, generation
  and ticket semantics. It listens on `<user data dir>/ArdiaControl.sock`, beside `ArdiaControl.json`, with
  `ArdiaControl.sock.lock` next to it; the CLI's data root on Linux is that folder (`--data-dir`, `$ARDIA_DATA_DIR`,
  else `${XDG_CONFIG_HOME:-~/.config}/ardia`). The peer is checked with `SO_PEERCRED`, and a path over 107 bytes is
  refused with a logged line and an error status. The umask is never touched: the socket is bound in a fresh 0700
  staging folder in the data folder, made 0600 and checked there, then renamed into place while the lock is held.
  I/O runs on a thread-pool sequence; routing and events run on the UI thread.
  Every regular browser window starts automation (not Settings or private windows); the socket is one per process and
  the windows that started it are its participants:
  - a connection's requests go to the window that was focused most recently when its first line arrived;
  - `run` goes to the window it names, or else to the most recently focused one, so the command runs in that window's
    renderer as a shortcut would;
  - replies are taken only from a window that was given that request, and written tickets go back to the window that
    issued them;
  - a window whose renderer goes away (closing or reloading) closes the connections it was serving, and lines already
    queued from them are dropped rather than handed to another window; the last one leaving stops the socket, and
    turning `cliControl` off stops it at once;
  - a start that a stop overtook joins the socket if another window has started it again since, and otherwise
    settles `off` ("The control socket was stopped while it started."), never with a stale generation.
- **Installer** (`ac_linux_cli.cc`, a port of `CliInstaller.swift`). `ArdiaCli.installedVersion` is the basename of the
  `current` link in `${ARDIA_CLI_HOME:-${XDG_DATA_HOME:-$HOME/.local/share}/ardia/cli}`. The bootstrap carries it
  (`nativeModules.ArdiaCli`) so the shared code can read it synchronously, and `apps/desktop/src/hostCli.ts` keeps it
  current from installs and the `onInstalledVersion` event.
  - `ArdiaCli.install` runs `/bin/sh lib/ardia/cli/ardia-cli-install.sh --version <VERSION> [--sha256 <digest>]` from
    the temp folder with stdin on `/dev/null`. It gets the browser's environment minus every `ARDIA_*` variable, plus
    `ARDIA_CLI_HOME` and `ARDIA_CLI_BIN_DIR` when set and `ARDIA_CLI_URL`: the browser's own value if it has one,
    else `file://` of the bundled tarball when it exists.
  - stdout lines stream as `onInstallLine` to every window waiting on the run. Calls made while a run is going join it.
    The installer runs in its own process group. After 300 s the group gets SIGTERM, then SIGKILL 5 s later, and the
    result is the failure "The installer didn't finish in 300 s, so it was stopped." Output is drained for at most
    10 s after the shell exits (or after the kill), so a leftover child holding the pipes can't stall it. The bridge
    gives `ArdiaCli.install` 330 s (`bootstrap.js`). The result is parsed as on the Mac (`ok`,
    `appVersion`, `binPath`, `version`, `rcFile`, `error`, `lines`, `status`, `installedVersion`), and a version that
    doesn't match `^[0-9]+\.[0-9]+\.[0-9]+(-[a-z]+\.[0-9]+)?$` is refused.
  - The launcher is `bin/ardia` and the CLI links `~/.local/bin/ardia`. Where `~/.local/bin` comes after the
    launcher's folder on `PATH` (Omarchy appends it), `ardia` finds the launcher, so the launcher hands a first
    argument that is a command word (ASCII lowercase letters, digits and `-`, not a file in the current folder) to
    `${ARDIA_CLI_HOME:-$XDG_DATA_HOME/ardia/cli}/current/bin/ardia` when it is installed, with `~/.local/share` for an
    unset or relative `XDG_DATA_HOME`, as its installer does. It never does as root. URLs, dotted hosts, hosts with a
    port, files and switches still open in the browser; a bare word like `localhost` reaches the command, as it does
    when the command comes first on `PATH`.
  - An instance started with its own `--user-data-dir` is a test instance: it installs only with both
    `ARDIA_CLI_HOME` and `ARDIA_CLI_BIN_DIR` set, and reports no installed version without `ARDIA_CLI_HOME`.
- **Config files** ([config.md](../../spec/config.md)). `config.json` and `themes/` live in `<user data dir>/config`
  (`~/.config/ardia/config` by default), not beside Chromium's files; the CLI resolves the same folder, so
  `ardia config set|unset|edit` and `ardia theme new|use` reach a running Ardia. `ArdiaConfig.readFile`, `watch` and
  `writeSchemas` are native (`ac_linux_config_core.cc` for the files and the inotify watcher, `ac_linux_config.cc`
  for the threads and the windows), with the Mac's limits; the schemas go to `<user data dir>/config-schema/` and into
  the config folder when it exists. `apps/desktop/src/hostConfig.ts` keeps each window's reads so the shared code can
  read synchronously, and refreshes them on the host's `onFilesChanged` before it raises `onChange`. An engine that
  doesn't advertise the three methods keeps the old answers (no folder, nothing watched).
- **UI.** `apps/desktop` turns the Settings rows on from the host's capabilities (`cliControl` needs the three engine
  calls and the four `ArdiaAutomation` methods; `cliInstall` needs both `ArdiaCli` methods), so an older engine still
  hides them. `startCliControl` runs in every window, Settings included, so the pill and the Settings note follow the
  server. The shared UI has no onboarding step for the command; it is offered in Settings › Advanced.
- **Userscripts** (`ac_linux_user_scripts.cc`, with the Chromium-free store in `ac_linux_user_scripts_store.cc`, a
  port of `UserScripts.swift`). `ArdiaUserScripts.watch`, `read`, `readStatus` and `writeStatus` are host methods on
  `<user data dir>/Scripts`, where the CLI writes and the engine's scripts policy (`ac_scripts_policy.cc`) looks.
  - `read` takes a shared `flock` on `Scripts/.lock` (200 tries 50 ms apart, else `busy`) and answers the Mac's
    states with the same generations and error strings: `empty`, `absent`, `pending`, `invalid` or `ready`, the path
    as `realpath(<user data dir>)/Scripts/extension`, and the change token. The manifest is checked as on the Mac
    (only content scripts, at most 1 MiB, every `js`/`css` file a plain relative file with no link on the way).
  - Symlinks are refused rather than followed: `Scripts`, `extension`, `generation`, `manifest.json` and
    `status.json` are opened with `O_NOFOLLOW` and everything below works from folder descriptors. A linked
    `Scripts` or `extension` reads `invalid`; `writeStatus` refuses a linked `Scripts`.
  - `writeStatus` writes `status.json` through a temp file and `renameat` (at most 1 MiB); `readStatus` answers null
    for a missing, linked, oversized or non-UTF-8 file.
  - `watch` uses a non-recursive `FilePathWatcher` on `Scripts` (direct children, as the Mac's folder source), lets
    changes settle for 100 ms and sends `ArdiaUserScripts`/`onChange` only when `generation` or the `extension`
    folder's inode and mode changed. A failed watch is re-armed after 1 s. Only the windows that asked to watch get
    the event, and a window whose renderer goes away stops watching; the last one stops the watcher.
  - All file work runs on one thread-pool sequence. Only regular browser windows may call these methods (not
    Settings or private windows).
  - The UI turns userscripts on when the host advertises all four methods (`userScripts` in `hostCapabilities.ts`).
    One regular window at a time runs the shared `startUserScripts`, chosen by the `ardia-user-scripts` web lock
    (`hostUserScripts.ts`); when it closes, the next window takes the lock and applies the folder again.

### Telemetry

- **Opt-in, as on the Mac.** Sharing is off until the person turns it on: onboarding's last step asks, the new tab
  page asks once if onboarding didn't, and Settings › Privacy & Security has the toggle. With sharing off nothing is
  posted except the daily anonymous "opened today" count, which the Mac sends too (and a test instance skips).
  Native crash reports come from Chromium's own crash handler (Crash reports, below); with an engine that doesn't
  list its dumps `ArdiaApp.crashReports` answers an empty list, and "crash reports" there means page-process exits
  and JavaScript errors. The group has no crash-report control of its own to hide.
- **Crash reports.** The GPUI app writes its dumps to `<profile>/Ardia Crash Reports`: `ardia-launch` always sets `BREAKPAD_DUMP_LOCATION` to it, over any inherited value, and the app (`crates/ardia-telemetry/src/native_crash/dump_folder.rs`) reads that folder only when both agree. The launcher picks that profile by the app's own rule (`app_crash_folder`, checked against the app in `crates/ardia-app/src/hosted_desktop/linux.rs`), not by the engine's `--user-data-dir`; a headless or web UI launch, or one that names two data folders, writes to `Crash Reports`, which the app never reads. The binary started without the launcher writes to the shared default folder below, also never read, unless it inherits a `BREAKPAD_DUMP_LOCATION`. The calls, folders and `.ts` files below served the retired web UI. `chrome_crashpad_handler` runs beside every Ardia process and writes a minidump for each crash of
  the browser, page, GPU and helper processes into `~/.config/ardia/Crash Reports` (`pending/<uuid>.dmp`), or `<user
  data dir>/Crash Reports` for an instance started with `--user-data-dir` (`ardia-launch` sets
  `BREAKPAD_DUMP_LOCATION`, which Chromium reads before it starts the handler, so a test instance never leaves its
  dumps for the everyday profile to report). An unbranded build never has consent to upload, so the dumps stay on the
  computer. At launch the telemetry owner asks for the dumps written since its cursor (`ArdiaApp.crashReports`,
  `hostCrashReports.ts`). The engine advertises `crash.dumps` to regular browser windows and serves two calls from
  Chromium's crashpad database (`chrome::DIR_CRASH_DUMPS`, `ac_linux_crash_dumps.cc`) on the thread pool:
  `ArdiaCrash.list(since)` answers the pending and completed reports written after `since` as `{id, time}` (the dump's
  modification time in milliseconds), the newest 32; `ArdiaCrash.read(id)` answers one dump as base64, or null when
  it's gone or over 8 MiB. Settings and private windows are refused. The shell reads up to the newest 16, parses each
  one (`minidump.ts`) and keeps the newest five of the browser and five of the other processes, as the Mac does. A
  report carries the process kind (from Chromium's `ptype` annotation), the signal and its code (`SIGSEGV`,
  `SEGV_MAPERR`), the engine version (Ardia's own version for a browser crash, from the `ardia-ver` annotation the
  engine sets at startup from `VERSION`), the process's uptime, the build IDs of the files beside the browser binary, and the
  crashing thread's frames as file plus offset: a frame-pointer walk from the signal's registers (Linux builds keep
  frame pointers), and when libc reused the frame pointer, from the first frame record on the stack. A dump written
  without a crash (`DumpWithoutCrashing`) is skipped. Nothing else from the dump leaves the shell: it holds stack
  memory, which can hold page content. The shared client sends it under the same consent as the Mac (sharing on only);
  the browser binary is stripped, so its frames are offsets, named later against the engine's symbols by build ID.
- **One owner for the choice.** A window that isn't the telemetry owner (Settings, a second browser window) doesn't
  write `telemetry.json`. Turning sharing on or off, dismissing the new-tab question, starting or stopping a report's
  14-day watch and making the first anonymous ID are `choice` requests the owner runs (`telemetryChoice.ts`,
  `handleTelemetryOp`); the owner saves, announces, and every window re-reads the document. The asking window shows a
  sharing answer at once and falls back to the saved state if no owner answers within 10 s.
- **Sending.** The shell can't fetch, so the shared client posts through `ArdiaTelemetry.post` (`ac_linux_telemetry.cc`):
  native sends the OTLP body to the fixed `https://ardia.dev/otel/v1/logs` with the app's ingest key, over the system
  network context with no cookies, and answers the HTTP status (0 for a network error). JS keeps its queue, batching and
  backoff. Events carry `$os: Linux` and `os.type: linux`; the `ardia` command reports the same on Linux.
- **One owner.** Every window runs its own copy of the UI, so one browser window holds the `ardia.linux.telemetry` lock
  and runs the client (queue, flush, hourly usage, the daily ping) (`telemetryLeader.ts`). The others, utility windows
  included, forward `capture` and log calls to it over a `BroadcastChannel`. The owner acknowledges each one, and a
  window keeps what nobody acknowledged and sends it again when a new owner announces itself, so nothing is lost while
  ownership moves. Anything that changes the telemetry state (resetting the anonymous ID, ending or reopening the
  session) is a request the owner runs, answered once per request id. When the owner closes, the next window in line
  takes the lock, re-reads the telemetry documents and resumes the same session; the `telemetry` launch step tells it
  this is a takeover, not a new launch, and a session that was already ended stays ended.
- **The 7-day local copy.** `ArdiaTelemetryLocal` is TypeScript on Linux (`hostTelemetryLocal.ts`). The lines live in
  the shell's IndexedDB (`ardia.telemetry-local`, one store of `{day, text}` chunks), which every window of the instance
  shares because every shell runs in the app profile. Only the telemetry owner records, each write, prune and clear is
  one transaction, and a private window never writes. A prune applies the Mac's rules (7 days, 8 MB, oldest first,
  down to nine tenths) and folds each day into one record. View My Data saves `Ardia data <day>.jsonl` as an ordinary
  download of a blob from the shell, so it lands in the Downloads folder (or wherever downloads are set to go, with
  Chromium's ` (1)` suffix for a second file), shows in the downloads list and can be shown in the file manager.
  Before it reads, the exporting window asks the owner to flush its buffer (`ardia.linux.telemetry-local` channel).
  The `ardia` command's own lines aren't in the export. Watch `telemetry_local_store` (`write_failures`, `bytes`,
  `lines_dropped`) and `local_copy_exported` (`ok`) from Linux.
- **Session end.** When a close ends the session (quitting or the last browser window), the closing window asks the
  owner to record `app_session_ended` and save its queue before the close is acknowledged (2 s at most); an owner
  closing alone just saves its queue. If that close is then cancelled, the session reopens, but only if no later close
  ended it again. A session killed without a close (logout, SIGKILL) shows up as unclean on the next launch.
- **Test instances.** The bootstrap's `isolatedInstance` is true under `--user-data-dir` or `ARDIA_DATA_DIR`; such
  instances send with `$environment: test` and skip the daily ping, as on macOS.

### Default browser, launch at login and links to other apps

`ac_linux_desktop_core.cc` holds the logic, with no Chromium in it, and `ac_linux_system.cc` the threads, the
`xdg-settings` process and the replies. The file and process work runs on one thread-pool sequence, never on the UI
thread. The reply shapes are the Mac's (`packages/shell/ios/SystemModule.swift`, `AppModule.swift`).

- **This copy of Ardia.** The launcher is `<prefix>/bin/ardia`, found from the running `ardia`
  (`<prefix>/lib/ardia/ardia`). A desktop entry counts only when its `Exec` program resolves to that launcher or to
  `ardia` itself (symlinks followed; a bare name is looked up in `PATH`).
- **The installed entry.** The first `ardia.desktop` in the `applications` folders, in XDG order, the one
  `scripts/linux/package.py` writes and `install.sh` installs with an absolute `Exec`. It must be `Type=Application`,
  not `Hidden`, start this copy and list `x-scheme-handler/http` and `x-scheme-handler/https` in `MimeType`. At most
  64 KiB is read.
- **`ArdiaSystem.isDefaultBrowser`** answers a boolean: what `xdg-settings check default-web-browser ardia.desktop`
  says (5 s at most). It answers false, without running anything, when there is no usable installed entry (an
  extracted folder, an install under a prefix outside `XDG_DATA_DIRS`, an entry that starts another copy) or no
  `xdg-settings` in `PATH`, and false when the tool fails, times out or says anything but `yes`.
- **`ArdiaSystem.setAsDefaultBrowser`** runs `xdg-settings set default-web-browser ardia.desktop` (15 s at most), then
  the check again, and answers the check, as the Mac answers its probe. The same refusals answer false, and the reason
  is logged.
- **Desktops `xdg-settings` has no backend for** (`XDG_CURRENT_DESKTOP` names none of `kXdgSettingsDesktops` and no
  `GNOME*`: Hyprland, Sway, niri and other window managers). `xdg-settings` uses its generic backend there, which
  writes `mimeapps.list` but reads back through `xdg-mime`, and `xdg-mime` reads `<desktop>-mimeapps.list` first.
  Omarchy routes links through `omarchy-browser.desktop` in `hyprland-mimeapps.list`, so the plain call failed and
  left the handlers half switched (#6933). Both calls therefore run as `env -u BROWSER -u XDG_CURRENT_DESKTOP
  xdg-settings ...`, as Omarchy's own `omarchy-default-browser` does; the backend `xdg-settings` picks is unchanged,
  since it already fell back to its own probes for these names. A `yes` then also needs `xdg-mime query default` for
  `http` and `https`, in the real environment, to name `ardia.desktop` or a router in `kLinkRouters`; for a router,
  its resolver (`omarchy-cmd-default-browser`) must name `ardia.desktop` too, since Omarchy's router also follows
  entries listed after it. Anything else answers false. Each of these calls has the 5 s bound, so a check takes up to
  20 s and a set up to 35 s. Without `env` or `xdg-mime` in `PATH` the engine runs the plain call. The GPUI app's
  onboarding (`crates/ardia-app/src/system_setup/linux.rs`) clears the variables itself, waits up to 10 s per call, and
  answers false when `xdg-mime` can't be run; `test_desktop_core.py` keeps the two desktop and router lists equal.
- **`ArdiaSystem.launchAtLoginStatus`** answers `enabled`, `notRegistered` or `notFound` (never the Mac's
  `requiresApproval`). `notFound` means this copy has no launcher to start (a raw build tree) or there is no home
  folder. `enabled` means `<autostart>/ardia.desktop` is an application entry that starts this copy and is neither
  `Hidden=true` nor `X-GNOME-Autostart-enabled=false`.
- **`ArdiaSystem.setLaunchAtLogin(enabled)`** writes that entry (`Exec` is the launcher, quoted by the Desktop Entry
  rules) to a temporary file in the autostart folder, syncs it and renames it into place, so a link at that name is
  replaced, never written through. Missing folders are created with mode 0700. Turning it off removes the entry. A
  failure rejects with `ERR_LOGIN_ITEM`. It works from an extracted folder too, which needs no installed entry.
- **`ArdiaApp.openExternalURL(url)`** answers a boolean. A valid URL of at most 32 KiB goes to
  `platform_util::OpenExternal` (the portal, else `xdg-email` for `mailto:` and `xdg-open`), and the answer is true
  once it is handed over; Linux can't tell whether an app opened. The Mac takes any scheme; Linux also refuses the
  schemes that run or read local content (`file`, `javascript`, `data`, `blob`, `about`, `view-source`, `chrome` and
  its relatives, `devtools`, `filesystem`, and Chromium's own external-protocol blocklist).
- **Background instances** run no tool, write no entry and open no app: the default browser calls answer false,
  `setLaunchAtLogin` resolves without changing anything and `openExternalURL` answers false. The login status is still
  read.

### Links from other apps

A link another app opens (`xdg-open`, a mail client, `ardia <url>` in a terminal) reaches the shell as the Mac's
`ArdiaShell`/`onOpenURLs` event, `{urls}`, so Open links from other apps in Little Ardia, link rules and Put links from
other apps first apply. The Mac's `source` and `pointer` are left out: Linux can't tell which app sent a link, and the
Mac leaves `source` out too when it doesn't know.

- **The hook.** `chromium-linux-open-urls.patch` asks `ardia::TakeLinuxLaunchUrls` (`ac_linux_launch_urls.cc`) in the
  two places Chromium turns command-line arguments into tabs: `StartupBrowserCreator::Start` (the launch that starts
  Ardia) and `ProcessCommandLineWithProfile` (a second launch, handed to the running process through the process
  singleton). The URLs are the ones Chromium itself would open (`StartupTabProviderImpl::GetCommandLineTabs`).
- **Wayland activation for external links.** Chromium forwards `XDG_ACTIVATION_TOKEN` or the fallback
  `DESKTOP_STARTUP_ID` on its singleton command line. Keep the token with that launch through the inbox and
  `openUrls` event. The fallback socket captures it before Chromium consumes the environment and carries it in
  the request envelope so older builds can still read the same URL parameters. Only the first link receives
  the token. Use the routed window’s surface for activation. A token minted by the unfocused browser may
  convey no permission to switch workspaces. Background launches request no activation.
- **What the shell takes** (`ShellTakesLaunch` in `ac_linux_open_urls.cc`, no Chromium in it): 1 to 64 valid `http`,
  `https` or `file` URLs of at most 32 KiB each. Anything else stays with Chromium, which opens it as before and the
  window adopts the tab (`unclaimedTabs.ts`): another scheme, a launch with `--app`, `--app-id`, `--kiosk`, `--guest`, `--headless`, `--no-startup-window`, `--silent-launch`, `--profile-directory` or
  `--profile-email`, a background instance (`ARDIA_BACKGROUND`), and a running Ardia with no regular browser window
  (only private or utility windows).
- **At launch.** The URLs are taken off the command line Chromium starts from (`LinuxLaunchWithoutUrls` keeps the
  program and every switch), so Ardia starts as it does without a link and restores its windows, then gets the links,
  as on the Mac.
- **`--incognito` and `--new-window` (GPUI app).** The app library adds `--no-startup-window`, so Chromium opens no
  window of its own for either switch. At launch the app reads them from its launch arguments (`take_launch` in
  `crates/ardia-app/src/launch_open.rs`): a cold `--incognito` launch shows only an Ardia private window
  holding all the launch's links, which never reach a regular window or Little Ardia. The session loads, saves and syncs
  as usual, but its regular windows are held (`crates/ardia-app/src/held_windows.rs`): no native window, no page and no
  auto clean-up until something asks for a regular window. `--new-window` with links
  opens them all in a new window after `tab.opening` decides its first link, as for a link from another app. A second
  launch with either switch reaches a running Ardia through Chromium's singleton. `ShellWindowFor`
  (`ac_linux_open_urls.cc`) turns it into a window request with `private` set for `--incognito` and the launch's links
  (the same 1 to 64 links the shell takes), and the app opens that window the same way. Windows passes the switches on
  in its `relaunch` event (`private`, `newWindow`).
- **Delivery.** Links wait natively (at most 256) until a regular browser window says it listens
  (`ArdiaShell.listenForOpenURLs`, which `openUrls.ts` sends once the shared listener is registered). They go as one
  event to the listening window that was active most recently; private and utility windows are never chosen and
  don't get the capability. A renderer that reloads has to say it listens again.
- **Capability.** `ArdiaShell.onOpenURLs` and `ArdiaShell.listenForOpenURLs`, in regular browser windows only.
- **Unchanged.** The `ardia` command opens pages over its control connection, never by launching the browser, and a
  second launch without a URL still opens a window.

### A second launch beside a running Ardia

When the engine hosts the GPUI app, a second launch for the same data folder never becomes a second browser. A launch
normally reaches the running browser through Chromium's process singleton, which hands over its command line as stock:
links, a new window, `--incognito`, `chrome://` pages and the rest. That singleton only recognises a running owner
named `chrome` (`IsChromeProcess`), though, so when its socket doesn't answer (cold launches racing the first one's
`listen()`, or `/tmp/.org.chromium.Chromium.*` cleaned away during a long session) it unlinks a live `ardia`'s
`SingletonLock`, and the launch would open Local State and the profile beside the running browser. This is a
prerequisite for naming the Linux executable `ardia`.

- **The profile lock** (`ClaimLocks` and `ClaimProfile`, called by `ClaimArdiaEngine` in
  `ac_linux_hand_off_launch.cc`, with the rules in `ac_linux_hand_off.cc`, no Chromium and no `/proc` in it).
  `chromium-linux-launch-config.patch` calls it in `PostEarlyInitialization` before the process singleton, in every
  mode: the app library, `--headless`, `--ardia-shell=webui`, and launches whose `--data-dir` differs but whose
  `--user-data-dir` is the same. It tries `flock(LOCK_EX | LOCK_NB)` on `<user data dir>/ardia-profile.lock` (made
  `0600` with the folders `0700` if missing; opened `O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK` and refused unless it is a
  regular file with one name that belongs to this user). Taken, it writes its pid and keeps the descriptor for the
  life of the process, so the kernel lets go at exit; held, it keeps the descriptor without the lock. Unlike
  `SingletonLock`, nothing unlinks it, so a running Ardia still owns its profile after a hand-off released the
  singleton's links. A link, a FIFO, a second name or another user's file stops the launch. On a file system without
  `flock` (`ENOLCK`, `EOPNOTSUPP` or `ENOSYS`), a `--headless` or `--ardia-shell=webui` launch goes on without a
  profile lock, as stock Chromium would, while an app-library launch is refused, as the app's own `instance::claim`
  would refuse it; any other `flock` error refuses every mode.
- **The engine lock** (`ClaimEngine`, app-library mode only), taken after the profile lock so that two cold launches
  can't each end up holding one of them (the singleton is a third lock, which the next bullet keeps in step). Only when
  the profile lock is this launch's does it try `flock(LOCK_EX | LOCK_NB)` on `<data dir>/ardia-engine.lock`, made and
  opened under the same rules. The owner check is the engine's own: the app's `ardia.lock` (`instance::claim`) is
  checked to be a regular file with one name, but not for its owner. Taken, it writes its pid and keeps the descriptor
  for the life of the process, and this launch is the engine for the folder. With the profile lock held elsewhere, or
  the engine lock held by another engine, the launch keeps the descriptor without the lock and goes on to the singleton,
  which hands it to the running browser as stock. The GPUI app later claims `ardia.lock`, a different file, in the same
  process, so `instance::claim` is unaffected. Only `InitializeLinuxLaunchConfig` arms it, with the data folder the app
  will use (`--data-dir`, `ARDIA_DATA_DIR`, else `${XDG_DATA_HOME:-~/.local/share}/ardia-gpui`) and the arguments as
  launched, before it adds its own switches.
- **The starting holder** (`AwaitStartingHolder`, in every mode). A launch that finds the profile lock held must not
  make Chromium's singleton ahead of the launch that holds it: that launch, still on its way to the singleton, would
  connect to this one's socket and wait 20 seconds for an answer that never comes, while this one waits on a control
  socket the other can't open yet, and a link would be lost. So when the profile lock is held and `SingletonLock` names
  no live process, `ClaimArdiaEngine` waits, retrying every 50 ms, until `SingletonLock` names a live browser here
  (`LiveSingletonOwner`: an `ardia`, a `chrome` or this launch's own executable, never a child process, so a stale link
  whose pid now belongs to another program keeps the wait; a healthy `chrome`, which the guard leaves to Chromium, ends
  it too, and for a misjudged one the guard below then waits for its socket), the lock comes free, or the time runs out:
  at most 3 seconds and never past the holder's tenth second of life. The holder is matched and aged from the lock file
  alone (`ProfileLockHolder`), since a holder in another pid namespace, as a Flatpak launch beside a native one or
  beside another Flatpak sandbox, has no `/proc` entry here: `SingletonLock` naming the pid the holder wrote into the
  lock file ends the wait whatever this launch can resolve, as long as the link is no older than that write (a stale
  link from an earlier run that reused the pid, common for the low pids in a sandbox, doesn't count, even when this
  launch sees a browser at that pid). So once a launch holds both the singleton and the profile lock, it rewrites its
  claim and then touches its own link (`RestampOwnSingletonLock`): a clock stepped back between the claim and the link
  would otherwise leave its live link older than its claim, and a launch that takes the profile lock only after the
  singleton, in the restart grace, linked `SingletonLock` before writing its claim. The holder's age is the time since
  that write (`LockFileAge`, by `CLOCK_REALTIME`; a write time in the future keeps the full wait). A settled holder
  (an Ardia restarting, or one that lost its singleton links) gets no wait, so those paths are unchanged.
- **The profile guard** (`GuardProfile`, advisory, in every mode). Right after the locks, `ClaimArdiaEngine` reads
  `<user data dir>/SingletonLock` as Chromium's `ParseLockPath` does (`host-pid`, split at the last `-`), and when that
  names no such owner, the `ardia-profile-owner` record described below. When it names this host and a live process
  other than this one or its descendants (the parent chain read from `/proc/<pid>/stat`, at most 16 steps, so a zygote
  of this launch reusing a stale lock's pid counts as stale) whose executable Chromium's `IsChromeProcess` would take
  for a stranger (not named `chrome`, as `/proc/<pid>/exe` reads, ` (deleted)` included, and named `ardia`, `chrome` or
  like this executable once that suffix is gone) and whose `/proc/<pid>/cmdline` (at most 64 KiB) carries no `--type=`
  switch before any `--` (a renderer, zygote or utility child that reused a stale lock's pid is no browser), the launch
  gives `<user data dir>/SingletonSocket` up to 3 seconds to take a connection, cut short so it never waits past the
  owner's tenth second of life (its start time from `/proc/<pid>/stat` against `CLOCK_BOOTTIME`; Chromium listens right
  after it links `SingletonLock`, so an older owner without a socket has lost it and is not waited on, and later
  launches beside it pay no wait), retrying every 100 ms and stopping early when the lock no longer names such a
  process, so Chromium reaches that Ardia as stock instead of taking its links. It keeps what it read last (`SeenOwner`:
  that pid and the raw `SingletonLock` target) for after the singleton. An owner past its tenth second still gets one
  connection attempt, and the guard reports whether the socket answered (`OwnerSocket`). It refuses only a launch that
  holds no profile lock because the file system has no `flock` (a `--headless` or `--ardia-shell=webui` launch; an app
  launch needs the lock), and only when the socket stayed silent beside such an owner (`RefuseBesideSilentOwner`,
  `PROFILE_IN_USE` with the line below naming that pid): Chromium would take that Ardia's singleton and unlink its
  `SingletonLock`, and no lock of this launch's would stop it, so refusing first keeps that evidence in place for every
  later launch. It connects where Chromium does: `SingletonSocket` is a symbolic link to Chromium's socket under `/tmp`,
  so when it points at an absolute path the guard connects to that target (read with `readlink` again on every attempt,
  `SocketBehind`, so a link Chromium makes during the wait is found), which keeps a long profile path within a socket
  address; a socket it still can't address is retried like any other miss while the owner's age leaves wait time and
  then counts as silent, so a launch without `flock` stays refused beside a live owner whatever its path. Every other
  launch goes on, and the locks decide after the singleton. Its probe connection makes the running browser log an
  invalid singleton message, which is harmless. `/proc`, `gethostname` and `readlink` of the owner's executable stay in
  `ac_linux_hand_off_launch.cc`. A known edge: a first Ardia that creates `SingletonLock` between a second launch's
  guard read and its singleton leaves that launch the 3-second grace below, during which the first Ardia's own
  beside-check may refuse it. Another: the test is by name, so a stale `SingletonLock` whose pid now belongs to any
  other live process named `ardia` that isn't a Chromium child (another profile's Ardia, say) reads as a live owner, and
  a launch with both locks free is refused until that process exits, where stock Chromium would kill it. When the owner
  changes during the wait, the wait is worked out again from the new owner's age, never past the first 3 seconds.
- **After the singleton** (`HandOffAfterSingleton`, called right after it, so only by a launch that took it). Every
  launch that holds the profile lock and, in app-library mode, the engine lock goes on. When either is held, it tries
  them again in the same order, the engine lock only once the profile lock is its own, and unless the guard saw a live
  singleton owner that is still starting it keeps trying for the restart grace below, keeping each one that comes free:
  it becomes the browser only once it holds both. A launch whose profile lock is still held and that isn't an app launch
  beside the engine holding its own data folder (a `--headless` or `--ardia-shell=webui` launch, or another `--data-dir`
  on the same profile) releases the singleton once and exits `PROFILE_IN_USE` with `Ardia hand-off: Another Ardia (pid
  N) is using the profile in <folder>, so this launch won't open that profile beside it. Quit it first, or give this
  launch a profile folder of its own.`; it never opens the profile. When the guard saw no owner that is still starting
  (a relaunch from Restart to Update or `chrome://restart` while the old process is still exiting: it has cleaned up its
  singleton but not yet closed its descriptors), the launch keeps the singleton for a grace of up to 3 seconds, retrying
  the locks every 50 ms. A connection `ArdiaControl.sock` accepts proves nothing, since a quitting Ardia's backlog still
  completes connects, so only a reply counts. A launch whose links the shell all takes sends them as its first request (the
  peer checked as below), one `open_url` for a single link or one `open_urls` batch for more, with the grace's end as
  the deadline: any reply line ends the grace, and after the release that reply is read as the batch's answer, so no
  link goes twice. A hang-up or a failed write keeps
  it retrying the locks for the rest of the grace without reconnecting: let go, the launch becomes the browser and the
  first link opens as stock; still held at the end, it refuses with that reason and never resends the link. A reply
  still pending at the grace's end is read on the same connection after the release. A launch that asks for a window of
  its own (no links, a window switch, or a link the shell doesn't take) or carries a refused switch keeps retrying the
  locks for the whole grace even when the socket answers. Let go within the
  grace, the launch takes the locks and goes on as the browser with its singleton. Otherwise the singleton was taken
  from a running Ardia, so the launch releases it (`ChromeProcessSingleton::Cleanup`, passed in from the patch) before
  it waits on anything else or refuses, then hands off over the control socket. When the guard saw a live owner in
  `SingletonLock` that is still starting (younger than its tenth second, or of unknown age), there is no grace: the
  singleton was stolen, and that Ardia's app refuses to start while `SingletonLock` names another live Ardia. An owner
  past its tenth second has passed that check, and one already gone (Chromium kills a browser that never acknowledged
  the launch, and the dying process still holds its locks for a moment) gets the grace, so the launch becomes the
  browser once those locks go, as stock Chromium would. An owner known only from the `ardia-profile-owner` record below
  keeps the grace (with the earlier Ardia's `ardia.lock` too): that record outlives `SingletonLock`, so the owner may be
  the Ardia this launch is restarting, and once the grace sees it go, the launch checks that it is gone and becomes the
  browser. Such an owner lets go of `ardia.lock` when its host stops, before the process exits, so an app launch that
  finds `ardia.lock` already free keeps checking that owner every 50 ms for the rest of the 3-second grace (counted from
  the singleton) before it refuses; an owner `SingletonLock` named that is still starting is refused at once. Both new
  locks go only when the old process ends, so a Restart to Update comes back only when the old process exits within that
  grace; one that outlives it leaves the relaunch refused with `quit before it took this launch. Open Ardia again.` The
  patch never calls `Cleanup` again: upstream's `Cleanup` unlinks whatever lock and socket are at those paths, which may
  by then be another launch's.
- **An Ardia from before both locks** (a browser from before the rename, still running as `/usr/lib/ardia/chrome
  (deleted)`, say) holds neither lock, so once its `SingletonSocket` is gone nothing above stops a `--headless` or
  `--ardia-shell=webui` launch, or one with another `--data-dir`, from taking the free locks and the stolen singleton
  and opening the profile beside it. So after the singleton, in every mode, a launch whose guard saw an owner checks
  that pid again (`MisjudgedProcess`, the guard's own test), even when it holds no profile lock because the file system
  has no `flock`. Still a live Ardia that Chromium misjudges, the launch goes on only where the paths above already lead
  elsewhere: an engine lock held by another engine hands off, and an app launch for its own data folder whose earlier
  Ardia holds `ardia.lock` hands off to it. Otherwise it releases the singleton once and exits `PROFILE_IN_USE` with the
  line above, naming that pid. Once the locks are settled and this launch holds them, it drops an owner it saw before
  the singleton that has gone since (one that exited during the grace no longer refuses any launch mode), and it also
  reads the owner again (`OwnerCheck::current`: `SingletonLock`, then the record below), so a launch that saw no owner
  before the singleton, or one that has gone, still finds an Ardia recorded meanwhile. Every release of a singleton
  taken from such an owner while this launch holds the profile lock (so the owner holds no lock and is that Ardia from
  before the locks, never a newer launch passing through), or has none because the file system has no `flock` (where the
  record is all that protects the profile; such a launch only gets here when the guard's connection was answered and the
  socket vanished before Chromium's), first records it in `<user data dir>/ardia-profile-owner` (`RememberOwner`: a
  symbolic link to the `SingletonLock` target plus `:` and the owner's start time from `/proc/<pid>/stat`, made under a
  name of its own and renamed into place) and only then releases, so no launch sees neither `SingletonLock` nor the
  record, and the next launch finds the same evidence after `Cleanup` unlinked the `SingletonLock`. `RememberOwner`
  reports whether the record landed, and only when it did not (no start time, or something else at the record's path)
  does the release put `SingletonLock` back after `Cleanup` (`PutBackSingletonLock`, a `symlink` that never replaces a
  lock another launch made meanwhile). That is a last resort: a launch that connected to this launch's singleton socket
  before `Cleanup` and lost the connection when this launch exited runs Chromium's `KillProcessByLockPath`, which sends
  `SIGKILL` to whatever pid `SingletonLock` names without asking what it is, and a killed Ardia beats a second browser
  on its profile. When no `SingletonLock` is left at all, that call reads a `pid` that upstream never initialises
  (`ParseProcessSingletonLock` returns early); Ardia's engine builds with `is_official_build=true` and
  `dcheck_always_on=false`, so Chromium's `init_stack_vars_zero` makes it 0 and nothing is killed, and
  `test_hand_off.py` fails if those arguments change. A known gap: while the running Ardia has lost its singleton links,
  each launch makes a singleton of its own for a moment, so launches started within milliseconds of each other can
  connect to one that then releases and exits; each of them runs `KillProcessByLockPath`, and one that reads the
  `SingletonLock` another just made kills that launch, whose link is lost without a message. The planned
  `IsChromeProcess` patch also covers this (kill only a pid that stayed the one this launch connected to). The guard
  reads that record only when `SingletonLock` names no owner, and only while its start time matches, so a reused pid
  never matches it. An owner gone by then leaves nothing to record, and the launch goes on. A launch that settles both
  locks in its favour while neither `SingletonLock` nor the record names a live owner removes a record left behind
  (`ForgetOwner`, through `OwnerCheck::forget`), so a dead owner's record never outlives the next browser; only a launch
  holding the profile lock does, so no other launch is writing one. The check and the record reach the core as functions
  (`OwnerCheck`), so it stays free of Chromium and `/proc`.
- **The hand-off.** The launch's URLs (Chromium's own reading of its arguments: `GetArgs`, each made a URL as
  `StartupTabProviderImpl` does, a relative file through `url_formatter::FixupRelativeFile`, without the value of a
  separate `--data-dir`) go to `<data dir>/ArdiaControl.sock` in one request, at most 64 (`PlanLaunch` decides which). Links the shell
  all takes from another app (`ShellTakesUrl`: `http`, `https` or `file`, at most 32 KiB) go as one `open_urls` batch,
  or `open_url` for a single link, so "Put links from other apps first" keeps their order as the singleton's
  `OpenUrls` does; a running Ardia from before the batch, which answers `unknown_method` or, to a launch-only peer,
  refuses with `This connection can only open links.` before it runs anything, gets them one `open_url` at a time, as does a batch longer than the socket's 1 MiB line. A launch with no links, with `--new-window`,
  `--incognito` or `--app=<url>`, or with a link the shell doesn't take from other apps (`chrome://`, `mailto:`, `?
  search text`) sends one `open_window` request (`private` for `--incognito`, its `--app` link and other links as
  `urls`), which opens a new window as the singleton would, its links resolved like typed input and then held to the
  same allowlist as links from other apps (`admit_incoming_url`, so `data:`, `view-source:` and most engine pages are
  refused), each tab placed after the last so the window keeps their order wherever new tabs go. A window opens the links it
  admits and answers how many (`links`), so a launch with an `https` link and a `mailto:` one still opens the `https`
  one and reports the other as refused; it opens nothing only when it admits none. A running Ardia
  from before `open_window` answers either way above, and the launch falls back to the old answer: a bare launch reports it
  as running, one with a window switch is refused for it, and one with links the shell doesn't take still hands over
  the ones it does, one `open_url` at a time, and reports the rest. An argument Chromium couldn't read as a URL never
  makes a launch ask for a window: with nothing else to send it is refused, beside links it is reported as not
  opened, and in a window launch it counts against the links the window opened. The socket must
  belong to this user and, when its peer's pid is visible here, be served by the pid the engine lock names (a peer
  in another pid namespace shows no pid, so only its user is checked). A launch with a switch Chromium must honour itself and no window can stand in for
  (`SwitchKeepsChromiumOpening` minus `--new-window`, `--incognito` and `--app`: `--guest`, `--profile-directory` and the rest,
  `--no-startup-window` included when it is in the launch's own arguments: passed by whoever started it, or copied from
  the old process's command line by a Chromium restart, which is then refused for that switch only once the old process
  outlived the grace), read from `/proc/self/cmdline` before the engine adds its own switches and as Chromium's
  `CommandLine` reads it (each argument trimmed of ASCII whitespace, `--` ending the switches), sends nothing and is
  refused without waiting on the control socket. It still goes through the restart grace, so a relaunch carrying
  `--profile-directory` or `--incognito` comes back as the browser when the exiting Ardia lets go of its locks within
  it. A launch without links tries the lock once more before it asks for a window, and if the Ardia quit in the
  meantime it says so and to open Ardia again.
- **Who the running Ardia lets in.** It admits a launch-only peer (`open_url`, `open_urls`, `open_window` and
  `open_queued` only, without program control) whose executable is its own, or is `ardia` or `chrome` in the folder its own executable was
  installed in (`launched_from_own_install`), even after a package update deleted its own binary and `/proc/self/exe`
  ends in ` (deleted)`, and across the rename from `chrome` to `ardia`. Each AppImage launch can have a different mount or extraction directory.
  For two AppImage browser paths, the verified peer executable digest must match the running browser's
  `/proc/self/exe` digest and the peer must still be alive. This lets the second launch open links even with program
  control off. A Flatpak launch across pid namespaces has no peer token and still needs the singleton. With consent, `control_launch_only_admissions`
  counts the launch-only peers let in and `control_linux_peer_refusals` the Linux peers turned away (unidentified, or
  with program control off), so how often the fall-back runs is known.
- **Waiting.** After the release, one absolute 15-second deadline covers connecting, writing and the whole reply,
  including a first link's reply still pending from the grace. The socket is non-blocking: a socket that isn't bound
  yet or a full backlog is retried every 100 ms, a reply is read with `poll` against the same deadline, `EINTR` is
  retried, and the clock, the sleep and the poll come from a `Pacer` the tests replace. If the engine lock is let go
  while the launch waits, the running Ardia quit, and the launch, which no longer holds the singleton, stops and says
  to open Ardia again. After a request is written, a lost or invalid answer ends it, since the link may already be
  open.
- **An earlier Ardia** that predates the engine lock holds only `ardia.lock`. Chromium's singleton still reaches it
  first; only when the singleton was taken anyway and the engine lock is this launch's does `HandOffAfterSingleton` find
  that file held, with a brief `flock(LOCK_SH | LOCK_NB)` that it releases at once and that only the engine lock's
  holder takes, so no new app's claim can lose to it. It releases the singleton before it waits on anything else or
  refuses, so the running Ardia's app never sees a `SingletonLock` naming this launch, then hands off the same way,
  checking the peer against the pid in `ardia.lock`. The same grace, with the same first-link rule, applies first unless
  the guard saw a live owner that is still starting, so the relaunch that installs this engine over an earlier Ardia
  still becomes the browser. If that Ardia quits while the launch waits, the launch stops and says so.
- **The answer.** Every message starts with `Ardia hand-off: `, copied from `kHandOffSentinel` (an exported array kept
  with `__attribute__((used, retain))` and equal to `kMarker`), so the bytes are certainly in the binary's read-only
  data and packaging can check that the engine binary carries the hand-off. Every message stays one line: folders, paths
  and the running Ardia's reasons have newlines and other control characters escaped (`\n`, `\x1b`) and invalid UTF-8
  (an unpaired `\ud800` in a reply included) replaced. When every link opened, or none was asked and the Ardia still
  holds its lock, it prints that Ardia is running with the folder and exits `NORMAL_EXIT_PROCESS_NOTIFIED`, which
  `ChromeMain` reports as a normal exit. Otherwise it prints one line on stderr naming the folder and why (the socket
  belongs to another user or another process, it refused, it sent an invalid reply, it didn't answer or open in time, it
  quit, a switch needs a launch of its own, or the links were more than 64 or not ones it takes from another app) and
  exits `PROFILE_IN_USE` (21); it never opens the profile.
- **A window launch through Chromium's singleton.** The app library adds `--no-startup-window` to every launch, and the
  singleton hands that command line to the running browser, so stock Chromium would open nothing. Ardia marks the
  switch it adds with `--ardia-added-no-startup-window`. `ProcessCmdLineImpl` (`chromium-linux-open-urls.patch`) drops
  the marked switch for a launch that names a web app (`ChromiumOpensWebApp`: a nonempty `--app-id`, or an `--app` URL
  accepted by Chromium's app URL policy), unless the instance or the launch is hidden. An installed app's desktop
  entry opens the app whether Ardia is already running or starts with the launch. Chromium can replay the marked
  command line on restart to reopen the app. For web app launches, Chromium keeps an explicit
  `--no-startup-window` without the marker. Wrappers that reuse Chromium's arguments must remove
  `--ardia-added-no-startup-window` when requesting explicit suppression.

  A bare launch, or one with `--incognito` or `--new-window` and links the shell takes, forwarded to a running
  app-library instance takes a separate path. `TakeLinuxLaunchUrls` ignores `--no-startup-window` with or without the
  marker when checking for a shell window request. If `ShellWindowFor` (`ac_linux_open_urls.cc`) accepts the launch,
  the app host emits the `openWindow` bridge event with `private` and `urls` (at most 16 requests wait). A bare one
  brings back the last window the app kept when no main window is open, or opens a new one when one is; one with a
  switch opens a private or new window holding its links, the way a launch with that switch does at start. A hidden
  (`ARDIA_BACKGROUND`) instance keeps Chromium's path.
- **The last window.** Linux has no Dock to bring a windowless Ardia back from, so when the last GPUI window closes
  (browser windows and Settings or Import alike) and the session holds no window, Ardia quits through its own quit,
  keeping the closed window to reopen at the next launch. The shell checks GPUI's windows when it handles the check,
  so a window that opened in between keeps Ardia running. A download in progress keeps it running too, until the
  download ends, and a hidden instance never quits this way. macOS keeps its Dock behaviour.

### Full screen and page editing commands

- **`ArdiaShell.toggleFullScreen(windowId)`** enters or leaves full screen for a browser window the caller reaches
  (`FullscreenController::ToggleBrowserFullscreenMode`, the path the fullscreen restore uses) and answers the state it
  is going to: `true` entering, `false` leaving. A page's own full screen ends the same way. Utility windows are
  refused. The shell already hears the result as the `fullScreen` window event.
- **`tab.command` `edit`** with one argument, `undo`, `redo`, `cut`, `copy`, `paste`, `pasteAndMatchStyle` or
  `selectAll` (the Mac's `std:` selector names), runs that command in the claimed tab's focused frame
  (`content::WebContents::Undo` and the rest) and answers null. An unknown action is refused. The host advertises it
  as `tab.edit`.
- The app menu offers both when the host advertises them (see Windows, focus and input › Menu button).

### Links in pinned tabs and Little Ardia windows

Both are ports of the Mac's native code (`ArdiaWebView+Peek.mm`, `ArdiaWebView+Tab.mm`), with the rules in
`ac_linux_link_tabs.cc` and `ac_linux_link_gesture.cc` (no Chromium in either) and the same page script.

- **`webView.setPeekOtherSiteTabs {tabIds}`** (Settings › Tabs › Open a Peek window when clicking on links to other
  sites). Each window's shell sends the tabs that peek, and the host keeps that window's list (at most 4,096 ids of
  256 bytes) until its renderer goes away. A tab on the list hears `otherSites: true` in its main frame's `peekConfig`
  and `config`, when the list changes and whenever a document greets; subframes and every other tab hear `false`.
  - The page script then holds back a plain left click on a link to another site and asks with a `peek` message whose
    key is `site`. The host peeks only when the tab is still on the list, the message came from the main frame, the
    page is shown, and the last left mouse-up was over this page, at most 10 s ago, with no modifier and not used or
    pressed again since. The shell gets `openWindow` with `disposition: "peek"`, `site: true` and the click point.
  - In every other case the host answers `peekRefused` with `follow: true` and the link's own text, and the page
    follows the link as the click would have. That includes a tab that left the list, a hidden page, a shell that
    isn't attached and an `openWindow` the shell's lease refused. A tab whose page loses its shell is told
    `otherSites: false` at once, so it stops holding clicks back.
  - With the setting off, or in a tab that isn't on the list, the page script never holds a click back and nothing
    here runs. Link clicks have their own message allowance per document (64, refilled at 32 a second), so a page
    that floods the channel can't make a held click vanish.
- **`webView.setLittleArdiaOpensNewTabLinks {enabled}`** (Settings › Tabs › Links › Keep new-tab links inside a Little
  Ardia window). The setting is one for the whole app, as on the Mac. A window is a Little Ardia window when its
  shell opened it with `kind: "small"`.
  - The page script notes each link it expects to open a tab (`newTabLink`: a `target` click or a `window.open` with
    user activation). A tab keeps its last four notes for two seconds.
  - When a page in such a window opens a foreground tab, the host waits for the tab's address if it starts blank (20
    tries, 25 ms apart), then looks for the note: the tab's first or current address, or, for a tab that started
    blank, the newest note of the last second. Without a note it tries again 8 times, 25 ms apart, if the tab had a
    mouse or key press in the last 5 s. These are the Mac's numbers.
  - On a match the opened tab is closed, unless a window has taken it, as soon as Chromium has put it in a tab
    strip (Chromium reports a new tab before it adds it), and the shell gets `openWindow` with the
    noted address, `disposition: "current"`, `userGesture: true` and `linkWait: "matched"`, so the page opens in
    the Little Ardia window's own tab. Without one the tab is reported as before, with `linkWait` `skipped` or
    `timedOut`.
  - With the setting off, or in any other window, a new tab is reported at once, exactly as before.

### Link status, scroll bars, hardware details and page commits

- **Link status.** The `status` page event carries `fromBottom` beside `text`, as on the Mac: the pointer's distance
  from the page's bottom edge, in the shell's points, when the pointer is over the page
  (`ShellHostView::PointerFromPageBottom`, `ac_desktop_status_geometry.h`). The shared UI moves the bubble to the top
  when the pointer is near the bottom.
- **`ArdiaSystem.setThinScrollBars(thin)`** (`pageScrollBars` in `config.json`). Helium turns on Chromium's
  overlay scroll bars in the mode that follows the OS, which on Linux is GTK's `gtk-overlay-scrolling`.
  `chromium-linux-thin-scroll-bars.patch` adds `ui::NativeTheme::SetArdiaLinuxThinScrollBars`: Thin makes
  `NativeTheme::CalculateUseOverlayScrollbar` prefer overlay scroll bars whatever GTK says, and the change runs the
  path an OS setting change takes, so open pages switch without a reload and new ones start that way. The shell
  sends the setting at every launch.
- **`ArdiaShell.setAppearance(mode)`** (Settings › Appearance, View › Appearance). The Linux counterpart of the
  Mac's `NSApp.appearance`: Dark and Light set Chromium's app-wide
  `ui::NativeTheme::SetPreferredColorSchemeOverride`, Auto clears it so the GTK or portal color scheme applies
  (`ac_linux_appearance.h`, `ac_linux_system.cc`). Both native themes recompute and notify, so browser windows,
  their pages, the shell and Incognito pages all get `prefers-color-scheme` from it without a reload. The shell's
  `isDarkAppearance` asks the engine (`ArdiaShell.isDarkAppearance`), and while the engine applies the mode the
  shell's own `prefers-color-scheme` query is the effective appearance (`apps/desktop/src/hostAppearance.ts`).
  A profile whose Chrome `browser.theme.color_scheme2` pref is not System still wins over it for its regular pages.
- **`ArdiaApp.hardwareInfo`** answers the Mac's `{chip, gpu?, memoryGB, displays, maxScale, hardwareDecode}`
  (`ac_linux_hardware.h`): the chip from `base::SysInfo::CPUModelName`, read off the UI thread; memory from
  `AmountOfTotalPhysicalMemory`, rounded to gigabytes; the GPU's device name, else its GL renderer, from Chromium's
  GPU info, left out when unknown; the display count and the largest scale factor from `display::Screen`; and
  `av1`, `vp9`, `hevc` and `h264` from the hardware decoder profiles the GPU process reports. Names are trimmed to
  256 bytes. Telemetry's hardware fields and Copy Diagnostics get real values.
- **`tabs.reportCommits {on}`** turns on the Mac's commit stamps for one window's tabs, until its renderer goes
  away: each `navigation` event then carries `committedAt` (the time, in milliseconds, of the tab's last
  cross-document commit in the main frame, 0 before the first) and `httpStatus` when that document had a response
  status. The `ardia` command's page events (`page.error`, the held navigations) use them.

### Pointer hand-off, Escape, app activation and small windows

- **The pointer over a page.** Aura sends the shell's page a mouse-leave whenever a real pointer move lands on a
  page view (`WindowEventDispatcher` moves its mouse-moved handler and exits the old one), so hover cards, tooltips
  and CSS `:hover` in the shell end as they do when the pointer leaves a window, and `motion/pointer.ts` sees the
  `mouseout`. Two things hid that. Input sent through DevTools (`Input.dispatchMouseEvent`, which the headless
  suites use) goes straight to one renderer and never produces the leave. And new input regions arriving under a
  pointer that doesn't move left the shell hovered until the next move, for example when an overlay under the
  pointer closed. After every `shell.inputRegions` the host now checks that case (`ShellHoverIsStale`,
  `ac_linux_pointer_regions.h`: the shell's view is Aura's hovered window, no button is down and the last pointer
  position is in a pass-through rectangle) and sends Aura one synthesized move at that position, the event Aura
  itself sends after a window changes, so the shell gets its leave and the page its enter. There is no new event
  and nothing for the shell to wire.
- **Escape a page leaves unhandled.** `chromium-linux-unhandled-key.patch` hands a key a tab's page left unhandled to
  the host before the window gets it. For a key-down of Escape without Ctrl, Alt or Super, in a tab the window
  shows, the host sends that tab's page the Mac's `command` event `{command: "escape", text: ""}`
  (`ac_desktop_page_keys.h`), which closes Peek and a Little Ardia window while the page has focus. Chromium still
  gets the key afterwards (it stops a loading page). An Escape that leaves full screen or a page that handles Escape
  never gets here. Advertised as `tab.unhandledEscape`.
- **App activation.** When an Ardia window loses activation and no other Ardia window (a Settings or Import window
  included) has it 150 ms later, every window's shell gets `ArdiaShell` `onAppEvent` `{type: "resignActive"}`, as
  the Mac sends from `didResignActive` (`AppActivation`, `ac_linux_app_activation.h`). A switch between Ardia
  windows sends nothing, and neither does a window closing while another takes over. While a native dialog of
  Ardia's is open the event is held back, as the Mac holds it during a modal or a sheet. The other half is the
  `focus` window event the host already sends when a browser window becomes active, which is what the shared UI
  listens for. Advertised as `ArdiaShell.resignActive`.
- **Small windows.** `ArdiaShell.openWindow` with `kind: "small"` and no `frame` now opens at `size` (`[width,
  height]`, 900 by 640 without one), at least 420 by 300 and at most 80 % of the work area of the opener's display
  each way (as on the Mac since #2784; the minimum wins on a smaller one), centred in it where the desktop has
  global coordinates (`RequestedSmallFrame`, and the shell's `smallWindowFrame` for older engines). A window that is small has the
  Mac's minimum size, 420 by 300, through `chromium-linux-window-minimum-size.patch`
  (`BrowserView::GetMinimumSize` asks the host). The new window's bootstrap carries `windowKind` (`"small"`,
  `"browser"`, or `"settings"`/`"import"`), and, when the opener passed a `smallWindow` object in the options (up
  to 1 MiB, refused for a private window), the same object as `smallWindow`, the way `privateWindow` travels. The
  shell uses both (`hostSmallWindows.ts`, `hostWindowProfiles.ts`) and keeps the `localStorage` handoff for older
  engines. Advertised as `ArdiaShell.smallWindows`.

### Problem reports

The engine serves the part of the Mac's `ArdiaReport` that needs no recording (`ac_linux_report.cc`, rules in
`ac_desktop_report_core.cc`). It advertises `report.files` (drafts and gzip) and `report.send` (the requests), not
the method names: the shell sends a module method straight to a host that advertises it by name, and four of these
answer at once on the Mac and with a promise here, so the shell has to opt in.

- **The shell's side.** `hostReport.ts` sends the eight calls to the engine, each behind its capability
  (`appModuleFallbacks.ts` keeps the old answers without it), and `reportProblem.ts` opens the sheet. The shared code
  takes both kinds of answer through `platform/report.ts`, whose defaults are the Mac's: `removeReportFile` and
  `cancelUploads` ignore a promise's failure, `fileSize` answers -1 when the size isn't known at once (the size the
  draft recorded stands), `ensureDraftDir` awaits a promised folder, and `setReportPlatform` replaces the sheet's
  `fetch` with `ArdiaReport.post` and turns recording off, which hides the Record section (and with it the trace
  and the page choice). `ArdiaTelemetryLocal.exportForReport` gzips the last seven days of the IndexedDB copy into
  one draft folder with `gzipText`; the folder's path is kept in `localStorage` (`ardia.report.exportFolder`) and
  reused, so there is one export file at a time as on the Mac. The sheet's copy drops recordings and crash reports
  (`linuxWording.ts`).

- **Drafts.** `draftDirectory()` makes `<profile>/Ardia/Report Drafts/<uuid>` (mode 0700) and answers its path.
  Every other path a call names must lie inside one of those folders, as given and again after symbolic links are
  resolved; anything else is refused. `fileSize(path)` answers the size, or -1; `removeFile(path)` removes a file or
  a draft folder.
- **Gzip.** `gzipFile(source, destination, removeSource)` and `gzipText(text, destination)` write the same gzip
  stream as the Mac (zlib, level 6) and answer the bytes written. Text is capped at 64 MiB.
- **Sending.** The shell can't reach the network, so the JSON requests the Mac sends with `fetch` are a native call
  too: `post(url, body, headers)` for `https://ardia.dev/api/feedback` and `…/<id>/complete`, with a body of at most
  128 KiB. `upload(id, url, method, headers, path)` sends one draft file with `PUT` to
  `…/<id>/files/<name>`, where the name and its size cap are the service's (`recording.mp4` 100 MiB,
  `trace.json.gz` 50 MiB, `local-events.jsonl.gz`, `crash-<n>.ips` and `attachment-<n>.<ext>` 10 MiB), and
  reports progress as the `onReport` event `{type: "upload", id, sent, total}`. Only `X-Ardia-Key`,
  `Authorization: Bearer …` and `Content-Type` are sent. No other URL, method or header is accepted, requests carry
  no cookies and follow no redirect, and at most four run at once. Both answer the Mac's `{status, body, error}`: a
  refusal or a network failure is status 0 with the reason in `error`, and `cancelUploads()` ends every transfer
  with `error: "cancelled"`. A background instance sends nothing.
- **Not served.** Recording (`startRecording`, `stopRecording`, `cancelRecording`, `isRecording`,
  `recordingThumbnail`) and `ArdiaApp.diagnosticsSample`, and `ArdiaApp.crashReports` until the engine lists its
  dumps (Crash reports). The shell answers an empty sample, so a report's `footprint_mb` and `free_disk_gb` are null: the shell can read neither
  the app's memory footprint nor free disk space (`navigator.storage.estimate()` reports a quota, not free space).

### Ardia's notifications

`ArdiaApp.notificationPermission`, `requestNotificationPermission`, `postNotification` and `removeNotifications`
(`ac_linux_notifications.cc`, with the checks and the ledger in `ac_desktop_notifications_core.cc`) show Ardia's own
notifications, such as a meeting reminder, through Chromium's Linux notification stack
(`NotificationDisplayService`, then `org.freedesktop.Notifications`), the one sites' notifications use.

- **Permission.** Linux has no per-app notification permission, so the status is `granted` and a request answers
  true. A background instance answers `denied` and false, and shows nothing.
- **Posting.** Options are the Mac's (`id`, `title`, `body`, `subtitle`, `silent`, `dismissible`, `tabId`, `windowId`,
  `data`); the answer is the id, or null when nothing was shown. `subtitle` becomes the body's first line. The title
  is cut at 1 KiB and the body at 4 KiB, on character boundaries; `data` is at most 16 KiB. `icon` and `origin` are
  ignored. At most 64 are tracked, and the oldest is closed to make room.
- **Type.** Chromium sends its generic notification type to its own in-app popups, not to the desktop. Ardia's
  notifications use `NotificationHandler::Type::EXTENSION_REQUEST`, which has no handler on Linux, and register Ardia's
  handler for it on the app profile's display service.
- **Responses.** A click sends `ArdiaApp`/`onNotificationResponse` (`{id, action: "click", tabId, windowId, data}`),
  closes the notification and activates the window. A close is reported (`action: "close"`) only for a `dismissible`
  one the user closed. The event goes to the window that posted, or to the most recently active browser window when
  that one is gone.

### The bang list

`ArdiaShell.fetchBangList(etag)` (`ac_linux_bang_list.cc`) fetches `https://services.helium.imput.net/bangs.json`, the
Mac's URL, from the browser process and answers the Mac's `{status, etag, contentType, body, bytes}`; `body` is set
only for a 200. No cookies, no cache, an `If-None-Match` only for an ETag of at most 200 bytes without control
characters, 5 MB and 60 s at most (the bridge allows 75 s), two fetches at a time. A redirect, a network error, a
larger reply or a 200 that isn't UTF-8 rejects with `ERR_BANG_LIST`; the Mac answers a redirect's own status instead.
A background instance rejects without fetching.

### Downloads and files

- **Choosers.** File and folder choosers go through `ui::SelectFileDialog`: the XDG portal, GTK or KDE, as Chromium
  picks. Each window has one chooser; a stale one is replaced and answered as cancelled. Background instances answer
  from `<user data>/file-chooser.txt` or cancel.
- **Show in Files.** For a regular file, the GPUI app asks the desktop portal to select it with
  `OpenDirectory`. Cancellation stops the request. If the portal is unavailable or fails, the app tries
  `org.freedesktop.FileManager1.ShowItems` directly. When neither can select the file, it tries
  `gio open` and then `xdg-open` on the containing folder. Neither command receives the downloaded file.
- **Trash.** Move to Trash follows the freedesktop spec per volume (`$topdir/.Trash/$uid`, else `.Trash-$uid`). It
  opens through handles and refuses symlinks.
- **Private downloads.** These always ask where to save, as Chrome's incognito does. They reach only their own window
  and are never kept.
- **Downloads panel presses.** `DownloadsPopover.tsx` counts any press inside the panel's region as inside the panel.
  The region and the panel's root are `box-none`, so only the panel itself takes hits there. Before #2155 the check
  looked for the full-window backdrop that #1610 removed. It found the panel instead, so every press in the panel
  counted as outside, closed it and lost the click.
  - A press outside closes the panel, and no part of that press reaches what it landed on, however long it is held
    and whichever button it is (a right-click's menu included). The swallow is its own listener, so it outlives the
    dismissal that closing the panel removes. It follows that press until its click, ends when the next press
    begins, and lets go 800 ms after the release if no click comes. Before, it went with the dismissal, and the
    release and click of the closing press switched tabs or pressed Clear All.
  - Escape still closes it.
  - While a row's menu is open, presses and Escape belong to the menu (`menuShown()` in `menus.tsx`). Escape closes
    only the menu, and choosing an item leaves the panel open. The menu renders under `document.body`, outside the
    panel's region, so `OutsidePressArea` ignores presses while a menu is shown too. A press on the shell outside both
    closes only the menu and goes on to what it landed on, as Linux menus do elsewhere; the panel closes on the next
    one. That holds for every Linux popover built on `OutsidePressArea`. A click in the page closes both at once,
    since the page taking focus closes every popover.
  - Acceptance F08 presses the header, a finished row (open file), Show in Folder, a row's menu (Escape, then Open),
    View all downloads, Pause, Resume, Cancel, Keep, Discard and Clear, with real CDP input in the packaged UI. Outside
    the panel it presses a toolbar button (Go Back, Go Forward or Reload) with a left and then a right press, and the
    click after the right-click has to land, so that button really acts once. A stand-in `xdg-open`
    records what Open and Show in Folder ask for. Progress and paused-byte samples come from the engine's
    `downloads.list`; live progress is stored separately from `s.downloads`.
  - Known bug: Clear removes the rows, but the panel opens again, empty. The engine posts `downloads.changed` for
    each removed item before `downloads.removed`, and `upsertDownload` takes it for a new download.
  - With sharing on, `usage_counts.linux_downloads_panel_inside_presses` counts pointer presses classified as inside
    and allowed through the Linux dismissal handler. Watch for that count to fall toward zero relative to panel
    opens if the handler starts misclassifying those presses again.

## Upstream syncs

Newest first. Each entry names the upstream commit `linux-support` was rebased onto and what the Linux side needed.

- **2026-11-13, upstream da8ac687f** (65 commits after 0134e00dc). One conflict, in the shared Live folder code:
  upstream added `markCompletedTabs` after a refresh and `hideStack` beside `releaseShownRepos`, which the Linux commit
  had folded into `applyFetch`'s write. Both of upstream's additions stay, and releasing shown repos stays inside the
  refresh's write, so the completion ticket isn't cancelled on Linux. Upstream's `chromium-restored-frame-gate.patch`
  came and went within the range, so the series is unchanged. The engine key moved from `1078820d892b` to
  `8562381ee0dd`; engine `engine-8562381ee0dd` is published, rebuilt incrementally at `-j 8` (13 steps). The link exports
  the same 63 dynamic symbols and no `ac_*`; the package passes all 12 smoke checks. Linux changes:
  - set viewport now works only on a tab the ardia command took into an off-screen automation window
    (`engine.cliMoveOffscreen`). Linux has no such window: `IsAutomationWindow` and `InAutomationWindow` answer false,
    `engine.cliMoveOffscreen`, `cliCloseOffscreenTabs` and `cliOwnsTab` answer that the call is unavailable on Linux,
    and set viewport stays refused over the token connection (see Known gaps).
  - The shown-slot record is a plain note again: `LayoutPane` notes a tab when it attaches it to a visible pane and no
    longer holds the page back.

- **2026-11-12, upstream 0134e00dc** (89 commits after 42c6291). Upstream moved the engine to Chromium 157.0.8103.50
  on Helium 0.21.2 and kept moving during the build, so the branch was rebased three times (2ff079b, 5ec3ed3, then
  0134e00) and the new engine commits were folded into the same out dir before its link. Two conflicts:
  - `engine/patches/build/helium-pins.ini`: upstream's helium-chromium 0.21.2 and helium-macos 0.21.2.1 pins, with
    `[helium-linux]` moved to 0.21.2.1 (`c594074e`), whose `helium-chromium` submodule is exactly 0.21.2 (`e817502a`);
    helium-linux changed only its packaging metadata. `HELIUM_LINUX_TAG` in `env.sh` follows.
  - the ardia `BUILD.gn`: upstream added `ac_cli_owned_tabs.{cc,h}` to the Mac-only list; the CLI sources build on
    Linux, so they join the shared list with the rest of them.

  The engine key moved from `087c111e94fc` to `1078820d892b`; engine `engine-1078820d892b` is published. The build tree
  moved to the .50 tag with `out/` set aside and put back (01-sync, then 03-helium, which needed helium-linux's
  initialized submodule updated to the pinned commit), and the series applied strictly (97 steps, 275 paths). Upstream's
  later edit to `chromium-drag-always-ends.patch` went into the tree through `series.py materialize`, which rewrote only
  the six files that differed. The link exports the same 63 dynamic symbols as before and no `ac_*`; the package passes
  all 12 smoke checks. Linux changes:
  - `ardia browse set viewport`'s shown-slot record (`ac_host_visibility_linux.cc`): `ShellHostView::LayoutPane` notes a
    tab when it attaches its contents to a visible pane, as the Mac web view does when it is visible in a window. A tab
    whose override is being cleared keeps its page hidden until the size is restored; with the page held back that
    usually ends at upstream's 250 ms deadline. Upstream gated set viewport over the token connection again for 0.2.46,
    so this path doesn't run in practice yet.
  - `ArdiaFocus.pressesWithoutRelease` and `pressRepeated` answer 0 and null: Linux has no macOS press tracker, so the
    lost-release and repeated-press tab counts stay 0 from Linux, as does `dragsEnded.nativeRefused`.
  - Wording follows Connect Another Device's new Show Code step and the new drag-end line in What's Sent.

- **2026-11-12, still upstream 42c6291: the sidebar peek's two-tone strip** (no rebase). jreyes138 reported on #622
  that the revealed strip sometimes looked two-toned with a non-Neutral accent. The peek draws its own window backdrop,
  the opaque display-p3 gradient, over a panel filled with the flat sRGB `windowTint[0]`. On Linux every
  `WindowBackdrop` registered as a page-hole layer, so the page rect was cut out of the peek's backdrop too. Over the
  page the panel showed through, and the strip split at the toolbar's bottom edge. The hole was also measured while
  the peek slid in and never again, so it landed 100 to 160 px off and split the strip side by side by a different
  amount each reveal. Saturated accents made the two fills different hues. Decision (owner): the peek keeps the
  opaque window gradient, as on the Mac, rather than turning translucent over the page. `SidebarDock` takes its
  `WindowBackdrop` from `glassUi.tsx` under `AbovePages`, and `usePageHoleLayer` skips such layers (`shellAbove.ts`).
  UI only: the engine key stays `087c111e94fc`. Verified in a headless Sway with `grim` on a real page, before and
  after: left sidebar in dark and light with orange, green and Neutral, and a right sidebar in dark and light with
  orange. After the fix every row across the strip matches within 1 per channel. No telemetry: a paint mismatch has
  no field signal.

- **2026-11-12, still upstream 42c6291: the sidebar-edge watch** (no rebase). jreyes138 reported on #622 that with
  Auto-hide tabs on and Sidebar position set to Right, the strip could never be revealed: the engine advertised only
  `ArdiaShell.watchLeftEdge`, so the shell turned the native watcher off for a right sidebar and fell back to its DOM
  watcher, which never sees pointer samples over the native page. The left-edge watch became a sidebar-edge watch
  with a side (`ac_linux_sidebar_edge.h`, `ArdiaShell.watchSidebarEdge`, the shared `sidebarEdge` event); see Windows,
  focus and input › Sidebar-edge peek. The window controls now follow `setTrafficLightsCenter`'s `trailing` flag. The
  engine key moved from `756f755c2bf0` to `f9a19cc5aa34`. Verified with the C++ fixture on both sides, the host tests,
  and on the built engine in a headless Sway with a virtual pointer (the real Aura root path): the right strip, the
  hold column over the page and leaving the column behave as on the left, and the left side is unchanged. That harness
  can't exercise the Wayland leave-and-settle path on either side (no flick revealed the left sidebar on the previous
  engine either), so the 90 ms settle on the right is covered by the fixture only. Telemetry: `sidebar_peeks` now also
  counts right-side peeks on Linux.

- **2026-11-12, upstream 42c6291** (77 commits after 39bd206). Three conflicts: `engine/patches/series` (upstream's new
  `chromium-pref-hash-safe-storage-key-change.patch` stays shared, beside the two Mac-only Safe Storage patches; it
  touches only `services/preferences` and applies to the Linux tree unchanged), the shared source list in the ardia
  `BUILD.gn` (gains `ac_extensions_load_health.cc` and `ac_search_suggest.cc`, which build on Linux), and the Linux
  telemetry hunks in the onboarding and new-tab ask files that upstream rewrote. The engine key moved from
  `e3f26f7253b3` to `756f755c2bf0`. Linux changes:
  - `extensions.loadHealth` is routed to `ac_extensions_load_health`, so `extensions_loaded` reports from Linux.
  - Google suggestions moved to `www.google.com/complete/search?client=chrome`; the native allowlist
    (`ac_desktop_suggest_policy.h`) and the F10 fixture follow it. Linux keeps its own `ArdiaSearch.suggest` (no cookies,
    the endpoint allowlist) rather than upstream's `search.suggest`, which sends the profile's cookies to any URL. The
    Linux fetcher counts `search_suggest_ok` and `search_suggest_failed`; `search_suggest_blocked` stays 0.
  - Onboarding is three steps, and the default browser and Dock questions moved to the last one. Its probes refuse on
    Linux, which left Get Started disabled; a failed probe now leaves its row out. `LinuxHomeStep`, which replaced the
    old home step's first screen with a Linux default-browser question, is gone: that screen is now the links question.
  - Wording follows the scroll bar row to `appearanceRows.ts` and the new LookStep and What's Sent lines.
- **2026-11-11, upstream 39bd206** (78 commits after e2c7577). The rebase applied without conflicts and the engine key
  stayed `e3f26f7253b3`, so engine `engine-e3f26f7253b3` still matches. The Linux symbol set gained `pip`, which the
  tab row now draws for a tab in Picture in Picture, and `paperclip`, which Report a Problem used before. The new
  `ArdiaLocation` module answers `granted` on Linux, which has no app-wide location switch, so allowing a site's
  location never shows the macOS System Settings dialog. Upstream's Dock-reopen, hover-lost and macOS auto-PiP
  telemetry never fire on Linux; What's Sent says "the system" where those lines named macOS. The link status bubble
  stays at the bottom (see Known gaps).

## Known gaps

These were open at the time of the PR.

- **Shared calls Linux doesn't route yet:**
  - bookmarks HTML export (`bookmarks.exportHtml`). Until an engine advertises it, the shell serves the call itself
    (`hostBookmarksExport.ts`): it builds the file from `bookmarks.tree` and `favicons.get` in Chromium's own
    bookmark-file format (`bookmarksHtml.ts`) and downloads it from the shell page, so it lands in the Downloads
    folder as `Ardia Bookmarks.html`, follows Ask where to save each file, and shows in the downloads list. There is
    no Save dialog of its own, a folder's `LAST_MODIFIED` is its newest child's date (the tree carries no
    modification date), and the downloads list keeps the entry;
  - the `extensions.installFailed` event. The Mac sends it when a `.crx` dropped on the window fails to install
    (`ArdiaHostEngineDelegate.mm`); Linux has no dropped-`.crx` install to fail, so it needs that install path first;
- **Profiles.** Deleting the data of an engine profile that was loaded in this run waits for the next launch
  (Profiles and private windows › Deleting a profile's data). In a window that shows several engine profiles:
  - a page's own fullscreen in a companion's tab makes only its viewport fullscreen, not the window;
  - Chrome's own download bubble and other toolbar-anchored bubbles of a companion have no visible anchor (Ardia's
    downloads panel lists them); the downloads list a window loads at start comes from its own profile, while later
    downloads, controls and file operations reach the window from every profile it shows;
  - a window Chrome itself creates for an isolated profile (`chrome.windows.create` from that profile's extension)
    is still a plain Chrome window, as before;
  - a shell renderer may send a strip command for another window's strip, which that window's host refuses
    (`The strip is not owned by this window`); the owning window's renderer keeps its own strips in order;
  - that a companion never maps a second toplevel has been confirmed on X11 only, not on Wayland.
- **Tab drags across windows.** The sidebar and top strip keep reordering local until the pointer leaves the
  source window. On native Wayland the app then starts a drag on Chromium's shared data device. The compositor
  supplies the destination surface and local coordinates, including over a hosted page. Dropping outside Ardia
  tears the tab off. The drag offers an empty private format and leaves the clipboard alone. Wayland reports
  both an unaccepted drop and cancellation as `cancelled`. GPUI waits for pending keyboard input so an Escape
  delivered with that event cancels the drag. A compositor that consumes Escape can make it indistinguishable
  from an empty desktop drop.
- **Wayland focus.** A keyboard switch right after a window maps can be undone. A quit within about 200 ms of moving
  a fullscreen window to another output can save the old output.
- **Closing the last window during a download** shows Chromium's own download dialog, not an Ardia dialog.
- **Window menu.** It has no Arrange in Front, Keep on Top or Profiles submenu.
- **GPUI app on Linux.** The sidebar is opaque and lacks compositor blur. The About item and a full
  app menu are missing, the portal's accent color isn't followed, and Alt+1 to 9 switch profiles where Chrome
  jumps to a tab.
- **Window corner radius.** `ArdiaAppWindows.windowCornerRadius` answers a fixed 19 (`shellMethods.ts`), the Mac's
  default, so the page card keeps its 10 pt radius at the default inset. Linux doesn't measure the compositor's
  rounding.
- **Auto-hide tabs** is one setting, as upstream made it. Linux saves no `sidebarOpen` per window: `linuxSessionShape`
  reads an older session's copies to set the setting, then drops them from saved and closed windows. The launch-time
  `windows_realigned_to_auto_hide_tabs` count stays 0 on Linux, which doesn't load through `loadSession`.
- **Field timing.** `platform/fieldTiming.ts` binds the macOS-only `NativeModules.ACFieldTiming`, which is undefined
  on Linux, so `journeys.ts` threw `Cannot read properties of undefined (reading 'lastInput')` from a store update and
  Enter in a new tab's address bar did nothing (Fedora 44, wlroots). Linux replaces the module with
  `apps/desktop/src/fieldTiming.ts`, which reports no timing data (`lastInput` is `[0, 0]`, `drain` is empty), so the
  field journeys send no samples from Linux. UI only; the engine key is unchanged.
- **Settings rows without a backend are hidden**, each until the host advertises its capability
  (`unavailableSettingIds` in `hostCapabilities.ts`): Zoom pages with Ctrl-scroll
  (`webView.setCommandScrollZoom`), Keep new-tab links inside a Little Ardia window
  (`webView.setLittleArdiaOpensNewTabLinks`), Open a Peek window when clicking on links to other sites
  (`webView.setPeekOtherSiteTabs`), Scroll bars (`ArdiaSystem.setThinScrollBars`), all four advertised by the
  current host, Haptic feedback when reordering tabs (`ArdiaSystem.hapticTick`), and the two rows
  about links from other apps, Open links from other apps in Little Ardia and Put links from other apps first
  (`ArdiaShell.onOpenURLs`, which the host advertises now that it sends that event; an older engine leaves such
  links to Chromium, which opens them as tabs). The command bar's Dictate button follows `ArdiaShell.startDictation`
  the same way. With an older engine the app menu's Open Links from Other Apps entry, its row in Keyboard Shortcuts
  and the sentence about links from other apps under Open new-tab links in are left out too (`unavailableCommands`,
  `settingsForm.tsx`). Calendar › Show alerts is hidden until a host posts Ardia's own notifications
  (`ArdiaApp.postNotification`), and the commands that need WebKit or AppleScript (Open Page in WebKit, Allow
  JavaScript from Apple Events) have no menu entry or shortcut row.
- **Session migrations.** The saved Linux session carries the shared `version`. `linuxSessionShape` runs the shared
  `SESSION_MIGRATIONS` from that version on the shape the Mac saves (windows, tabs, groups and splits as lists), and a
  session without the stamp counts as version 9, the last one Linux's own shape checks cover. A migration that changes
  something is saved at launch against what was on disk. A session from a newer build is left as it is, and its stamp
  is written down to this build's on the next save; as on the Mac, downgrades aren't supported.
- **Default browser.** An Ardia that isn't installed where the desktop looks (an extracted folder, a prefix outside
  `XDG_DATA_DIRS`) still shows the default browser controls, and they answer false; the reason is only in the log.
  `xdg-settings` is the only backend: a desktop without it can't be asked or set. On a desktop it has no backend for,
  `BROWSER` is left out of the call, so apps that read `BROWSER` themselves (Python's `webbrowser`, `gh`, git) keep
  opening whatever it names. `ENLIGHTENMENT` keeps the plain call although `xdg-settings` treats it as generic, so a
  desktop list there still makes the set fail.
- **Links from other apps.** The source app is never known, so link rules that match on the app don't apply, and a
  Little Ardia window opens where the compositor puts it rather than at the pointer. Whether the window that takes
  a link comes to the front on Wayland depends on the launch's activation token reaching `ArdiaShell.focusWindow`,
  which hasn't been checked on a real desktop. Links that arrive while a window exists but its shell never listens
  (a shell that failed to load) wait until one does.
- **Not compiled yet.** The pointer hand-off, the unhandled Escape, app activation, small windows, the extension
  popup's focus and the problem report calls (the two sections above Ardia's notifications) are written against
  the Chromium 157 headers with fixture tests and have not run in a built engine.
- **Little Ardia.** With an engine older than `ArdiaShell.smallWindows` the native window has no minimum size of
  its own, and with one older than `tab.unhandledEscape` Escape closes the window only from its blank command bar
  and when nothing in the shell has focus, not while the page has focus (Peek's Escape too). Pinch
  and swipe to close have no Linux gesture.
- **Meeting notifications.** Calendar › Show alerts › Always posts only while Ardia isn't active. With an engine
  older than `ArdiaShell.resignActive` the shell is never told, and only the in-window alert appears. Any focused
  Ardia toplevel (a browser window, a PiP window, a dialog) counts as Ardia being active. Coming back
  to Ardia through a Settings or Import window sends no `focus` window event, so the shell counts Ardia as inactive
  until a browser window is active again.
- **Problem reports.** The sheet opens only with an engine that advertises `report.files` and `report.send`, and
  has no recording, trace or crash reports. The engine only accepts `https://ardia.dev/api/feedback`:
  there is no override for a local feedback server, and a background instance sends nothing, so the sheet can't be
  exercised end to end from a hidden instance yet.
- **Crash reports.** Only x86-64 dumps get frames, and frames are named only from the symbols archive the engine was
  published with (`scripts/linux/symbolize.py`). An engine older than `crash.dumps` answers no crash reports.
- **Casting.** Real Cast devices haven't been tried: the build network has none, so casting has run against the test
  sink only. Mirroring a tab or the screen to a real device is Chromium's own Cast mirroring service, unchanged.
- **Ardia's notifications.** A desktop without a notification service falls back to Chromium's own popups, as sites'
  notifications do. A click activates the window through the same Wayland activation path as above.
- **Launch at login** starts Ardia as any launch does; it doesn't start hidden. A system-wide
  `/etc/xdg/autostart/ardia.desktop`, which Ardia doesn't install, is neither read nor overridden.
- **Ctrl-scroll zoom off** (`webView.setCommandScrollZoom`) stops the zoom, and the wheel then does nothing; on the
  Mac the page scrolls instead. A site that handles Ctrl-scroll itself still gets it either way.
- **Links to other sites and new-tab links** (Links in pinned tabs and Little Ardia windows). None of it has run in
  a built engine yet. A site click the shell never answers (a shell that hangs after the host sent it `openWindow`)
  is lost, as on the Mac. A window is a Little Ardia window only once its shell has opened it as one
  (`kind: "small"` in `ArdiaShell.openWindow`); new-tab links there open as tabs until then, and in every other
  window they are reported at once, without the Mac's `fromClick`, `point` or `linkWait`, so Open new-tab links in
  Peek or Little Ardia still doesn't apply on Linux.
- **Link status bubble.** The pointer's place is the last one Chromium saw in this window. With an older engine the
  status carries no `fromBottom` and the bubble stays at the bottom.
- **Scroll bars.** `"system"` and `"thin"` look the same on a desktop whose GTK setting already prefers overlay
  scroll bars, which is GTK's default. Thin needs Chromium's `OverlayScrollbar` feature, on by default here; with it
  turned off by a flag the setting does nothing.
- **Hardware details.** The GPU name and the hardware decoders are empty until Chromium's GPU process has reported,
  and a software renderer reports none. The chip is `/proc/cpuinfo`'s `model name`, which some ARM kernels leave out.
- **Small UI bugs.**
  - A sidebar hover card stays open when a test moves the pointer from the sidebar into the page with DevTools
    input, which never tells the shell the pointer left (Pointer hand-off). A real pointer closes it.
  - A played video removed from the DOM keeps its media entry until the element is collected.
- **Not available on Linux:**
  - casting with an engine that doesn't advertise all six cast calls (`media.showCastDialog`, `startCasting`,
    `stopCasting`, `closeCastDialog`, `watchCastRoutes`, `terminateCastRoute`): Cast shows a toast;
  - translation (Bergamot isn't ported yet);
  - video upscaling;
  - installing updates with an engine older than `ArdiaUpdates.install`, or an install the helper can't update: Ardia
    checks for them and opens the release page (Updates and kill switches);
  - crash reports with an engine that doesn't advertise `crash.dumps` (see Crash reports);
  - sending problem reports from the sheet with an engine older than `report.files` and `report.send` (see Problem
    reports), where `ArdiaTelemetryLocal.exportForReport` answers null;
  - notification icons, and a notification settings page to open (`openNotificationSettings`);
  - the share sheet;
  - Handoff;
  - AppleScript;
  - alternate app icons;
  - holding incoming links at launch for a link rule, and moving a finished download out of the default folder
    (`ArdiaSystemSignals.holdsIncomingLinks`, `moveCompletedDownload`), which still answer from
    `appModuleFallbacks.ts`.
- **Packaging.**
  - There is no AUR package yet; the `PKGBUILD` builds from a local tarball.
  - An AppImage can't carry a setuid helper, so where user namespaces are restricted (Ubuntu 24.04 and later
    without Ardia's AppArmor profile) it refuses to start, like the tarball, and says to install the `.deb` or allow
    user namespaces. The `.deb` and `install.sh` set the sandbox up.
- **Sync.** One read has no total size cap (each file is capped at 64 MiB). Linux and macOS sharing a real folder has
  not been run end to end with a Mac.
- **Shared, not Linux-specific.** The Google Drive OAuth flow uses `Math.random` state, plain PKCE and a loopback
  URL that lands in tab state. This is shared with macOS and unchanged here.
- **Widevine.** It comes from the component updater as software L3 (`chromium-linux-widevine-component.patch`). The
  first DRM playback after the CDM downloads needs a restart. In the Flatpak, `ardia-launch` sets
  `ZYPAK_EXPOSE_WIDEVINE_PATH` to the Chromium profile's `WidevineCdm` folder, so zypak's zygote can load it.
- **Checks that need a person.** No automated suite covers these:
  - real provider accounts;
  - a real GNOME Online Accounts calendar;
  - desktop password managers;
  - a polkit agent's own dialog;
  - touchpad pinch.

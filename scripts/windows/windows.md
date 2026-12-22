# Ardia on Windows

Windows comes before Linux, and both share one codebase with the Mac: no fork. The Windows work lives on its
branch (PR #1116) until the owner merges it. This file is
the plan and the state of the port. The request is issue #351.

## What is shared

| Layer | Shared | Language |
| --- | --- | --- |
| UI and app logic (`apps/browser/src`, `packages/core`) | Yes | TypeScript |
| Browser logic (ArdiaCore's shared core, `engine/chromium`) | Yes | C++ |
| Chromium and the patches that apply on every OS | Yes | C++ |
| The `ac_*` C API between the UI and the core | Yes | C |
| OS calls: windows, menus, secrets, glass, shaders | No, one per OS | Mac: Swift and Objective-C. Windows: C++ |
| The Mac-specific engine patches | No, each gets a Windows version | C++ |

Logic is written once. Only code that calls the OS is written per platform.

## Status (#5416)

Windows ships the GPUI app: `make-installer.ps1` and `smoke-gpui.ps1` refuse a folder without `ArdiaApp.dll`, so no
installed build opens the WebUI shell on its own. The WebUI shell this document describes (Chromium's
`chrome.exe` as `Ardia.exe`, serving the shared desktop UI from `apps/desktop` at `chrome://ardia/`) was removed with
its packaging, installer, `windows-alpha` feed and `windows.yml`; the last tree that had them is `da91d83d26`. The
Windows engine still builds (x64 on CI's engine workflows, ARM64 on `mini`, `spec/engine/build-windows.md`) from
`scripts/windows/engine/`, and its native layer, the WebUI host included, stays until the GPUI port decides what it
keeps (#5077, Stage B1). The GPUI app still calls three functions of that layer from `tab_calls.cc`:
`ExecuteExtensionAction`, `ExtensionActionStatesOf` and `ExtensionSidePanelUrl` in `webui/webui_extensions.cc`. CI does
not run the shell's own `tests/webui_*_test.cc`; `scripts/ci/test-files-run.test.mjs` lists them, so take them off that
list when they go. `scripts/windows/engine/inputs` contains the icon and `EngineApi.h` used by the Windows build and engine key.
`ardia-sync-vectors` keeps the legacy Windows wordlist as a test fixture.

## Data from the 0.2.47 app (GPUI)

The GPUI app opens the folder the 0.2.47 app used, `%LOCALAPPDATA%\Ardia` (`cli/windows.rs` `default_data_dir`), with the engine
profile in `User Data`, so profiles, tabs and `sync.json` carry over in place. The sync key does not move by itself:
0.2.47 sealed it with DPAPI as `Sync\sync-key-<device>.dpapi` (a name of 1 to 64 letters, digits, `-` or `_`), and the
GPUI key store (`sync_engine/keys/windows.rs` `SealedKeyStore`) names the same sealed key `Sync\sync-key-x<hex of device>.dpapi`
(`os_secrets/sealed_folder.rs`). Both seal with the entropy `ardia-sync-key/v1/<device>` (plus `/test-instance` for a
scratch folder). When the new name is missing, the key store opens the 0.2.47 name, copies the key to the new name and
reads it back, and leaves the 0.2.47 file where it is. When the copy or the read-back fails, sync still gets the 0.2.47
key and the move is not counted as done. A new name that exists but can't be opened is never replaced from the
old one, and a scratch folder never opens a real instance's file. Turning sync off removes both names. A device name
shaped like a new name (`x` or `h` followed only by hex digits) is not looked up under the old name, so it can't be
mistaken for another device's file.

## Updates (GPUI)

An installed GPUI build (`unins000.exe` beside `Ardia.exe`, and an `Ardia.build.json` naming this CPU's `gpui` shell)
updates itself (`crates/ardia-app/src/windows_updates.rs`, the Windows `UpdateInstaller` adapter of the shared desktop
lifecycle in `updater/desktop/lifecycle.rs`, wired into `updater/mod.rs` as the Windows platform); a folder
build or a scratch data folder shows "Updates aren't set up for this build". It checks on the GPUI app's own cadence
(`update_cadence.rs`) and on Check Now, Update or a channel switch: it reads one signed envelope,
`windows-update-stable.feed` or `windows-update-nightly.feed`, from `releases/latest/download/`, following redirects only
over HTTPS to GitHub's release hosts (none for an `ARDIA_UPDATE_FEED` test feed). `ardia-update-core` verifies it against
the pinned key (`WINDOWS_UPDATE_PUBLIC_KEY`, the same key as `windows-update.pem`), and an offer needs both a newer
build and a newer version. A newer build for this CPU is downloaded (with automatic updates on, or when asked) into
`<data dir>\Updates\Ardia-Setup-<build>.exe` through a uniquely named staging file, capped at the signed size and kept
only when its size and SHA-256 match. Update reopens it as a single-link plain file, never through a link, read-only
with only read sharing, holds its `Updates` folder too (no delete sharing, the file its direct child by final path),
hashes it again through that handle and asks Ardia to quit; the handles stay held, so nothing can change the file or
move the folder, until that quit is committed on the channel the file was verified for, when Ardia starts it as
`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART
/relaunch=1`, before the profile writers drain. A quit that ends without quitting (the engine's `quitCancelled` too, which `main.cc` sends when a page
or download keeps Chromium from closing), any other quit or a channel switch drops it. Every packaged build ships the
engine `prebuilt.json` pins, which sends `quitCancelled`, so the installer never starts before Chromium has agreed to
quit. An installer Windows refuses to start leaves a note in the update settings, and the next launch says so in a
toast. It never starts while
Windows is ending the session (`SM_SHUTTINGDOWN`). `Ardia.iss` waits up to 30 s for Ardia to exit, stops without changing
anything when it is still running, and otherwise installs and starts it again. The automatic toggle, the channel and
the check times live in `<data dir>\update-settings.json`, written in order by a writer thread through a uniquely named
staging file and flushed when Ardia stops. Builds before this one have no updater, so they need one manual install. The installers carry no
Authenticode signature yet (#7402, #2109): they are trusted through the pinned Ed25519 key and SHA-256 only. The Release
workflow's `windows-sign` job signs the feed and `publish.sh` uploads it (the release skill, step 5e). Watch
`windows_update_checks`, `_check_failures`, `_downloads`, `_download_failures`, `_installs` and `_install_failures`.

## The engine in the app

The engine is Chromium's own browser, built for Windows with our patches (`spec/engine/build-windows.md`). The product
is one folder: Chromium's launcher as `Ardia.exe`, `chrome.dll` and the engine's files, the shared desktop UI as
`ardia-ui\` (`pnpm -C apps/desktop build:win`, served from `chrome://ardia/`), `ardia-webui-migrate.exe`,
`ardia-update-verify.exe` with the pinned `windows-update.pem`, and `Ardia.build.json`. `scripts/windows/assemble-webui.ps1`
puts an engine and that UI build together and gives the launcher Ardia's icon and name ("Packaging, installing and
upgrading the WebUI shell" below has its switches). A browser process started without `--ardia-shell` or `--headless` opens the
WebUI shell in the WebUI profile (`%LOCALAPPDATA%\Ardia WebUI\Chromium`), as `--ardia-shell=webui` does, and a child
process (`--type=` with a value) is no shell ("Selecting the shell and keeping real data out" below). The engine's
app path (named after the React Native app it first loaded), taken with `--ardia-shell=rnw` or with `ArdiaApp.dll` beside
the launcher, is the one every GPUI install uses.
The bullets below that name the React Native app describe what it did, for an upgrade from it.

- Features the engine turns off at launch (`AddLaunchSwitches` in `scripts/windows/engine/src/ardia/win/main.cc`,
  appended to any `--disable-features` the launcher passed, which a launcher's `--enable-features` can't undo):
  `CalculateNativeWinOcclusion`, and `SettingsGlowupJourneys` (engine `windows-engine-20261117-9`, #2326). The latter
  feeds Chrome's own guided tours, which Ardia never shows, and its chrome://settings handlers CHECK for a tracked
  browser view in the tab's window, which a hidden page window doesn't have. The Mac turns it off too (#2289). The
  `engine settings:` self-checks change a search engine, a site permission, the theme and browsing data through
  chrome://settings in shown, private, pop-up and hidden pages and ask the engine for the page after each. Both
  `AddLaunchSwitches` and `BeforeWebUIChromeMain` also disable `MemoryMeasurementInFreezingPolicy` (`launch_features.h`
  `kFrozenTabMemoryPoll`, #9871) by default via `AddDefaultDisabledFeatures` to stop Chromium 159's 60 s idle
  MemoryInfra global dump (matching macOS #9863 and Linux `ac_launch_switches_linux.cc`), while preserving an explicit
  `--enable-features=MemoryMeasurementInFreezingPolicy` override.
- Features the engine turns on at launch, in both the GPUI host's `AddLaunchSwitches` and the WebUI shell's
  `BeforeWebUIChromeMain`: `WebContentsDiscard` (GPUI host only) and V8's concurrent Sparkplug with high-priority
  Sparkplug, Maglev and marking threads (`launch_features.h` `kV8HighPriorityThreads`, #9679), the same four the Mac
  (`crates/ardia-engine/src/launch.rs`, #9356) and Linux (`ac_launch_switches_linux.cc`, #9680) turn on for
  Speedometer 3.1. Each is merged into the launcher's `--enable-features` by name (a `<Trial` or `:param` form the
  launcher passed stays, and a relaunch never repeats one); a launcher's `--disable-features` still wins.
  `tests/launch_features.test.mjs` keeps the three platforms' lists in step. Windows compiles no page script, so the
  stale `page_script.js` Linux carried until #9680 has no Windows twin.
- A browser-theme change (chrome://settings › Appearance › Reset to default, a theme installed or removed) leaves a
  hosted page window's frame alone (`chromium-win-hosted-theme-change.patch`, engine `windows-engine-20261117-9`,
  #2332). Chromium regenerates the frame on Windows for every theme change, which asks the window for a DWM frame
  transition; a hosted window's frame is custom drawn, so that ended in a failed CHECK that closed the app.
- The Visual C++ runtime ships inside the folder. React Native's DLLs import the app-container CRT (`vcruntime140_app.dll`,
  `msvcp140_app.dll` and the other `*_app.dll`), whose exports forward to the desktop `VCRUNTIME140.dll`, `MSVCP140.dll`
  and friends. A clean Windows 11 has none of those, and the per-user installer can't run `vc_redist`, so
  `assemble-webui.ps1` (`vc-runtime.ps1`) reads every PE file's imports, delay-loads and forwarded exports and copies each
  redist DLL they reach from the build machine's Visual Studio (`VC\Redist\MSVC\<version>\<cpu>`, the version from
  `Microsoft.VCRedistVersion.default.txt`, found with vswhere; `-VcRedist <folder>` overrides it), for the launcher's
  CPU (all nine on x64, eight on ARM64, which has no `vcruntime140_1`). A forwarder whose target the redist lacks is left
  out when nothing loads it, and fails the assembly when something does. Without this the app fails with "Class not registered" on a machine without the VC++ redist, and GitHub's
  runners have it, so only `dependency-check.ps1` below catches it in CI (#2036).

- `//ardia/win` (`scripts/windows/engine/src/ardia/win`, copied into the tree by `series_win.py`) is the engine's side.
  It starts Chromium with no window of its own, turns the launch variables into switches as the Mac's launcher does
  (`ARDIA_DATA_DIR` keeps Chromium's data in `<dir>\Chromium`; `ARDIA_REMOTE_DEBUGGING_PORT`, `ARDIA_TEST` and
  `ARDIA_TRACE` only count in a test instance, see Test instances; a remote debugging switch or an Ardia test switch on
  the command line is dropped), loads the app's library once the browser has started, and hands it the API in
  `EngineApi.h`: `hostCall(verb, json, window)`, `engineCall(name, profile, json)`, one event sink and
  `testGateRefusal()`, the engine's test-instance decision. Chromium's message loop offers each message to the app first, except messages for Chromium's own windows.
- Every normal browser window Chromium has is hosted: page only, with no frame, tab strip, toolbar, rounded page frame
  or shortcuts of its own (the `chromium-win-hosted-*` patches), and each shows one page: its active tab. Each is
  a borderless top-level window owned by the app's window, placed over the page's view: it stays above its owner, hides
  and minimizes with it, and follows it when it moves. It cannot be a child window: with the Windows App SDK in a
  window, no mouse message for a child of it reaches the UI thread (`ARDIA_INPUT_TRACE=<file>` logs what does). Being
  top-level, it is what a window tool finds under the pointer (AltSnap's Alt+drag, a script posting SC_MOVE), so while a page
  is shown and not fullscreen its window holds its place: the host's own placement is the only move or resize it takes,
  a change that skipped WM_WINDOWPOSCHANGING (SWP_NOSENDCHANGING) is put back, and a system move or size started on it
  goes to the app window (#2051; `Test-PageHoldsPlace` in the deleted `launch-smoke.ps1` checked it). The guard stays on the window through Memory
  Saver: a hidden page that sleeps keeps it, and the page holds its place again once it wakes (`engineSleepPlace.ts`). A window
  Chromium opens by itself (a link opened in a new window) stays off screen until the app adopts its tabs.
- The verbs: `tab.create` (a key, a profile, a URL or a tab to adopt; the same key again moves the tab to the window
  that asks), `tab.show` (visible, and where in the window, in the UI's points; a corner radius and holes),
  `tab.close`, `tab.call` (load, back, forward, reload, stop, find, zoom, scripts, DevTools, print, site info and the
  rest of the Mac tab's methods, `tab_calls.cc`), `tab.discard`, `tabs.list`, `host.info`, `renderer.efficiencyCounts` (takes the hourly counts), `renderer.efficiency`
  (a tab's renderer: pid, priority, memory priority, power throttling), `app.quit`. Events come as
  the topic `tab` with a key, a name and data (navigation, progress, favicon, find, zoom, security, media, pagePress,
  windowClose and more), and `tab.opened` for a tab Chromium made itself, with who opened it.
- The page view (`engine/EngineWebView.tsx`) is the native view under the shared `WebView`, so its handle is typed as
  `WebViewNativeHandle` from `@ardia/ardiacore`, the calls the shared `WebView` makes on the Mac's view: a method
  added to that contract that Windows lacks fails `pnpm -C packages/expo-windows typecheck`. Each method goes to `tab.call`
  (`engine/pageCalls.ts`), is answered in TypeScript (`capturePicture`, `downloadFavicon`, `focusIfUnfocused`), or is
  in `NOT_ON_WINDOWS_YET`, which answers the Mac's empty answer and logs the method once. Those need the engine:
  `downloadImage`, `requestPictureInPicture`, `takeControlPress`, `exitPictureInPicture`, `resolvePasswordPrompt`,
  `resolveAutofillPrompt`, `answerAutofillPrompt`, `executeExtensionAction`, `resolveDisplayMedia` (Chromium's own
  picker shows), `mediaCaptureSourceId` and `notificationAction`. A failed `tab.call` rejects with the engine's error,
  as on the Mac, an `evaluate` result, navigation list or cookie list of the wrong type rejects with `ERR_BAD_REPLY`,
  and a closed page answers the empty answer. A focus the page takes only once it shows logs `could not take focus`
  when the engine refuses it. `nativeTag` is null: a page is its own window, with no React Native tag to hand keyboard
  focus to.
- `tab.close` closes as the Mac's `TabBridge::CloseAfterUnloadHandlers` does: a page with `beforeunload` or `unload`
  handlers gets `beforeunload` with its prompt cancelled (no "Leave site?" is ever shown for a tab the app closed), then
  its unload handlers whatever it answered, each step with 2 seconds, and then the host deletes the tab
  (`Host::DeleteClosedTab`, kept for Reopen Closed Tab unless it only ever showed its opening blank page). While
  quitting, only the unload step runs. The closed tab gives up its key when `tab.close` answers: nothing it does
  during its deadlines reaches the app, and the app may open a new tab under the same key at once.
- The `ac_*` calls of `engine/chromium` build on Windows from the same sources: `series_win.py` makes the Windows
  build file from the Mac one and swaps in Windows stand-ins for the POSIX-only files (the `ardia` command's control
  calls and control file, and the user scripts policy, all off). The shared sources build as they are: paths go through
  `ardia::PathFromUTF8` (UTF-8 on Windows, the native bytes elsewhere) and `IsAbsolute`, so a drive letter or UNC path is accepted where the Mac asks for a
  leading `/` (extension installs, bookmark and password exports), and the card prompt string and the password
  store's partial reads differ behind `#if BUILDFLAG(IS_WIN)`. `engineCall` loads the profile the app names and calls the export by name. `engine/` is not touched.
- In the app (`packages/expo-windows/src/engine`): `ArdiaWebView` is a view in TypeScript. It opens its tab on mount,
  measures itself and shows the page there, turns the engine's events into page events and parks or closes the tab on
  unmount as `ArdiaTabs` asks. The domain modules (`domains/`) answer `call` as the Mac's Swift tables do, on top of
  `engineCall`; `windowsEngineCalls.test.mjs` fails when a forwarded verb differs from the Mac's.
- The page is a window above the UI, so the UI cannot draw over it. Every shadowed surface (the command bar, popovers,
  the find bar, dialogs, toasts, the downloads bubble) reports its rectangle (`usePageCover`), and the page window gets
  a hole there, with the surface's corners. A surface inside a `ClipView` (the sidebar's and the tab strip's profile
  pages, which sit side by side and clip to one) reports only the part its clips show, so the next profile's rows,
  parked beside the sidebar, cut nothing in the page (#1673). A translucent surface shows the card behind it in the hole, not the page.
  A `Surface` that only draws a gradient (`GradientFill`, the address field's load glow) reports no rectangle: it always
  sits inside a toolbar, sidebar or Little Ardia plate that does, and `windowsGradientFill.test.mjs` pins its callers.
  Gradients draw through `ArdiaMaterialGradient` (`GradientView.h`): `fillColors` at `fillStops` top to bottom, masked
  left to right by `fade` at `fadeStops` through a `CompositionMaskBrush`, as `Surface.swift` masks its plate. When
  composition gradients fail, `Surface` draws rows at the stops inside columns that carry the fade.
  The page window has no system backdrop: Chromium asks for Mica on its top-level windows, and Windows paints that
  into the holes. While a modal the app shows is open (a confirm, a prompt, a file or folder picker), the page windows its
  window owns are disabled and enabled again when it closes, so a click on the page cannot raise it over the dialog. A press in the page counts
  as a press outside every popover of its window.
- Native modals (confirm and alert, the prompt, the open, save and folder pickers; `NativeDialogs.h`, `SaveDialog.h`)
  run on a thread of their own (`ModalThread.h` `RunModal`, a COM STA thread), never on the UI thread. The app shares
  that thread with Chromium's browser UI, and Chromium runs none of its own tasks inside a native modal loop, so a
  dialog there stalled every window's pages until it closed (#1672: in the VM, Chromium's DevTools list gave no answer
  for 5 s while "Close 2 tabs?" was open and a page asked in another window stayed "Untitled"). No dialog is owned by
  a window on another thread: that joins the two threads' input queues, and WinAppSDK's input (`Microsoft.UI.Input.dll`)
  then fails fast (`0xc0000602`) when the app quits. The dialog thread owns the dialog by a hidden window of its own
  over the app window (`ModalParent`), disables the app window and its pages, keeps the dialog just above the app
  window and gives the window its focus back when it closes. When the app window is activated (its taskbar button,
  Alt+Tab, or the app focusing it), `WindowManager` brings that window's dialog forward instead (`BringModalForward`).
  A hidden instance's dialog never hands the foreground to the app window. The app clears keyboard focus before it
  shuts down WinUI's queue (`ShutDown` in `Ardia.cpp`): destroying the input site of a focused window moves focus
  into a site being torn down, and `Microsoft.UI.Input` fails fast (`0xc0000602`, seen in a VM dump). Keys typed in it no longer reach the app's shortcut hook. One dialog per window at a time; a dialog whose window goes away, or every
  dialog when the app stops, is cancelled within 250 ms, except the open-file picker: quitting with it open waits the
  stop's full 2 s and leaves its thread running (exit code 0, no crash; #1747). The launch log notes how many dialogs
  were open at stop, how long they took and how many were left. Pop-up menus run the same way (#1687): the UI thread
  builds the menu and takes the cursor point, and `TrackPopupMenuEx` runs on a `RunModal` thread, owned by that
  thread's hidden `ModalParent` at the app window, which takes the foreground so keys and outside clicks reach the
  menu. The app window stays enabled, the `resignActive` its deactivation would send is held back
  (`ActivatesMenuThread`) and sent after the menu only if another app took the foreground, and a menu is closed
  (`EndMenu`) when its window goes or the app stops. A right press in the sidebar while a page has the keyboard
  activates the app window first, before any menu, so the page lost the keyboard to the sidebar for good (#2218, seen on
  the CI runner: the field kept its caret but `document.hasFocus()` was false and the keys went nowhere). The app window
  now remembers the page it was activated from when the secondary button was down (`TakePageLeftBySecondaryPress`). The
  sidebar's presses reach WinUI without passing the UI thread's mouse messages or a `WH_MOUSE` hook (the CI input trace
  had none and the hook was never called), so the window reads the physical buttons on a 15 ms timer from that press
  until 2 s after its release, at most 10 s held (`FollowSecondaryPress`); another button or a new right press forgets
  the page. The menu reads it on the UI thread before its thread starts (`PageTheMenuPressLeft`, within 2 s of the button release and only for
  the menu's own window), and when the menu is dismissed without a choice it gives the keyboard back through the same
  follow path the Windows key uses (`snapKeyHandedBack` with `afterMenu`), only if that window is still in front,
  enabled, not minimized and holds no dialog, the page is still that window's and shown, and no switcher, popover,
  Windows-key or command-bar hold is under way. A choice keeps today's behaviour, since its command may focus a field.
  The launch log records each request and why a request was skipped ("menu: …"), and `page_focus_return_requests_after_menu` counts the requests, including ones a focused app field or a later foreground change refuses. The self-check holds a real confirm and a real menu on both
  threads and checks that a page loads only in the first case; `dialog_pages_asked` and `dialog_pages_stalled` count
  pages asked while a dialog or a menu was open and how many hadn't loaded 10 s later.
- A launch while the previous Ardia on the same profile is still closing waits for it to end (up to 45 s) instead of
  handing its command line to a browser that is shutting down, or starting a second browser on the same profile once
  that one has let go of Chromium's process singleton (which happens before its shutdown is over: the old process
  then still writes its profile). The quitting browser signals it from `QuitApp` and from its main parts' end
  (`launch_guard.cc`, named objects under `Local\ArdiaBrowser.<hash of the user data folder>`); a launch while it runs
  normally isn't held. Without this, Chromium's own singleton took the closing browser for a hung one and killed it
  (`RESULT_CODE_HUNG`) before it had written its profile. The launch log says how long a start waited.
- When the app can't start inside the engine (its library doesn't load, it has no `ArdiaAppStart`, or that refuses),
  the engine shows why in a message box (none in a hidden instance), writes it to the launch log as
  `app start failed: <reason>`, and quits from inside the run loop, so the process exits 0. It used to call
  `QuitApp()` before the run loop and CHECK-crash at `browser_process_impl.cc:1959` with nothing on screen (#2044).
  The app hands back its reason through `ArdiaAppStartFailure`.
- A start that crashes or fails before it has run for 15 s counts as unfinished (`launch-starts.txt` in the data
  folder; a quit before then counts as finished). After two unfinished starts in a row, the next one moves the
  state Ardia restores at launch (`session.json`, `launch-look.json`, `switches-cache.json`, `bookmarks-cache.json`)
  to `Recovery\<date-time>` in the data folder, deletes Chromium's graphics caches (`GrShaderCache`,
  `GraphiteDawnCache`, `ShaderCache`, `GPUPersistentCache` and the profile's `GPUCache`, `DawnGraphiteCache`,
  `DawnWebGPUCache`: a relaunch differs from a first run in what the first session wrote there), and says so once it
  has opened, so a profile that crashes Ardia at every start opens again on its own. Chromium's profile (bookmarks,
  history, passwords, cookies) isn't touched. #2097's recording (the app gone about 4 s after its window appears, at
  every launch after onboarding) is that shape; the launch log now kept in `Logs` says what ended it.
- **Crash reports.** The GPUI app reads `<profile>\Crashpad\reports`, where the profile is the one the engine reports (`crates/ardia-telemetry/src/native_crash/dump_folder.rs`), and nothing when `BREAKPAD_DUMP_LOCATION` is set or `host.info` doesn't say `crashesStayInProfile` (#13317). The module and `.ts` files below served the retired shell. `ArdiaApp.crashReports(since)` lists the minidumps Chromium's crash handler (Crashpad) wrote after
  `since` (milliseconds), so the telemetry owner's native-crash report (`reportNativeCrashes`, the same consent as the
  Mac and Linux) can name what ended a run on the next launch. It used to answer an empty list, so a Windows crash left
  no report (#3664). `CrashDumps.h` does the work and uses only the standard library, so a test compiles it on any
  machine; `AppModule.h` picks the folders and builds the JS objects.
  - Where: the profile's `Crashpad\reports` folder (`%LOCALAPPDATA%\Ardia\User Data` for an everyday instance, the
    instance's data folder for a test instance, whose dumps then never reach the everyday profile). Files over 32 MB
    and empty or damaged ones are skipped. Every dump newer than the asking time is read (Crashpad prunes the folder
    itself), so a burst of helper dumps can't hide an older browser one; then the newest five from the browser process
    and five from the others are kept, as on Linux. A file's time is converted with the file clock, so asking again from
    a report's `fileTime` never returns that dump again. The walk runs on its own thread, so it never holds the UI thread.
  - What is read: the minidump's header, exception stream, module list and process times (bounds-checked, nothing is
    executed) and three of Crashpad's annotations, `ptype`, `ver` and `ardia-ver`; every other annotation, the stacks,
    the memory and the thread contexts are never copied. A dump written without a crash (Crashpad's simulated-exception
    code) or without an exception stream is skipped.
  - What comes back (`CrashReport`): the process kind (`ptype`; none means the browser), `terminationNamespace`
    `WIN32_EXCEPTION`, the exception as its Windows name (`EXCEPTION_ACCESS_VIOLATION`, `STATUS_STACK_BUFFER_OVERRUN`,
    or `STATUS_XXXXXXXX` for a code with no name), for an access violation whether it read, wrote or executed, one
    frame naming the faulting module's file name and the offset in it (`nvoglv64.dll` +`0x1234`, `???` when the
    address is in no module or the name isn't a plain `.dll`, `.exe`, `.sys`, `.drv`, `.ocx` or `.cpl` file name), the seconds the process had run (the dump's time minus its start time), the engine
    version for a helper process (kept only when it has the shape of a version), and the dump's time and its file's modification time. No folder or file path, URL, page title or user
    name is returned, and the module name has its folder cut off. The parser also reads an `ardia-ver` annotation as the
    browser's app version, but no Windows build writes one yet, so a browser report carries no version. A browser-process
    crash may also never reach Crashpad at all; that is #3665.
  - `ArdiaApp.devWriteCrashFixture(name, hex)` writes a dump into that folder for the self-check. It refuses unless the
    instance is a test instance, and refuses any name but letters, digits and dashes before `.dmp`, and Windows'
    reserved device names. It answers true or false,
    never a path.
  - Self-check (`appSystem.ts`, `sampleMinidump.ts`): the inert-calls check asks for reports newer than tomorrow and
    expects none; two more write a GPU-process dump (access violation in `nvoglv64.dll`, uptime 3 s, an engine
    version) and a browser dump (stack buffer overrun in `Ardia.exe`, an app version) and read each back through
    `crashReports(0)`. `windowsCrashReports.test.mjs` compiles the same parser with the system C++ compiler and
    checks the dumps the self-check builds, plus damaged, oversized, simulated and hostile ones.
- A window closed while minimized keeps its restored place and size for the next launch (the frame event's restored
  bounds); it used to save the minimized frame and come back as a 480 x 360 window in the corner.
- `scripts/windows/relaunch-check.ps1` (CI, after the installer check) installs the build and closes and reopens
  it: twice right away, once after it has exited, once while the previous browser is held at its exit (it must
  wait, with no second browser), once with two unfinished starts recorded (the session must be set aside), and
  once with `Microsoft.ReactNative.dll` hidden (it must exit 0 with the reason logged). Every launch must show one
  window from one browser, and Windows must log no Ardia crash, Crashpad no dump and the launch log no fatal line.
- A second launch reaches the running app: Chromium's process singleton hands it the command line, and
  `chromium-win-relaunch-to-app.patch` gives that to `//ardia/win`, which sends the topic `relaunch` with the web and
  file addresses on it. The app treats them as links from another app (`onOpenURLs`: a Little Ardia window or a tab,
  as Settings says) and a launch with none as `reopen` (the last window comes forward).
- A first launch opens the addresses it was started with, which is how a link from another app arrives when Ardia is
  the default browser and isn't running: the engine starts with `--no-startup-window`, so Chromium opens none itself.
  `ArdiaWindowsHost.launchArguments` reads the process's own command line (Chromium's `--single-argument` form, which
  the default browser registration uses, as one argument), and `packages/expo-windows/src/launchLinks` keeps what is an
  address by the relaunch's rule: switches never, http, https and file addresses, a file that exists by its full path,
  an absolute path, a bare host as http; a bare word, `localhost:<port>` and other schemes are refused. They reach the
  app as `onOpenURLs` once it listens (`emitWhenListened` in `events.ts` holds them until then; a relaunch's addresses
  go the same way), after the session has restored, so they open as links from another app do on the Mac. The launch
  log says `launch links: <n> held until the app listens` and `<n> sent to the app`; telemetry counts them as
  `launch_command_line_links` in the hourly `usage_counts`.
- Ardia is a browser Windows knows about once installed: the installer writes the per-user registration Chromium's
  own `ShellUtil` would, unsuffixed (`ArdiaHTM` is Chromium's ProgID for this install mode): the ProgID, whose open
  command is `"<app>\Ardia.exe" --single-argument %1` (the form the first-launch and relaunch paths read as one
  address), `StartMenuInternet\Ardia` with Capabilities for http, https and `.htm .html .shtml .svg .webp .xht .xhtml`,
  `RegisteredApplications\Ardia`, and `OpenWithProgids` entries, all in HKCU, all removed by the uninstaller. The
  installer does it, not the engine: Chromium registers itself only from its own installer or its settings page, and
  Ardia ships neither. `installer-check.ps1` checks every key after install and that none is left after uninstall.
- Windows 10 and 11 don't let an app make itself the default browser. `setAsDefaultBrowser` opens Default apps
  (Ardia's own page, `ms-settings:defaultapps?registeredAppUser=Ardia`, on Windows 11 when this Ardia.exe is the one
  registered; the general page otherwise) and answers false. `isDefaultBrowser` is true when the user's choice for
  http and https is `ArdiaHTM` and that ProgID opens this Ardia.exe. The choice is what the shell resolves
  (`AssocQueryString`), then the registry: Windows 11 builds since 2025 write it to `UserChoiceLatest\ProgId` and
  leave the old `UserChoice` on the previous browser, so reading `UserChoice` alone says Edge after the user chose Ardia;
  `ArdiaSystem.defaultBrowserState` returns the parts. Settings › General reads it again whenever an Ardia window
  becomes active (React Native for Windows' AppState never changes in this app). With `PLATFORM_FEATURES.setsDefaultBrowser`
  off, onboarding's row says "Yes, in Windows Settings", Settings' button says "Choose in Windows Settings…", the
  7-day trial isn't offered (it starts when Ardia becomes the default, which only Windows Settings decides, so the app
  could neither start nor date it), and the one-time offer after onboarding isn't made (it would open Settings at a
  launch nobody asked for).
- A page that goes full screen takes its window full screen (`setPageFullScreen`, which puts the window back as it
  was when the page leaves), and nothing is cut out of the page while it is.
- Every page the app shows at once has its own page window, so Split View's panes and a Peek over a page show
  together. `tab.show` makes no assumption about the window's other pages: it hides a page only when the UI says so
  (`visible: false`, sent when a page is parked, unmounted or hidden). A tab whose page window already shows another
  visible page, or belongs to another app window, moves to a free page window of that app window and profile, or to a
  new one; so an app window keeps as many page windows as it ever showed pages at once, plus one while a tab switch
  shows the new page before hiding the old. Each is placed, scaled and shaped on its own (bounds, corner radius,
  holes); pages do not overlap, because the UI cuts a hole in a page where another surface, such as the Peek card,
  sits over it. Owned windows, they minimize and move with the app window, and a press in any of them is that page's
  `pagePress`.
- The keyboard follows the user between the app's own windows, as the Mac's follows Chromium's tab activation.
  A page never takes the keyboard because it shows. When a window's shown tab changes (a tab switch, a numbered tab,
  closing the tab, a pane focus) or the user opens a Peek, the app asks that tab's (or the Peek's) page to follow, as the
  Mac's web view focuses a Peek's page when it opens (`state/focus/keyboardFollows.ts` calling
  `platform/keyboardFollow.windows.ts`; the Mac has no such call and subscribes to nothing). `pages.ts` sends it once
  the page shows, unless a text field of that window has the keyboard: React Native's focused field and the window it
  is in decide, and a field the user left by pressing a page of its window no longer counts. A field in the content
  area of another tab (its New Tab page, an empty split pane, an internal page: `TabPane`'s `NewTabDropArea` and
  `InternalPage`, whose `contentAreaOf` prop the field walk reads) doesn't count either, since the new page replaces
  it; the sidebar, the command bar, the find bar and the toolbar keep the keyboard. Only a page already showing
  in that window gets the ask at once. For any other page (none yet, sleeping, hidden, prewarmed, still opening, or
  still showing in the window a tab moved from) the ask is kept until that page shows in that window, however long it
  takes to open, and no show timer is involved (`engine/keptFollow.ts`, #1689, not seen on Windows yet). A shown tab
  that gets its first address (Enter in its New Tab page's search box, or in the command bar over it) asks again.
  Escape in the command bar over a page gives that page the keyboard back, as on the Mac (#1894): the page's
  `focusIfUnfocused` asks the same way, and only when no field of the window holds the keyboard (not seen on Windows
  yet; `page_focus_returns_after_bar` counts it).
  The ask is used once. It is dropped when another tab is followed or focused, a page is pressed, or a field takes the
  keyboard or holds it when the page shows: the rule above for fields of the page's window, so another tab's content
  area doesn't count, and any field at all in another window, such as Settings. `keyboard_follows_kept`,
  `keyboard_follows_used` and `keyboard_follows_dropped` in the hourly `usage_counts` count them. The engine host carries
  it out only if the keyboard is already in that app window (its own UI or its pages), only while one of the app's
  windows is the foreground window, and never in a background instance. A focus it can't carry out because Ardia
  isn't in front is kept for that window and given when the window is activated again; it is dropped when the window
  closes, a field of the window takes the keyboard (`keyboard.forget`), another page of the window is asked or
  pressed, or the page hides. When a page that holds the keyboard hides, the keyboard goes to its app window. When an
  app text field is focused while the keyboard is in a page of the field's own window (the command bar, the find bar,
  an empty pane's search field), `ArdiaFocus.takeKeyboardFromPage` activates that window. A page that hides or
  closes leaves full screen, as the Mac's does.
- Win+Up, Win+Down, Win+Left, Win+Right, Win+Z and their chains work while a page has the keyboard, as natively as
  with the sidebar (#2148). The shell acts on the window that was in front when the Windows key went down (CI showed
  an arrow sent later, with the app window in front, still ignored), and a page's own window can't be snapped, so
  nothing moved. `MenuKeyboard`'s thread hook sees the Windows key go down over a page; when the foreground window is
  then a page window owned by one of the app's browser or Little Ardia windows (and the instance isn't a background
  one; a pop-up window's page keeps today's behaviour), the app window takes the foreground at once (same thread, so
  nothing is taken from another app) and the hook remembers the page. The user's own keys then reach the shell with
  the app window as its target; nothing is ever sent with `SendInput`, so the shell acts on the arrow's key-down, a
  held arrow repeats, Win+Left then Up in one press works, and Snap Assist and the snap layouts are the system's. The
  keyboard goes back to the remembered page through the follow path (`snapKeyHandedBack` to `followHandedBack`, which
  asks the window's Peek page, or else its shown tab, to follow): at once on the key-up of any other key pressed with
  the Windows key (V, the period, H, a letter, a digit), so clipboard history, the emoji panel and dictation still
  type into the page; 150 ms after the Windows key is let go if the app window is still in front and not minimized;
  or, when Start, Snap Assist or another program came to the front, as soon as the app window is in front again. The
  shell eats the Windows key's own key-up when a tap opens Start, so the key counts as let go once it is no longer
  physically down. The page is let go if it or its window goes away, another window of the app comes to the front, the
  window is minimized, or 5 s pass; if the Windows key is up and another program is still in front then, the page is
  asked to follow anyway, and the follow path gives it the keyboard when the window is activated again, as Windows
  gives it back to the last active window today. The page sees one blur and focus. The launch log counts the pages
  held and given back ("snap keys: … so far"). The launch check presses the five keys with the sidebar and with a page
  focused, quickly and with the Windows key held 300 ms around the arrow, presses Win+Left then Up in one press and
  compares it with the sidebar's, presses Win+V, Win+. and a Windows key tap from a page's text box, each dismissed
  with Escape, and checks after each where the keyboard is and that typing still reaches the box; a pop-up window's
  page must keep the keyboard, and the pop-up its place, through Win+Up. No clipboard or emoji panel opens on the CI
  runner, so the check proves that the text box keeps the keyboard, not that a panel inserts into it; the keyboard is
  back in the page at the key-up of V or the period, before a panel item is picked. Win+Shift+Left and Right need a
  second monitor and aren't checked.
- Find in page is the app's bar, as on the Mac. Ctrl+F in a page reaches the app's `findInPage` through `MenuKeyboard`'s
  thread keyboard hook, which sees keys meant for the page windows (the hosted windows have no Chromium shortcuts), so
  Chromium's own find bar never shows. React Native for Windows fires both `onKeyDown` and `onSubmitEditing` for one
  Enter in the find field, so the bar ignores a submit within 250 ms of the Enter it came from (`submitRepeatsKey`).
  `find_opens` and `find_steps` in the hourly `usage_counts` count it on every platform. The engine's `find` call still
  ignores `findNext` (#1425), so reopening the bar on the same words moves one match on.
- Peek opens as on the Mac. At document start, `WinPageAgent` installs the link script in an isolated world in every
  HTTP, HTTPS and file frame. Only the outermost main frame runs the theme sampler. The page can't see the script or
  its binding. Frames sharing the primary main frame's process talk to the watched tab's `PageLinks` over associated
  Mojo interfaces without opening DevTools; cross-process iframes are not bound to `PageLinksHost` yet, preserving the
  prior DevTools session's trust boundary. The host sends the current settings when the script is ready and syncs live
  same-process frames on tab adoption, renderer startup, prerender activation and back/forward cache restore.
  A click on a link with the Peek key (`webView.setPeekModifier`), the Split key
  (`setSplitLinkModifier`), or a plain click to another site on a tab that peeks those (`setPeekOtherSiteTabs`), is
  cancelled and reported; the host checks it against the last real left mouse-up over that page and sends the Mac's
  `openWindow` (`peek` or `split`), or falls back as the Mac does. A tab the page opens itself carries `fromClick` only
  when the link script saw the user's own plain click on a `target=_blank` link to that address in the last two
  seconds, so a script's `window.open()` or `anchor.click()` never becomes a Peek, even during a user activation
  (ArdiaCore's page script also counts a `window.open()` during an activation; Windows doesn't).
  The Peek card's background is a surface painted beneath the Peek's page, so a Peek's page (`temporary`) keeps a
  cover that encloses it whole; anything over part of it still cuts it. A Peek belongs to its tab (#1361): while
  another tab shows, its card stays mounted and unseen, its page is hidden, and `PageCoverGate` (a plain pass-through
  on the Mac) keeps the card's surfaces from cutting holes in the page that shows; back on its tab the Peek's page is
  asked to follow again (not seen on Windows yet). Escape closes a Peek from either page, as on
  the Mac: the host reports an Escape keydown the page didn't use as the `command` event `escape`, from any frame
  of the page (it watches every frame widget, so a cross-site iframe counts).
- A tab restored from the last session, or duplicated, loads its address: the Windows engine keeps no saved page
  state yet, so only tabs the engine itself offered are adopted.
- The Windows engine opens every tab on a real `about:blank` and names it as the committed page, where the Mac's tab
  starts on Chrome's initial document. `engine/pageEvents.ts` gives the UI the Mac's events: until a tab commits a
  page of its own, its `navigation` events say `committedInitial`, with no address and no title for that blank page,
  and a navigation that turns into a download reports no committed page. After such a download the engine still
  names the download's address as the visible one (a tab that opened on it) or `about:blank` (a tab that was already
  open), so a `navigation` event that says loading has ended then carries no address either, until the tab is asked
  to load something. So a download started from a new tab, the launch tab included, puts the tab back on the empty
  New Tab (or closes a tab a link opened) instead of leaving a blank page on the download's address, which the
  session then saved and downloaded again at every launch. A tab asked for `about:blank` by address keeps it, and a
  tab the engine opened itself keeps its blank page until a download.
  The engine reports these itself (`TabState::CommittedPageURL`): a download from a tab asked for `about:blank`
  names `about:blank` as its committed page, and one from a tab opened with no address names none. The `engine blank:`
  self-checks (`selfCheck/engineBlank.ts`, #2127) hold both against the engine as it ships.
- The engine's download list (`ac_downloads_list`) includes Chromium's history of earlier launches under their own
  ids, while the app restores its own list from `downloads.json`. Announcing the whole list at launch made each
  earlier download a new one: the panel opened by itself and listed it twice. The launch replay
  (`domains/downloads.ts`) announces only downloads still running or started since this launch, as the engine's live
  events do. The panel closes on a click in the page through `OutsidePressArea`, which page presses reach
  (`pagePress`); the full-window backdrop it also has only sees presses in the app's own surface.
- Chromium's own UI still shows where the app has none on Windows yet: the page's right-click menu, JavaScript
  dialogs and the status bubble for a hovered link. The right-click menu is Chromium's, as on the Mac, but the engine
  (`ardia/win/context_menu.cc`) leaves out what Windows can't do: Open link in split view, Cast, reading mode, listen
  to this page, the QR code, send to your devices, Lens, and opening a link as another Chromium profile; Save as
  shows no Ctrl+S, which is Ardia's Hide Tabs on Windows. Its search item still names Chromium's default engine.
- A tab or pop-up a page opens (`target=_blank`, `window.open`, with a size or not) never becomes a Chromium pop-up
  window and never shows in its opener's place: `Navigate()` (`chromium-win-hosted-popups-and-menus.patch`) asks the
  host, which inserts it as a background tab of the opener's hosted window (the opener stays the active, visible tab)
  and offers it to the app with `tab.opened` (`foreground` as the page asked, and for a pop-up `window: true` and
  `popup: {x, y, width, height}`, only what the page asked for). A blocked pop-up the user lets through opens as a tab,
  as before. The host tracks every offer until the app adopts or discards it; offers whose app window closes are
  closed with it. The app acknowledges each `tab.opened` it handled (`tab.offerHeard`, in `engine/host.ts`) and then
  owns the decision, so a background tab it keeps for later stays; an offer nobody acknowledged within 30 s (4 s in a
  test instance) is closed, whatever lost it.
- What a pop-up's page asks for goes to one place, `requestHost` (`engine/requestHosts.ts`): its opener's page while
  that page is listening and in the request's profile, else a browser page of that profile, else nobody. The profile
  test is `takerOfOpenedTab`'s: the same name, or for a private request a private page of the same original profile.
  An opener whose tab moved to another profile keys a new page in that profile while its pop-up stays in the old
  one, so the opener's page is passed over and the pop-up's tabs, links and app-link asks never cross profiles. A
  page's own offered tab takes the same test, for a tab that changed profile while the engine was opening one from
  it. With nobody, a tab or link the pop-up opens
  reaches the app whole, as the `tabs.windowRequest` engine event (the request with its offered tab, disposition and
  engine profile; the Mac never sends it). The app (`state/tabs/openFromWindowlessPage.ts`) gives it to the most
  recently focused browser window of that profile, with or without a page, through the same `openFromPage` a page's
  own request takes, or opens a window of that profile holding the tab when none is open. For a background tab that
  window opens without focus, behind the pop-up that asked (`opensBehind`, the native open's `behind`), so the pop-up
  keeps the keyboard. A background tab's offered page mounts its page view at once, hidden, which adopts it. It is never treated as a
  link from another app, so no external-link rule applies and it keeps its profile and live tab. A tab the app hasn't
  adopted within 10 s is closed in the engine, never left hidden and running; a profile the app doesn't know closes
  it at once. Known gap: a private pop-up's tab is closed and forgotten at once. The app makes a new private session
  for each private window and can't open one on an existing session, and a regular window would leak it. An app-link
  ask with nobody to show it is refused and forgotten (`externalAppForget`), where the Mac drops it unanswered: the
  prompt is drawn on the asking page's tab, so a window with no page has nowhere to show it.
- A pop-up window takes focus only if, when it opens, its opener's app window is the foreground window and the
  opener's page holds the keyboard (`keyboard.page`, asked by `WindowManager.h` at that moment, the same rule as page
  focus in #1658); a pop-up from a pop-up is placed and focused by that pop-up, while its tabs and prompts go to the
  main page. Otherwise it shows just above its opener's window and that window's pages, without activating, and never
  above another application's window. The Mac shows such a pop-up in front of its Ardia windows and makes it key
  within Ardia; Windows shows it in the same place but leaves the keyboard where it was.
  `host.info` counts Chromium pop-up windows in `popupBrowsers`, which the self-check expects to stay 0.
- Open pop-up windows as tabs (`webView.setPopupsOpenAsTabs`) is kept in the app, in `engine/popupsAsTabs.ts`: the Mac's
  native layer does it there, while on Windows the app makes the pop-up window itself. With it on, a `tab.opened`
  with `popup` goes to `requestHost` as the Mac's request (`foreground`, `popup: true`, the offered tab, the engine
  profile), so `openFromPage` puts it beside its page, keeps a Peek's page as a tab and counts it. The opener is the
  one the pop-up window would have used: for a pop-up from a pop-up, the first page. It stays a pop-up window when
  that opener is gone, when the opener or the page that would take it is in Little Ardia (the `small` window kind,
  noted as the app opens its windows in `modules.ts`, like the Mac's `ardia.window.small`), and when no page of its
  profile is listening. An extension's pop-up never comes this way: Chromium makes it as its own pop-up browser. The
  setting only decides for new pop-ups, so a pop-up window already open stays one.
- CI takes its engine from a GitHub release: `scripts/windows/engine/prebuilt.json` names the release and each
  CPU's zip with its SHA-256, `fetch-engine.ps1` downloads and checks it, and the Windows workflow assembles the app
  with it, launches it with the self-check (which then loads a page through the engine) and runs the tour's pages
  part. The release is a draft, so only the repository's own runs can fetch it; a fork's pull request skips those
  steps. A new engine build is a new release and a new `prebuilt.json`, whose `source` is the commit it was built from
  and `key` that commit's Windows engine key (`engine/engine-key.sh --platform win <source>`), as keyed with this
  checkout's `engine/engine-key.test-paths`: a new test path moves `key` and keeps the release, as a prebuilt table's
  built-key field does.
- A tab opened with no address shows a committed `about:blank` until its first load, which replaces that entry, so
  the first real page reports `canGoBack: false` and Back never leads to a blank page (the Mac's "ahead blank" rule).
  `downloadNavigation`'s `committedUrl` is the tab's last committed page, empty while it has only that opening page.
- Private windows work as on the Mac. Each private window has its own name (`incognito:<window>@<profile>`); every
  private window of a profile that is open at the same time shares that profile's one off-the-record profile, so
  they share cookies and sign-ins. `profiles.release` (the host verb `profile.release`, sent when a private window
  closes) drops the window's name, and when no name of that profile is left the session ends
  (`private_sessions.cc`). The host closes every Chromium window of that off-the-record profile with its warnings
  skipped, Chromium's `BrowserManagerService` hands the profile to `ProfileDestroyer` once its last window is
  destroyed, and in-flight work (renderers, downloads) ends with it. A private window opened while the old session is
  still ending waits until the old profile object itself is destroyed, not only told it will be (Chromium sends that
  before its renderers have gone), and then gets a new, empty one: the session's state is user data on the
  off-the-record profile, and its destructor resumes the waiting windows. If the old session still has windows 15 s
  after its last release, waiting windows and any later one of that profile are refused until it is gone. A released
  name never opens a tab again. `tabs.list` gives each tab's session number (0 for a normal profile), issued once per
  off-the-record profile object, and `host.info` the number of live sessions.
- A private window joins its session in the engine only when it opens a tab, and an app window's page windows are
  destroyed with it (Windows destroys owned windows before their owner), so a private window with no page yet (New Tab
  set to the command bar) kept nothing alive: closing the other private window destroyed the off-the-record profile's
  last Chromium window and with it the session. Each open private window now keeps the session itself: its
  `ArdiaWindowProfile` opens a hidden blank tab under the window's private name in its own page window while it is
  mounted (`holdPrivateSession` in `engine/privateWindows.ts`) and closes it when it goes. The Windows
  `profiles.release` also holds a private window's release while another private window of the same profile is
  open and sends the held ones with the last. The release of a session's last private window is lost in the shared
  window code (`privateSessions.ts` makes a nested store update when a session's last window closes, so
  `windowSync` sees the window already gone and never releases it), so a private window whose view has unmounted
  for a second also releases its name itself; each name is released once, and at quit every session ends with the
  process anyway.
- A page whose tab the engine refused (a private window opened while the old session would not end) stays in the
  app's list of pages; its next `loadUrl`, `reload` or `forceReload` asks for the tab once more and, when it opens,
  tells the page it is ready, or sends `loadError` when it is refused again (`engine/pages.ts`).
- Engine call arguments are wiped after the call: the engine keeps them in `ardia::Secret` (`api.cc`) and cleanses the
  copy it re-serializes for a private profile, and the app's `engineCall` keeps them in `WipedText`
  (`EngineHostModule.h`), which wipes its own buffer and every buffer it is moved from. This covers the copies the
  host and the app make, not every copy: the JavaScript string, React Native's own marshalling, Chromium's JSON
  reader, which keeps a decoded scratch copy of a string with escapes (a password with a backslash), and its
  serializer, which can free a smaller buffer while it grows, are not wiped.

## Test instances

Whether a launch is a test instance is decided once, by the engine, before Chromium starts (`DecideTestGate` in
`main.cc`, the rule in `scripts/windows/engine/src/ardia/win/test_gate.cc`), from `ARDIA_DATA_DIR`,
`ARDIA_REMOTE_DEBUGGING_PORT`, `ARDIA_TEST` and `ARDIA_TRACE`. The WebUI shell reads nothing else from the environment
to get test powers, and `EngineApi.h`'s `testGateRefusal()` hands the same decision to anything that asks later.

A test instance needs all of:

- an absolute `ARDIA_DATA_DIR` (not `C:foo` or `\foo`);
- that folder and its `Chromium` folder, compared by their final paths on a local volume (junctions, `subst` drives and
  8.3 names resolved), are not, inside or around the real profile folders (`%LOCALAPPDATA%\Ardia WebUI`, and the
  React Native app's `%LOCALAPPDATA%\Ardia` and `%APPDATA%\Ardia` an upgraded install may still hold);
- a test build: an `Ardia.test-build` file beside `Ardia.exe`.

Windows builds are not signed yet, and the alpha publishes the exact installer CI built and tested, so no build flag
can tell a published build from a tested one. The marker does instead: CI's tour step writes it into a copy of the
assembled build before `tour-webui.ps1` runs it, `smoke-gpui.ps1` runs its packaged feature checks on a marked
hard-link copy (`New-GpuiTestCopy`) so the engine opens `ARDIA_REMOTE_DEBUGGING_PORT` while the shippable folder
stays unmarked, `assemble-webui.ps1` writes it only with `-TestBuild` and refuses it
with `-Shippable`, `make-installer.ps1` refuses a folder that holds it and `installer-check.ps1` fails when an install
carries it. So a build installed from the alpha, or updated to by the
app, ignores test keys. A VM script that tests an installed build with test keys writes the marker into the install
folder first. That folder is the user's to write, like the Mac's app bundle: anyone who can drop the marker can also
replace `chrome.dll`, and on the Mac a changed bundle is likewise no longer signed for distribution.

What it guards: the unmodified build people install can't be switched into test behaviour by the environment alone,
and a test instance never runs on the real profile folders by mistake. What it doesn't: code already running as the
user, which can plant the marker, race the folder check with a junction, or hard-link a scratch file to a real one.
That code can also decrypt the real profile's DPAPI secrets directly, without Ardia; the Mac's keychain ties its items
to the signed app, and Windows has nothing like it until builds are signed or installed per machine. A scratch folder
that can't be resolved on a local volume doesn't count.

Secrets stay apart the way the Mac's mock keychain keeps them: Chromium's key sits in the data folder's `Local State`,
sealed by DPAPI, so a test instance's scratch profile never shares the real profile's key.

The engine applies the same decision to its own switches (`main.cc` `DecideTestGate`, before Chromium starts):

- **Which process.** A launch counts as the browser process when its `--type` is missing or empty, as Chromium counts
  it, so an empty `--type=` can't skip the gate.
- **Which folder.** The gate judges the profile folder Chromium will really open: `install_static::GetUserDataDirectory()`,
  which `chrome_elf` derives from the raw command line, policy and `ARDIA_DATA_DIR`. It must be `<ARDIA_DATA_DIR>\Chromium`,
  compared by final path. For a launch that runs the GPUI app `ARDIA_DATA_DIR` wins over `--user-data-dir`, so its profile
  and its crash dumps share one folder; if that folder can't be made or its path is too long,
  or a policy names another, the launch ends before the crash handler starts. `BREAKPAD_DUMP_LOCATION` is ignored
  whenever `ArdiaApp.dll` is beside the launcher. The
  path string Chromium will open must also be the held folder's own path (its final path as a drive path), so an alias
  that merely resolves to it (a junction, a short name, a mapped drive) is refused: an alias could be re-pointed after
  the check.
- **What a test instance gets.** `--remote-debugging-port` (with `remote-allow-origins=*`), `--ardia-test`,
  `--ardia-trace` and `--ardia-test-instance`, which `ardiacore`'s gate reads in place of the Mac's signing check
  (`series_win.py` `launch_switches_source()`). Those switches given on the command line are always dropped first.
- **What everyone else loses.** Outside a test instance the engine drops the Mac's list of switches that open the
  profile to an outsider (`--load-extension`, `--disable-web-security`, `--enable-automation`, the remote debugging and
  proxy switches and the rest of `kSwitchesThatOpenTheProfile`), plus five Windows-only ones that start a chosen
  program as a browser child or run children unsandboxed (`--browser-subprocess-path`, `--renderer-cmd-prefix`,
  `--utility-cmd-prefix`, `--gpu-launcher`, `--no-sandbox`; nothing in the engine or the probe passes them, and CI
  passes them only in `test-gate-check.ps1` to verify they are stripped), and
  unsets `SSLKEYLOGFILE`; if that variable can't be cleared the engine doesn't start. This happens before Chromium starts and
  again after `chrome://flags` adds its switches. A second launch handed to the running instance only gives it its URLs
  (`Relaunched`), and child processes only get switches the browser process still has. The launch log gets one
  `engine 0 test gate:` line saying why, and `reauth=granted`, `keychain`, `safeStorageAnswer` and the other engine
  test keys never count.
- **The folders, held.** Once approved, the scratch folder and its `Chromium` folder are created if missing and held
  open for the life of the process without delete sharing, then checked again through those handles; a folder held that
  way can't be renamed away or swapped for a junction, and a folder that is itself a link is refused.

What the marker does and doesn't protect: it marks a build CI tests, and only a build with it honours any of the above.
The gate keeps test powers off the real profile's folder for an unmodified shipped build; it is not a boundary against
someone who can write the app folder (who can add the marker, or replace `Ardia.exe` or `chrome.dll`) or who can
already read the real profile. For example, in a marker build a scratch folder whose `Default` profile folder is a
junction to the real profile's passes the gate; that gives nothing beyond copying the real profile into a scratch
folder, which a test instance is allowed to open.

CI checks both sides in `.github/workflows/windows.yml`'s `webui` job: `tour-webui.ps1` runs a marked copy as a test
instance and needs the debugging port to answer, and `scripts/windows/webui-pilot/test-gate-check.ps1` runs private
unmarked and marked copies of the assembled build to check the refusals (no `Ardia.test-build` marker, a relative
`ARDIA_DATA_DIR` refused early with exit 1, a junction as `ARDIA_DATA_DIR`, `%LOCALAPPDATA%\Ardia WebUI` and a junction
to it, `%LOCALAPPDATA%\Ardia` and a junction to it refused at `install_static`, an empty `--type=` on the real WebUI
profile, a `--user-data-dir` pointing into `%LOCALAPPDATA%\Ardia\User Data` or elsewhere without a scratch
`ARDIA_DATA_DIR`, and `--load-extension` with debugging and child-launch switches stripped outside a test instance,
checked on live child command lines and via `cors-probe.mjs` for `--disable-web-security`) alongside positive controls
for a marked scratch test instance, `--load-extension`, renderer switch propagation, and cross-origin fetch when
`--disable-web-security` is kept.

## Speed targets

The Mac's numbers are the targets for Windows, measured from the first engine build on. These are 0.2.45's, from
`scripts/benchmarks/perf/0.2.44-to-0.2.45.md`; use the latest release's when measuring.

| Measure | Mac |
| --- | --- |
| Launch to window shown | 451 ms |
| Tab switch to shown | 9 ms |
| New tab to first paint | 78 ms |

## The Linux patches Windows takes (#4107)

Each of these patches' lines in `engine/patches/series` is `linux,win`: Windows applies it at its own place in the
shared series (`series-win` named them with `take` lines until `series.py` read platform sets, 2026-12-07). A
`linux,win` line changes nothing for the Mac. The Linux engine key
does move, for the launch-config split, the widened and gated patches and the changed Linux layer sources
(`c6e339147f82` on main, `eb14e4729781` here), so Linux needs a new engine; the macOS key is byte for byte
`origin/main`'s. On the Windows tree (MSI, 2026-11-24) all 24 apply with `git apply`, no
fuzz, and `chromium-win-ardia-layer-calls-mac-only`, `-external-protocol-dialog`, `-hosted-popups-and-menus` and
`-hosted-theme-change` are remade on top of them, so 132 of the 133 patches apply strictly (the one with fuzz is the
`mac` line `chromium-safe-storage-one-key-for-every-data-dir`). The 35 Chromium files they touch pass `clang-cl
-fsyntax-only` with their targets' flags.

Shared hooks start as null pointers or `false` flags until a host sets them. The normal Windows host registers
the page agent's browser interface for watched tabs. Other hooks and guards vary by patch.

| Patch | On Windows |
| --- | --- |
| `-private-links`, `-navigation-hold-hook`, `-devtools-open-tab`, `-pip-in-window`, `-web-store-uninstall`, `-media-player-pip`, `-geolocation`, `-document-close` (its GN deps) | guards widened to `IS_LINUX \|\| IS_WIN` (`is_linux \|\| is_win`); null hooks, so stock until set |
| `-page-agent` | `//ardia/win:page_agent` uses the shared browser-side binder and `ISOLATED_WORLD_ID_ARDIA_PAGE` for links and theme sampling |
| `-shell-above-input`, `-companion-browsers`, `-window-minimum-size`, `-page-prompts`, `-page-status`, `-wheel-zoom`, `-unhandled-key`, `-action-popup-hook`, `-thin-scroll-bars` | no guards: null hooks |
| `-background-windows` | taken without its launch-config half, now `chromium-linux-launch-config.patch` (`linux`); its `--ardia-background` check stays Linux |
| `-auto-pip` | hooks taken; the feature switches it adds in `BasicStartupComplete` stay Linux |
| `-document-close` | every path it changes asks `ardia::LinuxCloseHooksActive()`: always true on Linux, true on Windows only once a host sets `g_ardia_linux_close_hooks.defer`. Until then none of its Linux close code runs: `BrowserCloseManager` runs Chromium's own bodies (no deferred success callback, no confirmed-browser rescan, Chromium's own downloads callback), `UnloadController` registers no close client, builds no close continuation, touches no pending-unload map or close flag and keeps Chromium's state transitions and repeat `OnWindowCloseComplete`, and `RenderFrameHostImpl` starts no close dispatch for any `beforeunload`, navigations included, and posts Chromium's own ACK |
| `-pip-placement`, `-extension-keybindings`, `-settings-overrides`, `-devtools-authority` | guards stay Linux: they call Linux layer code or change behavior unconditionally; taken so the files match Linux's and the patches after them apply. `-devtools-authority` and `chromium-win-devtools-other-clients` share no file |

`linux-hooks.gn` gives Windows `//ardia/linux:close_hooks` (`ac_linux_close_hooks.cc`, which `-document-close`
links) and the `ac_linux_content_hooks.h` header
`-media-player-pip` includes. `chromium-win-autoplay-policy.patch` stays Windows' autoplay patch and
`-autoplay-policy` stays Linux, and so do `-window-state`, `-borderless-frame`, `-glass-compositing`,
`-frameless-utility-windows`, `-open-urls`, `-native-messaging-hosts`, `-branding`, `-wayland-cursor-fallback`,
`chromium-helium-branding-linux` and `chromium-ardia-linux-layer`.


## Order of work

1. The app shell: the UI in native windows, with the app-side native modules and views. Done in #1112, except what
   the log still lists.
2. Chromium for Windows with our patches, hosted in the app: pages load in tabs. Done (The engine in the app).
3. What the Mac's native layer does that Windows still leaves to Chromium's own UI or lacks: the page's context menu,
   permission, password and autofill prompts drawn by the app, popup windows in the app's own frame, picture in
   picture, the page script, full screen video inside the app's window, session restore of a tab's history.
4. The Windows versions of the Mac-specific engine patches.
5. C++ versions of what is still drawn flat or missing: shaders with Direct3D, dragging files out of the app, swipe
   gestures. Import from another browser is done for bookmarks, history, open tabs, favicons, Chromium passwords and
   cookies, and HTML and CSV files; what is left is listed under Import from another browser.
6. An installer exists (`scripts/windows/make-installer.ps1`, Inno Setup, per user, no admin prompt; CI builds
   `Ardia-Setup-<cpu>.exe` and installs and uninstalls it), every release ships them and refreshes the feed, and the
   app updates itself from it (Updates, below). Left: signing both.

# Ardia for phones (Expo)

One Expo app for both phones, replacing the SwiftUI iPhone app and the Compose Android app (issue #1556). On this
branch the old Android app is gone ("The old Android app, cleaned out" below); `main` keeps it until the merge.
Screens, app state and the data store are TypeScript; what has to be native is an Expo module wrapping the Kotlin and
Swift code that already exists. Both phones run it: Android and the iPhone.

## Layout

```
apps/phone/                 the app, and the root of its own pnpm workspace with packages/phone: Expo 58, React
                            Native 0.88.1, React 19.3, Reanimated 4.7, Worklets 0.13, Gesture Handler 3.3, Hermes V1
  android/                  the Android project, checked in (application id com.ardia.browser.android, minSdk 29,
                            arm64-v8a and x86_64)
  src/                      the Mac's folder rules (.agents/guides/conventions.md): components/ui, components/<feature>,
                            state/<domain>, platform, lib
  ios/                      the iPhone project, checked in (bundle id com.ardia.browser.ios, the SwiftUI app's,
                            iOS 26 and later, React Native's prebuilt core); iPhone only, so an iPad runs it as an
                            iPhone app
  scripts/gradle-locked     Gradle under one lock, so one Android build runs at a time
packages/phone/             @ardia/phone-native, the Expo module package
  src/                      the TypeScript side: PageView and its types
  android/                  the Kotlin side: the module (com.ardia.phone) and the engine it owns, the page engine
                            (com.ardia.browser), content blocking, the script runtime and sync, with their tests
  ios/                      the Swift side, pod ArdiaPhoneNative. It builds against ArdiaKit's ArdiaBrowser, so the
                            SwiftUI app and this app run one WebEngine and WebTab
```

`@ardia/core` is imported straight from `src/mobile.ts`; no bundle, no script engine.

The phone is its own pnpm workspace, apart from the Mac's, so the two apps can run different Expo and React Native
versions (decided 2026-11-15 for the move to Expo 58 and React Native 0.88, which the Mac can't follow: Expo 58 has no
macOS and react-native-macos stops at 0.83):
- `apps/phone/pnpm-workspace.yaml` holds `apps/phone` and `packages/phone`, with its own `pnpm-lock.yaml` and a
  hoisted `apps/phone/node_modules`. `@ardia/core` comes in as `link:../../packages/core`; it imports only `node:`
  modules. The root workspace leaves both out. Install with `scripts/agent/locked pod -- pnpm -C apps/phone install`.
- The phone's tests are its `node --test` files (`pnpm -C apps/phone test`). A screen, a gesture, motion or a look is
  proven on a real phone or a simulator (the owner, 2026-11-30: "we test on real phones and simulators").
- Nothing of the Mac's is on the phone's resolution path. Metro reads only `apps/phone/node_modules` and watches
  `packages/phone` and `packages/core`. TypeScript keeps symlinks (`preserveSymlinks` in both tsconfigs), so
  `packages/phone` is read through `apps/phone/node_modules/@ardia/phone-native` and its imports find the phone's
  modules; tests import it by that name, never by a relative path. `customConditions: ["react-native"]` and
  `moduleSuffixes: [".native", ""]` resolve types as Metro resolves code.
- Why not one workspace: with the hoisted linker one copy of `react-native` and `expo-modules-core` sits at the root,
  and whichever version pnpm picks is what `packages/phone` (whose React Native is a peer) and Expo's autolinking see.
  A Mac dependency change could flip it, and one install rewrote both apps' trees.

## The page view

`PageView` (`packages/phone/src`) is the page. Android backs it with `PageEngine` (`com.ardia.browser` in `packages/phone/android`)
(`DevelopmentWebViewEngine` over the system WebView today). The iPhone backs it with `WebEngine` and `WebTab` from
`packages/phone/ios/ArdiaKit` (WKWebView with the SwiftUI app's content blocking, popups, downloads and page requests),
in an in-memory tab store until this app takes over the SwiftUI app's data. Its tone is `PageTone.resolve` and
`ToneSampler` in ArdiaBrowser, the code the SwiftUI app's bar uses. The page takes iOS's edge swipes for back and
forward.

- Props: `pageId` (a page lives in the native engine under this id and survives remounts), `initialUrl` (loaded when
  the page is first opened), `toneInsets` (dp at the top and bottom to leave out when sampling the page's tone).
- Events: `onPageState` (`url`, `title`, `progress`, `isLoading`, `canGoBack`, `canGoForward`) and `onPageTone`
  (`top`, `bottom` as `#RRGGBB`, already resolved from theme colour, background colour and the sampled bands). Native
  sends both on one `onPageEvent` channel; the wrapper splits them.
- Handle: `loadUrl`, `goBack`, `goForward`, `reload`, `stopLoading`. `closePage(pageId)` ends a page.

**The page's edges on iPhone.** Under the bars with soft scroll edges (iOS 26 and later, `usePageSoftScrollEdges`), the page runs under the
status bar and the bottom bar the way Safari's does, with nothing painted over it: the web view's scroll view takes
UIKit's `.soft` top edge effect, and its bottom edge effect is hidden (owner, 2026-12-12: the blur hid text behind the
collapsed address pill and at the bottom of the tab cards' pictures, which are taken from the page), so the bar's
glass alone separates it from the page. `PageViewEdges.swift` still adds a bottom
`UIScrollEdgeElementContainerInteraction` to the bar (the view RN tags `pageBar`). On Android (and any platform without soft scroll edges), the opaque tone strip stays over the status bar; on iPhone it is gone from the live page,
the pager's neighbour cards and a pictured destination cover; a cover still showing a title face keeps it.
`env(safe-area-inset-*)` reads 0 on all four sides in portrait with the bar open or collapsed, as in Safari 26 on
the same simulator, because the page's layout viewport already starts below the status bar's obscured inset.
Pull to refresh uses the system's grey spinner and ends when the reload commits (`PullRefreshHold`), or when it
stops or fails first, or after 2 s if no load ever starts (counted natively as `usage_counts.pull_refresh_start_timeouts`,
never for private tabs). `isElementFullscreenEnabled` is on, so a page's `requestFullscreen()` takes the whole screen,
`page.fullscreen` hides the bar (counted natively on entry as `usage_counts.page_element_fullscreen_entered`, never for
private tabs), and a `.recovered` process outcome never clears an active fullscreen session.

**Page Zoom.** iPhone scales text, images and layout with `WKWebView.pageZoom`. Android keeps the per-site
level as text zoom (`WebViewPage.applyZoom`, `pageZoomScalesTextOnly`). WebView has pinch zoom and a viewport
zoom API (`zoomBy`), but no equivalent to `WKWebView.pageZoom` (#5711). Three ways to scale the whole page were tried:

- Rewriting the viewport meta fought pages that set or restored their own viewport.
- `useWideViewPort = false` with `setInitialScale` broke Capture more, and wide pages fell back to text zoom.
- CSS `zoom` on the root made scroll positions and element positions disagree on WebView 157. Infinite scroll
  stopped loading at 85% zoom, jump links landed 90–300 px off, and window-scrolled virtual lists went blank at 150%.

See [the first two designs](https://github.com/ardia-browser/ardia/issues/5711#issuecomment-7304925343),
[the WebView 124 and 157 measurements](https://github.com/ardia-browser/ardia/issues/5711#issuecomment-7397649488), and
[the CSS zoom branch at 09f8a3dfc3](https://github.com/ardia-browser/ardia/commit/09f8a3dfc3dd29d8b379317a552b9238dcc97028).

**Clear Browsing Data.** History follows the chosen time range on both phones. Android clears cookies and cache
for all time. `DevelopmentWebViewEngine.clearWebsiteData` uses `CookieManager.removeAllCookies`,
`SiteStorage.delete` and `WebView.clearCache(true)`. When Cache is chosen too, `SiteStorage.delete` waits for
`WebStorageCompat.deleteBrowsingData` where WebView offers `DELETE_BROWSING_DATA`, which also removes service workers,
Cache Storage and the network cache and says when it is done. Cookies and site data without Cache, and older WebViews,
use `WebStorage.deleteAllData`, which has no completion. `CookieManager` can clear all cookies or session cookies,
and `WebStorage` clears all storage or one origin. `clearCache` takes only a flag to include files on disk.
AndroidX WebKit's `Profile` gives each profile its own `CookieManager` and `WebStorage`. `WebStorageCompat` can
clear browsing data for a profile or a site. None of these APIs accepts a time range.
[CookieManager](https://developer.android.com/reference/android/webkit/CookieManager) ·
[WebStorage](https://developer.android.com/reference/android/webkit/WebStorage) ·
[WebView.clearCache](https://developer.android.com/reference/android/webkit/WebView#clearCache(boolean)) ·
[Profile](https://developer.android.com/reference/androidx/webkit/Profile) ·
[WebStorageCompat](https://developer.android.com/reference/androidx/webkit/WebStorageCompat)

**Clear data on exit** (#7229). Settings › General › Privacy has a switch, off by default and saved as
`privacy.clearDataOnExit`. With it on, leaving Ardia closes every tab in every space and every private tab without
archiving them, empties the Archive and Reopen Closed Tab, clears all history (and with it past searches), forgets
Night Shade verdicts and clears cache, cookies and site data for all time through the same `clearWebsiteData` both
phones use for Clear Browsing Data. Ardia then shows the start page, closing Settings, search, the library and sheets.
The code is shared in `src/state/privacy`.
- **Leaving.** On iPhone, `AppState` `background`, not `inactive` (Control Center, the app switcher). On Android,
  `pages.hostHidden`, sent from `HostVisibility` when the activity stops, since `AppState` reports `background` on
  every pause, a permission dialog or the passkey sheet included. A stop is not leaving while the activity is
  recreated (rotation, a theme or font change) or while Ardia waits for a result from an activity it opened itself:
  `BrowserActivity` routes `startActivityForResult` and `startIntentSenderForResult` with a request code of 0 or more
  through `HostTrips` (`startActivity` passes -1 and is not waiting for anything), so a page's
  file picker or camera, the sync folder picker and Drive sign-in, and the default browser request hold it off until
  Ardia resumes. An accepted Open in app prompt (`intent://`, `mailto:`, a store link) hands the person to another app,
  as Home does, and clears, the same as on iPhone, where opening another app sends Ardia to the background.
- **The mark.** The session is marked uncleared (`privacy.clearDataOnExitPending`) when the switch turns on, at launch
  and each time Ardia comes back, including a return before startup finishes. It is removed only after a clear on
  leaving has committed the tab removal to the database and the website data is confirmed gone, with no return in
  between. A failed tab write still clears the website data but keeps the mark, and so does an Android WebView without
  `DELETE_BROWSING_DATA`, whose `WebStorage.deleteAllData` has no completion (`confirmsWebsiteDataDeletion`), so the
  next launch clears again. Leaving twice in one session runs one clear, and turning the switch off cancels a
  departure still waiting.
- **The launch fallback.** A launch that finds the mark (killed while leaving, a crash in front, a failed clear)
  clears everything right after the tabs load and holds the app's start until the website data is gone: no interface,
  incoming link, launch scenario or page until then, or until 15 s pass (`LAUNCH_CLEAR_LONGEST_MS`), so a native clear
  that never answers can't keep Ardia from opening. A launch clear that didn't finish keeps the mark and says what
  is left: "Website Data Not Cleared" when site data failed or the 15 s ran out, "Tabs Not Cleared" when only the tab
  write failed. Leaving while the launch clear runs starts no second clear; once the 15 s run out, leaving clears
  again, and the hung clear, if it ever ends, neither counts nor touches the mark, and if it times out before website
  data deletion starts it never starts it (`clearWebsiteData` checks `stillCurrent` after forgetting Night Shade
  verdicts). A mark that can't be saved (`markFailed`, logged in lab builds) never stops startup; it stays unset and
  is tried again on the next return or launch.
- **What holds it off.** Leaving does not clear while a page's picker, camera, recorder or permission request is out
  (from the answer until the native call settles), or while Picture in Picture is on screen: a window already open,
  playing or paused, or, with automatic Picture in Picture on, a playing video in the page's native full screen that
  will float. Android's reports are native (`PictureInPicture.marked` and its media rule), so its answer is null and
  the reports decide. iPhone's come from the page script, so a page could claim a window, or post full-screen
  playback after a tap: leaving with any page media asks `WebMedia.pictureInPictureShown(automatic:)`. It answers yes
  when, with automatic Picture in Picture on, WebKit's own video presentation window is up
  (`WebVideoFloat.isPresentingWebVideo`), or when any frame that reports page media has a video in Picture in Picture
  or, with automatic Picture in Picture on, a playing one in full screen. It checks those frames in WebKit's
  `defaultClient` content world, calling the `Document.prototype`, `HTMLVideoElement.prototype` and
  `HTMLMediaElement.prototype` getters and `Document.prototype.querySelectorAll` directly, so neither a page's scripts
  nor a named element such as `<img name="pictureInPictureElement">` can answer for them. No answer within 1 s
  (`PICTURE_IN_PICTURE_ASK_LONGEST_MS`), an error or a no clears. The person
  can see and close that window. Background audio and inline video never hold it off, even with Keep playing in the
  background on: a page could loop a silent track to keep its session, so the clear runs and the playing page ends with
  it. The mark stays while the clear is held off, so the next leaving or launch clears.
- **Tests.** `exitClear.test.ts`, `launchRules.test.ts`, `appStateChange.test.ts`, `tabsState.test.ts`,
  `preferences.test.ts`, the JVM `HostVisibilityTest` and the device test
  `PrivatePagesTest.clearingSiteDataEmptiesCacheStorageBeforeItReturns`.

**Incognito on Android.** `DevelopmentWebViewEngine` checks AndroidX WebKit's `MULTI_PROFILE` feature before
opening a private page and gives it a separate WebView profile. System WebView added profiles in version 119.
AndroidX WebKit also requires WebView's multiprocess mode. When profiles are unavailable, Ardia shows
"Update Android System WebView for Incognito" with a link to the WebView's store listing.
[WebView 119 source](https://chromium.googlesource.com/chromium/src/+/refs/tags/119.0.6045.193/android_webview/support_library/java/src/org/chromium/support_lib_glue/SupportLibWebViewChromiumFactory.java#95) ·
[AndroidX WebKit 1.9.0](https://developer.android.com/jetpack/androidx/releases/webkit#1.9.0) ·
[AndroidX feature check](https://android.googlesource.com/platform/frameworks/support/+/androidx-main/webkit/webkit/src/main/java/androidx/webkit/internal/WebViewFeatureInternal.java#629)

**Scriptlets on iPhone and Android** (#4653, 2026-11-28; Android #5722, 2026-12-01). On iPhone the filter lists'
network and element-hiding rules compile into WebKit content rules (`FilterListConverter`); on both phones their
`##+js()` scriptlets run from `ScriptletTable` (Swift and Kotlin, held to the same test cases) as one page-world script
at document start, in every frame, as uBO's do; the script picks rules by each frame's own hostname. Only scriptlets
Ardia implements itself run (`ScriptletTable.supported`, written once in
`ArdiaBrowser/Blocking/Scriptlets/ardia-scriptlets.js`, which the Swift package ships as a resource and the Android
module adds as a Java resource folder in its `build.gradle`, for plain calls and `new`; nothing of uBO's GPL code ships in the app), and `trusted-*` ones are taken
only from uBO's own lists (`ublock-*`), never from added lists or My Filters, as uBO decides trust; a filter the
runtime can't carry out exactly (a `this` position, a `repl:`, `add:` or JSON value, an extra argument other than `condition`, such as `as`) is skipped, not guessed at. A `condition` regular expression that repeats a group whose length can vary (one holding `*`, `+`, `?`, a ranged `{m,n}`, a choice or a backreference, such as `/^(a+)+$/` or `(a|b)*`), the shapes whose matching time can grow exponentially with the argument a page passes, is refused when the page script starts, and so is one with the `v` flag, whose class strings and string properties vary too: that rule's hook is not installed (#5787). A condition written as a regular expression literal (`/…/` with known flags) that doesn't compile, flags included, installs no hook either, where uBO would match everything; any other condition, `/abc/z` included, is matched as plain text. The check is conservative, so it also refuses some harmless patterns, and a condition it accepts runs with no time bound; none of uBO's own conditions is refused. A list's scriptlets
follow its category's switch; `#@#+js()` exceptions, `~site` exclusions and `@@||site^$document` exceptions apply
across lists; a trusted site runs none (`ContentBlocker.apply`). uBO's `!#if` blocks are honoured for every rule on
iPhone, as a Safari-like uBlock (`ext_ublock`, `env_safari`, `env_mobile`, `cap_user_stylesheet`), so a Chromium-only
hook like dobreprogramy.pl's `RegExp.prototype.test` one never runs there. Android's WebView is Chromium, so its
`Preparser` reads them as uBlock on Chromium (`env_chromium` in place of `env_safari`), and only for scriptlet rules;
its network and hiding rules still ignore `!#if`. On Android the table is part of each list's compiled cache
(`CompiledListFile` format 7, checked again on read), merged by the category switches in `FilterEngine.scriptlets`,
and registered with `addDocumentStartJavaScript` for all frames before each navigation (`PageScriptlets`, from
`WebViewPage.prepareNavigation`, before a popup's WebView is handed over, and from the main-frame request for
navigations that skip `shouldOverrideUrlLoading`, such as a form POST or a redirect). That request waits at most 500 ms
for the main thread, which works out the script from the settings and lists of that moment and skips it after a newer
navigation; when the main thread is busier than that, the page starts under the previous registration and the change
reaches the frames and navigations that follow (logged as "main thread busy"). The request path is best effort:
WebView gives a request no navigation identity, so a request from a navigation that was just replaced can arrive after
the newer one was prepared and can't be told apart from it; the newer page can then start under the older request's
registration, and `onPageStarted` registers again for the page's own address and retires every request asked before
it, so frames and navigations after that are right. A request asked just before a page start is retired with the
rest, and its own page is put right by its own `onPageStarted`. Every live page registers again
when a switch, a trusted site (Incognito's own included) or the compiled lists change, so frames created after that
follow the new setting. A page bound for a trusted site gets it removed, a WebView without document-start scripts runs
none, and only a page that had it installed is counted. The first is `trusted-replace-argument`: allrecipes.com and the other People Inc sites
run an ad-recovery script that sees the blocked ads and serves them again through its own rotating hosts
(`*.stg.bend.owllotus.org` on 2026-11-28), showing the inline and sticky ads EasyList hides. uBlock Origin's lists stop
it with that scriptlet on `Element.prototype.setAttribute`, and with it the recovery never starts. Watch
`usage_counts.scriptlet_pages` on both phones.

**What the Codex review of 15 November changed** (Android).
- A page's picture is published by generation (`<stem>-<generation>-WxH.jpg`), so a newer capture always wins. Its
  decoded bitmap stays pinned in Fresco's cache under the file's URI until the JPEG lands, then
  `page.snapshotLanded` announces it. The tab's saved row keeps the last durable URI until then (fb35ea88d native,
  ddb3463ad JS).
- A closed page's pictures are cleaned up by the page's lifetime, not its id, so a reopened id never loses a live
  page's files (fb35ea88d).
- Android's camera, microphone or location dialog is raised only for the page on screen (activity resumed, page
  view at least half visible), one at a time, and a closed page's ask is dropped. An ask lost to activity
  recreation or a JS reload is asked again: the first answer wins, and one granted in the meantime skips the dialog.
  An unanswered request is sent again when JS reopens a page it was already watching (07fca2a67).

**Night Shade's timing on Android.** `night-shade.js` is added with `addDocumentStartJavaScript`, with the state for the
page's host baked in: `WebViewPage` removes the old script and adds one carrying the host, the mode and the site's
cached verdict (`light`: shade it, `dark`: it has its own dark look, or `unknown`) before each main-frame navigation
(`prepareNavigation`, which `loadUrl`, reload, back and forward, restores, and renderer navigations and redirects
through `shouldOverrideUrlLoading` all call), again in `onPageStarted`, when a site's verdict changes and when site
settings change. The script trusts the baked state only when its host matches `location.hostname`; otherwise (a POST,
a popup, a WebView without `DOCUMENT_START_SCRIPT`, which runs it at `onPageStarted`) it asks native over the
`ardiaPage` listener at document start, which answers `"<mode> <verdict>"`. With the mode on (Always, or Automatic
while the page sees a dark scheme) and the verdict `light`, the `#ardia-night-shade` style goes in as soon as `<html>`
exists (a `MutationObserver` on the document), before any of the page's scripts and before the first paint. With no
verdict, the page is measured when `<body>` exists (left alone while it has no background and stylesheets are still
loading, as on iPhone) and again as each stylesheet loads, then at `DOMContentLoaded` and `load`. A cached verdict holds
until `DOMContentLoaded`, then is measured again there and at `load`, so a redesigned site is corrected. When a
measurement from `DOMContentLoaded` on differs from what the page was given, the script posts
`nightShadeVerdict:light|dark` (accepted from the main frame only, keyed by its origin's host). `NightShadeVerdicts`
keeps it: for regular tabs in the site preferences (`nightShade.verdicts`, at most 400 hosts, the least recently used
dropped first, a use saved at most once a minute), for private tabs in memory until private browsing ends. Clear
Browsing Data with History forgets the verdicts used in its range (`forgetNightShadeVerdicts`). The iPhone does the
same in `WebEngine` and `NightShadeVerdicts.swift`; the measurement and the style are the same text on both
(`PageScriptsTest`). Tests: `NightShadeVerdictsTest` (cap, order, private, clearing), `PageScriptsTest` (the baked
script and the messages) and the device test `NightShadeStartTest` (an inline script at the top of `<body>` sees the
style on a second load of a light site, typed, reloaded or followed from a script; a dark site is learned and left
alone; a site that turned dark is corrected; Night Shade off shades nothing).

**Downloads a page builds itself on Android** (#4512). WebView hands `blob:` and `data:` links to the download listener
as addresses only Chromium can read, so `SystemDownloads` used to refuse them. A `data:` link is now decoded in Kotlin
(`DataUrls`: percent-encoded or forgiving base64, a 1,024-character header, at most 512 MiB). A `blob:` link is read
back from the page: `PageBlobs.script`, a document-start script in every frame, says `ardiaBlob:hello` over the
`ardiaPage` listener, remembers the `Blob` behind each `URL.createObjectURL` (kept 60 s after the page revokes it, so
`a.click(); URL.revokeObjectURL(url)` still saves; the newest revoked blob always, older ones only up to 64 MiB and 16
blobs) and reports an `<a download>` name when the link is clicked. For a
blob, native sends `fetch <token> <url>` to the frames of the blob's own origin (never to an opaque one); the first
frame that answers `start` with the size, type and name is bound, and native pulls 192 KiB base64 chunks one at a time
(`next`/`chunk`), writing them through the same MediaStore entry as a web download. Every frame asked hears `cancel`
when the request ends, a frame that answers an ended request is told `cancel` too, and the page drops a blob it was
sending after 60 s idle; a revoked blob pushed out by the caps is let go at once, not when its timer fires. A new top
frame replaces the old one, a frame says `bye` on `pagehide` and is forgotten, and since a frame can also vanish without
`pagehide` (an iframe rewritten with `document.open()` and removed), the cache never relies on `bye`: it holds 128 frames,
`fetch` goes to every known frame of the blob's origin, and when it is full the least recently heard-from frame of the
origin with the most frames goes first, so no origin loses its last frame until 128 origins are known (the top frame
is never dropped), and a page restored from the back-forward cache says `hello` again. Names are trimmed by whole
characters, keeping the extension, to what the bridge carries, and the type is sent as `type/subtype` only; a name or
type native still can't read leaves the download without it rather than stopping it. When the last private tab closes, the engine tells `SystemDownloads` before the
session stops being live; `SystemDownloads` marks the session ended under the lock its final check and publish hold,
so a private file is either published while its session lives or not at all. A blob no frame holds fails as
`server`, frames that never answer (5 s), a page that stops sending (15 s), goes away (`pagehide`), a closed tab and a
private session ending all end as `Failed`. Names: the link's `download` attribute, then the `File`'s name, then
WebView's guess with the extension of the blob's type. A download refused before it starts now says why in
`page.download`'s `failure` (`unsupported` for `blob:` with no frame to read it and other schemes,
`privateSessionEnded`). Tests: `DataUrlsTest`, `PageBlobsTest`, `PageBlobsScriptTest` (the real page script in node),
`PageMadeDownloadsTest` (with the shared hostile list), `SystemDownloadsSessionTest` and the device tests
`SystemDownloadsTest` and `PrivatePagesTest`.

`browser`'s `Omnibox.kt` (the ScriptEngine bridge) and `PageSurface.kt` (Compose) are left out of the module's build:
the Expo app calls `@ardia/core` itself and hosts the page's view natively.

## Passkeys on Android

Pages in Ardia can create and use passkeys through Android's Credential Manager, as Chrome's do (#5699).

- **How it works.** Every page WebView, normal and Incognito, is made in `DevelopmentWebViewEngine.createWebView`.
  Right after an Incognito page gets its profile, `PagePasskeys.allowForAnySite` sets
  `WebSettingsCompat.setWebAuthenticationSupport(…, WEB_AUTHENTICATION_SUPPORT_FOR_BROWSER)` when
  `WebViewFeature.WEB_AUTHENTICATION` is supported, and reads it back. In browser mode WebView takes a page's
  `navigator.credentials.create()` and `get()` to Credential Manager with the page's own origin, rather than the app's.
  WebView only passes that origin when the app holds `android.permission.CREDENTIAL_MANAGER_SET_ORIGIN` (a normal
  permission, Android 14 and later), which `packages/phone/android/src/main/AndroidManifest.xml` declares, as WebView's
  own shell and Chrome do.
- **Where the feature is missing** (an Android System WebView too old to offer `WEB_AUTHENTICATION`), nothing is set
  and pages behave as before: WebAuthn isn't offered to them.
- **Which providers answer.** Credential Manager hands the request to the providers the person turned on (Settings ›
  Passwords, passkeys & accounts). A provider only uses a browser's origin when the browser is on its list of
  privileged apps: it calls `CallingAppInfo.getOrigin(allowlist)`, which returns the origin only when the caller's
  package name and signing-certificate SHA-256 match an entry. A provider that doesn't list Ardia refuses before any
  sheet shows, and WebView rejects the page's promise within tens of milliseconds: `get()` with `NotAllowedError`,
  `create()` with `NotReadableError` ("An unknown error occurred while talking to the credential manager.", WebView's
  mapping of Credential Manager's `TYPE_NO_CREATE_OPTIONS`). The page stays usable, so its other sign-in options work.
  Seen on the POCO F4 (Android 14, WebView 157) on 2026-12-01 in a normal and an Incognito page, and in a normal page
  on an Android 16 emulator (WebView 133): Google Password
  Manager logged `rejecting asserted origin from app 'com.ardia.browser.android.dev'` and WebView's `CredManHelper`
  logged the failure.
- **Google Password Manager** uses Google's public list (`https://www.gstatic.com/gpm-passkeys-privileged-apps/apps.json`,
  73 apps on 2026-12-01, Ardia not among them). Getting on it takes Google's request form, linked from
  developer.android.com/training/sign-in/privileged-apps; until Google approves Ardia, Google Password Manager refuses
  Ardia's pages. 1Password and Bitwarden keep their own lists; each needs the same two values.
- **The values for those forms and lists** (read with `apksigner verify --print-certs` and `keytool -list -v`, not
  copied from elsewhere):

  | Build | Package | Signing certificate SHA-256 |
  |---|---|---|
  | Release (GitHub Releases, `android-release.yml`) | `com.ardia.browser.android` | `8A:B5:0E:90:D9:09:5D:F3:6A:0C:C7:EA:61:AD:AD:2B:DD:58:26:27:52:D2:9F:1B:83:D9:EA:69:62:41:98:BC` (the signer of `Ardia-1.0.3.apk`, and `RELEASE_SIGNER` in the workflow) |
  | Lab / debug (Ardia Dev, corex and CI lab APKs) | `com.ardia.browser.android.dev` | `FA:C6:17:45:DC:09:03:78:6F:B9:ED:E6:2A:96:2B:39:9F:73:48:F0:BB:6F:89:9B:83:32:66:75:91:03:3B:9C` (`packages/phone/android/debug.keystore`, alias `androiddebugkey`) |

  In the allowlist format providers read: `{"type": "android", "info": {"package_name": "com.ardia.browser.android",
  "signatures": [{"build": "release", "cert_fingerprint_sha256": "8A:B5:…:98:BC"}]}}`, and a second entry for the
  `.dev` package with `"build": "userdebug"` and the debug fingerprint.
- **Telemetry.** `passkey_entitled` rides on the daily `usage_counts`: true when the last page WebView made had browser
  mode on, false when the WebView lacks the feature, absent before any page was made. It says how the WebView is set
  up, not whether a password manager accepts Ardia. Native keeps it in the `ardia-page-passkeys` preferences with the
  WebView package and version it was read from (`PagePasskeys.noteEntitled`, written only when either changes), and
  `ArdiaPhoneSystem.passkeyEntitled` hands it to the daily set only while that is still the phone's WebView, so the
  send at launch never carries an answer from a WebView that was since updated, downgraded or switched.
- **Tests.** `PagePasskeysTest` (device): both profiles get browser mode, the app holds `CREDENTIAL_MANAGER_SET_ORIGIN`
  on Android 14+, and with the feature reported missing both profiles stay at `WEB_AUTHENTICATION_SUPPORT_NONE` and
  load pages. `SoftwarePasskeysTest` checks the test provider's keys.
- **The test provider.** The device-test app (`com.ardia.browser.test`, `src/androidTest`, never in the app) carries
  `TestPasskeyProvider`, a `CredentialProviderService` that lists only Ardia Dev with the debug fingerprint and answers
  create and get with a software P-256 key (`SoftwarePasskeys`). Install the device-test APK
  (`corex-test <commit> --device-build`), turn on "Ardia test passkeys" under Additional providers (on MIUI the page
  opens only with a package URI: `am start -a android.settings.CREDENTIAL_PROVIDER -d package:com.ardia.browser.test`),
  and register and sign in on webauthn.io in Ardia Dev. Its log tag is `ArdiaTestPasskeys`; each request logs the
  caller and the origin `getOrigin` returned. Turn it off and uninstall the test app afterwards. On the POCO F4 on
  2026-12-01, webauthn.io's server accepted the registration ("Success! Now try to authenticate...") and the sign-in
  ("You're logged in!") in a normal and an Incognito tab, with the system sheet titled "Create passkey for
  webauthn.io?" and the provider logging `origin=https://webauthn.io/`; the same held in a normal tab on an Android 16
  emulator (`sdk_gphone64_arm64`, WebView 133).

## Sync on Android

Sync is a native subsystem with its own script runtime; the app's JavaScript never sees the host functions,
keys, the phrase's entropy or sealed bytes. `@ardia/phone-native` holds the sync engine (`com.ardia.sync`) and its
script runtime (`com.ardia.shared`, `ardia_hermes.cpp`), and `ArdiaPhoneSync` (`packages/phone/src/sync.ts`) wraps `SyncController` whole:
status and the synced view as getters and events, connect and change folder with the system folder picker, sync
now, stop, the reset notice, device name, profile, send, pin to Mac, incoming sends. One controller owns every
cycle on its own thread; `MainApplication` is the `SyncControllerOwner`, so WorkManager's `SyncWorker` (every 15
minutes, and a flush after the app leaves the screen) runs it without React Native.

- **Runtime.** `ardia_hermes.cpp` builds against React Native 0.88's prefab Hermes V1 (`hermes-engine::hermesvm`),
  JSI and fbjni, the same Hermes line the Compose app ships (260318099.0.5), so the process has one Hermes and
  sync gets its own runtime instance. `libardiahermes.so` needs only the `libhermesvm.so`, `libjsi.so` and
  `libfbjni.so` the app ships. A store build defines `ARDIA_SCRIPT_QUIET`, so the sync script's `__log` writes
  nothing to logcat; a lab build logs it as `ArdiaJS`.
- **Bytecode.** `CompileSyncBundle` (`packages/phone/android/build.gradle`) compiles `ardia-sync.js` as it is, with
  `hermes-compiler`'s `hermesc` and `-Xes6-block-scoping`, as the Compose app does. It refuses to run unless
  `hermes-compiler` and React Native's Hermes (`sdks/hermes-engine/version.properties`) are both 260318099.0.5 and
  the `hermesc` binary matches its pinned sha256, so the bytecode always matches the runtime that loads it. The
  whole companion suite (`packages/sync/src/companion`) runs against the bundle first. Under React Native 0.81 the
  bundle went through Babel's class, block-scoping and async transforms because that Hermes rejected them; Hermes V1
  runs them natively, so the Babel step and its pins are gone. A lab build also compiles the runtime checks
  (`sync-runtime-checks.js`) and the results Node gives for them, which the lab compares with Hermes V1's on the phone.
- **The phone's data.** Sync reads the app's `browser.db` (`filesDir/SQLite`, written by expo-sqlite) read-only
  on its own thread: open web tabs, the 30 newest per profile, and visits grouped by address and profile. A
  missing database is an empty phone; one that cannot be read fails the cycle. The app never writes private
  tabs or their visits to it. Its tables are the Kotlin store's: `tabs`, `tab_state` and `visits` have the
  same columns and indexes, `PRAGMA user_version` is 1 in both and both use WAL. The differences: the Expo
  file adds a `preferences` table (the Kotlin app keeps preferences in SharedPreferences), Android's
  `SQLiteOpenHelper` adds `android_metadata` to the Kotlin file, and nothing marks a row as private in either
  file (the Kotlin app keeps private tabs in memory, the Expo app never writes them). The Kotlin `store`
  module's readers are not reused: `BrowserDatabase` opens the file to write and migrate, and `TabStore`
  answers sync from its in-memory state.
- **Sync's writes to the phone's data.** Tabs a Mac sent and history a Mac removed go to an inbox file next to
  the sync state (`noBackupFilesDir/PhoneSync`), written whole and renamed into place, until the app applies
  them to its store (`sync.inbox()`, `sync.inboxApplied(ids)`, the `sync.inbox` event). Visits waiting to be
  removed are left out of what sync reads, so they never go back to the Mac. On iPhone the inbox is read and
  acknowledged on the module's queue, never the main thread, and remembers the last 1,000 applied keys as an ordered
  set.
- **Sync reads `browser.db` off the main thread.** Each iPhone cycle opens its own read-only connection inside one
  `@concurrent` call (`PhoneBrowsingSource.read`), so the snapshot transaction never spans an `await`. The busy
  timeout is 250 ms; a busy or locked database skips the pass without stalling sync, and the pass is tried again
  after 2 s, up to three times.
- **One SQLite engine for `browser.db`.** expo-sqlite bundles its own SQLite (`exsqlite3_*`) and the app's JS keeps
  `browser.db` open through it, so native code reads the file through that same engine: on iPhone
  `SQLiteEngine.expoSQLite` (sync's `PhoneBrowsingSource`, Spotlight and Shortcuts' `TabRecords`), on Android
  `ExpoSqliteBrowserRows` over `ExpoSqliteConnection`. A second engine in the process can't see the first one's file
  locks: it resets the WAL index the first has mapped and the app dies with SIGBUS (the iPhone crash on reopening the
  app, 0.2.47 and 1.0.1). `apps/phone/scripts/one-sqlite-engine.test.mjs` fails on any other use of the system SQLite.
- **Lab.** The page lab's Sync button connects with a typed phrase and a picked folder and shows the status and
  the synced view's counts. The regular Sync With Mac settings also offers Google Drive in Android lab builds.
  The Mac must first start a Drive sync with the same Google account. See [Google Drive storage](../../packages/sync/sync.md#google-drive-storage)
  for connection recovery and file handling. Runtime checks runs semantic fixtures (closures in loops, microtask order around a
  host call, sort stability, Map and Set order, large integers, string comparison) in a second sync runtime and
  prints `PAGELAB PASS` or `PAGELAB FAIL` per check against Node's results from the build.

#### Sync tester script (lab build, a Mac with sync on)

Watch `adb logcat -s PAGELAB ArdiaJS` throughout. Each step passes when the app keeps working, the status
says what happened, and no tab or removed visit is lost or shows up twice.

1. **Connect.** Sync › connect with the Mac's phrase and its folder. Status reaches `updated`; the view lists
   the Mac, its profiles and its tabs.
2. **Runtime checks.** Every check prints PASS.
3. **Next profile.** Each tap moves `›` to the next profile, and `shown` follows it.
4. **Two runtimes under teardown and reload.** Tap Runtime checks, and while it runs tap Sync now; then reload
   the JavaScript (debug build: `r` in Metro; release: kill the app with `adb shell am kill` after leaving it).
   Repeat three times. Sync keeps cycling, the checks still pass, and nothing crashes (`adb logcat -b crash`).
5. **A slow or revoked folder.** Point sync at a folder on a provider that lags (a cloud drive's folder with
   the phone on a slow network): status shows `updating`, then `updated` or `stalled`, never a hang past a
   minute. Then revoke the grant (Settings › Apps › Ardia › clear the folder permission, or remove the folder in
   the provider): status turns `needsFolderAccess`, and Change folder recovers it.
6. **WorkManager with the app process dead.** Make a change on the Mac, leave the app, run
   `adb shell am kill com.ardia.browser.android.dev`, then
   `adb shell cmd jobscheduler run -f com.ardia.browser.android.dev <job id>` (ids from
   `adb shell dumpsys jobscheduler com.ardia.browser.android.dev`). Open the app: the change is there before the
   first foreground cycle, and the inbox holds any tabs the Mac sent.
7. **Stalled age.** Turn on airplane mode and wait three minutes: the status reads `Last synced N minutes ago`
   and N moves each minute.
- **Scanning the phrase.** The module's own `ScanView` (`scanner`, `@ardia/phone-native`) scans the Mac's QR code
  with the Compose app's CameraX and ZXing code and hands the text to `sync.connect`; expo-camera and its ML Kit are
  gone (00b9064e9). It asks for the camera again once a one-time grant has expired (d8460729e).

## Passwords on Android

The desktop's saved passwords fill in Ardia's own tabs on Android, private tabs included, after the fingerprint, face
or screen lock (#5701). The owner decided the scope on 2026-12-01: **Android fills only inside Ardia.** Ardia is not a
system autofill service or Credential Manager provider and never appears in the system picker, because Android has
one autofill slot and an Ardia service that answers only Ardia would take the user's Google or Bitwarden autofill away
from every other app. The user's own autofill service keeps working in Ardia's pages; nothing sets
`importantForAutofill` to no on the WebView.

- **The switch.** Settings › Passwords › Fill Passwords from Your Desktop, off by default (`LoginStore.switchedOn`,
  the `ardia-logins` preferences). Shown only where sync is offered and on. It needs a WebView with isolated JavaScript
  worlds (`JS_INJECTION_IN_FRAME_AND_WORLD`); without one the row says the feature isn't supported and nothing is
  kept. Turning it on needs a screen lock the device check can prove (Android 11+: `BIOMETRIC_STRONG |
  DEVICE_CREDENTIAL`; Android 10: a strong biometric); without one the switch stays off and the row asks for one.
  `ArdiaLogins.setEnabled(on)` is the app-owned switch on both phones. The switch is the saved
  preference and nothing else (`LoginSwitch`): whether this phone can fill at all is its own input. Both `commit()`
  results are checked. An off that can't be saved still reads off in this process (`offNotSaved`), revokes, tells JS,
  and is saved again on every state read and on returning to the foreground; an on that can't be saved stays off and
  says so. When cleanup can't delete the files or the key pair (`leftOnPhone`), Settings › Passwords shows "Passwords
  Are Still on This Phone" with a Remove Passwords row that retries the cleanup (`ArdiaLogins.removeFromPhone`), and
  after Stop Syncing, when the Passwords page is gone, the Sync page shows the same notice and row. Remove Passwords
  also turns the switch off (the notice says so), so a successful cleanup isn't followed by the passwords being fetched
  again. When the device check can't be asked right now (`BIOMETRIC_ERROR_HW_UNAVAILABLE`), the row says to try again
  later (`lockUnavailable`) instead of asking for a screen lock the phone already has.
- **What the phone keeps.** Nothing is decrypted or copied ahead of time. The phone keeps the sealed records the
  current view lists, plus one way to open them, in one directory of credential-encrypted storage
  (`noBackupFilesDir/Logins`, `LoginFiles`):
  - `index`: the eligible logins (record id, owner, profile name, origin, username and the sealed value as the
    desktop wrote it) with the activation and connection they belong to. It holds no password in the clear, and the
    sync replica on the phone already stores the same seals. Rows are charged as the companion charges them
    (`logins.ts`): origin, username and seal by their JSON-escaped bytes (quote, backslash and slash 2; control
    characters, U+2028/2029 and lone surrogates 6), at most 5,000 rows and 4 MiB, a username of at most 512 escaped
    bytes, a Base64 seal of at most 8,192 characters, an owner of at most 128 escaped bytes, a profile name of at
    most 384 escaped bytes. The file is read back capped at the companion's `MOST_INDEX_BYTES` (4 MiB + 5,000 × 640 +
    1,024), so any list the companion emits fits, and each row is checked again as on write. A row is eligible exactly
    when the companion would emit it: any owner the desktop writes (a short sync id), any username of at most 512 escaped bytes (hidden characters
    included; the picker shows them as U+FFFD), so no row the companion budgeted is dropped
    (`LoginIndexTest.aMixedListIsEligibleExactlyAsTheCompanionEmitsIt` runs one list through the companion's own
    `viewLogins` and then through Kotlin). Lone surrogates are written as `\u` escapes, which cost the 6 bytes they are
    charged. Record ids, row digests and the key binding hash each string's UTF-16 code units, so two usernames that
    differ only by a lone surrogate stay two rows (`LoginIndexTest.usernamesThatDifferOnlyByALoneSurrogateStayTwoRows`)
    (`LoginStoreTest.theWorstCaseListTheCompanionCanEmitFitsTheIndexAndReadsBack`). Files are opened without
    following links, must be regular files, and their size is taken from the open channel.
  - `key`: the sync core's `password-key` (the HKDF-derived key `SyncKeys` opens seals with), wrapped with RSA-OAEP
    (SHA-256, MGF1 with SHA-1, stated on both sides as `SyncKeys.KEY_WRAP_PARAMETERS`) by the public half of a Keystore
    key pair. The wrapped plaintext is the 32-byte key followed by a 32-byte binding (a hash of the activation and the
    connection id), and a fill refuses anything that isn't exactly that. `SyncKeys.wrapPasswordKey` is the only place
    that sees the raw key on the way in; callers get the wrapped bytes.
  - `state`: the activation (a random id), the connection (id and transition) and the digest of the index content. It
    is written last. Missing, unreadable or malformed means no offers and no fills. A good `state` is trusted only
    after the set it commits checks out, once per process: `index` parses, belongs to this activation and connection
    and matches the digest, and `key` is well formed (a 256-byte wrap) and belongs to the same activation and
    connection. A damaged set is revoked, and the next view activates again
    (`LoginStoreTest.aDamagedIndexOrKeyFileUnderAGoodStateIsRevokedAndTheSameViewActivatesAgain`).

  The Keystore key pair (`KeystoreLoginKeys`, alias `Ardia Logins Key/<activation>`, RSA-2048) needs the user for
  every use of its private key: Android 11+ `BIOMETRIC_STRONG | DEVICE_CREDENTIAL` through a `BiometricPrompt`
  `CryptoObject`, Android 10 a strong biometric. A new fingerprint does not invalidate it on 11+ (the screen lock stays
  a way in); removing the screen lock does, and that is a revoke. On Android 15+ it also needs the device unlocked
  (`setUnlockedDeviceRequired`); on 12–14 that is left off, because before Android 15's Keystore rework such keys stay
  sealed after an unlock that doesn't release the keyguard's keys (a class 2 face unlock, Smart Lock), so a fill could
  fail right after a valid device check.
- **No refresh path.** Any change in the eligible set is a new activation: revoke, then a new activation id, a new
  key pair, wrap the key, write `key`, then `index`, then `state`. A view whose digest equals the one in `state`
  changes nothing. A crash before `state` is written leaves nothing fillable, and the next pass starts over. A failed
  activation means no passwords until the next successful pass, never the previous list.
- **Who decides.** One owner, `LoginStore`, makes every decision under one in-process lock, by one rule table
  (`LoginRules.decide`, tested row by row in `LoginStoreTest.theRuleTableDecidesEveryInput`), the same shape as the
  iPhone's:
  - switch: `on` or `off`, the saved preference only;
  - capability: `ready` (sync offered and a WebView with isolated worlds), `notReady`, or `unknown` when a probe
    throws (a WebView feature probe that throws is `unknown`, never `notReady`);
  - lock and key: `ready`, `notReady` or `unknown` (a screen lock the device check can prove, and this activation's
    key pair present and not invalidated; a read that throws, and `BIOMETRIC_ERROR_HW_UNAVAILABLE`, are `unknown`;
    `DeviceConditions` maps the platform's answers and is tested as built, not with injected readiness);
  - connection: unconfirmed at launch until the sync service names one, then the current sync connection's id (the
    device id) with a transition (`LoginConnection`), or none while sync is off, stopping, resetting or switching;
  - view: `unread` (no current view from this connection yet, including the startup cache) or `current`;
  - the store: `none` (no `state`, or a malformed one), `unreadable`, `damaged` (its committed set doesn't check
    out), or bound to the connection id in `state`.

  | Connection | Store | Switch | Capability | Lock and key | View | Decision |
  | --- | --- | --- | --- | --- | --- | --- |
  | unconfirmed | any | any | any | any | any | hold: offer nothing, delete nothing |
  | none | any | any | any | any | any | revoke |
  | set | bound to another connection, or damaged | any | any | any | any | revoke |
  | set | any | off | any | any | any | revoke |
  | set | any | on | notReady | any | any | revoke |
  | set | any | on | any | notReady | any | revoke |
  | set | any | on | unknown | ready or unknown | any | hold: change nothing |
  | set | unreadable | on | ready | any but notReady | any | hold: change nothing |
  | set | any | on | ready | unknown | any | hold: change nothing |
  | set | none, with leftovers (files or key pairs) | on | ready | ready | any | revoke |
  | set | none, or bound to it | on | ready | ready | unread | hold |
  | set | bound to it, same digest | on | ready | ready | current | hold |
  | set | none, or bound to it with another digest | on | ready | ready | current | activate |

  After a revoke the same pass decides again, so a new connection with a current view activates at once. The
  observation itself revokes: a pass, a foreground check or a report that finds the switch off or the lock gone
  revokes there, it doesn't wait for another sample. A transient read error never deletes. Going to hold with nothing
  published tells JS once, so Settings never keeps an old count.

  **Transitions.** Every change of where sync reads from goes through the store's transition counter, under the
  store's lock. Ending a connection (`endConnection`) bumps it and revokes in one step; naming a connection
  (`session`) is accepted only if it carries the current transition. Stop Syncing asks the sync service to stop and
  then ends the connection at once, off the main thread, before it waits for the sync thread; it runs beside the
  sync queue on purpose, so a long cycle can't delay the revoke, and it is safe there because every later publish is
  checked against the counter in the same locked step. Connect, Change Folder and Start Over read the counter before
  they read the stop flag, and end the connection only if the counter hasn't moved (`endConnection(after = seen)`);
  otherwise they stop and change nothing. App start names its connection with the counter it read first. So a task
  that began before a Stop can neither revoke a newer session nor publish its own
  (`LoginStoreTest.aSessionNamedBeforeAStopIsRefusedEvenWithTheSameId`,
  `SyncServiceLoginsTest.aStopThatLandsAfterConnectReadTheStopFlagRefusesConnectsRevokeAndItsSession`). Connect and
  Change Folder check the phrase and the folder before anything ends: a folder without this sync, or with another
  one, leaves the working logins offered (`SyncServiceLoginsTest.aFolderThatIsntThisSyncLeavesTheWorkingLoginsOffered`).
  Inside the transition, Change Folder reads the new folder again before anything is saved or released, keeps the old
  storage and grant until that read succeeds, and puts the old storage back if saving fails
  (`SyncServiceLoginsTest.aChainThatDisappearsBetweenTheCheckAndTheMoveLeavesTheOldFolderInPlace`). Once asked, Stop
  Syncing runs to the end even if its caller is cancelled, so the stop flag it sets is always cleared
  (`SyncLoginsTest.aStopWhoseCallerIsCancelledWhileItRevokesStillRunsToTheEnd`). If Change Folder fails after its
  revoke, the old engine keeps its storage, forgets the view it last sent
  (`companionForgetView`) and gets a new connection, so its next cycle re-emits and re-activates
  (`SyncService.afterFolderChange`). Checked in `SyncService`: `start`, `connect`, `changeFolder`, `acknowledgeReset`,
  `stopSyncing`, `startOver` and `resetFromElsewhere`. Every
  pass captures the generation before it reads the view and is dropped if a revoke moved it meanwhile; the switch,
  lock and key are read under the lock, never before. A sync cycle carries the login connection it started under,
  and only a cycle of the current connection that delivered a view ends the wait for one. The companion sends a view
  only when it differs from the last it sent, so Change Folder (same engine, new storage) makes it forget the last one
  (`companionForgetView`) before the first cycle on the new storage, and that cycle always sends a view; a new engine
  (connect, Start Over, app start) starts with empty memory. Every sync
  transition and every cycle run one at a time on the sync thread, so no cycle is in flight across a transition.
- **Revoke** runs under the lock: forget what is offered, delete every `Ardia Logins Key/…` alias (after which the
  wrapped key is useless whatever the files say), delete `state`, `key`, `index` and anything else in the directory,
  fsync the directory; that also removes a stranded `.partial`, and every activation starts with a revoke. Every
  step's result is checked; an error is not taken for "missing". A revoke that can't finish returns failure, is
  counted (`passwords_store_failed`) and Settings shows "Passwords Are Still on This Phone" with its retry until one
  succeeds; it is also retried at app start, on returning to the foreground and on every pass. Revoke waits for the
  lock, however long, and never times out: there is one process, so it returns only after a fill or an activation in
  flight has finished or been refused, and nothing fills or publishes after it returns
  (`aRevokeWaitsForAFillInFlightHowEverLongAndTheFillIsRefusedAfterIt`, `anActivationInFlightCantPublishAfterRevokeReturns`).
  It is never called on the main thread. What holds the lock is short and waits on nothing: a fill's final step (read,
  unwrap, open, post to the WebView) and an activation (key pair, wrap, three writes). Counts are queued with the
  consent window of the moment they happened and sent after the lock is released, never inside it. A revoke that finds no
  alias and no file changes nothing and tells JS nothing, unless it ends an offer or a failure: Settings reads the
  state on every change and that read reconciles, so a revoke that always announced itself fed itself (found on the
  emulator after Stop Syncing: a thousand revokes in ten seconds). A revoke that fails again after a failure likewise
  tells JS nothing new and isn't counted again; only the change from done to failed, or failed to done, is announced
  (found the same way when cleanup was forced to fail: 3,794 failed retries in 40 seconds).
- **Filling.** On tap, `BiometricPrompt` authorizes this activation's private key (outside the lock). Then, under the
  lock and inside one synchronous function that owns the key bytes from unwrap to wipe (`LoginStore.dispatch`): reread
  `state`, require the activation the offer was made in, require the picked row still in that activation's index,
  read `key`, unwrap and check the binding, open that one sealed record with the password key, check its origin and
  username, recheck the page, hand it to the isolated world, wipe the password and the key. A pick is valid only for
  the activation it was made in, and only with a key authorized for that activation. A key file that is gone or
  malformed, a wrap that won't unwrap or is bound elsewhere, or a seal that won't open is counted then
  (`passwords_open_failed`), tells the user the fill didn't work, and marks the activation bad: it is revoked and the
  same view activates again. The backoff is per activation: an activation that came from a rebuild and never filled
  isn't rebuilt again for 10 minutes, so a phone that keeps failing doesn't loop, while an activation that filled
  gets its own rebuild. A state file that is gone or malformed at fill time takes the same path; one that can't be
  read right now changes nothing. A row whose seal isn't a well-formed password envelope (version byte, nonce, tag)
  stays in the index, as the companion budgets it, but is never offered. A key that needs the user again changes
  nothing, including when the platform wraps that error (an auth-per-use RSA key fails at `doFinal` with
  `IllegalBlockSizeException`, caused by a Keystore error that requires user authentication).
- **Plainly:** a password already handed to the page cannot be recalled. During a fill the app briefly holds a key
  that can open any synced password; it lives inside one function and is wiped. Android's sync already derives that
  key in the app process, so this adds only the fill path.
- **Filling.** The fill script (`PageLoginScript`) and its `ardiaLogins` bridge live in an isolated JavaScript world,
  so the page's scripts can't see the bridge, replace the prototypes it uses or read its messages. It runs only in the
  main frame of an https page; native also drops a report whose `isMainFrame` is false. A focused login field is
  reported as `loginField:{"t":<the document's random token>,"f":<a fresh field id>,"p":<password field>}`. The field
  id is minted in the isolated world for each report and bound there, weakly, to that password field, its username
  field and form; a later report never rebinds an id. The offer, the prompt, the picker and the fill message all carry
  it, and the world fills only the elements bound to it. Native checks the main frame, the committed origin and that
  the page is shown and in front before a report is charged to the rate budget; a report from a hidden or background
  page, or any report while a fill is in progress, is ignored, and with the switch off a report starts no
  reconciliation. Native takes the origin itself: the tab's
  committed URL parsed with the storage rule (`PageOrigin.ofUrl`). When the published index holds logins for exactly that
  origin, the page view shows a native **Fill password** chip (a button, 48 dp) with no username. Navigation start,
  redirect, commit and error, a tab switch, detaching the view and leaving the app clear the chip and cancel a running
  device check. On tap: `BiometricPrompt` (its subtitle is the serialized origin, port included), then a picker
  (username · profile) in the app's dialog style when there are several; the page identity, its visibility and the
  committed origin are checked again before the picker and before the hand-off. The offer carries the activation it
  was made in; if the list changed before the tap, the chip is offered again with the current list instead of
  prompting. The authorized key is dropped when the picker is dismissed and when the activation changes, which also
  cancels a fill in progress. In the isolated world the values are written only if the bound fields are still
  connected, in the same document and form, still a current-password field (and a username field), visible and still
  focused, and the username field must be a text, email or tel input; both values are set first and only then are
  `input` and `change` dispatched, so no page handler runs between the check and the last write. Every write runs in
  a `try` whose `finally` clears the fill flag and always answers, so a write that throws (a username swapped to a
  file input) refuses and the script keeps listening. A report while the switch is off spends no rate budget; the
  dedupe key includes the field id; the offer counts what the picker will show (at most 50); a late activation
  notice can't clear a newer offer; and after the lock recovers, a focus report reconciles and re-offers. The world answers `loginFilled` or `loginFillRefused`; only `loginFilled`
  counts as a fill. `PageLoginsWorldTest` proves this in a real WebView against hostile pages, on the real fill path
  (the prompt and picker stubbed): a second password field focused by the page during the prompt or the picker gets
  nothing, and a page that retypes or rerenders the form on the username's `input` event sees both values already
  written.
- **Saving a login.** Nothing is posted until native arms the script's instance in that document. The isolated
  world asks with `loginSaveHello:{"t"}` once the document has a password field (at `DOMContentLoaded`, as fields
  appear, and again at `load`) and on a trusted focus in a field whose scope holds exactly one usable password field,
  so a prefilled form submitted without a focus is still seen. Native answers `loginSaveArm` on the bridge only when
  the tab isn't private, the fill switch, Offer to Save Passwords (on until turned off) and a live sync engine are
  on, and the committed origin isn't on the never list. When any of that ends (the setting or filling turned off,
  Never for a site, sync stopped or reconnected), native posts `loginSaveDisarm` to every armed page, wipes its
  pending submission and dismisses a prompt whose sync engine or login connection is gone. An armed world watches
  trusted form `submit`s, Enter in a password field and clicks on a submit control that has a form. A field is usable
  when it is connected, not disabled, has client rects and its computed visibility isn't `hidden` or `collapse`;
  fields are scoped by form owner through the `HTMLFormElement.prototype.elements` getter captured at start (so an
  input named `elements` can't hide them and `form="…"` inputs count; a formless field scopes to the document's
  inputs with no form owner), and the scope must hold exactly one usable password field. The username is the last
  usable text, email or tel input before it that isn't `autocomplete="one-time-code"`. The world reads values with
  the value getter it captured at start, drops empty passwords, passwords over 4,096 UTF-8 bytes and usernames over
  512, and reports once per submission as `loginSubmit:{"t","s","u","p"}`. Native drops private tabs and subframes,
  takes the origin from the committed URL, checks eligibility and that the token is the one it armed before reading
  the password out of the message (`LoginSubmits.parse`, which also refuses a username the iPhone's mirror refuses:
  over 512 JSON-escaped bytes, or holding a control, format other than the zero-width joiner, line or paragraph
  separator, surrogate, private-use or unassigned character), and allows 5 submissions per 10 s per document; a
  submission over that budget also wipes the older one. It keeps only the latest submission per tab, in a
  `CharArray` zeroed when it is decided, replaced, after 60 s or when the tab's WebView goes. It decides on the next
  confirmed commit of a new main-frame document within 60 s (the navigation listener's completed navigation that
  committed a non-error document, or `onPageCommitVisible` where the WebView has no navigation listener), or when the
  world reports the password field gone 1, 2.5 or 5 s after the submission (`loginSubmitGone`, matched to the pending
  submission and never charged to the budget), and only while the tab is shown and the app is in front. A navigation
  start or redirect only dismisses a shown prompt. Off the main thread, native reads the tab's row: its profile, or
  the selected profile when the row's profile is empty; a missing row or a failed read gives no prompt. It takes that
  profile's data owner, seals the password with the sync password key (`SyncKeys.sealPasswordChars`, deterministic)
  and compares it with the mirrored rows for exactly that origin and owner: the same username and seal asks nothing,
  the same username with another seal asks **Update Password?**, anything else (or no readable index) **Save
  Password?**. The dialog, in the app's style, shows the origin and the username (or "No username"), with Save or
  Update, Not Now, and on Save only Never for This Site; dismissing is Not Now, and a new navigation, a tab switch or
  leaving the app drops it. Save runs only if the sync engine and login connection that sealed it are unchanged
  (otherwise nothing is saved or counted). It sends the seal, origin, username, profile and the owner it decided
  against to `companionSaveLogin`, asks for a cycle and waits, off the main thread and for at most 30 s, for the next
  cycle to finish. Only when the synced view then holds exactly that seal for that owner, origin and username does it
  count a save or update; a refusal, a failed or late cycle, or another value winning counts a failure and shows
  "Ardia couldn't save this password." once. Never adds the origin to a local list (at most 500, oldest dropped, in
  `ardia-logins` preferences with the switch); Settings › Passwords can clear it. Preference writes run one at a time,
  and a write that can't be saved puts the previous value back, so a failed Clear keeps the list and a failed
  turn-on stays off; two exceptions, for privacy, hold for this session only: a failed turn-off of Offer to Save still
  reads off, and a Never that couldn't be written still applies, uncounted. Neither setting syncs. The plain password
  never reaches React Native or the companion script.
- **Permission.** The device check needs `USE_BIOMETRIC` (declared in `packages/phone`'s manifest,
  `LoginsManifestTest`); without it `BiometricManager.canAuthenticate` throws, so the check fails closed.
- **Telemetry.** `passwords_mirrored_bucket` (the index length, bucketed) and `autofill_provider_enabled` (the
  switch) on `app_launched`, only while sync is on; daily counts `autofill_fills_suggestion` (one login, filled from
  the chip), `autofill_fills_list` (picked from several), `autofill_auth_cancelled` (the user cancelled),
  `autofill_auth_failed` (the platform refused or failed), `passwords_open_failed` (counted at fill time),
  `passwords_store_failed` (an activation or a revoke that couldn't finish), `passwords_save_offered` (a save or
  update prompt shown), `passwords_saved`, `passwords_updated`, `passwords_save_never` and `passwords_save_failed`
  (refused, thrown or no engine). Never a site, username or per-site count, and nothing from a private tab.
- **Limits.** The page's own scripts on that origin can read the filled fields after the fill, as with any fill.

## System entry points on Android

The Expo app has the Compose app's entry points, beside the iPhone's:

| iPhone | Android |
| --- | --- |
| Default browser and http/https links | the browser role and `VIEW` intent filters for http, https and `ardia://` |
| Home Screen widgets (search, the Mac's tabs) | Glance widgets: Search, and Your Mac's Tabs where sync is offered |
| Lock Screen widgets | none |
| Control Center controls: Search, Voice Search, New Incognito Tab | Quick Settings tiles: Search, Voice Search, Incognito Tab, each opening what its launcher shortcut opens, after an unlock on a locked phone |
| Home Screen quick actions | app shortcuts: Search, Voice Search, New Incognito Tab, and Open Synced Tabs where sync is offered |
| Share extension | a share target (`ShareActivity`): Open in Ardia, Search in Ardia, and Send to Your Mac where sync is offered |
| Open in Ardia action | the same share target, and Search in Ardia in the text selection menu (`PROCESS_TEXT`) |
| App Intents and Siri phrases | `WEB_SEARCH` intents; no assistant phrases |
| Spotlight for open and archived tabs | no documented way for a sideloaded app to publish tabs to Pixel system search on Android 15 or 16 (#5712) |
| Handoff of the current page | none: Android has no counterpart |

**Open and archived tabs in system search.** We found no documented route for a sideloaded app to publish tabs
to Pixel system search on Android 15 or 16. AppSearch's `setSchemaTypeDisplayedBySystem` and
`setPubliclyVisibleSchema` control read access. The launcher still has to read the schema and show its results.
The global AppSearch read permission is `internal|role`. Chrome publishes `builtin:WebPage` documents, and Google
documents system tab search only for selected Samsung tablets. Google's Pixel guide describes the home-screen bar
as web search. Dynamic shortcuts are capped.
[AppSearch schema visibility](https://developer.android.com/reference/android/app/appsearch/SetSchemaRequest.Builder) ·
[AOSP search permissions](https://github.com/aosp-mirror/platform_frameworks_base/blob/android16-release/core/res/AndroidManifest.xml#L8472-L8485) ·
[Chromium's AppSearch schema](https://chromium.googlesource.com/chromium/src/+/main/chrome/browser/auxiliary_search/java/src/org/chromium/chrome/browser/auxiliary_search/AuxiliarySearchDonor.java#89) ·
[Chrome tab search](https://support.google.com/chrome/answer/16191646?hl=en) ·
[Pixel search](https://support.google.com/pixelphone/answer/15629302?hl=en) ·
[Shortcut limits](https://developer.android.com/reference/android/content/pm/ShortcutManager#getMaxShortcutCountPerActivity())

Where it can be shared, it is the app's own code:
- **Launcher entry.** The real activity is `BrowserActivity`. `.MainActivity` is an `activity-alias` of it, the
  default app icon's launcher entry, keeping the old name so home-screen icons and pinned shortcuts survive the
  update; each other icon is a disabled alias, `.icon.<Name>` ("App Icon"). Aliases carry only the launcher filter
  and the static shortcuts, and everything else starts `BrowserActivity`. The `am start -n …/MainActivity` commands
  in this file fail on a phone whose user picked another icon: start `…/BrowserActivity` there.
- **Links.** `BrowserActivity` hands every intent to `PhoneSystemLinks` (`@ardia/phone-native`), which maps it to
  a `SystemLink` with the Compose app's `SystemLink` parser and queues it until the app listens
  (`system.initialLink()`, `system.addLinkListener`). http and https `VIEW` (default browser) is `open`, source
  `web`; `ardia://` from widgets and the tile is its kind, source `system`, and from launcher shortcuts, source
  `shortcut`; `WEB_SEARCH` and `PROCESS_TEXT` (Search in Ardia on selected text) search, or open a web
  address, source `intent`; `SEND` text opens its first link or searches the text, source `share`. A link is
  delivered once, not again on recreate or from Recents, and a new activity drops links an earlier one left
  untaken (50824c133). `system.setHidesFromRecents(hidden)` is the Compose
  app's Recents screenshot and `FLAG_SECURE` handling, for the screens to call while a private tab shows.
- **Default browser.** `defaultBrowser` uses the Compose app's `AndroidSystemActions` (`RoleManager.ROLE_BROWSER`).
- **Tiles, widgets and shortcuts.** The Quick Settings tiles (`ArdiaTiles.kt`: Search, Voice Search, Incognito Tab), the Compose app's Glance widgets (Search, Your Mac's Tabs)
  and `SystemSnapshots` compile in place in the Expo app, with its `res-system` resources and a small
  `ardia-design` library for `ProfileLook`, `Monogram` and `Colors`. `SystemExport` writes the widgets'
  snapshot from the wrapped sync controller, as the Compose app does; demo mode feeds no widgets.
- **Not ported.** Nothing: the share sheet (Open, Search, Send to Your Mac) and the widgets' Color tint are in.
- **Files.** A file request carries `offersPhoto`, `offersVideo` and `capturesDirectly` (the Compose app's
  `FileChooserPlan`); the answers `takePhoto` and `recordVideo` capture through the shared capture provider.
- **Open App Links In.** A global default (`pages.appLinksDefault`, `setAppLinksDefault`) with each site on,
  off or following it (`setOpensLinksInApps(host, null)`).

**What the Codex review of 15 November changed.**
- A share sent with Ardia cold waits for sync to load before it gives up. It is recorded before the wait, and a
  WorkManager job resumes it if the process dies. The sheet's ViewModel holds one key, so rotation never sends
  twice. Only sane extras are read (e8b5c7798).
- Native counts, such as the share sheet's tabs_sent, are kept only while usage sharing is on and within its
  consent generation. Turning sharing off clears them, and handing them to JS can lose a count but never double one
  (61df46a9a native; JS tells native the choice at start and on each change, 20e253b30).
- The tray's back callback is released with its module and rebound after activity recreation (8a9692af3). JS
  enables it only while nothing covers the tray (f7b1b8f87).
- The R8 name check finds Room's `WorkDatabase_Impl` constructor as one `<init>` method record with a `()V`
  descriptor (998f62979).

- **Sync is not offered in Android release builds** (the first Android release ships without it; lab builds keep
  it). One value, `SyncOffer.isOffered` in `packages/phone` (true in a lab build, false in a release build), decides
  every native entry point; JavaScript reads the same through `system.syncOffered()`. In a release build:
  - the share sheet offers Open in Ardia and Search in Ardia only, no Send to Your Mac and no hint to turn sync on;
  - the Your Mac's Tabs widget is not in the widget picker: its receiver is disabled by the build's
    `@bool/ardia_sync_offered`. A Your Mac's Tabs widget placed by a Compose tester build loses its provider, and
    the launcher shows that it can't be loaded until it is removed; no released build ever placed one;
  - the Your Mac's Tabs launcher shortcut is disabled the same way, and an `ardia://mac-tabs` link does nothing;
  - no sync controller is made, so nothing syncs, in front or in the background. Sync work a Compose tester left
    queued (`ardia-sync`, `ardia-sync-flush`) is cancelled at start, and a worker that runs anyway holds;
  - the sync code scanner reports the camera as unsupported and never opens it;
  - a Compose tester who had sync connected keeps the sync identity on disk untouched and unused; nothing is reset,
    so a later build that offers sync finds it as it was.
  `apps/phone/test/r8/check-names.py` lists the components the value switches and its value in the build.

#### Entry points tester script (lab build)

Before any run, prove the phone has the build you were sent:
- Clear old Ardia APKs from the phone's Downloads first, so an on-phone installer cannot pick an old one
  (sync13 on the M3 once installed sync12 that way): `adb shell ls /sdcard/Download | grep -i ardia`, then
  `adb shell rm /sdcard/Download/<each old ardia apk>`.
- After installing, hash what is installed and compare it with the `sha256:` line of the build's `.txt`:
  `adb shell sha256sum $(adb shell pm path com.ardia.browser.android.dev | sed -n 's/^package://p' | grep base.apk)`.
  An `adb install` of a single APK keeps it byte for byte as `base.apk`.
- On the first launch logcat has `PAGELAB build <commit> dirty: no …`, and the commit must be the one sent
  with the APK. If the hash or the commit differs, stop and reinstall: nothing measured on the wrong build
  counts.

`P=com.ardia.browser.android.dev/com.ardia.browser.android.MainActivity`. Open the lab
(`adb shell am start -n $P --ez com.ardia.phone.PAGE_LAB true`), tap System, and watch
`adb logcat -s PAGELAB | grep "PAGELAB system"`. Each command should print one `PAGELAB system link`
line with the kind and source shown. The lab also prints `PAGELAB system default browser` once when it opens
and again only when that status changes.

1. **Web link:** `adb shell am start -a android.intent.action.VIEW -d https://example.com/a -n $P`: open, web.
2. **Ardia links:** the same with `-d ardia://search?q=otters` (search, query otters), `ardia://voice`
   (voiceSearch), `ardia://incognito`, `ardia://mac-tabs` (macTabs), `ardia://tab/t1` (tab, id t1),
   `ardia://open?url=https%3A%2F%2Fexample.com%2F` (open), `ardia://inbox`: each with source system. From
   adb these are links from another app: voice shows the search field without the microphone, a query fills the
   field without searching, and incognito opens a normal search (see "Links from outside" below).
3. **Shortcuts:** long-press the app icon: Search, Voice Search, Incognito Tab, Synced Tabs each give their kind
   with source shortcut. A widget or tile gives source extension.
4. **Web search:** `adb shell am start -a android.intent.action.WEB_SEARCH --es query "red pandas" -n $P`:
   search, intent. With `--es query https://example.com/`: open.
5. **Selected text:** select words in any app, choose Search in Ardia: search with the words, intent. Or
   `adb shell am start -a android.intent.action.PROCESS_TEXT -t text/plain --es android.intent.extra.PROCESS_TEXT "two words" -n $P`.
6. **Share:** share a page from another app and pick Ardia: open, share. Or
   `adb shell am start -a android.intent.action.SEND -t text/plain --es android.intent.extra.TEXT "Look https://example.com/b." -n $P`
   (open https://example.com/b) and with `"just words"` (search).
7. **Once only:** after a link, go to Recents and back to Ardia, and rotate if the screen allows: no new line.
8. **Cold start:** force-stop the app, then run step 1 with `--ez com.ardia.phone.PAGE_LAB true` added: open
   System; the initial link line shows the link.
   Expected on a normal cold start without an incoming link, held link, or Search shortcut, and not a failure: the app
   opens on the start page with no tray and no keyboard, never over the last page or the deck, whatever Auto-Open
   Keyboard was set to before (#7179). Tapping `+` raises the tray. Report a tray or keyboard that comes up by itself,
   or a white or empty frame behind the start page.
9. **Default browser:** the status line shows isDefault and canAsk; Request role shows the system dialog and
   the line follows the answer; Default apps settings opens the settings page.
   `adb shell cmd role get-role-holders android.app.role.BROWSER` agrees. With Ardia as the default, step 1
   without `-n` opens Ardia directly.
10. **Recents:** Hide from Recents, then open Recents: Ardia's card is blank. Show in Recents restores it.
11. **Quick Settings tile:** add Ardia's Search tile; tapping it opens Ardia with a search link (system). With
    the phone locked it asks to unlock first.
12. **Widgets:** add Search and Your Mac's Tabs from the launcher's widget picker. Search: the field gives
    search, the mic gives voiceSearch. Your Mac's Tabs with sync off: "Sync With Your Mac"; with real sync
    connected, the Mac's tabs within a cycle, and a row opens its page (open, system). Dark mode switches the
    Search widget's backdrop.
13. **Take Photo and Record Video:** load
    `data:text/html,<input type=file accept=image/*><input type=file accept=video/* capture>` in the lab and
    tap each input: the request line shows photo/video/direct; Take photo asks for the camera once, opens the
    camera, and the page gets the picture; the second input (capture) records video.
14. **Desktop Site on the POCO F4** (it failed there on `sync3`): Desktop on for google.com, github.com,
    wikipedia.org and bbc.com. The `PAGELAB desktop` lines should show `switched on`, then `pageFinished` at
    the tag's scale (visualViewport.scale about 0.38, not 1.0000) with no visible jump, and each page fitting
    the width. GitHub at 980 px shows its narrow layout, as Chrome's desktop mode does on phones.
15. **Sync, demo mode:** Before the demo launch, note the deck's real tabs. The demo shows its own eight tabs (Sintra
    selected), four archived and its own history; open, close, archive and move tabs freely, then relaunch without the
    demo: the real tabs, their pictures and scroll positions are exactly as before, and tabs a Mac sent during the demo
    arrive then. Stop Syncing turns the demo off (the card and the deck show the disconnected state);
    the next demo launch is on again. A rename shows in the devices list; Pin to Mac fills the star. Damage inbox
    in the Sync section sets the status's `inboxProblem` (the Sync section's status lines show it) and the app
    shows its notice; after a force-stop and relaunch the notice is still there, until sync next writes the
    inbox.
16. **Shortcuts with the app in the background:** open the System section, press Home (don't swipe the app
    away), and use each launcher shortcut. Ardia comes back without restarting (the lab is still open, no
    splash) and prints one link line with source shortcut. `adb logcat -b main | grep -c "Unable to find viewState"`
    stays 0.
17. **Not yet covered:** the tile with the phone locked behind a PIN (it asks to unlock, then opens the
    search); the Search widget's mic (at its medium size, 4×2: the Compose widget shows the mic only from 250 dp
    wide); Search in Ardia on text selected in a real app; a share from a real app (Chrome's Share › Ardia).
18. **Widgets and dark mode:** with the app in the background, switch the phone between light and dark: both
    widgets' backdrops follow within a second.
19. **Scanner:** Scanner section › Ask for camera, then point at the Mac's sync code: one
    `PAGELAB scan code: N characters, 24 words, valid true` line and nothing with the words; another QR code
    gives `rejected`. Pause stops the camera (its light goes off). The phrase never appears in logcat.
20. **Voice:** Voice section › Ask for mic, Start, speak: `PAGELAB voice partial "…"` lines and one `final`
    line; Stop ends it; a silent start ends with `failure nothing heard`. In airplane mode, note whether words
    still arrive (they do when the phone has an on-device recognizer).
21. **Swipe and pull:** on the lab's page after two navigations, with Swipe anywhere (an opt-in: Swipe to Navigate
    defaults to Edges, which on iPhone is WebKit's own `allowsBackForwardNavigationGestures`): a drag right from mid-page
    goes back, left goes forward, short drags spring back; a horizontally scrolling area (a carousel) scrolls
    instead. Swipe edges: only drags from within a finger's width of the edge navigate. Pull on: at the top, a
    pull past the arrow's full turn taps a haptic and reloads with the spinner; scrolled down, a downward drag
    scrolls.
    Past the history (in the app, not the lab): on a tab with no back history, a back swipe closes the tab and
    lands on the tab used before it (the start screen when none is left); right after, a forward swipe on that
    page reopens the closed tab when the page has no forward history (with forward history it goes forward).
    With Swipe off neither runs, and with Swipe edges only from the edge.
22. **Online again and favicons:** System › Favicon looks prints three lines with tones and backings; turn
    airplane mode on and off: `network lost`, then `online again` once.
23. **Accessibility dump:** in the app (not the lab), open the tray, the page menu, a long-press menu, Spaces
    and the Archive sheet in turn, and with each open run
    `adb shell am broadcast -a com.ardia.phone.A11Y_DUMP -p com.ardia.browser.android.dev` and
    `adb logcat -d -s PAGELAB | grep "PAGELAB a11y"`. The lines between `begin` and `end` are what TalkBack can
    reach; the surface behind a cover should not be among them.
Look checks (24, 25, 32, 33, 38) start from the look on. The lab's Look on/Look off switch lasts across launches
and app updates, so before the first of them open the lab's Look, set Look on (logcat `PAGELAB look views on`),
force-stop and reopen the app. The deck's `PAGELAB look deck draws …` line then ends in `look on`, not `look switched
off in the lab`.

24. **Look:** the lab's Look section. Look plum/green/orange/incognito: the deck backdrop's blobs move (still
    with Reduce motion), incognito draws dark even in Light; the middle tile with Fades out goes from the backdrop
    at the top to the plain system background by 80% of its height; each Frost variant shows the blobs blurred
    behind it.
25. **Frost over a page:** in the Look section, scroll the Wikipedia page under "Sheet frost over the page" and
    watch `adb logcat -s PAGELAB | grep "look frost"`. The line `path=live (page under the frost, redrawn every
    frame)` means the blur is drawn from the page: the frost should show the page blurred and follow the scroll.
    If it is black, grey or frozen, tap Probe frost (one line with the frost's mean brightness and near-black
    share), then Page frost solid: the line says `path=solid` and the frost turns the sheet's plain colour. Report
    which one the phone needed.
    From sync12 a frost over a page is solid by default (`path=solid (page under the frost, solid page mode)`):
    blurring a page records its WebView into an offscreen layer, which blanked the page for 3 to 4 frames on the
    M3, and the Compose app never blurs a page. The lab's Page frost live is there for comparison only.
26. **Telemetry, nothing while off:** watch `adb logcat -s PAGELAB | grep telemetry`. With sharing off (a fresh
    install starts off), use the app for a minute, background it and come back: no `PAGELAB telemetry posted`
    line. Turn on "Share anonymous usage stats" in Settings, background the app: lines appear
    (`POST ardia.dev/otel/v1/logs -> 200`). Turn it off: no more lines. The same switch is on onboarding's last
    steps (Settings › Show Onboarding). Settings › What’s Sent lists what is counted. A lab release build sends to
    ardia.dev with environment test.
27. **Memory after tabs close** (the lab broadcasts here and below, MEMORY, FRAMES, TRIM and DECK_PARTS, are
    answered while Ardia is in front. From sync20d its receiver also stays registered in the background, but
    Android 14 and later, and MIUI's freezer, hold a broadcast to a cached app until it is back on screen. For the
    background itself use `adb shell dumpsys gfxinfo $P` and `dumpsys meminfo $P`.)
    `adb shell am broadcast -a com.ardia.phone.MEMORY -p com.ardia.browser.android.dev`
    and `adb logcat -d -s PAGELAB | grep "PAGELAB memory"` (or System › Memory) at four points, after a
    force-stop and cold start each time you start over: with one tab; after opening nine tabs and visiting each;
    after closing eight of them; and after `adb shell am broadcast -a com.ardia.phone.TRIM -p
    com.ardia.browser.android.dev` (System › Trim, the same clear Android's low-memory signal does). Report the four
    lines; the image cache's MB should fall when tabs close.
28. **Scanner without a camera:** Scanner section with the camera allowed: Feed a phrase code gives
    `code: … 24 words, valid true`, Feed another code gives `rejected`; no recovery phrase in
    `adb logcat -d | grep -i -E "abandon|zoo|^[a-z]+( [a-z]+){23}$"` or anywhere else. After an "Only this time"
    camera grant expires, Ask for camera shows Android's prompt again, not Allow Camera Access.
29. **Swipe over a carousel:** as in step 21 with Swipe anywhere, a sideways drag that starts on a carousel that can
    scroll that way scrolls it (logcat: `PAGELAB swipe left to the page`), and only a drag the carousel cannot
    take navigates.
30. **No replayed link:** open the Voice Search shortcut, leave the app in the background, then
    `adb shell am start -W -a android.intent.action.VIEW -d https://example.com/ --activity-clear-task -n $P`: the
    app opens example.com, not the voice screen.
31. **Widgets in both modes, quickly:** with both widgets on the home screen, switch dark, light and dark again
    within 20 s: each switch updates the whole widget (panel, pill, text, icons) together within a few seconds,
    and the Search pill shows its icon and label in both modes.
    Since the widgets carry both modes' colours (Android 12 and later), also add each widget once in light mode
    and once in dark mode, then switch modes with the app closed (`adb shell am force-stop $P` first): every
    widget follows within a few seconds whichever mode it was added in, its panel keeps a gradient, and the
    pill, icons, label and text all change together. Watch `adb logcat -s ArdiaWidget`: each update logs
    `widget search|macTabs update on API N: the launcher picks day or night …; the app sees day|night`. A switch
    with the app closed needs no update line at all. If a widget doesn't follow, report whether any line
    appeared and what it said.
    With TalkBack on, each widget reads its name from the moment it is placed, before its first update: "Ardia
    Search" and "Ardia, Your Mac’s Tabs", never "Ardianull".
    MIUI's launcher reads its own frame around a widget as "Ardianull"; the Compose app's widgets read the same on
    the same launcher (F4, sync12), so it is the launcher's and is not checked further.
32. **Deck backdrop:** in the app's deck, three slow blobs in lighter shades of the profile colour drift over the base
    (two screenshots 10 s apart differ). In the lab, Look: the stage above the frosted bar shows the mesh and blobs
    in every look, its caption sits at the bottom of the stage, and the frosted bar's label is centred. Tap Probe
    frost: `PAGELAB look deck probe:` gives each deck's size (never `0x0`), frames and fps (about the panel's rate
    while moving, 0 more frames while still), and three `probe pixel` lines. The centre pixel is close to the
    `mesh centre` colour, and the blob 1 pixel is lighter than it in light mode. `PAGELAB look deck size` and
    `first frame` lines appear once per deck. A look view that cannot draw shows a flat colour and logs
    `PAGELAB look <View> could not draw …` once instead of crashing; report any such line.
33. **Frost:** open the tray over the deck in dark mode. Behind the suggestion rows, the deck bar's three buttons
    show only as soft smudges, never as sharp icons. In the lab's Look, the frosted bar over the stage is the
    stage's colours blurred in every look (green: blurred green and blue, not flat lavender), and over incognito
    its label is white. The sheet frost over the page follows the page as it scrolls. Probe frost logs
    `path live` for both lab frosts, never `inside its own source`, each with its frost and source sizes.
    Every frost logs `PAGELAB look frost <name or source/variant #n> WxH path=… (reason)` whenever its path
    changes, so a button without glass shows why. Over a still page the tray's frost redraws a few times a
    second, and every frame only while the page scrolls; measure with the look on and off as in step 38.
34. **Voice screen in light mode:** the backdrop is the dark profile backdrop, with the white "Listening…", X and
    stop button readable on it, the same as in dark mode.
35. **Swipe over a carousel, both ways:** with Swipe anywhere, on a page with back history and a sideways
    carousel (a news site's story strip), scroll the carousel partway, then drag it right and left. Both drags
    scroll the carousel and neither navigates. Each drag logs `PAGELAB swipe decide …`, with the page's own
    scroll, history, the scroller report (`LR`, `-R`, `L-` or `not reported`) and the choice. A right drag on the
    carousel then logs `swipe left to the page … the scroller under the finger can scroll back` or
    `the page asked to keep it N ms after touch down`. A right drag on plain text, away from any carousel, still
    goes back (`swipe back claimed …`).
36. **Offline page:** load a page, turn on airplane mode, then open a new page and reload the first. Each tab keeps
    its last real title, or shows the address's host when it never loaded: on the deck, in the Archive, in the page
    menu and in History, never "Web page not available". The deck card keeps the page's last good snapshot (or
    the placeholder), never the WebView's white error page. Also open three heavy pages one after another (Wikipedia, github.com, bbc.com/news): each
    draws within a few seconds. If one stays pink or white, report the `PAGELAB page view …` lines from opening it
    (`shows its WebView at WxH`, `taken from another view`, `lost its WebView`, size changes). In dark mode the bottom bar stays dark over the
    offline view. Turn airplane mode off and tap Try Again: the real title, colours and a new snapshot come back.
37. **Memory after closing tabs:** as in step 27 (one tab, nine tabs, close eight), tap Memory after each stage. The
    image cache line now reads `X MB in N images (shown A MB in a, kept B MB in b)`. Each close logs
    `PAGELAB memory page closed: …` and `PAGELAB memory page snapshots deleted: F file(s), dropped D decoded, …`.
    The close and the delete run at once on different threads, so whichever runs first drops the decoded images:
    when the delete wins, the close says `no snapshot files left (…)` and the delete line carries the drops. For
    a tab that had a card, one of the two lines drops 1 or more; report any close of a carded tab where both say
    0. The image cache after closing eight is no larger than with nine open. Then run
    `adb shell am send-trim-memory com.ardia.browser.android.dev RUNNING_CRITICAL` (Android's own signal, which
    also trims the system's GPU caches; the lab's Trim only clears the image cache) and tap Memory again. Report
    all the lines, graphics included.
    - Each Memory line now ends with `look on|off: N of M frost(s) blurring, about X MB of blur layers (largest …),
      D of E deck backdrop(s) shown`, and a trim logs `PAGELAB memory trim level L: image cache cleared; look
      trimmed: …`. Do the one-tab and nine-tab stages twice, look on and look off (step 38's switch, force-stop
      between), so the look's share of graphics shows.
    - Android only releases GPU caches, the WebViews' tiles included, at "UI hidden" or deeper, not at
      `RUNNING_CRITICAL` with the app in front. So also press Home, run
      `adb shell am send-trim-memory com.ardia.browser.android.dev UI_HIDDEN`, come back and tap Memory.
38. **Frames with and without the look:** measure twice, look on and look off, doing the same thing each time.
    - In the lab's Look, set the toggle (Look on or Look off; it logs `PAGELAB look views off|on` and lasts across
      launches), then `adb shell am force-stop $P` and open the app normally.
    - `adb shell dumpsys gfxinfo $P reset`, then for 30 s: open the deck, scroll it, open and close the tray over
      it, open a tab and go back. Then `adb shell dumpsys gfxinfo $P | grep -E "Janky|percentile"`.
    - With the look off, the deck and backdrops are flat colours and the frosts solid. Report both sets of lines,
      then switch the look back on.
    - Then twice more with the look on and the lab's Blobs button at `Blobs 30 fps` and `Blobs 20 fps` (it logs
      `PAGELAB look blobs at N fps` and lasts across launches; set it back to `Blobs every frame` afterwards).
      The Compose app draws its blobs every frame and blurs each bar frost every frame too, so "every frame" is
      parity; the capped runs tell whether a cap is worth its look. Also, from the look-on run, the idle deck:
      `adb shell dumpsys gfxinfo $P reset`, leave the deck untouched for 10 s, then the same grep.
    - From sync16 the backdrop draws its mesh and blobs into a small image (an eighth each way, 135 x 300 on a
      1080 x 2400 phone) and scales it up, with the grain a static layer over it. The deck's draw line ends
      `backdrop drawn as a small image scaled up (scene 135x300)`. While it holds still under a scroll the GPU
      replays one opaque scaled bitmap and the grain texture, not the gradients. The lab's `Backdrop:` button
      cycles `small image` (the default), `small, no grain` (the grain's share), `full size` (sync15's drawing,
      as Compose draws it) and `flat colour` (a flat fill repainted at the blobs' pace, so the cards and the bar
      above are recomposited exactly as often while the backdrop itself costs nothing). Force-stop after each
      switch. On both phones, with the look on and paced, on the idle deck, once per mode:
      `adb shell dumpsys gfxinfo $P reset`, 10 s untouched, then
      `adb shell dumpsys gfxinfo $P | grep -E "Total frames|Janky|50th|90th|gpu|Slow issue"`. The target on the F4
      is a 50th percentile under 8.3 ms with `small image`. Then, per mode, the deck scroll (`sched-scroll.txt`, or
      the Deck speed script's step 2) with the full look forced, against look off: sync15's M3 scrolled at 77 to
      81% janky with the full look against 29 to 47% off, with nothing of the look redrawing, so the held
      backdrop's replay was the cost; `small image` should bring it near look off. `flat colour` against `small image` gives the
      backdrop's own cost, and `flat colour` alone what recompositing the rest costs. If `flat colour` is itself
      near 8 ms, report it: the cards then need to be held on layers while the deck rests. Also run the FRAMES
      broadcast on the idle deck in each mode: the look views should be `DeckBackdropView` at the paced rate and
      each bar `FrostView` far less often, since a tinted frost redraws only when its colour changes.
    - When the Compose app is installed (before an upgrade run), do the look-on run on its deck too, the same
      30 s, and the idle 10 s, and take a light-mode deck screenshot in the same profile colour: both apps' blobs
      come from the same `ProfileLook.deckBlobs` and `DeckBackdropStyle` numbers (light blobs at 0.86 to 0.9
      lightness, 0.85 opacity), so the two screenshots should match.
    - From sync12 the blobs are paced by default: the deck redraws each time the fastest blob has moved 1% of its
      radius (about 25 fps on a 1080x2400 deck), and the frosts re-blur only then, each at a quarter to an eighth
      of its size. The Blobs button cycles `Blobs paced`, `Blobs every frame` (Compose's rate), `Blobs 30 fps`,
      `Blobs 20 fps`. Measure look off, paced, and every frame; the budget is paced within 2 ms of look off at the
      median.
    - From sync14 the deck bar's frosts, which sit over nothing but the backdrop, are fills tinted from the
      backdrop's colours under them, with no blur layer: the bar's colour follows the blobs, but the blobs are
      not seen through it. Since #3949 that holds for frost variants and Android 12 only: a Glass on Android 13+
      blurs and refracts the backdrop and reads `path=live`, with the DECK source recording, so on Android 13+ the deck's
      chrome glass reads `path=live` where the steps below expect `path=tinted`, and the Memory line counts it as a
      layer over a shared blur strip, not as tinted. Logcat has, at each deck build and for each frost, `PAGELAB look frost … path=… (why);
      source deck: …`, which says what the frost found in its source. For the bar it should read `path=tinted
      … source deck: only the deck backdrop shows: N view(s) under it hidden by it, M over it that draw
      nothing`. When it reads anything else, report the line: it names the view that kept the blur (sync14's
      bar stayed `path=live` because an empty view sat beside the backdrop, which sync15 ignores). The Memory
      line says
      `… holding a blur layer (3 tinted from the backdrop)` and the DECK source no longer recording. The lab's
      `Bar frosts: tinted fill` / `Bar frosts: blur` button brings back the old blur to compare (it lasts across
      launches; set it back to tinted afterwards). On the M3, the idle deck with the look on, paced, once each
      way: `adb shell dumpsys gfxinfo $P reset`, 10 s untouched, then
      `adb shell dumpsys gfxinfo $P | grep -E "Total frames|Janky|50th|90th|Slow issue"`. Report both, and a
      deck screenshot each way in the same profile colour.
39. **Keyboard target:** right after a fresh launch (`adb shell am force-stop $P` first), open the tray. Logcat has
    `PAGELAB keyboard will change 0.0 -> N dp in M ms` as the keyboard starts to rise, then
    `PAGELAB keyboard did change to N dp` with the same N, and the tray rises with the keyboard on that first open
    too. Close the tray, switch to a keyboard of another height (emoji panel or a different keyboard app), and
    open it again: the will-change line already has the new height.
40. **Connect in two steps**: pick the sync folder (Choose Folder… under step 2; its name then shows there), then enter a
    phrase with one wrong word: connecting starts by itself and fails with the phrase's message, and the folder's
    name stays. Fix the word: it connects again by itself, no folder picker opens, and sync connects. Then Stop Syncing, pick a folder and leave without connecting; pick another folder and connect with
    it. `adb shell dumpsys activity uri-permissions | grep -i ardia` (or the Files app's access list) shows only the
    connected folder's grant, not the one left unused.
41. **Launch arguments** (lab build): run the capture commands from "Launch arguments on Android" against the Expo
    app, for example
    `adb shell am start -S -n $P/com.ardia.browser.android.MainActivity --ez ArdiaDemo true --es BrowseQuery otters`,
    `… --ez ArdiaDemo true --ez BrowseDeck true`, `… --ez ArdiaDemo true --es ArdiaOpenSheet settings` and
    `… --ez ArdiaOnboarding true`. Each does what it does in the Compose app, and with `ArdiaDemo` the sync view
    shows the demo Macs, not the real ones. Lab builds log `PAGELAB launch arguments {…}` once per launch
    with what the app was given. A store build ignores every one of them.
42. **Inline completion** (the tray on Android, and the lab's Completion panel). Do it first in the app's real tray
    (open it from the deck or a page), then in the lab:
    - In the tray, type `goo`: `gle.com` shows highlighted after the caret. Press Enter (the keyboard's Go): the tab
      opens google.com. Open the tray again, type `goo`, press Backspace once: only `gle.com` goes, `goo` stays,
      and typing `g` brings the highlight back.
    - Type `goo`: `gle.com` appears after the caret, highlighted, and the caret stays after `goo`.
    - Type `g`: the highlight shrinks to `le.com` with no flicker. Type `x`: the highlight goes and `googx` stays.
    - Backspace with a highlight showing removes only the highlight, then typing brings offers back.
    - Tap inside the text or select a word: the highlighted part becomes ordinary text.
    - Go submits the whole `google.com` (`PAGELAB completion submit "google.com" via keyboard action 2`, in the
      tray as in the lab). Leaving the field drops the highlight. A hardware Enter logs `via enter key`; if the
      keyboard also turns it into its Go action, the second one logs `submit ignored … the same press already
      submitted` and only one tab opens.
    - With a Chinese or Japanese keyboard, no highlight shows while composing.
    - Speed: tap Focus, `adb shell dumpsys gfxinfo $P reset`, then
      `adb shell input text googleandsomemoretextthatgoesonandonforsixtyfivecharactersintotal12` (65 keys) and
      `adb shell dumpsys gfxinfo $P | grep -E "Janky|50th|90th"`. The 50th percentile stays at or under the earlier
      runs' 13 ms on the same phone; report the three lines.
    - The same speed run in the real tray: open the tray with an empty field, then the same reset, `input text` and
      `gfxinfo` lines. The suggestions under the field update as you type, so report these three lines apart from
      the lab's.
43. **Deck with TalkBack**: with TalkBack on and eight tabs open, put
    the focus on a card and use TalkBack's scroll actions (the actions menu, or a two-finger swipe). The deck moves one
    card each way, as Compose's page left and right do, and at either end the action that can't move is not offered.
44. **Onboarding survives a recreated activity**: turn on
    Developer options › Don't keep activities, start onboarding on a fresh install, go to its third step, press
    Home, then come back from Recents. Onboarding reopens on the third step, not the first. Turn the option off
    afterwards.
45. **TalkBack behind Spaces, the Archive and Settings**: with TalkBack on, open the deck, then Spaces. Swipe
    right through every element to the end, then left back to the start: TalkBack reads only the sheet, never the
    deck's three buttons (Spaces, New Tab, the menu) or a card. Run the dump from step 23 with the sheet open: no
    deck button between `begin` and `end`. Close it, then do the same with the Archive and with Settings. Then close
    the sheet: the deck's buttons are read again. Report any sheet where a deck element is read, with its dump.
46. **Closing tabs from the deck** (sync10 crashed here): with nine tabs open, close ten tabs one at a time by
    flicking a card up or sideways, opening new tabs to keep a few, then ten more with the card's long-press menu
    (Close Tab). Each close flies the card off the top while the deck closes the gap; nothing freezes and `adb logcat -b crash`
    stays empty. Then close the last tab both ways: the app goes to the start screen. Report any crash with its
    `logcat -b crash` lines.
47. **The tray's blank frame** (the frame where the tray showed nothing over a page): with the look on, on a page
    (Wikipedia), open and close the tray ten times while recording the screen (`adb shell screenrecord
    /sdcard/tray.mp4`, stop with Ctrl-C after 30 s). Then the same with the look off (step 38's switch, force-stop
    between). For each run report whether any frame shows the tray blank (no frost, no rows) and the
    `PAGELAB look frost surfaces/sheet #N …` lines (the tray's frost) with their `path=` and reason. If it only happens with the look on,
    the frost is the cause; if both, it is not the look.
48. **The blank tab** (sync9's BBC tab): open bbc.com/news, wikipedia.org and github.com in three tabs, go to the
    deck and back into each twice. If a tab shows blank, pink or white, note which and report every
    `PAGELAB page view …` line from that moment (`shows its WebView at WxH`, `taken from another view`,
    `lost its WebView`, `size A -> B`) with a screenshot, and the same lines from a tab that drew.
49. **TalkBack for real.** A test tool that uses UiAutomation (uiautomator, agentos) keeps other accessibility
    services from running while it is attached, so touch exploration stays off. So:
    - Set the scene first, with the tool: open the deck with eight tabs, then Spaces.
    - Stop the tool, so nothing holds UiAutomation (`adb shell ps -A | grep -i -E "uiautomator|agentos"` should
      list nothing; stop its server or `adb shell am force-stop` its package).
    - Turn TalkBack on from adb:
      `adb shell settings put secure enabled_accessibility_services com.google.android.marvin.talkback/com.google.android.marvin.talkback.TalkBackService`
      then `adb shell settings put secure accessibility_enabled 1`. MIUI may ship TalkBack as
      `com.google.android.marvin.talkback` or not at all; `adb shell pm list packages | grep -i talkback` says.
      In TalkBack's settings (Advanced › Developer settings) turn on Display speech output, so what it says
      shows on screen and `adb shell screencap` can capture it.
    - Move with TalkBack's keyboard shortcuts, which need no touch: next item
      `adb shell input keycombination KEYCODE_ALT_LEFT KEYCODE_DPAD_RIGHT`, previous item the same with
      `KEYCODE_DPAD_LEFT`, activate `adb shell input keycombination KEYCODE_ALT_LEFT KEYCODE_ENTER` (Android 13
      and later have `input keycombination`). After each move take `adb shell screencap -p /sdcard/tb-N.png`.
      Step through the whole sheet and past its end: report every item read, and whether any is a deck button
      (Spaces, New Tab, the menu) or a card.
    - Turn TalkBack off (`adb shell settings put secure enabled_accessibility_services ""`), reattach the tool,
      open the Archive, and repeat; then Settings; then no sheet, where the deck's buttons are read. If MIUI
      ignores the key combinations, say so: then only a hand on the phone can do this pass.
50. **Step 38 and the memory steps in their sync11 form**: run step 38 with every bullet (look off, look on with
    blobs every frame, at 30 fps and at 20 fps, the idle deck, and the Compose baseline if Compose is installed),
    then step 37 with the look on and off, the frost megabytes from each Memory line, and the Home plus
    `UI_HIDDEN` trim.
51. **The look's budget** (first switched on in sync13). Watch `adb logcat -s PAGELAB | grep "look budget"`.
    - Start clean: fresh install, or the lab's Look › Budget: reset (then force-stop). Look on, blobs paced.
    - Open the deck and leave it untouched for 4 s: after its first second the deck samples 2 s and logcat has
      `PAGELAB look budget over|within|inconclusive: verdict …, next build full|degraded, last N frames, median
      X ms against Y ms, Z% missed`. Touching the deck in those 3 s drops the sample (no line): leave it alone.
    - Close the deck (go to a page), open it again, leave it 4 s: a second line. One deck open gives at most one
      sample, so a third line needs a third open.
    - What the lab shows: Look › "Look budget: …" with the same verdict, the look the next build will get, the
      last sample's frames, median against deadline and share missed, and "lab forces …" when forced.
    - The look never changes in front of you: when the second `over` arrives the deck you are looking at keeps
      its blobs and frosts. Only after closing and opening the deck again (or force-stop and reopen) does it
      stand still with plain fills, and then the Memory line reads 0 recording, 0 holding a layer, 0 animating.
      Report if anything changed while the deck stayed open.
    - From sync16 the verdict is the look's duty cycle, not each frame against the display's deadline. The line
      reads `… last N frames, median X ms, busy B% of the time (limit 33%), one frame every P ms over 2.0 s,
      keeps up; against the display's deadline D ms (display H Hz), M% missed (not judged)`. A sample is over
      when the backdrop's frames add up to more than a third of the window, or when its median frame is longer
      than the pace it is drawn at (the phone cannot keep up).
    - Expected in sync16, with the backdrop drawn as a small image: the F4 is `within`. sync15 measured 28.9 ms
      frames, busy 56%, and it passes once a frame costs under about 16 ms. The M3 is the open question (sync14
      drew 48 to 69 ms frames). If it measures `over` twice it degrades, which is the rule working. Report
      both phones' lines, with the busy share and the median, and the lab's text.
    - The lab's controls: Budget: force degraded (from the next build the look is still and solid), Budget: force
      full, Budget: measured (back to what was measured), Budget: reset (forget everything and measure again on
      the next deck open). Check each takes effect only after the deck is rebuilt.
    - System settings win: with Remove animations on (Settings › Accessibility), the deck stands still whatever
      the budget says, and no sample is taken (nothing moves to measure).
52. **An idle app draws nothing** (sync11's look-off deck drew 1825 frames in 30 s with nothing changing). With the
    deck open and untouched, run `adb shell am broadcast -a com.ardia.phone.FRAMES -p com.ardia.browser.android.dev
    --ei seconds 5` and keep hands off for 5 s. Logcat (`-s PAGELAB`) has `PAGELAB idle frames: N frame(s) drawn in
    5.0 s, … draw pass(es), … layout pass(es), … with no view redrawn; look views redrawn: <view> xN, …; redrawn:
    <view> xN, … and K more`. The look views (backdrops, frosts, frost sources) are listed first and in full,
    then up to 16 of the deepest other views that were redrawn, and how often. Do it with the look off (expected: 0 frames, nothing redrawn), with the
    look on (expected: the deck backdrop at its paced rate, about 25 a second, and nothing else), and on a page
    left still. Report every line; any view other than the deck backdrop, or any layout passes, is the leak to
    chase.
53. **The look lets go when the app is hidden.** Look on, nine tabs, tap Memory (step 37) and note the look part
    (`… frost(s) holding a blur layer, about X MB …`). Press Home, then
    `adb shell am send-trim-memory com.ardia.browser.android.dev HIDDEN` (this Android's name for UI_HIDDEN). Logcat
    has `PAGELAB memory trim received: level 20 (UI_HIDDEN); …; look released for the hidden app: N frost
    layer(s) …`; every trim the app receives now logs one such line, whatever its level, so a missing line means
    the app never got it. Come back and tap Memory: graphics should be near the look-off figure until the deck is
    shown again. Report the graphics figure after Home with the look on and off.
54. **Graphics memory after closing tabs (settled in sync14).** With the look off, graphics stays at about 88 to
    90 MB after closing eight of nine tabs, against 45 to 56 MB with the look on. sync14's F4 showed what it is:
    GPU memory 105 MB, of which about 100 MB purgeable. It is the renderer's own cache of textures it no longer
    needs, which Android takes back on its own: at UI_HIDDEN (Home), under memory pressure, or when the app
    goes to the background. No public API asks the renderer to trim while the app is in front, and sync14's
    one redraw after closes did not shrink it, so that redraw is gone from sync15. Nothing to run. Report it
    only if graphics after Home stays above about 30 MB, or `dumpsys gfxinfo $P` shows a large GPU total that
    is not purgeable.
55. **Deck scroll, look on against look off** (from sync14). Run the Deck speed script's step 2 (`## Deck speed`)
    four times on each phone, two with the look off and two with it on (paced, budget forced full on a phone
    that degraded). Force-stop between look switches. In each look-on run also:
    - start `adb shell am broadcast -a com.ardia.phone.FRAMES -p $P --ei seconds 5` just before the first swipe.
      During the scroll, `redrawn:` should list the cards and not `DeckBackdropView`, or only once or twice
      when the scroll starts and stops: the backdrop holds still while anything else draws;
    - from the `PAGELAB perf deck scroll` lines, check the look field reads `look drew backdrop 0, recorded 0,
      blurred 0, retinted 0` (sync13's older field read `1 3 1`);
    - the `look drew …` counts are what the look did during the window (its running totals at the end less those at
      the start). What each interaction should show, from sync20:
      - a deck scroll and a card open: all 0;
      - a deck open: `backdrop 1, recorded 0` (the backdrop's first frame on the new deck, with the look on or off),
        and 0 blurred and retinted beyond the bar's first fill;
      - a tray open over the deck with the look on: `blurred` about one per frame of the rise (sync17b: 27 to 30)
        and `recorded` a few (the tray's sheet frost blurs what's under it as it rises, which is the look working);
        with the look off, all 0.
      Anything beyond that is a bug: report the line with the step and the time;
      the `at end recording … holding … animating …` part after them is only its state when the window closed, so
      a short swipe in a 1.2 s window can show `animating 1` there without being a cost;
    - report, per run, the janky share, the 50th, 90th and 99th percentiles, and the slow issue-draw commands.
      Look on should now be within a point or two of look off. If it is not, the FRAMES line names what is still
      being redrawn.

56. **Site permissions ask Android first** (from sync18). On a fresh install, with no camera, microphone or location
    permission granted:
    - Open webcamtests.com and start the test. Android's own camera dialog comes first; the site's Allow dialog
      appears only after Android grants. Allow it: the camera picture shows.
    - Open a map and tap its "my location" button. Android's location dialog first; approximate location is
      enough for the site's dialog to follow.
    - Clear Ardia's permissions (Settings › Apps), open the camera test again and refuse in Android's dialog: no site
      dialog follows, and logcat has `PAGELAB page request camera refused by Android: the site's request ends
      without a dialog`.
    - A permission Android already holds goes straight to the site's dialog with no Android dialog.
57. **Pull to refresh** (from sync18). Pull a page down past the trigger and let go: on Android the spinner is the
    Ardia blue (#6395FC, #4A77D4 in dark; iPhone uses the system grey and ends at the reload's commit), the pull holds at 56 dp while the page reloads and springs back with a slight
    overshoot when it is done. A short pull that doesn't reach the trigger springs back the same way. On a page with
    no background colour of its own, swipe back from the edge: what shows behind is the profile's surface colour,
    not plain white or black.
58. **The widgets take the Color setting** (from sync19b). With the Search and Your Mac's Tabs widgets on the home
    screen, set Settings › Color to green: both widgets turn green within a few seconds; set it back to the
    profile's colour: they follow. Force-stop Ardia and switch the phone between light and dark: they keep the
    chosen colour.
59. **The pager rounds pages to the display's corner** (from sync18). On Android 12 or later, swipe slowly between
    tabs on the bar: the moving page's corners match the screen's own rounded corners. On an older phone they stay
    at 55. Report the phone and whether the corners line up.
60. **Share sheet** (from sync19b).
    - Signed in (sync connected to the Mac): in Chrome, open a page, then Share › Ardia. A sheet rises over Chrome
      with "Open in Ardia" and "Send to Your Mac" ("Your Devices" when another phone receives tabs). Tap Send to
      Your Mac: "Sent to …" shows and the sheet closes itself after about 1.4 s, Chrome still in front; the tab
      arrives on the Mac. Repeat with Ardia force-stopped first: the send still arrives (it waits up to 20 s for
      sync to load).
    - Share again and tap Open in Ardia: Ardia opens the page as a new tab.
    - Share plain text from a notes app: the sheet offers "Search in Ardia", which runs that search.
    - Signed out (sync off): sharing a page offers Open in Ardia and the sync hint, no Send.
    - Back or a tap outside closes the sheet; Chrome is untouched and Ardia doesn't appear in Recents.
61. **The tray follows predictive back** (from sync19b, Android 14 or later). Open the tray and swipe back slowly
    from the screen's edge: the tray moves down with the finger, up to 72 dp. Let go early: it springs back and
    stays open. Swipe all the way: it closes as Back did before. With the tray closed, Back works as before
    everywhere else (menus, dialogs, the Archive). Before Android 14, Back simply closes the tray.
62. **A cold share** (from sync20). Signed in, force-stop Ardia. In Chrome, open a page, then Share › Ardia › Send
    to Your Mac. "Sent to …" shows and the tab reaches the Mac although Ardia wasn't running. Share the same page
    again: the Mac gets one tab for each share, never two.
63. **A rotation in the middle of a send** (from sync20). Share › Ardia, tap Send to Your Mac and rotate the phone
    at once. The sheet comes back in the new orientation, and the Mac gets exactly one tab. Repeat with Ardia
    force-stopped first.
64. **Back with a menu or voice search over the tray** (from sync20). Open the tray, long-press a row so its menu
    opens, then press or swipe Back: the menu closes and the tray stays open; Back again closes the tray. A slow
    predictive-back swipe with the menu open doesn't drag the tray. The same with voice search open over the tray:
    Back closes voice search first.
65. **A camera request from a background tab** (from sync20). On a fresh install with no camera permission, open
    webcamtests.com in tab A and start the test, then switch to tab B before Android's dialog shows. No Android
    dialog while tab B is in front. Go back to tab A: Android's camera dialog comes up now, and the site's dialog
    follows once it is allowed. Close tab A while its request waits: nothing asks. Rotate while Android's dialog is
    up and answer it: the site's dialog still follows (or the request ends, if refused). The lab log has
    `PAGELAB page request camera from a page not on screen: Android is asked once the page shows`.
66. **A deck open right after a page paints** (from sync20). Load a page and open the deck the moment it paints.
    The card shows that page's picture at once, from memory, not an older one or a blank. The lab log then has
    `PAGELAB snapshot <id> landed in N ms: generation G`. Close and reopen the deck: the same picture, with no flash
    back to an older one.
67. **The budget line's two shares** (from sync20). After a fresh install or cleared data, open the deck and leave
    it idle for 4 s. The Look section's budget line gives two shares: work plus other main-thread work, and beside
    it the whole-frame share as judged through sync17b. Drag a card or open a sheet during the sample: the line
    says the sample was dropped, with the number of frames something other than the backdrop drew, or of frame
    reports lost, and nothing is stored. An idle sample must still come out conclusive. If it never does, report
    the line: the foreign-frame check is too eager.
68. **Back closes what is open, on every Android version** (from sync20b). With 3-button navigation, the ◁ key:
    - the page menu (⋯) open: ◁ closes the menu and the page stays;
    - Settings open: ◁ closes Settings, or goes back one screen from a sub-screen;
    - a confirm open (close all tabs in the deck, or clear history): ◁ closes it and nothing happens;
    - the tray open: ◁ closes it; with voice search over the tray, ◁ closes voice search first;
    - nothing open over the page and no page history: ◁ opens the deck, and ◁ on the deck reopens that tab, as
      Compose's does (BackOrder.next ends at the tab switcher; DeckState.back reopens the selected tab). Only on the
      start screen with no tab does ◁ send Ardia to the background. Reopen it from Recents and try the menu and
      Settings again: ◁ still closes them;
    - the tab another app's link just opened (tap a link in Messages or Discord), once its own history is used up:
      ◁ closes that tab and Ardia goes to the background, so the app the link came from shows again, as Chrome's
      does. The tab before it in the list is selected for next time. Only the latest such tab does this, and only
      until another tab is selected or Ardia leaves the screen (Home, then Ardia's icon, and ◁ opens the deck). A
      link held through onboarding, a failed start or the update from the old app wasn't handed over live, so its
      tab opens the deck as usual;
    - rotate with the page menu open, then ◁: the menu closes.
    With gesture navigation, the same with an edge swipe.
69. **Remove animations is followed while Ardia runs** (from sync20b). Open the deck: the blobs move. Without
    closing Ardia, turn on Settings › Accessibility › Remove animations (or Developer options › Animator duration
    scale › Animation off) and come back. The deck stands still at once, and the lab line reads `still (reduce
    motion…)`. Turn it off and come back: the blobs move again, with no relaunch. Open a sheet each time: it fades
    while the setting is on and springs while it is off. That half needs the screens' hook; until it lands, only the
    deck follows, and its line says `read natively`.
70. **The widgets take every change** (from sync20b). With both widgets on the home screen, change Settings › Color
    three times within a minute (Green, then Purple, then Neutral): the Search widget ends on Neutral within a few
    seconds and keeps it. Then Stop Syncing: Your Mac's Tabs shows its "turn on sync" message instead of the Mac's
    tabs within a few seconds, as the Compose app's does.
71. **One Android dialog for a site's location** (from the build after sync20b). On a fresh install, open
    openstreetmap.org and tap "Show my location". Android's location dialog comes first; choose Approximate and
    While using the app. The site's dialog follows; tap Allow. The map centres on you, and Android asks nothing more
    (no "change to precise" dialog).
72. **A fullscreen video turns with the phone** (from the build after sync20b). With auto-rotate on, play a video
    fullscreen and turn the phone: the video goes landscape and back. Exit fullscreen while landscape: Ardia goes
    back to portrait. With auto-rotate off, the video stays as the phone's rotation lock says.

#### R8 pass (sync19-r8 and later R8 builds)

`apps/phone/scripts/build-apk <name>` shrinks the release with R8 (`android.enableMinifyInReleaseBuilds`) since
sync20b; `--no-r8` builds the unshrunk control.
The keep rules are in `apps/phone/android/app/proguard-rules.pro`. R8's reports (`mapping.txt`, `usage.txt`,
`seeds.txt`, `configuration.txt`) land in `<name>-r8/` beside the APK in `/tmp/ardia-phone`.
ML Kit finds its parts through Firebase's `ComponentRegistrar` classes, made by reflection from their no-argument
constructor. R8 dropped `CommonComponentRegistrar`'s, so every release APK through 1.0.3-nightly.1 logged
`NoSuchMethodException: CommonComponentRegistrar.<init>` at launch and Gemini Nano never started, even on phones
Google lists. The rules keep every registrar's constructor and all of `com.google.mlkit` and
`com.google.android.gms.internal.mlkit_*`.
`apps/phone/test/r8/check-names.py <r8 apk> <unshrunk apk>` checks that what Android and the JavaScript reach by
name survived. R8 renames the libraries' classes, so a crash's stack trace names classes like `a.b.c`: run
`~/Library/Android/sdk/cmdline-tools/latest/bin/retrace <name>-r8/mapping.txt <trace.txt>` (or paste the trace into
Android Studio's "Analyze Stack Trace" with the mapping) to read it with the real names. Report the trace and its
retraced form together.

Start the pass where R8 is most likely to have broken something, then run the whole checklist:
1. Sync: connect with the phrase, scan the sync code with the camera, send a tab, receive one, open Spaces
   (serialisation, CameraX and ML Kit).
2. Background sync and widgets: add both widgets, change Color, leave the app in the background and check a tab
   sent from the Mac arrives (WorkManager, Room, Glance).
3. The share sheet, signed in and out (step 60).
4. What the native modules pass as structured values: the deck's page pictures, alert, confirm, prompt,
   permission and file-chooser requests, downloads, typing with inline completion (Expo's reflection).
5. Gestures and animation: deck scroll, tray drag, pull to refresh, swipe back and forward, the tray's predictive
   back (Reanimated, worklets, gesture handler).
6. Voice search, and the camera or video capture from a page's file chooser.
7. Fullscreen video (media3).
8. The lab: the deck-parts, frames and memory broadcasts and the Look section's buttons.

## Ardia Dev on Android

Every build without a release version (corex-build, build-apk without `--version`, lab builds) is a separate app, Ardia
Dev, `com.ardia.browser.android.dev`, so it installs beside the published Ardia (`com.ardia.browser.android`) and
neither replaces the other's data. Its activities keep their class names, so launch it with
`com.ardia.browser.android.dev/com.ardia.browser.android.MainActivity`. `--compose-key` builds keep the release package,
since they must install over the Compose app.

## Upgrade from the Compose app on Android

Both apps are `com.ardia.browser.android`, so the Expo app installs over the Compose app and finds its files.
Nothing in the Compose app's data is changed or deleted, so installing the Compose app back still works.

- **The gate** (`UpgradeGate.kt`, 9cc21830b). An import is pending while any Compose source (`databases/browser.db`,
  `shared_prefs/ardia.browser.xml`, `ardia.blocking.xml`, `ardia.reader.xml`) exists and
  `no_backup/PhoneSync/legacy-import.json` doesn't hold a valid, versioned receipt. While it is pending:
  - no sync controller is made (`ERR_IMPORT_PENDING`);
  - the browsing source refuses every read with `LocalBrowsingNotReady`, never an empty list;
  - `SyncWorker` retries instead of succeeding;
  - the page module makes no blocking or site settings;
  - links are queued, then delivered once, in order, when the gate opens.
- **The reader** (`PhoneLegacy.kt`, `ArdiaPhoneLegacy`, d0c0b4a79).
  - It copies `browser.db` and its WAL to `no_backup/PhoneSync/LegacySnapshot` and opens only the copy, so
    committed rows still in the WAL are read.
  - It runs `quick_check`, needs `user_version` 1 and every Compose column, and reports anything else as
    `unusable` (`schema`, `corrupt`, `locked`, `io`), never as empty.
  - `readLegacy` returns every tab and Archive entry with its saved state, the most recently active tab as
    selected, and the 14 JS-owned preference keys. `readVisits(afterId, limit)` pages history by id.
  - `applyNativeSettings` copies `ardia.blocking` into `ardia-blocking` (the same keys), splits `browsing.sites`
    into the zoom, Night Shade and app-links maps and their defaults, and copies the thumbnails of regular tabs and Archive entries
    into `files/PageSnapshots`. The thumbnail must sit inside `cache/TabSnapshots` and be a real image.
  - `markImportedWith(receipt)` applies those settings, writes the marker last, opens the gate and starts one
    sync. Every step can run again after a kill.
- **The importer** (JavaScript, `state/legacy/importer.ts`, shared with iPhone). The app starts only when the import
  is done or there is nothing to import; until then nothing runs: no tabs, pages, sync or links.
  - No source: nothing to do. A source done as an import: start. Otherwise the store's own decisions come first,
    even when the source is unusable or can't be asked: a valid receipt (`legacy.receipt` in the preferences
    table, version 1) means only `applyNativeSettings()` and `markImported(receipt)` run, so a kill between the SQL commit and the native
    marker finishes on the next launch. A source without one: import. The old `legacy.importVersion` marker no
    longer skips anything; `skipped-existing` is ignored and `1` (the old iPhone importer) counts as a receipt.
  - The import merges: a tab whose id is already in the store, or a setting already set, is kept as it is; the
    rest is inserted. Tabs, saved states (Archive included), thumbnails (Archive included), settings, history and
    the receipt commit in one SQL transaction. History arrives through `readVisits` in pages of 5,000 inside it.
  - Android ids are kept exactly, because thumbnails are named after them; iPhone ids are lowercased with their
    states and the selected tab. The old app's selected tab is selected after the import, over any newer tab the
    store already had.
  - The transaction stays open across `readVisits`; nothing else may write meanwhile, so the app's lifecycle
    and back handlers wait for boot, and the importer stops (`failed reason=write`) if it finds the transaction
    gone after a page.
  - Every record is imported or counted under a reason (`notWeb`, `duplicate`, `malformed`, `present`, and for
    settings `unknownKey`, `badValue`, `empty`). The source's counts must match what it reads, and the store's
    rows and setting values must match what was written, or the transaction rolls back. The log line
    (`ardia-legacy imported …` or `ardia-legacy failed reason=…`) holds counts and reason codes only.
  - It refuses the in-memory store (a store from a newer version): `failed reason=memory`, nothing marked.
  - Any failure shows a screen in place of the app: Ardia couldn't bring over the tabs and settings, they are still
    on the phone, Try Again. After a second failure, and only where the native module has `startFresh()`, it
    also offers Start Without Them: native opens the gate first, then `legacy.startedFresh` is recorded (not a
    receipt), and the app starts; if either fails the screen stays. The old data is left alone so a later
    version can still bring it over. A source `done` with outcome `startedFresh` starts the same way, and a
    receipt still finishes its native steps over it. Links that arrive while the screen is up run once, in
    order, after the app starts; each link's action finishes before the next starts.
  - Start Without Them calls `legacyImport.startFresh()`. On Android (248b3f68a) it first copies the blocking,
    filter and per-site settings when their files can be read (each file on its own, defaults when not; no
    thumbnails, no rows, as the iPhone does), then writes the marker with outcome `startedFresh` and no receipt, opens the gate, delivers held links and starts sync once, and touches no Compose
    file; `source()` then answers `done` with `outcome: "startedFresh"` (an import gives `outcome: "imported"`). A
    later `markImported` still imports over it. The iPhone (52379113c) does the same: a version 2 marker in
    `Application Support/PhoneSync/legacy-imported.json` with outcome `startedFresh`, the sync hold released and one
    sync requested, the SwiftUI app's store untouched. The blocking, filter and browsing settings it copied into
    the page module's suite at launch stay.
  - Per-site settings (1b33e2c47): hosts with blockers off join Trusted Sites, and a host's Desktop Site applies
    when a page enters that host. The Compose app never writes either flag to disk (Desktop Site lives only in the
    page), so a real upgrader has none to bring; the code handles them if they are there.
- **Names that must survive.** A placed widget, a pinned shortcut, the tile, a share target pinned in Android's share
  sheet and a job WorkManager queued all name a class, so the Expo app keeps every component the Compose app exports
  under the same name. The Compose app's `.share.ShareActivity` is an activity-alias of `.share.PhoneShareActivity`,
  and the alias is the only share target, so Ardia shows once in the share sheet. `apps/phone/test/r8/check-upgrade.py
  <compose apk> <expo apk>` checks the pair:
  - every exported component's name, kind, export and intent actions, and its class (or an alias's target) in the R8
    dex;
  - the widgets' provider meta-data and the launcher shortcuts' targets;
  - SyncWorker under its name, and WorkManager's Room identity hashes;
  - every database, preferences and key name the legacy reader opens.
- **Signing.** Android installs an update only when both apps have the same signing key and the new versionCode is
  not lower. The Compose debug build is signed with the building machine's `~/.android/debug.keystore`. The Expo
  app signs with `packages/phone/android/debug.keystore`, so for an upgrade it is re-signed with the Compose key
  (`apksigner sign --ks ~/.android/debug.keystore --ks-pass pass:android`). The Expo app is versionCode 2, the
  Compose app 1.

#### A Mac for a phone without one

The phones are on corex; the Mac is a hidden Ardia for Mac on shiv. `apps/phone/scripts/phone-sync-mac.mjs` runs on
shiv (a hidden instance with its own data folder and a sync folder in its work folder), and
`apps/phone/scripts/phone-sync-relay.mjs` runs on corex, where it keeps that folder and the phone's
`Documents/Ardia Sync` the same over ssh and the phone's own adb. Each has `start`, `status`, `sync` and `stop`
(`--help` on either). On corex, per phone:

```sh
S=<serial>; R=/Users/shivam-mini/.t3/worktrees/ardia/t3-ffb1082e-c9e4c64b1897b325; W=/tmp/ardia-upgrade-mac-$S
mac() { ssh shiv "cd $R && node apps/phone/scripts/phone-sync-mac.mjs $* --work $W"; }
relay() { node ~/phone-sync-relay.mjs "$@" --serial $S; }
scp shiv:$R/apps/phone/scripts/phone-sync-relay.mjs ~/phone-sync-relay.mjs
mac check                          # refuses an app older than this checkout's native API, and says what to run
mac start                          # prints the folder and the Mac's own device id; the phrase stays in $W/phrase.txt
relay start --mac shiv:$W/folder   # checks the phone's folder with a probe file, then mirrors every 3 s
```

- **The Mac app must match the checkout.** `mac check`, and `mac start` before it launches anything, refuse a
  Debug app whose binary is older than `packages/shell/ios/AppModule.swift` (where the native API version lives),
  or Pods behind `Podfile.lock`. Its JavaScript would otherwise stop at once with "native API skew: this JS bundle
  needs native API N, but the app was built with M". They print the commands that bring it up to date:
  `scripts/agent/locked pod -- sh -c 'cd apps/browser/macos && LANG=en_US.UTF-8 LC_ALL=en_US.UTF-8 pod install'`
  when the Pods are behind, then the `build-app --as phone-sync-mac` line from `--help`. pod install can re-quote
  `MARKETING_VERSION` in `apps/browser/macos/Ardia.xcodeproj/project.pbxproj`. If `git diff` shows only that,
  write HEAD's copy back (`git show HEAD:<path> > <path>`), so it never reaches a commit.

- `mac status` (or `mac sync` to sync first) prints every device the Mac sees with its id, name and kind, each
  device's open tabs, and the Mac's own tabs. `mac send https://example.com/x` sends a tab to the phone.
- `relay status` shows the last pass and the latest copies and deletions; `relay sync` runs a pass now.
- Connect the phone (Compose or Expo app): Settings › Sync With Mac › Connect to Your Mac. Step 1, Enter Words:
  the app has one field for all 24 words. Put the cursor in it and run `relay type-phrase`: it reads the phrase
  over ssh and types it through adb's standard input, so it never appears in a command, its output or a
  transcript. MIUI refuses injected text (`INJECT_EVENTS`), and `relay type-phrase` says so. The MIUI method, used
  on the F4 for upgrade14: a short script on corex reads the phrase with `ssh shiv cat $W/phrase.txt` into a
  variable and hands it to the test tool's own set-text action on that field (agentos `set_text`), printing
  nothing, so the phrase never reaches the screen, the log or the transcript. Never print the phrase or pass it as an argument.
  No screen read, screenshot, recording or accessibility dump is taken from the moment the phrase is in the field
  until the app has left Step 1. Neither app hides it there: the Expo field shows the words as typed
  (`keyboardType` `visible-password`, no autocorrect, autofill or spell check), and so does the Compose one
  (`KeyboardType.Password`, which keeps it out of the keyboard's learning but has no visual transformation). Only a
  private tab sets the Recents and screenshot protection. A screen read of that page captures the words. Step 2, Choose
  Folder…: in the system picker open Documents › Ardia Sync, then Use This Folder and Allow.
- When done: `relay stop`, then `mac stop` (it quits the instance and deletes `$W`), then
  `adb -s $S shell 'rm -rf "/sdcard/Documents/Ardia Sync"'` (the inner quotes are for the phone's shell, which
  would otherwise split at the space).

Checked without a phone: the Mac side started with the AGENTS.md rules (a Debug build, never the installed app,
`open -g -n`, `ARDIA_BACKGROUND=1`, a throwaway data folder), turned sync on, printed its phrase and devices, and
stopped cleanly. The relay ran on corex against shiv's folder with a stand-in for adb: copies, an idle pass,
deletions both ways and the loop. On shiv, a second hidden instance joined through the relayed folder with the
phrase; the Mac listed its id and its tab, and a tab sent from the Mac arrived once. On a phone: the connected
upgrade passed on the F4 (upgrade12, 9f37754cf's relay): probe, copies both ways, the same device id through the
import and every held kill. A file that vanishes between `find` and `stat` is now skipped rather than failing the
pass.

#### Upgrade tester script

Use the Compose APK and the Expo upgrade APK built for this run (same key), named here `$COMPOSE_APK` and
`$EXPO_APK`. Watch `adb logcat -s ReactNativeJS:I ArdiaJS PAGELAB` throughout (the lab's own lines are all under
`PAGELAB`), and `adb logcat -b crash` for crashes.
`P=com.ardia.browser.android`. The lab is `adb shell am start -n $P/com.ardia.browser.android.MainActivity --ez com.ardia.phone.PAGE_LAB true`,
then Upgrade; opening the lab never runs the import, and while the import waits its page area stays blank ("no
state"). A launch intent reaches a process that is already running, so to get from the app to the lab (or back)
force-stop first.

The kills, the failure screen and Start Without Them each end an import, so the script is three passes, each from a
fresh Compose setup (steps 1 to 3): pass A (steps 4 to 10: the reader, the kills, the import, a relaunch, Compose
back), pass B (step 11: the failure screen, then an import) and pass C (step 12: Start Without Them).

1. **Start from the Compose app.** MIUI refuses a fresh `adb install` (`INSTALL_FAILED_USER_RESTRICTED`), so
   install `$COMPOSE_APK` through the phone's own installer. If Ardia is on the phone, remove it in the phone's
   settings first (an Expo build has another key). `adb install -r` works over adb for every later update.
2. **Set up the Compose app as a tester has it.** Finish onboarding, then:
   - Open at least eight tabs and open the deck so each gets a thumbnail.
   - Archive two tabs (closing a tab archives it), one of them after going three pages deep. The Compose app keeps
     back history and scroll position only for archived tabs, not for open ones.
   - Visit about 30 pages. The Compose app has no History screen; history shows in search results.
   - In Settings: the color, search engine, search suggestions (off), auto-open keyboard (off), the auto-archive
     interval and Open App Links In (App).
   - In Site Settings: Night Shade (Automatic), swipe navigation, collapse bottom bar; zoom on one site and Night
     Shade on another; blocking: cookie banners off, a trusted site, a line in My Filters, one list off.
   - The Reader's size, serif and theme.
   - Connect sync. With no Mac of the tester's own, start the Mac on shiv and the relay as in "A Mac for a phone
     without one" (`mac start`, `relay start`) and leave both running for the whole pass. In the Compose app, connect
     with that phrase and Documents › Ardia Sync. Within a minute `mac sync` lists a `phone` device with the phone's
     name and an id, and its open tabs; the Compose app's Sync page lists the Mac. Send one tab each way:
     `mac send https://example.com/before-upgrade` arrives on the phone once, and a page opened on the phone shows
     under the phone's tabs in `mac sync`.
   - Not carried, because the Compose app doesn't store it: per-site Desktop Site (shown in the page menu but never
     written to disk) and open-in-app per site (there is no such control).
   Passes B and C need only a few tabs, one archived tab, a trusted site and a My Filters line.
3. **Write down the state.** Do this before anything else:
   - Screenshot the deck, the Archive, search results for an old visit, every settings page you changed, and the
     Mac's device list (Settings › General › Sync on the Mac, with the phone's device id in its detail; with the helper, save
     the output of `mac sync`, which has the phone's id and its tabs).
   - Run `adb shell am force-stop $P`.
   - Run `adb shell "run-as $P sh -c 'sha256sum databases/* shared_prefs/ardia.*.xml cache/TabSnapshots/*'"`
     and save the output. (`run-as` works only on the Compose debug build; the Expo build can't be inspected so.)

Pass A

4. **Install the Expo app over it.** `adb install -r $EXPO_APK`. Don't open the app yet.
5. **Reader check.** Open the lab, tap Read source and Read everything (`grep "PAGELAB upgrade"`):
   - The source is `pending`, with the tab, Archive and visit counts from step 2.
   - `read` shows every tab and both Archive entries, `states` at least the archived one that went three pages
     deep, `thumbnails` one per card that had a picture (Archive entries included), and `selected` the tab that
     was open.
   - `preferences` lists the keys you changed, and `visits` matches the source's visit count.
   - The lab's page area stays blank with "no state": the page engine waits for the import. Force-stop.
6. **A kill at each durable step.** A lab build can hold the import for 20 s at a step, through
   `--es ArdiaImportPause <step>`. Do these three in order, each from a stopped app:
   - `adb shell am start -n $P/com.ardia.browser.android.MainActivity --es ArdiaImportPause afterReceipt`. When logcat says
     `PAGELAB upgrade paused at settingsStart`, send a link to the held app:
     `adb shell am start -a android.intent.action.VIEW -d https://example.com/held-a -n $P/com.ardia.browser.android.MainActivity`. It does
     not open; the import is still waiting. Then run `adb shell am force-stop $P`. The SQL receipt is written, and
     the native settings and the marker are not. The link was kept on disk, so it survives the kill: it must open
     in step 7, once. (Don't send the link from a stopped app: that launch runs the import with no pause.)
   - The same with `afterSettings`, killing at `paused at settingsDone`. This launch finds the receipt, so it only
     applies the native settings (no `ardia-legacy imported` line). Send no new link: `held-a` from the first
     kill must survive this one and the next.
   - The same with `beforeMarker`, killing at `paused at beforeMarker`, again with no new link.
   Report the `ardia-legacy` and `PAGELAB upgrade` lines from each. With the helper, run `mac sync` after each
   kill: still only the step-3 phone id (a held import never makes a second device).
7. **The import.** Open the app normally. The import finishes from the receipt, nothing is imported twice, and
   `example.com/held-a` opens once, after the deck. Then check every item against step 3:
   - The deck has every tab in the same order, the same tab is selected, and each card shows its thumbnail.
   - The Archive has both entries with their thumbnails, and restoring the one that went three pages deep goes Back
     through them.
   - All the visits are there (History in the app, and search finds old ones), with no visit twice.
   - Auto-open keyboard is no longer in Settings, and the app never raises the tray on a normal launch whatever its
     imported value (#7179): on step 7 the held link `example.com/held-a` opens as expected, and a subsequent cold
     launch with no incoming or held action lands on the start page with no tray and no keyboard.
   - Every other setting you changed holds: the color, search engine and suggestions, auto-archive,
     Open App Links In, Night Shade, swipe, bottom bar, the Reader's size, serif and theme, each site's zoom and
     Night Shade, cookie banners, the trusted site, My Filters and the list you turned off.
   - Onboarding doesn't show (it does when the Compose app's onboarding wasn't finished).
   - In the lab, Read source gives `done` with `outcome imported`.
8. **The device the Mac sees.** On the Mac, the phone appears once, under the same name and device id as in step 3.
   It is not a second, new device. A tab sent from the Mac arrives, and one sent from the phone reaches the Mac.
   With the helper, after the import:
   - `mac sync` lists the phone under the step-3 id and no other phone, with the phone's tabs.
   - `mac send https://example.com/after-upgrade` arrives on the phone once, by itself, within about 20 s, with
     the app in front and nothing tapped (sync cycles every 15 s in front; sync11 and earlier needed Sync Now).
     Note the seconds from `mac send` to the toast. Not twice, not again after a force-stop and relaunch.
   - A page opened on the phone (`https://example.com/opened-after-upgrade`) shows under the phone's tabs in the
     next `mac sync`.
   - Settings › Sync With Mac on the phone shows it connected to the Mac, with no folder picker and no phrase
     asked for.
   Report the `mac sync` output from step 3, after the import, and after step 9, and the `relay status` lines.
9. **Relaunch with no second import.** `adb shell am force-stop $P`, then open the app twice. Each time, the deck,
   the Archive and History have the same counts as step 7 (nothing doubled), no `ardia-legacy imported` line, and
   `example.com/held-a` does not open again. With the helper, after the second relaunch, `mac send
   https://example.com/after-relaunch`: it arrives once, by itself, within about 20 s, as in step 8.
9a. **One tab per typed address** (the double tab after sync9's upgrade). With sync connected, open the tray and
   type `example.com/typed-after-upgrade`, then tap Go; then type `example.com/ime-after-upgrade` and submit it
   with the test tool's ime_enter. For each, `adb logcat -s PAGELAB` must show, in order, one
   `PAGELAB completion submit #n "…" via …`, one `PAGELAB completion js received submit #n "…"` with the same
   n, and one `PAGELAB tab opened … origin typed`; the deck gains one tab, and the next `mac sync` lists the
   address once. If two tabs open, report every one of those lines: two native numbers mean the field emitted
   twice, two received lines with one number mean the event was delivered twice, and a second `tab opened`
   line names the path that opened it (`origin received-from-mac` is a tab coming back through sync).
10. **Install the Compose app back.** `adb install -r -d $COMPOSE_APK`. It opens with the tabs, Archive, visits and
    settings from step 2, as if the Expo app had never run. Run the `sha256sum` from step 3 again: every line
    matches.
    Going back to a lower versionCode works only when the installed app is debuggable or the phone runs a
    userdebug or eng build. The Expo upgrade APK is a release build (not debuggable), so on a user build
    (`adb shell getprop ro.build.type` says `user`) `adb install -r -d` fails with
    `INSTALL_FAILED_VERSION_DOWNGRADE`, and `run-as` fails for the same reason; the F4 is such a phone. There,
    skip this step and the step-3 hashes. The evidence that the Compose files are untouched is then indirect:
    the reader copies the Compose database and the thumbnails it needs into its own folder and opens only the
    copies, never the originals (its `PAGELAB upgrade` lines), and the hashes and the Compose-back check come from a phone where the downgrade works; report which
    phone was which. Removing the Expo app (`adb uninstall $P`) deletes the Compose data with it.

Pass B (after steps 1 to 3 again)

11. **Failure screen, then an import.** `adb install -r $EXPO_APK`. Open the lab, tap Make source unusable
    (`source reports unusable (io)`; no Compose file is touched), then force-stop and open the app normally.
    - The "Couldn’t Bring Over Your Tabs" screen shows in place of the deck, and logcat has
      `ardia-legacy failed reason=unusable_io`.
    - Send a link while the screen is up:
      `adb shell am start -a android.intent.action.VIEW -d https://example.com/held-b -n $P/com.ardia.browser.android.MainActivity`. It does
      not open.
    - Tap Try Again: the same screen, now with Start Without Them and its note under it. Don't tap it.
    - Force-stop, open the lab, tap Make source usable, force-stop, then open the app normally. The import runs,
      the deck appears, and `example.com/held-b` opens once (it was kept across the restart). Compose back as in
      step 10: every sha256 matches.

Pass C (after steps 1 to 3 again, with a trusted site and a My Filters line set in the Compose app)

12. **Start Without Them.** `adb install -r $EXPO_APK`. In the lab, Make source unusable; force-stop; open the app,
    send `https://example.com/held-c` as in step 11, Try Again, then tap Start Without Them.
    - The app starts with no imported tabs (at onboarding when there are none), logcat has the started-fresh line,
      and `example.com/held-c` opens once. The trusted site and the My Filters line are there (blocking, filter and
      per-site settings are kept when they can be read); search suggestions are back to their default, because app
      settings come only with an import. Sync's page in Settings shows the Mac (sync runs), and a link sent now
      opens at once.
    - In the lab, Read source gives `done` with `outcome startedFresh`. Make source usable, force-stop and open
      the app twice: it stays started fresh, with no failure screen and no import.
    - `adb install -r -d $COMPOSE_APK`: the Compose app still has its tabs and settings, and every sha256 matches.

## Deck speed

Every interaction in a lab build prints one line, `PAGELAB perf <interaction> <window>ms | js … | ui … | renders … | look …`:
- js and ui are the frames each thread produced in that window (count, median, 90th percentile, worst, and frames over 1.5 budgets at 60 Hz);
- renders counts React renders by component;
- look gives the native look's recording, held layers and animations.

The render thread and the GPU don't appear there, so every run pairs the lines with gfxinfo over the same steps.

**Reanimated's props registry.** Reanimated keeps the last animated props of every view it has moved, and on each
React commit its commit hook clones every view in that registry with those props, which Fabric then mounts as one
UPDATE_PROPS each. It drops a view only once the view's animation has settled and React has been handed the final
style (`FORCE_REACT_RENDER_FOR_SETTLED_ANIMATIONS`, a 500 ms collector). cfbdc5050 turned that off, so a deck card
wasn't redrawn once after each settle. That left every view that had ever animated in the registry: on the F4 each
React commit while a page was up carried a median of 88 UPDATE_PROPS (8.8 ms of main thread), on every commit of
scrolling, the bar's collapse, pinch and sheets. It is on again: the same commits carry a median of 5 (0.6 ms), the
URL bar drags' frames over 33 ms went from 67 to 48, and idle CPU is unchanged (20.6% and 19.9%). The windows start at a deck pan (1.2 s), the deck's open (0.9 s), a card's open (0.9 s) and the tray's open (0.8 s).

#### The swipe into the deck (both phones)

The owner's reference is Safari's swipe up on its bottom bar (#2607; the measurements are in
`/tmp/ardia-b16/shots-before/REPORT.md` when that pass ran). What it does here:

- **The live page moves, not a picture.** The Pan on the bar (`barSwipeUp`) writes two shared values on the UI thread,
  `deckPull.shrink` and `deckPull.travel` (`state/browse/deckPull.ts`), and everything else derives from them in
  worklets: the page's transform (`PagePull` in `components/browsing/PagePull.tsx`), the deck's cards, backdrop and
  chrome (`useDeckPulled` in `components/tabs/deckPulled.ts`) and the bar's glyphs. No React render sits between a
  touch move and its frame. The geometry is pure and tested in `lib/deckPull.ts`.
- **The page is aimed at its own card.** `pullPagePose` takes the page from the full screen to the frame of its card in
  the deck (its slot in the stack, or its tile in the grid): width, centre and corner together. The shrink is spread
  over about a third of the screen's height of travel (`DECK_PULL.travelShare`, 325 pt on a Pro Max), so a flick lets
  go while the page is still moving; past that the page only rises a little, with resistance, and never gets smaller
  than the card, so the release finishes the same move and nothing turns round.
- **The page eases to the finger.** Each touch move sets where the page is heading and a stiff critically damped
  spring takes it there (`DECK_PULL.followResponse`, 0.12 s), so a fast flick, whose first touch move is already far
  up, can't jump the page there in one frame. The landing spring takes over from that spring with the page's own
  speed, whether or not the page had caught the finger up.
- **It opens centred.** The tab view opens with the current card centred and fully visible, from the swipe and from
  every `showDeck()` caller (`openingDeckScroll(index, count, true)`), on both phones. Android used to open with the
  newest tab one slot right of the focused card.
- **The deck is already there.** The deck waits under the page, laid out and parked off screen by a
  transform (not `display: none`, and never by opacity, which glass can't sit under), with the page in a layer above
  it (`PageLayer` in `App.tsx`). The waiting deck publishes the card's frame (`publishDeckStandby`); a swipe begins
  only when that frame is for the page's tab, and otherwise falls back to the tap path below.
- **A parked deck isn't drawn (Android).** The deck's root is a native `DeckPark` view that turns itself `INVISIBLE`
  while its transform holds it wholly outside its parent, so HWUI skips its tree every frame (prepareTree on the F4's
  url-bar collapse fell from 1.1 to about 0.8 ms a frame, #5542). It is visible again the moment any of it comes back.
  A touch-down on the Tabs button or the bar wakes the deck (`deckPull.warm`), which brings it back under the page
  before the landing's first frame, so that frame doesn't also pay for recording the deck.
  `DeckPark` is an `ExpoView`, which is a `LinearLayout`, so it lays nothing out and measures nothing itself
  (as `MotionView` does): its own layout pass put the cards and controls beside the backdrop, one deck width to the
  right, and the first Tabs tap after launch showed an empty deck. It also keeps the visibility React asks for apart
  from parking, because Fabric sets `VISIBLE` after every layout of a view that isn't `display: none`: a parked deck
  stays hidden through that, and a deck React hid stays hidden when it comes back on screen. JS takes the native
  view only when the binary says it has it (`hasDeckPark`), so new JS on an older debug binary keeps a plain `View`.
- **Release.** `pullLands` commits on distance (90 pt past recognition, which is about Safari's 100 to 150 pt of whole
  travel) or on a flick of 900 pt/s; a drag back down at 250 pt/s always returns. The landing is a critically damped
  spring that carries on at the page's speed; the deck's header fades in on `deckPull.reveal` during it, as Safari's
  does, and the other cards slide out from behind the page on the same value (`pullTuck`): they wait behind it at
  80% size and full opacity, so nothing fades in and no frame carries a step. The deck is woken (unparked, cards
  drawn under the page) when the finger touches the bar, before the swipe is recognised, so the first drawing of the
  other cards is paid while nothing moves. Let go early and the page springs back; nothing was unmounted, so the page, its scroll
  position and the bar are as they were.
- **The handover never waits for a picture** (#deck-instant, 2026-11-22). The landing is a 0.15 s critically
  damped spring (0.18 s until round 4, which felt slow next to the press) that fires its completion when it is
  visually done (`energyThreshold` 1e-4, about 165 ms), not at rest; a flick's speed is capped so the spring can't overshoot the card. On that frame the live page is hidden and
  the deck's own card shown (`handOverDeckPull`), and the surface changes to the deck one frame later, so the deck
  takes over about 180 ms after the press (it was 730 ms on the iPhone simulator and 810 ms on the F4 before
  #deck-instant). It takes taps from the first frame of the landing: a tap on a card while the page lands
  (`hurryDeckPull`, caught by the pull blocker over the page) hurries the landing on a 0.07 s spring that carries
  on from the landing's own speed, so nothing jumps, and the tapped card opens as the deck takes over. The waiting
  deck publishes its cards' resting places with its target (`DeckHit`), and the tap picks the card whose resting
  place is under the finger (`deckCardAt`, which measures a pile card from its centred, scaled frame); a tap
  anywhere else is left alone. In Grid the waiting grid publishes no tile places yet, so a tap there waits for the
  grid to take over. A landing token makes the hurried
  landing's first spring, cancelled by the second, do nothing when it ends. Reanimated treats a spring to the same
  value as the same animation and keeps its constants, so the hurry aims a millionth past the card. Scrolling
  while the deck lands isn't taken: the scroll gesture lives in the deck, under the page, and handing a live pan
  across the switch was left for later. The page is not unmounted in that commit: the page in front stays mounted and hosted
  under the deck, parked off screen (`PageLayer`'s `unseen` move, which leaves its pinned insets alone), so opening
  that card again shows the same page view with no re-host (#5374). Only the page that was in front when the deck
  took over is kept: a deck shown with no page in front (a launch into the deck, a closed front card, a Space switch)
  makes none behind it, and another tab's page is still made when its card opens. A parked page is told so
  (`PageParked`, the native `parked` prop) and stays quiet: its page requests wait for its card to open, its bar
  offers no search anchor, it withdraws Handoff and stops tone sampling, its cover's deadline stops, and its pull
  reaction leaves the shared bar flags to the page being pulled. Keeping the shrunken live page *visible* over its card while the deck was the
  surface was tried and dropped, because the React commit that switched the surface reset the page's animated pose
  for one frame on both phones, a full-page flash; parking it off screen in the same commit has no such frame. On
  the iPhone simulator this took the card open's worst UI frame from 66.5 to 44.8 ms (61 to 16.7 ms after a bar
  swipe), its React renders from about 20 to 10 and its re-hosts from 5 to 0 per run, at no memory cost (1929 MB
  against 1906 to 1912 MB over alternating runs). A card keeps the last picture that has loaded under any newer
  one until a newer one has loaded too (`TabFace`), so a new capture landing in the deck never shows the card's
  colour or its face in between, and a picture that has never loaded in this run shows the tab's face, never the bare
  colour. A card whose picture hasn't painted when the deck takes over is counted as `deck_pictures_late`; a tab
  that has never had a picture isn't. A picture taken for the deck never falls back to copying the window on Android
  (`windowCopy: false`), since by then the deck may be over the page. Each deck entrance carries a token, so a late
  capture or hold from an earlier entrance can't let go of a later one's page, and a second card tap while a grow
  is claimed is dropped. The 1.5 s in-flight clock of a pull starts at its release. The page's picture is kept current while the page is quiet
  (`keepFrontPictureCurrent`): on the idle callback 500 ms after the page settles (a load, a tab switch, a card open)
  and when the front page's scroll comes to rest, the page is copied if its picture isn't current. Never on a timer,
  so a page that keeps changing (a video) is copied once per settle, not over and over. A Tabs tap then finds the
  picture current and copies nothing. When it isn't (the first tap after a launch, or right after a scroll), the
  capture starts with the pull on iPhone: the on-screen copy is synchronous and holds the first frame about 33 ms
  on the simulator (first frame 48 ms). Moving that copy to the frame after the motion starts was tried and dropped:
  it became a 60 to 80 ms frame in the middle of the landing. Taps that copied at the press are counted as
  `deck_pictures_at_press`. On Android a pull never copies the page: the card shows the picture kept current while
  the page was quiet. Copying it once the landing had started (the draw runs on the main thread, 20 to 60 ms on the
  F4, so it could not go before the first frame) dropped the moving page for one frame on the F4 when the page had
  a video playing, showing the tucked card behind it: 5 in 45 landings with GitHub Explore in front, against none
  in 30 without the copy and none on main. No other copy of the page in front (a load's settle timer, the leaving
  picture, the quiet-page copy) runs while a pull or a card's growth is in flight, on either phone: on Android it
  would drop the moving page, and on iPhone the synchronous copy stalls a landing frame; the settle timer retries
  once the pull is over. A capture is skipped when the page reports its picture still current
  (`snapshotIsCurrent`). A second request for the tabs while a landing is in flight is ignored; one whose landing
  never reported back stops being in flight after 1.5 s, so a lost callback can't leave the Tabs button dead.
  The live page and its picture agree to the point because the page
  view pins its insets while it moves (`pinsSafeArea` on `ArdiaPageView`): a transformed view's safe area shrinks as
  it leaves the status bar, and the web view's content used to slide inside the page by up to 60 pt during the pull.
- **No second motion.** When the "Archive inactive tabs" capsule is due, the waiting deck lays its cards out for it
  before the pull (`archivePlanned`), the page lands on the shifted card, and the capsule is offered at once at the
  handover (`offerArchiveCardNow`) and fades in over cards that don't move. The capsule's behaviour at other times
  is unchanged.
- **One bar.** The two bars have the same three shapes (48 pt circle, capsule, 48 pt circle; the deck's sits 0.5 pt
  lower). The browsing bar's glass stays for the whole pull and moves that 0.5 pt with it. Its glyphs fade out as the
  page's bottom edge rises 8 to 44 pt and the tab view's glyphs (the Incognito eyes, Search Tabs, +) fade in on the
  same glass from 36 to 66 pt (`PullGlyphs`, `PullGhost`). When the page's bottom edge has cleared the bar the deck's
  own bar takes over in one React commit (`usePullBar`): its glass on, the browsing bar's glass and ghost glyphs off.
  It gives the bar back the same way if the finger comes down again.
- **The tap is the same motion.** `showDeck()` lands the page from rest through the same worklets
  (`landDeckPullFromRest`) when a page is showing and the pull is armed. The waiting deck is mounted when the page
  goes quiet: 500 ms after it settles, past the search tray's departure, then on the next idle callback
  (`whenIdle`), where it was a fixed 600 ms, and its held state is
  refreshed the same way after a tab switch. If it still doesn't hold the page's card, the tap asks it once and waits
  one frame; when that isn't enough (the page is covered, or the deck isn't ready) the old entrance runs at once and
  shrinks the card on the next frame, with no wait for its capture or its picture. On Android, where that entrance
  keeps the page under the deck, the page's capture is taken when the shrink has landed and the page unmounts after
  it (at most 400 ms).
- **Opening a card is the reverse.** The deck's own card grows from its place on the same
  values (`growDeckPull`, response 0.15 s, like the landing), the other cards tuck in behind it, the header's glyphs fade out, and
  the live page (already mounted and parked when it is the page the deck was opened from, otherwise mounted only once
  the card has landed, since mounting it mid-growth stalled the growth for over 100 ms) is shown and takes the card's
  place as soon as it is laid out and, on iPhone, its native page view has reported its web
  view hosted (`reportsHosted`). The reveal used to run on layout alone, which React Native's new architecture delivers before
  the main thread mounts the page's views, so in about one open in ten the deck showed through an empty page layer
  for 2 to 3 frames (#4546); Android doesn't report hosting and still hands over on layout. Neither waits for the
  cover's picture to paint. The growth hands over from its spring's completion (about 200 ms), with a 600 ms fallback if that never reports, and
  a grow the UI thread refuses hands over at once. The bar then cross-fades back to the page's in 150 ms. In Grid a tile still opens with the older cut. The separate opening card is now only used in the classic design.
- **Grid.** With Grid chosen the waiting deck holds the grid, centred on the page's tab, and the target is that tile.
- **Reduce Motion.** Nothing tracks the finger, nothing moves and nothing waits (#2647). What the swipe and the tap
  do depends on what the page's card can show at once:
  - **Its picture is painted** (the usual case): the page cross-fades over the deck at rest in 150 ms, starting in
    the frame the request is handled (`fadeDeckPullFromRest`, with `ReduceMotion.Never`, since Reanimated otherwise
    skips the fade and cuts). When the fade ends the deck takes over at once and the fresh capture replaces the
    card's picture when it has loaded.
  - **It has no painted picture** (a page never captured, or a newer picture the waiting deck hasn't drawn): no
    fade. The page is cut into its card (`cutDeckPullFromRest`) and the deck takes over on the next frame.
  The waiting deck takes each new picture of the page in front as it lands (`showHiddenDeckThePicture`), so the
  first case is the common one. It does so with normal motion too: when it didn't, a card whose stored picture
  failed to load (the first launch after an update on iPhone) showed the tab's face for two frames at the
  handover before the fresh picture drew. A touch on the bar wakes the deck under the page and draws the page at 99% (`deckPull.primed`), which makes
  the compositor draw both before the fade: without it the first fade after a launch stalled about 90 ms and
  showed in two frames. The bar keeps the browsing glass through the fade, with the tab view's glyphs fading in on
  it, and the deck's bar takes over after. Opening a card is a fade too (`growDeckPull(…, steady)`): the deck holds
  still, can't be dragged or scrolled by an accessibility action, and stays the surface, the page is made under it unseen, fades in over it once it is laid
  out and its cover has painted (five to seven frames after the tap on the simulator), and the deck lets go when
  the fade has ended. The fade's end commits the opened tab only if its opening is still the active one: if a link
  or anything else has put another tab in front meanwhile, the open is cleared and that tab stays selected (#2664). Grid's tile open, and the old entrance when it runs (search, a menu or the reader open, or
  the deck not ready within 0.5 s), are still cuts under Reduce Motion.
- **A request that outlives its page is dropped.** If the tab in front changes, or the surface does, while a tap
  is still waiting for the deck to report (one frame), the request is cleared and nothing opens; with the same
  page still in front it falls back to the old entrance.
- **Android takes the same pull** (the owner, 2026-11-19: all of iPhone's deck and page parity on Android except
  Material You). Every piece above is shared: the Pan on the bar, its 22 pt recognition and 90 pt or 900 pt/s
  commit, the page layer over the waiting deck, `useDeckPulled`, `PullGlyphs`, `PullGhost`, `usePullBarShift`, the
  landing, the handover, the card growing back and the Reduce Motion fade. Android's differences are only where its
  platform differs:
  - the card's corner the page shrinks to starts from the display's own corner (`screenCornerRadius`), as the pager's
    does, rather than iPhone's fixed one;
  - the page view doesn't pin its insets: `pinsSafeArea` is iPhone's alone, because an Android view's window insets
    don't change when it is transformed, so the page and its picture already agree;
  - on Android's solid chrome, the browsing bar keeps its place through the pull and cross-fades to the deck's
    glyphs. It holds those glyphs until the deck takes over, so there is no intermediate swap to an empty bar;
  - the deck's bar, and the start page's, sit exactly where the browsing bar does (`floatingBarCenter` in
    `lib/deckGeometry.ts`, one place for all three): 21.5 dp above the screen's bottom over a gesture handle, or 8 dp
    above a 3-button bar, so the bar doesn't move during the pull. iPhone's deck bar keeps its place over the home
    indicator, 0.5 pt lower. The deck's bar used to sit 11 dp above the gesture inset on Android, low enough that
    MIUI's gesture handle sat on Search Tabs. When the keyboard is up, Search Tabs rises to 8 dp above the keyboard's
    top, measured from the window's bottom, so the navigation inset isn't counted twice;
  - the page stays mounted under the deck, parked off screen with its WebView hosted, and the deck takes it over
    through the deck turn (`ownDeckAtCut`) on the last frame of the landing (`cutsAtLanding`), not on the press. A
    Tabs tap, a bar swipe and a card tap in the deck run the same springs as iPhone: the page shrinks into its card
    on `DECK_PULL_SPRING.land`, and a tapped card grows to the page on `DECK_PULL_SPRING.grow` from the deck's tap
    worklet (`growPosedCard` in `TabDeck`), which opens the tab and lifts the page's bar only when the growth lands.
    Both settle in about 165 ms. Under Reduce Motion both still cut at once (`cutsAtOnce`). From #4244 until
    2026-11-30 Android cut straight from the page to the deck and back in one frame, which raters read as a jump.
- **Nothing lands after its page has gone.** A cancelled touch (the system taking the gesture, or the bar turning off
  mid-swipe) ends the Pan with `success` false and always returns. A pull still tracking when its gesture
  finalizes without an end, when its page view unmounts or when the tab in front changes (`abandonDeckPull`, from
  `disarmDeckPull`) springs back too. A landing still running when its page view unmounts or the tab in front changes
  is dropped on the spot, so the new page in front shows at once instead of waiting out the old landing hidden; a
  landing whose page is no longer in front when it settles hands over nothing (`enterDeckFromPull`). While a card
  grows from the deck, the deck takes no drag or close, and a card closed elsewhere (sync, another window) moves the
  growth's index with it, so the growing card stays the one that opens.
- **One growth at a time, owned by its record.** A card growth on Android is one record made on the UI thread by
  `growPosedCard` (`CardGrowth`: token, card, phone layout); the card is also its destination. It is made only from a
  settled deck with no record, so every way of opening a card (tap, two fingers, a screen reader, a deck command)
  goes through that one claim. Each later step names the token it belongs to and does nothing when the token isn't
  current: preparing the destination (`cardGrowthBegan`), landing (the spring's end, `openPosedCard`, the posed
  `open`), and ending (`endGrowth`, from a cancelled spring, the card leaving the deck, a phone layout change or a
  failed open). Only the record's holder clears the destination, and only while it is still that card's. Ending
  settles the deck in place and never opens the card.
- **Back.** Android's Back does nothing while a pull is landing, waiting for the deck or handing over
  (`deckPullCommitted`), so it can't take the page back a step as it shrinks into its card; during the tracking and
  the return it behaves as on a page at rest.
- **Landscape** takes the pull too, aimed at the landscape card. The closed and open Duo take it as any iPhone does
  (#2840); `wide` and `split` never show the deck.

In a lab build every pull prints `PAGELAB perf deck pull <ms>` for the time under the finger, then
`PAGELAB perf deck pull landing 900ms` (or `deck pull return`). A tap prints only the landing line. An accepted sideways swipe
on the bar prints `PAGELAB perf tab switch 900ms`, from the release through the arrival, and a warmed neighbour prints
`PAGELAB neighbour <id> warmed beside <id>`. On iPhone `labLog`
now goes to the unified log through `NSLog` in test builds (`ArdiaPhoneSystem.labLog`), so the lines can be read with
`xcrun devicectl device process launch --console …` or
`log stream --predicate 'eventMessage CONTAINS "PAGELAB"'`; before this they went to `console.log`, which a Release
build drops.

To measure without a finger, launch a lab build with `-BrowseDeckPull <n>`: once a page is showing and the deck is
waiting, it replays a fixed finger path through the gesture's own worklets (`replayDeckPull`): n pulls of 220 pt in
0.35 s released at 630 pt/s, each followed by opening the same card again, then one pull of 50 pt let go at rest,
which returns. It ends with `PAGELAB deck pull script done: <committed> of <n> committed, <returned> returned`. It
works on whatever tabs are open and leaves the same tab selected; with no page showing it only logs.

#### Deck speed tester script (lab build)

Run it once with the look off (lab › Look) and once with it on, at animator scale 1. `$P` is the package. Swipes are in pixels for a 1080-wide screen; scale them for others.

The tab count is part of the run. Deck speed depends on it: with up to 19 tabs every card stays mounted, and with more the deck mounts cards as it moves (sync19 ran 26 tabs against sync16's 9, and its deck scroll looked twice as slow for that reason alone). So:
- State the count before you start: 9 unless the brief says otherwise (26 for a large deck). Every tab must have a picture: open each site and wait until it has loaded, then launch with `--es ArdiaDeck "warm"` and wait until the `PAGELAB snapshot` lines stop.
- Check it before every measured step: each deck open logs `PAGELAB deck shown with N tabs, M private`. If N isn't the stated count, or M isn't 0, fix the tabs before measuring; tabs sent from a Mac or opened by an earlier check count too.
- Print it with every result: `tabs=N (checked HH:MM:SS from the deck line)` at the top of each gfxinfo and perf file, and the count in the report's table. Two runs with different counts aren't compared.

1. `adb logcat -c`, then `adb shell dumpsys gfxinfo $P reset`.
2. Deck scroll: open the deck. Five times, `adb shell input swipe 860 1300 220 1300 300`, then 1.5 s idle; then five times the other way, `adb shell input swipe 220 1300 860 1300 300`. Save `adb shell dumpsys gfxinfo $P > scroll-<look>.txt`.
3. Reset gfxinfo. Deck open: from a page, tap the Tabs button, wait 1.5 s, tap the focused card, wait 1.5 s. Repeat five times. Save gfxinfo as `open-<look>.txt`. The same loop gives both "deck open" and "card open" lines.
4. Reset gfxinfo. Tray open: from a page, tap +, wait 1.5 s, Back, wait 1.5 s. Repeat five times. Save gfxinfo as `tray-<look>.txt`.
5. `adb logcat -d -s PAGELAB | grep "PAGELAB perf" > perf-<look>.txt`.
6. Report from each gfxinfo file: janky frames %, 50th and 90th percentiles, GPU 50th percentile, "Number Slow UI thread" and "Number Slow issue draw commands". From the perf lines, the median js and ui p50 per interaction and the renders.

#### Timing opens and launches from a recording

Time a deck open, a card open, a flick or a cold start from a screen recording only with `apps/phone/test/phone-runs`'s
`rec.sh`, `vtool.py` and `opentimes.py` (the phone-runs README has the commands). They take every frame's time from
screenrecord's own per-frame stamps and every touch from the phone's input log. Recordings timed from the moment
screenrecord was started are off by however long its encoder took to deliver the first frame, 235 to 590 ms and
different on every recording (found on the M3 on 2026-11-16), so their times don't compare between recordings or
visits. **Open and launch timings measured on the M3 before 2026-11-16 are not comparable**: the testers' openana.py
used that clock, including the expo58b runs that read the upgrade as faster. The F4's runs used the frame stamps and
stand.

#### Against the Compose release (F4, 2026-11-15)

One session on the F4, medians, the Compose app's release build (OLD) against sync23 (React Native 0.81) and expo58b
(Expo 58). From `/tmp/ardia-phone-shots/expo58b-f4/table.txt`.

| Row | Compose release | sync23 | expo58b |
| --- | --- | --- | --- |
| Cold start, `am start -W` | 308 ms | 300 ms | 328 ms |
| Cold start to usable (the tray up) | 905 ms | 1,236 ms | 1,198 ms |
| Deck open, first shrinking frame | 156 ms | 450 ms | 272 ms |
| Deck open, settled | 443 ms | 762 ms | 583 ms |
| Card open, first moving frame | 93 ms | 128 ms | 132 ms |
| Card open, settled | 410 ms | 678 ms | 608 ms |
| Card open, longest frame gap | 17 ms | 113 ms | 87 ms |
| Deck scroll, nine tabs, janky | 7.9% | 3.0% | 3.3% |
| Deck scroll, 26 tabs, janky | 8.8% | 18.9% | 20.8% |
| Memory, nine tabs | 333 MB | 432 MB | 432 MB |
| Installed size | 26.2 MB | 73.5 MB | 52.6 MB |

Known gap in the opens, **the card open's tail**: in 6 to 11 of 15 card opens per build (the M3's bisect, expo58b and
expo58c alike), one more change lands 500 to 650 ms after the card starts moving, when the live page replaces the
card's picture. The other opens settle about 220 ms after they start moving. That second change is the F4's card open
settling at 608 ms against Compose's 410, and its 87 ms held frame against Compose's 17. The rest of the gaps, largest
first: the 26-tab deck scroll, the deck open's first frame (+116 ms), cold start to usable (+293 ms) and memory
(+99 MB with nine tabs).

#### Deck parts (lab build, from sync17)

To find what a deck frame costs, take the deck's parts away one at a time while the backdrop repaints at its
pace (lab › Look › Backdrop: flat colour, budget forced full), and measure each with the idle gfxinfo and
framestats. `adb shell am broadcast -a com.ardia.phone.DECK_PARTS -p $P --es part <part>` logs
`PAGELAB deck parts: …`: what it changed, then an inventory of the shown views (how many are drawn offscreen
every frame because they are partly transparent and overlap with no layer, listed by size and alpha; hardware
layers and their pixels; views with elevation; outline and overflow clips; image views and how many are
pictures; fade views; look views) and the parts applied so far. Parts accumulate until `restore`:
- `inventory`: the inventory only, nothing changed;
- `shadows`: elevation and translationZ set to 0;
- `clips`: clipToOutline off and overflow-hidden views set visible;
- `snapshots`: image views 100 dp and wider hidden (the page pictures, not favicons);
- `alpha`: the partly transparent views made opaque, so none is drawn offscreen;
- `layers`: the same views held on hardware layers instead (keeps their alpha);
- `bar`: the deck bar's plates hidden;
- `headers`: the card headers (fade views) hidden;
- `restore`: everything put back.
JavaScript re-renders can put a prop back, so apply a part on the settled deck and measure right away.

## Liquid Glass on Android

Android has no Glass interface style (see "Android's Classic design is the iPhone's"): in Classic, `ChromeSurface`
passes `surface: "classic"` and `LookGlass` falls back to a solid plate (`useDrawsGlass`), so no surface below draws
the lens. Android's glass is the native `Glass` (`GlassView.kt`); the drawn `Frost` fallback in
`look.tsx` stays only for a build without the native look module. Every glass surface goes through `ChromeSurface` or
`LookGlass`: the page bar's circles and address capsule, the host pill, the deck's `···`, switcher and bottom bar, the
start page's buttons, Reader's buttons and the Duo toolbar; voice search's Done, Search and Browse for Me and
its Cancel, which iPhone draws as the frost variant `glass` (SwiftUI's `glassEffect`), draw the native Glass too
(`LookFrost` turns `variant="glass"` into `Glass`). Menus and confirmations stay Android's solid
Material ("Decided by the owner (2026-11-19)"). The Compose `GlassCircleButton` (Settings pieces) keeps its solid
look surface: it has no frost source to refract.

- **What each glass samples.** A frost can't draw the source it sits inside, and every `ChromeSurface` named the
  `surfaces` source that wraps the whole app, so until this change the native Glass logged
  `path=fallback (inside its own source)` and never blurred. `GlassSource` (`LookViews.tsx`) now names a source that
  holds what is under the glass and not the glass itself: the page bar and host pill sample `page` (the page stack),
  the deck's chrome `deck` (its backdrop), the start page's buttons `start` (its spaces and mark), Reader's buttons
  `reader` (a source holding only Reader's background, beside its chrome: until #3949 they sat inside `surfaces` and
  drew the fallback fill), voice search's buttons `voice`. Anything else keeps `surfaces`. A frost over a page in the
  solid page mode never asks its source to record (it used to be asked once while the source had not drawn yet).
  A native Glass left with no source, or inside the one it names, for a second is counted once in `glass_unsourced`.
  Known gap: the Duo layouts' toolbar and sidebar glass sit inside `surfaces` and so draw the solid fill and rim, never
  the lens.
- **Over the deck's backdrop.** A Glass over the backdrop alone blurs and refracts it on Android 13+, as iPhone's glass
  does, and the backdrop's scene frames redraw the live glasses over it. The tinted fill (a colour sampled from the
  backdrop, no blur layer) stays for the frost variants, Android 12's glass, which has no lens to add, and a lens
  the GPU refused (`LiquidGlassRules.samplesBackdrop`).
- **The lens.** A port of liquid-dom's glass shader (MIT, Andras Prifer, https://github.com/AndrewPrifer/liquid-dom;
  `LiquidGlass.kt`, credited in NOTICE and the Licences page). Across a bezel (14 dp, at most 30 % of the shorter
  side) the surface rises on liquid-dom's convex squircle profile; its normal comes from the shape's distance field
  and that profile's slope (capped at 5.67, about 80°), and `refract()` bends a straight-down ray through it per
  colour channel (IOR 1.5, ± 0.04 dispersion for the colour fringe). The backdrop moves by the refracted ray's xy/z
  times the surface height (9 dp of glass plus the bezel's height), capped at the largest shift `maxShiftDp` finds,
  about 8 dp. It is an AGSL `RuntimeShader` chained after the blur and saturation of the source's shared strip
  (below), so it samples the blurred backdrop as liquid-dom does, and one pass refracts every glass of the strip: the
  shader takes up to 12 shapes (box, corner radius, bezel and shift cap, in the strip's own downscaled pixels), finds
  the one each pixel is in and bends the backdrop through that one. The slots go to the strip's glasses oldest first,
  so the same twelve keep them however the frame's draws are ordered; a thirteenth draws a second, plain blur of the
  strip (made only while one is waiting), never a neighbour's refraction, and takes the first slot that frees. The
  shader is built once per strip; a new effect is made only when a glass moves, resizes or comes and goes.
  It runs wherever the glass is on the frost's Live path: the page bar and host pill, the deck's chrome, the start
  page's buttons, Reader's buttons and voice search's buttons. Toasts are an opaque card since #4721, not glass.
- **One blur and one lens per source** (`FrostStrip`). Each live frost used to blur and refract its own copy of the
  source: atrace on the F4 counted 33 GPU render passes a frame on the page with the bar's four glasses (`OpsTask`
  25,303 in 748 frames) against 2 with the solid bar, and 31 a frame on the idle deck with its five, where every blob
  frame then took 25 ms (p50) instead of 13. Each glass's lens cost 4 passes, and the glass's 12 dp blur, 5.5 px at a
  fifth of the size, was just over the sigma of 4 past which Skia's GPU blur downsamples first. Now the frosts of one
  source with the same blur, saturation and scale share one strip: the union of their bounds plus each one's margin,
  clamped to the source, drawn at the blur's scale with lens(blur) as its `RenderEffect` (the lens applies the
  frost's saturation to what it returns; without a lens it is blur and a colour filter), recorded once a
  frame by the first of them to draw. `FrostScale` picks the smallest scale that keeps the blur at 6 px or less in
  the small layer (a sigma under 4) until it reaches an eighth, so the glass blurs at a sixth. The strip sits at its
  own place in the source's scaled coordinates (its left and top on whole layer pixels), so a glass draws the strip
  node translated to the source, with no layer or effect of its own, and no glass's backdrop moves when the strip
  grows or shrinks. HWUI applies a layer's `RenderEffect` where the layer is drawn and reuses it only for the same
  clip, so the strip is two nodes: one holds the source with the effect, and the compositing layer every glass draws
  holds that one, filtered once a frame. The source never asks a live glass to draw: a glass's layer draws the strip
  node and the strip draws the source's node, both by reference, so the source's own recording reaches them. Until
  #3949's fourth round the source invalidated every glass from inside its draw, and `ViewRootImpl` schedules a new
  traversal for an invalidation made while it draws, so each page frame was followed by a glass-only frame that
  re-rendered the page's layer: 431 traversals in 5 s on an idle GIF page against 220 with the solid bar. Now only
  its first recording, a size or page change, and glasses still waiting on it (not live, wanting it) wake glasses.
  HWUI damages a node drawn by two parents fully on its second visit only when it was damaged that frame
  (`mDamageGenerationId`), and `DamageAccumulator` never grows damage for an image filter, so a change inside a
  small clipping parent under the glass would repaint only that rectangle of the blurred strip and leave the old
  halo around it. Any invalidation under the source marks its strips instead, and the source's next pre-draw
  re-records each strip's filtered node, which damages the whole strip once before the frame syncs
  (`lookCounts().stripRefreshes`); a frame with no change under the source re-renders nothing. A strip is a few
  scaled rows, so redrawing it whole for a change outside it costs less than tracking where blur and lens reach.
  The page itself stays one functor target: a frozen copy of the page would need the WebView's
  draw functor run a second time, which turned the page white in #3759. A glass redraws only when it moves
  or changes, and its draw records the strip only when the strip's extent, lenses or slots change, comparing
  extents clamped to the source, so a glass near the edge doesn't re-record it on every draw. Each strip knows the
  glasses that draw it: one that leaves (detached, hidden, trimmed, or moved to another strip after a density change)
  takes its lens with it at once (a glass still showing on that strip draws again to lay it out without it), and the last
  one out drops the strip. A plain overflow layer is freed after the frame that retired it, whether or not a glass draws again. The memory line counts strips
  from a snapshot the UI thread publishes (`lookCounts().strips`, `stripRecords`), and a source that stops recording
  drops them. A source that goes away, or a new one under the same name, makes the glasses naming it draw again, and
  a glass with no source still asks for one, so a replacement records on its first draw; registering a name also
  asks the source itself to draw, so one named after its first draw records.
- **The rim.** liquid-dom's white specular: two lights, from the top left and the opposite side, a 1.25 dp band fading
  inward, power 6, the opposite light at half strength, added at 50 % (35 % in dark). Since #4252 (power 2 and 0.7
  before) the light gathers where the outline faces it, the top-left and bottom-right curves, and a capsule's long
  edges keep only a faint line, as Safari's edge glint reads; before, a capsule's top and bottom edges caught half the
  light and the rim read as a ring all the way round. iPhone shares these numbers. It is drawn at full resolution over the glass's clip, after the tint,
  as a second `RuntimeShader`, so it stays sharp, and it draws on every glass from Android 13, lens or not, except
  where the glass draws the flat fill: Classic, `ArdiaFlatGlass`, the look switched off and a phone over the look
  budget.
- **A shader that fails.** Each shader is built through its own slot (`ShaderSlot`, `GlassShaders`): if the lens
  can't be built the glass keeps the plain blur, if the rim can't it is skipped, and either is tried once per launch
  and logged once (`PAGELAB look glass … shader failed`). The rounded frost or fill always draws; LookView's square
  draw-safety fallback is no longer what a shader failure looks like.
- **Over a page.** Since #3949 a Glass over a page records the page live on Android 13 and later and refracts it, with
  no lab flag (`ArdiaGlassOverPage` is gone); a frost variant there (the search tray's thin frost) keeps the solid
  page mode, Android 12's glass keeps it too, and a phone over the look budget draws the flat fill under every glass.
  The page source draws through a compositing layer, which any glass over a WebView needs: without one each glass
  ran the WebView's draw again and the page went white. What it costs on the F4 (Android 14, 120 Hz), ten swipes on
  Wikipedia's Glass article with `dumpsys gfxinfo` after each fresh demo launch: the solid bar measured 4.0, 6.5,
  8.9, 5.7 and 6.8 % janky (p50 9 to 10 ms, p90 14 to 20, p99 27 to 44); each glass with its own blur and lens (the
  old lab flag) 7.2 and 6.8 % (p50 12 to 14, p90 21, p99 36 to 38) with 32 GPU passes a frame; the shipped strip
  8.6 % (p50 14, p90 23, p99 48) with 10. Frame by frame the RenderThread issues 3.5 ms at the median against 2.8
  with the solid bar (6.2 before the strip refreshed at 60 Hz) and the GPU takes 3.5 ms against 1.7: the page's
  layer seemed to be what remained, but that was wrong: see "Where scrolling under the glass went". An idle page
  with a GIF draws 220 frames in 5 s with the bar out, as the solid bar does (433 before the source stopped waking
  live glasses from inside its draw). Wikipedia's Newton's cradle page is a poor idle test once scrolled: its pulsing
  Save hint runs a CSS animation every frame, so main itself draws about 510 frames there with the bar folded. On a
  page served for the test (one 50 fps GIF and text, `adb reverse` to a local server) main draws 250 frames in 5 s
  with the bar out and 257 folded, and the glass 250 and 251: no doubling.
- **Where scrolling under the glass went.** One lab build with launch switches for each part, 3 interleaved scroll
  runs each on the F4 against main 14db917fd (3.0 % janky, p50 10 ms): the glass as it was, 6.8 % (p50 14, p90 21);
  the page drawn into its full-screen layer with solid glass and no strip, 3.1 %, though its GPU took 2.2 ms a frame
  against main's 0.5, so the page layer and the GPU weren't the cost; the live glass with the fold views' layers
  dropped, 5.0 %; solid glass with them dropped, 4.5 %. The fold views (`floatingBarFold`, `hostPillFold`) hold
  hardware layers (`renderToHardwareTextureAndroid`) so the fold scales a cached texture; with live glass inside them
  both layers re-rendered all their contents every frame (about 18 rect fills, 16 texture draws, 18 circles and
  rounded rects, text and paths a frame where main composites two textures), and without the layers the bar redraws
  straight into every frame. The lens and rim cost nothing measurable (`ArdiaFlatGlass` drew the same), and the
  strip's own layers are tiny (180 by 43). The F4 has no `gpu.renderstages` producer and its Adreno tracepoints
  aren't readable on a user build, so the split comes from these ablations, HWUI's GPU-completion slices and
  simpleperf (lab builds are profileable: `simpleperf record --app`).
- **The bar's glass behind its fold layers.** Each fold (`floatingBarFold`, `hostPillFold`) holds its own
  `GlassBackdropView` (`GlassBehind` in `LookViews.tsx`) as its first child, then a `FoldLayer` around its glyphs that
  carries the hardware layer (`renderToHardwareTextureAndroid`) the fold view used to hold. The fold view keeps its
  transform and alpha with `needsOffscreenAlphaCompositing`, so a fading fold composites its glass and glyphs as one
  group, as its layer did; the backdrop clips to the fold's bounds, as the layer did; and the bar's fold still draws
  under the pill's. A glass with a backdrop before its branch records nothing in its own view; the backdrop draws it,
  in tree order, with its transform, size and ancestors' alpha up to the fold, and a glass's redraw or size change
  invalidates the backdrop instead of the glass, so the glyph layers stay cached while the page scrolls. The backdrop
  is a `ReactPointerEventsView` with pointer events NONE, so touches beside the folded pill reach the page, and
  removing one hands its glasses back to drawing themselves. A hidden glass (shown false) used to see a new offset on
  every pre-draw, since it returns before FrostView's draw and its fold sits scaled, and invalidated itself every
  frame (3.6 % of the UI thread); a glass that isn't sampling now skips that check and never waits on its source.
  Mid-fold frames on a blank page match round 5's in the live and Classic looks.
- **Scrolling with the glass, measured (round 6).** Ten swipes on Wikipedia's Glass article, interleaved, each run
  started with the F4's CPU cooling devices at level 3 or less (thermal status 0 alone let the big cores throttle
  mid-series): main 2.68 % janky over 11 runs (p50 9 to 10 ms, p90 13 to 14), the glass 3.90 % over 6 (p50 12, p90
  16 to 18), against 6.8 % before this round. Render passes while scrolling: 6.3 a frame against main's 2.1 (9.7
  before). The idle GIF test page: 250 frames in 5 s with the bar out and 252 folded (main 250 and 257). What is
  left is the page's full-screen layer, which the WebView needs to draw once a frame: in the same lab build, the
  page layer with solid glass measured the same as the live glass, and taking out the blur, the live strip draws or
  the lens moved nothing. Caching the bar's tints and rims in layers of their own was tried and dropped: 3.96 %
  over 8 runs against 3.90 without. The deck's own pre-draw check (`DeckBackdropView.judgeTraversal`, walking the
  view tree to keep its backdrop still while something else moves) runs on every frame while browsing, about 4 % of
  the UI thread in main and the glass alike.
- **The folded bar's glass.** Android folds the bar into the host pill by crossfading the two by opacity, so both
  glasses show while the fold moves. Once the fold settles, the side it left hides its glass (`shown` false,
  `foldGlassShown` in `useBarFold`), so it leaves the strip and draws nothing; it used to stay a live consumer at
  opacity 0, with all four page glasses holding layers while folded. On the test page: one glass holds a layer
  folded (four before), 7.7 GPU render passes a frame folded against 10.0, and 9.0 with the bar out.
- **Over the deck, measured.** The idle deck on the F4 with its five glasses live: the look budget's own sample reads
  20 % busy, median 11.6 ms of work a blob frame, against 24 % and 14.4 ms with the old tinted fill (limit 33 %).
  The first strip build (each glass with its own lens, every glass redrawn on each blob frame) read 34 % and
  would have turned the F4's look down.
- **Left out of the port.** The smooth union between neighbouring shapes (each `Glass` is one shape), the refraction of
  content inside the glass, the reflection sample along the rim and liquid-dom's blurred displacement field. Corners
  stay circular, as the view's clip and outline are.
- **Where it runs.** Android 13 and later. Android 12 draws the plain frost, below 12 the flat fill. Classic and
  Reduce Transparency draw the solid Classic surface in the app's chrome fill; a phone over the look budget or with
  the look off draws the flat fill. `ArdiaFlatGlass` keeps the frost and drops the lens and rim.
  `app_launched.glass_render` reports the best of these the phone can draw at launch, not what each surface drew.
- **Not seen yet.** The M3 (offline during this pass), Android 12 and 13 phones, TalkBack over the new sources, the
  Duo layouts, the lens during the bar's 0.26 s fold (the fold scales the bar while the strip's lens shapes stay at
  the glasses' unscaled boxes), a deck grid with more than 12 glasses on one strip (the 13th draws the plain blur), and the strip's pixels after a change
  in a small clipping parent (proved by the recording, not by a capture).

## Liquid Glass on iPhone

Since #3950 the iPhone draws the same glass as Android, ours instead of Apple's `UIGlassEffect`. One shader serves
every surface: `LiquidGlassShader.swift` (ArdiaDesign) is the AGSL lens and rim from `LiquidGlass.kt` in Metal
Shading Language, compiled at launch with `makeLibrary(source:)`, with the same parameters (`LiquidGlassParams`,
`GlassFrostStyle.glass`). `LiquidGlassTests` reads them back out of `LiquidGlass.kt` and `FrostedStyle.kt`, so the two
can't drift apart, checks the uniform struct against the shader's, and compiles the shader wherever the test Mac has
Metal.

- **What the lens samples.** iOS has no public way to read the pixels behind a view, and `CABackdropLayer` is private,
  so each glass draws what it refracts itself, from a `CADisplayLink` (`GlassFrames`), into an IOSurface-backed pixel
  buffer at Android's frost scale (a sixth of the pixels for the 12 point glass frost). MPS blurs it (Android's
  radius-to-sigma), and the fragment shader refracts it per colour channel at full resolution, then adds the frost
  tint, the 0.5 point edge and the profile tint. The rim is its own pass in its own layer, premultiplied white
  composited with `plusL`, so it adds onto the glass and whatever is behind it in all four channels, as Android's PLUS
  does.
  - A glass outside the `FrostSource` it names draws that whole source, once, and again only when it changes, so a glass moving over a still backdrop (the deck opening) only moves where it samples; a backdrop that
    keeps changing is redrawn at most once a second, and again two frames after it stops changing (the end of the
    deck's Incognito crossfade). This is how the deck's chrome draws its backdrop and the start page's buttons their
    spaces and mark.
  - Views are drawn off the main thread (`GlassLayerCopy`, `GlassSteps`): on the main thread the walk copies the
    layer tree it would draw from the presentation tree, so it matches what is on screen mid-animation (at most
    2,000 layers), and a capture queue renders the copy with `layer.render(in:)`. That queue opens no
    `CATransaction`: a commit on a worker thread is the outermost one, so Core Animation would commit every live window
    there and run `layoutSubviews` off the main thread, which aborts in Auto Layout (the crash while a video played, #7722).
    `scripts/glass-capture-queue.test.mjs` fails if one comes back. The copy carries only immutable
    things across: geometry, colours, corners, borders, shapes, gradients and `CGImage` contents, so a new picture
    is decoded off the main thread. Anything else a layer draws itself (a drawn backing store, text) is rasterized on
    the main thread at the capture's scale, a cheap blit of pixels that already exist, and carried as a picture.
    Replicator, transform, scroll and tiled layers, and a mask the copy can't carry, are refused, and that source is
    drawn on the main thread as before (`drawHierarchy(afterScreenUpdates: false)` for one whose layer tree comes back
    blank). The result lands a frame or two later; until then the glass keeps its last capture.
    `GlassLayerCopyTests` renders text, a picture, a drawn layer and shape and picture masks both ways and checks
    the refusals. `ArdiaGlassOnMain` draws on the main thread for comparison and `ArdiaGlassCopyProbe` draws both ways
    and logs how far they differ.
  - The page bar and host pill draw the page from WebKit's `createPDF`, which WebKit paints in its own process from
    the document itself, in document coordinates, so a picture taken while the page scrolls lands exactly where the
    page is (the lab's placement probe measures 0 to 0.5 points against the screen). A document up to 9,000 screen
    points tall is drawn whole; a longer one from 1,200 screen points behind the scroll to 3,600 ahead (during a
    fling up to 6,000 ahead, 1.5 s of travel, and up to 3,000 behind in case it turns; 2,400 each way before the page
    has moved), measured on screen, so a pinch-zoomed page reaches as far. The picture is rasterized off the main
    thread at the capture's scale, at most two million pixels (a zoomed page's picture drops in resolution; the blur
    hides it). A new one is asked for, one at a time and at least a quarter second apart, before the scroll is within
    1,200 points (0.75 s of travel, at most 3,000, half of the furthest picture) of its end, and while the page is
    still, for changes in the page: after 2 s at first, then after 8 s and 16 s for as long as each one comes back
    the same as the last (#5243). A picture that comes back the same (its pixels hashed on the raster queue) keeps the
    capture made from the last one, so nothing is recaptured, blurred or redrawn. A touch anywhere, a change in the
    page's layout, size or state, or a new picture puts the wait back to 2 s (no sooner than 0.6 s after a touch). While the page scrolls the lens samples the blurred picture where the page
    now is (a uniform, not a new capture). That capture holds the page's picture alone, 1,800 points each way around
    the glass (up to 3,600 during a fling) and only where the picture has pixels, and is redrawn off the main thread
    only to recentre it a quarter second ahead of the scroll or when a new picture arrives, as long as nothing over
    the page comes within 200 points of the glass and the glass sits over the web view; otherwise the strip around
    the glass is redrawn as it is on screen. A picture is used only for the web view, committed document and route it was
    asked for (`WebTab.committedDocuments`, so a same-URL reload drops it, while a load that is stopped or fails
    before it commits keeps the page it was showing; `WebTab.sameDocumentNavigations`, so a `pushState`,
    `replaceState` or hash route drops it) at the same zoom. A zoom change drops the picture, the capture made from
    it and any capture in flight, and the glass shows clear glass until the new one lands. A capture that was being drawn when a new
    document committed is dropped when it lands. One that fails, comes back blank, or comes back a flat colour that
    isn't the page's own background is refused and the requests back off. Fixed and sticky elements are painted
    where the document places them, not where they float on screen. WebKit's work counts against the budget: a
    page whose pictures keep WebKit busy more than 60 % of two seconds is over budget like main-thread work.
  - WebKit's `takeSnapshot` is kept for comparison (`ArdiaGlassPageShot snapshot`): it returns only the visible
    viewport, whatever rect it is asked for (the rest comes back transparent), so it can't reach ahead of a scroll,
    and a snapshot taken while scrolling can't be placed exactly. In that mode WebKit is asked only while the page is
    still; `ArdiaGlassMovingSnapshots` also asks every 8 points while it creeps (under 400 points a second).
  - **Readable on every frame.** The bar's ink follows its `dark` prop (white at 80 % on dark glass, #0E0F10 at
    90 % on light glass, `chromeInk`), and the glass keeps that ink at 5:1 or better whatever it samples: the
    shader caps the lens's luminance under white ink and floors it under dark ink (`LiquidGlassRules.readableCeiling`
    and `readableFloor`, worked out from the inks), and clear glass raises its veil until it meets the same bound
    over the worst page. A crossfade between two readable layers stays readable. `GlassReadabilityTests` renders the
    lens over white, black and deep red and checks the veils and the crossfade, and reads the inks back from
    `tokens.ts`. On the simulator, the frames of the Glass to Stained glass navigation, a route change, a zoom and a
    scroll past the rose window all measure 4.7:1 or better around the host text; before, the bar could show a lens
    sampled from white page pixels under white ink (1.2:1).
  - **The bar's tone follows what is under it.** Native owns the decision, from the lens's own page picture: each
    picture's rows carry their mean luminance (worked out on the raster queue), and every frame the glass reads the
    mean under the bar for free. `GlassToneGate` turns the bar dark under 0.2 and light over 0.4 (and holds in
    between), once the new tone has lasted 300 ms, so an edge or thin stripes never flicker it. The decision goes to
    JS with the page's tone event (`barDark`), and JS sets the one `dark` the bar's ink and its glass both follow, so
    the two always change in the same commit; without a page picture (Classic, the lab's snapshot mode, Android) the
    old tone sampled at scroll rest still decides. Text can't crossfade between white and dark without passing through
    a grey that reads against neither, so the ink switches in one frame and the glass eases instead: it starts at the
    readable edge nearest the old look and reaches its own tone in 180 ms, readable for the new ink on every frame.
    Before this the tone was sampled only once the page had rested, so a bar that left a dark image mid-scroll stayed a
    dark pill over white text (main's Apple glass keeps white text over a light lens the same way). Only the page
    bar's own capture group (glass sourced from `page`, `GlassToneSend.tells`) posts `GlassTone.changed`; a toast or
    menu glass in the `surfaces` source also sees the page, and before #4631 its tone could overwrite the bar's ink.
  - **Readable ink is a design-system rule (#4631), on both platforms and in every look.** A plate's ink comes from
    the shade the plate is drawn with, never from the theme beside it. `ChromeSurface`, `LookFrost`, `ChromeFrost`,
    `LookGlass`, the overlay plate and the deck bar's plain plate wrap their children in a `SurfaceInkProvider` for the
    shade they hand to the native glass or frost, and what sits on them reads it (`useSurfaceInk`, `PlateSymbol`,
    `PlateText`, `PlateInk`): label, header and toast ink lifted to 4.5:1 and secondary glyphs to 3:1 over the
    plate's whole luminance range (`lib/readableInk.ts`, the same bounds as `readableCeiling` and `readableFloor`);
    tertiary and placeholder ink keeps the system tone. A translucent fill that carries ink and is drawn without the
    lens (frost, the plain overlay over the scan camera, the search panel's tint, the morph's frosted panel, the
    profile backdrop's `.bar`, `.sheet` and `.thin` materials on iPhone) is raised to a
    readable veil over a white or black page (`readableVeil` in JS, `LiquidGlassRules.materialVeil` in Swift). On
    Android the Incognito look is always dark natively (`LookRules.dark`), so a native Incognito plate's ink and the
    page bar's shade are dark there too (`plateIsDark`, `pageBarDark`). Chrome over a profile backdrop (start
    circles, deck header and bars, the Duo sidebar) takes its shade from the backdrop's colours (`useBackdropDark`),
    so a dark scheme over a light theme's stops gets dark ink. The status bar's icons follow what is under them: the
    page's top colour through the sheet's scrim or the search dim, the start backdrop, or the deck. Checks:
    `plateInk.test.ts` fails when ink inside a plate comes from `theme.`, `rolesFor(`, `roles.`, `chromeInk.`,
    `overlayInk.` or similar, and when a `MenuMaterial` doesn't name its shade;
    `GlassReadabilityTests` covers the iPhone material veils.
  - **Clear glass.** Whenever a refracting glass has no capture that covers it (past the snapshot during a fling,
    before its first capture, after a failure, while the shader compiles), it shows clear
    glass instead of an opaque fill: a translucent veil (#FFFFFF at 66 %, #1C1C1E at 62 % in dark, raised until its ink
    reads over the worst page) over the system's ultra-thin blur, under the profile tint, the edge and the rim. The lens crossfades to and from it
    over 120 ms; the fade starts while the lens is still covered, as soon as the scroll would carry its footprint past
    the capture within those 120 ms, so the lens never shows a stretched edge. `ArdiaGlassForceClear` shows clear glass
    everywhere to compare. The page's pixels are clipped to the web view and drawn at its own
    place among the source's views, under anything that covers it, with its clips and opacity.
  - A glass inside its source, or with none (Reader's buttons, the Duo toolbar under `surfaces`), draws what lies beneath it in the window (`GlassBackdrop`): going up from the glass, each ancestor's fill
    and each sibling drawn under it (by `zPosition`, then order) that overlaps the strip, with its real transform, its
    ancestors' clips and corners and its opacity, starting from the topmost opaque piece that truly covers the strip.
    Those pieces draw with `layer.render(in:)`, and a page among them with WebKit's snapshot.
  - The capture is redrawn only when a walk of the drawn layers changes (positions, bounds, opacity, transforms and
    contents, three layers deep; the page's own scroll is followed by the uniform, not a redraw), for two frames after it settles, and every 3 s
    otherwise. A capture of the page's picture alone is drawn once per picture: it holds nothing the picture doesn't,
    so it gets neither the second settle capture nor the 3 s refresh (#5243). Glass that is hidden or off screen does no work.
  - **Resting** (#5243). When 30 frames in a row, and at least 0.45 s, draw nothing, start no capture, settle no tone
    and see nothing move (each glass's place, its lens, what its capture surveyed, the page's scroll, zoom and size),
    the display link stops and the glass dozes. It wakes on the next frame for a touch anywhere in the window (`GlassTouchWatch`, a recognizer that fails on
    the touch's first event and holds nothing up), a scroll, zoom, size, address or loading change on the page under it,
    the keyboard moving, a glass prop or `shown` change, a capture or page picture landing, and anything that calls
    `GlassFrames.schedule`. A 4 Hz check runs the frame meanwhile, for the picture refresh above and for a change nothing
    announced; such a change wakes the glass and is counted in `glass_doze_misses`. On the lab's still Long Read page
    the app's CPU over 15 s fell from 937 to 1,334 ms (the glass 573 to 614 ms of it) to 320 to 467 ms (the glass 17 to
    25 ms), on the iPhone 17 Pro simulator, two runs of each, alternating. An earlier version that checked for movement on
    every run-loop turn cost more than it saved: the main run loop turns over hundreds of times a second at rest.
    The glass doesn't rest while a page loads, its tone is settling, or a live glass shows clear glass (so
    `glass_lens_withheld` still counts). A capture that lands after a newer page picture keeps one more capture due,
    so the newer picture always replaces it. `apps/phone/scripts/glass-rest-check` (`--help`) checks both on a
    simulator with a lab build: a still page rests and asks for at most 3 pictures in 20 s (main asked for 11 and never
    rested), and a page that turns black after loading, with captures held 3 s (`ArdiaGlassSlowCopy`), ends with a dark
    lens (0.15; this change's first version left 0.37, the old page's lens). The lab flag `ArdiaGlassAwake` keeps the
    display link running as before, to compare the same build with and without resting. A capture that fails or comes back blank drops the old
    strip, shows clear glass and tries again after 50 ms, doubling up to 1 s.
  - At most two GPU frames are in flight, the slot taken before any capture work, and a glass that falls back during
    a frame draws into that frame's buffer. The main thread only plans: drawables are taken and the frame encoded on
    a render queue (`GlassRenderer`), so a `nextDrawable()` wait never blocks the main thread, and each layer has one
    draw in flight; a draw that had to wait is retried when the frame in flight finishes. Capture buffers are released when the last glass stops and on a memory warning.
  - Glass does no work while Ardia is in the background, where background audio keeps it running (#4751 round 6):
    `didEnterBackground` stops the display link and the path-check timer, a still draw asked for meanwhile waits, and
    nothing restarts them until `willEnterForeground`, which clears the budget cooldowns, picks every surface's path
    again and draws what waited, before the first frame back. The last captures are kept while away (on the deck with the
    mini player, two captures with 728 KB of current texture, logged with the suspension), so the first live frame back draws the lens from them and a fresh capture
    replaces them a few frames later; releasing them on background showed clear glass for about 0.25 s after the
    return, between the system's snapshot and the new capture. Before that, the mini player's glass kept capturing
    over another app, 77 to 157 ms a pass, each over budget.
- **Where each path runs.** Every glass refracts by default, and no glass sits on an opaque fill except for Classic,
  Reduce Transparency, a phone without Metal or the lab. Classic and Reduce Transparency keep the Classic surface,
  unchanged; a phone without Metal draws the frost's flat fill (#FFFFFF at 82 %, #3A3A3C at 82 % in dark) with the edge
  and tint; a shader that fails draws clear glass. A glass whose main-thread work (the walk, the copy, the snapshot
  request and any capture drawn on the main thread, failed ones included) takes longer than one frame once (twice in
  two seconds for a backdrop; a glass's first capture, which sets up its buffers, is forgiven up to 50 ms once per
  glass), or more than 12 % of the main thread over two seconds, is over budget; WebKit's snapshot callbacks count
  too. A pass counts as slow only past a 60 Hz frame (16.7 ms) even on a 120 Hz screen, the second slow pass in two
  seconds trips it (one page-load hiccup used to), and a slow pass while the page is loading is never a strike, though
  its time still counts toward the 12 %, so glass work that stays heavy through a load still slows. An over-budget
  glass keeps its lens on its last capture, which the page's scroll still moves, and only captures less often: a pass
  every 0.25 s on the first trip, doubling up to 2 s, for 3 s, then every frame again; each trip within a minute doubles
  the time, up to 30 s, and returning to the foreground clears it (`glass_captures_over_budget`). Before #4933 it showed
  clear glass for that time, a near-opaque veil in dark mode, which read as a flat plate on the owner's iPhone.
  `ArdiaGlassSlowPasses` counts every capture pass as 40 ms, to see the over-budget state on the simulator. A glass
  can stay out of the bar's tone (`tellsTone={false}`, the mini player and its capsule): the tone is measured under
  the glasses that tell it, so a bright picture under the mini player no longer turns the bar light over a dark page.
  `apps/phone/scripts/glass-plate-check.mjs` reads a capture's text-free plate strips and fails when the mini
  player's ink reads under 4.5:1 at the fifth percentile, so a see-through plate fails it. Lab flags: `ArdiaFlatGlass` drops the lens and rim, `ArdiaGlassSolidPage` keeps the
  chrome fill over a page, `ArdiaGlassCapture auto|hierarchy|layer|none` picks the capture (`auto` is the default;
  `none` is the control), `ArdiaGlassScroll <s>` scrolls the page on screen up and down for that long (counting as a touch, so the bar
  collapses; `ArdiaGlassScrollPeriod <s>` sets how fast and `ArdiaGlassScrollReach <points>` how far),
  `ArdiaGlassPlacementProbe` checks each page picture against WebKit's own snapshot of the screen,
  `ArdiaGlassZoom <x>` pinch-zooms the page before the lab scroll, `ArdiaGlassNavigate <s>` with `ArdiaGlassNavigateTo
  <url>` loads another page (and `ArdiaGlassStopAfter <s>` stops that load), `ArdiaGlassSlowCopy <s>` holds each
  capture on its queue that long, `ArdiaGlassSnapshotVisible` uses WebKit's visible-view
  snapshot for comparison, `ArdiaGlassPageMode full` recaptures every frame instead of shifting,
  `ArdiaGlassReload <s>` reloads the page on screen, `ArdiaGlassRimProbe` shows two glasses with and without their rim
  over a solid and a translucent colour (the screen proves `plusL` adds: both rise by the same 63 levels, clamped at
  255), and
  `ArdiaGlassProbe` logs whether each capture applies a view's own alpha (both do). Each lab build logs
  `PAGELAB look glass … path=…` and, once a second while any glass captures, `PAGELAB glass frames` with late and
  dropped frames, failures, WebKit snapshots and their latency, pieces per capture and capture and tick times.
- **SwiftUI.** `chromeSurface` and the glass button styles (Settings, the share sheet's close button, the action
  extension's Done) draw `LiquidGlassFill`: the flat frost fill, the edge and the rim as an angular gradient from the
  same rim maths. None of them has a source to refract. Since #4252 the React Native frost variant `glass` is the
  Metal `Glass` on iPhone as on Android (`LookFrost`), so voice search's Done, Search and Browse for Me and its Cancel
  refract instead of drawing the flat fill. Every voice action (Done, Search, Browse for Me, Try Again, Open Settings)
  is a pill (`ActionButton`'s `capsule`) and Cancel a round glass button, as elsewhere in the app, and the screen's mark
  is the app icon on the Welcome step's tile (`voiceLayout.appIcon`), scaled by the input level as the old mark was and
  still under Reduce Motion.
- **Interactive and shown.** A pressed interactive glass lightens by 8 % white on the press (60 ms in, 180 ms out,
  no bounce); `shown` fades the surface over `shownMs` as before. Classic's shadow fades with it (#4252): it is the
  `GlassView`'s own layer shadow, outside the faded surface, so until #4252 a bar collapsing to the host pill in
  Classic left the tabs circle's, the address capsule's and the `+`'s shadows behind as dark smudges around the pill
  (a tester's screenshot; reproduced on the simulator in light and dark). The shadow now follows `shown`, eased over
  the same `shownMs`; a fade that is already where it is going is dropped
  (`LiquidGlassRules.shadowFade`), so a collapse undone before Core Animation draws doesn't fade the shadow out and
  jump it back. The default glass had no smudge: it casts no shadow.
- **Every surface, one look** (#4252). Each lab build logs the path every glass takes. The page bar, host pill,
  start page and deck rows were read from those logs on the iPhone 17 Pro simulator, light and dark, before and after;
  the menus' rows from the screens; the rest from the code:

  | Surface | Source | Path on main | Path now |
  | --- | --- | --- | --- |
  | Page bar: tabs circle, address capsule, `+` | `page` | live, lens and rim | the same |
  | Host pill (bar collapsed) | `page` | live, lens and rim | the same |
  | Start page's tabs, `+`, Settings | `start` | live | the same |
  | Deck's switcher, `···`, Incognito, Spaces, Search Tabs, `+` | `deck` | live | the same |
  | Reader's buttons, the Duo toolbar | `surfaces`, `reader` | live | the same |
  | Drawn menus (VoiceOver's Recent Tabs, a link's press menu) | none (`frost={null}`) | a solid panel with a ring | live, from `page` (`glassSource`) |
  | Drawn menus over the app's own surfaces | `surfaces` | SwiftUI thin material, fill and ring | live |
  | Voice search's buttons and Cancel (frost variant `glass`) | `voice` | SwiftUI flat fill | live |
  | Menus from a press or long press (tabs, `···`, the deck's) | | Apple's own context menu glass | the same |
  | Search panel | `surfaces` | frost (`SEARCH_PANEL_FACE`) | the same |
  | Classic, Reduce Transparency | | classic | the same |

  The tabs, page and deck menus a press opens are UIKit context menus (`nativeMenus()`), so they already draw Apple's
  glass, the same as Safari's. In normal use a live glass leaves its lens only while it waits for its first picture
  (about 1.25 s when a page opens), past a fling's picture (`glass_lens_bridged`) or over budget
  (`glass_captures_over_budget`). The page's menus take the page's picture as the bar does, so they add no capture
  of their own; under Classic they keep their solid panel and the app's menus their thin frost. A menu's glass is an
  overlay (`overlay`): it doesn't take part in the bar's tone, which is read from the bar's own footprint, so a menu
  over a bright part of a dark page doesn't turn the bar light, and when the page under it changes (Open in New Tab
  while its exit plays) it drops its lens at once instead of fading the old page out. On the Duo's and iPad's wide
  layout the page names no glass source, so a link's press menu keeps its solid panel there. Still frost: the
  search panel, whose morph and per-corner shape the native `Glass` doesn't draw yet. A live glass that shows clear
  glass instead of its lens for over 3 s is counted once in `glass_lens_withheld`. No glass count is taken while the
  glass is private (`privately`): it is set from the surface's own tab (the bar, the menus, Reader opened from a
  private tab, whose glass keeps Reader's look), from the Incognito look, and for every glass while Incognito is on or
  a private tab is selected (`useBrowsingPrivately`); the deck instead follows its visible side (`GlassPrivacy`), so
  its glass is private on the Incognito side, while that side's backdrop fades out and until its Incognito cards
  have left, in whichever order those finish, and public on the regular list even with a private tab still selected. Capture work is tagged private when it starts (the frame's main-thread work, each
  WebKit PDF or snapshot it asks for, and each off-main copy, whose installation is charged to the work that started
  it rather than to the frame it lands in), so work for a private page that lands after a switch to a public tab can still
  cool the glass down but never counts toward `glass_captures_over_budget`, which is taken only when the public work
  alone crosses the budget. A lens that was private at any moment while it showed stays private until it shows
  again, so leaving Incognito never counts `glass_lens_bridged` for the Incognito page's lens fading out
  (`LiquidGlassRules.ShownPrivacy`). Capture samples, WebKit spans and off-main copies also carry the consent window
  they started in: the cooldown uses all of them, and `glass_captures_over_budget` only those from the window it is
  written in, checked under the consent lock. The stretch starts again when privacy or the sharing consent
  changes, or the lens shows, and a count lands only in the consent window the frame read, checked under the same lock
  as the write, so sharing turned off and on again mid-frame can't carry an old stretch into the new window. A menu's
  glass also drops its lens at once when the page under it goes missing for a frame (a tab change before the new
  WebKit view is there), not only when it changes (`LiquidGlassRules.PagePresence`). Measured on the same simulator, the
  lab's 26 s scroll of Wikipedia's Glass, 18 s windows, two runs each, alternating: main 0 and 0 late frames of 1,080,
  main-thread work at most 0.80 and 0.86 ms, tick 0.34 and 0.36 ms (p50); now 1 and 0 of 1,079 and 1,080, at most 0.71
  and 0.76 ms, tick 0.36 and 0.31 ms; the lens on every frame of both.
- **A shader that fails** to compile is counted in `glass_shaders_failed` through the iPhone's new pending counts
  (`PendingCounts.swift`, kept only while sharing is on, as Android's are), the glass draws the flat fill and edge with
  `CALayer`, and the compile is tried again when the app returns to the foreground. `glass_render` now reports `lens`,
  `frost` or `solid` on iPhone too.
- **Search grows out of the control that opened it.** Each open names its anchor (`SearchFrom`: `address` or
  `plus`, passed by `newTabFromPlus` from the bar's +, `presentSearch`'s last argument), and `present` carries the
  anchor's ids itself, because the props naming it land after the imperative call. From the address the panel opens
  with the page's full address in the field, all of it selected, so typing replaces it (the arc panel used to empty
  it); from + the field is empty. Either way the open is the close run backwards: the moment `present` runs, the
  stage lays a glass shape over the control (`StageLead`, `SearchStageLead.swift`) and springs it wider on
  `stageDeepen` (0.2, damping 1) with the control's glyph riding it, before the panel's content has laid out; once
  it has, `StageEmergence` takes the lead's shown frame and radius (the path a reopen mid-close uses) and grows it
  into the field and the card as the keyboard rises. Every cancel (dim tap, swipe down, the back action;
  all of them run `cancelSearch`) folds the panel straight back into the control it came from in one spring (`StageMorph.landsOffCentre` picks the direct
  flight when the anchor sits more than 8 pt off the card's centre), on the keyboard's own curve when the release is
  still and on `smoothSpring` (0.26, 1) with the finger's speed after a swipe; a swipe that lands gives one light
  impact. Go keeps the lift and fade. While the panel is up the + glass and glyph are the anchor and hide; the
  address capsule and tabs fade without sliding. Tapping the material backdrop closes search on touch-up and cancels
  past 10 pt of travel (`useBackdropTap`, `BACKDROP_TAP_SLOP`), reversing mid-open from the current frame. Reduce Motion fades the panel in place and
  the + fades with it. Android still opens unanchored (Known gaps in AGENTS.md).
- **The + and the search panel are the system's Liquid Glass** on iPhone whenever the chrome is glass (not
  classic, not Reduce Transparency). `SystemGlass` (`SystemGlass.swift`, module `ArdiaPhoneSystemGlass`) is the
  app's one native glass primitive: a childless `UIVisualEffectView` with `UIGlassEffect(.regular)` and a
  `cornerConfiguration`. It never forces dark (the glass picks its look from what is under it; only Incognito sets
  `.dark`), it appears and disappears by springing `effect` between nil and the glass, never by alpha, and with
  `interactive` it is the system's interactive glass, which is the +'s press (the RN lift only cancels
  `PressInPlace`'s shrink). The Space colour tints the + alone; the panel is neutral glass. On open the stage holds
  the panel's glass at the + frame and radius, then springs its frame and corners to the card on `stageDeepen`
  (0.2, 1), with the card lens on the same spring so the clip and the glass edge never part. The fold back flies
  `StageMorphView`, whose surface is the same system glass, so the shape that lands and the + it lands on are one
  material. Not yet in a shared `UIGlassContainerEffect`: the + lives in the bar and the panel in the stage above
  the dim, two view trees at different depths, so one container cannot hold both without moving the +'s glass into
  the stage while search is up. That belongs with the bar container in the glass migration (G2), where the tabs
  circle and address capsule join the +. The rest of the bar keeps the custom Metal glass until then.
- **The phone's search is a docked field over a material, like Safari and Spotlight.** On a phone without the
  command bar (`docked` in `StagedTray`) the stage's card is only the field: one glass capsule (`SEARCH_DOCK_PLACE`:
  16 pt side insets, `searchPanel.dockGap` 8 pt above the keyboard, corners `fieldHeight / 2`, the field's own fill
  and edge dropped), so the morph engine grows the + or the address capsule straight into it and folds it back with
  no change to its springs. That capsule is the scene's only glass. Behind it the dim carries `StageBackdrop`
  (`SearchStageBackdrop.swift`), a `UIBlurEffect` that materializes and clears with the same effect spring (a
  spring asked for before the dim has a window runs once it attaches, since the backdrop mounts with the open). Its
  material follows Glass Clarity: `.systemMaterial` toward Frosted (below 25 %), `.systemThinMaterial` around
  Standard and in Incognito, `.systemUltraThinMaterial` toward Clear (above 75 %), with no tint or wash over it
  (`.systemThickMaterial` read as a solid sheet). Classic and Reduce Transparency skip the blur for the flat dim.
  The suggestions and pins sit outside the card in `trayDocked`, above the field and on the material,
  bottom-up so the best match is nearest the thumb: plain rows with no separators between them, no
  cards, and with an empty query one row of 52 pt pinned icons (the favicon at the app-icon corner, 22.37 %)
  above them, hidden while typing. The list reveals with the stage's `rowsReveal` fade and leaves on a 0.2 s,
  damping 1 spring (a short fade under Reduce Motion). The incognito switch in the field is the SF Symbol `eyes`
  (`eyes.inverse` when on) at the mic's size and colour; `hat.and.glasses` isn't in the iOS 27 symbol set.
- **Seen on the simulator** (an iPhone 18 Pro simulator on the Mac, iOS 27.0, 60 Hz, 2026-11-24), late frames
  against capture off (`none`), two runs each: a 14 s scroll of Wikipedia's Glass up and down 1,926 points 0.24 and
  0.36 % off, 0.72 and 0.84 % with the lens; a fling (the same page every 0.8 s, up to 9,400 points a second) 0.24
  and 0.24 % off, 0.48 and 0.60 % on; 12,000 points of History of glass in 24 s 0.42 and 0.25 % off, 0.08 and 0.33 %
  on. In all three the lens was on for every frame of the scroll (`PAGELAB glass frames` `lens_frames`), with the main
  thread at 0.11 ms (p50) and at most 1.9 ms and the redraw off the main thread at 0.5 to 0.9 ms. WebKit's
  `takeSnapshot` asked every 8 points of the scroll cost 1.6 to 2.1 % with the lens on 15 % of the frames (only the
  viewport comes back); asked only while still, 0 % during the scroll. The deck, switched to Incognito and back
  after opening from a page, kept its lens on 99.5 % of frames (the rest before its first capture), its capture
  0.08 ms on the main thread and 2.5 ms (p50) off it, and never went over budget. Clear glass reads over a photo,
  dense text and a dark page.
- **Open decision.** Fixed and sticky elements are where the document places them in the page's picture, so a
  cookie bar floating at the bottom of the screen isn't under the bar's lens. Pages a PDF can't paint (video,
  WebGL) show their placeholder in the glass.
- **Not seen yet.** A phone: the simulator's costs are not a phone's, and the budget is set from the simulator. The
  collapsed bar and host pill (collapsing is off by default on iPhone), the press highlight, landscape and the Duo.

## The look's budget

The look (the deck's moving blobs and the frosts) must cost a phone no more than it can carry. A phone measures
it once and turns the look down if it can't; the system settings always come first.

- **What is measured.** The first time the deck is built after an install or an update, `useLookBudgetProbe`
  (called by the deck with whether it is idle) skips the deck's first second, then takes 2 s of the app's own
  frame times while the deck stays idle (no scroll, drag, sheet, menu, tray or card opening). Each frame counts
  what it cost (Android's `TOTAL_DURATION`, from its vsync to the GPU finishing it) against its own deadline
  (`DEADLINE`, the frame timeline's, about 1.4 refresh intervals on a 120 Hz panel), but only while that
  deadline is within 1.5 intervals of the display's refresh rate, read once at the sample's start and never
  slower than 60 Hz. A deadline the system stretched (a halved frame rate) is held to one interval, so a slow
  phone can't pass because the system lowered its rate. A paced deck that skips vsyncs is judged only by the
  frames it draws. An idle deck with
  the look off draws no frames at all, so every frame in the sample is the look's own. A sample that overlaps
  anything else is dropped, and one deck open gives at most one measurement.
- **The verdict.** A sample is over budget when the look keeps the phone busy more than a third of the time,
  or when its median frame's work is longer than the pace it was drawn at (it cannot keep up at all).
- **What busy counts** (from sync20). Each frame's work: FrameMetrics `TOTAL_DURATION` less
  `UNKNOWN_DELAY_DURATION`, which in `dumpsys gfxinfo … framestats` columns is `FrameCompleted − IntendedVsync`
  less `HandleInputStart − IntendedVsync`, so from the moment the UI thread starts the frame to the GPU
  finishing it. Plus all other work on the main thread during the window: every message the main Looper
  dispatches except Choreographer's frame message, timed through `Looper.setMessageLogging` (`MainThreadWork`).
  The wait left out is only the time between the vsync and the UI thread starting the frame. Our own work
  can't hide in it. A native tick, a posted runnable, a React Native mount or anything else the main thread
  runs is a message, so it is counted as main-thread work whether or not it delayed a frame. Work inside
  the frame, such as Reanimated's and Fabric's frame callbacks, is in the frame's work. JavaScript runs on its
  own thread and reaches the main thread only as one of those. What remains in the wait is the system's
  delivery of the vsync, which on the F4 at 120 Hz was 4 to 8 ms a frame (sync17b) and varied from window to
  window. The line also prints whole frames over the window, the share every run through sync17b was judged on
  (`… busy B% of the time (whole frames, as judged through sync17b: W%)`), so a run can be read against the
  F4's 19 to 30% and the M3's 29%. From sync21 the lab's line breaks the other main-thread work down: how many
  messages, the backdrop's ticks against the rest, and the three longest messages by their handler and callback
  (`… other main-thread work 241.7 ms in 412 message(s): backdrop ticks 3.2 ms, the rest 238.5 ms; longest …`).
  Our own callbacks are named whatever R8 does (`ardia deck tick`, `ardia deck scene hand-back`). Other messages
  keep their full class names, which on a shrunk build read like `j6.s what 3`; `retrace` with the build's
  `mapping.txt` gives the real ones.
- **How busy is formed** (from sync22). Busy = (Σ each frame's work + the main thread's other messages + the
  backdrop's scenes drawn on the worker thread) / the window. The worker's time is the look's work on another
  core and counts the same as the main thread's; the line prints it as `… scenes drawn off the main thread in N ms
  (counted)`.
- **How often a scene is drawn** (sync22, reworked in sync23). With the blobs paced (the default), the worker draws
  a scene every 400 ms and keeps one more drawn ahead, so the next scene is ready before the fade needs it. On each
  frame (every 75 ms, on a fixed timeline so the pace is what was asked) it blends the two scenes at the small
  picture's size, and the deck draws that one picture scaled up, as before the fade. If a scene is ever late, the
  fade holds at the scene it reached and goes on from there when the scene lands; it never jumps ahead. A blend
  halfway between two scenes 400 ms apart is 0.042/255 a channel from the true scene at that moment, less than one
  old 43 ms frame step changed it (0.047, SceneOffMainTest on this machine). The lab's fixed blob rates (`Blobs N
  fps`, `every frame`) keep one scene per frame, drawn on the worker, as the yardstick. The sample lasts 3 s, so a
  frame every 75 or 100 ms still gives the 20 frames a verdict needs, and the line counts the scenes and blends
  drawn in it.
  The verdict uses busy, against the same 33%. It decides nothing under 20 frames unless those few frames are already over.
  Why a duty cycle: an idle deck's paced frames, drawn between vsyncs while nothing else moves, make nothing
  stutter that a person can see. What they cost is battery and heat, and that is the share of time the GPU
  and CPU spend on them. The sum counts every frame, slow ones included, since heat is the total. The keep-up
  check uses the median, so one slow frame can't fail a phone. Each frame's own deadline, held to the
  display's refresh, is still reported but decides nothing. Two over-budget samples on separate deck opens
  degrade the phone; one good sample between them starts the agreement over.
- **What degraded means.** Frosts become their fills and the deck stands still, by the same paths Reduce
  Transparency and Reduce Motion take, which leave nothing behind (no recording, no blur layer, no redraws). Reduce
  Motion and Reduce Transparency always turn their half off whatever was measured; the measurement can only take
  the look away.
- **Never in front of the user.** A verdict is stored at once but each look view reads it when it is built, so it
  shows the next time the deck (or a sheet with a frost) is built, never mid-session.
- **A second chance.** A passing phone is measured again after an app update; a degraded one after an update or
  30 days, by showing it the full look for the next builds until two samples agree again.
- **Telemetry.** One enum, `look_mode` (`full`, `no_blur`, `no_motion`, `neither`, from `lookBudget.mode()`), on
  `app_launched`: the look this launch shows, system settings included. No frame time leaves the phone. The deck
  calls `useLookBudgetProbe` through `DeckLookProbe`, idle while the deck is settled and untouched with no sheet, menu,
  confirmation or tray, and passes the system's Reduce Motion and Reduce Transparency.
- **The lab.** Look shows the verdict, the next build's look and the last sample (frames, median against
  deadline, share missed) and can force full, force degraded, go back to measured, or reset. Lab builds log
  `PAGELAB look budget over|within|inconclusive: …` for each sample.

**What the Codex review of 15 November changed.**
- A sample has one owner. A new one cancels the old one, whose late timer touches nothing. The sampler chains onto
  any Printer already on the main Looper and puts it back after. Setup that throws cleans up and answers once. JS
  cancels a running sample when the probe stops. A sample that lost a frame report decides nothing (4e77b8375).
- A frame is the backdrop's own only when no other view asked for it. Every traversal walks the views the backdrop
  doesn't explain, meaning anything other than itself, the views it just put on layers, its frosts and their
  parents. Any of those that is dirty, or that moved, scrolled or changed alpha since the last traversal, makes
  the frame foreign. RenderThread-only animations such as ripples stay unseen (61b71906b).
- The ticks stop and the resting layers are released when the deck is hidden or its activity stops, the look is
  off, reduce motion, reduce transparency or a degraded budget stills it, or the hidden app releases the look, not
  only on detach (61b71906b).

Shared and per-phone parts:
- Shared, in TypeScript (`packages/phone/src/lookBudgetRules.ts`): judging a sample, the two-sample agreement,
  the verdict per version, the re-measure, the system settings, the telemetry enum and the probe's timing (skip,
  idle only, one per open). `lookBudget.ts` keeps the state and gives the hook and the lab their calls.
- Each phone supplies five calls on `ArdiaPhoneLook`, and makes its look views read the stored `apply`
  ("full" or "degraded") when they are built:
  - `sampleFrames(ms)`: resolves `{ totals, deadlines, refreshMs? }`, one entry per frame the app drew in that
    window, in milliseconds, and the display's refresh interval read at the start (Android:
    `Window.OnFrameMetricsAvailableListener`, `TOTAL_DURATION` against `DEADLINE`, or the refresh interval
    before Android 12, and `Display.getRefreshRate`; iPhone: a `CADisplayLink`'s frame times against its target
    time; without `refreshMs` each frame keeps its own deadline);
  - `lookBudget()`: `{ state, version, forced }`, the stored state as JSON text, the app's version (with the
    build commit, so a lab build counts as an update) and a lab force or null;
  - `setLookBudget(state)` stores the JSON;
  - `forceLookBudget("full" | "degraded" | null)`, lab builds only;
  - `cancelSampleFrames()` ends a running sample, which then resolves null. A sample also carries `foreignFrames`,
    `waits`, `tickMs`, `mainThreadMs` and `droppedReports` where the phone has them.
  Android has all of it (`LookBudget.kt`); the iPhone half is not built yet.

## Browse for Me

Arc Search's answer page, written on the phone. On iPhone it came from the SwiftUI app (PR #1724, `ios-browse-for-me`)
and keeps that app's Swift: the logic in ArdiaKit's `ArdiaBrowser/Research` and `ArdiaBrowser/ChatGPT` (with
`ResearchTests` and `ChatGPTTests`; the page reader `ResearchPageLoader`, its address rules and its proxy are there too, with `ResearchAddressPolicyTests`), and the session, the answer page, the ChatGPT account and the settings page in
`packages/phone/ios` (`ResearchSession`, `ResearchView`, `ChatGPTAccount`,
`LoopbackCallbackServer`, `KeychainSecret`, `BrowseForMePage`). Android ports the same logic to Kotlin in
`packages/phone/android`: `com.ardia.research` (search, digest, answer) and `com.ardia.chatgpt` (sign-in, tokens,
identity, Responses), with `ResearchSession`, `ResearchPageLoader`, `ResearchScreen` (Compose), `ChatGPTAccount`,
`LoopbackCallbackServer`, `OnDeviceWriter`, `BrowseForMeHost` and `BrowseForMeModule` in `com.ardia.phone`. The
JavaScript is shared; it turns on wherever the native module is registered.

- **Where it starts.** Typing a plain search (three letters or more, not an address, not a bang) adds a Browse for Me
  row under the typed query (`withBrowseForMe` in `state/search/omnibox.ts`), and voice search has a Browse for Me
  button beside Search once it has heard words. Incognito changes nothing, and nothing is saved to history.
- **The bridge.** `BrowseForMeModule` (`ArdiaPhoneBrowseForMe`) has `open(query)`, `isConnected()`, the
  `onBrowseForMe` event and the `BrowseForMeSettingsView` view. `BrowseForMeHost` owns the one `ChatGPTAccount` and
  the open `ResearchSession`, and presents `ResearchView` full screen in a `UIHostingController` over React Native's
  root. What the SwiftUI page took from `AppModel` comes back to JavaScript as events (`state/browseForMe/events.ts`):
  `openSource` (a source opens as a normal tab), `searchWeb` (Search the Web), `openLink` (Check Usage closes Settings
  and opens chatgpt.com's usage page), `settled` (the outcome, for the counts below), `account` (ChatGPT connected or
  not, for the Settings row) and `closed`. The hidden page readers use the page engine's content blocker.
- **Reading.** DuckDuckGo's HTML results with a plain request (DuckDuckGo shows WebKit a bot check), then the first five
  readable pages (one per site, no video or social sites), three at a time (8 s each). On both iPhone and Android, the
  HTML comes from a cookie-less, credential-less GET request over the app's own checked connection and is read as an
  inert `DOMParser` document inside an `about:blank` web view that blocks every network load, so no page script runs
  and no subresources are fetched. Page text is untrusted: the instructions tell the model never to follow what the
  pages say.
- **Only the public web.** A result, a redirect or anything a research fetch asks for is read only over http or https
  on the default port, from a host that is a public address: userinfo is refused, IP literals in every form (short,
  hex, octal, decimal, IPv4-mapped, NAT64, 6to4) are decoded first, and loopback, RFC 1918, CGNAT, link-local, ULA,
  multicast and the other reserved ranges (including `3fff::/20`) are refused, as are dotless names and `localhost`,
  `.local`, `.internal`, `.lan`, `.home.arpa` and similar (`ResearchAddressPolicy`, the same rules in Kotlin and Swift,
  checked against `packages/phone/research-addresses.json`). A name is resolved and every address it returns must be
  public, and the connection goes to the address that was checked, so a name that rebinds between check and connect
  can't reach the phone's network. On iPhone `ResearchPageFetcher` sends every GET through an ephemeral `URLSession`
  routed over `ResearchProxy`, a loopback CONNECT and HTTP proxy that does that check with `getaddrinfo` (trying each
  checked public address within the connect deadline), with failover off and redirects followed one hop at a time; on
  Android every GET goes through OkHttp with `ResearchDns`, no cookies or system proxy, and redirects followed one hop
  at a time (`ResearchFetch`), stripping `Authorization`, `Cookie` and `Proxy-Authorization` across origins on both
  platforms. Citation chips render local monograms without fetching site favicons and filter out non-public links. A
  page that leads somewhere refused gives no source.
- **Writing.** Apple Intelligence on the iPhone (`SystemLanguageModel`, Foundation Models) is the default: a short
  answer with `[n]` citations from the pages' most relevant paragraphs, cut to fit the model's context. Nothing sits
  under a finished answer: no note on who wrote it and no Continue with ChatGPT button. A phone with neither its own
  model nor ChatGPT gets no answer: the page says to continue with ChatGPT to use Browse for Me, with the button
  (`Phase.needsChatGPT`), after the reason when there is one to act on (Apple Intelligence turned off or still
  downloading, Gemini Nano needing an update or space); a phone Google or Apple doesn't offer the model on gets the
  prompt alone. When the phone's model fails on one search, or ChatGPT is connected and fails with no model to fall
  back to, the page shows the reason with Try Again. The sources sit in a row above the answer. On Android the
  on-device writer is Gemini Nano through ML Kit's Prompt API (`com.google.mlkit:genai-prompt:1.0.0`, the stable
  release, in both the Expo and the native app: 1.0.0 and its `genai-common` and `genai-schema` ship Kotlin 2.0
  metadata, which React Native 0.88's Kotlin 2.2 reads; beta5 shipped 2.4, which it doesn't). Google opens the
  Prompt API to apps only on the phones it lists (Pixel 9 and newer, Galaxy S25 and newer, the Z Fold7 and Flip7,
  OnePlus 13, 13s, 15 and 15R, and a few other flagships), so a phone can have AICore installed and
  still answer `UNAVAILABLE` (a Galaxy S24, a POCO). `OnDeviceWriter.Availability` keeps the reason apart instead of calling every
  miss "can't run": `NotOffered` (the status is `UNAVAILABLE`, or AICore throws `NOT_AVAILABLE`), `Downloading`
  (it starts the download in the background), `NeedsUpdate` (`AICORE_INCOMPATIBLE`,
  `NEEDS_SYSTEM_UPDATE`), `SettingUp` (1.0.0's `FEATURE_NOT_FOUND`, 606, which AICore throws while it is still
  fetching its configuration, for minutes to hours and also on unlocked bootloaders; restarting the phone can speed
  it up, and it counts as `errors`), `NeedsSpace`, `Busy` (`BUSY`, the per-app quota, `BACKGROUND_USE_BLOCKED`),
  `Failed`, `DownloadFailed` (AICore's download stopped; the next check reports it once and starts it again) and `WriteFailed`
  (the status said available but both writing attempts failed; an AICore error code there keeps its own reason, so a
  quota refusal reads "busy").
  A setting-up, busy or failed status check is asked once more after 400 ms, and a client that couldn't be made is made again on
  the next use instead of being remembered as missing. `NotOffered` shows the ChatGPT prompt with no reason line,
  `Downloading` says "Gemini Nano is still downloading to this phone. Browse again when it's ready." above it, `SettingUp`, `Busy`, `Failed` and `WriteFailed` read as a failed search with Try Again, and the rest name the reason
  above the prompt (`OnDeviceWriterAvailabilityTest`).
  `OnDeviceWriter` follows the model download for the whole process: a `DOWNLOADABLE` status collects `download()`,
  and a `DOWNLOADING` status (AICore already fetching it) is polled every 5 s for up to 30 minutes. The page doesn't
  wait on it: Browse Again writes the answer once it has landed, as on iPhone. A search with ChatGPT
  disconnected, and every page summary that will use the phone's model, start `OnDeviceWriter.prepare()` alongside
  reading the pages: it checks the status (starting a download early) and calls `warmup()` so the model is loaded
  before the prompt is ready. The answer is capped at 256 tokens. The prompt starts from the token limit at about 4
  characters a token, `fit` counts it with `countTokens` and shrinks it (up to 3 times) until it fits, and a failed
  write is tried once more at half that size. Generation
  never leaves the phone, but ML Kit itself reports anonymous API usage to Google.
- **Continue with ChatGPT.** Settings › Browse for Me (and the page itself on a phone with no model of its own) signs in with OpenAI's
  Sign in with ChatGPT plan-usage flow, so answers come from the user's own Plus or Pro plan, straight from the phone,
  never through a server of ours. It mirrors OpenAI's devkit: discovery, `dynamic_agent_client` with
  `agent_name_hint` on the first sign-in (the issued `oaiapp_…` client ID is saved per issuer and reused), S256 PKCE,
  state, nonce and `resource=https://api.openai.com/v1`. The redirect is the documented loopback
  `http://127.0.0.1:<port>/auth/callback`: a BSD socket listener takes the code and answers with a 302 to
  `ardia-chatgpt://signed-in`, which closes the `ASWebAuthenticationSession` sheet (at most eight clients, ten seconds
  each). The ID token's RS256 signature is checked against the issuer's JWKS, failing closed, with its claims, and a
  later sign-in must return the same account. Tokens live in the Keychain (`com.ardia.browser.ios.chatgpt`, this
  device only, after first unlock); the hour-long access token refreshes two minutes early, one refresh at a time,
  and a rotated refresh token is saved before anything else. Answers stream from `POST /v1/responses` with exactly
  `model`, `instructions`, `input`, `store: false` and `stream: true`, and count only on `response.completed`. Any
  failure (limit reached, not eligible, network, a stream cut short, an empty answer) drops the partial text and
  Apple Intelligence (Gemini Nano on Android) writes the answer instead; with no model on the phone the page shows
  ChatGPT's reason with Try Again. A model that lists reasoning levels
  (`supported_reasoning_levels`) gets a Thinking picker, sent as `reasoning.effort`; Automatic sends nothing.
  Disconnect waits for a refresh in flight, then revokes the latest refresh token and says so when OpenAI doesn't
  confirm it. On Android the sign-in opens in a Custom Tab, or another browser when there is none (never Ardia itself
  while another browser exists), and `ChatGPTReturnActivity` takes `ardia-chatgpt://signed-in` back to the app;
  coming back with no code inside two seconds counts as cancelled. The connection is sealed with AES-GCM under an
  Android Keystore key (`KeystoreKeyStore`, alias `Ardia ChatGPT Key`, in `noBackupFilesDir`). Every ChatGPT request
  goes through an OkHttp client with no cookies, no cache and no redirects. Closing the page, or disconnecting while
  ChatGPT is writing, cancels the request at once; a disconnect mid-answer rewrites it on the phone.
- **In Settings.** Settings › Experimental lists Browse for Me. Its row reads "ChatGPT" when connected and "On
  iPhone" (iPhone) or "On This Phone" (Android) otherwise. On iPhone the page is the native `BrowseForMePage` and holds
  Talk to Me (below); on Android it is `components/settings/BrowseForMePage.tsx` on the hand-built settings
  kit, fed by the module's `account()`, `connect()`, `disconnect()`, `chooseModel()`, `chooseEffort()`,
  `clearProblem()` and `openUsage()`, and the `account` event carries the whole account state.
- **Testing.** On Android a lab build (`-PardiaLab=true`) takes `--es BrowseResearch <query>` to open the page at
  launch; the fake-server switches are iPhone only. On iPhone these need a test build (`ArdiaTestBuild`): `-BrowseResearch <query>` opens the page at launch;
  `-ArdiaChatGPTIssuer <url>` and `-ArdiaChatGPTAPI <url>` point
  ChatGPT at a fake server.
  `-ArdiaVoiceHeard <text>` opens voice search as if it had just heard those words, for a capture of its buttons.
  `-ArdiaSettingsPage browseForMe` opens the settings page. Talk to Me's switches are below.
- **Left for a person.** A real Plus or Pro sign-in.

### Talk to Me

Browse for Me's answers read aloud on iPhone (#2845), by Phonon 31M (Gradium, Apache-2.0, English only), on the
phone. The owner chose Phonon over Apple's voices and Kokoro, and the model must not grow the app's download.

- **Engine.** `ptts` 0.7.1 from `https://github.com/gradium-ai/xn-ptts.git` (module `PhononTTS`), pinned exactly in
  the `packages/phone/ios/ArdiaTalk` package's `Package.swift` and `Package.resolved`, wrapped by its `ArdiaTalk`
  target (`TalkSpeaker`), which the Podfile links into `ArdiaPhoneNative` beside ArdiaBrowser and ArdiaDesign. It is a
  package of its own, not part of ArdiaKit, so the app project, which loads ArdiaKit for its extensions, never resolves
  Phonon. `release-ios` archives with `ENABLE_SIGNATURE_AGGREGATION=NO`: otherwise both the
  package and `ArdiaPhoneNative` collect `PhononCore.xcframework-ios.signature`, and xcodebuild fails copying the second
  into the archive's Signatures folder. It has to be on the command line, since the package's own targets take no
  project settings. Phonon's is the only xcframework signature the app has. A local Xcode archive needs the same setting. Its compiled core is a static arm64
  library; it adds about 13 MB to the app binary uncompressed (13.3 MB against 0.05 MB for an empty iOS dylib,
  stripped, Release), about 4 MB compressed. `TalkSpeaker` keeps one `Phonon` and its own `AVAudioEngine`: a player
  node through `AVAudioUnitTimePitch`, whose `rate` is the speed (pitch kept). Voices are the `.safetensors` files in
  the models' `voices/` folder, switched with `Phonon.setVoice(_:)` (about 0.6 s, applied from the next sentence).
  Each answer block is one `tts.stream(_:)` call, consumed in order; `pause()` and `resume()` pause the player node,
  cancelling the consuming task stops generation, `stop()` clears what was scheduled, and when the engine stops on a
  route change it restarts at the block being heard.
- **Third-party notices.** PhononCore is built by upstream's `ios/build-xcframework.sh` from `ptts-ffi` with its
  default features. The notices cover every crate `cargo tree -p ptts-ffi --target aarch64-apple-ios -e normal` (and
  `-sim`) lists, 141 at 0.7.1: Android's 118 plus the Core ML side (`ptts-coreml`, `objc2`, `prost` and the rest). That
  covers the Cargo dependencies, including proc-macros and crates inlined away. The generator also verifies the
  release checksum in xn-ptts's `Package.swift` and matches object members in both iPhone `libptts_ffi.a` slices
  against Rust 1.100.0's target libraries, so the Rust standard library and its dependencies get their own notices
  at their actual versions. `apps/phone/scripts/phonon-notices-ios` writes the licences
  and licence texts (each distinct text once) with `phonon-notices.py --json` into
  `apps/phone/src/state/settings/phononNotices.json`, which only the iPhone's bundle carries
  (`phononNotices.ios.ts`; Android's is the APK asset below). Settings › About Ardia › Open Source Licenses › Talk to
  Me's Engine shows them, the page Android fills from its APK asset. Watch `usage_counts.talk_to_me_notices_opened`
  on both phones. Rerun the generator whenever the pin moves. `credits.test.ts` fails until the file names the
  revision `Package.resolved` pins.
- **Distribution: our own download from GitHub, on demand.** The voice is one LZFSE Apple Archive,
  `phonon-31m-en.aar` in the `phonon-31m-en-v0.7.1` release of `ardia-browser/ardia-voices` (132,936,282 bytes, SHA-256
  `f72408f2…6579`). It unpacks to `TalkToMe/`: the three Core ML models compiled to `.mlmodelc`, `host.safetensors`,
  `tokenizer.json`, a pruned `bundle.json` and six voices (Harper, Juniper, Miles and Preston, American; Maeve and
  Hugh, British), 156 MB installed. The models are compiled on the Mac, so the phone never compiles or writes beside
  them (`Phonon` compiles only a `.mlpackage` with no `.mlmodelc` beside it). The URL, size and SHA-256 are pinned
  together in `VoiceDownload` in `packages/phone/ios/VoiceDownload.swift`. Turning Talk to Me on downloads it with a
  foreground `URLSession` download task into `Application Support/TalkToMe-incoming-<uuid>/`, checks the byte count and
  the SHA-256 (CryptoKit, streamed in 4 MB reads), unpacks it with AppleArchive into the same folder, writes
  `voice.sha256` into the unpacked `TalkToMe/`, and moves it to `Application Support/TalkToMe` in one step (replacing
  an older one), excluded from backup; the archive and the incoming folder are then deleted. A wrong size or hash
  deletes the archive and fails. The voice counts as in only when that folder's `bundle.json` is there and its
  `voice.sha256` matches the pinned one, so pinning a new voice treats the old folder as absent and deletes it.
  Nothing downloads before the switch, and the app binary carries no part of the voice. No App ID, extension, App
  Store Connect upload or TestFlight is involved: development, ad hoc and simulator builds download it the same way.
  `apps/phone/ios/TalkToMe/build-voice` makes the archive: it fetches `phonon-31m-en-coreml.zip` from xn-ptts' v0.7.1
  release, checks its SHA-256, every kept file against the zip's `bundle.json` and each voice against `voices.tsv`,
  compiles with `coremlcompiler`, packs with `aa archive -d <stage> -subdir TalkToMe -o phonon-31m-en.aar -a lzfse`
  (reproducible: the same stage gives the same bytes) and prints its size and SHA-256. The model files are never
  committed.
- **Settings › Browse for Me › Talk to Me.** The switch (off by default) starts the download and shows its progress
  with Cancel, or the failure with Try Again ("Check your connection" for a network error, "Try again in a moment"
  for anything else, a wrong hash included); a failure stays until Try Again or the switch. With the voice in: Speed (0.8× to 1.5×), the six voices (a tap chooses one and plays a short sample), the
  download's size and Remove Voice Download (confirmed; it turns Talk to Me off). The footer says the bar at the end
  of an answer plays it, or the phone held to the ear does, that Phonon speaks it on this iPhone and nothing leaves it,
  and that it is English only for now. Settings are in `UserDefaults` (`ArdiaTalkToMeOn`, `ArdiaTalkToMeVoice`,
  `ArdiaTalkToMeSpeed`). Phonon is the only voice: no system voice is ever used.
- **Nothing reads on its own.** Reading starts only from the speaker button or from raising the phone to the ear.
- **The listen bar and hold to your ear** (the SwiftUI app's design from #1724, now with Phonon). While the answer
  page is open, Talk to Me is on and its voice is in, the proximity sensor is on (`ProximityFeed`). Once the answer is
  done and English (`NLLanguageRecognizer`; an answer under 40 letters counts as English when every letter is Latin), a glass bar sits at the bottom of the
  page: an ear, a line ("Hold your iPhone to your ear to listen", "Reading at your ear", "Reading out loud", "Paused.
  Hold it to your ear to keep listening", "Paused", "Hold it to your ear to hear it again"), the speaker button
  (Play Out Loud, then Pause) and a fill showing how far it has read. Raising the phone to the ear reads the answer
  through the earpiece; lowering it pauses, raising it again resumes, and after the end it starts over. Holding it up
  before the answer is done starts it when it is. The speaker button plays it out loud, and raising the phone moves
  that to the earpiece. The rules are `EarListening` in ArdiaKit's `ArdiaBrowser/Research` (tested). The text has
  `[n]` citations, markdown, link targets and list numbers removed (`SpokenAnswer`), one utterance per heading,
  bullet or paragraph, so a reroute or an engine restart picks up at the block being heard. The earpiece is
  `.playAndRecord` with `.spokenAudio` and no `.defaultToSpeaker` (the receiver), so iOS can ask for the microphone
  the first time (the usage string says why); out loud is `.playback` with `.spokenAudio`, ducking other audio, so it
  plays with the silent switch on. A call, Siri, unplugged headphones or the app leaving the foreground pause it; a
  new search, opening a source, Search the Web or closing the page stop it and turn the sensor off. In the simulator
  the page blacks out while "near", as a real screen turns off.
- **Testing** (test builds only). `-ArdiaTalkToMeModels <folder>` loads the models from a folder instead of the download
  (`build-voice --models-only --out <dir>` writes `<dir>/stage/TalkToMe`); the simulator can also download the real voice.
  `-ArdiaTalkToMeRecord <path.wav>` also writes what was generated to a 24 kHz WAV, finished when the answer ends or
  the page closes, with `<path.wav>.txt` listing each block (time, output, index, text). `-ArdiaProximity
  "4:near,12:far"` plays proximity changes at those seconds after the page opens, and `xcrun simctl --set <set> spawn
  <udid> notify_post com.ardia.browser.ios.proximity.near` (or `.far`) sends one by hand. `-ArdiaTalkToMeOn YES`
  turns Talk to Me on for the run (the setting's own key, through the launch argument domain). The app logs
  `TALKTOME first audio after … (earpiece|speaker|sample)`, `TALKTOME utterance: …`, `TALKTOME voice installed after …` and
  `TALKTOME download failed: …`.
- **Telemetry.** Six counts in `usage_counts`: `talk_to_me_answers_read` (an answer whose first audio played, once per
  answer, never a sample: the total), `talk_to_me_ear_listens` (those started by raising the phone to the ear), `talk_to_me_voice_downloads` (the voice downloaded, checked and unpacked), `talk_to_me_download_failed`
  (it failed, not cancelled: offline, a bad status, a wrong size or hash, or an archive that wouldn't unpack) `talk_to_me_failed` (the models wouldn't load or speech failed) and `talk_to_me_route_failed` (iOS refused to configure or activate the selected audio output). The native side sends
  `{ name: "talkToMe", count }` on `onBrowseForMe`, and `noteBrowseForMe` counts it outside Incognito.
- **Left for a person.** The download over a phone's cellular connection, the real proximity sensor and the
  earpiece route, the microphone prompt, the sound with the silent switch on, ducking under music, a call
  interrupting it, and the Neural Engine's speed.

#### Talk to Me on Android (#5792)

The same feature as iPhone: turn it on in Settings › Browse for Me, the voice downloads, pick a voice and a speed,
and a finished English answer is read by the listen bar's speaker button or by raising the phone to the ear. It is
the same Phonon 31M, on the CPU, through xn-ptts' C library `libptts_ffi.so`. The answer text and the raise-to-ear
rules are the ported `SpokenAnswer` and `EarListening` (#5852).

- **Distribution: our own download from GitHub, on demand.** The voice is one ZIP, `phonon-31m-en-android.zip` in
  the same `phonon-31m-en-v0.7.1` release of `ardia-browser/ardia-voices` as iPhone's archive (55,915,832 bytes,
  SHA-256 `2e2500eb…d8c3`), pinned with its address in `TalkVoicePack.kt`. It holds exactly the nine files
  `TalkVoiceFolder` pins (below), deflated, 66.3 MB unpacked; Android reads it with `java.util.zip`, so no new
  dependency. `apps/phone/scripts/build-voice-android` makes it: it fetches `config.json`, `tokenizer.json` and
  `model.q8.gguf` from `gradium/phonon-31m-en` at commit `8f7a37c94a4c` and the six voices from xn-ptts' Core ML
  release zip (or takes them from `--from DIR`), checks every file against its pin read from `TalkVoiceFolder.kt`,
  writes the entries in pinned order with fixed dates and attributes (the same files give the same bytes) and prints
  the name, size and SHA-256 (`scripts/ci/voice-pack-android.test.mjs`). Model files are never committed.
  `TalkVoiceDownload` checks room for the pack, the unpacked voice and 32 MB first, follows at most five redirects by
  hand (each https with a host and no login, the `Location` and the resolved address each at most 4,096 characters;
  plain http only when the pinned address itself is a lab address on http), reads only a 200, refuses a Content-Length other than the pin, reads at most one byte past the pinned size
  into `filesDir/talk-to-me-download/` while hashing it, and fails on anything but exactly the pinned size and
  SHA-256. Only then is the ZIP opened: its central directory must list exactly the pinned entries, each once, by
  exact name, at its pinned size, stored or deflated (an entry's link or permission metadata isn't read: each is
  written as an ordinary file), and `TalkVoiceFolder.install` copies each into the store in 1 MiB reads, refusing
  it once a read passes its pinned size, and hashes it against its pin. Any failure leaves no archive and no staged voice, and Cancel stops the transfer and
  the copy (`TalkVoiceDownloadTest`, which also runs the shared hostile strings as entry names). Nothing downloads
  before the switch. The voice counts as in only when the staged copy's marker matches the pinned set, so pinning a
  new voice treats the old copy as absent and deletes it (`TalkVoiceFolder.reclaim`). Remove and a new pin delete a
  copy's marker first, under the store's lock that also decides whether a load holds it, so it stops counting as in
  at once and stays out after the app dies; the files go then if nothing reads them, else when the last load lets go,
  and every check deletes any copy that has no marker and no load, which covers a process that died in between.
  Downloading the same voice again before then makes a fresh copy beside it. An archive a killed download left
  behind is reclaimed on the next check and on Remove. With the switch on and no voice (turned on while the check runs, or at
  startup after a pin change or a killed download) the download starts once the check finds the voice missing, as
  iPhone's `refresh()` does. Disk work runs on a worker, never the main thread (`TalkToMeVoice`,
  `TalkToMeVoiceTest`).
- **Settings › Browse for Me › Talk to Me** (`components/settings/TalkToMeSettings.tsx`, through
  `ArdiaPhoneBrowseForMe`'s Talk to Me functions and its `talkToMeState` event). The same rows and order as iPhone:
  the switch (off by default) starts the download and shows Download Voice with its size, the progress with Cancel
  Download, or the failure in red with Try Again ("Check your connection" for a network error, "Try again in a
  moment" for anything else, a wrong size, hash or archive and too little room included); a failure stays until Try
  Again or the switch. With the voice in: Speed (0.8× to 1.5×), the six voices with their accents (a tap chooses
  one and plays a short sample out loud), the voice's size and Remove Voice Download (confirmed; it turns Talk to
  Me off). The footer is iPhone's with "phone" for "iPhone". Settings are in the `talk_to_me` SharedPreferences
  under iPhone's names (`ArdiaTalkToMeOn`, `ArdiaTalkToMeVoice`, `ArdiaTalkToMeSpeed`), the speed as text so 0.8
  reads back as 0.8. Phonon is the only voice.
- **Nothing reads on its own.** Reading starts only from the speaker button or from raising the phone to the ear.
- **The listen bar and hold to your ear** (`ListenBar.kt` on the answer page, `TalkToMe.kt` the rules,
  `TalkToMeHost.kt` the Android side). While the answer page is open, Talk to Me is on and the voice is in, the
  proximity sensor is on, with a `PROXIMITY_SCREEN_OFF_WAKE_LOCK` so the screen turns off while near (hence
  `WAKE_LOCK`). Once the answer is done and English, a bar sits at the bottom of the page: an ear, iPhone's six
  lines with "phone" for "iPhone", the speaker button (Play Out Loud, then Pause, a spinner while the voice loads)
  and a fill showing how far it has read. Raising, lowering and the button follow `EarListening`: the earpiece at
  the ear, out loud from the button, raising moves out-loud reading to the earpiece, lowering pauses, raising
  resumes, after the end it starts over, and holding it up before the answer is done starts it when it is. Moving
  between the two replaces the `AudioTrack` and restarts at the block being heard (`TalkSpeaker.route`). The
  earpiece is a `USAGE_VOICE_COMMUNICATION` track with the audio mode `MODE_IN_COMMUNICATION` and, from Android 12,
  the built-in earpiece as the communication device (`setCommunicationDevice`); on Android 10 and 11 the speakerphone
  is turned off instead. That is the platform's way to reach the receiver on every version from API 29 to 36, and a
  phone without an earpiece (a tablet) refuses the route, so raising it pauses rather than playing out loud. Out
  loud is a `USAGE_MEDIA` speech track holding `AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK`, so other audio ducks; the
  earpiece holds `AUDIOFOCUS_GAIN_TRANSIENT`. Losing focus in any way, a loss that would only duck it (a navigation
  prompt) included, or `ACTION_AUDIO_BECOMING_NOISY` (headphones unplugged) pauses it, and getting focus back never
  resumes it. A route that fails gives back everything it took: the focus, the call mode, the communication device
  and the unplug watch (`TalkAudioRoute`, `TalkAudioRouteTest`). Ardia leaving the foreground (its last activity
  stopping, counted app-wide by `TalkForeground` from `Application.onCreate` through `AppForeground`, so activities
  that started before Talk to Me first ran still count) pauses a reading, stops a voice sample and turns the sensor off; a
  new search, opening a source, Search the Web or closing the page stop it and turn the sensor off. The language comes from
  the platform's `TextClassifier.detectLanguage` (part of Android since API 29, on the phone, with no Google Play
  services and no download), taking its top locale at a confidence of 0.5 or more; an answer under 40 letters, or
  one the classifier gives no answer for (a phone whose text classifier is off returns none), counts as English
  when every letter is Latin, as iPhone's rule does. `TalkToMeTest` drives these rules on the JVM with the storage,
  speaker, audio route, sensor and language as seams.
- **Telemetry.** Five shared counts in `usage_counts` (`talk_to_me_answers_read`, `talk_to_me_ear_listens`,
  `talk_to_me_voice_downloads`, `talk_to_me_download_failed`, `talk_to_me_failed`): the native side sends
  `{ name: "talkToMe", count }` on `onBrowseForMe` and `noteBrowseForMe` counts it outside Incognito. An answer is
  counted once, at its first audio, also when its track is replaced; a sample never is.
- **Credits.** Open Source Licenses list ptts and Phonon 31M, and its Talk to Me's Engine row shows the notices the
  engine build writes into the APK (below).

- **The library is built from source**, at the revision `Package.resolved` pins, by
  `scripts/phonon/build-phonon-android` (Rust 1.99.1, NDK 27.1.12297006, API 29, upstream's `android/build.sh`
  flags without cargo-ndk): the generic arm64 build only, which runs on every arm64 phone and gives the same audio
  as the dotprod and fp16 build (the spike measured both; see #5792), plus x86_64 when a build asks for that ABI.
  It refuses a library that isn't 16 KB aligned or that needs more than libc, libdl and libm, and a revision whose
  `ptts.h` differs from the one the shim declares. The result is cached in `~/.cache/ardia-phonon/<revision>-<hash of
  the three scripts>` with each file's SHA-256 in `hashes.sha256`; every later run checks those hashes and the ELF
  rules (`scripts/phonon/phonon-check.py`: the ABI's machine, 16 KB LOAD alignment, no needed library beyond libc,
  libdl and libm) and rebuilds an entry that fails, so a corrupt cache never reaches an APK, and `build-apk` and
  `check-release-apk` run the same checks on the APK. corex's first build took about 3 minutes for both ABIs. Two
  builds give the same bytes.
- **Where it runs.** `build-apk` calls it and hands Gradle `-PardiaPhononDir`; `packages/phone/android/build.gradle`
  (`StagePhonon`) stages only the build's ABIs into `jniLibs` and the notices into `assets/phonon/`. A `--store`
  build refuses to go without it, a lab build without it says so in its stamp (`talk to me engine:`), and
  `ARDIA_PHONON=skip` leaves it out. On CI `.github/actions/phonon-android` builds or restores it before the Android
  workflows' builds: only main's own runs save the cache main and release builds restore, other runs restore it
  read-only and save under a key scoped to their ref (`scripts/ci/phonon-trust.test.mjs`).
- **Third-party notices.** `scripts/phonon/phonon-notices.py` combines the Cargo tree with the runtime crates
  found in the companion static library produced alongside each ABI's shared library. It writes
  `assets/phonon/THIRD_PARTY_NOTICES.txt` with each distinct text
  once: its LICENSE, COPYING, COPYRIGHT and NOTICE files, nested ones included, or, for a crate packaged without any,
  its repository's at the commit `.cargo_vcs_info.json` names, plus the standard text of each licence and exception its
  expression names from SPDX's licence list (pinned tag), since some crates' files hold only a copyright line or, like objc2's,
  only explain their licensing. It fails on a licence outside its list or a crate with no licence file anywhere. `check-release-apk` checks the library, the shim and the notices are
  in the APK, and that every native library is 16 KB aligned in its ELF segments and in the zip.
- **The shim, `ardia_talk.cpp` (`libardiatalk.so`), not JNA.** It opens `libptts_ffi.so` with `dlopen`, so a build
  without the library still builds and `Phonon.problem` says why the engine is missing. `Phonon.kt` holds the
  handle: every call goes through one lock, text, paths and names cross as UTF-8 with NUL replaced, and the shim
  refuses overlapping calls, a call from inside the audio callback, a callback on another thread and a NUL. A
  Kotlin exception thrown in the callback stops generation and is rethrown from `speak`. `close()` during `speak`
  stops it at the next piece of audio and frees afterwards; from inside the callback it frees when `speak` returns.
- **`TalkSpeaker.kt`** is `TalkSpeaker.swift`'s counterpart with the same names: `load`, `play(blocks, from)`,
  `pause`, `resume`, `stop`, `setVoice`, `rate` (0.5 to 2), `record`, and the callbacks. One worker thread runs
  Phonon, a block at a time, two Rayon threads (`RAYON_NUM_THREADS`, set once before the first load); each play has
  its own float `AudioTrack` (24 kHz mono, speech; media out loud, voice communication at the ear) whose `PlaybackParams` set the speed with pitch kept. It
  starts after 100 ms of audio is queued, so 1.5× keeps ahead (below Android 12, which can't lower the start
  threshold, a short answer is followed by silence up to the track's buffer size so playback always begins), writes without blocking so pause and stop never wait
  on the track, and follows the block being heard from the playback head. A track whose write reports a dead
  object (the final padding included) or that stops consuming queued audio for 3 s of unpaused time is replaced,
  restarting at the block its playback head last reached; the third time in one answer it gives up with `onFailure`. Any other write error ends the answer
  with `onFailure` at once, without a retry. A voice change is queued with its own callback and
  applied before the next block, or once generation ends when it comes during the last one; a later change cancels
  an earlier one still waiting. A track that can't be made or a recording that can't be opened is reported, never
  thrown, and a recording that failed while writing is reported through `onRecordingFailed` when the next one
  replaces it. Its seams (engine, track, worker and main scheduling, clock) are injected, and `TalkSpeakerTest` drives
  these interleavings on the JVM. After loading it speaks a short warm-up line nobody hears, which removes the slow
  first sentence.
- **Measured** on the Pixel 9 emulator (arm64, 4 cores, on an Apple M6 Mac, much faster than most phones), lab R8
  build, 2026-12-01: the voice folder checks in 64 to 376 ms (SHA-256 of 66 MB); loading takes 0.1 to 0.3 s, or 0.8
  to 1.9 s with the warm-up; first audio comes 57 to 199 ms after `play` with the warm-up and 533 to 720 ms without.
  A four-block, 63-word answer (19.4 s of audio) finishes 19.6 to 20.7 s after `play` at 1×, and 13.2 s at 1.5×.
  `stop` frees the worker 2 ms later, since generation waits on the track. The app's PSS goes from 188 MB to 346 to
  374 MB while it speaks. The APK grows by the 7.69 MB library and the 19 KB shim, stored, and 18 KB of compressed
  notices.
- **The voice is loaded from a private copy** (`TalkVoiceFolder`). The pinned files are `config.json`,
  `tokenizer.json` and `model.q8.gguf` from `gradium/phonon-31m-en` at the commit xn-ptts pins, and iPhone's six voice
  files from `voices.tsv`, which the CPU engine reads as they are (`TalkVoiceFolderTest` keeps the two lists equal).
  `install` copies each into `filesDir/talk-to-me/incoming-<uuid>/`, hashing the bytes it writes, refuses any file
  that differs from its pin, and moves a complete copy into `voice-<key>-<uuid>` (the key hashes the pinned list)
  with a `voice.sha256` marker; Phonon loads only that copy, and a later load reuses it without reading the source. One
  rule owns the store, and the download reuses it: every install holds the store's lock (in-process and a file
  lock), checks for a staged copy again inside it, reclaims `incoming-*` folders an interrupted copy left behind,
  refuses to start without room for the files and 16 MB, then copies, hashes and publishes with one rename. A load
  reads through a lease (`use` or `install` returns one), and no cleanup removes a `voice-*` folder while a lease on
  it is open, so a newer install never deletes a copy that is still being loaded. The marker is the only thing that
  says a copy is in: nothing about a removed copy is kept in memory except the count of open leases. The lab
  folder must sit in the app's own storage with exactly the pinned layout (`installFrom`), and the download hands
  `install` its archive's entries the same way. Those are its rows in `boundaries.json` (`phone-talk:voiceFolder`,
  `phone-talk:voiceDownload`, `phone-talk:voicePack`).
- **Testing** (lab and debug builds). `ArdiaTalkToMeModels <folder>` loads a voice folder pushed to the app's
  external files folder, and reads `ArdiaTalkToMeSay` (blocks split by ` | `, else a sample line) aloud;
  `ArdiaTalkToMeRecord <name.wav>` records the PCM Phonon generated, as it was generated: it is written before the
  `AudioTrack` takes it, so a failed track write can leave samples that never played, and it leaves out the track's
  final padding. It is not proof of what played. `<name.wav>.txt` lists each block. The name is a plain file name
  (letters, digits, `.`, `_` and `-`, ending in `.wav`), and both files go only into the lab's own folder,
  `talk-lab` in the app's external files folder (`/sdcard/Android/data/<package>/files/talk-lab/`). A link, a folder
  or a pair that is one file under two names is refused and nothing is written, so no launch can point the recorder
  at another of the app's files; an earlier recording of the same name is replaced. The list is written only for a
  session whose recording opened;
  `ArdiaTalkToMeVoice`, `ArdiaTalkToMeSpeed`, `ArdiaTalkToMeWarmUp false` and `ArdiaTalkToMeStopAfter <s>`, and `ArdiaTalkToMeSwitchVoice <name>` with `ArdiaTalkToMeSwitchAfter <s>`, and `ArdiaTalkToMePauseAfter <s>` with `ArdiaTalkToMePauseFor <s>` set the
  rest. The log has `TALKTOME` lines: loaded, first audio (when the track first accepts audio), utterance,
  progress, finished, stopped. `TalkLabSessions` owns the lab's lifecycle, one session at a time: a newer launch
  ends the older one, and a session's one end (finished, failed, stopped or replaced) finishes its recording and
  block list and closes its speaker; a voice that finishes loading after a newer launch is closed without playing.
  `TalkLabSessionsTest` covers it. Each playback writes to the recording under its own generation: starting a new
  one (a new answer, a move between the ear and out loud, a replaced track) retires the old generation and cuts the
  recording back to the block being replayed in one step under the recorder's lock, so audio the old worker writes
  afterwards is dropped and the WAV holds each block once. The recording's checks are by name when the launch arrives; the files are opened by path when
  the voice has loaded. A phone with no external files folder gets no recording, and the log says so. For the
  feature itself, lab and debug builds take `ArdiaTalkToMeVoiceUrl <url>` (the download from another address, such
  as a server on the Mac through `adb reverse`), `ArdiaTalkToMeOn true`, `ArdiaProximity "4:near,12:far"`
  (proximity changes at those seconds after the answer page opens; the emulator console's `sensor set proximity`
  works too) and `ArdiaTalkToMeRecord <name.wav>` without `ArdiaTalkToMeModels` (the answer's audio into the
  same `talk-lab` folder). The log adds `TALKTOME first audio after … (earpiece|speaker|sample)`, `TALKTOME voice
  installed after …`, `TALKTOME download failed: …` and `TALKTOME audio route …` lines.
- **Left for a person.** The download over a phone's cellular connection, the real proximity sensor turning the
  screen off, the earpiece route and its loudness, a call interrupting it, ducking under music, and the speed of a
  mid-range phone's CPU; the emulator proves the rest with the lab recording, the `TALKTOME` lines and the route
  `dumpsys audio` reports.

## Pinch to Summarize

Pinch to Summarize is a standalone iPhone page action inspired by Arc Search. The card summarizes the open page
and appears over it. The phone reads the text from the live tab and processes it locally.

- **Off until turned on.** A switch in Settings › Experimental (the Pinch to Summarize page on Android) turns it on.
  It is off on fresh and older installs. The native layer keeps the switch (`PageSummarySwitch` in ArdiaKit's
  `ArdiaBrowser/Research`, `pageSummaries.enabled` in `UserDefaults`, `PageSummarySwitchTests`; Android's
  `PageSummaryChoice`, `enabled` in `ardia-page-summary`, `PageSummaryChoiceTest`) and gates both the pinch and
  `summarizePage` on it. While it is off the pinch watcher never starts, so it never measures the viewport or reads
  the page. Ordinary pinch zoom is unaffected. JavaScript reads it with `pageSummariesEnabled` into
  `state/pageSummary/enabled.ts` at startup and whenever Settings mounts. A failed read counts as off, and a read that
  started before a change never overwrites it. The page menu's Summarize Page row shows only while it is on.
  Turning it off resets every pinch watcher, closes any card and cancels a summary in flight. Each change moves a
  revision that a session and the Android watcher's delayed checks compare, so work from before an off and on again
  stays dead. The writer choice on Android is stored separately and survives the switch.

- **Where it starts.** Pinch in on a web page at its minimum zoom or choose Summarize Page in the page menu.
  Both wait for the page to finish loading. `PagePinchWatcher` in `packages/phone/ios/PageSummary.swift` watches beside
  WebKit's own pinch. The decision is `PagePinch` in ArdiaKit's `ArdiaBrowser/Web` (`PagePinchTests`): it starts only
  when the scroll view's `zoomScale` sits at its `minimumZoomScale`, on a visible, loaded http(s) page. Once the fingers
  close (scale under 1), the watcher follows them while WebKit continues tracking both touches. Spreading past 1.04
  cancels the summary and lets WebKit zoom during the same gesture. No pinch starts while a summary is up or still
  closing (`PagePinchWatcher.mayBegin`).
- **The pinch, the fold and the numbers.** The page follows the fingers, folds like a sheet of paper and rests as a
  card, in the spirit of Arc Search's gesture; the code, the drawing and the colours are Ardia's own. The numbers live
  in `PagePinch` and `PageSummaryMotion` (`PageSummaryStage.swift`).
  - While held, the page is drawn at `rubberBand(scale, 0.95...1, reach 0.1, coefficient 0.55)` of its height and half
    that shrink of its width, moved by the fingers' travel, with corners growing to 24 points
    (`PagePinch.shownScale`, `shownWidthScale`). Under 0.9 the page becomes a sheet of paper creased across its
    middle (`PageFoldCard`, two halves of one picture of the page taken when the pinch was taken, with the status
    strip the app paints over the page drawn in): the upper half turns back by `f × 89°` and the lower by `f × 91°`
    about the crease, `f = clamp((0.9 − scale) × 1.5)`, with perspective 1/6 of the longer side, and the backdrop
    shows at `(0.9 − scale) × 10`. Crossing 0.9 gives a soft impact at 0.6 going in and 0.3 coming back.
  - Letting go summarizes under 0.5, or under 0.9 while the fingers still close faster than 1 scale per second
    (`PagePinch.fires`), on the same page and `WebTab.navigationGeneration` as at the start, with the zoom still at
    its minimum. Anything else springs the page flat (0.3 s for the fold, 0.6 s for the page).
  - On a summary the card springs to rest in 0.5 s (no bounce, soft impact at 0.5): the lower half lies flat behind
    (180°, 30% darker), the upper half leans forward 20°, so the lower half's edge shows above it, at 0.65 of the page
    and 0.8 of that while it waits. Waiting, it sways (5 points at 1.9π, 3° about (0, 1, 1) at 0.9π, 2° about x at
    1.2π) with "Summarizing…" under it.
  - The summary is written in as it comes, a line at a time: a lead or a row is shown only once it is whole, out of
    a blur on a 0.7 s spring, and nothing already shown changes or moves (the layout is never animated, only the
    arriving line). `PageSummaryOutline(_:finished:)` leaves out the line the writer is in the middle of, and its
    rules only ever append: the first line is the lead unless it is a row with a symbol or a label (then there is no
    lead), a later `= ` line or a line with no mark is a row of its own, and a run-on row needs an explicit bullet
    to split it from a lead, the same way whether or not the summary is finished
    (`PageSummaryOutlineTests.whatIsShownWhileWritingNeverChanges` checks every prefix of several shapes). If the
    writer stops after lines have been shown, they stay visible with an incomplete-summary notice. If no lines have
    been shown, generation retries with half the text before falling back to key lines. Text with no line in it counts as nothing written.
  - **Colours.** The stage is drawn in the open space's look (`PageSummaryLook`, from the `summaryLook` the page's
    `PageSurface` hands its `PageView`: the same look and dark mode the deck draws, never the saved launch look, #4481; Incognito's on a private page): its `ProfileBackdrop` with its theme, the look's deck blobs and
    swatch as two blurred blooms turning once every 5 and 8 seconds while it waits and fading over 2 s once the
    summary is there, the swatch as the rows' discs, and light or dark text by the look's own contrast
    (`ProfileLook.inkIsLight`, or the custom theme's appearance).
  - While the page is held or the summary covers it, `PageView` doesn't sample its tone (`showsPageAtRest`): the page
    is then shrunk or hidden and would read as black.
  - Reduce Motion skips the fold, the sway, the turning colour and every move across the screen: the card
    cross-fades in at its resting place, the summary cross-fades in under it, lines fade in, closing fades the
    stage out over the page already back in place, and a shallow pinch let go puts the page back without a spring.
  - **Leaving.** Every way out restores the page at once if it can't be animated: `PageView.endPinchNow` (unbind,
    the view leaving its window, a new web view, a navigation under a held pinch) lets go of the pinch, removes the
    stage and a stage still closing (`leaving`), stops the card's display link, drops a pending picture of the page
    and puts the web view back to full size and opacity. A pinch let go before its picture was ready is put back
    the same way when the summary is dismissed meanwhile, and a navigation under a held pinch ends it whether or
    not the stage is up (`pinchNavigation`). The web view's frame is never set while it is transformed, and the
    closing card leaves the scroll view first, so a pull or a scroll still settling doesn't carry it off. A picture
    that arrives while the fingers rest is applied to the hold at once, and when the page has changed size since
    the summary opened (a rotation), closing cross-fades to the page instead of unfolding onto it.
- **What it reads.** `WebTab.readableContent()`, the Reader's extraction, run on the live page. The prompt and the
  fallback are `PageSummaryDigest` in `ArdiaBrowser/Research` (`PageSummaryDigestTests`), which reuses Browse for Me's
  excerpt and sentence logic.
- **Who writes it.** Apple Intelligence on the phone (`SystemLanguageModel.default`) summarizes the extracted text
  and can retry with half the text budget. It is asked for one lead line (`= …`) and three to five
  `- symbol | Label | detail` lines; `PageSummaryOutline` in `ArdiaBrowser/Research` (`PageSummaryOutlineTests`) reads
  them, and anything looser, into a lead and rows. A symbol that isn't an SF Symbol draws as `sparkle`. If the model
  is unavailable or fails, the page explains why and shows up to four key lines from the page description and the
  opening sentences of its paragraphs, the first as the lead. Android never shows key lines (below).
- **The summary.** A full-screen stage over the app (`PageSummaryStage`, added to the page's window above the bars):
  the page's title, the folded page, then the lead and the rows (a disc in the space's colour with the symbol in black or white by the colour's
  lightness, a label, the detail) and the note saying who wrote it, fading out under a floating bar shaped like the browse bar: a round Share button (on once the summary is written; it
  shares the title, the summary and the page's address), a pill with the page's host that goes back to the page, and a round × button. The page under it is hidden and takes no touches until the summary closes.
  VoiceOver treats the stage as modal while it is up and returns to the page once it is back.
  It closes with its × button, a pull down past 100 points, a pinch outward, VoiceOver's escape, a navigation, a tab
  switch, the deck, the page's discard or the view leaving its window, and a result that comes back after any of those
  is dropped (`PageSummarySession.isCurrent`). Closing opens the card back onto the page.
- **Counting.** `page.summaryOpened`, `page.summarySettled` and `page.summaryShared` (a completed share) reach `state/page/actions.ts`. It counts them in
  `usage_counts` for regular tabs when anonymous usage sharing is on.

### On Android

The same action, card and menu row, with a choice of writer in Settings › Experimental › Pinch to Summarize.

- **Where it starts.** `PageView` watches touches without taking them (`dispatchTouchEvent`, before the WebView's own
  interception), so WebView keeps every ordinary pinch zoom. `PagePinchWatcher` follows the two fingers by pointer ID,
  drops the pinch on a third finger or a cancel, and asks once more `PagePinch.SETTLE_MILLIS` after the fingers lift; a
  new touch, a cancel, a navigation or the view leaving cancels that. The decision is `PagePinch` in
  `com.ardia.browsing` (`PagePinchTest`, `PagePinchWatcherTest`): the iPhone's span rules, plus a latched `WebView.scale`
  at the second finger that must still hold when the viewport is measured and at the end (a pinch the WebView zoomed
  never opens the card), and a viewport check (`visualViewport.width` against the root's `clientWidth`, which also
  holds for a desktop page shown in overview) at the start and the end. Text zoom (`pageZoom`) plays no part. The
  one-finger swipe that was waiting to claim a drag is dropped when a second finger lands (`PageGestures`).
- **The document.** `PageDocument` counts a new address, a same-document navigation, a load starting (a same-URL
  reload) and a new WebView (a discard or a renderer crash). A summary or a pinch from an older document is dropped.
- **What it reads and who writes it.** `Page.readableContent()`, the Reader's extraction on the live page, then
  `PageSummaryDigest` in `com.ardia.research` (`PageSummaryDigestTest`). `PageSummaryWriting` (`PageSummaryWritingTest`)
  picks the writer from the saved choice (`PageSummaryChoice`, `ardia-page-summary` preferences): On This Phone (the
  default) is Gemini Nano through `OnDeviceWriter`, halved once on failure; it never fails over to ChatGPT. ChatGPT
  sends the extracted text with `PageSummaryDigest`'s prompt through Browse for Me's `ChatGPTAccount`
  (`BrowseForMeHost.account`, the same connection, model and Thinking choice), straight to OpenAI. If it fails or
  answers nothing, Gemini Nano writes the summary and the note gives the reason; if the account isn't connected, that
  run stays on the phone with a reconnect note and the saved choice is kept. A disconnect while ChatGPT writes
  rewrites the summary on the phone. Incognito pages stay on this phone by default and only send extracted text to
  OpenAI if the user explicitly taps Summarize with ChatGPT on the summary card while connected.
- **No key lines.** Android never quotes the page. When no writer succeeds the card says so plainly and the outcome
  is `failed` (`PageSummaryWriting.Unwritten`): the reason from `OnDeviceWriter.Availability` (such as "Google lets
  apps use Gemini Nano only on newer phones, such as the Pixel 9 and Galaxy S25."), "Gemini Nano is still
  downloading. Try again when it's ready." or "Gemini Nano couldn't summarize this page." (or the AICore reason when the
  write was refused, such as "Gemini Nano is busy right now."), after ChatGPT's reason
  when ChatGPT was chosen.
- **The card.** A Compose card (`PageSummaryCard.kt`) in a `ComposeView` laid out inside `PageView` above the WebView,
  above the bottom bar's `toneInsets`. Touches on the card skip the page's swipes and the pinch watcher. It closes
  with its ×, a swipe down on its header, TalkBack's Close Summary action, a new document, the view being hidden or
  leaving its window, an unbind, and JavaScript's `dismissPageSummaries` on a tab switch, the deck or another surface.
- **Settings.** `components/settings/PageSummaryPage.tsx` (`state/pageSummary`), offered where the module has
  `setPageSummaryProvider`. The Settings row reads Off until the switch is on; the writer choice shows only while it
  is on. Choosing ChatGPT without an account signs in first and saves the choice only after it connects; nothing is
  summarized by the sign-in. On iPhone the switch is a row in Settings › Experimental (`ExpoSettingsRoot.tsx`).
- **Testing.** ChatGPT's endpoints are fixed on Android, so the ChatGPT path is covered by `PageSummaryWritingTest`'s
  injected writers, not a fake server.

## Toasts

Every transient message is one card (`components/toasts/ToastHost.tsx`, state in `state/toasts`), on both phones and in
every look (#4721, from the owner's approved mockup):
- **Shape.** As wide as the bottom bar: its edges sit on the bar's side inset (`chromeLayout.barSideInset` in the
  floating design, `materialBottomBar.edge` in Material You), at a fixed width, so a card never changes width.
- **Surface.** Near-opaque (0.97), with a soft shadow (y 4, blur 18) and a hairline edge, so it reads over any page and
  stands off a light sheet. Glass and Classic use the theme's `toastFill` in Light and Dark (Incognito dark) and no live
  glass; over a page the card takes the bottom bar's shade instead (`notePageBarDark` from `BrowsingScreen`, #4536), so
  a light page in Dark gets a light card; Material You keeps its inverse surface. The plate provides its shade through `SurfaceInkProvider`, so
  `PlateText` and `PlateSymbol` ink follows it and the plate-ink check holds; title and detail read at 4.5:1 and glyphs
  at 3:1 on the drawn fill over a white, black or gray page.
- **Layout.** A 26 point tile (a warning on amber; any other toast's icon on a neutral tile), a title (semibold 15,
  up to three lines unless the card asks for fewer) and a detail line (regular 13 in a lighter ink), and at most one
  filled capsule button (Show, Retry, Update). No download raises a card: downloads live in the address bar (below).
- **Model.** `showToast({ key, title, detail, tile, action })`; the old `showToast(message, icon)` still works and
  becomes a title on an icon tile. A later card with the same `key` updates the one on screen: no exit or entrance, no
  width jump, only the text crossfades (once per stage). The spoken label is the title and detail.
- **Time.** 2.4 s, about 5 s once a card has a button. A finger holds it, a drag or flick down dismisses it.
- **Touch.** The card is one native touch target: a single gesture-handler `Manual` gesture (`toastTouch`) decides tap,
  drag and fling from screen coordinates (`state/toasts/touch.ts`), so a card that enters, settles or updates in place
  under a still finger can't turn a tap into a drag, and no React Native `Pressable` inside the gesture competes for the
  touch. It dims while an actionable card is pressed; screen readers activate it with the named `activate` action. The
  card's views stay mounted across in-place updates (enter and exit run on shared values, not layout animations), the
  layer and its place never flatten into the app root, and a leaving card takes no touches and hides from screen
  readers (F4, 2026-11-28: about 4 in 11 taps on Show or Retry did nothing).
- **Place.** With the keyboard up, at the top. Otherwise one gap above whatever bar shows: the deck bar's measured top,
  the full floating or Material You bar, the collapsed host pill (`notePageBar` from `BrowsingScreen`, placed from the
  pill's geometry because measuring it mid-fold gives a moving box), and one gap above the safe area when a full sheet
  (Settings, Library, Archive, Spaces, iPhone's system sheets, onboarding, voice search) is in front or the bar has
  scrolled away (`state/toasts/placement.ts`).
- **Downloads** (`state/page/pageDownloads.ts`, outcomes in `state/downloads/outcomes.ts`). Nothing pops up for a
  download, on either phone: not when it starts, finishes, fails or is refused, and not when ending Incognito stops
  private downloads (the owner, 2026-11-28, option A of the download mockups: "only the bar, nothing pops up"). The
  address bar's download slot says everything (below), and the Downloads list holds the rest.
- **The download slot** (`components/browsing/DownloadIndicator.tsx`, state in `state/downloads/running.ts` and
  `state/downloads/outcomes.ts`, rules in `state/downloads/runningRules.ts`). One control at the address capsule's
  trailing side, just before the page menu ···: 22 points drawn in the floating bar and in Material You's address
  field, 16 points on the collapsed host pill and Material You's pill, with a touch area of 44 points on iPhone and
  48 dp on Android. It shows one of three things:
  - **Ring.** Once a download has run 0.8 s (a fast one shows no ring), a 2 point ring around a drawn down arrow
    fills with the download's share, or several downloads' combined bytes over their combined size, and spins when
    any size is unknown (a still quarter arc with Reduce Motion). Its track and arrow take the plate's ink
    (`useSurfaceInk().chrome.foreground`; the scheme's `onSurfaceVariant` in Material You) and its arc the theme's
    accent: the space's `spaceAccentInk` for the bar's shade (Incognito's private accent in Incognito) in Glass and
    Classic, the scheme's `primary` in Material You (the owner, 2026-11-28: "keep the colors of the main, as in the
    theming").
    It is a button, "Downloads, 1 in progress, 40%", whose share is spoken in steps of ten so the polite live region
    doesn't speak every percent. A download that fails while others run leaves the ring showing their progress.
  - **Check.** When the last running download finishes and none of that batch failed, the slot shows a circle in
    the accent with a tick, which fades after 1.5 s (`DOWNLOAD_CHECK_MS`), and the control goes. It grows from 0.7 to full size
    in 150 ms with an ease-out and no overshoot; with Reduce Motion it only fades in. Spoken "Download finished".
  - **Warning.** A failed or refused download leaves an amber rounded square with "!" once nothing runs. It stays
    until it is tapped or Downloads opens any other way (the deck menu, a launch sheet, the Library's switcher),
    the failed file is retried or removed from the list, or, for an Incognito failure, the private session ends
    (the last private tab closes). Spoken "1 download failed" or "2 downloads failed".
  The check and the warning differ by shape as well as colour. The check is the accent's fill (`spaceAccent` with
  `onSpaceAccent`, or `primary` with `onPrimary`); a fill too faint for the bar gives way to the accent's ink and the
  tick to white or near-black, whichever reads (`downloadAccent` in `downloadIndicatorTokens.ts`). The warning stays
  amber, so a failure never reads as success: on a light bar a #F5B335 square with a #A86F00 hairline edge and a
  #1C1C1E mark, on a dark bar #FFB224 with the same mark (`downloadOutcomeInk`). `downloadIndicatorTokens.test.ts`
  holds, for every space and Material scheme in light and dark, the arc and the check at 3:1 against the bar and the
  tick at 4.5:1 on its fill, and the warning's mark at 4.5:1 and its square at 3:1. The slot fades in and out in 150 ms. Finishing and failing are each
  announced once: `announceForAccessibility` on iPhone, the control's polite live region on Android. Tapping the slot
  in any state opens Downloads alone. It shows for private downloads too, since it never leaves the phone.
- **Download notifications (Android).** Ardia posts its own download notifications on a "Downloads" channel of low
  importance, so none of them makes a sound or peeks over the screen, in the app or outside it
  (`DownloadNotices.kt` decides what each shows, `DownloadNotifications.kt` posts them, from `PhonePages`):
  - running: one ongoing notification per download with the file name, the site (none for blob and data links or a
    private download, "Downloading…" then), a bar that fills or spins when the size is unknown, and Cancel, which
    cancels as the Downloads row does (no failure follows). Two or more running share a group with a "2 downloads"
    summary;
  - finished: replaced in place by "Download complete" with the file name and size; a tap opens the file (an `.apk` goes to the installer, asking for the install permission when needed) through a
    transparent `DownloadOpenActivity`, and the notification clears itself;
  - failed: "Couldn’t download <file>" with the reason the Downloads list gives (`FAILURE_WHY`, checked word for
    word against `DOWNLOAD_FAILURE_WHY` by `downloadText.test.ts`) and Retry where the list offers it; Retry runs the
    list's own retry (`downloads.retryRequested` → `retryDownload`), once, so the file keeps its name and the bar's
    warning clears;
  - cancelled: removed;
  - Incognito: the lock screen shows only "Incognito download" (`VISIBILITY_PRIVATE` with a public version), the site is
    never shown, and every notification of a private download goes when its private session ends.
  Permission: Android 13's notification permission is asked once per install, in context: the first time a download
  is still running 8 s after it started with Ardia in front (`notificationAsk.ts`), never as a download starts, so a
  quick download never asks; denied or turned off, downloads work exactly as before with no notifications.
- **Download notifications (iPhone).** iPhone has no progress bar in a notification, so a running download is a Live
  Activity and its outcome a notification (`DownloadNotifications.swift` from `PhonePages`, the wording and attributes in
  ArdiaBrowser's `DownloadNotices.swift`, the views in the widget extension's `DownloadActivityWidget.swift`):
  - running: a Live Activity per download on the Lock Screen and in the Dynamic Island (a download glyph and a ring),
    with the file name, the site (none for blob and data links), a bar and "3.1 MB of 7.4 MB" (the size alone when it's
    unknown), updated at most once a second, on each percent and at least every 10 s, and Cancel, a
    `LiveActivityIntent` that runs in the app and cancels as the Downloads row does. Tapping it opens Ardia. Each update
    marks it stale 30 s ahead, so if iOS ever stops Ardia it says "Open Ardia to see its progress" instead of a frozen
    bar. A background task keeps Ardia running while downloads do, taken again when Ardia comes back;
  - finished: the Live Activity ends and a quiet notification ("Download complete", the file name and size) takes its
    place. The file is tagged with its download id and its own inode (an extended attribute) and the notification
    carries only that id, so a tap opens that very file in Ardia's Quick Look preview, at its place in Downloads, and
    opens Downloads instead when it was deleted, replaced or is only a copy (a copy keeps the tag but not the inode). The tap goes through the same queue as Ardia's other links (`downloadFile` → `previewFile` →
    `openNotified`), so one that launches Ardia waits until the app is ready and closes the search panel it opens with;
  - failed: "Couldn’t download <file>" with the Downloads list's reason (checked word for word by
    `downloadText.test.ts`) and Retry where the list offers it. Retry opens Ardia and runs the list's own retry
    (`downloads.retryRequested`), which clears the failure only once the page has taken the download again; when it
    can't (the tab or its page is gone), Downloads opens instead. The retry is kept in memory, as on Android, so failed
    notifications with Retry are removed when Ardia launches again;
  - cancelled: the Live Activity ends at once and nothing is posted;
  - Incognito: no file name, site or size leaves the app. The Live Activity says only "Incognito download" with a bar
    ("Downloading…" when the size is unknown) and ends with the download or the private session. A private download
    posts no notification: iOS has no redacted version of a notification for the Lock Screen, as Android's public
    version is, so its outcome stays inside Ardia (the address bar and Downloads).
  Notifications are quiet (`.passive`, and only listed while Ardia is open). The permission is asked once, the first
  time a download is still running 8 s after it started with Ardia in front, as on Android. Live Activities need no permission and can be turned off in Settings › Ardia.
  With notifications off (or still being asked about), a finished or failed Live Activity stays on the Lock Screen with
  its outcome and the file name instead of ending at once, until the next download starts; with both off, downloads
  and the in-app controls work as before. Live Activities left over from a launch that ended are ended at the next
  launch. The system's `BGContinuedProcessingTask`, which would keep a download going in the background with its own
  progress and Cancel, isn't used: it can't run in the Simulator, so nothing here could prove it.
- **Downloads alone.** Opened from the download slot (ring, check or warning), the Library shows only Downloads
  (`openLibrary("downloads", { alone: true })`): titled Downloads, with no History / Bookmarks / Downloads switcher
  (the drawn `LibrarySwitcher` on iPhone and Android, Material You's tabs) and no way to switch from there (the
  owner: "why we show all of this thing … only download"). The deck menu's History, Bookmarks and Downloads keep the
  switcher. All three lists (`LibraryView`, `MaterialLibrary`, iPhone's `ExpoLibrary`) show the same groups:
  - **In progress** first: the file name, "44% · 1.2 MB of 2.7 MB" (or "Waiting", "Downloading…", "512 KB so far"),
    a thin bar, and a cancel button (×, "Cancel <file>") that calls `downloads.cancel`; a cancelled download leaves
    nothing behind. The list starts from `downloads.active()` and follows `downloads.progress`.
  - **Failed** next (headed only beside another group): the bar's amber "!" tile, the file name, its reason as the
    detail line (`DOWNLOAD_FAILURE_WHY`, e.g. "The site didn’t send the file.") and one action, Retry, where
    retrying can help (network, server, storage; a web link; never Incognito; its tab still open). Retry asks the page
    to download the same link again under the file's own name (`pages.download(pageId, url, fileName)`, the press
    menu's Download Linked File path); the retried download keeps that name. The row is spoken "Couldn’t download
    <file>, <reason>"; Remove (swipe, long press or context menu, and a screen-reader action) drops it. Failed
    entries are not files, so they live in JS (`state/downloads/outcomes.ts`): the latest 20 for the app session,
    newest first; Incognito ones go when the private session ends. A failure that lands while Downloads is open
    counts as seen and raises no warning.
  - **Downloaded** last: the finished files, opened with a tap as before, reloaded when a download lands.
- **Library cards and switcher** (owner, 2026-12-12). Every group is an inset rounded card with dividers between its
  rows and the page's own background around it, never an edge-to-edge band: one card per History day, per Bookmarks
  folder group (search matches and a folder's page are one card), and per Downloads group. On iPhone `ExpoLibrary`
  is an `insetGrouped` List with one `Section` per group, its header the group's title; on Android `LibraryView`
  wraps each row in a `CardCell` (16 pt in from the sides, the settings group radius on the first and last rows, a
  hairline divider from the title's edge). Material You keeps its own lists and tabs.
  The History / Bookmarks / Downloads switcher is `LibrarySwitcher` on both phones (in the iPhone's toolbar through
  `RNHostView`, under Android's top row): the selected segment shows its icon and name, the others only their icon,
  and lifting a finger selects the tab under it. The slots stay still until release so a drag can cross all three tabs.
  Every segment keeps a 44 pt touch target and is a screen-reader tab with the section's name and selected state.
  The name shows only when the switcher still fits its width (`librarySwitcherShowsName`): in the iPhone toolbar that
  is the screen less the edges, ··· and Done (`libraryToolbarSwitcherBudget`), so the menu and Done never crowd on a
  narrow phone; the name's text scale stops at 1.3, and past the fit the selected segment shows its icon alone.

## Capture more on Android

The browser adds no capture button (#4706). A system screenshot taken while a web page shows offers **Capture more**
on Android 12 and later, as in Chrome: the page view answers the system's scroll capture
(`View.setScrollCaptureCallback`), so the system scrolls the page and stitches it itself. This is the counterpart of
the iPhone's Full Page tab below.

- **Where.** `packages/phone/android/.../PageScrollCapture.kt` is the `ScrollCaptureCallback`; `PageView` installs it
  on API 31+ and marks itself `SCROLL_CAPTURE_HINT_INCLUDE | SCROLL_CAPTURE_HINT_EXCLUDE_DESCENDANTS`, so the system
  picks the page view over any React Native scroll view and never asks the WebView's own scroll capture (Android
  12L+), which is shut out. The pure math is `ScrollCapturePlan.kt`, the page scripts `PageScrollScripts.kt`; the
  session reaches the page only through `CapturePage` (`WebViewCapturePage.kt` for the WebView) and the surface only
  through `TileSurface`, so `PageScrollCaptureTest` drives the real session against a scripted page and surface. The
  session's suspend steps (start, draw one tile into a surface, end) are the unit a later module function or plugin
  would call for an in-app capture; nothing else calls them today.
- **When there is no Capture more.** The search answers an empty rect, which drops the page from the system's
  choice, unless `PageView.capturableWebView` finds a bound, non-private page on an http(s) address, no page summary
  over it, fully opaque, unscaled (not mid deck pull), filling at least half the window and frontmost at its centre by
  React Native's own touch hit test (`PageFront`), and the read-only `ZOOMED` probe says the page isn't pinch-zoomed
  within 400 ms. Private tabs matter here: on Android 13+ a private tab only turns off the recents picture
  (`setRecentsScreenshotEnabled(false)`), not `FLAG_SECURE`, so a system screenshot of a private page is allowed; before
  this change WebView's own callback also offered and captured Capture more there (measured below). Now a private tab
  gets the plain screenshot only. On Android 12 a private tab sets `FLAG_SECURE`, which blocks the screenshot itself.
- **A session.** Start marks the document with a token under a per-session `Symbol.for` key (`MARK`, which also
  refuses a pinch-zoomed page) and turns the WebView's scroll bar off. Each tile the system asks for is a rectangle
  relative to the scroll bounds at the starting position (Android 15's SystemUI asks for half a screen at a time, down
  from the screen you took and then up). A tile inside the screen you took is drawn without scrolling; any other is
  scrolled so its top is at the viewport's top (`SCROLL`, clamped to the page by `ScrollCapturePlan.scrollFor`). When
  the scroll moved or fixed elements changed, a visual state callback and a frame pass first. Then only the rows the
  tile needs, those both in the page and on screen at the scroll the view reports (`ScrollCapturePlan.tile`), are
  drawn from the WebView, recorded into a `RenderNode` and rendered into the session's surface by a `HardwareRenderer`
  that waits until the frame is presented (`setWaitForPresent`, as the framework's own scroll capture does).
  `syncAndDraw`'s result is checked as the framework checks it: a lost surface, a stopped context or a dropped frame
  is presented once more, and a second failure answers an empty rect and ends the session
  (`ScrollCapturePlan.presented`). Right before every present, a fresh tile or a repeat, the session checks again that
  the host still offers the same page (not private, no summary, visible, frontmost) and that the document still holds
  the session's token (`OWNS`), and checks the host once more after `OWNS` returns, since the page can be withdrawn
  while that script runs; if either fails, after any wait, the tile answers empty and the session ends at once,
  restoring the page. Only then is the tile reported. SystemUI asks for most tiles twice in a row; a repeat of the
  area just drawn presents the same rows again without touching the page. Android 15's SystemUI gives the whole
  capture about 6 s: past that its screenshot UI dismisses, cancels the pending tile and shows no editor. Two earlier
  drafts missed it on the Pixel 9 emulator: `lockHardwareCanvas` and then a frame-commit callback both reported tiles
  before their buffer reached SystemUI, which asked for each tile again, and a full-screen draw with 80 ms of settling
  per tile took 6.9 s; a tile above the page's top or below its end comes back empty, which tells the system it
  reached that edge. The page's height comes only from the WebView (`contentHeight` times its scale). Fixed and sticky
  elements show once, as in Chrome: the tiles of the screen you took are drawn as it was; before any other tile
  `HIDE_FIXED` sets every `position: fixed` and `sticky` element to opacity 0, in the document and in every open
  shadow root inside it, one attached to `<body>` itself included (closed ones stay out of reach) (sticky ones keep their place, so nothing moves), and a later
  request inside the screen you took shows them again. End restores the styles, the scroll position and the scroll bar
  in one script (`SHOW_FIXED` with the start position) and removes the token (`DROP`). All scripts check the token in
  the same script as their action and keep the changed elements and their original `style` attributes in a list under
  the token, never in a DOM attribute (`lib/pageScrollScripts.test.ts` runs the shipped scripts in jsdom). A reload or
  redirect drops the token, so the session ends as failed and the new document's scroll is left alone; an in-page
  address change keeps it.
- **Cancel and threading.** Every callback runs on the main thread and returns at once; the waits are coroutines, and
  the one blocking step is the present wait for each tile's single frame. One mutex orders start, tiles and end, so a
  cancelled tile (its `CancellationSignal` cancels the coroutine) never overlaps the next one or the cleanup. A start
  the system cancels after marking cleans up at once, since no end will follow; end always restores, with
  `NonCancellable`, before it tells the system the window is ready. Every argument the system passes is taken as
  nullable: Android's `ScrollCaptureConnection` reads its signal and session fields when the posted request runs, and
  on the Pixel 9 emulator a tile request arrived with a null one, which crashed the app through Kotlin's non-null
  parameter check until the overrides took nulls (`PageScrollCaptureTest`). A request without its session or area
  answers an empty rect; one without its signal just can't be cancelled. The same race can also throw inside the
  framework's own request handling (`ScrollCaptureConnection` cancels the previous request's signal while the UI
  thread clears it): on the Pixel 9 emulator SystemUI got that NullPointerException back from a tile request, gave up
  and never called end, which left the page scrolled with its fixed elements faded. So the session never depends on
  end alone: 3 s after the last start or tile with no new request (`IDLE_LIMIT_MILLIS`; SystemUI asks for tiles back
  to back and ends right after the last one), it ends itself, counted as cancelled, and restores the page
  (`PageScrollCaptureTest`).
- **Measured on the Pixel 9 emulator (Android 15, WebView 124), before this change** (PR build `fullpage-11974bb`,
  `/tmp/ardia-shot-plan/evidence/android-v2/`): Capture more was already offered on an Ardia page, through WebView's
  own callback. The floating bar was never in it (the WebView draws only itself), and the scroll came back. But
  WebView's capture left out every `position: sticky` and `fixed` element, even from the screen you took (a test
  page's sticky header and fixed badge were missing everywhere), drew the WebView's scroll bar thumb into every tile,
  so it repeated down the picture, and captured private tabs. Chrome 124 on the same page showed the header and the
  badge once, in the start tile, and no scroll bar; this callback does the same. After this change, on the same
  emulator: saving a selection over 8,192 px tall gives a fully transparent PNG. SystemUI's own export fails there
  (HWUI logs "Unable to generate GPU buffer in a format compatible with the provided bitmap" in SystemUI's process
  while the editor shows every tile); Chrome's capture of the same page stops at 6,894 px and saves fine, so it never
  reaches the size, and 6,052 px from Ardia saves fine too. Wikipedia's Related Articles box stays blank in Ardia's
  capture, in Chrome's capture and on Chrome's live page on this emulator: the box never loads there, so the band
  matches Chrome.
- **MIUI.** Xiaomi's screenshot tool doesn't use the scroll capture API, so this callback never runs there. Its
  Scroll runs `LongScreenshotUtils` inside the app's own process (`findMainScrollView: scrollView:WebView` in the log),
  scrolls the WebView itself and stitches the screens. On 2026-11-28 on the POCO F4 (MIUI, Android 14) it captured the
  whole English Wikipedia Lisbon article, 1080 × 14834, both with this build and with the PR build before it, so the
  earlier "stops after one screen" (`miui-scroll-fails-ardia-and-chrome.mp4`, Scroll greyed out in Chrome) did not
  come back and was not caused by either build; it is MIUI's own and unexplained. Its picture has MIUI's seams (a
  jump after the photo gallery, an overlap near Etymology) and the host pill in its last screen, and MIUI offers
  Scroll in a private tab too, since it doesn't ask the app; on Android 13+ the private tab doesn't block screenshots.
  Nothing public lets an app change what MIUI's Scroll does, so there is no workaround in the app.
- **Telemetry.** `pages.scrollCapture` on the page engine's event channel with `outcome` `started`, `complete`,
  `cancelled` or `failed`; `platform/fullPageCapture.ts` counts it through `scrollCaptureCount` as
  `scroll_capture_started`, `scroll_capture_ended_complete`, `scroll_capture_ended_cancelled` and
  `scroll_capture_failed` (below). A lab build logs `PAGELAB scroll capture offered WxH` or `refused: <reason>` for each
  search, `started at <scroll>`, one `tile a..b: drew c..d from scroll s` line per tile and `ended <outcome> after <n>
  tile(s) in … ms; restored the styles and the scroll to <scroll>`.

## Full Page screenshots on iPhone

A system screenshot taken while a web page shows offers a **Full Page** tab in iOS's screenshot editor, as in Safari:
the whole page as a PDF, opened at the part that was on screen (#4706).
- **Where.** `packages/phone/ios/FullPageScreenshots.swift`. `PageViewModule`'s `OnCreate` calls
  `FullPageScreenshots.shared.install()`, which becomes the `screenshotService.delegate` of every window scene, now
  and as scenes connect or come to the foreground, so `apps/phone/ios` is untouched. The answer is
  `WKWebView.pdf(configuration:)` of the page, page index 0 and the visible part of the scroll view in the PDF's
  coordinates (bottom-left origin, scaled from the scroll view's content size to the PDF's media box).
- **When there is no Full Page.** The page is found by hit-testing the middle of the key window: if no `PageView` is
  there (the deck, the start page, search, Settings or a Library sheet drawn over it), a view controller is presented
  over the root (Settings on Expo UI, share and print sheets), the page is private, isn't http(s), has a page summary
  over it, is hidden, scaled (the deck's pull) or fills under half the window, the delegate answers nil and the editor
  shows only Screen. Private tabs get no Full Page, as they get no Handoff and no counts; iOS gives an app no way to
  block the screenshot itself, so the Screen tab still shows a private page.
- **Telemetry.** Each PDF given to iOS sends `pages.fullPagePdf` on the page engine's event channel;
  `platform/fullPageCapture.ts` counts it as `full_page_pdf_provided`.
- **Lab probe.** In a lab build the module listens for the Darwin notification
  `com.ardia.browser.ios.lab.fullPage` and then calls the scene's screenshot service delegate exactly as iOS does,
  writes a PDF it gets to `Library/Caches/FullPageProbe/probe-<n>.pdf` in the app's container and logs
  `PAGELAB fullpage probe <n>: delegate installed yes, answered … bytes, … pages of WxH, page 0 rect x,y WxH, written to …`,
  or `answered nil` after a `PAGELAB fullpage none: <reason>` line. Trigger it with
  `xcrun simctl --set ~/.simlock/devices/ios spawn <udid> notifyutil -p com.ardia.browser.ios.lab.fullPage`. The suffixes
  `.navigate`, `.scroll`, `.sheet` and `.grow` on that name load another page, scroll 600 pt, present a sheet, or add
  3000 pt of content height and scroll past the PDF's end while the PDF renders; the delegate measures the rect after
  the PDF returns, clamps it to the PDF page, and answers nil when the page navigated, changed tab, relaid out or got
  covered meanwhile (`PAGELAB fullpage none: while the PDF rendered, …`) or when under a quarter of the part on screen
  is in the PDF (`the part on screen is not in the PDF`). When iOS
  itself asks, the app logs `PAGELAB fullpage asked for a PDF`. Checked on the iPhone 18 Pro simulator: a scrolled
  Wikipedia article answered a one-page PDF and the rect of the part on screen; an Incognito tab, the deck and the
  Settings sheet answered nil. The simulator can't open the screenshot editor through `agent-device` (no hardware
  buttons, no AssistiveTouch), so the Full Page tab itself is seen only on a real iPhone.

## App Icon

Settings › Appearance › App Icon offers the Mac's fourteen icons (#5723) under the Mac's ids, so `setting_app_icon`
reads the same on every platform: a Glass | Paint switch, and under it that style's seven (Default, Midnight,
Daylight, Plum, Ocean, Mono, Noir; the painted ones keep `<id>-flat` ids for backwards compatibility). The row and the page appear only where the
native side offers more than the default.

- **One list, checked.** The Mac's `VARIANTS` (`crates/ardia-app/src/app_icon_choice/mod.rs`) is the source, and
  `apps/phone/scripts/appIconSet.test.mjs` fails when the phone's catalog, the iPhone's alternates and build setting,
  Android's aliases and adaptive icons, or the Settings pictures list anything else.
- **The Mac and phone choices share palettes**: `python3 assets/brand/ardia/phone_app_icons.py` renders the seven
  Liquid Glass choices while leaving the seven committed classic Painted (`*-flat`) assets intact, and prints
  how closely each icon matches (`assets/brand/ardia/README.md`).
- **The Default icon follows the theme, like the Mac's Dock icon.** With Tint with Theme on (`appIconTintWithTheme`,
  on by default), Default shows one of sixteen hidden `tinted-<color>[-dark]` alternates: one per colored preset, in
  light and dark, picked by Ardia's own light or dark look. A custom theme takes its nearest preset hue; Neutral keeps
  the plain icon. The pictures come from the Mac's `WinterIconPalette` through
  `cargo run -p ardia-theme --example phone_tinted_app_icons`. Phones can't redraw an icon, and iPhone confirms every
  switch with an alert, so a plain Default (as after an update) switches only once the person changes their color,
  light or dark choice or the switch; a tinted icon then follows every change, including Match My Mac and the
  system's light or dark. `tintFollowUp` in `src/lib/appIcons.ts` holds the rule.
- **The system holds the icon in use.** `ArdiaPhoneAppIcon` (`choices`, `current`, `choose`) reads it from the
  system; the app stores only Android's wanted id. Settings moves the ring on the press and puts it back, with the
  "Couldn’t Change the App Icon" toast, when `choose` is refused.
- **iPhone.** Alternate app icons (`setAlternateIconName`): thirteen chosen and sixteen tinted `AppIcon-<id>.appiconset` in
  `apps/phone/ios/App/Assets.xcassets`, named in the app target's `ASSETCATALOG_COMPILER_ALTERNATE_APPICON_NAMES`;
  the primary stays the Icon Composer `AppIcon.icon`. An alternate is one picture, so unlike the default it doesn't
  follow the Home Screen's dark and tinted looks.
- **Android.** One launcher `activity-alias` per icon ("System entry points on Android"), each an adaptive icon: a
  gradient plate, the hills and sun as a 432 px WebP, and the shared `@drawable/ic_launcher_monochrome` themed-icon
  layer. Default also keeps a vector fallback.
  - **The switch waits until the app is left.** Android removes every task whose launch intent names a component
    that gets disabled (`RecentTasks.cleanupDisabledPackageTasksLocked`), `DONT_KILL_APP` or not, and a task opened
    from the launcher names the alias: switching on the tap closed Ardia on the POCO F4. So `choose` saves the id
    (`ardia-app-icon` preferences), `current` answers it, and `BrowserActivity.onStop` applies it off the main
    thread while the app is still away. Ardia is then missing from Recents until it is next opened; the page's
    footer says the icon changes when you leave. Coming back in the moment between the last check and the switch
    would still close the app; nothing the app can call closes that gap. Telemetry reads `inUse`, the enabled
    alias, never the wanted id.
  - **A refused switch** has no screen for a toast, so it counts `app_icon_changes_failed` (`PendingCounts`), once
    per choice, and is tried again each time the app is left.
  - **It repairs itself** (`AppIconChoices.repair`). Before Android 13 enabling and disabling are two writes, so a
    switch cut short leaves two launcher entries, and the next leave turns off all but the chosen one. An app with
    no enabled alias gets the default back as soon as `BrowserActivity` opens another way (a link, a widget, a
    tile). Don't remove a shipped alias without a release that moves its users first.
  - **Recents** takes its icon from the activity, not the alias, so `BrowserActivity` sets a task description with
    the chosen icon when it opens and after a switch. POCO Launcher's Recents ignores it.
  - POCO Launcher kept the icon in its place across the update and across changes; another launcher may drop it
    from the home screen, and the footer says so.

## Telemetry

Close All Undo restores regular mode before showing the deck, dismisses search and its cancel-mode marker,
and closes the archive or Spaces sheet. Move to Space Undo preserves the current Space and Incognito mode;
it restores the old front card only on the regular side while that card belongs to the current Space.
Successful Undo actions add `close_all_undone` or `move_to_space_undone` to the existing daily usage counts.
They count actions, not tabs, and never include tab IDs, URLs, titles, or Space names. They are skipped if
Incognito was active when Undo was tapped, in demo sessions, or while usage sharing is off. These counts
answer whether people use each Undo action, so their usefulness can be checked after shipping.

Android page swipe arbitration counts `page_swipes_system_back_yielded` when a sideways drag first crosses
slop in a system back strip with Swipe to Navigate set to Edges or Anywhere. It reports at most once per
drag through the existing `PageView.onPageEvent` channel, without coordinates, direction, page IDs or URLs.
Private pages emit no event. `PageSurface` also excludes private tabs, and `countUsage` skips demo sessions
before the usage-sharing gate counts anything. The existing daily counter caps it at 1,000,000 and sends it
only on Android with the next daily `usage_counts`. No native pending count or new bridge is needed.
Watch whether these yields occur on gesture-navigation phones after #8117; they count observed drags that
start in a strip. The count is taken before Ardia checks history or whether the page can scroll that way,
so it includes drags Ardia couldn't have navigated or the page would have kept, and it is not a count of
swipes the strip took from Ardia. It doesn't show that Android completed a back gesture either, and
Android can consume the touch before the page sees it, so this is not a count of every system back gesture.

The Edges default adds no settings telemetry. Watch the existing opt-in `page_swipes_system_back_yielded`
count on Android and `page_swipes_overlapped` count on iOS for gesture conflicts after the change. Neither
requires collecting a user's swipe preference, and these counts cannot break down usage by swipe mode.

Off until the user chooses, in Settings (Share anonymous usage stats, with What's Sent) or on onboarding's last step. The consent model is the Mac's: nothing is sent, queued or counted while sharing is off, turning it off drops the queue, the day's counts and any request in flight at once, and an install ID is made only the first time sharing is turned on. Unlike the Mac, the phone sends no `daily_active` ping while sharing is off.

The gate is one file, `apps/phone/src/lib/telemetryGate.ts` (`createGate`): every capture, count and send goes through `isSharing()` there, and `state/telemetry/telemetry.ts` makes the app's one instance on the preferences table (`telemetry.sharing`, `telemetry.installId`, `telemetry.daily`, none of which the old iPhone app's import can set). The schema is `lib/telemetrySchema.ts`: every field is a fixed value, an enum, a bounded count or duration, or a version or UUID pattern, and a record that fails it is never queued. The OTLP encoding is shared with the Mac through `packages/core/src/telemetryWire.ts`.

On Android, `accessibility_longpress_actions` counts each enabled, synthesized `GesturePressable` long-press accessibility action before its handler runs. Caller-owned actions, ordinary touch holds and iOS do not increment it. The app registers the counter through `onGestureAccessibilityLongPress`, following the menu counter pattern so the low-level control does not import app state. It uses the same consent gate, skips demo sessions and private browsing, and sends no control labels, coordinates or page details. Settings > What's Sent lists it only on Android.

Android onboarding's shared actions and Material controls (#7941) only change presentation. They keep the existing progression, blocking preferences and consent handlers. Telemetry: no new event, count or timing is added because this layout refactor introduces no new measurable behavior. The last step still calls `setUsageSharing(on, "onboarding")`, which emits the existing consent-gated `sharing_turned_on` event with `source: "onboarding"`; What's Sent already describes that field. `telemetryGate.test.ts` covers sharing off and revocation, and `telemetryCopy.test.ts` checks that What's Sent describes every sendable event and field.

Android onboarding always has a safe-area-bounded scroll viewport. Pages and illustrations grow from their content height instead of a zero flex basis, so longer steps and larger text can scroll without squeezing their controls. Each Compose host reserves its controls' minimum height immediately and mirrors `onLayoutContent` into a React Native minimum height: a nested host must contribute its measured height to its Yoga ancestors before the sharing footnote and primary action are positioned. Typechecks and state tests do not exercise this native measurement bridge; verify the final sharing switch, footnote, and full Start Browsing button on Android, including smaller heights and larger text, in both designs.

Events (service `ardia-phone`, `$lib` `ardia-phone-telemetry`, tags `app: phone` and `platform: android|ios` on every one):

| Event | Fields | When |
| --- | --- | --- |
| `sharing_turned_on` | `source` (settings, onboarding) | turning sharing on |
| `app_launched` | `legacy_import` (imported, started_fresh, none), `legacy_import_failures` (failed tries before the app opened), `look_mode` (full, no_blur, no_motion, neither: the look this launch shows, after the look's budget and the system's Reduce Motion and Reduce Transparency), `interface_style` (glass, classic), `mac_interface_style` (glass, classic, none: the synced Mac's style, none without sync; #4986) and `color_scheme` (match_mac, system, light, dark): the redesign's Appearance choices, and `material_colors` (wallpaper, profile, fallback, not_material): where Android's Material design took its colours, from the wallpaper, from a picked profile colour, or from Ardia's own palette on phones that give none; not_material on iPhone and in the original design, `material_inks_fixed` (with `material_colors` wallpaper: how many text roles of the wallpaper palette, light and dark together, failed 4.5:1 against their fill and were pushed toward black or white; 0 otherwise), and `color_choice` (match_mac, preset, custom): the colour row's choice, and `glass_render` (lens, frost, solid, classic, native, none): the best glass this phone can draw this launch, not what each surface drew (a surface can still draw less: on Android 12, which reports `frost`, the page bar keeps the solid page mode, and `glass_unsourced` counts glass left with nothing to blur): the Liquid Glass lens and rim (Android 13+, any iPhone with Metal), plain frost (Android 12 or `ArdiaFlatGlass`) or without blur (below Android 12, over the look budget or with the look off), and otherwise Classic (Classic or Reduce Transparency), Apple's own glass (`native`, iPhone builds before #3950), or none in Material You, and `page_border` (flag) and `page_corner_radius` (0 to 24): the saved Settings › Appearance › Page values (set on a full-screen iPad), sent on every layout, the defaults true and 16 when nothing was saved, `glass_clarity` ("0" to "1" in tenths): the saved Settings › Appearance › Glass Clarity, "0.5" when nothing was saved, and `auto_pip`, `background_play`, `mini_player`, `mini_player_every_space` (flags) and `media_skip_seconds` (10, 15, 30): the Settings › Picture in Picture values, the defaults true, true, true, false and 15 when nothing was saved, sent only where the engine reports media (both phones since #5790, `auto_pip` on Android since #5791; the schema marks them `onlyWhereOffered`), `setting_app_icon` (the app icon in use, the Mac's fourteen ids; only where the phone offers a choice), `passwords_mirrored_bucket` (none, up to 10, up to 100, up to 1,000, or more) and `autofill_provider_enabled` (the app-owned filling switch, not a system AutoFill provider), both only while sync is on and password filling is supported | each launch with sharing on |
| `perf_launch` | `launch_ms`, `js_ms` | each launch, once the module gives the process start (`ArdiaPhoneSystem.processStartedAt()`, epoch ms) |
| `perf_backdrop` | `backdrop_ms` | each launch on iPhone, once the native launch backdrop has shown (`system.launchBackdropShownAt()`, epoch ms on the process start's clock) |
| `perf_launch_tray` | `tray_ms` | each launch with Auto-Open Keyboard on, once the launch tray is up (process start on `ArdiaPhoneSystem.processStartedAt()`'s clock) |
| `perf_launch_page` | `page_ms`, `page_cover` | once per process, at the first page cover to hide within 15 s of process start: a launch onto a page (process start on `ArdiaPhoneSystem.processStartedAt()`'s clock; `page_cover` is `drawn` when the page drew, `cap` when its loading card gave up waiting); not in demo sessions |
| `perf_search_open` | `open_ms` | the first search panel each launch, from the press to the panel presented (iPhone's staged panel); never in Incognito |
| `perf_search_suggest` | `local_ms`, `remote_ms` | the first typed search each launch whose engine answered, from its first letter to the local rows and to the engine's rows; never in Incognito |
| `usage_counts` | `tabs_opened`, `searches`, `pins_to_mac`, `tabs_sent`, `page_processes_gone` (a page's WebKit content process or Android renderer ended), `page_processes_recovered` (of those, a page loaded again cleanly afterwards, whether it reloaded by itself or the person pressed Reload, Back or Forward) and `page_process_recoveries_failed` (one whose process ended again during that reload or within 60 s of it, so This Webpage Stopped Working showed instead of another automatic reload), `links_given_up` (a link whose handling passed its 8 s deadline), `pages_reloaded_online` (a failed page reloaded when the phone came back online), `pull_refresh_timeouts` (Android: a pull to refresh that waited the full 8 s fallback timeout without observing a load completion; never for private tabs), `pull_refresh_start_timeouts` (iPhone: a pull to refresh that ended after its 2 s start grace because no reload started; counted natively, never for private tabs), `page_element_fullscreen_entered` (iPhone: a page entering WebKit element fullscreen; counted natively once per entry, never for private tabs), `failure_screens_unstuck` (a failure screen taken down because the page had moved to another address and stopped loading, with no load ever reported for it), `find_opened_system` and `find_opened_bar` (Find on Page opened in WebKit's own panel, or in the app's find bar), `spaces_swiped` (a swipe in Spaces or on the start page that changed the profile), `tray_hidden_rows_opened` (a tray row opened while it peeked or sat under the keyboard), `searches_forgotten` (a past search deleted from the search suggestions with a row's long-press Delete, after its confirmation), `deck_pictures_at_press` (a Tabs tap or bar swipe that had to copy the page at the press), `deck_opens_while_landing`, `tab_writes_stalled`, `page_covers_capped`, `search_opens_cold` (a card tapped while the deck was still landing), `deck_pictures_late` (a deck that took over while the leaving tab's card had a picture that hadn't painted; a tab with no picture isn't counted, and nothing waits for it), `search_tabs_opened` (the deck's Search Tabs field focused, in the redesign), `spaces_picked` (a space picked from the deck's switcher menu, or by a VoiceOver adjustment of the start page's dots, that changed the profile, in the redesign), `tabs_moved_to_space` (a tab moved to another space with the deck card menu's Move to Space, in the redesign), `pages_printed` (a page printed from the page menu's Print, counted when the print sheet opened, in the redesign; on iPhone, where Print lives in the page's Share sheet as in Safari, counted when a print from that sheet finished), `pages_translated` (a page sent to Google Translate from the page menu's Translate, never from an Incognito tab), `full_page_pdf_provided` (iPhone: the page given to a screenshot's Full Page tab as a PDF), `scroll_capture_started`, `scroll_capture_ended_complete`, `scroll_capture_ended_cancelled` and `scroll_capture_failed` (Android: a system screenshot's Capture more that began scrolling the page, and how that session ended: every requested part drawn, a part cancelled by the system, or the page changed, didn't answer or didn't draw; never for a private tab, which gets no Capture more), `pinned_tabs_refound` (a pinned site's tile or row switched to the tab it had opened after that tab had left the pinned address, where it used to open a second copy), `site_permissions_revoked` (a site's camera, microphone or location access revoked from Site Settings, by swipe or by its dialog, on iPhone's Expo UI Settings), `tray_back_swiped` (a search tray closed with Android's predictive back swipe), `card_opens_waited` (a card opened from the deck whose page didn't lay out within 250 ms, so the open was held until that cap), `native_menus_opened` (a menu opened as the system's own: a deck card's long press, the deck's ···, the space switchers, the + menus, Reader's Text Appearance, the page menu's Send to Device, the tabs button's recent tabs, on iPhone), `drawn_menus_opened` (a menu or confirmation card the app draws itself opened: every menu and confirmation card on Android, and on iPhone the few that have no system counterpart, such as a page link's long press; neither menu count is taken on the deck's Incognito side, on an Incognito page or for an Incognito card), `drawn_menu_actions_chosen` (a final choice in a drawn menu on Android, not a submenu step or a dismissal; never counted while browsing privately), `library_opened` (History, Bookmarks or Downloads opened, from anywhere; the deck menu's share is in the `deck_menu_*_opened` counts), `deck_grid_shown` (Grid picked for the deck in Settings › Appearance › Tabs, on iPhone), `landscape_shown` (a launch in which the phone was turned to landscape at least once, counted once a launch), `duo_layout_shown` (a launch on a Duo in any pose, or that used the wide or split layout at least once, counted once a launch, on iPhone), `list_sheets_late` (an Archive or History sheet whose rows were drawn more than 400 ms after it was asked for, on iPhone), `settings_opened_cold` (a Settings open on Android outside Material You that had to mount Settings because it wasn't yet waiting mounted off screen, never while browsing privately), `list_pages_added` (Archive or History adding its next 200 rows as you scroll, on iPhone), `search_reveals_late` (a search panel opened whose content had not laid out within 250 ms, so the stage revealed it on its deadline, on iPhone), `address_field_scrolled` (a long address in the search field scrolled sideways with a swipe, on iPhone), `deck_bar_swipes` (the deck opened by swiping up on the browsing bar, the second way in beside the tabs button), `tabs_swiped_closed` and `tabs_swiped_reopened` (a back swipe on a page with no history that closed its tab, and a forward swipe with no forward history that reopened the last closed tab), `page_swipes_overlapped` (a back or forward swipe on a page refused because the last swipe was still settling, on iPhone), `page_swipes_chained` (an accepted back or forward swipe on a page in Anywhere mode that began while the last swipe was still settling or its preview was still visible, cutting the last one short, on iPhone; never for private tabs), `tabs_returned_to_app` (Back on a page with no history in the tab another app's link had just opened, which closed that tab and asked Android to put Ardia in the background, on Android), `page_menu_tapped_away` (the page menu closed by a tap on the page above it, on iPhone), `new_tab_search_opened` (search opened on a new tab in the iPhone's full-height search panel), `new_tab_pins_opened` (a space's pinned site opened from the tiles above the new-tab search panel, or from a pinned folder's menu there; never counted in Incognito), `deck_incognito_switches` (a tap on the deck bar's Incognito switch that went from the normal tabs to the Incognito tabs, on iPhone), `deck_bar_swipes_returned` (a swipe up on the browsing bar let go before its commit point, so the page grew back), `tabs_bar_swiped`, `page_blank_frames_held` (a sideways swipe on the browsing bar that switched tabs), `tab_swipe_hints_shown` (the one-time hint for that swipe shown, on Android), `deck_pulls_hitched` (a swipe up or a tabs tap during whose shrink into the deck two UI-thread frames were more than 50 ms apart), `browse_for_me_opened` (Browse for Me opened from the tray, voice search or a launch argument), `browse_answers_chatgpt`, `browse_answers_on_device`, `browse_answers_need_chatgpt` and `browse_answers_failed` (each time a Browse for Me page settles: an answer by who wrote it, the Continue with ChatGPT prompt on a phone with no model of its own, or a failure; one search can settle more than once), `browse_chatgpt_fallbacks` (a ChatGPT answer that failed, so Apple Intelligence or Gemini Nano wrote it instead, or the page said why), `browse_pages_refused` (a Browse for Me search in which a result, a redirect or a page's request pointed at a private-network, loopback or local address and was refused), `talk_to_me_answers_read`, `talk_to_me_ear_listens`, `talk_to_me_voice_downloads`, `talk_to_me_download_failed`, `talk_to_me_failed` and `talk_to_me_route_failed` (Talk to Me reading a Browse for Me answer aloud once per answer, and of those the ones started by raising the phone to the ear, its voice download finishing or failing, its models or speech failing, and an audio route failing, on iPhone), `page_summaries_pinched` and `page_summaries_from_menu` (a page summary opened by pinching in or from the page menu's Summarize Page), `page_summaries_chatgpt`, `page_summaries_on_device`, `page_summaries_excerpts` and `page_summaries_failed` (a page summary by who wrote it, or a page it couldn't read or summarize; ChatGPT on Android only), `page_summaries_chatgpt_fallbacks` (a ChatGPT summary that failed, so Gemini Nano wrote it instead, on Android), `gemini_nano_downloading`, `gemini_nano_not_offered`, `gemini_nano_needs_update` and `gemini_nano_errors`, `gemini_nano_download_failed` and `gemini_nano_write_failed` (a Browse for Me answer or page summary that couldn't use Gemini Nano, by why: still downloading, not offered to apps on this phone, needing an AICore or system update, busy, out of space or failed to start, its download stopped, or it was available but couldn't write, on Android; the settled events carry it as `geminiNanoMissing`), `paste_and_go_links`, `paste_and_go_texts` and `paste_and_go_unread` (a Paste and Go tap with a link, with text, or that read nothing because the paste prompt was refused or the clipboard emptied; never counted while browsing privately), `search_tile_taps`, `voice_tile_taps` and `incognito_tile_taps` (Ardia opened from its Quick Settings tiles, on Android, counted on the phone and sent with the next day's counts), `start_logo_taps`, `find_closed_bar` (the app's find bar closed, once per find), `material_you_turned_on` and `material_you_turned_off` (the Material You switch in Settings › Appearance flipped, on Android), `bar_matches_page_turned_on` and `bar_matches_page_turned_off` (the Match Bar to Page switch in Settings › Appearance flipped, on both phones), `custom_theme_chosen` (Custom picked in Settings › Appearance when it wasn't the choice) and `theme_edits` (a change saved on the Theme page, one per release of a slider, the pad or the dial, or one per tap), and, with Material You on: `card_close_tapped` (a deck card closed with its ×), `material_back_swiped` (a back swipe out of a Material sheet, dialog or the library), `archive_bar_opened` (Archive opened from the bottom bar), `site_settings_sheet_opened` and `site_settings_sheet_expanded` (the address bar's page menu opened, and pulled to full screen), `search_sheet_expanded` (the search sheet pulled to full screen), `archive_card_reoffers` (the deck's Archive card offered again on a return from the Incognito tabs), `web_videos_floated` and `web_videos_kept_playing` (Ardia left for the background while a web video was in Picture in Picture or full screen, and of those the ones where WebKit still reported a page playing media 5 seconds later, with Ardia still in the background, on iPhone; neither is counted while any Incognito tab is open, since the video's own tab isn't known; on Android since #5791, `web_videos_floated` is each time a web video went into Picture in Picture, never from an Incognito tab); `app_update_checks`, `app_update_offers_shown` and `app_update_offers_opened` (Android release builds checking GitHub for a newer APK, the first time a version puts its dot on the Settings gear, a Download tap in Settings › About, `app_update_handoffs_failed`, a Download nothing on the phone could take, `app_update_installs_started`, `_cancelled`, `_failed` and `_completed`, the install session of a download that matched its checksum and how it ended, and `app_update_checksums_refused`, a download deleted because it didn't); `page_menu_site_settings_opened` (Site Settings opened from the page menu), `site_settings_zoom_changed`, `site_settings_night_shade_changed` and `site_settings_desktop_site_changed` (that site's Page Zoom, Night Shade or Desktop Site changed there), and `deck_menu_history_opened`, `deck_menu_bookmarks_opened` and `deck_menu_downloads_opened` (opened from the tab deck's ⋯ menu, not while the deck shows Incognito tabs); `deck_spaces_button_taps` (the deck's bottom-left Spaces button, not while the deck shows Incognito tabs); `bar_load_washes` (a page load that lasted past the 120 ms reveal delay and showed its progress as the wash in the bottom bar's address capsule, host pill or Material You address field), `downloads_cancelled` (Cancel on a running download in Downloads), `download_indicator_opened` (the address bar's download ring or check tapped), `download_warning_opened` (the warning a failed download leaves in the address bar tapped; never for an Incognito failure), `download_notifications_opened` and `download_notification_cancels` (a finished download opened from its notification, Cancel from a running download's Android notification or iPhone Live Activity, counted natively) and `downloads_retried` (Retry on a failed download in Downloads or in its notification); none of these counts from a private tab, and none says which file or site; `downloads_saved`, `downloads_failed` and `downloads_refused` (a page's download that reached Downloads, one that stopped partway for any reason but the end of a private session, and one refused before it started because of the kind of link, like the `blob:` and `data:` links Android refused before #4512); on both phones, `mini_player_shown` (the mini player appeared, once per playing session of a page), `mini_player_returned`, `mini_player_closed` and `mini_player_controls_used` (a tap on it that went to its tab, its close, and its play, pause, skip, track and Picture in Picture buttons); on both phones (Android since #5790), `media_kept_playing_background` (Ardia left while media played; on iPhone, not floated, counted as private when any Incognito tab is open, as are `web_videos_floated` and `web_videos_kept_playing`, and WebKit still reported a page playing 5 s later with Ardia in the background; on Android, 5 s after leaving the media service was still in the foreground and the sound hold Heard, a page reporting sound with Android listing a player, and never counted while any Incognito tab is live), `media_resumes_refused` (a page refused the play that keeps it going after WebKit's pause on leaving), `media_paused_on_leaving` (Ardia left with Keep playing in the background off, so a playing page was paused; one per page), `media_departure_answers_late` (of those departures, a page that didn't answer its pause within 500 ms, while Ardia was still away; one per page), `media_departures_undone` (a page's pause that provably ran after Ardia was back, so the page played those elements again and reported it; one per page and departure), `media_departure_undo_refused` (the same, when the page refused at least one of those plays); on iPhone, `auto_pip_started` and `auto_pip_refused` (Automatic Picture in Picture asked a video to float on leaving, and whether it was floating 1.5 s later), `pip_returned_to_tab` (Picture in Picture ended inside the app, by its return button or its X, playing or paused, or ended within 1.5 s of Ardia coming to the front, and brought its tab back); on Android since #5791, `auto_pip_started` (a full-screen video floated by itself as Ardia was left), `auto_pip_refused` (Android didn't float one it was offered) and `pip_returned_to_tab` (the window expanded back to its tab), never from an Incognito tab; `page_blanks_recovered` (a page that drew before came back blank, after the mini player or Picture in Picture for example, and was hosted again; counted natively, never for an Incognito tab); `glass_clarity_changed` (the Glass Clarity slider moved to a new value, once when it lets go); `scriptlet_pages` (a page committed in a normal tab on a site the filter lists' scriptlet table names, on iPhone: uBO's `##+js()` fixes, such as the one that stops allrecipes.com and the other People Inc sites putting their ads back; counted from the table at commit, not from the script running), `tab_neighbours_warmed` (a normal tab beside the shown one loaded ahead so a swipe lands on its page), `tab_switches_warm` (a warmed tab then shown), `standby_icons_uncached` (a site icon in Android's waiting search panel that wasn't in the image cache, so it waited for search to open instead of being fetched while it was closed); and with them the flag `passkey_entitled` (pages can use passkeys: on Android, the page WebView's browser-mode WebAuthn is on; left out until the phone knows), `app_icons_changed` and `app_icon_changes_failed` (App Icon choices in Settings the phone accepted, which on Android is before the switch itself, and changes the phone refused; never which icon), `pages_added_to_home_screen` (a page added to the Home screen: on Android when the launcher accepted the pin request from the page menu's Add to Home screen, on iPhone when Add to Home Screen finished from the page menu's Share sheet; never for a private tab or which page), `data_cleared_on_leaving` and `data_cleared_at_launch` (Clear data on exit finished clearing as Ardia left, or at a launch that found the last session uncleared; never what was cleared) | at most once a day, for the last UTC day the app was used before today, when anything was counted; private tabs are never counted |

On the dashboard they are kept out of every Mac section by source and lib (`PHONE_APP_SOURCE` in `apps/dashboard/src/server/sql.ts`).

Lab and development builds follow the Mac's rule for its development builds: they send when sharing is on, marked so the dashboard can leave them out. A lab build sends `$environment: "test"` (a Metro development build `"dev"`) and the resource `deployment.environment: "development"`; only a store build sends `"production"`. So an upload from a tester's lab build (as from sync20c) is labelled, not mixed with users'. `usageToday()` in `state/telemetry/telemetry.ts` gives a lab today's counts and whether sharing is on, without sending anything. To check counts on a phone: lab › Telemetry shows sharing, today's counts, native's pending counts (read without taking them) and native's consent with its generation, refreshes on Refresh and on each return to the app, and logs each reading as `PAGELAB telemetry day … sharing … | counts … | native pending … | native consent …`.

Every count and timing the phone can send, for the owner to read as one set and strike what he doesn't want (the approved starting point was "the smallest set", c6ebf08a8). A new count needs a question someone would act on; those near the line say so.

| Count | Added in | What it answers on the dashboard |
| --- | --- | --- |
| `tabs_opened` | c6ebf08a8 | Is the phone used for browsing at all, per active day |
| `searches` | c6ebf08a8 | How much of that browsing starts from the tray |
| `pins_to_mac` | c6ebf08a8 | Whether pinning to the Mac is used enough to keep |
| `tabs_sent` | c6ebf08a8 | Whether Send to my Mac is used enough to keep |
| `page_processes_gone` | c6ebf08a8; since #3931 every death, not only the ones that showed the failure page | How often the page engine dies under people; a rise after a release is a regression |
| `page_processes_recovered`, `page_process_recoveries_failed` | #3931 (iPhone crash on refresh after the app sat in the background) | Read both against `page_processes_gone`. A page whose process ends while it isn't the shown page waits and reloads once it is (or on Reload, Back or Forward). A page gets one automatic reload: if its process ends again during that reload or within 60 s of it, the failure page shows with Try Again, which allows another. The failure page holds through remounts and tab switches until Try Again, Reload, Back, Forward or a new address, and a successful Try Again counts as `recovered`. The 60 s window starts over when the tab commits a page on another host (lowercased, punycode, no trailing dot). On Android the shown page also needs the activity in front, so a renderer that dies as the app leaves waits instead of reloading behind it. The shown page is the one JS reports through `pages.setShownPage`: the selected tab on the browsing surface with the app active and nothing over it (search, menus, Reader, the library, Settings, onboarding, a sheet, the voice overlay or the Duo's sidebar); native also needs its web view in a window on iPhone. A dead page keeps its Back and Forward: Android saves the WebView's state as the renderer goes, and iPhone takes Back or Forward from the saved session straight to the other page without loading the dead one, so most deaths should end in `recovered` and `failed` should stay near zero. A gap between `gone` and `recovered + failed` has several causes: a hidden page closed before it was shown again, a failed recovery (its first death and the recovery's death are two `gone` for one `failed`), and a death and its recovery falling on different UTC days. Watch `app_crashed` with `foreground` `yes` beside them: it should drop on iPhone after this release |
| `launch_ms`, `js_ms` (`perf_launch`) | c6ebf08a8 | Cold launch time, process start to first screen, and the JavaScript share of it |
| `backdrop_ms` (`perf_backdrop`) | e9012f25a's native backdrop | Process start to the themed backdrop's first frame on iPhone; it should sit well under `launch_ms` (about 1,100 against 1,450 ms on the simulator), and rising toward it means the backdrop waits for JavaScript again |
| `tray_ms` (`perf_launch_tray`) | the launch tray at rest from its first frame | Process start to the launch tray being up. It should sit within a frame or two of `launch_ms`; a gap near 450 ms on Android means the launch tray waits for the keyboard again, and a blank start page catches taps behind an unseen tray |
| `page_ms` (`perf_launch_page`) | the first page drawn under its cover | Process start to the launch page being drawn. On Android it waits on Chromium's start and the page's first paint after JavaScript opens the tab, on iPhone on WebKit's processes (#5357); the native page start should pull it toward `launch_ms`. A rise in `page_cover = cap` means pages that never drew before their card gave up |
| `open_ms` (`perf_search_open`) | #3932, #4708 | Press to the search panel presented. It sat near 60 to 80 ms on the simulator; a rise means the open does work before it moves again. The first open of a launch used to pay for UIKit setting up the keyboard (#4708). The keyboard warm-up after launch takes that out, so a jump in the first open alone means the warm-up stopped running or found the app busy every time |
| `local_ms`, `remote_ms` (`perf_search_suggest`) | #3932 | First letter to the local rows (a frame or two) and to the engine's rows (about one network round trip). A `remote_ms` that grows toward a typing pause means the store waits for the field to go quiet again before asking |
| `legacy_import_failures` (`app_launched`) | 12a33bf03 | Whether the upgrade import fails in the field, and how many tries it takes |
| `look_mode` (`app_launched`) | 428c9a18d | How many phones the look's budget turns down, and to what; a share that grows after a release means the look got dearer |
| `links_given_up` | 16509434e | Whether a link's handling still hangs past 8 s; anything above zero is a bug to chase |
| `pages_reloaded_online` | b59e43a94 | Whether the reload on reconnect fires; near the line, worth striking once it is seen working |
| `failure_screens_unstuck` | #6064 | How often a page comes back from a failure without its load being reported, the case that left "This Webpage Couldn’t Load" over a loaded page. It leaves out Incognito, people not sharing, a page that was closed while its failure showed, a failure that cleared before the failure screen started watching, and a retry of the same address, so zero proves nothing by itself; a steady count on one platform suggests its page state skips the loading step, which is where to look next |
| `find_opened_system`, `find_opened_bar` | Find on Page on WebKit's panel | How often Find on Page is used, and which find each phone gets: iPhone should count only system opens unless a tester switches the lab bar on |
| `spaces_swiped` | b9bb6e53e | Whether people find the swipe in Spaces or only use the switcher |
| `tray_hidden_rows_opened` | f5071fd5f | Whether rows past the keyboard are reached; near the line: zero would argue for a scrolling list, otherwise strike it |
| `native_menus_opened` | the menus sweep | Whether the system's own menus open where the drawn ones did; a drop against `tabs_opened` after a release means a native menu stopped opening |
| `drawn_menus_opened` | Android's drawn menus (the owner, 2026-11-19) | Whether people open menus on Android, where every menu and confirmation is drawn; split by `platform`. Read it against `tabs_opened`: a drop after a release means a drawn menu stopped opening |
| `library_opened` | the Library sheet on both phones | Watch History, Bookmarks and Downloads opens by platform; since #4529 they open from the tab deck's ⋯ menu (`deck_menu_history_opened`, `deck_menu_bookmarks_opened`, `deck_menu_downloads_opened`). A drop to zero can indicate the rows or sheet stopped opening |
| `downloads_retried`, `downloads_cancelled`, `download_indicator_opened`, `download_warning_opened` | the address-bar download slot and the Downloads list (#4721 moved progress into the address bar; the owner then chose "only the bar, nothing pops up", so the download cards and their `download_cards_updated` and `download_cards_grouped` counts are gone) | `downloads_retried` against `downloads_failed` shows whether Retry in Downloads (or in an Android notification) earns its place; a high share on one platform points at a flaky download path. `download_indicator_opened` (the ring or the check tapped) shows whether people find Downloads from the bar, and `download_warning_opened` (the warning a failure leaves, tapped) whether a failure gets looked at; read it against `downloads_failed`, and zero across testers while failures are counted means the warning stopped showing. `downloads_cancelled` (Cancel in the Downloads list) shows whether people stop downloads there. None counts a private download or anything while browsing privately |
| `download_notifications_opened`, `download_notification_cancels` | Android download notifications (the owner: "can we make the android notif better here"), then iPhone's Live Activity and notifications (#6273) | Counted natively into the pending counts, never for a private download. Read `download_notifications_opened` against `downloads_saved` per platform: zero across testers on one phone after a release means its notifications stopped posting (a permission or channel change) or their tap stopped opening files. `download_notification_cancels` shows whether people stop downloads from the shade or the Live Activity rather than the Downloads list |
| `deck_grid_shown` | the deck's grid on iPhone, picked in Settings › Appearance › Tabs since the owner's tabs pass | Whether people use main's grid view now that it lives in Settings; zero across testers after a release means the Tabs rows stopped switching |
| `deck_bar_swipes` | the owner's tabs pass (the swipe up on the bar, beside the tabs button) | Whether people use the swipe as well as the button; zero across testers after a release means the swipe stopped opening the deck |
| `deck_bar_swipes_returned` | the swipe that follows the finger (#2607; on Android too since the deck parity of 2026-11-19) | How often a swipe up is let go early. Read it against `deck_bar_swipes`: a share above about a third after a release means the commit point sits too far, or the swipe is caught by people who only meant to touch the bar |
| `tabs_bar_swiped` | the tab switching pass on Android (Discord, 2026-11-22: "switching tabs is still fucked, and there seems no easy gesture to switch tabs") | Whether people switch tabs with the bar swipe at all. Read it against `tabs_opened`: on Android it should rise after the release with the hint; zero across testers means the swipe stopped switching |
| `tab_swipe_hints_shown` | the same pass | How many phones saw the one-time hint (once per install, only when a page has a neighbour). Read `tabs_bar_swiped` per phone on the days after the hint's day: counts are daily, so on the hint's own day they can't tell whether the swipe came before or after it, and a phone with no swipes on later days only suggests the hint didn't teach |
| `deck_pulls_hitched` | the swipe that follows the finger (#2607; on Android too since the deck parity of 2026-11-19) | Whether the shrink into the deck drops frames in the field. Read it against `deck_bar_swipes` plus `deck_bar_swipes_returned`: it should stay near zero, and a share that grows after a release means something on the pull's path again blocks the UI thread. It sees only UI-thread gaps over 50 ms, not frames the GPU drops |
| `duo_layout_shown` | a launch on a Duo in any pose (the probe reports a hinge), or in `wide` or `split` | Whether anyone runs Ardia on a Duo or a full-screen iPad; zero after a release reaching Duo owners means the layout probe stopped reporting. Since #2840 it counts the closed and open Duo too, which now take `phone` |
| `landscape_shown` | landscape on both phones | How often people turn the phone; zero across testers after a release that rotates means the orientation lock came back |
| `card_opens_waited` | the card open's hand-over | Whether the page was in place within 250 ms of being made (the cap starts when the page is made: as the card's growth lands in the redesigned deck, 34 ms into the growth for the older opening card): laid out and, on iPhone, with its web view hosted in the native page view (it never waits for its cover's picture, and an open whose page is in place in time isn't counted); a share of card opens that grows after a release means pages are again slow to lay out or to mount natively and the open is held at full size |
| `deck_pictures_at_press` | a Tabs tap or bar swipe, as the pull starts (iPhone; an Android pull never copies) | Whether the page's picture had to be copied at the press because it wasn't current; that copy holds the first frame about 33 ms. The quiet-page copy keeps it current, so this should stay a small share of `deck_bar_swipes` plus Tabs taps, and a share that grows after a release means the quiet-page copy stopped running |
| `deck_opens_while_landing` | a card tap while the deck is still landing | How often people tap a card before the deck has settled; each one hurried the landing and opened the card as it landed. Zero over a release with many deck opens would mean the landing tap stopped reaching the deck |
| `bar_taps_unanswered` | a tap on the page's bar that is still held for a tab lifted from the deck, 4 s or more after the first held tap (once per lift, never in Incognito) | Whether the bar ever stops answering; zero is the goal. A lift normally lands within a frame or two, so any count means a lift was left behind and the bar ignored taps until the app restarted, as in #6018 |
| `tab_writes_stalled` | the ordered tab write queue, when it stops retrying and shows its toast (once per stall, never in Incognito) | Whether tab changes fail to reach SQLite in the field; zero is the goal, and any count after a release means a busy or failing database is holding back saves until the app is next foregrounded or changed |
| `deck_opens_finished_by_touch` | a touch on a live deck page finished its zoom before the spring settled | Counts how often people interact before the zoom ends. Check by platform and release alongside `card_opens_waited`, which tracks slow page handover. Private and demo sessions are excluded. |
| `grid_tabs_reordered` | a tab moved to a new slot in the tab grid (by drag on iPhone or screen-reader Move Earlier / Move Later on either phone; never in Incognito) | Whether people reorder tabs in the grid; read beside `deck_grid_shown`. A drop to zero after a release means drag drop or grid order writes stopped committing. |
| `grid_tabs_swiped_closed` | a tab tile flicked or swiped past its close threshold in the tab grid (never in Incognito) | Whether people flick tiles away to close them in the grid; read beside `deck_grid_shown`. A drop to zero after a release means the tile swipe gesture stopped recognising or closing. |
| `page_covers_capped` | an iPhone bar swipe's arrival that ended on the native cap or the 400 ms JS timeout instead of a matching hand-over the page reported drawn (never for private tabs) | How often the arriving card had to give way to the page cover's picture before the destination drew; read it against `tabs_bar_swiped`, and a share that grows after a release means the paint probe or the cover id stopped matching |
| `search_opens_cold` | a search panel opening with an empty field and no remembered rows for its scope, so its suggestions arrive after the press (never in Incognito) | Whether search usually opens warm; read it against `searches`, and a share that grows after a release means the idle rows stopped being prepared ahead of the press |
| `searches_forgotten` | a past search deleted from the search suggestions with the row's long-press Delete, after its Cancel/Delete confirmation (never in Incognito) | Whether people use it; read it against `searches`, and a drop to zero after a release means the Delete row or its dialog stopped working |
| `history_rereads` | the history summary behind search suggestions read again from the database after a change it couldn't apply in place: deleting or clearing history, forgetting a search, or a visit recorded out of order or retitled after a newer visit to the same page. The first read after launch isn't counted | Whether visits update the summary in place. It should stay well under `tabs_opened`; a share that climbs toward one per page load after a release means visits fell back to re-reading up to 20,000 visits on every load |
| `tabs_returned_to_app` | Back on the tab another app's link had just opened, with its history used up, on Android (#4547); counted when the tab closes, before Android moves Ardia to the background | Whether Back sends people back out of a link from another app, as Chrome does, instead of opening the deck. It should rise from zero on Android the release it ships and stay a steady share of active Android installs; a drop to zero across Android installs means the tab is no longer marked or Back stopped closing it |
| `archive_card_reoffers` | the Material deck's return from the Incognito tabs to the normal tabs, when the Archive card was put away and is offered again (8 or more open tabs, never after it was dismissed) | Whether the Archive card comes back after an Incognito round trip (#2628); counted only when a return could offer it (8 or more normal tabs, the card not dismissed and not already showing), so `deck_incognito_switches` alone isn't the baseline; a zero over a release with many such eligible returns (8 or more normal tabs, the card neither dismissed nor already showing) points to the side swap no longer offering it |
| `deck_pictures_late` | the deck's hand-over, after the pull or the entrance shrink | Whether the leaving tab's card had a picture that hadn't painted when the deck took over (from 2026-11-22 nothing waits for it, so this counts cards that showed their face for a moment where they have a picture). A tab that has never had a picture always shows its face and isn't counted; a share that grows after a release means cards with pictures open on their face more often |
| `list_sheets_late` | the Archive and History opens on iPhone | Whether those sheets still mount their rows before they move; near zero is the goal, and a share that grows after a release means the open is again doing its work on the tap's path |
| `settings_opened_cold` | Settings opens on Android outside Material You, never while browsing privately | Whether Settings is already waiting mounted when it opens. The phone sends no total count of Settings opens, so read it as a rate per device-day: the sum of `settings_opened_cold` over `usage_counts` rows whose envelope `platform` is `android`, divided by the number of those rows. The rate covers only device-days that sent a `usage_counts` row, so watch the raw count of cold opens beside it. Near zero is the goal, since only an open in the first seconds after a launch counts. A rise after a release means opens are mounting Settings on the tap's path again |
| `list_pages_added` | the Archive and History pages on iPhone | How often people scroll past the first 200 rows; near zero would argue for a larger first page or none, a large share for a smaller one |
| `search_reveals_late` | the search panel's open on iPhone | Whether the panel's field and rows lay out before the stage reveals them; zero across testers is good, and a share of `searches` that grows after a release means the panel's content mounts late |
| `address_field_scrolled` | the search field's swipe on iPhone | Whether people swipe a long address to read its end; zero across testers after a release means the swipe stopped scrolling the field |
| `tabs_swiped_closed`, `tabs_swiped_reopened` | the page's back and forward swipes past its history | How often the Arc Search edge gestures are used. A reopen share that jumps after a release is worth a look, since it can mean the back swipe now closes tabs people meant to keep; the counts alone don't say which closes were accidental. |
| `page_menu_tapped_away` | a tap on the page above the iPhone's page menu sheet | Whether people find the way out of the page menu after removal of the 90% cap. Its maximum height leaves 10 points between the sheet and the safe top; zero across iPhone testers after a release means the strip above the sheet stopped closing it |
| `new_tab_search_opened` | the iPhone's new-tab search panel opening (search not editing a page's address); counted only in the iPhone's native search stage (`StagedTray`), so never on Android, with Material You on or off | How often people start from a new tab's search; a sharp drop after a release means the panel stopped opening on a new tab |
| `new_tab_pins_opened` | a pinned tile tapped above the new-tab search panel, on iPhone and Android (never in Incognito) | How often + leads straight to a pinned site. Compare it per platform with the envelope's `platform`: on `ios` read it against `new_tab_search_opened`; on `android` there is no new-tab search count to compare with, so read it against `searches`. A drop to zero after a release while testers' spaces still have pins means the tiles stopped showing or their taps stopped landing |
| `deck_incognito_switches` | the deck bar's Incognito switch on iPhone (build 16 feedback) | Whether people switch the deck to Incognito from its bar; zero across testers after a release means the switch stopped showing or stopped switching. Taps back to the normal tabs are not counted, since they start in Incognito |
| `browse_for_me_opened` | Browse for Me on Expo | Whether people use Browse for Me at all; zero across testers after a release means the tray row or the voice button stopped opening it |
| `browse_answers_chatgpt`, `browse_answers_on_device`, `browse_answers_need_chatgpt`, `browse_answers_failed` | Browse for Me on Expo | Who writes the answers. These count settles, not searches: Browse Again settles again, and continuing with ChatGPT from the prompt counts `need_chatgpt` and then the ChatGPT answer. `need_chatgpt` counts pages that got no answer because the phone couldn't use a model of its own and ChatGPT wasn't connected; a share of it that grows on phones with Apple Intelligence means the model path broke, and a growing `failed` share against `browse_for_me_opened` means search, page reading or writing broke. `failed` counts a search or page read that found nothing (DuckDuckGo's page changing is the likely cause), a phone model that failed on one search, and a connected ChatGPT that failed with no phone model to fall back to; read it beside `browse_chatgpt_fallbacks` and the `gemini_nano_*` counts to tell them apart |
| `talk_to_me_answers_read`, `talk_to_me_ear_listens`, `talk_to_me_voice_downloads`, `talk_to_me_download_failed`, `talk_to_me_failed` | Talk to Me on iPhone (#2845) | Whether people listen: answers read against `browse_for_me_opened`, and how many of them start at the ear (`ear_listens`) rather than from the speaker button; zero ear listens across testers means the proximity sensor stopped starting it. `download_failed` against `voice_downloads` shows whether the GitHub download works; a rising `failed` against answers read means the models stopped loading or speaking |
| `page_summaries_pinched`, `page_summaries_from_menu` | Pinch to Summarize on iPhone and Android | It is off by default, so opens count only people who turned it on. A drop in pinch opens alongside steady menu opens can point to a gesture regression. A rise in pinch opens relative to `tabs_opened` can indicate accidental summaries |
| `page_summaries_on_device`, `page_summaries_excerpts`, `page_summaries_failed` | Pinch to Summarize on iPhone | A rising excerpt share can point to problems with Apple Intelligence. A rising failure share can point to problems reading pages |
| `page_summaries_shared` | The summary bar's Share button on iPhone | Completed shares against summaries written show whether people keep summaries; zero shares across testers after a release means the button or the share sheet broke |
| `page_summaries_chatgpt`, `page_summaries_chatgpt_fallbacks` | Pinch to Summarize on Android | Android has no excerpts, so `page_summaries_failed` against `page_summaries_on_device` is the share of phones without a ready Gemini Nano. How many summaries the opt-in ChatGPT choice writes; fallbacks rising against `page_summaries_chatgpt` mean the Responses call or the token refresh broke. On Android, pinch opens against menu opens show the passive pinch watcher working, and zero pinch opens after a release with steady menu opens mean it stopped |
| `gemini_nano_downloading`, `gemini_nano_not_offered`, `gemini_nano_needs_update`, `gemini_nano_errors`, `gemini_nano_download_failed`, `gemini_nano_write_failed` | Gemini Nano on Android | Why Browse for Me and Pinch to Summarize fell back. `not_offered` is the share of Android users on phones Google keeps the Prompt API from; `needs_update` or `errors` rising after a release or an AICore update means the ML Kit version and AICore disagree, so bump `genai-prompt`. `write_failed` against `browse_answers_on_device` plus `page_summaries_on_device` is the share of supported phones where Nano started but couldn't write: rising means the prompt or `fit` broke. `download_failed` is downloads AICore stopped. |
| `deck_spaces_button_taps` | the deck's bottom-left Spaces button, which takes the Incognito switch's place when sync is on (#4551) | Whether Spaces is reached from the deck now that it has its own button; read it against `deck_incognito_switches`, which should not fall to zero for synced testers (their switch moved to the header). It counts taps, before the sheet opens: a zero across synced testers means the button is gone or not reached, not that the sheet failed |
| `start_no_tabs_button_taps` | Start's Archive or Synced Tabs button, which takes the place of Tabs when no tabs are open (#3324) | Whether people use it instead of landing on an empty tab view; zero across testers after a release means the swap stopped or the button stopped opening the Archive or the spaces |
| `tray_incognito_switches` | the search panel's Incognito eyes turning Incognito on (Redesigned look) | On Android, real finger presses on the eyes and on the panel's rows did nothing in 1.0.2: the panel's keyboard lift reached the view but not Fabric, so `Pressable` cancelled on the first MOVE. Near zero on Android beside iPhone's after a release means presses in the panel died again |
| `incognito_unavailable` | Incognito refused because this phone's Android System WebView can't keep private pages separate (no multi-profile support), shown as a toast that opens the WebView's store page, or an Incognito page that failed to open and was closed | Before, every Incognito page on such a WebView stayed blank and took no taps, with no message. Anything above zero means people on old WebViews meet Incognito; it should stay at zero on iPhone |
| `page_pictures_blank`, `page_pictures_hidden` | A tab switcher picture the iPhone threw away instead of saving: it came out one flat colour (`blank`), or the page was hidden or off screen when it was taken (`hidden`) | `blank` is how often a device still makes the empty card from the hltv report; the card keeps its last picture each time. A sudden rise in `hidden` means captures are being asked for pages that aren't showing |
| `page_pictures_webkit` | An iPhone tab switcher picture that came from the page engine's snapshot because the instant screen copy failed or came out one flat colour | Should stay near zero: the screen copy is the normal route. A rise means the copy stopped working on some iOS version and pictures depend on the late, sometimes blank engine snapshot again |
| `page_pictures_scrolled` | An Android tab's picture taken again because its page's scroll settled somewhere new while the page was still loading (#3496). Captures used to wait for a finished load, so a page that kept loading (The Verge, with its ads) kept a picture from before the scroll, and the first bar swipe after a launch showed that old picture, then the restored page somewhere else | It should be above zero on Android from the release on, a small share of `tabs_bar_swiped`. Zero across Android testers means the scroll watch stopped retaking pictures; a figure many times `tabs_opened` means a page reports loading for ever and the watch retakes it at every scroll |
| `paste_and_go_links`, `paste_and_go_texts`, `paste_and_go_unread` | Paste and Go, now on iPhone too | iPhone taps should appear beside Android's. A high unread share on iPhone means people refuse the paste prompt, or the row shows when nothing can be pasted |
| `search_tile_taps`, `voice_tile_taps`, `incognito_tile_taps` | Android's Quick Settings tiles | Voice and Incognito should appear once the release is out; a tile that stays at zero while Search counts can point to a broken tile |
| `browse_pages_refused` | Browse for Me on Expo | How often a search skipped a page that led to the phone's own network. It should stay rare against `browse_for_me_opened`; a jump after a release means the address rules refuse public sites (check `browse_answers_failed` with it) |
| `browse_chatgpt_fallbacks` | Browse for Me on Expo | How often a connected ChatGPT plan fails to answer; a jump after a release, or against `browse_answers_chatgpt`, means the Responses call or the token refresh broke |
| `custom_theme_chosen`, `theme_edits`, `app_launched.color_choice` | the custom profile theme on the phone (2026-11-22) | How many testers make a theme of their own and how many keep it. `color_choice` = custom gives the share of launches on a custom theme. `theme_edits` against `custom_theme_chosen` shows whether people shape the theme or leave the starting one. Edits with no custom launches afterwards mean the theme doesn't stick: it fails to save, or people go back to a preset |
| `settings_panes_opened` | iPhone Settings laid out as the Mac's panes (2026-11-23) | General, Tabs, Search or Experimental opened from the Settings root (Appearance and Site settings are older pages and aren't counted). Should track Settings visits; near zero while people still change settings means the pane list hides them |
| `downloads_saved`, `downloads_failed`, `downloads_refused`, `app_launched.material_inks_fixed` | page-made (`blob:`, `data:`) downloads on Android, the failure toast's reason, and readable Material toasts on any wallpaper palette (#4512) | `downloads_refused` should fall to near zero on Android once the fix ships, with `downloads_saved` rising against it. A `downloads_failed` share that climbs after a release means a download path broke. `material_inks_fixed` above zero on wallpaper launches counts phones whose palette hands Ardia text too close to its fill; read it by OS version to see which ROMs do |
| `material_you_turned_on`, `material_you_turned_off` | choosing Material 3 or Classic in Android Settings › Appearance (the owner, 2026-11-20) | How many testers try Material You and how many go back. Read `off` against `on`: a share near one means it is tried and dropped. `app_launched.material_colors` says how many launches run with it on |
| `bar_matches_page_turned_on`, `bar_matches_page_turned_off` | a flip of the Match Bar to Page switch in Settings › Appearance, offered in the redesign's Glass and Classic styles (#6020) | How often the switch is flipped each way. These are flips, not people and not the setting's current state: one person can flip it many times, someone who leaves it off adds nothing more, and a flip made while sharing is off is never counted. Read them only as how often the switch is used in each direction over the period. |
| `passkey_entitled` (in `usage_counts`) | Passkeys in pages on Android (#5699) | Share of Android daily sends with it true is the share of phones whose Android System WebView offers browser-mode WebAuthn; it should be most of them and only rise as WebView updates. A drop after an Ardia release means `createWebView` stopped setting it or the WebView refused the setting. It says nothing about whether a provider accepted Ardia: Google Password Manager refuses until Ardia is on its privileged list |
| `app_update_checks`, `app_update_offers_shown`, `app_update_offers_opened`, `app_update_handoffs_failed`, `app_update_installs_started`, `app_update_installs_cancelled`, `app_update_installs_failed`, `app_update_installs_completed`, `app_update_checksums_refused` | Android checks for a newer APK (#4378) | Release builds only. Checks should be about one per active install per 6 hours plus Check for updates taps; zero after a release means the check broke (GitHub's API answer changed shape, or the launch hook stopped running). Shown is the first time a version's dot appears on the Settings gear, once per version, so it rises the day an Android release is published and falls back; opened against shown is how many people take the update. Shown at zero while a published release is newer than most installs means the tag lookup or the asset check refuses it. `app_update_handoffs_failed` is a Download that found neither the DownloadManager nor another browser; it should stay near zero. `app_update_installs_started` is a committed install session for a checked download and should follow opened; `app_update_installs_cancelled` is the confirmation screen dismissed, `app_update_installs_failed` an install Android refused (rising after a release means a signing or packaging problem), and `app_update_installs_completed` is counted on the first launch of the new version; `app_update_checksums_refused` should stay at zero, and any count means downloads are being changed in transit or a release's checksum asset is wrong |
| `app_launched.glass_render` | Liquid Glass on Android (the owner, 2026-11-23) | The best glass each Android launch can draw, a capability, not what each surface drew: `lens` (Android 13+), `frost` (Android 12 or `ArdiaFlatGlass`), `solid` (below 12, over the look budget or the look off), and on iPhone `clear` when the lens's shader failed (#3950). A growing `solid` share among Android 13+ phones means the look budget is turning the glass down; `classic` counts Classic and Reduce Transparency, `native` iPhone and `none` Material You |
| `app_launched.glass_clarity`, `glass_clarity_changed` | Glass Clarity in Appearance (#4946) | `glass_clarity` is the saved slider in tenths ("0" Frosted to "1" Clear) on every launch, so count launches, not people; "0.5" is the default and the look from before the slider. The share of launches away from "0.5" says whether anyone uses it, and which side they lean to says whether the standard is too frosted or too clear. `glass_clarity_changed` counts a slider move that ended on a new value, once per drag. Changes with no launch away from "0.5" later mean the value isn't kept |
| `app_launched.page_border`, `app_launched.page_corner_radius` | Page Border and Corner Radius on the full-screen iPad (2026-11-27) | The fields report the saved preference on every launch and every layout, so count launches, not people: the share of launches with `page_border` saved as false, and the spread of `page_corner_radius` across launches, show whether anyone changes them (they can only be changed on a full-screen iPad), not whether that launch showed a borderless page. `duo_layout_shown` is a daily count that also includes the Duo, so it can't single out iPad launches; the app is iPhone-only since #4383, so expect the defaults everywhere until iPad support returns. A radius outside 0 to 24 means the clamp broke |
| `app_launched.setting_app_icon`, `usage_counts.app_icons_changed`, `usage_counts.app_icon_changes_failed` | App Icon in Appearance (#5723) | `setting_app_icon` is the icon in use at each launch, with the Mac's ids (`default` … `noir`, `default-flat` … `noir-flat`), sent only where the phone offers a choice, so count launches, not people: the spread says which icons are worth keeping, and the share ending in `-flat` how many prefer Paint. on iPhone `app_icons_changed` counts changes the system applied, so `app_icon_changes_failed` over it is a failure-to-success ratio (one of each reads 1, and half were refused). Android counts the choice when it is saved and the refusal when the app is left, so one choice can count in both and the same quotient is a share of choices; anything above a trace on one platform means that platform's switch is broken |
| `usage_counts.pages_added_to_home_screen` | Add to Home screen in Android's page menu (#5799) and in the iPhone page's Share sheet (#5784) | On Android, counted when the launcher accepted the pin request, before the person confirms its dialog: a rising count with no complaints says the row is found; a launcher that can't pin shows a toast and counts nothing. On iPhone, counted when Add to Home Screen finished from the page menu's Share, never for a private tab. iOS offers it only when Share is handed the page's web view, so zero across iPhone testers after a release that ships it means the item stopped showing. |
| `usage_counts.data_cleared_on_leaving`, `usage_counts.data_cleared_at_launch` | Clear data on exit (#7229) | A rising launch count against leaving counts says Ardia is often killed before its clear finishes on leaving, so the launch fallback is doing the work. |
| `card_close_tapped` | the × on a card in Android's Material deck | Whether people close tabs with the card's own button rather than a flick; zero across Android testers after a release means the × stopped closing cards, or its tap zone opens the card instead |
| `material_back_swiped` | a predictive back swipe on Android's Material sheets, dialogs, menus and library | Whether people swipe back out of Material surfaces; zero across Android testers after a release means the swipe stopped reaching them, or Back goes to the wrong surface |
| `glass_shaders_failed` | Liquid Glass on Android (CodeRabbit on #3759: a lens refused mid-session still reported `lens` at launch) | Counted natively and drained with the pending counts: each time Android refused to build the lens or rim shader, so that glass drew plain frost until the app next came back to the foreground and tried again. `app_launched.glass_render` can't see this, since it's read before any glass draws. Any count on Android 13+ phones means a GPU or driver rejects the AGSL; compare it with the `lens` launches. Since #3950 the iPhone counts its Metal shader failing to compile the same way |
| `glass_lens_bridged` | Liquid Glass on iPhone, the lens over the page on every frame (#3950) | Counted natively and drained with the pending counts: each time the page bar or host pill faded from its lens to clear glass because its capture of the page ran out (a page scrolled past its picture, a capture that failed), at most once a second per glass; the deck's and other glass's fades aren't counted; over-budget glass is counted in `glass_captures_over_budget` instead. It should stay near zero: a rising count against `glass_render` `lens` launches means the page pictures don't keep up on those phones |
| `glass_lens_withheld` | One Liquid Glass look on iPhone (#4252) | Counted natively and drained with the pending counts: each time an iPhone glass on screen, on the live path, showed clear glass instead of its lens for over 3 s in a row, once per stretch (a page's first picture takes about 1.25 s, so opening a page doesn't count; over-budget glass is counted in `glass_captures_over_budget` instead). Never counted for Incognito glass, and a stretch starts again when the lens shows, the glass turns private or the sharing consent changes; `glass_lens_bridged` and `glass_captures_over_budget` skip Incognito glass too. It should stay near zero against the `glass_render` `lens` launches: a rising count means some glass draws a weaker look than the launch reports, so look for a surface whose capture never lands |
| `launch_looks_stale` | The launch look follows the current space (#4486) | Counted natively and drained with the pending counts: once per launch on iPhone, when the first launch look the app saves draws, in the appearance the launch backdrop launched in, a different space, theme (its stops, texture, grain and the rest) or light or dark than the backdrop drew. Only what the backdrop draws in that appearance is compared, from the function that draws it (`ProfileBackdrop.drawn`: for a theme, `ThemeLook.drawn`'s resolved values, the under colour, the gradient's colours and angle, the layer's and grain's opacity and the texture when it shows, so an Intensity change on an opaque theme, or an angle change on a theme of one colour, doesn't count; else the gradient's stops and direction; and light or dark), so a change to the other appearance's colours or theme doesn't count, and only when sharing was on when the backdrop was shown and still is (the consent window is taken at launch). The launch look is saved from the app root (`state/app/launchLook.ts`, `lib/launchLook.ts`) only once the app is ready and, where sync is offered and the look depends on it (the space's colours, with no colour chosen on the phone, or Match My Mac's appearance), sync has read its cached spaces; a colour, theme or appearance chosen on the phone is saved at once, even while sync is stuck (`useSync` `loaded`, which waits for a real view, never the empty placeholder, and for its `cacheRead`: `SyncService.hasReadCache`, true once the running engine's cached snapshot has been read (or found missing; a cache that won't open or decode doesn't count) when it starts, when the folder is granted again or when the phrase is entered again, or once a cycle on that engine has brought the spaces. It is reset with every engine change, a read for an engine that was replaced meanwhile publishes nothing, and every path that waits before touching the engine (start's cache read, Change Folder, entering the phrase again, recovery from an unreadable state) checks after each wait that no engine change and no Stop Syncing happened meanwhile, and otherwise does nothing (`unchanged(since:)` on the engine generation, which Stop Syncing bumps), and it is true while sync is off, including after Stop Syncing, which a return to the foreground can no longer undo; never while sync is on but locked or without folder access, so the saved look stays; the startup fetch never replaces a status or view an event already brought), so a cold boot never saves the fallback colour over a synced space. It is computed from one snapshot (`launchLookOf` in `lib/launchLook.ts`): the space picked or shown, with that space's own colours and appearance, and saved whenever sync, the preferences, the design or readiness change (store subscriptions, never React's render deps). It is saved on a space switch, from the space the user picked (`useSync` `pickedProfileId`, held until sync's view shows it, since native saves the pick before JavaScript gets the view that shows it; the latest tab opened sets it, even in the space on screen), a theme change, an appearance change and each time the app leaves the screen, always from the saved preferences and sync state as they are then (never a theme still being dragged, never the last value React rendered), and never by a backdrop drawing: the Spaces sheet, the Theme page and the start page's neighbouring spaces drew other spaces and used to overwrite it. It saves both system appearances, each with the light or dark the app draws in it. Incognito is never saved (a launch never starts in Incognito). It should stay near zero; the first launch after updating from a build without #4486 can count once. A rising count means something changes the current space before the app is ready, or a path that changes it no longer saves the launch look |
| `full_page_pdf_provided` | Full Page screenshots on iPhone (#4706) | Each time iOS's screenshot editor was given the page as a full-page PDF for its Full Page tab, never for a private tab. Zero across iPhone testers after a release that ships it means the screenshot service stopped answering |
| `scroll_capture_started`, `scroll_capture_ended_complete`, `scroll_capture_ended_cancelled`, `scroll_capture_failed` | Capture more on Android (#4706) | Counted when the native callback sends `pages.scrollCapture`; never for a private tab. `started` is one Capture more on a page; each start ends once as `ended_complete`, `ended_cancelled` or `failed`. `failed` should stay near zero against `started`: a rise after a release means the page stopped answering the scripts or stopped drawing on some phones; `started` at zero across Android testers means the system stopped choosing the page view. Look for `PAGELAB scroll capture` in a lab build's log |
| `glass_captures_over_budget` | Liquid Glass on iPhone, every glass refracting (#3950) | Counted natively and drained with the pending counts: each time an iPhone glass's capture of what lies under it went over budget (its main-thread work, from the walk to the capture, took longer than one frame once, or more than 12 % of the main thread over two seconds), so that glass showed clear glass for 3 s, doubling up to 30 s while it kept tripping within a minute. A rising count means capturing is too slow on those phones; compare it with the iPhone `lens` launches |
| `glass_doze_misses` | The iPhone glass rests on a still screen (#5243) | Counted natively and drained with the pending counts: each time an iPhone glass that had stopped its display link found, on its 4 Hz check, that something under or around it had changed with no event to wake it, so its lens followed up to a quarter second late. Never counted while any of those glasses is private. It should stay near zero: a rising count means a way the screen changes that the resting glass isn't told about |
| `standby_icons_uncached` | A waiting search panel fetched site icons while search was closed (#5488) | Each time a site icon in Android's waiting search panel wasn't in the image cache, so it showed its letter tile and was fetched when search opened instead of while it was closed. Never counted while browsing privately. Read it as a rate per device-day: the sum over `usage_counts` rows whose envelope `platform` is `android`, divided by the number of those rows, since the raw total also grows with how many people use Android. Near zero is normal (icons stay cached). A rate that jumps after a release means icons leave the cache faster, so the reveal swaps more letter tiles for icons |
| `page_swipes_overlapped` | A swipe that starts while the last one settles on iPhone (#6507: the second swipe's page-colored target stayed over the right of the page for good; historical refusal counter kept distinct from `page_swipes_chained`) | Legacy refusal counter kept in the schema so pre-upgrade daily counts drain cleanly without mixing into accepted chains. Never counted for Incognito pages |
| `page_swipes_chained` | A chained in-history swipe that starts while the last swipe settles or its preview is still visible on iPhone in Anywhere mode | Counted natively and drained with the pending counts: each time an accepted back or forward swipe in Anywhere mode began while the last swipe was still settling or its preview was still visible (`PageGestures.settleNow`). Kept distinct from the legacy `page_swipes_overlapped` refusal counter so mixed-version UTC days never combine refusals and accepted chains. Never counted for Incognito pages. Read it per active day as a trend of how often people chain swipes |
| `drawn_menu_actions_chosen` | Android menu tap fix (#3463) | Watch Android selections against `drawn_menus_opened`. Steady opens and fewer selections can flag lost taps. Opens also include confirmations, so this is a trend, not a tap success rate |
| `web_videos_floated`, `web_videos_kept_playing` | iPhone Picture in Picture fix (the app's `audio` background mode; a customer's PiP showed Ardia's squashed UI instead of the video) | Read `kept_playing` against `floated` on iPhone. `kept_playing` needs a live page to report playing media (`requestMediaPlaybackState`) 5 s after Ardia left, so a return within 5 s or a pause from the PiP window counts in `floated` only, and the two never match exactly. Without the `audio` mode the simulator showed the video paused at the home screen; with it the ratio should rise clearly. A ratio that falls back toward zero means web video stops in the background again: check `UIBackgroundModes` and WebKit's presentation window |
| `media_kept_playing_background`, `media_resumes_refused`, `media_paused_on_leaving`, `media_departure_answers_late`, `media_departures_undone`, `media_departure_undo_refused` | background play, iPhone (#4751: WebKit paused a playing inline video 0.6 s after Home, and YouTube paused on `visibilitychange`) and Android (#5790: the setting, the media session service and the held video) | Read `media_kept_playing_background` per active phone, each platform on its own; on Android a fall toward zero means the service no longer starts or the held video is paused again. On iPhone: it was zero by construction before #4751, so a value that falls back toward zero means web media stops in the background again (check the page media script's leave command and WebKit's pause). `media_resumes_refused` should stay near zero; a jump after an iOS update means WebKit started refusing a page's `play()` in the background. `media_paused_on_leaving` is the setting turned off in use: zero with `app_launched.background_play` false on some phones means the pause on leaving no longer runs. `media_departure_answers_late` should stay a small share of it; a rise means pages are too busy to answer within 500 ms when Ardia leaves (#4751 round 6), and since the others no longer wait, it costs only that page's count. `media_departures_undone` counts quick returns that caught a busy page's pause after the return; a jump with no change in how often people leave means pages answer slower, so check the departure's answers. `media_departure_undo_refused` should stay a small share of it: a rise means WebKit refuses the replay, so check the page's play policy |
| `auto_pip_started`, `auto_pip_refused`, `pip_returned_to_tab` | Picture in Picture on iPhone (#4751, #4836) and Android (#5791) | `auto_pip_started` and `auto_pip_refused` stopped with #4836: Ardia no longer asks an inline video to float on leaving, since iOS never showed that window. `pip_returned_to_tab` against `web_videos_floated` shows how often people come back through the return button; zero with steady floats means the return no longer reaches the tab. On Android, read `auto_pip_refused` against `auto_pip_started`: a refused share that rises means Android stopped honoring `setAutoEnterEnabled` (12 and later) or `enterPictureInPictureMode` from `onUserLeaveHint` (below 12) |
| `mini_player_shown`, `mini_player_returned`, `mini_player_closed`, `mini_player_controls_used`, `app_launched.mini_player` | the mini player (iPhone #4751, Android #5789; `app_launched` carries the media settings on both phones since #5790) | `shown` counts playing sessions, not appearances, and since #4954 never one whose card only came up over its own tab (the deck opened from it), so a drop in shown with steady returned is that fix, not lost use. Returned plus closed against shown says whether people use it; a closed share near one says it is in the way, a controls count near zero with steady shows says the buttons don't work. `app_launched.mini_player` false is the share who turned it off |
| `glass_unsourced` | Glass everywhere on Android (#3949: Reader's buttons sat inside their own source and drew the flat fill, unseen) | Counted natively and drained with the pending counts: a native Glass that, for a second after it settled, had no frost source or sat inside the one it names, so it drew the flat fill instead of glass. Counted once per glass. It should stay near zero; a rise after a release means a screen's glass lost its backdrop: look for `path=fallback (no source)` or `(inside its own source)` in the lab's `PAGELAB look frost` lines |
| `blocker_engines_installed` | the Android content blocker (#4683: compact `NetworkRule`, about 11 MB less heap with the default lists) | Counted natively and drained with the pending counts: one each time the blocker builds and installs a rule engine, at launch and after a list or setting changes. It follows the blocker being on; a drop against `app_launched` on Android with the blocker on means engines stopped building |
| `blocker_regex_rules_over_budget` | the Android content blocker (#6236: Android 11 crashed at every cold start on a regex rule nested too deeply for a worker's stack) | Counted natively and drained with the pending counts: each time the blocker installs a rule engine it adds the number of distinct list regex rules that engine left out because RE2J's own parse of them, measured before anything is simplified or compiled, would nest past `ListRegex.MAX_TREE_DEPTH` (1,536 levels) or make the compiler visit more than `ListRegex.MAX_EXPANSION` (16,384) nodes, or because parsing, measuring or compiling one still overflowed the blocking worker's 32 MB stack (so the count can rise with neither limit passed). A rule is counted once per engine however many lines or lists repeat it. Divided by `blocker_engines_installed` it is the rules a typical engine leaves out; no rule in any catalog list (2026-12-03) is left out, so it should stay at 0, and a rise means a list added a rule over a budget or one that overflowed the worker stack |
| `glass_plates_pulled` | Readable glass on Android (#4631: the dark toast was white on near-white glass over a white page) | Counted natively and drained with the pending counts: each time an Android glass or frost (page bar, host pill, toast, deck bars, sheets) starts needing the readable bound, so its plate was darkened (dark shade) or lightened (light shade) to keep `chromeInk` at 5:1. Counted when the plate starts needing it, not on every frame. Exact on the flat, held and deck-tinted paths and the Android 12 veil; on the Android 13+ shader path the GPU clamps every pixel and the count is estimated from the page's sampled tone under the glass. Expect a steady share from dark-mode users on white pages; zero across Android testers after a release means the bound stopped running, and a jump means a tint or style change made the glass brighter (dark) or darker (light) than its ink allows |
| `night_shade_verdicts_reused`, `night_shade_verdicts_learned`, `night_shade_verdicts_corrected` | Night Shade's cached verdicts on Android (a tester's report: yahoo.com loaded white until half way) | Counted natively and drained with the pending counts, never for private tabs. `reused` is a page load, with Night Shade not off, whose site's verdict was already known, so the shade was decided before the first paint; `learned` is a site measured for the first time, whose first load can still shade late; `corrected` is a site whose verdict changed, so that load showed the old one until `DOMContentLoaded`. Read `reused` against `learned` for the hit rate, which should climb as testers revisit sites; a `corrected` share that grows means the measurement disagrees with itself between loads |
| `bar_load_washes` | the load wash in the bottom bar (#4633), which replaced the top progress line in the redesigned and Material You designs | How many loads are slow enough to show progress at all; never counted for Incognito tabs or the original design. On Android, switching onto an already-loading tab snaps without counting; on iPhone, the native tracker (`watchNativeLoadReveal` in `lib/loadWash.ts`) counts an uncounted live load once it lasts past 120 ms and tracks load identity so it is never double-counted across tab switches or re-subscriptions. Read it against `tabs_opened` and `searches`: a share that drops to zero after a release means the wash stopped reaching the capsule (the frame driver or native reveal watcher never starts), and one that jumps means loads got slower or the 120 ms reveal delay stopped holding back cached pages |
| `scriptlet_pages` | Scriptlets from the filter lists (#4653 iPhone, #5722 Android, counted at Android's page start) | How many pages were opened on a site the scriptlet table names; never counted for Incognito tabs or a site with its blockers turned off. iPhone counts at commit (`WebTab.didCommit`). Android counts when the page starts (`onPageStarted`) and only when the script was registered, so it also counts navigations that then fail. Either way it is a host match, not proof the script ran, so a nonzero count can't confirm the fix reached the page: that rests on `ScriptletTests` and the device checks. Read it as a share of `tabs_opened` across everyone: a share that falls to zero after a release or a list update while `tabs_opened` holds suggests the lists' `##+js()` filters stopped reaching the table (parsing, the trusted-list rule, or the saved table), and ads would be back on allrecipes.com and the other People Inc sites; check that with `ScriptletTests` and a device before believing it. Zero for one person or one day only means nobody opened those sites |
| `tab_neighbours_warmed`, `tab_switches_warm` | Tab switching without a placeholder (the phone perf hillclimb: the iPhone showed a placeholder for 2.3 to 2.6 s and Android slid into an empty face, because a neighbour tab that had never been shown loaded only once it arrived) | `warmed` counts each normal tab beside the shown one (one step left or right in swipe order) opened and loaded in the background once the shown page stops loading; a warmed tab that is no longer a neighbour is closed again, so at most two pages are kept ahead. Its history visit waits until it is shown. `warm` counts each time a warmed tab is then shown, by a swipe or any other way (a deck card, VoiceOver's Next Tab). Read `warm` against `warmed`: the share of loads ahead that were used. A fall in `warm` per phone while `tabs_bar_swiped` holds means warming stopped reaching the tabs people move to. Never counted for Incognito tabs |
| `page_blank_frames_held` | Android tab swipe handoff | Counts each swipe cover kept over a destination WebView that drew a blank frame while navigating. Private tabs are excluded. |
| `pull_refresh_timeouts` | Android pull-to-refresh completion tracking (#5960) | Counted natively and drained with the pending counts, never for private tabs: how often a pull to refresh waited the full eight-second fallback timeout without observing a load completion. It should stay near zero; a rise after a release is a signal to investigate slow reloads past eight seconds or unobserved load completions hanging the spinner |
| `pull_refresh_start_timeouts` | iPhone pull-to-refresh hold (`PullRefreshHold`, #7974) | Counted natively via `PendingCounts` with the pull's consent window and drained with the pending counts, never for private tabs: how often a pull to refresh ended after the 2 s `startGrace` because no reload began. It should stay near zero; a rise after a release means `page.reload()` or WebKit's navigation-start signals stopped reaching `PullRefreshHold` |
| `page_element_fullscreen_entered` | iPhone element fullscreen (`isElementFullscreenEnabled`, #7974) | Counted natively via `PendingCounts` and drained with the pending counts, never for private tabs: how often a page transitioned into WebKit element fullscreen (`enteringFullscreen`/`inFullscreen`, once per entry). Watch it as a usage signal across iPhone active days; zero across iPhone testers after a release means `isElementFullscreenEnabled` or `WKWebView.fullscreenState` observation stopped working |

## What is left before the Expo app replaces both native apps

The bar is the Compose app on Android and the SwiftUI app on iPhone, screen by screen and setting by setting:
what each tap does, what is remembered, animations and their timing. Every item is one line: what it is, where it
lives in the native app, and its size (small: an hour or two; a day; more). Anything not yet seen working on a
phone is listed as unverified, even where the code is in. Audited 2026-11-15 at e1a9a4a7a.

Nothing is left in JavaScript against the old references. Android's largest items left are Send to Your Mac in
the share sheet and the tray's predictive back. The owner's open choices are in "Waiting on the owner"; what
nobody has seen working on a phone is the tester checklist below.
iPhone follows the SwiftUI app on main since the merge of main (8203d0b3c, 2026-11-15), and main's redesign of that app (a2cf29dac, d199b885c) moved the reference: what iPhone needs now is "The iPhone redesign" below. The audit above predates it.

### Decided by the owner (2026-11-19): Android takes the iPhone's design, with drawn menus

- On 2026-11-17 the owner rejected the redesigned Android build on the POCO F4: "hate it … the … dropdowns are weird everywhere" (#2496). The dropdowns were Android's own PopupMenu and AlertDialog behind `MenuTrigger` and `confirmInSheet`, which look nothing like the iPhone's menus.
- On 2026-11-19 he decided Android takes the iPhone's design after all, with the menus drawn by the app instead of the system's. Android's native menus module is gone, so every menu, picker and confirmation on Android is the drawn menu (`components/ui/Menu.tsx`) or the drawn action sheet (`components/ui/ActionSheet.tsx`), made to look and move like the iPhone's UIKit menu and action sheet. Their numbers sit in `menuLook`, `menuInk`, `actionSheetLook` and `actionSheetInk` (`components/ui/tokens.ts`), `menuMotion` (`components/ui/motion.ts`) and `lib/menuPlace.ts`.
- The measurements are the iPhone's on iOS 27 (`/tmp/ardia-menus/ios/SPEC.md`, 2026-11-19): a 250 pt panel with 30.5 pt corners, 42 pt rows, labels at 29 pt (43.7 with a checkmark column, 65 beside a leading icon), group dividers as 20.67 pt bands with a line inset 24 pt, a pill press highlight inset 10 pt, no lines between rows. A tap menu sits on its trigger's matching corner and covers it (opening upward with its bottom on the trigger's when there is no room below), grows out of that corner on a 0.3 s spring and shrinks back into it in 200 ms. UIKit's spring overshoots about 2.5 %; since 2026-11-20 the drawn menu's spring is critically damped on both phones, because menus are used all day and the owner's motion rule allows no overshoot there. A long-press menu dims the screen (black 20 % light, 48 % dark). A confirmation is iOS 27's centred card: title, message, one pill button and no Cancel row, shown at once and fading out in 270 ms with nothing dimmed. Deliberately different: a long-press menu opens at the finger (the owner's rule) where UIKit places it from the lifted view and lifts that view; and a tap outside a confirmation only cancels it, where iOS also lets the tap through to what is underneath. Back cancels it, and TalkBack reaches the outside area as Cancel.
- Android keeps its touch habits: a long press opens the menu at the finger with the screen dimmed behind it, a tap outside or Back closes it (Back on a submenu goes back to its menu), the menu never runs off the screen or under the system bars, TalkBack moves into the menu and back to its trigger on close, and the app behind it is hidden from TalkBack while it is open.
- Material You for Android (#2537, draft #2557) is dropped. The redesign switch from #2477 is on main: `designFor("android")` answers redesigned, and the deck's grid is offered on both phones.
- `drawn_menus_opened` counts each drawn menu and confirmation card opened, by platform, never while browsing privately.
- On Android, drawn menus, the regular one and the Material You one, bring Fabric's hit regions up to date when their opening motion settles, like the search tray and the sheets. Slight finger movement could cancel a press on the scaled popup and leave it open instead of opening the link or Settings (#3463). Menu motion, ripple and row accessibility are unchanged. `drawn_menu_actions_chosen` counts final selections only, not submenu navigation or dismissal, and never counts private browsing.
- After the F4 and M3 pass on 6f1b5eae1: nothing sharp shows through a menu or confirmation. Menus frost what they float over where a frost source covers it (the deck, the start page), drawing their fill as a layer over the native frost, which paints over a view's own background; over a page, in sheets and in the tray, where nothing can be frosted, they are opaque #F8F6F7 / #504C4D, sampled to match iPhone's menus over the app. The confirmation card is opaque #F9F9F9 / #777777, as iPhone's reads. An overlay layer is kept until its close has played (the menu shrinking into its trigger in 200 ms, a long-press menu and its dim in 270 ms, the confirmation fading in 270 ms), and a new layer drops a closing one at once, so a confirmation opened from a menu row shows alone. A tap menu's corner sits exactly on its trigger's even inside the screen margin, a Settings picker lines its trailing edge up with the row's value, and a long-press menu with no room below ends 16 pt above the finger. RN 0.88 gives a row with `accessibilityRole="menuitem"` TalkBack's "menu item" role description (`ReactAccessibilityDelegate.setRole`); uiautomator's dump does not list role descriptions. Translate with Google stays the drawn centred dialog: iPhone shows the same component there. After the second pass (4d3e2f246): every menu that can sit over a page, the Reader or the Duo page is opaque, and `src/dev/menuSites.test.ts` lists every menu site with what it floats over, so a new one has to choose. A tap menu closes as iPhone's does: its rows fade within about five frames while the glass shrinks into the trigger's own size, from the trigger's corner, over 200 ms. A long-press menu that can't fit below ends 16 pt above the finger or above the pressed control when that is small (64 pt or less, like the tabs button), and the deck's menus stay above its bottom bar. On Android, RN's `setAccessibilityFocus` only sends a view-focused event, which doesn't move TalkBack, so after the third pass (dd6b6e5e9) focus goes through the module's own `focusView` (`AccessibilityModule.kt`: the view found by its React tag, then `ACTION_ACCESSIBILITY_FOCUS` once it is attached, laid out, visible and not under a view hiding its descendants, retried on the main thread for up to half a second; each request has an id the JS cancel revokes with `cancelFocus`, and the module drops every pending request when it is destroyed), a quarter second after the overlay lays out: onto a menu's first row, back onto the trigger when a menu closes without a choice, and onto a confirmation's heading. A long press with no touch point, as TalkBack and Switch Access send, places its menu from the pressed control. A tap menu's glass shrinks linearly into its trigger and is gone at 200 ms, its fade folded into the shrink's last frames. On Android, as with PopupMenu, Back dismisses a menu, so the menu's scrim takes no TalkBack focus (TalkBack once moved onto it after the first row); the confirmation's outside area does the same, and its buttons carry a Cancel action instead. A deck card, stack or grid, has a Tab Options action on Android that opens its menu from the card (the stack's menu follows the tab, not its place, so a tab closing meanwhile never moves it to the next one), and a Settings picker gives focus back to its row after a choice. Every focus request can be cancelled and checks again just before it lands, so the trigger's restore is dropped when the menu reopens, the trigger is turned off or goes away, or any newer overlay has opened, even one that has closed again; a restore already handed to the native side is revoked the moment that overlay opens. The native requests stop for good when the module is destroyed, its teardown run on the main thread. `src/dev/menuSites.test.ts` counts menu sites per file, every use of a registered menu opener (`components/ui/menuOpeners.ts`, confirmations included), each with its material.
- After the fifth phone pass (669e6dcc5): focus goes back to a trigger only once the overlay has uncovered the app, that is once the closing layer is removed and the app is readable again, plus a frame; the restore timed from the close let TalkBack land on `···` and then slip to the Space name a quarter second later. A layer goes when its own close animation reports it has finished, with a fallback 150 ms after its exit time. A tap menu's rows fade in four frames (67 ms) and its glass only in the last three (50 ms) of the 200 ms shrink, so the glass reaches the button's size before it fades. A confirmation gives TalkBack focus to its heading, one node reading title and message as AlertDialog's does, with no separate announcement, and Cancel is an action on the heading and on each button. A confirmation opened from a menu row hands focus back to that menu's trigger when it is cancelled (Back, a tap outside, the Cancel action), not when it is confirmed. A grid card's Tab Options gives focus back to the card itself, not to its menu's wrapper.
- After CodeRabbit's review of #2744: a suggestion's long-press menu in the search tray stays above the keyboard (its floor is the keyboard's top, from `keyboardTopFromBottom`, measured against the window, which the keyboard doesn't shrink on either phone). A card's menu whose tab goes while it is open closes and lets the deck go, so it is no longer shaded or hidden from TalkBack; a reorder keeps it. A confirmation opened straight from a Settings button (Clear Data, Restore Defaults, Remove This List, Stop Syncing) gives focus back to that button when cancelled, as one opened from a menu row does to the menu's trigger. Submenus nest: each opens over its parent and Back goes up one level at a time before the menu closes.
- After the sixth phone pass (f14475ee7): TalkBack sometimes took focus off a restored trigger about a frame after it landed and put it on the first header item. The app is already readable again the moment a layer starts closing (a closing layer counts as uncovered and hides itself), so TalkBack's own settling falls inside the close. A focus request retries natively until it lands (up to half a second, giving up before an attempt past that deadline), and a view that already holds TalkBack's focus counts as landed. A restore (to a menu's trigger, a deck card or a Settings button) goes through the module's `returnFocus`: every attempt, the first, each retry and one more 300 ms after it lands, focuses the target only while TalkBack's focus is free: on no view, on the window's first stop (the topmost visible view on screen with a label or a click action, the leftmost of those, or the rightmost in a right-to-left layout, where TalkBack's reset lands; on the deck that is Space, Personal, although the cards come first in the view tree), on a view inside a hidden or closing layer, or on the target already, which counts as landed. If any other visible node holds focus, including a link or text a page holds as a virtual node of its WebView's node provider, the user (or TalkBack restoring focus elsewhere) has moved on, and the request ends without focusing and without a second ask. Nothing is asked again if the first ask never landed. Phone pass 8 saw an unnarrowed second ask pull a user's move to Incognito back to `···` 6 times in 6; pass 9 saw the first ask itself do it 3 times in 7 when the user moved before or just after it landed, and a reset to Space, Personal left alone once because the first stop was then found in tree order (a deck card); the JS cancel drops that second ask too, so a reopen, a newer overlay or the opener going stop it. Phone pass 7 (ffff9e6fd) settled this: in 8 of 23 restores TalkBack itself moved focus to the first header item for one or two frames after the first ask, and the second ask brought it back every time, while a user swiping away within 300 ms of a restore is rare. Focus into a menu's first row or a confirmation's heading is asked for once, with no second ask. A tap menu's glass fades only in the last two frames (33 ms) of its 200 ms shrink.
- A stack card's Tab Options menu used to drop the card once it was measured, so the app asked for no focus after Back; the return to the card phone pass 5 saw came from TalkBack itself. The deck now keeps the card as the menu's opener and, after a close without a choice, gives focus back to it once the menu has gone, by the same path as every other restore (`useFocusReturn`), only while that card's tab is still in the deck and dropped by a reopen or a newer overlay. Each Tab Options request owns the menu only until a newer one is asked for, so a slow measurement can't replace a later card's menu, and a request from before the deck went away opens nothing when it comes back.
- The dark confirmation keeps iPhone's title and message colours (#FFFFFF, #C8C8C8; sampled as #FFFFFF and #C5C5C5) on a darker card (#484848, iPhone #797979) and pill (#555555, iPhone #959595), with a lighter red label (#FFB8B9, iPhone #FF9B9C), so the message reads at 5.5:1 and the 17-point label at 4.5:1; iPhone's own are 2.5:1 and 1.5:1. The light confirmation stays iPhone's, whose message is 2.7:1 on its card.
- Confirmations follow iPhone: where iPhone asks with SwiftUI's confirmation (Clear Browsing Data, Restore Default Filter Lists, Remove This List, Stop Syncing This Device) or UIKit's action sheet (Close All Tabs, Close Incognito Tabs, Delete All archived tabs), Android shows the drawn confirmation card; Translate with Google stays the drawn centred dialog with Cancel on both phones. A menu taller than the screen is cut to the safe area and scrolls, and it is measured while hidden, so it first shows where its rows fit and keeps to its side of the finger when a submenu's page is taller. A turn of the phone closes an open menu as UIKit's does (the keyboard does not). A chosen row runs at once, once, while the menu plays its close; TalkBack goes back to the control that opened the menu only when it closes without a choice. A page link's long press opens at the finger like every other long-press menu.
- Later on 2026-11-19 the owner asked for Android's own character instead of iPhone's glass ("we don't really want it to look like Apple Glass … have a solid background"). Android keeps the drawn menus' structure (placement on the trigger or at the finger, Back, tap outside, TalkBack, submenus as pages) and draws them as Material 3; iPhone's drawn menus and action sheet are unchanged. The Android values sit beside iPhone's in `menuLook`, `menuInk` (picked by platform), `materialDialogLook`, `materialDialogInk` and `materialMenuMotion`:
  - a menu is a solid surface (#F3EDF0 light; dark #1E1B1D with a 0.5 dp white 12 % edge, since a shadow doesn't show on the dark deck) with 16 dp corners and level-2 elevation, no frost or dim; 48 dp rows with one-line 16 sp labels at 16 dp, or at 52 dp beside a 24 dp icon slot; icons show only when every row has one (the owner, 2026-11-19: a lone icon, as on a card's Send to MacBook Pro, misaligns the menu), and a submenu page keeps the slot for its Back chevron; icons in on-surface-variant, a full-width ripple, groups split by an 8 dp gap with no line (the owner, 2026-11-19: the horizontal rules between groups read as clutter; headings and the order of actions stay), the check at the trailing edge, and M3 error red (#BA1A1A, #FFB4AB) for destructive rows;
  - it fades in and grows from 80 % over 250 ms (emphasized decelerate) from its trigger's corner, and fades out in 150 ms (emphasized accelerate) without shrinking. Replaced on 2026-11-20 by the iPhone's motion (below);
  - a confirmation is an M3 basic dialog: 24 dp from the screen edges up to 560 dp wide, 28 dp corners, 24 dp padding, a 24 sp title and 14 sp message, Cancel (on-surface-variant) and the action (Ardia's plum primary, or the error red when destructive) as right-aligned text buttons, over a 32 % black scrim; it fades and grows from 92 % in 250 ms and fades out in 150 ms (replaced on 2026-11-20 by the iPhone's: shown at once, fading out in 270 ms). Cancel is neutral because the dark theme's primary and error are both pale pinks.
  - Android's dark mode uses one near-black, #1E1B1D, for the chrome (the bars, Search Tabs and the round buttons, `chromeInk.dark.surface`, #000000 before), the menus and the dialogs, so nothing reads as a blacker black than its neighbour (the owner, 2026-11-19). iPhone's chrome stays #000000 where it isn't native glass.
  - Material You colours (the wallpaper palette and a Dynamic Colors switch, #2692 and Sai Charan's #2693) are a separate PR; these neutral surfaces are the fallback they would tint.
- Android draws every app icon from Google's Material Symbols Rounded, in the Material design and in the original one alike (the owner, 2026-11-24, after Sai Charan's report that the original design's icons looked rough and some Material ones meant the wrong thing). iPhone keeps SF Symbols. `Symbol` takes the artwork from `assets/material-symbols.json`, pinned at one revision of google/material-design-icons; the hand-drawn copies in `symbolPaths.ts` are only iPhone's fallback where SF Symbols can't load. Ardia's own four stay hand-drawn on Android too: the Incognito eyes (open and closed), the sidebar and the sparkle search. The Material You row is a paintbrush (`brush`, it used `swipe`), Default Browser and Open in Default Browser are `open_in_browser` (a compass before), Collapse Bottom Bar is `bottom_panel_close` and Enter Recovery Phrase is `password`. `scripts/material-symbols.test.mjs` fails when two symbols share artwork without being listed as meaning the same thing (glasses for Block Trackers, a computer for Mac mini and Mac Studio), when a mapped symbol has no artwork, or when artwork is left unused. There is nothing to count for this: no event changes.
- The rest of iPhone's deck and page parity comes to Android in the same PR (the owner, 2026-11-19: everything left except Material You):
  - the swipe up on the bottom bar carries the live page into its card and a card grows back into the page, on iPhone's thresholds and springs ("The swipe into the deck" under Deck speed); the tab view opens with the current card centred;
  - the Archive capsule comes back on every deck open until it is dismissed or an interval is picked, as on iPhone, where Compose marked it shown when it first offered it;
  - a swipe between tabs shows the space's own surface behind the pages (`PagerBackdrop`), where Android drew black. The dim over the leaving page stays black on both phones, and a history swipe inside a page already takes the profile's surface (`surfaceColor` on the page view);
  - a top pull on a page still refreshes it; nothing native changed.

### Android moves like the iPhone (the owner, 2026-11-20)

After the bottom bar's fold (4a844bcfb), the owner asked on the F4 for Android's animations to be the iPhone's
everywhere. Every motion value that was picked by platform now takes the iPhone's on both phones:

- the deck (`tabsMotion`): a card grows on the 0.18 s spring (Compose's 0.3), a released card settles on 0.26 s
  (0.3 at 0.9 damping), the deck scrolls to rest on 0.28 s (0.4), a gap closes on 0.22 s (0.4 at 0.8), the pager
  settles on 0.26 s (0.38), and the deck opens on SwiftUI's 190 ms arrive curve for scale and position together
  (Compose's 0.19 s and 0.3 s springs). Fades are 150 ms (200), a fly-away 160 ms (200), the bar's tone 200 ms (250),
  surfaces 150 ms (200);
- the search tray (`trayMotion`): it rises on SwiftUI's 360 ms rise curve (a 0.39 s spring), lands after 220 ms
  without a keyboard report (450), settles on 0.26 s (0.34 at 0.86), is dismissed on 0.14 s (0.32), a row press is
  0.16 s (0.2 at 0.7), the Incognito toggle 0.2 s (0.3 at 0.85), the dim 200 ms ease-out (300 ease-in-out) and the
  results 100 ms (140);
- the original design's progress bar fills in 150 ms (200), fades in 200 ms (250), advances in 300 ms (450) and shows after 100 ms (150);
  the bottom bar's load wash has its own values (`LOAD_WASH` in `lib/loadWash.ts`, below);
  a loading page's placeholder waits 250 ms and fades in over 150 ms (300 and 220);
- onboarding: a step slides 72 points on 300 ms of (0.05, 0.7, 0.1, 1) (60 dp on a 0.42 s spring at 0.9), the
  welcome rises on 360 ms after 50 ms (a 0.7 s spring at 0.7 after 100 ms), and Reduce Motion fades in 150 ms (200);
- drawn menus grow from their trigger's corner and shrink back into it as the iPhone's do (Material's 250 ms grow
  from 80 % and 150 ms fade are gone), on a 0.3 s spring that is now critically damped on both phones; a
  confirmation shows at once and fades out in 270 ms (Material's 250 ms grow from 92 % and 150 ms fade). The
  Material look, colours and layout stay;
- the swipe into the deck lands and returns on the iPhone's springs (a fixed 300 ms before);
- the voice screen's waveform bars ease to each new height over 100 ms, as on iPhone (Android jumped);
- natively (`PageGestures.kt`, `PageSettle`): a history swipe settles on a critically damped curve that lands in about
  220 ms, as UIKit's 0.22 s spring does (an ease-in-out 220 ms timing before), and pull to refresh settles on a
  critically damped 0.3 s spring (Compose's 0.3 s at 0.86, which overshot). On Android, the Material Refresh icon
  turns as you pull and gives way to a spinner while the page reloads. Completed loads stay recorded in page
  state, so even a reload that finishes during the pull animation dismisses the spinner. Watch
  `usage_counts.pull_refresh_timeouts` for pulls that reach the eight-second timeout.

### Shared phone motion (2026-12-12)

The search field grows out of the bar in about 200 ms with no bounce: the stage's `stageDeepen`, `stageOpenWiden`
and `stageOpenSpring` are critically damped 0.2 s springs on iPhone, and Android's tray arrives on a 0.2 s critically
damped spring and rises in 200 ms. On Android 13 and later the Glass search panel sits over a page on live dark glass
(`LookFrost` `glass`, which carries the Glass Clarity blur, veil and dim) in place of the flat dim, so nothing stacks
on the frost. Thin frost over a WebView defaults to a solid fill. Classic, Reduce Transparency and older Android keep
the dim layer alone.
iPhone docked search uses `SearchStageBackdrop`. The Start page keeps its 280 ms rise.
The deck entrance and drawn menus use critically damped springs with a 0.28 s response and overshoot clamping. Drawn menus close in 180 ms.
Sheets use a 0.34 or 0.36 s response to open and 0.28 s to close. Press release uses 0.22 s.
With Reduce Motion the browsing bar fades in place and the compact pill changes position without sliding.

Kept per platform on purpose: Remove animations snaps on Android (`reducedMotionMs`); Android opens a card in the
column layout through the deck card in Reanimated (`cardOpen`), because iPhone's opening card is a Core Animation
growth and the Android equivalent (`coveringCard`) is still behind the `ArdiaOpeningCard` lab flag, while both phones
open through the pulled card in the redesign; and the host pill stays mounted with its glass shown at once on Android,
which the bar's fold needs. No new telemetry: `deck_pulls_hitched` keeps watching the swipe into the deck, and
`card_opens_waited` the card opens.

### Page menu order

Reader, Find on Page, Copy Link and Share start in that order. After three uses, an action can move ahead of
less-used actions the next time the menu opens. Ties follow the original order. Material You keeps Find on Page
in its own row.

The page menu shows Summarize Page, Send to Device and Translate directly when available.
Android also shows Print and Add to Home screen here. On iPhone, those actions live in the Share sheet.
Site Settings stays last.

Below the quick action tiles, every row (Fill Password or Find on Page, Content Blockers, Open in App, Open in Default
Browser, Summarize Page, Send to Device, Translate, Print, Add to Home screen, Site Settings) sits in one continuous
rounded card with no gaps, divider lines or inner corners between rows (owner, 2026-12-13). The tiles stay their own
shapes above it. This holds for the iPhone's sheets, Android's Classic and Material You.

The local preference `pageMenu.actionUses` stores four counts in the order defined by `MENU_ACTIONS`.
Incognito tabs always use the default order and never update the counts.

### Android's Classic design is the iPhone's (the owner, 2026-11-30, #4985)

"I want the UI of Android to be fully similar to iPhone ... use Material icons and all but other things should be
same." In Classic, Android runs the iPhone's design everywhere; only the icons (Material Symbols in place of SF Symbols) and
Android's own system behaviour (Back, edge-to-edge insets, the share sheet, a row tap flipping a switch, the start bar
staying under the rising tray) differ.

- Android offers two interface styles in Settings › Appearance: Material 3 (Material You), the default, and Classic.
  Glass is iPhone's only: Android's Classic draws every chrome surface solid, with no Liquid Glass lens, and keeps
  the tab grid and custom themes. Loading the preferences (`parsePreferences`) moves a phone that had Glass to
  Material You and keeps a phone that chose Classic in Classic; after that only the person using the phone switches
  it. Choosing Classic writes `settings.interfaceStyle` `classic` and `settings.materialYou` `false` together.
- Drawn menus on Android take the iPhone's native context-menu look (`iPhoneMenuLook`: 250 wide, 30.5 radius, 17 pt
  labels, leading checks, glass, 9 pt divider bands with a rule inset 24), where they were Material's 16 radius solid
  menu. Confirmations are the iPhone's centred card, not a Material AlertDialog. With Material You on, menus are
  `MaterialMenu` and confirmations the Material dialog (`MaterialDialogCard` in `ActionSheet.tsx`), on the phone's
  scheme.
- Sheets have the iPhone's 36 × 5 grabber and 10 pt top gap; full sheets (Settings) start at the safe area with the
  display's bottom corners; the floating bar casts the iPhone's shadow; dark chrome is `#2C2C2E`; the hero button is
  63⅓ pt.
- `iPhoneOr` now forks only real platform behaviour: the card open path, the deck's screen corner read from the
  device and the start bar under the tray. Onboarding (28 pt titles, plain 56 pt rows and tips without icon tiles),
  a failed page's filled Try Again, the Incognito card header, the deck's card titles and Search Tabs placeholder take
  the iPhone's values on both.
- Still different, by surface: Settings is SwiftUI on iPhone and hand-built on Android, whose bar buttons are plain
  text and a chevron where iPhone has glass capsules; the page menu is SwiftUI on iPhone; text is Roboto on Android.

### Nested corners (the owner, 2026-11-30)

A rounded shape inside another takes the outer corner less the distance between them (inner radius + padding = outer
radius), on iPhone and Android alike. Derive it, never type it: `concentricRadius(outer, inset)` in `ui/tokens.ts`,
`Radius.concentric(outer, inset)` in Swift (`ArdiaDesign/Tokens.swift`) and Kotlin (`com.ardia.design.Radius`), and
`ContainerRelativeShape` inside a home-screen widget, whose corner the system picks. When the two insets differ, pass
the larger one. A full pill or circle that does not reach the corner keeps its own shape. Where it held a literal:

- the page menu's top card in the iPhone sheet and Android's floating sheet (38 less 12, 26); the floating sheet's
  bottom (the screen's corner less its 8 pt inset, `FLOATING_BOTTOM_RADIUS` in `Sheet.tsx`, was a fixed 50);
- the drawn menu's press pill (30.5 less 10 on Android, 16 less 6 on iPhone) and the menus' and confirmation card's
  frost inside their 0.5 and 0.33 pt rims; the confirmation card takes its own 31 corner, and its buttons 31 less
  17.6 (the larger of their 16.3 side and 17.6 bottom insets, so the gap never dips under either); the toast's tile (16 less 12); the search panel's last row and its scrub highlight when the panel rounds all
  four corners, on iPad and in the command bar (its radius less the 8 pt rows inset);
- the deck's From Your Mac badge (each card's corner less 10: 3 in the grid, 6 on the pile and Material cards, 10 on
  the arc); the Spaces banner wraps its Fix button (12 + 12, 24); the sync sketch's phone screen (22 less 4);
- the Search widget's field and mic (`ContainerRelativeShape` on iPhone; 26 less 16, 10 dp, on Android); the share
  sheet's action tiles (20 less 16, 4).

### Material You, a switch in Android Settings (the owner, 2026-11-20)

Material You turns the whole Android app, Settings included, to the Material You design
(the owner, 2026-11-25: "when Material You is selected shouldn't everything be Material You, the Settings also?"). It is
Android's default; Classic, the other interface style, keeps main's iPhone design with drawn menus. Settings has one structure in both designs
(the owner, 2026-11-25: "the settings in Material You should be same as the settings in normal Android, which will be
similar to iPhone"): the Sync card and iPhone's pane list on the root, the same pane pages with the same rows, and
the interface style picker and the Dynamic Colors switch only in Settings › Appearance. In Material You, the same pages are
drawn in Material: full screen, Material's app bar with Back or Close, Material rows, switches, radio rows and
colours, Material motion and Material Symbols. Material rows without an icon start their text at the row inset,
with no empty icon slot. It takes effect at once, with no relaunch: `useDesign()`
reads the `settings.materialYou` preference (`designFor(os, lab, materialYou)` in `lib/design.ts`), and
`followDesign` in `components/ui/design.tsx` re-applies the Spaces and Appearance design and starts following the
wallpaper palette when it turns on. iPhone never offers it. The design itself is our Material You branch of 17 to 18 Nov
(#2537, #2557) with Sai Charan's work from #2798 on top: the persistent bottom bar, the seamless search sheet,
Material Symbols, the dark Incognito and the Settings layout.

What the switch changes, and what it leaves alone:

- Menus and confirmations stay main's drawn ones in both designs, already Android's Material 3 look since 2026-11-19.
  The branch's native Material menus (`MenusModule`, `MaterialMenus.kt`) and their `native_menu_actions` count are not
  carried over: the owner turned down the native dropdowns on 2026-11-17, and main removed the module.
- Material Symbols replace Ardia's drawn symbols only while the switch is on (`Symbol` and `MaterialSymbol`); Ardia's
  eyes, closed eyes and Browse for Me glyph stay its own. The Compose screens (Settings UI, the share sheet, summary cards)
  keep main's `ArdiaSymbols`, and the app's window colours stay main's, so the launch backdrop is the same with the switch
  on or off.
- The deck keeps main's pull and standby pipeline with the switch on; the branch's deferred entrance picture and its
  cross-fading card pictures are not carried over, since main's deck parity replaced that path.
- Main's tests run on main's design; the Material tests turn the switch on with `withMaterialYou()` from the render
  harness.
- My Filters puts the keyboard away when it is left by its back arrow or unmounted, with Material You on only;
  main's design is left as it is.
- Spaces split the tabs with Material You on exactly as they do in main's design (`tabSpacesFor` answers for every
  design but the original), so the Material deck's Space switcher shows that Space's tabs.

With the switch on:

- Settings › Appearance › Dynamic Colors switches between the wallpaper palette and a custom color (2026-11-18). Turning it off shows the existing color picker; turning it on keeps the custom color saved. The choice is stored in `settings.dynamicColors`, applies immediately to the app, its menus and Incognito, and survives relaunches. Phones without a wallpaper palette use Ardia's fallback when enabled. Existing installs retain their current theme until the switch changes. Watch the existing `app_launched.material_colors` values for adoption; no new telemetry fields.
- Incognito start, search sheet and tab switcher use dark neutral backgrounds with the selected palette’s dark controls in both light and dark appearance (2026-11-18). They no longer invert the current scheme, which made dark-mode Incognito white. The page address field and tab-switcher search field use lighter neutral containers with light text and icons, and the native search capsule uses the palette’s highest container, so each stands apart from the background behind it. In light appearance, an Incognito page’s More options bar uses the light palette’s container, text and icons; in both appearances it shows the Incognito eyes beside the title. Incognito activity stays uncounted.
- The Material bottom bar is one 64 dp capsule, inset 16 dp from the sides and 8 dp above the navigation inset. The page extends behind it, with no full-width background band; touches outside the capsule reach the page. Scrolling down a page slides the capsule out below the bottom edge and scrolling up brings it back; Settings › Site Settings › Collapse Bottom Bar defaults on in Android’s Material design and keeps an explicit off choice. Tabs is on the left, search/address in the center, and add on the right. Hold Tabs for recent tabs, or hold the address for the page menu. In the tab switcher, the same capsule has Archive Tabs on the left, Search Tabs in the center and add on the right. Its 48 dp targets stay above the keyboard while filtering tabs. `Surfaces` mounts one `MaterialBottomBar` above the page and tab switcher. `isTabOverview` switches its controls without replacing the capsule. The page and deck controllers register their actions, page collapse, gestures and keyboard lift with the scoped `MaterialBarProvider`; neither screen nor its transition ghost mounts another bar. Search, fullscreen and overlays disable or hide this same instance. Watch `archive_bar_opened` (the Archive button, never while browsing privately) beside `search_tabs_opened` and `tabs_opened`, and `card_close_tapped` for the × on a deck card.
- Android's More options and search results use the same Material sheet and docked URL capsule. The docked bar supplies the fill and corners in both modes, including while the URL is editable. Tapping the URL in More options keeps the sheet and bar mounted, switches the body to search suggestions, and moves the bar as the keyboard opens. The existing URL or search query is selected for editing. Direct search uses the same sheet and moves the capsule up from the bottom bar. The Compose field keeps inline completion, clear, voice and Incognito controls inside the capsule. The sheet stays raised when the keyboard closes or becomes shorter, giving results more space. Turning the device resets the retained keyboard height when the width changes. Swipe up to expand the results, down to return to compact height, and down again to dismiss. Results can scroll independently after expansion. Remove animations skips the transition. Watch `search_sheet_expanded` against `searches`, and `site_settings_sheet_expanded` against `site_settings_sheet_opened` for the address bar menu pulled to full screen; none counts Incognito.
- Android's browser bottom sheets, including New Tab, the page menu, Library, Archive and Spaces, share a centered 640 dp width cap on wide windows. At 600 dp and up, the minimum side gutter is 8 dp in Classic and 16 dp in Material 3, plus the safe-area insets. Expanding a sheet keeps that width. Full-height sheets leave a gap below the status bar, with Material 3 search giving the keyboard priority when space is tight. Pinned sites in search use the sheet's width for their columns. Settings and sheets opened from Settings keep their own layout.
- The Material search field uses the same Incognito eyes as the regular design. They look down when Incognito is active. Watch the existing `tray_incognito_switches` count for successful switches.
- Android Material Find dismissal uses the sheet's predictive Back handler and ends Find when the keyboard hides, restoring the bottom bar in the same transition. Material sheet rows and bar buttons use Gesture Handler Pressable because the synchronous Reanimated props path moves native views without updating Fabric hit testing. Watch `find_closed_bar` against `find_opened_bar` (counted in both designs, once per non-private find), and `material_back_swiped` for back swipes out of Material sheets, dialogs and the library.

Watch `material_you_turned_on` and `material_you_turned_off` in `usage_counts` for how many testers try it and how many
go back, and `app_launched.material_colors` (`not_material` while it is off) for how many keep it on.

### Android motion and menu follow-up

Settings keeps one container and one scroll view when Material You changes (#3559). `FullSheet` hosts Settings in
both designs: with Material You on it presents it full screen (`fullScreenSheet`: no top gap, no corners, no drag,
a shared-axis fade in and out), with the medium top app bar (`mediumAppBar` on the root page, the collapsing
`MaterialMediumTitle`) and the header fill that changes once the list scrolls (`materialAppBarFill`: surfaceContainer
at rest, surfaceContainerHigh scrolled), as the owner's design of 2026-11-20 (#2901) has it; with it off it is the
usual sheet. Flipping the switch changes that frame in place, so the sheet doesn't slide up again, the scroll position
stays and TalkBack focus returns to the switch: the Appearance page stays open, redrawn in the other design, and
the replacement switch is scrolled into view and focused (`useMaterialYouSwitch` in `materialYouSwitch.ts`). The covered browser follows at lower render priority, open menus keep
their opening design through dismissal, and a scroll event from an earlier opening of Settings never reaches the new
one's scroll memory or the sheet's drag guard. Watch the existing `material_you_turned_on`, `material_you_turned_off`
and drawn-menu usage counts; no new telemetry fields are sent.

- Android Settings subpages change instantly on push and Back. The top-level Settings sheet opens and dismisses
  with its own motion. With Material You on, Settings is full screen with a Close button in its medium top app bar.
- At 840 dp of usable Android window width, Settings gives the category list 40% of the usable width from the leading safe-area edge and shows General by default in the right pane. The selected page is centered in the remaining 60%, with a 960 dp cap on the detail content. The category list stays visible while nested pages open on the right, and choosing another category replaces the right-pane history (unless an editor has unapplied changes). A narrower window shows the current destination in one centered column at most 640 dp wide, returning to the category list if Settings was still on its default root state. Widening the window again highlights the category for the current page.
- The Material tab switcher header is transparent, including in Incognito. The Tabs title and Space name use Material's 16 sp title style. The tab switcher still uses the existing `tabs_opened` count for new tabs.
- With no open tabs, both Android designs show the same Ardia app icon on Start. Tap it to open Search. Sync
  setup is available in Settings. Watch `start_logo_taps` in `usage_counts` for how often people use the logo to
  start a search. Incognito taps are excluded.
- The deck's ··· menu has one row height throughout on Android, including when sync and recently closed tabs add
  actions. iPhone keeps its native menu sections.
- After an Android swipe into the deck, the landing or return runs on the UI thread on the iPhone's springs (0.34 s to land,
  0.28 s back, no bounce; a fixed 300 ms timing until 2026-11-20). The live page still follows the finger and remains
  visible until its card can take over.
- Android Settings uses General, Search, Tabs, Privacy, Experimental and About groups (iPhone moved to the Mac's panes on 2026-11-23).
  The page menu opens History, Bookmarks and Downloads in Android's Library sheet using the same entries
  and file actions as iPhone. Android still uses its default-browser role and summary provider choices.
- Watch Android's `deck_pulls_hitched` alongside swipe opens and returns, and `library_opened` for access to
  the new Library destinations.



- One design on both phones: Android takes main's iPhone redesign too ("the same look on Android and iPhone … keep one design, not two"). Plan: flip Android to the redesign, run both suites and an Android phone pass, then delete the classic design and its tests in one commit, so there is never a third state. Where a platform has a native element it uses its own: on iPhone the system context menus with lift and blur and the action sheets, behind one JavaScript component. Android draws its menus instead ("Decided by the owner (2026-11-19)"). Android's native needs for the redesign are with the Android agent:
  - Done: Print (7b4330166), the sync-cycle flag (c095acaec), and the site permissions kept, listed and revoked (91d934628).
  - Done: the Downloads list, with preview, share and delete, refusing anything outside the app's own files in Download/ (76285c87c).
  - Done: `Glass` with Classic, its shapes, tint and `shown` fade, and the Mac's synced look (045dea52d). Since 2026-11-23 it is Android's default glass, with a Liquid Glass lens and rim light on Android 13 and later (the owner: "port liquid-dom and add liquid glass for Android as well; switch the native liquid glass placeholder"); see "Liquid Glass on Android". The lab flag `ArdiaNativeGlass` is gone; `ArdiaFlatGlass` turns the lens and rim off, for comparison. Since #3949 every surface iPhone draws as glass refracts on Android 13+, the page bar over the live page included; `ArdiaGlassOverPage` is gone.
  - Done: the page under the bar, Android's way: the page stops at the bars and the page view paints the bands they cover in the bars' own colours, from iPhone's `obscuredInsets` and a new `obscuredColors` (177dfa936; "Deliberately different").
  - Done: every toolkit piece iPhone's Expo UI screens name, in Compose (ddec03ae1): `SettingsShortcuts`, `SpaceTitle`, `SpacePageDots`, `GlassCircleButton`, `PinnedTiles`, `FullScreenCover` and `FilterTextEditor`, the `spaceBackdrop`, `minListRowHeight` and `navigationBarBackButtonHidden` modifiers, and `spaceMenuSymbol`, `spaceSymbol` and `spaceColor`.
  - Undone: Android's own menus and confirmations behind `MenuTrigger` and `confirmInSheet`, a PopupMenu and an AlertDialog (e42837edd), were removed with the owner's decision of 2026-11-19; Android draws its menus and action sheets.
  - Done: the deck's grid on Android, picked in Settings › Appearance › Tabs as on iPhone; `deckGridOffered()` is gone.
  - The page under the bar has no Android counterpart: WebView has no `obscuredContentInsets`, nor any public way to lay fixed footers or the scroll end above an overlay; WebView 140+ only feeds `env(safe-area-inset-*)` to `viewport-fit=cover` pages. The recommendation awaiting the owner: the page stops at the bar's top, and the band under the glass bar takes the page's bottom tone.
- The sync demo gets tabs of its own, kept in memory, and never touches the tester's real tabs. Built: a launch with `ArdiaDemo`, `com.ardia.phone.SYNC_DEMO` or `-ArdiaSyncDemo` runs on an in-memory store seeded from `demoSeed` (eight open tabs with Sintra selected, four archived, seven visits), chosen in one place (`tabDatabase()`). Every tab change goes there: open, close, select, archive, page updates, pictures, scroll positions, received tabs, Move to Space, Close All, remembered page tones and history. It never touches the real tabs, saved states, archive or history, never deletes a real tab's picture or saved page, and doesn't apply the Mac's inbox, so sent tabs wait for the next real launch; usage counts aren't kept. At the next launch without the demo the real tabs are exactly as they were. Still shared with the real app in a sync-demo launch: settings, kept links, the telemetry consent, and the engine's website data (Clear Browsing Data in the demo clears it).
- Default Browser: Apple's web-browser entitlement is requested; the iPhone code stays ready to switch on when it is granted. On Android, Default Browser is offered by default (the role prompt), in onboarding and Settings.

- Switching tabs on Android (2026-11-22, a Discord tester: "switching tabs is still fucked, and there seems no easy gesture to switch tabs, unlike the back and forward navigation"). Measured on the F4 with the 1.0.2 code (f5d6f11), 120 fps recordings:
  - The switch waited for the pager's spring to stop completely, about 400 ms after the card had visibly landed: the bar kept the old address and the page didn't answer touches. The pager now lands once the card is within 6 points of its place (`landedNear`, `landsEarly`), about 0.25 s into the 0.26 s critical spring instead of 0.4 s or more, and the arriving card eases the last few points over 90 ms; on Android only.
  - At the switch one frame showed the wrong tab (the tab two over) or the bare backdrop: the pager's offset was reset in an effect after React had already drawn the new tab's neighbours at the old offset. The reset is a layout effect now, and on Android the card the finger brought in stays on top as the arrival (`PagerNeighbour` with side 0, the same instance, keyed by tab) until the page reports its first draw, when the page view hides it in that frame (`ARRIVAL_COVER_ID`, the deck's cover hand-over), at most 400 ms.
  - The page cover then drew the tab's picture one status bar too high for 13 frames and crossfaded it away over 180 ms, so the page jumped. An arrival over a live, loaded page skips that cover (`arrivalCovers`).
  - Finding it: the first time a page has a neighbour, Android plays a one-time hint, the page peeking 56 points toward the next tab and springing back with a toast, "Swipe the bar sideways to switch tabs", once the page has loaded (`tabSwipeHint.ts`, `tabs.swipeHintShown`; with Reduce Motion only the toast shows; it never shows to someone who has already swiped). Chrome for Android has the same sideways swipe on its toolbar with no hint. Watch `tabs_bar_swiped` and `tab_swipe_hints_shown`.
- The owner's tabs pass on a real iPhone (2026-11-17, first built on main's SwiftUI app in 24c1ade07 on `ios-browse-for-me`), in the Expo app:
  - The browsing bar keeps its tabs button (the owner, 2026-11-18: "we should keep the left button coz it look weird"), with its tap and its recent-tabs menu. A swipe up on the bar, once it passes 22 points, is a second way into the deck, from the button, the address or the plus (`barSwipeUp` in `BrowsingScreen.tsx`, `deck_bar_swipes`). On both phones the page follows the finger into its card ("The swipe into the deck" under Deck speed); Android's bar used to open the deck at once. The column layouts keep their tabs button and have no swipe.
  - A space with no icon shows its name alone, with no initial in a circle, everywhere its title is drawn: the deck's header, the start page and the Spaces sheet's header (build 19, the owner on the sheet's "D Default": "why the spaces one has icon left to it? Doesn't make sense"). A space with a symbol or an emoji keeps it beside the name. The space menus' fallback symbol is `<letter>.square.fill`, then `square.fill`.
  - The deck is the stack; Grid is a choice in Settings › Appearance › Tabs ("How your open tabs are laid out. Swipe up on the bottom bar to see them."), iPhone only. The deck's bars have no grid button.
  - The tabs button with one tab open draws its card upright-ish (−4°) in the same 20 × 26 tile box the pair uses, so it sits centred in the circle; it used to hang off the circle's centre because the lone card had no box around it in the glass button's glyph layer (build 16, the owner: "one tab looks bad in the left button"). Android's original bar centred the lone card already, and the box lands it on the same pixels.
  - The deck's bottom bar has a 48-point Incognito switch 24 points from the left edge; with sync on, Spaces takes that place and the switch is a 44-point circle in the header beside the `···` (#4551). It draws Arc Search-style
    eyes, open when off and closed when on. The selected fill covers the whole circle, white in dark mode and the
    Incognito card colour in light mode. The browsing bar draws the same glyph during a pull into the deck. The
    pill, cards, Duo controls, search field, address bar and Incognito menus use the thin specs.
    VoiceOver reads the switch's name, state and hint. One tap opens the Incognito deck and the plus opens private
    tabs there. A second tap restores the regular deck and its scroll position. Closing the last Incognito card
    leaves the Incognito deck open. The Archive capsule and Open Archive stay on the regular side. Android's
    standard deck keeps regular and private tabs together. Watch `deck_incognito_switches` for use.
  - Start, browsing and the tab deck share the iPhone bottom bar inset. On any iPhone with rounded display corners
    (`ROUNDED_PHONE_BAR`) the 48 pt controls sit 15 pt above the bottom edge, inside the home indicator's inset as
    Safari's bar does, and 20 pt from the sides with 8 pt gaps; square-cornered iPhones and iPads keep an even
    16 pt. The address capsule shows a magnifier on the left, the page's domain centred between it and the `···`,
    and the tabs button shows the tab count (up to 99+). Android keeps its bar 4 pt above the gesture handle or 8 pt
    above the buttons. The glass container uses the same gap so the controls stay separate at
    rest. Search Tabs and its temporary label during a pull use the address field’s icon and text offsets.
    The deck header and Android deck keep their 16 pt inset. Watch `deck_bar_swipes` and `deck_bar_swipes_returned`.
  - Closing a card has no dust cloud. The card flies off the top on main's `flyAway` spring (response 0.32, no bounce), starting at the flick's speed, and the cards after it close the gap in the same frames: the order drops the card at once and a leaving record (`DeckLeave` in `lib/deckGeometry.ts`, timed by one UI-thread clock) draws it until it is off the screen. Closing the last tab lets the card leave before the start screen comes. With Reduce Motion the card fades where it is.

- Find on Page on iPhone is WebKit's own find panel (`UIFindInteraction`), as main's SwiftUI app has, decided from the side-by-side screenshots in `/tmp/ardia-phone-shots/find-on-page/`. The app's own find bar stays for Android, and on iPhone behind the launch switch `-ArdiaAppFind YES` for comparison. `find_opened_system` and `find_opened_bar` count which one opens.

### Waiting on the owner

- Bookmarks in iPhone Spaces: kept (today), or dropped on iPhone as SwiftUI's Spaces has none.
- Reset › Connect Again: acknowledges the reset first on both phones (today), or goes straight on to connecting on iPhone as SwiftUI does.
- A question about iCloud on Android, which the owner is still clarifying; nothing to act on yet.

### For the owner to check by eye

- The deck's moving backdrop beside the old app's.

### Needs only JavaScript

Nothing left (2026-11-15).

### Needs native code on Android

Checked against the log on 2026-11-15. In, and used by the app: the fade view's Android half (4e12b293d); Start
Without Them (248b3f68a, with Compose's per-site settings in 1b33e2c47 and 191db304a); sync connect picking the
folder first (619ede040 on Android, `pickFolder` on iPhone); the launch arguments (4e6ea841a); the keyboard's
target height as its animation starts (5bf60a7fa); the onboarding step across a recreated activity (82d93e298).
Inline completion is in and waits on a phone (the checklist below). Since then, in and waiting on a phone (tester steps 56 to 61): site permissions asking Android first (610f0578d), pull to refresh on Compose's spring and accent with the profile's surface behind a swipe (397f87ce4, fbefd2967), the pager's display corner (9e3bc50f9, 080cb4000), the widgets' Color (9a1014d1f, 35f46a55d), the bar thumbnail taken on the way out (14bbb3d2f; the lag was the 700 ms settle delay), the share sheet with Send to Your Mac (d2ecc1416, its sends counted through 48ce2cb87) and the tray's predictive back (76f0509d3, a1da434a0). What is left:

- Release builds use R8 by default since sync20b (98684363b; `build-apk --no-r8` for the control): 90.1 to 57.6 MB with arm64-v8a and x86_64, both Expo builds; arm64-v8a only it is 38.9 MB (8af216ccb; "Size on Android" has the parts and the Compose release beside them). sync19-r8 passed the F4 with nothing failing on the shrunk build only, and the upgrade pair is built with it.
- At `81776f4d5`, on the POCO M3 Pro (Android 13, MIUI 14.0.6), enabling Gestures under Settings › Additional settings › Full screen display worked. Back from either edge first hid the keyboard, then closed the tray. Menus, submenus, confirmations and Settings also handled Back from both edges. On a Pixel 9 emulator (Android 15), the tray moved with the swipe before closing. The M3 closes the tray on release, as expected on Android 13.

### The iPhone redesign

Since the merge of main, the reference for iPhone is the SwiftUI app on main, redesigned in a2cf29dac (bar, tabs, page menu, Settings, spaces) and d199b885c (motion). It was built as one design variant chosen in one place, the new design on iPhone and Compose's on Android; on 2026-11-15 the owner decided Android takes it too, so the variant goes once Android has passed on a phone ("Decided by the owner"). No scattered platform checks.

What main changed, by screen:
- Page bar: three glass pieces instead of the tinted strip. A 48 pt tab-stack circle, an address capsule (favicon or Not Secure, the host, a `···` page menu button) and a 48 pt plus, 8 pt apart, 12 pt from the sides in main's SwiftUI app (24 pt in the Expo app since build 13's feedback, `chromeLayout.barSideInset`), their bottom 21.5 pt above the edge. Only the pieces take touches; no press scale (`BarControls.swift`, `BrowseTokens.swift`).
- Page view: the page runs full screen under the bar, with `obscuredContentInsets` (top safe area, bottom 75) so fixed footers sit above the bar (33e8709be, ecdeaefc3). Collapse Bottom Bar shrinks the bar to a 30 pt host pill instead of hiding it; Find and the search panel hide it until the keyboard has gone (`BottomBarVisibility`, 53f7bece6).
- Page menu: word rows without icons, icon-only Reader, Copy Link and Share capsules, new Print, History, Bookmarks, Downloads and Site Settings rows, Open in Default Browser on its own (`ToolbarSheet.swift`, `Menu/`).
- Library: one History, Bookmarks and Downloads sheet; opened from the address bar's download slot (ring, check or warning) it shows Downloads alone: running downloads first with Cancel, then failed ones with their reason and Retry ("Toasts", #4721). History merges this phone's visits with the current space's synced history and remembers deletions per space (`Library/`, `HistoryTimeline.swift`, 68440816a, 6cf89268b).
- Site permissions: camera, microphone and location answers are saved per site and listed and revocable in Site Settings (`SitePermissions.swift`). The Expo iPhone saves and lists them the same way since 942dc45df.
- Deck: header with the space switcher, an Incognito pill and a `···` menu (Archive, Spaces, New Incognito Tab, Reopen, Close All, Settings); bottom bar of a grid button, Search Tabs and plus (the Expo app's has the Incognito switch where the grid button was, or with sync on Spaces there and the switch where main's Incognito pill is, #4551); a grid view; a slim Archive capsule under the header; cards about 24 pt lower (`TabSwitcherView.swift`, `DeckChrome.swift`, `TabGridView.swift`, `TabsTokens.swift`, `TabsDeckGeometry.swift`).
- Start page: no logo; the space switcher at 0.44 of the height, the space's pinned tiles (4 a row, icon only) and page dots; a sideways swipe changes space. In light mode a themed backdrop gets a 34% white veil (`SearchHomeView.swift`, `PinnedTiles.swift`, `ProfileBackdrop.themeVeil`).
- Tray: a floating glass panel, 8 pt in from the sides and above the keyboard, radius concentric with the field (its inset plus half its height: 9 pt in plus half the 47.5 pt field, 32.75, in SwiftUI; the Expo app derives it the same way from its own field, `searchPanelRadius`); a submitted search lifts it 120 pt and fades it (`SearchTrayHost.swift`).
- Spaces: tabs belong to one Mac space; the deck, the tab swipe and Switch to Tab show the current space's tabs, and the app takes its colour (`TabSpaces.swift`). The Spaces sheet gets the switcher and page dots.
- Settings: an Appearance page (colour, Glass or Classic, Light or Dark, each able to match the Mac through the synced `look`); row icons dropped (`AppearancePage.swift`, `InterfaceStyle.swift`, `SyncedLook`).
- Onboarding: 28 pt bold titles, capsule buttons, rows and tips without icons, faster steps.
- Look and motion: every glass surface goes through `chromeSurface`, so Classic and Reduce Transparency work everywhere; toasts are a near-opaque card that follows Light and Dark (#4721). Motion is two to three times faster with nothing bouncing (deck open 190 ms, card open spring 0.18); the tab swipe settles over the space's colour.
- Not applicable: the iPhone Duo layouts; widgets, extensions, intents and Spotlight (already in step).

Against the old reference, everything was wired and re-checked on the simulator beside the SwiftUI app (2fbd950ca, dd36012eb): the deck bar on `Glass`, `FadeView`, the system Paste, Default Browser, Open in Background, VoiceOver names, Clear Browsing Data by range, the card handover.

**Audit against main, 2026-11-16** (the iPhone agent, one iPhone 17 Pro lease). Main's SwiftUI app (the ad hoc
Release build of `apps/ios`, which matches `main`) beside a build of head (6cbc6e048), in light and dark, with demo
data. Screens were reached through each app's own UI and the `-ArdiaDemo` / `Browse*` switches. Main reads
`-ArdiaOpenSheet` and `-ArdiaOpenSettings` only in Debug builds, so its sheets were opened by hand. Inventory of
main's screens: an Explore pass over `apps/ios/App`. Pairs (Expo left, main right):
`/tmp/ardia-phone-shots/iphone-audit/pairs/`. Second pass at a1973a86e, light, with typing for real: `iphone-audit/r-e-light/` (Expo),
`r-m-light/` (main), pairs in `pairs2/`, the deck-glass experiments in `glassexp/`.

Status:
- **match**: seen side by side today, light and dark, no difference worth a line.
- **different**: with what.
- **missing**: in main, not in Expo.
- **deliberate**: different on purpose, with whose decision.
- **not seen**: not compared in frames today.

Owner: **screens** (JS), **iPhone** (native), **decision** (needs the owner).

| Area | Screen or state | Status | What | Owner |
| --- | --- | --- | --- | --- |
| Onboarding | Welcome | match | Main's 28 pt title, 17 pt subtitle and capsule button; main's rise, 911cbb80b | |
| Onboarding | Blocking | match | Plain toggle rows on main's card, main's spacing and capsule, 911cbb80b | |
| Onboarding | Sync step | not seen | Art centred as main's (911cbb80b); our demo shows the connected state, main's the connect buttons | screens |
| Onboarding | All set | match | Plain tip rows on main's card, 911cbb80b | |
| Onboarding | All set: usage-stats toggle | deliberate | Expo only; consent is asked where sharing is described (telemetry rule) | owner's rule |
| Onboarding | Default browser step | match | Seen 2026-11-17 with `-ArdiaOnboarding YES` on a fresh install of each: both walk the same four steps (welcome, blocking, sync, tips) into the app, and no step, row or text names a default browser; the code stays off without Apple's entitlement and nothing breaks (`unseen/onboarding-{ours,ref}/`) | |
| Start page | Header, dots, bar | match | | |
| Start page | Space name | deliberate | A title with no chevron and no menu; the dots and the swipe change space, and VoiceOver or TalkBack adjusts the dots. The SwiftUI reference's name opens a menu of the spaces (#2466) | owner's call, 2026-11-18 |
| Start page | Pinned tiles | match | Tiles draw main's SF Symbols (Calendar, folders) at main's sizes, d09343dba | |
| Start page | No spaces, sync off (invitation) | match | The Sync With Your Mac capsule alone, same place and size (`r-e-light`/`r-m-light`/invitation) | |
| Search panel | Empty, recent searches | match | Main's source lists recent searches and the Mac's tabs, no open tab (the audit's SwiftUI row is a Mac tab); rows now refresh live with sync, 2fd28bbe5 | |
| Search panel | Typing | match | Typed for real: app completes to apple.com as main's; main's row and field measures, no glyph before Switch to Tab, 2fd28bbe5. The Incognito toggle is the address bar's thin specs (`eyeglassesThin`, 26 pt) inside the field, where main draws SF `eyeglasses` at 17 semibold; see "Deliberately different" | owner |
| Search panel | Incognito | match | Same panel; the field asks for the dark keyboard in Incognito as main's does (6f1653513 native, the panel passes it since this change) | |
| Search panel | Classic in Incognito, through the morph | match | Seen 2026-11-17 on the iPhone 18 Pro at 006f1afa3 beside main set to Classic by hand: both grow the dark Incognito pill into the same solid dark Classic panel and fold it back into the pill with no tint change (`pr-2184/search-classic-incognito-open.png`, `-close.png`). At rest ours shows the red lock where main shows its eyeglasses: our bar puts not secure before private, and main's frame has no not-secure state on loopback | |
| Search panel | Landed pill on a real site | match | A dim-tap close on en.wikipedia.org at 006f1afa3: the landed pill is whole (favicon, host, `···`) from the first frame it shows. The favicon-only pill for about 20 frames seen on an earlier build (stage-9, 6d88e1c95 plus one native line) doesn't reproduce at head | |
| Search panel | Voice | match | Seen beside main on the iPhone 17 Pro: the same two prompts (speech recognition, then microphone, main's wording), Listening…, "couldn't hear anything" with Try Again, and Cancel, which brings the field back focused with the keyboard up in both (seen again at 006f1afa3; an earlier build left it down). The simulator has no audio, so a spoken search is unheard (`unseen/voice-*.png`, `unseen/ref-voice-*.png`, `unseen/voice-cancel-stage10.png`) | |
| Search panel | Open and close morph (main's PR #2010, e945077b6) | partly | Recorded 2026-11-16 on the iPhone 18 Pro beside main, one still localhost page, stage-4.app (`search-stage-18pro/{open,close,drag,go}-pair.png`). Open stills match: the address selected whole, its start shown, the site row then the typed-address row (363e43f41). Cancel into the pill: level within a frame, the face carrying its whole label (b861cd01e) and the bar back whole. Pull-down: the motion is level (616 ms both), but main folds the panel into the pill at the end and ours fades it in place; the JS sends `morph` with the pull's velocity, so the fold is the native close's (iPhone). Go: main holds the panel about 370 ms before departing up, ours about 170 ms; the JS blurs and closes in one tick, so this too is the native depart's. Open: ours sits about five frames before the panel moves, where main's face rises with the keyboard from the second frame; the native start now waits for the content's layout (e4b1e1739) and the field's late focus is traced by the iPhone agent | screens, iPhone |
| Search panel | Morph: the open's start | match | Seen 2026-11-17 on the iPhone 17 Pro beside main (`stage/{ref,hold2}-open/zoom.png`, the first 24 frames from the tap): the pill lifts off the bar carrying its face, the card deepens behind it with the field's capsule in view, the face fades at frame 17 (main's 16), the field's text at 19 (18) and the rows at 21 (21). Our field had come in about 15 frames sooner: the focus raises the keyboard inside the stage's start, so the reveal fired a turn after the lens opened; the stage now holds it 0.25 s after the unfold, and the reveal covers the field's contents, not its capsule, as main's text field does. At load 15 the keyboard came at frame 9 in both; at load 13 earlier it was late (content laid out 186 ms after the tap, field focused at 661 ms) | iPhone |
| Search panel | Morph: dim tap back into the pill | different | The panel folds down on the keyboard's curve into the pill as main's (`stage/{ref,ours}-dim/strip.png`, 2026-11-17). After it lands, our pill shows only its favicon for about 20 frames before the label comes back; main's pill is whole at once | screens |
| Search panel | Morph: pull-down | match | Both follow the finger with the held lift, fade their contents and fold into the pill from where the finger left them, since 6d88e1c95 (`stage/{ref,ours}-drag/strip.png`) | |
| Search panel | VoiceOver while open | match | Only `SearchStageView` sets `accessibilityViewIsModal = isShown` (never `panel`), so the page and bar stay hidden while VoiceOver navigates across Close Search (`trayDim`), pinned tiles and suggestion rows (`trayDocked`), and the docked field, Clear Text, Voice Search and Incognito controls (`panel`), then the keyboard | |
| Search panel | Reopen while closing | match | A tap on the control the panel is folding into reaches it (the stage lets touches through inside the anchor while it closes), and the stage starts the new open from the fold's shown frame and corner radius instead of dropping it and starting again from the button (`StageMorph.shownShape`, `StageEmergence(pill:pillRadius:)`). Every open starts its ending as a cancel, so a close after an earlier Go no longer departs | screens, iPhone |
| Bar | Side buttons and capsule around the search panel | match | Seen 2026-11-16 in the cancel strip beside main: the capsule hides as the panel takes it and comes back whole after the landing; the side buttons shrink, slide out and spring back, and their glass draws all the way through, since no ancestor of the glass fades (each Glass takes its own `shown`, the glyphs fade) | |
| Page | Page with bar, secure | match | | |
| Page | Not secure | deliberate | The owner's decision, 16 Nov 2026: a red open lock in the site icon's slot replaces main's orange "Not Secure" (see "Deliberately different"); the port is dropped as main's, and a screen reader still hears "Not Secure" | owner |
| Page | Private | match | Same page and bar with the Incognito glasses: a search from the panel with Incognito on shows the glasses before google.com in the pill, light bar, in both (`unseen/incognito-page.png`, `unseen/ref-incognito-page.png`, 2026-11-17) | |
| Page | Loading | match | Main's centred placeholder (44 pt icon, 17 pt semibold title, host), its theme-colour and title rules, 250 ms wait then 150 ms fade | |
| Page | Failure | match | Main's filled Try Again capsule, 50 pt, and the icon at main's size | |
| Page | Page dialogs | match | On iPhone a page's alert, confirm, prompt and sign-in are the system's own (`Alert.alert`, `Alert.prompt` with plain-text or login-password) and a file input's choices the system action sheet, as main's are: the glass alert with a full-width OK capsule, seen on the simulator (`dialogs/`). Android keeps the drawn dialog | |
| Page | Collapsed bar (host pill) | match | Main's glass host pill on scroll down, tap or scroll up to expand, 3fa565c4f | |
| Page | Tabs button menu | match | Main's BarControls: up to eight recent tabs, a divider, Close Tab; Previous and Next Tab are its VoiceOver actions, not menu items. Ours is the system menu with the same items. Since the owner's tabs pass a swipe up on the bar also opens the deck | |
| Page | Find on Page | match by decision | The system find navigator by default since ec6f9bc52 | |
| Page menu | Rows and groups | match | The sheet now reaches the safe top as main's large detent does, and rows land at main's places; the action glyphs are main's size; Open in Default Browser shows, as main's does, only when Ardia can ask to be the default and isn't (hidden in builds without the entitlement) | |
| Page menu | History, Bookmarks, Downloads rows | match | Main's group after Find, Send and Print, opening the Library sheet | |
| Page menu | Translate | match | Main's #2259: the first Translate asks "Translate with Google?", the answer stands, and the row then names the remembered language. Seen on the iPhone 17 at e3be236e1: the question once, then "Translate to English" going straight to translate.goog; an Incognito tab always asks (`ports/06-translate-ask.png`, `08-menu-second.png`). Android has the same through its own `PageTranslation.kt` | |
| Reader | Article | match | | |
| Reader | Top buttons | match | Main's glass circle (textformat.size, label colour) and glass Done capsule, 16 pt from each side; the lead image's 12 pt corners | |
| Deck | Cards, Archive capsule, tab strip | match | The Archive capsule comes back on every deck open until it is dismissed or an interval is picked, as main's `hasShownArchiveCard`, on both phones (Android used to keep Compose's once-on-offer); the Search Tabs placeholder is the system's placeholder tone, within 3 levels of main's in light and dark (`glass-five/grid2.png`) | |
| Deck | `···` and bottom bar (Search Tabs, plus; the grid button moved to Settings in the owner's tabs pass) | match | Glass on all four on every open: no fading parent, Glass's shown, glyphs fade, 34c24a317. Seen at 40fb184e1 over five deck opens in a row, in light and in dark, beside main's: all four surfaces drawn on every open (`glass-five/grid.png`) | |
| Deck | `···` menu | match | The system menu with main's items, place and glass (22045b612); the button's glass since 34c24a317. Reopen Closed Tab follows the same undo rule as main's (archiving and closing are undoable); a fresh demo lacks it only because main's demo seed archives through `archive()`, which fills the undo stack, and ours writes the archived pages straight to the database | |
| Deck | Grid view | match | Main's grid (adaptive columns, title row with close, selected edge, card menu, cross-fade, remembered). It opens centred on the selected tab as laid out (measured cell, viewport and content, one scroll), so its rows sit where main's do on the simulator; the bar's Show as Stack glyph is main's `square.stack`, within 1 pt | screens |
| Deck | Card menu | match | System menu over the lifted card: Copy Link, Share, Send to MacBook Pro, Pin to Mac, Move to Space, Close Tab | |
| Deck | Close | deliberate | The owner's tabs pass: no dust cloud. The closed card flies off the top on a 0.32 s critically damped spring that starts at the flick's speed, while the cards after it close the gap in the same frames; it is dropped once it has left the screen. With Reduce Motion it fades in place | owner |
| Deck | Search Tabs | match | Typing "wiki": the bar rises above the keyboard and the deck narrows to the same Wikipedia tabs (`pairs3/search-tabs.png`) | |
| Deck | Incognito pill | match | Seen 2026-11-17 on the iPhone 17 at e3be236e1 beside main's capture: the dark pill with the eyes and the count, and a private card's header reads Incognito beside the eyes icon instead of the page's title, as main's; before a2724b180 ours showed the page's title and hand-placed eyes (`unseen/deck-incognito/`, `ports/04-deck-incognito.png`) | |
| Deck | Closing the last tab | match | Main's #2261: Close All Tabs, or closing the last card, hands over to the start screen, which rests with the tray down even with Open Keyboard on; the start screen's and the deck's buttons and tiles give the bar's press haptic. Seen on the iPhone 17 at e3be236e1: Close 9 Tabs lands on the resting start screen (`ports/11-after-close-all-3s.png`); the haptic needs a real phone, since the simulator has none | |
| Deck | Dark | match | Deck, `···` menu and card menu as in light; once a card showed its placeholder (title and host) where main showed the snapshot, on the first deck open after a fresh install in dark. Not reproduced in two more fresh dark installs (browsing, then Tabs): every card showed its picture (`dark-deck/`) | |
| Spaces | Sheet | match | The Bookmarks section is gone; bookmarks are in the Library sheet. Both show Show All after a device's eighth tab (main's `collapsedLimit`); in main that row sits behind the page dots and is unseen at rest, in ours it shows beside them (`pr-2184/spaces.png`) | screens |
| Archive | Sheet | match | Light and dark | |
| Archive | Row icon | match | Measured at 3x on the iPhone 18 Pro beside main: main's icon sits on the title line, its centre a quarter of its size above the title's baseline (`ArchiveView`'s `alignmentGuide(.firstTextBaseline)`); ours sat with its top on the baseline, since the hosted favicon has no baseline of its own. It is now lifted by three quarters of its size, and its centre sits 14.5 px above the baseline as main's does | |
| Archive | Search field | differs | Main's field is 126 px (42 pt) tall and ours 132 px (44 pt), with the same top; every row below sits the 6 px lower for it, the rows themselves the same 232 px. Both are `searchable(placement: .navigationBarDrawer)`; ours is drawn in Expo UI's navigation stack, and the 2 pt is not in our code. Left until a field of our own, or Expo UI's, sets its height | screens |
| Library | History, Bookmarks, Downloads sheet | match | History, Bookmarks and Downloads seen beside main's, light and dark (`pairs3`, `pairs4`). Ours uses the system toolbar and search field where main hides the bar and draws its own capsules | screens |
| Settings | Root, Sync With Mac, Appearance, Search Engine, Clear Browsing Data | match | | |
| Settings | Site Settings | match | Permissions persist (942dc45df); the permission rows carry main's 22 pt favicons, d09343dba | |
| Settings | Trusted Sites | match | Empty state the same | |
| Settings | Filter Lists | match | The demo now uses main's demo lists (`FilterLists.demo`, as main's AppModel does): a fresh demo install shows 11 lists and 271,481 rules at once, no downloads. Neither app bundles list files: a real install downloads them, and the built-in seed rules block from the first page, network or not (`PhoneBlockingTests`); on the simulator 46 requests were blocked within 5 s of a fresh launch | |
| Settings | My Filters | match | Same editor and footer; the page now takes the settings chrome (the bar in the space's colour) and Apply is the prominent glass capsule, as main's `role: .confirm` draws it, seen on the simulator (`dialogs/ours-myfilters.png`) | |
| Settings | About | match | The app icon since 042a23ace (main's asset catalog); the version reads "Ardia Dev (1)", as current main's AppVersionLabel does for a build without a release version (the reference SwiftUI build predates it) | |
| Settings | Licenses | match | | |
| Settings | Connect pages | match | The connect flow worked end to end on 2026-11-16 | |
| Toasts | Copy Link | match | Neither app shows a toast half a second after Copy Link in the page menu; both keep the menu open. Other kinds not seen | |
| Extensions, widgets, intents | | partly | The Expo project compiles main's own sources for these. Seen on our build 2026-11-17 (`unseen/widgets/`): the gallery offers main's four widgets (Search small and medium, Your Mac's Tabs medium and large, with the demo Mac's tabs in the previews); the large one on the home screen shows "Sync With Your Mac" without a synced snapshot (demo mode writes none) and a tap opens the app on the Spaces sheet with the Mac's tabs. Main's tap does the same (`unseen/widgets/ref-p4/`). The share sheet, seen 2026-11-17 on the iPhone 17 at e3be236e1 beside main's from Safari with no Mac connected: the same sheet in both, the page's title and host, Open in Ardia and the line about turning on Sync With Your Mac, its top edge on the same pixel row (`ports/30-ref-share-1.png`, `32-ours-share-b.png`). Not seen: the widgets in dark, and the share sheet's Send to Your Mac row with a Mac connected (the demo writes no snapshot; the row and the exporter are main's own sources) | iPhone |
| Duo | Closed and open take `phone`; only a half-open horizontal fold takes `split` | partly | Since #2840 (2026-11-20) the closed and open Duo show the page full screen, as any iPhone, seen on the Duo simulator. Their bottom bars follow Safari's on the closed Duo, with our page still full screen (the owner, 2026-11-20): closed, `+` and Tabs stacked in the strip with the address capsule along the bottom 24 to 370, never squeezing; open, three fixed slots in the strip (`+`, Tabs, and the `···` the 400-wide capsule grows out of, 527 to 927), the capsule squeezing into that `···` on scroll by default; the deck's Search Tabs is a circle in that slot that grows into the field, keyboard-wide while typing; on either Duo the search panel ends 8 short of the strip so it clears the clock. Checked in `bottomBarSpan.test.ts`, not yet seen on the simulator. `split` is not seen yet: Simlock leases the iPhone Duo folded only: `fold open` needs a simulator in the default set and Simlock's are in a scoped one (2026-11-17). Later the same day Simlock's Duo did not boot at all (two tries: a boot timeout, then a closed connection), and a Duo simulator made in the default set is not offered by the Device panel, so the layouts are still seen only under `-ArdiaDuoCanvas` on the iPhone 18 Pro (the row below) | |
| iPhone in landscape, Duo layouts | | partly | Decided 2026-11-16. Built to the specification below. `phone` in landscape (db4823c0f and this change): every bar pads by `max(left, right)`, the deck takes main's landscape card, and the archive capsule now swaps the deck to main's archive geometry (407.6×188 at 852×393; 273.2 wide in portrait on a 402×874 iPhone), springing from the old card as main animates it. Seen on the iPhone 18 Pro simulator turned on its side: browsing, the deck with and without the capsule. `wide` (a full-screen iPad) and `split` (a half-open Duo) are built (components/duo) and switch from the native probe (44797e4ed); under `-ArdiaDuoCanvas` on the iPhone 18 Pro each draws, but the 669×951 canvas overflows that screen, so their sizes still need the iPhone Duo simulator. The closed and open Duo take `phone` since #2840 (the owner, 2026-11-20); the `column` layout that the closed Duo had is gone. Simlock's Duo can't fold or turn (its scoped simulator set has no hinge), so `wide` and `split` are checked by tests only (duoLayout.test.ts, main's numbers), not yet seen at their real size: this Mac's default-set Duo holds someone's install of main and is left as it is, until the owner names a Duo that may be folded. The command bar keeps its greatest height as main's does (main's rows take `rowsBudget`). Not matched yet: the status bar in `wide` follows the backdrop rather than the page's top tone | screens |

**Motions from main's pass (d199b885c)**:

| Motion | Status | Where it stands |
| --- | --- | --- |
| Deck open (`arrive`, 190 ms) | timed | 137 against 237 ms, faster |
| Card open (`expand`) | timed | 177 against 172.5 ms, level (383c8517d) |
| Search panel rise (360 ms) | timed | 418 against 578 ms, faster |
| Panel departure on Go (`depart`, 120 pt, 200 ms) | timed | The screens agent's strips (`lift-sim-58`) |
| Tab swipe settle (`smooth`) | timed | 800 against 848 ms, level |
| Pager swipe, release to rest | level | 13 frames (433 ms) in both, re-recorded 2026-11-16 (pager.mp4) |
| Onboarding step | level | Both slide 72 pt and fade on main's `step` curve (0.05, 0.7, 0.1, 1 over 0.3 s), 911cbb80b. Main keeps the leaving step above both backdrops (its zIndex 1); ours had no order, so the steps' backdrop, fading in fast, covered the leaving welcome within a frame. With main's layers the welcome's icon and title fade over the new step for about four frames against main's five (`onboard-step/strips2.png`) |
| Welcome appear (`rise`, 50 ms delay) | level | Three alternating cold launches each, from the tap: the system's icon zoom (0 to 300 ms), then the white launch screen in both. Main's backdrop fades in from about 1,200 ms; ours showed white until about 1,450 ms (JavaScript starting, as on Android). The welcome itself is level: both start it at about 1,470 ms and settle at about 1,700. Since the launch backdrop (React Native's loading view drawing main's themed `ProfileBackdrop` in the last start page look), ours fades from white at about 1,050 to 1,250 ms and settles at 1,600 to 1,650 against main's 1,670 to 1,730 (`iphone-audit/launch`, `launch2`). The single 0.8 s run was a first launch under load; three first launches each settle at 1.8 to 2.1 s against main's 1.75 to 2.5 s |
| Pager background in the space's colour | match | Both phones paint the space's surface behind a swipe between tabs, as main's look.surface (d09343dba on iPhone; Android drew black before) |
| Loading line (0.15/0.3/0.15/0.2 s, 100 ms delay) | level | Seen on Android; on the iPhone 18 Pro simulator, a localhost page that answers in 0.8 s and holds two images 1.5 s, opened with the keyboard's Go in both apps: the line appears about 0.1 s after Go, holds near a tenth of the width while the page waits, then fills and fades within about 0.3 s, the same at 10 fps sampling (`loadline/band-pair.png`); the four segments aren't separable at that rate |
| Close fly-away (spring 0.32, from the flick's speed) with the gap closing (`gapClose`) | seen | The owner's tabs pass; frame sheets in the change that brought it |
| Placeholder fade-out (0.12 s) | not seen | |
| Archive capsule yielding, grid cross-fade | not seen | No grid in Expo |
| Search panel dim, dismiss, settle, results-in, surface swap and fade | dismiss level | Over a page: rise 430 against 600 ms, dismiss 270 against 300 ms (panel.mp4); dim, settle and results-in not separated |
| Press scale (`press`, 0.16) | level | A start tile held: the press runs about 20 frames in both, and the system menu arrives in 10 frames against main's 13 (tilepress.mp4) |
| Spaces backdrop (`smooth`) | level | Native `spaceBackdrop` uses `Motion.smooth`. Two swipes each way in the Spaces sheet, at a quiet load: ours changes colour in 167 to 267 ms, main in 167 to 300 ms, each pair within a frame or two (`spaces-backdrop/`) |

Telemetry the redesign adds: space switches, Search Tabs, the grid, the appearance choice.

#### Moving parts not yet seen in frames

Nothing here is done until it has been watched in the screens agent's own simulator frames beside main's SwiftUI app. Strike a line only with the frame sheet's path.
- Search panel: the lift and fade on Go and on a row (frozen on the simulator through 2026-11-15; the page's loading line, then on React Native's JavaScript-driven Animated, committed every frame and held Reanimated's commits; the fix waits for the simulator in `screens-depart8`).
- Start page: the tray-up fade and 0.96 scale, and the Reduce Motion fade without the scale; the bar fading out with it.
- Start page: the sideways space pager; the page dots' colour change.
- Start page: a folder tile's menu, a tile's Copy Link and Share menu, the plus menu.
- Start page: the tile press, which dims in place with no scale (main springs a scale with `Motion.press`; the owner's motion rule keeps it plain); the glass of the tiles, bar and capsule; the light-mode veil in the drawn fallback; the bar glyph sizes (estimated from SF sizes 16 and 18).
- Deck: the `···`, space and Incognito pill menus; the pill appearing and leaving (fade, 0.9 scale spring); the Archive capsule's entrance and exit, its interval picker, and the cards' 26 pt spring down and back, easing to zero as a card opens.
- Spaces: the deck on a space switch (order reset, scroll to the second-last card, cards fading in, the archive card); the two-step card menu (Move to Space, then the space list); a moved card leaving and the gap closing; the swipe neighbours after a switch; the page changing to the new space's latest tab, or the start page for an empty space; the colour change; Switch to Tab on another space's tab (for a moment it may have no swipe neighbours until the sync event arrives).
- Appearance: the page's push and pop, the swatch ring; switching Glass and Classic live on open surfaces (the native `Glass` must take a `surface` change at runtime); switching Light and Dark live across windows, sheets, the keyboard, the status bar and pages' `prefers-color-scheme`, and back to System; Match My Mac following a new synced look; Reduce Transparency switched on while open; Night Shade Automatic following the pages' scheme; a light custom theme keeping pages on the system's scheme (#3482).
- Sheets with Remove animations on Android: Settings, Spaces, the archive and the small sheets come up and go at once, as Compose's do (the system scales Compose's durations to zero); with Reduce Motion on iPhone they still move on a 200 ms timing.
- Page menu: the sheet opening and closing on its white or black fill and its drag; the tiles' in-place press dim (no scale) and glass; row press highlights (instant, where main fades them over 0.2 s); the title feedback crossfade; the print sheet after the menu has gone; the Send to Device menu's place; Site Settings opening as the menu slides away; the accessibility-size layout.
- Tray field on the way out: from the first frame the tray leaves, its text shows as plain text with no caret (the native field is blurred and dropped), on both phones; check it doesn't jump or change size.
- Page load motion moved to the UI thread: the page's loading line (now a scaleX from the left edge where it animated its width, and fed from the store without renders) and the settings switch's knob and colour (now Reanimated). Seen on the F4 (`/tmp/ardia-phone-shots/loadline-proof/`): with a page loading, slow UI-thread frames 286 to 202 and janky 10.85% to 10.35%, the deck open's worst stall 108 to 92 ms; the card open keeps a 100 ms stall in both builds (another cause, the hand-over). Still to see on iPhone: the search panel's lift no longer frozen (`screens-depart9`).
- Deck: the bar rising above the keyboard and back; Search Tabs typing (the gap-close, the scroll to the last match, the keyboard hiding on a tap); the plus menu above the new bar; the header and bar fading with the deck's open and close; the glass on the new pieces and the grid glyph.

The owner's decisions on these (native menus on both phones, the entitlement requested) are in "Decided by the owner".

#### Landscape and Duo: the specification

Decided 2026-11-16: main has landscape and the Duo layouts, so the Expo app gets them, after the three missing screens
(Library, deck grid, collapsed pill). Read from main's source at d2d73b04a (`apps/ios/App/Duo/*`, `RootView`,
`BrowsingView`, `BottomBar`, `WebPageView`, `TabSwitcherView`, `TabDeckBar`, `DeckChrome`, `SearchTrayHost`,
`SearchHomeView`, and the tokens in `ArdiaDesign/{BrowseTokens,TabsTokens,TabsDeckGeometry,Tokens}.swift`). Native
side: the iPhone agent. Screens: the screens agent. Numbers are points.

**Orientations.** Portrait, landscape left and landscape right; never upside down. The app is iPhone only (the
owner, 2026-11-26, for the first App Store release): `TARGETED_DEVICE_FAMILY = 1` on the app and its three
extensions, `supportsTablet: false` in `app.json`, and only `UISupportedInterfaceOrientations` in
`apps/phone/ios/Ardia/Info.plist` (by hand: `app.json`'s `"default"` would add upside down; there is no `~ipad` key, since
an iPad runs an iPhone-only app in its iPhone window with the iPhone's orientations). The iPhone Duo is an iPhone, so
it keeps every layout below. The `wide` layout and the iPad notes that follow stay in the code for a later iPad
release: they come from the same probe as the Duo, never the device model, so an iPad window at least 600 pt both
ways would get `wide` and a narrower one `phone`. A new device joining sync on an iPad is named "iPad"
(`SyncMeta.deviceName`).
From @mantrakp04's #2263 on the SwiftUI app. In a window (Windowed Apps, Split View, Slide Over) iPadOS draws its
window controls over the window's top-left corner; `WindowControlsClearance` (SceneDelegate.swift) adds the extra the
corner-adapted safe area asks for (43 pt on an iPad Pro 11-inch) to the root view controller's top safe area, so
every top inset in the app clears them, measured on the window so it never reads its own addition. A page resting at
its top stays there when its top clearance changes, so a window growing from `phone` to `wide` keeps the page under
the toolbar (`PageView.applyObscuredInsets`). Android rotates too, as
the Compose app does: see "Android's half" below.

**Choosing a layout** (`ScreenLayout.resolve`). It reads the safe-area size, the hinge and the fold rectangle;
never size classes, orientation or the model. The keyboard never changes it. Checked in this order:
1. Hinge partly open and a horizontal fold (a division at least half the screen wide, wider than tall): `split`,
   with `fold.top = rect.minY + safeTop` and `fold.bottom = rect.maxY + safeTop`.
2. Any other hinge (closed or fully open): `phone`.
3. Safe-area size at least 600 by 600: `wide`.
4. Otherwise `phone`.

The Duo, closed and open, takes `phone` since #2840: the owner's decision on 2026-11-20, after a tester said the
old full-screen view was better. Before it, the closed Duo took a `column` layout (the page stopped at the 84-point
sensor strip, with round buttons in the strip) and the open Duo took `wide` (the page in a card under a toolbar).
The `column` layout is gone, and `-ArdiaDuoCanvas column` with it. The probe on the Duo simulator (iOS 27.1) knows the hinge
from its first report: closed 382×644 with trailing 84, open 867×635 with trailing 84. Only a half-open Duo with a
horizontal fold keeps `split`; half open with a vertical crease takes `phone`, as the simulator reports it. A
full-screen iPad (no hinge) keeps `wide`. An ordinary iPhone in landscape stays `phone`.

A layout change is not animated: views swap at once. Pages are not reloaded (the web views are re-parented), the
open search tray stays, and app state (tabs, surface, grid, sheets) survives. Going between `phone` and `wide`
resets the browsing view's own state: the bar comes back expanded and the sidebar closes. A plain rotation stays
`phone` and keeps everything, the deck's scroll included.

**`phone`, which is also iPhone landscape.**
- Page: full screen under the safe area. Obscured insets top = safe top, bottom = bar height 75, left and right 0,
  re-applied whenever the safe area changes (rotation). In landscape the safe top is 0 (no status bar), so the
  status-tone strip is 0 high.
- Bar: stays at the bottom, one row (tabs circle 48, address capsule 48 high and flexible, plus circle 48), gap 8.
  Horizontal padding = `max(left, right)` + 24 (`chromeLayout.barSideInset`; 12 before build 13's feedback) on
  **both** sides, so the bar stays centred; no maximum width (852 wide with 59 insets gives a 574 address capsule). 21.5 above the bottom edge, ignoring the safe area. Collapsed
  pill unchanged (30 high, at most 240 wide).
- On a Duo (the probe reports a hinge) the bottom bars follow Safari on the closed Duo (`bottomBarLayout`, the owner,
  2026-11-20), except that our page stays full screen where Safari's stops at the strip. The strip's buttons are 48
  glass circles centred `min(48, inset − 24)` from its edge, 7 apart; a strip on the leading side mirrors it all, and
  menus open beside the strip buttons. A strip needs a side inset of at least 48, the circle's width: under that (a pose
  reporting no side inset) there is nowhere to put a circle clear of the capsule, so the bar is the plain centred one
  of any iPhone. The hinge picks the sizing: a closed hinge is always the closed bar, even turned on its side, and a
  fully or partly open one at 600 wide or more is the open bar.
  - **Closed** (under 600 wide): Tabs on the bar's centre line, `+` 55 above it. The bar row keeps only the address
    capsule with its `···`, from 24 to 12 short of the strip (24 to 370 on 466). The start bar keeps Settings in that
    span; the deck bar's row holds the space switcher and Search Tabs there (24 to 370, where the address capsule
    sits; see the deck's switcher below), and stacks three 48 circles in the strip, as the open Duo does (`DECK_STRIP_SLOTS`; the owner, 2026-11-27): `+` on the bar's line, the
    Incognito switch 55 above it and the deck's `···` 110 above it, within reach of the thumb (on 466×678, all at x
    394 to 442: `···` y 499 to 547, Incognito 554 to 602, `+` 609 to 657). `···` opens its menu beside the strip
    (`besideStrip`), keeps the `deckHit-more` target for taps during the deck's pull and reads "More". It
    never squeezes: with Collapse Bottom Bar on it folds into the host pill as any iPhone does, strip buttons
    included, and with it off it never collapses.
  - **Open** (600 wide or more), from the owner's sketch: three fixed slots, `+` 110 and Tabs 55 above the bar's line
    and the bottom slot on it; `+` and Tabs never move. Expanded, the 400-wide capsule grows out of the bottom slot,
    its right end and its `···` on that slot (527 to 927 on 951). Scrolling down, whatever Collapse Bottom Bar says,
    moves only its left edge into the slot (on `barCollapse`, the host pill's spring) while the host fades, leaving
    the `···` circle; it opens the page menu (never expands the bar), shows the red open lock on an insecure page,
    is read as "Page Menu, <site>" and anchors the search tray. Scrolling up grows it back. The deck's strip is the
    closed Duo's (the owner, 2026-11-28, after seeing both poses): `+` on the bar's line, the Incognito switch 55
    above it (where the page's Tabs button turns into the Incognito glyph as the deck pulls in) and `···` 110 above
    it (y 490 to 538 on 669, well below the Wi-Fi ring at about 110 to 150 and the clock); the magnifier slot and its
    circle-grows-into-field are gone, and the deck's bar row is its own (`deckBarSpan`): 460 wide, ending 8 before the
    strip, 399 to 859 on 951 (from 24 on a screen too narrow for 460), holding the space switcher and Search Tabs as
    the closed Duo does; the start page puts `+` and Tabs in the
    top two and Settings in the bottom slot. On either Duo the search panel keeps 8 from the safe edges, so it ends
    short of the strip and its clock. Closing search on the open Duo lands the panel on the capsule in one move
    (`landsDirectly`): the phone's drop, fold and then narrow read as a second slide there, the panel being twice
    the capsule's width and off to its left. Each open Duo collapse counts in `bottom_bar_collapses`. The deck's grid and the search tray keep
  the side insets (grid 84 + 16, both sides). The deck has no header on a Duo
  (the owner, 2026-11-28, to test): the space switcher moves to the bottom bar, next to Search Tabs, and `···` is in
  the strip, so the header row would be empty. The cards grow into that room (the owner, 2026-11-28, after an empty
  band of about 140 above them on the simulator): on a Duo the arc stack is sized from its own band (`DECK_DUO_ARC`),
  110 below the safe top (room for the card's 28-point title row and the space above it) to 40 above the bottom
  row, and centred in it instead of at 0.514 of the height; the card is at most 0.785 of the room beside the strip
  and keeps the screen's aspect, so page pictures are neither cropped nor letterboxed. On either Duo the bar row is [space switcher][Search Tabs] (`deckSpacesSlot`, the
  owner, 2026-11-28): the switcher is a 48-high glass capsule sized to its text from the row's start, the field
  flexes in the rest, 8 between them. The switcher and its gap take at most 40% of the row, so Search Tabs keeps at
  least 60%: the switcher at most 130.4 of 346 closed and 176 of 460 open, a longer name ending in an ellipsis
  (`SpaceTitle`'s `truncates`). With "Personal" (about 126) the field is about 212 closed (158 to 370) and 326 open
  (533 to 859). On the closed Duo, while Search Tabs is focused or holds text, the field grows left over the
  switcher, drawn above it (`zIndex`), its left edge going to 24 on the bar's `barCollapse` spring (a plain timing
  under Reduce Motion) by one negative margin, its right edge never moving; the switcher fades out underneath and
  keeps its slot, so nothing else in the row moves, and it takes no taps or VoiceOver focus while covered. The
  field's magnifier and text keep their offset from its left edge, so they travel with that edge as it grows and
  never jump. Unfocused and empty, the field shrinks back and the switcher fades in. On the open Duo nothing moves
  while searching: the switcher stays, and the field keeps its 326 with the keyboard up too (it no longer widens
  left to 24, which would cover the switcher); the bar still rises above the keyboard as on any iPhone. The
  switcher's menu is drawn (`MenuTrigger`'s `drawn`) 8 above the bar, left-aligned with the capsule
  (`deckSpacesMenu`: 24 to 274 closed, 399 to 649 open) and kept inside the row, so it never reaches the strip. It
  keeps the header's label ("Space, <name>"), hint, `deckHit-spaces` target during the deck's pull and
  `spaces_picked` count. With one space or sync off there is no switcher, and Search Tabs fills the row. With the
  strip on the left all of it mirrors: [Search Tabs][switcher], the closed field growing right over the switcher to
  442, the open row 92 to 552, and the strip at 24 to 72.
  A plain iPhone keeps its header as it was: `max(left, right)` + 24 on both sides and its leading switcher. The deck's cards keep clear of the strip
  (`deckGeometry`'s `strip`, from `deckStripOf`): Arc's stack is laid out in the screen beside the strip, as if that
  were the whole screen, so the focused card stays clear of the clock and the sensor. The cards beyond it run on under the strip, and
  a curtain of the deck's own backdrop covers the strip over them (`DeckStripCurtain`, `deckCurtain`; fade, the
  owner's choice on 2026-11-28, over a narrowing card, which looked odd while scrolling): one copy of the deck's look,
  dark depth and Incognito backdrop, laid out at the screen's size so it lines up with the deck behind it, inside the
  app's native `FadeView`, whose gradient mask fades it in over 32 points before the strip (350 to 382 closed, 835 to
  867 open) and keeps it whole to the screen edge, so the fade is continuous with no steps and it follows every
  theme. Its opacity is the expanding card's own scale progress (`deckCurtainOpacity`): 1 at rest, falling as a card
  grows to the page over the strip and rising as it shrinks back, on the card's spring, including the pull into and
  out of the deck; under Reduce Motion it fades plainly in `tabsMotion.fade`. It sits above the cards and below the
  deck's header, bottom bar and strip buttons; the clock, Wi-Fi ring and camera are the system's and draw over the
  app (a black camera over the dark curtain reads as missing, as it does over any dark page). With the strip on the
  left it mirrors. No tab title runs under the strip: a card's title row ends at the strip. A tap on the strip lands on no
  card. The strip's `+`, Incognito and `···` menus are drawn by the
  app beside the strip (`MenuTrigger`'s `drawn`), never the system menu, which grows out of the button over the
  strip's other buttons; the start page's strip `+` does the same. Closed
  (466×678, strip from 382, bottom row 609 to 657): cards 299.9×436.3, y 121.4 to 557.6 (51 above the row), the
  focused one centred beside the strip at 41 to 341, its title row at y 93 to 113; it was 250×364 at 78 to 328, y
  166.5 to 530.5. Open (951×669, strip from 867, bottom row 600 to 648): cards 639.7×450, y 110 to 560 (40 above the
  row), the focused one at 113.7 to 753.3; it was 568×400 at 177 to 745. The focused card is centred in the room
  beside the strip, leaving about 41 either side closed and 114 open; the next card starts one spacing (0.844 of a
  card) on, at 294 closed and 654 open, and runs on under the strip. The pile behind keeps to the room left of the
  focused card: its peek is that room less 12 and its tail half the peek (`pileEdge`, `pileTail`), so the cards
  behind step in from 15, 11 and 7 closed. A closed Duo turned on its side (678×466) is band-limited: 378×260, y 110
  to 370. Hit tests, the pull, the card's growth to and from the page and the curtain all read this geometry. The
  strip's side gets no pile margin of its own; a plain iPhone, upright or on its side, keeps the whole screen. Nothing new is
  counted for it: it only moves the cards.
- Pager: the full screen width. A sideways swipe on the bar commits past half the drag span the bar offers
  (`barSwipeSpan`): the screen's width on an iPhone and the closed Duo (201 on a 402 iPhone, 233 on the closed Duo, as
  before), and the 400-wide capsule on the open Duo, so it commits at 200 there where it needed 475.5 (half of 951),
  more than a swipe that starts on the capsule can travel to the right. Velocity projection and the opposing-velocity
  check are unchanged. Switches count in `tabs_bar_swiped` as on any iPhone.
- Search tray: the panel is the safe width less 8 each side, so it clears the island; radius `searchPanelRadius` (the
  field inset plus half the field's height); placement, height and the keyboard gap come from the same
  `searchPanelPlace` and `searchPanelPreferredHeight` as on the phone (see the new-tab search panel entry), with the
  height also capped by the room above the keyboard, which usually wins in landscape.
- Deck: side padding `max(left, right)` for the header (+24; a Duo has no header, see the Duo bullet), the Archive capsule (+24), the bottom bar (+24) and the grid (+16).
  Cards take the screen's aspect: `cardW = min(W·306/440, band/(H/W))`, with `bandTop = chromeBottom + 41`,
  `bandBottom = H − max(safeBottom, 20) − 43`, band at least 120; `focusLeading = W·66/440`,
  `spacing = min(cardW, W·218/440)`, `barCenterY = H − max(safeBottom, 20) − 11`. Check at 852×393, safe top 0,
  safe bottom 21: card 520.3×240, centre y 209, focus leading 127.8, spacing 422.1, bar centre 361; with the archive
  card, 407.6×188. On a Duo the cards take the screen beside the strip instead of the
  whole width (see the Duo bullet above).
- Start page: `safeSide = max(left, right)` as now; nothing else changes. Main lets a second row of tiles run into
  the page dots at 393 high; match it, and note it as main's.
- Page menu, share sheet, Settings, Archive and the other sheets: the system's, no landscape rules.

**`wide`** (a full-screen iPad, 600 both ways, no hinge). The deck is never shown; the start page keeps the phone arrangement.
- Card: x = 11 + left, y = `max(33, safeTop + 4)`, width `W − 22 − left − right`, bottom margin
  `max(9, safeBottom − 20)`; radius 16 continuous; shadow black 0.12, radius 10, y 2. The page inside has no bar; its
  content inset and obscured top are 63 (toolbar 45 + 9 above and below), bottom 0.
- Page Border (users' ask, 2026-11-27; the Mac's Page Frame at 0 and its borderless mode): Settings › Appearance ›
  Page, shown only while the layout is `wide`, so never on iPhone, in Split View or on Android. A "Page Border"
  switch (`browsing.pageBorder`, default on) and, while it is on, a "Corner Radius" slider 0 to 24 pt in whole points
  (`browsing.pageCornerRadius`, default 16; clamped on load and on set, anything unreadable reads as 16). Both apply
  live and stay on the phone. On: the card above, its radius the chosen value on the card and its clip, so the default
  is today's card exactly. Off: the card fills the safe area edge to edge, x = left, y = safeTop (no 33 minimum, no
  + 4), width `W − left − right`, down to the screen's bottom edge, with square corners and no shadow; the screen's
  own corners round it, as the Mac's window corner does at frame 0. The page runs under the home indicator as every
  full-screen page does (its obscured bottom stays 0), since a band above the indicator would read as a border left
  behind. The toolbar stays at the card's top + 9 and the page's 63 clearance follows it, so nothing sits under the
  status bar. The sidebar keeps its own frame. `split` always draws the bordered 16 card. Check at 1210×834, safe top
  24, bottom 20, no side insets: on, card 1188×792 at 11, 33, toolbar at 11, 42; off, card 1210×810 at 0, 24,
  toolbar at 0, 33; sidebar 260×814 at 11, 11 either way.
- Toolbar at the card's top + 9, card wide, padding 8, gap 7: back, forward, reload or stop as 45 circles with 18
  medium glyphs; the address capsule (44 high, leading 8, trailing 20, inner gap 10, a 30×44 sidebar button with a
  17 glyph, the host at 15 with a 13 lock, capped at xxLarge) centred between spacers; share and `···`. The capsule
  hides while the sidebar shows. The toolbar's scheme follows the page tone at the top.
- Sidebar over the card: a black 0.12 dim over the screen (tap hides); 260 wide, `H − 11 − bottom margin` high, at
  x = 11 + left, y = 11; radius 16, filled with the look's surface (Incognito's sheet colour in Incognito); shadow
  black 0.18, radius 18, y 4. Header 50 high from 25: the space switcher, `···` (44) and the sidebar button (44).
  Address field 43 high, padding 10 outside and 18 inside. Spaces page sideways when there is more than one. Pinned
  tiles 2 a row; "Today" heading (leading 19, top 16, bottom 4); rows 41 high on a 46 pitch, radius 11, lead 13,
  icon 18, gap 12; the selected row glass with a 44×41 close (xmark 13 semibold); a New Tab row; dots 8 above and 26
  below. Slides with `smooth`; under Reduce Motion an opacity change over 0.2 s.
- Entering `wide` with the deck up: a selected tab goes to browsing and, with no fold, the sidebar opens. Picking a
  tab browses it; starting a search or a fold change hides the sidebar; hiding it from the deck with no tab selected
  goes to the start page.
- Search is a command bar instead of the tray: top = card top + 127 − safe top, side padding 27 + 8, height at most
  `min(484, keyboardTop − top − 24)`; top-anchored, fading in from 0.96 scale; no resting drop.

**`split`** (a half-open Duo with a horizontal fold). Card x 11, width `W − 22` (side insets unused), y the card top, height
`max(fold.top − y − 11, 120)`; toolbar without the address. Below the fold, the sidebar as a panel `W` by
`H − fold.bottom`, bottom padding the safe bottom, no background (the backdrop shows), no tiles, header from 16, no
sidebar button. Search uses the phone tray.

**Safe areas in landscape.** The page runs under the island. Every bar (browsing, deck header and bar, start bar
and tiles) pads by `max(left, right)` on both sides; the tray uses the safe width. The browsing bar sits 21.5 above
the edge, the deck and start bars at `max(safeBottom, 20) + 11`.

**Android's half**, read from the Compose app (`apps/android`, 2026-11-16). The owner's app rotates on both phones;
the Compose app has no orientation lock.
- **Orientation.** Compose's main activity declares no `screenOrientation`, so the whole app follows the phone: it
  turns with auto-rotate on and stays put under the user's rotation lock. Upside-down portrait comes only where the
  system offers it, which phones usually don't for apps.
  - Its `configChanges` take orientation, screen size, smallest width and layout, so a rotation recreates nothing.
  - The Expo app's `BrowserActivity` is locked to `portrait` in `apps/phone/android/app/src/main/AndroidManifest.xml`;
    the lock goes. Its `configChanges` already cover rotation.
- **Fullscreen video.** Compose hides the system bars (transient by swipe), asks for no orientation, and the video
  turns only as the whole app does. It ends on Back (the first thing Back closes) or when the page leaves
  fullscreen. **Rotation never ends it.**
  - Expo's `FullscreenHost` asks for `FULL_USER` while a video shows and puts back the portrait it found on exit
    (e1c2afc18).
  - On the F4 at expo58j, rotating back to portrait kept the video fullscreen, as Compose does. At expo58i it had
    ended fullscreen. What changed between them was the inset hold keeping the covered page's insets steady (the
    likely cause, unproven).
  - Once the manifest lock goes, `FullscreenHost` asks for no orientation at all.
- **Layouts.** Compose has no separate landscape layouts. Every screen sizes itself from its window and the safe
  drawing insets:
  - **Deck:** `TabsDeckGeometry(window, safeTop, safeBottom, safeSide = max(left, right))`, main's earlier Swift
    formula. Its test pins 852×393, safe top 0, safe bottom 21: card 592.5 wide, spacing 422.1, left reach 70.2,
    card centre y 185. Main's current formula, above, gives a 520.3 card. Follow main's, and note the difference.
  - **Archive and Spaces:** pad by the safe drawing insets, top and sides, with the bottom as content padding.
  - **Sheets:** full width, status-bar padding on top, at most the window height less 24 dp, navigation-bar
    padding inside.
  - **Find bar and reader:** navigation-bar padding.
  - **Page pager:** the window's width.
- **Insets in landscape.** With 3-button navigation, landscape moves the navigation bar to a side (about 47 dp on
  the F4), next to any cutout; gesture navigation keeps it at the bottom. `max(left, right)` covers both cases.
  - The inset hold (`InsetHold`) holds only a navigation bar dropping to zero at a light/dark change. A rotation
    ends any hold, so the new side inset gets through at once (F4, expo58j: the video filled landscape, and the deck
    never saw a zero).
- **Not read yet; check on the F4 once the lock is gone:**
  - the side padding of Compose's browsing bar;
  - what Compose does when turned with the deck mid-scroll;
  - the Expo app at 2400×1080 with the navigation bar on a side.

**What Expo has to change.**

| Piece | Change | Owner |
| --- | --- | --- |
| `apps/phone/ios/Ardia/Info.plist` | The three orientations (done, 76f5df8c8) | iPhone |
| `apps/phone/android/app/src/main/AndroidManifest.xml` | Drop `screenOrientation="portrait"` from `BrowserActivity` | Android |
| `FullscreenHost` (`packages/phone/android`) | Ask for no orientation once the lock is gone; never end fullscreen on rotation | Android |
| `PageView` (`packages/phone/ios`) | Done: `obscuresSafeTop` takes the obscured top from the view's own safe top, re-applied on every safe-area change, as main's `applyInsets`; `topClearance` (63 in `wide`) sets the scroll view's top content and indicator insets and adds to the obscured top | iPhone |
| Simulation | Done: `<ScreenLayoutProbe onLayoutChange>` (mounted full screen) reports `layout`, `fold {top, bottom}` (screen points, safe top added), `canvas`, `forced` and the raw space (the hinge included), once per settled change; tested in `ScreenLayoutTests`. In test builds `-ArdiaDuoCanvas wide\|split` (main's `open` and `half` too) forces a layout on a 669×951 canvas with the fold at 465.5 to 485.5; reports log as `ARDIA_SCREEN` | iPhone |
| `App.tsx` | Resolve the layout from window size, insets and the probe; swap in the Duo view | screens |
| `FloatingBar`, `BottomBar`, `barGeometry` | Pad by `max(left, right)` | screens |
| `PageSurface`, `TabPager` | Insets and pager width on rotation; the `wide` clearance | screens |
| `TabDeck`, `DeckHeader`, `DeckBottomBar`, `deckGeometry` | `safeSide = max(left, right)` (it passes 0 now); the landscape card formula | screens |
| `SearchTray` | Side safe area; the `wide` command bar | screens |
| `Sheet`, `FullSheet` | Check width and height in landscape (main uses system sheets) | screens |
| New | Duo toolbar, sidebar, card | screens |

**Shared pieces (2026-11-22).** Screens build their controls from `components/ui` instead of local copies, so a
look changes in one place:
- `Tappable` and `usePressStyle`: the one pressed and disabled look for a plain press (rows fill with `rowPressed`,
  text, icons and filled faces dim; nothing moves), with the role, label and state; it replaces each screen's own
  `pressed ? …` styles and the presses that had no feedback.
- `ActionButton` (and `PrimaryButton`, its hero accent form): retry, recovery, primary and secondary actions with one
  set of sizes, corners and a busy state; it replaces Sync's capsule buttons, the failure screens' buttons and
  onboarding's own buttons.
- `ToggleRow` and `Toggle`: one switch row with a checked state; it replaces the page menu's and onboarding's rows
  and their own greens.
- `FieldAccessory` and `ToggleIconButton`: Clear Text, Voice and Incognito in a field, inside a 44 pt target; they
  replace each field's own small buttons.
- `ModalOverlay` and `useModalOverlay`: full-screen overlays (Reader, the scanner, voice, onboarding's steps) are
  modal for screen readers, take first focus, give it back, close on Escape and stop taking touches the moment they
  start closing.
- `ListStates` (`EmptyState`, `NoResultsState`, `LoadingState`): one empty, no-results and loading look for the
  Archive, Library, Spaces, the deck's filter and Reader's No Article Found.
- `lib/sharedWords.ts`: one wording for labels that repeat across screens (New Tab, Clear Text, Stop Loading, More,
  Copy Link and Copied Link, Share, Spaces, Connect to Your Mac, Enter Recovery Phrase, Done, Cancel, Close); it
  replaces Synced Tabs, Options, New Search, Copied URL, Share… and Enter Words.
- The accent roles (`ui/accentRoles.ts`): `spaceAccent` fills, `onSpaceAccent` for what sits on a fill,
  `spaceAccentInk` for accent text and `spaceAccentGlyph` for accent edges and checks, each checked for contrast; they
  replace drawing everything in the raw space colour.
- Also shared: the browsing address face (`AddressFace`, used by the wide toolbar and sidebar too), the page's
  progress line (`PageProgressLine`, now only in the original design and the Duo's wide toolbar; the bottom bars show
  the load wash instead), the icon roles (`lib/iconRoles.ts`, one glyph per meaning), the elevations
  (`shadowCss`) and a toast's action label, spoken and shown in place of a chevron.
- Round 3 added:
  - `PressInPlace`: the press for everything touched all day (bar buttons, the + controls, the page menu's tiles, tab
    cards). It dims in place on contact and never scales (the old `PressScale` name is gone). The only things that
    still scale under a finger are the start page logo's drag and the page and deck morphs.
  - `PlusMenuButton` (`tabs/ChromeButtons.tsx`): one + control for Start and the deck, with the glyph, chrome
    surface, press, haptic, long-press hint and the + menu; Start passes its wide pill width and menu anchor, the
    deck its 48-point circle and fade inputs. The browsing bar's + keeps its own face for the swipe's pull glyphs.
  - The glass `ActionButton` face (`variant="glass"`, `tone="overlay"`): the overlays' Search, Done and Browse share
    the action's busy and disabled contract over a frosted plate.
  - `primaryActionRoles` (`ui/tokens.ts`): the named hero, full and compact roles (height, corner, fill, ink, native
    control size). `ActionButton`, `PrimaryButton` and the native Expo UI adapter all read them.
  - The loading contract: drawn and native loading states share one role, busy state, default label (`listWords`)
    and one announcement; Reader passes its own ink and label.
  - `IncognitoLook` and `incognitoTheme`: one private accent (`PRIVATE_ACCENT`) for Start, the deck and the search
    tray, never the profile's colour.
  - Focus return: `useModalOverlay` takes `returnFocusTo` and gives focus back after the cover clears; Reader returns
    it to the page menu button that opened it (`openPageMenuFrom`), the drawn scanner (Android) to Scan Code, Voice to
    its mic (on Material You to the search bar, since Compose draws the mic). The iPhone scanner is a full-screen
    React Native `Modal` over the SwiftUI connect page, so it settles focus from the modal's `onDismiss` instead
    (`afterScanner`, `ExpoSyncConnectPage.tsx`): Cancel, VoiceOver's Escape and the system close go back to Scan Code;
    a scanned code goes to "Recovery phrase added", and with a folder already chosen the connection starts only after
    that focus request, so a connection that succeeds at once cannot close the page first; Enter Recovery Phrase pushes
    its page only then, so the pushed page takes focus as any pushed page does. The native side is
    `accessibilityFocusRequest` (`settingsUI.tsx`, `SettingsUIModule.swift`), a counter that moves VoiceOver focus to the view each time it goes up.
  - The native busy action (`ExpoSettingsAction`) keeps one button mounted, idle or busy, with the spinner beside it
    and hidden from VoiceOver, and keeps the title it had when the work began (Choose Folder stays Choose Folder
    while the first pick connects).
  - Native URL rows (`ListRow`, `listSheet.tsx`) measure their title's width (`onWidthChange`, width only, so
    scrolling sends nothing) and `listRowTitleLines` gives a title narrower than 240 points per unit of text scale a
    second line; large text keeps its three.
  - `plateMaterial`: one rule for a plate's material (glass, frost or solid); the search panel and its native morph
    both follow it, and a solid (Classic or Reduce Transparency) panel draws the bars' chrome edge on its face and in
    its morph (`classicChrome`, passed across the bridge as `morphClassicChrome`).
  - `incognitoWords` and `blockingWords` in `lib/sharedWords.ts`, with a test that fails when a shipping file writes
    a shared word out as its own literal.

### Tester checklist for the next build

Everything nobody has yet seen working on a phone, in the order a tester meets it. Each line is what to do, then
what should happen. Lines marked **Android** or **iPhone** are for that phone only; the rest are for both. Note the
build's `PAGELAB build` line first, and for a line that fails, keep a screen recording and the time. Android's
own scripts stay as they are ("System entry points on Android", steps 1 to 55, and "Upgrade from the Compose app
on Android"); a line here points at their step where one covers it. The deck's four motions (card open, deck open
from a page, closing, a reloading tab) are not here: they are being matched to Compose frame by frame on the F4.
iPhone lines on screens main's redesign changes ("The iPhone redesign") are checked again once those land.

Already seen on a phone, so not here: closing tabs from the deck and the last tab with no crash, ANR or JS error
(40 closes on sync15); the Archive card and the + menu above their buttons, and Inactive Tabs shown once; no
missing card on long flings; Go with no completion closing the tray and keyboard; a drag down from the field or
the top edge leaving no keyboard and no dim; the tray's fourth row peeking and a slide under the keyboard opening
it; one tab per Go before and after a connected upgrade; a typed tab not coming back from the Mac; a sent tab
arriving by itself; an idle deck drawing no frames; flick and menu closes using the same poof; a deck opened from
a page with no title-and-host placeholder (sync15); the bar frosts taking the tinted path. On the iPhone
simulator, the list under "The iPhone redesign".

**1. Install and upgrade**
- [ ] **iPhone:** before updating the SwiftUI app, note a Trusted Site, a My Filters rule, one site's page zoom, Night Shade, the Open App Links In choice, a few tabs and one archived tab, with Sync connected; install the Expo build over it and open it. Expect: no onboarding; the same tabs, the archived one in the Archive; that site's page menu shows its zoom, Night Shade and blockers off; Settings › Sync still shows the Mac.
- [ ] **iPhone:** relaunch twice. Expect: nothing appears twice.
- [ ] **iPhone:** open the deck, then update the app once more and open it again. Expect: imported cards keep their pictures both times.
- [ ] **Android:** the upgrade script ("Upgrade from the Compose app on Android") if this build hasn't had it.

**2. Onboarding** (a fresh install, or a lab build launched with `ArdiaOnboarding`)
- [ ] Go forward and back through every step. Expect: each step slides 60 points with a fade both ways; leaving the welcome crossfades the backdrop; each step ticks and the last gives a success haptic; the keyboard goes down between steps.
- [ ] On the sync step. Expect: a Mac window with a QR code and a phone scanning it, not a symbol. Tap Connect to Your Mac. **iPhone:** Settings opens on its Connect to Your Mac page, the same flow as Settings › Sync With Mac; closing Settings returns to the step. **Android:** the connect screen slides up from the bottom; Cancel slides it down. Connect: the phone in the picture turns plum, its viewfinder shrinks away as a checkmark grows in, and the subtitle crossfades from "Your Mac’s tabs, right here. End-to-end encrypted." to "Your Mac’s tabs are here, end-to-end encrypted."
- [ ] **Android:** on the welcome, tap Continue at once. Expect: the default-browser step still shows.
- [ ] **Android:** mid-onboarding, change the system font size so the activity is recreated (step 44). Expect: the same step comes back.
- [ ] **iPhone:** the default-browser step. Expect: it shows only when SwiftUI's would (offered, and not asked within 100 days); with the entitlement off (`--no-default-browser`), it never shows.
- [ ] At the largest text size. Expect: each step scrolls. With Reduce Motion on: the welcome fades instead of moving.

**3. Start page and the search tray**
- [ ] With no tabs and sync on. Expect: the start page's leading button is Spaces; the logo fades and grows from 0.92 and the bar fades as the tray comes and goes.
- [ ] Open the tray. Expect: it comes up with the keyboard and sits on its top edge on every frame, with no gap or overlap (including over Android's navigation bar); with a hardware keyboard it lands after 220 ms; the dim fades in over 200 ms; with Reduce Motion it fades instead of moving. Close it: the keyboard goes and the tray follows it down.
- [ ] Drag the tray down from the field, the incognito caption or the empty area. Expect: the dim lightens; past 8 points the keyboard goes down while the tray holds still; a short slow drag springs back and the keyboard returns; a long drag or a flick closes it.
- [ ] Touch a row, slide along the rows and lift. Expect: the touched row lights at once, each row ticks as you pass it, and the last one opens on release with a confirm tick; the arrow on a query row refines; a 400 ms hold opens the row's menu; past 1.5x text size the list scrolls instead.
- [ ] Type "otter", then "!w otter", then "12*12". Expect: nine rows with an "otter" search kept second; "Search Wikipedia" for the bang; "= 144", which copies with a "Copied 144" toast on a tap and offers Copy on a long press. A Mac tab row shows a laptop and its host and opens as a synced tab.
- [ ] **Android:** inline completion (step 42). **iPhone:** type "goo". Expect: "gle.com" highlighted after the caret; Backspace removes only the highlight; Return opens google.com; with a Japanese or Chinese keyboard no highlight appears.
- [ ] Type a word with more suggestions than fit. Expect: the next row peeks faded at the keyboard's edge; slide from the first row down onto the keyboard and lift: the row laid out there opens, with a tick per row on the way. (The peek and the slide are seen on Android; the ticks, and the slide on an iPhone, are not.)
- [ ] Watch the tray as you type and clear. Expect: the caption, rows and empty tray crossfade; the Incognito label fades and grows from 0.9 at the toggle's edge; the field's text grows with the text size; past 1.5x rows wrap.
- [ ] Copy a link, open the tray; copy plain text, open it again. Expect: "Link You Copied", then "Text You Copied".
- [ ] **iPhone:** with a link copied, open the tray. Expect: Paste and Go with no paste prompt; tap it: iOS asks to Allow Paste, Allow opens the link. Tap it again and refuse: the row goes and nothing opens.
- [ ] **Android:** add Ardia's three Quick Settings tiles and tap each, also on a locked phone. Expect: Search opens the tray, Voice Search the voice screen, Incognito Tab an Incognito tray; a locked phone asks to unlock first.
- [ ] Tap the incognito chip. Expect: what Compose's `IncognitoChip` does on Android; on iPhone a one-item menu, as SwiftUI shows.
- [ ] With TalkBack or VoiceOver on, move to a row's refine arrow. Expect: reachable, read as "Refine" and the row's title; each row's menu items are listed as actions; Close Search can be activated.
- [ ] Tap the mic in the tray, then Cancel. Expect: the keyboard goes down over the voice screen and comes back on the tray. **iPhone:** allow speech and the microphone and say "otters": the words appear as you speak and the search runs; say nothing: after a few seconds it says it didn't hear anything. Watch the voice screen: the transcript crossfades as words arrive, the logo has a soft shadow, on iPhone the waveform eases.
- [ ] Select text in another app and choose Search in Ardia, and run a web search into Ardia (Android steps 4 and 5). Expect: results open at once. Open the voice shortcut: the voice screen opens over the tray. Open a tab widget's link to an archived tab: it is restored; to a private tab: nothing happens. **iPhone:** share a page to Ardia from Safari: it opens in a new tab, as shared.

**4. A page**
- [ ] **iPhone:** on a page with history, drag right from the middle. Expect: the previous page slides in with a tick under your thumb as it commits; a short drag springs back with no tick; a drag on a sideways carousel scrolls it and doesn't go back. (Android: steps 21, 29 and 35.)
- [ ] **iPhone:** at the top of a page, pull down past the spinner. Expect: a light tick, the spinner turns, the page reloads.
- [ ] Scroll a long page. Expect: the bar collapses with Compose's `Motion.barCollapse` spring and travel on Android (on iPhone, main's host pill replaces this). On a page whose colour changes as it scrolls: the bar's colour follows within a quarter of a second.
- [ ] Open the page menu, then drag its sheet down. Expect: it follows the finger and the dim lightens; a short drag springs back; a long drag or a flick closes it; with Reduce Motion it fades.
- [ ] **Android (Material You off):** open the page menu on a page that has finished loading. Expect: it answers on the press and opens as the iPhone's medium sheet does: a card inset 8 dp from the sides and bottom, about 450 dp tall, with every corner rounded and a 60 dp drag handle; its rows don't scroll there. Drag it up: it grows into the full sheet, edge to edge from the safe top, its bottom corners square, and its rows scroll. A drag down returns the card, and a drag down from the card, or a flick, slides the whole card away. With TalkBack on it opens full. Tap Site Settings. Expect: the menu slides away and Settings rises at Site Settings at the same time, with no pause between them; Back closes Settings and the menu stays closed. With TalkBack on, nothing in the closed menu is read or focused.
- [ ] From the page menu: pin to the Mac, Find, Reader, Copy Link. Expect: bottom-bar buttons and a landed tab swipe give haptics; **iPhone:** pinning gives a success haptic and the title's message lasts 1 s and crossfades; the title moves under the buttons at accessibility sizes; Find opens 350 ms after the menu closes and the bar slides away under the find bar. A link's Copy Link says "Copied Link Without Trackers".
- [ ] Open Reader. Expect: text can be selected, a size change animates, and a lead image that isn't a web address is skipped.
- [ ] Open the page menu, Reader and a long-press menu in turn. Expect: the status-bar icons stay readable over each.
- [ ] Long-press a link. **iPhone:** the system menu shows Open in New Tab, Open in Background, Copy Link, Share and Download Linked File; Open in Background leaves you on the page; Share isn't offered while a sheet is open. **Android:** the app's drawn menu.
- [ ] **iPhone:** turn on Desktop Site. Expect: the page reloads as desktop, as SwiftUI's `toggleDesktopSite` does.
- [ ] **iPhone:** allow, then refuse, a site's camera, microphone and location requests. Expect: Allow and Don't Allow reach the page; the answers last until the app is relaunched (saving them waits on Site Settings, "The iPhone redesign" item 13).
- [ ] **iPhone:** a file input. Expect: WebKit's own picker, and Take Photo works. **Android:** steps 13 and 14.
- [ ] **iPhone:** play a video full screen. Expect: it covers the bottom bar and hides the status bar and the home indicator.
- [ ] A site asks to send notifications; start a download. Expect: on Android the request and the download notification as Compose's `PageRequests.kt` show them.
- [ ] Turn on Airplane Mode and open a page; turn it off. Expect: the offline page with a Wi-Fi-off icon, then a reload by itself (Android: step 36).
- [ ] Load a page that fails, then Try Again. Expect: the failure view's icon, title and Try Again as Compose's `PageLoadFailure.kt`.
- [ ] With Android's touch feedback off, use the deck and the bar. Expect: no haptics. On: the deck ticks per card while scrolling, a flick-close taps, Close All's confirm presses. iPhone keeps its impacts.
- [ ] Scroll a long page, kill the app and relaunch; also leave it in the background until the page is discarded, then come back. Expect: the same tab at the same offset both times.

**5. The deck and the tab pager**
- [ ] Scroll a page, then open the deck at once. Expect: the card shows the page as it is now.
- [ ] Hold a card for 400 ms; drag one slowly upward; tap a card right after a scroll settles. Expect: the hold opens its menu without scrolling, the slow drag lifts the card, the tap opens the card under the finger.
- [ ] Press Back in the deck. Expect: the selected tab opens with the expand animation. The card menu lists Send to each device and Pin to Mac; a lifted card can't be tapped open; a deck of 40 tabs scrolls without stutter.
- [ ] Open the deck from the start page. Expect: cards fade in; the backdrop and bar fade with the open; pictures fade in; two pages of one site share a placeholder colour; cards have the native shadow; a tab sent from the Mac shows "From Your Mac" until opened; the archive card scales in. With Reduce Motion: cards close, open and settle without springs.
- [ ] Long-press the bottom bar's tab button. Expect: the recent-tabs menu with Compose's haptic.
- [ ] Swipe the bar between tabs, and flick again while it settles. Expect: the incoming card has an edge shadow; the second flick neither jumps nor switches twice; with Reduce Motion the pager settles without a spring.
- [ ] **Android:** swipe slowly between tabs in a coloured space, light and dark. Expect: the space's colour shows between the pages, never black.
- [ ] **Android:** on a page, swipe up from the bottom bar slowly, then let go short of about 90 dp; again past it; then a short fast flick. Expect: the live page follows the finger, shrinking toward its own card in the deck with the other cards waiting behind it; the short swipe springs back with the page, its scroll and the bar as they were; the long swipe and the flick land the page in its card with the header and the other cards coming in, then the deck's bar takes over without a jump; the card is centred.
- [ ] **Android:** tap a card. Expect: it grows back into the page, the page takes over once laid out, and the bar cross-fades back.
- [ ] **Android:** start a swipe up and press Back, or pull the notification shade down, mid-swipe; also press Back just after letting a swipe go past its commit. Expect: the cancelled swipe springs back and never opens the deck; Back after the commit does nothing until the deck shows, and never takes the page back a step.
- [ ] **Android:** with Remove Animations on, swipe up and tap the tabs button. Expect: the page cross-fades into its card without following the finger, and a card fades back into its page.
- [ ] **Android:** in landscape, swipe up on the bar; with TalkBack on, open the deck from the Tabs button. Expect: the page lands on the landscape card; TalkBack never reaches the waiting deck under a page, and reads the deck once it shows.
- [ ] **Android:** with gesture navigation and then 3-button navigation, open the deck and the start page from a page, then focus Search Tabs. Expect: the deck's and the start page's bars sit exactly where the browsing bar does, clear of the gesture handle, and don't move during a swipe up; with the keyboard up, Search Tabs sits 8 dp above the keyboard with no extra gap for the navigation bar.
- [ ] **Android:** open the deck with more tabs than the archive offer needs; close it and open it again; then dismiss the capsule. Expect: the capsule on every open until dismissed, then never again; picking an interval also retires it.
- [ ] **iPhone:** with VoiceOver on, swipe up or down on a card. Expect: it moves between tabs; the Tabs button answers a double tap.
- [ ] **iPhone:** press the deck bar's three buttons. Expect: they light up and flex under the finger as SwiftUI's do; with Reduce Transparency on, they turn white with an edge.
- [ ] **iPhone:** the deck's animated backdrop, frosted controls and glass bar on a device, with Reduce Motion and Reduce Transparency switched on and off. Expect: each switches as SwiftUI's does.

**6. The Archive**
- [ ] Open the Archive with tabs archived over a week. Expect: headers read Today, Yesterday, a weekday within six days, then the date (the year only when it differs), pinned with a tinted background; rows show a plain favicon; restoring ticks; Delete All warns and is disabled when empty; a search with no results shows the magnifier; an empty Archive shows its tile even while searching; Android Back clears a search first; on iPhone a swipe reveals Delete rather than deleting.
- [ ] Leave a tab longer than the archive interval with the app open. Expect: it is archived within 15 minutes.

**7. Sync and Spaces**
- [ ] **iPhone:** leave the app for an hour with the Mac open, then open it. Expect: the Mac's tabs are current without waiting.
- [ ] Send a tab from the Mac. Expect: a toast names it for about two seconds on both phones, and tapping it opens the tab.
- [ ] Settings › Sync › Connect to Your Mac › Scan Code, at the Mac's code. Expect: the scanner covers the whole screen with four corner arms; "Not an Ardia sync code." fades in for a wrong code; Cancel and Android's Back stop the camera; the status bar reads. **iPhone:** the code is outlined when found, pinch zooms, and it connects without typing. (Android: steps 19 and 28.)
- [ ] Enter Recovery Phrase (the scanner's button says the same). Expect: it slides in from the right over the connect page; the counter and footer crossfade as you type; on iPhone the keyboard is ASCII and a drag on the list dismisses it. **iPhone:** copy the phrase on the Mac and tap Paste: the words fill in with no "Allow Paste" question; Add a List does the same with an address.
- [ ] Open Spaces with the Mac connected. Expect: pinned tabs show their symbols; what you open or expand is kept when you come back; new rows fade in; the header crossfades; at 1.5x text size tab icons grow, titles take three lines and tiles drop their titles; a long press offers its menu to TalkBack and VoiceOver. With sync off, the empty state opens Connect. **iPhone:** the banner icons are the system's.
- [ ] Open a Spaces row, then type its host in the tray. Expect: it is offered as a visit you typed (`AppModel.kt` `openRemote`).
- [ ] While Spaces is connecting, drag its sheet down. Expect: it doesn't close.
- [ ] Turn Match My Mac off while the Mac has a custom theme. Expect: the colour Compose's `choiceAfterMatchToggle` keeps.

**8. Settings**
- [ ] Toggle Site Settings and filter-list switches quickly. Expect: no switch snaps back for a moment.
- [ ] **iPhone:** Clear Browsing Data from Settings. Expect: the "Cleared" toast shows above the sheet. Sign in to a site, use the phone for a day, then clear Last Hour with Cookies and Site Data on: you are still signed in.
- [ ] **iPhone:** Restore Defaults and Remove List. Expect: today centred dialogs; action sheets once the native menus land ("Decided by the owner").
- [ ] **iPhone:** tap About's links and a filter list's link. Expect: they open where SwiftUI's `Link` opens them.
- [ ] **iPhone:** once the build carries the web-browser entitlement, Settings › Default Browser › Open Default Apps. Expect: the system's Default Apps page; choose Ardia and come back: the page says Ardia is your default browser.

**9. Toasts**
- [ ] Raise a toast, hold it, then drag or flick it down; raise the same one twice; raise one with the keyboard up. Expect: it slides up from slightly smaller and slides down as it leaves; a finger holds it; a drag or flick down dismisses it; a short drag springs back and it leaves 1.2 s later; the same toast doesn't replay; with the keyboard up it sits at the top; VoiceOver reads it; a tab from an iPhone shows a phone.
- [ ] In Light and in Dark, over a white page and a black page, raise each card with `ArdiaToast cleared`, `sent` and `received`. Expect: one near-opaque card as wide as the bottom bar (its edges on the bar's edges), never gray or see-through, a hairline edge and a soft shadow; a 26 point tile (the warning on amber, other toasts' icon on a neutral tile); the title, then the detail under it in a lighter ink; at most one capsule button; no card ever shows a progress line.
- [ ] Download a small file. Expect: no card at any point; the address bar's slot shows a check in the theme's accent that fades about 1.5 s later. Download a large file slowly (see the slow-download recipe in the main session's notes). Expect: after about 0.8 s a ring fills at the address bar's trailing side before ···, nothing pops up, then the ring turns into the check and fades; scroll until the bar collapses: the ring sits on the pill. Tap the ring: Downloads opens alone (titled Downloads, no History or Bookmarks switcher) with the download under "In progress", its percent and bar; tap × on it: the row goes and nothing follows. Make a download fail (for example a link whose server drops it): an amber "!" square takes the slot and stays; VoiceOver or TalkBack says "1 download failed" once. Tap it: Downloads opens alone with the file under Failed, its reason and Retry, and the warning is gone; Retry downloads it again under the same name. Fail one again and open Downloads from the deck's ⋯ menu instead: the switcher is there and the warning clears. Fail one in Incognito, then close the last Incognito tab: the warning and its row go. With Reduce Motion on, the check only fades.
- [ ] **Android:** with notifications allowed, pull down the shade during a slow download, after it finishes, after a failure and during an Incognito download, and lock the phone during the Incognito one. Expect: a silent "Downloads" notification with the file name, the site and a filling bar plus Cancel ("2 downloads" grouped when two run); "Download complete" with the name and size, which opens the file and clears; "Couldn’t download <file>" with the reason and Retry, which retries as the Downloads row does and clears the bar's warning; Cancel ends the download with nothing following; the lock screen shows only "Incognito download"; turning notifications off changes nothing else.
- [ ] Raise a toast over Settings, Library, Archive and Spaces, with the page bar collapsed to the host pill, and with the bar scrolled away. Expect: over a sheet it sits one gap above the safe area, over the pill one gap above the pill, and with no bar one gap above the safe area; over a full bar or the deck bar one gap above that bar.

**10. Outside the app (iPhone; Android's are steps 1 to 18 and 31)**
- [ ] With a page open, look at the Mac's Dock. Expect: a Handoff icon offers the same page; private tabs never offer one.
- [ ] Say "Open Otter in Ardia" for an open tab; add Shortcuts' Open Tab action and run it. Expect: Ardia switches to the tab; the action lists your tabs with their sites.
- [ ] In Spotlight, type a word from an open tab's title and tap the result; do the same for an archived tab. Expect: Ardia opens that tab; the archived one comes back from the Archive.
- [ ] Touch and hold the app icon. Expect: Search, Voice Search and New Incognito Tab each open what they say.
- [ ] Add a Lock Screen widget and a Control Center control, and the search widget. Expect: each opens the right link; the search widget follows the profile colour and Match My Mac.

**11. Media: background play, Picture in Picture, the mini player (iPhone)**
- [ ] On m.youtube.com, play a video inline with sound, then go Home. Expect: it keeps playing (audio, the Island), stays inline in the page with no "playing in picture in picture" placeholder, and the page and every other tab are drawn when you come back (#4836).
- [ ] Play it full screen, then go Home. Expect: it floats into Picture in Picture by itself. Tap the PiP's return button: Ardia opens on that video's tab and the video carries on inline.
- [ ] Play it inline, tap Picture in Picture in the mini player (from another tab), then go Home. Expect: it floats, and coming back through the Island or the PiP's return button shows the pages, not a blank tab.
- [ ] Pull down Control Center over a playing video, then close it. Expect: no PiP is left floating once Ardia is back.
- [ ] Play the video inline and go Home. Expect: no PiP; the sound keeps playing. Lock the phone. Expect: the Lock Screen shows the video's title and artwork with play/pause; pause and play there work; YouTube's next track works if the video is in a playlist. Write down what the Lock Screen and Control Center showed (title, artwork, buttons): if nothing, WebKit publishes no Now Playing for us and the bridge in "Web video in the background" is needed.
- [ ] Turn Keep playing in the background off, play a video and then music (an audio-only site) and go Home each time. Expect: each pauses and stays paused. Switch tabs while one plays: the page decides for itself, as in any browser.
- [ ] Play music on a site that sets Media Session (YouTube Music, SoundCloud), then open another tab. Expect: the mini player rises above the bar in about 0.2 s with the artwork and title; play/pause answers on the touch; skip moves by the chosen length, or to the next track on a playlist site; a tap goes to the tab and the mini player leaves; close hides it and the music keeps playing.
- [ ] With the mini player up, open the deck, the start page, then the search tray. Expect: it stays above the bar on the deck and start page and leaves while the tray is up; a toast shows above it, not over it.
- [ ] Play in an Incognito tab, then switch to the normal tabs. Expect: the mini player shows only on the Incognito side, with the favicon, never artwork.
- [ ] With Reduce Motion on, open another tab while something plays. Expect: the mini player fades in place without rising.
- [ ] Play a video, tap the mini player's Picture in Picture button from another tab, then the PiP's return button. Expect: Ardia shows that video's tab, drawn. Repeat with the video paused in the floating window, and with its X: both go to the video's tab (the owner's call, since public API can't tell the two buttons apart).
- [ ] After that, switch to another tab (the mini player hides for media on the tab on screen), then tap the mini player card. Expect: the page shows, never blank; a page that drew before and comes back blank is hosted again (`blankRecovered` with `step` `rehost`, logged in lab builds), and reloaded once only if it is still blank after that (`step` `reload`); a page the rehost brings back is not reloaded.

**12. Lab builds only**
- [ ] Launch with `ArdiaDemo`, then each `Browse…` and `Ardia…` argument in "Launch arguments on Android" and "Launch arguments on iPhone" below (Android: step 41). Expect: eight demo tabs with Sintra selected, nothing written to the real store, the demo Macs in Spaces; each argument does what it does in the native apps at the same delays (6 s browse delay, 600 ms sheet, 1.5 s toast, 3 s deck open, 1.2 s deck script start); `ArdiaDeck` steps play in order; the pager freeze and script hold and swipe as Compose's do.

Not audited at all: Compose's `SyncSetupContent` internals inside onboarding.

### Deliberately different

- The swipe into the deck is aimed at the page's own card, where Safari's page stays centred (the owner's review of
  the first build, 2026-11-18: the page must not shrink past its card and grow back).
  - **Safari:** during the pull the page stays centred and shrinks to about 56% of the screen; on release it grows
    into its tile and moves there.
  - **Ardia:** the page's frame goes from the full screen toward its card's frame as the finger travels, so in the
    stack it moves right as it shrinks, and it is never smaller than the card.
  - **Kept from Safari:** only the page shows during the pull, over the deck's backdrop; the other cards and the tab
    view's controls come in at release; the commit distance; the return.

- The new-tab search panel (build 19, the owner: "decrease the height of the url bar", "it should continue to bottom
  not be cut around keyboard", "the roundedness is weird around the url bar", "better to have the eyes icon in the
  url bar and be clickable"):
  - **Field:** the standard 47.5 pt Search field at the standard size, where it was a 56 pt field in 22 pt type.
  - **Incognito:** the address bar's thin specs (`eyeglassesThin`, 26 pt) inside the field, after the mic, and a tap
    on it switches Incognito, as the field does when editing a page's address. The 44 pt circle beside the field is
    gone. Main draws SF `eyeglasses` at 17 semibold here.
  - **Under the keyboard:** the panel's card runs on behind the keyboard to 8 pt above the screen's bottom
    (`trayPanel` sits the keyboard's lift below the screen and the stage lifts it back); its rows still end 8 pt above
    the keyboard. Both a new search and editing a page's address use this Arc panel, at the fixed Arc height (the
    field plus four rows), with the current page as the first row when editing its address: the owner's later
    decision in #3118 (89c839bacf), which replaced the shorter panel that used to float above the keyboard when
    editing an address.
  - **Placement:** one rule in `searchPanelTokens.ts` (`searchPanelPlacement`, `searchPanelPlace`) picks one of three
    modes. `underKeyboard` is the phone layout's Arc panel above: top corners only, the card running on under the
    keyboard. `aboveKeyboard` is a card rounded on all four corners, inset from the sides and floating above the
    keyboard, only as tall as its rows up to the Arc height; the half-open Duo's `split` layout uses it, and so does
    the React Native fallback tray in any look other than the redesign. `commandBar` is the wide layout's command bar
    under the card's top (open Duo).
  - **Height:** derived, not fixed in points: `searchPanelHeight` is the field inset, the field, the gap above the
    rows, four row pitches scaled with the text size, and the bottom inset; a floating panel takes the smaller of that
    and the field block plus its rows' measured height (`searchPanelPreferredHeight`).
  - **Corners:** every search panel's corners are concentric with the field's capsule: the field inset plus half the
    field's height (`searchPanelRadius` in `searchPanelTokens.ts`, so it grows with the field under Dynamic Type),
    passed to the native morph as `panelRadius` and used by the wide layout's command bar too; they were 26, tighter
    than the field's own curve allowed.
  - **To watch:** `new_tab_search_opened` should hold its level after the release.
  - **Pinned sites in the panel** (#4251, tester feedback: + and the address opened the same empty panel, and the
    space's pinned sites, used as bookmarks, took two steps to reach): + (the browsing bar's, the deck's and the start
    page's) opens the panel with the selected space's pinned tiles inside it, above the field, while the field is
    empty, as Safari shows Favorites above the keyboard: one panel, tiles then field then suggestions, on the panel's
    own surface and padding (the owner, on #4254: a separate card above the panel "doesn't make sense"). Tapping the
    address still edits the page's address with no tiles; typing hides them and clearing the field brings them
    back; Incognito, sync off and a space with no pins show none.
    - **Reused, not forked:** `NewTabPins` draws Spaces' `Tiles` and menus (`pinnedLinkMenu`, `pinnedFolderMenu` in
      `SpacesParts.tsx`), and a tile opens through `openRemote` with its pinned key, so a pinned tab already open is
      switched to (`pinned_tabs_refound`). The tiles come from the sync view already in memory; nothing is fetched
      when the panel opens.
    - **Layout:** `PanelPins` sits in the panel's clip above the field in both trays (`StagedTray` on iPhone,
      `TrayLayer` on Android's redesign), and the panel grows by the tiles' height (`usePanelPins`), so the field and
      the rows keep their place above the keyboard; when the tiles go, the panel's top comes down and the field
      doesn't move. The tiles' height is estimated from the pin count, width and text size (`tilesHeight`) for the
      first frame, then measured and remembered. It is capped at the room the keyboard leaves above the field and the
      rows (`pinsRoom`), and a space with more pins scrolls inside that cap. On iPhone the stage is told the field sits
      below the tiles (`fieldTop` and `fieldCenter` grow by their height), so the morph and the pill line up with
      the field, not the panel's top. While the panel closes, its last tiles stay drawn (and take no touches), so
      the panel doesn't shrink mid-close.
    - **They leave at once:** typing, Incognito, the address tap or a space with no pins removes them in the same
      render, with no exit fade, so nothing outgoing takes a touch. Every open (tile, long-press Open, a folder's
      row) checks again at the press, against the pin as sync has it now: search still open in the same session,
      the field empty counting a keystroke still waiting for its frame (`searchFieldText`), not Incognito, the same
      space, and the pin or folder row still there, whose current address is what opens, and only an address
      `openRemote` accepts (`opensRemotely`, http and https): a `chrome://` pin opens, counts and exits nothing.
      Copy Link and Share go through the same check when chosen (session, space, Incognito, pin present), and the
      tiles are keyed by session and space, so a press held across a newer session over the same panel is
      cancelled with the old tiles instead of finishing on the new handler. A pin open leaves search
      with the submitted exit (`settleSearchAsSubmitted`, and the Android panel departs), as a row does, not the
      cancel morph.
    - **Menus:** a long-press or folder menu is built from the current pins each render, so a pin the Mac moves shows
      its new address and a removed folder row leaves the open menu; it belongs to the panel's session, the space
      and its pin, and if any of them changes or the panel closes it goes and its `coverTray()` is released, so
      Android's predictive Back works again. Closed without a choice, it hands screen-reader focus back to its tile
      (`useFocusReturn`). Both menus stop at the keyboard's top as a hard limit (`roomAbove`, `keepAbove`); on
      iPhone a folder menu measures its tile shifted by the stage's lift (`anchorShift`), since Fabric's measure
      doesn't see the transform the native stage applies.
    - **Material You:** the same tiles at the top of the search sheet, above its rows.
    - **To watch:** `new_tab_pins_opened` against `new_tab_search_opened` on iPhone, filtered by the envelope's `platform`; `new_tab_search_opened` isn't counted on Android.

- Settings, Archive, History and Bookmarks keep one neutral background, the system's grouped background, whatever
  space is shown (build 19, the owner: "as different spaces have different bg we shouldn't carry that everywhere").
  - **Main** tints every one of these pages with the shown space's window tint, so Settings changed colour with the
    space behind it.
  - **Ardia:** the space's colour stays where the space is: the start page, the deck and the Spaces sheet. The
    Appearance row's icon still takes the chosen colour, and the colour picker is unchanged.
  - **Where:** `SettingsChrome` in ArdiaDesign's `SettingsPieces.swift`, which every Expo UI settings page, the Archive
    and the library pages apply.

- A page that isn't secure shows a red open lock in the bar, not the words "Not Secure" (the owner's decision,
  16 Nov 2026: "we can show open lock with red i guess see the arc for that").
  - **Where:** the redesigned bar's address capsule, the collapsed host pill, and the Duo toolbar. The lock
    takes the site icon's slot at the site icon's size, so the address starts at the same x on a secure and an
    insecure page, and the stage's face snapshot and the landed pill carry it.
  - **Glyph:** SF `lock.open.fill` on iPhone; on Android a drawn glyph in Material's `lock_open` shape (filled body
    with a keyhole, the shackle open on the left). Colour: the destructive red token, `#FF3B30` light and `#FF453A`
    dark, replacing the bar's orange.
  - **Words kept:** the address's accessibility label still says "Address, Not Secure" and the pill's value says
    "Not Secure, <host>". Every place a tap explains a page's security keeps its text.
  - **Main** shows the words (`BarControls.swift`). Arc's own indicator hasn't been measured here; the capture from
    Arc Search on the F4 decides whether shape, size, colour or position change.

- Page load progress shows in the bottom bar's address, not as a line at the top of the screen (#4633, the owner's
  "capsule wash"). A soft tint of the space's accent fills the address capsule from the left with the page's real
  progress, behind the host and glyphs, then sweeps to the end and fades when the page finishes.
  - **Where:** the redesigned bar's address capsule (`floatingBarLoadWash`, under `pullGlyphs`) and the folded host
    pill (`hostPillLoadWash`, under `hostPillContent`), so it fades with their glyphs when the bar folds, returns from
    the deck or is pulled; Material You's address field (`materialBarLoadWash`) and folded pill
    (`materialBarPillLoadWash`) in the scheme's primary. Each is clipped to its own capsule. The original design and
    the Duo's wide layout, whose bars sit at the top, keep `PageProgressLine`.
  - **One progress, two capsules:** `useBarLoadWash` (`browsing/barLoadWash.ts`) runs once per shown page and hands the
    same two shared values (fill and opacity) to the bar and the pill, so a fold or unfold mid-load never restarts it.
  - **Motion, all on the UI thread:** a custom Reanimated animation (`washFrames`, built with `defineAnimation`) steps
    `stepWash` (`lib/loadWash.ts`) every frame and writes the shared values; React never renders per tick, and the
    animation ends once the wash rests (`washRests`): idle after a finish, or, mid-load, once the fill has reached the
    trickle's ceiling and the tint is fully in, so a page that stalls for seconds stops costing frames until its next
    report. Each progress report restarts it; a restart after a rest starts its clock afresh. The fill is a tinted strip
    moved by `translateX` inside the clipped capsule, never a width or scale, so the rounded ends never squash, and
    its leading edge is a 28 point gradient to transparent. It reveals after 120 ms (a cached page never flashes),
    fades in over 150 ms, and chases the reported progress on a critically damped 0.42 s response (no overshoot) that
    never moves backwards within a load. Between WebKit's sparse reports it trickles toward 0.1 past the real
    progress, capped at 0.9, slowing as it goes, so it never sits frozen and never runs ahead of the page. On finish
    it sweeps to the end in 200 ms (ease-out cubic), then fades over 280 ms and resets unseen. A new load during the
    sweep or fade fades the old fill out in 90 ms and starts from empty under zero opacity. A failed or stopped load
    finishes the same way.
  - **Tab switches** jump to the shown tab's state at once: a tab already past 8 % shows at its progress with no
    reveal, a finished one shows nothing, and a tab whose load has barely started waits out the reveal like any load.
  - **Reduce Motion** shows a steady full tint that only fades in and out, with no sweep.
  - **Tint:** the space's accent ink for the capsule's shade at 16 % (light) or 24 % (dark); Incognito uses the neutral
    accent at 8 % or 12 %; Material You uses `primary` at 16 % and `onSurface` at 10 % in Incognito
    (`loadWashLayout` in `ui/tokens.ts`). It is hidden from screen readers and takes no touches; the address keeps the
    page's one busy cue.
  - `-BrowseLoadFreeze <progress>` (iPhone, with `-ArdiaDemo YES`) and `--es BrowseLoadFreeze <progress>` (Android, with
    `--ez ArdiaDemo true`, lab and debug builds) hold the wash at that share, with no trickle, for captures.
  - `-BrowseJsStall <ms>` (lab builds with `-ArdiaDemo YES` only; release bundles drop it) blocks the JavaScript thread for
    that long every 50 ms while any page loads, to measure the wash under JS load.
  - Watch `usage_counts.bar_load_washes` (never for Incognito tabs). The motion still needs a device capture on both
    phones; `lib/loadWash.test.ts` checks each rule.
  - Watch `usage_counts.bar_load_washes` (never for Incognito tabs): a load that lasted past 120 ms while its loading
    line or Material You wash was shown.

- Page swipes and the bar's fold on iPhone (the browsing overhaul, H3, H5, M1 to M3; Luke: "it doesn't really feel
  like a proper web browser"):
  - **Chained swipes:** in Anywhere mode, an in-history back or forward swipe that starts while the last in-history
    swipe settles is taken, not refused; a settling close or reopen swipe past history still blocks another swipe.
    Edges mode continues to use WebKit's built-in interactive gesture for in-history edge swipes, with the custom
    recognizer handling only past-history edge swipes. In Anywhere mode, the last swipe's spring jumps to its end, its
    navigation commits and its snapshot goes, and the new swipe starts from the page underneath
    (`PageGestures.settleNow`). Every committed swipe uses WebKit's directional `goBack`/`goForward` traversal
    (queuing chained directional steps until `currentItem` advances and canceling on reversal with `stopLoading()`),
    preserving WebKit's skippable-entry filtering. Past-history swipes recheck live history at settle before closing
    or reopening a tab. The snapshot over a committed swipe fades as soon as the page commits, finishes a
    same-document navigation, or advances `currentItem` and finishes loading for same-URL `pushState` traversal, plus
    up to 50 ms for its first paint within the 0.6 s cap (and starts immediately at 0.6 s if neither arrives), instead
    of after a fixed 0.25 s hold.
  - **Starting a swipe:** the direction is decided by where the finger has gone once it has moved 10 pt (sideways by
    1.6 times more than up or down), not by its speed at that moment, so a slow deliberate drag works. Velocity is
    still the fallback before 10 pt.
  - **Settling:** the spring's starting velocity is the finger's speed over the distance left to travel, not over the
    whole width, so a flick that is nearly done lands at its own speed.
  - **No haptic** on a page swipe in either mode, as in Safari. The tab pager's haptic is unchanged.
  - **The bar comes back at the bottom of a page,** as Safari's toolbar does: reaching the end of the content while
    dragging or gliding unfolds it (`ScrollDirectionTracker`). A page that doesn't scroll never folds.
  - **A fling folds at once:** while the finger is down, the tracker adds the finger's velocity projected 0.12 s
    ahead to the distance scrolled, so a quick flick crosses the 24 pt threshold on its first frame.
  - The fold itself still reaches the bar through the page state and a React render; moving it to a direct event on
    the UI thread is a follow-up.
  - **Find bar:** rides the keyboard on the UI thread (`useAnimatedKeyboard`, a `translateY` only), where it jumped
    to the keyboard's final height on one frame, and rises 8 pt into place with a fade (220 ms, ease-out); Reduce
    Motion keeps the fade only.

- Page errors, downloads and link previews on iPhone (the browsing overhaul, PR 3; Luke: "it doesn't really feel like
  a proper web browser"):
  - **Try Again** loads the address that failed. A load that fails before it commits leaves WebKit's current item on
    the page before it, so `reload()` used to reload that page, and the automatic retry when the phone came back
    online did the same. The failing address comes from the error (`FailedLoad`) and is kept until the next load
    starts.
  - **Failures after commit** show the failure view too, where they were ignored and left a half-drawn page with no
    message (a connection that drops mid-page). Try Again reloads the committed page.
  - **Certificate errors** read as Safari's: "This Connection Is Not Private", and "This website may be impersonating
    “host” to steal your personal or financial information. You should go back to the previous page." Show Details
    adds why it happens and Visit Website, which asks first and then lets that exact host, port and certificate
    through for the session (`CertificateExceptions`, memory only, Incognito kept apart and forgotten with its
    session). The page's native `security` reads `insecure` and the address bar marks it Not Secure (`pageIsInsecure`),
    clearing immediately when the tab navigates to another origin.
  - **Downloads ask first**, as Safari does: `Download “name”?`, with View and Download when the page could show the
    file itself, and Cancel and Download otherwise. Both suggested names and URL path segments are cleaned of path
    separators, dot segments, control and format characters (`ResponseDownload.sanitizedFileName`) and shortened to 80
    characters (`ResponseDownload.shownName`), and `DownloadManager.uniqueURL` applies the same sanitization with a
    200-byte cap. Action downloads allow only `http`, `https`, `blob` and `data` schemes, and superseded, navigated or
    discarded prompts always cancel. Download Linked File from a link's menu doesn't ask.
  - **Link previews:** a long press on an `http` or `https` web link (`LinkPreviewPolicy`) shows the page live above
    its menu, in a separate web view on the tab's own data store with the content blocker updated across redirects, no
    dialogs, no touches, no inline media or autoplay, no attachments or downloads, no auth prompts or TLS bypasses, and
    no other apps. Tapping the preview opens the link in the tab.
  - **Telemetry:** Watch `usage_counts.pages_retried` (manual Try Again taps on both phones) and, on iPhone,
    `certificate_warnings_bypassed`, `download_prompts_accepted`, and `download_prompts_dismissed` — all consent-gated
    counts only, never in Incognito and never with URLs, sites or file names.

- Collapse Bottom Bar on Android is enabled when no valid saved choice exists. Explicit on and off values,
  including imported values, win. iPhone keeps its existing default and spring. Android keeps the 30 dp host pill
  mounted but hidden from touch and accessibility while expanded. Collapse and expand run iPhone's fold on
  iPhone's spring (0.26 s, no bounce): the bar shrinks to 62 % into the pill as the pill grows out of it, and the
  pill's surface fades with it: Android's glass is a view the app draws, so it can sit under a fade. On Android the bar and the pill cast no shadow:
  inside the folds' hardware layers a shadow was cut flat at the pill's edges, and without the layers the shadows laid
  a grey strip the bar's height across the page (POCO F4, 2026-11-20). Remove animations snaps to the endpoint. The page's
  direction update no longer waits for a second effect to choose the toolbar state. Tapping the pill expands it;
  the next upward then downward scroll can collapse it again. The deck keeps its own motion settings.
  Watch the consent-gated `usage_counts.bottom_bar_collapses` count, never recorded in Incognito; on iPhone it
  counts only the open Duo's squeeze. This measures
  collapse use, not frame smoothness. Smoothness and viewport resize counts still need real-device captures.
  The collapsed-pill reservation fix (#8187) adds no telemetry: it computes a deterministic layout inset, adds no
  user action, and keeps this existing consent-gated daily count. Geometry regressions belong in `barCollapse.test.ts`.

- The page under the bar (the owner's decision, 2026-11-16, revised 2026-11-22).
  - **iPhone:** the page runs full screen under the glass bar, and WebKit gets the covered edges as
    `obscuredContentInsets`, so fixed footers and the page's last lines stay above the bar.
  - **Android, with Collapse Bottom Bar on (the default):** Android's WebView has no obscured-insets equivalent
    (only `viewport-fit=cover` pages on WebView 140 and later get `env(safe-area-inset-*)`). The page reserves the
    collapsed pill's top edge from the screen bottom (#8187): navigation inset plus Material You's bar inset and
    pill height, or Liquid Glass's floating control bottom plus its host pill height. `collapsedPillBottom` shares
    the rendered layout tokens. This reservation stays constant through folding and unfolding, so scrolling never
    resizes the page. Full-screen video, Find and search clear it. iPhone keeps its full bar scroll inset.
  - **Android, with Collapse Bottom Bar off:** the bar never moves, so the page stops at its top and the band
    under it takes the page's bottom tone; otherwise the page's end could never scroll clear of it.
  - **A page that fits the screen** (#7361): a page whose own document can't scroll gives no scroll to fold the bar
    with, so its fixed footer (a checkout or Add to Cart button) would stay under the bar for good. `BrowsingScreen`
    passes `fittedBottomInset` (`fittedBottom` in `lib/barCollapse.ts`): the bar's height when the page runs under
    the bar, the bar's height less `pageOverlap` in the original design with Collapse Bottom Bar on, and 0 when the
    original bar never collapses or while full-screen video, Find or the search tray clears the bar.
  - **The fit rule** (`PageFit`, the same on both phones; `ArdiaDesign` on iPhone, `PageFit.kt` on Android), one per
    document and page width:
    - unfitted, the page is fitted when its content height is within the full height (1 pt or px of slack);
    - fitted, the room is released as soon as the content overflows the height left above the room, since the page
      then scrolls and a scroll can fold the bar;
    - a page that fits again right after a release (one that grows when its viewport shrinks, such as
      `max(100vh, calc(1640px - 100vh))`) settles fitted: settling unfitted would leave its footer under a bar no
      scroll can fold, while fitted it scrolls the little it overflows. A settled page still releases the room when
      its content grows past the height that made it settle;
    - a new document (Android: each `onPageStarted`; iPhone: `navigationGeneration`) or a new width starts
      unfitted.
  - **Where each phone applies it:**
    - iPhone raises `obscuredContentInsets.bottom` to the room, which is what lays `position: fixed; bottom: 0`
      above the bar, and sets `minimumViewportInset` and `maximumViewportInset` to it, which only moves `svh`, `lvh`
      and `vh`. It measures `contentSize` on content size, layout and page changes, and applies no room while the
      page is zoomed in past its minimum scale.
    - Android adds the room to the bottom band. It measures `contentHeight` on each frame, but only once
      `onPageCommitVisible` has shown the current document (so the outgoing page is never measured and slow
      subresources don't hold the footer under the bar), and only once the WebView has the band's height and a
      `postVisualStateCallback` after the band changed has come back, so the renderer's height from before the
      reflow is never read.
    A page that scrolls keeps the owner's 2026-11-22 choice above: full screen under the bar until a scroll folds it.
  - **One shape in JavaScript:** `pageObscuresInsets()` is true on both, and the bar code passes the same
    `obscuredInsets` and `toneInsets` on both (`obscuredBottom` in `lib/barCollapse.ts`). It also passes
    `obscuredColors`, the colours its own bars use: the page's remembered tone, or the theme's surface before it
    has one.
  - **What Android's page view does with them** (`PageView`, `PageBands`):
    - it lays the WebView out between the bands and paints the bands in those colours;
    - it samples the tone at the WebView's own edge;
    - it composes deck snapshots with the bands, so a card is the page as shown.
  - **The tone under the bars on Android** (2026-11-22): each sampled edge also keeps its strip's commonest colour,
    even when text or images keep any one colour from a third of it (`ToneSampler.shade`). The theme colour, the
    page's background colour and earlier samples are used only when they are on the same side of dark as that
    shade, so a site that declares a light `theme-color` but draws dark (Wikipedia at night) gets dark bars and a dark
    fade. An edge the latest sample can't tell keeps the last one sampled on the same document. iPhone still puts the
    theme colour first at the top.
  - **Revisit** if Android's WebView gains an equivalent of `obscuredContentInsets`: then hand it the bar's height
    as iPhone does, so fixed footers and the page's end clear the bar too.
- Long press on links and images in a page: iPhone shows WebKit's system menu with Open in New Tab, Open in Background, Copy Link, Share and Download Linked File (the SwiftUI app says Share…; Share has no ellipsis anywhere in the Expo app); Android shows the app's drawn menu from `page.longPress` (c317c5b8f).
- Voice screen status-bar icons: always light; Compose takes them from the light-mode tint although the screen is always dark (3a9ca2f10, `lib/statusInk.ts`).
- A link's `download="name"`: iPhone saves under WebKit's `suggestedFilename` as given (`DownloadManager.destination`), which WebKit fills from the response's Content-Disposition or the link's `download` attribute; Android names a download from its URL (`DownloadRules.linkName`, `URLUtil.guessFileName`) and, for a link with no type or disposition, from the response, as Download Linked File does, and reads no `download` attribute. A known gap, not to be added on Android without a decision (`SystemDownloadsTest`).
- Pin to Mac from the page menu: Android keeps Compose's toast, iPhone answers in the menu's title as SwiftUI does (5023ecabd).
- Paste and Go: on both. iPhone checks the pasteboard with `hasStrings`, `hasURLs` and `detectPatterns`, which show no paste prompt, and reads it only when the row is tapped (`PhoneClipboardModule.swift`); a refused prompt drops the row.
- Wording: each phone keeps its native app's words through one copy table per platform (`lib/platformCopy.ts`, 5db9a2263).
- On iPhone, Settings, the Archive and Spaces are toolkit screens in the system's own sheet (Expo UI's BottomSheet), as main's SwiftUI app shows them; on Android they share one drawn sheet, as Compose's `SheetHost` (3a9ca2f10). Bookmarks live in the Library sheet with History and Downloads, as main's do; Spaces shows none, as main's doesn't.
- On iPhone, menus are the system's own: `components/ui/MenuTrigger.tsx` shows UIKit's context menu (`ContextMenuView`, by tap or long press) and action sheet (`confirmInSheet`), with each call site's items and order taken from main's SwiftUI app; the toolkit screens use Expo UI's Menu and ContextMenu. Android has no system menus in the app: the same items open in the drawn menu (`components/ui/Menu.tsx`, submenus as a second page with a back row) and confirmations in the drawn action sheet (`components/ui/ActionSheet.tsx`), both made to the iPhone's measurements. A long press opens the menu at the finger, as Android's own menus do, where UIKit lifts the pressed view.
- Backdrops: native look views where the module has them, CSS gradients elsewhere; no Skia (the owner's decision).
- The code scanner is the module's own view (`ScanView`); expo-camera and its ML Kit are gone (00b9064e9).
- A suggestion whose text is an address opens that address, so a row tap does what Enter does (87bc6e89f).
- On iPhone a long address in the search field scrolls with a sideways swipe, selection and handles moving with it (`CompletingTextField`'s pan; `address_field_scrolled` counts it). Main's SwiftUI field, like Safari's, only scrolls by moving the cursor. A swipe that starts on the cursor or a selection handle still moves that; a mostly vertical one still pulls the panel down. Android's field already scrolls under the finger.
- A link that arrives during onboarding is held and only the last one runs afterwards (43753d1b5); both apps act at once.
- The deck bar sits 6 points above a three-button navigation bar instead of on it (2db78f033), placed from the screen the deck covers (22016d607); gesture navigation keeps Compose's numbers. The owner kept this on 2026-11-15: overlapping the system's buttons is worse.
- Find on Page is the app's own bar on Android; iPhone uses WebKit's find panel as SwiftUI does.
- Opt-in usage stats (Settings, What's Sent, onboarding's last step) exist only in the Expo app (c6ebf08a8, the owner's approval).
- Settings has no Appearance or Downloads rows because Compose has neither (f5d1ec9f2). On iPhone this is stale: main's SwiftUI has both ("The iPhone redesign", items 7 and 11).
- Toasts sit one gap above whatever bar shows: the deck bar's measured top (87e9ed9e6), the full page bar, the collapsed host pill, or the safe area under a full sheet or with the bar scrolled away (#4721).
- After a reload the failure screen stays until that load ends, so the WebView's own error page never shows (becf40624).
- Labs and the sync demo are gated by the build (`ARDIA_LAB`, `ARDIA_TEST_BUILD`), not by a debuggable build as in Compose (4f474ff95).
- The Sync page's inbox-problem notice exists only in the Expo app (d9b85412f).
- Licences are generated from the shipped code, not a hand-written list (aa44da003); the iPhone list's content is the gap above.
- The sync demo keeps its tabs in memory (the owner's decision, "Decided by the owner"); Reset › Connect Again acknowledging the reset first and Bookmarks in iPhone Spaces (253515009) are the owner's choices, in "Waiting on the owner".
- The tray's rows end at the last whole row and don't scroll at normal text sizes, so no partial row is drawn for a fade mask (992441306, 7287c72fd); both apps clip with a fade instead.
- Decided, not a gap: a cold start opens on the start page, never on the last page, and never raises the tray or the keyboard by itself (#7179); the user taps `+` to search. The Auto-Open Keyboard setting is gone from both phones. Before #7179, with Auto-Open Keyboard on it raised the launch tray there, with the start page's logo and bar faded out behind it. Compose and SwiftUI both start on `Surface.Search`/`.search` and raise the tray when the start page appears (`SearchHomeView.kt` `openTrayIfWanted`, `SearchHomeView.swift`'s `.task`); neither brings back the page after a kill or a long absence. On Android the launch tray is at rest from the app's first frame and the keyboard lifts it when it comes, with the start page's bar drawn under it (0716fff91): it used to wait up to 450 ms for the keyboard, unseen, while its backdrop caught taps and closed it onto the last page (the F4's "dropped" taps at 674 to 971 ms and its launches that landed on the page, 16 Nov 2026). Back then closes the tray onto the selected tab's page, as Compose's `cancelSearch` (M3 sync12 item 6, checked 2026-11-15).
- Matches Compose, not a gap: with the on-screen keyboard up, the first Back only drops the keyboard and the tray stays, with the start page's logo hidden behind it, because the keyboard takes that Back in both apps (F4 sync12, the owner's call on 2026-11-15).

## Build and run

Build the checked-in Android project with Gradle. Expo 58's `expo prebuild` recreates `android/` by default,
dropping `BrowserActivity` and the network security configuration. Even `--no-clean` expects a `MainActivity`.
The phone's Node tests check the application manifest and its trust anchors directly.

```
scripts/agent/locked pod -- pnpm install             once, from the repo root
apps/phone/scripts/gradle-locked :app:assembleRelease   JS bundled in, app/build/outputs/apk/release/app-release.apk
apps/phone/scripts/gradle-locked :app:assembleDebug     loads JS from Metro
pnpm -C apps/phone dev                               Metro on :8091 (the Mac's Metro keeps :8081); adb reverse tcp:8091 tcp:8091
pnpm -C apps/phone typecheck
node --test apps/browser/src/conventions.test.mjs     the repository's rules, the phone's native files included
```

Every phone change runs the conventions check with its own checks, not only browser changes: it holds native files
under `packages/phone/ios` to 600 lines and one type per file, and finds comments in injected scripts. #4751 grew
`PageMedia.swift` to 906 lines before a reviewer ran it.

Needs JDK 17 and the Android SDK (`local.properties` or `ANDROID_HOME`). The first build compiles React Native's and
Expo's Gradle plugins and the C++ of every native module, about 15 minutes on a busy Mac; JS-only changes rebuild the
release APK in about 2.

### Android Baseline Profile

`apps/phone/android/app/src/main/baseline-prof.txt` holds the startup ART Baseline Profile that AGP compiles into
`assets/dexopt/baseline.prof` for release builds (mapped through R8 automatically). Re-run the generator after React
Native, Expo, or Reanimated upgrades, or after large changes to Android startup paths (such as `BrowserActivity`,
`MainApplication`, `ContentBlocker`, or Expo native modules), so renamed methods do not go stale:

```
apps/phone/scripts/build-apk prof-capture --no-r8
apps/phone/scripts/generate-baseline-profile.py --apk /tmp/ardia-phone/prof-capture.apk
```

An unobfuscated (`--no-r8`) build is required for capture so `cmd package dump-profiles` emits original class and
method signatures. Pass `--input <dump.txt>` to filter a saved dump offline, or `--self-test` to verify the parser.

### Building Android on corex

Android APKs for phone runs are built on corex, not on the Mac, and so are the Kotlin unit tests. The Mac's disk
and load are for the iPhone builds, and the phones are on corex.

**Never start Gradle on the Mac, not even for the unit tests.** One unit-test compile there regenerates several
gigabytes of `~/.gradle/caches/9.4.1/transforms` and leaves a daemon holding memory. On 2026-11-16 the Mac fell to
3.7 GB free, the level at which every session crashed on 2026-11-14. The one exception is the upgrade pair signed with
the Compose app's key (`build-apk --compose-key`), built rarely and with `ARDIA_GRADLE_EPHEMERAL=1`, so Gradle runs
with `--no-daemon`.

```
apps/phone/scripts/corex-build <name> <commit> [build-apk options]   an APK, in corex's bots container
apps/phone/scripts/corex-test <commit> [--patch FILE] [--tests filters]   the Kotlin unit tests, the same way
```

- **`corex-test`** runs `:ardia-phone-native:testDebugUnitTest` in the same build-only clone, at a pushed commit.
  - `--patch` applies a diff from the main checkout (`git diff HEAD -- <your files>`) for that run only; the clone is
    reset when it ends.
  - It prints each test class's count and every failure.
  - It and `corex-build` hold the clone's lock, so a build and a test never share it, and both wait for another
    Gradle run.

- **Where it runs.** In the `bots` container (14 GB); it refuses `dev`, which holds the owner's T3. It waits while
  another Gradle build runs there or less than 8 GB is free, and never moves to `dev`. One Android build at a time:
  the Gradle lock, as on the Mac.
- **What it builds.** A pushed commit on `main`, or on the branch `ARDIA_BUILD_BRANCH` names. `~/Developer/ardia-android-build/src` is a
  build-only clone: every build fetches, detaches it at the commit, resets and cleans it (only the build outputs Git
  ignores stay).
  - **Never edit, commit or push there.** All work happens in the main checkout; the folder's README says so.
  - The scripts come from the branch head (`tools/`), so an older commit builds with today's `build-apk`.
- **The same `build-apk`.** It runs with `ARDIA_BUILD_ROOT` at the clone, so the stamp, the dirty check and
  `check-names.py` are unchanged. Gradle runs without a daemon and Kotlin in-process, so nothing stays resident on
  the shared machine.
  - The signer is the committed `packages/phone/android/debug.keystore`, the same as on the Mac, so a corex APK
    installs over a Mac one.
  - `--compose-key` (the upgrade pair, signed with the Compose app's key) is built on the Mac only.
- **Output.** `~/Developer/ardia-phone-apks/<name>.apk`, with `<name>.txt` (the stamp, plus a `built on:` line
  with the install and build times) and `<name>-r8/`. The newest 8 builds are kept.
  - Phone runs on corex read them there: no `scp` from the Mac for Android.
  - The Compose app's release build, the reference in every run, is `reference/ardia-compose-release.{apk,txt}`
    (signer `eeb05c92…`); pruning never touches `reference/`.
- **The tools it adds, beside the clone, not in the shared SDK:** `pnpm-<version>/` (the version `packageManager`
  pins, first on the path, since `bundle-export` runs pnpm too) and `sdk-view/`. `sdk-view/` is cmdline-tools 23.0,
  pinned by checksum, which `check-names.py` needs for `apkanalyzer`; it must sit in an SDK layout, so the view links
  the shared SDK's other parts. Bundle exports go to `tmp/` there, so their offline install finds pnpm's store on the
  same filesystem.
- **Starting it.** From the Mac, or from a corex thread through `ssh corex`:

  ```
  ssh corex bash -s <<'EOF'
  docker exec -i bots bash -lc 'b=$HOME/Developer/ardia-android-build; mkdir -p "$b" || exit; ( flock -w "${ARDIA_BUILD_WAIT:-1800}" 9 || { echo "the build clone stayed busy" >&2; exit 75; }; { [ -d "$b/src/.git" ] || git clone -q --no-checkout https://github.com/ardia-browser/ardia.git "$b/src"; } && git -C "$b/src" fetch -q origin main ) 9> "$b/clone.lock" || exit; r=$(mktemp "$b/corex-build.XXXXXX.run") || exit; git -C "$b/src" show origin/main:apps/phone/scripts/corex-build > "$r" && bash "$r" "$1" "$2"; s=$?; rm -f "$r"; exit $s' corex-build <name> <commit>
  EOF
  ```

- **When corex can't build.** corex-build waits while the bots container has under 8 GB free, and other projects' builds and dev servers count against it; on 2026-11-30 that held Ardia's Android builds for over an hour. The Android lab APK workflow builds the same lab APK (Ardia Dev, `com.ardia.browser.android.dev`, lab on, the committed debug key) on CI: `gh workflow run android-lab-apk.yml --ref <branch> -f commit=<sha>`, then `gh run download <run-id> -n lab-<sha9>`. The artifact carries the bundle's source map (`lab-<sha9>-r8/index.android.bundle.map`), which names a Hermes profile's frames: `apps/phone/scripts/hermes-profile <profile.cpuprofile> <map> [--from ms --to ms] [--mode incl|self|under REGEX|timeline]` (profiles come from the lab `com.ardia.phone.JS_PROFILE` broadcast or the `ArdiaProfileStart` launch extra). The Android Release dry run is no stand-in: it builds the release app (`com.ardia.browser.android`, lab off), which the perf harness and the lab tooling can't drive.
- **Checked against the Mac (2026-11-16, 25c45496a).** The corex build and the Mac's expo58m have the same commit
  stamp, the same signer and the same JS bundle bytes; 2,175 of 2,192 files are identical.
  - **Native libraries:** each differs by the length of the checkout path compiled in (184 bytes); so do the two
    Hermes sync files (21 bytes).
  - **The dex:** differs in R8's map id. `classes.dex` also differs in 18 Compose functions from the Compose app's
    widget and settings sources, where the Mac checks one parameter's stability at runtime. Corex's clean and
    incremental builds are identical in every file, which points to the Mac's incremental history (unproven).
  - **On the F4,** the corex APK installed over the Mac one as an update, kept the app's data and ran.
  - **Build times:** the first full build took about 11 min 20 s, an incremental one 107 s.
- **Toolchain on corex.** JDK 17.0.21, NDK 27.1.12297006, build-tools 37.0.0 and android-37.0 are in the containers'
  `~/Android/Sdk`. The Linux `hermesc` is pinned by hash in `packages/phone/android/build.gradle`. pnpm 12.21.0 comes
  from `packageManager`.

### Android release

Decided by the owner (2026-11-16): Android ships as an APK on GitHub Releases, with no Play listing. Nothing is
published without the owner's OK. iPhone's counterpart is "The Expo app on TestFlight" below.

**Which build goes public first.** Not the Android of today. The APK goes public with the release that follows the Expo
work being finished, iPhone and Android together. On Android that means the redesign switched on, the release checks
passing, and a phone pass on the candidate. Until then the workflow and the candidates are rehearsals.

Parked on 2026-11-17, when the owner rejected the redesign on Android, and taken up again on 2026-11-19 with drawn
menus ("Decided by the owner (2026-11-19)"): a candidate follows a phone pass of that build.

**The workflow.** `.github/workflows/android-release.yml`, dispatch-only. It reaches `main` with the Expo branch's own
pull request (#1556, which also closes #2160), and can't be dispatched before that merge. Then the commands are:

```
gh workflow run android-release.yml -f mode=dry-run [-f commit=<sha>] [-f version=0.2.47-nightly.2]
gh workflow run android-release.yml -f mode=draft -f commit=<sha> -f version=<release version>
gh run watch --exit-status                                     the run's summary has the stamp and every check
```

- **What a run does.** It builds the shrunk arm64 APK on `blacksmith-8vcpu-ubuntu-2404` with `build-apk --store` from the commit's
  export, so the lab is off and `ardia_sync_offered` is false. Then it runs `sign-release-apk.test.sh`, signs the APK
  with the release key through `apps/android/scripts/sign-release-apk`, and runs `check-release-apk`.
  - **dry-run** keeps `Ardia-<version>.apk`, its `.txt` stamp and `.sha256` as a workflow artifact for 14 days.
  - **draft** attaches the same three files to a new draft prerelease `android-v<version>`.
  - Neither publishes, and neither marks a release as latest.
- **The release key.** It lives only in the repository secrets: `ANDROID_RELEASE_KEYSTORE_B64` (PKCS12),
  `ANDROID_RELEASE_KEYSTORE_PASSWORD` and `ANDROID_RELEASE_KEY_ALIAS`. Its certificate's SHA-256 is pinned in the
  workflow: `8A:B5:0E:90:…:41:98:BC`.
  - `sign-release-apk` decodes the keystore into a private folder (umask 077) that a trap removes, and the workflow's
    `always()` step checks it's gone.
  - The password reaches `apksigner` as `env:` for both the store and the key. It's never on a command line, and never
    `file:`: given one file for both, apksigner reads the key's password from the file's second line, and the signer
    fails to load.
  - `apps/android/scripts/sign-release-apk.test.sh` makes a throwaway PKCS12 key and a minimal APK, and runs the
    script. It checks:
    - the signer;
    - that no keystore is left behind;
    - that a wrong password fails;
    - that the password never reaches the output.

    It runs in the workflow before the real signing, and on a Mac without Gradle.
  - It is never on corex. Lab builds keep the repo's debug key.
  - The alias is a secret, so GitHub masks the word "ardia" in that job's logs and summary; the attached stamp file
    isn't masked.
- **Dispatching.** A workflow can only be dispatched once its file is on the default branch, the same as
  `ios-release.yml` for the Expo iPhone app. A run on a commit without the release scripts stops at its first step and
  says so.
- **No gate.** It needs no `gate` job and no `GATED_WORKFLOWS` entry: it has no `pull_request` trigger, so no outside
  author can start it, and dispatching takes write access.

**The checks** (`apps/phone/scripts/check-release-apk`). The run fails if any of these fail:
- the signer equals the pinned fingerprint, and the signature verifies;
- the package is `com.ardia.browser.android`;
- the versionName and versionCode are what `android-version.ts` gives;
- there's no debuggable flag, and the native code is exactly `arm64-v8a`;
- the stamps: the commit, a clean tree, and the JS from the export;
- sync isn't offered, the shell's profiling is off, and the release version is stamped;
- the main window is locked to portrait. Store builds set `screenOrientation` portrait through the manifest placeholder
  `ardiaScreenOrientation`, and lab builds leave it free so landscape work goes on. A full-screen video still turns.
  When landscape ships, the placeholder and `--orientation "free to turn"` change together;
- `check-names.py` passes.

**The version.** One source, no hand edits: the `version` input, or else the Mac app's `MARKETING_VERSION` at that
commit, as `release-ios` takes it.
- `apps/android/scripts/android-version.ts` turns it into the versionName (the release version itself, e.g.
  `0.2.47-nightly.2`) and the versionCode, by `main`'s release-channel formula (14a4f71f7, `.agents/guides/releasing-reference.md` ›
  Every platform): major·10^8 + minor·10^6 + patch·10^3 + the nightly's number, or 999 for a stable. So
  `0.2.47-nightly.2` is 2047002 and `0.2.47` is 2047999. It stops on a major over 20, a minor over 99, a patch over 999,
  or a nightly outside 1–998.
- Every nightly sorts below its stable, each release is above the last, and every release is above the lab builds'
  versionCode 2. A build without a release version is a Dev build: versionName `dev`.
- The candidates before the formula changed (rc1 204702, rc2 204703) are below every release under it, so a release
  updates over them.
- `build-apk --version` passes both to Gradle. `appRelease()` gives the release version, empty for a Dev build. The
  Settings footer should read as `main`'s does: "Ardia 0.2.47 Nightly 2 (2047002)", "Ardia 0.2.47 (2047999)", or
  "Ardia Dev". The JS label shows "Nightly" only for a TestFlight receipt, so this is the screens agent's change.
- The iPhone build of the same release reads "Ardia 0.2.47 Nightly 4 (n)". Its build number counts uploads; Android's
  versionCode comes from the version alone.

**Existing installs.**
- **Outside:** the Compose app was never released, so nobody outside has it installed.
- **The owner's phones:** a Compose build or a lab build there is signed with another key, so the first release key
  build needs that one uninstalled first, losing its local tabs and history.
- **After that:** release builds update over each other, since the key and a rising versionCode are what Android
  checks.

**Why an Android release can't move the Mac's.**
- **The repo's consumers.** Every one that wants the Mac's current release asks for GitHub's "latest": the Sparkle feed
  (`releases/latest/download/appcast.xml`, also behind ardia.dev's nginx), `scripts/lib/releases.sh`'s
  `latest_stable_tag` (used by `publish.sh` and `rollout-everyone.sh`), `release.yml`'s feed checks, the site's
  Releases link and the CLI installer.
- **GitHub never makes a draft or a prerelease "latest".** The repo already shows it: newer `engine-*`,
  `windows-alpha` and `v0.2.47-nightly.*` prereleases and `windows-engine-*` drafts sit above `v0.2.46`, and latest is
  still `v0.2.46`.
- **The Android release is a prerelease from the start.** It stays one when published, so publishing can't make it
  latest either.
- **Consumers that name a tag:** `nightly`, `v<version>`, the engine pins by exact tag. `android-v` matches none of
  their patterns.
- **The dashboard and `scripts/stats/github.mjs`:** they list every release, and take "latest" as the first
  non-prerelease, as they already do past the engine and Windows prereleases. An Android row counts no `.dmg` or
  `.zip`.

**A candidate before the workflow is on main.** The Android agent builds a release-style APK on corex:
`corex-build <name> <commit> --store --version <release version>`, with the lab off and sync not offered. The lead
signs a copy on the owner's Mac with the release key and runs `check-release-apk` on it, then puts it beside the build
as `<name>-release.apk` with its stamp. The key never leaves that Mac. The phone pass runs on that file.
- The first was `rc1-release`: 53e013c78, 0.2.47-nightly.2, 204702, every check passing.
- The second, `rc2-release`, checks an update in place.

**Known in a candidate, not a regression.** Read these before judging a candidate:

| What | Why | Until |
|---|---|---|
| No way into the Library (History, Bookmarks, Downloads) on Android | The old Android design has no entry point. The redesign's page menu has History, Bookmarks and Downloads rows. Seen in rc1-release (F4, 2026-11-16) | Android switches to the redesign |
| Copy Link leaves the page menu open | Compose did the same: its Copy Link tile copies and confirms with a haptic, and only Share dismisses (`PageMenu.kt` at 01a149d87) | deliberate |
| A spoken voice search is untested | The phone lab has no audio path into a phone's microphone (corex has no audio device), so the recognizer is only checked up to its Listening screen and cancel | a person tries it on a phone before a stable release |

**Who presses what.**
1. **The Android agent:** the candidate's build on corex, and the phone pass on the signed file, with the evidence in
   `/tmp/ardia-phone-shots/android-<candidate>/`.
2. **The lead:** signing a candidate with the release key on the owner's Mac.
3. **After #1556 merges, the owner the first time:** the workflow's dry run, then `mode=draft` for the release version.
4. **The owner only:** publishing the draft on GitHub. Keep it a prerelease, and never set it as latest.

**Updates on Android** (#4378). A release build (one with a release version, never Ardia Dev) asks GitHub whether a
newer APK is out (`src/lib/appUpdate.ts`, `src/state/appUpdate/store.ts`). iPhone updates through TestFlight and the
App Store and never checks. Versions are read by `packages/core/src/androidRelease.ts`, the same parser `apps/android/scripts/android-version.ts`
builds the versionName and versionCode with, so the app takes exactly the versions a release can carry (no leading
zeros, nightly 1 to 998) and orders them by versionCode.
- **When.** 8 s after launch once the app is idle, and when it comes back to the front, only while it is in the front.
  `app_update_next_check_at` holds the next automatic check: 6 hours after an answer, 10 minutes after an unfinished
  walk (below), GitHub's own `Retry-After` or `x-ratelimit-reset` after a rate limit (kept between 1 minute and a day),
  30 minutes after an error or malformed answer without one, and nothing after no answer (offline or past the 10 s deadline), so the next launch tries again. A next check more
  than a day out means the clock moved, and it checks. Settings › About › Check for updates checks at once and shows
  Checking for updates…, Ardia is up to date, Ardia <version> is available, or Couldn’t check for updates.
- **What it reads.** Unauthenticated: `git/matching-refs/tags/android-v` for the tags, then
  `releases/tags/android-v<version>` for at most 3 tags a check, newest first, newer than the installed build on its
  channel. A stable sees stables; a nightly sees nightlies and stables (1.0.3-nightly.2 < 1.0.3 < 1.0.4-nightly.1).
  Listing the releases isn't used: the engine and Mac releases fill the first 100 in about 18 days. A draft answers 404
  without a token; a tag that 404s, or whose release has no offerable APK, is remembered as unpublished for 6 hours
  (`app_update_unpublished`), and a check that ran out of lookups before reaching an older published release is
  unfinished, not up to date, so the next one walks past the remembered tags. A release counts only when `draft` is
  false, `published_at` is a real UTC time, and an asset in state `uploaded` named `Ardia-<version>.apk` has exactly the
  URL `https://github.com/ardia-browser/ardia/releases/download/android-v<v>/Ardia-<v>.apk`. Rate limits, errors and
  malformed answers read as couldn’t check (boundary row `phone-update:findUpdate`).
- **Where it shows.** No toasts. The Settings › About row is the update's one home, one line with one action:
  Ardia <version> is available (Download), Downloading Ardia <version>… (with the DownloadManager's percentage, read
  every second while the row is on screen), Checking Ardia <version>…, Ardia <version> is ready to install (Install,
  then Confirm in Android’s installer.), Allow Ardia to install apps (Open settings), and one short line with Try
  again for a download that didn't finish, didn't match the release, couldn't be checked or prepared, or an install
  that failed; Couldn’t start the download offers Copy link to the release page. A found update puts a quiet accent dot
  (7 pt, `scheme.primary` in Material, the space's accent ink otherwise, since its plain accent is the start page's own tint; no text), placed on the button face just off the gear's top-right corner, on the Settings gear wherever it shows:
  the start page in each design, the deck bar, the Material deck's ··· and its Settings item, and the Duo sidebar's
  ··· and Settings item; inside Settings on General and on About Ardia. Screen readers hear "update available" after
  the label. The dot shows while an update is found (available, downloading, ready) and clears once About is opened
  for that version: `app_update_seen_version` keeps it, so the same version never brings it back, and a newer one
  does. A check from About itself marks its result seen at once. The versions whose dot was counted are a set of the
  last 20 (`app_update_offered_versions`), so `app_update_offers_shown` counts each version once.
- **The one notification.** Only "Ardia <version> is ready to install", only for a download you started with Download,
  posted when it is checked, whether Ardia is in front or not, so the same thing happens every time. Its tap opens
  Settings › About and starts the install. Nothing is posted for "available": nightlies come out often and that would
  be noise.
- **The download and the install.** Ardia declares `REQUEST_INSTALL_PACKAGES` (browsers may; Chrome and Firefox do)
  and installs its own update, because on Android 10 to 13 the Downloads app hands an APK's install to the app that
  started the download. Download goes to `AppUpdateHandoff.kt`, which checks the address again and enqueues it with
  the system DownloadManager: the exact URL, `application/vnd.android.package-archive`, a progress notification only
  (`VISIBILITY_VISIBLE`, so the system posts nothing on completion that would open the file unchecked) and Ardia's own
  app folder (`setDestinationInExternalFilesDir`, so Files doesn't list it). `app_update_download` keeps the
  DownloadManager id with the offer, so a restart inside the 6-hour throttle still shows Downloading, Install or
  failed from it. When the download finishes (`ACTION_DOWNLOAD_COMPLETE` for that id), Ardia fetches the release's
  `Ardia-<v>.apk.sha256` asset (a release without one is never offered) and reads it only in `sha256sum`'s own form for
  that file name. GitHub's API also gives each asset's `digest` (`sha256:<hex>`) in the release answer the check
  already fetched; the file must agree with it, and when the file's host can't be reached in 10 s the digest stands in
  (on the Simlock emulator every connection to `release-assets.githubusercontent.com` took 12.5 s and the app's fetch
  never got through, while the DownloadManager's did). With neither, it waits 30 s and asks to try again. Then it
  copies the download into its cache while hashing it (a failed copy leaves nothing behind and keeps the download, so
  Try again prepares it again), turns the row to Install and posts its notification (channel `app_updates`;
  `POST_NOTIFICATIONS` is asked for when a download starts) whose tap opens Ardia, which starts the install (a
  notification can't start it directly on Android 12 and later). With notifications or that channel off (importance
  none), the row and the dot carry it. The install goes through the platform PackageInstaller session (`AppUpdateInstaller.kt`): the checked copy is
  streamed into a full-install session for Ardia's own package while hashed again, the session is abandoned if the
  hash differs, and it is committed with an explicit PendingIntent to Ardia's own receiver (mutable, because Android
  12 and later write the status into it). On `STATUS_PENDING_USER_ACTION` Ardia starts the confirmation screen the
  system hands back; cancelled, failed and finished installs come back to the row and telemetry. Each session is
  recorded against its download before commit and older ones are abandoned; the receiver drops any callback for a
  session Ardia doesn't track, and a result applies only to the session and download that are current. The ready
  notification carries a random token rather than a file name, and Ardia acts on it once, for the stored checked
  download. `app_update_installs_completed` counts only when the new version matches a session Ardia committed. No other app gets
  the file or a grant to it. A download that finished while Ardia was gone is checked when Ardia comes back, with its
  notification posted then, and every check or install result is dropped if a newer download replaced the one it was for. A mismatch, a missing or unreadable checksum deletes the download and the row says so. Without the
  install permission the row says Allow Ardia to install apps and Ardia opens Install unknown apps for itself; coming straight back with it
  allowed continues, and any other return leaves Install in the row for a tap. The row asks the DownloadManager where
  the download is each time it shows and when Ardia comes back to the front, so a failed or removed download turns
  back into Download. A kept download is deleted once the installed version reaches it, and when a newer download
  replaces it. Where the DownloadManager is missing or disabled, the address opens in another browser, with Ardia's
  own activities left out of the chooser; where nothing else can, the row copies the release page's link (Copy
  link). An APK you downloaded in Ardia installs through the same session (Open in its toast), without a checksum,
  since it isn't Ardia's release.
- A Play build would drop this for Play's In-App Updates.

### The old Android app, cleaned out

The owner's order (2026-11-16): clean the Compose app out of this branch now, keeping only what the Expo app builds from
and what comparisons need. `main` keeps it until this branch merges. The iPhone agent does the same for `apps/ios`.

**What the Expo app built from `apps/android`** (443 tracked files; 163 compiled by the Expo build). Each was compiled
in place through source sets with file lists, in `packages/phone/android/build.gradle`,
`apps/phone/android/app/build.gradle` and `apps/phone/android/ardia-design/build.gradle`. The clean-up's commits:
- a83ddfb2b pins;
- 0f7aadf43 moves (223 renames);
- 683d4fecb and 6c4cb6e19 paths;
- be0ba4048 deletion (221 files, 31,047 lines);
- the follow-through after them.

Reverting them restores `apps/android`.

| In `apps/android` | What used it | Decision | Now |
|---|---|---|---|
| `browser/src/main/kotlin`, all but `Omnibox.kt` and `PageSurface.kt` | `@ardia/phone-native`: the page engine (WebView pages, downloads, page requests, captures) | keep | `packages/phone/android/src/main/java/com/ardia/{browser,browsing}` |
| `browser/src/main/assets` (night shade, page look, readable content) | the page engine | keep | `packages/phone/android/src/main/assets/ardia-browser` |
| `browser/src/main/res` (strings, capture paths) | the page engine; the phone manifest's capture provider | keep | `packages/phone/android/src/main/res/values/page_engine_strings.xml`, `res/xml` |
| `Omnibox.kt`, `PageSurface.kt`, `browser`'s manifest | the Compose app only; the manifest's provider is already in the phone manifest | delete | |
| `blocking/src/main` (Kotlin and `resources`: filter list catalog, consent script, public suffix list) | `@ardia/phone-native`: content blocking | keep | `packages/phone/android/src/main/java/com/ardia/blocking`, `src/main/resources` |
| `shared/src/main/kotlin` and `cpp/ardia_hermes.cpp` | `@ardia/phone-native`: the script runtime that runs the sync bundle (`-DARDIA_SCRIPT_SHIM`) | keep | `packages/phone/android/src/main/java/com/ardia/shared`, `src/main/cpp` |
| `shared/src/main/cpp/CMakeLists.txt` | nothing: the phone's own `CMakeLists.txt` builds the shim | delete | |
| `sync/src/main` and `sync/src/test` | `@ardia/phone-native`: the sync engine and its unit tests, compiled into `CompileSyncBundle`'s module | keep | `packages/phone/android/src/{main,test}/java/com/ardia/sync` |
| `appmodel`: `SystemLink.kt`, `SystemActions.kt`, `LaunchArguments.kt` | `@ardia/phone-native`: system links, launch arguments | keep | `packages/phone/android/src/main/java/com/ardia/appmodel` |
| `settings`: `SyncCodeReading.kt`, `SyncCodeCamera.kt` | the sync code scanner | keep | `packages/phone/android/src/main/java/com/ardia/settings` |
| `search`: `SpeechRecorder.kt`, `DictationTypes.kt`, `ClipboardOffer.kt`, `CompletingFieldState.kt` and `CompletingFieldStateTest.kt` | voice search, the paste offer, the completing field | keep | `packages/phone/android/src/{main,test}/java/com/ardia/search` |
| `store`: `InlineCompletionEditor.kt` | the completing field | keep | `packages/phone/android/src/main/java/com/ardia/store` |
| `design`: `FaviconPixels.kt` | favicons | keep | `packages/phone/android/src/main/java/com/ardia/design` |
| `design`: the 20 files `ardia-design` listed (`ProfileLook`, `Colors`, `MeshGradient`, `FrostedStyle`, `Motion`…) and its `res` | the `:ardia-design` module: the look, the settings tokens | keep | `apps/phone/android/ardia-design/src/main/{java/com/ardia/design,res}` |
| `app`: `ArdiaWidgets`, `WidgetColors`, `SearchTileService`, `ShortcutActivity`, `SystemSnapshot(s)`, `ShareSheetModel`, `ShareSheetView`, and `res-system` | the Expo app: the widgets, the tile, the shortcuts, the share sheet | keep | `apps/phone/android/app/src/main/{java/com/ardia/browser/android,res-system}` |
| unit tests of kept code: `browser` (13), `blocking` (12, with 5 sample lists), `browsing`'s `PickedFileRuleTest` | nothing ran them in the Expo build | keep, now run by `corex-test` | `packages/phone/android/src/test/{java,resources}` |
| `app`'s `ShareSheetTest`, `SystemSnapshotTest`, `WidgetColorsTest`; `design`'s `ColorsTest`, `DrawingTest`, `ProfileLookTest` | nothing ran them | keep, now run by `corex-test` | the app's and `ardia-design`'s `src/test` |
| device tests of kept code: `browser` (12, with its test activity), `blocking` (1), `shared` (2), `sync` (6, with its documents provider) | `android.yml`'s emulator job | keep, not run anywhere yet | `packages/phone/android/src/androidTest` |
| `scripts/swift-crosscheck.sh` and `scripts/crosscheck` | the Kotlin and Swift sync vaults read each other's writes (`SwiftCrossCheckTest`) | replaced by committed test vectors: both sides seal the same fixed inputs to the same bytes and open each other's sets, with no Swift and Gradle on one machine | `packages/sync/tests/fixtures/sync-vectors`, `SyncVectorsTests.swift`, `SyncVectorsTest.kt` |
| everything else: the Compose screens, app shell and model (`app`, `appmodel`, `browsing`, `search`, `settings`, `store`, `tabs`, the rest of `design`), their tests, the Gradle project, wrapper and catalog, `gradle-locked` | the Compose app only | delete | |

**What else named `apps/android`:**
- `bundle-guard.ts`'s native paths: the old app folder goes; its files are now under `apps/phone/android`.
- `LegacyNamesTest`: it read four constants from the Compose sources. It now reads them frozen in
  `packages/phone/android/src/test/resources/com/ardia/phone/compose-store-names-01a149d87.tsv`, copied verbatim from the
  release reference's commit, where `HEAD` still had the same four.
- `android.yml`: it built and tested the Compose app. It now runs the Expo Android app's unit tests on pull requests
  that touch the phone's Android side or sync, behind the same `gate` job, so its `GATED_WORKFLOWS` entry stays.
- `docs/android.md`: it documented the Compose app and goes. This file is the Android documentation.
- `check-upgrade.py`, the upgrade gate and the legacy reader: they read only APKs and the phone's own sources.
- `.github/vouch/vouch.cjs`: unchanged.
- The site, dashboard, CLI and the Mac app name nothing in `apps/android`.

**The pinned references.** Both are kept outside the repo, on this Mac in `~/Developer/ardia-phone-references/`
(linked from the old `/tmp` paths) and on corex in `~/Developer/ardia-phone-apks/reference/`.

| File | Built from | How | sha256 |
|---|---|---|---|
| `ardia-compose-release.apk` | `01a149d87` | `:app:assembleRelease`: R8, resources shrunk, not debuggable, signed with this Mac's `~/.android/debug.keystore` (`eeb05c92…`) | `7fb9decc…de190` |
| `ardia-compose-upgrade17.apk` | `1e343bb81` | `:app:assembleDebug`: debuggable, the upgrade pair's Compose half, the same key | `4e7e4010…3f148` |

To rebuild either once `apps/android` is gone, run on corex, in the bots container:

```
ssh corex docker exec -i bots bash -lc "'bash -s -- release'" < apps/phone/scripts/rebuild-compose-reference
ssh corex docker exec -i bots bash -lc "'bash -s -- upgrade17'" < apps/phone/scripts/rebuild-compose-reference
```

The script does the following:
- exports the commit's `apps/android`, the sync bundle it compiled and the sync fixtures with `git archive` into
  `~/Developer/compose-rebuild/<name>`;
- runs the Compose app's own wrapper there without a daemon, under the Android Gradle lock;
- writes `<file>-rebuilt.apk` and `.txt` beside the pinned one;
- reports whether the package, versions, ABIs, manifest components and dex classes match.

Proven on 2026-11-16, with `apps/android` still present:
- **`release`** rebuilt in 582 s. Same package, versions, debuggable flag and ABIs, the same manifest components, and
  the same 6,158 dex classes as the pinned APK. It isn't byte-identical: 16,751,618 bytes against 16,847,017, another
  signer, and R8's own output.
- **`upgrade17`** rebuilt in 295 s. The same in each of those, with all 30,279 dex classes; 66,016,201 bytes against
  69,356,915.

A rebuild carries corex's debug key. For an install over the pinned one, re-sign it on this Mac:

```
apksigner sign --ks ~/.android/debug.keystore --ks-pass pass:android <apk>
```

**The upgrade tests' Compose store.** Two sources:
- `PhoneLegacyTest` writes its own Compose-shaped store from the schema it pins (`COMPOSE_SCHEMA`), so it needs no
  app.
- A store written by the Compose app itself, captured with `run-as` from `ardia-compose-upgrade17.apk` (debuggable)
  on a phone, is to be kept as a fixture beside `PhoneLegacyTest`. That's the clean-up's F4 step. Until it lands, the
  import is proven against the schema the test pins and against `check-upgrade.py` on the two APKs.

### The old iPhone app, cleaned out

The owner's order (2026-11-16), as for Android above: clean the SwiftUI app out of this branch, keeping only what the
Expo app builds from and what comparisons need. `main` keeps it until this branch merges.

**What the Expo app and the rest of the repo used from `apps/ios`** (250 tracked files, about 56,800 lines).

| In `apps/ios` | What used it | Decision | Now |
|---|---|---|---|
| `Packages/ArdiaKit` (ArdiaShared, ArdiaSync, ArdiaBrowser, ArdiaDesign) and its tests | the `ArdiaPhoneNative` pod (ArdiaBrowser, ArdiaDesign, through the Podfile's `link_ardia_kit`); the widgets and the share extension (ArdiaDesign); the PhoneMotion and PhoneSync test packages; Android's sync bundle (`ArdiaShared/Scripts/ardia-sync.js`); `ios.yml` | keep | `packages/phone/ios/ArdiaKit` |
| `Share`, `Action`, `Widgets` | the Expo project's three extension targets, compiled in place as synchronized folders | keep | `apps/phone/ios/{Share,Action,Widgets}` |
| `Config`: `Share`, `Open` and `Widgets` Info.plists and entitlements, `Ardia.entitlements`, `Ardia-DefaultBrowser.entitlements` | the Expo project's build settings; `defaultBrowserSwitch.test.ts` | keep | `apps/phone/ios/Config` |
| `Config/ExportOptions-TestFlight.plist` | `release-ios` | keep | `apps/phone/ios/Config` |
| `Config/TestFlight-WhatToTest.txt` | `ios-release.yml`'s public link step | keep | `apps/iphone/Config` |
| `Config/Ardia-Info.plist` | the SwiftUI app only (the Expo app has `apps/phone/ios/Ardia/Info.plist`) | delete | |
| `App/AppIcon.icon`, `App/Assets.xcassets` | the Expo app's icon and asset catalog | keep | `apps/phone/ios/App` |
| The rest of `App` (screens, app model, intents, its PrivacyInfo) | the SwiftUI app only; the Expo app has its own intents and `PrivacyInfo.xcprivacy` | delete | |
| `Ardia.xcodeproj`, `project.yml` | the SwiftUI app only | delete | |
| `scripts/asc.mjs` | `ios-release.yml` (status, next build, wait, public link, testers, certificates), `release-ios` | keep | `apps/iphone/scripts/asc.mjs` |
| `scripts/bundle-shared.mjs` | the `packages/core` and `packages/sync` test scripts; `ios.yml` | keep | `apps/phone/scripts/bundle-shared.mjs` |
| `scripts/update-filter-catalog.mjs` | refreshes ArdiaBrowser's `FilterListCatalog.json`, which the iPhone ships | keep | `apps/phone/scripts/update-filter-catalog.mjs` |

**Outside `apps/ios`:**
- `scripts/release-ios.sh`: the SwiftUI app's TestFlight build, reached only through `ios-release.yml`'s `swiftui`
  path. It goes, and so do that path and the workflow's `app` input. The Expo app is the only iPhone app; build
  0.2.47 (9) stays on TestFlight as it is.
- `ios.yml`: its `app` job built the SwiftUI project and goes. Its `packages` job stays and also runs PhoneMotion and
  PhoneSync, so its `GATED_WORKFLOWS` entry in `.github/vouch/vouch.cjs` stays.
- `docs/ios.md`: it documented the SwiftUI app and goes. What is still true (the code shared with the Mac, the
  TestFlight secrets and the version scheme) is in this file.
- `.gitignore`, the Podfile, the Expo project, `build-sim-app`, `release-ios`, `packages/phone/android/build.gradle`
  (the sync bundle) and the PhoneMotion and PhoneSync manifests follow the moves.
- `ios-update-launch-check` and the upgrade proof take the SwiftUI app as a built `.app`, the pinned reference below.
  `PhoneSyncTests` writes its own SwiftUI-shaped store with ArdiaKit's schema, so it needs no app.
- The site, dashboard, CLI, extras, infra and the Mac app name nothing in `apps/ios`.

**The pinned reference.** `~/Developer/ardia-phone-references/swiftui-main.app` (linked from
`/tmp/ardia-phone/swiftui-main.app`), with `swiftui-main.txt`, is main's SwiftUI app built from
`e945077b66efc7595382510e4a3c78c8e541957f` (PR #2010's search morph): Release, for the simulator, ad hoc signed with
simulated entitlements. It is the one SwiftUI build the launch check, the upgrade proof and the speed comparisons
install. Install the folder, not the `/tmp` link: the Simlock upload refuses links. The previous pin, from
`a6ab643116b53c7a7079521adbb9374537eaec0f`, stays beside it as `swiftui-main-a6ab64311.app` until the audit rows for
search and the bar are re-checked against the new one. To rebuild it once
`apps/ios` is gone here:

```
apps/phone/scripts/rebuild-swiftui-reference [<commit>] [<out dir>]
```

The script does the following:
- exports the commit's `apps/ios` and `packages/sync` with `git archive` into a scratch folder;
- builds the SwiftUI project there under the xcodebuild lock, ad hoc signed as above;
- writes `swiftui-main-rebuilt.app` and its `.txt` beside the pinned one, and checks it carries its entitlements.

A comparison against main's newer SwiftUI app takes main's commit: `apps/phone/scripts/rebuild-swiftui-reference
origin/main`.

**The clean-up's commits**, reverted together to bring `apps/ios` back: d895a9e02 (this inventory and the pin),
73429dc8c (133 moves, no content), 58d5c392d (paths), 0ab20bbb3 (workflows and docs), aa1329b2e (119 files and
16,581 lines deleted: the rest of `apps/ios`, `scripts/release-ios.sh`, `docs/ios.md`) and 030844cdb (the
conventions check now covers ArdiaKit).

**Proved after it** (2026-11-16, at 030844cdb):
- `swift test` passes in ArdiaKit (219 tests), PhoneMotion (22) and PhoneSync (24) from their new homes.
- `release-ios 10 --version 0.2.47 --unsigned` passes every check, at 57.3 MB installed, as before the clean-up.
- `build-sim-app` builds the simulator app with its JavaScript from a clean export of the commit.
- `ios-update-launch-check` passes on a lease with the pinned SwiftUI build, and the Expo app imports the store that
  build wrote (receipt written, marker `imported`).
- `rebuild-swiftui-reference a6ab64311` rebuilds the pinned app: 1.0 (1), the same three extensions, entitlements
  present.
- The phone's typecheck and suites, `packages/core` and `packages/sync` pass, and so do the Mac app's typecheck and
  tests, except one dated test (`watch.test.mjs`, its fixed clock's 14-day watch ended on 15 Nov).
- Not proved: a native build from a fresh clone (`pnpm install` and `pod install` from nothing), for disk.

### The lab switch

The page lab (`com.ardia.phone.PAGE_LAB`) and sync's demo mode (`com.ardia.phone.SYNC_DEMO`) exist only in lab
builds. `gradle-locked` makes them: it passes `-PardiaLab=true`, which `@ardia/phone-native` turns into
`BuildConfig.ARDIA_LAB` (checked before either launch extra is read), and sets `EXPO_PUBLIC_ARDIA_LAB=true`, which
`index.js` reads at bundle time, so a build without it has no lab JavaScript at all and never makes the demo
controller. Even in a lab build the demo is refused while real sync is set up. The app's Gradle file fails the build
when the property and the variable disagree, and Metro's cache is keyed on the variable.

A store build leaves both off:

```
ARDIA_LAB=0 apps/phone/scripts/gradle-locked :app:bundleRelease
```

To see the lab with Metro, start it with `EXPO_PUBLIC_ARDIA_LAB=true pnpm -C apps/phone dev` and run a debug
build from `gradle-locked`.

### Launch arguments on Android

The iPhone's launch arguments are intent extras on Android, with the same names. Lab and debug builds read them
(`LaunchExtras.allowedInThisBuild`); a store build ignores them.

```
adb shell am start -S -n com.ardia.browser.android.dev/com.ardia.browser.android.MainActivity --ez ArdiaDemo true --es BrowseQuery otters
```

`ArdiaDemo` runs on demo data (two Macs, two profiles) and never touches real data. The rest drive captures without
touch:
- `BrowseOpen <url>`, `BrowseQuery <text>`, `BrowseSurface browsing`, `BrowseTab <n>`, `BrowseToolbar`, `BrowseReader`,
  `BrowseIncognito`, `BrowseDelay <s>`;
- `BrowseDeck`, `BrowseDeckOpen <n>`, `BrowsePlus`, `BrowseOverlay <text>`, `BrowseSteps <n,n>` with
  `BrowseStepGap <s>`;
- `ArdiaDeck <script>`, `ArdiaOnboarding`, `ArdiaOpenSheet <sheet>`, `ArdiaOpenSettings`, `ArdiaRestingStart`,
  `ArdiaColor <name>`, `ArdiaToast <name>` (`copied`, `cleared`, `received`, `receivedSeveral`, `sent`, `pinned`), `ArdiaTrustedSites`;
- `ArdiaWithoutPrivatePages` (Android only) makes the page engine act as on a WebView without multi-profile support,
  so Incognito is refused with its "Update Android System WebView for Incognito" toast;
- motion captures, demo only: `BrowsePagerFreeze <fraction>`, `BrowsePagerScript`, `BrowseLoadFreeze <progress>`, `BrowseJsStall <ms>`;
- the lab's own flags, such as `ArdiaOneContainerScroll`, `ArdiaOpeningCard`, `ArdiaFlatGlass` (Android's glass as plain frost, without the Liquid Glass lens and rim, for comparing the two) and `ArdiaRedesign` (Android draws the redesigned design, for checking the page under the bar before it becomes Android's default).

Flags take `--ez` (or any string but false, no and 0); everything else can be `--es`. The list is `LaunchArguments.kt`
(`packages/phone/android/src/main/java/com/ardia/appmodel`).

### Size on Android

What an arm64 phone downloads and installs. "Download" is every entry an arm64 phone gets, each deflated on its own
(zlib level 9), which is close to what the Play Store sends; a directly downloaded APK costs its file size. Store
builds (R8 on, lab off) against the Compose app's non-debuggable release (`ardia-compose-release.apk`, R8 and
resource shrinking).

| Build | File | Download | Installed |
| --- | --- | --- | --- |
| Expo 58 / React Native 0.88, arm64-v8a (7dd666526, without `@expo/ui`) | 41.0 MB | 15.6 MB | 41.0 MB |
| The same with `@expo/ui` 58.0.28 linked | 45.8 MB | 17.6 MB | 45.8 MB |
| Expo 54 / React Native 0.81, arm64-v8a (266764af8) | 38.9 MB | about 14 MB | 38.9 MB |
| Expo 54 with arm64-v8a and x86_64 (the release build until 8af216ccb) | 57.7 MB | | 57.7 MB |
| Compose release, arm64-v8a only (its x86_64 libraries taken out) | about 12.0 MB | 5.7 MB | about 12 MB |

An earlier version of this table gave the Expo 54 download as about 10.2 MB and both ABIs as about 14.5 MB: those
were wrong, since its own parts (6.1 + 5.7 + 1.7 MB deflated, plus resources) already come to about 14. The Expo
app bundle (`build-apk --bundle`, 25.4 MB with debug symbols) hands an arm64 phone the same native code and dex,
so its download is about the arm64 APK's.

By part, arm64-v8a only, file (deflated):

| Part | Expo 58 | Expo 54 | Compose |
| --- | --- | --- | --- |
| Native libraries | 22.7 MB (7.8) | 18.1 MB (6.1) | 4.7 MB (1.8) |
| Dex after R8 | 11.5 MB (4.8) | 14.7 MB (5.7) | 5.5 MB (2.8) |
| JS bundle (Hermes bytecode) | 4.5 MB (1.8) | 3.9 MB (1.7) | none |
| Resources and assets | 2.3 MB (0.9) | about 1.5 MB | about 1.3 MB |

The Expo build stores the native libraries, the dex and the bundle uncompressed, so Android maps them straight from
the APK: what the file costs is what the phone keeps.

Where Expo 58's 22.7 MB of native code goes: React Native 7.1 MB, Hermes V1 2.7 (`libhermesvm.so`, which the sync
runtime shares), expo-sqlite 1.7 (the app's database), Reanimated 1.7, Expo's modules core 1.6, worklets 1.3, the C++
runtime 1.3, the generated app modules 1.0, SVG 0.8 (the logo and the sync pictures), zstd 0.7 (`expo/fetch`'s
decompression, new in 58), Fresco's image transcoder 0.6, then JSI, Gesture Handler's codegen, Expo's modules v2 and
the rest. The page engine is the system WebView, so it costs nothing here; sync is Kotlin and sits in the dex.
From 54 to 58 the native code grew 4.6 MB (React Native 1.2, Hermes V1 0.6, zstd 0.7, Expo's two module layers 0.6,
Reanimated and worklets 0.7) and the dex shrank 3.2 MB, since AGP 9 runs R8 with its optimize preset.

`@expo/ui` adds no native code: 3.7 MB of dex (1.6 deflated) and 1.2 MB of resources (0.3 deflated), 4.8 MB on the
file and 2.0 MB on the download. Most of it is not Compose, which the app already ships for its widgets and share
sheet, but Material Components for Android (`com.google.android.material`) with the RecyclerView, ViewPager2,
CardView and CoordinatorLayout it pulls in.

Where the Expo 54 dex went, by the classes' original package: kotlin.reflect 1.1 MB (Expo's modules need it),
React Native 1.0, Compose UI, runtime and Glance 1.6 together (the widgets and the share sheet), CameraX 1.0 (only
the sync code scanner), our own code 0.5, Expo's Kotlin layer 0.5, then AndroidX, OkHttp, kotlinx and the rest.

On an arm64 phone the Expo app is between three and four times the Compose release: 41.0 MB against about 12 on
the file, 15.6 against 5.7 on the download, before `@expo/ui`. The difference is React Native itself: its
libraries, Hermes, Reanimated, worklets and Expo's modules come to about 18 MB of native code the Compose app doesn't
have, and the JS bundle adds 4.5 MB.

Nothing big can go without losing something:
- x86_64 runs only on emulators and a few Chromebooks, so release builds leave it out; `--abi arm64-v8a,x86_64`
  builds it for an x86_64 emulator. Nothing 32-bit is built, so a 32-bit-only phone can't install the app.
- There are no fonts, and no image or resource shipped twice (under 2 KB of duplicates).
- expo-sqlite, SVG, Reanimated, worklets and kotlin.reflect are in use.
- CameraX serves only the sync code scanner, which a release build hides; it stays for now.

Packaging (`apps/phone/scripts/build-apk`):

```
build-apk <name> --store --bundle               the Play Store's app bundle, <name>.aab, checked on <name>-universal.apk
build-apk <name> --store                        a direct-download APK, arm64-v8a only, libraries and dex stored
build-apk <name> --store --compress libs,dex    the same with libraries and dex compressed, about 16 MB to download
```

The same arm64-v8a store build packed four ways (8af216ccb): libraries and dex stored 38.9 MB, libraries compressed
26.8 MB, dex compressed 30.0 MB, both compressed 17.9 MB. The universal APK made from the AAB is 30.1 MB, because
bundletool compresses its dex.

`--compress` is not the default yet: the F4 compares cold start (to the first frame and, by logcat's "Fully drawn"
line, to the app's own UI) and the first deck open against the stored build, with each one's installed size. Every
R8 build has to pass `check-names.py`.

### Size on iPhone

What an iPhone downloads and installs, measured 2026-11-16 without uploading anything. Each app was archived for a
generic iOS device, Release, with code signing off: Expo 58 / React Native 0.88 at 773ee4ded, against main's SwiftUI
app. Nothing touched the Apple developer account. An unsigned archive can't be exported, so there is no Xcode
thinning report.

- **Installed:** the archived `.app`, arm64 only.
- **Download:** the payload zipped at level 9, close to an `.ipa`. App Store Connect's own report will be the real
  figure: the App Store encrypts the executables, which then compress less, and thins the asset catalog.
- **Simulator:** the simulator builds measure 86.4 and 46.4 MB, because they keep debug symbols and simulator-only
  code. Don't quote those for a phone.

| Build | Installed | Download (zip -9) |
| --- | --- | --- |
| Expo 58 before the strip (773ee4ded) | 60.0 MB | 26.3 MB |
| Expo 58 as it builds now, with the Release strip of React Native's prebuilt frameworks | 56.5 MB | 25.7 MB |
| main's SwiftUI app | 27.7 MB | 16.6 MB |
| Both, after the App Store drops the iPad copies of the app icon (estimate) | about 4.3 MB less each | about 4.3 MB less each |

By part, installed (deflated):

| Part | Expo 58 | SwiftUI |
| --- | --- | --- |
| App binary | 12.7 MB (4.7) | 5.9 MB (2.4) |
| React Native's frameworks: React 11.6, hermesvm 6.1, ReactNativeDependencies 1.2, ExpoModulesJSI 1.2 | 20.1 MB as shipped, 16.5 after the Release strip: React 10.1, hermesvm 4.2, ReactNativeDependencies 1.1, ExpoModulesJSI 1.2 | none |
| JS bundle (Hermes bytecode) | 5.4 MB (2.2) | none |
| The three extensions (Share, Open in Ardia, Widgets) | 11.2 MB (4.4) | 11.2 MB (4.4) |
| Asset catalog | 9.4 MB (9.3) | 9.5 MB (9.4) |
| ArdiaKit's resource bundles | 1.0 MB | 0.9 MB |

**Where the Expo binary's 11.5 MB of linked code goes** (from its link map):
- our native module with ArdiaKit linked in: 3.2 MB;
- Expo UI: 2.2;
- Expo's modules core: 1.3;
- expo-sqlite: 1.2;
- Reanimated: 1.0;
- SVG: 0.5;
- worklets: 0.4;
- expo-file-system: 0.4;
- then React Native's codegen, Gesture Handler, Expo's other modules and the linker's own.

The SwiftUI app's 5.9 MB binary is ArdiaKit plus its SwiftUI screens.

**The asset catalog is the largest part of both downloads, and it is the app icon.** The Icon Composer icon is stored
as 1024 px renditions (any, dark, tinted), each once for iPhone and once for iPad: 8.6 of its 9.4 MB. It barely
compresses. The App Store's thinning sends an iPhone only its own copies, about 4.3 MB less. Both apps carry the same
icon, so it doesn't change the difference between them.

**What could go without losing anything:**
1. **The debug map in React Native's prebuilt frameworks, now stripped in Release.**
   - Xcode strips what it builds, but these four come prebuilt and are copied in as they ship. React and Hermes
     carry a debug map: about 88,000 entries naming object files on the machine that built them, which nothing on a
     phone or in a crash report can use.
   - The "Strip prebuilt symbols" build phase runs `apps/phone/ios/strip-prebuilt-symbols.sh` after CocoaPods'
     "Embed Pods Frameworks", in Release only. It runs `strip -S`, then re-signs each framework when the build
     signs. That saves 3.6 MB installed and 0.6 MB of download.
   - Function names stay, local ones included: the same 40,160 symbols before and after. React Native's prebuilt
     frameworks ship no dSYMs (only ExpoModulesJSI has one), so these names are what makes their frames in a
     crash report readable. Proof on the stripped device archive: `atos` names a React and a Hermes local function
     from the stripped binaries. Our own code goes through the archive's dSYMs, which stay with the archive: the app
     binary's UUID matches `Ardia.app.dSYM`, and an address in it resolves to `SettingsShortcutsView.body.getter
     (SettingsUIModule.swift:148)`.
   - `strip -x -S` would save 5.5 MB more installed, but it removes the local function names, and with no dSYM for
     these frameworks nothing can restore them. lldb then shows `___lldb_unnamed_symbol…` for React and Hermes
     frames. Not worth 0.3 MB of download.
   - The stripped build passes `ios-update-launch-check`, onboards and loads a page.
2. **The app icon's iPad copies** are the App Store's to thin. Nothing to do in the build.
3. **Nothing else:**
   - Expo UI draws the Settings screens; expo-sqlite is the app's store; SVG draws the logo and the sync pictures;
     Reanimated and worklets carry the motion.
   - The extensions are the same in both apps.

Read the real per-device download and install sizes from App Store Connect when the internal TestFlight build goes
up.

**Estimate for an iPhone after the strip and the App Store's thinning:**

| | Expo | SwiftUI |
| --- | --- | --- |
| Installed | about 52 MB | about 23 MB |
| Download | about 21.5 MB | about 12.5 MB |

The App Store's encryption of the executables can add a few megabytes to both downloads. So on an iPhone the Expo
app is about twice the SwiftUI app. React Native itself (React, Hermes, Expo's modules) and the JS bundle are the
difference, as on Android.

### iPhone

```
scripts/agent/locked pod -- bash -c 'cd apps/phone/ios && pod install'     after native dependencies change
scripts/agent/locked xcodebuild -- xcodebuild -workspace apps/phone/ios/Ardia.xcworkspace -scheme Ardia \
  -configuration Release -sdk iphonesimulator -destination 'generic/platform=iOS Simulator' \
  -derivedDataPath <your own dir> ARCHS=arm64 CODE_SIGN_STYLE=Manual CODE_SIGN_IDENTITY=- \
  DEVELOPMENT_TEAM= PROVISIONING_PROFILE_SPECIFIER= build                                   JS bundled in
agent-device install com.ardia.browser.ios <dir>/Build/Products/Release-iphonesimulator/Ardia.app
```

To install it on a simulator from another machine, copy the bundle with `COPYFILE_DISABLE=1 tar --no-xattrs -czf - Ardia.app`
on the Mac: a plain `tar` adds AppleDouble `._` files that break the bundle's signature, and the install fails with only
"Simulator device failed to install the application".

The ad hoc identity signs locally for the simulator with each target's entitlements (the app group, so the app and
its extensions share the SwiftUI app's container) and needs no account or profile. The Podfile adds
`packages/phone/ios/ArdiaKit` to the `ArdiaPhoneNative` pod as a local Swift package (ArdiaBrowser and ArdiaDesign);
Xcode links ArdiaKit into the pod's library and copies its resource bundles into the app. The app target must not
link ArdiaKit itself, or every symbol is linked twice; it finds ArdiaDesign's module for its intents through
`SWIFT_INCLUDE_PATHS`. iOS 27 refuses to launch an app without the scene lifecycle, which Expo 54's template lacks, so
`SceneDelegate` starts React Native in the scene's window and hands links, quick actions and Handoff to the module.

The project carries the SwiftUI app's extensions, compiled from `apps/phone/ios/Share`, `Action` and `Widgets`, with
the Info.plists and entitlement files in `apps/phone/ios/Config`: the Share extension, Open in Ardia and the widgets, under the same
bundle ids. The SwiftUI app's intents need its `AppModel`, so the app target has its own copies with the same names,
titles and phrases that post links instead.

- `system.initialLink()` and `system.addLinkListener()`: `{ kind, source }` with kind `open` (url), `search` (query),
  `voiceSearch`, `incognito`, `tab` (id), `macTabs` or `inbox`, and source `web` (an http link from another app),
  `system` (an `ardia://` link from a widget, the share sheet or the action), `shortcut`, `share` (the share
  sheet's inbox, when it couldn't open the app), `handoff` or `intent`.
- `defaultBrowser`: `status()` from ArdiaBrowser's `DefaultBrowserStatus`, shared with the SwiftUI app;
  `requestRole()` is always false on iPhone, which has no role prompt; `openDefaultAppsSettings()`.
- `legacy.available()` and `legacy.read()`: the SwiftUI app's tabs, archive, history and preferences, read from a
  copy of its SwiftData store so the store itself is never opened. `-ArdiaLegacyDump YES` logs what `read()` returns
  (`ARDIA_LEGACY` lines) and `-ArdiaLegacyRestore YES` also opens the first saved tab, for checking an import;
  `-ArdiaLogSystemLinks YES` logs each link (`ARDIA_SYSTEM_LINK`). These need a test build (below).
- **Web video in the background** (#4751). The app declares the `audio` background mode (`UIBackgroundModes` in
  `apps/phone/ios/Ardia/Info.plist`), as Safari-class browsers do; without it iOS mutes and suspends a web view's media
  the moment Ardia leaves the screen, and a customer's PiP window showed Ardia's squashed interface instead of the video.
  That alone wasn't enough for an inline video such as YouTube's phone site, for two reasons seen on the simulator with a
  plain `<video>` that never pauses itself (its events logged to a local server):
  - **WebKit pauses it.** About 0.6 s after Home, WebKit pauses a video that has sound, before the page even gets
    `visibilitychange`. A `play()` from the page after that pause is accepted and the video plays on in the background,
    `currentTime` advancing in real time. With the fix, YouTube played on through Home (t=42.7 → 61.6 in 20 s) and the
  app switcher (112.7 → 127.5 in 15 s), from the app's `MEDIALAB` log in lab builds.
  - **The site pauses it.** YouTube and others pause on `visibilitychange` to hidden, which WebKit also fires when a tab's
    web view leaves the window (another tab, the deck), where WebKit itself keeps playing.
  The page media script (`PageMediaScript` in ArdiaKit's `PageMediaScript.swift`, page world, every frame, from document
  start) handles both, only for media that is playing and only with Settings › Picture in Picture › Keep playing in the
  background on: when the app is about to leave (`willResignActive`), `WebMedia` tells each playing frame, which plays the
  element again in the microtask after WebKit's pause (retrying at 60, 150 and 400 ms only if `play()` is refused).
  Measured from the page's events on the simulator: 33 to 50 ms between WebKit's pause and the restart, down from about
  255 ms when the restart waited 250 ms. The pause itself can't be prevented: no public `WKWebView`,
  `WKWebViewConfiguration` or `WKPreferences` setting covers it, and setting the app's audio session to playback before
  anything plays left it unchanged (#4751 round 2), so the gap is a platform pause, not silence-free playback; and when the document goes hidden while its media plays, the script keeps
  `visibilityState`, `hidden` and their `webkit` forms at visible and stops that `visibilitychange` from reaching the
  page. One rule bounds every hold (#4751 round 3): whenever the reported media isn't playing while the page is held,
  the hold ends 10 minutes later if it is paused, or 1 s later if it ended or went away, and a play cancels that. So a
  site such as YouTube keeps its media loaded for the mini player through a pause (released 1 s after each pause, YouTube
  unloaded its video and the mini player lost its skip buttons), and a pause right after the script undid WebKit's
  pause can't hold a page visible for good; turning the setting off releases at once. Only the first pause after leaving
  is taken for WebKit's, and the script marks its own restart, so it isn't counted as a new start.
  Every frame posts `hello` with its token and the Keep playing value it holds when the script starts and when it comes
  back from the back-forward cache (and `gone` on pagehide); every report carries that value too. `WebMedia` sends the
  current setting to any frame whose value differs, so a page restored by Back or Forward after the setting changed, or
  a frame that fell out of the 16 known frames, catches up the first time it speaks. Checked through real back-forward
  cache restores in a hidden macOS `WKWebView`, both ways, and on the simulator.
  Which element a page reports: the newest of its last 8 heard elements that is playing and long enough (an endless
  stream, more than 5 s, or of unknown length while the site runs a media session), else the last one reported. Past
  8, only an element that isn't playing and eligible is dropped, on every media event, so short sounds never push out a
  stream still playing and a burst that stops leaves at most 8 referenced (#4751 round 5). A
  one-second notification sound over a stream no longer replaces the stream, and when a newer long sound pauses while an
  older one still plays, the page reports the one still playing and stays held. Brave and Orion keep background play the
  same way.
- **Keep playing off** (#4751 rounds 3b and 4). Leaving Ardia (Home, the app switcher, locking) pauses everything
  playing, audio included: `WebMedia` sends every frame it knows (reporting or announced) the script's `depart`
  command, which pauses every element it has seen play plus every `audio` and `video` in the document, reported or
  not (a second stream, a short looping sound), and answers how many it paused; `media_paused_on_leaving` counts a
  page only when that answer is above zero. On iPhone it also calls WebKit's own `pause()` on an element that has played
  since its last new source, is paused and not ended, isn't spared, and either paused after Ardia began leaving or was
  last seen playing and reads paused with no pause event yet. WebKit pauses a video with sound as Ardia enters the
  background and plays it again on return unless a `pause()` reaches it in between (`PlatformMediaSession` keeps the
  state to restore, and a `pause()` during the interruption sets it to paused), so a `depart` that runs after WebKit's
  pause still keeps it paused (#6339). "Began leaving" is the moment of `willResignActive`: the departure run is created
  in that handler and stamps Ardia's clock then (`PageMediaDepartureRun.leftAt`), and every `depart` of it, the 1.5 s
  follow-up included, carries that time. The page compares the time stamp of the element's latest pause event against
  it through its best reading of Ardia's clock, the `depart`'s own included (each reading is a lower bound, so an
  element paused before leaving never matches, and one paused within that reading's delay after leaving can be missed
  until the follow-up brings a fresher one), and keeps, for each element that has played (its `play` event is enough,
  since WebKit can pause it before that event is delivered), a weak reference, so a player outside the document is
  reached too. Who paused it isn't asked: telling Ardia's, the page's and WebKit's pauses apart by how recently someone
  asked missed WebKit's pause right after a play, and a `pause()` on everything that had ever played would reorder
  WebKit's paused sessions and could move the Lock Screen's Now Playing to another element (read from WebKit's
  `MediaSessionManagerInterface::sessionWillEndPlayback`, not seen on a device). A page that pauses its own media on
  `blur` or `visibilitychange` after leaving began matches too, which changes nothing, since that element was just
  paused. A `depart` with no leave time skips the time test.
  The extra `pause()` isn't counted and isn't undone by `returned`: an on-time `depart` leaves the element paused on
  return and a late one does too, while recording it for the undo would make a late `depart` replay an element that
  another unasked pause stopped earlier (a call, headphones unplugged). On Android only (the transport's
  `claimsHiddenPauses`), it instead claims every element the engine left paused:
  one whose latest pause nobody asked for (not this script, the page's `pause()`, a Media Session handler or Ardia) and
  that hasn't played since, however long ago, and one it last saw playing that is now paused with no pause event yet
  (the engine's event is held while the page is hidden). Android's Chromium pauses a hidden video with sound itself and
  resumes that pause when the page is shown again; on a POCO F4 (WebView 157) that pause landed before `depart`, which
  then found nothing playing, and the video started again on return. A claim absorbs that element's first play that nobody asked for,
  whenever its event is processed (it is paused again where it was), and is then spent: the engine resumes its own
  pause once per hide and show, and a second unasked play, such as a hardware play key or the engine's default
  media-session play, plays. Nothing reads a clock and no timer runs. A claim is released by a trusted `pointerdown`,
  `keydown` or `click` anywhere in that document (a TalkBack activation arrives as a click; typing in any field releases
  every claim there too), the page's own `play()` (so a page that restarts itself on `visibilitychange` is not held
  back, as on iPhone), Ardia's play command, `emptied` (a new source or `load()`, which also forgets the engine's
  earlier pause, so the next departure doesn't claim the new source), a navigation, or Keep playing turning
  on. Leaving the document releases nothing: a claim holds wherever its element goes (moved, removed, inside a shadow
  root, or never in the document, as an `Audio` player), since the engine's resume reaches it there too, and no
  `MutationObserver` runs, so no DOM change on the page runs any of this script. The one move that ends it is adoption
  into another document (a same-origin frame), where this window never sees the person's tap: the claim is dropped
  the first time the script meets the element there (its play, for one), and adopting it back doesn't restore it. A new departure
  keeps every claim not yet released or spent and claims what else applies. At the edges: an element the engine never
  resumes (the person paused it through its own controls long ago) costs one swallowed hardware-key play, and nothing
  else; a muted looping video the page restarts outside `play()` (as `autoplay` does) is held once, which main doesn't
  do. The claims, the unasked-pause marks and the players outside the document are kept in `WeakMap`s and `WeakRef`s,
  so nothing is kept alive by them, and nothing waits for `returned`. A claimed element doesn't count in the
  departure's answer, so a page whose media only the engine paused answers 0 and isn't counted in
  `media_paused_on_leaving`. Spared: a video already floating, a full-screen one AVKit floats, and the
  Automatic Picture in Picture pick, but only once its request answered yes; refused or thrown, it is paused with the
  rest. A full-screen video is spared only for the same grace: at 1.5 s, while still away, a follow-up with no
  exemptions pauses anything that didn't really float, since the script spares only what is in Picture in Picture by
  then (`PageMediaDeparture.orders`, `followUp`). Each departure is one `PageMediaDepartureRun` bound to its generation:
  before every order and after every await it checks it is still that departure, Ardia is still away and the setting is
  still off, so coming back, leaving again or turning the setting on ends it; it takes each page's privacy when it starts
  (a page with none counts as private) and drops a result whose frame is gone, so a closed Incognito tab's late answer
  is never a normal count (#4751 round 5). Every frame gets its `depart` at once, not one after another, and each
  answer, like the Picture in Picture request's, counts only within 500 ms (`PageMediaDepartureRun.answerLimit`), so one
  busy page can't hold up pausing the others; only the floating pick's own frame waits for that request (#4751 round
  6). A late answer still pauses its page but isn't counted. A timeout ends only the wait: WebKit runs evaluations
  in order per page, so a busy page can still run a queued `depart` after Ardia is back. `depart` has no expiry, so one
  that runs late while Ardia is still away still pauses (#4751 round 8). Instead the page proves when it ran, on
  Ardia's clock:
  - Every command carries Ardia's uptime in milliseconds (`PageMediaDeparture.clock()`), and a frame is sent `sync`
    as soon as it says hello. The page keeps the largest `sent − performance.now()` it has seen, a lower bound on how
    far Ardia's clock is ahead of its own. Both are the same monotonic clock that stops in sleep (mach absolute time);
    WebKit's `performance.now()` and `ProcessInfo.systemUptime` share it, as the WKWebView tests confirm.
  - When `depart` runs, each element it pauses is recorded with that lower bound on when it ran.
  - Coming back sends `returned` with the departure's generation and the moment of the return to every frame whose
    answer hadn't come while Ardia was still away (`unconfirmed`, `PageMediaDeparture.returns`).
  - WebKit runs that `returned` after the queued `depart`. The page resumes only the elements whose pause provably ran
    more than 5 ms after the return, still paused and not ended. A pause that may have run while away stays paused,
    and so does everything when the frame was never calibrated.
- **What counts as the person's choice.** Any pause intent after the departure takes an element out of the undo:
  - the page calling `pause()` (wrapped, so it counts even on an already-paused element);
  - a play of it;
  - a Media Session `pause` or `stop` handler (wrapped, so it counts all of that departure's elements);
  - the mini player's pause.

  Unobservable: WebKit pausing an already-paused element itself, with no page handler (a Lock Screen pause on a page
  that registered none), and any pause by the page's own code that never calls `pause()`.
- **Undo report.** The page reports `undone` once its resumes settle, with how many played and how many were refused.
  `media_departures_undone` and `media_departure_undo_refused` count from that report, once per page and departure;
  a return with nothing to undo sends nothing.
- **Automatic Picture in Picture** belongs to its departure in the same way. The request carries the generation, and
  the matching `returned` takes that video back inline and is done with it (#4751 round 9). Only a request that hadn't
  started by the return is watched, for 3 s: its PiP is taken back once when it starts, and then it's done too. So a
  PiP the person starts afterwards stays up, whether from the mini player (generation 0) or from the site's own
  `webkitSetPresentationMode` or `requestPictureInPicture()`. Unobservable: inside those 3 s, before the automatic
  request has started, the site's own request on the same video can't be told apart from it.
- **Before the departure pause.** Without it a plain `<audio>` played on, since WebKit pauses only video with sound
  and the app keeps the `audio` background mode. The mini player's pause stays a one-element command. Switching tabs
  with the setting off has no visibility hold, and the page decides for itself.
- **Picture in Picture on leaving (#4836).** Ardia no longer asks an inline video to float when it stops being
  active. #4818 did, at `willResignActive`, through `webkitSetPresentationMode("picture-in-picture")`, and on an iPhone
  that can't work:
  - WKWebView starts PiP from an inline video only while the app is in front. After that, WebKit flips the element
    into PiP presentation (YouTube shows "This video is playing in picture in picture") but AVKit never shows a window.
    The simulator shows the same stuck state. On the owner's iPhone, with Ardia 0.2.49 (22), the tabs then came back
    blank, showing only Ardia's window tint, until the app was relaunched.
  - Apple's forums report the same on iOS 26 ("the event fires, but the PIP window never renders",
    https://developer.apple.com/forums/thread/819235).
  - AVKit's automatic start (`canStartPictureInPictureAutomaticallyFromInline`) needs a native AVPlayer, which a page's
    video isn't. `WKWebView.h`, `WKWebViewConfiguration.h` and `WKPreferences.h` in the iOS 27.1 SDK offer only
    `allowsPictureInPictureMediaPlayback`, `requestMediaPlaybackState` and `closeAllMediaPresentations`.

  So:
  - A video playing full screen floats on its own when Ardia leaves (WebKit's own automatic PiP, with
    `allowsPictureInPictureMediaPlayback` on).
  - A video playing in the page floats when the person taps Picture in Picture in the mini player, or on the page,
    while Ardia is in front.
  - Settings › Picture in Picture doesn't explain this (the owner asked for one short line per footer). The old
    Automatic Picture in Picture switch is gone; its stored preference (`media.autoPictureInPicture`) and the `auto_pip` launch field remain but
    change nothing, and `auto_pip_started`/`auto_pip_refused` are no longer counted.
  - A PiP that ends within 1.5 s of Ardia becoming active (its return button), or whose video plays on in the app after
    it ends, still opens that video's tab (`PictureInPictureReturn`, `pip_returned_to_tab`). `web_videos_floated`
    still counts leaving with a video in PiP or full screen.
  - The iPhone simulator has no PiP (`AVPictureInPictureController.isPictureInPictureSupported` is false there), so
    PiP is checked on a real iPhone only (tester checklist, Media).
- **Lock Screen and Control Center.** The app adds no `MPRemoteCommandCenter` handlers or `MPNowPlayingInfoCenter`
  info of its own: WebKit's Media Session support is expected to publish Now Playing for the playing web view and to
  route lock-screen play, pause and the site's next and previous tracks to the page, and two publishers would fight.
  On iPhone Duo with iOS 27.1 at `a3cc894627`, the media fixture in both top-level and iframe playback showed
  Now Playing metadata and progress, but no Play or Pause buttons. Safari on the same fixture also showed no
  playback buttons. Physical-iPhone system resume remains unverified; the ten-minute retention is confirmed in source.
- **The mini player beside the collapsed pill** (#4845). When the browsing bar folds into its address pill on
  scroll, the mini player folds with it into a compact capsule on the pill's row: artwork and play/pause, at the pill's
  height and glass. A tap on it opens the playing tab; its play/pause works as the full player's.
  - Both are driven by the bar's own fold value (`useBarFold`), which the browsing screen publishes (`noteBarFold`),
    so they move together on the bar's spring.
  - The pill moves left by half the capsule's width plus the gap, and the capsule sits to its right. That position
    comes from the pill's measured width (`notePillWidth`).
  - In the folded state the full player takes no room, so toasts clear the pill, not the full bar plus the player.
  - Bars that don't fold into the pill (the Duo's squeezed bar, Material) keep the full player above the bar, and with
    nothing playing the pill stays centred.
- **Mini player glyphs.** SF Symbols at one point size fill their box differently: at 18 pt, `pause.fill` draws 15.0 pt
  tall, `goforward.15` 19.7 pt, `pip.enter` 18.7 pt and `xmark` 13.7 pt, measured from a 3x capture. Each glyph's point
  size is set so its ink is 16 pt tall (`miniPlayerGlyphSize`), with one weight and equal hit targets. The artwork fills
  its rounded square as a centre crop (`resizeMode="cover"`), never stretched.
- **Keep playing with the screen locked** (#4845). Locking the screen with Ardia in front only makes it inactive at
  first. It enters the background, and WebKit pauses any `<video>` with sound ("suspended under lock"), some seconds
  later, after the page script's 4 s window for undoing WebKit's pause on leaving has closed. So:
  - `WebMedia` sends `leave` again when Ardia actually enters the background.
  - The page undoes a pause from the 2 s before that `leave` when nothing asked for it: no `pause()` from the page,
    no Media Session pause or stop, no mini player pause.
  - A pause from the Lock Screen's controls still holds: it goes through the page's Media Session handler, or comes
    long after Ardia left.
  - The simulator can't lock, so this is covered by the page tests and checked on a real iPhone.
- **The mini player** (`apps/phone/src/components/media/MiniPlayer.tsx`, rules in `state/media/nowPlaying.ts`). The
  Mac's sidebar player for the phone: when the tab playing audio or video isn't the selected one (the person switched to
  another tab or opened a new one, on the page, the deck or the start page), a capsule in the floating bar's glass and ink sits 10 pt above the bar with the Media Session artwork
  (https only, never fetched for an Incognito tab) or the tab's favicon, the Media Session title or the tab's title, the
  artist or host, play/pause, skip back and forward by the chosen length (the site's previous and next tracks when it
  defines them; none for a live stream), Picture in Picture for a video on an iPhone that has it, and close. A tap goes
  to the tab; close hides it until something starts playing again and never pauses. The most recently started media wins,
  as on the Mac. It stays away while search, a menu, Reader, a press menu or a sheet covers the screen, shows only on the
  Incognito side for Incognito media (each side picks its own newest media), never for media in the selected tab on any
  surface (#4954: the deck opened from the video's tab, whose card is in front, used to show it; the start page only
  keeps a selected tab at launch, and opening a new tab selects the new one, so it still shows once the person leaves),
  and only in the playing tab's space unless
  Show in every space is on, and lifts toasts above itself. Its glass samples the page's source over a page and the
  start page's on the start page, as the bar's does; the default surfaces source can't see a web view and drew clear
  glass with the page's text through it. It floats over the page without changing the page's inset: changing it moved
  the page about two lines each time it came or went. It fades and rises 8 pt in 180 ms (ease-out) and leaves in 150 ms (ease-in) as one native
  transition (#4751 round 5): the glass takes `carriesContent` and `shownTravel`, and fades its own plate, the React
  content inside it and the travel in the same UIView animation, so nothing starts on another clock. Before, the content
  faded on Reanimated and the glass on its `shown` prop 41 to 49 ms later; earlier still the whole card faded over the
  glass, which draws nothing while an ancestor is at or below 0.01 opacity. A card mounted already shown (back from an
  empty Incognito side) starts hidden and enters as soon as it is in a window, the same transition as a repeated entry,
  and children added while hidden stay hidden. The fade runs on the content's alpha, but a hidden card's content is also
  set `isHidden` once the hide lands (#4954): Fabric re-applies a view's opacity prop on every layout update
  (`updateLayoutMetrics` marks the layer, `invalidateLayer` sets `layer.opacity` from props), so alpha alone let the
  title and buttons come back over an invisible plate, which put the card on the video's own page and on the deck opened
  from it. `isHidden` is only rewritten when a view's display type changes; a show unhides the content at alpha 0 before
  it fades, and a hide's completion only hides when the glass is still meant to be hidden. Under Reduce Motion the travel is dropped natively and the fade stays
  (`fadesWithReduceMotion`: `GlassView` otherwise skips its fade, which dropped the plate first in round 2). The glass
  reports `onShownEnd` when the transition lands, which is when a card whose media is gone unmounts; play/pause flips
  at once and the page's report confirms it. The card stays mounted while its side has media, hidden, so coming back
  doesn't build its glass mid-fade. Measured on the final #4751 head at 60 fps over moving pages, as normalized pixel
  signals (the plate's tint in a clean strip and the title's darkest pixel, per frame): repeated entries rise together
  within about 0.02 (0.20/0.21, 0.43/0.44, 0.55/0.56, 0.65/0.67, 0.78/0.79), exits fall together within about 0.06 until
  the last frame, and under Reduce Motion within about 0.15 with no rise; a cold remount over the deck shows plate and
  text in the same first frame (the recorder stalls on the still deck, so its timing comes from the glass's own trace,
  `entering` to `turned` in about 210 ms). Numbers in the #4751 output's `round5/timings.md`. Over a still page `simctl recordVideo` skips frames and the fade reads as a pop (see the
  frames step below). A close belongs to that page's playing session (#4751 round 3): closing another page's player, on
  the other side or in another space, leaves it closed, and it ends when that page's media starts again (a start the
  page counts in `plays`: a new element or a play after a reported pause, never the script's own restart after WebKit's
  pause), reports none or loses its tab. `mini_player_shown` is counted once per page session the same way. Every button is a
  44 pt target; when the title would get under 96 pt (more at large text, which stops growing at 1.35x here), skip back
  goes first, then skip forward, then Picture in Picture, and what is hidden stays as a VoiceOver action on the card.
  Play/pause flips on the press as a pending state that the page's next report replaces (native forwards the page's
  report for 3 s after a command even when unchanged), that a refused command drops, and that lapses after 2 s. When
  the Incognito side changes and the new side has no media, the old side's card is dropped at once instead of fading.
  Media pages are kept live by `PageMediaRetention`: every playing and Picture in Picture page, firmly, past the page
  limit and through memory pressure; the two most recently paused ones for 10 minutes, and memory pressure discards
  those. The simulator has no
  Picture in Picture, so its button doesn't show there; `-ArdiaShowPictureInPictureButton YES` lays it out in lab
  builds.
- **The mini player on Android** (#5789). The same mini player, from the same page media script: its plain JavaScript
  is `ArdiaShared/Scripts/PageMedia/ardia-page-media.js`, which the Swift package copies as a resource and
  `packages/phone/android/build.gradle` adds as an asset. The media logic is the same on both; the transport wrapper
  each phone puts around it differs (`PageMediaScript.transport` in Swift and in Kotlin: how it posts, and how a command
  reaches it), and only Android sends the `report` command, which asks a frame to report its state again. Android injects it in every frame at document start; a frame
  posts `ardiaMedia:<json>` over the `ardiaPage` listener, `PageMediaMessage` validates it, `PageMediaFrames` keeps
  the page's frames and picks the one shown as `WebMedia` does, and a command goes back only to that frame's own
  `JavaScriptReplyProxy`, so a cross-origin iframe player is controlled where it plays. Each frame holds one current
  token and can't speak for another frame's. Each message is applied on arrival, never held back, within a per-page
  budget (`PageMediaBudget`): the page's own frame (the main frame, as the listener's `isMainFrame` says) has 20 a
  second of its own, each other frame holding media (at most 8 report media, the main frame's included) may send 20,
  all frames holding none share another 20, a frame's first media report has 10 of its own that a hello can't use
  (told apart before parsing by the script's fixed `{"type":"media","token":"…"` head, reading at most 17 characters
  for the token), and a frame asked to report again answers on a single-use ticket, 2 a second; a message over budget
  is dropped before it is parsed, so a page costs at most 212 parses a second. Embedded frames can't crowd out the main
  frame (#6130): it is never the one pushed out at the 8-frame or 16-token bounds, it wins a tie between two sessions
  that started in the same millisecond, a refused first report of its own is asked again from a slot of its own once
  its own budget frees, and a new main document drops the previous one's player. A frame that starts playing later
  still wins the mini player, as any newer session does. On cnn.com, foxnews.com, dailymail.co.uk and
  timesofindia.com (35 to 101 frames each, measured 2026-12-03) every media element sat in the main frame. A media
  frame that lost a message is asked to report again (`report`) once its budget frees, so those asks follow each frame's
  own 20 a second. Up to 16 embedded frames whose first report was refused are asked again by the token
  the peek read, at most 2 asks a second per
  page. Only the `pages.media` event is coalesced (`PageMediaEvents`): at most ten a second
  per page, the latest payload, with a trailing send so the last state always arrives. When a page's WebView is torn
  down (`PageMediaPublisher.ended`), its clear is sent at once, its pending event and timers are cancelled, and
  messages from that WebView carry an old generation and are dropped, so a page replaced under the same id is never
  cleared by its predecessor. The timers run behind an injected scheduler, so the tests drive them. `mediaCommand` takes play,
  pause, skip, previous and next; Picture in Picture is the native window described below (#5791). The script runs with the
  Keep playing in the background setting (`PageMediaSettingsStore`, saved by `setMediaSettings`; frames that report
  another value are told with `keepPlaying`, as on iPhone). What a page says keeps it live only within bounds (`PageMediaKeeper`, `LivePageRoster`): the newest two
  playing pages stay past the six live pages for a minute that only another report renews (native asks for one every
  20 s), the two most recently paused for 10 minutes, and memory pressure keeps only the newest playing one; the
  engine trims again and schedules the next check whenever that changes, so a lapsed page leaves without a tab change.
  - **What a tab you left does** (measured on the Pixel 9 emulator, System WebView 124, 2026-12-01). Its WebView
    leaves the window and Chromium hides it: `<audio>` plays on, but a playing video with sound is paused 2 ms after
    the `visibilitychange`, and a `play()` while hidden is paused again 3 ms later; shown again, Chromium resumes the
    video it paused. So a page whose media is a playing video is parked once its WebView leaves the window, in an
    invisible holder behind the app's content (`PageMediaParking`: alpha 0, no touches, no focus, hidden from
    TalkBack, at the page's size), where it stays visible to Chromium and plays; it is released when the media pauses
    or ends or its claim lapses, a play from the mini player parks it for at most 3 s unless a playing report confirms
    it, and a page view coming back takes its WebView back. Moving the WebView (into the holder or back) hides it for a
    few milliseconds, and Chromium pauses and resumes the video. Native decides the session from its own state, not from the
    page's messages: when the move begins it notes which frame was playing and since when, and a playing report from that
    frame within 600 ms keeps that session whatever was reported in between, so a closed mini player stays closed and
    `mini_player_shown` isn't counted again. A pause still standing when the 600 ms end ends the session. A real pause
    and play inside those 600 ms also counts as the same session; that is accepted. Nothing is held back:
    every accepted message is applied at once, so a timed step (the move window's end, a claim's lapse, the keeper's
    settle, a trim) judges each frame by its last accepted message. A frame over its budget can be behind until it is
    asked to report again or its claim lapses. The settler reads the clock once for its own checks; the roster reads it again
    when it asks which pages are kept, which can only see the same state or later. Every
    other background page stays detached and hidden as before.
  - **Leaving Ardia** (#5790, measured on the Pixel 9 emulator, Android 35, System WebView 124, silent media, the
    media clock against wall time). Before #5790, leaving didn't pause audio as #5571 meant: `WebView.onPause` leaves
    `<audio>` playing (Home, 60 s: 66 s of media in 66 s), until Android freezes the cached app a few seconds after it
    falls behind other apps (21 s of media in 135 s, then silence), so what stopped it was luck. Now:
    - **Keep playing on.** On leaving, the frame that plays is sent `leave`, and the script's visibility hold keeps
      sites from pausing themselves when hidden. Audio needs nothing more from Chromium. A video with sound does:
      Chromium pauses it about 10 ms after the page is hidden and pauses every `play()` the page makes while hidden
      again 2 ms later (the iPhone restart, tried with the page's own `play()` at 0 to 1500 ms: the media clock stayed
      at 13.46 s for 60 s). So the WebView that holds the newest playing video (`PageMediaWebView`) keeps telling
      Chromium its window is visible while Ardia is away (`PageMediaWindow`, `PageMediaKeeper.visibleHold`): only with
      Keep playing on, only for a playing video, kept for the 30 s sound grace after a pause and 1 s after the video ends or goes
      (the script's report carries the element's own `ended`, so a pause at 89.8 s of 90 s, or after seeking to the
      end, is still a pause; iPhone's parser reads fields by name and ignores it), and dropped at once when the setting
      goes off; that view also skips the #5571
      `onPause`, and while it is held the process-wide WebView timers keep running so a stream can buffer. Held, the video played
      through Home (61 s of media in 61 s), YouTube with its sound on too (31 s in 31 s), and for 10 minutes with
      three apps in front and the screen locked (593 s in 600 s); nothing drew (`gfxinfo` frames unchanged) and it
      cost 2.7% of one core over 2 minutes against 0.8% for audio alone.
      In full screen WebView draws the page through the custom view `onShowCustomView` hands the app, which
      `FullscreenHost` puts in a frame of its own; that frame passes VISIBLE down to it for as long as the page is held
      (`HeldFrame`, the same `PageMediaWindow` and the same lifetime), so a full-screen video keeps playing through Home
      too and is still in full screen on return (60 s of media in 60 s on WebView 157, nothing drawn, 2.1% of one
      core). Without it, Chromium paused a full-screen video on Home, re-paused every play, and played it again on
      return. A Pause from the controls of a video the engine already paused claims it on Android, so that resume on
      return is absorbed and the Pause sticks. A Pause of a video still playing claims nothing: the controls' Pause sends
      the record's `pause` first and `sound:pause` after it (`PageMediaSessionHub.pauseEverywhere`), so the record's
      pause finds that video playing. Nothing draws while the page is held, so a video the controls paused while Ardia
      was away showed the frame from when Ardia left (#6395). The record's `pause` while away (between `leave` and
      `returned`) marks the video it paused, the latest one only; its `play`, `playing` or `emptied` and `pagehide`
      drop the mark, and a video out of the document then is skipped (one moved and back in its place is repainted). Six animation frames after `returned`, if no `leave` came in between, the page script
      seeks the marked video 1 ms past where it is (1 ms before at the end of what can be sought) and drops the mark;
      after a `leave` the mark waits for the next return. A seek to the exact paused time draws nothing, since Chromium
      skips it, and so does any seek issued as the app resumes (`returned` arrives about 20 ms after it); one issued a
      few frames later draws, inline and in full screen. It seeks only a video that is then paused, not ended,
      unclaimed, in the document, with a finite duration, and whose position and target are in one seekable range short
      of the end, so live streams are left alone and it never ends the video. Android only; the page sees `seeking`,
      `timeupdate` and `seeked`, and no play.
    - **Keep playing off.** Every known frame is sent `depart`, as on iPhone (`PageMediaAway`): the page pauses its
      media and answers with how many it paused (Android's transport posts an `answer`, since a WebMessage reply
      carries no return value), `media_paused_on_leaving` counts one per page and `media_departure_answers_late` a
      page silent for 500 ms; coming back sends `returned` with the departure's generation to any frame that never
      answered, so a pause that landed after the return is undone (`media_departures_undone`,
      `media_departure_undo_refused`). No service runs. Native counts only what it asked for: an `answer` to a
      `depart` it sent (by answer id, frame and token), a `left` that echoes the departure number its `leave` carried
      from the frame it was sent to, and an `undone` for the generation it asked that frame to undo; each once per
      departure.
    - **The service** (one design with #5889, which fixed #5727). Two inputs with separate jobs:
      - **What sounds.** #5889's per-frame sound report (`PageSound`, its own document-start script): a frame is
        sounding while one of its players is unpaused, not ended, without an error, unmuted and above zero volume,
        including players outside the document and in attached shadow trees. A sounding frame repeats `sound:1` every
        5 s, says `sound:0` on pagehide, and is forgotten after 90 s of real time without one; at most 64 frames a
        page, reset on navigation and teardown, and messages that aren't strings are never read. `SoundHold` turns
        that into the one fact the service, the timers and the count read: Heard while a page reports sound and
        Android's `activePlaybackConfigurations` lists a player, then Lingering for a 30 s grace that nothing a page
        sends can stretch, then Down. So a page's claim alone (a silent video-only stream, a stalled player, a page
        posting `sound:1` over nothing) starts nothing.
      - **What the controls show.** The page media records (`PageMediaNowPlaying`, the mini player's own) give the
        title, artwork, position, rate and track buttons, each with the playback id the script gives an element (renewed
        on each page play session and when its source empties). While Heard the controls show a playing record whose page sounds, and when none has
        one (a detached `new Audio()`, a frame the media script doesn't pick) the sounding page by its tab title and
        host as a bare item, playing, so media3 keeps the foreground. Through the grace the playlist stays non-empty:
        the item that was sounding, shown paused where its playback stopped (its own paused or ended report once that arrives,
        until then its last report carried forward at its rate from when Ardia received it to the moment the sound
        stopped, on the clock that counts through sleep, never past the duration nor by more than 60 s in all; a new sound
        on the page ends that tail unless that same playback reports playing after it began, so scrubbing it while paused
        doesn't bring its card back),
        so media3 keeps the notification and the foreground for the 30 s;
        Down empties it and the service stops unless a checked pause or Play confirmation still holds it.
      - **Play after a system Pause** (#6269). Only the controls' own Pause can offer Play. Native captures the
        displayed frame and playback before the broad sound pause. The page must observe that exact playing element
        become paused, and return a sanitized receipt for that element. Native keeps this receipt independently of
        the page's picked element and the most recently reporting frame, and commits accepted receipts to the frame
        cache. Confirmation and later display therefore do not depend on an ordinary media report arriving. A page pause, Stop, a bare item, a duplicate Pause and an
        ended track cannot create an offer. Metadata reports can preserve its original request, never rebuild it.
        Navigation and document admission (#6530), frame retirement, source replacement, replay, seeking, an independent
        Play attempt even when its promise rejects, PiP, Stop and Keep playing off withdraw it. Commands name the
        frame token, playback and request. Every new page play session renews the element's playback id.
      - **Bounded confirmation.** System Pause and Play each have three seconds. Play stays paused in Media3's
        placeholder while its promise is pending. The page acknowledges the outcome, then native confirms an accepted
        Play and the page acknowledges receiving that confirmation. Without it the page cancels even a promise
        that already succeeded. After sending the confirmation reply, the renderer retains one weak rollback receipt
        for that original request and attempted session, so a reply dropped or received after the native deadline
        remains cancellable without affecting a later independent play. Rollback is an intentional pause: it marks
        the request and clears only that element's leave recovery before pausing, so recovery cannot restart it. A timeout cancels the
        operation as well as its waiter. Late promises cannot restart it or pause a newer user-started session.
        A tentative playback gets a fresh identity and remains suppressed from the controls and foreground service
        after cancellation until rollback or a fresh independent play. Commands-only changes immediately republish the buttons. The Android transport and sound script run
        together in `page-media-script.test.mjs`; `PageMediaControlTest`, `PageMediaPlayerTest` and
        `PageMediaBackgroundTest` cover native offers, the real Media3 placeholder and the service policy.
      - **Ten minutes.** A verified offer has one fixed ten-minute deadline, matching iPhone. Native uses elapsed time
        through sleep and rechecks on return and every command. Its audio timers stay running and its video remains
        parked and visible to Chromium, within the keeper's two paused slots. After the sound's thirty-second grace,
        the session stays in the background with Play, without foreground promotion. A pending Play has only its
        three-second confirmation hold. Invalidation or expiry withdraws the offer and releases these holds. Android
        may still kill the background process; resumption after process death remains unsupported.
      - **The service itself.** A media3 `MediaSessionService` (`PageMediaSessionService`, `androidx.media3:media3-session`
        1.9.1) with a `SimpleBasePlayer` (`PageMediaPlayer`) is the only foreground service (#5889's
        `PageSoundService` is gone). It runs only with Keep playing on, starts only while Ardia is in front and the
        hold is Heard (never from the background), and stops when the hold is Down without an eligible offer or pending confirmation, or the setting goes off
        (`PageMediaBackground`). The rule keeps no belief about the service: it reads two facts the service owns,
        whether an instance exists (set in `onCreate`, cleared in `onDestroy`) and whether it is in the foreground
        (media3's `isPlaybackOngoing()`), and is woken on creation, destruction, a refused foreground and every
        notification update. From those it asks to start, to promote an existing instance Android left in the
        background (media3's `triggerNotificationUpdate()`, which runs `startForeground` again), or to stop whenever
        an instance exists and nothing is wanted; a start or promotion is checked again 2 s later while Ardia is in
        front. The service is started with `startService` from the front, so it has no promotion deadline, and media3
        calls `startForegroundService` and `startForeground` together. A service swiped from Recents (media3 pauses
        and stops) is started again the next time Ardia is in front with sound. The player offers `COMMAND_RELEASE`
        in every state, since media3's `release()` does nothing without it; the service logs the hub's watcher count
        on each start. `onUpdateNotification` also guards the Android 12/12L pre-command foreground request:
        a paused or pending Play cannot promote a background instance. A confirmed playing item needs the sound
        hold's foreground eligibility; an already foreground instance may finish the sound grace.
        `PageMediaNotificationProvider` preserves artwork but routes matching late images through the guarded
        notification refresh, avoiding Media3's internal asynchronous foreground update. Retired, pending and private
        items cannot refresh a notification through an old image callback. Checked system
        Play failures and deadlines use the existing consent-gated `media_resumes_refused` count, without identity or text.
      - **One Pause.** The controls' Pause and media3's `onTaskRemoved` (it pauses the player) send `sound:pause` to
        every frame that said it sounds, which pauses every audible player, those outside the document and in shadow
        trees included, and pause the shown record, which goes first. The same message closes the page media script's 4 s leave window
        in that frame (Android's transport hands it to the script), so exactly the frames that get the pause drop the
        recovery that could undo it. Leaving with Keep playing off sends `depart` and then `sound:pause`; no leave
        window opens with the setting off, which a test shows.
      - **Timers.** One rule, `WebViewLifecyclePause`: with Keep playing on, page timers keep running while Android lists
        a player and through the 30 s grace; with it on or off, while a held video's view is live and while anything
        else holds them. A page that starts a navigation ends its media records at once, so a held video's window is
        released without waiting for its claim to lapse. A verified system Pause also keeps audio timers running
        and its video visible until its fixed ten-minute deadline; ordinary pauses keep the sound grace only.
      - **Count.** `media_kept_playing_background` once, 5 s after leaving, only when the service is in the
        foreground and the hold is Heard, and never while any private tab is live (the device's player list can't
        say whose a player is), with the consent window read when it happens (`PendingCounts.counter`).
    - **Picture in Picture** (#5791). Android floats an activity, not an element, so a web video floats from the
      full-screen view Ardia hosts (`FullscreenHost`, from `onShowCustomView`): a video the person took full screen with
      the site's own control. The window shows that view. Picture in Picture is offered where the phone has
      `FEATURE_PICTURE_IN_PICTURE` and the `OPSTR_PICTURE_IN_PICTURE` app op allows Ardia (`pictureInPictureSupported()`),
      and `canPictureInPicture` is true only for the page whose video is full screen. Ardia doesn't take a video full
      screen by itself: Chromium grants full screen only on the page's own user activation, and handing a page an
      activation from native (a synthetic key, the first design) gave that activation to page code and missed a WebView
      in a background tab. So the mini player, which shows media on other tabs, never offers the button on Android.
      - **Automatic entry.** With Automatic Picture in Picture on (Settings › Picture in Picture, Android only, on), a
        video playing full screen floats when Ardia is left: from Android 12 by `setAutoEnterEnabled`, true only while
        such a video plays and the setting is on (a setting change is applied at once), and below 12 from
        `onUserLeaveHint`. With it off, or with Picture in Picture turned off for Ardia in Android's settings, leaving
        pauses or keeps playing as Keep playing says.
      - **The window.** Its aspect is the video's, held inside Android's 1:2.39 to 2.39:1, with the video's place in the
        full-screen view as the source rect hint, refreshed when that view lays out. Its buttons are Ardia's own
        (`RemoteAction`s, so they're there with Keep playing off too): back and forward by the skip length, and Play or
        Pause as the video is. The page floats only while its published media record (the one the mini player and the
        media session show) is a video that holds full screen (`isFullscreen`, which now also reads element full
        screen, and the video's `aspect`) and Ardia hosts that page's full-screen view; anything else, such as a newer
        video in the tab picked instead or a muted video with no record, doesn't float. The window's buttons and the
        close's pause name the frame and playback the record had when the window opened, as the session's commands do,
        so they reach that video or nothing (Play now checks the playback too), and its own Pause ends the leave
        window's recovery. Expanding the window leaves full screen on the tab already shown, still playing (it doesn't
        reopen the tab: the floating page is always the shown one). Closing it pauses the video and leaves the page in full screen, so coming back to Ardia
        shows the paused video where it stopped and Back leaves full screen as usual. Chrome leaves full screen when
        you return instead, but a WebView told to leave full screen at the close (Android stops the activity before it
        reports one), at `onResume` (the window is still the floating window's size) or on the first frame after the
        full-screen view grows (the page view can still be small) kept the page in full screen at 595×335 and drew
        nothing (POCO F4), and only a later hide and show applied it. When Android destroys the activity while a page
        is in full screen, floating or not, the next activity hosts that page's full-screen view again on `onResume`
        (`FullscreenHost.leaveBehind`), unless the page left full screen or closed first, or another page is in full
        screen by then (the left-behind one is told to leave). A window Android pins after the page already left full
        screen closes at once. A page whose wrapper around an iframe went full screen doesn't float (no document holds the
        video).
      - **The other pages.** Entering counts as leaving Ardia for every other page (`PageMediaBackground.left(sparing)`),
        so with Keep playing off they get `depart` and the sound pause; the floating page's `depart` spares the media
        inside its full-screen element (bit 4, sent only by Android, so iPhone's departure is unchanged).
      - **Counts:** iPhone's names: `web_videos_floated` each time a video floats, `auto_pip_started` when it floated by
        itself, `auto_pip_refused` when Android didn't float one it was offered as the person left Ardia (below 12,
        `enterPictureInPictureMode` said no; from 12, Ardia stopped after `onUserLeaveHint` without floating; a screen
        lock is not counted), `pip_returned_to_tab`, and the `auto_pip` launch field.
    - **Floating controls follow the element.** A stable per-element id is separate from each play session id.
      PiP commands address the bound page, frame, element and window atomically in the renderer, so Play followed
      immediately by Skip or Pause does not wait for a new playback report. Replacing the element or frame
      invalidates that target. A Started exit retains one deferred-close target; the renderer records that window's
      current play session when exit is deferred, so a late close cannot pause a newer independent play. Expand
      consumes the deferred target without pausing. Floating-window generations and distinct PendingIntents prevent
      an old window's actions from controlling a replacement. `PageMediaFloatTargetTest` covers the binding.
    - **Not built:** playback resumption after Ardia's process dies (no media button receiver and no
      `onPlaybackResumption`), so a Bluetooth play after that does nothing.
    - **Not shown on the emulator:** OEM battery managers, streaming during deep Doze, unplugging headphones,
      Bluetooth and lock-screen buttons, and why a hidden page's audio ran at 0.84 to 0.86× wall time with the screen
      off and Ardia away (with or without the service; about 1.0× with Ardia in front, and 0.99× for the held
      video), which needs a real phone.
  - The System WebView has no Media Session API, so the mini player shows the tab's title and host, and no track
    buttons. Its buttons draw Material Symbols Rounded (`materialMiniPlayerGlyph`); Material has no 15 s skip glyph,
    so 15 s uses the numberless `replay` and `forward_media`. Android's glass doesn't carry its content, so the card's
    glass and content fade together as one view in JavaScript (`FadesTogether` in `LookViews.tsx`), the native plate
    switching off once the fade lands.
- **Settings › Picture in Picture:** Keep playing in the background (on), Mini player (on), Show in every space (off;
  shown with spaces, the Mac's Keep Playing now across profiles) and Skip length (10, 15 or 30 s, 15), each with one
  short footer line and no section headers (the owner's "too much text keep it simple", #4845). A demo session (`-ArdiaDemo`) keeps its database in memory, so
  these reset on relaunch there. Each change is saved at once and sent to the engine (`pages.setMediaSettings`), which keeps a
  copy in its defaults for launch and re-bakes the page script; telemetry is in the table above.

#### Seeing a change on an iPhone simulator, beside main's SwiftUI app

Watch your own frames before you hand a change on. The loop, for any agent:

1. **Build.** `apps/phone/scripts/build-sim-app <name> [--commit REV] [--lab on|off]` makes `/tmp/ardia-phone/<name>.app`
   (Release, simulator, lab on unless `--lab off`, which bundles the JavaScript as a release build does) and
   `<name>.txt` beside it.
   - The JavaScript is bundled from a `git archive` export of REV (default HEAD), never the working tree.
   - The native app is built from the working tree once and cached under a hash of its inputs (`apps/phone/ios`
     with its Podfile.lock, `packages/phone/ios`, ArdiaKit, `app.json`, the module config, the lockfile, `patches`).
   - When those didn't change, only the bundle is rebuilt into a copy of the cached app, which is then re-signed ad
     hoc: about 25 seconds, against about 2 to 2.5 minutes for a full native build (504a9db41).
   - The Pods' `hermesc` is cached beside the app, so a fresh worktree with no `Pods` reuses the cached build too
     (#5757). It is stamped with the native hash it was copied for. A cache whose stamp is missing or older (made, or
     rebuilt, by an earlier `build-sim-app`) gets its copy on the next run from a worktree whose `Pods` match
     `Podfile.lock`.
   - When `packages/phone/ios` gained or lost a Swift file since the last `pod install`, it runs `pod install` under
     the pod lock first (`apps/phone/scripts/pod-sources-current`): the Pods project lists the pod's files by name, and
     a deleted file failed the build with "Build input file cannot be found" (#4751).
   - It refuses below 4 GB free, below 6 GB when the native app is rebuilt over its cached build products, and below 10 GB when it is built from nothing; it runs one at a time and cleans its own scratch.
   - The `.txt` carries the commit, dirty, the bundle source, the native state, whether the native app was built or
     reused, and the bundle's sha256. The app logs the same at launch as `ARDIA build <commit> dirty: … from the …;
     native …`.
2. **Simulator.** In T3, `device_open` with host `simlock` and an id like `simlock:ios:iPhone 17 Pro` leases a booted
   simulator and returns its `agent-device` command; every tap, screenshot and launch goes through that command. The
   lease is wiped when it ends: close it with `device_close` (`shutdown: true`). Its udid, for `simctl`'s logs and
   recordings: `xcrun simctl --set ~/.simlock/devices/ios list devices booted`.
3. **Install and launch,** from the repo root (the lease accepts installs only from this checkout):
   `<agent-device> install com.ardia.browser.ios /tmp/ardia-phone/<name>.app`, then
   `<agent-device> open com.ardia.browser.ios --relaunch --launch-args -ArdiaDemo --launch-args YES`. Add
   `--launch-args -BrowseDeck --launch-args YES` to open on the deck. Confirm the build:
   `xcrun simctl --set ~/.simlock/devices/ios spawn <udid> log show --last 2m --style compact --predicate 'eventMessage CONTAINS "ARDIA build"'`.
4. **Record.** Start `xcrun simctl --set ~/.simlock/devices/ios io <udid> recordVideo --codec h264 --force run.mp4` in
   the background, act through `agent-device`, then `kill -INT` the recorder; `agent-device record` comes back empty
   under load, and on a simulator it records at 30 fps (33 ms frames, #4751 round 3), too coarse for motion timings:
   use it for scenario films and `recordVideo` for anything measured. A still at device resolution: `<agent-device> screenshot shot.png --pixel-density 3` (3 px = 1 pt).
5. **Frames.**
   - Find the event by frame difference: `ffmpeg -i run.mp4 -vf "fps=60,scale=201:437,signalstats,metadata=print:key=lavfi.signalstats.YDIF" -f null - 2>&1 | grep YDIF`.
   - Pull 60 fps frames: `ffmpeg -i run.mp4 -vf fps=60 frames/f%04d.png`.
   - Or a sheet: `-vf "fps=60,select='between(n,START,END)',scale=134:291,tile=18x2" -frames:v 1 sheet.png`.
   - Measure positions, sizes and opacity from the pixels, not by eye.
   - Time motion over a page that moves every frame (a `requestAnimationFrame` box is enough). Over a still screen
     `recordVideo` stops writing frames, gaps of up to 0.75 s in one #4751 run, so a 180 ms fade landed in one or two
     frames and read as a pop; over a moving page the same build had no gaps and a 9-frame fade. Check the frame
     times with `ffprobe -show_frames -select_streams v -show_entries frame=pts_time` before trusting a count.
6. **Main's SwiftUI app,** the reference for the iPhone redesign.
   - It has the same bundle id, so uninstall one app before installing the other
     (`xcrun simctl --set ~/.simlock/devices/ios uninstall <udid> com.ardia.browser.ios`).
   - The pinned Release build is `~/Developer/ardia-phone-references/swiftui-main.app` (linked from
     `/tmp/ardia-phone/swiftui-main.app`), with `swiftui-main.txt` saying from which commit. To make a fresh one from
     any commit of main (about 50 s), run `apps/phone/scripts/rebuild-swiftui-reference <commit>`: it builds that
     commit's `apps/ios` from a `git archive` export and signs it ad hoc, never with `CODE_SIGNING_ALLOWED=NO`.
     The ad hoc build carries simulated entitlements
     (`application-identifier` `FAKETEAMID.com.ardia.browser.ios` and the app group), the same as `build-sim-app`'s
     Expo builds. Without them the app has no Keychain: Sync With Mac stops at "Couldn't save the sync key in your
     Keychain", and an upgrade can't carry the key over. Check with
     `otool -l <app>/Ardia | grep -c 'sectname __entitlements'` (1).
   - Its launch arguments: `-ArdiaDemo YES`, `-ArdiaDeck deck`, `-ArdiaInterfaceStyle classic`,
     `-ArdiaColorScheme dark`, `-ArdiaOpenSheet history`, `-ArdiaSpace <syncId>` (all in `SettingsLaunchHooks.swift`).
   - Record both apps doing the same thing in the same state, light and dark, and compare the same crop.
7. **Traps.**
   - A fresh lease's first keyboard shows the "Type English and Hindi" tip over the keys. Press its Continue, which
     appears in a plain `snapshot` (not `snapshot -i`), before typing, or a Go press does nothing.
   - In zsh, `$var:a…` is a modifier; write `${var}:path`.
   - Simlock has leased one simulator to two agents at once: the screens agent's lease id and mine were the same
     (a537518c…), and our taps and launches crossed, which spoiled a memory reading. Before measuring, check the
     device id `device_open` returned against the other agents' lease ids, and the udid's device type against the
     model you asked for (`plutil -extract deviceType raw ~/.simlock/devices/ios/<udid>/device.plist`).
   - One model per agent, always the same: the iPhone agent leases only `simlock:ios:iPhone 17 Pro`, the screens agent only `simlock:ios:iPhone 18 Pro`, the coordinator only `simlock:ios:iPhone 17`; on Android the Android agent takes Pixel 8 and the screens agent Pixel 9. A refused lease means wait, never another model.
   - `refused: this agent-device is too old to use through a gateway; update it` from a command `device_open` just returned means the lease was dropped (its simulator is no longer booted, usually under a load spike), not that the tool is old: check `simctl --set ~/.simlock/devices/ios list devices booted`, then lease again.
   - Before the first install on a lease, print its udid and list its installed apps: a lease starts empty, so an app already there is someone's live session. Close the lease without touching it and tell the coordinator.
   - Why: Simlock has twice handed one simulator to two agents while both were active (a537518c…, then 97D6E59E… on 2026-11-16, where one agent's install wiped the other's connected test app).
   - Close Search is pressed by coordinate, above the panel (e.g. `press 200 120`), in both apps: a press by its ref
     taps the centre of its full-screen frame, which the panel covers, so it closes neither ours nor main's. That says
     nothing about VoiceOver, whose activate runs the dim's accessibility action (92e0f865c); that needs a device.

#### Speed against the SwiftUI app

The question is whether the Expo app is slower than the SwiftUI app it replaces on iPhone. The bar is main's SwiftUI
app, built Release for the same simulator (`/tmp/ardia-phone/swiftui-main.app`), against a Release `build-sim-app`
build of the Expo app from head.

Three runs so far: on Expo 54 / React Native 0.81 (first table), on Expo 58 / React Native 0.88 with Reanimated's
settled re-render on (second table), and on 0.88 with it off (third table, cfbdc5050's
`FORCE_REACT_RENDER_FOR_SETTLED_ANIMATIONS: false`). The third table is the current one.

Expo 54 / React Native 0.81: measured 2026-11-15 on one leased iPhone 17 Pro simulator (iOS 27), Expo at 5fbcd2308 and SwiftUI from main, at a
load under 10 and under `scripts/agent/locked perflab`. Each timed row is the median of five recordings, taken in
four rounds that alternate the apps. Times run from the first frame that changes to the last change before 0.5 s of
stillness. The recordings, frame scripts and pages are in `/tmp/ardia-phone-shots/iphone-agent-speed/`
(`rec/<app>-<measure>-<round><n>.mp4`, `analysis.json`).

| Measure | SwiftUI | Expo | Difference | Judgement | Simulator trust |
|---|---|---|---|---|---|
| App size on disk (simulator build) | 47.5 MB | 72.0 MB | +24.5 MB (+52%) | larger | Good for the difference; a device download is thinned and compressed. The extensions are equal (21 MB each); the gap is React Native and Hermes (16.9 MB of frameworks, a 5.5 MB bundle, a 2 MB larger binary). |
| Cold launch, first frame to settled | 395 ms | 410 ms | +15 ms (+4%) | level | Weak. The recording shows iOS's launch zoom over its cached launch snapshot, so it times iOS more than the app; the app's first own frame and a usable start page can't be told apart on video. Needs Instruments App Launch on a device. |
| Deck opening from a page, settled | 233 ms | 305 ms | +72 ms (+31%) | slower | Animation length and our own work carry over; GPU cost of the deck's glass and blur doesn't. SwiftUI's first change is the Tabs button's press, with motion 47 ms later; Expo shows no press and its first change is the motion. |
| Card opening from the deck, settled | 167 ms | 508 ms | +341 ms (3×) | slower | Carries over: the growth itself runs about 320 ms against SwiftUI's 167, and then the page jumps about 64 pt up and the bar appears at about 395 ms (the card's snapshot sits a status bar lower than the live page). Frames: `card-open-expo-frames.png`, `card-open-swiftui-frames.png`. |
| Search panel open to keyboard up and focused | 570 ms | 657 ms | +87 ms (+15%) | slower | Our part carries over; the keyboard's own animation is the simulator's. |
| Search submitted to the page's first paint (cached) | 112 ms | 95 ms | −17 ms | level | WebKit runs on the Mac's CPU; only the difference means anything. |
| Search submitted to settled | 515 ms | 382 ms | −133 ms (−26%) | faster | As above. |
| Tab swipe in the pager, settled (the 250 ms drag included) | 850 ms | 990 ms | +140 ms (+16%) | slower | The spring's length carries over. |
| Back and forward by edge swipe | cannot be measured | cannot be measured | | | agent-device's gestures can't start at the screen edge; needs a device. |
| Deck scrolling, frames over 34 ms per scripted swipe pair | 0 of 51–75 | 0 of 69–96 | none in either | level | Weak: simulator recordings are variable rate and not locked to the display, and the frame pacing is the Mac's. Hitches need Instruments Animation Hitches on a device. |
| Memory after nine tabs (app + WebKit) | 416 MB (154 + 263) | 387 MB (165 + 222) | −29 MB | level | The app process carries over roughly (Expo +11 MB). WebKit's content processes run 33 MB each in Expo and 40 MB in SwiftUI here, which a device's limits may not repeat. |
| Memory after a minute idle on the deck | 449 MB (185 + 264) | 388 MB (167 + 221) | −61 MB | lower | SwiftUI's app process grows 31 MB on the deck; Expo's 2 MB. As above for WebKit. |

What to fix before a device run, from these numbers:
- **Card opening** is the one real gap: three times as long, with a visible jump at the end. It is the screens
  agent's card handover.
- **Deck, search panel and pager** run 15–31% longer, which reads as the animations' set lengths and springs, not
  frame drops. Each is worth matching to SwiftUI's timing curve by curve.

Expo 58 / React Native 0.88: measured 2026-11-15, Expo at dc1bdecad (with the screens agent's main-token motion, 15c4af926,
and the card handover fix) against the same SwiftUI build, same simulator model, same method and pages, four
alternating rounds, five recordings per measure. The load stayed under 15 for rounds one to three; the last
SwiftUI round ended at 72, so its rows lean slow. Recordings and the analysis: `/tmp/ardia-phone-shots/iphone-agent-speed-088/`.

| Measure | SwiftUI | Expo 58 | Difference | Judgement | Against 0.81 |
|---|---|---|---|---|---|
| App size on disk (simulator build, `du -sk`) | 46.4 MB | 86.4 MB | +40.0 MB (+86%) | larger | Up from 72.0 MB: the app binary 29.1 MB (was 17.6; the new architecture's C++ and ExpoUI's SwiftUI link in statically), React Native's frameworks 20.2 MB (16.9), the bundle 5.4 MB, the extensions 21.0 MB as before |
| Cold launch, first frame to settled | 403 ms | 405 ms | +2 ms | level | level; still mostly iOS's launch zoom |
| Deck opening from a page, settled | 217 ms | 137 ms | −80 ms | faster | from +31%: the deck now runs main's arrive curve over 190 ms, which moves hard for 150 ms; main's spring has a longer tail |
| Card opening from the deck, settled | 172 ms | 293 ms | +121 ms (+70%) | slower | from 3×; the 64 pt jump is gone, and the bar's late arrival at about 290 ms is what remains |
| Search panel open to keyboard up and focused | 568 ms | 423 ms | −145 ms (−26%) | faster | from +15%: main's rise curve over 360 ms |
| Search submitted to the page's first paint (cached) | 130 ms | 83 ms | −47 ms | faster | as before, WebKit's own time |
| Search submitted to settled | 498 ms | 282 ms | −216 ms (−43%) | faster | |
| Tab swipe in the pager, settled (the 250 ms drag included) | 855 ms | 803 ms | −52 ms (−6%) | level | from +16%: main's 0.26/1 spring |
| Search panel's departure on Go: first change to the panel moving (773ee4ded, 3 runs each) | 285 ms (255–287) | 192 ms (178–192) | −93 ms | faster | was frozen 230–320 ms on 0.88 before MotionView; the screens agent's 50 ms strips show it gone by about 150 ms against main's 200 (`/tmp/ardia-phone-shots/lift-sim-58/`) |
| Back and forward by edge swipe | cannot be measured | cannot be measured | | | needs a device |
| Deck scrolling, frames over 34 ms per scripted swipe pair | 0 of 36–50 | 0 of 32–66 | none in either | level | weak on a simulator |
| Memory after nine tabs (app + WebKit) | 318 MB (124–129 + 189–194) | 360–415 MB (161–190 + 199–225) | +42 to +97 MB | higher | was lower on 0.81; the app process is 37–61 MB above SwiftUI's and WebKit 10–31 MB |
| Memory after a minute idle on the deck | 387–390 MB (186–189 + 201) | 356–401 MB (155–183 + 201–218) | −34 to +11 MB | level | |

Expo 58 / React Native 0.88 with Reanimated's settled re-render off: measured 2026-11-16 02:37–03:09, Expo's JS at
a987eb84b with native d82a2839d (Pods installed after cfbdc5050, so `RNReanimated.release.xcconfig` carries
`FORCE_REACT_RENDER_FOR_SETTLED_ANIMATIONS:false`), against the same SwiftUI build. Same simulator model, method and
nine pages, four alternating rounds, five recordings per measure, load 2 to 4 throughout, under the perflab lock.
Evidence: `/tmp/ardia-phone-shots/iphone-agent-speed-nf/`.

| Measure | SwiftUI | Expo 58 | Difference | Judgement | Against the second table |
|---|---|---|---|---|---|
| Cold launch, first frame to settled | 402 ms | 403 ms | +1 ms | level | level |
| Deck opening from a page, settled | 240 ms | 133 ms | −107 ms | faster | Expo level (137); main's 217 read low last time |
| Card opening from the deck, settled | 175 ms | 265 ms | +90 ms (+51%) | slower | Expo 28 ms faster than 293 |
| Card opening, re-timed 2026-11-16 at 996b1f307 (growth in MotionView, page mounted at the tap; 10 opens each, load 2.5–3.9) | 173 ms (163–180) | 195 ms (188–212) | +22 ms (+13%) | close, not level | from +90 ms; deck open in the same run 231 against 138 |
| Card opening, re-timed 2026-11-16 at 51c36153c (de35df77d's header and bar fading over the growing card; 10 opens each, load 2.4–3.5) | 172.5 ms (165–182) | 177 ms (175–193) | +4.5 ms | level | under a frame and inside main's own spread; deck open in the same run 237 against 137.5 |
| Search panel open to keyboard up and focused | 578 ms | 418 ms | −160 ms (−28%) | faster | level |
| Search submitted to settled | 512 ms | 298 ms | −214 ms (−42%) | faster | level |
| Tab swipe in the pager, settled (the 250 ms drag included) | 848 ms | 800 ms | −48 ms (−6%) | level | level |
| Deck scroll, frames over 34 ms | 0 in 5 | 0 in 5 | none in either | level | level |
| Memory after nine tabs (app + WebKit) | 381–405 MB (138–153 + 243–252) | 380 MB (171–172 + 208–209) | −25 to 0 MB | level | was higher; within the run-to-run noise either way |
| Memory after a minute idle on the deck | 430–434 MB (183–184 + 246–251) | 380–395 MB (179–183 + 201–212) | −35 to −54 MB | lower | |

**Card opening, frame by frame** (one recording each, `expo-handover.png` in the evidence folder): both cards grow
to full size over the same 170 ms. Main's address bar arrives during the growth, so its open ends there. Expo's card
lands with its rounded corners and a sliver of the deck at the edge, holds still for 75 ms, then the bar appears and
the corners go square in one change. That late hand-over is the whole remaining gap. Turning the settled re-render
off took 28 ms off it, and nothing else moved beyond the noise.

At 996b1f307 the hold is gone: Expo's open is one continuous change from the first frame (1.855 to 2.050 s in
`expo-card-a2.mp4`). Its card is still round-cornered with the deck at its edge at 2.030 s, and the bar arrives and
the corners square off in one step by 2.05 s. Main's deck bar instead fades into the page's bar during the growth, and
main is settled at 2.282 s, 174 ms after it starts. What's left is about one frame, from that step at the end
(`/tmp/ardia-phone-shots/iphone-agent-card-996b/`, `expo-tail.png` and `main-tail.png`).

What 0.88 leaves to fix, from these numbers:
- **Card opening is level** since 51c36153c: 177 ms against 172.5, 4.5 ms apart, under a frame. With that, every
  timed row in the iPhone table is level with main's app or faster. Starting the growth in the tap's own frame (MotionView's
  `from`) was tried and left out on iPhone: the page's readiness waits then ran to their 250 ms cap, and the page took
  over at about 300 ms.
- **Memory after nine tabs** is higher than SwiftUI's and higher than on 0.81. Hermes V1 and Reanimated 4.7 had a
  known memory regression before Expo 57.0.17; 58.0.25 should carry the fix. Worth a device check before the owner's
  phone, and an Instruments allocation trace of the app process.
- **Size** grew by 14 MB with the upgrade and ExpoUI; a device download is thinned and compressed, so measure the
  App Store Connect size when the internal build goes up.

**Memory split** (2026-11-16, 773ee4ded, nine local pages each, the two apps one after the other on the same
simulator, `footprint` and `vmmap --summary`):

| | App | WebKit | Total |
| --- | --- | --- | --- |
| Expo | 189 MB | 225 MB | 414 MB |
| Main | 158 MB | 260 MB | 418 MB |

These totals are level. Between runs, though, the same build moves by 30 to 70 MB: main's WebKit read 189–264 MB on
the same nine pages. So the 0.88 table's "higher" is within the noise, and the split is the useful part.

Inside the app process, dirty plus compressed:

| Region | Expo | Main | What it is |
| --- | --- | --- | --- |
| Malloc small | 78 MB | 51 MB | Native objects: React's Fabric trees and the views behind them, Expo's modules, Expo UI's hosting. About 28 MB of React Native and Expo that main doesn't have. |
| Untagged anonymous | 39 MB | none | Hermes V1's heap, the JavaScript state. |
| CG raster data | 27 MB | 27 MB | Decoded page pictures. The same, so the kept-mounted deck costs no more than main's. |
| Image IO | 13 MB | none | ImageIO's cache of decoded images behind React Native's Image. |
| WebKit's allocator in the app | 3 MB | 48 MB | WebKit's UI-process state. Main keeps far more of it in its own process. |
| Loaded code's data | 15 MB | 15 MB | The same. |

Two things stand out:
- **Each WebContent process** is 33 MB in Expo and 40 MB in main, about 35 MB less over nine pages.
- **What's plainly ours to release** is the Image IO cache: 13 MB of decoded copies of pictures that are already on
  screen as raster data. React Native's Image keeps them for reuse. A memory-warning or background purge, or drawing
  the deck's pictures without RN's image cache, would free most of it.
- **Hermes's 39 MB** is the cost of running JavaScript. It can be checked for growth with
  `HermesInternal.getInstrumentedStats()` over a long session, but not removed.
- **Neither Hermes V1's known regression** (fixed by Expo 57.0.17, and this is 58.0.25) nor Expo UI shows as a
  region of its own here.
- **The search panel's lift** no longer holds: with the departure in MotionView (773ee4ded) it starts at Go. The hold
  itself (the app's frames not reaching the screen while a new page view comes in) is still there underneath, so
  any other motion that overlaps a page arriving should run in Core Animation too.

The method:
- **Setup:**
  - Both apps on one leased iPhone 17 Pro simulator, iOS 27.
  - Fresh install and onboarding, then the same nine local pages (`http://localhost:8766/p1.html` … `p9.html`, each a coloured header and text, so the network doesn't vary).
- **Recording:** each measure recorded five times with `simctl io recordVideo`, the two apps alternating in rounds.
- **Reading the frames:** times come from the frames.
  - The first frame that changes is the touch's own response, such as the button's press.
  - The first large change is the result starting.
  - The settle is the last change before 0.5 s of stillness.
  - The touch itself isn't in a simulator recording.

What a simulator can say:
- **Carries over:** how long our own logic and JavaScript take, and how long an animation is set to run.
- **Doesn't carry over:**
  - GPU cost, including Liquid Glass and blur;
  - frame pacing at 120 Hz (the simulator draws at the Mac's rate);
  - touch-to-screen latency;
  - thermal throttling;
  - launch on real storage;
  - WebKit's content-process memory and the device's memory limits.

#### Speed at 30 and 100 tabs, lists and typing (ranked)

The six-row table above runs at nine tabs. This one widens it: 30 and 100 open tabs, 1,000 archived tabs and 3,000
History visits, typing in search, and opening and scrolling Archive and History. Measured 2026-11-16 on one leased
iPhone 17 Pro Max simulator (iOS 27.0), Expo builds from `build-sim-app` (lab on) beside main's SwiftUI build
(`/tmp/ardia-phone/swiftui-main.app`), the apps alternating round by round, under the perflab lock, rounds started only
below a load of 10. Each figure is a median of the opens in that session; ranges are in brackets.

How the state is made, so both apps hold the same tabs:
- Main's SwiftUI app opens nine local pages (`http://localhost:8777/p1.html` … `p9.html`) so its store and pictures are
  real, then `seed.py` clones its SwiftData rows to N open tabs (cycling the nine pictures), 1,000 archived tabs over 30
  days and 3,000 visits.
- SwiftUI opens that store once, and the Expo build is installed over it, so the upgrade import brings over the same tabs,
  archive, history and pictures.
- Each round restores those saved containers onto a fresh install (`restore_state`), and rewrites the Expo pictures'
  stored paths to the new container (see the note below).

Ranked by how much a person feels it, worst first:

| Rank | Interaction | SwiftUI | Expo before | Expo now | Commit |
|---|---|---|---|---|---|
| 1 | Archive open, 1,000 archived tabs: tap Archive in the deck's ··· menu to the sheet moving | 308 ms (277–337) | 1,354 ms (1,297–1,445) | **409 ms** (358–438) | this commit |
| 1 | Archive open, the same, to settled | 823 ms | 1,880 ms | **927 ms** | this commit |
| 2 | History open, 3,000 visits: tap History in the page menu to the sheet moving | ~800 ms | 963–1,288 ms | 675–790 ms | this commit (level) |
| 3 | History scroll, one flick at a time: frames over 34 ms (frames drawn) | 0.5, worst 34 ms (147) | 19.5, worst 88 ms (106) | **3.5**, worst 54 ms (133) | stepped window and pages |
| 4 | Archive scroll, one flick at a time: frames over 34 ms (frames drawn) | 3, worst 54 ms (140) | 10.5, worst 55 ms (124) | **7.5**, worst 48 ms (128) | stepped window and pages |
| – | Deck scroll, 30 tabs, two 300 ms drags: frames over 34 ms | 4–7, worst 48–58 ms | 0–5, worst 33–57 ms | | level, Expo smoother |
| – | Deck scroll, 100 tabs | 4–6, worst 52–58 ms | 0–3, worst 28–45 ms | | level, Expo smoother |
| – | Deck open, 30 / 100 tabs, motion ends | 205 ms (first movement +38–44 ms after the tap) | about 160 ms, moving in the tap's frame; a faint fade lasts to 237–245 ms | | level |
| – | Card open, 30 / 100 tabs | 171 / 168 ms | 191 / 188 ms | | about a frame slower, as at nine tabs |
| – | Closing a tab by flick, 30 / 100 tabs | 643 / 648 ms to still | 556 / 553 ms | | level |
| – | Cold launch, first frame to settled, 30 / 100 tabs | 409 / 411 ms | 409 / 409 ms | | level (iOS's zoom; see the first table) |
| – | Typing in search, one letter: the letter and the new suggestion rows | same frame | same frame | | level |
| – | Search panel open from a page, to settled, against main at e945077b6 (#2010's growing pill), 2026-11-16 19:18–19:33 | 393 ms (383–557) | 410 ms (382–417) | | level; Expo is the old search motion (JS at 82888f79f on native from 3e5ae048c), not the uncommitted native stage |
| – | Search submitted (Go) to the page's first paint, same session | 143 ms (58–287) | 98 ms (65–367) | | faster; WebKit's own time on the Mac's CPU |
| – | Search submitted to settled, same session | 332 ms (282–530) | 328 ms (263–997) | | level |
| – | Search panel open from a page, tap to settled, against main at e945077b6 with the native stage (e4b1e1739's stage-7), 2026-11-16 21:50, iPhone 18 Pro, still pages on loopback, ten each in alternating rounds, load 4–5 | 537.5 ms (458–558); first movement 150 ms after the tap | **435 ms** (423–540); first movement 54 ms | | faster |
| – | Search submitted (Go) to settled, same session | 315 ms (295–485) | **333 ms** (313–942; two first-of-round outliers) | | level |
| – | Memory after the round (app process only) | 73 MB | 81–93 MB | | Expo +8 to +20 MB |

What was found, and what the fix does (this commit):
- **Archive** spent its open on three things, measured with `sample` on the app process at 1 ms:
  - every day section's `List.ForEach` started with an 11-row window (Expo UI's default overscan of 10), off screen or
    not, so 30 days of archive mounted about 330 rows before the sheet moved; the JavaScript side took 367 ms and the
    main thread 312 ms to mount them;
  - each row built a new date formatter (`toLocaleTimeString`), 83 ms over those rows;
  - presenting the sheet for the first time after a launch: Expo UI's SwiftUI frame (navigation stack, toolbar, list) is
    built then, and a variant bisect put that at about 260 ms on its own against 90 ms for a sheet holding one `Text`.
  The fix: sections that start below the first screenful render one row until they appear, and those sections and the
  Options menu's items wait until the list has appeared; one cached time formatter (`clockTime`); the archive is read
  while the ··· menu is open (`prepareArchive`, iPhone only), and the sheet skips its own read when that one is under
  2 s old; and once a launch, a second after the deck shows, the same SwiftUI frame is built once off screen for 0.7 s,
  so the first real open costs what a second open does.
  Step by step, in the same session (sheet moving, medians): HEAD 1,320 ms; the windows, formatter, staging and the
  prepared read 776 ms; with the warm-up at menu open 352 ms; with it at deck idle, as shipped, 409 ms against main's
  308 ms. What is left, about 100 ms, is the part of the frame build the warm-up doesn't reach.
- **The menu was not the cause.** A probe build timed the native menu's selection, JavaScript receiving it (14–18 ms
  later), the list drawn (82–144 ms) and the sheet's view controller appearing; opening the sheet from a deck script with
  no menu at all showed the same wait. The ··· menu itself still opens in 268–278 ms in both builds: warming while it
  opened delayed it by 150–200 ms, which is why the warm-up runs at deck idle instead and gives up about 60 ms of the 352.
- **History** uses the same day-section windows and formatter, so it gets the first two parts. It is level with main:
  both apps wait for the page menu to close before the sheet rises, about 0.8 s from the tap in main and 0.68–0.79 s in
  Expo. Expo's difference is what happens meanwhile: main closes its menu at once, Expo holds it until the sheet starts.

Scrolling, what was found and what the stepped window and the pages do:
- Three flicks in a row overstate both apps: `agent-device` takes an XCTest accessibility snapshot for each gesture,
  and the next one lands while the last flick is still gliding (873 of 1,963 ms of the main thread in one History
  sample). One flick per recording, 2.2 s apart, keeps it out; the rows above are measured that way.
- What is left is SwiftUI rebuilding the list: whenever Expo UI's row window moves (every row, while scrolling),
  `UpdateCollectionViewListCoordinator` walks every row of every day (`ForEachList.applyNodes`,
  `SectionAccumulator.formResult`), about 3,000 rows in History. The favicon arriving was not it: JavaScript was 61 ms
  of a five-second sample.
- The fix: on iPhone, Metro gives Expo UI's recycling hook `src/lib/steppedWindow.ts` in place of its
  `recycling/window`, which moves the window in steps of the overscan (ten rows) instead of one, so a flick causes a
  tenth of the rebuilds; and both lists show whole days up to 200 rows, adding the next 200 when the last day shown
  appears, so each rebuild walks a few hundred rows instead of thousands. The stepped window alone took History from
  19.5 to 12 long frames a flick; with the pages, 3.5. A 100-row page was worse (8.5): each extension is itself a
  rebuild.
- Archive gained less (10.5 to 7.5); its rows sit in native `Section`s, and what is left there is not yet found.

Left, and the next step for each (2026-11-16, the screens agent took these over from the speed agent):
- Archive and History scroll, re-measured 2026-11-16 21:40 on the iPhone 18 Pro with the lab's `-ArdiaDemoScale 1000`
  (1,004 archived tabs, 3,007 visits over 30 days; the demo seed now writes them, so any leased device can be seeded),
  one 150 ms flick a recording, load 4–8: Archive 5 long frames a flick (4, 5, 7, 5; worst 49 ms), History 4.5 (3, 6, 1,
  12; worst 44 ms). Main wasn't re-measured in this session (its demo seed has a handful of rows); its figures above
  are the speed agent's 3 and 0.5. A `sample` of the app across one History flick found the main thread mostly in the
  test driver's own work: about 39% of it building XCTest's accessibility snapshot for the gesture command
  (`XCTElementSnapshotRequest`, `_accessibilityUserTestingSnapshotWithOptions:`), against about 6% in Core Animation's
  commit and 4% in the list's collection-view layout. So these counts are measured through the driver, and the
  driver's cost grows with the accessibility tree: our History row exposes seven nodes (cell, container, button,
  title, a device badge's container and image, detail) where main's exposes five (cell, container, button, title,
  detail). The next step is a flick that doesn't snapshot (or one timed from the app's own frame callback) to separate
  the list's real long frames from the driver's, before changing the rows; flattening the device badge into the detail
  text, as main's is, would also cut two views a row.
- Archive open, about 100 ms behind main (409 against 308 ms to the sheet moving). What is left is the part of Expo UI's
  first SwiftUI frame build the deck-idle warm-up doesn't reach. The next step is warming the sheet's toolbar and
  search field as well as its list, and timing the ··· menu again, since warming at menu open delayed the menu by
  150–200 ms.

The deck as one piece (`ContainedDeck`, the Android agent's container that moves by one transform) was tried on iPhone
and left off: at 100 tabs, four drags spent 81–117 ms of the main thread in Reanimated worklets with the current deck
and 74–123 ms with the container, and neither dropped a frame on the simulator. The per-card cost that shows on
Android's F4 doesn't show on the Mac's CPU; it needs a real iPhone to decide.

The search rows above are against the SwiftUI reference at e945077b6 (`/Users/shivam-mini/Developer/ardia-phone-references/swiftui-main.app`),
30 open tabs, two rounds each with the apps alternating, five opens and five submits a round to
`http://localhost:8777/p2.html` … `p6.html`. The rest of this table was against the reference at a6ab64311
(`swiftui-main-a6ab64311.app`). `sample` attached to the app stops `simctl io recordVideo` from starting ("Host
recording is already in progress"), so recordings and samples are separate runs.

To watch on the dashboard: `list_sheets_late` in `usage_counts` counts Archive or History sheets whose rows were drawn
more than 400 ms after they were asked for; it should be near zero, and a rise means the open is again doing its
mounting before the sheet moves. `list_pages_added` counts each time a list added its next 200 rows: how often
people scroll that far, which says whether the page size is felt. Smoothness itself can't be counted from the app: the
frames that drop are the main thread's, which JavaScript doesn't see.

Found on the way, not speed:
- The Expo app stores each tab's picture as an absolute `file://` path inside its own data container. That folder's name
  changes when the app is reinstalled or restored from a backup, and the deck then shows placeholder faces for every
  tab. Storing the file name and resolving it against the container at read time would survive that.
- The upgrade import refused a SwiftData store with no `-wal` file beside it ("Couldn't Bring Over Your Tabs"). A store
  main's app has opened always has one, so only a store written by a tool hits it.

What a simulator can't show here: the 120 Hz pacing of the list scrolls, touch-to-screen delay, and how much slower a
phone's CPU makes Expo UI's frame build; the Archive's 260 ms frame on the Mac's CPU could be several times that on the
oldest iPhone that runs iOS 26.

Traps for anyone repeating this:
- A Simlock lease ends after about an hour (13:30, 14:32, 15:34, 16:37 here) whatever the load; its `agent-device` then
  says "too old to use through a gateway". Lease again; it comes back as the same, wiped simulator.
- A background job started from the Bash tool stops after two hours, the local page server with it.
- `xctrace` can't see Simlock's device set; `sample <pid>` on the simulator's app process works and is symbolised.

#### The instant pass (2026-11-23)

The owner found the iPhone app "taped together": touches that waited, chrome that caught up late, and glass that flashed.
This pass, on branch `t3/improve-iphone-performance`, went through five review rounds with GPT 6.2 Sol, which scored it 5, 6, 7, 7 and 7.5.
The one blocker left after round five, a picture held over a live page, is fixed in 4d6467000.

Measured on one iPhone 17 Pro simulator (iOS 27, Release, lab build) on the Mac. The baseline is main at 0de7c551a and
the head is 3c4db2ed3. A scripted flow taps through the same steps on the demo tabs: deck, card, page menu, Find,
search, Go, bar swipes, new tab and cancel. The flow is recorded with `agent-device record` and the touch times come from
its gesture telemetry. The video clock is aligned to the host clock by two status-bar time overrides, and steps are read
by frame difference. Each figure is the median of three runs. The "first" figures include 20–100 ms of XCTest tap
injection, so the lab lines inside the app are the precise ones.

| Step | First change | Settled | Longest frame gap |
| --- | --- | --- | --- |
| Tabs → deck | 193 → 11 ms | 456 → 384 ms | 122 → 62 ms |
| Card → page | 51 → 62 ms | 319 → 327 ms | 113 → 58 ms |
| ··· → page menu | 319 → 210 ms | 834 → 732 ms | 73 → 75 ms |
| Find on Page | 41 → 135 ms | 952 → 644 ms | 192 → 83 ms |
| Close Find | 211 → 176 ms | 441 → 413 ms | 48 → 43 ms |
| Address → search | 229 → 209 ms | 690 → 659 ms | 72 → 50 ms |
| Go (search submitted) | 73 → 93 ms | 413 → 297 ms | 27 → 32 ms |
| Bar swipe → next tab | 10 → 31 ms | 643 → 454 ms | 228 → 35 ms |
| Bar swipe → previous tab | 22 → 27 ms | 749 → 526 ms | 193 → 58 ms |
| + → new tab | 195 → 193 ms | 649 → 639 ms | 63 → 33 ms |
| Cancel search | 4 → 6 ms | 424 → 201 ms | 232 → 18 ms |

In-app lab lines at the head:
- **Page menu:** press to rendered 7–9 ms, to appeared 82–98 ms.
- **Warm search:** press to present 12–17 ms, to presented 57–81 ms.
- **Find:** press to navigator visible ~49 ms, keyboard shown ~187 ms.
- **New Tab cancel:** the morph lands at ~295 ms, and the bar's capsule glass takes over as it arrives.

`PAGELAB menu`, `PAGELAB search` and `PAGELAB find` print these phases in lab builds. `PAGELAB glass` and `PAGELAB stage`
trace glass visibility and the search stage during a close.

#### Page menu, Site Settings and the deck menu (#4529, 2026-11-27)

Both phones, every look (the iPhone's system sheet and its drawn fallback, Android's default and Material You, the
docked Material menu, Duo):
- The header shows the exact HTTP or HTTPS address, falling back to the page title for other URLs (#6248).
  In `PageMenuWords` it is one line: the host in semibold, then the path in the secondary colour, cut at the end so
  the host always shows (`addressParts`). At accessibility text sizes it moves below the buttons. VoiceOver reads the
  full address. Elsewhere addresses wrap without ellipsis and scroll inside the header when they exceed its line limit. Tapping still
  opens address editing; temporary feedback such as Copied takes priority. Switching from Glass to Material
  resets the search tray's prefill policy so editing keeps the address without restarting the app.
- Site Settings in the page menu (owner, 2026-11-28) starts with the site: its host, Content Blockers (the page
  menu's own switch, `setBlockersOn`), Night Shade, Page Zoom, Desktop Site and, outside private tabs, a switch for each of camera, microphone and location the site holds (off revokes it). A grant belongs to the
  page when their origins match (`siteOrigin` in `lib/siteOrigin.ts`: scheme, host and non-default port, so
  `www.` and ports count, two ports on one host stay apart, and Android's `https://host/` form matches).
  The page holds only that site's settings, with no other site's data and no All Site Settings row (owner,
  2026-12-13; this replaces 2026-12-12's All Site Settings row). The every-site settings stay in Settings › Site
  settings, reached through Settings as usual: Content blocking with Filter Lists and Trusted Sites, the Night Shade
  default, Swipe to Navigate, Collapse Bottom Bar and every site's permissions. It is offered only on a web page
  (`menuPage: "siteSettings"`, `openSiteSettings`).
  On iPhone the page replaces the menu's content in the same sheet, with no sideways push (owner, 2026-12-12: no
  slide from the right; this replaces 2026-12-07's push inside the sheet's `NavigationStack`). The sheet's pathless
  `NavigationStack` shows either the menu's rows, with its navigation bar hidden (`navigationBarHidden`, an `ardia.`
  modifier in `SettingsUIModule.swift`), or the site page, a SwiftUI `Form` (`SystemSitePage.tsx`) with the site's
  host as an inline title, a toolbar Back (`chevron.left`, `topBarLeading`) that returns to the menu, system
  `Toggle`s, and a system `Stepper` for Page Zoom (one adjustable element whose value reads the percentage; the
  percentage beside it resets to 100%). Which one shows follows `menuPage` (`openSiteSettings` opens it; Back calls
  `closeMenuSubpageFromNative`, which applies only to the presentation that sent it). A URL change in the same tab
  returns the sheet to the menu. The site page opens at the medium detent where available and can expand to
  the large detent. Back restores the menu's height. The Form's corners and insets are the system's own.
  As before #7744, the page lists only this site's permissions; every site's grants stay in Settings › Site settings.
  Earlier versions were dropped: a drawn card that rose over the dimmed menu with a drawn Back (2026-11-28 to
  2026-12-07), a push inside the sheet's `NavigationStack` (2026-12-07 to 2026-12-12), swapping the menu sheet's
  content to Settings at the large stop, and a second SwiftUI sheet presented from the menu's (a sheet on a sheet).
  Android's drawn sheet cross-fades to the same page, and its back returns to the menu. Its floating card fits the
  page's measured height, as it fits the menu's rows, so a short page ends with the card instead of leaving the full
  sheet blank below it; a page taller than the screen stops at the safe top and scrolls. Once the card has hidden it
  returns to the menu, so a reopen never swaps the page and the card's height in the commit that starts its spring.
- The menu's own rows follow the concentric rule on iPhone (owner, 2026-11-30 and 2026-12-07: every corner concentric
  with the sheet's, every gap equal to the 12 pt inset). The capsule's top corners are the sheet's 38 pt less the 12 pt
  inset, and the row card's bottom corners are the floating sheet's (the screen's corner radius less the sheet's 8 pt
  float) less the inset (`SYSTEM_MENU_EDGES` in `SystemPageMenu.tsx`, passed to `PageMenuWords` as `edges`). The
  sheet's height detent is the rows' height less the bottom safe-area inset (`menuDetents`), because the system sheet
  adds that inset below a height detent; the rows now end one 12 pt inset above the sheet's bottom, as the card does,
  instead of about 45 pt above it. When the rows are taller than the window less its top and bottom insets (landscape),
  the sheet stops at its tallest and the rows keep the bottom inset, so the last row scrolls clear of the home
  indicator. The sheet is painted in the menu's fill (`presentationBackground`), and the fill runs under the landscape
  side insets with the rows padded by the larger of them, so no band of the sheet's own background shows beside the
  rows. The four action tiles are a fixed 56 pt tall (`pageMenuCards.tileHeight`) with a 26 pt glyph and 12 pt corners
  in portrait and landscape, so a wide sheet gets wide, short tiles instead of tiles as tall as they are wide, on every
  page menu look; tiles that wrap at large text keep growing with their captions. The gap between the capsule, the tiles and the row card, and between tiles, is the same 12 pt as the inset
  (`pageMenuCards.sectionGap`, `tileGap`). Content Blockers (the site's ads, trackers and cookie banners together) is a system SwiftUI `Toggle` hosted in the row
  (`Host` with `labelsHidden`, the row's words hidden from VoiceOver so the switch reads as one element). It and
  Desktop Site close the menu because they reload the page, as Safari's Request Desktop Website does; Night Shade,
  Page Zoom and every other Site Settings row keep it open.
- Page Zoom, Night Shade and Desktop Site left the page menu for a section of Site Settings titled with the site's host
  (`ThisSite.tsx`, `ExpoThisSite`), shown only when Site Settings comes from the page menu on a web page.
- History, Bookmarks and Downloads left the page menu. The deck's ⋯ menu reads Spaces, History, Bookmarks, Downloads,
  Settings with no dividers on iPhone (owner, 2026-11-28: five rows need no lines); Duo's sidebar menu is the same list
  with Archive first (`deckMoreMenuItems`). Material You keeps its three Expressive groups. New Incognito Tab and Reopen Closed Tab
  were already in the + button's touch-and-hold menu; Close All Tabs joins them there, under a divider, when there are
  tabs (`plusMenuItems`; on Duo the sidebar's New Tab row takes the same touch and hold). The Incognito switch's own
  touch and hold still closes the Incognito tabs.
- The page menu's library-in-sheet path (`openLibraryInMenu`) is gone with the rows that used it.

#### Spaces before Incognito in the deck (#4551, 2026-11-27)

A tester on Discord: once a tab is open there were four ways into Incognito (the deck's bottom-left switch, the +
button's touch-and-hold menu, the search panel's eyes, a search row's touch and hold) and one, hidden, way to Spaces
(the deck's `···`). With no tabs, Spaces is the start page's bottom-left button.
- With sync on, the deck's bottom-left button is now Spaces: the start page's laptop button on the same 48-point
  glass, opening the Spaces sheet (`openSpacesFromDeck`, `deck_spaces_button_taps`), so Spaces keeps its bottom-left
  place once tabs are open, as the original look's deck bar already had it. The pull from a page into the deck
  cross-fades the bar's tabs circle into the laptop instead of the eyes (`DeckLeadingGlyph`), so the bar still lands
  on the button that is there. Long space names truncate beside the two header circles (`SpaceTitle`'s `truncates`), keeping the chevron inside.
- The Incognito switch then sits in the header, a 44-point circle beside the `···`, where main's SwiftUI deck has its
  Incognito pill. Its tap, its hint and its touch and hold (Close Incognito Tabs) are unchanged, and the deck's
  entrance takes an early touch on either as before (`DeckHitTarget` `privacy`, and `sheet` for Spaces).
  On iPhone the hold belongs to the native menu, so letting go no longer also flips the switch underneath it
  (the switch now takes the hold and ignores it, as the `+` does; the flip was seen on the simulator on main and on
  this branch before the fix). VoiceOver's Close Incognito Tabs action on the switch asks the same confirmation.
- With sync off there are no spaces to show, and the deck is as before: the switch is the bottom-left button. Spaces
  stays in the `···` menu. Either Duo keeps its own deck (#4623): no header, the switch in the strip and the space
  switcher in the bar row, so nothing there moves. One rule decides it for the deck and the pull: sync on and no
  strip (`incognitoInHeader` in `lib/bottomBarSpan.ts`). Both phones' redesigned look; Material You's deck is unchanged.

#### Android's page menu and Site Settings (2026-11-25)

In Android's default look, the page menu built its rows on the press. The sheet opened at half height, which hid Site
Settings and Library until a drag. Site Settings then waited for the menu's close spring or its 900 ms fallback.

`WarmPageMenuHost` mounts one hidden menu for the current tab after the page first goes quiet. The hidden menu retains
its rows, suppresses effects and focus, and skips model changes while a page loads or its blocked-request count changes.
The sheet matches the iPhone's system sheet (iOS 26 and later), measured on an iPhone 18 Pro: it rests at the medium stop as a
floating card, 8 dp in from the sides and bottom, 51.56% of the screen tall, with 50 dp bottom corners and a 60 by 4 dp
handle 6 dp from its top, and drags up into the full sheet at the safe top. The card is the full sheet scaled by
(width − 16) / width about its bottom edge, as on iPhone, and the clip window, corners and scale move only by transforms,
so opening and dragging add no layout pass. `Sheet`'s `floating` mode carries it, and only this menu uses it.
Reopening resets the scroll position. Android offers Print as a row and opens Share and Library in separate sheets.

Site Settings opens inside the menu's own sheet since #4529 (below), so nothing waits for the menu to leave. Every menu exit carries its opening token so a delayed exit cannot run a newer menu's follow-up. The
drawn menu limits Fabric catch-up callbacks to one per 60 ms of motion and still commits after the motion stops.

On tab return, the deck releases its ownership of the Liquid DOM bar on the UI thread and acknowledges that release on
JS. Both sides carry the current handoff number, so an old callback cannot hide the page's glass or clear a newer pull's
ownership. To check it on Android, switch from one distinctive page to another and pick the first tab in the deck. The
three glass plates should resolve against the returning page as the card gives up control.

`PAGELAB menu rendered` and `appeared` cover the drawn sheet. `siteSettingsPressed` and `siteSettingsOpened` time the
handoff in the same menu run. Watch `site_settings_sheet_expanded` fall to Material You only and monitor existing deck
pull and tab swipe timing.

What changed, by area:
- **Touch and motion:**
  - Reanimated's iOS fast path for worklet styles is on.
  - Presses dim on the UI thread, and over glass only the glyph dims.
  - The bar folds in the scroll's own commit.
  - One settle spring, one glass fade and one page↔card move are shared.
  - Native glass animates hiding as well as showing.
- **Menus and sheets:**
  - The page menu stays mounted and opens with its switches already read. Its follow-ups are bound to the opening, tab and URL, and Find starts as the sheet leaves.
  - History, Bookmarks and Downloads open inside the menu's sheet.
  - The `@expo/ui` BottomSheet patch adds `keepsContentMounted` and an immutable item per showing.
- **Search:**
  - It presents in one commit, with no source rebuild on the press and no reveal hold.
  - The keyboard height is predicted only for the Search field in its own window.
  - A cancel hands the morph's glass to the bar as it arrives.
- **Pages:**
  - Quiet pictures use async `takeSnapshot` after a native scroll-settled event, instead of a 2 s poll.
  - iPhone reports page draws, so bar swipes land early as on Android (#3411).
  - Covers are handed over by id and lift when the current document draws.
- **Data:**
  - SQLite runs `synchronous=NORMAL` after import.
  - Tab writes go through one ordered queue, which Clear Archive and restore share.
  - Snapshot files are ordered by process and ticket, and private pictures are kept per session.

Telemetry to watch:
- `page_covers_capped` against `tabs_bar_swiped` on iPhone: a rise means the paint probe stopped certifying arrivals.
- `tab_writes_stalled` should stay near zero.
- `search_opens_cold` shows how often the first search has no remembered rows.

Open, from the round-five review: sheet replacement during a swipe-down, Find across a same-URL reload, back-forward
cache identity for paint proof, keyboard geometry with two scenes, Unicode case in archive search, and cold Search with a
large History. All of these need a real iPhone: touch-to-screen latency, 120 Hz hitches and Find's keyboard.

#### The keyboard warm-up (#4708)

The first time anything takes focus in a launch, UIKit sets the keyboard up: the keyboard window, input modes and layout. On the simulator that held the first search open for about 110 ms of a 170 ms frame, with the Search field alone over the page. Later opens don't pay it.

`FirstKeyboardWarmUp` in `SearchTray.tsx` asks `KeyboardWarmUp.attempt()` (`packages/phone/ios/KeyboardWarmUp.swift`) to do that work at an idle moment after launch. On the main thread, a hidden 1 pt `UITextField` in the main window takes focus and resigns in the same call. Nothing is drawn.

It skips, and JavaScript tries again 1.5 s later (six tries from 2.5 s after launch, then it gives up), when:
- anything holds focus. UIKit is asked directly, with a nil-targeted action that reaches the first responder in any window (a page's form in WebKit included), and every window's views are checked as well;
- the app isn't active, or the key window isn't the main window;
- a finger is down, or was lifted less than a second ago. A passive recognizer on the main window counts touches and never claims them; it is attached when the scene first becomes active, and until it is, the warm-up reports `notWatching` and waits. WebKit focuses a tapped form field a moment after the touch ends, so without the quiet second the warm-up could land in that gap;
- something is scrolling: the run loop is tracking, or any scroll view in the app's windows is dragging or decelerating (a fling coasts on after the finger lifts), the pages' WebKit scroll views and React Native's included;
- a view controller is presented or mid-transition;
- something of the app's own is over the page: search, the page menu (the redesigned one is drawn in the view tree, not presented), Find, the reader, Library, Settings, onboarding, a sheet, or the deck (`overlay`, decided in JavaScript from `pageCovered()`, `findOpen` and the deck surface).

The touch watcher is removed once the warm-up succeeds, gives up after six tries, or its component unmounts.

Lab builds print `PAGELAB search warm keyboard <outcome> [<ms>] attempt <n>`, where `<ms>` is the main-thread time of the warm-up itself.

It runs on every device that takes the staged search panel, an iPad running the iPhone build in compatibility mode included. That is on purpose: the iPhone app there pays the same first-focus cost.

#### Measuring speed on a real iPhone

What it needs, for a yes or no:

1. **The build.** A development-signed Release build of the Expo app, made with Xcode from `apps/phone/ios/Ardia.xcworkspace` (Release, a device destination).
   - Development signing keeps it debuggable, so Instruments can profile it. A TestFlight build can't be profiled that way.
   - It can't sit beside the TestFlight SwiftUI app as things are: both are `com.ardia.browser.ios`, with extensions `com.ardia.browser.ios.share`, `.open` and `.widgets`, and the app group `group.com.ardia.browser.ios`. Installing it replaces the SwiftUI app and its data on that phone.
   - The cleaner way is a second bundle id for measurement only: `com.ardia.browser.ios.measure`, built without the three extensions and the app group. Then both apps sit side by side and nothing of the owner's is touched. That's a build-setting change on our side, plus the signing below.
2. **The signing,** all the owner's to do (agents never touch the Apple developer account, certificates, profiles or the device list).
   - Register the phone's UDID in team U5L5T3NGVV's devices, or let Xcode do it while signed in as a team member with automatic signing, which is what the projects use (`CODE_SIGN_STYLE = Automatic`).
   - Let Xcode create a development certificate and profile for the bundle id. For the measurement id, that means an App ID `com.ardia.browser.ios.measure`, with no capabilities beyond the defaults if it's built without the app group.
   - On the phone, turn on Developer Mode (Settings › Privacy & Security › Developer Mode) and trust the Mac.
3. **The devices.**
   - The oldest iPhone that runs iOS 26 (the deployment target is iOS 26.0 in both apps). It shows the worst case for JavaScript, glass and memory.
   - A current one, with 120 Hz ProMotion, for frame pacing.
   - Which phones he has is his to say.
4. **The Mac.** This Mac, with Xcode 27.1, over a cable for the first pairing, then over the same network.
5. **The tools.**
   - Instruments' **App Launch** template (or `xcrun xctrace record --template 'App Launch' --device <udid> --launch -- com.ardia.browser.ios.measure`) for cold and warm launch.
   - **Animation Hitches** for the deck, the card opening, the tab swipe and scrolling: hitch time ratio and long frames, at 120 Hz.
   - **Time Profiler** for where JavaScript and native time goes.
   - **Allocations** and the VM Tracker for memory, with the WebKit processes counted.
   - Touch-to-screen latency: the phone's own screen recording at 60 fps shows the result but not the touch. A 240 fps slow-motion film of the phone, taken with another phone, shows both the finger and the frame.
   - MetricKit isn't needed for this: it reports field data a day later, from users' phones.
6. **What only a device can settle:**
   - launch time on real storage;
   - touch-to-screen latency, and the back and forward edge swipes;
   - the deck's and the bar's glass and blur cost and hitches at 120 Hz;
   - memory pressure and the WebKit processes;
   - heat over a long session;
   - energy.

   The simulator rows above settle only how long our own work and animations take, and app size.

#### Default browser on iPhone

Apple granted the web-browser entitlement (`com.apple.developer.web-browser`) for `com.ardia.browser.ios`, so the
app ships with the default browser on, and one build setting turns all of it on or off together:

- **The switch.** `ARDIA_DEFAULT_BROWSER = YES` in the Debug and Release settings of the Ardia target in
  `apps/phone/ios/Ardia.xcodeproj/project.pbxproj`. `release-ios` signs with it unless `--no-default-browser`, and
  the iOS Release workflow's `default_browser` input is on by default.
- **The entitlement.** `CODE_SIGN_ENTITLEMENTS = $(ARDIA_ENTITLEMENTS_$(ARDIA_DEFAULT_BROWSER))`, so `NO` signs with
  `apps/phone/ios/Config/Ardia.entitlements` and `YES` with `apps/phone/ios/Config/Ardia-DefaultBrowser.entitlements`,
  the same file plus `com.apple.developer.web-browser`. Main's SwiftUI app signs with the same two files.
- **Info.plist.** `ArdiaDefaultBrowser` is `$(ARDIA_DEFAULT_BROWSER)`, which ArdiaKit's
  `DefaultBrowserStatus.isOffered` reads. The http and https `CFBundleURLTypes` iOS requires of a default browser are
  already declared and do nothing until the system lists Ardia.
- **What appears.** With `isOffered` true, `ArdiaPhoneDefaultBrowser.status()` returns `canAsk: true`: the
  onboarding step shows (unless asked within 100 days, as in SwiftUI), and Settings › Default Browser opens the
  system's Default Apps page. Page menu › Open in Default Browser hides once Ardia is the default. With `NO`,
  `isDefault` and `canAsk` are both false and none of this shows.
- **The signing side.** The App ID `com.ardia.browser.ios` has the Default Web Browser capability, switched on under
  Additional Capabilities in the developer portal after Apple's approval; automatic signing puts it in the profile.
  Without it a build with `YES` fails to sign ("requires approval from Apple"), so it cannot ship half on.

`apps/phone/src/dev/defaultBrowserSwitch.test.ts` keeps this true: every configuration says `YES`, the entitlement and
the Info.plist key come from that one setting, and the two entitlement files differ only by the web-browser key.

#### Passkeys in iPhone web pages (#5698)

Ardia uses `WKWebView` for regular and private tabs. Apple documents that WebKit automatically handles website
WebAuthentication requests and asks the user for credentials in a browser that uses `WKWebView`:
[Passkey use in web browsers](https://developer.apple.com/documentation/authenticationservices/passkey-use-in-web-browsers).
Ardia does not implement a separate website passkey ceremony. Passkeys remain in the system Keychain or the user's
chosen credential provider; Ardia sync does not carry them.

The iPhone app's existing `com.apple.developer.web-browser` entitlement is the iOS default-browser capability.
`com.apple.developer.web-browser.public-key-credential` is documented for macOS 13.3 and Mac Catalyst 16.3, with a
[Mac browser request form](https://developer.apple.com/contact/request/macos-browsers-passkeys/). Do not require that
Mac capability in the iPhone provisioning profile or use its absence as an iPhone passkey status signal. See Apple's
[entitlement availability](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.web-browser.public-key-credential).

Verify the app's effective iOS signature and provisioning profile with the normal release checks. For website behavior,
use a test account in Ardia: register a passkey, authenticate with it, repeat in a private tab, then cancel a request and
check that the site can authenticate on the next attempt. Record the system sheet and the site's accepted result.
Simulator evidence covers that simulator's behavior; it does not establish how a physical iPhone enforces signing.
The older iOS 27.0 simulator control at `2743a6038` already registered without the Mac entitlement.
That result is evidence against treating the added Mac key as the cause of simulator success.

#### Settings on Expo UI: main's SwiftUI screens, the checklist

The Expo UI Settings is compared against main's SwiftUI Settings (`apps/ios/App/Settings/`, read at 654d6396f),
screen by screen and row by row. Every row below names the SwiftUI main uses, so the Expo UI screen uses the same
view or our extension of it. Icon rows are `SettingsRowLabel(title, systemImage:, tint:)`: a `Label` whose icon is
`SettingsIconTile`; tints are `SettingsTint` (ArdiaDesign `SettingsTokens.swift`).

Whole stack (`SettingsView.swift`):
- `NavigationStack(path:)` with `navigationDestination(for: SettingsRoute)`; title "Settings", inline; toolbar
  `ToolbarItem(.confirmationAction)` "Done", semibold.
- `.tint(Palette.formAccent)` (#007AFF light, #0A84FF dark) and `.toggleStyle(SettingsSwitchStyle())`: a switch
  tinted `systemGreen`.
- Every page gets `.settingsChrome()`: `scrollContentBackground(.hidden)` over `SettingsSurface.page` (the system's
  grouped background), `scrollEdgeEffectStyle(.hard, for: .top)`, and the navigation bar's background the same
  colour, always visible. Main draws the space's window tint here (`ProfileBackdrop`, `look.surface`); see
  "Deliberately different".
- Pages with a hero use `.settingsPage(title)`: the inline title stays empty until the content scrolls past 150 pt
  (`onScrollGeometryChange`).
- Lists are `Form` with `.contentMargins(.top, Spacing.small)` (12 pt).
- Presentation: main uses a plain `.sheet(item:)` from `RootView`, with no presentation modifiers. On iPhone ours is
  Expo UI's `BottomSheet` with none either (`ExpoSettingsSheet`): system detent, corners, drag to dismiss and
  scaled-back page; Done and a drag both close Settings through `onIsPresentedChange`.
- Done appears at the root of the Settings sheet. Pushed pages keep their Back button. On iPhone,
  `ExpoSettingsDone.tsx` passes `sharedBackground="hidden"` to the toolbar item. Our `@expo/ui` patch maps
  it to SwiftUI's `.sharedBackgroundVisibility(.hidden)`, leaving the blue label and its tap area intact.
  Archive and Library keep the capsule. Android's Classic layout also shows Done as plain text.
- Every page a screen links to is drawn whole before the tap, so a push slides in with its title and rows from the
  first frame (#4066; a title-only placeholder slid in empty for about 380 ms). A page drawn early touches no
  network and no site data: its mount work (refreshes, `settings_panes_opened`) runs through `useWhenOpened` each
  time it is on the path, and Site settings mounts its allowed sites, with their favicons, only once opened. Sync,
  Connect, the recovery phrase, Clear Data, Trusted Sites and My Filters read or show such data as they draw, so
  they stay title-only until pushed (`HELD_UNTIL_PUSHED` in `ExpoSettingsStack.tsx`).
- Rule: a toolkit screen is hosted in a container the system positions, never inside a view we animate by
  transform, because SwiftUI records its accessibility frames at layout time and never updates them after our slide.
- Every toolkit screen's simulator pass reads three elements' frames from the accessibility tree (`snapshot --json`)
  and compares them with where the screenshot draws them.

Root (`ExpoSettingsRoot.tsx`), laid out as the Mac's Settings window (2026-11-23, the owner: "change the settings in
iPhone similar to the Mac app"). The Mac's sidebar becomes the root list and each Mac pane a pushed page, so the
root holds no switches or pickers. Main's SwiftUI root (one long list of tinted rows, Archive and Spaces shortcuts) and
the regrouping after build 13 are gone. Android's Settings uses the same pane order and pages in both designs, with
the interface style picker under Settings › Appearance: neutral form colors in Classic, the same pages drawn in
Material in Material You.
1. Sync card: `NavigationLink` to Sync; `SettingsIconTile("macbook.and.iphone", sync blue, baseSide 56)` beside a
   headline title and a subheadline secondary status (`.contentTransition(.opacity)`), 6 pt vertical padding, 14 pt
   gap, one accessibility element. First, as the account comes first in iOS Settings.
2. The panes, in three sections with no headers (`SETTINGS_ROOT_GROUPS` in `settingsRootPanes.ts`, 2026-12-13),
   each a `NavigationLink` with a Mac-style tile (`SettingsRowLabel`, 29 pt), its title only, and 2 pt of extra
   padding above and below, so each row is 4 pt taller than the system's:
   - General (`gearshape.fill`, neutral, the Mac's gray), Passwords (`key.fill`, green), Tabs
     (`square.on.square.fill`, orange);
   - Appearance (`circle.lefthalf.filled`, #5856D6, the Mac's indigo), Search (`magnifyingglass`, blue), Picture in
     Picture (`pip.fill`, green, only when offered);
   - Site Settings (`globe`, #30B0C7, the Mac's teal), Experimental (`sparkles`, purple, only when Browse for Me or
     Pinch to Summarize is offered).

   A pane that isn't offered leaves its section, and a section left empty isn't drawn. Android's Settings root uses
   the same three groups in both designs. Tiles appear only here, as on the Mac they appear only in the sidebar.
Each pane (`ExpoSettingsPanes.tsx`) is a `Form` of plain rows: the title, with a footnote description in secondary
under it where the Mac has one, no icon tile. Titles and section headers use the Mac's sentence case.
- General: "Default browser" (when offered), "Links" (Open app links in), "Privacy" (Clear browsing data, Share
  anonymous usage stats, What's Sent; no footer), "About" (Set up Ardia again, About Ardia; footer the version line,
  centred). The Mac keeps default browser, privacy and setup in General too.
- Tabs: "Tab view" (Stack and Grid checkmark rows with the deck footer; it moved here from Appearance, as the Mac's
  Tabs pane opens with its layout), "Clean up" (Archive inactive tabs, a menu picker), "Export" (Export open tabs).
- Search: "Search engine" (the engine row with its name, Search suggestions), "New tabs" (Auto-open keyboard).
- Site settings: "Content blocking" (Block ads, Block trackers, Block cookie banners, Filter lists, Trusted sites),
  "Browsing" (Night Shade, Swipe to navigate, Collapse bottom bar), then "Permissions" when a site holds camera,
  microphone or location access. No row subtitles or footers: the section headers say enough (owner, 2026-11-28).
- Experimental: Browse for Me (with "ChatGPT" or "On iPhone"), Pinch to Summarize with its footer.
- Telemetry: `settings_panes_opened` counts a pane opening (not which pane).

Appearance (`AppearancePage.swift`, `ColorChoiceRows.swift`):
- Preview (ours, #6248): the page opens on a picture of the bar over a sample page, drawn with the real
  `ChromeSurface` over a `FrostSource`, so Color, Glass or Classic, Clarity and Match Bar to Page change it as they
  change. The sample page takes the scheme opposite the app's, so Match Bar to Page shows a difference. Both phones
  share `AppearancePreview.tsx` (iPhone hosts it in the Form through `RNHostView`); hidden in Material You. Its
  accessibility metadata exposes one image whose label names the style, the clarity and the switch. Accessibility
  snapshots were checked; spoken VoiceOver and TalkBack output has not been verified.
- Colour: the word "Color" over nine swatches in one row (`ColorSwatch`: 26 pt circle, a 2 pt ring 3 pt out when
  chosen, 44 pt hit height, `Motion.snappy` spring 0.2/1), then a `Toggle` "Match My Mac" when sync is on.
  The Expo app shows the nine presets and a tenth swatch, Custom, in two rows of five (2026-11-22). See "Custom theme"
  below.
- "Interface style" section: Glass and Classic as two pictures side by side, like Light and Dark in iOS Settings
  (#6248, `InterfaceStylePictures`): each a small page with its bar, a `formAccent` ring and filled check when
  chosen, radio role and selected state for VoiceOver and TalkBack. Android shows Material 3 and Classic instead
  (`InterfaceDeckPreview`), with no Glass. iPhone footer: "With Reduce Transparency on, the bar
  is opaque." iPhone's default is Glass. It has no Match My Mac here: a Mac's Classic is a desktop choice, and
  following it once left synced iPhones without the glass and the Clarity slider while Android had both (#4986). A
  saved Match My Mac reads as Glass. Colour and Light or dark still follow the Mac.
- "Glass" section (ours, not Dia's; #4946): a "Clarity" slider from Frosted (0) to Clear (1), continuous (no tick marks), its
  value beside the label (Frosted, Standard at 0.5, Clear, or a percentage) and Frosted and Clear at its ends;
  VoiceOver reads it as "Glass Clarity". No footer (the owner's call). Shown only while the chrome draws the native glass: the style is
  Glass and the phone has the glass (`glassIsNative()`), so never for Classic, Material You
  or a phone without it. With Reduce Transparency on it shows disabled. The hand-built Settings Android
  keeps has the same section with the theme editor's slider. `glassClarity` (`settings.glassClarity`, this phone
  only, default `GLASS_CLARITY_STANDARD` 0.5, which draws exactly the glass from before the slider; clamped to 0 to 1
  in hundredths on load and on set, anything unreadable reads as 0.5) goes to every native `Glass` as `clarity`
  through `ChromeSurface`, `LookGlass` and a glass `LookFrost`: the floating bar, host pill, page menu, Find bar,
  mini player and deck chrome. The search tray and the other `Frost` views don't take it. A drag shows each step at
  once and saves and counts it when it lets go. Demo launches take `-ArdiaGlassClarity <0…1>`.
- "Match Bar to Page" (ours, #6020): a switch in its own section after Glass, on by default, footer "When off, the bar
  stays light or dark with the app." Shown on both phones (iPhone's `ExpoAppearancePage`, Android's `AppearancePage`)
  whenever the design is the redesign (`barMatchOffered`), under the Glass and the Classic interface style alike, since
  both bars take the page's tone; never in the original design or Material You, whose bars follow their own rules. `barMatchesPage` (`settings.barMatchesPage`, default true) is the `matchesPage` input of
  `barIsDark` in `lib/pageTone.ts`: off, the bar's `dark` is the app theme's on every page, ignoring the lens's
  `barDark` and the page colour, so the bar's ink, its glass, the toasts and mini player that read `usePageBarDark`,
  the deck's ghost bar and Android's navigation bar icons all follow the app. Incognito's dark Android glass bar stays
  dark. The wide layout's top toolbar (`toolbarIsDark`) follows the same switch. Flips count
  `bar_matches_page_turned_on` / `bar_matches_page_turned_off`.
- "Light or dark" section: `CheckmarkRow`s Match My Mac, System, Light, Dark. Footer: "Match My Mac follows your Mac.
  System follows this device."

Custom theme (the Mac's custom profile theme on the phone, 2026-11-22):
- Settings › Appearance has a Custom swatch after the presets on iPhone and in the hand-built Settings Android keeps.
  With Material You on, Android's Material Settings and its Appearance page offer the presets only. Custom themes apply to Glass and Classic. The swatch shows the saved theme's colours, or a hue wheel before there is one. Choosing it sets
  `colorChoice` to `custom`. If no theme is saved yet, it saves one first: the Mac's full theme when Match My Mac was
  showing one, otherwise the Mac's `startingTheme` seeded from the current look's swatch. Choosing a preset keeps
  the saved theme, so Custom brings it back. Turning Match My Mac off while the Mac shows a full theme copies that
  theme into Custom.
- Picking a theme behaves as the Mac's theme picker does (#4066, `ThemePicker` in `apps/browser/.../ThemeEditor.tsx`):
  a swatch, Custom included, applies in place and never opens a page. "Edit theme" sits under the swatches for
  whatever is picked, as the Mac's editor sits under its swatches. Edits belong to the swatch they were made on: a
  preset's edits are kept per preset (`settings.presetThemes`, each sanitized on read like `customTheme`), its swatch
  shows them and is read as "Blue, edited", and "Reset to Blue" returns it, as the Mac's `presetThemes` and Reset do.
  With no colour chosen and sync off, an edit edits the preset Appearance shows (Plum by default). With Match My Mac
  on, the Theme page shows the Mac's current look locked, under "Following your Mac's theme.", drawn with the app's
  own resolver in the app's current light or dark, and nothing on it writes; "Stop matching to edit" turns Match My
  Mac off and opens the editor: on the phone's own Custom when one is saved (never overwritten), else on what was
  showing, copying the Mac's full theme into Custom only when there is no saved Custom (`stopMatchingToEdit`). Every save and Reset checks the lock when
  it commits (`themeLockedNow`), so a release still queued when sync turns on saves nothing; a page that has
  started leaving (a pop, or Settings closing) takes no more changes either. The launch look resolves the chosen
  colour's own theme with the app's rule (`ownThemeOf`), so a selected preset never launches as the saved Custom. A swatch is selected only
  when it draws the look in use (`selectedSwatch`, both apps), so a phone-edited Green isn't selected while the Mac
  shows stock Green, and under Material You it is the seed the palette uses (`materialPresetFor`). A drag the system cancels saves nothing. Material You
  ignores preset edits. `theme_edits` counts finished edits to Custom and to presets alike.
- The Theme page (`components/settings/ThemePage.tsx`, `ThemeControls.tsx`, route `theme`) follows the Mac's
  `ThemeEditor.tsx` and the native port on d3fc4c02c. It has a preview of the shown look, the colour pad (hue around,
  saturation outward, 1 to 3 knobs, tap a knob to select it, tap elsewhere to move the selected one), a brightness
  bar for the selected colour, "N of 3 colors" with − and +, and Intensity, Pass-Through Blur and Noise sliders.
  Texture is a menu row (Grain, Sand, Denim, Tweed); picking one while Noise is 0 sets Noise to 0.5. Direction is a
  dial: drag to turn, 45° notches within 4°, and it shows degrees. Appearance is a menu row (Light, Dark, Match
  System). Gestures are gesture-handler pans that keep the page from scrolling under them. Edits show live,
  coalesced to one draft per frame (`state/settings/themeDraft.ts`). They are saved on release
  (`editCustomTheme`).
- Storage: `settings.customTheme` in the preferences table, the Mac's `ProfileTheme` as JSON, sanitized on read
  with the Mac's `sanitizeTheme`. It stays on the phone and is never written to sync.
- The maths is the Mac's own, shared rather than copied: `packages/core/src/theme.ts` holds `startingTheme`,
  `sanitizeTheme`, `themeArea`, the layer, underlay and grain alphas, `TEXTURE_STRENGTH`, `readableDark` and
  `shownLook`. The Mac's `apps/browser/src/lib/profileLook.ts` re-exports them. The phone's `lib/profileLook.ts`
  gives a `ProfileLook` a `custom` theme with its source: `own` for the phone's theme, so its mode decides, and
  `app` for Match My Mac, which follows the app's light or dark as the Mac's "Profile themes follow this
  appearance" does by default. The sync view's `theme.look`, `theme.dark` and `theme.mode` feed `app`. A view
  without them still draws the colours as before.
- Light or dark: `themedScheme` puts the theme's choice on top of Settings › Light or Dark. A theme's own Light or
  Dark wins. A look whose ink isn't readable keeps the other appearance (`readableDark`, the Mac's 3:1 and 2:1), and
  the page then says "Kept dark (light) so text stays readable". Match System keeps the app's choice. The override
  goes to the window through `overrideColorScheme`.
- Web pages keep the scheme you chose, not the theme's (#3482): Settings › Light, Dark, System or Match My Mac
  (`preferredScheme`, before `themedScheme`) goes to the page engine through `overridePageScheme`
  (`pages.setPageScheme`). On iPhone `WebEngine` sets each `WKWebView`'s `overrideUserInterfaceStyle` itself, from
  `BrowsingPreferences.pageScheme` (kept in the page defaults, so a page restored before JS starts gets it too) or,
  for System, from the window scene's trait, which a window override doesn't touch; it watches the scene's
  `UITraitUserInterfaceStyle`, so switching the phone's appearance updates open pages live. A light theme
  keeps Ardia light while sites with a dark mode still draw dark in system dark mode, as in Safari, and Night
  Shade's Automatic follows the pages' scheme. On Android, `DevelopmentWebViewEngine` gives every WebView a
  `PageThemeContext` (the activity's theme with the page's night mode applied as an override configuration) behind
  its `MutableContextWrapper`, because WebView reads `prefers-color-scheme` from its own context's `isLightTheme`
  each time it rebuilds the page's preferences, and the app theme's `AppCompat` night mode would otherwise reach it.
  System reads `Resources.getSystem()`, which app overrides don't touch. `PageNightBinding` keeps the context the
  open WebViews are bound to apart from the cache: a change (or a new WebView, which applies first) rebinds every
  wrapper and dispatches the new configuration to live WebViews, so a tab opened between the phone's switch and the
  posted `onConfigurationChanged` can't leave older pages on the old night. The pref is `pageScheme` in the site
  preferences. On iPhone the scene watches are dropped on `UIScene.didDisconnectNotification`.
- Native reports the pages' resolved light or dark: `setPageScheme` returns it and `pages.dark` follows each change.
  `usePageDark` keeps it, and `usePageTheme` is `useTheme` resolved for it: under Material You its scheme comes
  from the palette pair for the page's darkness, not the app's, and Incognito's forced dark stays in `useTheme`. What stands in for the page uses it:
  the loading card (`PageCover`), the destination face, the loading placeholder, the page's own surface and its
  obscured colours. So under a theme held Light, a dark page arrives on a dark card with no light step.
  `app_launched` carries `theme_fixed_scheme` (a theme holds the app away from your choice).
- Drawing: every look view that takes the look's colours (`ProfileBackdrop`, `DeckBackdrop`, `Frost`, `Glass`)
  also gets `themeLook`. This is the look resolved for the view's light or dark (`themeLookFor`): stops as 0 to 1
  floats with their pad places, intensity, grain, texture, translucency and angle. Native draws the Mac's
  composite when it is set. `color`, `themeColors` and `darkThemeColors` keep the stops' hex for views that only
  tint. In the redesign's start page, a custom look draws a themed `ProfileBackdrop` (`CustomLookBackdrop`) in place
  of the CSS gradient. The widgets get the theme's accent hex as their colour.
- Demo launches: `-ArdiaColor custom` (demo or lab) chooses Custom. With no saved theme it saves the native port's
  demo theme: three colours, intensity 0.8, Sand noise at 0.7, blur 0.5 and 225°. `-ArdiaSettingsPage theme` opens
  the editor.

Site Settings:
- Settings › Site settings opens the browser-wide settings. The page menu's Site Settings shows only the current
  site's controls. See "Page menu, Site Settings and the deck menu".
- Night Shade and Page Zoom are stored per site. Desktop Site applies to the tab. The browser-wide Night Shade
  setting supplies the default. Watch `site_permissions_revoked`, `page_menu_site_settings_opened` and the three
  `site_settings_*_changed` counts.
- Toggles "Block Ads" ("hand.raised.fill", #FF5A5F), "Block Trackers" ("eyeglasses", #FFC829), "Block Cookie
  Banners" ("list.bullet.rectangle.portrait.fill", #FF901A); links "Filter Lists" (`LabeledContent` count,
  "line.3.horizontal.decrease", neutral) and "Trusted Sites" (count, "checkmark.shield.fill", #3EA82E).
- Pickers "Night Shade" ("moon.fill", #5856D6) and "Swipe to Navigate" ("hand.draw.fill", #458AFF); toggle "Collapse
  Bottom Bar" ("platter.filled.bottom.and.arrow.down.iphone", #30B0C7).
- "Permissions": allowed sites, hidden when none, `.swipeActions` "Revoke" (destructive), and a
  `confirmationDialog` titled with the host listing "Revoke <permission>" per kind. No footer; private tabs still always ask.

Sync With Mac (`SyncSettingsPage.swift`): `SettingsHero` (tile 64, title2 bold, subheadline secondary, clear row) with
"Connect to Your Mac" when not connected; "What You Get" section; an attention section ("Choose Folder…" or
Connect Again); Devices list with `ProgressView`; "This iPhone's Name" `TextField`; "Sync Folder" `LabeledContent` +
"Change Folder…"; destructive "Stop Syncing…" with a `ProgressView`, confirmed by `confirmationDialog` "Stop Syncing
This Device?".

Connect to Your Mac (`SyncConnectPage.swift`): `SettingsHero`; "Two Steps" section of two `SetupStepRow`s (26 pt
numbered badge: green check when done, `formAccent` when current, tertiary fill when later; `Motion.snappy`), with
"Scan Code" and "Enter Words" buttons and a "Connecting…" `ProgressView`; footer about the Keychain. Recovery phrase
entry: a multiline `TextField`, a check line in `.ink(.green)` (`LegibleInk`, contrast 4.5:1 or 7:1), toolbar "Use
Phrase". The code scanner is a full-screen camera page, not a list.

Search Engine: a "From Your Mac" `LabeledContent` with footer "Set on your Mac." when synced, else a list of engines
with checkmarks.

Filter Lists: `SettingsHero`; lists with `Toggle`s and `ProgressView` while updating, footer "Checked weekly.";
"Add a List…" (a sheet with a URL `TextField`, Cancel and Add) and "My Filters" (`LabeledContent`); destructive
"Restore Defaults…" confirmed by a `confirmationDialog`. List detail: `Toggle` "Use This List", status rows as
`LabeledContent`, "Source" `Link`s, destructive "Remove List…" confirmed by "Remove This List?". My Filters: a
`TextEditor` with toolbar Revert and Apply and a "Filter Syntax" `Link`. Trusted Sites: a list with `.onDelete` and
an `EditButton`.

Clear Browsing Data: a "Time Range" `Picker`; "Clear" section of `Toggle`s History, Cache, Cookies and Site Data,
Archived Tabs; destructive "Clear Data…" with a `ProgressView`, confirmed by a `confirmationDialog`.

Default Browser: an explanation page with "How to change your default browser" and an "Open Ardia in Settings"
button. About: `AppIconPreview` (72 pt, 22.5% continuous corners, a 0.5 pt hairline) and "Ardia", three `Link` rows
(ardia.dev, Release Notes, Source Code), a footer, "Open Source Licenses" (each credit a `LabeledContent` and a
`Link`).

What Expo UI doesn't have and we add through its extension path (`ExpoUIView` views and
`ViewModifierRegistry` modifiers in a module that depends on `ExpoUI`), taken from ArdiaDesign so both apps share one
source:
- Views: `SettingsIconTile` (already public in ArdiaDesign), `SettingsRowLabel`, `SettingsHero`, `SetupStepRow`,
  `ColorSwatch` row, `CheckmarkRow`, `AppIconPreview`, `ProfileBackdrop`.
- Modifiers: `settingsChrome`, `settingsPage(title)`, `chromeSurface(in:interactive:tinted:)` (glass
  `.regular`/`.interactive()`, or Classic: `look.surface` or the background with a 0.5 pt stroke at 12%),
  `SettingsSwitchStyle`, `PressableStyle`, the `LegibleInk` text style.
- Tokens as values: `SettingsTint`, `Palette.formAccent`, `Spacing` (4, 8, 12, 16, 20, 24, 32), `Motion.press` and
  `Motion.snappy`.
- The app-only pieces live in ArdiaDesign. `packages/phone/ios/ArdiaKit/Sources/ArdiaDesign/SettingsPieces.swift`
  holds public `SettingsRowLabel`, `SettingsHero` (built on `SettingsHeroContent`), `SetupStepRow`, `CheckmarkRow`
  (built on `CheckmarkLabel`), `ColorSwatch`, `AppIconPreview`, `PressableStyle`, `LegibleInk` and
  `SettingsSwitchStyle`, for the Expo screens; `SettingsTint.named(_:)` in `SettingsTokens.swift` maps the token
  names. With the SwiftUI app gone from this branch they are the only source: change them there. Main's SwiftUI app
  has its own copies (`App/Settings/SettingsComponents.swift` and others), which shadowed the package's types while
  both lived here, so the extension members are named `ardiaSettingsChrome()`, `ardiaSettingsPage(_:)` and
  `.ardiaInk(_:)`.
- The Expo side: `packages/phone/ios/SettingsUIModule.swift` (`ArdiaPhoneSettingsUI`: the `ExpoUIView` views and the
  `ardia.*` modifiers registered in `OnCreate`) and `packages/phone/src/settingsUI.tsx` (one API for both phones;
  without the native module the views draw nothing and the modifiers are null).

The Expo app keeps one row main has no counterpart for: What's Sent (opt-in usage stats, the owner's approval).

Each Expo UI screen is checked against main's as it lands: the same rows in the same order, positions and sizes
from captures at the same scroll, type and colours light and dark, the push and pop between pages in 60 fps frames,
and scroll speed on the root list.

#### The Expo app on TestFlight, internal group first

This section records the switch from SwiftUI to Expo. The current TestFlight and USB commands are below.

**A commit is uploadable only after a CI dry run at that exact commit** (`ios-release.yml`, `mode=dry-run`). A local `release-ios` run proves the build, not the tree CI sees: CI runs `pnpm install` and `pod install`
fresh, and its dependencies step now fails, showing the diff, when `pod install` rewrites anything under
`apps/phone/ios`. Run 43861288422 stopped on exactly that: 042a23ace had added a build file to the project by hand
out of the id order CocoaPods writes in (fixed in 8304ed5c6, and on `expo-ios-internal-0.2.47-nightly.4` as
d5fbaabc1). After a hand edit to the project, run `pod install` and commit what it writes.

**What the build is.**
- **App record:** the same as the SwiftUI app: "Ardia", bundle id `com.ardia.browser.ios`, team `U5L5T3NGVV`, and the
  extensions `.share`, `.widgets` and `.open`. The Expo project (`apps/phone/ios/Ardia.xcodeproj`) already uses these
  ids and the same entitlement files, now in `apps/phone/ios/Config`: the app group `group.com.ardia.browser.ios`, and the default
  browser off (`ARDIA_DEFAULT_BROWSER = NO`).
- **Version and build number:**
  - The Apple version is the iPhone's pin, `apps/iphone/Config/release-version` (`1.0.1` for now), which TestFlight
    and the App Store share ("TestFlight: the workflow, its certificate and its testers" below). Until 2026-11-19 it
    was the Mac's release version.
  - The build number goes above the highest one App Store Connect holds. On 15 Nov that is 0.2.47 (9), uploaded that
    day, internal "in testing", external "waiting for review" (`gh workflow run ios-release.yml -f mode=status`).
  - The first Expo candidate at the time was 0.2.47 (10) or later.
  - The project's committed 0.1.0 (1) is set at archive time on all four targets, as main's `scripts/release-ios.sh` does. It
    is never committed.
- **The release path** (9ac589838, 6dfe58539):
  - `apps/phone/scripts/release-ios <build> --version <release> [--unsigned | --no-upload]` is the Expo counterpart
    of main's `scripts/release-ios.sh`. It archives `apps/phone/ios/Ardia.xcworkspace` for a device in Release, with the
    release version on every target and `ArdiaReleaseVersion` in the app.
  - The commit's JavaScript is compiled with Hermes with the lab off, handed to the bundle phase through
    `ARDIA_PREBUILT_BUNDLE`, and stamped.
  - It refuses an uncommitted native tree or Pods behind `Podfile.lock`.
  - It checks the versions and build on all four targets, the three extensions, the stamp, Hermes bytecode, the test
    hooks off, the stripped frameworks, the app's dSYM matching its binary, default browser off and, when signed, the
    app group and web-browser entitlements.
  - The Settings footer follows main's `AppVersionLabel`: "Ardia 0.2.47 Nightly 2 (10)" from TestFlight.
  - `.github/workflows/ios-release.yml` builds it, the only iPhone app since the clean-up. It installs the app's
    packages and Pods on Blacksmith's `blacksmith-12vcpu-macos-27` runner and runs that script. An upload with `public_testers` on is refused,
    so it can only reach the Internal group.
  - **On a cable** (main's 2c6b7fae4 and 218f50ee4, carried over to the Expo path). `-f mode=device -f udid=<udid>`
    registers that iPhone on the team (`xcrun devicectl list devices` shows the UDID; `asc.mjs register-device` leaves
    one already there as it is) and uploads a development-signed `ios-device-build` .ipa, built from the ref the run
    starts on by `release-ios --development`. It uploads nothing to App Store Connect and takes no build number, so
    trying a branch on a phone spends no TestFlight build. Use the device install steps below. The job masks the UDID
    before any step's environment is printed.
- **Proved without the Apple account** (2026-11-16): `release-ios 10 --version 0.2.47 --unsigned` on this Mac.
  - Every check passed, at 56.5 MB installed.
  - Every target reads 0.2.47 (10). The stamp gives JS 9ac589838, dirty no, native clean.
  - The dSYMs for the app, its extensions and ExpoModulesJSI are kept. The strip phase ran.
- **What is left to press, in order. None of it is an agent's to do on its own:**
  1. **Push this branch** (`git push origin t3/unify-expo-architecture`). GitHub holds e508d5cc5, without the release
     path. Or merge the branch into `main`.
  2. **A CI dry run**, which signs the archive with the team's stored certificate and sends nothing to App Store
     Connect: `gh workflow run
     ios-release.yml --ref t3/unify-expo-architecture -f mode=dry-run`.
     - It runs from the branch: `ios-release.yml` exists on `main`, so it can be dispatched, and the run uses the
       branch's copy.
     - It needs the repository secrets main's SwiftUI path used: `NOTARY_KEY_P8`, `NOTARY_KEY_ID` and `NOTARY_ISSUER`
       (the App Store Connect key), and `IOS_DEVELOPMENT_P12` with `IOS_DEVELOPMENT_P12_PASSWORD` (the development
       certificate).
     - It runs on Blacksmith's `blacksmith-12vcpu-macos-27` runner, with Xcode 27.1 and CocoaPods.
     - It is the first time this project signs with the team's identity. Automatic signing for the same four bundle
       ids as main's app should reuse their profiles. The run's logs show it.
  3. **The upload, the owner's moment:** `gh workflow run ios-release.yml --ref t3/unify-expo-architecture -f
     mode=upload -f public_testers=false`.
     - The build number is taken above App Store Connect's highest, from 10 on, unless `-f build=` sets it.
     - The version is the pin in `apps/iphone/Config/release-version`; the run refuses any other.
  4. **On the owner's phone:** install it from TestFlight over the SwiftUI app. Settings' footer should read "Ardia
     <version> Nightly (<build>)".
- **Who uploads, and how 0.2.47 (9) went up:**
  - The SwiftUI build was sent from `main` by the iOS Release workflow on 15 Nov (`gh workflow run ios-release.yml -f
    mode=upload`). The workflow archives, signs with the stored development certificate, and uploads with the App
    Store Connect API key the Mac release notarizes with (`NOTARY_KEY_P8`, `NOTARY_KEY_ID`, `NOTARY_ISSUER`). Then,
    because `public_testers` defaulted to true then, it submits the build to Public Testers for Beta App Review.
  - The Expo build goes the same way with `-f public_testers=false`, so it reaches only the Internal group. That
    means the owner and the team's App Store Connect users.
  - The workflow runs from the branch that holds the Expo release path (`--ref`), or from `main` once it is merged.
  - On a Mac, `apps/phone/scripts/release-ios` does the same with the account Xcode is signed in to, or with `ASC_KEY`,
    `ASC_KEY_ID` and `ASC_ISSUER`.
- **On the owner's phone:**
  - TestFlight installs the Expo build over the SwiftUI app, the same bundle id with a higher build, so the app's
    container, Keychain and app group stay.
  - At first launch the Expo app imports the SwiftUI store once, through the legacy gate. The import covers tabs,
    saved states, the Archive, thumbnails, history and settings, in one transaction, with a receipt.
  - It keeps sync without reconnecting: the recovery phrase in the shared Keychain, and the folder's bookmark.
  - It leaves the SwiftUI store untouched. So installing an earlier build from TestFlight goes back to the SwiftUI app
    with its data, minus anything done since in the Expo app.

**When the Expo app replaces the SwiftUI app for public testers.** The owner has agreed, with no further OK, once
three things hold and the coordinator's report shows them:
1. The iPhone speed table is level with main's app ("Speed against the SwiftUI app").
2. The upgrade from the SwiftUI app passes on a copy of real data (below).
3. The build has been in the Internal group first.

After that the next upload goes with `public_testers` on, or `-f mode=public-link -f build=<n>` sends the internal
build.

**Proving the upgrade on a copy of real data.** On a leased simulator, never the owner's phone or live profile.
1. **Where real data comes from.**
   - A TestFlight app's container can't be read from a Mac. So the source is the owner's Mac Ardia profile, copied
     into a scratch folder (the repo's rule: copies only, never the live profile, nothing written back).
   - Delete `sync.json` from the copy before anything starts, so the copy never syncs to the owner's real iCloud
     folder.
   - `apps/phone/scripts/phone-sync-mac.mjs start` then runs a hidden Debug instance on that copy (its data folder in
     `<work>/mac`, which needs a `--seed <copy>` option added to the script). It turns sync on against
     `<work>/folder`, so the phone side gets the owner's real spaces, pinned tabs and open tabs from a Mac that
     isn't his.
2. **Set up main's SwiftUI app as the owner uses it** (`/tmp/ardia-phone/swiftui-main.app`, onboarding done):
   - Connect: Settings › Sync With Mac › Connect to Your Mac, Enter Words, with the phrase read from
     `<work>/phrase.txt` straight into the field (never printed, no screenshot while it shows). Then the folder:
     `<work>/folder` mirrored into the app's `Documents/Ardia Sync` and chosen there.
   - Then use it: at least nine tabs, two archived, about 30 pages visited, a private tab, every Settings row moved
     off its default, Site Settings, blocking (a trusted site, a My Filters line, one list off), the Reader's
     settings, and Appearance.
3. **Write down "before":**
   - screenshots of the deck, the Archive, History, every Settings page and Sync With Mac;
   - `mac sync`, which lists the phone's device id, name and tabs;
   - the Keychain and folder state as the Sync page shows them.
4. **Upgrade:** install the Expo build over it, the same bundle id with the container kept, as
   `ios-update-launch-check` does, and launch it. The import logs one `ardia-legacy imported …` line with counts per
   kind and no rejects beyond `notWeb` and `duplicate`.
5. **Compare "after" with "before":**
   - the same open tabs in the same order with the same tab selected, and the Archive's count;
   - an old visit found in History and in search;
   - every Settings, Site Settings, blocking, Reader and Appearance value;
   - each tab's back history (go back once).
6. **"No second connect", as it shows:**
   - Sync With Mac opens straight onto the connected page: the device list with the Mac, "This iPhone's Name"
     unchanged, the folder's name;
   - no "Connect to Your Mac" hero or step, and no attention section ("Choose Folder…", Connect Again);
   - `mac sync` lists exactly one iPhone, with the same device id as before, not a second device;
   - a tab sent from the Mac arrives once, and a page opened on the phone appears under its tabs on the Mac.
7. **Kill and relaunch twice:** no second import line, the same counts, still connected.
8. **Clean up:** `mac stop` deletes the scratch Mac and its folder; release the lease; delete the copy of the profile.

**How the simulator half is wired** (worked out on the stand-in run, 2026-11-16):
- **One folder for both sides, no relay.** The leased simulator's "On My iPhone" is the `File Provider Storage` of
  its `group.com.apple.FileProvider.LocalStorage` app group container under
  `~/.simlock/devices/ios/<udid>/data/Containers/Shared/AppGroup/` (read each container's
  `.com.apple.mobile_container_manager.metadata.plist` for `MCMMetadataIdentifier`). Make `Ardia Sync` there, and
  before `mac start` make `<work>/folder` a symlink to it. The Mac writes into it, and the phone's picker shows it as
  On My iPhone › Ardia Sync.
- **The phrase without a screen read:** on Enter Words, take one snapshot while the field is empty, to get the
  field's ref and the Use Phrase button. Then `<agent-device> fill <field ref> --text-stdin < <work>/phrase.txt`,
  which keeps the words out of argv and output, and press Use Phrase by its coordinates. Read the screen again only
  once it shows "Step 1, done".
- **The folder:** Choose Folder… › Browse › On My iPhone › Ardia Sync, then Open from inside the folder.
- **Main's app must be the ad hoc build** (the simulator section above). A `CODE_SIGNING_ALLOWED=NO` build connects
  but can't save the key.
- **Expect Appearance to change once connected:** Match My Mac follows the Mac profile, so a profile set to dark turns
  the phone dark.

**The stand-in run (not the proof).** The owner's profile isn't on this Mac, and copying it is his to allow. So the
tooling ran on a stand-in made through the app: `/tmp/ardia-phone-seed/standin-profile`, with its counts and recipe
in `MANIFEST.md` beside it. It has 4 spaces with 40 tabs, 7 pins, a pinned folder, a split, 613 URLs and 3,025 visits
over 79 days, ten settings off their defaults, and its own test sync identity. Chrome expires visits after 90 days,
so no real profile holds more history than that. How far it got:
- `mac start --seed` dropped the copy's `sync.json`, sync state and old key (1c83ccd5d) and came up with a new
  device id, the 40 tabs, and sync on against the linked folder.
- Main's app, the ad hoc build, onboarded and connected through the steps above. `mac sync` listed one `iPhone` phone
  device, and the phone listed the Mac "shiv" with "Updated just now". Appearance turned dark from the Mac's
  setting.
- The first attempt lost its simulator to Simlock under load, and the second to a double lease (the screens agent's
  install wiped main's app). The third ran to the end on lease f04ed0f4 (udid 97D6E59E), 2026-11-16 04:17–04:44.
  Evidence, with both stores, the Preferences plist, screenshots, trees and `mac sync` output:
  `/tmp/ardia-phone-shots/iphone-standin-upgrade/`.

**A fresh connect on 0.88** (2026-11-16, the Expo build at cb2876bc7, clean install on lease cfc7a246, a scratch Mac
seeded from the stand-in). Onboarding's Connect to Your Mac took the phrase (Enter Words, `fill --text-stdin`) and On My
iPhone › Ardia Sync, and showed "Connected." The Mac listed one new phone (ci7pa7gk…). A tab sent from the Mac arrived
once, marked from "shiv". A page opened on the phone appeared under its tabs on the Mac within one sync.

**The stand-in run's before and after** (the real run reads the same things the same way):

| Check | Before: main's SwiftUI app | After: the Expo build (a987eb84b) |
| --- | --- | --- |
| Open tabs, in order | 21, from `ZBROWSERTAB` in the app group's `Browser.store` | the same 21 URLs in the same order (`tabs` in `Documents/SQLite/browser.db`, diffed) |
| Archive | 2 (Hacker News, Pride and Prejudice) | the same 2 |
| History | 23 visits | the same 23 URLs (`visits`, diffed) |
| Saved page state | 20 tabs with interaction state | 23 `tab_state` rows |
| Settings | Search Suggestions off, Auto-Open Keyboard off, archive after 7 days, app links in App, Appearance Green and Classic with Match My Mac off | the same, in `preferences`; Settings reads the same rows |
| Synced from the Mac | Search Engine DuckDuckGo, the Personal space's pins | the same pins on the start page, four spaces |
| Import | none | `legacy.receipt` `{"tabs":21,"archive":2,"visits":23,"preferences":7}`, all records accounted for |
| Sync With Mac | connected: Mac "shiv", "This iPhone", folder Ardia Sync | opens on the connected page with the same devices and folder; no Connect step |
| The Mac's view (`mac sync`) | one phone, ckl2z6gj…, 21 tabs | the same one phone, the same id, 21 tabs |
| Mac to phone | | a tab sent from the Mac arrived once, marked from "shiv" |
| Phone to Mac | | a page opened on the phone appeared under its tabs on the Mac |
| Kill and relaunch twice | | the same counts each time and the same receipt, still connected |

Notes for the real run:
- **Read the import's result from the database, not the log.** A Release build's JavaScript `console.log` doesn't
  reach the system log, so the `ardia-legacy imported` line never shows. `legacy.receipt` in `preferences` holds the
  same counts.
- **The data container moves on install.** It gets a new UUID path, with main's files inside, so look it up again with
  `get_app_container` after installing. Main's store lives in the app group container, not the app's own.
- **Main's search opens a new tab for each submitted address,** so each tab has a one-page back history. To check back
  history, follow links within one tab instead.
- **Not exercised on the stand-in:** Site Settings, blocking (a trusted site, a My Filters line, a list off) and the
  Reader's settings. The real run should set those too.
- **Private tabs aren't stored,** so they don't carry over, by design.
- **Tooling:** the run is the scripted pieces above plus agent-device steps. The real run is the same steps with
  `--seed <the owner's copy>`.

**The upgrade proof (2026-11-16, the owner's word: a made-up profile on this Mac counts).** Main's SwiftUI app (the ad
hoc build) was set up off its defaults in every place its source stores something (an Explore pass listed them: every
`UserDefaults.standard` key, the SwiftData store in the app group, Documents/Downloads, Caches, Application
Support/Sync, the Keychain, website data). It was connected to a scratch Mac seeded from a copy of the stand-in profile
with bookmarks added (`/tmp/ardia-phone-seed/standin-proof`). Then the Expo build at **d94eaf4c0** (JavaScript and
native from that commit, lab build) was installed over it, as an App Store update keeps the container. Evidence:
`/tmp/ardia-phone-shots/upgrade-proof/` (`before/`, `after/`, side-by-side `pairs/`). The import's receipt:
`{"tabs":8,"archive":1,"visits":11,"preferences":16}`.

The first full run (at f94bcc021) carried everything except History's hidden entries; d94eaf4c0 fixes that, and this
run is the proof. The same run's source pass found four other things the upgrade dropped, fixed before it in
434d07396: the deck's grid choice, hidden History, share-sheet sends and the widget's colour.

| Item | Before: main | After: the Expo build | Result |
| --- | --- | --- | --- |
| Open tabs | 8, in order (`ZBROWSERTAB`) | the same 8 URLs in the same order (`tabs`, diffed) | pass |
| Archive | 1 | 1 | pass |
| History | 11 visits | the same 11 URLs (`visits`, diffed) | pass |
| A History entry hidden in the Library | Page 1 hidden (`library.hiddenHistory`, seconds) | the same entry in `preferences`, in milliseconds | pass: stored, and missing from History after the upgrade while main's other visits show (run3) |
| Back history | main's saved state for each tab (`interactionState`) | the same bytes in `tab_state`; a tab restores what main saved | pass: main had saved the Wikipedia tab before its link was followed, so both apps restore one page; our own back history survives a relaunch |
| Page thumbnails | 9 in Caches/TabSnapshots | 9 `-legacy` pictures | pass |
| Website data | a page's cookie and localStorage `main1` | the page reads `cookie-main1` and `local-main1` | pass |
| Downloads | proof-note.txt in Documents/Downloads | the same file | pass: the file, and the Library's Downloads lists it (run3) |
| Bookmarks (from the Mac) | Ardia; Proof Folder with 2; Hacker News in Other Bookmarks | the same in the Library's Bookmarks (run3) | pass |
| Spaces, pins, the Mac's tabs | 4 spaces; Personal's 4 pins; the Mac's tabs | the same in the Spaces sheet and on the start page | pass |
| Sync With Mac | connected: Mac "shiv", "iPhone", folder Ardia Sync | the connected page, the same; no Connect step | pass |
| The Mac's view | one phone, kty6evegx…, 48 tab lines | the same one phone and id, 48 tab lines | pass |
| Site permissions | localhost: camera, microphone, location | the same grant (`browsing.sitePermissions`, identical) and Site Settings row | pass; Revoke Camera after the upgrade left Microphone and Location in the row and the stored grant, and the page asked for the camera again (run3) |
| Per-site settings | Wikipedia 125% and Night Shade on | identical `browsing.sites`; the page menu shows Night Shade on, 125% | pass |
| Block Ads, Trackers, Cookie Banners | on, on, off | the same | pass |
| Filter lists | Badware risks off; NoCoin added (303 rules) | the same selection and custom list | pass |
| My Filters | two lines, 2 rules | the same text, 2 rules | pass |
| Trusted Sites | example.com | example.com | pass |
| Night Shade, Swipe to Navigate, Collapse Bottom Bar | Automatic, From Screen Edges, on | the same | pass |
| Reader | size step 3, San Francisco, Sepia | the same; the Reader's menu shows San Francisco and Sepia at size 3 (run3) | pass |
| Appearance | Orange, Classic, Light | Orange, Classic, Light | pass |
| Search engine, suggestions | DuckDuckGo (set on the Mac), off | DuckDuckGo from the Mac, off | pass |
| Auto-Open Keyboard, Open App Links In | off, App | off, App | pass |
| Archive Inactive Tabs | After 7 days | After 7 days | pass |
| Deck as a grid | grid | grid | pass |
| Onboarding | finished | not shown again | pass |
| Relaunches | | about 15 during the checks, the same state each time; after two kill-and-relaunch cycles the receipt and the import marker are unchanged, nothing imported twice (run3) | pass |
| A tab sent each way | | the Mac's tab arrived once on the phone; a tab opened on the phone listed under it on the Mac (run3) | pass |
| Private tabs | 1 open before the screenshots | none | not carried, by design: main keeps them in memory only (`isPrivate` is transient) and drops them on its own relaunch, and the install ends main's process |

The four after-upgrade checks marked run3 ran on a second, shorter setup of main (the same scratch Mac, the grants, a
download, a hidden History entry and the Reader's values), upgraded to the Expo build at **dabc56f45**, on one lease
held for 30 minutes by an `agent-device` call every 20 seconds (`upgrade-proof/run3/`, its import receipt
`{"tabs":8,"archive":0,"visits":7,"preferences":6}`). The lease never dropped.
Not carried by design: Spotlight's fingerprints (rebuilt under a new key) and the bang list cache (the JavaScript
core has its own). Not applicable: the default-browser status (no entitlement in either build).

#### TestFlight: the workflow, its certificate and its testers

This was `docs/ios.md`'s, for main's SwiftUI app; since the clean-up the workflow builds only the Expo app.
- **The owner's rule** (2026-11-19). The owner asks for TestFlight before the dry run and upload.
  - **Version:** one committed file, `apps/iphone/Config/release-version` (`1.0.1` for now, one line, nothing else),
    is the iPhone's version (`CFBundleShortVersionString`) for TestFlight and the App Store alike. `mode=dry-run` and `mode=upload`
    read it with `version` left empty and stop on any other version, such as an old `0.2.47`; `release-ios` refuses
    to upload anything else; `asc.mjs listing` and `app-store` work on that version and refuse a `--version` that
    differs. Bumping it is one commit: once `1.0.1` is on the App Store, TestFlight needs `1.0.2` or later, because
    App Store Connect takes no new builds for a version that is on sale. `app.json`'s `version` (`0.1.0`) is not
    the release version: the app's telemetry reads it on iPhone and Android alike, so it stays as it is.
  - **Build number:** App Store Connect picks it. Leave `build` empty and the run takes the one after the highest it
    holds.
  - **Steps:** a dry run at the commit to upload, `gh workflow run ios-release.yml -f mode=dry-run`, then the upload,
    `gh workflow run ios-release.yml -f mode=upload`, which reaches the Internal group only. In a desktop release,
    `iphone=true` on the Release workflow runs the same pair: its dry run signs, its real run uploads to Internal after
    the Mac release publishes. Public Testers stay a separate `mode=public-link -f build=<number>` run on the owner's
    word.
- **"Get a build on my phone"** means installing a development-signed build on the owner's iPhone. Use USB or pair
  the iPhone in Xcode's Devices and Simulators window for wireless debugging on the local network. Turn on Developer
  Mode and confirm the iPhone is available in `xcrun devicectl list devices`.
  - **Local Xcode.** When the Mac has development signing set up, build for the connected iPhone using
    `apps/phone/ios/Ardia.xcworkspace` and the `Ardia` scheme. Install the resulting development-signed `.app` with
    `xcrun devicectl device install app --device <udid> <path-to-Ardia.app>`. For a debugging session, select the
    iPhone as the run destination in Xcode.
  - **CI-signed IPA.** `gh workflow run ios-release.yml --ref <branch> -f mode=device -f udid=<udid>` registers the
    iPhone and builds the `ios-device-build` IPA from that ref. Its version defaults to the Mac app's
    `MARKETING_VERSION`. Its build number is the next App Store Connect build plus the run number, like
    0.2.49 (22.140), and a re-run adds its attempt (22.140.2), so each phone build shows its own number and a TestFlight upload never repeats it. On the Mac connected to the iPhone, download and unpack the IPA, then install the app.

    ```sh
    gh run download <run-id> -n ios-device-build -D <scratch-dir>
    ditto -x -k <scratch-dir>/Ardia.ipa <scratch-dir>/unpacked
    xcrun devicectl device install app --device <udid> <scratch-dir>/unpacked/Payload/Ardia.app
    ```

  Confirm installation of `com.ardia.browser.ios` on the iPhone.
  - **A phone's own lab log.** Add `-f lab=true` to the device run: the build turns the lab on (`ArdiaTestBuild` YES and
    the JS lab), so its `PAGELAB` and `MEDIALAB` lines reach the log without a signing identity on the Mac. Install
    it the same way, then, with the phone unlocked, launch it with its log:
    `xcrun devicectl device process launch --device <udid> --console --terminate-existing --environment-variables '{"OS_ACTIVITY_DT_MODE":"enable"}' com.ardia.browser.ios`.
    `release-ios` refuses `--lab` without `--development`, so no build that can reach App Store Connect carries it. Put the
    everyday (lab off) build back afterwards.
- **The app record.** "Ardia", bundle id `com.ardia.browser.ios`, team `U5L5T3NGVV`; the extensions are `.widgets`,
  `.share` and `.open`, sharing the app group `group.com.ardia.browser.ios`.
- **Talk to Me's voice** is not part of a build or an upload. Only a new voice needs a step, on a Mac:

  ```sh
  apps/phone/ios/TalkToMe/build-voice --out /private/tmp/ardia-talk-to-me-pack
  gh release create <tag> /private/tmp/ardia-talk-to-me-pack/phonon-31m-en.aar --repo ardia-browser/ardia-voices \
    --title <tag> --notes "<model and release it was built from>"
  ```

  Use a new tag (never replace a published asset, since older apps pin its hash), then update `url`, `bytes` and
  `sha256` in `VoiceDownload` (`packages/phone/ios/TalkToMe.swift`) with what `build-voice` printed. Phones that had
  the old voice download the new one the next time Talk to Me is on.
- **The workflow** (`.github/workflows/ios-release.yml`). What each mode touches in App Store Connect:
  - `mode=status` only reads: the app record, App IDs, devices, certificates, profiles, builds, App Store versions
    and review submissions, build uploads and tester groups.
  - `mode=dry-run` reads the next build number, archives and signs with the stored development certificate
    (automatic signing, so Xcode may refresh its own managed profiles, as main's SwiftUI release always did), runs
    the checks and stops. It sends nothing. Until 2026-11-16 it also ran the app-store export, which opened an
    upload record and took the number though no build was sent: dry runs 43776739132 and 43868789082 left 0.2.47
    (10) and (11) as `AWAITING_UPLOAD`, and main's SwiftUI dry runs ran the same export.
  - `mode=upload` does the same, then exports for App Store Connect through the key the Mac release notarizes with
    (`NOTARY_KEY_P8`, `NOTARY_KEY_ID`, `NOTARY_ISSUER`), which opens the upload record and sends the build, and
    waits for processing.
  - The build number is one more than the highest App Store Connect has recorded, builds and upload records alike,
    unless `build` is set. With (10) and (11) held by empty records, the next upload then was 0.2.47 (12). An upload goes to the
  Internal group only. Use `public-link` for Public Testers after the upload processes. On a Mac, `apps/phone/scripts/release-ios` does the same with the account Xcode is
  signed in to, or with `ASC_KEY`, `ASC_KEY_ID` and `ASC_ISSUER`; `node apps/iphone/scripts/asc.mjs --help` lists the
  App Store Connect client's commands.
- **CI's certificate.** The archive signs with one development certificate kept in `IOS_DEVELOPMENT_P12` and
  `IOS_DEVELOPMENT_P12_PASSWORD` ("Apple Development: Created via API", expires 12 Nov 2027), so a run makes and
  revokes nothing on the team; a revoked certificate mails the account holder. To renew it: make a key and a request
  (`openssl req -new -newkey rsa:2048 -nodes -keyout key.pem -out request.csr -subj "/CN=Ardia CI"`), run
  `mode=certificate` with `signing_request` set to the request's base64, download the `ios-development-certificate`
  artifact, pack it with the key into a .p12 with macOS's `/usr/bin/openssl`, and set both secrets. Distribution
  signing is Apple's cloud-managed certificate.
- **Public testers, once the owner says so.** `mode=public-link -f build=<number>` puts a build in the Public Testers
  group (kept off Apple silicon Macs, where the iPhone-only build crashes on open), sets its What to Test text from `apps/iphone/Config/TestFlight-WhatToTest.txt`, submits it for Beta App
  Review and prints the link, which stays the same for every build. Only one build of a version can wait in review.
  `mode=expire -f build=<number>` ends testing of an older build for good (never the newest), and `mode=add-tester -f
  email=<address>` invites someone to Public Testers.
- **The App Store.** See "The App Store" below.
- **The default browser grant.** iOS lists an app as a browser only when it is signed with
  `com.apple.developer.web-browser`, which Apple grants per App ID on request
  (https://developer.apple.com/contact/request/default-browser-entitlement/). It is granted and on by default
  ("Default browser on iPhone" above); `default_browser=false` (`--no-default-browser`) builds without it. iOS
  answers `UIApplication.isDefault(.webBrowser)` four times a year, so `DefaultBrowserStatus` keeps the last answer and asks only on returning from the Settings button or after 100
  days; a web link from another app also proves it.
- **Export compliance.** Sync's AES-GCM, HKDF and HMAC run in the Rust core (`packages/core-rs`, RustCrypto), not
  CryptoKit; everything else is Apple's own (HTTPS, CryptoKit hashes). `ITSAppUsesNonExemptEncryption` is still false,
  which assumed Apple's encryption only: the owner decides whether the Rust core changes that answer before the next
  TestFlight upload.

#### Scroll bounce (#4066)

One rule, set where each scroll view is made. Menus, panels, pagers, sheets of fixed content and Settings' forms
never bounce (`neverBounces()` on SwiftUI, `bounces={false}` with `overScrollMode="never"` in React Native). Long
lists of the user's own things bounce only when they are longer than their view, which is UIKit's own rule with
`alwaysBounceVertical` off (`bouncesWhenLong()`, or `bounces alwaysBounceVertical={false} overScrollMode="auto"`):
Library (History, Bookmarks, Downloads, folders), Archive, Trusted Sites, Open Source Licenses, the tab grid and the
Theme page. The web page and anything that pulls to refresh keep their bounce; a list inside a sheet that drags down
to close keeps none, since the sheet's pull is its top end. `scrollBounce.test.ts` holds both lists, and lab builds
log each guarded scroll view as `PAGELAB scroll never|whenLong …` (`-ArdiaScrollProbe <seconds>` dumps them all).

#### The App Store

A stable iPhone release goes to App Review from a TestFlight build that has processed, only on the owner's word.
`mode=status` lists the App Store versions with their state, release type and build, and the newest review
submissions, beside the TestFlight builds. The first release (the owner, 2026-11-26) is iPhone only and free, and
App Review gets no ChatGPT account: Browse for Me and Pinch to Summarize answer on the device without one.

In order, each on the owner's word:
1. **A TestFlight build** of the pinned version (`apps/iphone/Config/release-version`): `mode=dry-run`, then
   `mode=upload` ("TestFlight: the workflow, its certificate and its testers" above). Note its build number.
2. **The listing from the repo:** `gh workflow run ios-release.yml -f mode=listing`. It makes or takes the App Store
   version for the pin and writes everything in `apps/iphone/store/` (below). Run it again after any change there.
3. **App Privacy by hand.** The data collection questions (the App Store's privacy "nutrition label") aren't in
   Apple's App Store Connect API: its OpenAPI description (4.6.1, November 2026) has no resource for them, so answer
   them in App Store Connect › App Privacy and publish them. `mode=listing` ends with this reminder, beside anything
   else left to do by hand.
4. **The submission:** `gh workflow run ios-release.yml -f mode=app-store -f build=<number> -f notes=<file in the repo>`.

**The listing** (`asc.mjs listing`, the App Manager key below). It reads `apps/iphone/store/`:
- `<locale>/description.txt` (at most 4,000 characters), `keywords.txt` (100 bytes of UTF-8, as Apple counts it),
  and, when present, `promotional-text.txt` (170 characters) and `subtitle.txt` (30 characters; a blank or missing
  file clears what App Store Connect holds, as does dropping `marketingUrl`);
  `<primary locale>/review-notes.txt` (4,000 bytes) is App Review's notes. One folder per locale, `en-US` for now.
- `listing.json`: `supportUrl`, `marketingUrl` and `privacyPolicyUrl` (https strings; the policy is
  `https://ardia.dev/privacy`), `copyright` (the year and the holder, without the ©, which Apple adds: the holder
  in `NOTICE` is Mantra Patel, so "2026 Mantra Patel"), `primaryCategory` and, optionally, `secondaryCategory` (App
  Store category ids such as `UTILITIES`; with no `secondaryCategory` the one App Store Connect holds is left alone,
  so clearing it is done by hand), `ageRating` (the age rating declaration's answers by Apple's field names, each
  checked against its type in Apple's OpenAPI description 4.6.1: true or false, or one of Apple's words such as
  `NONE` or, for `ageRatingOverrideV2`, `EIGHTEEN_PLUS`; never null), `contentRights`
  (`DOES_NOT_USE_THIRD_PARTY_CONTENT` or `USES_THIRD_PARTY_CONTENT`), `price: "free"`, `availability: "all"` and,
  optionally, `baseTerritory` (`USA` when left out). Unknown keys are refused, so a typo never goes unnoticed.
- `screenshots/iphone-medium/NN-<name>.png` (1206×2622 or 1179×2556, `APP_IPHONE_61`) and
  `screenshots/iphone-large/NN-<name>.png` (1320×2868, 1290×2796 or 1260×2736, `APP_IPHONE_67`), 1 to 10 a set,
  in file name order, portrait or landscape. Each is decoded: every chunk's checksum, the image data inflated to the
  size its header gives, every row's filter type one PNG defines (0 to 4), no interlacing, no alpha channel or
  transparency, nothing after `IEND`.

It checks all of that before any request and lists every problem at once (`asc.mjs listing --check` stops there
and needs no key; the workflow runs it first). A `version` (`--version`) other than the pin is refused there too.
Then it writes only what differs from App Store Connect: the version (made with a manual release and the
copyright, or a lone `PREPARE_FOR_SUBMISSION` draft renamed, as `app-store` does; a version in review is refused)
and its copyright, each locale's text and URLs, the subtitle and privacy policy, the categories, the age rating
answers, the content rights, a free price from the base territory, availability in every territory and in new ones,
and App Review Information: the notes, no demo account and the contact. The contact comes from the
`ASC_REVIEW_CONTACT_FIRST_NAME`, `_LAST_NAME`, `_PHONE` and `_EMAIL` secrets; with any of them unset it is left alone
and the run says which, so set them (`gh secret set ASC_REVIEW_CONTACT_EMAIL`, and so on) and run it again. The
contact is never committed and never printed: when Apple refuses the App Review Information, the run shows only
the status, Apple's error code and the field it names, since Apple's message can repeat the phone number in a form
GitHub's secret masking doesn't catch. Screenshots are matched to the repo's files by MD5 (Apple's
`sourceFileChecksum`): a screenshot that matches and has finished uploading or is processing is kept, and only the
files that differ are uploaded. New ones go up before the old ones are deleted, as far as a set's limit of 10
allows, so a failed upload leaves the old screenshots in place. At the limit it deletes one old screenshot per
upload, and only once the upload before it has finished processing, so a replacement Apple refuses costs at most
one old screenshot. A finished screenshot Apple gives no checksum for counts as old and is kept until its
replacements are in; one that never finished or that Apple refused is deleted first. The order is set last, to the file names' order.
Each new screenshot is reserved, uploaded to the addresses Apple gives (without the App Store Connect token) and
committed with its checksum, and the run waits up to `--timeout` (600 s) for Apple to finish processing it. A
free price counts as set only when a free manual price is in effect today, by its start and end dates. A set for any other
display type is left as it is. A re-run on an unchanged repo writes nothing. Two things the API can't do are
listed at the end instead: territories missing from an existing availability, and availability in new
territories once it was turned off.

- **Its own key.** Editing the listing and submitting for App Review need the App Manager role, and the notary key
  (`NOTARY_*`) stays a Developer key, so `mode=listing` and `mode=app-store` use a second key and stop at once when
  its secrets are missing. To make it:
  App Store Connect › Users and Access › Integrations › App Store Connect API › Team Keys › Generate API Key,
  named "Ardia App Store", access **App Manager**. Download `AuthKey_<id>.p8` (Apple offers it once) and set the
  secrets, then delete the download:

  ```sh
  base64 -i AuthKey_<id>.p8 | gh secret set ASC_APP_MANAGER_KEY_P8
  gh secret set ASC_APP_MANAGER_KEY_ID --body <key id>
  gh secret set ASC_APP_MANAGER_ISSUER --body <issuer id>
  ```

  A 403 from Apple during the run means the key lacks that role, and the run says so.
- **On a Mac**, `node apps/iphone/scripts/asc.mjs listing` and `node apps/iphone/scripts/asc.mjs app-store --build
  <number> [--notes <file>]` do the same with that key in `ASC_KEY`, `ASC_KEY_ID` and `ASC_ISSUER`. Each request carries a token minted for
  15 minutes and made again a minute before it runs out, so a long wait for processing keeps working.

`mode=app-store`, in order:
- **The build floor.** `apps/iphone/Config/first-iphone-only-build` (`22`) is the first build of the iPhone-only
  project: builds 1 to 21 were uploaded for 1.0.1 while the project targeted iPhone and iPad. App Store Connect's
  API says nothing about a build's device families (its `builds` and `buildBundles` resources in OpenAPI 4.6.1 carry
  no such field), so the committed number is the check: `app-store` refuses a lower build before any request, and
  `release-ios` refuses to upload one. Upload TestFlight builds only from a checkout that has this change; if a
  build from an older checkout reaches App Store Connect at or above the floor, expire it and raise the floor in a
  commit. `asc.mjs version` prints the pin, and `version --first-build` the floor; the workflow and `release-ios`
  read both through it, and each file must be one plain line.
- **Preflight**, before any request (`asc.mjs preflight` alone needs no key): `ITSAppUsesNonExemptEncryption` in
  `apps/phone/ios/Ardia/Info.plist`, the privacy manifest `apps/phone/ios/PrivacyInfo.xcprivacy` and, unless
  `default_browser=false` (`--no-default-browser`), `com.apple.developer.web-browser` in
  `Config/Ardia-DefaultBrowser.entitlements`, the Release `TARGETED_DEVICE_FAMILY` of `com.ardia.browser.ios` in
  `Ardia.xcodeproj` (`1`: iPhone only), which decides the screenshots the listing needs, and the pinned version in
  `Config/release-version` and the floor in `Config/first-iphone-only-build`. Each missing one is named and nothing is sent.
- **The notes** (`notes`) must resolve, symlinks followed, to a file inside the checkout (`--notes-root`): anything
  outside is refused before a request.
- **The wait** for a build still processing never starts a read after `--timeout`: each pause is cut to the time
  left, a read Apple answers with a server error is asked again only while time is left, and the run stops at the
  deadline.
- **The build** is picked by its number and the pinned version, so a build number another version shares never
  gets in the way. A `version` (`--version`) other than the pin is refused before any request: change the pin in a
  commit instead. The build must be `VALID`, not expired, and carry an export compliance answer.
  A build that declares non-exempt encryption is refused unless its encryption declaration is `APPROVED`, which
  can't happen while Info.plist says false. The workflow waits up to 20 minutes for one still processing (`--timeout`).
- **Reads before writes.** Before it writes anything, it reads the App Store versions and every open review
  submission with its items. It writes nothing when this version is already in a submission that is waiting for
  review or in review with this build, whatever the version's own state says. It reads the attached build again
  once it finds that review, and with another build it refuses, naming both. It also stops, listing them, when a submission is in
  review with other items, is being cancelled or completed, or holds anything but this version.
- **The version.** It refuses while another version is waiting for review, in review or pending release, and when the
  build's version is already on sale (a new App Store release needs a new version, which is the owner's call). A
  version already in review with this build is reported and left alone, but only as a success when its release is
  manual: with any other release type the run exits non-zero and asks for Manual in App Store Connect, touching
  nothing. A version it makes takes the copyright of the newest version that has one, by full creation time, and
  keeps whatever copyright App Store Connect returns for it. Otherwise it takes this version's draft,
  makes it, or renames the one other draft only when it is alone and still `PREPARE_FOR_SUBMISSION`; a rejected
  draft, or more than one, stops the run with the list. Then it attaches the build (in place of an older one) and
  sets the release to manual.
- **What's New** comes from `notes`, at most 4,000 characters; without it the text is "Bug fixes and improvements."
  and the run says so. The App Store shows no What's New on an app's first version, so the run leaves it out then.
- **The checks** list everything missing at once and stop before the submission: the primary locale's description,
  keywords, support URL and, for each device family the app targets, at least one screenshot whose upload has
  finished (an empty set, or one still uploading or failed, counts as none), and App Review
  Information's contact name, phone, email and notes, a demo account's name and password when one is required,
  and the version's copyright, which Apple requires (`mode=listing` sets it). For iPhone that screenshot must be in the "iPhone with Dynamic Island (medium display)" class, which App Review
  requires (`APP_IPHONE_61`: 1206×2622 or 1179×2556), or in the large class it scales down from (`APP_IPHONE_67`:
  1320×2868, 1290×2796, 1260×2736); a finished set only in a smaller class (`APP_IPHONE_65`, `_58`, `_55` and older)
  counts as none, and the gap names it (Apple's Screenshot specifications, checked 2026-11-26; the display type
  values are `ScreenshotDisplayType` in the App Store Connect API).
  Notes that don't say how to try Continue with ChatGPT (Browse for Me) only print a warning. Fill the gaps in App
  Store Connect and run it again; the run never makes contact details up.
- **The submission** reuses an open review submission that is ready and holds nothing or only this version, or one
  with unresolved issues that holds only this version; otherwise it opens one. Just before that it reads the
  version and the submissions again and stops if either changed while it ran. A rejected item for this version,
  left from the last review, is marked resolved. Then, right before submitting, it reads the version once more (its
  version string, build and release type must be what the run set) and the submission's items (only this
  version), and stops without submitting on any change, so a release type switched mid-run or an App Event added
  meanwhile never goes to App Review. The version's state may move only the way the run's own writes move it:
  from `PREPARE_FOR_SUBMISSION` to `READY_FOR_REVIEW` (Apple does that when the version joins a submission), and
  from a rejected state to either of those two; anything else, such as `WAITING_FOR_REVIEW` set elsewhere, stops it.
  Apple's API can't tie a review submission to a build, so right after submitting the run reads the version's build
  once more and only reports: when Apple shows another build, or the read fails or leaves the version out, it exits
  non-zero with the review submission's id, the build it submitted and the build Apple shows, and asks you to cancel
  the submission in App Store Connect if it's wrong. It never cancels anything itself. The summary prints the release type Apple holds.

Every step reports what is already done, so a re-run after a failure picks up where it stopped. After Apple approves
it, the owner presses Release in App Store Connect. Google Play is not set up.

#### Launch arguments on iPhone

Main's SwiftUI app reads these, and the Expo app is checked against them in test builds (step 11 of the tester
checklist). `-ArdiaDemo YES` runs on an in-memory store with the demo Macs and never touches real data; `-ArdiaSpace <name>`
starts in that space. Captures without touch: `-BrowseQuery <text>`, `-BrowseSurface browsing`, `-BrowseTab <n>`,
`-BrowseToolbar`, `-BrowseReader`, `-BrowseIncognito`, `-BrowseDelay <s>`, `-ArdiaDeck <script>`,
`-ArdiaOnboarding YES`, `-ArdiaOpenSheet archive|spaces|history|bookmarks|downloads`, `-BrowsePlus`,
`-BrowseOverlay <text>`, `-BrowseCollapsed`, `-BrowseOpen <url>`, `-ArdiaRestingStart`, and (requiring `-ArdiaDemo YES`) `-ArdiaColor <name>|#rrggbb` (a hex color makes a solid custom Space),
`-ArdiaInterfaceStyle glass|classic`, `-ArdiaBarTint bar|plus|none` (none by default), `-ArdiaTintNewTabMenu true|false`, `-ArdiaColorScheme light|dark`, plus `-ArdiaSettingsPage <route>`, `-ArdiaDemo YES -ArdiaNowPlaying YES` (a sample track playing on a tab that isn't shown, so the mini player is up),
`-ArdiaNoSitePermissions`, `-ArdiaDeckQuery <text>`, `-ArdiaDuoCanvas open|half` and, with `-ArdiaDemo`, `-ArdiaKeyboardWarmDelay <s>` (when the keyboard warm-up first tries; for testing it against a focused page form). Browse for Me's: `-BrowseResearch <query>`,
`-ArdiaChatGPTIssuer <url>`,
`-ArdiaChatGPTAPI <url>` and `-ArdiaVoiceHeard <text>` ("Browse for Me (iPhone only)" above). Motion captures:
`-BrowsePagerFreeze <fraction>`, `-BrowsePagerScript` and `-BrowseLoadFreeze <progress>`. `-BrowseDeckPull <n>`
replays the swipe into the deck n times in a lab build ("The swipe into the deck" under Deck speed); it doesn't need
`-ArdiaDemo`.

#### Where the phone keeps its data, and links from outside

- **The database is private.** iPhone keeps `browser.db` (with `-wal` and `-shm`) in `Library/Application
  Support/SQLite`, which the Files app never shows. `UIFileSharingEnabled` stays on only so `Documents/Downloads`
  appears in Files. Builds before this kept it in `Documents/SQLite`, where Files listed and could edit it.
  `BrowserDatabaseLocation` (PhoneSync) renames the entire Documents SQLite directory into a stable staging
  directory under Application Support after checking the source directory and each family member with `lstat`.
  It returns unrelated files to Documents and publishes the family with
  one more rename. A retry finishes the staged family. If an older build recreated its database in Documents
  meanwhile, its complete copy is moved separately to `Application Support/SQLite-left-in-documents-<ms>`.
  If the move can't finish, the session runs in memory. Android already stores the database in private `files/SQLite`.
- **A database that can't be read.** `openStore` checks the schema version before configuring writes, migrating or
  probing the current tabs table. The probe opens a read-only SQLite connection so refusing a newer schema cannot
  checkpoint its WAL. For SQLite corruption, both platforms rename the entire SQLite directory into a
  stable staging directory, return unrelated files, and publish a recovery directory called `browser.db.corrupt-<ms>`.
  The next open finishes any pending quarantine before opening the database. A recovery receipt stays on disk
  until startup queues the toast explaining the recovery.
  A database from a newer build stays on disk while the session runs in memory with compatible tabs, tab state and
  preferences. Other open failures also run in memory.
- **Links from outside.** Widgets, Lock Screen widgets, Control Center controls, quick actions, App Intents and
  Android's widgets, tiles and shortcuts are Ardia's own. iOS attaches a SHA-256 HMAC of the link, keyed with
  32 random bytes stored in the app group's `System/link-signing-key`. Android attaches its install key from
  `noBackupFilesDir` to the explicit intent. Only a signed link (source `extension` or
  `shortcut`) or an intent can start the microphone, run a search at once or switch to incognito; an unsigned
  `ardia://voice`, `ardia://search?q=` or `ardia://incognito` only opens the search field in the current browsing mode.
  Replay after an upgrade or onboarding keeps the original source. URL limits count 32 KiB of UTF-8 in the address
  received at each boundary. Titles and queries keep up to 1,024 and 2,048 UTF-16 units without splitting a
  surrogate pair. The Share sheet on both platforms cuts text to the query limit before it signs the search link.
  Try it: `xcrun simctl openurl <udid> ardia://voice` shows the field and never the microphone.

#### Sync on iPhone

`ArdiaPhoneSync` on iPhone wraps the SwiftUI app's `SyncService` (ArdiaKit's ArdiaSync) whole, behind the same
interface and events as Android. `PhoneSyncHost` owns the one service: `AppDelegate` creates it in
`didFinishLaunching`, registers the background refresh task (`com.ardia.browser.ios.sync`) and starts it, so a
background launch with no scene runs a cycle without React Native. `SceneDelegate` tells it when the app becomes
active and resigns. Keys, the phrase's entropy and sealed bytes stay in Swift; only the typed phrase crosses, to
`connect`.

- **Continuing the SwiftUI app's sync.** Same bundle id, same container: the service reads `Application
  Support/Sync` (`sync.json`, `sync-state.nns`, `sync-journal.nns`, `sync-snapshot.nns`) and the `Ardia Sync Key`
  Keychain item, so a tester's phone keeps its device id and folder with no new connect.
- **The phone's data.** `packages/phone/ios/PhoneSync` (a Swift package the Podfile links into the pod) reads
  `Library/Application Support/SQLite/browser.db` off the main actor, with one connection and one read transaction per cycle;
  the same rules as Android (open web tabs, 30 newest per profile, visits by page and profile, a newer
  `user_version` fails the cycle). The iOS reader holds the database location lock through close and skips the
  cycle if the store is missing or has no schema. Quarantine holds the same lock through publication. A busy or
  locked read skips the cycle
  and schedules up to three retries. The reader copies pending history removals before opening the SQLite snapshot
  so an acknowledgement during the read can't let a deleted visit back into sync.
- **Sync's writes.** The inbox is `Application Support/PhoneSync/inbox.json` (excluded from backup), in Android's
  format and with its rules: replays add nothing, removals are merged and never dropped, an unreadable file is set
  aside, the next write refused and `inboxProblem` set.
- **Telemetry.** The existing sync usage counters cover Android's Google Drive integration. iPhone's native
  pending counts share the consent gate, but the sync host can run without React Native and has no reliable view of
  Expo's Incognito session. Counting SQLite read outcomes would require a new privacy-state bridge. This change
  adds no usage fields and verifies the retry and acknowledgement behavior in Swift tests.
- **Waiting for the import.** While the SwiftUI app's `Browser.store` exists and `legacy.markImported()` hasn't
  written `Application Support/PhoneSync/legacy-imported.json`, the source refuses to read and no cycle runs, in
  the foreground or in the background task; status says it is waiting. `legacy.imported()` reads the marker.
- **Widgets.** The host writes the Mac tabs widget's app-group snapshot with ArdiaDesign's `WidgetExporter`, the
  SwiftUI app's code, whenever the synced view changes. The snapshot also lists every Space (id, name, color,
  icon, default, the phone's selected one) with the Macs that receive tabs in it, and those Macs with when they were
  last seen, for the share sheet. Older snapshots still decode. The writer trims widget tabs to the same 512 KiB
  limit the reader enforces, keeping the share targets. Test builds can export demo snapshots for the share sheet.
- **Pages shared to a Mac.** The app owns the sync key and folder. The iOS extension writes a send with the chosen
  device and selected Space to `System/Inbox/<id>.json` and posts `com.ardia.browser.ios.share-outbox`. The app
  checks the outbox when it becomes active, when it receives the signal while running, and during background
  refresh or processing. It schedules and re-arms a network processing task while sync is enabled, even if the
  queue is empty. iOS decides when background work runs. An extension signal cannot start an app the system
  suspended or the user force-quit.
- **Send outcomes.** The outbox uses one UUID through retries and waits for sync to report publication. A cached
  list missing the requested Space waits for a settled sync view before falling back to the same device’s first
  Space. Sync can report a Space removed after acceptance or a send too large to publish. Final failures, including
  seven-day expiry, stay in the outbox until a notification arrives or the user sees an in-app toast. An earlier
  warning does not clear a later final failure.
- **The share sheet.** Safari's preprocessing script supplies the page URL and title. That page takes precedence
  over separate URL and text attachments. A Safari `.oversizedPage` result refuses the entire share. An oversized
  typed URL blocks text fallback from its own provider. A valid URL from another provider can still win.
  The sheet shows the chosen Mac's Spaces, with recently used Spaces first and search when there are more
  than eight. When several links remain, it asks which to use. It offers Search in Ardia for plain text.
  Within ten seconds, a page sent to the same destination counts as one send. The extension checks and
  updates its recents file under a lock shared by all instances.
- **Opening on iPhone.** Add to iPhone queues an `.add` item until the app commits its background tab to SQLite.
  The app holds those items in arrival order during onboarding. Open in Ardia attempts to save an `.open` item
  before requesting the handoff. A full inbox can prevent that save. A saved fallback remains until JavaScript
  acknowledges the link or the item expires. The app keeps a receipt for the request UUID after acknowledgement,
  so a replay cannot open the link again while the receipt is retained under the storage cap.
- **Test build.** `ARDIA_TEST_BUILD=YES` on the xcodebuild line sets `ArdiaTestBuild` in Info.plist and
  `EXPO_PUBLIC_ARDIA_LAB=true` in the JS bundle phase; it is `NO` in the project, so a store build has no lab, no
  demo and no logging hooks. In a test build, `-ArdiaSyncDemo YES` swaps in `SyncService.demo` unless sync is set up,
  and `-ArdiaPageLab YES` opens the page lab. With Metro, start it with `EXPO_PUBLIC_ARDIA_LAB=true`.
- **Background refresh.** The app registers the task at launch and submits a request each time it resigns
  (the simulator's log shows `submitTaskRequest: <BGAppRefreshTaskRequest: com.ardia.browser.ios.sync …>`). On the
  iOS 27 simulator, `_simulateLaunchForTaskWithIdentifier:` from lldb on a backgrounded, suspended app did not run
  the handler. To check it on a device: run from Xcode, send the app to the background, pause, run
  `e -l objc -- (void)[[BGTaskScheduler sharedScheduler] _simulateLaunchForTaskWithIdentifier:@"com.ardia.browser.ios.sync"]`,
  continue, and look for the Mac's latest send in `Application Support/PhoneSync/inbox.json`.

#### Passwords on iPhone

The iPhone fills synced Mac passwords only inside Ardia (#5700). Turn on **Fill Passwords from Your Mac** in
Settings › Passwords and focus a username or current-password field on a matching HTTPS site. Ardia surfaces a
compact Liquid Glass password pill right above the keyboard inside the tab (or you can choose **Fill Password** in
the page menu), lists only logins for that exact HTTPS origin, and asks for Face ID or the passcode before opening
the chosen password. Normal and Incognito tabs use the same native path with their existing separate WebView data
stores. There is no credential-provider extension or system AutoFill setting to enable. After you sign in, Ardia
offers to save a new password or update a changed one, and the saved login syncs to the Mac (#5702, below).

- **Storage.** The existing sealed mirror and sync lifecycle remain. `LoginFiles.shared` uses the app's private
  `Application Support/Ardia/InAppLogins` directory for `index`, `off`, `enabled` and `vault.lock`.
  `enabled` is an atomic local preference, off unless explicitly enabled. It is not synced. The index has complete
  file protection, is excluded from backup, and is replaced by writing a temporary file, syncing it and renaming it.
  Stranded temporary files are removed during activation and revoke. Reads use `O_NOFOLLOW`, require a regular file
  within the byte bound and verify the index's digest, activation, connection and AES-GCM seal.
- **Keychain.** The default app Keychain holds only this vault's `state`, `key-tag` and `key` accounts under the
  dedicated service `com.ardia.browser.ios.in-app-logins`. All three are nonsynchronizing and
  `kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly`. The `key` item also requires `SecAccessControl(.userPresence)` and
  still carries the `(activation, connection)` `KeyTag` in its `kSecAttrGeneric` attribute for authenticated fills.
  `key-tag` mirrors that non-secret `KeyTag` without `.userPresence` so `KeychainLoginStore.keyTag()` and
  `LoginsPublisher.binding()` never read encrypted attributes from the `.userPresence` item and never trigger Face ID
  outside an explicit fill; `keyTag()` checks `key` existence only with `kSecReturnPersistentRef` and a non-interactive
  `LAContext` (`interactionNotAllowed = true`). State binds the activation, connection, serial, canonical content
  digest, index-file digest and `indexKey`. The index is sealed under `indexKey`; its password values remain sealed
  under the sync core's `password_key`, derived natively by `PasswordKey.derive`. Neither is a plaintext password cache.
  Revoke attempts the exact `state`, `key-tag` and `key` deletions, never a group-wide deletion that could remove
  unrelated account or sync credentials.
- **Production cutover.** The retired extension design had no supported signed release. This app-private service and
  directory are a fresh production store, not a claim that old shared-group test data was deleted. Reset scratch
  installs from that design before verification. The credential-provider target, entitlement, shared login Keychain
  group and provider archive checker are removed. The existing App Group stays for Share, Open and Widgets. The
  main app carries `NSFaceIDUsageDescription`; default-browser and passkey signing are separate features.
- **Publication and removal.** `LoginsDriver` supplies the app-owned enable state to `LoginsPublisher`'s existing rule
  table. No connection or an off setting revokes; a malformed or mismatched state revokes; a transient unreadable
  state or a folder not yet read holds. A current view activates only without an old state. Any eligible-set change
  revokes before creating a new activation, so a pick from the old view becomes stale. An unchanged view does nothing.
  Activation adds the key, writes the index and adds state last under `VaultLock`; failure revokes before releasing.
  Turning filling off or choosing Remove Passwords first disables the live session, then revokes, so refresh cannot
  immediately republish it. Failed preference writes keep filling off in the running process, report the existing
  save/off failure flag and retry saving off. Failed removal keeps the "Passwords Are Still on This iPhone" notice
  with its retry in Sync settings. Revoke retries until cleanup settles.
- **Sync transitions.** Stop Syncing, reset and connection replacement drop the live logins connection before awaiting
  revoke. Change Folder only publishes after a cycle of the new connection has read its folder. The in-memory view
  and the companion's last emitted view are cleared at a connection change. Transitions run serially in
  `SyncService`; cycles pause during a transition. A transition whose 120-second deadline expires loses its
  task-local `SyncLease`, its engine is disowned and detached by identity, and saved metadata is reopened once the
  queue settles. Local writes and removals reject a revoked lease even if a suspended body later returns. Demo mode
  revokes. These guards are independent of the password picker.
- **Page binding.** `PageViewPasswords` captures the initiating host, its window scene, the shown-tab generation,
  navigation generation, committed document, live WebView, exact canonical origin and `PhoneLoginSession`.
  It requires an attached, visible, unparked page at rest, a committed secure network document, protected data,
  no provisional load or failure, and the same live driver, connection and setting. Synthetic `loadHtml` documents
  with an HTTPS base are ineligible. Switching away and back, navigation, host replacement, backgrounding or a
  session change invalidates an attempt before dispatch.
- **Field binding.** `PagePasswordFields` installs a fixed script only in the main frame of its dedicated
  `WKContentWorld`, `ArdiaPasswordFields`. Structured `callAsyncJavaScript` arguments carry a one-shot nonce and,
  only at commit, the selected credentials. Preflight captures the document, selected field, form owner and
  destination, and classifies the form into one of three unambiguous modes: `pair` (one editable username and one
  editable current-password input), `password` (one editable current-password input with no username input, such as
  step 2 of two-step sign-in or re-auth), or `username` (one login-identifier input with `type=email`,
  `autocomplete=username|email|webauthn`, or an explicit login name/id and no password input, such as step 1 of
  two-step sign-in). Step-1 `username` fills write only the already-displayed username without opening the password
  key or prompting Face ID; `pair` and `password` fills require Face ID/passcode and `LoginsFill.complete`. Commit
  consumes the binding, checks HTTPS and exact `location.origin` and effective origin, and requires the same
  connected, visible, editable nodes, form, destination and unchanged values. New-password and one-time-code fields,
  hidden or replaced fields, cross-origin frames, ambiguous forms and downgraded or cross-origin form destinations are
  refused. Documents with more than 2,000 inputs or form-destination overrides are refused. `pagehide` clears the
  binding. The script writes through the native input setter, sends input/change events and never submits the form.
- **Keyboard suggestion pill.** Inside the `ArdiaPasswordFields` isolated world, trusted `focusin` on a fillable
  `pair`, `password` or `username` target with a safe same-origin HTTPS form destination posts `{kind:"focus"}` to
  `ardiaLoginReport`; moving focus elsewhere, blurring into an iframe, or `pagehide` posts `{kind:"blur"}`. Native
  (`PageLoginOffers`) verifies the main frame, isolated world, HTTPS sender origin matching the committed URL, live
  `PhoneLoginSession`, foreground active scene and page binding, and rate-limits focus reports to 20 per 10 s per tab
  and document (`LoginFocusBudget`). When exact-origin logins exist and room remains above the keyboard
  (`KeyboardVisibilityRules.offerPillFrame`), `PageView` pins a native `PageLoginOfferButton` Liquid Glass capsule
  directly above the keyboard, adds bottom clearance to `webView.obscuredContentInsets`, and supports swipe-down
  dismissal: a single match shows the username for one-tap fill (`fillsSuggestion`), while multiple matches show a
  compact `UIMenu` (`fillsList`, up to 8 rows with an "All Passwords…" escape hatch into the searchable
  `PageLoginPicker`). Every tap verifies the captured page identity and runs `PagePasswordAttempt` preflight before
  committing. Keyboard hide, navigation, tab switch, parking, pinch, resigning active, backgrounding or a session
  change clears the pill immediately.
- **Authentication and handoff.** A native picker uses `LoginPicker.rows` for the exact origin, including its
  nondefault port, with at most 500 rows and a search capped at 200 characters. One attempt-scoped `LAContext`
  evaluates `.deviceOwnerAuthentication`; the same authenticated
  context reads the key with additional interaction disabled. `LoginsFill.complete` reopens the shelf and checks
  the pick's activation, key tag and row under the vault lock. The main-actor fill uses a no-wait lock acquisition,
  rechecks its native target and live session in the synchronous delivery closure, and directly dispatches the fixed
  WebKit commit script. It releases the lock before awaiting the renderer. Duplicate attempts and automatic resend
  after a timeout or missing acknowledgement are refused. The context is invalidated on every exit.
- **Dispatch boundary.** Revocation, navigation or cancellation observed before dispatch prevents handoff. A WebKit
  call already dispatched cannot be recalled if a revoke or tab switch arrives before its callback. Its isolated-world
  binding confines mutation to the original document and fields; the callback is not an undo operation. A successful
  dispatch is not counted as a fill: the renderer must confirm the expected values were written. After a fill, the
  authorized page can read its own fields as it can when the person types them. Password strings and copies made by
  WebKit cannot be wiped; the native opener wipes its decoded buffers and key bytes. No password or username passes
  through React Native's logins API, which takes a page ID and returns a boolean or status flags and a count.
- **Save and update.** The `ArdiaPasswordFields` world posts nothing until native arms the document. On each commit,
  finish and tab show, `PageLoginSaves` arms a fresh random token for that tab's committed document only while the tab
  isn't Incognito, the document isn't synthetic, filling is on with a live sync session, **Offer to Save Passwords** is
  on (default on; a local `save-offers` file beside `enabled` holds only "off") and the canonical origin isn't on the
  never list; otherwise it disarms the world and drops any pending submission. Armed, the world listens in the main
  frame and capture phase for trusted form `submit`, Enter in a password field and clicks on a submit control that has
  a form. It reads the form's controls (or, for a formless field, the document's inputs with no form), requires exactly
  one visible password field (connected, enabled, with client rects, computed visibility not hidden or collapse) that
  isn't a one-time code, and takes the last visible text, email or tel field before it as the username, possibly
  empty. Values come from the value getter captured at document start; passwords over 4,096 UTF-8 bytes, usernames over
  512 JSON-escaped bytes and ill-formed strings are dropped, and the same values aren't repeated within 2 s. It posts
  `{kind:"submit",armed,field,username,password}` to the `ardiaLoginReport` handler registered for that world only,
  then checks the field 1 s, 2.5 s and 5 s later and posts `{kind:"gone",armed,field}` if it was removed or hidden.
  Native checks the token, the tab's current document, the shown tab and the sender's security origin against the
  origin recorded at commit (the fill's `RequestedOrigin.canonical`) before `SubmissionReport.parse` reads the
  password. Submissions are charged at most 5 per 10 s per tab and document; a new document resets that, `gone`
  reports never charge and count only for the pending submission's field. Only the latest submission per tab is kept,
  in a `LoginSubmission` whose bytes are zeroed when decided, replaced or refused, after 60 s, on tab close, on disarm
  and when protected data goes away. The tab's own profile is read from the phone's `tabs` table by page id (the
  selected profile only for an unassigned tab; a tab with no row isn't offered), and its logins owner from the sync
  view. The tab's next committed document within 60 s, or a `gone` report on the same document, prompts while that tab
  is shown, unparked and the scene is active. Native seals the password with the sync keys (`SyncService.sealLogin`,
  bound to that engine and logins connection; the seal is deterministic), wipes the plain copy and compares the seal,
  byte for byte, with the encrypted mirror's rows for that owner and exact origin: the same username and seal prompts
  nothing, the same username with another seal asks **Update Password?**, anything else (or an unreadable mirror) asks
  **Save Password?**. A non-blocking, swipe-up-to-dismiss Liquid Glass banner (`PageLoginSaveBanner`) appears at the
  top of the tab showing the username (or "No username") and host with Save or Update, **Never for This Site** (Save
  only) and a close / **Not Now** control. A provisional navigation, a commit, switching or parking the
  tab, backgrounding or a session change dismisses it, and the answer is acted on only if the tab and session are
  still current. Save and Update run only if the same `PhoneLoginSession`, engine and logins connection are still
  live. They call `companionSaveLogin` with only the tab's profile, the logins owner the decision was made against,
  the origin, the username and the seal; the companion refuses if that profile's owner has changed, records the
  revision it saw, drops the save if any device wrote that record since, and expires a save not published within 10
  minutes. Ardia then waits, at most 30 s, for the next completed sync cycle and counts the save only when the synced
  view holds exactly that seal for that owner, origin and username. A refusal, a failed cycle, the timeout or another
  value winning shows "Ardia couldn’t save this password." once. Never adds the origin to the local `never-saved`
  list (at most 500, oldest dropped, never synced), which **Clear Never-Saved Sites** empties; if the list can't be
  written the site is skipped for this session only and nothing is counted. A failed Clear changes nothing: the
  stored list, the sites skipped for this session and the count all stay. A failed Offer to Save write leaves the
  switch as it was, except a failed "off", which holds off for this session and reads as off. Neither failure sets a
  flag in the state. The logins module's state returns `offersToSave` and `neverSaved`, and
  `setOffersToSave` and `clearNeverSaved` emit `onLoginsChange`.
- **Bounds.** The companion and native mirror share limits: 5,000 logins, a 4 MiB aggregate budget, at most 256
  contributing owners, usernames of at most 512 JSON-escaped UTF-8 bytes and Base64 seals of at most 8 KiB. Profile
  names fit 192 UTF-8 and 384 escaped bytes. Each row adds at most 640 bytes and the file adds 1,024 header/framing
  bytes, for a maximum index of `4 MiB + 5,000 × 640 + 1,024`. `LoginRecords` and `SyncLoginsParityTests` keep these
  bounds aligned with the shipped companion. Only canonical HTTPS origins pass both sides' guards; an HTTP login,
  subdomain or different nondefault port never matches another saved origin. Malformed, passwordless and over-budget
  rows are not offered.
- **Counts.** The app uses consent-gated `PendingCounts`, sampled for the operation's sharing window. A confirmed
  native-picker fill increments `autofill_fills_list`; cancelled or failed authentication and failed password opening
  use `autofill_auth_cancelled`, `autofill_auth_failed` and `passwords_open_failed`. No per-page password operation is
  counted in Incognito. Mirror write/removal failures use `passwords_store_failed`. Saving counts
  `passwords_save_offered` when the prompt shows, then `passwords_saved` or `passwords_updated` (only once the synced
  view holds the saved seal), `passwords_save_never` (only when the never list was written) or `passwords_save_failed`. With sync on, each launch sends
  `passwords_mirrored_bucket` and the legacy field `autofill_provider_enabled`, which now means the local in-Ardia
  filling setting on both phones, not an OS provider. Counts contain no URLs, site names, usernames or passwords.
  `autofill_fills_suggestion` counts direct suggestion-pill fills on both Android and iPhone; `autofill_fills_list` counts multi-match menu/picker fills.
- **Verification.** Run the password and sync-logins suites through `scripts/agent/run` on a Mac, including the
  opener vectors, hostile origins and bounds, state/key/activation checks, revoke and connection transitions.
  Verify scoped Keychain deletion in the running app as well. Run the phone's node tests and typecheck as its CI does.
  A simulator proof must also exercise the
  page-menu action with system AutoFill providers off, normal and Incognito server-accepted logins, cancellation,
  changed documents/fields, wrong origins and form destinations, and revoke before dispatch. See
  `.agents/guides/testing.md` › iPhone password filling. Simulator Keychain ACL behavior and simulated Face ID do not establish
  signed-install or hardware enforcement; report those separately.

- **Folder.** iCloud Drive › Ardia Sync, the Mac's default. iOS gives an app no path into iCloud Drive without a
  container entitlement, and the Mac writes there without one, so the iPhone asks for the folder once with the system
  folder picker and keeps a security-scoped bookmark. Picking iCloud Drive itself works too: the app looks for Ardia
  Sync (or Netnyahoo Sync) inside it. Reads and writes go through `NSFileCoordinator`, which makes iCloud bring files
  down; dataless files are reported as pending, as on the Mac.
- **Joining.** The Mac's Settings › General › Sync › Connect Another Device shows a QR code of the phrase. The iPhone scans it
  (or takes the 24 words typed or pasted), checks the checksum, and checks that the folder holds that phrase's chain
  before saving anything. Its errors are the Mac's. A different phrase entered after a failure clears the old error
  and, with a folder already chosen, tries again at once (`SyncConnectFlow`); the same words retyped don't.
- **Keys.** The phrase's entropy is kept in the Keychain (`Ardia Sync Key`, this device only,
  `AfterFirstUnlockThisDeviceOnly`, so background refresh can read it). The sync state (replica, base, version
  vectors, journal) is sealed with the file key in the app's container, like the Mac's `sync-state.nns`.
- **What the iPhone writes.** `dev:<id>` (its name), `tabs:<id>` (its 30 most recent open tabs), history visits as
  `h:<url>` (the Mac's union rule), `send:` records, and a new `bm:` bookmark in Other Bookmarks when you Pin to Mac
  (never from an Incognito tab, never an edit or delete of an existing bookmark). A page is pinned once: when the
  profile's bookmarks already hold its URL, Pin to Mac writes nothing, and `companionAddBookmark` refuses the
  duplicate too. It never writes settings, profiles, pins or passwords, keeps every record it doesn't use untouched in
  its replica, and doesn't compact; Macs do. `companion.test.ts` holds it to that against a fake Mac writing every
  kind of record today's Macs write and a kind no build knows yet.
- **What it reads.** Device names, profiles (`prof:`, `pth:`), the search engine settings (`set:searchEngine`,
  `set:customSearchUrl`, `set:customSearchEngines`), the look (`set:interfaceStyle`, `set:appearance`), and per
  profile the other devices' tabs, pinned tabs and groups, bookmarks and history, and the Mac's saved logins (`pws:`),
  still sealed: only native code opens them for filling inside Ardia (Passwords on iPhone, above).
- **Devices.** Settings › Sync lists the other devices by name, with no time: a device writes only when its own data
  changes, so the newest file from an idle Mac can be hours old. The list is ordered by each device's newest change.
- **Cycle.** On launch, on returning to the foreground, every 15 s in the foreground, 3 s after a local change, on
  pull to refresh, and in background app refresh.

**Code shared with the Mac.**
- Swift: `packages/sync/ios/Core` (recovery phrase, keys, file format, the vault) is the code the Mac runs, built for
  iOS through `packages/sync/Package.swift`; its macOS-only parts are behind `#if os(macOS)`.
- TypeScript: the merge (`packages/sync/src/scope.ts`, `hlc.ts`, `canon.ts`, `order.ts`) and the omnibox
  (`packages/core/src`) run in JavaScriptCore. `node apps/phone/scripts/bundle-shared.mjs` strips the types and writes
  `ardia-sync.js` and `ardia-core.js` into `packages/phone/ios/ArdiaKit/Sources/ArdiaShared/Scripts` from
  `packages/sync/src/companion/index.ts` and `packages/core/src/mobile.ts`. The bundles are checked in, Android
  compiles the same `ardia-sync.js`, and `--check` (run by the sync and core test scripts and `ios.yml`) fails when
  one is out of date. So a merge rule changed on the Mac is the phones' rule after the next bundle.

**Tests.**
- `scripts/agent/deadline -- swift test --package-path packages/phone/ios/ArdiaKit --scratch-path <scratch>` (the
  wrapper stops swiftpm-testing-helper too, which a plain `timeout` leaves running): sync end to end over a real vault
  with a fake Mac, the browser layer (tabs, archive, blocking, omnibox, reader extraction in a real WKWebView), the
  JavaScriptCore bridge and the design pieces. `SyncThroughICloudTests` carries files the way iCloud Drive does: late,
  out of order, as `.icloud` placeholders, with conflict copies; its soak runs hours of random edits on a test clock.
- `swift test --package-path packages/phone/ios/PhoneMotion` and `packages/phone/ios/PhoneSync`: the phone's own Swift.
- `ios.yml` runs all three, the sync core's Swift tests and the bundle check on pull requests and pushes to `main`
  that touch `packages/phone/ios`, `packages/sync`, `packages/core` or the bundler.
- Left for a person: a real iPhone and a real Mac on one iCloud account (scan, pick the folder, watch tabs, history,
  bookmarks and sends go both ways, a reboot keeps the folder). The simulator can't sign in to iCloud Drive.

A `WKWebView` is made only once the app has a window (`WebEngine.canMakeWebViews`). UIKit gives a gesture recognizer
its delayed-touch dispatcher when it is created, so a web view built before the scene's window aborts on its first
scroll touch (`-[UIGestureRecognizer _delayTouchesForEvent:inPhase:]` inserting nil).

Edge swipes for back and forward are WebKit's own gesture. Simulator automation (agent-device swipes and pans from
the edge) has never triggered it; check it with a finger on a device or with the mouse in the Simulator window.

The first build takes about 25 minutes on a busy Mac; a native-only change rebuilds in 3 to 5, since the codegen and
Expo provider phases publish only files that changed.


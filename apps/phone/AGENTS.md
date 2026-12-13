# Phone: iPhone and Android

Rules for `apps/phone` and `packages/phone`. The root `AGENTS.md` still applies; the phone's architecture and
tooling are in `apps/phone/ARCHITECTURE.md`.

## Platform capabilities

Before adding an entitlement or a release signing requirement, read the vendor's documented platform availability.
A macOS or Mac Catalyst entitlement is not evidence of an iOS requirement. Verify the supported browser API path,
the effective signed binary and provisioning profile separately from simulator behavior. A successful simulator
ceremony does not prove entitlement enforcement or that a newly added key caused the success.

## Both phones get the same features
- **Every feature and fix reaches iPhone and Android.** Code in `apps/phone/src` is shared, so it is on both by
  default. When a change needs native code, write the Swift (`packages/phone/ios`, `apps/phone/ios`) and the Kotlin
  (`packages/phone/android`, `apps/phone/android`) in the same PR.
- **The implementation may differ, the feature may not.** Each phone uses its own native pieces where it has them.
  What the user can do, and what it remembers, is the same on both.
- **Check it on both phones** (a simulator or a real phone each) before calling it done.
- **When one phone can't follow in the same PR,** say so in the PR description, open an issue for the other phone,
  and add a row to "Known gaps" below. Delete the row in the PR that closes the gap.
- **Read "Known gaps" before starting phone work.** When your change touches an area with a gap, close the gap as
  part of it when that is reasonable.

## Known gaps
From a source read on 2026-12-01 (commit 2743a60388), not from running the apps. Check a row on a phone before
building from it.

On iPhone, missing on Android:

| Feature | Android today |
|---|---|
| Sync with the Mac: synced tabs, Spaces, Send to Your Mac, the Mac's tabs widget (#5710) | built, but off in release builds (`SyncOffer.kt`, lab builds only) |
| Search opening from the address bar morphs the bar's pill into the panel (#7240) | the panel springs up from 36pt below at 94% scale, like the unanchored open, without growing out of the pill |
| Durable Share to Mac delivery with a notice for expired or rejected sends | Android saves the chosen device and selected Space. `ShareResumeWorker` (Expo) and `PendingSends` (native) still drop interrupted sends after 24 hours without a notice. |
| Choose a Mac's Space, add the page to a Space on the phone, or pick one of several shared links (#8430) | The Android share sheet sends to the Mac's selected Space. It has no snapshot of the Mac's Spaces, Add to Phone action, or multi-link picker. |
| Search opened with + grows out of the + button and folds back into it on every cancel, reopening from wherever the fold is (#8345) | the same unanchored open; the + only lifts on touch-down. The shape can ship in Reanimated in `TrayLayer` (a childless glass backdrop springing `left`, `top`, `width`, `height` and `borderRadius` from the measured + to the panel), no Kotlin |
| The search field's Incognito eyes close with a blink when Incognito turns on and open again when it turns off, with a light haptic as they close | in Android's Classic design, `IncognitoMark` swaps to its closed state with no animation (an AnimatedVectorDrawable from the open to the closed mark would match; Material You's `MaterialSearchTray` already animates the eyelids in `MaterialSearchBarView.kt`); neither Android design plays the light haptic as they close |
| The bar unfolds at the bottom of a page and projects velocity ahead so a fast fling can cross the fold threshold on its first frame (#8343) | Android's tracker keeps the bar folded at the end of a page and has no fling projection |
| In Anywhere mode, an in-history page swipe that starts while the last in-history swipe settles is taken, so two quick back swipes go back twice; a settling close or reopen past history still blocks another swipe (Edges mode keeps WebKit's built-in in-history edge gesture) (#8343) | Android's `busy` still refuses it |
| Downloads ask first (`Download “name”?` with View or Cancel, and Download) | Android still starts a page's download straight away |
| A certificate error offers Show Details and Visit Website, which lets that host, port and certificate through for the session | Android cancels every certificate error and shows only Try Again |
| A long press on a link shows a live preview of the page above the menu | Android shows the menu only |
| The page runs under the status bar and the bottom bar, with UIKit's soft scroll edge under the status bar and no tone strip | the page stops at the bars and the page view paints the bands they cover in the bars' colours (`obscuredColors`); WebView has no `obscuredContentInsets` and no scroll edge effect |
| Pull to refresh ends when the reload commits, with the system's grey spinner | the spinner waits for the load to finish, with an 8 s fallback (`pull_refresh_timeouts`), in the accent blue |
| Grid tiles zoom open into the page and the page zooms back into its tile | the grid cuts to the page and back (`tabSwitchCuts()`), like the Android stack |
| Grid tiles reorder by dragging, and drag out to other apps as links | grid order follows tab position, with no drag; long press opens the menu |
| Page menu system switches and adjustable Page Zoom stepper ([#8608](https://github.com/ardia-browser/ardia/issues/8608)) | drawn switches and separate zoom buttons |

On Android, missing on iPhone:

| Feature | iPhone today |
|---|---|
| Open in App row in the page menu (#8377) | not shown; iOS has no API to check whether a universal-link app is installed without opening it |
| Sync through Google Drive (#6549) | iCloud Drive sync |
| The page's own player kept by the mini player while embedded frames crowd its 8-frame and 16-token bounds (#6377) | the entry updated longest ago is dropped, main frame or not |
| Site icons fetched only from the public web (#6321) | favicons, Space tiles and the Mac tabs widget follow redirects to any address |

Waiting on the owner (the other phone may have no way to match):
- Handoff of the current page between iPhone and Mac.
- Search and Voice Search widgets on the Lock Screen.
- Checking for and installing updates inside the app (Android); iPhone updates through TestFlight and the App Store.
- Assistant phrases for search, voice search, Incognito and opening a link (#5713). Google's assistant reads an app's
  actions only from a Google Play listing, and Ardia for Android ships as an APK. Automation apps can already start
  all four through the `ardia://` links and `WEB_SEARCH`.

## Intended differences
These are decided and are not gaps:
- iPhone uses the system context menus and action sheets; Android draws its own menus.
- Pinch to Summarize and Browse for Me use Apple Intelligence on iPhone, and Gemini Nano or the user's connected
  ChatGPT plan on Android.
- Android's interface styles are Material You (its default) and Classic; iPhone's are Glass (its default) and Classic.
  Liquid Glass is iPhone's only.
- Control Center controls on iPhone are Quick Settings tiles on Android.
- Full Page screenshots on iPhone is Capture more on Android.
- Page Zoom scales the whole page on iPhone and only the text on Android (`pageZoomScalesTextOnly`, #5711).
  WebView has no equivalent to `WKWebView.pageZoom`. The three attempts and their failures are in
  [the phone docs](ARCHITECTURE.md#the-page-view).
- Clearing cookies and cache on Android clears all time. History follows the chosen range. The WebView APIs are
  listed in [the phone docs](ARCHITECTURE.md#the-page-view).
- Incognito on Android requires System WebView profile support (`MULTI_PROFILE`, added in WebView 119).
  On older WebViews, Ardia asks for a WebView update.
- iPhone puts open and archived tabs in Spotlight (#5712). We found no documented way for a sideloaded app to put
  those tabs in Pixel system search on Android 15 or 16. See [System entry points on Android](ARCHITECTURE.md#system-entry-points-on-android).
- Synced passwords fill only in Ardia's own tabs, including private tabs, on both iPhone and Android
  (owner, 2026-12-03).

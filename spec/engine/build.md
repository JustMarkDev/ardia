# Building the engine from source

Ardia runs on ArdiaCore: Chrome's own framework (`//chrome:chrome_framework`) built from our Chromium tree, with our
layers linked in. The tree is **Chromium 159.0.8154.112** (`CHROMIUM_VERSION` in
`env.sh`), plus **Helium** 0.23.4 (helium-chromium) and 0.23.4.1 (helium-macos) minus a short skip list, then our
patch series. Nothing of CEF's is checked out or built. CEF left the tree
on 2026-10-09. The [patch inventory](#cefs-117-patches) records the remaining Mac fixes,
shared private-profile lifetime, empty-strip colour and background-mode build fixes, and the
autofill bubble safety fix. The seams ArdiaCore used are now our own hooks H1–H6
([below](#our-hooks-in-chromes-code)). The framework is still named "Chromium Framework". Crashpad stays off.

What the build adds:

- **H.264 / AAC.** Set with `proprietary_codecs=true` and `ffmpeg_branding="Chrome"`; H.264 decodes
  through VideoToolbox.
- **Chrome's release optimisations**, as Helium ships them: an official build with ThinLTO and PGO (Chromium's own
  mac-arm profile).
- **Helium** (`HELIUM_TAG` and `HELIUM_MACOS_TAG` in `env.sh`, pinned by commit in `helium-pins.ini`). It is built on
  ungoogled-chromium: its series, domain substitution and name substitution strip Google's background services and
  rename the product, and we rename it again, to Ardia. Helium's own services stay off, and the Chrome Web Store,
  extension updates and the security components still reach Google. See [Helium](#helium).
- **Our patches**, in `engine/patches/`, applied in the order `engine/patches/series` gives (see
  [The patch series](#the-patch-series)). Each row says what the patch does and when it can go: when upstream,
  Helium or Ardia changes so the patch has nothing left to do, or "never" for Ardia's own features:

| Patch | What it does | Removable when |
|---|---|---|
| `chromium-helium-branding.patch` | First in the series: Helium shows as Ardia, and its services, update feed and crash server can't be reached, for the literals in source that name substitution and `ardia_resources.txt` don't reach. `helium::ShouldAccessServices` is false whatever the prefs say, and every services URL (`kHeliumDefaultOrigin`, `kHeliumDummyOrigin`, `kHeliumConnectivityCheckURL`) is the unresolvable `services-disabled.qjz9zk`; the update feed and the crash upload URL are empty (no switch sets one) and the crash product is Ardia. Helium's internal-page scheme alias isn't rewritten, classified or shown (the engine shows chrome://, the app shows ardia://; Helium 0.23.3 stopped registering `helium:` as a URL scheme itself in #3153). Extension update pings go to no domain (they did to helium.computer). chrome://credits names Ardia and its repository and keeps Helium's GPL-3.0 entry; chrome://crashes files bugs on Ardia's tracker; the Safari import dialog loses its link to Helium's wiki; screenshots save as `ardia_screenshot*.png` and the Web Store's button says "Add to Ardia"; chrome://flags loses the Proxy server and Proxy bypass list flags (Helium 0.20.1's; on a real profile ArdiaCore drops `--proxy-server` from the browser's command line after chrome://flags apply, so they did nothing there) and Helium's colours; Helium's own flags (their `ardia-*` ids, chrome://flags text, and the removed updater channel and update server flags) are in `chromium-helium-branding-mac.patch` and `chromium-helium-branding-linux.patch`. `cr:chrome-product` is Ardia's mark, Helium's indigo palette is reverted (`helium-color-scheme`), the onboarding page and Helium's uBlock Origin aren't registered (their `-off` patches leave out their paks), and `chrome/app/theme/chromium/BRANDING` is Chromium's again (Ardia builds with its own, `chromium-branding.patch`) | Never while the tree carries Helium; a hunk goes when Helium drops the literal or service it covers |
| `chromium-helium-branding-mac.patch` | The Mac half of the branding patch: Helium's own flag switches (`helium-noise*`, `helium-split-clienthello`, `helium-native-frame-materials`, …) are `ardia-*`, their chrome://flags text says Ardia, Helium's update channel and update server flags are gone, and the full disk access dialog Helium carries (from Brave) has no help link to Helium's site | With `chromium-helium-branding.patch`: a hunk goes when Helium renames or drops the flag, or drops the dialog's link |
| `chromium-helium-branding-linux.patch` | The Linux half of the branding patch: the same flag switches, chrome://flags text and removed update channel and update server flags as the Mac half, on Linux's copy of `helium_flag_choices.h` and `helium_flag_entries.h`, which since Helium 0.23 is the same as the Mac's (both rename `helium-middle-click-paste-enabled`) | With `chromium-helium-branding.patch`: a hunk goes when Helium renames or drops its flag |
| `chromium-browser-tests-without-background-mode-mac.patch` | Gates the Mac browser-test dependency on the background extensions target. Ardia sets `enable_background_mode=false` | Chromium gates the dependency itself |
| `chromium-browser-tests-without-background-mode-linux-win.patch` | Gates the Linux and Windows browser-test dependency on the background extensions target. Ardia sets `enable_background_mode=false` | Chromium gates the dependency itself |
| `chromium-private-profile-browser-lifetime.patch` | Chromium owns teardown for private profiles that have had a Browser. Its manager checks weak profile identity after deleting a Browser | Chromium provides a private-profile keepalive and safe destruction sequencing |
| `chromium-tab-strip-colors-without-active-tab.patch` | Uses a native colour provider while a tab strip has no active contents | The tab strip API handles empty strips upstream |
| `chromium-cef-carryover-mac.patch` | The Mac half of the CEF carryover: no `NOTREACHED` for unmapped Mac key codes (`keyboard_code_conversion_mac.mm`), no off-screen adjustment of bubbles on the Mac (`kAdjustBubbleIfOffscreen` true on Windows only; Chrome adjusts everywhere but Linux), and in `remote_cocoa` AppKit's native resize edges over a blocked page and the child-modal sheet's focus back after its parent's resize; and the ResourceBundle delegate parameter H5 passes to `LoadLocalState` (`chrome_resource_bundle_helper`) | Hunk by hunk: `LoadLocalState`'s delegate goes when H5 stops passing one, the others when upstream ships the same fix |
| `chromium-extension-window-hidden.patch` | The windows of ArdiaCore's own pages are invisible to chrome.windows/tabs (`g_ardia_hidden_from_extensions`, also read by the next patch and apply.sh's `browser_window_util` hook): not listed, not found by id (`ExtensionTabUtil::GetTabById` and `GetControllerInProfileWithId`, so tabs.get/update/remove, scripting and tabs.sendMessage on a leaked id fail as for a closed tab), no tabs events (`TabsEventRouter::ShouldTrackBrowser`) and no webNavigation events for their tabs, or for tabs they open | Never: ArdiaCore's own windows must stay out of the extension APIs |
| `chromium-component-extension-restricted-urls.patch` | Chrome lets every `kComponent` extension script any page (`PermissionsData::CanExecuteScriptEverywhere`), Web Store included. For the component extensions Ardia bundles (`g_ardia_restricted_component_extension`, set in every process by `ACMainDelegate`: uBlock Origin's id), `IsRestrictedUrl` makes Chrome's usual checks anyway: no scripts on the Web Store, chrome:// pages or other extensions' pages. Nothing else about `kComponent` changes | Ardia stops bundling uBlock Origin as a `kComponent` extension, or Chromium restricts component extensions' scripting itself |
| `chromium-component-extension-disk-messages.patch` | Helium's `add-component-l10n-support` reads a `kComponent` extension's `_locales` only from the resource packs, so uBlock Origin, a component Ardia loads from `Contents/Resources/Extensions/ublock`, got an empty catalog and every `chrome.i18n.getMessage` was `""` in every language (its pages and its blocked-page text blank). `RendererStartupHelper::GetMessageBundle` takes Helium's packed path only when the default locale's `messages.json` is a component resource, and reads the rest from disk as for any extension, so they follow the UI locale with Chrome's fallbacks (#488) | Helium's `add-component-l10n-support` falls back to an on-disk `_locales`, or Ardia stops loading uBlock Origin as a component from disk |
| `chromium-helium-ublock-off.patch` | Helium's packed uBlock Origin component (`ublock_resources.pak`) is neither built nor auto-loaded by `AddUBlock`, and isn't pinned by default: no `AddUBlock`, no `//third_party/ublock` deps, `ublock_resources.pak`, grit headers or resource entries. Ardia loads its own patched build of Helium's uBO (`blockjmkbacgjkknlgpkjjiijinjdanf`, `ubo.sh`) from disk per profile so Ardia's Hide Element/Settings/security patches ship independently of engine builds and two engines don't load the same extension | Helium stops bundling its uBlock Origin component, or Ardia stops loading uBO from disk |
| `chromium-component-loader-parsed-manifest.patch` | Linux only. `ComponentLoader::AddOrReplace(const base::FilePath&)` reads `manifest.json` itself on the UI thread, with no size limit, after a host has already checked it on the thread pool. The public `AddOrReplace(base::DictValue, root)` overload takes the manifest the host read and checked (`ac_linux_app_host.cc` `BundledComponentExtension`) and loads it the way the path overload does (replacing a component with the same id, skipping the allowlist that Ardia's uBlock Origin id isn't on), so loading a bundled component does no file I/O on the UI thread and loads exactly the bytes that were checked | Chromium's `ComponentLoader` takes a parsed manifest without the allowlist, or Ardia stops loading uBlock Origin as a component from disk |
| `chromium-helium-onboarding-off.patch` | Helium's onboarding page (chrome://setup) isn't built: no WebUI target, resources, pak, strings, chrome://chrome-urls entry or first-run opener (the branding patch drops its registration), so Helium's services consent stays off. chrome://credits keeps Helium's GPL-3.0 entry with its licence text in `third_party/helium/LICENSE`, and leaves out the onboarding font | Helium drops chrome://setup or puts it behind a build flag `gn_defines.sh` can turn off |
| `chromium-helium-services-page-off.patch` | Settings has no Helium services page: no route, no view, no "set up services" button opening chrome://setup. Helium services stay off in Ardia (the branding patch, which also removes its row), so it only offered switches that do nothing | Helium drops its services settings page or puts it behind a build flag |
| `chromium-helium-behavior-switches-off.patch` | Settings › Appearance › Behavior hides five Helium switches Ardia doesn't honour. The first four prefs stay registered for MRU cycling (`helium.browser.mru_tab_cycling`, superseded by Ardia's Switching tabs settings in #3462), the ⌘S vertical tabs shortcut, pinning new groups to the bookmarks bar, and split view drag and drop at the window edge. Helium 0.23 copies the persistent pins row separately from the skipped patch that registers its pref and labels. Leaving that row in breaks localization of the shared Settings bundle on every route (#8813). | Retire the patch only when all five rows are safe. Stop filtering an individual row when Helium drops it or Ardia honours its pref and registers its labels. Keep `persistentPins` hidden until Ardia registers and honours `helium.browser.persistent_pins` and provides both `keepPins` and `keepPinsDescription`. |
| `chromium-helium-search-assets-off.patch` | Built-in search provider assets are on only for Chrome-branded builds again (Helium turns them on; `enable_builtin_search_provider_assets` in `chrome_build.gni` isn't a GN argument): the build doesn't fetch Helium's non-free search engine assets | Helium stops turning on `enable_builtin_search_provider_assets`, or it becomes a GN argument |
| `chromium-helium-bangs-off.patch` | Helium's `BangManager` (add-native-bangs) never fetches: `LoadBangs` answers at once with an empty catalogue whatever the prefs say, so no loader is made, no retry is armed and nothing is requested (before Helium 0.20.2 it made a cache-only request to the services-disabled placeholder at every launch). Chromium's omnibox never uses bangs in Ardia; the address bar is the app's own (`packages/core`) | Helium drops `add-native-bangs` or puts its fetch behind a build flag |
| `chromium-helium-web-push-off.patch` | Helium 0.22's web push (an autopush WebSocket to Helium's push server for sites with a push subscription, behind the `HeliumWebPush` feature and Helium's services consent) can't be turned on: `ShouldAccessPushService` is false whatever the prefs say, the default push server is the unresolvable services placeholder, and `GCMProfileServiceFactory` never builds the `AutopushDriver`, whatever the feature says | Helium drops `HeliumWebPush` or puts it behind a build flag |
| `chromium-helium-translate-providers-off.patch` | Helium 0.22's translation provider API (the `HeliumTranslate` feature; a registered provider is sent the page's text) has no provider and can't get one: `HasTranslationProvider` is false whatever the feature says, so Chrome's Translate menu items, bubble and settings section stay hidden and no page text leaves the renderer | Helium drops `HeliumTranslate` or puts it behind a build flag |
| `chromium-spellcheck-dictionary-downloads.patch` | Linux and Windows only (`linux,win`, so macOS's engine key does not move; macOS uses AppKit). Helium's `reenable-spellcheck-downloads.patch` sends Hunspell `.bdic` dictionary downloads through `helium::GetSpellcheckURL` gated on `ShouldAccessServices`, which `chromium-helium-branding.patch` forces to `false`, leaving every dictionary URL unresolvable. Gates `ShouldAccessDictionaryService` on Chromium's `browser.enable_spellchecking` pref instead and returns Chromium's `https://redirector.gvt1.com/edgedl/chrome/dict/` server (#4386) | Helium stops routing spellcheck dictionary downloads through `helium::GetSpellcheckURL` or Ardia drops Helium's `reenable-spellcheck-downloads.patch` |
| `chromium-helium-rlz-for-cdm-storage-id.patch` | `enable_rlz` can be true again (`gn_defines.sh` sets it): it reverts the `rlz/buildflags/buildflags.gni` hunk of the `disable-rlz` patch Helium applies, as our ungoogled build did. Widevine's CDM storage id (`enable_cdm_storage_id`) hashes RLZ's machine id on the Mac, so every user's storage ids and licences stay the same. RLZ itself stays inert: there's no brand code | Helium's `disable-rlz` leaves `rlz/buildflags/buildflags.gni` alone, or Widevine's CDM storage id stops hashing RLZ's machine id |
| `chromium-helium-ntp-third-party.patch` | chrome://newtab opens the New Tab page Ardia 0.2.39 did: chrome://new-tab-page-third-party unless Google is the default search engine. It reverts the `search.cc` hunks of Helium's `always-use-better-ntp`, which sent every engine to Chrome's WebUI NTP (it needs a BrowserView, which ArdiaCore's browsers lack), and puts back the `search.cc` part of ungoogled's `0008-restore-classic-ntp`, which Helium leaves out | Both hold: Helium drops the `search.cc` hunks of `always-use-better-ntp` and itself carries the `search.cc` part of ungoogled's `0008-restore-classic-ntp` (chrome://newtab is the third-party page unless Google is the default engine); or ArdiaCore's browsers get the BrowserView Chrome's WebUI New Tab page needs and Ardia accepts that page |
| `chromium-helium-context-menu-cast.patch` | The page's context menu keeps Cast…, as in 0.2.39: it reverts the `AppendPageItems` hunk of Helium's `degoogle-context-menu`. Cast works through `chromium-cast-dialog-hook.patch`, with mDNS on | Helium's `degoogle-context-menu` keeps Cast…, or Ardia drops Cast from the page menu |
| `chromium-helium-devtools-inspect-shortcut.patch` | DevTools' Select an Element (`elements.toggle-element-search`) is ⇧⌘C again, as in Chrome and 0.2.39: it reverts the `elements-meta.ts` hunk of Helium's `keyboard-shortcuts`, which moved it to ⇧⌘E, so ⇧⌘C in a focused DevTools fell through to the app's Copy URL. Helium's other changes there (`IDC_COPY_OR_INSPECT_SHORTCUT`, its reserved commands and global shortcut table) don't reach ArdiaCore's windows, whose keys go through ArdiaCore's own command dispatcher and the app's menu | Helium's `keyboard-shortcuts` leaves DevTools' ⇧⌘C alone |
| `chromium-helium-canvas-noise-keeps-channel-limits.patch` | Canvas readback noise (Helium's `canvas_noising_helper.cc`, behind getImageData, toDataURL, toBlob and convertToBlob) leaves a colour or alpha channel at exactly 0 or 255 as it is, and never moves another channel onto 0 or 255. Helium held only alpha there, so the opaque black stretch markers of Google Maps' 9-patch road shields came back as (2,0,1) and the like, the 9-patch didn't parse, and the shields were drawn blurry at about twice their size. Every other channel gets the same noise as before, from the same hash sequence; the float readbacks follow the same rule for channels in [0, 1] that quantize to 0 or 255, and extended-range channels keep Helium's noise | Helium's canvas noise leaves 0 and 255 alone, or Helium drops canvas noise |
| `chromium-password-bubble-hook.patch` | Chromium queues save and update offers for ArdiaCore's password bubble (`g_ardia_password_bubble`) even when Helium removes the password toolbar action and its page-action controller. Chromium still decides when to open the bubble for web forms, HTTP auth and proxy auth. | Ardia uses Chrome's password bubble |
| `chromium-extension-install-prompt-hook.patch` | ArdiaCore may replace Chrome's extension install dialog (`g_ardia_extension_install_prompt`) | Never: Ardia feature (its own install dialog) |
| `chromium-branding.patch` | Ardia's bundle and team id (`branding_file_path`), for the passkey and payments keychain access groups; product names stay "Chromium" | Never: Ardia's bundle and team id |
| `chromium-safe-storage-name.patch` | The Safe Storage key lives in its own "Ardia Safe Storage" keychain item, account "Ardia". **Load-bearing:** it's Chromium's own `os_crypt` code, so ArdiaCore uses it too, and every user's saved passwords and cookies are encrypted with that item's key. Keep it, unchanged, through every re-sync and version bump; without it Chrome reads "Chromium Safe Storage" and nothing decrypts | Never: every user's saved passwords and cookies are encrypted with this item's key |
| `chromium-safe-storage-no-silent-reset.patch` | Ardia never replaces its Safe Storage key. Chromium added a new key whenever the item didn't show up, and its add looked the item up again and overwrote it if it was there by then, so an item briefly invisible at login left every saved password and cookie undecryptable. Now a missing item may be created only when `g_ardia_safe_storage_key_may_be_created` says so: ArdiaCore (`ac_safe_storage.mm`) allows it when, at startup, the user data dir had no `Local State` and no entry holding `Preferences`, `Cookies`, `Network/Cookies`, `Login Data` or `Web Data` and every check answered cleanly (any error but "not found", and any link that doesn't resolve, counts as existing data), or once after the user chose to start over. The add is add-only (`KeychainV2::AddGenericPasswordIfAbsent`): an item that appeared meanwhile is read back, never overwritten. Otherwise the key provider retries 3 × 1 s and fails closed; `g_ardia_safe_storage_unreadable` then gets the error and the retry, and ArdiaCore asks: a missing item, "Ardia can't read its Safe Storage key." with Quit (the default) or Start Over with a New Key, the only choice that lets one key be made; a locked keychain or denied access, unlock it or allow Ardia in Keychain Access; a missing entitlement, reinstall Ardia from ardia.dev; an undecodable secret, "Ardia's Safe Storage key is damaged." (restore the keychain from a backup, or delete the item and try again, which then reaches the missing-item dialog); anything else, a neutral try-again. Each of those offers Quit or Try Again and creates nothing. Test instances can use a file-backed keychain (`ARDIA_TEST` `keychain=file`, `keychainHiddenReads=<n>`, `keychainFail=decode\|denied\|interaction\|entitlement\|io`, `safeStorageAnswer=start-over`), honoured only by the test gate (`ac_launch_switches.cc`: not signed for distribution, the mock keychain, `--user-data-dir` resolving to `--ardia-data-dir`/Chromium) | All of these hold upstream: a Safe Storage key is written add-only, never over an item that appeared meanwhile; a missing item is never created for a profile that already has data, only for a fresh data dir or on the user's explicit choice; and a key that can't be read fails closed with a way to retry, start over with a new key or quit. Until then the patch and `ac_safe_storage.mm`'s recovery dialogs stay |
| `chromium-safe-storage-one-key-for-every-data-dir.patch` | Chromium 158 gives a browser on a non-default user data directory its own Safe Storage key: with `KeychainKeyProviderUserDataDirProtection` (on by default) the "v10" key is reported unavailable and new data is encrypted as "v11" with another salt. ArdiaCore always passes `--user-data-dir`, so every Ardia profile would count as non-default and every user's saved passwords and cookies would stop decrypting. Ardia keeps the one provider and the one key for every data directory, whatever the feature says | Never while users' data is encrypted with the one "v10" key; moving to per-directory keys would need a migration that re-encrypts it first |
| `chromium-pref-hash-new-mac-waits-for-safe-storage.patch` | A profile keeps its extensions on a new Mac. Chrome's first, synchronous check of protected preferences uses only the legacy HMAC (an empty seed and the machine's IOPlatformUUID), so after Migration Assistant, a Time Machine restore or a copied data directory every HMAC failed and every extension was removed for good, with developer mode, pinned tabs and startup pages, before the encrypted hash (Safe Storage key, which migrates with the login keychain) was read. That first pass can't wait for the key (the startup profile loads synchronously, and the key arrives as a task on the same thread), so it still resets before anything is published, but what it resets that has an encrypted hash is set aside in the protected store's own file (`ardia_awaiting_safe_storage`, never seen by the PrefService) and left off `prefs.tracked_preferences_reset`. A record goes pending → verified (the second pass decrypted and checked its hash with the Keychain Safe Storage key only: a hash without the `v10` tag, or one the Encryptor opens with its public empty-password fallback key, is refused; a temporarily unavailable key leaves it pending, a failed check drops and lists it) → restored (the next launch's first pass puts it back before anything is published, where nothing replaced it) → gone (the next second pass to get the key checks the value it put back, kept in the record, against its hash again, with no HMAC fallback, and removes and lists the entry if it fails, while the live entry is still the one it put back (it counts as replaced only when both carry a non-empty `first_install_time` and they differ, a reinstall; a non-dictionary value when it differs); the live value is never what's checked, so a later change by sync or the user isn't mistaken for tampering). Nothing returns in the session it was reset in, because an extension entry the loader never registered crashes `PreferenceAPI::Shutdown`. Watch `extensions_loaded` `dropped_new`, and `enabled_last_launch` against `enabled` on the launches after an install's first launch on new hardware (#4492) | Chromium checks protected preferences once, with the key, or restores what its first pass reset when the encrypted hash verifies |
| `chromium-pref-hash-safe-storage-key-change.patch` | A profile keeps its extensions and protected settings when the Safe Storage key changes. A tracked preference's encrypted hash (made with the Safe Storage key) that doesn't verify falls back to its legacy HMAC (seed and machine id): if that holds, the value stays and Chrome re-hashes it with the current key; if not, it resets as before. Chrome had removed every extension and turned developer mode off in a profile hashed under an earlier key (FB-5GA3). It trusts nothing Chrome doesn't: a preference with no encrypted hash is checked by its HMAC alone, and `kDisallowLegacyPrefMacFallback` still turns every fallback off | Chromium itself falls back to a preference's HMAC when its encrypted hash doesn't verify |
| `chromium-device-chooser-hook.patch` | `chrome::ShowDeviceChooserDialog` (and its extension-page variant) asks ArdiaCore (`g_ardia_device_chooser`) once Chrome's `DropFullscreenForChooserDialog` has dropped the page's full screen and revalidated the frame and active tab: ArdiaCore gets that WebContents and the full-screen blocker, which its chooser holds until it closes | Never: Ardia feature (its own device chooser) |
| `chromium-media-access-hook.patch` | `MediaCaptureDevicesDispatcher::ProcessMediaAccessRequest` asks ArdiaCore first (`g_ardia_media_access_request`, `ac_desktop_capture.mm`'s `AnswerNativeDisplayCapture`), whichever delegate passed the request on (a tab, Document Picture-in-Picture, an extension host): while pages pick their display media natively, a page's screen or window capture without a click is refused (`NO_TRANSIENT_ACTIVATION`); everything else goes on to Chrome's handlers | Never while pages pick their display media natively (`ac_desktop_capture.mm`) |
| `chromium-cast-dialog-hook.patch` | The Media Router's Cast dialog (and Presentation API requests) asks ArdiaCore first (`g_ardia_wants_cast_dialog`, `g_ardia_cast_dialog`). Both paths reach `CreateMediaRouterDialog`, which asks ArdiaCore only after Chrome's `ForSecurityDropFullscreen` has dropped the page's full screen and the window has survived the drop; ArdiaCore gets the full-screen blocker and its Cast dialog (`ac_cast_dialog.mm`) holds it until it closes, so a page can't re-enter full screen over the picker | Never: Ardia feature (its own Cast dialog) |
| `chromium-page-prompt-hooks.patch` | The host shows a tab's page prompts itself, through four hooks each file declares and defines (no Ardia header): `g_ardia_create_permission_prompt` in `permission_prompt_factory.cc` makes a tab's permission prompt (or drops it), `g_ardia_permission_tab_shown` tells `PermissionRequestManager` whether the host shows the tab (1 shown, 0 hidden, -1 Chrome's own reading), `g_ardia_file_system_restore_prompt` asks the File System Access restore question, and `g_ardia_external_protocol_dialog` asks before a link opens another app, with the user gesture and the program Chrome names. Set by ArdiaCore (`ac_permissions.mm`, `ac_host_visibility.mm`, `ac_external_apps.mm`), the Linux layer (`ac_linux_permission_prompts.cc`, `ac_linux_external_apps.cc`) and, for the external protocol dialog, `//ardia/win`'s `external_apps.cc`. One patch for every platform, in place of the Mac's four `apply.sh` edits, the Linux copies in `chromium-linux-page-prompts.patch` and `chromium-win-external-protocol-dialog.patch` | Never: Ardia feature |
| `chromium-side-panel-hook.patch` | `side_panel_util` asks ArdiaCore first for an extension's side panel (`g_ardia_extension_side_panel`) | Never: Ardia feature (extension side panels in its own UI) |
| `chromium-ntp-promo-without-side-panel.patch` | `NewTabPageFeaturePromoHelper::MaybeTriggerAutomaticCustomizeChromePromo` returns when the tab's browser has no `SidePanelUI`, which ArdiaCore's browsers don't: Chrome's WebUI New Tab page crashed the browser (`SIGSEGV`) there on Helium | Chromium checks for a missing `SidePanelUI` there itself, or ArdiaCore's browsers get one |
| `chromium-storage-pressure-bubble-without-browser-view.patch` | `StoragePressureBubbleView::ShowBubble` returns when the last active browser has no `BrowserView`, which ArdiaCore's browsers don't: when the disk ran low, Chrome's storage pressure bubble dereferenced the missing view and crashed the browser (`SIGSEGV` in `toolbar_button_provider()`, 0.2.42 to 0.2.44-nightly.3). Ardia shows no storage pressure bubble | Chromium checks for a missing `BrowserView` in `ShowBubble` itself |
| `chromium-action-open-popup-without-active-tab.patch` | Returns false from `HasPopupOnActiveTab` for an empty strip. Hosted desktop and Mac private Browsers can remain empty, and regular Mac Browsers can be empty while closing | Chromium handles missing active tabs upstream |
| `chromium-active-web-contents-without-active-tab.patch` | Skips missing active tabs when collecting extension badge targets, including empty hosted desktop and Mac private Browsers and regular Mac Browsers waiting for deletion | Chromium handles missing active tabs upstream |
| `chromium-tpm-metrics-off.patch` | Chrome's TPM latency measurement (`crypto::MaybeMeasureTpmOperations`) is compiled out on the Mac. It only feeds a usage-stats histogram Ardia never sends, but on the unknown channel Chrome samples it on every launch: 45 s in, it created Secure Enclave keys in the login keychain and deleted them with `SecItemCopyMatching` over the keychain, about 0.6 s of browser-process CPU per launch, which on Chromium 157 landed in the idle window and failed the 0.2.45 perf gate (idle CPU at 1 tab, browser process 0.87 → 2.16 %) | Chromium stops sampling TPM latency on the unknown channel, or moves it off the launch path |
| `chromium-initial-document-access.patch` | When another frame touches a tab's initial empty document (`RenderFrameHostImpl::DidAccessInitialMainDocument`, primary frame tree), ArdiaCore hears it (`g_ardia_initial_main_document_accessed`): the tab sends a URL and navigation-state change, as Chrome's omnibox stops showing the pending URL then. `content::ArdiaHasAccessedInitialMainDocument` answers `WebContentsImpl::HasAccessedInitialDocument`, which 155 no longer has on the public `WebContents`; `ArdiaCoreTab.initialDocumentAccessed` and `.committedInitial` (the last committed entry is the initial one) report them | Chromium puts `HasAccessedInitialDocument` and a notification for it back on the public `WebContents` |
| `chromium-hidden-window-current-window.patch` | Extension pages in hidden windows (our popups and side panels) take the last active window as their current window | Never while extension popups and side panels live in ArdiaCore's hidden windows |
| `chromium-webstore-direct.patch` | Web Store installs and extension updates go straight to Google, as before Helium. It reverts what Helium's `proxy-extension-downloads` and `spoof-extension-downloader-platform` and ungoogled's `disable-webstore-urls` do (Helium's later patches need them, so they can't be skipped): the store update URL is `clients2.google.com` again (Helium's proxy needs onboarding consent, so every install and update went to a dummy host), pending installs (sync ones included), effective update URLs, the standalone installer and `ExtensionUpdater` (the update service again, which carries the Omaha attributes) no longer swap in the proxy, requests name the real platform (`os=mac`, `prod=chromiumcrx`) instead of Windows, and `ChromeContentVerifierDelegate::IsFromStore`, the store's dedicated process and the downloader's defaults are Chromium's code again (content verification itself stays unenforced, as in unbranded Chromium before Helium). Helium's no-utm_source choice stays | Helium stops proxying Web Store downloads and spoofing the platform (`proxy-extension-downloads`, `spoof-extension-downloader-platform`), or makes both optional, and no longer applies ungoogled's `disable-webstore-urls`, so the store's update and item-snippet URLs work unpatched |
| `chromium-extension-updates.patch` | The extension update service (`ChromeUpdateClientConfig::UpdateUrl`) checks `https://clients2.google.com/service/update2/json`: Helium leaves `ConfiguratorImpl::UpdateUrl` empty, and domain substitution cut off its default host. (Its first hunk, undoing ungoogled's early `return` in `UpdateCheckerImpl::CheckForUpdates`, went: Helium's `reenable-update-checks` does the same) | Helium sets `ConfiguratorImpl::UpdateUrl` to Google's update service itself |
| `chromium-component-updater-security-only.patch` | The component updater fetches only the security components (on Linux also the Widevine CDM, `chromium-linux-widevine-component.patch`): CRLSet (`hfnkpimlhhgieaddgfemjhofmfblmnib`), PKI Metadata (`efniojlnjndmcbiieegkicadnoecjjef`: CT log list, Chrome Root Store, pins) and the SSL error assistant (`giekcmmlnklenlaomppkphknjmnnpneh`). `CrxUpdateService::GetCrxComponents` hands update_client no data for any other id, so scheduled and on-demand checks leave them out of the request; they stay registered, so a bundled or installed copy still loads, and a check of one ends in "Update error" without a request. `ChromeConfigurator` (the component updater's alone; the extension updater keeps its own) checks `https://update.googleapis.com/service/update2/json` with no override and no http fallback (Helium leaves `ConfiguratorImpl::UpdateUrl` empty, so nothing reads `kUpdaterJSONDefaultUrl`), sends no pings, and downloads in Chrome's network stack only (no background cache, so no NSURLSession). Its fetcher gets a destination policy (`NetworkFetcherChromiumFactory`'s `AllowedDestinationPredicate`, null for the extension updater): the update check may go only to that URL, downloads only to https `dl.google.com` or `*.gvt1.com` (any path) or `www.google.com/dl/` (port 443), checked on the first URL and on every redirect, so the server's http mirrors fail over to the https ones and a redirect elsewhere stops before it is followed; an empty request body is refused. Its requests keep only an allowlist of fields: `protocol`, `ismachine`, `dedup`, `acceptformat`, `sessionid`, `requestid` (both random per check), `@updater`, `prodversion`, `updaterversion`, `@os`, `arch`, `os`, the channels, and per component `appid`, `version` and `updatecheck`. The persisted fields Chrome uses to tie one check to the next stay out (`ping` with its `ping_freshness` UUID and day counts, `cohort*`, `installdate`, `iid`, `brand`, `cached_items`), and so do `lang`, `hw`, `dlpref`, `domainjoined` and `updaters`; the source IP address and the versions sent can still let Google correlate checks. CUP signing of the response and CRX3 publisher-proof and key-hash checks are Chrome's, unchanged. On Helium it also undoes `helium/core/component-updates.patch`: every component registers again (Helium registers only CRLSet, PKI Metadata, the SSL error assistant and Widevine; before 0.22.2 only CRLSet and Widevine, so PKI Metadata never loaded), the update URL is Google's instead of `services.helium.imput.net/com` (which needs onboarding consent Ardia never asks for), and chrome://components loses Helium's "Helium services" error text; and it turns CUP back on with Chrome's key: Helium's `ChromeConfigurator::EnabledCupSigning` returns false and its `GetCupKey` names a key only for Helium's own server, so the patch returns `ConfiguratorImpl::EnabledCupSigning` (true) again and drops the `GetCupKey` override, and the configurator test checks both (`chromium-webstore-direct.patch` does the same for the extension updater's `ChromeUpdateClientConfig`). Since PKI Metadata replaces the compiled Chrome Root Store with any newer one, a root we distrust must also be in `kSPKIBlockList`: that list joins every CRLSet, downloaded or built in ([Blocking a compromised certificate](#blocking-a-compromised-certificate)) | Never while Ardia takes only the security components from Google (the owner's call) |
| `chromium-linux-widevine-component.patch` | On Linux the component updater also fetches the Widevine CDM (`oimompecagnajdejgnnjijobebaeigek`), through the same update check, download hosts and request fields as the security components. Linux has no WebKit to fall back to, and its Widevine needs no VMP signing (`enable_cdm_host_verification=false`), so this is how DRM video plays there: software L3, ready after a restart once it has downloaded, as in Chromium. In the Flatpak, `ardia-launch` also sets `ZYPAK_EXPOSE_WIDEVINE_PATH` to the profile's `WidevineCdm` folder, or zypak's sandboxed zygote can't load it. Without the patch the CDM registers but never downloads, so every Widevine request fails (Netflix M7701-1003, #4800) | Never while Linux plays DRM video through Google's Widevine CDM |
| `chromium-no-clear-data-on-exit-flag.patch` | Undoes ungoogled-chromium's `add-flag-to-clear-data-on-exit.patch`, which Helium applies in step 3 and which can't be skipped there (17 later ungoogled-chromium flag patches and Helium's `increase-incognito-storage-quota.patch` add their chrome://flags entries right after its entry, with no fuzz): chrome://flags no longer lists "Clear data on exit", and `ChromeBrowsingDataLifetimeManager` clears data on exit only for the `ClearBrowsingDataOnExitList` policy, as in Chrome, so neither the flag nor `--enable-features=ClearDataOnExit` deletes a profile's data when Ardia unloads it while idle (Helium's own clear-data-on-exit patches are skipped in `03-helium.py` for the same reason). `features::kClearDataOnExit` stays declared, unread | When Helium's series no longer carries the flag |
| `chromium-captive-portal.patch` | Restores Wi-Fi captive portal detection and sign-in across Mac, Linux and Windows (pending live captive-portal verification after engine build). Helium's domain substitution rewrote `CaptivePortalDetector`'s `kDefaultURL` (`http://connectivitycheck.gstatic.com/generate_204`) and `kLegacyURL` (`http://www.gstatic.com/generate_204`) to unresolvable `*.95tat1c.qjz9zk` hosts, `inox-patchset/modify-default-prefs.patch` flipped `embedder_support::kAlternateErrorPagesEnabled` to `false`, and Helium 0.23.3's `helium/core/connectivity-check.patch` pointed `CaptivePortalService` at Helium's services gate and connectivity check URL (which Ardia keeps disabled). The patch restores both `/generate_204` probe URLs, restores `CaptivePortalService` to `embedder_support::kAlternateErrorPagesEnabled` (keeping `CaptivePortalDetector::kDefaultURL` as `test_url_`) and enables it when that pref is at its default value or explicitly `true` (so policy or `chrome.privacy` can still disable it, while `kAlternateErrorPagesEnabled` stays `false` by default and `NetErrorTabHelper` DNS probes to `8.8.8.8` stay off), guards `OpenLoginTab` against null `WebContents` / `CaptivePortalTabHelper` if popup creation is declined, and with strict Secure DNS reuses only a login popup of the initiating tab's own profile (Chromium's `OpenLoginPageForBrowser` brought forward the first login tab of any profile, private windows included) | Helium leaves `captive_portal_detector.cc` out of domain substitution and stops gating `CaptivePortalService` on Helium services or disabling it via `kAlternateErrorPagesEnabled` |
| `chromium-extension-omaha-attributes.patch` | Google's kill switch for extensions works again: the update check's `_malware`, `_policy_violation` and `_potentially_uws` answers reach `ExtensionService::PerformActionBasedOnOmahaAttributes` and its `OmahaAttributesHandler`, which blocklist (malware: unloaded, "This extension contains malware.") or greylist (disabled) the extension, as in Chrome. It restores what `fix-building-without-safebrowsing` cut with Safe Browsing: the handler in `chrome/browser/extensions/BUILD.gn` and `ExtensionService`, `ChromeExtensionSystem`'s forwarding, `UpdateService::OnCrxStateChange`'s call, and the bodies of `ExtensionRegistrar::OnBlocklistState*`/`OnGreylistState*`. Safe Browsing's own verdict handlers stay cut | Helium's `fix-building-without-safebrowsing` stops cutting the Omaha attributes handler |
| `chromium-extension-management-policy-hook.patch` | Every profile's extension `ManagementPolicy` gets our providers (`ardia::RegisterManagementPolicyProviders`, `ac_scripts_policy.cc`) before it loads any extension: the unpacked "Ardia Scripts" extension at `<data dir>/Scripts/extension` may only hold content scripts (manifest keys, no permissions, plain script files), checked on install, reload, enable and every startup, so a manifest rewritten on disk can't side-load a privileged extension. `ac_extensions_install` of that folder refuses a symlinked folder and, while it runs, any unpacked install from another path; the policy also follows the folder's own extension id, and `ACContentBrowserClient` blocks navigation to any of its pages (`AddScriptsPagesThrottle`) | Never: Ardia feature (the Scripts extension's policy) |
| `chromium-extension-sync-installer-hook.patch` | Tells ArdiaCore which installs are sync installs, per installer: `ExtensionUpdater::CreateUpdateInstaller` calls `g_ardia_sync_installer_created` (profile, id, installer) for a pending install that came from sync, and `CrxInstaller::ReportSuccessFromUIThread` calls `g_ardia_crx_installing` (context, installer, extension) on the UI thread just before it hands the registrar the extension. `ac_extensions_sync_installers.cc` keeps the sync installers until their callback runs, so an install is a sync install exactly when the installer completing it is one of them, and the user's own Web Store install of the same id is told apart from a sync install that was cancelled or is still running (extension sync, `packages/sync/sync.md` › Extensions) | Never: Ardia feature (sync installs told apart per installer) |
| `chromium-unpacked-load-path-hook.patch` | Every unpacked load (install, reload, Chromium's own reloads, `--load-extension`) asks `g_ardia_unpacked_path_allowed` with the path it was given and the path it resolved to, before reading the extension; `ac_scripts_policy.cc` refuses a load that names `<data dir>/Scripts` unless it resolves to exactly the real `Scripts/extension` folder, so swapping that folder for a symlink can't load another extension under its name | Never: Ardia feature (the Scripts folder can't be swapped for a symlink) |
| `chromium-window-docked-devtools.patch` | `DevtoolsUIController::UpdateDevtools` tells ArdiaCore of every change to a tab's docked DevTools (`g_ardia_devtools_dock_changed`). DevTools may dock in any Browser, as in stock Chrome (CEF had turned docking off for every Browser but ArdiaCore's own) | Never: Ardia feature (ArdiaCore shows docked DevTools) |
| `chromium-devtools-redock-display.patch` | A `RenderWidgetHostViewMac` that a `views::WebView` gives up (`SetParentUiLayer(nullptr)`) draws into its own NSView again. Chrome switched it to the Views compositor for good the first time it was attached, so DevTools docked back from their own window stayed blank in the client's view | Chromium gives a `RenderWidgetHostViewMac` its own NSView back when a `views::WebView` releases it |
| `chromium-window-hosted.patch` | Retains the Browser that owns a Linux or Windows host and the Mac Browser that keeps a private session alive. Regular Mac hosts create a Browser when opening a tab and let Chromium close it after the last tab leaves | Hosted desktop windows and primary private profiles can outlive their last Browser |
| `chromium-window-hosted-mac.patch` | The Mac half of the hosted window patch: `BridgedContentView.ardiaEmbeddedView`, a subview the embedder adds over the widget's views, which hit testing and accessibility ask first while it is visible | Never while ArdiaCore draws its UI over Chrome's window views |
| `chromium-devtools-window-title.patch` | DevTools' title is Dia's, "Developer Tools - <url>" (`DevToolsUIBindings` `kTitleFormat`), so Chrome's own undocked DevTools window says so too | Never: Dia's title, Ardia's choice |
| `chromium-global-trace-id-64bit.patch` | `base::trace_event::GetNextGlobalTraceId()` counts with a 64-bit atomic instead of a 32-bit `AtomicSequenceNumber`, so trace ids don't repeat within a process. The drag gate compares a press's trace id for as long as the press is held | Chromium makes `GetNextGlobalTraceId` 64-bit, or the drag gate stops comparing trace ids |
| `chromium-drag-start-event-id.patch` | Blink tells the browser which press a drag came from. `WidgetBaseInputHandler::HandleInputEvent` makes the `LatencyInfo` trace id of the event it is handling current (`WidgetBaseClient::ExchangeCurrentInputEventId`, read through `FrameWidget::CurrentInputEventId`) and restores the outer event's id when it returns, so nested input (a debugger pause inside a listener) doesn't lose it. `MouseEventManager` records that id whenever it stores a press as `mouse_down_` (a buttonless press, or one `EventHandler` swallows, never gets there). `TryStartDrag` copies that press id into the page's `DragState` before `dragstart`, with whether the event starting the drag came from DevTools (`kFromDebugger`; coalesced mouse moves share their modifiers). `WebFrameWidgetImpl::StartDragging` sends both as `DragEventSourceInfo.press_event_id` and `trigger_from_debugger` and clears them | Chromium tells the browser which press a drag came from itself, or the drag gate goes |
| `chromium-devtools-control-token.patch` | The `ardia` command's control server: a DevTools HTTP handler whose socket factory ArdiaCore claims (`g_ardia_devtools_token_factory`) runs in token mode. Every WebSocket upgrade, browser or page, needs `?token=` (`g_ardia_devtools_token_accepts`, compared in constant time; 403 otherwise) and is routed without its query; `/json*`, `/` and `/devtools/*` answer 404, and so does every other route but `GET /ardia/active?token=`: `{"targetId": …}`, the DevTools page target of the tab the user is looking at in the last focused window, or null for New Tab and Ardia's own pages (the app reports that tab, `ac_cli_control {active}`), since an occluded window's pages all report hidden; Chrome's Host check stays, and before the token is read a WebSocket upgrade or `/ardia/active` is refused when it carries anything only a browser sends (`Origin`, `Sec-Fetch-Site`, `Sec-Fetch-Dest`; not `Sec-Fetch-Mode`, which Node's WebSocket sends) or a `Host` other than `127.0.0.1:<port>` or `localhost:<port>` (`ArdiaRequestIsFromProgram`), whatever `--remote-allow-origins` says; a handshake Chrome's WebSocket code would refuse (version, key) is refused before it counts. The handler reports listening, failing, going away and its connection count (`g_ardia_devtools_token_server`). The owner is `//chrome/browser/ardia` `ac_cli_control.cc` (engine call `ac_cli_control`): one server per start with a new token, published in `<user data dir>/ArdiaControl.json` by `ac_cli_control_file.cc` (0600, written atomically, deleted on stop and at quit; the folder is opened once and checked by descriptor, `UnsafeControlFolder`: a folder you don't own, others can write to, with a macOS access list that allows anyone but you anything, on a volume that ignores ownership (Mac), or on a mount that skips permission checks for other users (Linux: a `fuse`, `fuse.*`, `fuseblk` or `fuseblk.*` mount with `allow_other` and without `default_permissions`, or a `cifs`/`smb3` mount with `noperm`, read for the mount the folder's descriptor is on from `/proc/self/fdinfo` and `mountinfo`; a mount it can't read refuses with its own reason) stops the server with the reason; the temporary file is created, set to 0600, stripped of any inherited macOS ACL and checked, `OnlyOwnerCanRead`, then renamed, all relative to that descriptor, which is kept so the stop deletes the file from the folder it was published in and nowhere else; only the startup cleanup of a previous run's file goes by path), never `DevToolsActivePort`. A start settles only once that file is written (a failed write stops the server and says why), and a write still queued after a stop never lands (its generation check and rename hold the lock a stop takes to revoke it). It stops when the `RemoteDebuggingAllowed` policy turns off, and stands aside when `--remote-debugging-port` runs a server. The app turns off `DevToolsAcceptDebuggingConnections` (`ArdiaHost+Launch.mm`): chrome://inspect's approval mode would swap the process's one handler for its own. **A token client is a full DevTools client of the browser** (`ac_cli_token_policy.cc`, owned by `ac_cli_control.cc`; the owner's decision, #2807, `spec/cli.md`), the same as a `--remote-debugging-port` client: every client of a token server gets an `ArdiaDevToolsTokenClient` (`g_ardia_devtools_token_client`; a token server whose policy is missing refuses every socket), which allows every method, URL and local files (the patch no longer overrides `MayReadLocalFiles`/`MayWriteLocalFiles`) except what reaches a private profile or Ardia's own pages (#5813, `spec/control-socket.md` › The DevTools token): a target in an off-the-record profile, a WebUI page, a `chrome://`, `chrome-untrusted://`, `devtools://`, `chrome-search://` or `ardia://` address, or one the DevTools availability policy blocks is refused at attach (`g_ardia_devtools_may_attach`, installed as `TokenClientMayAttach`), at navigation and per frame (`MayAttachToURL`, `MayAttachToRenderFrameHost`), left out of `getTargets`, `getTargetInfo` and the Target lifecycle events, and named in no `Target` command; `Tracing.start`, and `Fetch.enable` on the browser target, are refused while a private profile exists. Other events and replies pass through unchanged. It keeps only the connection's bookkeeping: a command's envelope may hold only `id`, `method`, `params` (an object) and `sessionId`, and its `sessionId` must name a session this client has attached (Chrome answers an unknown session without its `sessionId`, so that reply could never be matched); every command is tracked by (session, id) until its reply, a second command with the same pair is refused before dispatch, the command is dispatched as parsed so Chrome sees the id that was tracked, and past 4096 commands outstanding on a socket (Chrome drops some without a reply, such as a navigation `Page.disable` cancels) the socket is closed with that reason rather than left wedged; a session's entries, and those of the sessions attached through it, go when `Target.detachedFromTarget` reports it gone (Chromium can drop child sessions without an event of their own), and every other id stays reserved until its reply arrives or its session ends (a crash doesn't clear them: Chromium answers most waiting commands itself once the target recovers, `DevToolsSession::ClearPendingMessages`); `Inspector.detached` doesn't end the session (Chromium sends it on a clean renderer exit and keeps the session). Only Target lifecycle events and the replies to `Target.createTarget`, `getTargets` and `getTargetInfo` are parsed: a created tab is recorded as the command's (`ac_cli_owned_tabs.cc`, read by `ac_cli_owns_tab` for the off-screen move) and targets in an automation window get `ardiaOffscreen: true`. The engine never closes a tab itself; the app closes off-screen tabs through ArdiaCore 5 s after the last connection ends (#3663: an engine-side orphan close deleted tabs under live sessions and trapped in a will-deactivate subscriber). Commands are counted by domain for `ac_cli_control`'s status (`tokenCommands`). `Ardia.consoleDelta`, `Ardia.focusedFrameOrigin` and `Ardia.hitTest` never reach Chrome: `TokenClient::StartPageSignal` takes them only on a session attached to a `page` or `tab` target (never the browser session, an iframe session or a `targetId`), checks `IsInspectionAllowed` again, answers them from the engine (`ac_cli_page_signals.cc`; the hit test runs its own short-lived DevTools client on the tab, `ac_cli_hit_probe.cc`, and the console ring is `ac_cli_console_ring.cc`, attached to every tab a tab strip gets) and sends the reply through the client's own connection once it's ready, dropped if the session has gone; a running hit test is called off when its session detaches or the client goes (it gives up its slot and callbacks at once and detaches from the tab in a later task, never inside Chrome's own detach loop), it checks `IsInspectionAllowed` for the frame at the point before reading it, and at most 4 run at once. `g_ardia_devtools_may_attach` refuses only a token client's attach to a refused target. A token is the server's own or one bound to a program's approval (`ac_cli_token_grants.cc`, `ac_cli_devtools_endpoint {grant, until}`): the handler hands the token it accepted and a close callback to `g_ardia_devtools_token_client`, and `ac_cli_token_revoke`, or the approval's deadline, refuses the token and closes the connections opened with it (#5814). Every session attach and detach is reported (`g_ardia_devtools_session_attached` at the end of a successful `DevToolsAgentHostImpl::AttachInternal`, `g_ardia_devtools_session_detached` at the start of `DetachInternal`, which every detach path runs): `ac_cli_visible_tabs.cc` keeps a tab that a token client's session is attached to (page, iframe or tab target) visible to its renderer, as a tab capture does (`IncrementCapturerCount` with `stay_hidden` false, no wake lock, not counted as activity), from a task posted after the attach until a task posted at the detach; a hold is keyed by its session and a generation number and reaches the WebContents only through a weak pointer, so a detach that comes first, a reused session address or a closing tab can't leak or double-release it. A DevTools-port client gets the same only in a test instance launched with `--test cdpTabsVisible`. The patch's `RenderFrameDevToolsAgentHost::ReadyToCommitNavigation` still asks each session's `MayAttachToURL` about the URL about to commit; a token client answers no for WebUI and Ardia's own schemes, which detaches that session. The policy finds a target by id with the patch's `ArdiaDevToolsAgentHostForId`, which reads Chrome's host map without taking a reference, never `GetForId` (#807) | Never: the `ardia` command's control server |
| `chromium-drag-always-ends.patch` | A drag the renderer started always ends. Blink ignores every mouse and key event while it thinks a drag is in progress (`WebFrameWidgetImpl::doing_drag_and_drop_`; compositor scrolling carries on), so a drag the browser never ends leaves the page deaf to clicks and typing until its document goes. Three ways that happened: (1) a DevTools session took the drag (Chrome's emulation of a CDP mouse drag, or `Input.setInterceptDrags`) and went away before releasing it: `InputHandler` now remembers the source widget of a drag it took (`ardia_drag_source_`, set in `StartDragging`, cleared by `DragEnded`) and `ArdiaEndOwnedDrag` ends it (`DragTargetDragLeave` on the widget it entered, `DragSourceEndedAt(kNone)` on the source, so the page gets `dragend`) from `ClearInputState` (`Disable`, which every detach runs, and `SetRenderer`), from `setInterceptDrags(false)` while a handed-over drag is open, and from the destructor; (2) a drag started by DevTools input (`DragEventSourceInfo.trigger_from_debugger`, `chromium-drag-start-event-id.patch`) that no session took, such as one whose `StartDragging` arrives after the session's release, fell through to a macOS drag session with no button down: `RenderWidgetHostImpl::StartDragging` ends it instead; (3) a macOS drag start that is refused never told the renderer: `-[WebContentsViewCocoa startDragWithDropData:…]` returned when `ui::IsDragSessionInitiationAllowed()` said no (a drag session open anywhere in the process, or the run loop tracking events), leaving `drag_source_start_rwh_` set so every later drag in that tab returned early too. It now answers `EndDrag(None)`; `WebContentsViewMac::StartDragging` checks the same permission for an in-process view before it records the drag, and its re-entrant early return ends the new source's drag unless that source is the one dragging (`ArdiaEndRefusedDrag`). A DevTools drag has one owner and ends in the frame it started in. The emulated drag (`InputHandler::DragController`) is taken only by the session whose own press started it (the same press id and `trigger_from_debugger` test token sessions already pass, now for every session) and only when no other handler took it (`*intercepted`), so a session that merely holds a press never owns, or later ends, another session's drag. Its state records the source widget: a drop goes to the widget under the release, and source-ended (`DragSourceSystemDragEnded`, then `DragSourceEndedAt` with the point transformed into the source's view, `ArdiaEndDragSource`) goes to the source, for the release, for a cancel and for `Input.dispatchDragEvent`'s `drop` and `dragCancel`; upstream sent it to the destination, which left the source deaf when a drag crossed between a page and a cross-site iframe. `devtools_instrumentation::DragEnded` now says which widget ended, and a handler keeps its ownership unless that widget is its source. Every drag has an id that its asynchronous steps carry (`DragUpdated`, the hit test before the drop): a reply for a drag that is gone, or for an earlier drag, is dropped instead of touching the current one, and the first update's null callback is no longer dereferenced (a renderer swap during that update crashed the browser). Every terminal step (release, cancel, an end from outside, abandonment: `ArdiaForgetDrag`) invalidates the controller's pending callbacks and bumps the handler's ownership generation, so an unanswered move or release of a finished drag is settled with an error instead of being replayed as a mouse event into the next drag. `Input.dispatchDragEvent`'s `drop` waits for the destination's drag-over reply through the handler's own weak pointer with that generation (`ArdiaDropAfterDragOver`): a reply that arrives after the session detached, or after the drag was ended or replaced, delivers no drop and ends nothing. The handler also remembers the widget an explicit `dragEnter` entered and where (`ardia_drag_entered_`), and sends it `DragTargetDragLeave` on `dragCancel`, on abandonment, when a `dragEnter` or `drop` goes to another widget, so a cross-site iframe doesn't keep a drag that left. An `Input.dispatchDragEvent` command always gets an answer and never strands its drag: its callback travels as a `FailSafe` through the widget lookup, the destination's drag-enter/drag-over wait and the source-ended wait, so a destination or source that goes away answers with an error instead of nothing. The command takes the ownership generation when it arrives and carries it through the lookup and the drop's drag-over wait; a stale one (the drag was cancelled, ended or replaced meanwhile) is refused and touches nothing. A current one whose destination is gone ends the drag it belongs to before answering with the error: the lookup found no widget for a `drop` or `dragCancel`, the destination view vanished before the reply, or the reply was dropped with the destination (a `ScopedClosureRunner` bound into the wait posts `ArdiaCancelDragOfGeneration`), so the source takes input again while the session stays attached. A mouse drag the controller runs and an explicit `dragEnter` can have entered different widgets; every ending leaves both (`DragController::ArdiaLeaveTargets`, skipping the widget that gets the drop). The controller's own drag-over waits carry the same kind of guard, scoped to the drag's id (`ArdiaAbandonDrag`): when the widget a mouse drag is over is destroyed before it answers, the drag is cancelled, so the source gets its ending and a later mouse-up isn't parked behind an update that will never complete. `Input.cancelDragging` cancels whatever the session holds, not only a controller drag: a handed-over drag (`ardia_drag_owned_`) and an explicitly entered widget go through the same cleanup. The controller's entered widget and the explicit one are one record in effect: whichever path leaves a widget clears the other's record of it (`ArdiaLeaveTargets`), an explicit `dragEnter` leaves the controller's widget, and a mouse move back over a widget the explicit path left enters it again, so its drop isn't ignored and no widget is left twice. A controller drop only ever goes to a widget the controller itself entered with its own data. `RenderWidgetHostImpl::DragTargetDrop` has `CHECK_EQ(GetRoutingID(), drop_data->view_id)` (`GrantFileAccessFromDropData`), and upstream dropped on whatever widget was under the release with the data of the widget last entered: a mouse drag in a page released over a cross-site iframe without a move there killed the browser (also on 0.2.46-nightly.7, before this patch). At a release, when the controller's own record doesn't have the widget under it (the mouse never moved there, or an explicit `dragEnter` took the drag elsewhere or entered this widget with other data: `ArdiaExplicitlyEntered` hands the widget's record to the explicit path), the controller enters it with its own data and waits for that drag-over's operation, once per drag; it keeps the chosen widget and its widget-local point through the wait instead of hit-testing local coordinates against the root, uses the release event's own point when the release isn't on the widget of the last move, and cancels the drag with an error if the widget still isn't entered afterwards. A release that arrives while a move's drag-over is still unanswered keeps its own destination view and local point for after the wait too (upstream queued it without them and hit-tested the last move's position, local to the widget it was over, against the root), and the drag is cancelled if that view is gone by then. The point of a release is always the release event's own, which is already local to its widget, also when it is the widget of the last move (upstream reused the last move's point, so a release elsewhere in the same widget dropped where the mouse had been). Owning a drag (`ardia_drag_owned_`) is kept apart from its source still existing: when the source frame was destroyed mid-drag, a release or drop still reaches the destination and a cancel leaves it, but no widget is told its drag ended (`dragsEnded.sourceGone`); only a synthetic drag with no source at all keeps upstream's source-ended to the destination. Each ending is counted by kind in `g_ardia_drags_ended` (`ac_content_hooks.h`), which `ac_cli_control`'s status returns as `dragsEnded` for telemetry (`usage_counts` `stuck_drags_ended_*`). `ui::ArdiaRefuseDragSessionInitiation` makes the permission answer no for the whole run; `ac_seams.mm` calls it for `--test nativeDragRefused`, so `packages/ardiacore/scripts/drag-end-check.mjs` can drive (3) without ever beginning a macOS drag session | Chromium ends a renderer-started drag on all three paths the row names; each hunk goes with its path |
| `chromium-promised-file-drops.patch` | Mac only. Pages take drags that carry only a file promise (`NSFilePromiseProvider`: Photos, Preview, any app that drags a file it hasn't written yet) or only image data. `WebContentsViewCocoa` also registers `NSFilePromiseReceiver.readableDraggedTypes` and PNG, TIFF, JPEG, HEIC, GIF and WebP, so AppKit offers it those drags (upstream registers neither, so Chrome ignores them too; its image scavenger in `PopulateDropDataFromPasteboard` was unreachable). At `draggingEntered:`, a drag with no files and no renderer origin gets one placeholder `FileInfo` per promise and per item that carries only image data, at `<tmp>/ardia-drop-<UUID>/delivered/<n>/<name>`, and its `file_contents` is cleared, so pages see `Files` while it is over them (Chromium strips `file_contents` from a drag no renderer started, because `IsImageAccessibleFromFrame()` is false, so upstream's image scavenger never reaches the page). The name is the source's suggested name if it is one plain path component, else `Untitled` plus the promised type's `UTType` extension. At `performDragOperation:` every receiver writes into the one `staging` folder beside it (AppKit wants one destination per drag). Image data is read from the pasteboard at the drop and written (at most 256 MiB) straight to its private delivered path. Each received file is opened `O_NOFOLLOW`, checked `S_ISREG` on that descriptor and copied from it (`fcopyfile`) to its private delivered path, which the source never learns. The drop waits for every file each receiver promised, then calls the host's `PerformDragOperation`, whose drop data already names those paths. A drop with any failed promise sends a drag leave instead. Staging is removed when the drop ends. A failed drop, or one a newer drag abandoned, removes its whole folder; delivered folders go when the view does, as `DroppedScreenShotCopierMac`'s do. `chrome/browser/ardia/tests/test_promised_file_drops.py` compiles these methods against AppKit and walks every outcome | Chromium registers file promises and image types on its web view and receives promised files itself |
| `chromium-widget-presentation-callback.patch` | `RenderWidgetHost::ForceRedrawAndNotifyPresentation` asks the renderer for a forced redraw through a new `blink::mojom::Widget::ForceRedrawAndReportPresentation() => (bool presented)` (upstream `ForceRedraw` replies the same whether or not the frame made it to screen) and runs its callback with `true` only when that frame's `gfx::PresentationFeedback` isn't `failed()`, so a frame Viz discarded before activation reports `false`, as does a widget that is gone or drops the reply. `content/test/mock_widget` holds the new reply like it holds `ForceRedraw`'s. `tabs.screenshot` needs that evidence before `freshFrame: false` reuses a tab's surface: the visual-state callback only proves the renderer submitted a frame, and a copy taken right after it can still read the previous active frame, so `ScreenshotFrameTracker` (`ac_cli_screenshot_frames.cc`) marks a frame tree reusable only once a fresh copy and a presentation requested after the last invalidation have both landed. | `content/public` exposes a presentation or activation callback of its own |
| `chromium-copy-popup-output-scale.patch` | `RenderWidgetHostViewBase::CopyMainAndPopupFromSurface` draws an open popup (or unbounded window) into the main copy at its offset times the copy's own output scale, measured from the copy's source rect, and asks the popup's surface for the source rect moved into the popup's DIPs. Upstream draws it at its device-pixel offset from the view's origin and subtracts that device-pixel offset from a DIP rect, which is right only for an unclipped copy at the device scale; `tabs.screenshot` with `maxEdge` (a GPU-downscaled copy) or a clip moved the popup away from where it sits on the page. An unbounded window's own copy ignores the clip and output size and returns the whole layer, so it is drawn with `drawImageRect` into its rect at the copy's output scale (`ArdiaSecondaryDestRect`) rather than at an unscaled offset. `ArdiaSecondaryCopyScale`, `ArdiaSecondaryCopyOffset` and `ArdiaSecondaryDestRect` are the whole placement rule, and `test_cli_media_lean.py` compiles them straight from this patch. | Upstream places the secondary surface by the copy's output scale and source origin |
| `chromium-capture-wake-lock-awake-only.patch` | `WebContentsImpl::IncrementCapturerCount` requests the capture wake lock only while a capturer asked to stay awake. Chrome bound the lock on the first `stay_awake` capture and then requested it on every later increment, so after a tab share had ended, a capture that asked for no wake lock (the `ardia` command's visible-tab hold) kept the display awake | Chromium requests the capture wake lock only for capturers that asked to stay awake |
| `chromium-fullscreen-ignores-own-capture.patch` | `FullscreenController::MaybeToggleFullscreenWithinTab` enters fullscreen-within-tab only when the tab has a visible capturer that is not one of Ardia's own keep-visible holds (`content::ArdiaIsVisiblyCapturedByOthers`). Chrome did it for any `IsBeingVisiblyCaptured()`, so while `ardia browse` held a tab (`ardia::KeepTabVisible`: the DevTools hold, the live hold, a full-scope session) a page's full screen filled only the content card: no window full screen, sidebar still shown. `KeepTabVisible` counts each hold in `content::g_ardia_own_visible_capture_count`; the controller compares the count with `visible_capturer_count_` | Chromium enters fullscreen-within-tab for any visible capturer; a real tab capture (`getDisplayMedia`, cast) still does, as in Chrome |
| `chromium-device-emulation-size-reset.patch` | `WebContentsImpl::ClearDeviceEmulationSize` forgets the emulated size also when the page has no view. It returned early then, so a DevTools viewport override (`ardia browse set viewport`) whose renderer crashed before the session detached left `device_emulation_size_` set, and a reload came back at the emulated size for good (`GetSizeForMainFrame`). Only the view's own resize back stays conditional on there being a view | Chromium clears the emulated size when the page has no view |
| `chromium-devtools-find-detach-keeps-selection.patch` | A DevTools session that never used Chromium 156's new `FindInPage` domain leaves the tab's find alone when it detaches. Upstream's `FindInPageHandler::Disable()`, run at every detach, called `StopFinding(CLEAR_SELECTION)` on any tab that had ever run a find, and the renderer's "Unselect" took the caret out of a focused field. ArdiaCore's own sessions (tab pictures through `Page.captureScreenshot`, cookie reads) attach and detach on their own, so after ⌘F a page's script-set caret vanished within seconds. `Disable()` now stops only a find its handler started | Chromium's `FindInPageHandler::Disable()` stops clearing a find the session never started |
| `chromium-devtools-device-mode-first-fit.patch` | DevTools' device mode fits the page to the pane the first time it is turned on. With Zoom on "Fit to window" the frontend works the scale out once, from the first size `DeviceModeView` measures (`DeviceModeModel`'s `#autoFitScaleOnInitialize`). Turned on in an open DevTools, that measurement ran while the inspected page's placeholder was still a child of the view itself and shared the column with the new content area, so a phone came up at half its fit scale (Pixel 9 Pro at 41% where 84% fits) until another device was picked. `contentAreaResized()` now waits until the placeholder sits inside `.device-mode-content-area`; the layout that moves it there measures again | DevTools' `DeviceModeView` takes its first content-area measurement only after the inspected page's placeholder has moved into it |
| `chromium-neterror-game.patch` | "Where's the lamb?" replaces the dino: the offline page and chrome://game (below) | Never: Ardia feature (its offline game) |
| `chromium-autofill-address-bubble-window.patch` | Chrome's offers to save or update an address (and its address sign-in promo) look the `AutofillBubbleHandler` up on the tab's Browser (`AutofillBubbleHandler::Get` on its unowned user data, as the save-card bubble already does), so they reach ArdiaCore's handler (`ACBrowserWindow::AttachBrowser` registers it): `FindBrowserWindowWithWebContents` finds BrowserViews only. It also carries CEF's `chrome_autofill_bubble_3796`: a tab with no window, or a handler that shows nothing, gets no address or card bubble instead of a crash | Chromium's address bubbles find their handler on the tab's Browser, as the save-card bubble does |
| `chromium-password-generation-local.patch` | Chrome offers "Suggest strong password" without password sync (`PasswordFeatureManagerImpl::IsGenerationEnabled`); generated passwords save to the profile's local store like any other. With no account, its popup says "Passwords are saved to Password Manager on this device." instead of "…saved to Google Password Manager for ." | Chromium offers password generation without password sync |
| `chromium-password-string-erase.patch` | A `PasswordString` that holds its password as a plain `std::u16string` (Chrome's default; the process-bound backing, `kUseProcessBoundPasswordString`, is off) zeroes it, every byte of its capacity, when it is destroyed, cleared or assigned over. Chrome only cleared it, so every saved password a store read decrypted stayed in freed memory, including the results Chrome drops when their consumer has gone (`ConsumerReplyConverter`). Only `password_string.cc` changes, so the header and its ~180 includers don't rebuild. `ac_passwords_logins` (sync's read) refuses to run with the process-bound backing on, since that backing's buffer isn't erased | Chromium zeroes a plain `PasswordString` itself, or turns `kUseProcessBoundPasswordString` on |
| `chromium-os-crypt-decrypt-erase.patch` | `os_crypt_async::Encryptor`'s decrypt paths zero their plaintext temporaries, every byte of their capacity, before they're freed: the byte vector a key decrypts into (`DecryptData`), the string `DecryptString` copies from (it now assigns straight into the caller's string, with no temporary in between) and `DecryptString16`'s UTF-8 copy. What they return is unchanged; cookies and every other os_crypt user decrypt exactly as before. Without it a saved password's plaintext stayed in freed memory twice on every read, before it reached the `PasswordString` that `chromium-password-string-erase.patch` erases | Chromium zeroes `os_crypt_async::Encryptor`'s decrypt temporaries itself |
| `chromium-tab-sharing-capturer.patch` | Each tab-sharing infobar remembers the frame whose capture it's for (`TabSharingInfoBarDelegate::capturer_id()`): a tab shows one infobar per share, and "Share this tab instead" moves only that share, never another call's | Chromium keys each tab-sharing infobar by its capturer |
| `chromium-keep-old-frame-on-swap.patch` | A same-site click swaps the page's view: `RenderFrameHostManager::CommitPending` hides the old view before the new view's `TakeFallbackContentFrom`. ArdiaCore hosts each page's NSView itself, so each page view has its own `BrowserCompositorMac` (Chrome's pages sit in Views layers and never lose theirs), and the hide dropped the old view's compositor, with the frame's `CALayerParams` and the GPU process's `CAContext`, so the new view showed the page's root background until its own first frame (GitHub issue #795). Now `TransitionToState(HasNoCompositor)` keeps a view's compositor that has a frame as `retired_compositor_`, suspended and detached, with a clone of its last `CALayerParams` (`GetLastCALayerParams` answers from it when the view's own compositor has none); a view hidden before its own first frame keeps the one it inherited instead. The new view's `TakeFallbackContentFrom` takes it over for at most 4 s, and its first `CALayerParams` (`AcceleratedWidgetCALayerParamsUpdated`) releases it 50 ms later, after the NSView has the new contents. A retired compositor that no view takes over (a tab switch hides a view the same way) is released after 100 ms, and destroying the view releases it. Measured in `scripts/benchmarks/perf/vs-browsers.md` › Same-site link click | Never while ArdiaCore hosts each page's NSView with its own `BrowserCompositorMac`; or Chromium keeps the old compositor until the new view takes its fallback |
| `chromium-keep-compositor-on-occlusion.patch` | A window on another macOS Space is occluded (`WebContentsImpl` hides its page views with `OCCLUDED`, after the 1 s delay in `web_contents_view_cocoa.mm`), and `RenderWidgetHostViewMac::WasOccluded` calls `SetRenderWidgetHostIsHidden(true)` the way a tab switch does, so `UpdateState` moved the page's `BrowserCompositorMac` to `HasNoCompositor` and the view lost its compositor and last frame; on return the page was blank until the renderer drew a new frame (GitHub issue #662). Now `UpdateState` keeps `HasOwnCompositor` when the host is hidden but the view's root layer is still visible, which is the occluded case: the renderer still gets `WasHidden` and stops, but the compositor, the NSView's `CALayerParams` and the locked frame stay (`DelegatedFrameHostIsVisible` stays true, so the frame evictor does not run), and `SetRenderWidgetHostIsHidden(false)` calls `DelegatedFrameHost::WasShown` itself because the state doesn't change. A real hide (`RenderWidgetHostViewMac::Hide`: a tab switch or a closed tab) sets the layer invisible before `WasOccluded`, and `SetViewVisible(false)` runs `UpdateState` for a held compositor, so it retires and releases after 100 ms as `chromium-keep-old-frame-on-swap.patch` made it. Held for at most 10 minutes: every window `[NSWindow isOccluded]` reports (on another Space, minimised or covered by other windows) that has drawn a frame keeps its compositor's GPU memory and the frame's IOSurface (measured 10-30 MB a window) until it returns, the view hides, the page closes, 10 minutes pass (`BrowserCompositorMac::ReleaseHeld`, then the window comes back blank until the renderer draws, as without the hold) or memory pressure starts (a `base::MemoryConsumer`, driven by the browser's `MemoryPressureListenerPolicy`; no compositor is held while the system is under pressure). The hold time is the `hold_for` param of the `HoldCompositorWhileOccluded` feature (the patch defaults to 10 minutes; Ardia launches with `HoldCompositorWhileOccluded:hold_for/120s`, and `--enable-features=HoldCompositorWhileOccluded:hold_for/5s` overrides it for tests; disabling the feature turns the hold off). Trace events `BrowserCompositorMac::HoldForOcclusion`, `BrowserCompositorMac::ShowHeld` and `BrowserCompositorMac::ReleaseHeld` (category `content`). Each hold and each release, at the time limit or under memory pressure, also goes through `g_ardia_kept_frame_counted` (set by `ac_engine_counts.mm`), which ArdiaCore sends the app as one `engine.counts` event per count, stamped with the wall-clock time of the hook (the app drops a count stamped before the current sharing period began), counted as `usage_counts.kept_frames_held`, `kept_frames_released_at_limit` and `kept_frames_released_under_pressure` (#2606). `packages/ardiacore/tests/occlusion-compositor-wiring.test.mjs` pins the wiring | Never while ArdiaCore hosts each page's NSView itself; or Chromium keeps an occluded view's compositor and last frame |
| `chromium-hold-compositor-for-recent-tabs.patch` | An opt-in macOS experiment suspends recently hidden tabs’ compositors so switching back can reuse the last frame and root frame sink. It defaults to off. With the feature enabled, up to four views across all windows keep their compositors for five minutes. Showing or closing the tab, a compositor state change, or memory pressure ends the hold. The oldest hold expires first when the limit is reached. The renderer stays hidden and its frame remains evictable. The `BrowserCompositorMac::HoldHiddenTab` trace event records the hold separately from the occlusion counters. To try two views for 30 seconds, use `--enable-features=HoldCompositorForRecentTabs:tabs/2/hold_for/30s` | Chromium reuses recent tabs’ compositors on macOS, or the experiment ends |
| `chromium-mac-async-root-frame-sink-teardown.patch` | Mac only. A window's root compositor frame sink goes without the browser waiting on the GPU process (#3688). `HostFrameSinkManager::InvalidateFrameSinkId` sent `DestroyCompositorFrameSink` as a synchronous mojo call for every root sink made with GPU compositing, so closing a window (`ViewsNSWindowDelegate windowWillClose:` → `~NativeWidgetMacNSWindowHost`) or retiring a page compositor (`BrowserCompositorMac::ReleaseRetiredCompositor`) held the UI thread until viz answered: the top main-thread freeze of 0.2.47 and 0.2.48. That wait keeps a GL surface from outliving its X11 window or a non-DirectComposition HWND; on macOS viz draws into IOSurfaces handed to the browser as `CALayerParams` and never holds the NSWindow, the case Windows already exempts for DirectComposition. `VizProcessTransportFactory` now creates the Mac root sink with `maybe_wait_on_destruction` false, so it goes with the ordered, asynchronous `InvalidateFrameSinkId`, which erases the root sink in viz. `--disable-features=AsyncRootFrameSinkTeardown` brings the wait back. The series line is `mac`, so neither Linux nor Windows applies it | Chromium stops waiting on viz when a Mac root frame sink is destroyed |
| `chromium-share-picker-finishes-once.patch` | Mac only. A page's Web Share sheet reports its outcome once (#10531). `SharingServicePicker` ran its mojo callback from every terminal ShareKit delegate call, and ShareKit keeps the delegate alive after the bridge drops it, so a `didShareItems:` after the picker closed with no service, after a failure or after an earlier success ran an empty `base::OnceCallback` and its `CHECK` stopped the browser (`EXC_BREAKPOINT`, 0.2.52-nightly.4). Every terminal call now goes through `-finishWithError:`, which runs the callback only while it is held | Chromium's `SharingServicePicker` ignores delegate calls after its callback has run |
| `chromium-windowless-page-screen-rects.patch` | A tab whose page view isn't in a window (a background tab the `ardia` command or a link opened, before Ardia shows it) tells its renderer the window it belongs to. Stock Chrome on macOS sends a hidden widget no screen rects at all (`RenderWidgetHostImpl::SendScreenRects` returns while `is_hidden_`), and a view without a window counts as headless: `SetBounds` copies the view's own rect into the window frame, so pages read 0x0 at 0,0, or outer equal to inner at 0,1080, until the tab is shown. Now `SendScreenRects` goes ahead once for a hidden widget that has never had a window rect when ArdiaCore says it's a tab's (`g_ardia_hidden_widget_takes_screen_rects`; later moves wait for the tab to be shown, as stock), and `RenderWidgetHostViewMac::GetBoundsInScreen` and `GetViewBounds` ask ArdiaCore (`g_ardia_windowless_page_screen_rects`, `ac_windowless_page.mm`) while the view has no window (`IsHeadless()`) or an empty one: the tab's own window if it's on screen, else the front window showing pages, with the content origin of the page shown there (else the bottom-right corner). So `outerWidth`/`outerHeight`, `screenX`/`screenY` and `innerWidth`/`innerHeight` match the shown tab's from the page's first script, and showing the tab later changes nothing the page can see. A tab outside a Browser (extension pages, DevTools) stays stock. No view moves, so focus, visibility, throttling and dialogs don't change. `ac_cli_control` status reports `windowlessPages {given, missed}` (tabs given a window's geometry, tabs with no window on screen to take it from) | Never while background tabs live outside any window; or Chromium sends a windowless hidden view its window's screen rects |
| `chromium-mac-soft-navigation-time-origin.patch` | Mac only. A tab no longer crashes when a soft navigation's interaction is older than its document's navigation start (#4318): `SoftNavigationHeuristics::ReportSoftNavigationToMetrics` in `soft_navigation_heuristics.cc` takes Chromium's Fuchsia branch on the Mac too (`#if BUILDFLAG(IS_FUCHSIA) \|\| BUILDFLAG(IS_MAC)`), logging and returning early instead of `CHECK_GT(context->TimeOrigin(), ReferenceMonotonicTime())`, which trapped Mac renderers while painting (28 crashes on 3 Macs on 0.2.48). The Mac series base needs `soft_navigation_heuristics.cc`, packed with the engine build that ships this patch. The series line is `mac`, since the change is compiled for macOS alone | When the Chromium we build has upstream's early return on every platform (crbug.com/585428860, `SoftNavigationOutcome::kInvalidTimeOrigin`) |
| `chromium-desktop-capture-window-audio.patch` | A desktop getUserMedia of a window gets audio when its `DesktopMediaID` carries a `window_audio_type` (`ShouldCaptureAudio` in `desktop_capture_access_handler.cc`, which allowed audio only for screens and tabs). Only ArdiaCore's grant sets one (`ac_desktop_capture.mm`, from the share picker's audio checkbox); Chrome's own picker sets it only for getDisplayMedia, which doesn't take this path, so extensions' desktopCapture is unchanged | Chromium allows window audio on the desktop capture path, or Ardia's share picker drops window audio |
| `chromium-desktop-capture-native-picker.patch` | A desktop getUserMedia of a screen or window picked in macOS's own picker (`SCContentSharingPicker`, a `DesktopMediaID` whose `id_type` is `kNativePickerSession`) skips the Screen Recording check in `DesktopCaptureAccessHandler::HandleRequest`, as Chrome's getDisplayMedia does through `ScreenCaptureNeedsSystemLevelPermissions`: macOS counts the pick as permission for that one share. Only ArdiaCore's grant hands out such ids (`ac_desktop_capture.mm`'s `PickNativeDisplaySource`, from the share picker's Windows and Entire Screen on macOS 15+, where Ardia starts Chromium with `UseSCContentSharingPicker`); every other id still needs the permission | Chromium skips that check for native picker sessions on the desktop capture path |
| `chromium-video-super-resolution.patch` | Video upscaling on Apple silicon: a per-compositor gate (`RenderWidgetHostView::SetVideoSuperResolutionAllowed` → `BrowserCompositorMac`, kept across its compositors → `ui::Compositor` → `DisplayPrivate.SetVideoSuperResolutionAllowed` → `viz::Display`, which redraws once on a change → `gfx::FrameData`) reaches the GPU process's `ImageTransportSurfaceOverlayMac::Present`, where `CALayerTreeCoordinator::UpscaleVideo` hands the frame's video layers to ArdiaCore's upscaler (`g_ardia_create_video_upscaler`, set in the GPU process; `//ardia/core` `ac_video_upscaler.mm`). A frame whose upscale has just started holds its CA commit until the job completes (at most 0.6 of a display frame, 4–10 ms, posted, never blocking the GPU thread); a later finish replaces the committed layer's contents in a small CA commit, a redraw of the same frame takes the cached output at once, and the contents are a `CALayer`'s IOSurface or an `AVSampleBufferDisplayLayer`'s buffer alike. The browser side decides the gate (`ac_video_upscaling.mm`) | Never: Ardia feature (video upscaling on Apple silicon) |
| `chromium-freeze-spares-live-connections.patch` | Infinite tab freezing (Helium turns `InfiniteTabsFreezing` on) never freezes a page that holds a live connection: a WebSocket, WebTransport or WebRTC connection, or a direct socket with a request outstanding, sticky ones included (`content::ArdiaFrameHasLiveConnection`, `ardia_live_connection.cc`, from the frame's back/forward cache features). Chrome's freeze drops a WebSocket (`DisconnectWebSocketOnBFCache` acts on any freeze), so a chat or mail tab in the background lost its connection at every freeze. Every other freezing rule, and the periodic unfreeze, is Chrome's | Helium stops turning on `InfiniteTabsFreezing`, or Chromium's freeze spares pages with live connections |
| `chromium-memory-saver-pinned-tabs.patch` | Memory Saver's timer puts a pinned tab to sleep like any other tab (issue #1069: Top Apps tiles and pinned rows are Chrome's pinned tabs, and stayed loaded for hours at Maximum). `DiscardEligibilityPolicy` keeps a pinned tab only from an urgent discard (memory pressure), and `MemorySaverModePolicy` starts a pinned tab's timer however often it was revisited (the cap of 5 / 15 / 15 visits would exempt every tile in daily use). Every other protection is Chrome's. The two unit tests that state this are changed with it (`TestCannotDiscardPinnedTab`, `DiscardPinnedTabAboveMaxNumRevisits`) | Never while Top Apps tiles and pinned rows are Chrome's pinned tabs |
| `chromium-embedder-discard-veto.patch` | Mac and Windows. Chrome's discard eligibility asks one hook the embedder sets at startup whether a page may be discarded, so state Chrome doesn't track keeps a tab loaded through every automatic discard (Memory Saver's timer, memory pressure, frozen with growing memory, the loaded tab budget): `g_ardia_keeps_page(const PageNode*)`, defined in `discard_eligibility_policy.cc`, asked right after the checks that the page is a loaded tab and before the early answer for an external or frozen-with-growing-memory discard, a vetoed page refused outright as `kOptedOut` and recorded in Chromium's discard histograms. No header changes, so the series base needs no new file. Performance manager depends on no Ardia code. On Windows `//ardia/win`'s `kept_pages.cc` declares and sets `g_ardia_keeps_page` (`AskBeforeDiscards`) for the pages the app keeps; on the Mac `ac_discard_veto.mm` declares the hook, sets it in `InstallChromeHooks` and vetoes a page whose document came from a form post (`PostedDocument` document user data, set on a cross-document commit in `TabBridge::DidFinishNavigation`, so `pushState` and the back/forward cache keep it), a page whose live frames have a beforeunload handler (read per frame, so an open unload dialog still counts) and a page that started a download still running (`DownloadItemUtils::GetOriginalWebContents`). It also vetoes a tab an `ardia browse` session holds: `+[ArdiaCoreEngine holdTabsForCli:]` (the app's `engine.setCliHeldTabs`, on every hold change) marks those WebContents with `CliHeldTab` user data holding a deadline (the wall-clock time each hold ends, turned into a TimeTicks deadline on arrival and capped at 300 s; a mark past it vetoes nothing) drops the mark from the ones no longer held or whose deadline has already passed, says which tabs it marked, and answers how many held tabs Chromium asked to discard since the last call, each counted once per hold. `-[ArdiaCoreTab sleepIfHiddenFor:]` reports them as 100, 101, 102 and 103 with Chrome's own reasons, read with the veto bypassed (`ScopedDiscardVetoBypass`). An external discard (the tab menu's Sleep Tab) is never vetoed. Its unit test is `TestEmbedderVetoKeepsAllButExternal`. Memory Saver's timer drops a tab's one timer before it asks for the discard, so a veto used to end Memory Saver for that tab until it was shown again (#3943); `MemorySaverModePolicy::DiscardPageTimerCallback` now asks `g_ardia_memory_saver_keeps_page` first (the same veto, set in `ac_discard_veto.mm`, counted as `usage_counts.memory_saver_kept_tab_rearms`) and arms the timer again for the mode's interval, at most 10 minutes, so the tab sleeps within 10 minutes of the veto ending (unit test `KeptPageIsDiscardedOnceItIsNoLongerKept`). The series line is `mac,win` (#3860: Windows used to carry its own copy of the first hook); the Linux layer sets neither hook, so the Linux key doesn't move. Windows sets no Memory Saver hook, so its timer behaves as Chrome's there | Never: it is Ardia's own seam for state Chrome doesn't track |
| `chromium-mac-discard-keeps-pagehide.patch` | Mac only. During a non-urgent retained-WebContents discard, try fast shutdown only if the renderer has no unload handlers to run. When it has handlers, let the renderer reach the existing discard commit so `pagehide` can save site state. Monitor `Discarding.AttemptFastKillForDiscardResult` for the early shutdown decision and `Discarding.TabLifecycleUnit.DiscardLatency` for the cost. | When Chromium preserves pagehide during non-urgent retained-WebContents discards |
| `chromium-blink-page-snapshot.patch` | Adds `CaptureArdiaPageSnapshot` and `RunArdiaHitProbe` to `blink.mojom.Widget` (`platform_widget.mojom`, `WidgetBaseClient`, `WidgetBase`, `WebFrameWidgetImpl`, `RenderWidgetHost`, `RenderWidgetHostImpl`, `MockWidget`) so `PageReader` (`ac_cli_mojo_snapshot.cc`) and `StartHitProbe` (`ac_cli_mojo_hit_probe.cc`) collect DOM layout bounds, client rects, sensitivity, native clickability excluding Ardia's injected `pageScriptId` world, child-frame tokens, and serialized AX trees in one Mojo IPC per local frame root instead of fanning out CDP JSON-RPC commands, falling back to CDP if unavailable. | Chromium exposes a single-IPC DOM+layout+AX snapshot and hit-probe API on `RenderWidgetHost` |
| `chromium-agent-tab-interceptors.patch` | Hooks `BrowserWebContentsDelegate::GetJavaScriptDialogManager` (`g_ardia_agent_javascript_dialog_manager`), `BrowserWebContentsDelegate::RunFileChooser` (`g_ardia_agent_file_chooser`), and `WebContentsImpl::RunFileChooser` (`g_ardia_agent_allows_background_file_chooser`) so agent-owned and explicitly opted-in tabs (`ac_cli_tab_interceptors.cc`) deterministically handle JS dialogs and `<input type="file">` (including on background/offscreen agent tabs) without popping OS sheets or file panels. During window close or quit, Chromium handles the closing tab’s leave confirmation. | Chromium provides a per-tab headless dialog and file-chooser interception API |
| `chromium-lean-mode-loader-hook.patch` | Adds `g_ardia_will_create_subresource_url_loader_factory` in `ChromeContentBrowserClient::WillCreateURLLoaderFactory` for `kDocumentSubResource` requests so Linux (`ac_linux_host.cc`) and Windows (`ardia/win/main.cc`) install `ardia::MaybeProxyLeanURLLoaderFactory` for `Ardia.setLeanMode` with the same behavior as macOS. | `ChromeContentBrowserClient` exposes a subresource URLLoaderFactory hook for embedders |
| `chromium-page-window-drag-listeners.patch` | Mac only. The zero-frame window drag asks the top Chromium document to classify the press. Blink checks the hit node and its ancestors for mouse, pointer and drag listeners across script worlds and treats shadow hosts as interactive. Listeners on the document, the window and ancestors that are `html`, `body`, a boxless child of `body` (SvelteKit's mount) or span the page's width within 1 CSS px are page-wide delegation and don't count; the hit element's own listeners always do, except click and release listeners on a directly hit `html` or `body`. Blink's layout hit test also checks scrollbars and visible content that opts out of pointer hit testing. It excludes callbacks from Ardia's injected page script by its renderer script ID. The only information returned to the app is whether this document can hand off the press. | The renderer provides an equivalent draggable-region signal |
| `chromium-ardia-container-partitions.patch` | Keeps tab containers' site data apart. A new tab a container page opens (`CreateTargetContents`, keyed on `params.source_site_instance`, through Helium's `tab_util::GetSiteInstanceForNewTab` so an `about:blank` target still gets a site and keeps the partition) and a noopener or `target=_blank` window it opens (`ChromeContentBrowserClient::ShouldInheritStoragePartition`, Helium's containers hook) stay in that page's `ardia-container-*` storage partition instead of the profile's default one, and `BrowserWebContentsDelegate::IsPrerender2Supported` turns prerendering off for container pages, since `PrerenderHost` builds its page in the default partition. (The earlier `BrowsingInstance::GetSiteInstanceForURL` hunk for fixed-partition `about:blank` targets was retired on Helium 0.23.4 after upstream Helium `#3232` added `is_fixed_storage_partition()` to `patches/brave/containers/core.patch`.) That site, which Helium's hunk still gives every SiteInstance of a container BrowsingInstance, makes a never-loaded container page's first navigation swap in its new main frame before anything commits (`RenderFrameHostManager::PerformEarlyRenderFrameHostSwapIfNeeded`), and nothing gave that frame `RuntimeFeatureStateDocumentData` until the commit, so a frame or window the blank page created in between failed `CHECK(rfs_document_data_from_creator)` in `RenderFrameHostImpl::SetOriginDependentStateOfNewFrame` and took the browser down (#9954). `RenderFrameHostImpl::SetPolicyContainerForEarlyCommitAfterCrash`, which the early swap calls on the frame it makes current, now gives that frame the default `RuntimeFeatureStateContext` a new main frame gets in `FrameTree::Init` when it has none, and the commit replaces it. That hunk is in `render_frame_host_impl.cc` because the Mac series base holds no `render_frame_host_manager.cc`, and it applies to every early-committed frame, container or not. | Never: Ardia feature (tab containers) |
| `chromium-adaptive-dark-web-content.patch` | Adaptive Dark Mode (#8299, Safari 27.3's design on Blink's paint-time `DarkModeFilter`). `ChromeContentBrowserClient` asks one hook the embedder sets, `g_ardia_adaptive_dark_web_content(WebContents*)` (defined in `chrome_content_browser_client.cc`, null until the first `ac_adaptive_dark_set` call in `ac_adaptive_dark.cc` sets it), whether a page adapts. When it does, `GetPreferredColorScheme` answers dark, so a page that declares `color-scheme: light dark` shows its own dark style and Blink's forced darkening leaves it alone, and `OverrideWebPreferences` / `OverrideWebPreferencesAfterNavigation` set `force_dark_mode_enabled`, so a page with no dark style is darkened at paint time; `color-scheme: light only` (`ColorSchemeFlag::kOnly`, document or element) opts out in Blink's own `ComputedStyleBuilder::SetUsedColorScheme`. The after-navigation half decides again on every committed navigation, so a per-site choice applies from the new page's first style; `ac_adaptive_dark_set` calls `OnWebPreferencesChanged` on the tabs whose answer changed, so switching it needs no reload. Blink leaves icon-sized images (including emoji and sprite crops) in their authored colors and skips near-white dots up to 16 × 16 CSS pixels and pills up to 8 × 48 in either orientation on both background paint paths (#9466). Run `node scripts/adaptive-dark-check.mjs <Ardia.app>` on a macOS dev build to compare the rendered pixels across a live toggle. Paint-time only: `getComputedStyle` and canvas readback keep the authored colors. No header changes | Never: Ardia feature (Adaptive Dark Mode) |
| `chromium-hidden-document-pip-focus.patch` | Show Document Picture-in-Picture without activation when a hidden page opens it on a tab switch (#9219). Foreground requests keep Chromium’s focus policy. | When Chromium opens PiP from hidden pages without activation |
| `chromium-pip-document-observer-ends-with-its-window.patch` | Stop watching the tab that opened a Document Picture-in-Picture window once that window closes. Without it, closing that tab later made Chromium forget another tab's video window, which then couldn't be closed (#7916). | When the pinned Chromium resets `document_web_contents_observer_` in `CloseWindowInternal`, as its main branch does |
| `chromium-extension-tab-opener.patch` | Carries the validated `tabs.create` opener through navigation. When the built-in PDF viewer omits `openerTabId`, the sender’s outermost tab supplies the opener for foreground and background links. Insertion observers see the relationship only if the opener still belongs to the destination strip. The DOM opener stays unchanged. | Chromium preserves `openerTabId` in `tabs.onCreated` itself |
| `chromium-extension-tab-activation.patch` | Linux only. Each Linux tab lives in a hidden Chromium Browser and the app draws the tab strip, so `tabs.update` (`active`, `selected` or `highlighted`) and `tabs.highlight` change only Chromium's strip and leave the app on its tab with the page hidden. Both now call `g_ardia_show_tab_for_extension`, which the Linux app host sets while the app runs: it sends the app the `activation` bridge event (`reason: "extension"`) unless the tab is already on screen or outside a hosted window, and `tabs.update` answers once `tab.show` shows the tab, or after 1 s. With the hook unset, both answer at once as before. | Chromium draws its own tab strip, so activating a tab in the strip shows it |
| `chromium-user-script-listener-per-profile.patch` | A navigation waits only for its own profile's content scripts (an off-the-record profile's for its original profile's), and a profile's waiting navigations resume as soon as that profile's scripts are ready or the profile shuts down. A profile whose scripts are not ready 10 s after they changed logs an error and stops holding navigations. `UserScriptManager` counts an extension as pending before it adds the scripts, so a load that finishes synchronously, or adds nothing while the listener found patterns, still signals. `UserScriptLoader` answers its waiting callbacks with an error when it cannot share the loaded scripts, instead of never. Before this, one profile unloaded or stuck mid-load held every profile's matching navigations forever (#13090). | Chromium scopes `UserScriptListener` per profile and bounds its wait |
| `chromium-hidden-window-navigate.patch` | Keeps external navigations (such as CDP `Target.createTarget` and `/json/new`, which pass no `source_contents`) out of hidden internal ArdiaCore windows (`g_ardia_hidden_from_extensions`, such as `Purpose::Blocker` and `Purpose::Offscreen`) unless the host explicitly opts in for its own `openTab:` call (`g_ardia_allows_hidden_navigate`), clearing `params->browser` before `source_contents` fallback and skipping hidden browsers in `GetOrCreateBrowser` (#8906). | When Chromium's CDP target creation and navigator skip embedder-hidden internal windows |
| `chromium-hosted-link-preview.patch` | In hosted Linux tabs, moves the URL preview to the top of the page when the pointer approaches it. Chromium’s downward slide clips the URL on X11 and moves it outside the window on Wayland. | When Chromium keeps the bubble within the hosted page |
| `chromium-idle-timers-off.patch` | On the Mac and Linux, an idle browser stops waking for Chrome features Ardia never shows: `PageResourceMonitor` (a MemoryInfra dump of every process and a CPU query every 2 minutes for UKM) is not created, `UserPerformanceTuningManager` gets no `UserPerformanceTuningNotifier` (its `ProcessMetricsDecorator` interest token dumped every process every 2 minutes for the Memory Saver promo), user education always gets the `StubIdleObserver` (no 15 s `ui::IdlePollingService` poll), and the blockfile backend's stats timer ticks every 5 minutes instead of 30 s, so trimming starts 10 minutes after the cache opens instead of 5½ (#9861) | When Chromium stops running these timers for an embedder that shows none of their UI |
| `chromium-isolated-world-trusted-events.patch` | Linux and Windows (`linux,win`). Skips untrusted UI and click/mouse/key/pointer window events in `JSBasedEventListener::Invoke` for isolated worlds that opt in (`WebIsolatedWorldInfo::ignore_untrusted_ui_events` on Linux, `ardia-links` inspector world on Windows), avoiding V8 entry and `Event` wrapper allocation on synthetic event bursts while keeping window-capture priority ahead of page scripts. A trusted `mouseup` allows the next untrusted `click` on that window through its active dispatch to preserve site-peek cancellation, cleared when `EventDispatcher::DispatchEventPostProcess` or `EventTarget::DispatchEventInternal` ends dispatch (#11026). | When Blink lets an isolated world filter untrusted window UI events natively without entering V8 |
| `chromium-blink-memory-monitor-off.patch` | On the Mac, Linux and Windows, renderers stop reading their own memory every second for a UMA histogram Ardia never uploads (#11320). `BlinkInitializer::RegisterMemoryWatchers` no longer starts `HighestPmfReporter`, the only desktop observer of Blink's `MemoryUsageMonitor`, so the monitor's 1 s timer never starts. The reporter only kept the highest private footprint for `Memory.Experimental.Renderer.HighestPrivateMemoryFootprint.*` at 2, 4, 8 and 16 minutes after the first main-frame navigation; a renderer whose pages never commit a local main frame (one hosting only out-of-process iframes) polled forever. The 20-tab idle trace in #11319 counted it at about 0.17 tasks/s per renderer. OOM reporting (`CrashMemoryMetricsReporterImpl`), `MemorySaverController`, `performance.memory`, `measureUserAgentSpecificMemory`, Memory Saver and tab discarding read memory on their own and are unchanged; Android's observers (OOM intervention, user-level memory pressure, private footprint provider) are not built. `test_blink_memory_monitor_off.py` checks the patch | When Chromium stops running `HighestPmfReporter` for an embedder that uploads no UMA |
| `chromium-profile-acquired-hook.patch` | Mac only. `ChromeMainDelegate::PostEarlyInitialization` calls `g_ardia_profile_acquired` right after this process takes the profile's process singleton, before Local State, prefs or any profile is read or written; a nonzero answer releases the singleton (`ChromeProcessSingleton::Cleanup`: lock, socket and cookie) and is its exit code, so Chrome stops there and leaves no singleton behind. The hook is declared in `ac_profile_acquired.h`, not `ac_hooks.h`, which the Linux layer copies (it would move the Linux key). ArdiaCore asks its delegate (`engineDidAcquireProfileAtPath:` with the user data directory Chromium took (`DIR_USER_DATA`), optional; `ArdiaCoreEngine.reportsProfileAcquisition`), and the GPUI app snapshots the React Native documents and opens its session only then | Never: Ardia feature (the GPUI app owns the shared profile before it touches it) |
| `chromium-session-ending-hook.patch` | Mac only. `BrowserProcessImpl::EndSession()` calls `g_ardia_session_ending` first. On SIGTERM (logout, shutdown, reboot, an update) `chrome::SessionEnding()` runs it and then terminates the process at once, so `PostMainMessageLoopRun`, where ArdiaCore tells its delegate the engine is shutting down, never runs. ArdiaCore points the hook at `OnSessionEnding`, which asks the delegate's optional `engineSessionWillEnd` (else `engineWillShutDown`), so the GPUI app drains its profile writers on that path too, within a shorter bound, while the process still holds the profile. Declared in the Mac-only `ac_session_ending.h` | Never: Ardia feature (the GPUI app's writes end before the engine does) |
| `chromium-temporary-tab-restore-hook.patch` | A tab ArdiaCore marks temporary (`ArdiaCoreTab.temporary`: the Peek's page, until it becomes a tab) never reaches Chrome's Recently Closed: `TabRestoreServiceHelper::PopulateTab` asks `g_ardia_live_tab_skips_restore` (ArdiaCore: the tab's `SessionID` is in `TabBridge`'s temporary set, or the tab is in an automation window, `spec/cli.md` › The engine's token connection) and records no navigations for it, so the single-tab close, an extension's `tabs.remove` and a window's or group's close all leave it out, and no real entry is evicted to make room for it. A window entry renumbers the tabs it keeps and maps the selected tab into them; when the temporary tab itself was selected, its source (the hook names it) is selected instead, else the nearest kept tab, so `chrome.sessions` reports the right active tab | Never: Ardia feature (Peek and automation tabs stay out of Recently Closed) |
| `chromium-hosted-browsers-no-session-service.patch` | Chrome's `SessionService` tracks no Browser ArdiaCore hosts (`g_ardia_omits_from_session_service`, answered by `ACBrowserWindow::IsOurs`), the ones Chrome creates and ArdiaCore adopts (`chrome.windows.create`) included, as its own already were (`omit_from_session_restore`). Ardia keeps its own session (`session.json`), so after a crash Chrome's last session brings back nothing, a Peek included, into Recently Closed | Never while Ardia keeps its own session (`session.json`) |
| `chromium-favicon-peek-without-recovery.patch` | A private window's favicon lookup (`favicons.peek`, `ac_favicons_peek`) reads the regular profile's `Favicons` database on the history backend's own read-write connection, and a query that hit a corrupt page ran that connection's error callback (`sql::Recovery`: recover or raze), so a read that must write nothing could rewrite the file (#3890). `favicon_database.cc`'s error callback returns at once while `favicon::ArdiaRunWithoutRecovery(base::FunctionRef<void()>)` runs (a thread-local flag set only for that call, on the backend sequence); the read fails and the peek gets a miss, and the next ordinary request recovers the database as before. `ac_favicons.cc` runs a peek's reads as a `HistoryDBTask` inside it and answers a miss whenever the function reports a held-back error, even with rows read before it; a peek's page read never falls back to the host, because that path asks the History database for the origin's last visit and History's own error callback can raze it (chrome://, extension and isolated-app pages still go through `FaviconService`, which draws them without the database). No header changes. Unit test `ArdiaReadWithoutRecoveryLeavesCorruptFileAlone` | When Chromium's history backend gives favicon reads a path that never recovers or razes, or `favicons.peek` gets its own read-only copy |
| `chromium-angle-metal-shader-cache.patch` | The framework ships ANGLE's prebuilt Metal shader cache (`gpu_shader_cache.bin`) again: Helium applies ungoogled's `fix-building-with-prunned-binaries`, which drops it from `chrome_framework_resources` | Helium stops dropping `gpu_shader_cache.bin` (ungoogled's `fix-building-with-prunned-binaries`) |
| `chromium-ungoogled-disable-default-extensions.patch` | ungoogled's `0005-disable-default-extensions` (BSD), which Helium leaves out, without its `webstore_installer.cc` part (that part stubs out Web Store installs): no Web Store hosted app or in-app payments app among the component extensions | Helium applies ungoogled's `0005-disable-default-extensions` itself without its `webstore_installer.cc` hunk, so Web Store installs keep working |
| `chromium-ungoogled-disable-missing-key-warning.patch` | ungoogled's `0013-disable-missing-key-warning` (BSD), which Helium leaves out: no "Google API keys are missing" infobar | Helium applies ungoogled's `0013-disable-missing-key-warning` itself |
| `chromium-ungoogled-mime-util-ymp.patch` | iridium's `mime_util-force-text-x-suse-ymp-to-be-downloaded` (BSD), which Helium leaves out: YaST one-click files download instead of rendering | Helium applies it itself, or Chromium downloads YaST one-click files |
| `chromium-background-instance-no-default-handlers.patch` | A hidden test instance (`ARDIA_BACKGROUND=1`, which the app passes as `--ardia-background`; ArdiaCore sets `g_ardia_background_instance`) never sets a system default: `shell_integration`'s `SetAsDefaultBrowser`, `SetAsDefaultClientForScheme` and `SetAsDefaultHandlerForUTType` log a line and return false, so chrome://settings' Make default, the default browser prompt or a default protocol handler in a scratch copy can't change the owner's defaults. The app's own Set as Default goes through `ArdiaSystem.setAsDefaultBrowser`, which does the same | Never: hidden test instances must not change the owner's defaults |
| `chromium-apple-passwords-host-skipped.patch` | Native messaging starts Apple Passwords' helper (`com.apple.passwordmanager`) only for a browser process holding `com.apple.developer.web-browser.public-key-credential`. The helper's parent launch constraint accepts any parent with that entitlement (besides its list of known browsers, which doesn't name Ardia) and kills it at exec under any other, which left a crash report at every connectNative of the iCloud Passwords extension once Helium's `scan-chrome-native-messaging-hosts` found its manifest in `/Library/Google/Chrome/NativeMessagingHosts`. A release signed with `Ardia-ICloudPasskeys.entitlements` finds the host; Debug, train and ad hoc builds don't, and `FindManifest` answers "Can't find native messaging host" there | Apple's helper names Ardia among its known browsers, or Chromium checks the entitlement before it launches the helper |
| `chromium-extension-renderer-relaunch.patch` | On the Mac, `RendererStartupHelper::OnRenderProcessLaunched` no longer stops the browser when a launched renderer of its own profile has no extension state: when `RenderProcessExited` cleared it before the launch notification arrived, the process is initialized again (`InitializeProcess`: its extensions, permissions and session info go out on its live channel) instead of failing `CHECK(GetRenderer(host) != nullptr \|\| !IsSameContext(...))`, and with no channel left it does nothing. That CHECK stopped the whole browser (`EXC_BREAKPOINT` at `OnRenderProcessLaunched + 224` under `ChildProcessLauncher::Notify`, 0.2.48 on 2 Macs in 2 days, #4299). Chromium only registers the process again on Android and ChromeOS, which leaves a reused host's next `InitializeProcess` returning early with nothing sent | Chromium handles the restart race on the Mac itself |
| `chromium-extension-tab-move-closing-window.patch` | An extension's tab move between windows (`chrome.tabs.move` with a `windowId`, `chrome.windows.create` with a `tabId`) fails before anything detaches when either window is closing. Into one running its unload handlers the moved tab would die in its `CloseAllTabs`; into a delete-scheduled one (still in `WindowControllerList`, gone from `GlobalBrowserCollection`) `TabListBridge::MoveTabToWindow` hit `CHECK(target_window)`: "No window with id". Out of a closing one, a `ClosePage` already sent acked into `Close` after the move and closed the tab in its new window: "Tabs can't move out of a window that is closing.", checked in `tabs_util::ValidateTabForMove` (shared by `tabs.move` and `windows.create`, so before `windows.create` makes its window) | Chromium refuses an extension's tab move into or out of a closing window itself |
| `chromium-extension-app-windows.patch` | On the Linux GPUI app host every tab has its own hosted `Browser`, so `chrome.windows` and `chrome.tabs` showed one window per tab. While the host has switched the registry on (`extensions::app_windows`, new `ardia_app_windows.{h,cc}`), extensions see one window per (Ardia window, profile): `tabs.query`, `windows.get/getAll/getCurrent/getLastFocused`, the tab object's `windowId`, `index`, `active` and `highlighted`, and the current window come from the registry, which reads each tab's hosted parent and the app's `extensionWindow` order. Chromium's own per-tab-window events are dropped and the registry dispatches the Ardia window's (`tabs.onActivated` with `previousTabId`, `onMoved`, `onDetached`/`onAttached`, `onRemoved` with `isWindowClosing`, `windows.onCreated`/`onRemoved`/`onFocusChanged`). `tabs.move`, `windows.create/update/remove` and `tabs.create({windowId, index})` on Ardia windows go to the app as requests. `GetTabById` keeps the real `Browser`, so mutating callers are unchanged; with the registry off nothing changes | Chromium shows the windows of an app that hosts one page per `Browser` as the app's own windows |
| `chromium-webstore-icon-optional.patch` | A Web Store install goes on with the default icon when the listing's icon can't be fetched or decoded. Chrome's `WebstoreInstallHelper` fetched the store's lh3.googleusercontent.com icon before the install prompt and ended the install with "Image decode failed" on any DNS, block, Local Network Access, HTTP or decode failure, before the CRX was downloaded (#1135). The failure is logged. | Chromium lets a Web Store install go on without the listing's icon |
| `chromium-enterprise-context-info.patch` | `chrome.enterprise.reportingPrivate.getContextInfo()` answers with the device's context in every build. Helium builds with `enterprise_cloud_content_analysis=false` (ungoogled's `fix-building-without-safebrowsing`), and in such a build `EnterpriseReportingPrivateGetContextInfoFunction::Run` answered with no arguments: the caller got `undefined` and no `lastError`, so Google's Endpoint Verification threw reading `realtimeUrlCheckMode` and never reported the device, which kept Google's context-aware access blocked (GitHub issue #1088, Helium's imputnet/helium#2386). `ContextInfoFetcher` already leaves the content analysis connector fields out when the flag is off, so `Run` now always uses it: affiliation ids, browser version, site isolation, the built-in DNS client, Chrome Remote Desktop blocking, the OS firewall and the system DNS servers, with real-time URL checks and Safe Browsing reported as disabled (ungoogled's `ToContextInfo`). Nothing is sent anywhere: the extension reads it | Helium builds with `enterprise_cloud_content_analysis=true`, or Chromium answers `getContextInfo` without it |
| `chromium-password-store-conditional-writes.patch` | A synced password write checks and writes in one step, inside the login database's own sequence and one `sql::Transaction` (#4724, #4707). `PasswordStoreBuiltInBackend` gains `UpdateLoginsIfPasswordIsAsync` (every form still under its key with the expected password; only the password, its date and its issues change, built from the stored row), `AddLoginIfAbsentAsync` (no row with its key, a "never save" entry included, and no saved login for its realm and username) and `RemoveLoginIfPasswordIsAsync` (a synced deletion removes only a copy still holding the synced password). `ac_passwords_replace` and `ac_passwords_remove_synced` reach them through `FromStore`; each store's write is atomic on its own, and a refusal in the second store leaves the first store's write for the next sync pass, stamped with the time sync read the logins so a local edit made meanwhile stays the newest copy. Chromium Sync's metadata is written in the same transaction and a failed commit puts its password processor in its error state. Before, it compared a `GetAllLogins` snapshot and then queued `UpdateLogins` or `AddLogin`, which matches by key alone or falls back to `INSERT OR REPLACE`, so an edit landing in between was lost. Only the built-in backend's files change | Chromium's password store offers a conditional write |
| `chromium-mac-passkey-configured-cached.patch` | Mac only (#4229, #9249, #9478). ArdiaCore warms the shared device answer on a utility queue before ChromeMain. The synchronous delegate uses the last answer or iCloud Drive. On macOS 26.2+ live WebAuthn checks refresh answers under 30 seconds old in the background and wait asynchronously for older or missing answers. A negative answer still checks Touch ID. | Chromium queries AuthenticationServices off the UI thread |
| `chromium-mac-token-watcher-shared.patch` | Mac only (#11935). `KeychainV2::GetTokenIDs` reads one process-wide `TKTokenWatcher`, which keeps its token list current, instead of making a new one per call. ArdiaCore warms it on a utility queue before ChromeMain. Every profile's unexportable-key garbage collection service asks whether the Secure Enclave is there, so each cold profile had paid a synchronous ctkd XPC on the UI thread. | Chromium keeps one `TKTokenWatcher` per process |
| `chromium-mac-secure-enclave-token-watcher.patch` | Mac only (#11946). `SecureEnclaveHelperImpl::IsSecureEnclaveSupported` (device trust) reads `KeychainV2::GetInstance().GetTokenIDs()`, the one process-wide `TKTokenWatcher` that `chromium-mac-token-watcher-shared.patch` keeps, instead of making its own, so it no longer pays a synchronous ctkd XPC on the calling thread and no Chromium code makes a watcher of its own | Chromium keeps one `TKTokenWatcher` per process |
| `chromium-mac-window-restoration.patch` | Mac only (#9478). Chromium checks the window’s restoration setting before scheduling, starting or finishing a delayed archive. ArdiaCore opts hosted windows out at creation. | Remote Cocoa honors the NSWindow restoration setting |
| `chromium-zombie-dealloc-tagged-pointers.patch` | Mac only (#13526). Chromium's `ZombieDealloc`, which stands in for `-[NSObject dealloc]`, hands tagged pointers to the original `dealloc` instead of destroying them. They have no memory, so it crashed when two threads first made the same shared AppKit colour together: AppKit deallocates the spare, and on macOS 27 those colours are tagged pointers | Chromium's `ZombieDealloc` leaves tagged pointers to the original `dealloc` itself |
| `chromium-ardia-layer.patch` | The macOS `//chrome:chrome_dll` (ArdiaCore's framework) links `//chrome/browser/ardia` and exports its `ac_*` calls | Never: it links Ardia's own layer |
| `chromium-extension-installed-bubble.patch` | Keeps Chromium’s install confirmation anchored in desktop hosts that use Views. Mac GPUI handles its own post-install event | When the Linux and Windows hosts handle the GPUI event |
| `chromium-pip-overlay-window.patch` | Chrome makes our `ArdiaVideoOverlayWindow` (`chrome/browser/ardia/pip/`, a `VideoOverlayWindowViews` subclass with its own buttons, progress bar, fade and bounds memory; the hook makes six methods virtual): Dia's video Picture in Picture window (measured in `spec/dia-spec.md` › Picture in Picture): nothing but the video at rest (the origin shows only with the controls); on hover a 35 % black scrim, back to tab (top left) and close (top right) as 28 pt rounded squares with 1 pt line glyphs, the origin centred in 13 pt, a bare play/pause glyph between bare ±10 s buttons (Chrome's, restyled; ← and → seek while they show), and a 5 pt progress bar that seeks; no previous/next track, time, mute, captions or minimize controls. The idle fade (Chrome's 2.5 s timer, rebound) skips while the pointer rests on a control. Controls fade in 200 ms ease-in-out. The window shows at once and fades out in Core Animation (100 ms from the close button, 70 ms otherwise, smooth while the tab is being shown), and a new window opens where the last one was left, sized to the new video and kept on screen (`ArdiaPictureInPicture.plist` in the user data dir). Closing it, by its button or by the window going away any other way, doesn't pause the video, which keeps playing in its tab, as in Dia (`OnCloseButtonPressed` asks for `kCloseWindowOnly`, and the subclass's `OnNativeWidgetDestroyed` tells the controller not to pause; Chrome paused whenever the window had a play/pause button). With Settings › Close button pauses Picture in Picture video on (`g_ardia_pip_close_pauses_video`), the close button alone goes through Chrome's `CloseAndPauseIfAvailable`, as in Arc Windows doesn't build `pip/` yet, so `VideoOverlayWindowViews::Create` keeps Chrome's own window there (`#if BUILDFLAG(IS_WIN)`) | Never: Ardia feature (Dia's Picture in Picture window) |
| `chromium-pip-user-agent-ignores-page-opt-out.patch` | A page's `disablepictureinpicture` stops only its own `requestPictureInPicture()`: the browser still hears the video can go into Picture in Picture (so auto PiP on a tab switch works), and a request from an isolated world (our PiP control's, `ac_content_renderer_client.cc`) or from the browser (Chrome's auto PiP) opens it. YouTube's player sets the attribute on video it doesn't mark backgroundable, YouTube TV's included (#908). The permissions policy still blocks. Adding the attribute while the video is in PiP still closes it; writing it again while it's already set (YouTube's player does on each video it loads) no longer does | Chromium lets user-agent and isolated-world Picture in Picture requests past `disablepictureinpicture` |
| `chromium-auto-pip-global-switch.patch` | On hosts that forward the global automatic Picture in Picture switch (macOS and Linux), it wins over a site's own setting: with `g_ardia_auto_picture_in_picture_off` (`+[ArdiaCoreEngine setAutoPictureInPicture:]`, `ardiacore_engine.mm`), `AutoPictureInPictureTabHelper::GetCurrentContentSetting` answers BLOCK for every page, a site the user allowed included. The scheme check in `IsEligibleForAutoPictureInPicture` also accepts plain http alongside HTTPS and file (#1954). Chromium still applies playback and site permission checks | Chromium lets a global setting override a site's automatic Picture in Picture setting, and its helper accepts plain http pages |
| `chromium-media-session-main-frame-handler.patch` | `content::ArdiaMainFrameHandlesEnterPictureInPicture` answers whether the tab's media session routes `enterpictureinpicture` to the main document's own handler; the manual Picture in Picture control (`ac_page_channel.mm` `EnterPictureInPictureForClick`) takes the media-session route only then, and otherwise asks the page's video element | Never while the manual Picture in Picture control chooses its route per tab; or content exposes the media session's routing |
| `chromium-widevine-without-cdm.patch` | Widevine answers as it does in Chrome on the Mac though Ardia has no Widevine CDM (Google licenses it only to VMP-signed browsers). With `g_ardia_widevine_without_cdm` (set by `ACMainDelegate` in every process) and no Widevine registered, the renderer's key system list gets Chrome's Mac Widevine entry (VP8, VP9, AV1 and H.264, cenc and cbcs, temporary sessions, software-secure robustness), so `requestMediaKeySystemAccess('com.widevine.alpha', …)` resolves with Chrome's configuration; `createMediaKeys()` then rejects with NotSupportedError ("CDM Factory creation failed."), since the browser finds no CDM to start. Apple's online store (`/shop/shld/v3/verify.js`) treats a Chrome user agent whose Widevine probe doesn't resolve as a bot and answers its checkout steps with HTTP 541, a "Page Not Found" (#956). `page_script.js` counts a protected system's refused `createMediaKeys` as a refusal, so a page that then can't play offers WebKit (FairPlay) as before. Keys refused without a click count too, in the top frame only (a third-party iframe can't summon the offer for its parent), when it has a non-empty viewport and shows a `<video>` (in the document or an open shadow root) with a non-empty box that CSS doesn't hide (`display: none`, `visibility: hidden` or `collapse`, `opacity: 0`), since a player that sets up its keys on load and gives up before playing anything (U-NEXT, #7208) would otherwise never get the offer; a capability check with no shown video, a zero-size background frame and a refused probe without a click stay quiet. One offer is pending per frame at a time, and a `playing` event (on a shadow-root video too), `pagehide` or an address change (`popstate`, `hashchange`, the Navigation API's `currententrychange`, or a later refusal on another address, which arms a fresh offer) before the 5 s grace period ends drops it. A Widevine CDM that is registered (none is today) is used as is | Ardia ships Google's Widevine CDM (that needs VMP signing) |
| `chromium-ardia-linux-layer.patch` | The Linux counterpart of `chromium-ardia-layer.patch`: `//chrome` links `//chrome/browser/ardia` and `//ardia/linux`, `ChromeBrowserMainParts` starts the Ardia Linux host (`ardia::StartLinuxHost`) and takes its startup parts before `PreProfileInit` (`ardia::AddLinuxParts`), and every process restricts the bundled uBlock Origin (`g_ardia_restricted_component_extension`) as `ACMainDelegate` does on the Mac | Never: it links Ardia's own Linux layer |
| `chromium-action-popup-hook.patch` | `chrome.action.openPopup()` asks the host first (`g_ardia_open_action_popup`, declared in `ac_hooks.h`), which shows the popup in its own panel: ArdiaCore's `ac_extension_view.mm` on the Mac, the shell on Linux (`ac_linux_extension_service.cc`); Windows sets nothing and keeps Chrome's. One patch for every platform, in place of the Mac's `apply.sh` edit and the Linux-only patch | Never: Ardia feature (extension popups in the host's panel) |
| `chromium-linux-settings-overrides.patch` | `chrome_settings_overrides` is available on Linux, so an extension's `search_provider` reaches `search.engines`; its homepage and startup pages aren't applied, since the shell has its own | Chromium makes `chrome_settings_overrides` available on Linux and Ardia's Linux shell takes an extension's homepage and startup pages as well; until both, the patch keeps search provider overrides and drops the other two |
| `chromium-linux-native-messaging-hosts.patch` | Lets the Linux Chromium host find Chromium user native messaging manifests when launched directly | When all Linux launches use GPUI manifest sync |
| `chromium-linux-extension-keybindings.patch` | Chromium's extension keybinding registry and action delegates register no accelerators on Linux: the shell dispatches extension commands | Never while the Linux shell dispatches extension commands itself |
| `chromium-linux-document-close.patch` | Closing a tab, a window or the app on Linux goes through the host's close hooks (`//ardia/linux:close_hooks`): the shell may defer or cancel a close (`CanCancelLinuxClose`, close tokens), and each beforeunload reply is matched to the request that asked for it, so a stale reply can't close a window | Never while the Linux shell owns closing |
| `chromium-linux-devtools-authority.patch` | DevTools windows on Linux take leases and tickets from the host (`ac_linux_devtools_authority`): each open, inspect, console and close runs as one tracked operation, so the shell and Chromium agree on which frontend a page's DevTools belong to | Never while the Linux shell hosts DevTools |
| `chromium-linux-auto-pip.patch` | Linux turns on `BrowserInitiatedAutomaticPictureInPicture`, `WebContentsDiscard` and `WebUICodeCache` (V8 keeps the shell's code cache), and automatic Picture in Picture asks the host whether a tab is shown (`g_ardia_linux_tab_shown`), since the shell decides that | Never while the Linux shell decides which tab shows; the feature switches go once Chromium turns them on by default |
| `chromium-linux-pip-placement.patch` | The video Picture in Picture window's widget params go to the Linux host (`PrepareArdiaPictureInPicture`) before it opens, so it opens where Ardia places it | Never: Ardia feature |
| `chromium-linux-page-status.patch` | A tab's hovered link, an unresponsive or responsive renderer and the end of a drag reach the Linux host first (`g_ardia_linux_target_url`, `_renderer_unresponsive`, `_renderer_responsive`, `_drag_ended`), so the shell shows the status bubble and the hang dialog | Never: Ardia feature |
| `chromium-linux-wheel-zoom.patch` | With `g_ardia_linux_wheel_zoom_off`, Ctrl+wheel doesn't zoom the page (`BrowserWebContentsDelegate::ContentsZoomChange`) | Never while Settings offers the wheel zoom switch |
| `chromium-linux-private-links.patch` | A user's open-in-private of a link (`kOffTheRecord`, browser-initiated, with a gesture) asks the Linux host (`g_ardia_linux_off_the_record_navigation`), which opens it in Ardia's private window | Never: Ardia feature |
| `chromium-linux-devtools-open-tab.patch` | A link DevTools opens tells the Linux host which tab it opened (`g_ardia_linux_devtools_opened_tab`), or, with no inspected tab, the host opens it (`g_ardia_linux_devtools_open_url`) | Never while the Linux shell owns tabs |
| `chromium-desktop-devtools-lifecycle.patch` | On Linux and Windows, `DevToolsWindow` notifies the shared tab observer when DevTools opens or closes and exposes `CloseWindow()` so F12 can close the inspected tab's docked or undocked tools | When Chromium exposes both per-tab DevTools lifecycle notifications and a way to close the specific DevTools window |
| `chromium-linux-background-windows.patch` | A Linux background instance (`ARDIA_BACKGROUND=1`, `--ardia-background`) never asks the platform for activation: `BrowserView::Show` maps a hidden window inactive (keeping a saved maximized state) and `Activate` skips the platform activation; on X11 an inactive map sets `_NET_WM_USER_TIME` to 0. Windows applies it too (`linux,win`), where the switch check is compiled out | Never: hidden test instances must not take focus |
| `chromium-linux-launch-config.patch` | The Linux launch environment (`ac_linux_launch_config.h`, `ARDIA_BACKGROUND` and the rest) is read in `BasicStartupComplete`, before Chrome shows its startup window; split from `-background-windows` so Windows can take that one without the Linux layer. `PostEarlyInitialization` also calls `ardiacore::ClaimArdiaEngine` before the process singleton in every launch mode: it takes `<user data dir>/ardia-profile.lock` for the life of the process when it is free (a `--headless` or `--ardia-shell=webui` launch goes on without it where the file system has no `flock`), a lock nothing unlinks, so a running Ardia keeps its profile after a hand-off released the singleton's links; a launch that finds that lock held while `SingletonLock` names no live owner waits (at most 3 s, never past the holder's tenth second) for the holder to link `SingletonLock` or let go, so a holder that publishes its singleton within that wait is never raced to it, and the lock checks after the singleton cover a slower one; its advisory profile guard then reads the profile's `SingletonLock` and, when it names a live Ardia here, not descended from this launch, that Chromium's raw-basename `IsChromeProcess` would misjudge (`ardia`, or a replaced `chrome (deleted)`), gives that Ardia's `SingletonSocket` up to 3 s to answer so the singleton reaches it as stock, and goes on, keeping that pid and the raw `SingletonLock` target, except that a launch without the profile lock (no `flock`) is refused there (`PROFILE_IN_USE`) when the socket stayed silent, so Chromium never takes that Ardia's singleton for it. When that owner is still a live misjudged Ardia right after the singleton (one from before both locks, which neither lock stops), the launch hands off where the engine lock or a legacy `ardia.lock` leads to a running Ardia and is otherwise refused (`PROFILE_IN_USE`) in every mode, and each release of a singleton taken from it while this launch holds the profile lock, or has none because the file system has no `flock`, first records that Ardia in `<user data dir>/ardia-profile-owner` (its `SingletonLock` target and start time, read by the guard only while the start time matches) and puts `SingletonLock` back only when that record can't be written, since Chromium's `KillProcessByLockPath` sends `SIGKILL` to whatever pid that link names; the guard's wait stops at the owner's tenth second of life. Right after the singleton a launch that took the singleton while the profile lock is held elsewhere is refused (`PROFILE_IN_USE`) unless it is an app launch beside the engine holding its own data folder, which hands off below, and a restart becomes the browser only once it holds both locks. Before the singleton, right after the profile lock, an app-library launch also takes `<data dir>/ardia-engine.lock` for the life of the process when it is free and the profile lock is its own (profile first, so two cold launches never split the locks) and otherwise leaves the launch to the singleton as stock; right after the singleton, `ardiacore::HandOffAfterSingleton` catches a launch that took it although another engine still holds that lock or an Ardia that predates the lock holds `ardia.lock`. When `SingletonLock` named no owner that is still starting (an Ardia restarting, or one Chromium killed for never answering), it keeps the singleton for a 3 s grace, becoming the browser if the locks come free or, only when it carries links, handing off early once that Ardia answers the first link over `ArdiaControl.sock` (an accepted connection alone proves nothing while an Ardia exits), then releases the singleton; a launch carrying a switch Chromium must honour is refused there, after the restart grace and before any wait on the control socket (so a relaunch carrying `--incognito` or `--profile-directory` still comes back when the old Ardia lets go within the grace), and any other launch hands its links to that Ardia's control socket, then exits (`NORMAL_EXIT_PROCESS_NOTIFIED`, or `PROFILE_IN_USE` with one printable `Ardia hand-off:` line on stderr) without opening the profile | Never: hidden test instances must not take focus |
| `chromium-linux-companion-browsers.patch` | A Linux window can show tabs of several profiles: the host keeps one hidden companion Browser per other profile, whose widget is never shown (`Show`, `Activate` and the rest go to the host or are dropped), whose tab-modal dialogs and permission prompts the visible window hosts, and which raises no close warning of its own | Never while one Linux window shows tabs of several profiles |
| `chromium-linux-page-agent.patch` | Linux and Windows create a page agent per render frame (`//ardia/linux:page_agent` or `//ardia/win:page_agent`). It runs at document start in `ISOLATED_WORLD_ID_ARDIA_PAGE` with a browser-side interface bound per frame through `g_ardia_linux_page_host_binder` | Never while Ardia installs page scripts at document start |
| `chromium-linux-page-prompts.patch` | Autofill bubbles and the password bubble of pages the shell shows go to the Linux host (`g_ardia_linux_autofill_bubble_handler`, `g_ardia_linux_password_bubble_hidden`); the shared prompt hooks are `chromium-page-prompt-hooks.patch`'s | Never: Ardia feature |
| `chromium-linux-navigation-hold-hook.patch` | Linux and Windows add navigation throttles (`g_ardia_linux_navigation_throttles`), installed once through `ardia::desktop::AddDesktopNavigationThrottleSource`: the GPUI hosts' `profile.op` `holdNavigationsUntilRulesetsOf` holds a profile's page navigations until `releaseNavigationHold`/`releaseNavigationHoldReady` or 10 s, as on macOS, and the legacy Linux shell holds for at most 2 s; internal schemes aren't held | Never: Ardia feature |
| `chromium-linux-autoplay-policy.patch` | The Linux host may block autoplay per tab (`g_ardia_linux_autoplay_blocked`): a page that would autoplay needs a user activation | Never: Ardia feature (per-site autoplay blocking) |
| `chromium-linux-web-store-uninstall.patch` | An uninstall the Web Store asks for (`chrome.management.uninstall`) gets its dialog from the Linux host (`g_ardia_linux_store_uninstall`) | Never: Ardia feature |
| `chromium-linux-media-player-pip.patch` | content's `MediaWebContentsObserver` lists a tab's Picture in Picture candidates and opens Picture in Picture for one player (`ArdiaLinuxPictureInPictureCandidates`, `ArdiaLinuxRequestPictureInPicture`), for the shell's Picture in Picture control | Never while the Linux shell has its own Picture in Picture control |
| `chromium-linux-shell-above-input.patch` | The shell's WebView sits above the page views and passes input through where a page shows and no overlay covers it: `BrowserView::ShouldDescendIntoChildForEventHandling` asks the Linux host first, for aura's event targeting and drag and drop | Never while the Linux shell draws above the pages |
| `chromium-linux-branding.patch` | Ardia's Linux names: `ardia.desktop` (`ARDIA_DESKTOP` overrides it), `~/.config/ardia` (`ARDIA_CONFIG_HOME`), and PulseAudio's application name | Never: Ardia's Linux names |
| `chromium-linux-wayland-cursor-fallback.patch` | Wayland's cursor position fallback answers a point just outside the union of every window's bounds, not outside the largest window alone, so it can't land inside another Ardia window | Chromium's `WaylandScreen` fallback accounts for every window |
| `chromium-linux-pip-in-window.patch` | The Linux host may make every video Picture in Picture window itself (`g_ardia_linux_video_overlay`: the in-window player), veto or keep automatic Picture in Picture (`g_ardia_linux_auto_pip_allowed`, `g_ardia_linux_keeps_picture_in_picture`) | Never: Ardia feature (the in-window player) |
| `chromium-linux-glass-compositing.patch` | `content::ArdiaLinuxGpuCompositingDisabled` answers whether GPU compositing is off, so the host turns live glass off under software compositing | content exposes that state to `//chrome`, or the Linux shell drops glass |
| `chromium-linux-open-urls.patch` | URLs on a launch's or a second launch's command line go to the shell (`ardia::TakeLinuxLaunchUrls`) instead of Chrome's startup tabs | Never: Ardia feature |
| `chromium-linux-thin-scroll-bars.patch` | `ui::NativeTheme::SetArdiaLinuxThinScrollBars`: the `pageScrollBars` setting's thin scroll bars apply to the native theme | Never while Ardia offers thin scroll bars |
| `chromium-linux-unhandled-key.patch` | A tab hands a key its page left unhandled to the Linux host before the window gets it, so an unhandled Escape closes Peek and Little Ardia windows as on the Mac | Never: Ardia feature |
| `chromium-linux-window-minimum-size.patch` | The Linux host may set a browser window's minimum size, so a Little Ardia window keeps the Mac's 420 by 300 | Never: Ardia feature |
| `chromium-linux-frameless-utility-windows.patch` | Windows the host names through `g_ardia_linux_frameless_app` (Settings, Import) get Chromium's custom frame with no title bar, no window icon and no extra top border, instead of the window manager's title bar beside Ardia's own controls | Never while the Linux host draws its own window controls |
| `chromium-linux-window-state.patch` | The desktop's window-button layout and each window's tiled edges reach the Linux host: GTK keeps the raw `gtk-decoration-layout` (Qt forwards to its GTK fallback), and Wayland reports each change of tiled edges against the last it reported | Never while the Linux shell draws its own window buttons |
| `chromium-linux-borderless-frame.patch` | Where the compositor decorates a window itself (its xdg-decoration answer is server-side, or there is no answer on a tiling desktop), windows the host names through `g_ardia_linux_borderless_frame` get no frame, insets, shadow or corner radius, only a thin resize band when floating, so Chromium's frame doesn't draw inside the compositor's. Each `XdgToplevel` keeps its compositor's last decoration mode and `g_ardia_linux_compositor_decoration_changed` tells the host when it changes; X11 refreshes `_GTK_FRAME_EXTENTS` when the frame is laid out again; and `WindowSizerLinux` tells the host which browsers got Chromium's default size | All of: Chromium itself drops its frame for a window the compositor decorates (by its xdg-decoration answer, and on tiling desktops), tells the embedder when that answer changes, and keeps X11's frame extents current; and the host still learns which browsers got Chromium's default size (`ArdiaLinuxTakeDefaultSizedBrowser`, which lets a borderless window keep the visible default size without changing saved or copied bounds), from an upstream equivalent or a change to the host |
| `chromium-linux-geolocation.patch` | Sites get their location from the Linux host's provider (`OverrideSystemLocationProvider` → `g_ardia_linux_location_provider`: GeoClue, desktop id `ardia`) | Chromium ships a GeoClue location provider on Linux |
| `chromium-linux-ime-password-copies.patch` | Text an input method types into a password field leaves no plain copy in Chromium's Linux IME layer: `ui::WipeText`/`ui::WipeComposition` (`ui/base/ime/wipe_text.h`) zero InputMethodAuraLinux's composition and pending commit, the GTK and Wayland contexts' conversions and text-input-v3's event strings before their memory is freed or reused, `ui::UTF8ToUTF16WithoutReallocation` converts them without growing or shrinking a buffer that holds the text, and on Wayland `SurroundingTextTracker` sees a `TEXT_INPUT_TYPE_PASSWORD` client's text only as a same-length mask | Chromium's Linux IME layer wipes or never keeps a password client's text itself |
| `chromium-linux-floating-windows.patch` | Little Ardia, Settings and Import get their own window class (`g_ardia_linux_window_class`: `ardia-little`, `ardia-settings`, `ardia-import`) and map with their size pinned (`g_ardia_linux_pins_window_size`: the browser widget's minimum and maximum size are the window's own), so tiling compositors float them | Never: Ardia feature |
| `chromium-linux-hosted-browser-windows.patch` | When the GPUI app library hosts Linux normal browser windows (`g_ardia_linux_hosts_normal_windows`, `g_ardia_linux_frame_view`), each hosted page browser suppresses Chromium's tab strip, toolbar, bookmark bar, frame shadow, rounded contents frame and native window frame so only the page fills the embedded X11 child window | Never while the GPUI app hosts Chromium page windows on Linux |
| `chromium-linux-wayland-hosted-pages.patch` | On Wayland the GPUI app and Ozone share one `wl_display`: libwayland-client ships as a shared `libwayland-client.so.0` with exported symbols, Chromium tags its own surfaces and outputs and ignores foreign ones, reads the socket on its `wayland-fd` thread and shares the display only then (`--ardia-shared-wayland-display`), and tells the app after each dispatch and UI-thread roundtrip. `ardia-hosted-page` windows become `WaylandHostedWindow`s whose surface the app places as a subsurface, cropped to the app's clip with input shifted back; popups open under the host `xdg_surface` and fail cleanly without one, dialogs take the host `xdg_toplevel` as parent, and keys and IME are routed from the host surface, each key held until the app has seen it so a key the app claims never reaches the page | Never while the GPUI app hosts Chromium page windows on Wayland |
| `chromium-linux-wayland-tab-drag.patch` | Uses the shared seat data device for native tab drags across GPUI windows and hosted pages | Remove when Ozone exposes internal drags with foreign origin and destination surfaces |
| `chromium-linux-accessibility-check-never-blocks.patch` | At startup Chromium asks `org.a11y.Bus` whether a screen reader is on without blocking the UI thread, so an accessibility service that doesn't answer no longer freezes the app for 25 seconds (#13359). There is no time limit: accessibility turns on when the answer arrives, however late | When Chromium's `AtkUtilAuraLinux` asks without `g_dbus_connection_call_sync` |
| `chromium-lazy-subframe-input-hook.patch` | Linux and Windows (`linux,win`). Exposes `blink::SetArdiaSubframeInputHook` and calls it in `EventDispatcher::DispatchEventPreProcess` before trusted `mousedown`, `click`, `keydown`, or `play` events dispatch in non-outermost frames, so Linux (`LinuxPageAgent`) and Windows (`WinPageAgent`) defer creating isolated page worlds in subframes until the first trusted input, autoplay-blocked navigation, or immediate browser command (#11419) | When Blink provides a native hook to lazily initialize an isolated world on first trusted subframe interaction |
| `chromium-link-to-copy.patch` | Linux and Windows (`linux,win`). The page menu's Copy Link Address asks the host (`g_ardia_link_to_copy`) for the address to copy, so the app strips trackers from it as `ACContextMenu` does on the Mac (#8486) | Never: Ardia feature |
| `chromium-selector-token-collector-fast-path.patch` | Fast-paths Helium's `HeliumSelectorTokenCollector` DOM mutation hooks on all desktop platforms (#11415): caches the last active `(Document, HeliumSelectorTokenCollector)` pair in Oilpan-safe weak handles across bursts on the same document, short-circuits empty `id`/`class` attribute mutations (preserving SVG/SMIL attribute lookup), and skips repeated `id` and single-token `class` values before UTF-8 conversion and hashing | Helium ships the same `HeliumSelectorTokenCollector` fast paths upstream |
| `chromium-html-fastpath-character-references.patch` | Blink’s fast HTML fragment parser stops a character reference in a quoted attribute at the closing quote, so `&copy=gift` in a link stays as written whatever text follows it (#13706). Ambiguous named references in attributes and empty hexadecimal references fall back to the HTML tokenizer. Tests compare attribute and text results in both string widths. | Chromium’s fast path matches the HTML tokenizer for these cases |
| `chromium-viz-compositor-hang-watchdog.patch` | On the Mac, Linux and Windows, the GPU process crashes when its `VizCompositorThread` stops running tasks while the GPU main thread keeps going, so Chromium starts a new GPU process and pages draw again instead of staying black until quit (#11744). `CompositorHangWatchdog` runs on `GpuWatchdog`'s thread and checks every half of `kGpuWatchdogTimeout`. It crashes only when a no-op posted to the compositor thread has waited at least a full timeout and one posted to the GPU main thread ran in the last interval. Checks stop counting during suspend, for a minute after resume, and when a check ran late. It starts only where `GpuWatchdog` runs, renames its thread `VizCompositorWatchdog` before crashing so crash telemetry can send the stalled thread's frames, and is covered by `engine/patches/build/tests/test_viz_compositor_hang_watchdog.py`. | When Chromium restarts the GPU process on a hung viz compositor thread itself |
| `chromium-regexp-interpreter-fallback.patch` | On the Mac, Linux and Windows, a regular expression falls back to V8's interpreter when the process has no room left for compiled code, instead of crashing the page (#13719). That area (256 MB on arm64, 512 MB on x64) is shared by a page and all its workers, and an expression's code stays there while the page keeps the expression. The arm64 and x64 regexp assemblers called `CodeBuilder::Build()`, which ends the process when the area is full; they now call `TryBuild()`, as V8's other compilers do. An expression that gets no code is compiled to bytecode and stays in the interpreter, with the same results. Until the isolate's next mark-compact, new expressions go straight to the interpreter, so a full area doesn't cost full garbage collections per expression. Nothing changes while there is room | V8's regexp assemblers no longer call the must-succeed `CodeBuilder::Build()` in `GetCode()` |

Removed, all in git history:

- 2026-12-07, one set of hooks for every platform: `chromium-linux-action-popup-hook.patch` became
  `chromium-action-popup-hook.patch` for every platform, and the permission prompt, File System Access restore,
  external protocol and tab-shown hooks moved out of `chromium-linux-page-prompts.patch` into
  `chromium-page-prompt-hooks.patch`, replacing the Mac's `apply.sh` edits of the same five files and
  `chromium-win-external-protocol-dialog.patch` (`g_ardia_win_external_protocol_dialog`; the shared hook now carries
  the user gesture). `chromium-embedder-discard-veto.patch` replaced `chromium-win-discard-asks-the-host.patch`, and
  `chromium-pip-overlay-window.patch`'s own `#if BUILDFLAG(IS_WIN)` replaced `chromium-win-ardia-layer-calls-mac-only.patch`
  (Windows links the stub `RegisterManagementPolicyProviders` in `scripts/windows/engine/src`, so that call needed no
  guard). The PiP window's native controls presenter (`presentArdiaPictureInPictureControls:`) went too: no app set one
  after the liquid glass PiP controls were removed (2026-10-29).
- 2026-11-09, the engine-side speed work:
  `chromium-begin-frame-warm-up.patch` (the `beginFrameBridge` experiment, never turned on),
  `chromium-main-frame-throttle-after-show.patch` and `chromium-main-frame-full-rate-on-input.patch` (with the
  `ThrottleMainFrameTo60Hz` and `UrgentMainFrameForInput` features they repaired, which the app no longer turns on),
  `chromium-battery-saver-full-rate-on-input.patch` (Battery Saver's 30 Hz cap now holds during input, as in Chrome),
  and the unfreeze-interval half of `chromium-thaw-live-connections.patch` (`ardia_unconnected_unfreeze_interval`);
  its live-connection half stays as `chromium-freeze-spares-live-connections.patch`.
- With the move to Helium: `chromium-safe-browsing-off-file-types.patch` and `chromium-background-features-off.patch`
  (Helium's `fix-building-without-safebrowsing`, `disable-history-clusters`, `disable-ad-topics-and-etc`,
  `disable-live-caption-completely` and `disable-outdated-build-detector` leave the same bytes), and
  `chromium-emudhra-distrust.patch` (the owner's call: on Helium, Google's CRLSet and Chrome Root Store updates through
  `chromium-component-updater-security-only.patch` cover eMudhra, as in Chrome).
- 2026-10-15: `chromium-ui-update-before-insert.patch` and `chromium-tab-strip-notify-before-insert.patch` (CEF's guards
  for an embedder that made the Browser a tab's delegate before inserting it; ArdiaCore never does, and an instrumented
  build never hit either guard across popups, `target=_blank`, ⌘-click, `window.open`, session restore, splits and tabs
  moved between windows), `chromium-icloud-keychain-window.patch` (the tab's window is ArdiaCore's `views::Widget`, so
  Chrome's own branch hands iCloud Keychain that window) and `chromium-pip-close-keeps-playing.patch` (now
  `ArdiaVideoOverlayWindow`'s close button and `OnNativeWidgetDestroyed`).
- 2026-10-09, with CEF: `chromium-webview-native-hosted.patch`, `chromium-browser-view-hosted-fullscreen.patch` and
  `chromium-autofill-card-touchbar.patch`, which served CEF's hosted tabs and views-hosted windows. ArdiaCore has neither.
- 2026-10-08: our 18 `cef-*.patch` to CEF's own tree (the CEF runtime's API the app used before ArdiaCore, `CEF_AC_*`).
- After 0.2.19: `chromium-zz-extensions-page-uninstall.patch` (chrome://extensions uninstalled without Chrome's
  dialog), with the hidden chrome:// pages it served.
- 0.2.0: `chromium-context-menu-hosted.patch`, with the hidden "ghost" Browser windows.

## Using it

The GPUI app's build (`scripts/build-gpui-macos.sh`) downloads the prebuilt engine matching its macOS engine key
(`--framework <path>` or `--local-engine` bundles another framework instead; `engine/engine-key.sh --platform
macos`: one hash of every file the framework is built from, which is `engine/` but for the lines of
`engine/patches/series` only for other platforms (`linux`, `win`, `linux,win`; read with `series.py`'s parser), their
patches and layers, and the translation units a `BUILD.gn` lists only under conditions the Mac never takes (`is_linux`,
`is_win`, `is_linux || is_win`, `!is_mac`), and the tests and dev-only files `engine/engine-key.test-paths` lists,
plus `apps/browser/assets/offline-game` with its pipeline; a Linux-only change keeps the key, and Linux has its own,
as Windows does (`--platform win`, the inputs `scripts/windows/engine/key-inputs.json` declares;
`spec/engine/build-windows.md`), which adds nothing to the other two; `packages/ardiacore/scripts/fetch-engine.sh`,
published with each release whose engine changed; `.agents/guides/releasing-reference.md`). After an engine change,
Engine CI's Mac leg rebuilds incrementally with `scripts/agent/engine-build` (it brings the tree to the checkout's series
with `sync_tree.py` first, so a patch change needs no separate step 4). Never call `autoninja` directly in a tree: the
script caps siso's parallel jobs by RAM, and siso's defaults ran ~150 mojom generators at once and ran a 32 GB Mac out
of memory (two kernel watchdog panics, 2026-11-11). Don't run `gn` in the tree either: `engine-build` runs it under the same Python worker cap, and gn sizes lld's `--read-workers` from the CPU count it sees, so a gn run outside the script changes every link command, relinks every build tool and rebuilds what they generate (69,881 steps for an 89-step change, 2026-11-28). `engine-build --dry-run` prints the planned step count; siso's dry run leaves out steps whose command line changed.

## Our hooks in Chrome's code

Where our patches and `engine/ardiacore/apply.sh` let ArdiaCore decide something in Chrome's code, the hook is a
`g_ardia_*` function pointer (or flag) defined in the Chrome file that calls it; unset, Chrome behaves as stock. Each is
declared once, in `//ardia/core`'s `ac_hooks.h` (hooks in `chrome/`) or `ac_content_hooks.h` (in `content/`,
`components/`, `extensions/`, which can't see `chrome/`'s headers), and both the Chrome file (`// nogncheck`) and our
layers include that header (ArdiaCore and `chrome/browser/ardia` through the header-only `//ardia/core:hooks` target), so
a signature that drifts on either side is a compile error, not a crash at the first call. A hook patch every platform
takes may instead declare its hook in the Chrome file itself, beside its definition, so no platform needs an Ardia
header to build it (`chromium-page-prompt-hooks.patch`); each layer that sets it declares it with the same signature.
(Some changes are direct instead: `ChromeMain` making ArdiaCore's main delegate, the PiP window factory, the `CHECK`s made tolerant of a Browser without a `BrowserView`.) ArdiaCore sets the patches' hooks as
the browser process starts (`ACMainDelegate::PreSandboxStartup`), in `ardiacore::InstallChromeHooks` (`ac_seams.mm`: the
browser window factory (H1), reserved and global accelerators, history eligibility, DNR rule matches, the extension
installed bubble, action popups, the password bubble, the extension install prompt, device choosers, media access
requests (`g_ardia_media_access_request` in `MediaCaptureDevicesDispatcher`: a page's screen capture without a click is
refused for every delegate, Document Picture-in-Picture's included), the Cast dialog,
extension side panels, hidden windows, windows without tabs, docked DevTools' changes, the WebContentsDelegate (H2), and
`g_ardia_viewless_browsers`, which apply.sh's toast and reading mode hooks read). Hooks that need a started browser are
installed in one list, `ardiacore::OnEngineStarted` (`ardiacore_engine.mm`: permission prompts, external apps, host
visibility…). `ACMainDelegate` sets the process-wide switches (idle timers, storage, Bluetooth) in
`BasicStartupComplete`, and a few hooks are still set by the object that serves them when it is first made
(`ac_navigation_hold.mm`, `ac_tab_bridge.mm`'s opacity flag, the extension sync installer, the scripts policy, the CLI
control server). A new hook goes into the patch series (`engine/patches/`), not into `apply.sh`, and is installed in
`InstallChromeHooks` unless it needs a started browser.

`apply.sh` also adds H1, H2, H5 and H6 (H3 is `chromium-page-prompt-hooks.patch`'s, and H4 needs no hook), which stand where CEF's patches had seams ArdiaCore used. "Is this Browser ours" is
`WindowHost::ForBrowser`: ArdiaCore's record (`ac_browser_window.h`), made when a Browser gets one of ArdiaCore's
`ACBrowserWindow`s and dropped when its `ACWebContentsDelegate` goes in `~Browser`, after the window.

| Hook | Where | What | Replaces |
|---|---|---|---|
| H1 | `browser.cc` | With `g_ardia_browser_window_factory` set, a Browser may take the host's own `BrowserWindow` (`params.window`) without `CHECK_IS_TEST` | CEF's removed `CHECK` |
| H2 | `browser_window_features.cc` `InitPostWindowConstruction` | `g_ardia_create_web_contents_delegate` makes ArdiaCore's `BrowserWebContentsDelegate` for its Browsers | `cef::BrowserDelegate::CreateWebContentsDelegate` |
| H3 | `permission_prompt_factory.cc` (`chromium-page-prompt-hooks.patch`) | `g_ardia_create_permission_prompt` | `SetCreatePermissionPromptFunction` |
| H4 | none: `ACContextMenu` (`ac_context_menu.mm`) overrides `RenderViewContextMenuMacCocoa::Show()` | in background mode the menu goes to the host, not the screen | `RegisterMenuShowHandlerCallback` |
| H5 | `chrome_main_delegate.cc` | `g_ardia_resource_bundle_delegate`, passed where Chrome inits the shared ResourceBundle | CEF's `GetResourceBundleDelegate()` |
| H6 | `chrome_main_delegate.cc`, `chrome_browser_main.cc`, `chrome_browser_main_mac.mm`, `chrome_content_browser_client.cc`, `chrome_browser_policy_connector.cc` | `g_ardia_embedder` (set by `ACMainDelegate` in every process) skips at run time what `chrome_runtime.patch` compiled out under `ENABLE_CEF`: `InitializeUserDataDir` and startup metrics, `RecordCoreSystemProfile`, crash keys, the crash reporter and crashpad; `StartupBrowserCreator::Start` and the `RunLoop` (not a no-op under `--no-startup-window`: it sets up profiles and Chrome's own main `RunLoop`); `AppController` and `BuildMainMenu`, `didEndMainMessageLoop`; the `HandleWebUI` handler pair (it rewrites `chrome://` URLs and claims them as WebUI, so it isn't a no-op either). First run and `--make-default-browser` need no hook: `ACMainDelegate::BasicStartupComplete` gives the browser process `--no-first-run` (so `IsChromeFirstRun()` is false), `--no-default-browser-check` and `--no-startup-window`, and drops `--make-default-browser`. And no platform policy provider (`CreatePlatformProvider`), as CEF made none without a policy id: the macOS one's first load ran on the main thread before `BrowserMain`, waiting for `/usr/bin/profiles`, 10–20 ms of every launch | `chrome_runtime.patch`'s `#if !BUILDFLAG(ENABLE_CEF)` blocks; `chrome_browser_policy.patch`'s `CreatePlatformProvider` |

apply.sh also has two hooks for idle wakeups:
- `cpu_health_tracker.cc`: with `g_ardia_skip_cpu_health_sampling`, `CpuHealthTracker` gets no `CpuProbe`, so there's
  no 15 s CPU sampling. That sampling only feeds Chrome's performance-intervention toolbar button.
- `disk_space_memory_pressure_evaluator_mac.cc`: with `g_ardia_disk_space_check_seconds`, free disk is checked at that
  period while more than 5 GiB are free. At or below 5 GiB, or if the check fails, Chrome checks every 5 s.

`ACMainDelegate::BasicStartupComplete` sets the first two (60 s) and turns on
`PartitionAllocAdaptiveMemoryReclaimInterval`. HangWatcher stays on.

In the browser process, `BasicStartupComplete` disables `TabHoverCardImages` to avoid generating thumbnails
for unused hover cards. It enables `DeferSpellcheckInitialization` to start the Cocoa spellchecker after startup
and `OnlyUseWindowResizeHelperOnResize` to keep the full pre-commit wait limited to live resize.
Explicit feature switches take precedence.

`LazyKeyedServiceInstantiation` defers services such as autofill until first use. The default and a bare enable
keep all three extension parameters off so extension services still start with the profile. An explicit disable,
field trial or parameter list takes precedence.

Extension renderers use V8's idle memory reducer even if the launch flags disable it or select the limit-based
reducer. They default to `--memory-reducer-gc-count=2 --no-memory-reducer-for-small-heaps --optimize-for-size`
and keep explicit overrides of those three flags. Other renderers keep their launch flags.

`settings_storage_quota_enforcer.cc`: with `g_ardia_lazy_storage_usage` (set by `ACMainDelegate`), a write that ignores
the quota (an extension with `unlimitedStorage`, or sync) and any `remove` or `clear` go straight to the store while
usage hasn't been counted yet, instead of first reading and re-serializing every stored value to count it. The count is
still made, from the store as it is then, when something needs it (`getBytesInUse`, a quota-checked write). When
such an op finds a corrupt value and deletes it (`VALUE_RESTORE_DELETE_SUCCESS`), it runs once more, as the scan's
deletion used to let it succeed. uBlock
Origin keeps ~30 MB in `chrome.storage.local`, and its first write of a session (its request counts, ~4 minutes after
launch) cost ~180 ms on a performance core.

Two hooks take uBlock Origin's content scripts off a restored page's request (set by `ACMainDelegate`):
- `extension_user_script_loader.cc`: with `g_ardia_script_loader_ready_at_once`, a loader made once the extension system
  is ready starts loading at once instead of posting a task first (Chromium's own TODO, crbug.com/415850597). At launch
  that posted task waited behind the early window.
- `user_script_listener.cc`: with `g_ardia_scripts_wait_at_response`, a navigation whose URL a content script wants waits
  for the scripts at `WillProcessResponse` instead of `WillStartRequest`, so its request overlaps the wait and the
  scripts still reach the renderer before the document commits.

`bluetooth_adapter_mac.{h,mm}` and `bluetooth_low_energy_adapter_apple.{h,mm}`: with `g_ardia_bluetooth_poll_on_demand`
(set by `ACMainDelegate`), the Mac Bluetooth adapter polls IOBluetooth every 500 ms only while a discovery session runs.
Otherwise it polls once when something uses the adapter (any call that initializes it: `IsPowered`, `GetDevices`, a
scan…), when CoreBluetooth reports a power or permission change, and when a device connects, never sooner than
500 ms after the last poll. Chrome polls for as long as anything holds the adapter, and a page with a pending WebAuthn
request (Google's sign-in page asks for passkeys as soon as it loads) holds it through `BleAdapterManager` once the
app has the Bluetooth permission: each poll asks `bluetoothd` for the paired devices over XPC, ~2 % of a core (on a
background worker in 155; Chromium 156 polls on the UI thread again), for as long as the tab is open.

`v2_discovery.{h,cc}` and `authenticator_request_dialog_model.cc`: with `g_ardia_hybrid_scan_on_demand` (set by
`ACMainDelegate`), the hybrid (caBLE v2) discovery listens for a phone's BLE advert only while some request's sheet shows
the QR code or a phone connecting (`kCableV2QRCode`, `kCableV2Connecting`, `kCableV2Connected`), or while it has contacted
a linked phone, instead of from the moment a request starts. Chrome starts it with every request once the app has the
Bluetooth permission, a conditional (passkey autofill) one included, so a sign-in page left open scanned for as long as it
was open, and the scan kept the adapter's 500 ms poll running. The scan stops again when no sheet shows those steps; the
request itself and its other transports are untouched.

## The offline page

Wherever Chrome would start the dino (`LocalizedError::IsOfflineError`: `ERR_INTERNET_DISCONNECTED`, or a DNS
probe that ends in `DNS_PROBE_FINISHED_NO_INTERNET`; main frames only; not with `--disable-dinosaur-easter-egg`),
`NetErrorHelper` serves `IDR_ARDIA_GAME_HTML` instead of `neterror.html`: the game from
`apps/browser/assets/offline-game`, one self-contained document (3.8 MB, brotli in `resources.pak`: CSS, scripts and
manifest inline, every WebP a `data:` URL, a CSP that allows exactly those inline blocks by hash). Its
`<script type="application/json" id="game-error">` block gets `{code, url}` of the failed load, which the game reads as
`window.GAME_ERROR`. Every other error keeps Chrome's page. A DNS probe that turns the page offline after it loaded
swaps the game's document in (`document.write`), where Chrome's page would start the dino. The page runs as Chrome's
error page, so Retry is `errorPageController.reloadButtonClick()` and the best score is Chrome's easter-egg high
score (`trackEasterEgg` / `updateEasterEggHighScore`).

The page paints itself in the tab's profile colour: the app sets `-[ArdiaCoreTab pageColor]` (WebView `pageColor`),
ArdiaCore sends it to each main frame as it is created (`ACPage.SetPageColor`, before the frame's first commit) and
again on change, and the renderer sets `window.ardiaPageColor` (and fires `ardiapagecolor`) in error pages only,
before their own scripts; web pages never see it. game.js recolours the backgrounds on a canvas as the New Tab mark is
recoloured, from `offline-game-pipeline/tint_maps.py`'s maps (`assets/bg-map`, 35 KB) and per-scene statistics.

`chrome://game` (the app's `ardia://game`) is an alias of `chrome://dino`: a simulated `ERR_INTERNET_DISCONNECTED`
whose page plays the game on its own, without the offline header. Tabs, popups and side panels share the renderer, so
all of them show it.

The resource file is generated, not patched in: `game-resource.sh` runs
`apps/browser/assets/offline-game-pipeline/inline.py` (Python standard library only) into
`components/neterror/resources/game/game.html` of the Chromium tree. `apply-chromium-patches.sh` and step 5 run it,
and `scripts/agent/engine-build` runs `inline.py` itself (it rewrites the file only when it changed), so every build ships the game folder as it is; `AC_REPO` (in `env.sh`, default the checkout `env.sh` is in, or
`~/Documents/ardia` for the step scripts' copy in `~/chromium-build/scripts`) says where the checkout is. The sprites stay at the art pipeline's 400 px: at the default zoom the front rows already draw them at
about 1:1 on a 2x screen, so 256 px sprites (about 1 MB) would be visibly soft.

## Nothing writes into the app bundle

The signature seals every file in `Ardia.app`, so the app must never write there: one added file and
`codesign --verify --deep --strict` fails ("a sealed resource is missing or invalid"), and an app on a read-only
volume or run translocated can't be written at all. A background run of a signed build, with pages, PDFs, the offline
page, chrome://settings, chrome://extensions, chrome://components and uBlock's own pages, then a diff of the bundle,
found one writer (2026-09-25):

- **declarativeNetRequest indexes next to the extension.** An extension's static rulesets are indexed into
  `<extension>/_metadata/generated_indexed_rulesets/_ruleset<N>`, a path Chrome derives from the extension's folder
  (`FileBackedRulesetSource::CreateStatic`). The ruleset checksums live in the profile's prefs, so a profile with none
  (every new profile; component extensions are never "installed") indexes again, and so does any profile whose
  indexes go stale (a new indexed format in a Chrome update). Shipping prebuilt indexes wouldn't stop the writes.
  So `ArdiaContentBlocker.mm` loaded uBlock Origin Lite from a writable copy in the data directory
  (`<data dir>/Built-in Extensions`). Ardia 0.1.0 loaded uBOL straight from the bundle: its first launch wrote the six
  indexes into the bundle, and from a read-only bundle nothing was blocked at all. Its successor, full uBlock Origin
  (MV2), has no DNR rulesets, and Chrome writes nothing into its folder, so it loads straight from the signed bundle
  (`Contents/Resources/Extensions/ublock`); a copy in the data dir was code any same-user process could edit. The
  first launch of a build that loads it from the bundle deletes the old `Built-in Extensions` folder.

Everything else Chrome writes (component updater, caches, extension installs) goes to the user data dir, and
`MacAppCodeSignClone` is disabled (`ArdiaHost+Launch.mm`). `scripts/release.sh` launches the exported app once and verifies
the signature again, so a new writer fails the release.

## ArdiaCore's layer: `//ardia/core`

ArdiaCore is our own layer over Chrome. `engine/ardiacore/apply.sh` copies `engine/ardiacore/src` to
`//ardia/core` and adds its hooks: in files only Chrome's framework compiles (`chrome/BUILD.gn`'s macOS
`chrome_dll`, `chrome/app/chrome_main.cc`), H1–H6 ([above](#our-hooks-in-chromes-code)), and a few `CHECK`s made
tolerant of a Browser without a `BrowserView` (`read_anything_side_panel_controller.cc`, `sad_tab_controller.cc`…).
Run `apply.sh` again after anything that resets these files (steps 1–4). Each hook is one `hook "$src/<file>"` block that
names its own markers, lines only that edit writes: `apply.sh` skips a block whose markers are all in the file, refuses one
that is partly there, and `apply.sh --check` runs every block and names each hook whose markers or header include are
missing. `series.py check` doesn't replace it: it runs `apply.sh` itself, so a hook skipped in the tree is skipped in its
copy too. Changing or removing a hook means restoring its file from the series (`series.py check --keep <dir>` writes
the expected files) before `apply.sh` runs again.

On macOS, a regular ArdiaCore window can keep its selected profile and native widget after Chromium closes its
last tab strip. Opening, moving, restoring or duplicating a tab creates the Browser for that profile when needed.
Explicit window close and engine shutdown handle windows with no Browser attached.

Mac private windows retain empty Browsers because Chromium destroys a primary OTR profile after its last Browser
closes. ArdiaCore posts explicit private profile release outside Browser destruction and cancels a pending release
if the app reacquires that profile. Windows also defers its private-session teardown outside the Browser close
callback. Linux and Windows retain empty Browsers that own a hosted window. Extension
popup, badge and tab-strip colour lookups still need to handle those empty strips and regular Browsers closing
asynchronously after their last tab leaves.

The engine reads no environment variable. The app turns its launch variables into switches (`crates/ardia-engine`'s
`launch.rs`: `--ardia-background`, `--ardia-data-dir`, `--ardia-downloads-dir`, `--ardia-switches`, and
`--ardia-test`/`--ardia-trace` in a test instance), and `//ardia/core:launch_switches` (`ac_launch_switches.{h,cc}`,
also used by `chrome/browser/ardia`) reads them: `BackgroundInstance()`, `InstanceValue()`, `SwitchOn()`,
`Traced()` and `TestValue()`/`TestFlag()`. Test and trace values count only past one gate, `TestInstance()`: the browser
process of a build not signed for distribution, on `--use-mock-keychain`, whose `--user-data-dir` is
`--ardia-data-dir`/Chromium. It is decided once, at startup, for test and hidden instances only (a normal launch never
checks its signature), and logs once when it ignores `--ardia-test` or `--ardia-trace`.

## Our own code in the tree: `chrome/browser/ardia`

New engine code is plain Chromium code in new files. It lives in
`//chrome/browser/ardia`, calls Chrome's services directly (`PasswordStoreInterface`, `PersonalDataManager`,
`ExtensionRegistrar`, `HostZoomMap`, `TemplateURLService`, `HistoryService`…) and is exported as plain C from Chrome's
framework.

- **Where it lives.** `engine/chromium/src` mirrors `chromium/src`; `engine/chromium/apply.sh` copies it in
  (`--check` reports drift). This is ArdiaCore's convention too (`engine/ardiacore/src` → `//ardia/core`). Edit the
  repo copy only; `apply.sh` replaces the tree's.
- **Chromium's files we replace.** A file under `engine/chromium/src` outside `chrome/browser/ardia` replaces
  Chromium's at the same path (`apply.sh --paths` lists them; `series.py` counts each as the layer's). Only Chromium's
  logo, by Ardia's (exported by hand from the icon's source, `assets/brand/ardia/README.md`): binary files a patch can't carry. Linux builds read
  their window icons from `chromium/linux/` and `default_100_percent/chromium/linux/` instead, so
  `engine/ardiacore-linux/apply.sh` copies the same logos over Helium's there on every series apply. What it copies
  from outside its own `src` is listed once, in `engine/ardiacore-linux/copies.tsv` (`<source><TAB><target>`), which
  the Linux engine key reads too.
- **How it links.** One `source_set("ardia")` in `chrome/browser/ardia/BUILD.gn`: add your
  `ac_<domain>.cc` to its sources (sorted) and its deps. A header only when another file calls into the domain
  (`ac_tab_restore.h`, `ac_scripts_policy.h`, `ac_external_apps.h`…); exports need none. `//ardia/core` depends on
  this target, so ArdiaCore includes those headers through a real GN dependency.
  `chromium-ardia-layer.patch` links it into the macOS `//chrome:chrome_dll` (ArdiaCore's framework), through the
  `:exports` group that exports `_ac_*`.
- **The C surface.** `public/ac_engine.h` is plain C with the rules: exports are `ac_<domain>_<verb>`, all with one
  signature `void (const char* profile_dir, const char* args_json, ac_engine_reply_t reply, void* context)`; JSON
  object in, JSON object out (`{"error": …}` on failure); UI thread only; the reply runs once, maybe before the
  call returns. Events go to one sink (`ac_engine_set_event_sink`) as `("<domain>.<what>", {profile, …})`.
  `ac_engine.h` has the C++ side: `AC_PROFILE_CALL(name, …)` defines an export whose body gets a resolved
  `ardia::Call& call` (args parsed, profile found; the export has already replied with the error otherwise),
  `AC_ARGS_CALL(name)` one that needs no profile (`ardia::ArgsCall&`), and `Reply`, `Emit`, `StateFor`, `TabWithId`.
  Args are cleansed when the call ends; a call taking secrets passes `ardia::Sensitive{max_bytes}` and reads them with
  `call.SecretAt`. A private window's call carries `offTheRecord: true`; `Call` refuses it ("no engine data for a
  private profile") unless the call passes `ardia::OffTheRecord::kAllow`, so the engine is the one place that says which
  calls serve a private session.
- **Extension grants**: `ac_extension_grants_get` answers live active, withheld and optional permissions
  (`PermissionsData`) and emits `extensions.grants` on every change (`PermissionsManager::Observer`). It takes
  `offTheRecord` (`OffTheRecord::kAllow`) and answers a private window only for extensions allowed there
  (`extensions::util::IsIncognitoEnabled`).
- **The app** includes `public/ac_engine.h` from the repo and looks each export up with `dlsym` on the engine
  framework (`crates/ardia-engine/src/macos/bridge.mm`). A missing export aborts: the app bundles an engine it wasn't built
  for.

The Mac post-install hook in `ac_installed_bubble.mm` sends `extensionInstalled` with the extension ID and name.
GPUI shows a confirmation in a regular browser window for the installing profile.

## The patch series

`engine/patches/series` is the one place that says what goes into the tree and in what order: `chromium <patch>`
lines (on the tree step 3 leaves: Helium's series, its domain and name substitution and our renaming; applied in
step 4), then `layer <dir>` lines (our own files,
`<dir>/apply.sh`). Each patch is made against the tree as every line above it leaves it, and covers one concern, named
for it. A new patch goes where it belongs in the file; names no longer carry the order. A line may end in the platforms
it is for: `all` (the default) or one or more of `mac`, `linux` and `win` joined by commas (`linux,win`, `mac,win`,
`mac,linux`). `series.py` applies the lines that name the Mac or Linux build it runs for; the Windows build
(`series_win.py`) applies the lines for every platform or naming `win`, then the Windows-only patches of
`scripts/windows/engine/series-win`. A line Windows doesn't need names the other platforms rather than being left out
on Windows, so each patch says in one place where it applies.
A new patch also gets a row in the [table above](#building-the-engine-from-source) (a `series-win` line, in
[spec/engine/build-windows.md](build-windows.md#windows-only-patches)), with what it does and when it can be
removed. `engine/patches/build/tests/test_patch_docs.py` fails when a patch has no row, a row has an empty Removable
when, or a row names a patch the series no longer has. It sits outside the engine key, and the rows live in `docs/`,
so writing them moves no key.

`engine/patches/series.py` does everything with it:

- `apply`: applies the series to the tree, skipping what is applied. Step 4 doesn't use it any more:
  `apply-chromium-patches.sh` checks the tree (`sync_tree.py --preflight`), captures the base and then runs
  `scripts/engine/ci/sync_tree.py`. Engine CI and `scripts/agent/engine-build` run `sync_tree.py` alone, without
  `capture-base` (requiring a matching `.ardia-series-target` in the base so a missing or wrong-target base is refused
  before anything is written; `engine-build` also passes `--backup-dir <build_root>/sync-backup` so any modified file
  about to be overwritten is saved under `<build_root>/sync-backup/<timestamp>/` first). It materializes the whole
  series from the base and writes only the files whose bytes differ, so a fresh tree gets the whole series.
  A warm tree built from an earlier series moves to this one with its untouched files' mtimes kept, even when a hook
  moved between a layer's `apply.sh` and a patch and its signature changed, which `apply`'s forward and reverse
  checks can't take (#7514; `scripts/engine/tests/test_warm_tree_sync.py` covers both platforms).
  Putting back a file only an earlier series touched (a dropped patch's, say) needs the sync ledger
  (`.ardia-ci-touched.json` beside `src`), which every sync writes. The ledger also records untracked layer outputs
  (`layer_paths`), so a retired generated file is removed (along with emptied parent directories) rather than restored
  from the base. A tree with no ledger yet (one `series.py apply` built) keeps a dropped
  patch's files as the earlier series left them; reseed it (steps 1, 3 and 4 on a fresh checkout, as Engine seed does)
  to be sure of every file. Remove `.ardia-ci-touched.json` beside `src` first, or use a new build root, so the old
  ledger cannot restore a file the new series dropped.
- `capture-base`: records every file the series touches as it is before the series (the base). Step 4 runs it
  just before it applies the series, so a fresh or rebased checkout records its own (after `sync_tree.py --preflight`
  has checked the tree and base, so a refused tree leaves the base as it was). A file only a layer writes that
  Chromium's git doesn't track (a generated layer output like the Linux layer's `ardia/core/page_script.js`) has no
  original: it is never captured, and one an earlier warm run captured is dropped from the base so `sync_tree.py`
  removes it once the series stops making it instead of putting it back. When the checkout moves to
  another Chromium version, `01-sync.sh` sets the old one aside as `<base>.<old version>`
  (`retire-series-base.sh`). It lives in `~/chromium-build/series-base` (`AC_SERIES_BASE`).
- `check`: copies the base to a scratch directory, applies the whole series there strictly (`git apply`: exact
  context, no fuzz; each layer's `apply.sh` with `CHROMIUM_SRC` pointed at the scratch copy) and compares every
  touched file with the tree, byte for byte. Exit 0 means the series reproduces the engine we build; otherwise it
  lists each step that no longer applies and each file the series doesn't reproduce (an edit made in the tree but
  not in a patch, or the reverse), and keeps the scratch copy for `diff -u`. It writes nothing else and needs no
  lock.
- A file the series starts touching later (a new hook) needs its base too: run `capture-base` before the hook
  first goes into the tree. On an applied tree that's safe: it only records files the base lacks, never one a patch
  creates. `apply` dry-runs each patch first and refuses one that is partly in already, instead of applying its other
  hunks twice. Until then `check` takes the checkout's git HEAD for it and says so, which is right only when nothing
  upstream changes that file.
- `materialize --until <patch> <dir>`: the touched files as the series leaves them after one line. To remake a
  patch, materialize the line above it, edit a copy, and diff.
- `files`: what each line touches.

Run `check` after any patch change, before committing it. Without a tree, `scripts/engine/series-zero-fuzz.py
--platform all` checks the series against the published bases, as the Engine series workflow
(`.github/workflows/engine-series.yml`) does on CI. `series.py check` needs only the repo plus a copy of the base and the
tree's touched files: `CHROMIUM_SRC` and `AC_SERIES_BASE` say where they are.

### The series base archive

`series.py check` needs a whole Chromium tree. CI has none, so each builder's base is published: the files the
platform's series reads (each patch's sources, renamed, copied and mode-only ones included), as step 3 left them, in
`series-base-<chromium>-<helium12>-<platform>-<helium-platform12>-<cpu>-<inputs12>-<rev12>.tar.xz` on the prerelease
`series-base-<chromium>-<helium12>`, with a `.sha256` and a manifest of each file's sha256. `helium12` is
helium-chromium's commit and `helium-platform12` helium-macos's or helium-linux's. `inputs12` is the digest of what
step 3 reads from the repo: `03-helium.py`, `ardia_namesub.py`, `ardia_resources.txt` and every source it lists,
`domsub-keep-store.txt`, `helium-pins.ini`, `env.sh` and `target_config.py`. `rev12` is the digest of the files the
archive holds and of its provenance (the step-3 run and capture it came from), so a re-pack, even of identical files,
never replaces an archive an older checkout pins. `scripts/engine/series-bases.tsv` pins
one archive per platform and CPU, by those pins, that digest and its sha256.

`scripts/engine/series-zero-fuzz.py` works out the pins and the input digest from the checkout, fetches the matching
archives (at most 64 MB each, cached in `~/.cache/ardia/series-base`), checks the table's sha256, then unpacks each one
under size and entry limits (every byte the tar parser reads counts, headers included; the xz decoder may use at most
128 MB), with every file checked against the manifest. It refuses an archive whose manifest lacks the builder's
provenance: every pack check, the step-3 run id, the stamp's sha256 and the capture record's sha256. It applies the series to each archive in a
scratch directory: every `chromium` line with `git apply` and its exact context, every `layer` line with its
`apply.sh`. A `git apply` warning fails its step too (a mode change on a file with another mode applies with only a
warning). It fails when no archive matches the pins and inputs ("the pins moved", or "step 3's inputs changed"), when
the archive lacks a file the series reads (it names the file), and when a hunk needs fuzz (it names the patch, its
series line, the file and the hunk). When a step fails, each of its hunks is checked alone against the file as the
step found it, at its header's old-file line, so a missing file lists only itself and no hunk shows the lines its
patch's earlier hunks add as an offset. A hunk that lands at an offset from its header fails when it does so on every
platform that applies the patch. A patch for both platforms can sit exactly on only one when platform-only steps shift
its file (`chromium-helium-context-menu-cast` and `chromium-freeze-spares-live-connections`
on 158).

The Engine series workflow (`.github/workflows/engine-series.yml`, gated like the builds) runs it on Ubuntu for both
platforms. It runs on every change to `engine/patches`, `engine/chromium`, the layers' `apply.sh`, `copies.tsv` and
the files it copies (`scripts/engine/tests` checks the list), and `scripts/engine`. It passes `--offsets warn
--strict-since` the commit the change starts from: a pull request's base, or a push's previous head, which must be
fetchable or the run fails. A patch the change edits must land exactly, and the 67 patches that already land at an
offset on 158 are listed as warnings. `series-zero-fuzz.py --refresh-offsets` rewrites those hunks' headers and nothing
else, after which every hunk lands exactly on at least one platform. It then checks both platforms again and keeps the
rewrite only if the series still produces the same files on each, so no hunk moves to another identical context. That moves both engine keys, so it goes in with
the next engine build; after that the workflow can drop `--offsets warn`.

**Re-pack the base on every Chromium or Helium move** (a new `CHROMIUM_VERSION` in `env.sh` or a new commit in
`helium-pins.ini`) and **on every change to a step-3 input**, after the builders' trees have run step 3 with it. Until
then the workflow fails. Re-pack too when the series starts reading a file the archive lacks (a new hook): the checker
names it. A base is captured once per step-3 run, so that re-pack also starts from a fresh tree (step 3, capture,
step 4); the base can't be topped up later. On each builder, after step 4 and from a full checkout of the commit the tree was built from (the Linux
layer copies files from `packages/`), run:

    scripts/agent/locked chromium --take <you>
    python3 scripts/engine/series-base-pack.py pack --platform mac --dest <scratch dir>
    scripts/agent/locked chromium --release <you>

Without a builder's tree, the Engine series base workflow (`.github/workflows/engine-series-base.yml`, dispatched on
main, optionally with `pr=<number>`) does the same on fresh CI trees: `scripts/engine/ci/tree.sh base` runs steps 1, 3,
the capture and 4, then `pack`, for linux-x64 and mac-arm64. With `pr`, `scripts/engine/ci/series_overlay.py` first
takes only `engine/patches/series` and the `*.patch` files from the pull request (every script stays main's, and a
pull request that changes a step-3 input is refused). The pack jobs hold no secret or write permission; a publish job
in the `engine-publish` environment runs `series-base-pack.py publish` for each archive and puts the
`series-bases.tsv` rows to commit in its summary.

**A patch for a file the base lacks doesn't need a re-pack** when step 3 can't have changed that file: the base then
holds Chromium's own file from the pinned tag. On each builder, from a checkout with the new series (the patch not
applied to the tree):

    scripts/agent/locked chromium --take <you>
    python3 scripts/engine/series-base-pack.py extend --platform mac --dest <scratch dir>
    scripts/agent/locked chromium --release <you>

`extend --check-only` answers in seconds whether `extend` can work, with no tree: it fetches the pinned archive when
it isn't cached, reads Helium from `--helium` and `--helium-platform`, else the checkouts beside the tree, else a
depth-1 fetch of the pinned commits cached beside the archives, and applies every rule below that needs no tree. It
exits 0 when every missing file can come from the tag and 3 when one needs a re-pack. A plain `extend` runs the
same check before it reads the tree.

`extend` starts from a private copy of the pinned archive (`--archive`, or the one `series-zero-fuzz.py` cached; either
way the copy's sha256 must be the one `series-bases.tsv` pins) and adds each file the series changes that the archive lacks. It takes a file
only when:
- **no step-3 stage selects it.** Its name doesn't end in `grd`, `grdp` or `xtb`, in any case (the name
  substitution, translation and branding passes rewrite every such file). It isn't `chrome/VERSION` or a file
  `03-helium.py`'s `FIXUPS` edits. No file under Helium's `patches/` (whatever its suffix), `domain_substitution.list`,
  `pruning.list` or resource list at the pinned Helium commits names it (they're read from git, so a sparse or edited checkout can't hide one), nor does
  `ardia_resources.txt`;
- **it's Chromium's own file at the tag.** Chromium's repository tracks it as a regular file at the pinned tag's
  commit (resolved on chromium.googlesource.com), which must be the tree's HEAD. The bytes and mode come from that
  commit, with git replacement refs ignored;
- **the archive doesn't already hold it** or record it as absent;
- **the tree agrees:** it holds the same bytes and mode.

Anything else stops it with the reason; re-pack that file from a fresh step 3. The new archive keeps the pinned one's
provenance and lists what it added under `extensions`, with the tag commit. Publish it with `publish` as above. A
re-pack needs step 3 on a reset tree, which on the Mac costs a 17k to 80k-step rebuild, so use `extend` whenever it
accepts the files.

Contributors without release access can commit the generated `.extensions.tsv` rows for each platform in
`scripts/engine/series-extensions.tsv`. Each row pins the published archive's SHA-256, Chromium commit, file mode,
file SHA-256 and path. For that exact archive, the checker verifies the commit against the Chromium pin and runs
the packer's step 3 exclusions against the pinned Helium repositories. It checks the file mode and Git blob ID
against the Chromium tag on Gitiles, even for cached files. Missing files come from Chromium's GitHub mirror.
Extensions cannot replace existing files or paths recorded as absent. Local `--base` and `--tarball` checks use only
the input supplied. When publishing the extended archives, remove the rows for the superseded archives.

Use `--platform linux` on the Linux builder, and set `AC_CHROMIUM_BUILD` for a tree outside `~/chromium-build`. Pack
is read-only on the tree. It refuses unless:
- `chrome/VERSION` is the pinned Chromium;
- both Helium checkouts exist, are clean and sit at the pinned commits;
- the tree's `.helium-stages-src` marker names this tree's inode and shows every mutating step-3 stage for the platform;
- one full `run-step3.py` run did that step 3: its stamp (`.ardia-step3-src.json` beside the tree) names the same tree,
  platform and marker, and its input digest is this checkout's;
- `run-capture.py` captured the base after that run: its record (`.ardia-capture.json` in the base) names that stamp's
  sha256, and every file in the base has exactly the sha256 and mode it recorded, with none missing or added. Pack
  reads the base once, checks that snapshot and archives the same snapshot, then reads the base again and fails if
  anything changed meanwhile;
- every `ardia_resources.txt` resource is byte for byte in the base (or in the tree, when the series doesn't touch it);
- `ardia_namesub.py --check-only` finds no Helium left in the tree's strings;
- `series.py check` reproduces the tree from the base.

It records those checks in the manifest. A change to any step-3 input after step 3 ran (including `03-helium.py`'s logic
and `domsub-keep-store.txt`, which can't be read back from a tree) makes the checkout's digest differ from the stamp's,
so pack refuses until step 3 runs again on a fresh tree. Neither wrapper writes or deletes anything before its child
runs, and both pass the child's exit code and output through. A child that fails its own checks therefore leaves the
stamp and record as they were. One that fails after starting work changes the stage marker or the base, so the old
stamp or record no longer matches and pack refuses. `run-step3.py` writes a stamp only after a single full run on a
fresh tree exits 0 with plain arguments (no `--only`, `--from` or `--no-brand`) and the same input digest before and
after; any other run that changes the tree deletes the stamp, for good: start again from a fresh tree. `run-capture.py`
hands series.py the tree and base it resolved and captures once per stamp. It refuses when that stamp already has a
capture (a marker beside the tree records it, so deleting the base doesn't undo it), when the base already holds
files, and when the tree already carries any series step (engine/chromium's layer directory, or a patch that
reverse-applies), so bytes from after step 4 can't enter the base. It records the stamp's sha256 with every file's
sha256 and mode. The archive and the checker handle a patch that renames, copies or only changes the mode
of a file, but `series.py` (`capture-base`, `check`) reads only `+++` lines. Such a patch needs `series.py` to learn
those headers first, which moves both engine keys: until then `capture-base` doesn't record its source and the
packer's `series.py check` fails on it. Copy the three files
to a machine where `gh` is signed in (a Boat VM's isn't) and run `python3 scripts/engine/series-base-pack.py publish
<archive>`. It refuses an archive without that provenance (`--no-verify`) or for other pins or inputs than the
checkout's, creates
the prerelease if needed, uploads the files (one already there must match), and writes the row into
`series-bases.tsv`. Commit that row with the pin or input change.

## Blocking a compromised certificate

CRLSets and Chrome Root Store updates reach the engine from Google through the component updater
(`chromium-component-updater-security-only.patch`), as in Chrome. When a compromised CA can't wait for them, it goes
into the engine itself. That was done once, for eMudhra on 2026-10-21 (`chromium-emudhra-distrust.patch`, in git
history; dropped with the move to Helium, since Google's updates cover it). Download the certificates into their own directory and,
working from outside it, compute each one's SHA-256 and SPKI SHA-256 with openssl
(`openssl x509 -noout -pubkey | openssl pkey -pubin -outform DER | openssl dgst -sha256`). Check the SPKIs against
an independent published list (Go's `distrustedSPKIHashes`, Mozilla's OneCRL entries). Add the SPKIs to
`kSPKIBlockList` in `net/cert/cert_verify_proc_blocklist.inc`, without comments, and add the PEMs and a README
section to `net/data/ssl/blocklist`. One SPKI covers every cross-sign of the same key. `CRLSet::Parse` merges
that list into every CRLSet, the built-in one included, and `CertVerifyProcBuiltin` checks it against every
certificate of every valid path, locally trusted anchors too. A compromised root goes on the list by its SPKI
as well. If Chrome removes the root, also take it out of `root_store.textproto` and its PEM out of
`root_store.certs` (`root_store_tool` fails on an unused certificate). Leave `version_major` alone: Chrome
applies a component root store only if its version is strictly greater, so a bumped number freezes out
Google's real updates. Put the patch in the series (capture its files' base first), build with `engine-build`,
then check the result in a hidden instance on a train build with CDP. The bad hosts must fail and ordinary
sites must still load. A host whose root is gone fails as `ERR_CERT_AUTHORITY_INVALID` before the blocklist is
consulted, so check the blocklist itself with `engine-build --as <you> cert_verify_tool`, then
`out/Release_GN_arm64/cert_verify_tool --impls=builtin,pathbuilder --no-system-roots --roots=<root PEM>
--hostname=<host> --no-net-fetcher <served chain>`. Expect `ERR_CERT_REVOKED` from builtin and a valid path from
pathbuilder, which doesn't read CRLSets.

## Rebuilding

Engine CI builds engine changes incrementally on Blacksmith, seeds its trees with **Engine seed**, and publishes
main's engines for all six desktop targets ([engine-ci.md](ci.md)). Its sticky-disk trees are the only Chromium trees;
no Mac keeps one. Each tree lives outside the repo, and Engine CI points every step script, `series.py`, both
`apply.sh` and `scripts/agent/engine-build` at it with `AC_CHROMIUM_BUILD`, `CHROMIUM_SRC` and `AC_LOCK_ROOT`
(`scripts/engine/ci/tree.sh`); without them they fall back to `~/chromium-build`. `03-helium.py` puts its `--work`,
`--domsub-cache` and `--report` in a temp dir for any other tree unless they are passed.

The step scripts are in `engine/patches/build/`. Each refuses to run
without `--apply` and the chromium lock (`scripts/agent/locked chromium`); `--help` prints its usage. Run them in the
order 1, 3, 4, 2, 5 on a fresh checkout (`gn gen` once the tree is patched). Run step 3 as one full
`scripts/engine/run-step3.py --apply` run (same arguments as `03-helium.py`), then `scripts/engine/run-capture.py`
(same arguments as `series.py capture-base`) before step 4, both under the chromium lock. The first stamps the inputs
step 3 read, the second records the base it captured. A series base can be published only from a tree and base made
that way ([The series base archive](#the-series-base-archive)).
Helium's checkouts are
`<root>/helium` and `<root>/helium-macos` (`HELIUM_DIR`, `HELIUM_MACOS_DIR`), where `<root>` is the tree you build
(`AC_CHROMIUM_BUILD`), at the commits `helium-pins.ini` names.

The timings below were measured on an M5 Pro before the builds moved to CI; they still size each step.

| Step | Script | Time (M5 Pro, shared machine) |
|---|---|---|
| 1. Fetch Chromium's tag (`CHROMIUM_VERSION` in `env.sh`) at depth 1 and check it out, then `gclient sync --no-history` of its deps for the Mac with the PGO profiles (`checkout_pgo_profiles`), then its hooks; on a version move, sets the old series base aside first | `01-sync.sh` | ~40 min, 30 GB (deps alone, re-cloned: 7 min; 3.5 min for 156 on 2026-10-25, every git dep deleted first) |
| 2. Write `out/Release_GN_arm64/args.gn` from `gn_defines.sh`, then `gn gen` | `02-gn-args.sh` | 5 s |
| 3. Helium, as Ardia takes it ([Helium](#helium)), in stages: `pins` (the checkouts are at the pinned commits, unmodified and made for this Chromium, and `deps.ini` downloads nothing we don't leave out), `guard`, `patches` (Helium's series, then helium-macos's, minus the skip list, with no fuzz), `fixups`, `domsub`, `namesub`, `brand-namesub`, `version`, `resources`. It runs once per tree: `.helium-stages-src`, beside the tree, records the stages that ran and refuses a second run or one that died mid-stage. Each patch's result goes to `~/chromium-build/logs/helium-patches.tsv`. Run it through `scripts/engine/run-step3.py`, then `scripts/engine/run-capture.py`, so the base can be published | `03-helium.py` (`scripts/engine/run-step3.py`) | 2.5 min (2026-10-25: the patches 15 s, the substitutions and resources 2 min) |
| 4. Our series: `apply-chromium-patches.sh` (`series.py capture-base`, then `scripts/engine/ci/sync_tree.py`: the patches and the layers, `engine/chromium/apply.sh` and `engine/ardiacore/apply.sh` on the Mac, materialized from the base and written where the bytes differ) | `04-series.sh` | seconds once every patch applies |
| 5. Regenerate the offline page (`game-resource.sh`), compile `chrome_framework` (ArdiaCore; the app's build stages it from `out/Release_GN_arm64`) | `05-build.sh` | first build 2.5 h (official, ThinLTO, PGO; 2026-10-18), 2 h for 156 at siso's full parallelism (2026-10-25: 1 h 51 min of compiling, then 7.5 min to the linked framework; free memory never under 59 %), 2 h 24 min for 157 to its first compile errors (2026-11-09), then 11 min to the linked framework once they were fixed; incremental: the compile, then a ThinLTO relink of the framework, about 7 min (its cache, `thinlto-cache`, keeps that short) |

After a build, `helium-check-build.py` (read only) checks the framework and its paks for what we leave out of
Helium: it fails if Helium's uBlock Origin, its onboarding page or the non-free search engine data were built or
packed, or if the binary or a pak names a Helium host (`helium.computer`, `imput.net`, `services.helium`).

Disk: about 45 GB in total. That's 40 GB for the checkout with its 13 GB out dir, the PGO profiles (170 MB) and
0.2 GB for the domain-substitution cache.

Rules for editing the tree after the first build:

- **GN args** live in `gn_defines.sh`, the complete list (the args CEF's `gn_args.py` used to merge in are there
  too): an official build (`is_official_build=true`, which turns on ThinLTO and stripping) with PGO
  (`chrome_pgo_phase=2`, the profile `chrome/build/mac-arm.pgo.txt` names), no DCHECKs, no symbols, proprietary
  codecs, Widevine (DRM still needs Google's VMP signing), Ardia branding, and the flags Helium's `flags.gn` sets,
  except `enable_mdns=false` and `enable_service_discovery=false` (the Cast dialog finds devices through them).
  Helium's release build has `symbol_level=1`, for its crash reporter; we have none. `enable_rlz=true` keeps
  Widevine's storage id (`chromium-helium-rlz-for-cdm-storage-id.patch`). Official builds
  don't allow `chrome_enable_logging_by_default`, so Chrome writes no `chrome_debug.log` unless it's started with
  `--enable-logging` (a test instance: `ac launch … --switch --enable-logging`).
  After changing them, run step 2 again.
  - **`alternate_cdm_storage_id_key` never changes.** Widevine's storage ids hash it, so a new value loses every
    user's licences.
  - `treat_warnings_as_errors=false`, `fatal_linker_warnings=false` and `clang_use_chrome_plugins=false`: the SDK
    is newer than Chromium expects, so warnings never fail the build.
  - `enable_background_mode`, `enable_downgrade_processing`, `enable_resource_allowlist_generation`, `enable_rlz` and
    `optimize_webui` are the values CEF's `tools/gn_args.py` used to merge in, as the shipped builds had them.
  - `enable_webui_generate_code_cache=false`, `enable_pdf_save_to_drive=false` and `safe_browsing_use_unrar=false`
    came with Helium's `flags.gn` after 0.23.1 (#3147). The build-time WebUI bytecode
    (`webui_code_cache.<cpu>.pak` on the Mac, inside `resources.pak` elsewhere, about 2.2 MB, and about 200 V8
    actions per clean build) is only read while `WebUIBundledCodeCache` is on, and Chromium 159 ships it off. Linux's
    `WebUICodeCache` (`chromium-linux-auto-pip.patch`) is the runtime cache V8 fills itself and doesn't need it.
    Save to Drive needs a Google account, and unrar only serves Safe Browsing's archive scans, which mode 0 compiles out.
    Step 3 never reads Helium's `flags.gn`, so a new flag there lands only when it's copied here.
  - `branding_file_path` is Ardia's bundle and team id, for the passkey and payments keychain access groups;
    product names stay "Chromium" (`chromium-branding.patch`).
- **Moving to a new Chromium version.** Helium tracks Chromium, so from now on a new Helium tag is a new Chromium
  version. It deletes `out/` and costs a full build (official, ThinLTO, PGO), so it needs the owner's OK.
  1. Domain substitution doesn't need reverting: its cache never matches a tree our series has patched (the revert
     fails on the hashes). Set `domsubcache.tar.gz` aside instead, and reset every repo of the checkout to its
     commit (`git reset --hard` and `git clean -ffd` in `src` and through `gclient recurse`). `01-sync.sh` runs
     `gclient sync --reset --force -D` too. Set `.helium-stages-src` aside as well: step 3 refuses a tree whose
     stages it has recorded.
  2. Set `CHROMIUM_VERSION`, `HELIUM_TAG` and `HELIUM_MACOS_TAG` in `env.sh`, and the version, tags and commits in
     `helium-pins.ini`, and check those commits out in `<root>/helium{,-macos}` of the tree you build. Helium's patches and
     lists are made for exactly one Chromium version: step 3's `pins` stage fails unless `env.sh`, the pins, Helium's
     `chromium_version.txt` and the tree agree.
  3. Delete `out/`, re-run `01-sync.sh`, then steps 3, 4, 2 and 5.
  4. `src` is an unmanaged, shallow solution. gclient never moves it to a new tag, and a plain `git fetch` of it
     (or of a shallow dep) asks for the whole history of every branch: the server builds that pack for an hour
     without sending a byte. So `01-sync.sh` fetches the tag itself at depth 1. If deps stall the same way
     (`STALL DETECTED`, `git fetch --prune --no-tags origin` at 0 % CPU), delete the dep checkouts listed in
     `.gclient_entries` and sync again: gclient clones them fresh at depth 1. On the move to 156 the existing deps
     fetched their whole history at full bandwidth (packs of over two million objects); deleting every git dep
     checkout first and syncing again took 3.5 minutes in all, so do that up front.
  5. Step 3's `guard` stage fails when a skipped patch has left Helium's series (check what replaced it) or an
     applied one now touches what a skip protects (Safe Storage, password saving, Sparkle, the product dir, mDNS);
     `GUARD_ALLOWED` in `03-helium.py` lists the hits reviewed for 0.19.4 (unchanged through 0.23.4). A patch that no longer applies without
     fuzz fails `patches`, and names any skipped patch that shares its files.
  6. Our patches and the hooks may need their context refreshed; `series.py check` and `apply.sh --check` say
     which. A patch whose file moved is rewritten for the new path, and the new path's file goes into the series
     base (`series-base/`) as steps 3 and 4 left it.

## Helium

[Helium](https://github.com/imputnet/helium-chromium) is built on ungoogled-chromium. Step 3 (`03-helium.py`) copies
helium-chromium 0.23.4's own source files (its `chromium/` directory) into the tree, then applies helium-chromium's
series and then helium-macos 0.23.4.1's (helium-linux has none), as `patch -p1 -l -N` with no fuzz (Helium allows 2).
Since 0.23 helium-chromium's series holds every platform's patches, and Helium applies all of them on every platform
(a later platform patch can build on an earlier one: `helium/windows/honor-swiftshader-buildflag` on
`helium/macos/respect-swiftshader-buildflag`), so step 3 does too, with one skip list for every platform.
Helium's build-time downloads (its uBlock Origin, the onboarding page, the non-free search engine data) are never
fetched, and the hunks of its patches that edit them are left out.

**Skipped** (`SKIP` in `03-helium.py`; each is a leaf, so the rest of the series applies without it):

| Patch | Why |
|---|---|
| `helium/core/disable-password-manager` | forces password saving and passkeys off as managed prefs; Ardia uses Chrome's password manager |
| `helium/ui/remove-autofill-link-to-password-manager` | drops "Manage passwords" from the fill dropdown |
| `ungoogled-chromium/fix-building-without-mdns-and-service-discovery` | empties `DnsSdDeviceLister`; the Cast dialog needs mDNS |
| `helium/macos/change-keychain-name` | renames the Safe Storage item; every user's passwords and cookies are encrypted with "Ardia Safe Storage" (`chromium-safe-storage-name.patch`) |
| `helium/macos/change-product-dir-name` | moves the fallback product dir to `net.imput.helium` |
| `helium/macos/updater/{sparkle-glue,sparkle2-integration}`, helium-macos's `helium/macos/updater/sparkle-sources` | Sparkle inside the framework (and Sparkle's own sources, never downloaded); the app has its own updater |
| `helium/ui/crash-dialog` | a startup infobar asking to upload crashes to `crash.helium.computer` |
| `helium/build/use-system-python3`, `helium/core/rbe-nativelink-config`, `helium/build/rbe-mac-linux-clang-wrapper` | Helium's build setup (`.gn`'s `script_executable` would rerun every action; its remote build) |
| `helium/macos/chromium-signing` | Helium's signing flow; `scripts/release.sh` signs Ardia |
| `helium/core/pins/{pin-state,pin-sync,sync-splits,sync-drags,hibernate-on-close,pinned-url,open-links-outside,persistent-pins-pref}`, `helium/core/containers/pins`, `helium/ui/{pins-ui,drag-to-pin}`, `helium/ui/containers/tab-menus` | Helium 0.22.2's shared pinned tabs (and 0.22.4's pref that turns them off), their tab-strip UI, 0.22.4's pinning by drag, and 0.23.3's container pin/tab-menu patches that depend on them; Ardia keeps its own pins and tab menus in the sidebar |
| `helium/core/drm-consent`, `helium/settings/drm-settings`, `helium/ui/{drm-page-info,drm-permission-prompt}` | Helium 0.23's Widevine consent: every page's key systems lose Widevine until a local-state consent pref and a site permission allow it, granted from Chrome's own prompt and Settings; Ardia keeps its own Widevine flow (`chromium-widevine-without-cdm`, the component updater). The guard fails on any applied patch that reaches the gate (`WidevineConsent`, `IsWidevineAllowed`, `RequestWidevineAccess`) |
| `helium/core/disable-payment-apis` | Helium 0.23 turns off the Payment Request API, payment apps and Secure Payment Confirmation; Ardia keeps the web payment APIs it ships (its payment sheet is planned in [control-socket.md](../control-socket.md)) |
| `helium/linux/{change-chromium-branding,rename-chrome-binary}` | Ardia's own Linux desktop identity, data directory and launcher (`chromium-linux-branding.patch`) |
| `ungoogled-chromium/windows/windows-disable-encryption`, `helium/build/rbe-win-linux-workers`, `helium/windows/updater/*` | Windows' unencrypted-storage switch, Helium's remote build and WinSparkle ([build-windows.md](build-windows.md#helium-for-windows)) |

The `guard` stage checks, before anything is applied, that every skipped patch is still in Helium's series and that no
applied patch's added lines, and no line of a Helium source file step 3 copies from `chromium/`, touch what a skip
protects, beyond the reviewed hits in `GUARD_ALLOWED`. A skipped feature's own sources (`SKIPPED_FEATURE_SOURCES`:
Sparkle and WinSparkle with their glue and update helper, Helium's Widevine consent) are never copied, so a patch that
reached for them would fail the build instead of building them in; the guard fails when Helium drops one of them or
its skip leaves the list. Some patches
can't be skipped because later ones build on them (`proxy-extension-downloads`, `spoof-extension-downloader-platform`,
ungoogled's `disable-webstore-urls` and `fix-building-with-prunned-binaries`, Helium's uBlock patches); our series
undoes what they do instead (below).

After the patches, `fixups` turns saving passwords, addresses and cards back on by default (inox's
`modify-default-prefs` turns them off); autosign-in stays off.

**Substitutions**, in this order:

- `domsub`: Helium's domain substitution, minus the Web Store and extension-updater sources in
  `domsub-keep-store.txt`, so chromewebstore.google.com, clients2.google.com and clients2.googleusercontent.com work.
  Everything else on Helium's list stays substituted. The pre-substitution copies go to
  `~/chromium-build/domsubcache.tar.gz`.
- `namesub`: Helium's `name_substitution.py --sub` and `i18n_apply.py`, unchanged: Chromium becomes Helium in the
  strings, chrome:// becomes helium://, and the translations follow.
- `brand-namesub`: `ardia_namesub.py` runs Helium's machinery again with our rules over every `.grd`, `.grdp` and
  `.xtb`: "The Helium Authors" goes back to "The Chromium Authors" (first, so "Die Helium-Autoren" becomes "Die
  Chromium-Autoren"), Helium becomes Ardia, helium:// shown to the user becomes ardia://, and links inside strings go
  back to chrome:// so they keep opening in the engine. It fails if any string still says helium or imput.
- `version`: `HELIUM_*` lines in `chrome/VERSION` equal to Chromium's own version, so Helium's version never shows.
- `resources`: Helium's icons (its generated ones made with `sips`), then `ardia_resources.txt` over them: Ardia's
  logos and product icons (`engine/chromium/src`, `engine/patches/build/ardia-icons`) and Chromium's own favicons
  for its internal pages (`engine/patches/build/chromium-originals`).

`chromium-helium-branding.patch`, first in our series, covers the literals in source these can't reach, and
`ac_strings.cc` renames "Helium" as well as "Chromium" in Chrome's strings at run time.

**Helium's services stay inert.** They sit behind Helium's services pref and its onboarding consent, and Ardia never
gives that consent: the onboarding page isn't built and the browser always starts with `--no-first-run`. On top of
that, the branding patch makes `ShouldAccessServices` false whatever the prefs say and points every services URL at an
unresolvable placeholder, and the update feed and crash upload URLs are empty. Nothing in the engine contacts a
Helium host; `helium-check-build.py` fails a build whose binary or paks name one.

**What our series undoes** (each patch is in the table above):

- `chromium-webstore-direct`: Web Store installs and extension updates go straight to Google again, not through
  Helium's proxy.
- `chromium-extension-updates` and `chromium-component-updater-security-only`: the extension and component updaters
  check Google's servers (Helium leaves their URLs empty), every component registers again, the component updater
  fetches only CRLSet, PKI Metadata and the SSL error assistant (on Linux also the Widevine CDM), and CUP is back on.
- `chromium-helium-ublock-off`: Helium's uBlock Origin component isn't built or loaded; Ardia runs its own
  (`fajbdaomknpkicfjcpipdmcpoamdmilh`).
- `chromium-helium-onboarding-off`, `chromium-helium-services-page-off`: no onboarding page, no services page in
  Settings.
- `chromium-helium-search-assets-off`: no non-free search engine assets.
- `chromium-helium-bangs-off`: Helium's native !bangs never fetch.
- `chromium-helium-web-push-off`: Helium's web push (0.22) never connects to its push server and its driver is never
  built.
- `chromium-helium-translate-providers-off`: Helium's translation providers (0.22) can't be used; Translate stays hidden.
- `chromium-helium-ntp-third-party`: chrome://newtab is the third-party New Tab page again unless Google is the default
  engine.
- `chromium-helium-context-menu-cast`: the page menu keeps Cast….
- `chromium-helium-canvas-noise-keeps-channel-limits`: canvas readback noise leaves exact 0 and 255 alone, so
  9-patch markers (Google Maps' road shields), colour keys and masks read back as drawn.
- `chromium-helium-rlz-for-cdm-storage-id`, `chromium-angle-metal-shader-cache`: what Helium's applied ungoogled
  patches took that we need (Widevine's storage id input, ANGLE's Metal shader cache).

**Local history is kept in full.** Helium's applied ungoogled patch `add-flag-to-disable-local-history-expiration`
(with Helium's `history-expiration-threshold` on top) lets the `keep-old-history` switch stop Chromium's 90-day expiry
pass and its refusal of older visits when rows are added. `ac_main_delegate.cc` appends the switch to the browser
process, so an imported Arc history keeps its old pages and the app reads up to `MAX_HISTORY` of them.

**Privacy defaults we inherit.** Where Helium's defaults differ from our ungoogled build's, Helium's win: Secure DNS is
Chromium's automatic mode (ungoogled's `doh-changes` isn't applied; Helium's `dns-providers` adds providers to the
upgrade table), WebRTC uses `default_public_interface_only` (`webrtc-default-handling-policy`), FedCM is on, and EV
certificates show as in Chrome (ungoogled's `disable-fedcm-by-default` and `Remove-EV-certificates` aren't applied).
Helium also adds fingerprinting noise (canvas, audio, hardware concurrency), reduced Accept-Language headers, a Global
Privacy Control pref (off by default) and flags for ECH and QUIC v2, and turns `InfiniteTabsFreezing` on by default.
HTTPS-First in its balanced mode turns itself on by default (`HttpsFirstBalancedModeAutoEnable`): Helium's
`prefer-https-by-default` did that until Chromium 157 made it the default. Inox's prefs, Safe Browsing compiled out (`safe_browsing_mode=0`), MV2 and no
field trials are as before.

**Ungoogled patches Helium leaves out that we carry**, as `chromium-ungoogled-*` patches (BSD-3-Clause, as we
applied them before Helium): `0005-disable-default-extensions` (without its `webstore_installer.cc` part),
`0013-disable-missing-key-warning` and iridium's `mime_util-force-text-x-suse-ymp-to-be-downloaded`. Others Helium
leaves out stay out, as before: `disable-download-quarantine` (Chrome quarantines every download itself, with
`com.apple.quarantine` and its source URL in `kMDItemWhereFroms`), `prefs-always-prompt-for-download-directory`
(Chrome's default, save to Downloads without asking, is Ardia's) and `enable-extra-locales`.

### Tracking upstream

The pins live in four files that have to agree: `env.sh` (`CHROMIUM_VERSION`, `HELIUM_TAG`, `HELIUM_MACOS_TAG`,
`HELIUM_LINUX_TAG`), this folder's `helium-pins.ini` (macOS and Linux), `scripts/windows/engine/helium-pins.ini` and
`scripts/windows/engine/prebuilt.json` (its `chromium`, and its `source`, a full commit). `scripts/engine/upstream-pins.mjs --check`
fails, offline, when one is missing or malformed (versions and tags are dotted numbers, commits full hashes) or when
they disagree on the Chromium version, the helium-chromium tag or commit, or a platform tag that isn't a release of the
pinned helium-chromium; its test runs it in every pull request (Checks, "repository, vouch and stale tests"). The
first three move together in one pull request. `prebuilt.json` records the Windows engine that is actually published,
so its `chromium` may lag the others until a Windows engine is built from the new pins (never lead them), and it has
to match the `[chromium] version` in `scripts/windows/engine/helium-pins.ini` at its own `source` commit; `--check`
reads that commit with `git show` and only warns when the clone doesn't have it.

The Upstream pins workflow (`.github/workflows/upstream.yml`) runs every Monday and compares the pins with the latest
published releases of helium-chromium, helium-macos, helium-linux and helium-windows and with `chromium_version.txt` at
the newest helium-chromium release, with Chromium stable from chromiumdash as context. The published Windows engine
gets its own line: the helium-windows that `helium-pins.ini` pins at `prebuilt.json`'s `source` commit, held to the
newer of our pin and upstream's, so a Windows engine not yet rebuilt after a bump (as in
[engine-build-windows.md](build-windows.md#helium-for-windows)) reads as behind. While anything is behind it
keeps one issue up to date: one github-actions[bot] opened, with a marker in its body, whatever its labels (opened
labelled `todo`, reopened with a comment if closed). Once nothing is behind it comments once and closes it. Issues
and comments by anyone else are never matched, even when they quote the marker. Pin files that disagree, a value it
can't read, or a page of issues it can't reach exit 1 and change no issue; a GitHub rate limit stops it cleanly. Each
step is checked against the bot's own comments, so a run that failed halfway is finished by the next one without a
repeated comment. Run it locally with `GITHUB_TOKEN=$(gh auth token) node scripts/engine/upstream-pins.mjs` (add
`--issue --dry-run` with `GITHUB_REPOSITORY` to see the issue plan; real writes come only from the workflow), or
dispatch the workflow with `dry_run`. The script and the workflow sit outside every engine key.

### 0.23.3 → 0.23.4 (Chromium 159.0.8154.112, 2026-12-18)

Chromium security update (`159.0.8154.107` → `159.0.8154.112`, tag commit `320e043c2711`) through Helium `0.23.4` (`e90dedf85ec3`), `helium-macos 0.23.4.1` (`b15ddb202e76`), `helium-linux 0.23.4.1` (`d55d89c9b21a`), and `helium-windows 0.23.4.1` (`a2c0cdd211ae`; all three platform submodules sit directly on `e90dedf85ec3`). What changed in Helium, and what we did:

- **Step 3 (`03-helium.py`).** Mac/Linux skips and guard allowlists are unchanged (42 Mac / 41 Linux skips, 420 applied patches, 315 Helium sources, 4 allowlisted hits). On Windows (`scripts/windows/engine/03-helium.py`), allowlisted 3 read-only `os_crypt_async::Encryptor` forwarding lines added by Helium's new `helium/core/sync/provider/sync-client.patch` (#3207), matching `sync_client.cc` and `private_sync_coordinator.{h,cc}` (45 skips guarded, 421 applied patches, 315 Helium sources, 35 allowlisted hits).
- **Retired & updated patches.**
  - `chromium-ardia-container-partitions.patch`: retired the `content/browser/browsing_instance.cc` hunk after upstream Helium `#3232` added the equivalent `is_fixed_storage_partition()` check directly in `patches/brave/containers/core.patch`.
  - `chromium-linux-companion-browsers.patch`: refreshed `BrowserView::ProcessFullscreen` context for Chromium `159.0.8154.112`'s added `!browser_widget_ || browser_widget_->IsClosed() || browser_->IsDeleteScheduled()` guard.
  - Refreshed shifted `browser_view.cc` hunk offsets across 4 Linux/Windows patches (`chromium-linux-companion-browsers.patch`, `chromium-linux-frameless-utility-windows.patch`, `chromium-linux-shell-above-input.patch`, `chromium-linux-window-minimum-size.patch`) via `series-zero-fuzz.py --platform all --refresh-offsets` against fresh packed `series-base-159.0.8154.112-e90dedf85ec3` archives pinned in `scripts/engine/series-bases.tsv`, and verified the full Windows patch plan (145 patches) with zero fuzz.

### 0.23.1 → 0.23.3 (Chromium 159.0.8154.107, 2026-12-17)

Chromium security update (`159.0.8154.58` → `159.0.8154.107`, tag commit `2a7b1f031fc4`) through Helium `0.23.3` (`5c9af81ba70c`), `helium-macos 0.23.3.1` (`d6a2a06c2554`), `helium-linux 0.23.3.1` (`83f1451d2e01`), and `helium-windows 0.23.3.1` (`09d8303230ed`; all three platform submodules sit directly on `5c9af81ba70c`). What changed in Helium, and what we did:

- **Step 3 (`03-helium.py`).** Helium moved three skipped build patches into `helium/build/` (`use-system-python3`, `rbe-mac-linux-clang-wrapper`, `rbe-win-linux-workers`) and added glob destination patterns to `resources/helium_resources.txt` (`stub_lottie.json`, `stub.png`, #3147); `copy_resources` now expands globs safely inside the tree and fails on empty matches. New skips: `helium/core/containers/pins.patch` and `helium/ui/containers/tab-menus.patch`, which both depend on the skipped `helium/core/pins/*` series (Chrome Views tab-strip pins/menus Ardia never shows). Windows' guard allowlists `os_crypt_async::OSCryptAsync` / `Encryptor` usage in Helium's new `private_sync_coordinator.{h,cc}` and `helium/core/sync/provider/coordinator.patch` (read-only encryptor consumer, matching `sync_client.cc`). `helium-check-build.py` now also rejects `heliumconnectivitycheck.com`.
- **Retired & updated patches.**
  - `chromium-helium-branding.patch`: retired 5 obsolete file hunks (`chrome_autocomplete_provider_client.cc`, `profile_io_data.cc`, `browser_web_contents_delegate.cc`, `url_schemes.cc`, `render_thread_impl.cc`) superseded by Helium `#3153` (which stopped registering `helium:` as a URL scheme); added `chrome_autocomplete_scheme_classifier.cc` and refreshed `browser_navigator.cc`, `builtin_provider.cc`, `url_fixer.cc`, and `url_formatter.cc` for `#3153`'s remaining alias handling; neutralized `kHeliumConnectivityCheckURL` (`heliumconnectivitycheck.com` → `services-disabled.qjz9zk/connectivitycheck`), renamed Helium → Ardia in `schema.cc` changelog entries 2 and 3, and refreshed `chrome_web_ui_configs.cc` after `#3147`.
  - `chromium-captive-portal.patch`: reverted Helium's `helium/core/connectivity-check.patch` wiring in `components/captive_portal/content/{BUILD.gn,captive_portal_service.{h,cc}}` back to `embedder_support::kAlternateErrorPagesEnabled` and `CaptivePortalDetector::kDefaultURL` (`gstatic.com/generate_204`) so captive portal detection keeps working with Helium services disabled.
  - `chromium-helium-onboarding-off.patch`: refreshed `chrome/chrome_paks.gni` context after `#3147` removed `default_browser_modal_resources.pak`.
  - `chromium-helium-web-push-off.patch`: updated `ShouldAccessPushService` (`HasAcceptedSchema(prefs, 3)`) and `helium_services_helpers.h` context after `#3192`/`#3197`.
  - `chromium-win-autoplay-policy.patch`: refreshed `render_frame_host_impl.cc` context after Chromium `159.0.8154.107` added `kMhtmlDataOnlySchemeSpecificFactories`.
  - Upstream Helium `#3114` (`c6fb553d`) now includes the uBlock CNAME DNS lookup prefetch (superseding the engine-side patch in PR #9821).
- **Series bases & zero-fuzz.** Packed fresh macOS (`arm64`) and Linux (`x64`) series bases from Chromium `159.0.8154.107` (`2a7b1f031fc4`) + the 6 DEPS checkouts + pinned Helium `0.23.3` / `0.23.3.1` via `run-step3.py`, `run-capture.py`, `04-series.sh`, and `series-base-pack.py pack`; refreshed shifted hunk offsets with `series-zero-fuzz.py --platform all --refresh-offsets` so every step applies with zero fuzz and every hunk lands exactly on at least one platform, and verified the full Windows patch plan (`series` win lines + all 20 `series-win` patches).

### 0.22.6 → 0.23.1 (Chromium 159.0.8154.58, 2026-12-10)

A new Chromium milestone, through Helium 0.23.1, helium-macos 0.23.1.1, helium-linux 0.23.1.1 and helium-windows
0.23.1.1 (all three submodules sit exactly on the 0.23.1 tag, `42bc655`). Chromium's tag `159.0.8154.58` is
`dddaafb376ca`. What changed in Helium, and what we did:

- **Helium's layout.** helium-chromium moved every file Helium authors out of its patches into a `chromium/` directory
  that its `patches.py` copies into the tree before the series (310 files; the 3 under `third_party/ublock/` stay out
  with the omitted downloads), and moved every platform's patches into its own series: ungoogled-chromium's
  `macos/` and `windows/` patches in the middle, `helium/{macos,linux,windows}/` at the end. helium-macos keeps only
  `sparkle-sources`, helium-windows four WinSparkle patches and a clang backport, helium-linux no series at all.
  Helium applies the whole series on every platform, and its platform patches build on each other
  (`honor-swiftshader-buildflag` on `respect-swiftshader-buildflag`), so step 3 now copies `chromium/` and applies
  the whole series everywhere, with one skip list; skips of a platform repository's own series stay per repository.
  Each tree gains the other platforms' patches Helium ships on it, guarded to their own platform in code. Helium's sources of the skipped features (Sparkle, WinSparkle, the Widevine consent) aren't copied, and the guard scans every source it does copy. The
  `helium.desktop` fix-up runs on every platform, and Windows' guard allowlists the Mac keychain patch's `os_crypt`
  lines (all inside `IS_MAC`). Linux no longer gets ungoogled's `portablelinux/use-oauth2-client-switches-as-default`,
  which Helium dropped.
- **Skips.** New: Helium's Widevine consent (`drm-consent` with its Settings, page info and prompt patches), which
  hides Widevine from every page until a consent pref and a site permission allow it; `disable-payment-apis`, which
  turns off the Payment Request API and Secure Payment Confirmation; `sparkle-sources` and
  `winsparkle-no-autolink` (Sparkle sources Ardia never downloads). Gone from Helium: `migrate-legacy-pins`. Taken as
  Helium ships them: `disable-google-features`, `remove-dead-web-apis`,
  `disable-top-chrome-webui-preload`, `widevine-vmp` (inert without CDM host verification), `ublock-selector-tokens`,
  `compact-profile-menu` and `disable-depot-tools-telemetry`. Helium removed its QUIC v2 flag, its sync vault and
  provider patches and its upstream V8 and CRLSet fixes (in 159). The guard passes with the reviewed hits on every
  platform (mac: 39 skips, 395 applied patches, 4 hits; Linux: 38, 395, 4; Windows: 42 skips, 396 applied, 15 hits).
- **Our series.** Two patches left: `chromium-mac-secure-input-window-focus` (159 has upstream 998a3a35) and
  `chromium-remoting-dialog-without-browser-view` (159 has no media remoting dialog). Remade for 159:
  `chromium-helium-branding` (the services row is in `privacy_page.html.ts`; the omnibox's `helium://` copy moved
  into `GetUrlForCopyOfUnmodifiedText`), both flag-branding halves (the two flag headers are now the same on every
  platform, Linux's middle-click paste entry included), `chromium-autofill-address-bubble-window` (the save-card
  handler lookup moved into `AutofillBubbleControllerBase`, which already returns null without a browser; only the
  `DoShowBubble` check stays), `chromium-side-panel-hook` (the organizer panel branches are gone),
  `chromium-mac-async-root-frame-sink-teardown` (the Mac branch sits before 159's own Ozone one),
  `chromium-temporary-tab-restore-hook`, `chromium-ungoogled-disable-missing-key-warning`, `chromium-linux-branding`
  (the desktop name moved to `base/version_info/nix/version_extra_utils.cc`), `chromium-linux-devtools-authority`,
  `chromium-linux-companion-browsers`, `chromium-linux-wayland-cursor-fallback` and `chromium-linux-wayland-hosted-pages`;
  the rest needed context only. On Windows `chromium-win-install-names`, `chromium-win-webui-user-data-dir`,
  `chromium-win-autoplay-policy` and `chromium-win-hosted-theme-change` were remade, and `series_win.py`'s
  already-applied check now needs exact context: with `patch`'s default fuzz it took
  `chromium-helium-behavior-switches-off`, which only removes rows between look-alike rows, as applied and left it out.
- **Series bases** were packed from fresh trees on `mini2`: Chromium `159.0.8154.58` with the DEPS checkouts Helium's
  and our patches touch (`angle`, `boringssl`, `dawn`, `devtools-frontend`, `search_engines_data`, `depot_tools`) at
  their DEPS revisions, the pinned Helium checkouts, `run-step3.py`, `run-capture.py`, `04-series.sh`, then
  `series-base-pack.py pack`. Engine CI leaves a pull request that changes the pins out of its builds (a new tree
  generation), so every platform's tree is reseeded with Engine seed after the merge.

### 0.22.2 → 0.22.4 (Chromium 158.0.8127.88, 2026-11-24)

A Chromium patch release, through Helium 0.22.4, helium-macos 0.22.4.1 (pinned by commit, `0b5bf12`, before its tag was
published), helium-linux 0.22.4.1 and helium-windows 0.22.4.1. Chromium's only security fix is CVE-2026-134401
(`4338319`, "Disable VariationsService HTTP fallback by default"), which never ran in Ardia: Helium's
`bromite/disable-fetching-field-trials` makes `IsFetchingEnabled()` return `false`, so no seed fetch is made and none
falls back to HTTP. It also brings the Variations seed key rotation (`b7c78a3`) and `884ba9c`, which reads File System
Access handles that sites stored in IndexedDB before 158. What changed in Helium, and what we did:

- **Series.** helium-chromium added `helium/core/add-cache-encryption-flag` (an `enable-cache-encryption` switch and
  chrome://flags entry, off by default), `helium/core/pins/persistent-pins-pref` and `helium/ui/drag-to-pin` (pin and
  unpin by dragging in Chrome's own tab strip), and removed `helium/core/sync/provider/repository` (its sync moved to
  prefs). helium-macos folded `rebel/macos/sparkle-integration` and `helium/macos/updater/fixup-sparkle-glue` into one
  `helium/macos/updater/sparkle-glue`, and moved `helium/macos/updater/disable-default-updater`'s change (the help page's
  updater falls back to `version_updater_basic.cc`) into `sparkle2-integration`; both stay skipped. helium-linux's and
  helium-windows' series are unchanged. `deps.ini` moves uBlock Origin to 1.77.0, which we omit; `flags.gn` is unchanged.
- **Skips.** `SKIP` swaps the three old Sparkle patches for `sparkle-glue` (its only shared file with an applied patch,
  `chrome_command_ids.h`, is a separate hunk of `native-translation-context-option`) and adds `persistent-pins-pref`: it
  edits `helium_pins_service.cc` and the other files only the skipped pins patches create, and nothing later in the
  series refers to its pref. `drag-to-pin` is skipped too: its `helium_pins_drag_util.cc` calls
  `TabStripModel::SetTabsPinned`, which only the skipped `sync-splits` makes public, so the engine didn't compile with
  it (the first Mac build stopped there). It is a leaf: no later patch of helium-chromium, helium-macos or helium-linux
  touches its nine files, and it changes only Chrome's own tab strip, which ArdiaCore never shows. The `guard` stage
  passes on both platforms with the same reviewed hits (mac: 23 skips, 371 applied patches, 4 hits; linux: 19 skips,
  360 applied patches, 3 hits).
- **Pins.** `upstream-pins.mjs --check` now lets `prebuilt.json`'s `chromium` lag the pins (never lead them): the
  published Windows engine is still 158.0.8127.36 until one is built from these pins.
- **Patches.** `chromium-helium-branding-mac.patch` is remade for `add-cache-encryption-flag`, which adds a switch to
  `helium_flag_choices.h` and an entry to `helium_flag_entries.h`; the new entry's text says Ardia flag. The rest of the
  series applies to a .88 tree unchanged.
- **Mac build** (2026-11-26, `mbp2`, a second tree in `~/chromium-build-158-88` beside the live 158.0.8127.36 one):
  step 1 6 min (deps cloned fresh), step 3 2 min 49 s, then 1 h 54 min to the `drag-to-pin` compile error. Step 3 ran
  again on the reset tree with `out/` kept, and the rebuild took 1 h 11 min (17,000 steps; the reset gave the files
  Helium changes and our series reverts new mtimes, so protoc and everything generated from protos rebuilt).
  `helium-check-build.py` passes. Published: Mac engine `engine-659b17962c65` and the mac/arm64 series base; the app
  built on it shows 158.0.8127.88 in chrome://version and loads pages.
- **`series.py apply` can skip a patch that isn't applied.** Its "already applied" test falls back to `patch -R` with
  patch's default fuzz, and a patch that only deletes lines (`chromium-helium-behavior-switches-off`) passes it on a
  tree without it. `series.py check` catches the difference; on this tree the patch went in with `git apply`.

### 0.21.1 → 0.21.2 (Chromium 157.0.8103.50, 2026-11-12)

A Chromium patch release, through Helium 0.21.2 and helium-macos 0.21.2.1. What changed in Helium, and what we did:

- **Series.** Added `helium/core/omnibox-suggestions` and `helium/settings/omnibox-suggestions-settings`; removed
  `helium/settings/update-search-suggest-text` (folded into the new settings patch). They add two local profile prefs,
  `helium.omnibox.autocomplete.history_enabled` and `…bookmark_enabled` (both on by default), that Chrome's own
  autocomplete providers check, and an "Address bar" section in chrome://settings/search with those toggles. No host,
  no network change. Ardia's command bar doesn't use Chrome's autocomplete, so the prefs change nothing in the app.
  helium-macos only bumped its pin. `flags.gn`, `flags.macos.gn`, `deps.ini` and the resources are unchanged.
- **Skips and guards.** Every `SKIP` entry is still in the series and still a leaf; the `guard` stage finds the same
  four reviewed hits; 354 patches applied with no fuzz and 14 skipped; `domsub-keep-store.txt` keeps the same 16 store
  files.
- **Our series.** Every patch and both layers applied strictly, unchanged; `series.py check` reproduces all 298
  touched paths.
- **Build.** `out/` was kept (a patch release in the same milestone): 55,800 steps, about 2 h 15 min, most of it
  recompiling for the new PGO profile; no compile errors. `helium-check-build.py` passes with the same 9 resources
  naming Helium.
- **Checked in a hidden instance.** chrome://version and `/json/version` say 157.0.8103.50; a page loads; uBlock
  blocks Google's ad script; chrome://settings/privacy shows no Helium text; chrome://settings/search shows the new
  section branded Ardia ("Ardia sends what you type…"); Quit exits cleanly with no crash report.

### 0.20.3 → 0.21.1 (Chromium 157.0.8103.38, 2026-11-09)

A new Chromium milestone, through Helium 0.21.1 and helium-macos 0.21.1.1. What changed in Helium, and what we did:

- **Series.** Removed: `upstream-fixes/wasm-interpreter-fixes` (V8 157 reads the memory size with `memory_size(0)`
  itself, and `DeclaresLocals` is gone from the scope iterator), ungoogled's `disable-tos-dialog` (it only flipped
  Linux's `eula_required`; Chromium 157 defaults it to false outside Chrome branding, and the Mac never had a ToS
  dialog) and `helium/core/prefer-https-by-default` (Chromium 157 turns `HttpsFirstBalancedModeAutoEnable` on
  itself, so HTTPS-First's balanced mode stays the default). Added: `helium/core/disable-actions-for-browser-commands`,
  which turns `kUseActionsForBrowserCommands` back off (157 turns it on). With it off, `BrowserCommandController`
  makes the classic `CommandUpdaterImpl`, as on 156, so `chrome::ExecuteCommand` from ArdiaCore's command
  dispatcher, context menus and tab commands takes the path it always has; on, it would build a
  `CommandActionUpdater` over `BrowserActions`, which ArdiaCore's browsers don't drive. The rest is Helium's refresh
  for 157 (its settings, layout and new tab page work, which only Chrome's own `BrowserView` shows) and a longer
  domain substitution list. helium-macos only refreshed context. `flags.gn` and `flags.macos.gn` are unchanged,
  `deps.ini` only bumps Helium's uBlock Origin (never fetched), and no patch adds a host.
- **Skips and guards.** Every `SKIP` entry is still in the series and still a leaf, the `guard` stage finds the same
  four reviewed hits, `domsub-keep-store.txt` keeps the same 16 store files, and both resource lists copy 56 files.
- **Our series.** Fourteen patches no longer applied strictly. Context only: `chromium-side-panel-hook`,
  `chromium-component-updater-security-only`, `chromium-extension-omaha-attributes`, `chromium-extension-window-hidden`,
  `chromium-helium-ublock-off`, `chromium-video-super-resolution` (`Display`'s `visible_` is a `DisplayVisibility`
  now), `chromium-temporary-tab-restore-hook` (`BrowserClosing` returns the new entry's id) and
  `chromium-helium-onboarding-off`. Rewritten for 157: `chromium-helium-branding` and
  `chromium-helium-services-page-off` (Settings' privacy page is Lit now: the services row is an `@click` binding and
  its handler is `protected`), `chromium-media-access-hook` and `chromium-thaw-live-connections` (157's
  `CHECK_CURRENTLY_ON` and plain `CHECK`s where 156 had `DCHECK`s and `NotFatalUntil`),
  `chromium-hidden-window-current-window` (`GetCurrentWindowController` tolerates a controller without a
  `BrowserWindowInterface`; the hook asks only when there is one) and `chromium-extension-tab-move-closing-window`
  (157 moved the tab move and its validation out of `tabs_api.cc` into `tabs_util.cc`, shared by `tabs.move` and
  `windows.create`; both checks now live in `tabs_util::MoveTabToWindow` and `ValidateTabForMove`, and
  `tabs_util.cc` joined the series base).
- **Hooks.** In `engine/ardiacore/apply.sh`, the Clear Browsing Data hook follows the code into 157's
  `NotifyBrowserViewCustomEvent` helper, and the external protocol dialog hook's anchor is 157's
  `CHECK(web_contents, …)`. `engine/chromium/apply.sh` applied unchanged.
- **GN.** Chromium 157 deleted the `//chrome/browser/ui:ui` monolith (its sources are split into leaf targets under
  `//chrome/browser`), so `//ardia/core` and `//chrome/browser/ardia` drop that dependency; both already depend on
  `//chrome/browser`.
- **What the compiler found.** `chromium-cef-carryover-mac`'s child-modal focus hunk takes `const auto&`: 157's
  `child_windows_` holds `raw_ptr`. `engine/ardiacore/apply.sh`'s `ChromeMainDelegate` hook: 157 moved
  `InitializeCrashKeys()` alone into `BasicStartupComplete`, so the old gate, which ran from it to the next renderer
  `#endif`, swallowed 157's new `command_line` there; it is now a plain `if (!g_ardia_embedder)` around that call, and
  the old gate starts at `ChromeCrashReporterClient::Create()` in `PreSandboxStartup` and covers the same crash
  reporter and data dir setup as on 156. ArdiaCore: `ACBrowserWindow` loses `MaybeShowProfileSwitchIPH()` and
  `MaybeShowSupervisedUserProfileSignInIPH()`, gone from `BrowserWindow`. `//chrome/browser/ardia`:
  `CredentialUIEntry::password` is a `PasswordString` now, so `ac_passwords.cc` copies the value out, clears the
  field (which `chromium-password-string-erase` zeroes) and zeroes its copy; `ac_cli_token_policy_web_targets.cc`
  asks `HasWebUIBindings` and `ProcessMap::Contains` with a `ChildProcessId`.
- **Build.** The first build compiled for 2 h 24 min (official, ThinLTO, PGO; the Metal Toolchain was already
  installed) and stopped on those five files; the rebuild with them fixed linked the framework in 11 min.
  `helium-check-build.py` passes, with the same 9 resources still naming Helium as 156's framework.
- **Checked in a hidden instance.** chrome://version and `/json/version` say 157.0.8103.38; a new tab loads a page and
  switching tabs shows one page and hides the other; our uBlock Origin blocks an ad request and replaces Google's ad
  script with its stand-in; Settings › Privacy has no Helium services row and its services route shows no page; no
  first-run, onboarding or ToS page opens; Save Page reaches Chrome's save panel through `chrome::ExecuteCommand`
  (the browser command path `disable-actions-for-browser-commands` keeps); a whole session's net log names no Helium
  host; Quit exits cleanly.

### 0.20.1 → 0.20.3 (Chromium 156.0.8078.79, 2026-10-31)

Two Chromium patch releases (156.0.8078.73 and .79, Chrome's stable updates of 2026-10-28 and 2026-10-29). What changed
in Helium, and what we did:

- **Series.** Both series are unchanged: the same 369 patches in the same order (355 applied, 14 skipped); `flags.gn`, `deps.ini` and the resources are unchanged. Helium
  refreshed context for each Chromium release, and reworked its native !bangs loading (a shared cache per URL, a retry
  with backoff, nothing fetched while the pref is off). helium-macos only refreshed context.
- **Skips and guards.** Every `SKIP` entry is still in the series and still a leaf, the `guard` stage finds the same
  four reviewed hits, `domsub-keep-store.txt` keeps the same 16 store files, and both resource lists copy 56 files.
- **Our series.** Every patch and both layers applied, but two needed work. `chromium-helium-bangs-off`: `LoadBangs` is
  rewritten for the new loader and answers with an empty catalogue before any fetch or retry. `chromium-extension-omaha-attributes`
  applied and then failed to compile: ungoogled's `fix-building-without-safebrowsing` now also deletes
  `UpdateService::OnCrxStateChange`'s `should_perform_action_on_omaha_attributes`, so the patch declares it and sets it
  for up-to-date and update-found results again, as Chromium does.
- **Toolchain.** Xcode 27.2 ships without the Metal Toolchain, which ANGLE's Metal shaders need: the first build failed
  with "cannot execute tool 'metal'" until `xcodebuild -downloadComponent MetalToolchain` installed it (840 MB, once per
  Xcode).

### 0.19.4 → 0.20.1 (Chromium 156.0.8078.47, 2026-10-25)

What changed in Helium, and what we did:

- **Series.** Added: `upstream-fixes/wasm-interpreter-fixes` (V8's Wasm interpreter on 156) and ungoogled's
  `add-flag-to-hide-window-buttons` (a chrome://flags switch, off by default, for Chrome's own browser windows).
  Removed: `upstream-fixes/tab-restore-live-tabs` (in Chromium 156 now) and `helium/core/enable-bookmark-bar-settings`.
  The rest is Helium's context refresh for 156 and its tab layout and zen mode work, which only Chrome's own
  `BrowserView` shows. helium-macos only refreshed context. `flags.gn`, `flags.macos.gn`, `deps.ini` and the resources
  are unchanged, and no patch adds a host, a service or a network call.
- **Skips and guards.** Every `SKIP` entry is still in the series and still a leaf; the `guard` stage finds the same
  four reviewed hits, so `GUARD_ALLOWED` is unchanged. `domsub-keep-store.txt` keeps the same 16 store files, and
  `ardia_resources.txt` and Helium's resource list copy the same 56 files.
- **Proxy flags.** ungoogled's `add-flags-for-existing-switches` already had Proxy server and Proxy bypass list
  flags in 0.19.4 (0.20.1 only moved their context). On a real profile ArdiaCore drops `--proxy-server`
  after chrome://flags apply, so they never did anything; the branding patch now takes both flags out.
- **Step 3.** The `patches` stage counted Chromium's own empty `third_party/search_engines_data/resources_internal`
  (a gitlink every checkout has) as an omitted download; only a file or a directory with something in it counts now
  (4309c156).
- **Our series.** Context refreshed in `chromium-helium-branding` (the crash product), `chromium-helium-services-page-off`
  (`router.ts`) and `chromium-devtools-control-token`, whose token mode now refuses an Origin before 156's new
  same-origin acceptance. Rewritten for 156: `chromium-autofill-address-bubble-window` (156 `CHECK`s the save-card
  bubble's handler; we return instead), `chromium-window-hosted` (`UnloadController` is a state machine; the hook
  asks `is_attempting_to_close_browser()`), `chromium-thaw-live-connections` (156 gates periodic unfreezing on
  `IsPeriodicUnfreezingActive()`) and `chromium-video-super-resolution` (`SwapFrameData` carries a `gfx::FrameData`,
  so the flag goes straight into it; `direct_renderer.h` and `skia_renderer.cc` are no longer touched).
- **Hooks.** Chromium 156 polls the Mac Bluetooth adapter on the UI thread again (no `OnBackgroundPollComplete`), so
  `engine/ardiacore/apply.sh`'s on-demand polling hook wraps the synchronous `PollAdapter`. Because that poll now
  runs inside `LazyInitialize`, before `StartScanWithFilter` starts discovery, it sees no discovery and stops; so a
  scan that starts asks for the next poll itself (`PollAdapterOnDemand` after `AdapterDiscoveringChanged`), and the
  500 ms loop runs again for as long as discovery does.
- **ArdiaCore.** `ACBrowserWindow` answers 156's new `BrowserWindow::GetPinnedToolbarActions()` with null (no toolbar),
  and `WindowHost`'s close calls `UnloadController`'s renamed `RunBeforeUnloadForShutdown()` and
  `ResetBeforeUnloadForShutdown()` (155's `TryToCloseWindow()` and `ResetTryToCloseWindow()`); `ACBrowserWindow::Close()`
  then reaches `HandleBeforeClose()`'s confirmed-shutdown branch, as Chrome's `BrowserCloseManager` does.

### Licence and source

Helium's patches are GPL-3.0, so the engine framework built from them, and Ardia as distributed, is GPL-3.0. Our own
files stay Apache-2.0. Our patches that change Helium's code say so in their `SPDX-License-Identifier: GPL-3.0-only`
header; the ones carried from ungoogled-chromium keep `BSD-3-Clause`.

Every release links its Corresponding Source: the repo at its tag, plus `ArdiaCore-<tree>-source.tar.xz`, which
`scripts/release.sh` packs with `scripts/engine-source.sh` for each new engine. It holds Helium's two tags, the
onboarding and uBlock Origin versions Helium's `deps.ini` pins, and where Chromium's tag and source tarball are.
chrome://credits keeps Helium's entry (`third_party/helium`). Helium's name appears nowhere else in the UI.

## Tab capture

A page that calls
`getUserMedia({video: {mandatory: {chromeMediaSource: "desktop", chromeMediaSourceId: id}}})`
captures the tab behind `id`; Chromium's `DesktopMediaID::Parse` already understands the id. Asking
for `audio: {mandatory: {chromeMediaSource: "desktop"}}` gets that tab's audio instead of system
audio. Capturing reads Chromium's own compositor frames, so macOS asks for no Screen Recording
permission.

In the app:

- The WebView method `mediaCaptureSourceId()` returns the id.
- The share picker answers a `displayMediaRequest` with that id and whether to share audio, and the page
  script asks for desktop audio when the answer says so.
- What audio the picker offers follows Chrome's picker: tab audio (checked by default), system audio for a
  screen, and for a window system audio, or the app's own audio when the page asks `windowAudio: "window"`
  (both unchecked by default). `systemAudio: "exclude"` hides a screen's checkbox and `windowAudio: "exclude"` a window's; neither
  touches the other, as in the spec and Chromium, so a window can offer system audio while `systemAudio` is "exclude". System
  audio needs Core Audio taps (macOS 14.2+, `DesktopMediaPickerController::IsSystemAudioCaptureSupported`), app
  audio also `kApplicationAudioCaptureMac` (`media::IsApplicationLoopbackCaptureSupported`); the engine reports
  both (`ArdiaCoreEngine.desktopCaptureAudio`). macOS asks for System Audio Recording the first time
  (`NSAudioCaptureUsageDescription`).
- The answer lets one getUserMedia request of the asking frame, within 15 s, capture exactly the picked
  source (`ac_desktop_capture.mm`), with the audio it was granted: `audio_share` for a tab or screen, and a
  window's `window_audio_type` (`chromium-desktop-capture-window-audio.patch` lets Chrome's handler pass that
  on). Anything else is refused: the page script runs in the page's world, so the page decides what
  getUserMedia asks for, and audio it wasn't granted never reaches it.
- Desktop getUserMedia without a picked source is refused outright, with no prompt (as in Chrome, where
  only `getDisplayMedia` and its picker capture the screen). Only camera and microphone get a permission
  prompt.

Verified in the app: a "Tab" track at 1558×1080 delivering frames, plus a "Tab Audio" track.

## CEF's 117 patches

What became of each patch in CEF 154's `patch/patches` (branch 8037) when CEF left the tree. "Dropped" means
ArdiaCore doesn't need it: it serves a platform we don't ship, off-screen rendering (OSR), CEF's Alloy runtime, CEF's
own API, Views or build, or crash upload.

| Patch | Now |
|---|---|
| `angle_commit_config` | dropped (CEF source tarballs) |
| `base_command_line_1872` | dropped (CEF API: lower-case switch names) |
| `base_logging_3951` | dropped (Windows bootstrap) |
| `base_rand_util_lazy_seed` | dropped (Windows DCHECK builds) |
| `base_test_4396276` | dropped (CEF's test binaries) |
| `base_thread_pool_5548577` | dropped (CEF's multi-threaded message loop; Windows/Linux only) |
| `blink_ax_viewport_collapse` | dropped (CEF API: accessibility tree collapse) |
| `blink_web_element_4200240` | dropped (CEF API) |
| `blink_window_size_3714` | dropped (CEF's Document PiP options) |
| `browser_scheduler` | dropped (multi-threaded message loop shutdown) |
| `browser_security_policy_1081397` | dropped (CEF's custom schemes) |
| `chrome_autofill_bubble_3796` | folded (`chromium-autofill-address-bubble-window`) |
| `chrome_browser` | dropped (CEF build) |
| `chrome_browser_browser` | hook (H1, H2); folded (`chromium-tab-strip-colors-without-active-tab` and `chromium-private-profile-browser-lifetime`) |
| `chrome_browser_content_settings` | dropped (a `NOTREACHED` only CEF's tests hit) |
| `chrome_browser_context_menus` | dropped (H4 is `ACContextMenu::Show()`) |
| `chrome_browser_devtools_osr` | dropped (OSR) |
| `chrome_browser_dialogs_jsmodal` | dropped (Alloy, OSR) |
| `chrome_browser_dialogs_misc` | dropped (OSR; CEF's toolbar-less extension dialog anchor) |
| `chrome_browser_dialogs_native` | dropped (CEF API: file dialog interception) |
| `chrome_browser_dialogs_widget` | dropped (OSR dialog parents, CEF Views) |
| `chrome_browser_download` | dropped (CEF API: download delegate) |
| `chrome_browser_extensions` | dropped (Alloy tabs API, CEF's PDF viewer delegate) |
| `chrome_browser_extensions_background` | folded (`chromium-browser-tests-without-background-mode-mac` and `chromium-browser-tests-without-background-mode-linux-win`: `gn gen` asserts without it, given `enable_background_mode=false`) |
| `chrome_browser_frame_mac` | dropped (CEF Views) |
| `chrome_browser_metrics_tpm_476896967` | dropped (a Windows TPM driver crash) |
| `chrome_browser_permission_prompt` | hook (H3) |
| `chrome_browser_policy` | dropped (CEF API: policy configuration) |
| `chrome_browser_printing_oop_osr` | dropped (OSR) |
| `chrome_browser_privacy_1119417` | dropped (CEF build; Windows/Linux) |
| `chrome_browser_profile_menu` | dropped (Chrome's profile menu, which ArdiaCore never shows) |
| `chrome_browser_profiles` | dropped (CEF's incognito request contexts) |
| `chrome_browser_safe_browsing` | dropped (component build) |
| `chrome_browser_startup` | dropped (CEF API: process singleton) |
| `chrome_browser_task_manager` | dropped (multi-threaded message loop shutdown) |
| `chrome_browser_views_dangling_rawptr` | dropped (Chrome's toolbar, which ArdiaCore never shows) |
| `chrome_browser_webui_license` | dropped (CEF's chrome://license) |
| `chrome_browser_webui_version` | dropped (CEF's chrome://version) |
| `chrome_common_logging` | dropped (CEF build: logging on in Release) |
| `chrome_plugins` | dropped (CEF API) |
| `chrome_renderer` | dropped (CEF build) |
| `chrome_renderer_print_preview` | dropped (CEF API: per-frame print preview) |
| `chrome_runtime` | hook (H5, H6); its `ConfigureNetworkContextParams` `bool` return and `CleanupOnUIThread` dropped |
| `chrome_runtime_views` | dropped (CEF Views) |
| `color_provider_manager_3610` | dropped (CEF Views) |
| `component_build` | dropped (component build) |
| `component_updater_4087` | dropped (CEF API: component updater) |
| `components_gcm_disable` | dropped (ungoogled's `disable-gcm` now applies in full) |
| `config_3892` | dropped (CEF API: preferences and variations) |
| `content_2015` | dropped (ArdiaCore's `ConfigureNetworkContextParams` is `void` again) |
| `content_main_654986` | dropped (CEF's split `ContentMain`; ArdiaCore starts through `ChromeMain`) |
| `content_throttle_registry` | dropped (CEF API) |
| `crashpad_1995` | dropped (CEF's crash reporting; crashpad stays off) |
| `crashpad_tp_1995` | dropped (crash upload) |
| `dawn_dxil_redist` | dropped (Windows) |
| `devtools_ai_assistance_skills` | dropped (CEF build: DevTools' AI assistance bundle) |
| `embedder_product_override` | dropped (CEF API: User-Agent product) |
| `gn_config` | dropped (CEF build) |
| `gritsettings` | dropped (CEF build) |
| `libxml_visibility` | dropped (CEF build) |
| `light_mode_3534` | dropped (CEF's force-light/dark mode switches) |
| `linux_assets_path_1936` | dropped (Linux) |
| `linux_atk_1123214` | dropped (Linux) |
| `linux_chrome_widevine_3149` | dropped (Linux) |
| `linux_glib_deprecated_volatile` | dropped (Linux) |
| `linux_gtk_theme_3610` | dropped (Linux) |
| `linux_gwp_asan_3803` | dropped (Linux) |
| `linux_printing_context` | dropped (Linux) |
| `mac_chrome_locale_3623` | folded (`chromium-cef-carryover-mac`: only `LoadLocalState`'s ResourceBundle delegate, for H5); its Mac UI locale from Local State dropped (Chrome's own on the Mac: Cocoa's, the first of the app's `CFBundleLocalizations`, Chromium's desktop locales, that the Mac's preferred languages match; extensions get it through `chrome.i18n`) |
| `mac_event_observer_2539` | dropped (CEF's own `NSApplication`; ArdiaCore runs Chrome's) |
| `mac_fling_scheduler_2540` | dropped (OSR) |
| `mac_keyboard_conversion_1467329` | folded (`chromium-cef-carryover-mac`) |
| `mac_platform_style_bubble_893292` | folded (`chromium-cef-carryover-mac`: `kAdjustBubbleIfOffscreen`); its `profile_menu_view_base.cc` hunk dropped (Chrome's profile menu, which ArdiaCore never shows) |
| `mac_print_preview_modal` | folded (`chromium-cef-carryover-mac`: child-modal resize and focus); its Save as PDF file dialog policy dropped (`PdfPrinterHandler::SelectFile` already checks it) |
| `mac_render_widget_3680` | dropped (CEF Views: `acceptsFirstMouse`) |
| `message_loop` | dropped (Windows; multi-threaded message loop) |
| `metrics_system_profile` | dropped (multi-threaded message loop) |
| `mime_handler_view_guest_1565_2727` | dropped (OSR) |
| `mojo_connect_result_3664` | dropped (CEF API) |
| `net_cookie_flags` | dropped (CEF API: per-request cookies) |
| `net_test_server_3798752` | dropped (tests) |
| `net_url_request_3596` | dropped (CEF's custom schemes) |
| `osr_fling_2745` | dropped (OSR) |
| `osr_win_remove_keyed_mutex_2575` | dropped (Windows OSR) |
| `printing_context_2196` | dropped (Linux) |
| `raw_ptr_3239` | dropped (CEF's directory listing) |
| `renderer_host_1070713` | dropped (CEF API: background colour) |
| `renderer_host_aura` | dropped (Aura: Windows/Linux) |
| `resource_bundle_2512` | dropped (CEF's threading) |
| `rfh_navigation_4829483` | dropped (CEF's custom schemes and window callback) |
| `runhooks` | dropped (Windows toolchain) |
| `screen_1443650` | dropped (`Screen::*RectInWindow` has only Aura and Windows callers) |
| `services_network_2622` | dropped (CEF API: cookieable schemes) |
| `services_network_2718` | dropped (the `bool` `ConfigureNetworkContextParams`) |
| `set_resize_background_color` | dropped (CEF Views) |
| `tarball_deps` | dropped (CEF source tarballs) |
| `tarball_gclient` | dropped (CEF source tarballs) |
| `trace_event` | dropped (CEF's trace categories) |
| `ui_base_x11_util` | dropped (Linux) |
| `ui_dragdrop_355390` | dropped (Linux) |
| `ui_menu_model_3577` | dropped (CEF menus) |
| `ui_views_widget_type` | dropped (CEF Views; Linux) |
| `v8_build` | dropped (CEF build) |
| `views_1749_2102_3330` | dropped (CEF Views and menus) |
| `views_textfield_5399416` | dropped (CEF Views) |
| `views_widget` | dropped (CEF Views: external parents; mostly Windows/Linux) |
| `viz_capture_3826` | dropped (OSR) |
| `viz_osr_2575` | dropped (OSR) |
| `web_contents_1257_1565` | dropped (OSR, CEF API) |
| `webkit_move_pip` | dropped (CEF's Document PiP options) |
| `webkit_plugin_info_2015` | dropped (CEF API) |
| `win_app_icon_3606` | dropped (Windows) |
| `win_ax_platform_node` | dropped (Windows) |
| `win_sandbox_3210` | dropped (Windows) |
| `win_shell_dialogs_3294` | dropped (Windows) |
| `win_taskbar_decorator_3645` | dropped (Windows) |
| `win_taskbar_group_3641` | dropped (Windows) |

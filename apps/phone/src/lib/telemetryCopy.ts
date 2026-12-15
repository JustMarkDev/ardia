export const PHONE_SHARING_COPY = {
  toggle: "Share anonymous usage stats",
  summary: "How fast Ardia opens, rough counts of what you use, how often a page stops, and when Ardia itself stops unexpectedly. Never the sites you visit, anything you type or search, or what’s in your tabs.",
  whatsSent: "What’s Sent",
  footnote:
    "Off unless you turn it on. Sent to ardia.dev with a random ID made on this phone, and kept on our own servers. No third parties. Turning it off stops it at once and deletes anything waiting to be sent. This setting doesn’t sync.",
  onboardingNote: "Off unless you turn it on. Change it any time in Settings.",
} as const;

export type SentItem = { text: string; fields: readonly string[]; os?: "ios" | "android" };

export const PHONE_WHATS_SENT: { title: string; items: SentItem[] }[] = [
  {
    title: "With everything",
    items: [
      {
        text: "A random install ID, made on this phone the first time you turn sharing on and kept through updates. Nothing is sent with it while sharing is off",
        fields: ["distinct_id"],
      },
      { text: "A random ID for each time Ardia opens, so one session’s events can be read together, and a random ID for each event", fields: ["$session_id", "uuid"] },
      { text: "That it came from Ardia’s phone app, under the name ardia-phone, and which version of its reporting it uses", fields: ["app", "$app_name", "$lib", "$lib_version", "service.name"] },
      { text: "Android or iOS, and its version number", fields: ["platform", "$os", "$os_version", "os.type", "os.version"] },
      { text: "Ardia’s version number, and whether it’s a test build", fields: ["$app_version", "$environment", "service.version", "deployment.environment"] },
      { text: "Two flags asking our servers not to build a profile and not to work out a location from your connection", fields: ["$process_person_profile", "$geoip_disable"] },
      { text: "When it happened", fields: ["timestamp"] },
    ],
  },
  {
    title: "Usage",
    items: [
      { text: "When you turn sharing on: whether you did it in Settings or during setup", fields: ["sharing_turned_on", "source"] },
      {
        text: "Each launch, and whether Ardia has brought over the previous version’s tabs and history, started without them after it couldn’t, or had nothing to bring over, and how many tries failed before it opened. Never what it brought or why",
        fields: ["app_launched", "legacy_import", "legacy_import_failures", "look_mode"],
      },
      {
        text: "With each launch, the Appearance you chose: Glass or Classic, and Light, Dark, System or Match My Mac, and whether your Mac uses Glass or Classic",
        fields: ["interface_style", "mac_interface_style", "color_scheme"],
      },
      {
        text: "With each launch, your Picture in Picture settings: whether Automatic Picture in Picture, Keep playing in the background, the mini player and showing it in every space are on, and the skip length you chose",
        fields: ["auto_pip", "background_play", "mini_player", "mini_player_every_space", "media_skip_seconds"],
        os: "android",
      },
      {
        text: "With each launch, your Picture in Picture settings: whether the old Automatic Picture in Picture choice is on, whether Keep playing in the background, the mini player and showing it in every space are on, and the skip length you chose",
        fields: ["auto_pip", "background_play", "mini_player", "mini_player_every_space", "media_skip_seconds"],
        os: "ios",
      },
      {
        text: "With each launch, while sync is on a phone that can fill passwords: whether filling inside Ardia is turned on, and roughly how many synced passwords are ready to fill (none, up to 10, up to 100, up to 1,000, or more). Never which sites or usernames",
        fields: ["passwords_mirrored_bucket", "autofill_provider_enabled"],
      },
      {
        text: "With each launch, whether your color matches your Mac, is one of Ardia’s colors, or is a custom theme. Never which colors",
        fields: ["color_choice"],
      },
      {
        text: "With each launch, where this phone lets you change it, which of Ardia’s app icons you chose in Appearance, such as Plum or Plum, Paint",
        fields: ["setting_app_icon"],
      },
      {
        text: "With each launch, whether your theme keeps Ardia Light or Dark whatever you chose, while web pages keep your choice. Never which theme",
        fields: ["theme_fixed_scheme"],
      },
      {
        text: "With each launch, the best glass this phone can draw, not what each surface drew: the Liquid Glass lens, frosted glass, clear glass when the lens can’t be drawn, or no blur on Android, the system’s own glass, Classic, or none in Material You",
        fields: ["glass_render"],
      },
      {
        text: "With each launch, whether Page Border is on in Appearance and its corner radius in points. Both can be changed only on iPad, so other devices send the defaults",
        fields: ["page_border", "page_corner_radius"],
      },
      {
        text: "With each launch, where the Glass Clarity slider in Appearance sits, from Frosted to Clear, rounded to a tenth",
        fields: ["glass_clarity"],
      },
      {
        text: "On Android, with each launch, whether the Material You design was off, and with it on, whether Dynamic Colors used your wallpaper, Ardia used your custom color, or the phone gave no wallpaper palette and Ardia used its own",
        fields: ["material_colors"],
      },
      {
        text: "On Android, with each launch, how many text colors in your wallpaper palette Ardia had to darken or lighten because they were too close to the color behind them to read. Never the colors",
        fields: ["material_inks_fixed"],
      },
      {
        text: "With each launch, whether Ardia last left the screen normally, was still in front when it stopped (a crash, a forced quit or the system ending it), or there was nothing to compare, because this is the first launch or sharing was off then",
        fields: ["previous_session"],
      },
      {
        text: "When Ardia stopped unexpectedly while sharing was on: what kind of stop it was (an error in Ardia’s own code, a crash, a hang, running out of memory, using too much of the phone, the system ending it, or a watchdog timeout), its cause from a fixed list (the error type, like TypeError, never its message; the signal, like SIGSEGV; or the reason Android or iOS gave), whether Ardia was on screen, and roughly how long ago it was. Sent when Ardia next opens or comes back to the front once the phone has reported it, which can take up to a day, at most 10 per launch. Never what you were doing, which page was open, or any part of a crash log",
        fields: ["app_crashed", "kind", "reason", "foreground", "ago"],
      },
      {
        text: "In the same daily counts: how many errors in Ardia’s own code it recovered from without stopping. A count only, never the error",
        fields: ["js_errors"],
      },
      {
        text: "In the same daily counts: how many downloads were saved, how many stopped partway, and how many Ardia couldn’t start because of the kind of link. Counts only, never the file, its name or the site, and never from a private tab",
        fields: ["downloads_saved", "downloads_failed", "downloads_refused"],
      },
      {
        text: "How long Ardia took to open, from when the system started it to its first screen, and how much of that passed before its code began to run",
        fields: ["perf_launch", "launch_ms", "js_ms"],
      },
      {
        text: "On iPhone, how long Ardia took to show its first backdrop, from when the system started it",
        fields: ["perf_backdrop", "backdrop_ms"],
      },
      {
        text: "With Auto-Open Keyboard on, how long Ardia took to put its search tray up when it opened, from when the system started it",
        fields: ["perf_launch_tray", "tray_ms"],
      },
      {
        text: "When Ardia opens onto a page, how long it took from when the system started it until that page was drawn, and whether the page drew or its loading card gave up waiting. Times only, never the page",
        fields: ["perf_launch_page", "page_ms", "page_cover"],
      },
      {
        text: "Once each time Ardia opens, how long the first search panel took to open from your tap, and for the first search you typed, how long the first suggestions from your own tabs and history took to show and how long your search engine’s suggestions took, from the first letter. Times only, never what you typed, and never while browsing privately",
        fields: ["perf_search_open", "open_ms", "perf_search_suggest", "local_ms", "remote_ms"],
      },
      {
        text: "At most once a day, for the last day you used Ardia before today: how many tabs you opened, searches you made, pages you pinned to your Mac, tabs you sent to another device, pages whose page process ended, links from other apps Ardia gave up on because they took too long, and pages that reloaded by themselves when the phone came back online, failure screens taken down over a page whose load was never reported, how often the tab switcher opened before a page’s picture was ready, how often a tap on the tabs button had to copy the page right then because its picture wasn’t up to date, how often you opened a card while the tab switcher was still settling, how often you searched your tabs, how often you swiped to change spaces, how often you picked a space from its menu, how many tabs you moved to another space, how many pages you printed, how many you translated, how often a pinned site took you back to its tab after the page had moved on, how often + opened search on a new tab and how often you opened one of your space’s pinned sites from the tiles above it, how often you showed the tab switcher as a grid, how often you opened the tab switcher by swiping up on the bottom bar instead of tapping its tabs button, how often a back swipe closed a tab or a forward swipe reopened one, how often Back on a link another app had just opened closed its tab and put Ardia in the background, how often Archive or History took more than 0.4 seconds to show its list, how often Settings had to be built as it opened instead of waiting ready, on Android, how often you scrolled far enough in them to show older days, how often you swiped a long address in the search field to read the rest of it, how often you swiped up on the bottom bar and let go early so the page came back, how often you switched tabs by swiping the bottom bar sideways, whether the one-time hint about that swipe was shown on Android, how often the page stalled for more than a twentieth of a second while it shrank into the tab switcher, how often the bottom bar folded away as a page scrolled, and how often you opened a menu or a confirmation, counted apart for the phone’s own menus and the ones Ardia draws, never while browsing privately. Counts only, never which",
        fields: ["usage_counts", "tabs_opened", "searches", "pins_to_mac", "tabs_sent", "page_processes_gone", "links_given_up", "pages_reloaded_online", "failure_screens_unstuck", "find_opened_system", "find_opened_bar", "find_closed_bar", "spaces_swiped", "tray_hidden_rows_opened", "deck_pictures_late", "deck_pictures_at_press", "deck_opens_while_landing", "bar_taps_unanswered", "tray_back_swiped", "search_tabs_opened", "spaces_picked", "tabs_moved_to_space", "pages_printed", "pages_translated", "pinned_tabs_refound", "site_permissions_revoked", "card_opens_waited", "native_menus_opened", "drawn_menus_opened", "library_opened", "deck_grid_shown", "landscape_shown", "duo_layout_shown", "list_sheets_late", "settings_opened_cold", "list_pages_added", "search_reveals_late", "address_field_scrolled", "deck_bar_swipes", "tabs_swiped_closed", "tabs_swiped_reopened", "tabs_returned_to_app", "page_menu_tapped_away", "new_tab_search_opened", "new_tab_pins_opened", "deck_incognito_switches", "deck_bar_swipes_returned", "tabs_bar_swiped", "tab_swipe_hints_shown", "deck_pulls_hitched", "bottom_bar_collapses"],
      },
      {
        text: "Once per launch with sharing on: counts of moves into private storage, database schema updates, copies set aside, fresh databases opened after corruption, databases left untouched because a newer Ardia wrote them, and databases that could not be opened. Counts only, without file names or paths. Private browsing and demo sessions are excluded",
        fields: ["database_open", "location_migrations", "schema_migrations", "quarantines", "recovered", "newer", "unreadable"],
      },
      {
        text: "In the same daily counts, how many system links Ardia declined after receiving them, and how many unsigned Ardia links it received. Counts only, without addresses or search text. Private browsing and demo sessions are excluded",
        fields: ["system_links_rejected", "system_links_untrusted"],
      },
      {
        text: "In the same daily counts on iPhone: how many Share to Mac sends sync published, how often a send needed a retry, how many sends expired, and how many reached a delivery error that Ardia could report. Counts only, without links, titles, device names, Space names, or other text. Private browsing and demo mode are excluded",
        fields: ["share_sends_delivered", "share_sends_retried", "share_sends_expired", "share_sends_failed"],
        os: "ios",
      },
      {
        text: "In the same daily counts, on iPhone, how many pages Ardia added through Add to iPhone or opened through Open in Ardia from the share sheet. Private browsing and demo sessions are excluded. Counts only, without addresses or titles",
        fields: ["share_adds_ingested", "share_opens_ingested"],
        os: "ios",
      },
      {
        text: "In the same daily counts: how often Undo restored tabs after Close All, and how often Undo moved a tab back to its previous space. Counts only, never which tabs or spaces, and never while browsing privately",
        fields: ["close_all_undone", "move_to_space_undone"],
      },
      {
        text: "In the same daily counts, how often a touch finished the zoom early after you opened a tab from the tab switcher. A count only, without the tab, page or touch location. Private browsing is excluded",
        fields: ["deck_opens_finished_by_touch"],
      },
      {
        text: "In the same daily counts, how often you connected Google Drive sync, how often Ardia lost access, and how many records exceeded the sync size limit",
        fields: ["sync_drive_connected", "sync_drive_access_lost", "sync_drive_oversized_records"],
      },
      {
        text: "In the same daily counts on Android: how often an accessibility action invoked a touch-and-hold menu on a gesture control. A count only, never which control, its label or the page, and never while browsing privately",
        fields: ["accessibility_longpress_actions"],
        os: "android",
      },
      {
        text: "With the same daily counts: whether pages in Ardia are set up to use passkeys on this phone, which on Android means its Android System WebView lets Ardia hand a page’s passkey request on. It doesn’t say whether your password manager accepts it. Yes or no only, never which site or which passkey",
        fields: ["passkey_entitled"],
      },
      {
        text: "In the same daily counts: how often you opened Browse for Me, how many of its answers ChatGPT wrote, or the phone’s own model wrote (Apple Intelligence on iPhone, Gemini Nano on Android), how many asked you to continue with ChatGPT because the phone couldn’t use a model of its own and ChatGPT wasn’t connected, how many it couldn’t write, how often ChatGPT couldn’t answer, and how many searches skipped a page that pointed at your own network or device. Counts only, never what you searched for, which page or what the answer said",
        fields: ["browse_for_me_opened", "browse_answers_chatgpt", "browse_answers_on_device", "browse_answers_need_chatgpt", "browse_answers_failed", "browse_chatgpt_fallbacks", "browse_pages_refused"],
      },
      {
        text: "In the same daily counts: how many Browse for Me answers Talk to Me read aloud and how many of those you started by holding the phone to your ear, how often its voice finished downloading or failed to, how often it couldn’t speak, and on iPhone how often it couldn’t play through the speaker or earpiece. Counts only, never what it read",
        fields: ["talk_to_me_answers_read", "talk_to_me_ear_listens", "talk_to_me_voice_downloads", "talk_to_me_download_failed", "talk_to_me_failed", "talk_to_me_route_failed"],
      },
      {
        text: "In the same daily counts: how often you turned Incognito on with the eyes in the search panel, and on Android how often Ardia couldn’t turn Incognito on because the phone’s Android System WebView is too old to keep Incognito pages separate. Counts only, never what you browsed",
        fields: ["tray_incognito_switches", "incognito_unavailable"],
      },
      {
        text: "In the same daily counts, on iPhone: how often you summarized a page by pinching in or from the page menu, how many summaries Apple Intelligence wrote on the phone or were the page’s own lines, how many it couldn’t write, and how often you shared a summary. Counts only, never which page or what the summary said",
        os: "ios",
        fields: ["page_summaries_pinched", "page_summaries_from_menu", "page_summaries_on_device", "page_summaries_excerpts", "page_summaries_failed", "page_summaries_shared"],
      },
      {
        text: "In the same daily counts, on Android: when a search answer or a page summary couldn’t use Gemini Nano, why: it was still downloading, its download stopped, Google doesn’t offer it to apps on this phone, it needed a Google AICore or system update, it didn’t start, or it started but couldn’t write. Counts only, never what you searched for or which page",
        fields: ["gemini_nano_downloading", "gemini_nano_not_offered", "gemini_nano_needs_update", "gemini_nano_errors", "gemini_nano_download_failed", "gemini_nano_write_failed"],
      },
      {
        text: "In the same daily counts: how often you tapped Paste and Go with a link or with text, and how often it found nothing to paste because you didn’t allow the paste or the clipboard had emptied. Never what you copied, and never while browsing privately",
        fields: ["paste_and_go_links", "paste_and_go_texts", "paste_and_go_unread"],
      },
      {
        text: "In the same daily counts, on Android: how often you opened Ardia from its Search, Voice Search and New Incognito Tab tiles in Quick Settings. Counts only",
        fields: ["search_tile_taps", "voice_tile_taps", "incognito_tile_taps"],
      },
      {
        text: "In the same daily counts: how often you tapped Archive or Spaces on the start page, the button that takes the place of Tabs when no tabs are open, and how often you tapped Spaces in the tab switcher’s bottom bar. Counts only, and never while browsing privately",
        fields: ["start_no_tabs_button_taps", "deck_spaces_button_taps"],
      },
      {
        text: "In the same daily counts, on Android: how often a page opened with Night Shade already knowing from an earlier visit whether that site is light or dark, how often it had to learn that on this visit, and how often a site had changed so what it knew was wrong. Counts only, never which site, and never while browsing privately",
        fields: ["night_shade_verdicts_reused", "night_shade_verdicts_learned", "night_shade_verdicts_corrected"],
      },
      {
        text: "In the same daily counts, on Android: how often a page color request was skipped while a menu, Reader, search, or another overlay covered the page, rejected after its layout changed, or produced no usable sample. Each request can add at most one count, even if Ardia retries it. Counts only, never the colors or page content, and never while browsing privately",
        fields: ["page_tone_samples_discarded"],
        os: "android",
      },
      {
        text: "In the same daily counts: how often a picture of a page for the tab switcher was thrown away because it came out as one flat color or the page was not on screen, and how often it had to come from the page engine instead of a copy of the screen; on Android, how often a page’s picture was taken again because you had scrolled the page while it was still loading, so switching back to the tab shows where you left it. Counts only, and never while browsing privately",
        fields: ["page_pictures_blank", "page_pictures_hidden", "page_pictures_webkit", "page_pictures_scrolled"],
      },
      {
        text: "In the same daily counts: how often Ardia couldn’t save your latest tab changes and told you it would keep trying, and how often the search panel opened before its suggestions were ready. Counts only, and never while browsing privately",
        fields: ["tab_writes_stalled", "search_opens_cold"],
      },
      {
        text: "In the same daily counts: how often you deleted a past search from the search suggestions. A count only, never what you searched for, and never while browsing privately",
        fields: ["searches_forgotten"],
      },
      {
        text: "In the same daily counts: how often Ardia read your history again to rebuild search suggestions, after a history change it couldn’t apply in place, such as deleting or clearing history, a visit arriving out of order, or a page title arriving late for an older visit. A count only, never what you visited",
        fields: ["history_rereads"],
      },
      {
        text: "In the same daily counts: how often the History list could not load results. A count only, never what you visited or searched for, and never while browsing privately",
        fields: ["history_load_failures"],
      },
      {
        text: "In the same daily counts, on Android with Material You: how often the tab switcher offered its Archive suggestion again when you came back from your Incognito tabs. Counts only",
        fields: ["archive_card_reoffers"],
      },
      {
        text: "In the same daily counts, on iPhone: how often a tab you swiped to kept its saved picture until a time limit instead of handing over to the page the moment it drew. Counts only, and never while browsing privately",
        fields: ["page_covers_capped"],
      },
      {
        text: "In the same daily counts: how often you chose Custom in Settings › Appearance, and how many changes you made on the Theme page, to Custom or to a color. Counts only, never the colors or settings you picked",
        fields: ["custom_theme_chosen", "theme_edits"],
      },
      {
        text: "In the same daily counts: how often the phone refused to draw the Liquid Glass lens or its rim light, so the glass fell back to plain frost or a flat fill. Counts only",
        fields: ["glass_shaders_failed"],
      },
      {
        text: "In the same daily counts, on iPhone: how often drawing what is under the Liquid Glass took too long, so that glass turned to clear glass for a few seconds. Counts only",
        fields: ["glass_captures_over_budget"],
      },
      {
        text: "In the same daily counts, on iPhone: how often the Liquid Glass over a page briefly showed clear glass because its picture of the page couldn’t keep up, at most once a second per glass. Counts only",
        fields: ["glass_lens_bridged"],
      },
      {
        text: "In the same daily counts, on iPhone: how often a Liquid Glass surface on screen showed clear glass instead of its lens for over three seconds, at most once each time. Counts only",
        fields: ["glass_lens_withheld"],
      },
      {
        text: "In the same daily counts, on iPhone: how often Liquid Glass resting over a still screen found something under it had changed without being told, so its picture was up to a quarter second late, never while browsing privately. Counts only",
        fields: ["glass_doze_misses"],
      },
      {
        text: "In the same daily counts, on Android: how many site icons in the search panel waiting out of sight weren’t saved on the phone, so they were left for when you open search instead of being fetched while it was closed. Counts only, never which site",
        fields: ["standby_icons_uncached"],
      },
      {
        text: "In the same daily counts: how often Ardia filled a synced password into its own page, directly or from its list of logins, how often you cancelled the face, fingerprint or passcode check before a fill or it failed, and how often a synced password couldn’t be opened, or couldn’t be set up or removed on this phone. Counts only, never which site, username, password or how often each one",
        fields: ["autofill_fills_suggestion", "autofill_fills_list", "autofill_auth_cancelled", "autofill_auth_failed", "passwords_open_failed", "passwords_store_failed"],
      },
      {
        text: "In the same daily counts: how often Ardia offered to save or update a password after you signed in, how often you saved a new one, updated one or chose Never for that site, and how often a save couldn’t be written to sync. Counts only, never which site, username or password",
        fields: ["passwords_save_offered", "passwords_saved", "passwords_updated", "passwords_save_never", "passwords_save_failed"],
      },
      {
        text: "In the same daily counts, on iPhone: how often Ardia opened with a different space’s colors, or light or dark, than the space you were in when you left it, before your space showed. Counts only, never which space or colors",
        fields: ["launch_looks_stale"],
      },
      {
        text: "In the same daily counts, on iPhone: how often a screenshot’s Full Page tab got the page as a PDF, never while browsing privately. Counts only, never which page",
        fields: ["full_page_pdf_provided"],
      },
      {
        text: "In the same daily counts, on iPhone: how often a swipe back or forward on a page was ignored because the last swipe was still settling. Counts only, never which page",
        fields: ["page_swipes_overlapped"],
      },
      {
        text: "In the same daily counts, on iPhone: how often you chained a swipe back or forward on a page while the last swipe was still settling or its preview was still visible, never while browsing privately. Counts only, never which page or direction",
        fields: ["page_swipes_chained"],
        os: "ios",
      },
      {
        text: "In the same daily counts, on Android: how often a sideways drag on a page was left to the system because it started in a system back gesture strip, never while browsing privately. Counts only, never which page, where you touched or which direction you swiped",
        fields: ["page_swipes_system_back_yielded"],
      },
      {
        text: "In the same daily counts, on Android: how often a system screenshot’s Capture more scrolled a page for a longer picture, and whether that ended with every part drawn, was cut short, or couldn’t draw the page, never while browsing privately. Counts only, never which page or what it showed",
        fields: ["scroll_capture_started", "scroll_capture_ended_complete", "scroll_capture_ended_cancelled", "scroll_capture_failed"],
      },
      {
        text: "In the same daily counts: how often you opened one of the Settings panes, such as General or Tabs. Counts only, never which pane or what you changed",
        fields: ["settings_panes_opened"],
      },
      {
        text: "In the same daily counts: how often you opened Talk to Me’s Engine in Open Source Licenses. Counts only",
        fields: ["talk_to_me_notices_opened"],
      },
      {
        text: "In the same daily counts, on Android: how many actions you chose in menus Ardia draws, never which action or while browsing privately",
        fields: ["drawn_menu_actions_chosen"],
      },
      {
        text: "In the same daily counts: how many pages loaded again cleanly after their page process ended, whether Ardia reloaded them by itself or you reloaded them, and how many stopped working because their process ended again during that reload or within a minute of it. Counts only, never which page, and never while browsing privately",
        fields: ["page_processes_recovered", "page_process_recoveries_failed"],
      },
      {
        text: "In the same daily counts, on Android: how often a pull to refresh waited eight seconds for the page to finish. Counts only, never which page, and never while browsing privately",
        fields: ["pull_refresh_timeouts"],
      },
      {
        text: "In the same daily counts, on iPhone: how often a pull to refresh ended after two seconds because no reload started. Counts only, never which page, and never while browsing privately",
        fields: ["pull_refresh_start_timeouts"],
        os: "ios",
      },
      {
        text: "In the same daily counts, on iPhone: how often a page entered full screen for an element. Counts only, never which page or element, and never while browsing privately",
        fields: ["page_element_fullscreen_entered"],
        os: "ios",
      },
      {
        text: "In the same daily counts, on iPhone: how often you left Ardia while a web video was in Picture in Picture or full screen, and how often it was still playing 5 seconds later with Ardia in the background. Counts only, never which video or page, and never while browsing privately",
        fields: ["web_videos_floated", "web_videos_kept_playing"],
        os: "ios",
      },
      {
        text: "In the same daily counts, on Android: how often a web video went into Picture in Picture, how often it floated by itself as you left Ardia or Android didn’t float it, and how often expanding its window brought you back to its tab. Counts only, never which video or page, and never while browsing privately",
        fields: ["web_videos_floated", "auto_pip_started", "auto_pip_refused", "pip_returned_to_tab"],
        os: "android",
      },
      {
        text: "In the same daily counts: how often full-screen video gestures became available, how many brightness, volume, seek or double-tap skip gestures you completed, and how often you used Ardia’s full-screen video controls. Counts only, never which video or page, playback positions, brightness or volume levels, and never while browsing privately",
        fields: ["video_assistant_opened", "video_assistant_gestures", "video_assistant_controls"],
      },
      {
        text: "In the same daily counts: how often the mini player appeared for a tab playing off screen (once each time something starts playing), and how often you tapped it to go back to the tab, closed it or used its buttons. Counts only, never which video, song or page, and never while browsing privately",
        fields: ["mini_player_shown", "mini_player_returned", "mini_player_closed", "mini_player_controls_used"],
      },
      {
        text: "In the same daily counts, on iPhone: how often a video or song was still playing 5 seconds after you left Ardia, how often a page refused to keep playing, how often leaving Ardia paused something playing because Keep playing in the background was off, how often a page took more than half a second to answer that pause, how often that pause only landed after you’d come back, so the page played again or refused to, how often a video floated into Picture in Picture by itself as you left Ardia or iPhone refused to float it, how often Picture in Picture ending inside Ardia brought you back to its tab, and how often a page that came back blank was shown again. Counts only, never which video, song or page, and never while browsing privately",
        fields: ["media_kept_playing_background", "media_resumes_refused", "media_paused_on_leaving", "media_departure_answers_late", "media_departures_undone", "media_departure_undo_refused", "auto_pip_started", "auto_pip_refused", "pip_returned_to_tab", "page_blanks_recovered"],
      },
      {
        text: "In the same daily counts, on Android: how often a video or song was still playing 5 seconds after you left Ardia, how often a page refused to keep playing, how often leaving Ardia paused something playing because Keep playing in the background was off, how often a page took more than half a second to answer that pause, and how often that pause only landed after you’d come back, so the page played again or refused to. Counts only, never which video, song or page, and never while browsing privately",
        fields: ["media_kept_playing_background", "media_resumes_refused", "media_paused_on_leaving", "media_departure_answers_late", "media_departures_undone", "media_departure_undo_refused"],
        os: "android",
      },
      {
        text: "In the same daily counts: how many pages you opened on a site your filter lists have a fix for that stops it putting its ads back. Counts only, never which page or site, and never while browsing privately",
        fields: ["scriptlet_pages"],
      },
      {
        text: "In the same daily counts: how many tabs beside the one you’re on were loaded ahead so swiping to them shows the page at once, and how many times you then opened one of them. Counts only, never which tab or page, and never for private tabs",
        fields: ["tab_neighbours_warmed", "tab_switches_warm"],
      },
      {
        text: "In the same daily counts, how many Android tab swipes kept the preview visible when the destination first drew a blank frame. Private tabs are excluded",
        fields: ["page_blank_frames_held"],
        os: "android",
      },
      {
        text: "In the same daily counts, on Android: how many glass buttons and bars found nothing under them to blur, so they drew a flat fill instead of glass. Counts only",
        fields: ["glass_unsourced"],
      },
      {
        text: "In the same daily counts, on Android: how often a glass button or bar had to be darkened or lightened so its text stayed readable over a very bright or very dark page. Counts only, never which page",
        fields: ["glass_plates_pulled"],
      },
      {
        text: "In the same daily counts, on Android: how often you tapped the Ardia logo on the start page to search. Counts only, and never while browsing privately",
        fields: ["start_logo_taps"],
      },
      {
        text: "In the same daily counts, on Android: how often you summarized a page by pinching in or from the page menu, how many summaries ChatGPT or Gemini Nano wrote, how many neither could write, and how often ChatGPT couldn’t summarize so Gemini Nano did on the phone, never while browsing privately. Counts only, never which page or what the summary said",
        fields: ["page_summaries_chatgpt", "page_summaries_chatgpt_fallbacks"],
      },
      {
        text: "In the same daily counts, on Android: how often Ardia checked GitHub for a newer version of the app, how often a new version first put its dot on Settings, how often you tapped Download in Settings › About, how often the phone had nothing that could download it, how often Ardia started Android’s install of a checked download, how often that install was cancelled, failed or finished, and how often a download didn’t match the release’s checksum and was deleted. Counts only, never which version it offered",
        fields: ["app_update_checks", "app_update_offers_shown", "app_update_offers_opened", "app_update_handoffs_failed", "app_update_installs_started", "app_update_installs_cancelled", "app_update_installs_failed", "app_update_installs_completed", "app_update_checksums_refused"],
      },
      {
        text: "In the same daily counts: how often you turned Match Bar to Page on or off in Settings › Appearance. Counts only",
        fields: ["bar_matches_page_turned_on", "bar_matches_page_turned_off"],
      },
      {
        text: "In the same daily counts: how often you changed Bar Tint (Whole Bar, New Tab Button or None), turned Tint New Tab Menu on or off in Settings › Appearance, or changed the older Tint New Tab Button toggle before upgrading. Counts only, never while browsing privately",
        fields: ["bar_tint_whole_bar", "bar_tint_new_tab_button", "bar_tint_none", "tint_new_tab_menu_turned_on", "tint_new_tab_menu_turned_off", "tint_new_tab_button_turned_on", "tint_new_tab_button_turned_off"],
      },
      {
        text: "In the same daily counts, on Android: how often you turned the Material You design on or off in Settings, how often you closed the find bar, and with Material You on, how often you closed a tab with its card’s close button, went back with the system’s back swipe, opened Archive from the bottom bar, opened the page menu from the address bar, and pulled Search or the page menu up to full screen. Counts only, never which page, and never while browsing privately",
        fields: ["find_closed_bar", "card_close_tapped", "material_back_swiped", "archive_bar_opened", "site_settings_sheet_opened", "search_sheet_expanded", "site_settings_sheet_expanded", "material_you_turned_on", "material_you_turned_off"],
      },
      {
        text: "In the same daily counts: how often you opened Site Settings from the page menu, how often you changed a site’s Page Zoom, Night Shade or Desktop Site there, and how often you opened History, Bookmarks or Downloads from the tab switcher’s menu, never while browsing privately. Counts only, never which site",
        fields: ["page_menu_site_settings_opened", "site_settings_zoom_changed", "site_settings_night_shade_changed", "site_settings_desktop_site_changed", "deck_menu_history_opened", "deck_menu_bookmarks_opened", "deck_menu_downloads_opened"],
      },
      {
        text: "In the same daily counts: how often you chose a new app icon in Settings › Appearance › App Icon, and how often the phone refused the change. Counts only, never which icon",
        fields: ["app_icons_changed", "app_icon_changes_failed"],
      },
      {
        text: "In the same daily counts: how often you asked to add a page to your Home screen from the page menu or its Share sheet, counted when your Home screen took the request, never while browsing privately. A count only, never which page",
        fields: ["pages_added_to_home_screen"],
      },
      {
        text: "In the same daily counts: how often Clear Data on Exit ran its clear of your tabs, history and website data, as you left Ardia or when it opened after closing without clearing. On Android System WebViews that can’t confirm website data was deleted, each attempt is counted and the next launch tries again. A count only, never what was cleared",
        fields: ["data_cleared_on_leaving", "data_cleared_at_launch"],
      },
      {
        text: "In the same daily counts: how often you moved the Glass Clarity slider in Appearance to a new setting, counted once when you let go. A count only",
        fields: ["glass_clarity_changed"],
      },
      {
        text: "In the same daily counts: how many page loads took long enough to show their progress in the address bar, never while browsing privately. A count only, never which page",
        fields: ["bar_load_washes"],
      },
      {
        text: "In the same daily counts, on Android: how often the content blocker built and installed its rule engine, and for each engine, how many distinct list regex rules it left out as too costly to build or because building one ran out of room. Counts only, never which lists, rules or sites",
        fields: ["blocker_engines_installed", "blocker_regex_rules_over_budget"],
      },
      {
        text: "In the same daily counts: how often you retried a failed download, cancelled one in Downloads, opened Downloads from the download ring or check in the address bar, or opened it from the warning a failed download leaves there, never while browsing privately or for a private download. Counts only, never which file or site",
        fields: ["downloads_retried", "downloads_cancelled", "download_indicator_opened", "download_warning_opened"],
      },
      {
        text: "In the same daily counts: how often you opened a finished download from its notification and how often you cancelled a running download from outside Ardia, never for a private download. Counts only, never which file or site",
        fields: ["download_notifications_opened", "download_notification_cancels"],
      },
      {
        text: "In the same daily counts: how often you tapped Try Again on a page that couldn’t load, never while browsing privately. A count only, never which page",
        fields: ["pages_retried"],
      },
      {
        text: "In the same daily counts: how often you reordered a tab in the tab grid and how often you swiped a tile away to close it. Counts only, never which tab, page or order, and never while browsing privately",
        fields: ["grid_tabs_reordered", "grid_tabs_swiped_closed"],
      },
      {
        text: "In the same daily counts, on iPhone: how often you chose Visit Website after a certificate warning, and how often you confirmed or dismissed a download prompt. Counts only, never which site, file or name, and never while browsing privately",
        fields: ["certificate_warnings_bypassed", "download_prompts_accepted", "download_prompts_dismissed"],
        os: "ios",
      },
    ],
  },
];

package com.ardia.android.telemetry

data class SentItem(val text: String, val fields: List<String>)

data class SentSection(val title: String, val items: List<SentItem>)

object TelemetryWords {
    const val toggle = "Share anonymous usage stats"
    const val whatsSent = "What’s Sent"
    const val summary = "How fast Ardia opens, rough counts of what you use, and when Ardia itself stops unexpectedly. Never the sites you visit, anything you type or search, or what’s in your tabs."
    const val footnote = "Off unless you turn it on. Sent to ardia.dev with a random ID made on this phone, and kept on our own servers. No third parties. Turning it off stops it at once and deletes anything waiting to be sent. This setting doesn’t sync."

    val sections: List<SentSection> = listOf(
        SentSection(
            "With everything",
            listOf(
                SentItem("A random install ID, made on this phone the first time you turn sharing on. Nothing is sent with it while sharing is off", listOf("distinct_id")),
                SentItem("A random ID for each time Ardia opens, so one session’s events can be read together, and a random ID for each event", listOf("\$session_id", "uuid")),
                SentItem("That it came from Ardia’s phone app, under the name ardia-phone, and which version of its reporting it uses", listOf("app", "\$app_name", "\$lib", "\$lib_version", "service.name")),
                SentItem("That it’s Android, and its version number", listOf("platform", "\$os", "\$os_version", "os.type", "os.version")),
                SentItem("Ardia’s version number, and whether it’s a test build", listOf("\$app_version", "\$environment", "service.version", "deployment.environment")),
                SentItem("Two flags asking our servers not to build a profile and not to work out a location from your connection", listOf("\$process_person_profile", "\$geoip_disable")),
                SentItem("When it happened, and the kind of event", listOf("timestamp", "event")),
            ),
        ),
        SentSection(
            "Usage",
            listOf(
                SentItem("When you turn sharing on: whether you did it in Settings or during setup", listOf("sharing_turned_on", "source")),
                SentItem(
                    "Each launch, and whether Ardia last left the screen normally, was still in front when it stopped, or there was nothing to compare, because this is the first launch or sharing was off then",
                    listOf("app_launched", "previous_session"),
                ),
                SentItem(
                    "With each launch: whether Ardia has brought over the previous version’s tabs and history, started without them after it couldn’t, or had nothing to bring over. Never what it brought or why",
                    listOf("legacy_import"),
                ),
                SentItem(
                    "At most once a day, for the last day you used Ardia before today: how many tabs you opened, site icons Ardia couldn’t save, searches you made, and times you opened the Library, Settings panes or Find on Page. Counts only, never which pages, tabs or words, and never from a private tab",
                    listOf("usage_counts", "tabs_opened", "favicons_skipped", "searches", "library_opened", "settings_panes_opened", "find_opened_bar"),
                ),
                SentItem(
                    "How often Ardia carried over sync, paused it, needed a new pairing or continued stopping sync after an upgrade. No folder names or account details",
                    listOf("legacy_sync_migrated", "legacy_sync_held", "legacy_sync_lost", "legacy_sync_retiring"),
                ),
                SentItem(
                    "In the same daily counts: how many downloads were saved, how many stopped partway, and how many you cancelled. Counts only, never the file, its name or the site, and never from a private tab",
                    listOf("downloads_saved", "downloads_failed", "downloads_cancelled"),
                ),
                SentItem(
                    "In the same daily counts: how often Clear Data on Exit cleared your tabs, history and website data as you left Ardia, and how often a pull to refresh waited eight seconds for the page to finish. Counts only, never what was cleared or which page",
                    listOf("data_cleared_on_leaving", "pull_refresh_timeouts"),
                ),
                SentItem(
                    "In the same daily counts: how often you opened Browse for Me, how many of its answers ChatGPT wrote or Gemini Nano wrote on this phone, how many asked you to continue with ChatGPT because Gemini Nano couldn’t be used and ChatGPT wasn’t connected, how many it couldn’t write, and how often ChatGPT couldn’t answer. Counts only, never what you searched for, which page or what the answer said, and never from a private tab",
                    listOf("browse_for_me_opened", "browse_answers_chatgpt", "browse_answers_on_device", "browse_answers_need_chatgpt", "browse_answers_failed", "browse_chatgpt_fallbacks"),
                ),
                SentItem(
                    "In the same daily counts: how often you summarized a page by pinching in or from the page menu, how many summaries ChatGPT or Gemini Nano wrote or were the page’s own lines, how many couldn’t be written, and how often ChatGPT couldn’t summarize so the phone did. Counts only, never which page or what the summary said, and never from a private tab",
                    listOf("page_summaries_pinched", "page_summaries_from_menu", "page_summaries_chatgpt", "page_summaries_on_device", "page_summaries_excerpts", "page_summaries_failed", "page_summaries_chatgpt_fallbacks"),
                ),
                SentItem(
                    "In the same daily counts: when a search answer or a page summary couldn’t use Gemini Nano, why: it was still downloading, its download stopped, Google doesn’t offer it to apps on this phone, it needed a Google AICore or system update, it didn’t start, or it started but couldn’t write. Counts only, never what you searched for or which page",
                    listOf("gemini_nano_downloading", "gemini_nano_download_failed", "gemini_nano_not_offered", "gemini_nano_needs_update", "gemini_nano_errors", "gemini_nano_write_failed"),
                ),
                SentItem(
                    "In the same daily counts: how many Browse for Me answers Talk to Me read aloud and how many of those you started by holding the phone to your ear, how often its voice finished downloading or failed to, how often it couldn’t speak, and how often it couldn’t play through the speaker or earpiece. Counts only, never what it read",
                    listOf("talk_to_me_answers_read", "talk_to_me_ear_listens", "talk_to_me_voice_downloads", "talk_to_me_download_failed", "talk_to_me_failed", "talk_to_me_route_failed"),
                ),
                SentItem(
                    "In the same daily counts: how often Ardia filled a synced password into its own page, directly or from its list of logins, how often you cancelled the face, fingerprint or passcode check before a fill or it failed, and how often a synced password couldn’t be opened, or couldn’t be set up or removed on this phone. Counts only, never which site, username, password or how often each one",
                    listOf("autofill_fills_suggestion", "autofill_fills_list", "autofill_auth_cancelled", "autofill_auth_failed", "passwords_open_failed", "passwords_store_failed"),
                ),
                SentItem(
                    "In the same daily counts: how often Ardia offered to save or update a password after you signed in, how often you saved a new one, updated one or chose Never for that site, and how often a save couldn’t be written to sync. Counts only, never which site, username or password",
                    listOf("passwords_save_offered", "passwords_saved", "passwords_updated", "passwords_save_never", "passwords_save_failed"),
                ),
                SentItem(
                    "In the same daily counts: how many pages you sent to another device, and how often you opened Ardia from its Search, Voice Search and Incognito Tab tiles in Quick Settings. Counts only, never which page or device",
                    listOf("tabs_sent", "search_tile_taps", "voice_tile_taps", "incognito_tile_taps"),
                ),
                SentItem(
                    "In the same daily counts: how often the mini player appeared for a tab playing off screen (once each time something starts playing), and how often you tapped it to go back to the tab, closed it or used its buttons. Counts only, never which video, song or page, and never while browsing privately",
                    listOf("mini_player_shown", "mini_player_returned", "mini_player_closed", "mini_player_controls_used"),
                ),
                SentItem(
                    "In the same daily counts: how often you took back a site’s camera, microphone or location access in Settings. Counts only, never which site or which access",
                    listOf("site_permissions_revoked"),
                ),
                SentItem(
                    "In the same daily counts: how often a web video went into Picture in Picture, how often it floated by itself as you left Ardia or Android didn’t float it, and how often expanding its window brought you back to its tab. Counts only, never which video or page, and never while browsing privately",
                    listOf("web_videos_floated", "auto_pip_started", "auto_pip_refused", "pip_returned_to_tab"),
                ),
                SentItem(
                    "In the same daily counts: how often full-screen video gestures became available, how many brightness, volume, seek or double-tap skip gestures you completed, and how often you used Ardia’s full-screen video controls. Counts only, never which video or page, playback positions, brightness or volume levels, and never while browsing privately",
                    listOf("video_assistant_opened", "video_assistant_gestures", "video_assistant_controls"),
                ),
                SentItem(
                    "In the same daily counts: how often you chose Grid for your tabs, how often you chose a new app icon in Settings › Appearance › App Icon, and how often the phone refused the change. Counts only, never which icon",
                    listOf("deck_grid_shown", "app_icons_changed", "app_icon_changes_failed"),
                ),
                SentItem(
                    "In the same daily counts: how often Ardia checked GitHub for a newer version of the app, how often a new version first put its dot on Settings, how often you tapped Download in Settings › About, how often the phone had nothing that could download it, how often Ardia started Android’s install of a checked download, how often that install was cancelled, failed or finished, and how often a download didn’t match the release’s checksum and was deleted. Counts only, never which version it offered",
                    listOf("app_update_checks", "app_update_offers_shown", "app_update_offers_opened", "app_update_handoffs_failed", "app_update_installs_started", "app_update_installs_cancelled", "app_update_installs_failed", "app_update_installs_completed", "app_update_checksums_refused"),
                ),
            ),
        ),
        SentSection(
            "Speed and stability",
            listOf(
                SentItem("How long Ardia took to open, from when Android started it to its first screen", listOf("perf_launch", "launch_ms")),
                SentItem(
                    "When Ardia stopped unexpectedly while sharing was on: what kind of stop it was (a crash, a hang, running out of memory, using too much of the phone, or Android ending it), its cause from a fixed list of the reasons Android gives, whether Ardia was on screen, and roughly how long ago it was. Sent when Ardia next opens or comes back to the front, at most 10 per launch. Never what you were doing",
                    listOf("app_crashed", "app_background_evicted", "kind", "reason", "foreground", "ago"),
                ),
            ),
        ),
    )

    val disclosedFields: Set<String> get() = sections.flatMap { section -> section.items.flatMap { it.fields } }.toSet()
}

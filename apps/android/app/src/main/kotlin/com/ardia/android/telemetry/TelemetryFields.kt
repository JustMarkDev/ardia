package com.ardia.android.telemetry

const val PHONE_LIB = "ardia-phone-telemetry"
const val PHONE_SERVICE = "ardia-phone"
const val EVENTS_SCOPE = "ardia.analytics"
const val LOGS_URL = "https://ardia.dev/otel/v1/logs"
const val INGEST_KEY_HEADER = "X-Ardia-Key"
const val APP_INGEST_KEY = "ak_app_41b5d0762fd8ade6949ac2ac"

enum class SharingSource(val wire: String) {
    Settings("settings"),
    Onboarding("onboarding"),
}

enum class LegacyImport(val wire: String) {
    Imported("imported"),
    StartedFresh("started_fresh"),
    None("none"),
}

enum class PreviousSession(val wire: String) {
    Clean("clean"),
    Unclean("unclean"),
    None("none"),
    Unknown("unknown"),
}

enum class Environment(val wire: String) {
    Dev("dev"),
    Test("test"),
    Production("production"),
}

data class DeviceFacts(val appVersion: String, val osVersion: String, val environment: Environment)

enum class Counted(val wire: String) {
    TabsOpened("tabs_opened"),
    FaviconsSkipped("favicons_skipped"),
    LegacySyncMigrated("legacy_sync_migrated"),
    LegacySyncLost("legacy_sync_lost"),
    LegacySyncRetiring("legacy_sync_retiring"),
    LegacySyncHeld("legacy_sync_held"),
    Searches("searches"),
    LibraryOpened("library_opened"),
    SettingsPanesOpened("settings_panes_opened"),
    FindOpenedBar("find_opened_bar"),
    DownloadsSaved("downloads_saved"),
    DownloadsFailed("downloads_failed"),
    DownloadsCancelled("downloads_cancelled"),
    DataClearedOnLeaving("data_cleared_on_leaving"),
    PullRefreshTimeouts("pull_refresh_timeouts"),
    BrowseForMeOpened("browse_for_me_opened"),
    BrowseAnswersOnDevice("browse_answers_on_device"),
    BrowseAnswersFailed("browse_answers_failed"),
    BrowseAnswersChatGPT("browse_answers_chatgpt"),
    BrowseAnswersNeedChatGPT("browse_answers_need_chatgpt"),
    BrowseChatGPTFallbacks("browse_chatgpt_fallbacks"),
    PageSummariesPinched("page_summaries_pinched"),
    PageSummariesFromMenu("page_summaries_from_menu"),
    PageSummariesOnDevice("page_summaries_on_device"),
    PageSummariesExcerpts("page_summaries_excerpts"),
    PageSummariesFailed("page_summaries_failed"),
    PageSummariesChatGPT("page_summaries_chatgpt"),
    PageSummariesChatGPTFallbacks("page_summaries_chatgpt_fallbacks"),
    GeminiNanoDownloading("gemini_nano_downloading"),
    GeminiNanoNotOffered("gemini_nano_not_offered"),
    GeminiNanoNeedsUpdate("gemini_nano_needs_update"),
    GeminiNanoErrors("gemini_nano_errors"),
    GeminiNanoDownloadFailed("gemini_nano_download_failed"),
    GeminiNanoWriteFailed("gemini_nano_write_failed"),
    TalkToMeAnswersRead("talk_to_me_answers_read"),
    TalkToMeEarListens("talk_to_me_ear_listens"),
    TalkToMeVoiceDownloads("talk_to_me_voice_downloads"),
    TalkToMeDownloadFailed("talk_to_me_download_failed"),
    TalkToMeFailed("talk_to_me_failed"),
    TalkToMeRouteFailed("talk_to_me_route_failed"),
    AutofillFillsSuggestion("autofill_fills_suggestion"),
    AutofillFillsList("autofill_fills_list"),
    AutofillAuthCancelled("autofill_auth_cancelled"),
    AutofillAuthFailed("autofill_auth_failed"),
    PasswordsOpenFailed("passwords_open_failed"),
    PasswordsStoreFailed("passwords_store_failed"),
    PasswordsSaveOffered("passwords_save_offered"),
    PasswordsSaved("passwords_saved"),
    PasswordsUpdated("passwords_updated"),
    PasswordsSaveNever("passwords_save_never"),
    PasswordsSaveFailed("passwords_save_failed"),
    TabsSent("tabs_sent"),
    SearchTileTaps("search_tile_taps"),
    VoiceTileTaps("voice_tile_taps"),
    IncognitoTileTaps("incognito_tile_taps"),
    MiniPlayerShown("mini_player_shown"),
    MiniPlayerReturned("mini_player_returned"),
    MiniPlayerClosed("mini_player_closed"),
    MiniPlayerControlsUsed("mini_player_controls_used"),
    SitePermissionsRevoked("site_permissions_revoked"),
    WebVideosFloated("web_videos_floated"),
    AutoPipStarted("auto_pip_started"),
    AutoPipRefused("auto_pip_refused"),
    PipReturnedToTab("pip_returned_to_tab"),
    VideoAssistantOpened("video_assistant_opened"),
    VideoAssistantGestures("video_assistant_gestures"),
    VideoAssistantControls("video_assistant_controls"),
    DeckGridShown("deck_grid_shown"),
    AppIconsChanged("app_icons_changed"),
    AppIconChangesFailed("app_icon_changes_failed"),
    AppUpdateChecks("app_update_checks"),
    AppUpdateOffersShown("app_update_offers_shown"),
    AppUpdateOffersOpened("app_update_offers_opened"),
    AppUpdateHandoffsFailed("app_update_handoffs_failed"),
    AppUpdateInstallsStarted("app_update_installs_started"),
    AppUpdateInstallsCancelled("app_update_installs_cancelled"),
    AppUpdateInstallsFailed("app_update_installs_failed"),
    AppUpdateInstallsCompleted("app_update_installs_completed"),
    AppUpdateChecksumsRefused("app_update_checksums_refused"),
    ;

    companion object {
        private val byWire = entries.associateBy { it.wire }

        fun ofWire(wire: String): Counted? = byWire[wire]
    }
}

object CountedOutcomes {
    fun pageSummaryOpened(trigger: String): Counted? = when (trigger) {
        "pinch" -> Counted.PageSummariesPinched
        "menu" -> Counted.PageSummariesFromMenu
        else -> null
    }

    fun pageSummarySettled(outcome: String, chatGPTFellBack: Boolean = false): List<Counted> {
        val written = when (outcome) {
            "chatgpt" -> Counted.PageSummariesChatGPT
            "on_device" -> Counted.PageSummariesOnDevice
            "excerpts" -> Counted.PageSummariesExcerpts
            "failed" -> Counted.PageSummariesFailed
            else -> return emptyList()
        }
        val fellBack = chatGPTFellBack && outcome != "chatgpt" && outcome != "failed"
        return if (fellBack) listOf(written, Counted.PageSummariesChatGPTFallbacks) else listOf(written)
    }

    fun browseForMeSettled(outcome: String, chatGPTFellBack: Boolean = false): List<Counted> {
        val answer = when (outcome) {
            "chatgpt" -> Counted.BrowseAnswersChatGPT
            "on_device" -> Counted.BrowseAnswersOnDevice
            "needs_chatgpt" -> Counted.BrowseAnswersNeedChatGPT
            "failed" -> Counted.BrowseAnswersFailed
            else -> null
        }
        return listOfNotNull(answer, Counted.BrowseChatGPTFallbacks.takeIf { chatGPTFellBack })
    }

    fun talkToMe(count: String): Counted? = when (count) {
        "answers_read" -> Counted.TalkToMeAnswersRead
        "ear_listens" -> Counted.TalkToMeEarListens
        "voice_downloads" -> Counted.TalkToMeVoiceDownloads
        "download_failed" -> Counted.TalkToMeDownloadFailed
        "failed" -> Counted.TalkToMeFailed
        "route_failed" -> Counted.TalkToMeRouteFailed
        else -> null
    }

    fun geminiNanoMissing(missing: String?): Counted? = when (missing) {
        "downloading" -> Counted.GeminiNanoDownloading
        "not_offered" -> Counted.GeminiNanoNotOffered
        "needs_update" -> Counted.GeminiNanoNeedsUpdate
        "errors" -> Counted.GeminiNanoErrors
        "download_failed" -> Counted.GeminiNanoDownloadFailed
        "write_failed" -> Counted.GeminiNanoWriteFailed
        else -> null
    }

    fun pictureInPictureOutcome(outcome: String): Counted? = when (outcome) {
        "floated" -> Counted.WebVideosFloated
        "pictureInPictureStarted" -> Counted.AutoPipStarted
        "pictureInPictureRefused" -> Counted.AutoPipRefused
        "returnedToTab" -> Counted.PipReturnedToTab
        else -> null
    }

    fun videoAssistant(action: String): Counted? = when (action) {
        "opened" -> Counted.VideoAssistantOpened
        "gesture" -> Counted.VideoAssistantGestures
        "control" -> Counted.VideoAssistantControls
        else -> null
    }
}

enum class CrashKind(val wire: String) {
    Crash("crash"),
    Hang("hang"),
    Memory("memory"),
    Resource("resource"),
    Killed("killed"),
}

enum class CrashReason(val wire: String) {
    JavaCrash("java_crash"),
    NativeCrash("native_crash"),
    InitFailure("init_failure"),
    Anr("anr"),
    LowMemory("low_memory"),
    ExcessiveResource("excessive_resource"),
    Signaled("signaled"),
}

enum class CrashAge(val wire: String) {
    UnderHour("<1h"),
    UnderDay("<1d"),
    UnderWeek("<7d"),
    Older("7d+"),
    ;

    companion object {
        private const val HOUR_MS = 3_600_000L
        private const val DAY_MS = 24 * HOUR_MS

        fun of(ageMs: Long): CrashAge = when {
            ageMs < HOUR_MS -> UnderHour
            ageMs < DAY_MS -> UnderDay
            ageMs < 7 * DAY_MS -> UnderWeek
            else -> Older
        }
    }
}

enum class Foreground(val wire: String) {
    Yes("yes"),
    No("no"),
    Unknown("unknown"),
}

data class CrashReport(val kind: CrashKind, val reason: CrashReason, val foreground: Foreground, val age: CrashAge)

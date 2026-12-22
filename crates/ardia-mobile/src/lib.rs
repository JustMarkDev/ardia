#![deny(unsafe_code)]
#![warn(clippy::pedantic)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
#![allow(
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::module_name_repetitions,
    clippy::needless_pass_by_value
)]
#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

uniffi::setup_scaffolding!("ardia_mobile");

mod appearance;
mod browsing;
mod cancel;
mod capabilities;
mod content_rules;
mod core;
mod delivery;
mod error;
mod events;
mod exit_clear;
mod features;
mod flight;
mod groups;
mod library;
mod listed_icons;
mod logging;
mod omnibox;
mod remote;
mod remote_suggestions;
mod site_searches;
mod sync;
mod sync_remote;
mod ux;
mod worker;

use std::path::Path;

pub use ardia_core as core_ffi;
pub use ardia_import as import_ffi;
use ardia_mobile_store::outbox::{self, OutboxAction};
use ardia_omnibox::safety::{self, DisplayUrl, UrlSource, ValidatedUrl};
use ardia_sync_core::phrase;
use zeroize::Zeroizing;

pub use crate::appearance::{
    StoredStop, StoredTheme, ThemeDrawing, ThemeEdit, edit_theme, own_theme, preset_theme,
    read_theme, space_theme, starting_theme, theme_texture_tile, with_preset_theme,
};
pub use crate::browsing::{
    AdaptiveDarkChoice, AdaptiveDarkSite, HiddenElements, LinkRule, LinkRuleCondition, ReadingList,
    link_rule_problem, match_air_traffic_rule,
};
pub use crate::cancel::CancelToken;
pub use crate::capabilities::{
    MobileCapabilitySupport, MobileCommandCheck, MobilePluginCapabilityInfo,
    MobilePluginCommandInfo, check_plugin_command, plugin_capabilities_for, plugin_commands_for,
};
pub use crate::content_rules::{
    ContentRuleChunk, ContentRules, FilterListInput, FilterListProblem, FilterListSource,
    SkippedFilterList, content_rules_prefix,
};
pub use crate::core::{
    Bookmarks, Core, CoreConfig, Downloads, History, HistoryScope, ImportCounts, LegacyImport,
    OutboxReport, Tabs, TabsChange,
};
pub use crate::error::{CoreError, CoreResult, InvalidReason, StorageCode, SyncCode};
pub use crate::events::{CoreEvent, EventStream};
pub use crate::exit_clear::{ClearOnExit, ExitClearAttempt};
pub use crate::features::{
    MobileFeatureArea, MobileFeatureInfo, MobileFeatureSupport, MobilePlatform,
    is_mobile_feature_available, mobile_features_for,
};
pub use crate::flight::FlightSample;
pub use crate::groups::TabGroups;
pub use crate::library::{BookmarkAdded, SettingEntry, Settings, Space};
pub use crate::logging::{CoreLogger, LogLevel, clear_logger, set_logger};
pub use crate::omnibox::{
    CustomEngine, EngineInfo, InputKind, Omnibox, RemoteSite, RemoteSuggestions, SearchConfig,
    SuggestOptions, SuggestResult, Suggestion,
};
pub use crate::site_searches::{SearchScopeInfo, SearchScopeKind, SiteSearchInfo, SiteSearchSave};
pub use crate::sync::{
    CachedSyncView, LocalStore, LocalStoreError, SyncAttention, SyncCycle, SyncFolder,
    SyncFolderError, SyncSearch, SyncSession, SyncSnapshot, SyncStart, SyncStarted, SyncView,
    sync_check_folder, sync_entropy_of, sync_folder_at, sync_generate_entropy, sync_material_of,
    sync_new_device_id, sync_phrase_of, sync_prepare_fresh, sync_store_at,
};
pub use crate::ux::{
    BarFoldInput, BarFoldPolicy, BarGestureKind, BarPresentation, BarSurfaceState, PagerConfig,
    PagerLanding, ScrollDirection, ScrollOfferInput, ScrollOfferResult, ScrollTrackerState,
    bar_gesture_intent, bar_presentation, pager_default_config, pager_drag, pager_end,
    pager_rubber_band, scroll_tracker_drag, scroll_tracker_initial, scroll_tracker_move_anchor,
    scroll_tracker_offer, scroll_tracker_release, scroll_tracker_reset, scroll_tracker_resized,
    scroll_tracker_snap_to, scroll_tracker_touch,
};

pub(crate) const MOST_PHRASE_INPUT: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PhraseCheck {
    pub word_count: u32,
    pub expected_words: u32,
    pub unknown_word_indexes: Vec<u32>,
    pub is_valid: bool,
}

#[uniffi::export]
#[must_use]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

#[uniffi::export]
pub fn validate_external_url(text: String, source: UrlSource) -> CoreResult<ValidatedUrl> {
    Ok(safety::validate_external_url(&text, source)?)
}

#[uniffi::export]
#[must_use]
pub fn display_url(url: String) -> DisplayUrl {
    safety::display_url(&url)
}

#[uniffi::export]
#[must_use]
pub fn clean_file_name(name: String) -> String {
    safety::clean_file_name(&name)
}

#[uniffi::export]
#[must_use]
pub fn shown_file_name(name: String) -> String {
    safety::shown_file_name(&name)
}

#[uniffi::export]
#[must_use]
pub fn clean_title(title: String) -> String {
    safety::clean_title(&title)
}

#[uniffi::export]
pub fn outbox_enqueue(
    app_group_dir: String,
    action: OutboxAction,
    now_ms: i64,
) -> CoreResult<String> {
    let dir = crate::core::checked_dir(&app_group_dir, "app group dir")?;
    Ok(outbox::enqueue(Path::new(&dir), action, now_ms)?)
}

#[uniffi::export]
#[must_use]
pub fn phrase_check(words: Vec<String>) -> PhraseCheck {
    let words = Zeroizing::new(words);
    let mut text = Zeroizing::new(String::new());
    for word in words.iter() {
        if text.len().saturating_add(word.len()) >= MOST_PHRASE_INPUT {
            break;
        }
        text.push_str(word);
        text.push(' ');
    }
    let tokens = phrase::tokens(&text);
    let unknown_word_indexes = tokens
        .iter()
        .enumerate()
        .filter(|(_, token)| phrase::index_of(token).is_none())
        .filter_map(|(at, _)| u32::try_from(at).ok())
        .collect();
    PhraseCheck {
        word_count: u32::try_from(tokens.len()).unwrap_or(u32::MAX),
        expected_words: u32::try_from(phrase::WORD_COUNT).unwrap_or(u32::MAX),
        unknown_word_indexes,
        is_valid: phrase::entropy(&text).is_ok(),
    }
}

#[cfg(test)]
mod bench_tests;
#[cfg(test)]
mod browsing_tests;
#[cfg(test)]
mod delivery_tests;
#[cfg(test)]
mod exit_clear_tests;
#[cfg(test)]
mod library_tests;
#[cfg(test)]
mod tests;

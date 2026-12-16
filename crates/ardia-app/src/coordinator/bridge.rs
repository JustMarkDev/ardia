use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use ardia_engine::{CastRoute, EngineProfileId, EngineTabId, EngineWindowId, Rect};
use ardia_state::{ProfileId, TabId, WindowId};
use ardia_theme::IconTheme;
use ardia_ui::host_data::{ExtensionItem, ExtensionList, ImportProgress, SyncStatus};
use gpui::AnyWindowHandle;

use crate::maps::ProfileMap;
use crate::prompts::PromptBook;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Applied {
    pub muted: ardia_state::mute::EngineMute,
    pub zoom: f64,
    pub pinned: bool,
    pub asleep: bool,
    pub contents_background: Option<ardia_engine::Rgba>,
}

impl Default for Applied {
    fn default() -> Self {
        Self {
            muted: ardia_state::mute::EngineMute::FRESH_PAGE,
            zoom: 1.0,
            pinned: false,
            asleep: false,
            contents_background: None,
        }
    }
}

impl Applied {
    pub fn for_fresh_page(zoom: f64, kept: Applied) -> Self {
        Self {
            zoom,
            asleep: kept.asleep,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabSwitchTicket {
    pub tab: TabId,
    pub generation: u64,
    pub released: bool,
    pub activation_retried: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaveState {
    Asking,
    Prompting,
    Confirmed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SyncRefreshState {
    #[default]
    Idle,
    Running {
        queued: bool,
    },
}

pub struct RecordedVisit {
    pub url: String,
    pub page: String,
    pub title: String,
    pub favicon: Option<String>,
    pub superseded: bool,
    pub recorded_seq: u64,
    pub last_meta_at: Option<std::time::Instant>,
    pub deferred: Option<DeferredVisitUpdate>,
    pub timer_gen: Option<u64>,
}

pub struct DeferredVisitUpdate {
    pub profile: ProfileId,
    pub url: String,
    pub title: String,
    pub favicon: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabBinding {
    pub window: WindowId,
    pub profile: Option<(EngineProfileId, Option<u64>)>,
    pub container: Option<ardia_state::ContainerId>,
}

impl TabBinding {
    pub fn engine_profile(&self) -> Option<EngineProfileId> {
        self.profile.map(|(id, _)| id)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabIcon {
    pub url: Option<String>,
    pub page: Option<String>,
    pub theme: Option<IconTheme>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FirstPage {
    #[default]
    Pending,
    Committed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PageOrigin {
    #[default]
    OwnLoad,
    EngineCopy,
}

#[derive(Default, Debug, PartialEq)]
pub(crate) struct EngineTabState {
    pub applied: Option<Applied>,
    pub pending_restore: Option<u64>,
    pub pending_extension: Option<Box<crate::extensions::PendingExtension>>,
    pub devtools_open: bool,
    pub devtools_tool: Option<ardia_ui::DevToolsTool>,
    pub new_tab: bool,
    pub theme_stale: bool,
    pub home: super::TabHomeState,
    pub first_page: FirstPage,
}

#[derive(Default)]
pub(crate) struct TabRuntime {
    pub engine: EngineTabState,
    pub site_visits: Option<Box<crate::webkit::site_sync::SiteVisits>>,
    pub consumed_auto_home: bool,
    pub reload_on_bind: Option<super::ReloadOnBind>,
    pub launch_card: bool,
    pub closing: bool,
    pub scrolled_down: bool,
    pub page_origin: PageOrigin,
    pub back_to_new_tab: bool,
    pub new_tab_shown: Option<(String, String, Option<String>)>,
    pub action_states: Option<Arc<crate::extensions::TabActions>>,
    pub media_access: Option<ardia_engine::MediaAccess>,
    pub replace_note: Option<ardia_ui::host::ReplaceNote>,
    pub find_field: crate::find_replace::FindField,
    link_peek: Option<std::time::Instant>,
}

impl TabRuntime {
    pub(crate) fn has_link_peek(&self) -> bool {
        self.link_peek.is_some()
    }

    pub(crate) fn asleep(&self) -> bool {
        self.engine.applied.is_some_and(|applied| applied.asleep)
    }

    pub(crate) fn capturing(&self) -> bool {
        self.media_access
            .is_some_and(|access| access.camera || access.microphone || access.screen)
    }

    pub(crate) fn applied_mut(&mut self) -> &mut Applied {
        self.engine.applied.get_or_insert_default()
    }
}

impl Bridge {
    pub(crate) fn runtime(&self, tab: &TabId) -> &TabRuntime {
        static EMPTY: std::sync::LazyLock<TabRuntime> =
            std::sync::LazyLock::new(TabRuntime::default);
        self.tab_runtime.get(tab).unwrap_or_else(|| &EMPTY)
    }

    pub(crate) fn note_first_page(&mut self, tab: &TabId, first_page: FirstPage) {
        self.runtime_mut(tab).engine.first_page = first_page;
    }

    pub(crate) fn runtime_mut(&mut self, tab: &TabId) -> &mut TabRuntime {
        self.tab_runtime.entry(tab.clone()).or_default()
    }

    pub(crate) fn set_link_peek(&mut self, tab: &TabId, at: std::time::Instant) {
        if self.runtime_mut(tab).link_peek.replace(at).is_none() {
            self.link_peek_count += 1;
        }
    }

    pub(crate) fn take_link_peek(&mut self, tab: &TabId) -> Option<std::time::Instant> {
        let at = self.tab_runtime.get_mut(tab)?.link_peek.take()?;
        self.link_peek_count -= 1;
        Some(at)
    }

    pub(crate) fn retain_link_peeks(
        &mut self,
        now: std::time::Instant,
        keep: impl Fn(&TabId) -> bool,
    ) {
        for (tab, runtime) in &mut self.tab_runtime {
            if runtime.link_peek.is_some_and(|at| {
                now.duration_since(at) > crate::link_clicks::BLOCKED_REDIRECT_WINDOW || !keep(tab)
            }) {
                runtime.link_peek = None;
                self.link_peek_count -= 1;
            }
        }
    }

    pub(crate) fn take_theme_stale(&mut self, tab: &TabId) -> bool {
        self.tab_runtime
            .get_mut(tab)
            .is_some_and(|runtime| std::mem::take(&mut runtime.engine.theme_stale))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct EscapeFacts {
    pub popup_tab: Option<EngineTabId>,
    pub has_gpui: bool,
    pub chrome_recoverable: bool,
    pub overlay_generation: Option<u64>,
}

impl Bridge {
    pub(crate) fn mark_chrome_recoverable(&mut self, window: WindowId, recoverable: bool) {
        if recoverable {
            self.chrome_recoverable.insert(window.clone());
        } else {
            self.chrome_recoverable.remove(&window);
        }
        self.mirror_escape_facts(&window);
    }

    pub(crate) fn mirror_escape_facts(&self, window: &WindowId) {
        let facts = EscapeFacts {
            popup_tab: self.popups.get(window).map(|popup| popup.engine_tab),
            has_gpui: self.gpui.contains_key(window),
            chrome_recoverable: self.chrome_recoverable.contains(window),
            overlay_generation: self.overlay_holds.current(window),
        };
        self.escape_facts.set(
            window.clone(),
            (facts != EscapeFacts::default()).then_some(facts),
        );
    }
}

#[derive(Default)]
pub struct Bridge {
    pub path_pickers: crate::path_picker::PathPickers,
    pub windows: crate::maps::MirroredBiMap<WindowId, EngineWindowId>,
    pub tabs: crate::maps::MirroredBiMap<TabId, EngineTabId>,
    pub tab_bindings: HashMap<TabId, TabBinding>,
    pub(crate) tab_runtime: HashMap<TabId, TabRuntime>,
    pub(crate) pending_openings:
        HashMap<TabId, Option<ardia_state::new_tab_extensions::NewTabChoice>>,
    pub(crate) link_peek_count: usize,
    pub(super) may_have_reloads: bool,
    pub profiles: ProfileMap,
    pub profile_keys: HashMap<ProfileId, String>,
    pub profile_paths: HashMap<ProfileId, String>,
    pub profile_waits: super::profile_waits::ProfileWaits,
    pub(crate) profile_load_waiters: HashMap<ProfileId, Vec<crate::installed_apps::Deferred>>,
    pub next_profile_wait: u64,
    pub profile_generations: HashMap<ProfileId, u64>,
    pub stale_profile_recoveries: HashMap<ProfileId, u32>,
    pub recovering_stale_folders: HashSet<String>,
    pub profile_failures: HashMap<ProfileId, u32>,
    pub next_restore: u64,
    pub placeholders: HashMap<WindowId, TabId>,
    pub(crate) pending_links:
        HashMap<EngineTabId, crate::counted::Counted<crate::events_pump::PendingLink>>,
    pub(crate) pending_new_tab_openings:
        HashMap<TabId, std::sync::Weak<std::sync::atomic::AtomicBool>>,
    pub(crate) stray_rewrites: HashMap<EngineTabId, crate::new_tab_links::StrayRewrite>,
    pub(crate) link_notes: HashMap<EngineTabId, crate::link_clicks::LinkNotes>,
    pub(crate) app_link_tabs: crate::app_link_tabs::AppLinkTabs,
    pub(crate) link_clicks: HashMap<EngineTabId, crate::link_clicks::LinkClick>,
    pub(crate) link_waits: HashSet<EngineTabId>,
    pub(crate) little_downloads:
        HashMap<EngineTabId, crate::counted::Counted<crate::little_downloads::LittleDownload>>,
    pub(crate) adopting_offers: HashSet<EngineTabId>,
    pub(crate) new_tab_offers: HashSet<EngineTabId>,
    pub(crate) link_keys_applied: Option<(&'static str, &'static str)>,
    pub(crate) pages_peeking_other_sites: Vec<EngineTabId>,
    pub(crate) search_settings_sent: Option<Arc<ardia_state::settings::Settings>>,
    pub(crate) adaptive_dark_sent: Option<crate::adaptive_dark::Plan>,
    pub(crate) unbound_commits: crate::control_events::UnboundCommits,
    pub(crate) page_notes: crate::page_notifications::Book,
    pub shown: HashMap<WindowId, Vec<TabId>>,
    pub(crate) page_slots: HashMap<WindowId, Vec<(TabId, Rect)>>,
    pub(crate) page_holes: HashMap<WindowId, Vec<(TabId, ardia_engine::PageHole)>>,
    pub(crate) page_radii: HashMap<WindowId, (f64, f64)>,
    pub(crate) mounted_viewports: HashMap<WindowId, Vec<TabId>>,
    pub resize_acks: crate::resize_acks::ResizeAcks,
    pub(crate) chrome_recoverable: HashSet<WindowId>,
    pub(crate) page_presses: HashSet<WindowId>,
    pub(crate) pages_to_refocus: HashMap<WindowId, Vec<TabId>>,
    pub(crate) overlay_holds: crate::popup_host::OverlayHolds,
    pub(crate) placed_slots:
        HashMap<WindowId, HashMap<EngineTabId, crate::reconcile::SlotPlacement>>,
    pub(crate) page_slot_retries: HashMap<WindowId, std::time::Instant>,
    pub(crate) busy_adoption_retry: bool,
    pub offscreen: crate::control_ops::offscreen::Offscreen,
    pub(crate) relaunch: Option<crate::relaunch::RelaunchTarget>,
    pub(crate) gpu_access: crate::gpu_access::GpuAccess,
    pub(crate) middle_click_autoscroll_kept: Option<bool>,
    pub(crate) windows_installer: Option<(u64, crate::windows_updates::Held)>,
    pub hidden: crate::hidden_windows::HiddenWindows,
    pub confirm_hold: Option<Vec<futures::channel::oneshot::Sender<bool>>>,
    pub engine_active: HashMap<WindowId, EngineTabId>,
    pub deferred_activate: HashMap<WindowId, (EngineWindowId, EngineTabId, TabId, u64)>,
    pub tab_switches: HashMap<WindowId, TabSwitchTicket>,
    pub tab_switch_generation: u64,
    pub strip_follow: crate::strip_follow::StripFollow,
    pub(crate) chromium_groups: crate::chromium_groups::ChromiumGroups,
    pub window_profiles: HashMap<WindowId, ProfileId>,
    pub profile_switch_refocus: HashMap<WindowId, (ProfileId, TabId)>,
    pub default_page_zoom: HashMap<(EngineProfileId, u64), u64>,
    pub followed_page_zoom: Option<u64>,
    pub tab_icons: HashMap<TabId, TabIcon>,
    pub recorded_visit_pages: HashMap<TabId, RecordedVisit>,
    pub next_visit_seq: u64,
    pub next_visit_timer_gen: u64,
    pub icons: crate::favicons::IconCache,
    pub artwork: crate::media_artwork::ArtworkCache,
    pub data_icon_themes: crate::favicons::DataIconThemes,
    pub backdrops: crate::backdrop::BackdropCache,
    pub readers: crate::reader::ReaderBook,
    pub open_when_done: HashSet<String>,
    pub(crate) history_loaded: HashMap<ProfileId, crate::history_sync::HistoryLoadState>,
    pub downloads_watched: HashSet<String>,
    pub(crate) downloads_relist_pending: HashMap<String, crate::counted::Counted<()>>,
    pub(crate) downloads_shown: HashSet<(String, bool)>,
    pub bookmark_sync: crate::bookmark_engine::BookmarkSync,
    pub sync_engine: Option<Arc<crate::sync_engine::SyncEngine>>,
    pub sync_init: crate::sync_engine::ui_bridge::SyncInit,
    pub shared_folders: Option<Arc<crate::shared_folders::SharedFolders>>,
    pub(crate) page_icons: crate::page_icons::PageIcons,
    pub(crate) page_icons_revision: u64,
    pub(crate) page_icon_queue: crate::page_icons::PageIconQueue,
    pub file_icons: crate::library_actions::FileIcons,
    pub page_overlays: crate::page_overlays::PageOverlayBook,
    pub settings_data: crate::settings_data::SettingsData,
    pub settings_services: crate::settings_services::SettingsServices,
    pub program_control: crate::program_control::ProgramControlBook,
    pub remote_control: crate::remote_control::RemoteControlBook,
    pub handoffs: crate::handoff::HandoffBook,
    pub cli_active_tab: crate::cli_active_tab::SentActive,
    pub prompts: PromptBook,
    pub install_icons: HashSet<String>,
    pub site: crate::site::SiteBook,
    pub translate: crate::translate::TranslateBook,
    pub blocker: crate::content_blocker::BlockerBook,
    pub closing_windows: crate::maps::SharedMap<EngineWindowId, crate::counted::Token>,
    pub(crate) escape_facts: crate::maps::SharedMap<WindowId, EscapeFacts>,
    pub(crate) focused_link_frames: crate::maps::SharedMap<TabId, String>,
    pub(crate) extension_windows: crate::extension_windows::ExtensionWindows,
    pub closing_tabs: HashSet<EngineTabId>,
    pub reparenting_tabs: HashSet<EngineTabId>,
    pub leave_states: HashMap<EngineTabId, LeaveState>,
    pub strays: HashMap<WindowId, EngineTabId>,
    pub gpui: HashMap<WindowId, AnyWindowHandle>,
    pub(crate) gpui_geometry: crate::platform::host_window::GeometryCache,
    pub(crate) app_windows: HashMap<WindowId, ardia_platform::HostWindowHandle>,
    pub gpui_requested: HashSet<WindowId>,
    pub cast_routes: Vec<CastRoute>,
    pub extension_lists: HashMap<ProfileId, Vec<(ExtensionItem, bool)>>,
    pub extension_lists_revision: u64,
    pub password_app_asks: crate::password_app_pairing::Asks,
    pub password_app_told: Option<crate::password_app_pairing::ToldState>,
    pub(crate) extension_loads: HashMap<ProfileId, crate::extensions::ExtensionLoad>,
    pub extension_watched: HashSet<ProfileId>,
    pub(crate) extension_install_notices: crate::extensions::ExtensionInstallNotices,
    pub(crate) crx_installs: Arc<AtomicUsize>,
    pub(crate) action_refresh: crate::extensions::ActionRefresh,
    pub toolbar_snapshots: HashMap<WindowId, (Option<TabId>, ExtensionList)>,
    pub snapshots_pending: HashSet<WindowId>,
    pub popups: HashMap<WindowId, crate::extensions::PopupEntry>,
    pub popup_tabs: HashMap<EngineTabId, WindowId>,
    pub engine_made_unshown: HashSet<WindowId>,
    pub engine_made: HashSet<WindowId>,
    pub engine_popups: HashSet<WindowId>,
    pub(crate) page_first: crate::page_first::PageFirstWindows,
    pub side_panels: HashMap<WindowId, crate::extensions::SidePanelEntry>,
    pub pin_dialogs: HashSet<WindowId>,
    pub media: crate::media::MediaState,
    pub share: crate::screen_share::ShareState,
    pub unlocked: crate::import_run::UnlockedKeys,
    pub page_scroll_direction: Option<bool>,
    pub new_tab_pages: crate::new_tab_pages::NewTabPages,
    pub import: Option<ImportProgress>,
    pub import_runs: u64,
    pub import_groups_made: usize,
    pub import_tabs_lost: usize,
    pub import_favorites_lost: usize,
    #[cfg(test)]
    pub import_batches_refused: usize,
    pub import_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub import_browsers: Option<Vec<ardia_ui::host_data::ImportBrowser>>,
    pub import_browser_scans: u64,
    pub sync_status: SyncStatus,
    pub sync_refresh: SyncRefreshState,
    pub sync_folder_probe: crate::sync_status::FolderProbe,
    pub cast_screens: HashSet<i32>,
    pub imported_folders: Option<crate::bookmark_merge::ImportedFolders>,
    pub window_failures: HashMap<WindowId, u32>,
    pub unattached: HashMap<WindowId, (u64, ardia_engine::Rect)>,
    pub menu_signature: Option<u64>,
    pub pin_handoffs: crate::pin_handoff::Handoffs,
    pub(crate) pin_links: HashMap<u64, (crate::links::LinkTab, Vec<crate::links::Batch>)>,
    pub pin_moves: Vec<futures::channel::oneshot::Sender<()>>,
    pub tab_pictures: crate::tab_pictures::TabPictures,
    pub capture: crate::capture::Captures,
    pub webkit: crate::webkit::tabs::WebKitBook,
    pub lifecycle: crate::tab_lifecycle::LifecycleBook,
    pub typed_redirects: crate::typed_redirects::TypedRedirectWatch,
}

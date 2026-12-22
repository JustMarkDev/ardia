pub mod chosen;
pub mod enter_keys;
pub mod frame;
pub mod hero;
mod index;
pub(crate) use index::IndexReady;
pub mod key_loss;
pub mod labels;
pub mod motion;
pub mod organize;
pub mod provider_queries;
pub mod pulse;
mod selection;
mod start_rows;
#[cfg(test)]
mod switch_to_tab_tests;
pub mod view;

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, Weak};

use ardia_state::bookmarks::BookmarkTree;
use ardia_state::commands::{COMMANDS, Command};
use ardia_state::history::History;
use ardia_state::omnibox::bar_keywords::keyword_strings;
use ardia_state::omnibox::engines::SearchEngine;
use ardia_state::omnibox::providers::{
    ExtensionCandidate, ExtensionOpen, PluginProvider, ProviderConfig, ProviderRow,
    ProviderSection, QUERY_SLOT, ROWS_PER_PROVIDER, match_provider_rows, provider_configs,
};
use ardia_state::omnibox::site_search::{
    KeyModifiers, KeywordProvider, ScopeKey, ScopeSources, SearchScope, SiteSearchKey,
    SiteSearchKeyState, keyword_by_space, keyword_scope_with_hosts, offered_site_search_with_hosts,
    scoped_search_url, site_search_key,
};
use ardia_state::omnibox::suggest::{
    CommandAction, OpenTabRow, PreparedAction, SuggestOptions, Suggestion, SuggestionIndex,
    SuggestionResult, SuggestionSession,
};
use ardia_state::omnibox::typed_redirects::TypedRedirects;
use ardia_state::omnibox::url::{preserve_chrome_scheme, resolve_input};
use ardia_state::omnibox::{Bangs, SuggestRequest};
use ardia_state::settings::{NewTabCommandBar, Settings};
use ardia_state::windows::{CommandBarPlacementState, NewTabTarget};
use ardia_state::{BrowserState, TabId, WindowId};
use gpui::{AppContext, Entity, Pixels, Point, Window};

use crate::keybindings;
use crate::primitives::text_input::{InputStyle, TextInput};

pub use frame::Variant;
use start_rows::{StartRows, open_tab_start};
pub use view::command_panel;

pub const SUGGESTION_LIMIT: usize = 8;
pub const ADD_CHIP_OTHER_TABS: usize = 12;
pub const PROVIDER_MAX_QUERY: usize = 512;

struct IndexKey {
    profile: ardia_state::ProfileId,
    data_store: String,
    history: Option<Arc<History>>,
    bookmarks: Option<Weak<BookmarkTree>>,
    redirects: Option<Weak<TypedRedirects>>,
}

fn same_weak<T>(seen: &Option<Weak<T>>, current: Option<&Arc<T>>) -> bool {
    match (seen, current) {
        (None, None) => true,
        (Some(seen), Some(current)) => std::ptr::eq(seen.as_ptr(), Arc::as_ptr(current)),
        _ => false,
    }
}

impl IndexKey {
    fn of(
        profile: ardia_state::ProfileId,
        data_store: String,
        history: Option<&Arc<History>>,
        bookmarks: Option<&Arc<BookmarkTree>>,
        redirects: Option<&Arc<TypedRedirects>>,
    ) -> Self {
        IndexKey {
            profile,
            data_store,
            history: history.cloned(),
            bookmarks: bookmarks.map(Arc::downgrade),
            redirects: redirects.map(Arc::downgrade),
        }
    }

    fn same_inputs(
        &self,
        profile: &ardia_state::ProfileId,
        data_store: &str,
        bookmarks: Option<&Arc<BookmarkTree>>,
        redirects: Option<&Arc<TypedRedirects>>,
    ) -> bool {
        self.profile == *profile
            && self.data_store == data_store
            && same_weak(&self.bookmarks, bookmarks)
            && same_weak(&self.redirects, redirects)
    }
}

pub struct PanelRequest<'a> {
    pub text: &'a str,
    pub new_tab: Option<NewTabTarget>,
    pub placement: CommandBarPlacementState,
    pub style: InputStyle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disposition {
    Current,
    NewTab,
    NewWindow,
    Split,
}

impl Disposition {
    pub fn of(meta: bool, alt: bool, shift: bool) -> Self {
        if alt {
            Disposition::Split
        } else if meta {
            Disposition::NewTab
        } else if shift {
            Disposition::NewWindow
        } else {
            Disposition::Current
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelKey {
    PageUp,
    PageDown,
    Previous,
    Next,
    Tab,
    LeaveScope,
    RemoveSelected,
    Enter {
        meta: bool,
        alt: bool,
        shift: bool,
        ctrl: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum PanelMsg {
    Key(PanelKey),
    Pick(usize),
    Remove(usize),
    Go,
    AddMenu(Option<Point<Pixels>>),
    SwitchTo(TabId),
    OpenFile,
    Dictate,
    SiteControls,
    RowsHovered(bool),
    Copying,
}

#[derive(Clone, Debug)]
struct WaitingRows {
    key: String,
    result: SuggestionResult,
    completion: String,
    offered: Option<SearchScope>,
}

pub fn same_rows(a: &[Suggestion], b: &[Suggestion]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.key() == y.key())
}

pub fn rows_wait(
    holding: bool,
    shown_key: Option<&str>,
    shown: &[Suggestion],
    key: &str,
    next: &[Suggestion],
) -> bool {
    holding && shown_key == Some(key) && !shown.is_empty() && !same_rows(shown, next)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Stay,
    Close,
    Go {
        url: String,
        disposition: Disposition,
    },
    Switch {
        tab: TabId,
        url: String,
        disposition: Disposition,
    },
    Command(String),
    Copy(String),
    Remove(String),
    Bookmarklet(String),
    Extension {
        id: String,
        open: ExtensionOpen,
    },
}

#[derive(Clone)]
struct IndexedState {
    index: Arc<SuggestionIndex>,
}

struct IndexCache {
    key: IndexKey,
    data: Arc<OnceLock<IndexedState>>,
    build: index::Build,
}

struct HostsCache {
    tabs: Weak<ardia_state::state::TabMap>,
    profile: ardia_state::ProfileId,
    hosts: Arc<std::collections::HashSet<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandTOrigin {
    pub opened: TabId,
    pub from: TabId,
}

pub struct CommandPanel {
    pub input: Entity<TextInput>,
    pub result: SuggestionResult,
    pub selected: Option<usize>,
    scroll: gpui::ScrollHandle,
    pub new_tab: Option<NewTabTarget>,
    pub placement: CommandBarPlacementState,
    pub variant: Variant,
    pub scope: Option<SearchScope>,
    pub offered: Option<SearchScope>,
    pub add_menu: Option<Point<Pixels>>,
    pub hero_tab: Option<TabId>,
    pub came_from: Option<CommandTOrigin>,
    pub incognito: bool,
    pub extensions: Vec<ExtensionCandidate>,
    pub providers: Vec<ActiveProvider>,
    pub keyword_scopes: bool,
    provider_rows: HashMap<String, (String, Vec<ProviderRow>)>,
    provider_round: u64,
    provider_tasks: Vec<gpui::Task<()>>,
    provider_enter: Option<ProviderEnter>,
    remote: Vec<String>,
    remote_sites: Vec<(String, String)>,
    remote_for: String,
    remote_round: u64,
    remote_task: Option<gpui::Task<()>>,
    typed: String,
    edited: bool,
    completion: String,
    prevent_inline: bool,
    scope_from: String,
    initial_text: String,
    split_from: bool,
    hero_saved: HashMap<TabId, String>,
    session: SuggestionSession<ardia_state::state::TabMap>,
    index: Option<IndexCache>,
    pending_index: Option<index::PendingIndex>,
    hosts: Option<HostsCache>,
    action_window: Option<WindowId>,
    base_actions: Option<(u64, bool, Vec<Arc<PreparedAction>>)>,
    actions: Vec<Arc<PreparedAction>>,
    open: bool,
    shown_rows_key: Option<String>,
    waiting_rows: Option<WaitingRows>,
    pointer_over_rows: bool,
    freed_rows_key: Option<String>,
    counted_held_key: Option<String>,
    page_url_copied: bool,
}

fn window_actions(state: &BrowserState, window: Option<&str>) -> Vec<CommandAction> {
    let Some(window) = window.filter(|w| state.window(w).is_some()) else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    if ardia_state::duplicate_tabs::has_duplicate_tabs(state, window) {
        let id = Command::CloseDuplicateTabs.id();
        rows.push(CommandAction {
            id: id.to_owned(),
            title: Command::CloseDuplicateTabs.spec().command_bar_title(None),
            keywords: keyword_strings(id),
            hint: None,
            icon: spec_symbol(Command::CloseDuplicateTabs, None),
        });
    }
    if ardia_state::tidy::can_tidy_pins(state, window) {
        let id = Command::TidyPins.id();
        rows.push(CommandAction {
            id: id.to_owned(),
            title: Command::TidyPins.spec().command_bar_title(None),
            keywords: keyword_strings(id),
            hint: None,
            icon: spec_symbol(Command::TidyPins, None),
        });
    }
    let target = crate::sidebar::sort_tabs::SortTarget::window(&ardia_state::WindowId::new(window));
    if crate::sidebar::sort_tabs::sortable_count(state, &target) >= 2 {
        let spec = Command::SortTabs.spec();
        for variant in spec.variants {
            let id = format!("{}:{}", Command::SortTabs.id(), variant.arg);
            rows.push(CommandAction {
                title: spec.command_bar_title(Some(variant.arg)),
                hint: None,
                icon: spec_symbol(Command::SortTabs, Some(variant.arg)),
                keywords: keyword_strings(&id),
                id,
            });
        }
    }
    rows.extend(mute_actions(state, window));
    rows
}

fn mute_actions(state: &BrowserState, window: &str) -> Vec<CommandAction> {
    let tab = state.shown_page(window);
    let Some(tab) = tab else {
        return Vec::new();
    };
    let mute = ardia_state::mute::mute_state(state, tab);
    let id = Command::ToggleMute.id();
    let site_id = format!("{id}:site");
    vec![
        CommandAction {
            id: id.to_owned(),
            title: ardia_state::mute::mute_title(mute).to_owned(),
            keywords: keyword_strings(id),
            hint: None,
            icon: spec_symbol(Command::ToggleMute, None),
        },
        CommandAction {
            title: ardia_state::mute::site_mute_title(mute).to_owned(),
            keywords: keyword_strings(&site_id),
            hint: None,
            icon: spec_symbol(Command::ToggleMute, Some("site")),
            id: site_id,
        },
    ]
}

fn spec_symbol(command: Command, arg: Option<&str>) -> Option<String> {
    let spec = command.spec();
    arg.and_then(|arg| spec.variants.iter().find(|v| v.arg == arg))
        .and_then(|v| v.symbol)
        .or(spec.symbol)
        .map(str::to_owned)
}

fn needs_a_window(command: Command) -> bool {
    matches!(
        command,
        Command::CloseDuplicateTabs | Command::SortTabs | Command::ToggleMute | Command::TidyPins
    )
}

fn base_actions(platform: crate::platform::Platform, incognito: bool) -> Vec<CommandAction> {
    COMMANDS
        .iter()
        .filter(|spec| !spec.command.id().starts_with("std:"))
        .filter(|spec| spec.offered_on(platform) && !needs_a_window(spec.command))
        .filter(|spec| !incognito || spec.command != Command::ToggleAdaptiveDarkModeForSite)
        .filter(|spec| spec.variants.is_empty() || spec.chooses.is_some())
        .flat_map(|spec| {
            let base = spec.command.id();
            let mut rows = Vec::new();
            if spec.chooses.is_some() {
                for variant in spec.variants {
                    let id = format!("{base}:{}", variant.arg);
                    let mut keywords = vec![spec.title.to_lowercase()];
                    keywords.extend(keyword_strings(&id));
                    rows.push(CommandAction {
                        title: spec.command_bar_title(Some(variant.arg)),
                        hint: None,
                        icon: variant.symbol.or(spec.symbol).map(str::to_owned),
                        id,
                        keywords,
                    });
                }
            } else {
                rows.push(CommandAction {
                    id: base.to_owned(),
                    title: spec.command_bar_title(None),
                    keywords: keyword_strings(base),
                    hint: None,
                    icon: spec.symbol.map(str::to_owned),
                });
            }
            rows
        })
        .collect()
}

impl CommandPanel {
    fn refresh_actions(&mut self, state: &BrowserState, cx: &gpui::App) {
        if self.actions.is_empty() {
            let window = self.action_window.as_ref().map(|id| id.as_str());
            keybindings::with_hint_map(state, |map, platform, key| {
                let prepare = |mut action: CommandAction| {
                    action.hint = map
                        .primary(&action.id)
                        .map(|shortcut| shortcut.format(platform));
                    PreparedAction::new(action)
                };
                if self
                    .base_actions
                    .as_ref()
                    .is_none_or(|(seen, private, _)| *seen != key || *private != self.incognito)
                {
                    let actions = base_actions(platform, self.incognito)
                        .into_iter()
                        .map(prepare)
                        .collect();
                    self.base_actions = Some((key, self.incognito, actions));
                }
                if let Some((_, _, base)) = &self.base_actions {
                    self.actions.extend_from_slice(base);
                }
                self.actions
                    .extend(window_actions(state, window).into_iter().map(prepare));
            });
            self.actions.extend(
                organize::organize_actions(state, window)
                    .into_iter()
                    .map(PreparedAction::new),
            );
        }
        let fresh = crate::plugins::commands::actions(self.incognito, cx);
        let is_plugin = |action: &&CommandAction| crate::plugins::commands::is_action(&action.id);
        if self
            .actions
            .iter()
            .map(|p| p.action())
            .filter(is_plugin)
            .eq(fresh.iter())
        {
            return;
        }
        self.actions.retain(|p| !is_plugin(&p.action()));
        self.actions
            .extend(fresh.into_iter().map(PreparedAction::new));
    }
}

pub fn placeholder(scope: Option<&SearchScope>, incognito: bool) -> String {
    match scope {
        Some(scope) => crate::i18n::tf("Search {name}", &[("name", scope.name.as_str())]),
        None if incognito => crate::i18n::t("Search privately or enter address").to_owned(),
        None => crate::i18n::t("Search or enter address").to_owned(),
    }
}

pub fn force_search_url(
    scope: Option<&SearchScope>,
    text: &str,
    engine: &SearchEngine,
) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    Some(match scope {
        Some(scope) => scoped_search_url(scope, text, engine),
        None => engine.search_url(text),
    })
}

pub fn www_guess(text: &str) -> Option<String> {
    let word = text.trim();
    (!word.is_empty()
        && !word.contains(|c: char| c.is_whitespace() || matches!(c, '.' | '/' | ':')))
    .then(|| format!("https://www.{word}.com"))
}

impl CommandPanel {
    pub fn new(cx: &mut gpui::App) -> Self {
        Self::with_input(cx.new(|cx| {
            TextInput::new("Search or enter address", cx)
                .folding_pasted_lines()
                .passing_idle_history()
        }))
    }

    fn with_input(input: Entity<TextInput>) -> Self {
        CommandPanel {
            input,
            result: SuggestionResult::default(),
            selected: None,
            scroll: gpui::ScrollHandle::new(),
            new_tab: None,
            placement: CommandBarPlacementState::Field,
            variant: Variant::Panel,
            scope: None,
            offered: None,
            add_menu: None,
            hero_tab: None,
            came_from: None,
            incognito: false,
            extensions: Vec::new(),
            providers: Vec::new(),
            keyword_scopes: true,
            provider_rows: HashMap::new(),
            provider_round: 0,
            provider_tasks: Vec::new(),
            provider_enter: None,
            remote: Vec::new(),
            remote_sites: Vec::new(),
            remote_for: String::new(),
            remote_round: 0,
            remote_task: None,
            typed: String::new(),
            edited: false,
            completion: String::new(),
            prevent_inline: false,
            scope_from: String::new(),
            initial_text: String::new(),
            split_from: false,
            hero_saved: HashMap::new(),
            session: SuggestionSession::default(),
            index: None,
            pending_index: None,
            hosts: None,
            action_window: None,
            base_actions: None,
            actions: Vec::new(),
            open: false,
            shown_rows_key: None,
            waiting_rows: None,
            pointer_over_rows: false,
            freed_rows_key: None,
            counted_held_key: None,
            page_url_copied: false,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn is_hero(&self) -> bool {
        self.open && self.variant.hero()
    }

    pub fn copies_page_url(&self, page_url: Option<&str>, cx: &gpui::App) -> bool {
        let input = self.input.read(cx);
        self.open
            && !self.variant.hero()
            && self.new_tab.is_none()
            && !self.initial_text.is_empty()
            && page_url == Some(self.initial_text.as_str())
            && input.text() == self.initial_text
            && input.selection() == (0..input.text().len())
    }

    pub fn note_page_url_copied(&mut self) {
        self.page_url_copied = true;
    }

    pub fn take_page_url_copied(&mut self) -> bool {
        std::mem::take(&mut self.page_url_copied)
    }

    pub fn typed(&self) -> &str {
        &self.typed
    }

    pub fn shown_completion(&self) -> &str {
        if self.previewing() {
            ""
        } else {
            &self.completion
        }
    }

    pub fn previewing(&self) -> bool {
        self.selected_index() > 0 && !self.idle()
    }

    pub fn is_clean(&self, cx: &gpui::App) -> bool {
        self.add_menu.is_none()
            && !self.previewing()
            && self.scope.is_none()
            && self.completion.is_empty()
            && self.input.read(cx).text().is_empty()
    }

    pub fn idle(&self) -> bool {
        self.new_tab.is_some() && self.scope.is_none() && self.typed.trim().is_empty()
    }

    fn compact_at_start(&self, settings: &Settings) -> bool {
        self.idle() && self.compact_mode(settings)
    }

    fn compact_mode(&self, settings: &Settings) -> bool {
        self.new_tab.is_some() && settings.new_tab_command_bar == NewTabCommandBar::Compact
    }

    pub(crate) fn start_rows_changed(&self, before: &Settings, after: &Settings) -> bool {
        !std::ptr::eq(before, after)
            && self.open
            && self.idle()
            && StartRows::of(before) != StartRows::of(after)
    }

    pub(crate) fn refresh_start_rows(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        cx: &mut gpui::App,
    ) {
        self.refresh(state, window, false, ardia_state::store::now_ms(), cx);
    }

    pub fn go_enabled(&self) -> bool {
        !self.variant.hero() || !self.typed.trim().is_empty() || self.previewing()
    }

    pub fn list_shown(&self) -> bool {
        !self.result.items.is_empty()
    }

    fn reset_bar(&mut self) {
        self.pending_index = None;
        self.typed.clear();
        self.edited = false;
        self.completion.clear();
        self.prevent_inline = false;
        self.scope = None;
        self.offered = None;
        self.scope_from.clear();
        self.selected = None;
        self.scroll = gpui::ScrollHandle::new();
        self.add_menu = None;
        self.result = SuggestionResult::default();
        self.remote.clear();
        self.provider_rows.clear();
        self.cancel_provider_round();
        self.provider_enter = None;
        self.remote_sites.clear();
        self.remote_for.clear();
        self.cancel_remote();
        self.shown_rows_key = None;
        self.waiting_rows = None;
        self.hosts = None;
        self.session.invalidate();
    }

    pub fn prepare(
        &mut self,
        state: &BrowserState,
        request: PanelRequest<'_>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let PanelRequest {
            text,
            new_tab,
            placement,
            style,
        } = request;
        let variant = if new_tab.is_some() || placement == CommandBarPlacementState::Centred {
            Variant::Floating
        } else {
            Variant::Panel
        };
        self.start(
            state, variant, text, new_tab, placement, style, true, window, cx,
        );
    }

    pub fn prepare_variant(
        &mut self,
        state: &BrowserState,
        variant: Variant,
        request: PanelRequest<'_>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let PanelRequest {
            text,
            new_tab,
            placement,
            style,
        } = request;
        self.start(
            state, variant, text, new_tab, placement, style, true, window, cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn start(
        &mut self,
        state: &BrowserState,
        variant: Variant,
        text: &str,
        new_tab: Option<NewTabTarget>,
        placement: CommandBarPlacementState,
        style: InputStyle,
        select_all: bool,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        if self.is_hero() {
            self.save_hero(cx);
        }
        self.reset_bar();
        self.open = true;
        self.variant = variant;
        self.new_tab = new_tab;
        self.placement = placement;
        self.initial_text = text.to_owned();
        self.typed = text.to_owned();
        self.hero_tab = None;
        self.action_window = state.focus_order.first().cloned();
        self.actions.clear();
        let incognito = self.incognito;
        self.input.update(cx, |input, cx| {
            input.set_style(style, cx);
            input.set_placeholder(placeholder(None, incognito), cx);
            input.set_text(text, select_all, cx);
        });
        crate::primitives::text_input::focus_input(&self.input, window, cx);
    }

    pub fn open_hero(
        &mut self,
        state: &BrowserState,
        tab: &TabId,
        style: InputStyle,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let incognito = self.incognito;
        self.hero_saved.retain(|id, _| state.tabs.contains_key(id));
        let saved = self.hero_saved.remove(tab).unwrap_or_default();
        self.reset_bar();
        self.open = true;
        self.variant = Variant::Hero;
        self.new_tab = None;
        self.placement = CommandBarPlacementState::Centred;
        self.initial_text.clear();
        self.typed = saved.clone();
        self.edited = !saved.is_empty();
        self.hero_tab = Some(tab.clone());
        self.action_window = state.tab(tab.as_str()).map(|t| t.window_id.clone());
        self.actions.clear();
        self.input.update(cx, |input, cx| {
            input.set_style(style, cx);
            input.set_placeholder(placeholder(None, incognito), cx);
            input.set_text(saved, false, cx);
        });
        crate::primitives::text_input::focus_input(&self.input, window, cx);
    }

    pub fn focus_hero(&mut self, select_all: bool, window: &mut Window, cx: &mut gpui::App) {
        if select_all {
            self.input.update(cx, |input, cx| input.select_all_text(cx));
        }
        crate::primitives::text_input::focus_input(&self.input, window, cx);
    }

    fn save_hero(&mut self, cx: &gpui::App) {
        if let Some(tab) = self.hero_tab.clone() {
            let text = self.input.read(cx).typed().to_owned();
            if text.is_empty() {
                self.hero_saved.remove(&tab);
            } else {
                self.hero_saved.insert(tab, text);
            }
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        self.reset_bar();
        self.pointer_over_rows = false;
        self.freed_rows_key = None;
        self.hero_tab = None;
    }

    pub fn close_hero(&mut self, cx: &gpui::App) {
        self.save_hero(cx);
        self.close();
    }

    fn space_scope(
        &mut self,
        keyword: &str,
        state: &BrowserState,
        window: &WindowId,
        indexed: &IndexedState,
    ) -> Option<SearchScope> {
        let engines = state.search_engines();
        let hosts = self.tab_hosts(state, window);
        let keywords = keyword_providers(&self.providers);
        keyword_scope_with_hosts(
            keyword,
            &ScopeSources {
                engines: &engines,
                custom_sites: &state.settings.custom_site_searches,
                hosts: &[],
                providers: &keywords,
                hosts_sorted: true,
            },
            &|host| indexed.index.has_host(host) || hosts.contains(host),
        )
    }

    pub fn refresh(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        deleting: bool,
        now: i64,
        cx: &mut gpui::App,
    ) {
        let _span = ardia_profile::span(ardia_profile::Span::OmniboxQuery);
        let before = self.typed.clone();
        let next = self.input.read(cx).typed().to_owned();
        self.shown_rows_key = None;
        let keyword = self
            .pending_index
            .take()
            .and_then(|pending| pending.keyword)
            .filter(|keyword| next.starts_with(&keyword.from))
            .or_else(|| keyword_by_space(&before, &next));
        if self.scope.is_none()
            && self.keyword_scopes
            && let Some(by_space) = keyword
        {
            let Some(indexed) = self.prepare_suggestions(state, window, cx) else {
                self.prevent_inline = deleting || selection::inserted_many(&before, &next);
                self.typed = next;
                self.edited = true;
                self.defer_rows();
                self.pending_index.get_or_insert_default().keyword = Some(by_space);
                return;
            };
            if let Some(scope) = self.space_scope(&by_space.keyword, state, window, &indexed) {
                self.scope = Some(scope);
                self.scope_from = by_space.from;
                self.typed = next[self.scope_from.len()..].to_owned();
                self.forget_remote();
                self.edited = true;
                self.input.update(cx, |input, cx| {
                    input.set_text(self.typed.clone(), false, cx)
                });
                self.rebuild(state, window, true, now, cx);
                return;
            }
        }
        self.typed = next;
        self.edited = true;
        self.split_from = state
            .active_tab(window.as_str())
            .is_some_and(|t| !t.url.is_empty());
        if !self.remote_fits_typed() || self.remote_request(state, window).is_none() {
            self.forget_remote();
        }
        let prevent = deleting || selection::inserted_many(&before, &self.typed);
        self.rebuild(state, window, prevent, now, cx);
    }

    fn queries_index(&self) -> bool {
        self.scope.is_some() || !self.typed.trim().is_empty()
    }

    fn rebuild(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        prevent_inline: bool,
        now: i64,
        cx: &mut gpui::App,
    ) {
        self.prevent_inline = prevent_inline;
        if self.pending_index.is_some() {
            return;
        }
        let indexed = if self.queries_index() {
            let Some(indexed) = self.prepare_suggestions(state, window, cx) else {
                self.defer_rows();
                return;
            };
            self.refresh_actions(state, cx);
            Some(indexed)
        } else {
            None
        };
        let result = match &indexed {
            Some(indexed) => self.suggest(state, window, prevent_inline, now, &indexed.index),
            None if self.idle() => open_tab_start(state, window),
            None => SuggestionResult::default(),
        };
        let completion = if prevent_inline || self.scope.is_some() {
            String::new()
        } else {
            result.completion.clone()
        };
        let offered = if let Some(indexed) = &indexed
            && self.scope.is_none()
            && self.edited
            && matches!(
                result.items.first(),
                Some(Suggestion::Page { .. } | Suggestion::Search { .. })
            ) {
            let engines = state.search_engines();
            let hosts = self.tab_hosts(state, window);
            let keywords = keyword_providers(&self.providers);
            let sources = ScopeSources {
                engines: &engines,
                custom_sites: &state.settings.custom_site_searches,
                hosts: &[],
                providers: &keywords,
                hosts_sorted: true,
            };
            offered_site_search_with_hosts(&self.typed, &completion, &sources, &|host| {
                indexed.index.has_host(host) || hosts.contains(host)
            })
        } else {
            None
        };
        let waiting = WaitingRows {
            key: self.rows_key(),
            result,
            completion,
            offered,
        };
        if self.freed_rows_key.as_deref() != Some(waiting.key.as_str()) {
            self.freed_rows_key = None;
        }
        let holding = self.pointer_over_rows && self.freed_rows_key.is_none();
        if rows_wait(
            holding,
            self.shown_rows_key.as_deref(),
            &self.result.items,
            &waiting.key,
            &waiting.result.items,
        ) {
            if self.counted_held_key.as_deref() != Some(waiting.key.as_str()) {
                self.counted_held_key = Some(waiting.key.clone());
                ardia_telemetry::counts::count("command_bar_rows_held");
            }
            self.waiting_rows = Some(waiting);
            return;
        }
        self.show_rows(waiting, cx);
    }

    fn show_rows(&mut self, rows: WaitingRows, cx: &mut gpui::App) {
        self.waiting_rows = None;
        if self.scope.is_none()
            && rows.result.items.iter().any(|item| {
                matches!(item, Suggestion::Page { url, tab_id: None, .. }
                    if self.remote_sites.iter().any(|(site, _)| site == url))
            })
        {
            ardia_telemetry::counts::count("command_bar_site_suggestions");
        }
        if self.shown_rows_key.as_ref() != Some(&rows.key)
            || !same_rows(&self.result.items, &rows.result.items)
        {
            self.set_selection((!rows.result.items.is_empty()).then_some(0));
        }
        self.shown_rows_key = Some(rows.key);
        self.completion = rows.completion;
        self.offered = rows.offered;
        self.result = rows.result;
        if !self.shown_completion().is_empty() {
            ardia_telemetry::counts::count("command_bar_inline_completions");
            if self.result.exact_action_yielded {
                ardia_telemetry::counts::count("command_bar_exact_action_yielded");
            }
        }
        self.apply_field(cx);
    }

    fn rows_key(&self) -> String {
        let (kind, name) = self.scope.as_ref().map_or((String::new(), ""), |s| {
            (format!("{:?}", s.kind), s.name.as_str())
        });
        format!("{kind}:{name}:{}", self.typed)
    }

    pub fn rows_held(&self) -> bool {
        self.waiting_rows.is_some()
    }

    pub fn release_rows(&mut self, cx: &mut gpui::App) {
        self.freed_rows_key = self.shown_rows_key.clone();
        self.show_waiting_rows(cx);
    }

    fn show_waiting_rows(&mut self, cx: &mut gpui::App) {
        let Some(rows) = self.waiting_rows.take() else {
            return;
        };
        let held = held_key(&self.result.items, self.selected_index(), &self.typed);
        self.show_rows(rows, cx);
        self.follow_held(held, cx);
    }

    fn follow_held(&mut self, held: Option<String>, cx: &mut gpui::App) {
        if let Some(at) = held_index(&self.result.items, held.as_deref())
            && Some(at) != self.selected
        {
            self.select(at, cx);
        }
    }

    fn release_rows_after_key(&mut self, cx: &mut gpui::App) {
        if self.rows_held() {
            ardia_telemetry::counts::count("command_bar_held_rows_key_moves");
            self.release_rows(cx);
        }
    }

    pub fn rows_hovered(&mut self, over: bool, cx: &mut gpui::App) {
        if self.pointer_over_rows == over {
            return;
        }
        self.pointer_over_rows = over;
        if !over {
            self.freed_rows_key = None;
            self.show_waiting_rows(cx);
        }
    }

    pub fn page_to(&mut self, index: usize, cx: &mut gpui::App) {
        self.select(index, cx);
        self.release_rows_after_key(cx);
    }

    fn suggest(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        prevent_inline: bool,
        now: i64,
        index: &Arc<SuggestionIndex>,
    ) -> SuggestionResult {
        let profile = Self::profile_of(state, window);
        let default_engine = state.default_search_engine();
        let scoped_engine = self
            .scope
            .as_ref()
            .and_then(|scope| scope.engine_id.as_ref())
            .and_then(|id| state.search_engines().into_iter().find(|e| &e.id == id));
        let bangs = Bangs::bundled_for(&self.typed)
            .map(|bangs| bangs.with_custom(&state.settings.custom_search_engines));
        let active = state.shown_page(window.as_str());
        let current_page = active.filter(|_| self.new_tab.is_none());
        let mut options = SuggestOptions::new(&default_engine, now);
        options.limit = SUGGESTION_LIMIT;
        options.prepared_actions = &self.actions;
        let groups = organize::groups::actions(state, window.as_str(), &self.typed);
        groups.apply_to(&mut options);
        options.current_tab = Self::switch_exempt(&self.came_from, state, window);
        options.current_url = current_page.map(|t| t.url.as_str());
        options.prevent_inline = prevent_inline;
        options.bangs = bangs.as_ref();
        options.switch_to_open_tab = state.settings.command_bar_switch_to_tab;
        options.scope = self.scope.as_ref();
        let sections = self.provider_sections();
        options.providers = &sections;
        options.extensions = &self.extensions;
        if self.remote_fits_typed() && !self.in_custom_site_scope() {
            options.remote = &self.remote;
            if self.scope.is_none() {
                options.remote_sites = &self.remote_sites;
            }
        }
        if let Some(engine) = &scoped_engine {
            options.engine = engine;
        }
        self.session.suggest(
            &self.typed,
            index,
            &state.tabs,
            index::tab_rows(state, &profile),
            &options,
        )
    }

    pub fn field_text(&self) -> String {
        match self.preview() {
            Some(text) => text,
            None => format!("{}{}", self.typed, self.completion),
        }
    }

    fn preview(&self) -> Option<String> {
        self.previewing()
            .then(|| labels::preview_text(self.chosen()).unwrap_or_else(|| self.typed.clone()))
    }

    fn apply_field(&mut self, cx: &mut gpui::App) {
        let preview = self.preview();
        let typed = self.typed.clone();
        let completion = self.completion.clone();
        let hint = placeholder(self.scope.as_ref(), self.incognito);
        self.input.update(cx, |input, cx| {
            input.set_placeholder(hint, cx);
            match preview {
                Some(text) => {
                    if input.text() != text {
                        input.set_text(text, false, cx);
                    }
                }
                None => {
                    if input.typed() != typed || input.text() != format!("{typed}{completion}") {
                        input.set_text(typed, false, cx);
                    }
                    input.set_completion(&completion, cx);
                }
            }
        });
    }

    pub fn move_by(&mut self, delta: i32, cx: &mut gpui::App) {
        if self.queue_key(if delta < 0 {
            PanelKey::Previous
        } else {
            PanelKey::Next
        }) {
            return;
        }
        self.step(delta);
        self.apply_field(cx);
        self.release_rows_after_key(cx);
    }

    pub fn chosen(&self) -> Option<&Suggestion> {
        self.selected.and_then(|at| self.result.items.get(at))
    }

    pub fn tab_key(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        shift: bool,
        now: i64,
        cx: &mut gpui::App,
    ) {
        if shift {
            self.move_by(-1, cx);
            return;
        }
        if self.queue_key(PanelKey::Tab) {
            return;
        }
        let key = site_search_key(
            ScopeKey::Tab,
            KeyModifiers::default(),
            &SiteSearchKeyState {
                typed: &self.typed,
                completion: self.shown_completion(),
                scope: self.scope.as_ref(),
                offered: self.shown_offer(),
                scope_from: &self.scope_from,
            },
        );
        match (key, self.chosen()) {
            (Some(SiteSearchKey::Enter { scope, from }), _) => {
                self.enter_scope(state, window, scope, from, now, cx)
            }
            (Some(SiteSearchKey::Accept { text }), _) => {
                self.typed = text;
                self.completion.clear();
                self.rebuild(state, window, true, now, cx);
            }
            (None, Some(Suggestion::Page { url, .. }))
                if url != &self.typed && !is_bookmarklet(url) =>
            {
                self.leave_scope(state, window, Some(url.clone()), now, cx);
            }
            _ => self.move_by(1, cx),
        }
    }

    fn enter_scope(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        scope: SearchScope,
        from: String,
        now: i64,
        cx: &mut gpui::App,
    ) {
        self.scope = Some(scope);
        self.scope_from = from;
        self.typed.clear();
        self.completion.clear();
        self.forget_remote();
        self.edited = true;
        self.input
            .update(cx, |input, cx| input.set_text("", false, cx));
        self.rebuild(state, window, true, now, cx);
    }

    pub fn leave_scope(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        restore: Option<String>,
        now: i64,
        cx: &mut gpui::App,
    ) {
        self.scope = None;
        self.forget_remote();
        if let Some(text) = restore {
            self.typed = text;
            self.edited = true;
        }
        self.completion.clear();
        let typed = self.typed.clone();
        self.input
            .update(cx, |input, cx| input.set_text(typed, false, cx));
        self.rebuild(state, window, true, now, cx);
    }

    pub fn backspace_out_of_scope(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        now: i64,
        cx: &mut gpui::App,
    ) {
        let key = site_search_key(
            ScopeKey::Backspace,
            KeyModifiers::default(),
            &SiteSearchKeyState {
                typed: &self.typed,
                completion: "",
                scope: self.scope.as_ref(),
                offered: None,
                scope_from: &self.scope_from,
            },
        );
        if let Some(SiteSearchKey::Leave { text }) = key {
            self.leave_scope(state, window, Some(text), now, cx);
        }
    }

    pub(crate) fn reset_typed(&mut self) {
        self.reset_bar();
    }

    pub fn escape(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        now: i64,
        cx: &mut gpui::App,
    ) -> Outcome {
        self.add_menu = None;
        if self.previewing() {
            self.select(0, cx);
            return Outcome::Stay;
        }
        if self.scope.is_some() {
            self.leave_scope(state, window, None, now, cx);
            return Outcome::Stay;
        }
        if !self.variant.hero() {
            return Outcome::Close;
        }
        if !self.completion.is_empty() {
            self.completion.clear();
            self.release_rows(cx);
            self.rebuild(state, window, true, now, cx);
            return Outcome::Stay;
        }
        self.reset_bar();
        self.input
            .update(cx, |input, cx| input.set_text("", false, cx));
        Outcome::Stay
    }

    fn text_for_go(&self, cx: &gpui::App) -> String {
        if self.previewing() {
            self.field_text()
        } else if self.edited {
            self.input.read(cx).text().to_owned()
        } else if !self.initial_text.is_empty() {
            self.initial_text.clone()
        } else {
            self.input.read(cx).text().to_owned()
        }
    }

    fn go(&self, url: String, asked: Disposition) -> Outcome {
        if url.is_empty() {
            return Outcome::Stay;
        }
        let disposition = if asked == Disposition::Split && !self.split_from {
            if self.new_tab.is_some() {
                Disposition::NewTab
            } else {
                Disposition::Current
            }
        } else {
            asked
        };
        Outcome::Go { url, disposition }
    }

    pub fn wait_for_provider_on_enter(&mut self, disposition: Disposition) -> bool {
        let Some(scope) = self.scope.as_ref().filter(|scope| {
            scope.kind == ardia_state::omnibox::site_search::ScopeKind::Provider
                && !self.typed.trim().is_empty()
        }) else {
            return false;
        };
        let consent = ardia_telemetry::counts::consent_in_scope();
        ardia_telemetry::counts::add_for(consent.as_ref(), "omnibox_provider_enter_waits", 1);
        let submit = self.provider_enter.take().map(|earlier| earlier.submit);
        self.provider_enter = Some(ProviderEnter {
            typed: self.typed.clone(),
            scope: scope.clone(),
            disposition,
            consent,
            submit: submit.unwrap_or_default(),
        });
        true
    }

    pub fn choose(
        &mut self,
        index: Option<usize>,
        disposition: Disposition,
        engine: &SearchEngine,
        cx: &mut gpui::App,
    ) -> Outcome {
        self.add_menu = None;
        let chosen = index.and_then(|at| self.result.items.get(at)).cloned();
        if chosen.is_some() || self.scope.is_none() {
            let via = chosen.as_ref().and_then(|s| self.result.via_of(s));
            chosen::track_suggestion_chosen(chosen.as_ref(), via);
        }
        let Some(s) = chosen else {
            let text = self.text_for_go(cx);
            if self.wait_for_provider_on_enter(disposition) {
                return Outcome::Stay;
            }
            if let Some(scope) = &self.scope {
                return self.go(scoped_search_url(scope, &text, engine), disposition);
            }
            let url = resolve_input(&text, &engine.url);
            return self.go(preserve_chrome_scheme(&text, url), disposition);
        };
        match s {
            Suggestion::Page {
                tab_id: Some(tab),
                url,
                ..
            } if !(self.new_tab.is_some() && disposition == Disposition::NewTab) => {
                if disposition != Disposition::Current {
                    return self.go(url, disposition);
                }
                Outcome::Switch {
                    tab,
                    url,
                    disposition,
                }
            }
            Suggestion::Calc { value, url, .. } => {
                if disposition != Disposition::Current {
                    return self.go(url, disposition);
                }
                self.typed = value.clone();
                self.completion.clear();
                self.set_selection(Some(0));
                let shown = value.clone();
                self.input
                    .update(cx, |input, cx| input.set_text(shown, true, cx));
                Outcome::Copy(value)
            }
            Suggestion::Action { id, .. } => Outcome::Command(id),
            Suggestion::Extension { id, open, .. } => Outcome::Extension { id, open },
            Suggestion::Page { url, .. } if is_bookmarklet(&url) => Outcome::Bookmarklet(url),
            other => match other.url() {
                Some(url) => self.go(url.to_owned(), disposition),
                None => Outcome::Stay,
            },
        }
    }

    pub fn submit(
        &mut self,
        disposition: Disposition,
        engine: &SearchEngine,
        cx: &mut gpui::App,
    ) -> Outcome {
        if self.queue_key(PanelKey::Enter {
            meta: disposition == Disposition::NewTab,
            alt: disposition == Disposition::Split,
            shift: disposition == Disposition::NewWindow,
            ctrl: false,
        }) {
            return Outcome::Stay;
        }
        let index = (!self.result.items.is_empty()).then(|| self.selected_index());
        self.choose(index, disposition, engine, cx)
    }

    pub fn enter(
        &mut self,
        meta: bool,
        alt: bool,
        shift: bool,
        ctrl: bool,
        engine: &SearchEngine,
        cx: &mut gpui::App,
    ) -> Outcome {
        let text = if self.previewing() {
            self.field_text()
        } else {
            self.typed.clone()
        };
        if meta && shift {
            return match force_search_url(self.scope.as_ref(), &text, engine) {
                Some(url) => self.go(url, Disposition::Current),
                None => Outcome::Stay,
            };
        }
        if ctrl && let Some(url) = www_guess(&text) {
            return self.go(url, Disposition::of(false, false, shift));
        }
        self.submit(Disposition::of(meta, alt, shift), engine, cx)
    }

    pub fn remove_selected(&self) -> Outcome {
        match labels::removable_url(self.chosen()) {
            Some(url) => Outcome::Remove(url.to_owned()),
            None => Outcome::Stay,
        }
    }

    pub fn remove_at(&self, index: usize) -> Outcome {
        match labels::removable_url(self.result.items.get(index)) {
            Some(url) => Outcome::Remove(url.to_owned()),
            None => Outcome::Stay,
        }
    }

    pub fn after_removal(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        now: i64,
        cx: &mut gpui::App,
    ) {
        self.release_rows(cx);
        self.shown_rows_key = None;
        let keep = self.selected;
        self.rebuild(state, window, true, now, cx);
        if let Some(pending) = &mut self.pending_index {
            pending.selection = keep;
        } else if let Some(at) = keep {
            self.select(at, cx);
        }
    }

    fn provider_targets(&self) -> Vec<&ActiveProvider> {
        let query = self.typed.trim();
        if let Some(scope) = &self.scope {
            return match &scope.provider_id {
                Some(id) => self.providers.iter().filter(|p| &p.id == id).collect(),
                None => Vec::new(),
            };
        }
        if query.is_empty()
            || query.starts_with('?')
            || Bangs::bundled_for(query).is_some_and(|bangs| bangs.find(query).is_some())
        {
            return Vec::new();
        }
        self.providers
            .iter()
            .filter(|p| p.keyword.is_none() || p.global)
            .collect()
    }

    fn provider_sections(&self) -> Vec<ProviderSection> {
        let query = self.typed.trim();
        self.provider_targets()
            .into_iter()
            .map(|p| {
                let mut rows = match &p.source {
                    ProviderSource::Config { config, .. }
                        if !(config.global && query.is_empty()) =>
                    {
                        match_provider_rows(&config.rows, &self.typed)
                    }
                    _ => Vec::new(),
                };
                if let Some((asked, extra)) = self.provider_rows.get(&p.id)
                    && asked == query
                {
                    rows.extend(extra.iter().cloned());
                }
                ProviderSection {
                    id: p.id.clone(),
                    title: p.title.clone(),
                    rows,
                }
            })
            .collect()
    }

    pub fn provider_requests(&self) -> Vec<(String, String, ProviderQuery)> {
        let query = self.typed.trim();
        let scoped = self.scope.as_ref().is_some_and(|s| s.provider_id.is_some());
        if self.waiting_for_keyword()
            || (!scoped && query.is_empty())
            || query.chars().count() > PROVIDER_MAX_QUERY
        {
            return Vec::new();
        }
        self.provider_targets()
            .into_iter()
            .filter_map(|p| match &p.source {
                ProviderSource::Plugin => {
                    Some((p.id.clone(), query.to_owned(), ProviderQuery::Plugin))
                }
                ProviderSource::Config {
                    config,
                    remote: true,
                } => {
                    if query.is_empty() || (config.global && looks_like_address(query)) {
                        return None;
                    }
                    let request = config.suggest_request(query)?;
                    Some((
                        p.id.clone(),
                        query.to_owned(),
                        ProviderQuery::Remote {
                            request,
                            template: config.url.clone(),
                        },
                    ))
                }
                ProviderSource::Config { .. } => None,
            })
            .collect()
    }

    pub fn begin_provider_round(&mut self) -> u64 {
        self.cancel_provider_round();
        self.provider_enter = None;
        self.provider_round
    }

    fn cancel_provider_round(&mut self) {
        self.provider_round += 1;
        self.provider_tasks.clear();
    }

    pub fn keep_provider_task(&mut self, task: gpui::Task<()>) {
        self.provider_tasks.push(task);
    }

    pub fn take_provider_rows(
        &mut self,
        answer: ProviderAnswer,
        state: &BrowserState,
        window: &WindowId,
        now: i64,
        cx: &mut gpui::App,
    ) -> Option<Outcome> {
        let ProviderAnswer {
            id,
            query,
            rows,
            round,
        } = answer;
        let (id, query) = (id.as_str(), query.as_str());
        if !self.open || round != self.provider_round || self.typed.trim() != query {
            return None;
        }
        let rows: Vec<ProviderRow> = rows.into_iter().take(ROWS_PER_PROVIDER).collect();
        self.provider_rows.retain(|_, (asked, _)| asked == query);
        self.provider_rows
            .insert(id.to_owned(), (query.to_owned(), rows));
        let held = held_key(&self.result.items, self.selected_index(), &self.typed);
        self.rebuild(state, window, self.prevent_inline, now, cx);
        self.follow_held(held, cx);
        self.provider_enter_outcome(state, cx)
    }

    fn provider_enter_outcome(
        &mut self,
        state: &BrowserState,
        cx: &mut gpui::App,
    ) -> Option<Outcome> {
        let mut wait = self.provider_enter.take()?;
        if wait.typed != self.typed || self.scope.as_ref() != Some(&wait.scope) {
            return None;
        }
        if !matches!(self.result.items.first(), Some(Suggestion::Provider { .. })) {
            self.provider_enter = Some(wait);
            return None;
        }
        wait.submit.settled();
        ardia_telemetry::counts::add_for(
            wait.consent.as_ref(),
            "omnibox_provider_enter_answers",
            1,
        );
        let engine = state.default_search_engine();
        Some(self.choose(Some(0), wait.disposition, &engine, cx))
    }

    fn in_custom_site_scope(&self) -> bool {
        self.scope
            .as_ref()
            .is_some_and(|s| s.custom_site_id.is_some())
    }

    fn remote_key(&self) -> String {
        let scope = self
            .scope
            .as_ref()
            .map_or(String::new(), |s| format!("{}:{}", s.name, s.host));
        format!("{scope}\n{}", self.typed.trim())
    }

    fn remote_fits_typed(&self) -> bool {
        let key = self.remote_key();
        let Some((asked_scope, asked)) = self.remote_for.split_once('\n') else {
            return false;
        };
        let Some((scope, typed)) = key.split_once('\n') else {
            return false;
        };
        asked_scope == scope
            && !typed.is_empty()
            && (typed.starts_with(asked) || asked.starts_with(typed))
    }

    pub fn remote_request(
        &self,
        state: &BrowserState,
        window: &WindowId,
    ) -> Option<(ardia_state::ProfileId, SuggestRequest, String)> {
        let query = self.typed.trim();
        let profile = Self::profile_of(state, window);
        let blocked_scope = matches!(
            self.scope.as_ref().map(|s| s.kind),
            Some(
                ardia_state::omnibox::site_search::ScopeKind::History
                    | ardia_state::omnibox::site_search::ScopeKind::Provider
            )
        ) || self.in_custom_site_scope();
        if self.waiting_for_keyword()
            || !state.settings.search_suggestions
            || profile.is_incognito()
            || query.is_empty()
            || self.idle()
            || blocked_scope
            || ardia_state::omnibox::url::has_known_scheme(query)
        {
            return None;
        }
        if let Some(bangs) = Bangs::bundled_for(query)
            && bangs
                .with_custom(&state.settings.custom_search_engines)
                .find(query)
                .is_some()
        {
            return None;
        }
        let engine = self
            .scope
            .as_ref()
            .and_then(|s| s.engine_id.as_ref())
            .and_then(|id| state.search_engines().into_iter().find(|e| &e.id == id))
            .unwrap_or_else(|| state.default_search_engine());
        let request = engine.suggest_request(query)?;
        Some((profile, request, self.remote_key()))
    }

    pub fn take_remote(
        &mut self,
        ask: &provider_queries::RemoteAsk,
        body: Option<&str>,
        state: &BrowserState,
        window: &WindowId,
        now: i64,
        cx: &mut gpui::App,
    ) {
        if !self.open || ask.round != self.remote_round || ask.key != self.remote_key() {
            return;
        }
        let Some(body) = body else {
            self.drop_remote(state, window, now, cx);
            return;
        };
        let parsed = ardia_state::omnibox::engines::parse_remote_suggestions(body);
        if parsed.queries.is_empty() && parsed.sites.is_empty() {
            self.drop_remote(state, window, now, cx);
            return;
        }
        self.remote = parsed.queries;
        self.remote_sites = parsed.sites;
        self.remote_for = ask.key.clone();
        self.rebuild_for_remote(state, window, now, cx);
    }

    fn forget_remote(&mut self) {
        self.remote.clear();
        self.remote_sites.clear();
        self.remote_for.clear();
    }

    fn drop_remote(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        now: i64,
        cx: &mut gpui::App,
    ) {
        if self.remote_for.is_empty() {
            return;
        }
        let shown = self.remote_fits_typed();
        self.forget_remote();
        if shown {
            self.rebuild_for_remote(state, window, now, cx);
            self.show_waiting_rows(cx);
        }
    }

    fn rebuild_for_remote(
        &mut self,
        state: &BrowserState,
        window: &WindowId,
        now: i64,
        cx: &mut gpui::App,
    ) {
        let held = held_key(&self.result.items, self.selected_index(), &self.typed);
        self.rebuild(state, window, self.prevent_inline, now, cx);
        self.follow_held(held, cx);
    }

    fn shown_offer(&self) -> Option<&SearchScope> {
        self.offered.as_ref().filter(|_| !self.previewing())
    }

    pub fn tab_scope_hint(&self) -> Option<String> {
        self.shown_offer()
            .map(|scope| format!("Search {}  ⇥", scope.name))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ProviderSource {
    Config {
        config: ProviderConfig,
        remote: bool,
    },
    Plugin,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ActiveProvider {
    pub id: String,
    pub title: String,
    pub keyword: Option<String>,
    pub template: Option<String>,
    pub global: bool,
    pub source: ProviderSource,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderAnswer {
    pub id: String,
    pub query: String,
    pub rows: Vec<ProviderRow>,
    pub round: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ProviderEnter {
    typed: String,
    scope: SearchScope,
    disposition: Disposition,
    consent: Option<ardia_telemetry::Consent>,
    submit: index::SubmitWait,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderQuery {
    Remote {
        request: SuggestRequest,
        template: Option<String>,
    },
    Plugin,
}

pub fn active_providers(
    state: &BrowserState,
    window: &WindowId,
    plugins: &[PluginProvider],
    approved: &dyn Fn(&str) -> bool,
) -> Vec<ActiveProvider> {
    let private = state.window(window.as_str()).is_some_and(|w| {
        w.kind == ardia_state::windows::WindowKind::Incognito || w.profile_id.is_incognito()
    });
    let mut out = Vec::new();
    for config in provider_configs(&state.settings.omnibox_providers) {
        let ok = !config.needs_approval() || approved(&config.approval_key);
        if config.global && !ok {
            continue;
        }
        let remote = config.suggest.is_some() && ok && !private;
        if config.global && config.suggest.is_some() && !remote && config.rows.is_empty() {
            continue;
        }
        out.push(ActiveProvider {
            id: config.id.clone(),
            title: config.title.clone(),
            keyword: config.keyword.clone(),
            template: config.url.clone(),
            global: config.global,
            source: ProviderSource::Config { config, remote },
        });
    }
    if private {
        return out;
    }
    let keywords: Vec<String> = out.iter().filter_map(|p| p.keyword.clone()).collect();
    let ids: Vec<String> = out.iter().map(|p| p.id.clone()).collect();
    for plugin in plugins {
        let clash = plugin
            .keyword
            .as_ref()
            .is_some_and(|k| keywords.contains(&k.to_lowercase()));
        if ids.contains(&plugin.id) || clash {
            continue;
        }
        out.push(ActiveProvider {
            id: plugin.id.clone(),
            title: plugin.title.clone(),
            keyword: plugin.keyword.as_ref().map(|k| k.to_lowercase()),
            template: None,
            global: plugin.global,
            source: ProviderSource::Plugin,
        });
    }
    out
}

pub fn keyword_providers(providers: &[ActiveProvider]) -> Vec<KeywordProvider> {
    providers
        .iter()
        .filter_map(|p| {
            let keyword = p.keyword.clone()?;
            let template = p.template.as_deref();
            Some(KeywordProvider {
                id: p.id.clone(),
                title: p.title.clone(),
                keyword,
                host: template.map_or(String::new(), |t| {
                    ardia_state::omnibox::url::host_of(&t.replace(QUERY_SLOT, "q"))
                }),
                url: template.map_or(String::new(), |t| t.replace(QUERY_SLOT, "%s")),
            })
        })
        .collect()
}

fn looks_like_address(text: &str) -> bool {
    ardia_state::omnibox::url::fixup_url(text).is_some()
        || text.split_once(':').is_some_and(|(scheme, _)| {
            scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
        })
}

pub fn extension_candidates(list: &crate::host_data::ExtensionList) -> Vec<ExtensionCandidate> {
    list.items
        .iter()
        .filter(|x| x.enabled)
        .map(|x| ExtensionCandidate {
            id: x.id.clone(),
            title: x.name.clone(),
            icon: None,
            action: x.has_action,
            options: x.options_url.is_some(),
        })
        .filter(|x| x.action || x.options)
        .collect()
}

fn row_identity(row: &Suggestion) -> String {
    match row {
        Suggestion::Page {
            tab_id: Some(tab), ..
        } => format!("tab:{}", tab.as_str()),
        _ => row.key(),
    }
}

pub fn held_key(items: &[Suggestion], selected: usize, typed: &str) -> Option<String> {
    let current = items.get(selected)?;
    (selected > 0 || typed.trim().is_empty()).then(|| row_identity(current))
}

pub fn held_index(items: &[Suggestion], held: Option<&str>) -> Option<usize> {
    let key = held?;
    items.iter().position(|s| row_identity(s) == key)
}

pub fn is_bookmarklet(url: &str) -> bool {
    url.trim_start()
        .get(..11)
        .is_some_and(|head| head.eq_ignore_ascii_case("javascript:"))
}

pub fn other_open_tabs(state: &BrowserState, window: &WindowId) -> Vec<(TabId, String)> {
    let active = state.active_tab(window.as_str()).map(|t| t.id.clone());
    let mut seen = std::collections::HashSet::new();
    crate::sidebar::model::shared_sections(state, window.as_str())
        .ordered_open_tabs()
        .iter()
        .filter_map(|id| state.tab(id.as_str()))
        .filter(|t| !t.url.is_empty() && Some(&t.id) != active.as_ref() && seen.insert(&t.id))
        .take(ADD_CHIP_OTHER_TABS)
        .map(|t| {
            let title = if t.title.is_empty() {
                ardia_state::omnibox::url::display_url(&t.url)
            } else {
                t.title.clone()
            };
            (t.id.clone(), title)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Platform;
    use ardia_state::omnibox::built_in_engines;
    use ardia_state::persistence::session::{LoadOptions, SessionData};

    fn start_world() -> (BrowserState, ardia_state::IdGen, WindowId, WindowId) {
        use ardia_state::actions::Action;
        let ids = ardia_state::IdGen::with_launch("start");
        let mut s = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1_000);
        let mut now = 1_000;
        let mut act = |s: &mut BrowserState, action: Action| {
            now += 1_000;
            s.apply(action, now, &ids).unwrap()
        };
        let open = |s: &mut BrowserState,
                    act: &mut dyn FnMut(
            &mut BrowserState,
            Action,
        ) -> ardia_state::actions::Outcome| {
            act(
                s,
                Action::OpenWindow {
                    kind: ardia_state::windows::WindowKind::Main,
                    profile: None,
                    url: None,
                    frame: None,
                },
            )
            .window
            .unwrap()
        };
        let a = open(&mut s, &mut act);
        let b = open(&mut s, &mut act);
        for (window, url, pin) in [
            (&a, "row.com", Some(ardia_state::model::TabPin::Row)),
            (&a, "tile.com", Some(ardia_state::model::TabPin::TILE)),
            (&a, "one.com", None),
            (&b, "two.com", None),
        ] {
            let tab = act(
                &mut s,
                Action::NewTab {
                    window: window.clone(),
                    tab: ardia_state::actions::NewTab {
                        url: Some(url.into()),
                        ..Default::default()
                    },
                },
            )
            .tab
            .unwrap();
            if pin.is_some() {
                act(&mut s, Action::SetPin { tab, pin });
            }
        }
        (s, ids, a, b)
    }

    fn start_urls(s: &BrowserState, window: &WindowId) -> Vec<String> {
        open_tab_start(s, window)
            .items
            .iter()
            .filter_map(|i| match i {
                Suggestion::Page { url, .. } => Some(url.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn omnibox_groups_localize_actions_and_recheck_the_window_and_profile_on_pick() {
        let (mut state, ids, a, b) = start_world();
        let member = state
            .view_tabs(a.as_str(), None)
            .into_iter()
            .find(|t| t.pin == Some(ardia_state::model::TabPin::Row))
            .unwrap()
            .id
            .clone();
        let id = state
            .apply(
                ardia_state::Action::GroupTabs {
                    tabs: vec![member],
                    name: "设计资料".into(),
                    pinned: true,
                },
                9000,
                &ids,
            )
            .unwrap()
            .group
            .unwrap();
        let actions = crate::i18n::with_locale(crate::i18n::Locale::SimplifiedChinese, || {
            organize::groups::actions(&state, a.as_str(), "资料").other
        });
        assert_eq!(actions[0].title, "打开“设计资料”");
        assert_eq!(actions[1].title, "固定到“设计资料”");
        let mirrored = organize::groups::actions(&state, b.as_str(), "资料").other;
        assert_ne!(mirrored[0].id, actions[0].id);
        assert!(organize::groups::run(&state, b.as_str(), &mirrored[0].id).is_some());
        assert!(organize::groups::run(&state, b.as_str(), &actions[0].id).is_none());
        let group = Arc::make_mut(Arc::make_mut(&mut state.groups).get_mut(&id).unwrap());
        group.profile_id = ardia_state::ProfileId::new("other");
        let hidden = organize::groups::actions(&state, a.as_str(), "资料");
        assert!(hidden.exact_opens.is_empty() && hidden.other.is_empty());
        assert!(organize::groups::run(&state, a.as_str(), &actions[1].id).is_none());
    }

    #[test]
    fn start_rows_list_open_tabs_from_every_window_and_follow_command_bar_start() {
        let (mut s, ids, a, b) = start_world();
        let all = start_urls(&s, &b);
        assert_eq!(
            all.len(),
            5,
            "pin copies in each window keep their own rows: {all:?}"
        );
        assert!(all.contains(&"https://one.com".to_owned()));
        assert!(all.contains(&"https://row.com".to_owned()));
        assert!(all.contains(&"https://tile.com".to_owned()));
        let set = |s: &mut BrowserState, value: serde_json::Value| {
            s.apply(
                ardia_state::actions::Action::UpdateSettings {
                    patch: ardia_state::settings::SettingsPatch::new()
                        .set("commandBarStart", value),
                    from_sync: false,
                },
                99_000,
                &ids,
            )
            .unwrap();
        };
        set(
            &mut s,
            serde_json::json!({"openTabs": {"hidePinned": true}}),
        );
        assert!(!start_urls(&s, &b).contains(&"https://row.com".to_owned()));
        assert!(start_urls(&s, &b).contains(&"https://tile.com".to_owned()));
        set(
            &mut s,
            serde_json::json!({"openTabs": {"hideTopApps": true}}),
        );
        assert!(start_urls(&s, &b).contains(&"https://row.com".to_owned()));
        assert!(!start_urls(&s, &b).contains(&"https://tile.com".to_owned()));
        set(&mut s, serde_json::json!({"openTabs": {"limit": 1}}));
        assert_eq!(start_urls(&s, &b).len(), 1);
        set(&mut s, serde_json::json!({"openTabs": {"limit": 0}}));
        assert!(start_urls(&s, &b).is_empty());
        set(&mut s, serde_json::json!({}));
        assert!(
            !start_urls(&s, &a).contains(&"https://one.com".to_owned()),
            "the shown tab is left out"
        );
    }

    #[test]
    fn compact_start_lists_only_pinned_rows_when_enabled() {
        let (mut state, _, _, window) = start_world();
        Arc::make_mut(&mut state.settings).new_tab_command_bar = NewTabCommandBar::Compact;
        assert!(start_urls(&state, &window).is_empty());

        Arc::make_mut(&mut state.settings).command_bar_show_pinned = Some(true);
        let urls = start_urls(&state, &window);
        assert!(!urls.is_empty());
        assert!(urls.iter().all(|url| url == "https://row.com"));

        let settings = Arc::make_mut(&mut state.settings);
        settings.new_tab_command_bar = NewTabCommandBar::Expanded;
        settings.command_bar_show_pinned = Some(false);
        settings.command_bar_start = serde_json::json!({"openTabs": {"hidePinned": false}});
        let urls = start_urls(&state, &window);
        assert!(urls.iter().any(|url| url == "https://one.com"));
        assert!(urls.iter().all(|url| url != "https://row.com"));
    }

    #[test]
    fn shared_tabs_start_rows_list_each_tab_once() {
        let (mut s, ids, _, b) = start_world();
        s.apply(
            ardia_state::actions::Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new()
                    .set("shareTabsAcrossWindows", true),
                from_sync: false,
            },
            99_000,
            &ids,
        )
        .unwrap();
        let urls = start_urls(&s, &b);
        let once = |url: &str| urls.iter().filter(|u| *u == url).count() == 1;
        assert!(once("https://one.com"), "{urls:?}");
        assert!(!urls.contains(&"https://two.com".to_owned()), "{urls:?}");
    }

    #[gpui::test]
    fn opening_an_empty_bar_defers_commands_until_typing(cx: &mut gpui::TestAppContext) {
        use crate::tests::support::{Browser, setting};

        let browser = Browser::open(cx);
        setting(&browser, cx, "newTabOpens", "commandBar");
        browser.keys(cx, "cmd-t");
        browser.view(cx, |view| {
            assert!(view.panel().idle());
            assert!(view.panel().actions.is_empty());
        });
        browser.typed(cx, "New Tab");
        assert!(browser.view(cx, |view| matches!(
            view.panel().chosen(),
            Some(Suggestion::Action { id, .. }) if id == "newTab"
        )));
    }

    #[gpui::test]
    fn the_command_bar_offers_commands_with_their_shortcuts(cx: &mut gpui::TestAppContext) {
        let state = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 0);
        let mut panel = cx.update(CommandPanel::new);
        cx.update(|cx| panel.refresh_actions(&state, cx));
        let actions: Vec<_> = panel.actions.iter().map(|p| p.action()).collect();
        let new_tab = actions.iter().find(|a| a.id == "newTab").expect("new tab");
        assert_eq!(new_tab.title, "New Tab");
        assert!(new_tab.hint.is_some());
        assert!(actions.iter().any(|a| a.id == "setAppearance:dark"));
        assert!(actions.iter().all(|a| !a.id.starts_with("std:")));
        assert!(!actions.iter().any(|a| a.id == "selectTab"));
        let site_command = Command::ToggleAdaptiveDarkModeForSite.id();
        assert!(actions.iter().any(|a| a.id == site_command));
        assert!(
            !base_actions(Platform::current(), true)
                .iter()
                .any(|a| a.id == site_command)
        );
    }

    #[test]
    fn the_command_bar_offers_only_what_each_platform_can_run() {
        for platform in Platform::ALL {
            let actions = base_actions(platform, false);
            for command in Command::ALL {
                let listed = actions.iter().any(|a| {
                    a.id == command.id() || a.id.starts_with(&format!("{}:", command.id()))
                });
                if command.refusal_on(platform).is_some() {
                    assert!(!listed, "{platform:?} offers {}", command.id());
                }
            }
            for id in ["togglePageEngine", "toggleJavaScriptFromAppleEvents"] {
                assert_eq!(
                    actions.iter().any(|a| a.id == id),
                    platform.is_mac(),
                    "{platform:?} {id}"
                );
            }
            assert!(actions.iter().any(|a| a.id == "copyLastFreeze"));
        }
    }

    #[test]
    fn the_command_bar_finds_commands_by_the_old_bars_keywords() {
        let actions = base_actions(Platform::current(), false);
        for query in ["hide sidebar", "focus mode", "hotkeys", "dark mode"] {
            let found = ardia_state::omnibox::suggest::match_actions(query, &actions, 3);
            let ids: Vec<&str> = found.iter().map(|(a, _, _)| a.id.as_str()).collect();
            let expected = match query {
                "hide sidebar" | "focus mode" => "toggleSidebar",
                "hotkeys" => "keyboardShortcuts",
                _ => "setAppearance:dark",
            };
            assert_eq!(ids.first().copied(), Some(expected), "{query}: {ids:?}");
        }
    }

    #[test]
    fn enter_modifiers_pick_the_old_dispositions() {
        assert_eq!(Disposition::of(false, true, false), Disposition::Split);
        assert_eq!(Disposition::of(true, false, false), Disposition::NewTab);
        assert_eq!(Disposition::of(false, false, true), Disposition::NewWindow);
        assert_eq!(Disposition::of(true, true, true), Disposition::Split);
        assert_eq!(Disposition::of(false, false, false), Disposition::Current);
    }

    #[test]
    fn placeholders_and_keyboard_shortcuts_match_the_old_bar() {
        assert_eq!(placeholder(None, false), "Search or enter address");
        assert_eq!(placeholder(None, true), "Search privately or enter address");
        assert_eq!(www_guess("apple").as_deref(), Some("https://www.apple.com"));
        assert_eq!(www_guess("apple.com"), None);
        assert_eq!(www_guess("big apple"), None);
        let engines = built_in_engines();
        assert!(force_search_url(None, " cats ", &engines[0]).is_some_and(|u| u.contains("cats")));
        assert_eq!(force_search_url(None, "  ", &engines[0]), None);
    }

    #[test]
    fn global_plugin_providers_are_kept_with_their_flag() {
        let state = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 0);
        let plugins = vec![
            PluginProvider {
                id: "p:global".into(),
                title: "Global".into(),
                keyword: Some("glo".into()),
                global: true,
            },
            PluginProvider {
                id: "p:keyword".into(),
                title: "Keyword".into(),
                keyword: Some("kw".into()),
                global: false,
            },
        ];
        let active = active_providers(&state, &WindowId::new("w"), &plugins, &|_| false);
        let global = active.iter().find(|p| p.id == "p:global").expect("global");
        assert!(global.global);
        let keyword = active
            .iter()
            .find(|p| p.id == "p:keyword")
            .expect("keyword");
        assert!(!keyword.global && keyword.keyword.as_deref() == Some("kw"));
    }

    #[test]
    fn late_rows_keep_an_arrowed_row_but_never_move_off_the_first() {
        let search = |q: &str| Suggestion::Search {
            query: q.into(),
            url: format!("https://s.example/?q={q}"),
            engine: "S".into(),
            suggested: false,
            bang: false,
        };
        let items = vec![search("a"), search("b"), search("c")];
        assert_eq!(held_key(&items, 0, "a"), None);
        let key = held_key(&items, 2, "a");
        let moved = vec![search("a"), search("x"), search("b"), search("c")];
        assert_eq!(held_index(&moved, key.as_deref()), Some(3));
        assert_eq!(held_index(&moved, None), None);
    }

    fn tab(id: &str, url: &str) -> Suggestion {
        Suggestion::Page {
            url: url.into(),
            title: id.into(),
            favicon: None,
            tab_id: Some(TabId::new(id)),
            bookmarked: false,
            visited: false,
        }
    }

    #[test]
    fn with_nothing_typed_the_first_row_keeps_its_identity_when_a_late_row_arrives_above() {
        let shown = vec![
            tab("a", "https://a.example/"),
            tab("b", "https://b.example/"),
        ];
        let key = held_key(&shown, 0, "");
        let arrived = vec![
            tab("late", "https://late.example/"),
            tab("a", "https://a.example/"),
            tab("b", "https://b.example/"),
        ];
        assert_eq!(held_index(&arrived, key.as_deref()), Some(1));
        assert_eq!(held_key(&shown, 0, "exa"), None);
    }

    #[test]
    fn two_open_tabs_on_one_page_are_different_rows() {
        let other = tab("c", "https://other.example/");
        let a = tab("a", "https://same.example/");
        let b = tab("b", "https://same.example/");
        let key = held_key(&[other.clone(), a.clone(), b.clone()], 2, "");
        assert_eq!(held_index(&[b, other, a], key.as_deref()), Some(0));
    }

    fn row(url: &str) -> Suggestion {
        Suggestion::Search {
            query: url.into(),
            url: url.into(),
            engine: "S".into(),
            suggested: false,
            bang: false,
        }
    }

    #[test]
    fn rows_under_the_pointer_wait_like_the_old_steady_rows() {
        let (page, search, late, history) = (row("p"), row("s"), row("l"), row("h"));
        let shown = vec![page.clone(), search.clone()];
        let key = Some("example.com");
        assert!(rows_wait(
            true,
            key,
            &shown,
            "example.com",
            &[page.clone(), search.clone(), late.clone()]
        ));
        let three = vec![page.clone(), search.clone(), history];
        assert!(rows_wait(
            true,
            key,
            &three,
            "example.com",
            &[page.clone(), search, late.clone()]
        ));
        assert!(!rows_wait(true, key, &shown, "example.com", &shown));
        assert!(!rows_wait(
            false,
            key,
            &shown,
            "example.com",
            &[page.clone(), late.clone()]
        ));
        assert!(!rows_wait(
            true,
            Some("example.co"),
            &shown,
            "example.com",
            std::slice::from_ref(&late)
        ));
        assert!(!rows_wait(true, Some("e"), &[], "e", &[page]));
    }

    #[test]
    fn pasting_several_characters_suppresses_inline_completion() {
        assert!(selection::inserted_many("", "git"));
        assert!(!selection::inserted_many("gi", "git"));
        assert!(!selection::inserted_many("git", "gi"));
    }

    #[gpui::test]
    fn an_exact_action_never_takes_the_site_search_hint(cx: &mut gpui::TestAppContext) {
        let (mut state, ids, win, _) = start_world();
        let url = "https://linkedin.com/";
        state
            .apply(
                ardia_state::actions::Action::RecordVisit {
                    profile: state.window(win.as_str()).unwrap().profile_id.clone(),
                    url: url.into(),
                    title: "LinkedIn".into(),
                    favicon: None,
                },
                15_000,
                &ids,
            )
            .unwrap();
        let mut panel = cx.update(CommandPanel::new);
        panel.open = true;
        panel.actions = vec![PreparedAction::new(CommandAction {
            id: "maps".into(),
            title: "Maps".into(),
            keywords: vec!["link".into()],
            hint: None,
            icon: None,
        })];
        let type_text = |panel: &mut CommandPanel, text: &str, cx: &mut gpui::App| {
            for end in 1..=text.len() {
                panel.input.update(cx, |input, cx| {
                    input.set_text(text[..end].to_owned(), false, cx)
                });
                panel.refresh(&state, &win, false, 20_000, cx);
            }
        };
        cx.update(|cx| type_text(&mut panel, "maps", cx));
        assert!(matches!(panel.chosen(), Some(Suggestion::Action { .. })));
        assert_eq!(panel.tab_scope_hint(), None);
        cx.update(|cx| panel.tab_key(&state, &win, false, 20_000, cx));
        assert!(panel.scope.is_none());

        cx.update(|cx| type_text(&mut panel, "link", cx));
        assert_eq!(panel.shown_completion(), "edin.com");
        assert_eq!(panel.chosen().and_then(Suggestion::url), Some(url));
        assert_eq!(
            panel.tab_scope_hint().as_deref(),
            Some("Search LinkedIn  ⇥")
        );
        let action = panel
            .result
            .items
            .iter()
            .position(|row| matches!(row, Suggestion::Action { .. }))
            .unwrap();
        cx.update(|cx| panel.select(action, cx));
        assert_eq!(panel.tab_scope_hint(), None);
        cx.update(|cx| panel.tab_key(&state, &win, false, 20_000, cx));
        assert!(panel.scope.is_none());
        cx.update(|cx| panel.select(0, cx));
        cx.update(|cx| panel.tab_key(&state, &win, false, 20_000, cx));
        assert_eq!(panel.scope.unwrap().name, "LinkedIn");
    }

    #[gpui::test]
    fn warm_index_populates_before_typing_and_keeps_the_index_for_new_hosts(
        cx: &mut gpui::TestAppContext,
    ) {
        use ardia_state::Action;
        use ardia_state::history::HistoryEntry;
        let (mut state, ids, window, _) = start_world();
        let profile = CommandPanel::profile_of(&state, &window);
        let mut panel = cx.update(CommandPanel::new);
        for count in [1, 1800] {
            state
                .apply(
                    Action::ReplaceHistory {
                        profile: profile.clone(),
                        entries: (0..count)
                            .map(|i| HistoryEntry {
                                url: format!("https://site.test/{i}"),
                                title: String::new(),
                                favicon: None,
                                visits: 1,
                                last_visit: 1,
                                visit_times: vec![],
                            })
                            .collect(),
                    },
                    10,
                    &ids,
                )
                .unwrap();
            cx.update(|cx| panel.warm_index(&state, &window, cx));
            assert!(panel.index.as_ref().unwrap().data.get().is_none());
            cx.run_until_parked();
            let ready = panel.index.as_ref().unwrap().data.get().unwrap();
            let address = Arc::as_ptr(&ready.index);
            assert_eq!(ready.index.len(), count);
            state
                .apply(
                    Action::RecordVisit {
                        profile: profile.clone(),
                        url: "https://fresh.test/".into(),
                        title: "Fresh".into(),
                        favicon: None,
                    },
                    20,
                    &ids,
                )
                .unwrap();
            cx.update(|cx| panel.warm_index(&state, &window, cx));
            let updated = panel.index.as_ref().unwrap().data.get().unwrap();
            assert_eq!(Arc::as_ptr(&updated.index), address);
            assert!(updated.index.has_host("fresh.test"));
            assert!(updated.index.has_host("site.test"));
            assert_eq!(*updated.index, state.suggestion_index(&profile));
        }
    }

    #[gpui::test]
    fn a_small_index_builds_at_once_for_typing_but_warms_off_the_open_turn(
        cx: &mut gpui::TestAppContext,
    ) {
        let (state, _, window, _) = start_world();
        let mut typing = cx.update(CommandPanel::new);
        assert!(cx.update(|cx| typing.prepare_suggestions(&state, &window, cx).is_some()));
        let mut opening = cx.update(CommandPanel::new);
        cx.update(|cx| opening.warm_index(&state, &window, cx));
        assert!(opening.index.as_ref().unwrap().data.get().is_none());
        assert!(cx.update(|cx| opening.prepare_suggestions(&state, &window, cx).is_none()));
        cx.run_until_parked();
        assert!(cx.update(|cx| opening.prepare_suggestions(&state, &window, cx).is_some()));
    }

    #[gpui::test]
    fn typing_starts_its_own_build_beside_one_that_only_warms(cx: &mut gpui::TestAppContext) {
        use ardia_state::actions::Action;
        use ardia_state::history::HistoryEntry;
        let (mut state, ids, window, _) = start_world();
        let profile = CommandPanel::profile_of(&state, &window);
        state
            .apply(
                Action::ReplaceHistory {
                    profile,
                    entries: (0..1800)
                        .map(|i| HistoryEntry {
                            url: format!("https://site.test/{i}"),
                            title: String::new(),
                            favicon: None,
                            visits: 1,
                            last_visit: 1,
                            visit_times: vec![],
                        })
                        .collect(),
                },
                10,
                &ids,
            )
            .unwrap();
        let mut panel = cx.update(CommandPanel::new);
        let builds = |panel: &CommandPanel| {
            let cache = panel.index.as_ref().unwrap();
            Arc::strong_count(&cache.data) - 1
        };
        cx.update(|cx| panel.warm_index(&state, &window, cx));
        assert_eq!(builds(&panel), 1);
        for _ in 0..2 {
            assert!(cx.update(|cx| panel.prepare_suggestions(&state, &window, cx).is_none()));
            assert_eq!(builds(&panel), 2);
        }
        cx.run_until_parked();
        assert_eq!(builds(&panel), 0);
        let ready = cx.update(|cx| panel.prepare_suggestions(&state, &window, cx));
        assert_eq!(ready.unwrap().index.len(), 1800);
    }

    #[gpui::test]
    fn known_hosts_cache_invalidates_while_panel_stays_open(cx: &mut gpui::TestAppContext) {
        use ardia_state::actions::Action;
        use ardia_state::omnibox::site_search::ScopeKind;
        let ids = ardia_state::IdGen::with_launch("hosts-open");
        let mut s = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1_000);
        let win = s
            .apply(
                Action::OpenWindow {
                    kind: ardia_state::windows::WindowKind::Main,
                    profile: None,
                    url: None,
                    frame: None,
                },
                2_000,
                &ids,
            )
            .unwrap()
            .window
            .unwrap();
        let p1 = s.window(win.as_str()).unwrap().profile_id.clone();
        let tab = s
            .apply(
                Action::NewTab {
                    window: win.clone(),
                    tab: ardia_state::actions::NewTab {
                        url: Some("https://alpha.example/home".into()),
                        ..Default::default()
                    },
                },
                3_000,
                &ids,
            )
            .unwrap()
            .tab
            .unwrap();

        let mut panel = cx.update(CommandPanel::new);
        let refresh_text = |panel: &mut CommandPanel,
                            state: &BrowserState,
                            text: &str,
                            cx: &mut gpui::TestAppContext| {
            cx.update(|cx| {
                panel
                    .input
                    .update(cx, |input, cx| input.set_text(text.to_owned(), false, cx));
                panel.refresh(state, &win, false, 20_000, cx);
            });
        };

        refresh_text(&mut panel, &s, "beta.example", cx);
        assert_eq!(panel.offered, None);

        s.apply(
            Action::UpdatePage {
                tab: tab.clone(),
                update: ardia_state::PageUpdate {
                    url: Some("https://beta.example/docs".into()),
                    ..Default::default()
                },
            },
            4_000,
            &ids,
        )
        .unwrap();
        refresh_text(&mut panel, &s, "beta.example ", cx);
        assert_eq!(
            panel
                .scope
                .as_ref()
                .filter(|scope| scope.kind == ScopeKind::History)
                .map(|scope| scope.host.as_str()),
            Some("beta.example")
        );

        cx.update(|cx| panel.leave_scope(&s, &win, Some(String::new()), 20_001, cx));
        refresh_text(&mut panel, &s, "alpha.example", cx);
        assert_eq!(panel.offered, None);
        refresh_text(&mut panel, &s, "alpha.example ", cx);
        assert_eq!(panel.scope, None);

        s.apply(
            Action::CloseTabs {
                tabs: vec![tab],
                last_closes_window: false,
            },
            5_000,
            &ids,
        )
        .unwrap();
        refresh_text(&mut panel, &s, "beta.example", cx);
        assert_eq!(panel.offered, None);
        refresh_text(&mut panel, &s, "beta.example ", cx);
        assert_eq!(panel.scope, None);

        s.apply(
            Action::RecordVisit {
                profile: p1.clone(),
                url: "https://visited.example/page".into(),
                title: "Visited".into(),
                favicon: None,
            },
            6_000,
            &ids,
        )
        .unwrap();
        refresh_text(&mut panel, &s, "visited.example", cx);
        assert_eq!(
            panel.offered.as_ref().map(|scope| scope.host.as_str()),
            Some("visited.example")
        );

        s.apply(
            Action::RemoveHistory {
                profile: p1,
                url: "https://visited.example/page".into(),
            },
            7_000,
            &ids,
        )
        .unwrap();
        refresh_text(&mut panel, &s, "visited.example", cx);
        assert_eq!(panel.offered, None);
    }

    #[gpui::test]
    fn index_cache_isolates_profiles_and_tracks_redirect_updates(cx: &mut gpui::TestAppContext) {
        use ardia_state::actions::Action;
        let ids = ardia_state::IdGen::with_launch("hosts-redirects");
        let mut s = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1_000);
        let win = s
            .apply(
                Action::OpenWindow {
                    kind: ardia_state::windows::WindowKind::Main,
                    profile: None,
                    url: None,
                    frame: None,
                },
                2_000,
                &ids,
            )
            .unwrap()
            .window
            .unwrap();
        let p1 = s.window(win.as_str()).unwrap().profile_id.clone();
        let p2 = s
            .apply(
                Action::CreateProfile {
                    name: "Work".into(),
                    color: None,
                    icon: None,
                },
                3_000,
                &ids,
            )
            .unwrap()
            .profile
            .unwrap();
        s.apply(
            Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set("showBookmarks", false),
                from_sync: false,
            },
            4_000,
            &ids,
        )
        .unwrap();
        Arc::make_mut(&mut s.history).clear();

        let mut panel = cx.update(CommandPanel::new);
        let offered_host = |panel: &mut CommandPanel,
                            state: &BrowserState,
                            host: &str,
                            cx: &mut gpui::TestAppContext|
         -> Option<String> {
            cx.update(|cx| {
                panel
                    .input
                    .update(cx, |input, cx| input.set_text(host.to_owned(), false, cx));
                panel.refresh(state, &win, false, 20_000, cx);
                panel.offered.as_ref().map(|scope| scope.host.clone())
            })
        };

        s.apply(
            Action::RecordTypedRedirect {
                profile: p1.clone(),
                url: "https://personal-only.example/".into(),
                target_url: "https://sso.example/personal".into(),
                title: "Personal".into(),
                favicon: None,
                counts_visit: false,
            },
            5_000,
            &ids,
        )
        .unwrap();
        assert_eq!(
            offered_host(&mut panel, &s, "personal-only.example", cx).as_deref(),
            Some("personal-only.example")
        );
        assert_eq!(
            offered_host(&mut panel, &s, "personal-second.example", cx),
            None
        );

        s.apply(
            Action::RecordTypedRedirect {
                profile: p1,
                url: "https://personal-second.example/".into(),
                target_url: "https://sso.example/personal-2".into(),
                title: "Personal Second".into(),
                favicon: None,
                counts_visit: false,
            },
            6_000,
            &ids,
        )
        .unwrap();
        assert_eq!(
            offered_host(&mut panel, &s, "personal-second.example", cx).as_deref(),
            Some("personal-second.example")
        );

        s.apply(
            Action::RecordTypedRedirect {
                profile: p2.clone(),
                url: "https://work-only.example/".into(),
                target_url: "https://sso.example/work".into(),
                title: "Work".into(),
                favicon: None,
                counts_visit: false,
            },
            7_000,
            &ids,
        )
        .unwrap();
        assert_eq!(offered_host(&mut panel, &s, "work-only.example", cx), None);

        s.apply(
            Action::SwitchProfile {
                window: win.clone(),
                profile: p2,
            },
            8_000,
            &ids,
        )
        .unwrap();
        assert_eq!(
            offered_host(&mut panel, &s, "work-only.example", cx).as_deref(),
            Some("work-only.example")
        );
        assert_eq!(
            offered_host(&mut panel, &s, "personal-only.example", cx),
            None
        );
    }

    #[gpui::test]
    fn index_cache_follows_a_profile_relinked_to_another_data_store(cx: &mut gpui::TestAppContext) {
        use ardia_state::actions::Action;
        let ids = ardia_state::IdGen::with_launch("hosts-relink");
        let mut s = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1_000);
        let win = s
            .apply(
                Action::OpenWindow {
                    kind: ardia_state::windows::WindowKind::Main,
                    profile: None,
                    url: None,
                    frame: None,
                },
                2_000,
                &ids,
            )
            .unwrap()
            .window
            .unwrap();
        let personal = s.window(win.as_str()).unwrap().profile_id.clone();
        let work = s
            .apply(
                Action::CreateProfile {
                    name: "Work".into(),
                    color: None,
                    icon: None,
                },
                3_000,
                &ids,
            )
            .unwrap()
            .profile
            .unwrap();
        s.apply(
            Action::SwitchProfile {
                window: win.clone(),
                profile: work.clone(),
            },
            3_500,
            &ids,
        )
        .unwrap();
        s.apply(
            Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set("showBookmarks", false),
                from_sync: false,
            },
            4_000,
            &ids,
        )
        .unwrap();
        Arc::make_mut(&mut s.history).clear();
        for (profile, url, at) in [
            (&personal, "https://personal-only.example/", 5_000),
            (&work, "https://work-only.example/", 6_000),
        ] {
            s.apply(
                Action::RecordTypedRedirect {
                    profile: profile.clone(),
                    url: url.into(),
                    target_url: "https://sso.example/landing".into(),
                    title: "Redirect".into(),
                    favicon: None,
                    counts_visit: false,
                },
                at,
                &ids,
            )
            .unwrap();
        }

        let mut panel = cx.update(CommandPanel::new);
        let offered_host = |panel: &mut CommandPanel,
                            state: &BrowserState,
                            host: &str,
                            cx: &mut gpui::TestAppContext|
         -> Option<String> {
            cx.update(|cx| {
                panel
                    .input
                    .update(cx, |input, cx| input.set_text(host.to_owned(), false, cx));
                panel.refresh(state, &win, false, 20_000, cx);
                panel.offered.as_ref().map(|scope| scope.host.clone())
            })
        };
        assert_eq!(
            offered_host(&mut panel, &s, "work-only.example", cx).as_deref(),
            Some("work-only.example")
        );

        s.apply(
            Action::ShareProfileData {
                profile: work,
                with: personal,
            },
            7_000,
            &ids,
        )
        .unwrap();
        assert_eq!(offered_host(&mut panel, &s, "work-only.example", cx), None);
        assert_eq!(
            offered_host(&mut panel, &s, "personal-only.example", cx).as_deref(),
            Some("personal-only.example")
        );
    }

    #[gpui::test]
    fn known_hosts_cache_isolates_profiles_with_shared_index_and_tabs(
        cx: &mut gpui::TestAppContext,
    ) {
        use ardia_state::actions::Action;
        let ids = ardia_state::IdGen::with_launch("hosts-shared");
        let mut s = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1_000);
        let win_p1 = s
            .apply(
                Action::OpenWindow {
                    kind: ardia_state::windows::WindowKind::Main,
                    profile: None,
                    url: Some("https://p1-tab.example/".into()),
                    frame: None,
                },
                2_000,
                &ids,
            )
            .unwrap()
            .window
            .unwrap();
        let p2 = s
            .apply(
                Action::CreateProfile {
                    name: "Work".into(),
                    color: None,
                    icon: None,
                },
                3_000,
                &ids,
            )
            .unwrap()
            .profile
            .unwrap();
        let win_p2 = s
            .apply(
                Action::OpenWindow {
                    kind: ardia_state::windows::WindowKind::Main,
                    profile: Some(p2),
                    url: Some("https://p2-tab.example/".into()),
                    frame: None,
                },
                4_000,
                &ids,
            )
            .unwrap()
            .window
            .unwrap();
        s.apply(
            Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new()
                    .set("showBookmarks", false)
                    .set("commandBarHistory", false),
                from_sync: false,
            },
            5_000,
            &ids,
        )
        .unwrap();

        let mut panel = cx.update(CommandPanel::new);
        let h1 = panel.tab_hosts(&s, &win_p1);
        let h1_hit = panel.tab_hosts(&s, &win_p1);
        assert!(Arc::ptr_eq(&h1, &h1_hit));
        assert!(h1.iter().any(|h| h == "p1-tab.example"));
        assert!(!h1.iter().any(|h| h == "p2-tab.example"));

        let h2 = panel.tab_hosts(&s, &win_p2);
        assert!(h2.iter().any(|h| h == "p2-tab.example"));
        assert!(!h2.iter().any(|h| h == "p1-tab.example"));
    }

    #[gpui::test]
    fn a_late_engine_reply_never_brings_back_a_completion_escape_hid(
        cx: &mut gpui::TestAppContext,
    ) {
        use ardia_state::actions::Action;
        let ids = ardia_state::IdGen::with_launch("escape-late");
        let mut s = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1_000);
        let win = s
            .apply(
                Action::OpenWindow {
                    kind: ardia_state::windows::WindowKind::Main,
                    profile: None,
                    url: None,
                    frame: None,
                },
                2_000,
                &ids,
            )
            .unwrap()
            .window
            .unwrap();
        let profile = s.window(win.as_str()).unwrap().profile_id.clone();
        s.apply(
            Action::RecordVisit {
                profile,
                url: "https://github.com/".into(),
                title: "GitHub".into(),
                favicon: None,
            },
            3_000,
            &ids,
        )
        .unwrap();
        let mut panel = cx.update(CommandPanel::new);
        panel.open = true;
        panel.variant = Variant::Hero;
        for typed in ["g", "gi", "git"] {
            cx.update(|cx| {
                panel
                    .input
                    .update(cx, |input, cx| input.set_text(typed.to_owned(), false, cx));
                panel.refresh(&s, &win, false, 20_000, cx);
            });
        }
        assert_eq!(panel.shown_completion(), "hub.com");
        let outcome = cx.update(|cx| panel.escape(&s, &win, 20_000, cx));
        assert_eq!(outcome, Outcome::Stay);
        assert_eq!(panel.shown_completion(), "");
        let ask = panel.begin_remote(&s, &win).expect("an engine request");
        let body = r#"["git",["git rebase"]]"#;
        cx.update(|cx| panel.take_remote(&ask, Some(body), &s, &win, 20_000, cx));
        assert!(panel.result.items.iter().any(|item| matches!(
            item,
            Suggestion::Search { query, suggested: true, .. } if query == "git rebase"
        )));
        assert_eq!(panel.shown_completion(), "");
    }

    #[gpui::test]
    fn enter_after_escape_opens_what_was_typed_before_and_after_a_late_reply(
        cx: &mut gpui::TestAppContext,
    ) {
        use ardia_state::actions::Action;
        let ids = ardia_state::IdGen::with_launch("escape-enter");
        let mut s = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1_000);
        let win = s
            .apply(
                Action::OpenWindow {
                    kind: ardia_state::windows::WindowKind::Main,
                    profile: None,
                    url: None,
                    frame: None,
                },
                2_000,
                &ids,
            )
            .unwrap()
            .window
            .unwrap();
        let profile = s.window(win.as_str()).unwrap().profile_id.clone();
        s.apply(
            Action::RecordVisit {
                profile,
                url: "https://github.com/".into(),
                title: "GitHub".into(),
                favicon: None,
            },
            3_000,
            &ids,
        )
        .unwrap();
        let mut panel = cx.update(CommandPanel::new);
        panel.open = true;
        panel.variant = Variant::Hero;
        for typed in ["g", "gi", "git"] {
            cx.update(|cx| {
                panel
                    .input
                    .update(cx, |input, cx| input.set_text(typed.to_owned(), false, cx));
                panel.refresh(&s, &win, false, 20_000, cx);
            });
        }
        assert_eq!(panel.shown_completion(), "hub.com");
        let searches_typed = |chosen: Option<&Suggestion>| match chosen {
            Some(Suggestion::Search {
                query, suggested, ..
            }) => query == "git" && !suggested,
            _ => false,
        };
        assert!(!searches_typed(panel.chosen()), "{:?}", panel.chosen());
        panel.pointer_over_rows = true;
        cx.update(|cx| panel.escape(&s, &win, 20_000, cx));
        assert!(
            searches_typed(panel.chosen()) && !panel.rows_held(),
            "Enter right after Esc with the pointer on the rows: {:?}",
            panel.chosen()
        );
        let ask = panel.begin_remote(&s, &win).expect("an engine request");
        let body = r#"["git",["git rebase"]]"#;
        cx.update(|cx| panel.take_remote(&ask, Some(body), &s, &win, 20_000, cx));
        assert!(
            searches_typed(panel.chosen()),
            "Enter after the late reply: {:?}",
            panel.chosen()
        );
        let outcome = cx.update(|cx| panel.escape(&s, &win, 20_000, cx));
        assert_eq!(outcome, Outcome::Stay);
        assert!(panel.chosen().is_none() && panel.typed.is_empty());
    }
}

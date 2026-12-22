use std::collections::{HashMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::task::{Context, Poll};

use futures::Stream;
use futures::task::AtomicWaker;
use parking_lot::{Mutex, RwLock};
use serde_json::Value;
use smallvec::SmallVec;

use crate::LinkActivation;
use crate::event_weight::{serialized_weight, value_weight};
use crate::recent::Recent;
use crate::types::*;

#[derive(Clone, Debug, PartialEq)]
pub enum EngineEvent {
    Started,
    WillShutDown,
    QuitCancelled,
    EventsDropped {
        count: u64,
        resync: bool,
    },
    PermissionRequested {
        tab: Option<EngineTabId>,
        request: PermissionRequest,
    },
    PermissionDismissed {
        request_id: String,
    },
    ExtensionSidePanel {
        tab: Option<EngineTabId>,
        panel: Value,
    },
    ExtensionActionPopup {
        tab: Option<EngineTabId>,
        popup: Value,
    },
    ExtensionActionShortcut {
        tab: Option<EngineTabId>,
        shortcut: Value,
    },
    ExtensionInstallPrompt {
        profile: Option<EngineProfileId>,
        tab: Option<EngineTabId>,
        prompt: ExtensionInstallPrompt,
    },
    ExtensionInstallDismissed {
        request_id: String,
    },
    ExtensionInstallFailed {
        tab: Option<EngineTabId>,
        message: String,
    },
    ExtensionFilesDropped {
        tab: Option<EngineTabId>,
        paths: Vec<String>,
    },
    DeviceChooser {
        tab: Option<EngineTabId>,
        chooser: DeviceChooser,
    },
    CastDialog {
        tab: Option<EngineTabId>,
        dialog: CastDialog,
    },
    CastRoutes {
        profile: Option<EngineProfileId>,
        routes: Vec<CastRoute>,
    },
    WindowCreatedByEngine {
        window: EngineWindowId,
        profile: Option<EngineProfileId>,
        kind: NewBrowserKind,
    },
    TabInserted {
        window: EngineWindowId,
        tab: EngineTabId,
        opener: Option<EngineTabId>,
        disposition: String,
    },
    TabRemoved {
        window: EngineWindowId,
        tab: EngineTabId,
    },
    TabActivated {
        window: EngineWindowId,
        tab: EngineTabId,
    },
    DevToolsChanged {
        window: EngineWindowId,
        tab: EngineTabId,
        open: bool,
    },
    FullscreenChanged {
        window: EngineWindowId,
        tab: EngineTabId,
        fullscreen: bool,
    },
    PasswordPrompt {
        window: EngineWindowId,
        tab: EngineTabId,
        prompt: PasswordPrompt,
    },
    AutofillPrompt {
        window: EngineWindowId,
        tab: EngineTabId,
        prompt: AutofillPrompt,
    },
    ShowRequested {
        window: EngineWindowId,
        active: bool,
    },
    WindowCloseCancelled {
        window: EngineWindowId,
    },
    WindowCanTakeTabs {
        window: EngineWindowId,
    },
    ConfirmCloseWithDownloads {
        window: EngineWindowId,
        count: i32,
        request: u64,
    },
    WindowClosed {
        window: EngineWindowId,
    },
    TitleChanged {
        tab: EngineTabId,
        title: String,
    },
    ShownTitleChanged {
        tab: EngineTabId,
        title: String,
        url: String,
    },
    UrlChanged {
        tab: EngineTabId,
        url: String,
    },
    LoadingChanged {
        tab: EngineTabId,
        loading: bool,
    },
    ProgressChanged {
        tab: EngineTabId,
        progress: f64,
    },
    FaviconChanged {
        tab: EngineTabId,
        url: Option<String>,
    },
    NavigationStateChanged {
        tab: EngineTabId,
        can_go_back: bool,
        can_go_forward: bool,
    },
    FindMatches {
        tab: EngineTabId,
        matches: FindMatches,
    },
    PageMessage {
        tab: EngineTabId,
        message: PageMessage,
    },
    TabWillClose {
        tab: EngineTabId,
    },
    RendererGone {
        tab: EngineTabId,
        status: String,
        code: i32,
    },
    LoadFailed {
        tab: EngineTabId,
        url: String,
        code: i32,
        description: String,
    },
    StatusText {
        tab: EngineTabId,
        text: String,
    },
    AppUrlRequested {
        tab: EngineTabId,
        url: String,
        user_gesture: bool,
    },
    ThemeColorChanged {
        tab: EngineTabId,
        color: Option<String>,
    },
    DocumentCommitted {
        tab: EngineTabId,
    },
    FocusGained {
        tab: EngineTabId,
    },
    AudioChanged {
        tab: EngineTabId,
        audible: bool,
        muted: bool,
    },
    SecurityChanged {
        tab: EngineTabId,
    },
    ZoomChanged {
        tab: EngineTabId,
        zoom: f64,
    },
    PopupBlocked {
        tab: EngineTabId,
        popup: BlockedPopup,
    },
    PreferredSizeChanged {
        tab: EngineTabId,
        size: Size,
        content_scale: Option<f64>,
    },
    ResizeAcked {
        tab: EngineTabId,
        latency_ms: f64,
    },
    ExternalAppRequest {
        tab: EngineTabId,
        request: Value,
    },
    ActivationRequested {
        tab: EngineTabId,
        reason: String,
        from_other_app: bool,
    },
    PipActivity {
        tab: EngineTabId,
        name: String,
        payload: Value,
    },
    PipChanged {
        tab: EngineTabId,
        state: PipState,
    },
    AutofillSuggestionsShown {
        tab: EngineTabId,
        items: Vec<Value>,
    },
    RequestsBlocked {
        tab: EngineTabId,
        count: i32,
        last_url: String,
    },
    ContextMenuCommand {
        tab: EngineTabId,
        item: String,
        text: String,
        modifiers: Value,
    },
    ShareFromContextMenu {
        tab: EngineTabId,
        share: Value,
    },
    NotificationRefused {
        tab: EngineTabId,
        frame_id: String,
        id: String,
    },
    ContextMenuShown {
        tab: EngineTabId,
        items: Vec<Value>,
    },
    NavigationBecameDownload {
        tab: EngineTabId,
        url: String,
    },
    DiscardedChanged {
        tab: EngineTabId,
        discarded: bool,
        reason: Option<String>,
    },
    Unresponsive {
        tab: EngineTabId,
    },
    Responsive {
        tab: EngineTabId,
    },
    MediaAccessChanged {
        tab: EngineTabId,
        access: MediaAccess,
    },
    TabOffered {
        offer: TabOffer,
    },
    ExtensionWindowRequest(crate::commands::ExtensionWindowRequest),
    PageScroll {
        view: ViewToken,
        ack: PageScrollAck,
        consumed: bool,
    },
    PageOverscroll {
        view: ViewToken,
        allows_horizontal: bool,
    },
    Download(DownloadEvent),
    Service(ServiceEvent),
    OpenUrls {
        activation: LinkActivation,
        urls: Vec<String>,
        sender: Option<UrlSender>,
    },
    ContinuedActivity {
        url: String,
    },
    DockReopen,
    WindowRequested {
        private: bool,
        urls: Vec<String>,
        activation: LinkActivation,
    },
    MenuCommand {
        command: String,
        arg: Option<String>,
    },
}

mod coalesce;
mod loss;

use coalesce::CoalesceKey;

impl EngineEvent {
    pub fn tab(&self) -> Option<EngineTabId> {
        use EngineEvent::*;
        match self {
            PermissionRequested { tab, .. }
            | ExtensionSidePanel { tab, .. }
            | ExtensionActionPopup { tab, .. }
            | ExtensionActionShortcut { tab, .. }
            | ExtensionInstallPrompt { tab, .. }
            | ExtensionInstallFailed { tab, .. }
            | ExtensionFilesDropped { tab, .. }
            | DeviceChooser { tab, .. }
            | CastDialog { tab, .. } => *tab,
            TabInserted { tab, .. }
            | TabRemoved { tab, .. }
            | TabActivated { tab, .. }
            | DevToolsChanged { tab, .. }
            | FullscreenChanged { tab, .. }
            | PasswordPrompt { tab, .. }
            | AutofillPrompt { tab, .. }
            | TitleChanged { tab, .. }
            | ShownTitleChanged { tab, .. }
            | UrlChanged { tab, .. }
            | LoadingChanged { tab, .. }
            | ProgressChanged { tab, .. }
            | FaviconChanged { tab, .. }
            | NavigationStateChanged { tab, .. }
            | FindMatches { tab, .. }
            | PageMessage { tab, .. }
            | TabWillClose { tab }
            | RendererGone { tab, .. }
            | LoadFailed { tab, .. }
            | StatusText { tab, .. }
            | AppUrlRequested { tab, .. }
            | ThemeColorChanged { tab, .. }
            | DocumentCommitted { tab }
            | FocusGained { tab }
            | AudioChanged { tab, .. }
            | SecurityChanged { tab }
            | ZoomChanged { tab, .. }
            | PopupBlocked { tab, .. }
            | PreferredSizeChanged { tab, .. }
            | ResizeAcked { tab, .. }
            | ExternalAppRequest { tab, .. }
            | ActivationRequested { tab, .. }
            | PipActivity { tab, .. }
            | PipChanged { tab, .. }
            | AutofillSuggestionsShown { tab, .. }
            | RequestsBlocked { tab, .. }
            | ContextMenuCommand { tab, .. }
            | ShareFromContextMenu { tab, .. }
            | NotificationRefused { tab, .. }
            | ContextMenuShown { tab, .. }
            | NavigationBecameDownload { tab, .. }
            | DiscardedChanged { tab, .. }
            | Unresponsive { tab }
            | Responsive { tab }
            | MediaAccessChanged { tab, .. } => Some(*tab),
            _ => None,
        }
    }

    pub fn window(&self) -> Option<EngineWindowId> {
        use EngineEvent::*;
        match self {
            WindowCreatedByEngine { window, .. }
            | TabInserted { window, .. }
            | TabRemoved { window, .. }
            | TabActivated { window, .. }
            | DevToolsChanged { window, .. }
            | FullscreenChanged { window, .. }
            | PasswordPrompt { window, .. }
            | AutofillPrompt { window, .. }
            | ShowRequested { window, .. }
            | WindowCloseCancelled { window }
            | WindowCanTakeTabs { window }
            | ConfirmCloseWithDownloads { window, .. }
            | WindowClosed { window } => Some(*window),
            _ => None,
        }
    }

    pub fn is_droppable(&self) -> bool {
        use EngineEvent::*;
        let lossy = self.coalesce_key().is_some()
            || matches!(self, Service(_) | Download(DownloadEvent::Changed { .. }));
        (lossy && !self.settles_state())
            || matches!(
                self,
                PageMessage { .. }
                    | PageScroll { .. }
                    | ContextMenuShown { .. }
                    | AutofillSuggestionsShown { .. }
            )
    }

    pub fn prompt(&self) -> Option<PromptKey> {
        use EngineEvent::*;
        let named = |id: &str| (!id.is_empty()).then(|| id.to_owned());
        Some(match self {
            PermissionRequested { request, .. } => PromptKey::Permission(named(&request.id)?),
            ExtensionInstallPrompt { prompt, .. } => {
                PromptKey::ExtensionInstall(named(&prompt.request_id)?)
            }
            ExternalAppRequest { request, .. } => {
                PromptKey::ExternalApp(named(request.get("id")?.as_str()?)?)
            }
            DeviceChooser { chooser, .. } if chooser.open => PromptKey::DeviceChooser(chooser.id),
            CastDialog { dialog, .. } if dialog.open => PromptKey::CastDialog(dialog.id),
            ConfirmCloseWithDownloads { request, .. } => PromptKey::CloseWithDownloads(*request),
            TabOffered { offer } => PromptKey::TabOffer(named(&offer.id)?),
            MenuCommand { command, .. } if command == "terminateRequested" => PromptKey::Terminate,
            _ => return None,
        })
    }

    fn weight(&self) -> usize {
        use EngineEvent::*;
        match self {
            PageMessage { message, .. } => {
                message.json.len()
                    + message.kind.len()
                    + message.frame_id.len()
                    + message.origin.as_ref().map_or(0, String::len)
            }
            ExtensionSidePanel { panel: value, .. }
            | ExtensionActionPopup { popup: value, .. }
            | ExtensionActionShortcut {
                shortcut: value, ..
            }
            | ExternalAppRequest { request: value, .. }
            | PipActivity { payload: value, .. }
            | ShareFromContextMenu { share: value, .. } => value_weight(value),
            ContextMenuCommand {
                item,
                text,
                modifiers,
                ..
            } => item.len() + text.len() + value_weight(modifiers),
            AutofillSuggestionsShown { items, .. } | ContextMenuShown { items, .. } => {
                items.iter().map(value_weight).sum()
            }
            Service(service) => service.topic.len() + value_weight(&service.payload),
            OpenUrls {
                urls, activation, ..
            }
            | WindowRequested {
                urls, activation, ..
            } => {
                urls.iter().map(String::len).sum::<usize>()
                    + match activation {
                        LinkActivation::Token(token) => token.len(),
                        _ => 0,
                    }
            }
            ExtensionFilesDropped { paths, .. } => paths
                .iter()
                .map(|path| std::mem::size_of::<String>() + path.len())
                .sum(),
            ContinuedActivity { url } => url.len(),
            NotificationRefused { frame_id, id, .. } => frame_id.len() + id.len(),
            PermissionRequested { request, .. } => serialized_weight(request),
            ExtensionInstallPrompt { prompt, .. } => serialized_weight(prompt),
            TabOffered { offer } => offer.id.len() + offer.url.len() + offer.profile.len(),
            ExtensionWindowRequest(request) => request.weight(),
            DeviceChooser { chooser, .. } => serialized_weight(chooser),
            PasswordPrompt { prompt, .. } => serialized_weight(prompt),
            AutofillPrompt { prompt, .. } => serialized_weight(prompt),
            CastDialog { dialog, .. } => serialized_weight(dialog),
            _ => 0,
        }
    }

    fn refusal(&self) -> Option<EngineEvent> {
        #[derive(serde::Deserialize)]
        struct Asked {
            id: String,
        }
        if self.settles_state() {
            return Some(self.clone());
        }
        let (tab, message) = match self {
            EngineEvent::NotificationRefused { .. } => return Some(self.clone()),
            EngineEvent::PageMessage { tab, message } => (tab, message),
            _ => return None,
        };
        if message.kind != "notification" || message.frame_id.len() > REFUSED_ID_LIMIT {
            return None;
        }
        let asked: Asked = serde_json::from_str(&message.json)
            .ok()
            .filter(|asked: &Asked| !asked.id.is_empty() && asked.id.len() <= REFUSED_ID_LIMIT)?;
        Some(EngineEvent::NotificationRefused {
            tab: *tab,
            frame_id: message.frame_id.clone(),
            id: asked.id,
        })
    }

    fn touches_prompts(&self) -> bool {
        use EngineEvent::*;
        matches!(
            self,
            PermissionRequested { .. }
                | PermissionDismissed { .. }
                | ExtensionInstallPrompt { .. }
                | ExtensionInstallDismissed { .. }
                | ExternalAppRequest { .. }
                | DeviceChooser { .. }
                | CastDialog { .. }
                | ConfirmCloseWithDownloads { .. }
                | TabOffered { .. }
                | DocumentCommitted { .. }
                | TabWillClose { .. }
                | WindowClosed { .. }
                | QuitCancelled
                | WillShutDown
        ) || matches!(self, MenuCommand { command, .. } if TERMINATE_COMMANDS.contains(&command.as_str()))
    }

    fn merge_into(self, older: EngineEvent) -> EngineEvent {
        match (older, self) {
            (
                EngineEvent::RequestsBlocked { count: before, .. },
                EngineEvent::RequestsBlocked {
                    tab,
                    count,
                    last_url,
                },
            ) => EngineEvent::RequestsBlocked {
                tab,
                count: before.saturating_add(count),
                last_url,
            },
            (_, newer) => newer,
        }
    }
}

const TERMINATE_COMMANDS: &[&str] = &["terminateRequested", "terminateUnanswered"];

pub const UNNUMBERED_QUIT_PREFIX: &str = "~";

pub const DEFAULT_EVENT_CAPACITY: usize = 8192;
const DOWNLOAD_PROGRESS_STATES: [&str; 3] = ["downloading", "in_progress", ""];
pub const DEFAULT_EVENT_BYTES: usize = 16 * 1024 * 1024;
pub const OPEN_PROMPT_LIMIT: usize = 256;
pub const EXTENSION_ACTIVATION: &str = "extension";
pub const REFUSAL_LIMIT: usize = 256;
const SMALL_EVENT_BYTES: usize = 64 * 1024;
const REFUSED_ID_LIMIT: usize = 128;
const HARD_LIMIT_FACTOR: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PromptKey {
    Permission(String),
    ExtensionInstall(String),
    ExternalApp(String),
    DeviceChooser(i32),
    CastDialog(i32),
    CloseWithDownloads(u64),
    TabOffer(String),
    Terminate,
}

impl PromptKey {
    fn evictable(&self) -> bool {
        !matches!(self, Self::CloseWithDownloads(_) | Self::Terminate)
    }
}

#[derive(Default)]
struct OpenPrompts {
    open: VecDeque<(PromptKey, EngineEvent, EventStamp, usize)>,
    bytes: usize,
    quit_cancellations: u64,
    engine_shutting_down: bool,
    quit_requests: u64,
}

pub const OPEN_PROMPT_BYTES: usize = 16 * 1024 * 1024;

impl OpenPrompts {
    fn settle(&mut self, key: &PromptKey) -> Option<EngineEvent> {
        let index = self.open.iter().position(|(open, _, _, _)| open == key)?;
        self.remove(index)
    }

    fn remove(&mut self, index: usize) -> Option<EngineEvent> {
        let (_, event, _, weight) = self.open.remove(index)?;
        self.bytes = self.bytes.saturating_sub(weight);
        Some(event)
    }

    fn retain(&mut self, keep: impl Fn(&EngineEvent) -> bool) {
        let mut dropped = 0;
        self.open.retain(|(_, event, _, weight)| {
            let kept = keep(event);
            if !kept {
                dropped += *weight;
            }
            kept
        });
        self.bytes = self.bytes.saturating_sub(dropped);
    }

    fn clear(&mut self) {
        self.open.clear();
        self.bytes = 0;
    }

    fn evict_over_bytes(&mut self) {
        while self.bytes > OPEN_PROMPT_BYTES {
            let Some(oldest) = self.open.iter().position(|e| e.0.evictable()) else {
                break;
            };
            self.remove(oldest);
        }
    }

    fn quit_attempt(&self) -> Option<Option<String>> {
        self.open
            .iter()
            .find_map(|(key, event, _, _)| match (key, event) {
                (PromptKey::Terminate, EngineEvent::MenuCommand { arg, .. }) => Some(arg.clone()),
                _ => None,
            })
    }

    fn end_quit(&mut self, attempt: Option<&str>) {
        let Some(open) = self.quit_attempt() else {
            return;
        };
        if attempt.is_none() || open.as_deref() == attempt {
            self.settle(&PromptKey::Terminate);
        }
    }

    fn observe(&mut self, event: &EngineEvent, stamp: &EventStamp) {
        use EngineEvent::*;
        match event {
            PermissionDismissed { request_id } => {
                drop(self.settle(&PromptKey::Permission(request_id.clone())))
            }
            ExtensionInstallDismissed { request_id } => {
                drop(self.settle(&PromptKey::ExtensionInstall(request_id.clone())))
            }
            DeviceChooser { chooser, .. } if !chooser.open => {
                drop(self.settle(&PromptKey::DeviceChooser(chooser.id)))
            }
            CastDialog { dialog, .. } if !dialog.open => {
                drop(self.settle(&PromptKey::CastDialog(dialog.id)))
            }
            DocumentCommitted { tab } => self.retain(|open| {
                !(open.tab() == Some(*tab) && matches!(open, ExternalAppRequest { .. }))
            }),
            TabWillClose { tab } => self.retain(|open| open.tab() != Some(*tab)),
            WindowClosed { window } => self.retain(|open| open.window() != Some(*window)),
            QuitCancelled => {
                self.quit_cancellations += 1;
                self.engine_shutting_down = false;
                self.end_quit(None);
            }
            WillShutDown => self.engine_shutting_down = true,
            MenuCommand { command, arg } if command == "terminateUnanswered" => {
                self.end_quit(arg.as_deref());
            }
            _ => {
                if let Some(key) = event.prompt() {
                    if key == PromptKey::Terminate {
                        self.quit_requests += 1;
                    }
                    self.settle(&key);
                    if self.open.len() >= OPEN_PROMPT_LIMIT {
                        match self.open.iter().position(|e| e.0.evictable()) {
                            Some(oldest) => drop(self.remove(oldest)),
                            None if key != PromptKey::Terminate => {
                                log::warn!(
                                    "the open prompt ledger is full of unanswered confirmations; {key:?} isn't held for a resync"
                                );
                                return;
                            }
                            None => {}
                        }
                    }
                    let weight = event.weight();
                    self.bytes += weight;
                    self.open
                        .push_back((key, event.clone(), stamp.clone(), weight));
                    self.evict_over_bytes();
                }
            }
        }
    }
}

type WakeHook = Arc<dyn Fn() + Send + Sync>;
type Tap = Arc<dyn Fn(&EngineEvent) + Send + Sync>;
pub type EventStamp = Option<Arc<str>>;
type StampHook = Arc<dyn Fn() -> EventStamp + Send + Sync>;

#[derive(Clone, Copy)]
struct Limits {
    events: usize,
    bytes: usize,
}

const SCROLL_HISTORY: usize = 256;

struct QueueState {
    slots: VecDeque<Option<(EngineEvent, Option<CoalesceKey>, EventStamp)>>,
    head_seq: u64,
    live: usize,
    bytes: usize,
    latest: HashMap<CoalesceKey, u64>,
    lost_scrolls: Recent<ViewToken, bool, SCROLL_HISTORY>,
    require_scroll_begin: bool,
    refused: VecDeque<(EngineEvent, EventStamp)>,
    loss: loss::Loss,
    dropped_stamp: EventStamp,
    capacity: usize,
    byte_budget: usize,
    finished: bool,
}

impl QueueState {
    fn new(limits: Limits, finished: bool) -> Self {
        Self {
            slots: VecDeque::new(),
            head_seq: 0,
            live: 0,
            bytes: 0,
            latest: HashMap::new(),
            lost_scrolls: Recent::default(),
            require_scroll_begin: false,
            refused: VecDeque::new(),
            loss: loss::Loss::default(),
            dropped_stamp: None,
            capacity: limits.events.max(1),
            byte_budget: limits.bytes.max(1),
            finished,
        }
    }

    fn insert(&mut self, mut event: EngineEvent, stamp: EventStamp) {
        if self.finished || self.loss.staged() {
            return;
        }
        let key = event.coalesce_key();
        if let Some(key) = key
            && let Some(&seq) = self.latest.get(&key)
            && seq >= self.head_seq
        {
            let index = (seq - self.head_seq) as usize;
            if let Some(slot) = self.slots.get_mut(index)
                && let Some((older, _, _)) = slot.take()
            {
                self.live -= 1;
                self.bytes -= older.weight();
                event = event.merge_into(older);
            }
        }
        if let EngineEvent::PageScroll { view, ack, .. } = &event {
            if *ack == PageScrollAck::Begin {
                if self.require_scroll_begin {
                    self.lost_scrolls.insert(*view, false);
                } else {
                    self.lost_scrolls.remove(view);
                }
            } else if self
                .lost_scrolls
                .get(view)
                .copied()
                .unwrap_or(self.require_scroll_begin)
            {
                self.loss.record(1, false);
                self.dropped_stamp = stamp;
                return;
            }
        }
        let weight = event.weight();
        let droppable = event.is_droppable();
        let over_bytes = weight > 0
            && self.bytes + weight > self.byte_budget
            && (droppable || weight > SMALL_EVENT_BYTES)
            && (key.is_none() || droppable)
            && event.prompt().is_none()
            && !matches!(
                event,
                EngineEvent::PasswordPrompt { .. }
                    | EngineEvent::AutofillPrompt { .. }
                    | EngineEvent::DeviceChooser { .. }
                    | EngineEvent::CastDialog { .. }
            );
        if over_bytes || (self.live >= self.capacity && droppable) {
            self.loss.record(1, event.needs_service_snapshot());
            self.dropped_stamp = stamp.clone();
            if let EngineEvent::PageScroll { view, .. } = &event {
                self.require_scroll_begin |= self.lost_scrolls.insert(*view, true).is_some();
            }
            self.refuse(&event, &stamp);
            return;
        }
        if self.live >= self.capacity * HARD_LIMIT_FACTOR
            || self.bytes + weight > self.byte_budget.saturating_mul(HARD_LIMIT_FACTOR)
        {
            self.dropped_stamp = stamp.clone();
            let lost: Vec<(EngineEvent, EventStamp)> = self
                .slots
                .drain(..)
                .flatten()
                .map(|(lost, _, stamp)| (lost, stamp))
                .chain(std::iter::once((event, stamp)))
                .collect();
            self.loss.record(lost.len() as u64, true);
            for (lost, stamp) in &lost {
                if let EngineEvent::PageScroll { view, .. } = lost {
                    self.require_scroll_begin |= self.lost_scrolls.insert(*view, true).is_some();
                }
                self.refuse(lost, stamp);
            }
            self.latest.clear();
            self.live = 0;
            self.bytes = 0;
            return;
        }
        let seq = self.head_seq + self.slots.len() as u64;
        if let Some(key) = key {
            self.latest.insert(key, seq);
        }
        self.slots.push_back(Some((event, key, stamp)));
        self.live += 1;
        self.bytes += weight;
        if self.slots.len() > self.live * 2 + 32 {
            self.compact();
        }
    }

    fn refuse(&mut self, lost: &EngineEvent, stamp: &EventStamp) {
        let Some(refusal) = lost.refusal() else {
            return;
        };
        if self.refused.len() >= REFUSAL_LIMIT && self.refused.pop_front().is_some() {
            self.loss.record(1, false);
        }
        self.refused.push_back((refusal, stamp.clone()));
    }

    fn compact(&mut self) {
        let slots = std::mem::take(&mut self.slots);
        self.latest.clear();
        for (event, key, stamp) in slots.into_iter().flatten() {
            if let Some(key) = key {
                self.latest
                    .insert(key, self.head_seq + self.slots.len() as u64);
            }
            self.slots.push_back(Some((event, key, stamp)));
        }
    }

    fn pop(&mut self) -> Option<EngineEvent> {
        self.pop_stamped().map(|(event, _)| event)
    }

    fn pop_stamped(&mut self) -> Option<(EngineEvent, EventStamp)> {
        if let Some((count, resync)) = self.loss.take() {
            let stamp = self.dropped_stamp.take();
            return Some((EngineEvent::EventsDropped { count, resync }, stamp));
        }
        if let Some(refusal) = self.refused.pop_front() {
            return Some(refusal);
        }
        while let Some(slot) = self.slots.pop_front() {
            let seq = self.head_seq;
            self.head_seq += 1;
            if let Some((event, key, stamp)) = slot {
                self.live -= 1;
                self.bytes -= event.weight();
                if let Some(key) = key
                    && self.latest.get(&key) == Some(&seq)
                {
                    self.latest.remove(&key);
                }
                return Some((event, stamp));
            }
        }
        None
    }

    fn is_empty(&self) -> bool {
        self.live == 0 && !self.loss.pending() && self.refused.is_empty()
    }
}

struct Queue {
    state: Mutex<QueueState>,
    waker: AtomicWaker,
    hook: Mutex<Option<WakeHook>>,
    tap: Mutex<Option<Tap>>,
    stamp: Mutex<Option<StampHook>>,
}

impl Queue {
    fn stamp_now(&self) -> EventStamp {
        let hook = self.stamp.lock().clone();
        hook.and_then(|stamp| stamp())
    }

    fn insert(&self, event: EngineEvent, stamp: EventStamp) -> bool {
        let mut state = self.state.lock();
        let was_empty = state.is_empty();
        state.insert(event, stamp);
        was_empty && !state.is_empty()
    }

    fn mark_finished(&self) {
        let mut state = self.state.lock();
        state.finished = true;
        state.lost_scrolls = Recent::default();
    }

    fn wake(&self) {
        let hook = self.hook.lock().clone();
        let woke = catch_unwind(AssertUnwindSafe(|| {
            self.waker.wake();
            if let Some(hook) = hook {
                hook();
            }
        }));
        if woke.is_err() {
            log::error!("an engine event subscriber's wake hook panicked");
        }
    }
}

#[derive(Default)]
struct Registry {
    queues: Vec<Arc<Queue>>,
    closed: bool,
}

struct BusInner {
    registry: RwLock<Registry>,
    ledger: Mutex<OpenPrompts>,
    limits: Limits,
    published: AtomicU64,
}

#[derive(Clone)]
pub struct EventBus {
    inner: Arc<BusInner>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for EventBus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventBus")
            .field("subscribers", &self.subscriber_count())
            .field("published", &self.published())
            .finish()
    }
}

impl EventBus {
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_EVENT_CAPACITY)
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self::with_limits(capacity, DEFAULT_EVENT_BYTES)
    }

    pub fn with_limits(capacity: usize, bytes: usize) -> Self {
        Self {
            inner: Arc::new(BusInner {
                registry: RwLock::new(Registry::default()),
                ledger: Mutex::new(OpenPrompts::default()),
                limits: Limits {
                    events: capacity.max(1),
                    bytes: bytes.max(1),
                },
                published: AtomicU64::new(0),
            }),
        }
    }

    pub fn subscribe(&self) -> EventSubscription {
        let mut registry = self.inner.registry.write();
        let queue = Arc::new(Queue {
            state: Mutex::new(QueueState::new(self.inner.limits, registry.closed)),
            waker: AtomicWaker::new(),
            hook: Mutex::new(None),
            tap: Mutex::new(None),
            stamp: Mutex::new(None),
        });
        if !registry.closed {
            registry.queues.push(queue.clone());
        }
        drop(registry);
        EventSubscription {
            queue,
            bus: Arc::downgrade(&self.inner),
        }
    }

    pub fn publish(&self, mut event: EngineEvent) {
        self.tap(&event);
        let targets: SmallVec<[(Arc<Queue>, EventStamp); 4]> = {
            let queues: SmallVec<[Arc<Queue>; 4]> = {
                let registry = self.inner.registry.read();
                if registry.closed {
                    return;
                }
                registry.queues.iter().cloned().collect()
            };
            queues
                .into_iter()
                .map(|queue| {
                    let stamp = queue.stamp_now();
                    (queue, stamp)
                })
                .collect()
        };
        let mut ledger = self.inner.ledger.lock();
        if self.inner.registry.read().closed {
            return;
        }
        if let EngineEvent::MenuCommand { command, arg } = &mut event
            && command == "terminateRequested"
            && arg.is_none()
        {
            *arg = Some(format!(
                "{UNNUMBERED_QUIT_PREFIX}{}",
                ledger.quit_requests + 1
            ));
        }
        if event.touches_prompts() {
            let stamp = targets.iter().find_map(|(_, stamp)| stamp.clone());
            ledger.observe(&event, &stamp);
        }
        self.inner.published.fetch_add(1, Ordering::Relaxed);
        let mut ready: SmallVec<[bool; 4]> = SmallVec::new();
        if let Some(((last, last_stamp), rest)) = targets.split_last() {
            for (queue, stamp) in rest {
                ready.push(queue.insert(event.clone(), stamp.clone()));
            }
            ready.push(last.insert(event, last_stamp.clone()));
        }
        drop(ledger);
        for ((queue, _), ready) in targets.iter().zip(ready) {
            if ready {
                queue.wake();
            }
        }
    }

    fn tap(&self, event: &EngineEvent) {
        let taps: SmallVec<[Tap; 2]> = {
            let registry = self.inner.registry.read();
            if registry.closed {
                return;
            }
            registry
                .queues
                .iter()
                .filter_map(|queue| queue.tap.lock().clone())
                .collect()
        };
        for tap in taps {
            if catch_unwind(AssertUnwindSafe(|| tap(event))).is_err() {
                log::error!("an engine event subscriber's tap panicked");
            }
        }
    }

    pub fn open_prompts(&self) -> Vec<EngineEvent> {
        self.inner
            .ledger
            .lock()
            .open
            .iter()
            .map(|(_, event, _, _)| event.clone())
            .collect()
    }

    pub fn open_prompts_stamped(&self) -> Vec<(EngineEvent, EventStamp)> {
        self.inner
            .ledger
            .lock()
            .open
            .iter()
            .map(|(_, event, stamp, _)| (event.clone(), stamp.clone()))
            .collect()
    }

    pub fn settle_prompt(&self, key: &PromptKey) -> Option<EngineEvent> {
        self.inner.ledger.lock().settle(key)
    }

    pub fn has_open_prompt(&self, key: &PromptKey) -> bool {
        self.inner
            .ledger
            .lock()
            .open
            .iter()
            .any(|(open, _, _, _)| open == key)
    }

    pub fn quit_cancellations(&self) -> u64 {
        self.inner.ledger.lock().quit_cancellations
    }

    pub fn open_quit(&self) -> Option<(Option<String>, u64)> {
        let ledger = self.inner.ledger.lock();
        ledger
            .quit_attempt()
            .map(|attempt| (attempt, ledger.quit_requests))
    }

    pub fn settle_quit(&self, request: u64) -> bool {
        let mut ledger = self.inner.ledger.lock();
        if ledger.quit_attempt().is_some() && ledger.quit_requests == request {
            ledger.settle(&PromptKey::Terminate).is_some()
        } else {
            false
        }
    }

    pub fn engine_shutting_down(&self) -> bool {
        self.inner.ledger.lock().engine_shutting_down
    }

    pub fn open_quit_attempt(&self) -> Option<Option<String>> {
        self.inner.ledger.lock().quit_attempt()
    }

    pub fn has_subscribers(&self) -> bool {
        self.subscriber_count() > 0
    }

    pub fn subscriber_count(&self) -> usize {
        self.inner.registry.read().queues.len()
    }

    pub fn published(&self) -> u64 {
        self.inner.published.load(Ordering::Relaxed)
    }

    pub fn close(&self) {
        let queues = {
            let mut ledger = self.inner.ledger.lock();
            let mut registry = self.inner.registry.write();
            if registry.closed {
                return;
            }
            registry.closed = true;
            ledger.clear();
            std::mem::take(&mut registry.queues)
        };
        for queue in &queues {
            queue.mark_finished();
        }
        for queue in &queues {
            queue.wake();
        }
    }

    pub fn is_closed(&self) -> bool {
        self.inner.registry.read().closed
    }
}

pub struct EventSubscription {
    queue: Arc<Queue>,
    bus: Weak<BusInner>,
}

impl EventSubscription {
    pub fn is_queued(&self, event: &EngineEvent) -> bool {
        self.queue
            .state
            .lock()
            .slots
            .iter()
            .flatten()
            .any(|(queued, _, _)| queued == event)
    }

    pub fn quit_cancellations_in_flight(&self) -> Option<(u64, u64)> {
        let bus = self.bus.upgrade()?;
        let ledger = bus.ledger.lock();
        let state = self.queue.state.lock();
        let queued = state
            .slots
            .iter()
            .flatten()
            .filter(|(event, _, _)| matches!(event, EngineEvent::QuitCancelled))
            .count() as u64;
        Some((ledger.quit_cancellations, queued))
    }
}

impl std::fmt::Debug for EventSubscription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventSubscription")
            .field("pending", &self.pending())
            .finish()
    }
}

impl EventSubscription {
    pub fn try_next(&self) -> Option<EngineEvent> {
        self.queue.state.lock().pop()
    }

    pub fn drain(&self) -> Vec<EngineEvent> {
        let mut state = self.queue.state.lock();
        let mut events = Vec::with_capacity(
            state.live + state.refused.len() + usize::from(state.loss.pending()),
        );
        while let Some(event) = state.pop() {
            events.push(event);
        }
        events
    }

    pub fn drain_stamped(&self) -> Vec<(EngineEvent, EventStamp)> {
        let mut state = self.queue.state.lock();
        let mut events = Vec::with_capacity(
            state.live + state.refused.len() + usize::from(state.loss.pending()),
        );
        while let Some(stamped) = state.pop_stamped() {
            events.push(stamped);
        }
        events
    }

    pub fn set_stamp(&self, stamp: impl Fn() -> EventStamp + Send + Sync + 'static) {
        *self.queue.stamp.lock() = Some(Arc::new(stamp));
    }

    pub fn pending(&self) -> usize {
        let state = self.queue.state.lock();
        state.live + state.refused.len() + usize::from(state.loss.pending())
    }

    pub fn set_wake_hook(&self, hook: impl Fn() + Send + Sync + 'static) {
        *self.queue.hook.lock() = Some(Arc::new(hook));
        let ready = !self.queue.state.lock().is_empty();
        if ready {
            self.queue.wake();
        }
    }

    pub fn set_tap(&self, tap: impl Fn(&EngineEvent) + Send + Sync + 'static) {
        *self.queue.tap.lock() = Some(Arc::new(tap));
    }

    pub fn is_finished(&self) -> bool {
        let state = self.queue.state.lock();
        state.finished && state.is_empty()
    }
}

impl Drop for EventSubscription {
    fn drop(&mut self) {
        *self.queue.hook.lock() = None;
        *self.queue.tap.lock() = None;
        *self.queue.stamp.lock() = None;
        if let Some(bus) = self.bus.upgrade() {
            bus.registry
                .write()
                .queues
                .retain(|queue| !Arc::ptr_eq(queue, &self.queue));
        }
    }
}

impl Stream for EventSubscription {
    type Item = EngineEvent;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<EngineEvent>> {
        if let Some(event) = self.try_next() {
            return Poll::Ready(Some(event));
        }
        self.queue.waker.register(cx.waker());
        let mut state = self.queue.state.lock();
        match state.pop() {
            Some(event) => Poll::Ready(Some(event)),
            None if state.finished => Poll::Ready(None),
            None => Poll::Pending,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use EngineEvent as E;
    use PageScrollAck as Ack;
    use PromptKey as PK;
    use futures::StreamExt;
    use futures::executor::block_on;
    use serde_json::json;
    use std::sync::atomic::AtomicUsize;

    fn t(raw: u64) -> EngineTabId {
        EngineTabId::from_raw(raw).unwrap()
    }

    fn w(raw: u64) -> EngineWindowId {
        EngineWindowId::from_raw(raw).unwrap()
    }

    fn sub(bus: EventBus) -> (EventBus, EventSubscription) {
        let ev = bus.subscribe();
        (bus, ev)
    }

    fn send(bus: &EventBus, evs: impl IntoIterator<Item = E>) {
        for ev in evs {
            bus.publish(ev);
        }
    }

    fn close(tab: u64) -> E {
        E::TabWillClose { tab: t(tab) }
    }

    fn drop_ev(count: u64) -> E {
        E::EventsDropped {
            count,
            resync: false,
        }
    }

    fn overflow(bus: &EventBus, base: u64, count: u64) {
        send(bus, (0..count).map(|n| close(base + n)));
    }

    fn assert_resync(d: &[E]) {
        assert!(
            matches!(d.first(), Some(E::EventsDropped { resync: true, .. })),
            "{d:?}"
        );
    }

    fn prog(tab: u64, progress: f64) -> E {
        E::ProgressChanged {
            tab: t(tab),
            progress,
        }
    }

    fn confirm(win: u64, count: i32, request: u64) -> E {
        E::ConfirmCloseWithDownloads {
            window: w(win),
            count,
            request,
        }
    }

    fn svc(topic: &str, payload: Value) -> E {
        E::Service(ServiceEvent {
            topic: topic.into(),
            profile: None,
            off_the_record: false,
            payload,
        })
    }

    fn dl(state: &str) -> E {
        E::Download(DownloadEvent::Changed {
            profile: None,
            item: Box::new(DownloadItem {
                id: "d1".into(),
                state: state.into(),
                ..Default::default()
            }),
        })
    }

    fn page(kind: &str, json: String, frame: &str) -> E {
        E::PageMessage {
            tab: t(1),
            message: PageMessage {
                kind: kind.into(),
                json,
                frame_id: frame.into(),
                main_frame: frame.is_empty() || frame == "1:1",
                origin: (!frame.is_empty()).then(|| "https://chat.example".into()),
            },
        }
    }

    fn notif(kind: &str, frame: &str, id: &str, body_len: usize) -> E {
        let payload = if body_len == 0 {
            format!(r#"{{"id":"{id}"}}"#)
        } else {
            json!({ "id": id, "title": "t", "body": "b".repeat(body_len) }).to_string()
        };
        page(kind, payload, frame)
    }

    fn refused(id: &str) -> E {
        E::NotificationRefused {
            tab: t(1),
            frame_id: "4:9".into(),
            id: id.into(),
        }
    }

    fn perm(tab: Option<u64>, id: &str, origin: &str) -> E {
        E::PermissionRequested {
            tab: tab.map(t),
            request: PermissionRequest {
                id: id.into(),
                origin: origin.into(),
                ..Default::default()
            },
        }
    }

    fn quit(ask: bool, arg: Option<&str>) -> E {
        let cmd = if ask {
            "terminateRequested"
        } else {
            "terminateUnanswered"
        };
        E::MenuCommand {
            command: cmd.into(),
            arg: arg.map(str::to_owned),
        }
    }

    fn ack(ack: Ack, consumed: bool) -> E {
        E::PageScroll {
            view: NativeViewHandle(8 as *mut _).token(),
            ack,
            consumed,
        }
    }

    fn chooser(id: i32, open: bool, opts: usize) -> E {
        E::DeviceChooser {
            tab: Some(t(1)),
            chooser: DeviceChooser {
                id,
                open,
                options: vec![DeviceOption::default(); opts],
                ..Default::default()
            },
        }
    }

    fn ext_app(tab: u64, id: &str, app: &str) -> E {
        E::ExternalAppRequest {
            tab: t(tab),
            request: json!({ "id": id, "app": app, "title": format!("Open {app}?") }),
        }
    }

    fn count_wakes(ev: &EventSubscription) -> Arc<AtomicUsize> {
        let count = Arc::new(AtomicUsize::new(0));
        let c = count.clone();
        ev.set_wake_hook(move || {
            c.fetch_add(1, Ordering::SeqCst);
        });
        count
    }

    fn with_bus_stamp(
        f: impl Fn(&EventBus) + Send + Sync + 'static,
    ) -> (Arc<EventBus>, EventSubscription) {
        let bus = Arc::new(EventBus::with_capacity(16));
        let ev = bus.subscribe();
        let weak = Arc::downgrade(&bus);
        ev.set_stamp(move || {
            if let Some(b) = weak.upgrade() {
                f(&b);
            }
            None
        });
        (bus, ev)
    }

    #[test]
    fn tab_strips_keep_the_last_snapshot_of_each_chromium_window() {
        let (bus, ev) = sub(EventBus::new());
        let strip = |json| crate::abi::decode_service_event("tabs.strip", json);
        let first = strip(r#"{"window":17,"groups":[]}"#);
        let other = strip(r#"{"window":18,"groups":[]}"#);
        let latest = strip(r#"{"window":17,"groups":[{"id":"token"}]}"#);
        send(&bus, [first, other.clone(), latest.clone()]);
        assert_eq!(ev.drain(), [other, latest]);
    }

    #[test]
    fn tab_strips_over_the_byte_budget_keep_one_snapshot_per_chromium_window() {
        let (bus, ev) = sub(EventBus::with_limits(64, 100_000));
        bus.publish(page("nowPlaying", "x".repeat(90_000), "4:9"));
        let title = "x".repeat(SMALL_EVENT_BYTES + 1);
        let strip = |window: u64, n: u64| {
            crate::abi::decode_service_event(
                "tabs.strip",
                &json!({"window": window, "n": n, "groups": [{"id": "g", "title": title}]})
                    .to_string(),
            )
        };
        let quiet = strip(18, 0);
        bus.publish(quiet.clone());
        for n in 0..(REFUSAL_LIMIT as u64 + 44) {
            bus.publish(strip(17, n));
        }
        let strips: Vec<E> = ev
            .drain()
            .into_iter()
            .filter(|e| matches!(e, E::Service(s) if s.is_tab_strip()))
            .collect();
        assert_eq!(strips, [quiet, strip(17, REFUSAL_LIMIT as u64 + 43)]);
    }

    #[test]
    fn state_coalescing_blocked_counts_and_accessors() {
        let (bus, ev) = sub(EventBus::new());
        let commit = E::DocumentCommitted { tab: t(1) };
        let items = [
            prog(1, 0.1),
            commit.clone(),
            prog(1, 0.5),
            prog(2, 0.2),
            prog(1, 0.9),
        ];
        send(&bus, items);
        assert_eq!(ev.drain(), [commit, prog(2, 0.2), prog(1, 0.9)]);
        bus.publish(prog(1, 1.0));
        assert_eq!(ev.drain(), [prog(1, 1.0)]);

        let blk = |count, u: &str| E::RequestsBlocked {
            tab: t(1),
            count,
            last_url: u.into(),
        };
        send(&bus, [blk(2, "a"), blk(3, "b")]);
        assert_eq!(ev.drain(), [blk(5, "b")]);

        let ins = E::TabInserted {
            window: w(2),
            tab: t(3),
            opener: None,
            disposition: "foreground".into(),
        };
        assert_eq!(
            (ins.tab(), ins.window(), E::Started.tab()),
            (Some(t(3)), Some(w(2)), None)
        );
    }

    #[test]
    fn extension_window_requests_count_against_the_byte_budget() {
        let (bus, ev) = sub(EventBus::with_limits(10, 1024));
        bus.publish(E::ExtensionWindowRequest(
            crate::commands::ExtensionWindowRequest::CreateWindow {
                request: "c1".into(),
                tabs: Vec::new(),
                urls: vec![format!("https://a.test/{}", "x".repeat(16 * 1024))],
                focused: true,
                state: crate::commands::ExtensionWindowState::Normal,
                popup: false,
                profile: None,
                incognito: false,
            },
        ));
        assert!(matches!(
            ev.drain().as_slice(),
            [E::EventsDropped { count: 1, .. }]
        ));
    }

    #[test]
    fn service_loss_requests_one_resnapshot_per_burst() {
        for topic in [
            "bookmarks.changed",
            "history.changed",
            "extensions.changed",
            "extensions.action",
            "extensions.grants",
        ] {
            for bytes in [32, DEFAULT_EVENT_BYTES] {
                let (bus, ev) = sub(EventBus::with_limits(1, bytes));
                for size in 1..=8 {
                    if bytes == DEFAULT_EVENT_BYTES {
                        bus.publish(close(1));
                    }
                    for _ in 0..size {
                        bus.publish(svc(topic, json!({"value": "x".repeat(64)})));
                    }
                    bus.publish(page("noise", "x".repeat(64), "1"));
                    let drained = ev.drain();
                    assert_resync(&drained);
                    assert_eq!(
                        drained
                            .iter()
                            .filter(|e| matches!(e, E::EventsDropped { .. }))
                            .count(),
                        1
                    );
                    assert!(ev.drain().is_empty());
                }
            }
        }
    }

    #[test]
    fn byte_budget_drops_oversized_messages_and_shares() {
        let (bus, ev) = sub(EventBus::with_limits(10, 1024));
        let paths = vec![format!("/{}.crx", "x".repeat(16 * 1024))];
        bus.publish(E::ExtensionFilesDropped {
            tab: Some(t(1)),
            paths,
        });
        assert!(matches!(
            ev.drain().as_slice(),
            [E::EventsDropped { count: 1, .. }]
        ));

        let (bus, ev) = sub(EventBus::with_limits(64, 3000));
        for _ in 0..5 {
            bus.publish(page("nowPlaying", "x".repeat(1000), ""));
        }
        bus.publish(close(1));
        let d = ev.drain();
        assert_eq!((d.len(), &d[0], &d[3]), (4, &drop_ev(3), &close(1)));
        bus.publish(page("nowPlaying", "x".repeat(1000), ""));
        assert_eq!(ev.drain().len(), 1);

        let (bus, ev) = sub(EventBus::with_limits(64, 4000));
        let cmd = E::ContextMenuCommand {
            tab: t(1),
            item: "search".into(),
            text: "y".repeat(2000),
            modifiers: Value::Null,
        };
        let share = json!({ "kind": "image", "image": "x".repeat(SMALL_EVENT_BYTES + 1) });
        bus.publish(page("nowPlaying", "x".repeat(3000), ""));
        bus.publish(E::ShareFromContextMenu { tab: t(1), share });
        bus.publish(cmd.clone());
        let d = ev.drain();
        assert_eq!(d[0], drop_ev(1));
        assert!(
            !d.iter()
                .any(|e| matches!(e, E::ShareFromContextMenu { .. }))
        );
        assert_eq!(d.last(), Some(&cmd));
    }

    #[test]
    fn lifecycle_events_are_never_coalesced_or_dropped() {
        let (bus, ev) = sub(EventBus::with_capacity(2));
        let status = |n: u64| E::StatusText {
            tab: t(n + 1),
            text: format!("{n}"),
        };
        send(&bus, (0..10).map(status));
        let life = [
            close(1),
            E::TabRemoved {
                window: w(1),
                tab: t(1),
            },
            E::WindowClosed { window: w(1) },
        ];
        send(&bus, life.clone());
        let d = ev.drain();
        assert_eq!(d[0], drop_ev(8));
        assert_eq!(&d[1..3], &[status(0), status(1)]);
        assert_eq!(&d[3..], &life);
    }

    #[test]
    fn devtools_closes_control_statuses_and_downloads_survive_full_queues() {
        let closed = svc(
            "cliDevTools",
            json!({ "session": 31, "closed": "tab-closed" }),
        );
        let conn = svc("cliControl", json!({ "state": "on", "connections": 1 }));
        let idle = svc("cliControl", json!({ "state": "on", "connections": 0 }));
        let page_ev = svc(
            "cliDevTools",
            json!({ "session": 31, "method": "Page.loadEventFired" }),
        );
        fn settling(d: &[E]) -> Vec<&E> {
            d.iter().filter(|e| e.settles_state()).collect()
        }

        let (bus, ev) = sub(EventBus::with_capacity(2));
        for n in 0..4 {
            bus.publish(svc("history.changed", json!({ "n": n })));
        }
        send(
            &bus,
            [conn.clone(), page_ev.clone(), closed.clone(), idle.clone()],
        );
        let d = ev.drain();
        assert!(!d.contains(&page_ev), "{d:?}");
        assert_eq!(settling(&d), [&conn, &closed, &idle]);

        let (bus, ev) = sub(EventBus::with_capacity(1));
        send(&bus, [conn.clone(), closed.clone(), idle.clone()]);
        overflow(&bus, 1, 2);
        let d = ev.drain();
        assert_resync(&d);
        assert_eq!(settling(&d), [&conn, &closed, &idle]);

        let (bus, ev) = sub(EventBus::with_capacity(1));
        for s in ["downloading", "downloading", "finished", "downloading"] {
            bus.publish(dl(s));
        }
        let d = ev.drain();
        let states: Vec<_> = d
            .iter()
            .filter_map(|e| match e {
                E::Download(DownloadEvent::Changed { item, .. }) => Some(item.state.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(states, ["downloading", "finished"], "{d:?}");

        let finished = dl("finished");
        let removed = E::Download(DownloadEvent::Removed {
            profile: None,
            id: "d1".into(),
            off_the_record: false,
        });
        let (bus, ev) = sub(EventBus::with_capacity(1));
        send(&bus, [finished.clone(), removed.clone()]);
        overflow(&bus, 1, 4);
        let d = ev.drain();
        assert_resync(&d);
        let kept: Vec<_> = d.iter().filter(|e| matches!(e, E::Download(_))).collect();
        assert_eq!(kept, [&finished, &removed]);
    }

    #[test]
    fn the_drop_marker_carries_the_stamp_of_the_newest_event_it_dropped() {
        let check = |limit: usize, want_count: Option<u64>, make: fn(usize) -> E| {
            let (bus, ev) = sub(EventBus::with_capacity(1));
            let epoch = Arc::new(AtomicUsize::new(1));
            let cur = epoch.clone();
            ev.set_stamp(move || Some(Arc::from(format!("e{}", cur.load(Ordering::SeqCst)))));
            for n in 0..=limit {
                if n == limit {
                    epoch.store(2, Ordering::SeqCst);
                }
                bus.publish(make(n));
            }
            let d = ev.drain_stamped();
            let ok = matches!(d[0].0, E::EventsDropped { count, .. } if want_count.is_none_or(|c| c == count));
            assert!(ok, "{d:?}");
            assert_eq!(d[0].1.as_deref(), Some("e2"));
        };
        check(2, Some(2), |n| svc("history.changed", json!({ "n": n })));
        check(REFUSAL_LIMIT + 1, None, |n| {
            notif("notification", "1:1", &format!("n{n}"), 0)
        });
    }

    #[test]
    fn subscriptions_fan_out_unlink_and_close_streams() {
        let (bus, first) = sub(EventBus::new());
        let second = bus.subscribe();
        bus.publish(E::Started);
        assert_eq!(first.drain(), [E::Started]);
        assert_eq!(second.drain(), [E::Started]);
        drop(second);
        bus.publish(E::QuitCancelled);
        assert_eq!((bus.subscriber_count(), bus.published()), (1, 2));
        assert_eq!(first.try_next(), Some(E::QuitCancelled));
        drop(first);
        assert_eq!((bus.subscriber_count(), bus.has_subscribers()), (0, false));

        let (bus, mut ev) = sub(EventBus::new());
        bus.publish(E::Started);
        bus.close();
        bus.publish(E::QuitCancelled);
        assert_eq!(block_on(ev.next()), Some(E::Started));
        assert_eq!(block_on(ev.next()), None);
        assert!(ev.is_finished() && ev.try_next().is_none());

        let mut late = bus.subscribe();
        bus.publish(E::Started);
        assert_eq!(block_on(late.next()), None);
        assert_eq!((bus.subscriber_count(), bus.is_closed()), (0, true));

        let (bus, mut ev) = sub(EventBus::new());
        let thread = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(20));
            bus.publish(close(9));
        });
        assert_eq!(block_on(ev.next()), Some(close(9)));
        thread.join().unwrap();
    }

    #[test]
    fn wake_hooks_and_taps() {
        let (bus, ev) = sub(EventBus::new());
        let wakes = count_wakes(&ev);
        send(&bus, [E::Started, E::QuitCancelled]);
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
        ev.drain();
        bus.publish(E::WillShutDown);
        assert_eq!(wakes.load(Ordering::SeqCst), 2);

        let (bus, ev) = sub(EventBus::new());
        let (inner, extra) = (bus.clone(), Arc::new(Mutex::new(Vec::new())));
        let keep = extra.clone();
        ev.set_wake_hook(move || {
            keep.lock().push(inner.subscribe());
            inner.publish(E::QuitCancelled);
        });
        bus.publish(E::Started);
        assert_eq!(ev.drain(), [E::Started, E::QuitCancelled]);
        assert_eq!(extra.lock().len(), 1);

        let (bus, ev) = sub(EventBus::new());
        let (inner, late) = (bus.clone(), Arc::new(Mutex::new(None)));
        let keep = late.clone();
        ev.set_wake_hook(move || *keep.lock() = Some(inner.subscribe()));
        bus.close();
        assert!(
            late.lock()
                .as_ref()
                .is_some_and(EventSubscription::is_finished)
        );

        let (bus, first) = sub(EventBus::new());
        let second = bus.subscribe();
        first.set_wake_hook(|| panic!("hook failure"));
        let calls = count_wakes(&second);
        bus.publish(E::Started);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let _ = (second.drain(), first.drain());
        bus.close();
        assert!(first.is_finished() && second.is_finished());
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        let (bus, ev) = sub(EventBus::with_capacity(1));
        let seen = Arc::new(AtomicUsize::new(0));
        let c = seen.clone();
        ev.set_tap(move |e| {
            if matches!(e, E::WillShutDown) {
                c.fetch_add(1, Ordering::SeqCst);
            }
        });
        send(&bus, [E::QuitCancelled, E::WillShutDown]);
        assert_eq!((seen.load(Ordering::SeqCst), ev.pending()), (1, 2));
    }

    #[test]
    fn retained_scroll_losses_plateau() {
        let (bus, ev) = sub(EventBus::with_capacity(1));
        bus.publish(E::Started);
        for view in 1..=10_000 {
            bus.publish(E::PageScroll {
                view: ViewToken::from_raw(view).unwrap(),
                ack: Ack::Begin,
                consumed: false,
            });
        }
        let _ = ev.drain();
        bus.publish(ack(Ack::Update, false));
        assert_eq!(ev.drain(), [drop_ev(1)]);
        assert_eq!(ev.queue.state.lock().lost_scrolls.len(), SCROLL_HISTORY);
        bus.publish(ack(Ack::Begin, true));
        assert_eq!(ev.drain(), [ack(Ack::Begin, true)]);
        bus.publish(ack(Ack::Update, false));
        assert_eq!(ev.drain(), [ack(Ack::Update, false)]);
        bus.close();
        assert!(ev.queue.state.lock().lost_scrolls.is_empty());
    }

    #[test]
    fn scroll_ack_ordering_and_lost_ack_suppression() {
        let (bus, ev) = sub(EventBus::new());
        let sent = [
            ack(Ack::Begin, true),
            ack(Ack::Update, true),
            ack(Ack::Update, false),
            ack(Ack::Begin, true),
            ack(Ack::Update, false),
        ];
        send(&bus, sent.clone());
        assert_eq!(ev.drain(), sent);

        let (bus, ev) = sub(EventBus::with_capacity(1));
        send(&bus, [ack(Ack::Begin, true), ack(Ack::Update, true)]);
        assert_eq!(ev.drain(), [drop_ev(1), ack(Ack::Begin, true)]);
        bus.publish(ack(Ack::Update, false));
        assert!(!ev.drain().iter().any(|e| matches!(e, E::PageScroll { .. })));
        for item in [ack(Ack::Begin, true), ack(Ack::Update, false)] {
            bus.publish(item.clone());
            assert_eq!(ev.drain(), [item]);
        }
    }

    #[test]
    fn notification_refusals_survive_drops_stay_bounded_and_cannot_be_forged() {
        let (bus, ev) = sub(EventBus::with_limits(64, 2000));
        bus.publish(page("nowPlaying", "x".repeat(1900), "4:9"));
        bus.publish(notif("notification", "4:9", "4:9:1", 500));
        assert_eq!(ev.drain().get(1), Some(&refused("4:9:1")));

        let (bus, ev) = sub(EventBus::with_capacity(1));
        for n in 0..6 {
            bus.publish(close(1));
            bus.publish(notif("notification", "4:9", &format!("4:9:{n}"), 0));
        }
        let d = ev.drain();
        assert!(
            d.iter()
                .filter(|e| matches!(e, E::NotificationRefused { .. }))
                .count()
                >= 5
        );

        let (bus, ev) = sub(EventBus::with_capacity(1));
        for n in 0..3000 {
            bus.publish(notif("notification", "4:9", &format!("4:9:{n}"), 0));
            assert!(ev.pending() <= 300, "{} after {n}", ev.pending());
        }
        assert!(ev.drain().contains(&refused("4:9:2999")));

        let (bus, ev) = sub(EventBus::with_capacity(1));
        for n in 0..3000 {
            bus.publish(notif("notificationRefused", "4:9", &format!("4:9:{n}"), 0));
        }
        assert!(ev.pending() <= 8, "{}", ev.pending());
    }

    #[test]
    fn event_stamps_and_reentrant_stamp_hooks() {
        let (bus, ev) = sub(EventBus::with_limits(64, 2000));
        let cur: Arc<parking_lot::Mutex<EventStamp>> = Arc::default();
        let s = cur.clone();
        ev.set_stamp(move || s.lock().clone());
        let title = |s: &str| E::TitleChanged {
            tab: t(1),
            title: s.into(),
        };
        *cur.lock() = Some(Arc::from("first"));
        send(&bus, [E::QuitCancelled, title("a")]);
        *cur.lock() = Some(Arc::from("second"));
        send(
            &bus,
            [title("b"), page("nowPlaying", "x".repeat(1900), "4:9")],
        );
        *cur.lock() = Some(Arc::from("third"));
        bus.publish(notif("notification", "4:9", "4:9:1", 500));
        *cur.lock() = None;
        let stamped = ev.drain_stamped();
        let assert_stamp = |pred: fn(&E) -> bool, want: &str| {
            let got = stamped
                .iter()
                .find(|(e, _)| pred(e))
                .and_then(|(_, s)| s.as_deref());
            assert_eq!(got, Some(want));
        };
        assert_stamp(|e| matches!(e, E::QuitCancelled), "first");
        assert_stamp(|e| matches!(e, E::TitleChanged { .. }), "second");
        assert_stamp(|e| matches!(e, E::NotificationRefused { .. }), "third");
        assert_stamp(|e| matches!(e, E::EventsDropped { .. }), "third");

        let once = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (bus, ev) = with_bus_stamp(move |b| {
            if !once.swap(true, Ordering::SeqCst) {
                b.publish(E::QuitCancelled);
            }
        });
        let (done, finished) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            bus.publish(E::WillShutDown);
            let _ = done.send(());
        });
        assert!(
            finished
                .recv_timeout(std::time::Duration::from_secs(5))
                .is_ok()
        );
        assert_eq!(ev.pending(), 2);

        let (bus, _ev) = with_bus_stamp(|b| b.close());
        bus.publish(perm(Some(3), "p1", ""));
        assert!(bus.open_prompts().is_empty());

        let (bus, ev) = sub(EventBus::with_capacity(16));
        ev.set_stamp(|| Some(Arc::from("asked")));
        bus.publish(perm(Some(3), "p1", ""));
        assert_eq!(
            bus.open_prompts_stamped(),
            [(perm(Some(3), "p1", ""), Some(Arc::from("asked")))]
        );
    }

    #[test]
    fn stalled_subscribers_and_heavy_load_stay_bounded() {
        let (bus, stalled) = sub(EventBus::with_capacity(4));
        overflow(&bus, 1, 100);
        assert!(stalled.queue.state.lock().live <= 16);
        let d = stalled.drain();
        assert_resync(&d);
        let E::EventsDropped { count, .. } = d[0] else {
            unreachable!()
        };
        assert_eq!(count as usize + d.len() - 1, 100);

        let (bus, ev) = sub(EventBus::with_capacity(64));
        send(&bus, (0..100_000u64).map(|n| prog(n % 16 + 1, n as f64)));
        assert!(ev.queue.state.lock().slots.len() <= 16 * 2 + 33);
        let d = ev.drain();
        assert_eq!(d.len(), 16);
        assert!(d.iter().all(|e| matches!(e, E::ProgressChanged { .. })));
        assert_eq!(d.last(), Some(&prog(16, 99_999.0)));
    }

    #[test]
    fn prompts_survive_overflow_and_document_commit_settles_only_that_tabs_external_apps() {
        use crate::BrowserEngine;

        let (bus, stalled) = sub(EventBus::with_capacity(2));
        let initial = [
            confirm(1, 2, 7),
            perm(Some(3), "p1", ""),
            perm(Some(4), "p2", ""),
        ];
        send(&bus, initial.clone());
        overflow(&bus, 100, 40);
        assert_resync(&stalled.drain());
        assert_eq!(bus.open_prompts(), initial);
        bus.publish(E::PermissionDismissed {
            request_id: "p1".into(),
        });
        bus.publish(close(4));
        let settled = bus.settle_prompt(&PK::CloseWithDownloads(7));
        assert_eq!(settled.and_then(|e| e.window()), Some(w(1)));
        assert!(bus.open_prompts().is_empty());
        assert_eq!(bus.settle_prompt(&PK::CloseWithDownloads(7)), None);

        let engine = crate::MockBrowserEngine::with_bus(EventBus::with_capacity(2));
        let stalled = engine.events().subscribe();
        engine.emit(quit(true, None));
        for n in 0..40u64 {
            engine.emit(close(100 + n));
            engine.emit(E::WindowClosed { window: w(n + 1) });
        }
        assert_resync(&stalled.drain());
        let expected = quit(true, Some(&format!("{UNNUMBERED_QUIT_PREFIX}1")));
        assert_eq!(engine.events().open_prompts(), [expected]);
        engine.answer_terminate(false).expect("answered");
        assert!(engine.events().open_prompts().is_empty());

        let (bus, ev) = sub(EventBus::with_capacity(4));
        let cam = PermissionRequest {
            id: "p1".into(),
            origin: "https://a.test".into(),
            permissions: vec!["camera".into()],
            ..Default::default()
        };
        bus.publish(ext_app(1, "x1", "Zoom"));
        bus.publish(E::PermissionRequested {
            tab: Some(t(1)),
            request: cam,
        });
        bus.publish(ext_app(2, "x2", "Slack"));
        bus.publish(E::DocumentCommitted { tab: t(1) });
        overflow(&bus, 100, 32);
        assert_resync(&ev.drain());
        assert!(!bus.has_open_prompt(&PK::ExternalApp("x1".into())));
        assert!(bus.has_open_prompt(&PK::Permission("p1".into())));
        assert!(bus.has_open_prompt(&PK::ExternalApp("x2".into())));
        bus.publish(ext_app(1, "x3", "Zoom"));
        assert!(bus.has_open_prompt(&PK::ExternalApp("x3".into())));
    }

    #[test]
    fn prompt_byte_and_ledger_bounds() {
        let (bus, stalled) = sub(EventBus::with_limits(1024, 64 * 1024));
        let big = "x".repeat(8 * 1024);
        send(&bus, (0..40).map(|n| perm(None, &format!("p{n}"), &big)));
        let d = stalled.drain();
        assert_resync(&d);
        assert!(d.len() < 40 && bus.open_prompts().len() == 40);

        let bus = EventBus::new();
        for n in 0..40 {
            let offer = TabOffer {
                id: format!("offered:{n}"),
                url: "x".repeat(1024 * 1024),
                ..Default::default()
            };
            bus.publish(E::TabOffered { offer });
        }
        let open = bus.open_prompts();
        assert!(open.len() <= OPEN_PROMPT_BYTES / (1024 * 1024));
        assert!(matches!(open.last(), Some(E::TabOffered { offer }) if offer.id == "offered:39"));

        let (bus, stalled) = sub(EventBus::with_limits(1024, 128 * 1024));
        bus.publish(page("k", "x".repeat(100 * 1024), ""));
        let mut prompt = AutofillPrompt {
            id: 2,
            ..Default::default()
        };
        prompt
            .extra
            .insert("lines".into(), Value::Array(vec![Value::Null; 10_000]));
        let shown = E::AutofillPrompt {
            window: w(1),
            tab: t(1),
            prompt,
        };
        let sinks = vec![
            CastSink {
                name: "x".repeat(100),
                ..Default::default()
            };
            1024
        ];
        let dialog = CastDialog {
            id: 3,
            open: false,
            sinks,
            ..Default::default()
        };
        let closed = E::CastDialog {
            tab: Some(t(1)),
            dialog,
        };
        send(&bus, [shown.clone(), closed.clone()]);
        let d = stalled.drain();
        assert!(d.contains(&shown) && d.contains(&closed));
    }

    #[test]
    fn quit_ledger_settlement_and_capacity_rules() {
        let bus = EventBus::new();
        send(
            &bus,
            (0..OPEN_PROMPT_LIMIT as u64).map(|r| confirm(1, 1, r)),
        );
        bus.publish(quit(true, Some("1")));
        assert_eq!(bus.open_quit_attempt(), Some(Some("1".into())));
        assert_eq!(bus.open_prompts().len(), OPEN_PROMPT_LIMIT + 1);

        let q = quit;
        let cases = [
            (vec![q(true, None), E::QuitCancelled], None, 0),
            (vec![q(true, Some("3")), q(false, Some("3"))], None, 0),
            (vec![q(true, None), q(false, None)], None, 0),
            (vec![q(true, None), q(false, Some("4"))], Some("~1"), 1),
            (
                vec![q(true, None), q(false, Some("4")), q(false, None)],
                None,
                0,
            ),
            (
                vec![q(true, Some("4")), q(true, Some("5")), q(false, Some("4"))],
                Some("5"),
                1,
            ),
        ];
        for (evs, want, len) in cases {
            let bus = EventBus::new();
            send(&bus, evs);
            assert_eq!(bus.open_quit_attempt(), want.map(|s| Some(s.into())));
            assert_eq!(bus.open_prompts().len(), len);
        }
    }

    #[test]
    fn prompts_follow_window_open_flag_eviction_and_subscriber_order() {
        let bus = EventBus::new();
        send(
            &bus,
            [confirm(2, 1, 1), chooser(5, true, 0), chooser(5, true, 1)],
        );
        assert_eq!(bus.open_prompts().len(), 2);
        send(
            &bus,
            [E::WindowClosed { window: w(2) }, chooser(5, false, 0)],
        );
        assert!(bus.open_prompts().is_empty());
        bus.publish(perm(Some(1), "", ""));
        assert!(bus.open_prompts().is_empty());

        bus.publish(confirm(3, 1, 99));
        for n in 0..OPEN_PROMPT_LIMIT as u64 + 5 {
            bus.publish(perm(Some(n + 10), &format!("p{n}"), ""));
        }
        let open = bus.open_prompts();
        assert_eq!(open.len(), OPEN_PROMPT_LIMIT);
        assert_eq!(open[0].prompt(), Some(PK::CloseWithDownloads(99)));
        assert_eq!(open[1].prompt(), Some(PK::Permission("p6".into())));

        for n in 0..OPEN_PROMPT_LIMIT as u64 + 3 {
            bus.publish(confirm(4, 1, 1000 + n));
        }
        let open = bus.open_prompts();
        assert!(
            open.iter()
                .all(|e| matches!(e, E::ConfirmCloseWithDownloads { .. }))
        );
        assert_eq!(open.len(), OPEN_PROMPT_LIMIT);
        let last_id = 1000 + OPEN_PROMPT_LIMIT as u64 - 2;
        assert_eq!(
            open.last().and_then(E::prompt),
            Some(PK::CloseWithDownloads(last_id))
        );
        bus.close();
        assert!(bus.open_prompts().is_empty());
        bus.publish(perm(Some(1), "late", ""));
        assert!(bus.open_prompts().is_empty());

        let (bus, first) = sub(EventBus::new());
        let second = bus.subscribe();
        let pub_bus = bus.clone();
        first.set_wake_hook(move || {
            if pub_bus.has_open_prompt(&PK::Permission("p".into())) {
                pub_bus.publish(E::PermissionDismissed {
                    request_id: "p".into(),
                });
            }
        });
        bus.publish(perm(Some(1), "p", ""));
        let order = |d: Vec<E>| {
            d.iter()
                .map(|e| matches!(e, E::PermissionRequested { .. }))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            (order(first.drain()), order(second.drain())),
            (vec![true, false], vec![true, false])
        );
        assert!(bus.open_prompts().is_empty());
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UrlSender {
    pub bundle_id: Option<String>,
    pub app_name: Option<String>,
}

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::sync::Arc;

use ardia_engine::desktop::{DesktopEngine, DesktopTransport, Done, Sink, wire_profile_name};
use ardia_engine::mock::MockCall;
use ardia_engine::{
    Adoption, BrowserEngine, BrowsingDataKind, EngineBackend, EngineError, EngineEvent,
    EngineProfileId, EngineResult, EngineTabId, EngineWindowId, EventSubscription,
    KEPT_ALREADY_ASLEEP, MockBrowserEngine, NativeWindowHandle, OpenTab, Rect, Reply, TabAction,
    TabCommand, WindowCommand, valid_container_id,
};
use futures::executor::block_on;
use parking_lot::Mutex;
use proptest::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const MIN_ZOOM: f64 = 0.25;
const MAX_ZOOM: f64 = 5.0;
const DEFAULT_FRAME: Rect = Rect::new(0.0, 0.0, 1280.0, 800.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum ContainerSlot {
    Work,
    Personal,
    Banking,
    Scratch,
}

impl ContainerSlot {
    const ALL: [Self; 4] = [Self::Work, Self::Personal, Self::Banking, Self::Scratch];

    fn index(self) -> usize {
        match self {
            Self::Work => 0,
            Self::Personal => 1,
            Self::Banking => 2,
            Self::Scratch => 3,
        }
    }

    fn as_id(self) -> &'static str {
        match self {
            Self::Work => "ctr-work",
            Self::Personal => "ctr-personal",
            Self::Banking => "ctr-banking",
            Self::Scratch => "ctr-scratch",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum WindowSlot {
    Primary,
    Secondary,
    Tertiary,
}

impl WindowSlot {
    fn index(self) -> usize {
        match self {
            Self::Primary => 0,
            Self::Secondary => 1,
            Self::Tertiary => 2,
        }
    }

    fn from_index(index: usize) -> Self {
        match index % 3 {
            0 => Self::Primary,
            1 => Self::Secondary,
            _ => Self::Tertiary,
        }
    }

    fn native_handle(self) -> NativeWindowHandle {
        let addr = match self {
            Self::Primary => 0x1001_0000usize,
            Self::Secondary => 0x1002_0000usize,
            Self::Tertiary => 0x1003_0000usize,
        };
        NativeWindowHandle(addr as *mut c_void)
    }

    fn native_u64(self) -> u64 {
        self.native_handle().as_ptr() as usize as u64
    }

    fn frame(self) -> Rect {
        match self {
            Self::Primary => Rect::new(0.0, 0.0, 1280.0, 800.0),
            Self::Secondary => Rect::new(40.0, 40.0, 1440.0, 900.0),
            Self::Tertiary => Rect::new(80.0, 80.0, 1100.0, 720.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UrlKind {
    BareAboutBlank,
    AboutBlankWithQuery,
    AboutBlankWithFragment,
    HttpsAlpha,
    HttpsBeta,
    HttpsGamma,
}

impl UrlKind {
    fn as_url(self) -> &'static str {
        match self {
            Self::BareAboutBlank => "about:blank",
            Self::AboutBlankWithQuery => "about:blank?q=1",
            Self::AboutBlankWithFragment => "about:blank#top",
            Self::HttpsAlpha => "https://alpha.test/start",
            Self::HttpsBeta => "https://beta.test/dashboard",
            Self::HttpsGamma => "https://gamma.test/docs",
        }
    }
}

fn url_origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme_ok = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !scheme_ok {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    (!host.is_empty()).then(|| {
        format!(
            "{}://{}",
            scheme.to_ascii_lowercase(),
            host.to_ascii_lowercase()
        )
    })
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum StoragePartition {
    Default,
    Container(String),
}

impl StoragePartition {
    fn from_container(container: Option<&str>) -> Self {
        match container {
            Some(id) => Self::Container(id.to_owned()),
            None => Self::Default,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PartitionLifecycle {
    Active,
    Deleting,
    Deleted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AdBlockMode {
    Enabled,
    Disabled,
}

impl AdBlockMode {
    fn from_bool(enabled: bool) -> Self {
        if enabled {
            Self::Enabled
        } else {
            Self::Disabled
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ContainerIsolation {
    Strict,
    Standard,
}

impl ContainerIsolation {
    fn from_bool(strict: bool) -> Self {
        if strict { Self::Strict } else { Self::Standard }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CreateMode {
    #[default]
    Inline,
    Deferred,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ClearPolicy {
    #[default]
    SkipObliterating,
    AllowObliterating,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeleteCompletionOrder {
    InlineCreate,
    DeferredCreateClosesFirst,
    DeleteFinishesWhileOpening,
}

fn kind_touches_container_partition(kind: BrowsingDataKind) -> bool {
    matches!(kind, BrowsingDataKind::SiteData | BrowsingDataKind::Cache)
}

fn named_container_clear_kinds_supported(kinds: &[BrowsingDataKind]) -> bool {
    !kinds.is_empty() && kinds.iter().copied().all(kind_touches_container_partition)
}

#[derive(Clone, Debug, PartialEq)]
struct FeatureState {
    ad_block: AdBlockMode,
    container_isolation: ContainerIsolation,
    muted: bool,
    zoom_factor: f64,
    child_frames_created_before_commit: usize,
}

impl Default for FeatureState {
    fn default() -> Self {
        Self {
            ad_block: AdBlockMode::Enabled,
            container_isolation: ContainerIsolation::Strict,
            muted: false,
            zoom_factor: 1.0,
            child_frames_created_before_commit: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpeningOutcome {
    Pending,
    CloseRequested,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabLiveness {
    Opening {
        want_show: bool,
        outcome: OpeningOutcome,
    },
    Live {
        shown: bool,
    },
    Closed,
}

impl TabLiveness {
    fn is_opening(self) -> bool {
        matches!(self, Self::Opening { .. })
    }

    fn is_live(self) -> bool {
        matches!(self, Self::Live { .. })
    }

    fn is_closed(self) -> bool {
        matches!(self, Self::Closed)
    }

    fn is_shown(self) -> bool {
        matches!(self, Self::Live { shown: true })
    }

    fn is_close_requested(self) -> bool {
        matches!(
            self,
            Self::Opening {
                outcome: OpeningOutcome::CloseRequested,
                ..
            }
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CommitPhase {
    NeverCommitted,
    Committed { feature_mutated_after_commit: bool },
}

impl CommitPhase {
    fn has_committed(self) -> bool {
        matches!(self, Self::Committed { .. })
    }

    fn feature_mutated_after_commit(self) -> bool {
        matches!(
            self,
            Self::Committed {
                feature_mutated_after_commit: true
            }
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SleepState {
    Awake,
    SleepRequested { shared_across_windows: bool },
    Sleeping { shared_across_windows: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingTabSwitch {
    target_tab_slot: usize,
    window: WindowSlot,
    completed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum DesktopTabOp {
    CreateTab {
        url: String,
        foreground: bool,
        blank: bool,
        defer_create: bool,
        container: Option<String>,
        window_index: u8,
    },
    CompleteCreate,
    RequestNavigation {
        url: String,
        user_initiated: bool,
    },
    DeliverNavigationCommit,
    ApplyFeatureState {
        ad_block: bool,
        container_isolation_strict: bool,
        pre_commit_script_frame: bool,
    },
    SetZoom {
        factor: f64,
    },
    SetMuted {
        muted: bool,
    },
    SleepTab {
        seconds: f64,
        shared_across_windows: bool,
        defer_discard: bool,
    },
    WakeTab {
        with_pending_switch: bool,
    },
    AttachToWindow {
        window_index: u8,
        frame: Rect,
    },
    MoveToWindow {
        target_window_index: u8,
    },
    CloseTab {
        immediate: bool,
    },
    BeginDeletePartition {
        container: String,
    },
    ClearPartitionData {
        container: Option<String>,
        kinds: Vec<BrowsingDataKind>,
        origin: Option<String>,
    },
    FinishDeletePartition {
        container: String,
    },
}

fn clamp_zoom(raw: f64) -> f64 {
    if raw.is_finite() {
        raw.clamp(MIN_ZOOM, MAX_ZOOM)
    } else {
        1.0
    }
}

fn clamp_sleep_seconds(raw: f64) -> f64 {
    if raw.is_finite() && raw >= 0.0 {
        raw
    } else {
        0.0
    }
}

fn assert_json_numbers_finite(value: &Value, context: &str) -> Result<(), String> {
    match value {
        Value::Number(num) => {
            let as_f64 = num
                .as_f64()
                .ok_or_else(|| format!("{context}: non-representable JSON number {num}"))?;
            if !as_f64.is_finite() {
                return Err(format!("{context}: non-finite number {as_f64}"));
            }
            Ok(())
        }
        Value::Array(items) => {
            for item in items {
                assert_json_numbers_finite(item, context)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for (k, v) in map {
                assert_json_numbers_finite(v, &format!("{context}.{k}"))?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

impl DesktopTabOp {
    fn op_name(&self) -> &'static str {
        match self {
            Self::CreateTab { .. } => "createTab",
            Self::CompleteCreate => "completeCreate",
            Self::RequestNavigation { .. } => "requestNavigation",
            Self::DeliverNavigationCommit => "deliverNavigationCommit",
            Self::ApplyFeatureState { .. } => "applyFeatureState",
            Self::SetZoom { .. } => "setZoom",
            Self::SetMuted { .. } => "setMuted",
            Self::SleepTab { .. } => "sleepTab",
            Self::WakeTab { .. } => "wakeTab",
            Self::AttachToWindow { .. } => "attachToWindow",
            Self::MoveToWindow { .. } => "moveToWindow",
            Self::CloseTab { .. } => "closeTab",
            Self::BeginDeletePartition { .. } => "beginDeletePartition",
            Self::ClearPartitionData { .. } => "clearPartitionData",
            Self::FinishDeletePartition { .. } => "finishDeletePartition",
        }
    }

    fn verify_wire_roundtrip(&self) -> Result<Value, String> {
        let value = serde_json::to_value(self)
            .map_err(|err| format!("DesktopTabOp serialize value failed: {err}"))?;
        let op_tag = value
            .get("op")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("DesktopTabOp missing string op field: {value}"))?;
        if op_tag.is_empty() || op_tag != self.op_name() {
            return Err(format!(
                "DesktopTabOp op tag mismatch: got {op_tag:?}, expected {:?}",
                self.op_name()
            ));
        }
        assert_json_numbers_finite(&value, op_tag)?;
        if let Self::SetZoom { factor } = self
            && (!(MIN_ZOOM..=MAX_ZOOM).contains(factor) || !factor.is_finite())
        {
            return Err(format!("DesktopTabOp zoom out of clamped range: {factor}"));
        }
        if let Self::SleepTab { seconds, .. } = self
            && (!seconds.is_finite() || *seconds < 0.0)
        {
            return Err(format!("DesktopTabOp sleep seconds invalid: {seconds}"));
        }
        let encoded = serde_json::to_string(self)
            .map_err(|err| format!("DesktopTabOp serialize string failed: {err}"))?;
        let decoded: Self = serde_json::from_str(&encoded)
            .map_err(|err| format!("DesktopTabOp round-trip deserialize failed: {err}"))?;
        if &decoded != self {
            return Err(format!(
                "DesktopTabOp round-trip mismatch: before={self:?}, after={decoded:?}"
            ));
        }
        if let Some(cmd) = self.to_tab_command() {
            cmd.validate()
                .map_err(|err| format!("TabCommand validation failed for {cmd:?}: {err}"))?;
            let cmd_val = serde_json::to_value(&cmd)
                .map_err(|err| format!("TabCommand serialize failed: {err}"))?;
            if cmd_val.get("op").and_then(Value::as_str) != Some(cmd.name()) {
                return Err(format!(
                    "TabCommand op mismatch: value={cmd_val}, name={}",
                    cmd.name()
                ));
            }
            assert_json_numbers_finite(&cmd_val, cmd.name())?;
            let roundtrip_cmd: TabCommand = serde_json::from_value(cmd_val)
                .map_err(|err| format!("TabCommand deserialize failed: {err}"))?;
            if roundtrip_cmd != cmd {
                return Err(format!(
                    "TabCommand round-trip mismatch: before={cmd:?}, after={roundtrip_cmd:?}"
                ));
            }
        }
        Ok(value)
    }

    fn to_tab_command(&self) -> Option<TabCommand> {
        match self {
            Self::RequestNavigation {
                url,
                user_initiated,
            } => Some(TabCommand::LoadUrl {
                url: url.clone(),
                user_initiated: *user_initiated,
            }),
            Self::SetZoom { factor } => Some(TabCommand::SetZoom { factor: *factor }),
            Self::SetMuted { muted } => Some(TabCommand::SetMuted { muted: *muted }),
            Self::CloseTab { immediate } => Some(if *immediate {
                TabCommand::CloseNow
            } else {
                TabCommand::Close
            }),
            Self::ApplyFeatureState {
                ad_block,
                container_isolation_strict,
                pre_commit_script_frame,
            } => Some(TabCommand::CallPage {
                kind: "featureState".into(),
                json: json!({
                    "adBlock": ad_block,
                    "strictContainer": container_isolation_strict,
                    "preCommitScriptFrame": pre_commit_script_frame,
                })
                .to_string(),
            }),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
enum LifecycleOp {
    CreateTab {
        container: Option<ContainerSlot>,
        blank: bool,
        foreground: bool,
        window: WindowSlot,
        defer_create: bool,
    },
    CompleteCreate {
        tab_pick: usize,
    },
    RequestNavigation {
        tab_pick: usize,
        url_kind: UrlKind,
    },
    DeliverNavigationCommit {
        tab_pick: usize,
    },
    ApplyFeatureState {
        tab_pick: usize,
        ad_block: bool,
        container_isolation_strict: bool,
        pre_commit_script_frame: bool,
    },
    SetZoom {
        tab_pick: usize,
        raw_zoom: f64,
    },
    SetMuted {
        tab_pick: usize,
        muted: bool,
    },
    SleepTab {
        tab_pick: usize,
        raw_seconds: f64,
        shared_across_windows: bool,
        defer_discard: bool,
    },
    WakeTab {
        tab_pick: usize,
        with_pending_switch: bool,
    },
    AttachToWindow {
        tab_pick: usize,
        window: WindowSlot,
    },
    MoveToWindow {
        tab_pick: usize,
        target_window: WindowSlot,
    },
    CloseTab {
        tab_pick: usize,
        immediate: bool,
    },
    BeginDeletePartition {
        container: ContainerSlot,
    },
    ClearPartitionData {
        container: Option<ContainerSlot>,
        kinds: Vec<BrowsingDataKind>,
        origin: Option<String>,
    },
    FinishDeletePartition {
        container: ContainerSlot,
    },
}

#[derive(Clone, Debug)]
struct HostTab {
    chrome_id: i32,
    window: u64,
    partition: StoragePartition,
    url: String,
    pending_navigation: Option<String>,
    committed_documents: u64,
    last_committed_origin: Option<String>,
    feature_state: FeatureState,
    feature_state_updates: u64,
    discarded: bool,
    shown: bool,
    closed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RecordedClear {
    op: String,
    profile: String,
    container: String,
    types: Vec<BrowsingDataKind>,
    origin: Option<String>,
}

#[derive(Default)]
struct LifecycleHostState {
    next_chrome_tab: i32,
    calls: Vec<(String, Value, u64)>,
    sink: Option<Sink>,
    tabs_by_key: BTreeMap<String, HostTab>,
    last_created_key: Option<String>,
    create_mode: CreateMode,
    pending_creates: BTreeMap<String, (i32, Done)>,
    obliterating: BTreeSet<(String, String)>,
    known_containers: BTreeSet<(String, String)>,
    pending_deletes: BTreeMap<(String, String), Vec<Done>>,
    clear_policy: ClearPolicy,
    skipped_clears: Vec<(String, String)>,
    executed_clears: Vec<RecordedClear>,
    executed_clears_while_obliterating: Vec<(String, String)>,
}

impl LifecycleHostState {
    fn record_profile_wide_clear_execution(
        &mut self,
        profile: String,
        container: String,
        types: Vec<BrowsingDataKind>,
    ) {
        let key = (profile.clone(), container.clone());
        if self.obliterating.contains(&key) {
            self.executed_clears_while_obliterating.push(key);
        }
        self.executed_clears.push(RecordedClear {
            op: "clearBrowsingData".to_owned(),
            profile,
            container,
            types,
            origin: None,
        });
    }
}

#[derive(Default)]
struct LifecycleHost {
    state: Mutex<LifecycleHostState>,
}

impl LifecycleHost {
    fn set_next_create_mode(&self, mode: CreateMode) {
        self.state.lock().create_mode = mode;
    }

    fn take_last_created_key(&self) -> Option<String> {
        self.state.lock().last_created_key.take()
    }

    fn pending_navigation(&self, key: &str) -> Option<String> {
        self.state
            .lock()
            .tabs_by_key
            .get(key)
            .and_then(|tab| tab.pending_navigation.clone())
    }

    fn complete_pending_create(&self, key: &str) -> bool {
        let pending = self.state.lock().pending_creates.remove(key);
        match pending {
            Some((chrome_id, done)) => {
                done(Ok(json!({ "tab": chrome_id })));
                true
            }
            None => false,
        }
    }

    fn finish_pending_deletes(&self, profile: &str, container: &str) -> usize {
        let callbacks = {
            let mut state = self.state.lock();
            let key = (profile.to_owned(), container.to_owned());
            state.obliterating.remove(&key);
            state.known_containers.remove(&key);
            state.pending_deletes.remove(&key).unwrap_or_default()
        };
        let count = callbacks.len();
        for done in callbacks {
            done(Ok(json!({ "ok": true })));
        }
        count
    }
}

fn handle_host_tab_call(tab: &mut HostTab, method: &str, args: &Value) -> EngineResult<Value> {
    match method {
        "loadUrl" => {
            let url = args
                .get("url")
                .and_then(Value::as_str)
                .ok_or_else(|| EngineError::bad_argument("loadUrl missing url"))?
                .to_owned();
            tab.url = url.clone();
            tab.pending_navigation = Some(url);
            tab.discarded = false;
            Ok(json!({ "ok": true }))
        }
        "setMuted" => {
            let muted = args
                .get("muted")
                .and_then(Value::as_bool)
                .ok_or_else(|| EngineError::bad_argument("setMuted missing muted"))?;
            tab.feature_state.muted = muted;
            Ok(json!({ "ok": true }))
        }
        "sleepIfHidden" => {
            let _seconds = args
                .get("seconds")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .ok_or_else(|| EngineError::bad_argument("sleepIfHidden missing valid seconds"))?;
            let kept = if tab.discarded {
                Vec::new()
            } else if tab.shown {
                vec![1]
            } else {
                Vec::new()
            };
            Ok(json!({ "keptBy": kept }))
        }
        _ => Ok(json!({ "ok": true })),
    }
}

fn handle_host_tab_op(tab: &mut HostTab, op: &str, args: &Value) -> EngineResult<Value> {
    match op {
        "setZoom" => {
            let factor = args
                .get("zoom")
                .or_else(|| args.get("factor"))
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v > 0.0)
                .ok_or_else(|| EngineError::bad_argument("setZoom missing valid factor"))?;
            tab.feature_state.zoom_factor = factor;
            Ok(json!({ "ok": true }))
        }
        "sleepIfUnused" => {
            let _seconds = args
                .get("seconds")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .ok_or_else(|| EngineError::bad_argument("sleepIfUnused missing valid seconds"))?;
            if tab.discarded {
                Ok(json!({ "keptBy": [KEPT_ALREADY_ASLEEP] }))
            } else if tab.shown {
                Ok(json!({ "keptBy": [1] }))
            } else {
                tab.discarded = true;
                tab.pending_navigation = None;
                Ok(json!({ "keptBy": [] }))
            }
        }
        "wakeIfSleeping" => {
            let woke = std::mem::replace(&mut tab.discarded, false);
            Ok(json!(woke))
        }
        "callPage" => {
            if args.get("kind").and_then(Value::as_str) == Some("featureState") {
                let raw_json = args.get("json").and_then(Value::as_str).ok_or_else(|| {
                    EngineError::bad_argument("featureState callPage missing json")
                })?;
                let parsed: Value = serde_json::from_str(raw_json).map_err(|err| {
                    EngineError::bad_argument(format!("invalid featureState json: {err}"))
                })?;
                let ad_block = parsed
                    .get("adBlock")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| EngineError::bad_argument("featureState missing adBlock"))?;
                let strict = parsed
                    .get("strictContainer")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| {
                        EngineError::bad_argument("featureState missing strictContainer")
                    })?;
                let pre_commit_script_frame = parsed
                    .get("preCommitScriptFrame")
                    .and_then(Value::as_bool)
                    .ok_or_else(|| {
                        EngineError::bad_argument("featureState missing preCommitScriptFrame")
                    })?;
                tab.feature_state.ad_block = AdBlockMode::from_bool(ad_block);
                tab.feature_state.container_isolation = ContainerIsolation::from_bool(strict);
                if pre_commit_script_frame && tab.committed_documents == 0 {
                    tab.feature_state.child_frames_created_before_commit += 1;
                }
                tab.feature_state_updates += 1;
            }
            Ok(json!({ "ok": true }))
        }
        _ => Ok(json!({ "ok": true })),
    }
}

struct LifecycleTransport(Arc<LifecycleHost>);

impl DesktopTransport for LifecycleTransport {
    fn backend(&self) -> EngineBackend {
        EngineBackend::Linux
    }

    fn speaks_v2(&self) -> bool {
        true
    }

    fn has_host_calls(&self) -> bool {
        true
    }

    fn host_call(&self, verb: &str, args: &Value, window: u64, done: Done) {
        let mut state = self.state_lock();
        state.calls.push((verb.to_owned(), args.clone(), window));

        match verb {
            "host.info" => {
                drop(state);
                done(Ok(json!({
                    "chromiumVersion": "159.0.0.0-lifecycle",
                    "tabContainers": true
                })));
            }
            "tab.create" => {
                let key = args["key"].as_str().unwrap_or_default().to_owned();
                if args.get("url").is_some() {
                    let container = args
                        .get("container")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    let url = args
                        .get("url")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    let profile = args
                        .get("profile")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    let partition = StoragePartition::from_container(container.as_deref());
                    if let Some(id) = &container {
                        state.known_containers.insert((profile, id.clone()));
                    }
                    state.next_chrome_tab += 1;
                    let chrome_id = state.next_chrome_tab;
                    let pending_navigation = (!url.is_empty()).then(|| url.clone());
                    state.tabs_by_key.insert(
                        key.clone(),
                        HostTab {
                            chrome_id,
                            window,
                            partition,
                            url,
                            pending_navigation,
                            committed_documents: 0,
                            last_committed_origin: None,
                            feature_state: FeatureState::default(),
                            feature_state_updates: 0,
                            discarded: false,
                            shown: false,
                            closed: false,
                        },
                    );
                    state.last_created_key = Some(key.clone());
                    let mode = std::mem::replace(&mut state.create_mode, CreateMode::Inline);
                    match mode {
                        CreateMode::Inline => {
                            drop(state);
                            done(Ok(json!({ "tab": chrome_id })));
                        }
                        CreateMode::Deferred => {
                            state.pending_creates.insert(key, (chrome_id, done));
                            drop(state);
                        }
                    }
                } else {
                    let chrome_id = state
                        .tabs_by_key
                        .get_mut(&key)
                        .filter(|tab| !tab.closed)
                        .map(|tab| {
                            tab.window = window;
                            tab.shown = false;
                            tab.chrome_id
                        });
                    drop(state);
                    match chrome_id {
                        Some(id) => done(Ok(json!({ "tab": id }))),
                        None => done(Err(EngineError::failed("no such live tab to move"))),
                    }
                }
            }
            "tab.show" => {
                let key = args["key"].as_str().unwrap_or_default();
                let visible = args
                    .get("visible")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if let Some(tab) = state.tabs_by_key.get_mut(key)
                    && !tab.closed
                {
                    tab.shown = visible;
                }
                drop(state);
                done(Ok(json!({ "ok": true })));
            }
            "tab.close" => {
                let key = args["key"].as_str().unwrap_or_default();
                if let Some(tab) = state.tabs_by_key.get_mut(key) {
                    tab.closed = true;
                    tab.shown = false;
                }
                drop(state);
                done(Ok(json!({ "ok": true })));
            }
            "tab.call" => {
                let key = args["key"].as_str().unwrap_or_default();
                let method = args["method"].as_str().unwrap_or_default();
                let response = match state.tabs_by_key.get_mut(key) {
                    Some(tab) if !tab.closed => handle_host_tab_call(tab, method, args),
                    _ => Err(EngineError::failed("tab is closed")),
                };
                drop(state);
                done(response);
            }
            "tab.op" => {
                let key = args["key"].as_str().unwrap_or_default();
                let op = args["op"].as_str().unwrap_or_default();
                let response = match state.tabs_by_key.get_mut(key) {
                    Some(tab) if !tab.closed => handle_host_tab_op(tab, op, args),
                    _ => Err(EngineError::failed("tab is closed")),
                };
                drop(state);
                done(response);
            }
            "profile.op" => {
                let op = args["op"].as_str().unwrap_or_default();
                match op {
                    "container_delete" => {
                        let profile = args
                            .get("profile")
                            .and_then(Value::as_str)
                            .map(str::to_owned);
                        let container = args["container"].as_str().unwrap_or_default().to_owned();
                        match profile {
                            Some(profile) => {
                                let key = (profile, container);
                                state.obliterating.insert(key.clone());
                                state.pending_deletes.entry(key).or_default().push(done);
                                drop(state);
                            }
                            None => {
                                drop(state);
                                done(Err(EngineError::bad_argument(
                                    "container_delete missing profile",
                                )));
                            }
                        }
                    }
                    "container_clear" => {
                        let profile = args
                            .get("profile")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .ok_or_else(|| {
                                EngineError::bad_argument("container_clear missing profile")
                            });
                        let container = args["container"].as_str().unwrap_or_default().to_owned();
                        let types = args
                            .get("types")
                            .cloned()
                            .ok_or_else(|| {
                                EngineError::bad_argument("container_clear missing types")
                            })
                            .and_then(|val| {
                                serde_json::from_value::<Vec<BrowsingDataKind>>(val).map_err(
                                    |err| {
                                        EngineError::bad_argument(format!(
                                            "container_clear invalid types: {err}"
                                        ))
                                    },
                                )
                            })
                            .and_then(|kinds| {
                                if named_container_clear_kinds_supported(&kinds) {
                                    Ok(kinds)
                                } else {
                                    Err(EngineError::failed("bad container clear request"))
                                }
                            });
                        let origin = match args.get("origin") {
                            None | Some(Value::Null) => Ok(None),
                            Some(Value::String(s)) => Ok(Some(s.clone())),
                            Some(other) => Err(EngineError::bad_argument(format!(
                                "container_clear invalid origin: {other}"
                            ))),
                        };
                        let response = match (profile, types, origin) {
                            (Ok(profile), Ok(types), Ok(origin)) => {
                                state.executed_clears.push(RecordedClear {
                                    op: "container_clear".to_owned(),
                                    profile,
                                    container,
                                    types,
                                    origin,
                                });
                                Ok(json!({ "ok": true }))
                            }
                            (Err(err), _, _) | (_, Err(err), _) | (_, _, Err(err)) => Err(err),
                        };
                        drop(state);
                        done(response);
                    }
                    "clearBrowsingData" => {
                        let profile = args
                            .get("profile")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .ok_or_else(|| {
                                EngineError::bad_argument("clearBrowsingData missing profile")
                            });
                        let types = args
                            .get("types")
                            .cloned()
                            .ok_or_else(|| {
                                EngineError::bad_argument("clearBrowsingData missing types")
                            })
                            .and_then(|val| {
                                serde_json::from_value::<Vec<BrowsingDataKind>>(val).map_err(
                                    |err| {
                                        EngineError::bad_argument(format!(
                                            "clearBrowsingData invalid types: {err}"
                                        ))
                                    },
                                )
                            });
                        let response = match (profile, types) {
                            (Ok(profile), Ok(types)) => {
                                if types.iter().copied().any(kind_touches_container_partition) {
                                    let targets: Vec<String> = state
                                        .known_containers
                                        .iter()
                                        .filter(|(known_profile, _)| known_profile == &profile)
                                        .map(|(_, container)| container.clone())
                                        .collect();
                                    let policy = state.clear_policy;
                                    for container in targets {
                                        let key = (profile.clone(), container.clone());
                                        if state.obliterating.contains(&key)
                                            && policy == ClearPolicy::SkipObliterating
                                        {
                                            state.skipped_clears.push(key);
                                        } else {
                                            state.record_profile_wide_clear_execution(
                                                profile.clone(),
                                                container,
                                                types.clone(),
                                            );
                                        }
                                    }
                                }
                                Ok(json!({ "ok": true }))
                            }
                            (Err(err), _) | (_, Err(err)) => Err(err),
                        };
                        drop(state);
                        done(response);
                    }
                    _ => {
                        drop(state);
                        done(Ok(json!({ "ok": true })));
                    }
                }
            }
            _ => {
                drop(state);
                done(Ok(json!({ "ok": true })));
            }
        }
    }

    fn install_sink(&self, sink: Sink) -> EngineResult<()> {
        self.state_lock().sink = Some(sink);
        Ok(())
    }

    fn remove_sink(&self) {
        let sink = self.state_lock().sink.take();
        drop(sink);
    }

    fn abandon_host_calls(&self) {
        let (pending_creates, pending_deletes) = {
            let mut state = self.state_lock();
            (
                std::mem::take(&mut state.pending_creates),
                std::mem::take(&mut state.pending_deletes),
            )
        };
        for (_, (_, done)) in pending_creates {
            done(Err(EngineError::Cancelled));
        }
        for (_, callbacks) in pending_deletes {
            for done in callbacks {
                done(Err(EngineError::Cancelled));
            }
        }
    }

    fn cancel_service_calls(&self) {}
}

impl LifecycleTransport {
    fn state_lock(&self) -> parking_lot::MutexGuard<'_, LifecycleHostState> {
        self.0.state.lock()
    }
}

#[derive(Clone, Debug)]
struct ModelTab {
    desktop_id: EngineTabId,
    mock_id: EngineTabId,
    key: String,
    container: Option<String>,
    expected_partition: StoragePartition,
    window: WindowSlot,
    liveness: TabLiveness,
    commit_phase: CommitPhase,
    committed_origin: Option<String>,
    committed_count: i32,
    feature_state: FeatureState,
    expected_feature_state_updates: u64,
    pre_commit_feature_snapshot: Option<FeatureState>,
    sleep_state: SleepState,
}

struct LifecycleHarness {
    desktop: DesktopEngine<LifecycleTransport>,
    host: Arc<LifecycleHost>,
    desktop_events: EventSubscription,
    desktop_profile: EngineProfileId,
    desktop_profile_wire: String,
    desktop_windows: [EngineWindowId; 3],
    mock: MockBrowserEngine,
    mock_events: EventSubscription,
    mock_profile: EngineProfileId,
    mock_windows: [EngineWindowId; 3],
    tabs: Vec<ModelTab>,
    partitions: BTreeMap<String, PartitionLifecycle>,
    pending_delete_replies: BTreeMap<String, Vec<Reply<()>>>,
    pending_switches: Vec<PendingTabSwitch>,
    last_desktop_events: Vec<EngineEvent>,
    last_mock_events: Vec<EngineEvent>,
    op_history: Vec<DesktopTabOp>,
}

impl LifecycleHarness {
    fn new() -> Self {
        Self::with_profile(None)
    }

    fn with_profile(profile_folder: Option<&str>) -> Self {
        let host = Arc::new(LifecycleHost::default());
        let desktop = DesktopEngine::new(LifecycleTransport(host.clone()))
            .expect("desktop engine initializes");
        let desktop_events = desktop.subscribe();
        desktop.run_with_args(&[]).expect("desktop engine starts");
        let (desktop_profile, desktop_profile_wire) = match profile_folder {
            Some(folder) => (
                block_on(desktop.load_profile(folder)).expect("desktop named profile"),
                wire_profile_name(folder).to_owned(),
            ),
            None => (
                desktop.default_profile().expect("desktop default profile"),
                String::new(),
            ),
        };
        let desktop_windows = [
            desktop
                .attach_app_window(WindowSlot::Primary.native_handle(), Some(DEFAULT_FRAME))
                .expect("primary window"),
            desktop
                .attach_app_window(
                    WindowSlot::Secondary.native_handle(),
                    Some(WindowSlot::Secondary.frame()),
                )
                .expect("secondary window"),
            desktop
                .attach_app_window(
                    WindowSlot::Tertiary.native_handle(),
                    Some(WindowSlot::Tertiary.frame()),
                )
                .expect("tertiary window"),
        ];

        let mock = MockBrowserEngine::started();
        let mock_events = mock.subscribe();
        let mock_profile = match profile_folder {
            Some(folder) => block_on(mock.load_profile(folder)).expect("mock named profile"),
            None => mock.default_profile().expect("mock default profile"),
        };
        let mock_windows = [
            mock.create_window(WindowSlot::Primary.frame())
                .expect("mock primary window"),
            mock.create_window(WindowSlot::Secondary.frame())
                .expect("mock secondary window"),
            mock.create_window(WindowSlot::Tertiary.frame())
                .expect("mock tertiary window"),
        ];

        let mut partitions = BTreeMap::new();
        for slot in ContainerSlot::ALL {
            partitions.insert(slot.as_id().to_owned(), PartitionLifecycle::Active);
        }

        let _ = desktop_events.drain();
        let _ = mock_events.drain();

        Self {
            desktop,
            host,
            desktop_events,
            desktop_profile,
            desktop_profile_wire,
            desktop_windows,
            mock,
            mock_events,
            mock_profile,
            mock_windows,
            tabs: Vec::new(),
            partitions,
            pending_delete_replies: BTreeMap::new(),
            pending_switches: Vec::new(),
            last_desktop_events: Vec::new(),
            last_mock_events: Vec::new(),
            op_history: Vec::new(),
        }
    }

    fn take_desktop_events(&mut self) -> Vec<EngineEvent> {
        let drained = self.desktop_events.drain();
        self.last_desktop_events.extend(drained.iter().cloned());
        drained
    }

    fn take_mock_events(&mut self) -> Vec<EngineEvent> {
        let drained = self.mock_events.drain();
        self.last_mock_events.extend(drained.iter().cloned());
        drained
    }

    fn hide_other_tabs_in_window(
        &mut self,
        window: WindowSlot,
        except_slot: Option<usize>,
    ) -> Result<(), String> {
        for (idx, tab) in self.tabs.iter_mut().enumerate() {
            if Some(idx) == except_slot || tab.window != window {
                continue;
            }
            match tab.liveness {
                TabLiveness::Live { shown: true } => {
                    self.desktop
                        .tab_command(tab.desktop_id, TabCommand::NoteShown { shown: false })
                        .map_err(|err| format!("desktop hide previous tab failed: {err}"))?;
                    self.mock
                        .tab_command(tab.mock_id, TabCommand::NoteShown { shown: false })
                        .map_err(|err| format!("mock hide previous tab failed: {err}"))?;
                    tab.liveness = TabLiveness::Live { shown: false };
                }
                TabLiveness::Opening {
                    want_show: true,
                    outcome: OpeningOutcome::Pending,
                } => {
                    self.desktop
                        .tab_command(tab.desktop_id, TabCommand::NoteShown { shown: false })
                        .map_err(|err| format!("desktop hide opening tab failed: {err}"))?;
                    tab.liveness = TabLiveness::Opening {
                        want_show: false,
                        outcome: OpeningOutcome::Pending,
                    };
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn record_op(&mut self, op: DesktopTabOp) -> Result<(), String> {
        op.verify_wire_roundtrip()?;
        self.op_history.push(op);
        Ok(())
    }

    fn assert_window_ownership(
        &self,
        slot: usize,
        expected_window: WindowSlot,
    ) -> Result<(), String> {
        let tab = &self.tabs[slot];
        let host_window = self
            .host
            .state
            .lock()
            .tabs_by_key
            .get(&tab.key)
            .map(|entry| entry.window)
            .ok_or_else(|| format!("tab slot {slot} missing from host map"))?;
        let expected_native = expected_window.native_u64();
        if host_window != expected_native {
            return Err(format!(
                "host window mismatch for tab slot {slot}: expected={expected_native:#x}, host={host_window:#x}"
            ));
        }
        for win_idx in 0..self.desktop_windows.len() {
            let desktop_tabs = self
                .desktop
                .tabs_for_profile(self.desktop_windows[win_idx], self.desktop_profile)
                .map_err(|err| format!("desktop tabs_for_profile failed: {err}"))?;
            let expected_here = win_idx == expected_window.index();
            if desktop_tabs.contains(&tab.desktop_id) != expected_here {
                return Err(format!(
                    "desktop window {win_idx} ownership mismatch for tab slot {slot}: expected_here={expected_here}, tabs={desktop_tabs:?}"
                ));
            }
        }
        for win_idx in 0..self.mock_windows.len() {
            let mock_tabs = self.mock.window_tabs(self.mock_windows[win_idx]);
            let expected_here = win_idx == expected_window.index();
            if mock_tabs.contains(&tab.mock_id) != expected_here {
                return Err(format!(
                    "mock window {win_idx} ownership mismatch for tab slot {slot}: expected_here={expected_here}, tabs={mock_tabs:?}"
                ));
            }
        }
        Ok(())
    }

    fn deliver_pending_navigation_for(&mut self, slot: usize) -> Result<(), String> {
        let (desktop_id, key, liveness, committed_count, prev_origin) = {
            let tab = &self.tabs[slot];
            (
                tab.desktop_id,
                tab.key.clone(),
                tab.liveness,
                tab.committed_count,
                tab.committed_origin.clone(),
            )
        };
        let Some(url) = self
            .host
            .state
            .lock()
            .tabs_by_key
            .get_mut(&key)
            .and_then(|host_tab| host_tab.pending_navigation.take())
        else {
            return Ok(());
        };
        let expected_origin = url_origin(&url);
        let expected_commit = expected_origin.is_some() && expected_origin != prev_origin;
        if liveness.is_live()
            && expected_commit
            && !self.tabs[slot].commit_phase.has_committed()
            && self.tabs[slot].pre_commit_feature_snapshot.is_none()
        {
            self.tabs[slot].pre_commit_feature_snapshot =
                Some(self.tabs[slot].feature_state.clone());
        }
        let nav = json!({
            "key": key,
            "name": "navigation",
            "data": {
                "url": url,
                "committedUrl": url,
                "title": url,
                "isLoading": false,
                "canGoBack": committed_count > 0,
                "canGoForward": false,
                "httpStatus": 200
            }
        });
        let _ = self.take_desktop_events();
        self.desktop.deliver("tab", &nav.to_string());
        let events = self.take_desktop_events();

        if liveness.is_closed() {
            if events.iter().any(|ev| ev.tab() == Some(desktop_id)) {
                return Err(format!(
                    "closed tab slot {slot} emitted tab events on late navigation {url:?}: {events:?}"
                ));
            }
            if self.desktop.tab_info(desktop_id) != Err(EngineError::UnknownTab(desktop_id)) {
                return Err(format!(
                    "closed tab slot {slot} revived after late navigation {url:?}"
                ));
            }
            return Ok(());
        }

        {
            let mut host_state = self.host.state.lock();
            if let Some(host_tab) = host_state.tabs_by_key.get_mut(&key) {
                if expected_commit {
                    host_tab.committed_documents += 1;
                }
                host_tab.last_committed_origin = expected_origin.clone();
            }
        }

        let saw_commit = events
            .iter()
            .any(|ev| matches!(ev, EngineEvent::DocumentCommitted { tab } if *tab == desktop_id));
        if saw_commit != expected_commit {
            return Err(format!(
                "DocumentCommitted mismatch for tab slot {slot} url={url:?}: expected={expected_commit}, actual={saw_commit}, events={events:?}"
            ));
        }

        let expected_next_count = committed_count + i32::from(expected_commit);
        let desktop_info = self
            .desktop
            .tab_info(desktop_id)
            .map_err(|err| format!("desktop tab_info after navigation failed: {err}"))?;
        if desktop_info.committed_url != url {
            return Err(format!(
                "desktop committed_url mismatch for tab slot {slot}: expected={url:?}, actual={:?}",
                desktop_info.committed_url
            ));
        }
        if desktop_info.committed_origin != expected_origin {
            return Err(format!(
                "desktop committed_origin mismatch for tab slot {slot}: expected={expected_origin:?}, actual={:?}",
                desktop_info.committed_origin
            ));
        }
        if desktop_info.committed_document_count != expected_next_count {
            return Err(format!(
                "desktop committed_document_count mismatch for tab slot {slot}: expected={expected_next_count}, actual={}",
                desktop_info.committed_document_count
            ));
        }

        let tab = &mut self.tabs[slot];
        tab.committed_origin = expected_origin;
        tab.committed_count = expected_next_count;
        if expected_commit && !tab.commit_phase.has_committed() {
            tab.commit_phase = CommitPhase::Committed {
                feature_mutated_after_commit: false,
            };
        }
        Ok(())
    }

    fn complete_create_at(&mut self, slot: usize) -> Result<(), String> {
        let (desktop_id, mock_id, key, window, liveness) = {
            let tab = &self.tabs[slot];
            (
                tab.desktop_id,
                tab.mock_id,
                tab.key.clone(),
                tab.window,
                tab.liveness,
            )
        };
        let TabLiveness::Opening { want_show, outcome } = liveness else {
            return Ok(());
        };
        let _ = self.take_desktop_events();
        let _ = self.take_mock_events();
        if !self.host.complete_pending_create(&key) {
            return Err(format!(
                "missing pending create callback on host for opening tab slot {slot}"
            ));
        }
        let desktop_events = self.take_desktop_events();
        let desktop_win = self.desktop_windows[window.index()];

        match outcome {
            OpeningOutcome::CloseRequested => {
                let tab_events: Vec<EngineEvent> = desktop_events
                    .iter()
                    .filter(|ev| ev.tab() == Some(desktop_id))
                    .cloned()
                    .collect();
                let expected_events = vec![EngineEvent::TabWillClose { tab: desktop_id }];
                if tab_events != expected_events {
                    return Err(format!(
                        "late create reply for closed-while-opening tab slot {slot} emitted unexpected events: expected={expected_events:?}, actual={tab_events:?}"
                    ));
                }
                if self.desktop.tab_info(desktop_id) != Err(EngineError::UnknownTab(desktop_id)) {
                    return Err(format!(
                        "late create reply left closed-while-opening tab slot {slot} live in desktop"
                    ));
                }
                for win in self.desktop_windows {
                    let tabs = self
                        .desktop
                        .tabs_for_profile(win, self.desktop_profile)
                        .map_err(|err| format!("desktop tabs_for_profile failed: {err}"))?;
                    if tabs.contains(&desktop_id) {
                        return Err(format!(
                            "late create reply left closed-while-opening tab slot {slot} in desktop window {win}"
                        ));
                    }
                }
                let host_closed = self
                    .host
                    .state
                    .lock()
                    .tabs_by_key
                    .get(&key)
                    .is_some_and(|tab| tab.closed);
                if !host_closed {
                    return Err(format!(
                        "late create reply did not close host tab for closed-while-opening slot {slot}"
                    ));
                }
                self.mock.finish_tab_open(mock_id);
                let _ = self.take_mock_events();
                let tab = &mut self.tabs[slot];
                tab.liveness = TabLiveness::Closed;
                tab.sleep_state = SleepState::Awake;
            }
            OpeningOutcome::Pending => {
                let saw_inserted = desktop_events.iter().any(|ev| {
                    matches!(
                        ev,
                        EngineEvent::TabInserted { window: w, tab, .. }
                            if *w == desktop_win && *tab == desktop_id
                    )
                });
                if !saw_inserted {
                    return Err(format!(
                        "deferred create completion for tab slot {slot} did not emit TabInserted: {desktop_events:?}"
                    ));
                }
                self.mock.finish_tab_open(mock_id);
                let _ = self.take_mock_events();
                if want_show {
                    let saw_activated = desktop_events.iter().any(|ev| {
                        matches!(
                            ev,
                            EngineEvent::TabActivated { window: w, tab }
                                if *w == desktop_win && *tab == desktop_id
                        )
                    });
                    if !saw_activated {
                        return Err(format!(
                            "deferred foreground create for tab slot {slot} did not emit TabActivated: {desktop_events:?}"
                        ));
                    }
                    let mock_win = self.mock_windows[window.index()];
                    self.mock
                        .window_command(mock_win, WindowCommand::ActivateTab { tab: mock_id })
                        .map_err(|err| format!("mock activate on deferred create failed: {err}"))?;
                    self.mock
                        .tab_command(mock_id, TabCommand::NoteShown { shown: true })
                        .map_err(|err| format!("mock show on deferred create failed: {err}"))?;
                    let _ = self.take_mock_events();
                    self.tabs[slot].liveness = TabLiveness::Live { shown: true };
                } else {
                    self.tabs[slot].liveness = TabLiveness::Live { shown: false };
                }
                self.assert_window_ownership(slot, window)?;
            }
        }
        Ok(())
    }

    fn close_tab_at(&mut self, slot: usize, immediate: bool) -> Result<(), String> {
        let (desktop_id, mock_id, key, liveness) = {
            let tab = &self.tabs[slot];
            (tab.desktop_id, tab.mock_id, tab.key.clone(), tab.liveness)
        };
        let cmd = if immediate {
            TabCommand::CloseNow
        } else {
            TabCommand::Close
        };
        let desktop_res = self.desktop.tab_command(desktop_id, cmd.clone());
        let mock_res = self.mock.tab_command(mock_id, cmd);
        match liveness {
            TabLiveness::Closed => {
                if !matches!(desktop_res, Err(EngineError::UnknownTab(id)) if id == desktop_id) {
                    return Err(format!(
                        "closing already-closed desktop tab returned {desktop_res:?}"
                    ));
                }
                if !matches!(mock_res, Err(EngineError::UnknownTab(id)) if id == mock_id) {
                    return Err(format!(
                        "closing already-closed mock tab returned {mock_res:?}"
                    ));
                }
                Ok(())
            }
            TabLiveness::Opening {
                outcome: OpeningOutcome::Pending,
                ..
            } => {
                desktop_res.map_err(|err| format!("desktop close-while-opening failed: {err}"))?;
                mock_res.map_err(|err| format!("mock close-while-opening failed: {err}"))?;
                let host_closed = self
                    .host
                    .state
                    .lock()
                    .tabs_by_key
                    .get(&key)
                    .is_some_and(|tab| tab.closed);
                if host_closed {
                    return Err(format!(
                        "host tab closed prematurely before deferred create reply on slot {slot}"
                    ));
                }
                let tab = &mut self.tabs[slot];
                tab.liveness = TabLiveness::Opening {
                    want_show: false,
                    outcome: OpeningOutcome::CloseRequested,
                };
                tab.sleep_state = SleepState::Awake;
                Ok(())
            }
            TabLiveness::Opening {
                outcome: OpeningOutcome::CloseRequested,
                ..
            } => {
                desktop_res
                    .map_err(|err| format!("repeated desktop close-while-opening failed: {err}"))?;
                if !matches!(mock_res, Err(EngineError::UnknownTab(id)) if id == mock_id) {
                    return Err(format!(
                        "repeated mock close-while-opening returned {mock_res:?}"
                    ));
                }
                Ok(())
            }
            TabLiveness::Live { .. } => {
                desktop_res.map_err(|err| format!("desktop close failed: {err}"))?;
                mock_res.map_err(|err| format!("mock close failed: {err}"))?;
                let tab = &mut self.tabs[slot];
                tab.liveness = TabLiveness::Closed;
                tab.sleep_state = SleepState::Awake;
                Ok(())
            }
        }
    }

    fn apply(&mut self, op: LifecycleOp) -> Result<(), String> {
        self.last_desktop_events.clear();
        self.last_mock_events.clear();

        match op {
            LifecycleOp::CreateTab {
                container,
                blank,
                foreground,
                window,
                defer_create,
            } => {
                let container_id = container.map(|slot| slot.as_id().to_owned());
                let url = if blank {
                    String::new()
                } else {
                    UrlKind::HttpsAlpha.as_url().to_owned()
                };
                self.record_op(DesktopTabOp::CreateTab {
                    url: url.clone(),
                    foreground,
                    blank,
                    defer_create,
                    container: container_id.clone(),
                    window_index: window.index() as u8,
                })?;

                if let Some(id) = &container_id {
                    if !valid_container_id(id) {
                        return Err(format!("invalid container id {id:?}"));
                    }
                    if self.partitions.get(id) == Some(&PartitionLifecycle::Deleting) {
                        return self.check_invariants();
                    }
                    self.partitions
                        .insert(id.clone(), PartitionLifecycle::Active);
                }

                let desktop_win = self.desktop_windows[window.index()];
                let mock_win = self.mock_windows[window.index()];

                self.host.set_next_create_mode(if defer_create {
                    CreateMode::Deferred
                } else {
                    CreateMode::Inline
                });
                let desktop_id = self
                    .desktop
                    .open_tab(
                        desktop_win,
                        OpenTab {
                            url: url.clone(),
                            profile: self.desktop_profile,
                            foreground,
                            container: container_id.clone(),
                        },
                    )
                    .map_err(|err| format!("desktop open_tab failed: {err}"))?;
                let key = self
                    .host
                    .take_last_created_key()
                    .ok_or_else(|| "host did not record tab.create key".to_owned())?;

                self.mock.defer_tab_opens(defer_create);
                let mock_id = self
                    .mock
                    .open_tab(
                        mock_win,
                        OpenTab {
                            url,
                            profile: self.mock_profile,
                            foreground: foreground && !defer_create,
                            container: container_id.clone(),
                        },
                    )
                    .map_err(|err| format!("mock open_tab failed: {err}"))?;
                self.mock.defer_tab_opens(false);

                let desktop_events = self.take_desktop_events();
                let _ = self.take_mock_events();

                let new_slot = self.tabs.len();
                let initial_liveness = if defer_create {
                    TabLiveness::Opening {
                        want_show: foreground,
                        outcome: OpeningOutcome::Pending,
                    }
                } else {
                    TabLiveness::Live { shown: false }
                };
                self.tabs.push(ModelTab {
                    desktop_id,
                    mock_id,
                    key,
                    expected_partition: StoragePartition::from_container(container_id.as_deref()),
                    container: container_id,
                    window,
                    liveness: initial_liveness,
                    commit_phase: CommitPhase::NeverCommitted,
                    committed_origin: None,
                    committed_count: 0,
                    feature_state: FeatureState::default(),
                    expected_feature_state_updates: 0,
                    pre_commit_feature_snapshot: None,
                    sleep_state: SleepState::Awake,
                });

                if defer_create {
                    let saw_inserted = desktop_events.iter().any(|ev| {
                        matches!(ev, EngineEvent::TabInserted { tab, .. } if *tab == desktop_id)
                    });
                    if saw_inserted {
                        return Err(format!(
                            "deferred create emitted TabInserted before host reply: {desktop_events:?}"
                        ));
                    }
                    let desktop_tabs = self
                        .desktop
                        .tabs_for_profile(desktop_win, self.desktop_profile)
                        .map_err(|err| format!("desktop tabs_for_profile failed: {err}"))?;
                    if desktop_tabs.contains(&desktop_id) {
                        return Err(format!(
                            "deferred create placed tab {desktop_id} in desktop window before reply"
                        ));
                    }
                    if foreground {
                        self.hide_other_tabs_in_window(window, Some(new_slot))?;
                        self.desktop
                            .show_tab(desktop_id, Some(window.frame()))
                            .map_err(|err| {
                                format!("desktop show_tab while opening failed: {err}")
                            })?;
                    }
                } else {
                    let saw_inserted = desktop_events.iter().any(|ev| {
                        matches!(
                            ev,
                            EngineEvent::TabInserted { window: w, tab, .. }
                                if *w == desktop_win && *tab == desktop_id
                        )
                    });
                    if !saw_inserted {
                        return Err(format!(
                            "inline create did not emit TabInserted: {desktop_events:?}"
                        ));
                    }
                    if !blank {
                        self.deliver_pending_navigation_for(new_slot)?;
                    }
                    if foreground {
                        self.hide_other_tabs_in_window(window, Some(new_slot))?;
                        self.desktop
                            .show_tab(desktop_id, Some(window.frame()))
                            .map_err(|err| format!("desktop show_tab failed: {err}"))?;
                        self.mock
                            .window_command(mock_win, WindowCommand::ActivateTab { tab: mock_id })
                            .map_err(|err| format!("mock activate on create failed: {err}"))?;
                        self.mock
                            .tab_command(mock_id, TabCommand::NoteShown { shown: true })
                            .map_err(|err| format!("mock NoteShown failed: {err}"))?;
                        self.tabs[new_slot].liveness = TabLiveness::Live { shown: true };
                    }
                    self.assert_window_ownership(new_slot, window)?;
                }
            }
            LifecycleOp::CompleteCreate { tab_pick } => {
                self.record_op(DesktopTabOp::CompleteCreate)?;
                let opening_slots: Vec<usize> = self
                    .tabs
                    .iter()
                    .enumerate()
                    .filter(|(_, tab)| tab.liveness.is_opening())
                    .map(|(idx, _)| idx)
                    .collect();
                if opening_slots.is_empty() {
                    return self.check_invariants();
                }
                let slot = opening_slots[tab_pick % opening_slots.len()];
                self.complete_create_at(slot)?;
            }
            LifecycleOp::RequestNavigation { tab_pick, url_kind } => {
                let url = url_kind.as_url().to_owned();
                self.record_op(DesktopTabOp::RequestNavigation {
                    url: url.clone(),
                    user_initiated: true,
                })?;
                if self.tabs.is_empty() {
                    return self.check_invariants();
                }
                let slot = tab_pick % self.tabs.len();
                let (desktop_id, mock_id, key, liveness, was_sleeping) = {
                    let tab = &self.tabs[slot];
                    (
                        tab.desktop_id,
                        tab.mock_id,
                        tab.key.clone(),
                        tab.liveness,
                        matches!(tab.sleep_state, SleepState::Sleeping { .. }),
                    )
                };
                let cmd = TabCommand::LoadUrl {
                    url: url.clone(),
                    user_initiated: true,
                };
                let calls_before = self.host.state.lock().calls.len();
                let desktop_res = self.desktop.tab_command(desktop_id, cmd.clone());
                let mock_res = self.mock.tab_command(mock_id, cmd);
                if liveness.is_closed() {
                    if !matches!(desktop_res, Err(EngineError::UnknownTab(id)) if id == desktop_id)
                    {
                        return Err(format!(
                            "loadUrl on closed desktop tab returned {desktop_res:?}"
                        ));
                    }
                    if !matches!(mock_res, Err(EngineError::UnknownTab(id)) if id == mock_id) {
                        return Err(format!("loadUrl on closed mock tab returned {mock_res:?}"));
                    }
                    return self.check_invariants();
                }
                if liveness.is_opening() {
                    if !matches!(desktop_res, Err(EngineError::Failed(_))) {
                        return Err(format!(
                            "loadUrl on opening desktop tab returned {desktop_res:?}"
                        ));
                    }
                    if liveness.is_close_requested() {
                        if !matches!(mock_res, Err(EngineError::UnknownTab(id)) if id == mock_id) {
                            return Err(format!(
                                "loadUrl on closing-while-opening mock tab returned {mock_res:?}"
                            ));
                        }
                    } else if !matches!(mock_res, Err(EngineError::Failed(_))) {
                        return Err(format!("loadUrl on opening mock tab returned {mock_res:?}"));
                    }
                    return self.check_invariants();
                }
                desktop_res.map_err(|err| format!("desktop loadUrl failed: {err}"))?;
                mock_res.map_err(|err| format!("mock loadUrl failed: {err}"))?;
                let mock_committed = self
                    .mock
                    .tab_info(mock_id)
                    .map_err(|err| format!("mock tab_info after loadUrl failed: {err}"))?
                    .committed_url;
                if mock_committed != url {
                    return Err(format!(
                        "mock committed_url mismatch after loadUrl: expected={url:?}, actual={mock_committed:?}"
                    ));
                }

                let (received_url, host_discarded) = {
                    let state = self.host.state.lock();
                    let recorded_call =
                        state.calls[calls_before..].iter().any(|(verb, args, _)| {
                            verb == "tab.call"
                                && args.get("key").and_then(Value::as_str) == Some(key.as_str())
                                && args.get("method").and_then(Value::as_str) == Some("loadUrl")
                                && args.get("url").and_then(Value::as_str) == Some(url.as_str())
                                && args.get("userInitiated").and_then(Value::as_bool) == Some(true)
                        });
                    if !recorded_call {
                        return Err(format!(
                            "desktop loadUrl did not deliver matching host call for key={key} url={url:?}"
                        ));
                    }
                    let host_tab = state
                        .tabs_by_key
                        .get(&key)
                        .ok_or_else(|| format!("host tab missing after loadUrl for {key}"))?;
                    (host_tab.pending_navigation.clone(), host_tab.discarded)
                };
                if received_url.as_deref() != Some(url.as_str()) {
                    return Err(format!(
                        "host pending_navigation mismatch after loadUrl: expected={url:?}, host={received_url:?}"
                    ));
                }
                if was_sleeping {
                    if host_discarded {
                        return Err(format!(
                            "host tab {key} remained discarded after loadUrl wake"
                        ));
                    }
                    let ready = json!({ "key": key, "name": "ready", "data": {} });
                    self.desktop.deliver("tab", &ready.to_string());
                    let desktop_events = self.take_desktop_events();
                    let mock_events = self.take_mock_events();
                    let desktop_woke_event = desktop_events.iter().any(|ev| {
                        matches!(
                            ev,
                            EngineEvent::DiscardedChanged {
                                tab,
                                discarded: false,
                                ..
                            } if *tab == desktop_id
                        )
                    });
                    let mock_woke_event = mock_events.iter().any(|ev| {
                        matches!(
                            ev,
                            EngineEvent::DiscardedChanged {
                                tab,
                                discarded: false,
                                ..
                            } if *tab == mock_id
                        )
                    });
                    if !desktop_woke_event || !mock_woke_event {
                        return Err(format!(
                            "loadUrl on sleeping tab missing DiscardedChanged(false): desktop={desktop_events:?}, mock={mock_events:?}"
                        ));
                    }
                    self.tabs[slot].sleep_state = SleepState::Awake;
                }
            }
            LifecycleOp::DeliverNavigationCommit { tab_pick } => {
                self.record_op(DesktopTabOp::DeliverNavigationCommit)?;
                let pending_slots: Vec<usize> = {
                    let state = self.host.state.lock();
                    self.tabs
                        .iter()
                        .enumerate()
                        .filter(|(_, tab)| {
                            !tab.liveness.is_opening()
                                && state
                                    .tabs_by_key
                                    .get(&tab.key)
                                    .is_some_and(|host_tab| host_tab.pending_navigation.is_some())
                        })
                        .map(|(idx, _)| idx)
                        .collect()
                };
                if pending_slots.is_empty() {
                    return self.check_invariants();
                }
                let slot = pending_slots[tab_pick % pending_slots.len()];
                self.deliver_pending_navigation_for(slot)?;
            }
            LifecycleOp::ApplyFeatureState {
                tab_pick,
                ad_block,
                container_isolation_strict,
                pre_commit_script_frame,
            } => {
                let op = DesktopTabOp::ApplyFeatureState {
                    ad_block,
                    container_isolation_strict,
                    pre_commit_script_frame,
                };
                let tab_cmd = op
                    .to_tab_command()
                    .expect("ApplyFeatureState maps to TabCommand");
                self.record_op(op)?;
                if self.tabs.is_empty() {
                    return self.check_invariants();
                }
                let slot = tab_pick % self.tabs.len();
                let (desktop_id, mock_id, key, liveness) = {
                    let tab = &self.tabs[slot];
                    (tab.desktop_id, tab.mock_id, tab.key.clone(), tab.liveness)
                };
                let calls_before = self.host.state.lock().calls.len();
                let desktop_res = self.desktop.tab_command(desktop_id, tab_cmd.clone());
                let mock_res = self.mock.tab_command(mock_id, tab_cmd);
                if liveness.is_closed() {
                    if !matches!(desktop_res, Err(EngineError::UnknownTab(id)) if id == desktop_id)
                    {
                        return Err(format!(
                            "feature state on closed desktop tab returned {desktop_res:?}"
                        ));
                    }
                    if !matches!(mock_res, Err(EngineError::UnknownTab(id)) if id == mock_id) {
                        return Err(format!(
                            "feature state on closed mock tab returned {mock_res:?}"
                        ));
                    }
                    return self.check_invariants();
                }
                if liveness.is_opening() {
                    if !matches!(desktop_res, Err(EngineError::Failed(_))) {
                        return Err(format!(
                            "feature state on opening desktop tab returned {desktop_res:?}"
                        ));
                    }
                    if liveness.is_close_requested() {
                        if !matches!(mock_res, Err(EngineError::UnknownTab(id)) if id == mock_id) {
                            return Err(format!(
                                "feature state on closing-while-opening mock tab returned {mock_res:?}"
                            ));
                        }
                    } else if !matches!(mock_res, Err(EngineError::Failed(_))) {
                        return Err(format!(
                            "feature state on opening mock tab returned {mock_res:?}"
                        ));
                    }
                    return self.check_invariants();
                }
                desktop_res.map_err(|err| format!("desktop apply feature state failed: {err}"))?;
                mock_res.map_err(|err| format!("mock apply feature state failed: {err}"))?;

                let tab = &mut self.tabs[slot];
                tab.feature_state.ad_block = AdBlockMode::from_bool(ad_block);
                tab.feature_state.container_isolation =
                    ContainerIsolation::from_bool(container_isolation_strict);
                if pre_commit_script_frame && !tab.commit_phase.has_committed() {
                    tab.feature_state.child_frames_created_before_commit += 1;
                }
                tab.expected_feature_state_updates += 1;

                {
                    let state = self.host.state.lock();
                    let delivered = state.calls[calls_before..].iter().any(|(verb, args, _)| {
                        verb == "tab.op"
                            && args.get("op").and_then(Value::as_str) == Some("callPage")
                            && args.get("key").and_then(Value::as_str) == Some(key.as_str())
                            && args.get("kind").and_then(Value::as_str) == Some("featureState")
                    });
                    if !delivered {
                        return Err(format!(
                            "apply feature state did not deliver callPage(featureState) to host for {key}"
                        ));
                    }
                    let host_tab = state
                        .tabs_by_key
                        .get(&key)
                        .ok_or_else(|| format!("host tab missing for {key}"))?;
                    if host_tab.feature_state.ad_block != tab.feature_state.ad_block
                        || host_tab.feature_state.container_isolation
                            != tab.feature_state.container_isolation
                        || host_tab.feature_state.child_frames_created_before_commit
                            != tab.feature_state.child_frames_created_before_commit
                        || host_tab.feature_state_updates != tab.expected_feature_state_updates
                    {
                        return Err(format!(
                            "host feature state did not match after ApplyFeatureState: host={:?} (updates={}), expected={:?} (updates={})",
                            host_tab.feature_state,
                            host_tab.feature_state_updates,
                            tab.feature_state,
                            tab.expected_feature_state_updates
                        ));
                    }
                }

                if !tab.commit_phase.has_committed() {
                    tab.pre_commit_feature_snapshot = Some(tab.feature_state.clone());
                } else {
                    tab.commit_phase = CommitPhase::Committed {
                        feature_mutated_after_commit: true,
                    };
                }
            }
            LifecycleOp::SetZoom { tab_pick, raw_zoom } => {
                let factor = clamp_zoom(raw_zoom);
                self.record_op(DesktopTabOp::SetZoom { factor })?;
                if self.tabs.is_empty() {
                    return self.check_invariants();
                }
                let slot = tab_pick % self.tabs.len();
                let (desktop_id, mock_id, key, liveness) = {
                    let tab = &self.tabs[slot];
                    (tab.desktop_id, tab.mock_id, tab.key.clone(), tab.liveness)
                };
                let cmd = TabCommand::SetZoom { factor };
                let calls_before = self.host.state.lock().calls.len();
                let desktop_res = self.desktop.tab_command(desktop_id, cmd.clone());
                let mock_res = self.mock.tab_command(mock_id, cmd);
                if liveness.is_closed() {
                    if !matches!(desktop_res, Err(EngineError::UnknownTab(id)) if id == desktop_id)
                    {
                        return Err(format!(
                            "setZoom on closed desktop tab returned {desktop_res:?}"
                        ));
                    }
                    if !matches!(mock_res, Err(EngineError::UnknownTab(id)) if id == mock_id) {
                        return Err(format!("setZoom on closed mock tab returned {mock_res:?}"));
                    }
                    return self.check_invariants();
                }
                if liveness.is_opening() {
                    if !matches!(desktop_res, Err(EngineError::Failed(_))) {
                        return Err(format!(
                            "setZoom on opening desktop tab returned {desktop_res:?}"
                        ));
                    }
                    if liveness.is_close_requested() {
                        if !matches!(mock_res, Err(EngineError::UnknownTab(id)) if id == mock_id) {
                            return Err(format!(
                                "setZoom on closing-while-opening mock tab returned {mock_res:?}"
                            ));
                        }
                    } else if !matches!(mock_res, Err(EngineError::Failed(_))) {
                        return Err(format!("setZoom on opening mock tab returned {mock_res:?}"));
                    }
                    return self.check_invariants();
                }
                desktop_res.map_err(|err| format!("desktop setZoom failed: {err}"))?;
                mock_res.map_err(|err| format!("mock setZoom failed: {err}"))?;

                let observed_zoom = {
                    let state = self.host.state.lock();
                    let delivered = state.calls[calls_before..].iter().any(|(verb, args, _)| {
                        verb == "tab.op"
                            && args.get("op").and_then(Value::as_str) == Some("setZoom")
                            && args.get("key").and_then(Value::as_str) == Some(key.as_str())
                            && args
                                .get("zoom")
                                .and_then(Value::as_f64)
                                .is_some_and(|f| (f - factor).abs() <= 1e-9)
                    });
                    if !delivered {
                        return Err(format!(
                            "desktop setZoom did not deliver matching host payload for {key} factor={factor}"
                        ));
                    }
                    state
                        .tabs_by_key
                        .get(&key)
                        .ok_or_else(|| format!("host tab missing after setZoom for {key}"))?
                        .feature_state
                        .zoom_factor
                };
                if (observed_zoom - factor).abs() > 1e-9 {
                    return Err(format!(
                        "host zoom mismatch after setZoom: expected={factor}, host={observed_zoom}"
                    ));
                }
                let zoom_event = json!({
                    "key": key,
                    "name": "zoom",
                    "data": { "zoom": observed_zoom, "pinchScale": 1.0 }
                });
                let _ = self.take_desktop_events();
                self.desktop.deliver("tab", &zoom_event.to_string());
                let desktop_events = self.take_desktop_events();
                let saw_zoom = desktop_events.iter().any(|ev| {
                    matches!(
                        ev,
                        EngineEvent::ZoomChanged { tab, zoom }
                            if *tab == desktop_id && (*zoom - observed_zoom).abs() <= 1e-9
                    )
                });
                if !saw_zoom {
                    return Err(format!(
                        "desktop did not emit ZoomChanged({observed_zoom}) for tab slot {slot}: {desktop_events:?}"
                    ));
                }
                let tab = &mut self.tabs[slot];
                tab.feature_state.zoom_factor = observed_zoom;
                if !tab.commit_phase.has_committed() {
                    tab.pre_commit_feature_snapshot = Some(tab.feature_state.clone());
                } else {
                    tab.commit_phase = CommitPhase::Committed {
                        feature_mutated_after_commit: true,
                    };
                }
            }
            LifecycleOp::SetMuted { tab_pick, muted } => {
                self.record_op(DesktopTabOp::SetMuted { muted })?;
                if self.tabs.is_empty() {
                    return self.check_invariants();
                }
                let slot = tab_pick % self.tabs.len();
                let (desktop_id, mock_id, key, liveness) = {
                    let tab = &self.tabs[slot];
                    (tab.desktop_id, tab.mock_id, tab.key.clone(), tab.liveness)
                };
                let cmd = TabCommand::SetMuted { muted };
                let calls_before = self.host.state.lock().calls.len();
                let desktop_res = self.desktop.tab_command(desktop_id, cmd.clone());
                let mock_res = self.mock.tab_command(mock_id, cmd);
                if liveness.is_closed() {
                    if !matches!(desktop_res, Err(EngineError::UnknownTab(id)) if id == desktop_id)
                    {
                        return Err(format!(
                            "setMuted on closed desktop tab returned {desktop_res:?}"
                        ));
                    }
                    if !matches!(mock_res, Err(EngineError::UnknownTab(id)) if id == mock_id) {
                        return Err(format!("setMuted on closed mock tab returned {mock_res:?}"));
                    }
                    return self.check_invariants();
                }
                if liveness.is_opening() {
                    if !matches!(desktop_res, Err(EngineError::Failed(_))) {
                        return Err(format!(
                            "setMuted on opening desktop tab returned {desktop_res:?}"
                        ));
                    }
                    if liveness.is_close_requested() {
                        if !matches!(mock_res, Err(EngineError::UnknownTab(id)) if id == mock_id) {
                            return Err(format!(
                                "setMuted on closing-while-opening mock tab returned {mock_res:?}"
                            ));
                        }
                    } else if !matches!(mock_res, Err(EngineError::Failed(_))) {
                        return Err(format!(
                            "setMuted on opening mock tab returned {mock_res:?}"
                        ));
                    }
                    return self.check_invariants();
                }
                desktop_res.map_err(|err| format!("desktop setMuted failed: {err}"))?;
                mock_res.map_err(|err| format!("mock setMuted failed: {err}"))?;

                let observed_muted = {
                    let state = self.host.state.lock();
                    let delivered = state.calls[calls_before..].iter().any(|(verb, args, _)| {
                        verb == "tab.call"
                            && args.get("method").and_then(Value::as_str) == Some("setMuted")
                            && args.get("key").and_then(Value::as_str) == Some(key.as_str())
                            && args.get("muted").and_then(Value::as_bool) == Some(muted)
                    });
                    if !delivered {
                        return Err(format!(
                            "desktop setMuted did not deliver matching host payload for {key} muted={muted}"
                        ));
                    }
                    state
                        .tabs_by_key
                        .get(&key)
                        .ok_or_else(|| format!("host tab missing after setMuted for {key}"))?
                        .feature_state
                        .muted
                };
                if observed_muted != muted {
                    return Err(format!(
                        "host mute mismatch after setMuted: expected={muted}, host={observed_muted}"
                    ));
                }
                let media_event = json!({
                    "key": key,
                    "name": "media",
                    "data": { "audible": false, "muted": observed_muted }
                });
                let _ = self.take_desktop_events();
                self.desktop.deliver("tab", &media_event.to_string());
                let desktop_events = self.take_desktop_events();
                let saw_audio = desktop_events.iter().any(|ev| {
                    matches!(
                        ev,
                        EngineEvent::AudioChanged {
                            tab,
                            muted: event_muted,
                            ..
                        } if *tab == desktop_id && *event_muted == observed_muted
                    )
                });
                if !saw_audio {
                    return Err(format!(
                        "desktop did not emit AudioChanged(muted={observed_muted}) for tab slot {slot}: {desktop_events:?}"
                    ));
                }
                let tab = &mut self.tabs[slot];
                tab.feature_state.muted = observed_muted;
                if !tab.commit_phase.has_committed() {
                    tab.pre_commit_feature_snapshot = Some(tab.feature_state.clone());
                } else {
                    tab.commit_phase = CommitPhase::Committed {
                        feature_mutated_after_commit: true,
                    };
                }
            }
            LifecycleOp::SleepTab {
                tab_pick,
                raw_seconds,
                shared_across_windows,
                defer_discard,
            } => {
                let seconds = clamp_sleep_seconds(raw_seconds);
                self.record_op(DesktopTabOp::SleepTab {
                    seconds,
                    shared_across_windows,
                    defer_discard,
                })?;
                if self.tabs.is_empty() {
                    return self.check_invariants();
                }
                let slot = tab_pick % self.tabs.len();
                let (desktop_id, mock_id, key, liveness, current_sleep) = {
                    let tab = &self.tabs[slot];
                    (
                        tab.desktop_id,
                        tab.mock_id,
                        tab.key.clone(),
                        tab.liveness,
                        tab.sleep_state,
                    )
                };
                if !raw_seconds.is_finite() || raw_seconds < 0.0 {
                    let calls_before = self.host.state.lock().calls.len();
                    let unused_err = self.desktop.sleep_if_unused(desktop_id, raw_seconds);
                    if !matches!(unused_err, Err(EngineError::BadArgument(_))) {
                        return Err(format!(
                            "sleep_if_unused accepted invalid duration {raw_seconds:?}: {unused_err:?}"
                        ));
                    }
                    let hidden_err = self.desktop.sleep_if_hidden(desktop_id, raw_seconds);
                    if !matches!(hidden_err, Err(EngineError::BadArgument(_))) {
                        return Err(format!(
                            "sleep_if_hidden accepted invalid duration {raw_seconds:?}: {hidden_err:?}"
                        ));
                    }
                    if self.host.state.lock().calls.len() != calls_before {
                        return Err(format!(
                            "invalid sleep duration {raw_seconds:?} unexpectedly sent a host call"
                        ));
                    }
                }
                if liveness.is_opening() {
                    let desktop_res = if defer_discard {
                        self.desktop.sleep_if_hidden(desktop_id, seconds)
                    } else {
                        self.desktop.sleep_if_unused(desktop_id, seconds)
                    };
                    if !matches!(desktop_res, Err(EngineError::Failed(_))) {
                        return Err(format!(
                            "sleep on opening desktop tab returned {desktop_res:?}"
                        ));
                    }
                    return self.check_invariants();
                }
                let closed = liveness.is_closed();
                let shown = liveness.is_shown();
                if defer_discard && !closed && !shown && matches!(current_sleep, SleepState::Awake)
                {
                    let calls_before = self.host.state.lock().calls.len();
                    let desktop_kept = self
                        .desktop
                        .sleep_if_hidden(desktop_id, seconds)
                        .map_err(|err| format!("desktop sleep_if_hidden failed: {err}"))?;
                    let mock_kept = self
                        .mock
                        .sleep_if_hidden(mock_id, seconds)
                        .map_err(|err| format!("mock sleep_if_hidden failed: {err}"))?;
                    if desktop_kept != mock_kept {
                        return Err(format!(
                            "sleep_if_hidden diverged: desktop={desktop_kept:?}, mock={mock_kept:?}"
                        ));
                    }
                    let forwarded_seconds = self.host.state.lock().calls[calls_before..]
                        .iter()
                        .any(|(verb, args, _)| {
                            verb == "tab.call"
                                && args.get("key").and_then(Value::as_str) == Some(key.as_str())
                                && args.get("method").and_then(Value::as_str)
                                    == Some("sleepIfHidden")
                                && args
                                    .get("seconds")
                                    .and_then(Value::as_f64)
                                    .is_some_and(|v| (v - seconds).abs() <= 1e-9)
                        });
                    if !forwarded_seconds {
                        return Err(format!(
                            "sleep_if_hidden did not forward expected seconds={seconds} for key={key}"
                        ));
                    }
                    self.tabs[slot].sleep_state = SleepState::SleepRequested {
                        shared_across_windows,
                    };
                    return self.check_invariants();
                }
                let calls_before = self.host.state.lock().calls.len();
                let desktop_res = self.desktop.sleep_if_unused(desktop_id, seconds);
                let mock_res = self.mock.sleep_if_unused(mock_id, seconds);
                if closed {
                    if !matches!(desktop_res, Err(EngineError::UnknownTab(id)) if id == desktop_id)
                    {
                        return Err(format!(
                            "sleep on closed desktop tab returned {desktop_res:?}"
                        ));
                    }
                    if !matches!(mock_res, Err(EngineError::UnknownTab(id)) if id == mock_id) {
                        return Err(format!("sleep on closed mock tab returned {mock_res:?}"));
                    }
                    return self.check_invariants();
                }
                let desktop_kept =
                    desktop_res.map_err(|err| format!("desktop sleep_if_unused failed: {err}"))?;
                let mock_kept =
                    mock_res.map_err(|err| format!("mock sleep_if_unused failed: {err}"))?;
                if desktop_kept != mock_kept {
                    return Err(format!(
                        "sleep_if_unused keptBy diverged: desktop={desktop_kept:?}, mock={mock_kept:?}"
                    ));
                }
                let forwarded_seconds =
                    self.host.state.lock().calls[calls_before..]
                        .iter()
                        .any(|(verb, args, _)| {
                            verb == "tab.op"
                                && args.get("key").and_then(Value::as_str) == Some(key.as_str())
                                && args.get("op").and_then(Value::as_str) == Some("sleepIfUnused")
                                && args
                                    .get("seconds")
                                    .and_then(Value::as_f64)
                                    .is_some_and(|v| (v - seconds).abs() <= 1e-9)
                        });
                if !forwarded_seconds {
                    return Err(format!(
                        "sleep_if_unused did not forward expected seconds={seconds} for key={key}"
                    ));
                }
                if shown {
                    if desktop_kept != vec![1] {
                        return Err(format!(
                            "shown tab was not kept alive during sleep: keptBy={desktop_kept:?}"
                        ));
                    }
                } else {
                    if desktop_kept.is_empty() {
                        let discarded_event = json!({
                            "key": key,
                            "name": "discarded",
                            "data": { "reason": "proactive" }
                        });
                        self.desktop.deliver("tab", &discarded_event.to_string());
                    }
                    let preserved_shared = shared_across_windows
                        || matches!(
                            self.tabs[slot].sleep_state,
                            SleepState::Sleeping {
                                shared_across_windows: true
                            } | SleepState::SleepRequested {
                                shared_across_windows: true
                            }
                        );
                    self.tabs[slot].sleep_state = SleepState::Sleeping {
                        shared_across_windows: preserved_shared,
                    };
                }
            }
            LifecycleOp::WakeTab {
                tab_pick,
                with_pending_switch,
            } => {
                self.record_op(DesktopTabOp::WakeTab {
                    with_pending_switch,
                })?;
                if self.tabs.is_empty() {
                    return self.check_invariants();
                }
                let slot = tab_pick % self.tabs.len();
                let (desktop_id, mock_id, key, liveness, window, was_sleeping) = {
                    let tab = &self.tabs[slot];
                    (
                        tab.desktop_id,
                        tab.mock_id,
                        tab.key.clone(),
                        tab.liveness,
                        tab.window,
                        matches!(tab.sleep_state, SleepState::Sleeping { .. }),
                    )
                };
                if liveness.is_opening() {
                    let desktop_res = self.desktop.wake_if_sleeping(desktop_id);
                    if !matches!(desktop_res, Err(EngineError::Failed(_))) {
                        return Err(format!(
                            "wake on opening desktop tab returned {desktop_res:?}"
                        ));
                    }
                    return self.check_invariants();
                }
                let desktop_res = self.desktop.wake_if_sleeping(desktop_id);
                let mock_res = self.mock.wake_if_sleeping(mock_id);
                if liveness.is_closed() {
                    if !matches!(desktop_res, Err(EngineError::UnknownTab(id)) if id == desktop_id)
                    {
                        return Err(format!(
                            "wake on closed desktop tab returned {desktop_res:?}"
                        ));
                    }
                    if !matches!(mock_res, Err(EngineError::UnknownTab(id)) if id == mock_id) {
                        return Err(format!("wake on closed mock tab returned {mock_res:?}"));
                    }
                    return self.check_invariants();
                }
                let desktop_woke =
                    desktop_res.map_err(|err| format!("desktop wake_if_sleeping failed: {err}"))?;
                let mock_woke =
                    mock_res.map_err(|err| format!("mock wake_if_sleeping failed: {err}"))?;
                if desktop_woke != mock_woke || desktop_woke != was_sleeping {
                    return Err(format!(
                        "wake_if_sleeping diverged: expected={was_sleeping}, desktop={desktop_woke}, mock={mock_woke}"
                    ));
                }
                if desktop_woke {
                    let ready = json!({ "key": key, "name": "ready", "data": {} });
                    self.desktop.deliver("tab", &ready.to_string());
                    let desktop_events = self.take_desktop_events();
                    let mock_events = self.take_mock_events();
                    let desktop_woke_event = desktop_events.iter().any(|ev| {
                        matches!(
                            ev,
                            EngineEvent::DiscardedChanged {
                                tab,
                                discarded: false,
                                ..
                            } if *tab == desktop_id
                        )
                    });
                    let mock_woke_event = mock_events.iter().any(|ev| {
                        matches!(
                            ev,
                            EngineEvent::DiscardedChanged {
                                tab,
                                discarded: false,
                                ..
                            } if *tab == mock_id
                        )
                    });
                    if !desktop_woke_event || !mock_woke_event {
                        return Err(format!(
                            "wake_if_sleeping missing DiscardedChanged(false): desktop={desktop_events:?}, mock={mock_events:?}"
                        ));
                    }
                    let desktop_info = self
                        .desktop
                        .tab_info(desktop_id)
                        .map_err(|err| format!("desktop tab_info after wake failed: {err}"))?;
                    let mock_info = self
                        .mock
                        .tab_info(mock_id)
                        .map_err(|err| format!("mock tab_info after wake failed: {err}"))?;
                    let host_discarded = self
                        .host
                        .state
                        .lock()
                        .tabs_by_key
                        .get(&key)
                        .is_some_and(|tab| tab.discarded);
                    if desktop_info.discarded || mock_info.discarded || host_discarded {
                        return Err(format!(
                            "tab slot {slot} remained discarded after wake: desktop={}, mock={}, host={}",
                            desktop_info.discarded, mock_info.discarded, host_discarded
                        ));
                    }
                }
                self.tabs[slot].sleep_state = SleepState::Awake;

                if with_pending_switch {
                    let switch_index = self.pending_switches.len();
                    self.pending_switches.push(PendingTabSwitch {
                        target_tab_slot: slot,
                        window,
                        completed: false,
                    });
                    let was_shown = liveness.is_shown();
                    let desktop_win = self.desktop_windows[window.index()];
                    let mock_win = self.mock_windows[window.index()];
                    let mock_was_active = self.mock.active_tab(mock_win) == Some(mock_id);
                    self.hide_other_tabs_in_window(window, Some(slot))?;
                    let _ = self.take_desktop_events();
                    let _ = self.take_mock_events();
                    let calls_before = self.host.state.lock().calls.len();
                    self.desktop
                        .window_command(desktop_win, WindowCommand::ActivateTab { tab: desktop_id })
                        .map_err(|err| format!("desktop activate after wake failed: {err}"))?;
                    self.mock
                        .window_command(mock_win, WindowCommand::ActivateTab { tab: mock_id })
                        .map_err(|err| format!("mock activate after wake failed: {err}"))?;
                    self.mock
                        .tab_command(mock_id, TabCommand::NoteShown { shown: true })
                        .map_err(|err| format!("mock NoteShown after wake failed: {err}"))?;

                    let desktop_events = self.take_desktop_events();
                    let mock_events = self.take_mock_events();
                    if !was_shown {
                        let saw_desktop_activated = desktop_events.iter().any(|ev| {
                            matches!(
                                ev,
                                EngineEvent::TabActivated { window: w, tab }
                                    if *w == desktop_win && *tab == desktop_id
                            )
                        });
                        if !saw_desktop_activated {
                            return Err(format!(
                                "desktop ActivateTab after wake did not emit TabActivated for slot {slot} in window {window:?}: {desktop_events:?}"
                            ));
                        }
                    }
                    if !mock_was_active {
                        let saw_mock_activated = mock_events.iter().any(|ev| {
                            matches!(
                                ev,
                                EngineEvent::TabActivated { window: w, tab }
                                    if *w == mock_win && *tab == mock_id
                            )
                        });
                        if !saw_mock_activated {
                            return Err(format!(
                                "mock ActivateTab after wake did not emit TabActivated for slot {slot} in window {window:?}: {mock_events:?}"
                            ));
                        }
                    }
                    if self.mock.active_tab(mock_win) != Some(mock_id) {
                        return Err(format!(
                            "mock active_tab mismatch after wake in window {window:?}: expected={mock_id:?}, actual={:?}",
                            self.mock.active_tab(mock_win)
                        ));
                    }
                    {
                        let state = self.host.state.lock();
                        let saw_host_show =
                            state.calls[calls_before..].iter().any(|(verb, args, win)| {
                                verb == "tab.show"
                                    && *win == window.native_u64()
                                    && args.get("key").and_then(Value::as_str) == Some(key.as_str())
                                    && args.get("visible").and_then(Value::as_bool) == Some(true)
                            });
                        if !saw_host_show {
                            return Err(format!(
                                "host did not receive tab.show(visible=true) on window {window:?} after wake for {key}"
                            ));
                        }
                        let host_tab = state
                            .tabs_by_key
                            .get(&key)
                            .ok_or_else(|| format!("host tab missing after wake for {key}"))?;
                        if !host_tab.shown || host_tab.window != window.native_u64() {
                            return Err(format!(
                                "host tab not shown in destination window {window:?} after wake: shown={}, window={:#x}",
                                host_tab.shown, host_tab.window
                            ));
                        }
                    }
                    self.tabs[slot].liveness = TabLiveness::Live { shown: true };
                    self.pending_switches[switch_index].completed = true;
                }
            }
            LifecycleOp::AttachToWindow { tab_pick, window } => {
                self.record_op(DesktopTabOp::AttachToWindow {
                    window_index: window.index() as u8,
                    frame: window.frame(),
                })?;
                if self.tabs.is_empty() {
                    return self.check_invariants();
                }
                let slot = tab_pick % self.tabs.len();
                let (desktop_id, mock_id, liveness, current_window, sleep_state) = {
                    let tab = &self.tabs[slot];
                    (
                        tab.desktop_id,
                        tab.mock_id,
                        tab.liveness,
                        tab.window,
                        tab.sleep_state,
                    )
                };
                if liveness.is_closed() {
                    let desktop_res = self
                        .desktop
                        .adopt_tab(self.desktop_windows[window.index()], desktop_id);
                    let mock_res = self
                        .mock
                        .adopt_tab(self.mock_windows[window.index()], mock_id);
                    if !matches!(desktop_res, Err(EngineError::UnknownTab(id)) if id == desktop_id)
                    {
                        return Err(format!(
                            "attach on closed desktop tab returned {desktop_res:?}"
                        ));
                    }
                    if !matches!(mock_res, Err(EngineError::UnknownTab(id)) if id == mock_id) {
                        return Err(format!("attach on closed mock tab returned {mock_res:?}"));
                    }
                    return self.check_invariants();
                }
                if liveness.is_opening() {
                    if current_window != window {
                        let desktop_res = self
                            .desktop
                            .adopt_tab(self.desktop_windows[window.index()], desktop_id);
                        if !matches!(desktop_res, Err(EngineError::Failed(_))) {
                            return Err(format!(
                                "attach move on opening desktop tab returned {desktop_res:?}"
                            ));
                        }
                    } else if !liveness.is_close_requested() {
                        self.hide_other_tabs_in_window(window, Some(slot))?;
                        self.desktop
                            .show_tab(desktop_id, Some(window.frame()))
                            .map_err(|err| {
                                format!("desktop show_tab on opening tab failed: {err}")
                            })?;
                        self.tabs[slot].liveness = TabLiveness::Opening {
                            want_show: true,
                            outcome: OpeningOutcome::Pending,
                        };
                    }
                    return self.check_invariants();
                }

                if current_window != window {
                    let desktop_adopted = self
                        .desktop
                        .adopt_tab(self.desktop_windows[window.index()], desktop_id)
                        .map_err(|err| format!("desktop attach adopt_tab failed: {err}"))?;
                    let mock_adopted = self
                        .mock
                        .adopt_tab(self.mock_windows[window.index()], mock_id)
                        .map_err(|err| format!("mock attach adopt_tab failed: {err}"))?;
                    if desktop_adopted != Adoption::Adopted || mock_adopted != Adoption::Adopted {
                        return Err(format!(
                            "attach adopt_tab returned unexpected status: desktop={desktop_adopted:?}, mock={mock_adopted:?}"
                        ));
                    }
                    self.tabs[slot].window = window;
                    if self.tabs[slot].liveness.is_shown() {
                        self.mock
                            .tab_command(mock_id, TabCommand::NoteShown { shown: false })
                            .map_err(|err| format!("mock hide on attach move failed: {err}"))?;
                        self.tabs[slot].liveness = TabLiveness::Live { shown: false };
                    }
                    self.assert_window_ownership(slot, window)?;
                }

                if matches!(sleep_state, SleepState::Awake) {
                    self.hide_other_tabs_in_window(window, Some(slot))?;
                    self.desktop
                        .show_tab(desktop_id, Some(window.frame()))
                        .map_err(|err| format!("desktop show_tab on attach failed: {err}"))?;
                    self.mock
                        .window_command(
                            self.mock_windows[window.index()],
                            WindowCommand::ActivateTab { tab: mock_id },
                        )
                        .map_err(|err| format!("mock activate on attach failed: {err}"))?;
                    self.mock
                        .tab_command(mock_id, TabCommand::NoteShown { shown: true })
                        .map_err(|err| format!("mock show on attach failed: {err}"))?;
                    self.tabs[slot].liveness = TabLiveness::Live { shown: true };
                }
            }
            LifecycleOp::MoveToWindow {
                tab_pick,
                target_window,
            } => {
                self.record_op(DesktopTabOp::MoveToWindow {
                    target_window_index: target_window.index() as u8,
                })?;
                if self.tabs.is_empty() {
                    return self.check_invariants();
                }
                let slot = tab_pick % self.tabs.len();
                let (desktop_id, mock_id, liveness, current_window) = {
                    let tab = &self.tabs[slot];
                    (tab.desktop_id, tab.mock_id, tab.liveness, tab.window)
                };
                let target_desktop_win = self.desktop_windows[target_window.index()];
                let target_mock_win = self.mock_windows[target_window.index()];
                let desktop_res = self.desktop.adopt_tab(target_desktop_win, desktop_id);
                let mock_res = self.mock.adopt_tab(target_mock_win, mock_id);
                if liveness.is_closed() {
                    if !matches!(desktop_res, Err(EngineError::UnknownTab(id)) if id == desktop_id)
                    {
                        return Err(format!(
                            "move on closed desktop tab returned {desktop_res:?}"
                        ));
                    }
                    if !matches!(mock_res, Err(EngineError::UnknownTab(id)) if id == mock_id) {
                        return Err(format!("move on closed mock tab returned {mock_res:?}"));
                    }
                    return self.check_invariants();
                }
                if liveness.is_opening() {
                    if !matches!(desktop_res, Err(EngineError::Failed(_))) {
                        return Err(format!(
                            "move on opening desktop tab returned {desktop_res:?}"
                        ));
                    }
                    if liveness.is_close_requested() {
                        if !matches!(mock_res, Err(EngineError::UnknownTab(id)) if id == mock_id) {
                            return Err(format!(
                                "move on closing-while-opening mock tab returned {mock_res:?}"
                            ));
                        }
                    } else if !matches!(mock_res, Err(EngineError::Failed(_))) {
                        return Err(format!("move on opening mock tab returned {mock_res:?}"));
                    }
                    return self.check_invariants();
                }
                let desktop_adopted =
                    desktop_res.map_err(|err| format!("desktop move adopt_tab failed: {err}"))?;
                let mock_adopted =
                    mock_res.map_err(|err| format!("mock move adopt_tab failed: {err}"))?;
                if desktop_adopted != Adoption::Adopted || mock_adopted != Adoption::Adopted {
                    return Err(format!(
                        "move adopt_tab unexpected result: desktop={desktop_adopted:?}, mock={mock_adopted:?}"
                    ));
                }
                if current_window != target_window {
                    self.tabs[slot].window = target_window;
                    if self.tabs[slot].liveness.is_shown() {
                        self.mock
                            .tab_command(mock_id, TabCommand::NoteShown { shown: false })
                            .map_err(|err| format!("mock hide after move failed: {err}"))?;
                        self.tabs[slot].liveness = TabLiveness::Live { shown: false };
                    }
                }
                self.mock
                    .place_tab(target_mock_win, mock_id, 0, false)
                    .map_err(|err| format!("mock place_tab failed: {err}"))?;
                self.desktop
                    .place_tab(target_desktop_win, desktop_id, 0, false)
                    .map_err(|err| format!("desktop place_tab failed: {err}"))?;
                self.assert_window_ownership(slot, target_window)?;
            }
            LifecycleOp::CloseTab {
                tab_pick,
                immediate,
            } => {
                self.record_op(DesktopTabOp::CloseTab { immediate })?;
                if self.tabs.is_empty() {
                    return self.check_invariants();
                }
                let slot = tab_pick % self.tabs.len();
                self.close_tab_at(slot, immediate)?;
            }
            LifecycleOp::BeginDeletePartition { container } => {
                let id = container.as_id().to_owned();
                self.record_op(DesktopTabOp::BeginDeletePartition {
                    container: id.clone(),
                })?;
                if self.partitions.get(&id) == Some(&PartitionLifecycle::Deleting) {
                    return self.check_invariants();
                }
                let to_close: Vec<usize> = self
                    .tabs
                    .iter()
                    .enumerate()
                    .filter(|(_, tab)| {
                        !tab.liveness.is_closed()
                            && !tab.liveness.is_close_requested()
                            && tab.container.as_deref() == Some(id.as_str())
                    })
                    .map(|(idx, _)| idx)
                    .collect();
                for slot in to_close {
                    self.close_tab_at(slot, true)?;
                }
                self.partitions
                    .insert(id.clone(), PartitionLifecycle::Deleting);
                let mut reply = self.desktop.delete_container(self.desktop_profile, &id);
                if let Some(early) = reply.try_take() {
                    return Err(format!(
                        "desktop delete_container resolved before host callback for {id}: {early:?}"
                    ));
                }
                self.pending_delete_replies
                    .entry(id)
                    .or_default()
                    .push(reply);
            }
            LifecycleOp::ClearPartitionData {
                container,
                kinds,
                origin,
            } => {
                let kinds = if kinds.is_empty() {
                    vec![BrowsingDataKind::SiteData]
                } else {
                    kinds
                };
                let container_id = container.map(|slot| slot.as_id().to_owned());
                self.record_op(DesktopTabOp::ClearPartitionData {
                    container: container_id.clone(),
                    kinds: kinds.clone(),
                    origin: origin.clone(),
                })?;

                let (calls_before, skipped_before, executed_before) = {
                    let state = self.host.state.lock();
                    (
                        state.calls.len(),
                        state.skipped_clears.len(),
                        state.executed_clears.len(),
                    )
                };
                let expected_types_json = serde_json::to_value(&kinds)
                    .map_err(|err| format!("serialize browsing data kinds failed: {err}"))?;
                match container_id {
                    Some(id) => {
                        let deleting =
                            self.partitions.get(&id) == Some(&PartitionLifecycle::Deleting);
                        let supported_kinds = named_container_clear_kinds_supported(&kinds);
                        let desktop_res = block_on(self.desktop.clear_container(
                            self.desktop_profile,
                            &id,
                            &kinds,
                            None,
                            origin.as_deref(),
                        ));
                        if supported_kinds {
                            desktop_res
                                .map_err(|err| format!("desktop clear_container failed: {err}"))?;
                        } else if desktop_res.is_ok() {
                            return Err(format!(
                                "desktop clear_container unexpectedly accepted unsupported kinds {kinds:?} for {id}"
                            ));
                        }
                        {
                            let state = self.host.state.lock();
                            let expected_origin_json = match &origin {
                                Some(value) => Value::String(value.clone()),
                                None => Value::Null,
                            };
                            let matched_wire =
                                state.calls[calls_before..].iter().any(|(verb, args, _)| {
                                    verb == "profile.op"
                                        && args.get("op").and_then(Value::as_str)
                                            == Some("container_clear")
                                        && args.get("profile").and_then(Value::as_str)
                                            == Some(self.desktop_profile_wire.as_str())
                                        && args.get("container").and_then(Value::as_str)
                                            == Some(id.as_str())
                                        && args.get("types") == Some(&expected_types_json)
                                        && args.get("origin") == Some(&expected_origin_json)
                                });
                            if !matched_wire {
                                return Err(format!(
                                    "clear_container wire mismatch for {id}: calls={:?}",
                                    &state.calls[calls_before..]
                                ));
                            }
                            if !state.skipped_clears[skipped_before..].is_empty() {
                                return Err(format!(
                                    "named container_clear unexpectedly recorded skip for {id}: {:?}",
                                    &state.skipped_clears[skipped_before..]
                                ));
                            }
                            if supported_kinds {
                                let expected_record = vec![RecordedClear {
                                    op: "container_clear".to_owned(),
                                    profile: self.desktop_profile_wire.clone(),
                                    container: id.clone(),
                                    types: kinds.clone(),
                                    origin: origin.clone(),
                                }];
                                if state.executed_clears[executed_before..] != expected_record[..] {
                                    return Err(format!(
                                        "named container_clear executed mismatch for {id}: expected={expected_record:?}, actual={:?}",
                                        &state.executed_clears[executed_before..]
                                    ));
                                }
                            } else if !state.executed_clears[executed_before..].is_empty() {
                                return Err(format!(
                                    "unsupported named container_clear recorded execution for {id}: {:?}",
                                    &state.executed_clears[executed_before..]
                                ));
                            }
                        }
                        if supported_kinds && !deleting {
                            block_on(self.mock.clear_container(
                                self.mock_profile,
                                &id,
                                &kinds,
                                None,
                                origin.as_deref(),
                            ))
                            .map_err(|err| format!("mock clear_container failed: {err}"))?;
                        }
                    }
                    None => {
                        let touches_containers =
                            kinds.iter().copied().any(kind_touches_container_partition);
                        block_on(self.desktop.clear_browsing_data(
                            self.desktop_profile,
                            &kinds,
                            None,
                        ))
                        .map_err(|err| format!("desktop clear_browsing_data failed: {err}"))?;
                        {
                            let state = self.host.state.lock();
                            let matched_wire =
                                state.calls[calls_before..].iter().any(|(verb, args, _)| {
                                    verb == "profile.op"
                                        && args.get("op").and_then(Value::as_str)
                                            == Some("clearBrowsingData")
                                        && args.get("profile").and_then(Value::as_str)
                                            == Some(self.desktop_profile_wire.as_str())
                                        && args.get("types") == Some(&expected_types_json)
                                });
                            if !matched_wire {
                                return Err(format!(
                                    "clear_browsing_data wire mismatch: calls={:?}",
                                    &state.calls[calls_before..]
                                ));
                            }
                            if touches_containers {
                                for (profile, container) in &state.skipped_clears[skipped_before..]
                                {
                                    if profile != &self.desktop_profile_wire {
                                        return Err(format!(
                                            "profile-wide clear skipped wrong profile: expected={:?}, got=({profile:?}, {container:?})",
                                            self.desktop_profile_wire
                                        ));
                                    }
                                }
                                for entry in &state.executed_clears[executed_before..] {
                                    if entry.op != "clearBrowsingData"
                                        || entry.profile != self.desktop_profile_wire
                                        || entry.types != kinds
                                        || entry.origin.is_some()
                                    {
                                        return Err(format!(
                                            "profile-wide clear recorded mismatched entry: expected profile={:?} types={kinds:?}, got {entry:?}",
                                            self.desktop_profile_wire
                                        ));
                                    }
                                }
                            } else {
                                if !state.skipped_clears[skipped_before..].is_empty() {
                                    return Err(format!(
                                        "non-container profile-wide clear unexpectedly recorded container skips for {kinds:?}: {:?}",
                                        &state.skipped_clears[skipped_before..]
                                    ));
                                }
                                if !state.executed_clears[executed_before..].is_empty() {
                                    return Err(format!(
                                        "non-container profile-wide clear unexpectedly swept containers for {kinds:?}: {:?}",
                                        &state.executed_clears[executed_before..]
                                    ));
                                }
                            }
                        }
                        block_on(
                            self.mock
                                .clear_browsing_data(self.mock_profile, &kinds, None),
                        )
                        .map_err(|err| format!("mock clear_browsing_data failed: {err}"))?;
                    }
                }
            }
            LifecycleOp::FinishDeletePartition { container } => {
                let id = container.as_id().to_owned();
                self.record_op(DesktopTabOp::FinishDeletePartition {
                    container: id.clone(),
                })?;
                if self.partitions.get(&id) != Some(&PartitionLifecycle::Deleting) {
                    return self.check_invariants();
                }
                let mut replies = self.pending_delete_replies.remove(&id).unwrap_or_default();
                if replies.is_empty() {
                    return Err(format!("missing pending delete reply for {id}"));
                }
                for reply in &mut replies {
                    if let Some(early) = reply.try_take() {
                        return Err(format!(
                            "desktop delete_container completed before host release for {id}: {early:?}"
                        ));
                    }
                }
                let released = self
                    .host
                    .finish_pending_deletes(&self.desktop_profile_wire, &id);
                if released != replies.len() {
                    return Err(format!(
                        "pending delete callback count mismatch for {id}: released={released}, replies={}",
                        replies.len()
                    ));
                }
                for mut reply in replies {
                    let outcome = reply.try_take().ok_or_else(|| {
                        format!(
                            "desktop delete_container reply still pending after host release for {id}"
                        )
                    })?;
                    outcome
                        .map_err(|err| format!("desktop delete_container reply failed: {err}"))?;
                }
                block_on(self.mock.delete_container(self.mock_profile, &id))
                    .map_err(|err| format!("mock delete_container failed: {err}"))?;
                self.partitions.insert(id, PartitionLifecycle::Deleted);
            }
        }

        let _ = self.take_desktop_events();
        let _ = self.take_mock_events();
        self.check_invariants()
    }

    fn check_invariants(&self) -> Result<(), String> {
        let host_state = self.host.state.lock();

        if !host_state.executed_clears_while_obliterating.is_empty() {
            return Err(format!(
                "clear-during-delete invariant violated: host={:?}",
                host_state.executed_clears_while_obliterating
            ));
        }

        for (container, lifecycle) in &self.partitions {
            let obliterating = host_state
                .obliterating
                .contains(&(self.desktop_profile_wire.clone(), container.clone()));
            match lifecycle {
                PartitionLifecycle::Deleting if !obliterating => {
                    return Err(format!(
                        "partition {container} is Deleting in model but missing from host obliterating set"
                    ));
                }
                PartitionLifecycle::Active | PartitionLifecycle::Deleted if obliterating => {
                    return Err(format!(
                        "partition {container} is {lifecycle:?} in model but still obliterating on host"
                    ));
                }
                _ => {}
            }
        }

        let mut live_mock_ids = BTreeSet::new();
        for (slot, tab) in self.tabs.iter().enumerate() {
            let host_tab = host_state
                .tabs_by_key
                .get(&tab.key)
                .ok_or_else(|| format!("tab slot {slot} missing from host map"))?;

            if tab.liveness.is_closed() {
                if !host_tab.closed {
                    return Err(format!("closed tab slot {slot} is still open on host"));
                }
                if self.desktop.tab_info(tab.desktop_id)
                    != Err(EngineError::UnknownTab(tab.desktop_id))
                {
                    return Err(format!(
                        "closed desktop tab slot {slot} unexpectedly returned live TabInfo"
                    ));
                }
                if self.mock.tab_info(tab.mock_id) != Err(EngineError::UnknownTab(tab.mock_id)) {
                    return Err(format!(
                        "closed mock tab slot {slot} unexpectedly returned live TabInfo"
                    ));
                }
                continue;
            }

            if tab.liveness.is_opening() {
                if !host_state.pending_creates.contains_key(&tab.key) {
                    return Err(format!(
                        "opening tab slot {slot} missing pending create callback on host"
                    ));
                }
                if host_tab.closed || host_tab.shown {
                    return Err(format!(
                        "opening tab slot {slot} has unexpected host flags: closed={}, shown={}",
                        host_tab.closed, host_tab.shown
                    ));
                }
                let expected_partition = StoragePartition::from_container(tab.container.as_deref());
                if tab.expected_partition != expected_partition
                    || host_tab.partition != expected_partition
                {
                    return Err(format!(
                        "partition-isolation invariant violated for opening tab slot {slot}: container={:?}, model={:?}, host={:?}",
                        tab.container, tab.expected_partition, host_tab.partition
                    ));
                }
                if tab.container.is_some() && host_tab.partition == StoragePartition::Default {
                    return Err(format!(
                        "partition-isolation invariant violated: opening container tab slot {slot} leaked into Default partition"
                    ));
                }
                if let Some(container_id) = &tab.container {
                    let lifecycle = self
                        .partitions
                        .get(container_id)
                        .copied()
                        .unwrap_or(PartitionLifecycle::Active);
                    if matches!(
                        lifecycle,
                        PartitionLifecycle::Deleting | PartitionLifecycle::Deleted
                    ) && !tab.liveness.is_close_requested()
                    {
                        return Err(format!(
                            "partition-lifecycle invariant violated: opening tab slot {slot} references {lifecycle:?} partition {container_id} without pending close"
                        ));
                    }
                }
                if host_tab.window != tab.window.native_u64() {
                    return Err(format!(
                        "opening tab slot {slot} host window mismatch: expected={:#x}, host={:#x}",
                        tab.window.native_u64(),
                        host_tab.window
                    ));
                }
                for win in self.desktop_windows {
                    let desktop_tabs = self
                        .desktop
                        .tabs_for_profile(win, self.desktop_profile)
                        .map_err(|err| format!("desktop tabs_for_profile failed: {err}"))?;
                    if desktop_tabs.contains(&tab.desktop_id) {
                        return Err(format!(
                            "opening tab slot {slot} prematurely listed in desktop window {win}"
                        ));
                    }
                }
                if tab.liveness.is_close_requested() {
                    if self.mock.tab_info(tab.mock_id) != Err(EngineError::UnknownTab(tab.mock_id))
                    {
                        return Err(format!(
                            "close-requested opening mock tab slot {slot} unexpectedly still live"
                        ));
                    }
                } else {
                    live_mock_ids.insert(tab.mock_id);
                }
                continue;
            }

            live_mock_ids.insert(tab.mock_id);

            let expected_partition = StoragePartition::from_container(tab.container.as_deref());
            if tab.expected_partition != expected_partition
                || host_tab.partition != expected_partition
            {
                return Err(format!(
                    "partition-isolation invariant violated for tab slot {slot}: container={:?}, model={:?}, host={:?}",
                    tab.container, tab.expected_partition, host_tab.partition
                ));
            }
            if tab.container.is_some() && host_tab.partition == StoragePartition::Default {
                return Err(format!(
                    "partition-isolation invariant violated: container tab slot {slot} leaked into Default partition"
                ));
            }

            if let Some(container_id) = &tab.container {
                let lifecycle = self
                    .partitions
                    .get(container_id)
                    .copied()
                    .unwrap_or(PartitionLifecycle::Active);
                if matches!(
                    lifecycle,
                    PartitionLifecycle::Deleting | PartitionLifecycle::Deleted
                ) {
                    return Err(format!(
                        "partition-lifecycle invariant violated: live tab slot {slot} references {lifecycle:?} partition {container_id}"
                    ));
                }
            }

            if host_tab.window != tab.window.native_u64() {
                return Err(format!(
                    "window-ownership invariant violated on host for tab slot {slot}: expected={:#x}, host={:#x}",
                    tab.window.native_u64(),
                    host_tab.window
                ));
            }
            if host_tab.shown != tab.liveness.is_shown() {
                return Err(format!(
                    "host shown state mismatch for tab slot {slot}: expected={}, host={}",
                    tab.liveness.is_shown(),
                    host_tab.shown
                ));
            }
            for win_idx in 0..self.desktop_windows.len() {
                let desktop_tabs = self
                    .desktop
                    .tabs_for_profile(self.desktop_windows[win_idx], self.desktop_profile)
                    .map_err(|err| format!("desktop tabs_for_profile failed: {err}"))?;
                let expected_here = win_idx == tab.window.index();
                if desktop_tabs.contains(&tab.desktop_id) != expected_here {
                    return Err(format!(
                        "desktop window {win_idx} ownership mismatch for tab slot {slot}: expected_here={expected_here}, tabs={desktop_tabs:?}"
                    ));
                }
            }

            if host_tab.feature_state_updates != tab.expected_feature_state_updates {
                return Err(format!(
                    "pre-commit feature state invariant violated on tab slot {slot}: host feature updates={} expected={}",
                    host_tab.feature_state_updates, tab.expected_feature_state_updates
                ));
            }
            if host_tab.feature_state.ad_block != tab.feature_state.ad_block
                || host_tab.feature_state.container_isolation
                    != tab.feature_state.container_isolation
                || host_tab.feature_state.muted != tab.feature_state.muted
                || (host_tab.feature_state.zoom_factor - tab.feature_state.zoom_factor).abs() > 1e-9
                || host_tab.feature_state.child_frames_created_before_commit
                    != tab.feature_state.child_frames_created_before_commit
            {
                return Err(format!(
                    "pre-commit feature state invariant violated on host tab slot {slot}: expected={:?}, host={:?}",
                    tab.feature_state, host_tab.feature_state
                ));
            }

            if tab.commit_phase.has_committed()
                && !tab.commit_phase.feature_mutated_after_commit()
                && let Some(pre) = &tab.pre_commit_feature_snapshot
            {
                if tab.feature_state.ad_block != pre.ad_block
                    || tab.feature_state.container_isolation != pre.container_isolation
                    || tab.feature_state.muted != pre.muted
                    || (tab.feature_state.zoom_factor - pre.zoom_factor).abs() > 1e-9
                    || tab.feature_state.child_frames_created_before_commit
                        != pre.child_frames_created_before_commit
                {
                    return Err(format!(
                        "pre-commit feature state invariant violated on tab slot {slot}: pre={pre:?}, current={:?}",
                        tab.feature_state
                    ));
                }
                if host_tab.feature_state.ad_block != pre.ad_block
                    || host_tab.feature_state.container_isolation != pre.container_isolation
                    || host_tab.feature_state.muted != pre.muted
                    || (host_tab.feature_state.zoom_factor - pre.zoom_factor).abs() > 1e-9
                    || host_tab.feature_state.child_frames_created_before_commit
                        != pre.child_frames_created_before_commit
                {
                    return Err(format!(
                        "pre-commit feature state invariant violated on host tab slot {slot}: pre={pre:?}, host={:?}",
                        host_tab.feature_state
                    ));
                }
            }

            let desktop_info = self
                .desktop
                .tab_info(tab.desktop_id)
                .map_err(|err| format!("live desktop tab slot {slot} missing TabInfo: {err}"))?;
            let mock_info = self
                .mock
                .tab_info(tab.mock_id)
                .map_err(|err| format!("live mock tab slot {slot} missing TabInfo: {err}"))?;

            if desktop_info.closed || mock_info.closed || host_tab.closed {
                return Err(format!("live tab slot {slot} unexpectedly marked closed"));
            }
            if desktop_info.committed_document_count != tab.committed_count {
                return Err(format!(
                    "tab slot {slot} committed document count mismatch: expected={}, desktop={}",
                    tab.committed_count, desktop_info.committed_document_count
                ));
            }
            if desktop_info.committed_origin != tab.committed_origin {
                return Err(format!(
                    "tab slot {slot} committed origin mismatch: expected={:?}, desktop={:?}",
                    tab.committed_origin, desktop_info.committed_origin
                ));
            }
            if !desktop_info.zoom_factor.is_finite()
                || !(MIN_ZOOM..=MAX_ZOOM).contains(&desktop_info.zoom_factor)
                || !mock_info.zoom_factor.is_finite()
                || !(MIN_ZOOM..=MAX_ZOOM).contains(&mock_info.zoom_factor)
            {
                return Err(format!(
                    "tab slot {slot} zoom out of bounds: desktop={}, mock={}",
                    desktop_info.zoom_factor, mock_info.zoom_factor
                ));
            }
            if desktop_info.muted != tab.feature_state.muted
                || mock_info.muted != tab.feature_state.muted
            {
                return Err(format!(
                    "tab slot {slot} mute mismatch: expected={}, desktop={}, mock={}",
                    tab.feature_state.muted, desktop_info.muted, mock_info.muted
                ));
            }
            if (desktop_info.zoom_factor - tab.feature_state.zoom_factor).abs() > 1e-9
                || (mock_info.zoom_factor - tab.feature_state.zoom_factor).abs() > 1e-9
            {
                return Err(format!(
                    "tab slot {slot} zoom mismatch: expected={}, desktop={}, mock={}",
                    tab.feature_state.zoom_factor, desktop_info.zoom_factor, mock_info.zoom_factor
                ));
            }

            match tab.sleep_state {
                SleepState::Sleeping { .. } => {
                    if tab.liveness.is_shown() {
                        return Err(format!("sleeping tab slot {slot} is also marked shown"));
                    }
                    if !desktop_info.discarded || !mock_info.discarded || !host_tab.discarded {
                        return Err(format!(
                            "sleeping tab slot {slot} lost discarded state: desktop={}, mock={}, host={}",
                            desktop_info.discarded, mock_info.discarded, host_tab.discarded
                        ));
                    }
                }
                SleepState::SleepRequested { .. } => {
                    if tab.liveness.is_shown() {
                        return Err(format!(
                            "tab slot {slot} has pending background sleep request while shown"
                        ));
                    }
                    if desktop_info.discarded || mock_info.discarded || host_tab.discarded {
                        return Err(format!(
                            "pending sleep-request tab slot {slot} already discarded before sleep commit"
                        ));
                    }
                }
                SleepState::Awake => {
                    if desktop_info.discarded || mock_info.discarded || host_tab.discarded {
                        return Err(format!(
                            "awake tab slot {slot} still marked discarded: desktop={}, mock={}, host={}",
                            desktop_info.discarded, mock_info.discarded, host_tab.discarded
                        ));
                    }
                }
            }
        }

        let actual_live_mock: BTreeSet<EngineTabId> = self.mock.live_tabs().into_iter().collect();
        if actual_live_mock != live_mock_ids {
            return Err(format!(
                "mock live_tabs diverged from model: actual={actual_live_mock:?}, expected={live_mock_ids:?}"
            ));
        }

        let mut seen_in_windows = BTreeSet::new();
        for (win_idx, win) in self.mock_windows.iter().copied().enumerate() {
            let expected_in_win: BTreeSet<EngineTabId> = self
                .tabs
                .iter()
                .filter(|tab| {
                    !tab.liveness.is_closed()
                        && !tab.liveness.is_close_requested()
                        && tab.window.index() == win_idx
                })
                .map(|tab| tab.mock_id)
                .collect();
            let actual_in_win: BTreeSet<EngineTabId> =
                self.mock.window_tabs(win).into_iter().collect();
            if actual_in_win != expected_in_win {
                return Err(format!(
                    "mock window {win_idx} tabs diverged from model: actual={actual_in_win:?}, expected={expected_in_win:?}"
                ));
            }
            for tab_id in actual_in_win {
                if !live_mock_ids.contains(&tab_id) {
                    return Err(format!(
                        "closed or unknown tab {tab_id} still listed in mock window {win}"
                    ));
                }
                if !seen_in_windows.insert(tab_id) {
                    return Err(format!("tab {tab_id} duplicated across mock windows"));
                }
            }
        }
        if seen_in_windows != live_mock_ids {
            return Err(format!(
                "live tabs missing from window ownership: windows={seen_in_windows:?}, live={live_mock_ids:?}"
            ));
        }

        for pending in &self.pending_switches {
            if !pending.completed {
                return Err(format!("pending tab switch stalled: {pending:?}"));
            }
            if let Some(tab) = self.tabs.get(pending.target_tab_slot)
                && tab.liveness.is_live()
                && tab.window == pending.window
                && tab.liveness.is_shown()
                && matches!(tab.sleep_state, SleepState::Sleeping { .. })
            {
                return Err(format!(
                    "woken tab switch target slot {} is still sleeping",
                    pending.target_tab_slot
                ));
            }
        }

        for (verb, payload, _) in &host_state.calls {
            if verb.is_empty() {
                return Err("host_call recorded an empty verb".into());
            }
            assert_json_numbers_finite(payload, verb)?;
            if verb == "tab.create"
                && let Some(key) = payload.get("key").and_then(Value::as_str)
                && payload.get("url").is_some()
                && let Some(model_tab) = self.tabs.iter().find(|t| t.key == key)
            {
                let wire_container = payload
                    .get("container")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                if wire_container != model_tab.container {
                    return Err(format!(
                        "tab.create wire container mismatch for {key}: wire={wire_container:?}, model={:?}",
                        model_tab.container
                    ));
                }
            }
        }

        for call in self.mock.calls() {
            if let MockCall::OpenContainerTab(_, container) = call
                && let Some(id) = container
                && !valid_container_id(&id)
            {
                return Err(format!("invalid container id recorded in MockCall: {id:?}"));
            }
        }

        Ok(())
    }
}

fn arb_container_slot() -> impl Strategy<Value = ContainerSlot> {
    prop_oneof![
        Just(ContainerSlot::Work),
        Just(ContainerSlot::Personal),
        Just(ContainerSlot::Banking),
        Just(ContainerSlot::Scratch),
    ]
}

fn arb_window_slot() -> impl Strategy<Value = WindowSlot> {
    prop_oneof![
        Just(WindowSlot::Primary),
        Just(WindowSlot::Secondary),
        Just(WindowSlot::Tertiary),
    ]
}

fn arb_non_primary_window_slot() -> impl Strategy<Value = WindowSlot> {
    prop_oneof![Just(WindowSlot::Secondary), Just(WindowSlot::Tertiary)]
}

fn arb_url_kind() -> impl Strategy<Value = UrlKind> {
    prop_oneof![
        Just(UrlKind::BareAboutBlank),
        Just(UrlKind::AboutBlankWithQuery),
        Just(UrlKind::AboutBlankWithFragment),
        Just(UrlKind::HttpsAlpha),
        Just(UrlKind::HttpsBeta),
        Just(UrlKind::HttpsGamma),
    ]
}

fn arb_browsing_data_kinds() -> impl Strategy<Value = Vec<BrowsingDataKind>> {
    prop_oneof![
        2 => prop::collection::vec(
            prop_oneof![
                Just(BrowsingDataKind::Cache),
                Just(BrowsingDataKind::SiteData),
            ],
            1..=3,
        ),
        1 => prop::collection::vec(
            prop_oneof![
                Just(BrowsingDataKind::History),
                Just(BrowsingDataKind::Downloads),
            ],
            1..=3,
        ),
        1 => prop::collection::vec(
            prop_oneof![
                Just(BrowsingDataKind::Cache),
                Just(BrowsingDataKind::SiteData),
                Just(BrowsingDataKind::History),
                Just(BrowsingDataKind::Downloads),
            ],
            1..=4,
        ),
    ]
}

fn arb_delete_completion_order() -> impl Strategy<Value = DeleteCompletionOrder> {
    prop_oneof![
        Just(DeleteCompletionOrder::InlineCreate),
        Just(DeleteCompletionOrder::DeferredCreateClosesFirst),
        Just(DeleteCompletionOrder::DeleteFinishesWhileOpening),
    ]
}

fn arb_raw_zoom() -> impl Strategy<Value = f64> {
    prop_oneof![
        4 => 0.25f64..=5.0,
        1 => -10.0f64..=100.0,
        1 => Just(0.0),
        1 => Just(f64::NAN),
        1 => Just(f64::INFINITY),
        1 => Just(f64::NEG_INFINITY),
    ]
}

fn arb_raw_seconds() -> impl Strategy<Value = f64> {
    prop_oneof![
        3 => 0.0f64..=7200.0,
        2 => 86_401.0f64..=200_000.0,
        1 => -50.0f64..=0.0,
        1 => Just(f64::NAN),
        1 => Just(f64::INFINITY),
        1 => Just(f64::NEG_INFINITY),
    ]
}

fn arb_lifecycle_op() -> impl Strategy<Value = LifecycleOp> {
    prop_oneof![
        4 => (
            prop::option::of(arb_container_slot()),
            any::<bool>(),
            any::<bool>(),
            arb_window_slot(),
            any::<bool>(),
        )
            .prop_map(|(container, blank, foreground, window, defer_create)| {
                LifecycleOp::CreateTab {
                    container,
                    blank,
                    foreground,
                    window,
                    defer_create,
                }
            }),
        3 => (0usize..12).prop_map(|tab_pick| LifecycleOp::CompleteCreate { tab_pick }),
        3 => (0usize..12, arb_url_kind())
            .prop_map(|(tab_pick, url_kind)| LifecycleOp::RequestNavigation { tab_pick, url_kind }),
        3 => (0usize..12).prop_map(|tab_pick| LifecycleOp::DeliverNavigationCommit { tab_pick }),
        3 => (0usize..12, any::<bool>(), any::<bool>(), any::<bool>())
            .prop_map(|(tab_pick, ad_block, container_isolation_strict, pre_commit_script_frame)| {
                LifecycleOp::ApplyFeatureState {
                    tab_pick,
                    ad_block,
                    container_isolation_strict,
                    pre_commit_script_frame,
                }
            }),
        2 => (0usize..12, arb_raw_zoom())
            .prop_map(|(tab_pick, raw_zoom)| LifecycleOp::SetZoom { tab_pick, raw_zoom }),
        2 => (0usize..12, any::<bool>())
            .prop_map(|(tab_pick, muted)| LifecycleOp::SetMuted { tab_pick, muted }),
        3 => (0usize..12, arb_raw_seconds(), any::<bool>(), any::<bool>())
            .prop_map(|(tab_pick, raw_seconds, shared_across_windows, defer_discard)| {
                LifecycleOp::SleepTab {
                    tab_pick,
                    raw_seconds,
                    shared_across_windows,
                    defer_discard,
                }
            }),
        3 => (0usize..12, any::<bool>())
            .prop_map(|(tab_pick, with_pending_switch)| LifecycleOp::WakeTab {
                tab_pick,
                with_pending_switch,
            }),
        2 => (0usize..12, arb_window_slot())
            .prop_map(|(tab_pick, window)| LifecycleOp::AttachToWindow { tab_pick, window }),
        3 => (0usize..12, arb_window_slot())
            .prop_map(|(tab_pick, target_window)| LifecycleOp::MoveToWindow {
                tab_pick,
                target_window,
            }),
        2 => (0usize..12, any::<bool>())
            .prop_map(|(tab_pick, immediate)| LifecycleOp::CloseTab { tab_pick, immediate }),
        2 => arb_container_slot()
            .prop_map(|container| LifecycleOp::BeginDeletePartition { container }),
        3 => (
            prop::option::of(arb_container_slot()),
            arb_browsing_data_kinds(),
            prop::option::of(prop_oneof![
                Just("https://alpha.test".to_owned()),
                Just("https://beta.test".to_owned()),
            ]),
        )
            .prop_map(|(container, kinds, origin)| LifecycleOp::ClearPartitionData {
                container,
                kinds,
                origin,
            }),
        2 => arb_container_slot()
            .prop_map(|container| LifecycleOp::FinishDeletePartition { container }),
    ]
}

fn arb_desktop_tab_op() -> impl Strategy<Value = DesktopTabOp> {
    prop_oneof![
        (
            arb_url_kind(),
            any::<bool>(),
            any::<bool>(),
            any::<bool>(),
            prop::option::of(arb_container_slot()),
            0u8..3,
        )
            .prop_map(
                |(url_kind, foreground, blank, defer_create, container, window_index)| {
                    DesktopTabOp::CreateTab {
                        url: if blank {
                            String::new()
                        } else {
                            url_kind.as_url().to_owned()
                        },
                        foreground,
                        blank,
                        defer_create,
                        container: container.map(|c| c.as_id().to_owned()),
                        window_index,
                    }
                }
            ),
        Just(DesktopTabOp::CompleteCreate),
        (arb_url_kind(), any::<bool>()).prop_map(|(url_kind, user_initiated)| {
            DesktopTabOp::RequestNavigation {
                url: url_kind.as_url().to_owned(),
                user_initiated,
            }
        }),
        Just(DesktopTabOp::DeliverNavigationCommit),
        (any::<bool>(), any::<bool>(), any::<bool>()).prop_map(
            |(ad_block, container_isolation_strict, pre_commit_script_frame)| {
                DesktopTabOp::ApplyFeatureState {
                    ad_block,
                    container_isolation_strict,
                    pre_commit_script_frame,
                }
            }
        ),
        arb_raw_zoom().prop_map(|raw| DesktopTabOp::SetZoom {
            factor: clamp_zoom(raw),
        }),
        any::<bool>().prop_map(|muted| DesktopTabOp::SetMuted { muted }),
        (arb_raw_seconds(), any::<bool>(), any::<bool>()).prop_map(
            |(raw, shared_across_windows, defer_discard)| DesktopTabOp::SleepTab {
                seconds: clamp_sleep_seconds(raw),
                shared_across_windows,
                defer_discard,
            },
        ),
        any::<bool>().prop_map(|with_pending_switch| DesktopTabOp::WakeTab {
            with_pending_switch,
        }),
        (0u8..3).prop_map(|window_index| DesktopTabOp::AttachToWindow {
            window_index,
            frame: WindowSlot::from_index(window_index as usize).frame(),
        }),
        (0u8..3).prop_map(|target_window_index| DesktopTabOp::MoveToWindow {
            target_window_index,
        }),
        any::<bool>().prop_map(|immediate| DesktopTabOp::CloseTab { immediate }),
        arb_container_slot().prop_map(|c| DesktopTabOp::BeginDeletePartition {
            container: c.as_id().to_owned(),
        }),
        (
            prop::option::of(arb_container_slot()),
            arb_browsing_data_kinds(),
            prop::option::of(Just("https://alpha.test".to_owned())),
        )
            .prop_map(
                |(container, kinds, origin)| DesktopTabOp::ClearPartitionData {
                    container: container.map(|c| c.as_id().to_owned()),
                    kinds,
                    origin,
                }
            ),
        arb_container_slot().prop_map(|c| DesktopTabOp::FinishDeletePartition {
            container: c.as_id().to_owned(),
        }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 300,
        max_shrink_iters: 1000,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn desktop_lifecycle_state_machine_preserves_all_invariants(
        ops in prop::collection::vec(arb_lifecycle_op(), 1..=40),
    ) {
        let mut harness = LifecycleHarness::new();
        for (step, op) in ops.into_iter().enumerate() {
            let outcome = harness.apply(op.clone());
            prop_assert!(
                outcome.is_ok(),
                "invariant failed at step {step} after {op:?}: {:?}",
                outcome.err()
            );
        }
        while harness.tabs.iter().any(|tab| tab.liveness.is_opening()) {
            let outcome = harness.apply(LifecycleOp::CompleteCreate { tab_pick: 0 });
            prop_assert!(
                outcome.is_ok(),
                "cleanup CompleteCreate failed: {:?}",
                outcome.err()
            );
        }
        while harness
            .host
            .state
            .lock()
            .tabs_by_key
            .values()
            .any(|tab| tab.pending_navigation.is_some())
        {
            let outcome = harness.apply(LifecycleOp::DeliverNavigationCommit { tab_pick: 0 });
            prop_assert!(
                outcome.is_ok(),
                "cleanup DeliverNavigationCommit failed: {:?}",
                outcome.err()
            );
        }
        for slot in ContainerSlot::ALL {
            let outcome = harness.apply(LifecycleOp::FinishDeletePartition { container: slot });
            prop_assert!(
                outcome.is_ok(),
                "cleanup FinishDeletePartition failed for {slot:?}: {:?}",
                outcome.err()
            );
        }
    }

    #[test]
    fn deferred_create_close_and_inflight_navigation_races_remain_consistent(
        container in prop::option::of(arb_container_slot()),
        blank in any::<bool>(),
        foreground in any::<bool>(),
        window in arb_window_slot(),
        close_immediate in any::<bool>(),
        move_target_offset in 1usize..3,
        nav_url in prop_oneof![
            Just(UrlKind::HttpsAlpha),
            Just(UrlKind::HttpsBeta),
            Just(UrlKind::HttpsGamma),
        ],
    ) {
        let mut harness = LifecycleHarness::new();
        let create_outcome = harness.apply(LifecycleOp::CreateTab {
            container,
            blank,
            foreground,
            window,
            defer_create: true,
        });
        prop_assert!(create_outcome.is_ok(), "deferred create failed: {:?}", create_outcome.err());
        let close_outcome = harness.apply(LifecycleOp::CloseTab {
            tab_pick: 0,
            immediate: close_immediate,
        });
        prop_assert!(close_outcome.is_ok(), "close while opening failed: {:?}", close_outcome.err());
        let settle_outcome = harness.apply(LifecycleOp::CompleteCreate { tab_pick: 0 });
        prop_assert!(settle_outcome.is_ok(), "late create reply failed: {:?}", settle_outcome.err());

        let closed_desktop_id = harness.tabs[0].desktop_id;
        let closed_key = harness.tabs[0].key.clone();
        prop_assert_eq!(
            harness.desktop.tab_info(closed_desktop_id),
            Err(EngineError::UnknownTab(closed_desktop_id))
        );
        prop_assert!(harness.host.state.lock().tabs_by_key[&closed_key].closed);
        for win in harness.desktop_windows {
            let live = harness
                .desktop
                .tabs_for_profile(win, harness.desktop_profile)
                .unwrap();
            prop_assert!(!live.contains(&closed_desktop_id));
        }
        if !blank {
            prop_assert_eq!(
                harness.host.pending_navigation(&closed_key),
                Some(UrlKind::HttpsAlpha.as_url().to_owned())
            );
            let stale_initial = harness.apply(LifecycleOp::DeliverNavigationCommit { tab_pick: 0 });
            prop_assert!(
                stale_initial.is_ok(),
                "stale initial navigation after close-while-opening failed: {:?}",
                stale_initial.err()
            );
            prop_assert_eq!(harness.host.pending_navigation(&closed_key), None);
            prop_assert!(
                !harness
                    .last_desktop_events
                    .iter()
                    .any(|ev| ev.tab() == Some(closed_desktop_id)),
                "stale initial navigation emitted events for closed-while-opening tab: {:?}",
                harness.last_desktop_events
            );
            prop_assert_eq!(
                harness.desktop.tab_info(closed_desktop_id),
                Err(EngineError::UnknownTab(closed_desktop_id))
            );
        }

        let live_create = harness.apply(LifecycleOp::CreateTab {
            container,
            blank: true,
            foreground: true,
            window,
            defer_create: false,
        });
        prop_assert!(live_create.is_ok(), "inline control create failed: {:?}", live_create.err());
        let req_nav = harness.apply(LifecycleOp::RequestNavigation {
            tab_pick: 1,
            url_kind: nav_url,
        });
        prop_assert!(req_nav.is_ok(), "request navigation before move failed: {:?}", req_nav.err());

        let dest_window = WindowSlot::from_index(window.index() + move_target_offset);
        prop_assert_ne!(dest_window, window);
        let move_outcome = harness.apply(LifecycleOp::MoveToWindow {
            tab_pick: 1,
            target_window: dest_window,
        });
        prop_assert!(move_outcome.is_ok(), "move before commit failed: {:?}", move_outcome.err());
        let moved_desktop_id = harness.tabs[1].desktop_id;
        let moved_key = harness.tabs[1].key.clone();
        prop_assert_eq!(
            harness.host.pending_navigation(&moved_key),
            Some(nav_url.as_url().to_owned())
        );
        let deliver_outcome = harness.apply(LifecycleOp::DeliverNavigationCommit { tab_pick: 0 });
        prop_assert!(deliver_outcome.is_ok(), "deliver commit after move failed: {:?}", deliver_outcome.err());
        prop_assert_eq!(harness.host.pending_navigation(&moved_key), None);

        let moved_info = harness.desktop.tab_info(moved_desktop_id).unwrap();
        prop_assert_eq!(moved_info.committed_url, nav_url.as_url());
        prop_assert_eq!(moved_info.committed_document_count, 1);
        let saw_moved_commit = harness.last_desktop_events.iter().any(|ev| {
            matches!(ev, EngineEvent::DocumentCommitted { tab } if *tab == moved_desktop_id)
        });
        prop_assert!(
            saw_moved_commit,
            "expected DocumentCommitted after move, events={:?}",
            harness.last_desktop_events
        );
        prop_assert!(harness.assert_window_ownership(1, dest_window).is_ok());

        let req_before_close = harness.apply(LifecycleOp::RequestNavigation {
            tab_pick: 1,
            url_kind: UrlKind::HttpsGamma,
        });
        prop_assert!(req_before_close.is_ok(), "request navigation before close failed: {:?}", req_before_close.err());
        prop_assert_eq!(
            harness.host.pending_navigation(&moved_key),
            Some(UrlKind::HttpsGamma.as_url().to_owned())
        );
        let close_live = harness.apply(LifecycleOp::CloseTab {
            tab_pick: 1,
            immediate: close_immediate,
        });
        prop_assert!(close_live.is_ok(), "close before commit failed: {:?}", close_live.err());
        let dest_desktop_win = harness.desktop_windows[dest_window.index()];
        let moved_close_events: Vec<EngineEvent> = harness
            .last_desktop_events
            .iter()
            .filter(|ev| ev.tab() == Some(moved_desktop_id))
            .cloned()
            .collect();
        prop_assert_eq!(
            moved_close_events,
            vec![
                EngineEvent::TabWillClose {
                    tab: moved_desktop_id,
                },
                EngineEvent::TabRemoved {
                    window: dest_desktop_win,
                    tab: moved_desktop_id,
                },
            ],
            "moved tab close events must be exact ordered [TabWillClose, TabRemoved(dest)]: all={:?}",
            harness.last_desktop_events
        );
        prop_assert_eq!(
            harness.host.pending_navigation(&moved_key),
            Some(UrlKind::HttpsGamma.as_url().to_owned())
        );
        let stale_commit = harness.apply(LifecycleOp::DeliverNavigationCommit { tab_pick: 0 });
        prop_assert!(stale_commit.is_ok(), "stale commit after close failed: {:?}", stale_commit.err());
        prop_assert_eq!(harness.host.pending_navigation(&moved_key), None);
        prop_assert!(
            !harness
                .last_desktop_events
                .iter()
                .any(|ev| ev.tab() == Some(moved_desktop_id)),
            "stale navigation after live close emitted events for closed tab: {:?}",
            harness.last_desktop_events
        );
        prop_assert_eq!(
            harness.desktop.tab_info(moved_desktop_id),
            Err(EngineError::UnknownTab(moved_desktop_id))
        );
    }

    #[test]
    fn desktop_tab_op_serialization_roundtrip_and_finite_numeric_payloads(
        ops in prop::collection::vec(arb_desktop_tab_op(), 1..=25),
        raw_tab_id in 1u64..10_000,
        raw_window_id in 1u64..10_000,
    ) {
        for op in ops {
            let verified = op.verify_wire_roundtrip();
            prop_assert!(verified.is_ok(), "op roundtrip failed for {op:?}: {:?}", verified.err());
        }

        let tab_id = EngineTabId::from_raw(raw_tab_id).unwrap();
        let window_id = EngineWindowId::from_raw(raw_window_id).unwrap();
        let tab_actions = [
            TabAction::Discard,
            TabAction::UnloadKeepingHistory,
            TabAction::ShareThisTabInsteadFor { capturer: tab_id },
            TabAction::OpenPopupWindow {
                home: window_id,
                opener: Some(tab_id),
            },
        ];
        for action in tab_actions {
            let val = serde_json::to_value(&action).unwrap();
            prop_assert!(
                val.get("op").and_then(Value::as_str).is_some_and(|name| !name.is_empty()),
                "TabAction missing op name: {val}"
            );
            prop_assert!(assert_json_numbers_finite(&val, "tabAction").is_ok());
            let decoded: TabAction = serde_json::from_value(val).unwrap();
            prop_assert_eq!(decoded, action);
        }

        let win_commands = [
            WindowCommand::ActivateTab { tab: tab_id },
            WindowCommand::PlaceTab {
                tab: tab_id,
                index: 0,
                pinned: false,
            },
            WindowCommand::ShowInactive,
        ];
        for command in win_commands {
            let val = serde_json::to_value(&command).unwrap();
            prop_assert!(
                val.get("op").and_then(Value::as_str).is_some_and(|name| !name.is_empty()),
                "WindowCommand missing op name: {val}"
            );
            prop_assert!(assert_json_numbers_finite(&val, "windowCommand").is_ok());
            let decoded: WindowCommand = serde_json::from_value(val).unwrap();
            prop_assert_eq!(decoded, command);
        }

        for invalid_zoom in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -1.0] {
            let validation = TabCommand::SetZoom { factor: invalid_zoom }.validate();
            prop_assert!(
                validation.is_err(),
                "invalid zoom {invalid_zoom} unexpectedly passed validation"
            );
        }
    }

    #[test]
    fn container_tab_blank_and_early_commit_interleavings_preserve_isolation_and_features(
        container in arb_container_slot(),
        ad_block in any::<bool>(),
        strict in any::<bool>(),
        muted in any::<bool>(),
        raw_zoom in arb_raw_zoom(),
        pre_commit_script_frame in any::<bool>(),
        blank_navs in prop::collection::vec(
            prop_oneof![
                Just(UrlKind::BareAboutBlank),
                Just(UrlKind::AboutBlankWithQuery),
                Just(UrlKind::AboutBlankWithFragment),
            ],
            0..=3,
        ),
        final_url in prop_oneof![
            Just(UrlKind::HttpsAlpha),
            Just(UrlKind::HttpsBeta),
            Just(UrlKind::HttpsGamma),
        ],
    ) {
        let mut harness = LifecycleHarness::new();
        let steps = [
            LifecycleOp::CreateTab {
                container: Some(container),
                blank: true,
                foreground: true,
                window: WindowSlot::Primary,
                defer_create: false,
            },
            LifecycleOp::ApplyFeatureState {
                tab_pick: 0,
                ad_block,
                container_isolation_strict: strict,
                pre_commit_script_frame,
            },
            LifecycleOp::SetMuted { tab_pick: 0, muted },
            LifecycleOp::SetZoom {
                tab_pick: 0,
                raw_zoom,
            },
        ];
        for step in steps {
            let outcome = harness.apply(step);
            prop_assert!(outcome.is_ok(), "setup step failed: {:?}", outcome.err());
        }

        let expected_zoom = clamp_zoom(raw_zoom);
        let expected_partition = StoragePartition::Container(container.as_id().to_owned());
        let expected_child_frames = usize::from(pre_commit_script_frame);
        let tab_key = harness.tabs[0].key.clone();
        let desktop_id = harness.tabs[0].desktop_id;
        let mock_id = harness.tabs[0].mock_id;

        {
            let host_state = harness.host.state.lock();
            let host_tab = &host_state.tabs_by_key[&tab_key];
            prop_assert_eq!(&host_tab.partition, &expected_partition);
            prop_assert_eq!(host_tab.feature_state.ad_block, AdBlockMode::from_bool(ad_block));
            prop_assert_eq!(
                host_tab.feature_state.container_isolation,
                ContainerIsolation::from_bool(strict)
            );
            prop_assert_eq!(host_tab.feature_state.muted, muted);
            prop_assert!((host_tab.feature_state.zoom_factor - expected_zoom).abs() <= 1e-9);
            prop_assert_eq!(
                host_tab.feature_state.child_frames_created_before_commit,
                expected_child_frames
            );
            prop_assert_eq!(host_tab.feature_state_updates, 1);
            prop_assert_eq!(host_tab.committed_documents, 0);
        }
        let pre_desktop_info = harness.desktop.tab_info(desktop_id).unwrap();
        let pre_mock_info = harness.mock.tab_info(mock_id).unwrap();
        prop_assert_eq!(pre_desktop_info.committed_document_count, 0);
        prop_assert_eq!(pre_desktop_info.muted, muted);
        prop_assert_eq!(pre_mock_info.muted, muted);
        prop_assert!((pre_desktop_info.zoom_factor - expected_zoom).abs() <= 1e-9);
        prop_assert!((pre_mock_info.zoom_factor - expected_zoom).abs() <= 1e-9);

        for blank_url in blank_navs {
            let req = harness.apply(LifecycleOp::RequestNavigation {
                tab_pick: 0,
                url_kind: blank_url,
            });
            prop_assert!(req.is_ok(), "blank request failed: {:?}", req.err());
            let deliver = harness.apply(LifecycleOp::DeliverNavigationCommit { tab_pick: 0 });
            prop_assert!(deliver.is_ok(), "blank deliver failed: {:?}", deliver.err());
            prop_assert_eq!(harness.tabs[0].commit_phase, CommitPhase::NeverCommitted);
            let blank_info = harness.desktop.tab_info(desktop_id).unwrap();
            prop_assert_eq!(blank_info.committed_document_count, 0);
            prop_assert_eq!(blank_info.committed_origin, None);
            let saw_blank_commit = harness.last_desktop_events.iter().any(|ev| {
                matches!(ev, EngineEvent::DocumentCommitted { tab } if *tab == desktop_id)
            });
            prop_assert!(
                !saw_blank_commit,
                "blank navigation unexpectedly emitted DocumentCommitted: {:?}",
                harness.last_desktop_events
            );
        }

        let final_req = harness.apply(LifecycleOp::RequestNavigation {
            tab_pick: 0,
            url_kind: final_url,
        });
        prop_assert!(final_req.is_ok(), "final request failed: {:?}", final_req.err());
        let final_deliver = harness.apply(LifecycleOp::DeliverNavigationCommit { tab_pick: 0 });
        prop_assert!(final_deliver.is_ok(), "final deliver failed: {:?}", final_deliver.err());

        prop_assert!(harness.tabs[0].commit_phase.has_committed());
        let saw_final_commit = harness.last_desktop_events.iter().any(|ev| {
            matches!(ev, EngineEvent::DocumentCommitted { tab } if *tab == desktop_id)
        });
        prop_assert!(
            saw_final_commit,
            "HTTPS navigation did not emit DocumentCommitted: {:?}",
            harness.last_desktop_events
        );
        {
            let host_state = harness.host.state.lock();
            let host_tab = &host_state.tabs_by_key[&tab_key];
            prop_assert_eq!(&host_tab.partition, &expected_partition);
            prop_assert_eq!(host_tab.feature_state.ad_block, AdBlockMode::from_bool(ad_block));
            prop_assert_eq!(
                host_tab.feature_state.container_isolation,
                ContainerIsolation::from_bool(strict)
            );
            prop_assert_eq!(host_tab.feature_state.muted, muted);
            prop_assert!((host_tab.feature_state.zoom_factor - expected_zoom).abs() <= 1e-9);
            prop_assert_eq!(
                host_tab.feature_state.child_frames_created_before_commit,
                expected_child_frames
            );
            prop_assert_eq!(host_tab.committed_documents, 1);
        }
        let post_desktop_info = harness.desktop.tab_info(desktop_id).unwrap();
        let post_mock_info = harness.mock.tab_info(mock_id).unwrap();
        prop_assert_eq!(post_desktop_info.committed_url, final_url.as_url());
        prop_assert_eq!(post_desktop_info.committed_document_count, 1);
        prop_assert_eq!(post_desktop_info.muted, muted);
        prop_assert_eq!(post_mock_info.muted, muted);
        prop_assert!((post_desktop_info.zoom_factor - expected_zoom).abs() <= 1e-9);
        prop_assert!((post_mock_info.zoom_factor - expected_zoom).abs() <= 1e-9);
    }

    #[test]
    fn partition_delete_and_clear_interleavings_never_clear_obliterating_partitions(
        target in arb_container_slot(),
        other_offset in 1usize..4,
        kinds in arb_browsing_data_kinds(),
        origin in prop_oneof![
            2 => Just(Some("https://alpha.test".to_owned())),
            1 => Just(Some("https://beta.test".to_owned())),
            1 => Just(None),
        ],
        interleaved_clears in 1usize..=5,
        profile_wide_clear in any::<bool>(),
        use_non_default_profile in any::<bool>(),
        completion_order in arb_delete_completion_order(),
    ) {
        let other = ContainerSlot::ALL[(target.index() + other_offset) % ContainerSlot::ALL.len()];
        prop_assert_ne!(target, other);

        let mut harness = LifecycleHarness::with_profile(
            use_non_default_profile.then_some("Profile work"),
        );
        let expected_profile = harness.desktop_profile_wire.clone();
        let defer_target_create = !matches!(completion_order, DeleteCompletionOrder::InlineCreate);
        let setup_steps = [
            LifecycleOp::CreateTab {
                container: Some(target),
                blank: true,
                foreground: false,
                window: WindowSlot::Primary,
                defer_create: defer_target_create,
            },
            LifecycleOp::CreateTab {
                container: Some(other),
                blank: false,
                foreground: true,
                window: WindowSlot::Secondary,
                defer_create: false,
            },
            LifecycleOp::BeginDeletePartition { container: target },
        ];
        for step in setup_steps {
            let outcome = harness.apply(step);
            prop_assert!(outcome.is_ok(), "delete setup failed: {:?}", outcome.err());
        }

        let expected_kinds = if kinds.is_empty() {
            vec![BrowsingDataKind::SiteData]
        } else {
            kinds.clone()
        };
        let touches_containers = expected_kinds
            .iter()
            .copied()
            .any(kind_touches_container_partition);
        let supported_named_kinds = named_container_clear_kinds_supported(&expected_kinds);
        let expected_types_json = serde_json::to_value(&expected_kinds).unwrap();
        let expected_origin_json = match &origin {
            Some(value) => Value::String(value.clone()),
            None => Value::Null,
        };

        for clear_idx in 0..interleaved_clears {
            let (calls_before, skipped_before, executed_before) = {
                let state = harness.host.state.lock();
                (
                    state.calls.len(),
                    state.skipped_clears.len(),
                    state.executed_clears.len(),
                )
            };
            let clear_target = if profile_wide_clear {
                None
            } else {
                Some(target)
            };
            let outcome = harness.apply(LifecycleOp::ClearPartitionData {
                container: clear_target,
                kinds: kinds.clone(),
                origin: origin.clone(),
            });
            prop_assert!(outcome.is_ok(), "interleaved clear #{clear_idx} failed: {:?}", outcome.err());

            let (new_calls, new_skipped, new_executed) = {
                let state = harness.host.state.lock();
                (
                    state.calls[calls_before..].to_vec(),
                    state.skipped_clears[skipped_before..].to_vec(),
                    state.executed_clears[executed_before..].to_vec(),
                )
            };
            if profile_wide_clear {
                let sent_profile_wide = new_calls.iter().any(|(verb, args, _)| {
                    verb == "profile.op"
                        && args.get("op").and_then(Value::as_str) == Some("clearBrowsingData")
                        && args.get("profile").and_then(Value::as_str)
                            == Some(expected_profile.as_str())
                        && args.get("types") == Some(&expected_types_json)
                });
                prop_assert!(
                    sent_profile_wide,
                    "profile-wide clear #{clear_idx} missing matching clearBrowsingData call: {new_calls:?}"
                );
                if touches_containers {
                    prop_assert!(
                        new_skipped
                            .iter()
                            .any(|(profile, id)| profile == &expected_profile && id == target.as_id()),
                        "profile-wide clear #{clear_idx} did not skip deleting partition {}: skipped={new_skipped:?}",
                        target.as_id()
                    );
                    prop_assert!(
                        !new_executed.iter().any(|rec| rec.container == target.as_id()),
                        "profile-wide clear #{clear_idx} cleared deleting partition {}: executed={new_executed:?}",
                        target.as_id()
                    );
                    prop_assert!(
                        new_executed.iter().any(|rec| {
                            rec.op == "clearBrowsingData"
                                && rec.profile == expected_profile
                                && rec.container == other.as_id()
                                && rec.types == expected_kinds
                                && rec.origin.is_none()
                        }),
                        "profile-wide clear #{clear_idx} did not clear active partition {} with matching profile and types: executed={new_executed:?}",
                        other.as_id()
                    );
                    prop_assert!(
                        !new_skipped.iter().any(|(_, id)| id == other.as_id()),
                        "profile-wide clear #{clear_idx} unexpectedly skipped active partition {}: skipped={new_skipped:?}",
                        other.as_id()
                    );
                } else {
                    prop_assert!(
                        new_skipped.is_empty(),
                        "non-container profile-wide clear #{clear_idx} unexpectedly recorded skips: skipped={new_skipped:?}"
                    );
                    prop_assert!(
                        new_executed.is_empty(),
                        "non-container profile-wide clear #{clear_idx} unexpectedly swept containers: executed={new_executed:?}"
                    );
                }
            } else {
                let sent_named = new_calls.iter().any(|(verb, args, _)| {
                    verb == "profile.op"
                        && args.get("op").and_then(Value::as_str) == Some("container_clear")
                        && args.get("profile").and_then(Value::as_str)
                            == Some(expected_profile.as_str())
                        && args.get("container").and_then(Value::as_str) == Some(target.as_id())
                        && args.get("types") == Some(&expected_types_json)
                        && args.get("origin") == Some(&expected_origin_json)
                });
                prop_assert!(
                    sent_named,
                    "named clear #{clear_idx} missing matching container_clear call: {new_calls:?}"
                );
                prop_assert!(
                    new_skipped.is_empty(),
                    "named clear #{clear_idx} on Linux must not model an obliteration skip: skipped={new_skipped:?}"
                );
                if supported_named_kinds {
                    prop_assert_eq!(
                        new_executed,
                        vec![RecordedClear {
                            op: "container_clear".to_owned(),
                            profile: expected_profile.clone(),
                            container: target.as_id().to_owned(),
                            types: expected_kinds.clone(),
                            origin: origin.clone(),
                        }]
                    );
                } else {
                    prop_assert!(
                        new_executed.is_empty(),
                        "unsupported named clear #{clear_idx} unexpectedly recorded execution: executed={new_executed:?}"
                    );
                }
            }
        }

        let target_key = harness.tabs[0].key.clone();
        let target_desktop_id = harness.tabs[0].desktop_id;
        match completion_order {
            DeleteCompletionOrder::InlineCreate => {
                let finish_outcome =
                    harness.apply(LifecycleOp::FinishDeletePartition { container: target });
                prop_assert!(
                    finish_outcome.is_ok(),
                    "finish delete failed: {:?}",
                    finish_outcome.err()
                );
            }
            DeleteCompletionOrder::DeferredCreateClosesFirst => {
                let settle_outcome =
                    harness.apply(LifecycleOp::CompleteCreate { tab_pick: 0 });
                prop_assert!(
                    settle_outcome.is_ok(),
                    "control deferred create close failed: {:?}",
                    settle_outcome.err()
                );
                prop_assert!(harness.host.state.lock().tabs_by_key[&target_key].closed);
                let finish_outcome =
                    harness.apply(LifecycleOp::FinishDeletePartition { container: target });
                prop_assert!(
                    finish_outcome.is_ok(),
                    "control finish delete after close failed: {:?}",
                    finish_outcome.err()
                );
            }
            DeleteCompletionOrder::DeleteFinishesWhileOpening => {
                let finish_outcome =
                    harness.apply(LifecycleOp::FinishDeletePartition { container: target });
                prop_assert!(
                    finish_outcome.is_ok(),
                    "early finish delete while opening failed: {:?}",
                    finish_outcome.err()
                );
                prop_assert_eq!(
                    harness.partitions.get(target.as_id()),
                    Some(&PartitionLifecycle::Deleted)
                );
                prop_assert!(!harness.host.state.lock().tabs_by_key[&target_key].closed);
                let settle_outcome =
                    harness.apply(LifecycleOp::CompleteCreate { tab_pick: 0 });
                prop_assert!(
                    settle_outcome.is_ok(),
                    "late create reply after early delete failed: {:?}",
                    settle_outcome.err()
                );
                prop_assert!(harness.host.state.lock().tabs_by_key[&target_key].closed);
                prop_assert_eq!(
                    harness.desktop.tab_info(target_desktop_id),
                    Err(EngineError::UnknownTab(target_desktop_id))
                );
            }
        }
        prop_assert_eq!(
            harness.partitions.get(target.as_id()),
            Some(&PartitionLifecycle::Deleted)
        );
        prop_assert!(
            harness
                .tabs
                .iter()
                .filter(|tab| !tab.liveness.is_closed())
                .all(|tab| tab.container.as_deref() != Some(target.as_id()))
        );
    }

    #[test]
    fn cross_window_sleep_wake_and_closed_tab_commands_remain_stable(
        container in prop::option::of(arb_container_slot()),
        raw_seconds in arb_raw_seconds(),
        large_seconds in 86_401.0f64..=500_000.0,
        target_window in arb_non_primary_window_slot(),
        close_immediate in any::<bool>(),
    ) {
        let intermediate_window = match target_window {
            WindowSlot::Secondary => WindowSlot::Tertiary,
            WindowSlot::Tertiary => WindowSlot::Secondary,
            WindowSlot::Primary => WindowSlot::Secondary,
        };
        prop_assert_ne!(intermediate_window, WindowSlot::Primary);
        prop_assert_ne!(target_window, WindowSlot::Primary);
        prop_assert_ne!(target_window, intermediate_window);

        let mut harness = LifecycleHarness::new();
        let pre_wake_steps = [
            LifecycleOp::CreateTab {
                container,
                blank: false,
                foreground: true,
                window: WindowSlot::Primary,
                defer_create: false,
            },
            LifecycleOp::CreateTab {
                container,
                blank: false,
                foreground: false,
                window: WindowSlot::Primary,
                defer_create: false,
            },
            LifecycleOp::SleepTab {
                tab_pick: 1,
                raw_seconds,
                shared_across_windows: true,
                defer_discard: true,
            },
            LifecycleOp::MoveToWindow {
                tab_pick: 1,
                target_window: intermediate_window,
            },
        ];
        for step in pre_wake_steps {
            let outcome = harness.apply(step);
            prop_assert!(outcome.is_ok(), "pre-wake step failed: {:?}", outcome.err());
        }
        prop_assert_eq!(harness.tabs[1].window, intermediate_window);
        prop_assert!(harness.assert_window_ownership(1, intermediate_window).is_ok());
        let retained_pending_sleep = matches!(
            harness.tabs[1].sleep_state,
            SleepState::SleepRequested {
                shared_across_windows: true
            }
        );
        prop_assert!(
            retained_pending_sleep,
            "background sleep request lost after move: {:?}",
            harness.tabs[1].sleep_state
        );

        let hidden_desktop_id = harness.tabs[1].desktop_id;
        let hidden_key = harness.tabs[1].key.clone();
        for invalid_seconds in [
            -0.001,
            -1.0,
            -60.0,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            let calls_before = harness.host.state.lock().calls.len();
            prop_assert!(matches!(
                harness.desktop.sleep_if_unused(hidden_desktop_id, invalid_seconds),
                Err(EngineError::BadArgument(_))
            ));
            prop_assert!(matches!(
                harness.desktop.sleep_if_hidden(hidden_desktop_id, invalid_seconds),
                Err(EngineError::BadArgument(_))
            ));
            prop_assert_eq!(harness.host.state.lock().calls.len(), calls_before);
        }
        let large_calls_before = harness.host.state.lock().calls.len();
        prop_assert_eq!(
            harness.desktop.sleep_if_hidden(hidden_desktop_id, large_seconds),
            Ok(Vec::new())
        );
        let forwarded_large_hidden = harness.host.state.lock().calls[large_calls_before..]
            .iter()
            .any(|(verb, args, _)| {
                verb == "tab.call"
                    && args.get("key").and_then(Value::as_str) == Some(hidden_key.as_str())
                    && args.get("method").and_then(Value::as_str) == Some("sleepIfHidden")
                    && args
                        .get("seconds")
                        .and_then(Value::as_f64)
                        .is_some_and(|v| (v - large_seconds).abs() <= 1e-9)
            });
        prop_assert!(
            forwarded_large_hidden,
            "sleep_if_hidden did not forward unclamped duration {large_seconds}"
        );

        let commit_sleep = harness.apply(LifecycleOp::SleepTab {
            tab_pick: 1,
            raw_seconds: large_seconds,
            shared_across_windows: false,
            defer_discard: false,
        });
        prop_assert!(commit_sleep.is_ok(), "commit sleep failed: {:?}", commit_sleep.err());
        let retained_shared_sleep = matches!(
            harness.tabs[1].sleep_state,
            SleepState::Sleeping {
                shared_across_windows: true
            }
        );
        prop_assert!(
            retained_shared_sleep,
            "earlier shared_across_windows flag lost on follow-up sleep commit: {:?}",
            harness.tabs[1].sleep_state
        );

        let move_discarded = harness.apply(LifecycleOp::MoveToWindow {
            tab_pick: 1,
            target_window,
        });
        prop_assert!(
            move_discarded.is_ok(),
            "moving discarded tab across windows failed: {:?}",
            move_discarded.err()
        );
        prop_assert_eq!(harness.tabs[1].window, target_window);
        prop_assert!(harness.assert_window_ownership(1, target_window).is_ok());

        let desktop_id = harness.tabs[1].desktop_id;
        let mock_id = harness.tabs[1].mock_id;
        let tab_key = harness.tabs[1].key.clone();
        prop_assert!(harness.desktop.tab_info(desktop_id).unwrap().discarded);
        prop_assert!(harness.mock.tab_info(mock_id).unwrap().discarded);
        prop_assert!(harness.host.state.lock().tabs_by_key[&tab_key].discarded);

        let wake_outcome = harness.apply(LifecycleOp::WakeTab {
            tab_pick: 1,
            with_pending_switch: true,
        });
        prop_assert!(wake_outcome.is_ok(), "wake failed: {:?}", wake_outcome.err());
        prop_assert_eq!(harness.tabs[1].sleep_state, SleepState::Awake);
        let desktop_target_win = harness.desktop_windows[target_window.index()];
        let mock_target_win = harness.mock_windows[target_window.index()];
        prop_assert!(!harness.desktop.tab_info(desktop_id).unwrap().discarded);
        prop_assert!(!harness.mock.tab_info(mock_id).unwrap().discarded);
        {
            let host_state = harness.host.state.lock();
            let host_tab = &host_state.tabs_by_key[&tab_key];
            prop_assert!(!host_tab.discarded);
            prop_assert!(host_tab.shown);
            prop_assert_eq!(host_tab.window, target_window.native_u64());
        }
        prop_assert_eq!(harness.mock.active_tab(mock_target_win), Some(mock_id));
        let desktop_woke_event = harness.last_desktop_events.iter().any(|ev| {
            matches!(
                ev,
                EngineEvent::DiscardedChanged {
                    tab,
                    discarded: false,
                    ..
                } if *tab == desktop_id
            )
        });
        prop_assert!(
            desktop_woke_event,
            "expected desktop DiscardedChanged(false), events={:?}",
            harness.last_desktop_events
        );
        let desktop_activated_event = harness.last_desktop_events.iter().any(|ev| {
            matches!(
                ev,
                EngineEvent::TabActivated { window, tab }
                    if *window == desktop_target_win && *tab == desktop_id
            )
        });
        prop_assert!(
            desktop_activated_event,
            "expected desktop TabActivated in target window, events={:?}",
            harness.last_desktop_events
        );
        let mock_woke_event = harness.last_mock_events.iter().any(|ev| {
            matches!(
                ev,
                EngineEvent::DiscardedChanged {
                    tab,
                    discarded: false,
                    ..
                } if *tab == mock_id
            )
        });
        prop_assert!(
            mock_woke_event,
            "expected mock DiscardedChanged(false), events={:?}",
            harness.last_mock_events
        );
        let mock_activated_event = harness.last_mock_events.iter().any(|ev| {
            matches!(
                ev,
                EngineEvent::TabActivated { window, tab }
                    if *window == mock_target_win && *tab == mock_id
            )
        });
        prop_assert!(
            mock_activated_event,
            "expected mock TabActivated in target window, events={:?}",
            harness.last_mock_events
        );

        let close_outcome = harness.apply(LifecycleOp::CloseTab {
            tab_pick: 1,
            immediate: close_immediate,
        });
        prop_assert!(close_outcome.is_ok(), "close failed: {:?}", close_outcome.err());
        for stale_op in [
            LifecycleOp::SetMuted {
                tab_pick: 1,
                muted: true,
            },
            LifecycleOp::SetZoom {
                tab_pick: 1,
                raw_zoom: 1.5,
            },
            LifecycleOp::RequestNavigation {
                tab_pick: 1,
                url_kind: UrlKind::HttpsBeta,
            },
            LifecycleOp::SleepTab {
                tab_pick: 1,
                raw_seconds: 60.0,
                shared_across_windows: true,
                defer_discard: false,
            },
            LifecycleOp::WakeTab {
                tab_pick: 1,
                with_pending_switch: true,
            },
            LifecycleOp::MoveToWindow {
                tab_pick: 1,
                target_window: WindowSlot::Primary,
            },
            LifecycleOp::CloseTab {
                tab_pick: 1,
                immediate: true,
            },
        ] {
            let outcome = harness.apply(stale_op);
            prop_assert!(outcome.is_ok(), "stale closed-tab op failed: {:?}", outcome.err());
        }
    }
}

#[test]
fn negative_sanity_partition_isolation_violation_trips_invariant() {
    let mut harness = LifecycleHarness::new();
    harness
        .apply(LifecycleOp::CreateTab {
            container: Some(ContainerSlot::Work),
            blank: true,
            foreground: true,
            window: WindowSlot::Primary,
            defer_create: false,
        })
        .expect("initial container blank tab is valid");

    let key = harness.tabs[0].key.clone();
    harness
        .host
        .state
        .lock()
        .tabs_by_key
        .get_mut(&key)
        .expect("host tab exists")
        .partition = StoragePartition::Default;

    let error = harness
        .check_invariants()
        .expect_err("leaking container tab to Default partition must trip invariant");
    assert!(
        error.contains("partition-isolation"),
        "unexpected error: {error}"
    );
}

#[test]
fn negative_sanity_clear_during_delete_trips_invariant() {
    let mut profile_wide_harness = LifecycleHarness::new();
    profile_wide_harness
        .apply(LifecycleOp::CreateTab {
            container: Some(ContainerSlot::Banking),
            blank: false,
            foreground: true,
            window: WindowSlot::Primary,
            defer_create: false,
        })
        .expect("create container tab");
    profile_wide_harness
        .apply(LifecycleOp::BeginDeletePartition {
            container: ContainerSlot::Banking,
        })
        .expect("begin delete partition");
    profile_wide_harness.host.state.lock().clear_policy = ClearPolicy::AllowObliterating;

    let profile_wide_error = profile_wide_harness
        .apply(LifecycleOp::ClearPartitionData {
            container: None,
            kinds: vec![BrowsingDataKind::SiteData],
            origin: None,
        })
        .expect_err("profile-wide clear of an obliterating partition must trip invariant");
    assert!(
        profile_wide_error.contains("clear-during-delete"),
        "unexpected error: {profile_wide_error}"
    );
}

#[test]
fn named_clear_on_obliterating_container_routes_only_to_target_with_filters() {
    let mut harness = LifecycleHarness::new();
    harness
        .apply(LifecycleOp::CreateTab {
            container: Some(ContainerSlot::Work),
            blank: true,
            foreground: false,
            window: WindowSlot::Primary,
            defer_create: false,
        })
        .expect("create work tab");
    harness
        .apply(LifecycleOp::CreateTab {
            container: Some(ContainerSlot::Personal),
            blank: false,
            foreground: true,
            window: WindowSlot::Secondary,
            defer_create: false,
        })
        .expect("create personal tab");
    harness
        .apply(LifecycleOp::BeginDeletePartition {
            container: ContainerSlot::Work,
        })
        .expect("begin deleting work");

    let (skipped_before, executed_before) = {
        let state = harness.host.state.lock();
        (state.skipped_clears.len(), state.executed_clears.len())
    };
    let kinds = vec![BrowsingDataKind::SiteData, BrowsingDataKind::Cache];
    let origin = Some("https://alpha.test".to_owned());
    harness
        .apply(LifecycleOp::ClearPartitionData {
            container: Some(ContainerSlot::Work),
            kinds: kinds.clone(),
            origin: origin.clone(),
        })
        .expect("named clear on work should route through container_clear");

    let state = harness.host.state.lock();
    assert!(
        state.skipped_clears[skipped_before..].is_empty(),
        "named clear on Linux must not report a skip: {:?}",
        &state.skipped_clears[skipped_before..]
    );
    assert_eq!(
        state.executed_clears[executed_before..],
        [RecordedClear {
            op: "container_clear".to_owned(),
            profile: String::new(),
            container: ContainerSlot::Work.as_id().to_owned(),
            types: kinds,
            origin,
        }]
    );
}

#[test]
fn named_clear_rejects_unsupported_kinds_without_recording_execution() {
    let mut harness = LifecycleHarness::new();
    harness
        .apply(LifecycleOp::CreateTab {
            container: Some(ContainerSlot::Work),
            blank: true,
            foreground: false,
            window: WindowSlot::Primary,
            defer_create: false,
        })
        .expect("create work tab");

    for unsupported in [
        vec![BrowsingDataKind::History],
        vec![BrowsingDataKind::Downloads],
        vec![BrowsingDataKind::SiteData, BrowsingDataKind::History],
    ] {
        let (calls_before, skipped_before, executed_before) = {
            let state = harness.host.state.lock();
            (
                state.calls.len(),
                state.skipped_clears.len(),
                state.executed_clears.len(),
            )
        };
        let outcome = block_on(harness.desktop.clear_container(
            harness.desktop_profile,
            ContainerSlot::Work.as_id(),
            &unsupported,
            None,
            None,
        ));
        assert!(
            outcome.is_err(),
            "named clear unexpectedly succeeded for unsupported kinds {unsupported:?}"
        );
        let expected_types = serde_json::to_value(&unsupported).unwrap();
        let state = harness.host.state.lock();
        assert!(
            state.calls[calls_before..].iter().any(|(verb, args, _)| {
                verb == "profile.op"
                    && args.get("op").and_then(Value::as_str) == Some("container_clear")
                    && args.get("profile").and_then(Value::as_str) == Some("")
                    && args.get("container").and_then(Value::as_str)
                        == Some(ContainerSlot::Work.as_id())
                    && args.get("types") == Some(&expected_types)
            }),
            "expected container_clear wire call for {unsupported:?}: {:?}",
            &state.calls[calls_before..]
        );
        assert!(
            state.skipped_clears[skipped_before..].is_empty(),
            "unsupported named clear recorded skips: {:?}",
            &state.skipped_clears[skipped_before..]
        );
        assert!(
            state.executed_clears[executed_before..].is_empty(),
            "unsupported named clear recorded execution for {unsupported:?}: {:?}",
            &state.executed_clears[executed_before..]
        );
    }
}

#[test]
fn profile_wide_history_and_downloads_clears_skip_container_sweep() {
    let mut harness = LifecycleHarness::new();
    harness
        .apply(LifecycleOp::CreateTab {
            container: Some(ContainerSlot::Work),
            blank: true,
            foreground: false,
            window: WindowSlot::Primary,
            defer_create: false,
        })
        .expect("create work tab");
    harness
        .apply(LifecycleOp::CreateTab {
            container: Some(ContainerSlot::Personal),
            blank: false,
            foreground: true,
            window: WindowSlot::Secondary,
            defer_create: false,
        })
        .expect("create personal tab");
    harness
        .apply(LifecycleOp::BeginDeletePartition {
            container: ContainerSlot::Work,
        })
        .expect("begin deleting work");

    for non_container_kinds in [
        vec![BrowsingDataKind::History],
        vec![BrowsingDataKind::Downloads],
        vec![BrowsingDataKind::History, BrowsingDataKind::Downloads],
    ] {
        let (calls_before, skipped_before, executed_before) = {
            let state = harness.host.state.lock();
            (
                state.calls.len(),
                state.skipped_clears.len(),
                state.executed_clears.len(),
            )
        };
        harness
            .apply(LifecycleOp::ClearPartitionData {
                container: None,
                kinds: non_container_kinds.clone(),
                origin: None,
            })
            .expect("non-container profile-wide clear succeeds");
        let expected_types = serde_json::to_value(&non_container_kinds).unwrap();
        let state = harness.host.state.lock();
        assert!(state.calls[calls_before..].iter().any(|(verb, args, _)| {
            verb == "profile.op"
                && args.get("op").and_then(Value::as_str) == Some("clearBrowsingData")
                && args.get("profile").and_then(Value::as_str) == Some("")
                && args.get("types") == Some(&expected_types)
        }));
        assert!(state.skipped_clears[skipped_before..].is_empty());
        assert!(state.executed_clears[executed_before..].is_empty());
    }

    for container_kinds in [
        vec![BrowsingDataKind::SiteData],
        vec![BrowsingDataKind::Cache],
    ] {
        let (skipped_before, executed_before) = {
            let state = harness.host.state.lock();
            (state.skipped_clears.len(), state.executed_clears.len())
        };
        harness
            .apply(LifecycleOp::ClearPartitionData {
                container: None,
                kinds: container_kinds.clone(),
                origin: None,
            })
            .expect("container-touching profile-wide clear succeeds");
        let state = harness.host.state.lock();
        assert_eq!(
            state.skipped_clears[skipped_before..],
            [(String::new(), ContainerSlot::Work.as_id().to_owned())]
        );
        assert_eq!(
            state.executed_clears[executed_before..],
            [RecordedClear {
                op: "clearBrowsingData".to_owned(),
                profile: String::new(),
                container: ContainerSlot::Personal.as_id().to_owned(),
                types: container_kinds,
                origin: None,
            }]
        );
    }
}

#[test]
fn clear_requests_carry_non_default_profile_and_isolate_from_default_profile() {
    let harness = LifecycleHarness::new();
    let secondary_profile =
        block_on(harness.desktop.load_profile("Profile work")).expect("load non-default profile");
    let expected_wire_profile = wire_profile_name("Profile work").to_owned();
    assert_eq!(expected_wire_profile, "work");

    let primary_win = harness.desktop_windows[WindowSlot::Primary.index()];
    for (profile, container) in [
        (harness.desktop_profile, ContainerSlot::Work),
        (harness.desktop_profile, ContainerSlot::Personal),
        (secondary_profile, ContainerSlot::Work),
        (secondary_profile, ContainerSlot::Personal),
    ] {
        harness
            .desktop
            .open_tab(
                primary_win,
                OpenTab {
                    url: UrlKind::HttpsAlpha.as_url().to_owned(),
                    profile,
                    foreground: false,
                    container: Some(container.as_id().to_owned()),
                },
            )
            .expect("open container tab");
    }

    let mut delete_reply = harness
        .desktop
        .delete_container(secondary_profile, ContainerSlot::Work.as_id());
    assert!(delete_reply.try_take().is_none());

    let named_kinds = vec![BrowsingDataKind::SiteData, BrowsingDataKind::Cache];
    let origin = Some("https://alpha.test".to_owned());
    let (calls_before, skipped_before, executed_before) = {
        let state = harness.host.state.lock();
        (
            state.calls.len(),
            state.skipped_clears.len(),
            state.executed_clears.len(),
        )
    };
    block_on(harness.desktop.clear_container(
        secondary_profile,
        ContainerSlot::Work.as_id(),
        &named_kinds,
        None,
        origin.as_deref(),
    ))
    .expect("named clear on non-default profile");
    {
        let expected_types = serde_json::to_value(&named_kinds).unwrap();
        let state = harness.host.state.lock();
        assert!(state.calls[calls_before..].iter().any(|(verb, args, _)| {
            verb == "profile.op"
                && args.get("op").and_then(Value::as_str) == Some("container_clear")
                && args.get("profile").and_then(Value::as_str)
                    == Some(expected_wire_profile.as_str())
                && args.get("container").and_then(Value::as_str)
                    == Some(ContainerSlot::Work.as_id())
                && args.get("types") == Some(&expected_types)
                && args.get("origin").and_then(Value::as_str) == origin.as_deref()
        }));
        assert!(state.skipped_clears[skipped_before..].is_empty());
        assert_eq!(
            state.executed_clears[executed_before..],
            [RecordedClear {
                op: "container_clear".to_owned(),
                profile: expected_wire_profile.clone(),
                container: ContainerSlot::Work.as_id().to_owned(),
                types: named_kinds,
                origin,
            }]
        );
    }

    let sweep_kinds = vec![BrowsingDataKind::SiteData];
    let (calls_before, skipped_before, executed_before) = {
        let state = harness.host.state.lock();
        (
            state.calls.len(),
            state.skipped_clears.len(),
            state.executed_clears.len(),
        )
    };
    block_on(
        harness
            .desktop
            .clear_browsing_data(secondary_profile, &sweep_kinds, None),
    )
    .expect("profile-wide clear on non-default profile");
    {
        let expected_types = serde_json::to_value(&sweep_kinds).unwrap();
        let state = harness.host.state.lock();
        assert!(state.calls[calls_before..].iter().any(|(verb, args, _)| {
            verb == "profile.op"
                && args.get("op").and_then(Value::as_str) == Some("clearBrowsingData")
                && args.get("profile").and_then(Value::as_str)
                    == Some(expected_wire_profile.as_str())
                && args.get("types") == Some(&expected_types)
        }));
        assert_eq!(
            state.skipped_clears[skipped_before..],
            [(
                expected_wire_profile.clone(),
                ContainerSlot::Work.as_id().to_owned()
            )]
        );
        assert_eq!(
            state.executed_clears[executed_before..],
            [RecordedClear {
                op: "clearBrowsingData".to_owned(),
                profile: expected_wire_profile.clone(),
                container: ContainerSlot::Personal.as_id().to_owned(),
                types: sweep_kinds,
                origin: None,
            }]
        );
    }

    assert_eq!(
        harness
            .host
            .finish_pending_deletes(&expected_wire_profile, ContainerSlot::Work.as_id()),
        1
    );
    assert_eq!(delete_reply.try_take(), Some(Ok(())));
}

#[test]
fn dropping_engine_with_pending_deferred_create_releases_host() {
    let host = Arc::new(LifecycleHost::default());
    {
        let desktop = DesktopEngine::new(LifecycleTransport(host.clone()))
            .expect("desktop engine initializes");
        desktop.run_with_args(&[]).expect("desktop engine starts");
        let profile = desktop.default_profile().expect("default profile");
        let window = desktop
            .attach_app_window(WindowSlot::Primary.native_handle(), Some(DEFAULT_FRAME))
            .expect("primary window");
        host.set_next_create_mode(CreateMode::Deferred);
        let _tab = desktop
            .open_tab(
                window,
                OpenTab {
                    url: UrlKind::HttpsAlpha.as_url().to_owned(),
                    profile,
                    foreground: true,
                    container: Some(ContainerSlot::Work.as_id().to_owned()),
                },
            )
            .expect("open deferred tab");
        assert_eq!(host.state.lock().pending_creates.len(), 1);
    }
    assert_eq!(Arc::strong_count(&host), 1);
    assert!(host.state.lock().pending_creates.is_empty());
    assert!(host.state.lock().sink.is_none());
}

#[test]
fn container_delete_supports_early_completion_while_opening_and_post_close_control() {
    let mut control = LifecycleHarness::new();
    control
        .apply(LifecycleOp::CreateTab {
            container: Some(ContainerSlot::Work),
            blank: false,
            foreground: true,
            window: WindowSlot::Primary,
            defer_create: true,
        })
        .expect("control deferred work create");
    control
        .apply(LifecycleOp::BeginDeletePartition {
            container: ContainerSlot::Work,
        })
        .expect("control begin delete work while opening");
    control
        .apply(LifecycleOp::CompleteCreate { tab_pick: 0 })
        .expect("control settle deferred create and close host tab");
    control
        .apply(LifecycleOp::FinishDeletePartition {
            container: ContainerSlot::Work,
        })
        .expect("control finish delete succeeds after host tab is closed");
    assert_eq!(
        control.partitions.get(ContainerSlot::Work.as_id()),
        Some(&PartitionLifecycle::Deleted)
    );

    let mut early = LifecycleHarness::new();
    early
        .apply(LifecycleOp::CreateTab {
            container: Some(ContainerSlot::Work),
            blank: false,
            foreground: true,
            window: WindowSlot::Primary,
            defer_create: true,
        })
        .expect("early deferred work create");
    early
        .apply(LifecycleOp::BeginDeletePartition {
            container: ContainerSlot::Work,
        })
        .expect("early begin delete work while opening");

    let opening_key = early.tabs[0].key.clone();
    let opening_desktop_id = early.tabs[0].desktop_id;
    assert!(!early.host.state.lock().tabs_by_key[&opening_key].closed);

    early
        .apply(LifecycleOp::FinishDeletePartition {
            container: ContainerSlot::Work,
        })
        .expect("delete completion succeeds while opening tab still holds partition");
    assert_eq!(
        early.partitions.get(ContainerSlot::Work.as_id()),
        Some(&PartitionLifecycle::Deleted)
    );
    assert!(!early.host.state.lock().tabs_by_key[&opening_key].closed);

    early
        .apply(LifecycleOp::CompleteCreate { tab_pick: 0 })
        .expect("late create reply after early delete closes host tab cleanly");
    assert!(early.host.state.lock().tabs_by_key[&opening_key].closed);
    assert_eq!(
        early.desktop.tab_info(opening_desktop_id),
        Err(EngineError::UnknownTab(opening_desktop_id))
    );
    assert_eq!(
        early
            .last_desktop_events
            .iter()
            .filter(|ev| ev.tab() == Some(opening_desktop_id))
            .cloned()
            .collect::<Vec<_>>(),
        vec![EngineEvent::TabWillClose {
            tab: opening_desktop_id,
        }]
    );

    let direct = LifecycleHarness::new();
    direct.host.set_next_create_mode(CreateMode::Deferred);
    let _unclosed_opening = direct
        .desktop
        .open_tab(
            direct.desktop_windows[WindowSlot::Primary.index()],
            OpenTab {
                url: UrlKind::HttpsAlpha.as_url().to_owned(),
                profile: direct.desktop_profile,
                foreground: true,
                container: Some(ContainerSlot::Work.as_id().to_owned()),
            },
        )
        .expect("open deferred tab without close request");
    let mut direct_delete = direct
        .desktop
        .delete_container(direct.desktop_profile, ContainerSlot::Work.as_id());
    assert!(direct_delete.try_take().is_none());
    assert_eq!(
        direct
            .host
            .finish_pending_deletes(&direct.desktop_profile_wire, ContainerSlot::Work.as_id()),
        1
    );
    assert_eq!(direct_delete.try_take(), Some(Ok(())));
}

#[test]
fn negative_sanity_opening_tab_partition_leak_trips_invariant() {
    let mut harness = LifecycleHarness::new();
    harness
        .apply(LifecycleOp::CreateTab {
            container: Some(ContainerSlot::Work),
            blank: true,
            foreground: true,
            window: WindowSlot::Primary,
            defer_create: true,
        })
        .expect("deferred work create");

    let key = harness.tabs[0].key.clone();
    harness
        .host
        .state
        .lock()
        .tabs_by_key
        .get_mut(&key)
        .expect("opening host tab exists")
        .partition = StoragePartition::Default;

    let error = harness
        .check_invariants()
        .expect_err("leaking opening container tab to Default partition must trip invariant");
    assert!(
        error.contains("partition-isolation"),
        "unexpected error: {error}"
    );
}

#[test]
fn sleep_if_unused_accepts_large_duration_and_rejects_invalid_durations() {
    let mut harness = LifecycleHarness::new();
    harness
        .apply(LifecycleOp::CreateTab {
            container: Some(ContainerSlot::Work),
            blank: false,
            foreground: false,
            window: WindowSlot::Primary,
            defer_create: false,
        })
        .expect("create hidden tab");

    let desktop_id = harness.tabs[0].desktop_id;
    let key = harness.tabs[0].key.clone();
    for invalid in [-0.001, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let calls_before = harness.host.state.lock().calls.len();
        assert!(matches!(
            harness.desktop.sleep_if_unused(desktop_id, invalid),
            Err(EngineError::BadArgument(_))
        ));
        assert_eq!(harness.host.state.lock().calls.len(), calls_before);
    }

    let large_seconds = 100_000.0;
    let calls_before = harness.host.state.lock().calls.len();
    assert_eq!(
        harness.desktop.sleep_if_unused(desktop_id, large_seconds),
        Ok(Vec::new())
    );
    let forwarded =
        harness.host.state.lock().calls[calls_before..]
            .iter()
            .any(|(verb, args, _)| {
                verb == "tab.op"
                    && args.get("key").and_then(Value::as_str) == Some(key.as_str())
                    && args.get("op").and_then(Value::as_str) == Some("sleepIfUnused")
                    && args
                        .get("seconds")
                        .and_then(Value::as_f64)
                        .is_some_and(|v| (v - large_seconds).abs() <= 1e-9)
            });
    assert!(
        forwarded,
        "sleep_if_unused did not forward unclamped duration {large_seconds}"
    );
}

#[test]
fn negative_sanity_live_tab_referencing_deleted_partition_trips_invariant() {
    let mut harness = LifecycleHarness::new();
    harness
        .apply(LifecycleOp::CreateTab {
            container: Some(ContainerSlot::Personal),
            blank: false,
            foreground: true,
            window: WindowSlot::Primary,
            defer_create: false,
        })
        .expect("create container tab");

    harness.partitions.insert(
        ContainerSlot::Personal.as_id().to_owned(),
        PartitionLifecycle::Deleted,
    );

    let error = harness
        .check_invariants()
        .expect_err("live tab referencing a deleted partition must trip invariant");
    assert!(
        error.contains("partition-lifecycle"),
        "unexpected error: {error}"
    );
}

#[test]
fn negative_sanity_dropped_pre_commit_feature_state_trips_invariant() {
    let mut harness = LifecycleHarness::new();
    harness
        .apply(LifecycleOp::CreateTab {
            container: Some(ContainerSlot::Work),
            blank: true,
            foreground: true,
            window: WindowSlot::Primary,
            defer_create: false,
        })
        .expect("create blank container tab");
    harness
        .apply(LifecycleOp::ApplyFeatureState {
            tab_pick: 0,
            ad_block: false,
            container_isolation_strict: true,
            pre_commit_script_frame: true,
        })
        .expect("apply pre-commit feature state");
    harness
        .apply(LifecycleOp::RequestNavigation {
            tab_pick: 0,
            url_kind: UrlKind::HttpsAlpha,
        })
        .expect("request first navigation");
    harness
        .apply(LifecycleOp::DeliverNavigationCommit { tab_pick: 0 })
        .expect("commit first navigation");

    let key = harness.tabs[0].key.clone();
    harness
        .host
        .state
        .lock()
        .tabs_by_key
        .get_mut(&key)
        .expect("host tab exists")
        .feature_state
        .ad_block = AdBlockMode::Enabled;

    let error = harness
        .check_invariants()
        .expect_err("dropping pre-commit feature state on host must trip invariant");
    assert!(
        error.contains("pre-commit feature state"),
        "unexpected error: {error}"
    );
}

#[test]
fn negative_sanity_unapplied_feature_state_before_commit_trips_invariant() {
    let mut harness = LifecycleHarness::new();
    harness
        .apply(LifecycleOp::CreateTab {
            container: Some(ContainerSlot::Work),
            blank: true,
            foreground: true,
            window: WindowSlot::Primary,
            defer_create: false,
        })
        .expect("create blank container tab");
    harness
        .apply(LifecycleOp::ApplyFeatureState {
            tab_pick: 0,
            ad_block: false,
            container_isolation_strict: false,
            pre_commit_script_frame: true,
        })
        .expect("apply pre-commit feature state");

    let key = harness.tabs[0].key.clone();
    harness
        .host
        .state
        .lock()
        .tabs_by_key
        .get_mut(&key)
        .expect("host tab exists")
        .feature_state_updates = 0;

    let error = harness
        .check_invariants()
        .expect_err("unapplied pre-commit feature update on host must trip invariant");
    assert!(
        error.contains("host feature updates"),
        "unexpected error: {error}"
    );
}

#[test]
fn negative_sanity_dropped_background_sleep_on_move_trips_invariant() {
    let mut harness = LifecycleHarness::new();
    harness
        .apply(LifecycleOp::CreateTab {
            container: Some(ContainerSlot::Scratch),
            blank: false,
            foreground: true,
            window: WindowSlot::Primary,
            defer_create: false,
        })
        .expect("create foreground tab");
    harness
        .apply(LifecycleOp::CreateTab {
            container: Some(ContainerSlot::Scratch),
            blank: false,
            foreground: false,
            window: WindowSlot::Primary,
            defer_create: false,
        })
        .expect("create background tab");
    harness
        .apply(LifecycleOp::SleepTab {
            tab_pick: 1,
            raw_seconds: 120.0,
            shared_across_windows: true,
            defer_discard: false,
        })
        .expect("sleep background tab");
    harness
        .apply(LifecycleOp::MoveToWindow {
            tab_pick: 1,
            target_window: WindowSlot::Secondary,
        })
        .expect("move sleeping background tab across windows");

    harness.tabs[1].sleep_state = SleepState::Awake;

    let error = harness
        .check_invariants()
        .expect_err("losing background sleep state across window move must trip invariant");
    assert!(
        error.contains("still marked discarded"),
        "unexpected error: {error}"
    );
}

mod carried_consent;
mod closed_cleanup;
#[cfg(unix)]
mod cold_init;
#[cfg(unix)]
mod consent;
mod control_writes;
mod off_main;
mod pinned_close;
mod quit_close;
mod reply_context;
mod site_moves;
mod switch_consent;
mod two_locks;
mod wakes;

use std::cell::{Cell, RefCell};
use std::fmt;
#[cfg(not(windows))]
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ardia_engine::mock_gate::HeldReply;
use ardia_engine::{BrowserEngine, EngineEvent, MockBrowserEngine};
use ardia_state::actions::{Action, NewTab};
use ardia_state::ids::IdGen;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, BrowserStore, TabId, WindowId};

use crate::coordinator::{AppCoordinator, CoordinatorConfig};

static REPLAYS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static OFFERS_WEBKIT: Cell<bool> = const { Cell::new(false) };
    pub(crate) static WEBKIT_PAGES: RefCell<std::collections::HashMap<TabId, String>> =
        RefCell::new(std::collections::HashMap::new());
}

thread_local! {
    static AFTER_CONTROL_SETTLES: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

pub(crate) fn after_control_settles(run: impl FnOnce() + 'static) {
    AFTER_CONTROL_SETTLES.with(|slot| *slot.borrow_mut() = Some(Box::new(run)));
}

pub(crate) fn forget_control_settles() {
    AFTER_CONTROL_SETTLES.with(|slot| slot.borrow_mut().take());
}

pub(crate) fn control_settled() {
    if let Some(run) = AFTER_CONTROL_SETTLES.with(|slot| slot.borrow_mut().take()) {
        run();
    }
}

pub(crate) fn offers_webkit_here() -> bool {
    OFFERS_WEBKIT.with(Cell::get)
}

pub(crate) fn set_offers_webkit(on: bool) {
    OFFERS_WEBKIT.with(|offers| offers.set(on));
}

#[must_use]
pub(crate) struct OfferingWebkit(());

impl Drop for OfferingWebkit {
    fn drop(&mut self) {
        set_offers_webkit(false);
    }
}

pub(crate) fn offer_webkit() -> OfferingWebkit {
    set_offers_webkit(true);
    OfferingWebkit(())
}

pub(crate) fn set_webkit_page_url(tab: &TabId, url: Option<&str>) {
    WEBKIT_PAGES.with(|pages| match url {
        Some(url) => {
            pages.borrow_mut().insert(tab.clone(), url.to_owned());
        }
        None => {
            pages.borrow_mut().remove(tab);
        }
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Invariant {
    ReplyStaysWithItsOrigin,
    CountStaysInItsConsentEpoch,
    UserSettingKept,
    StoreWriteKept,
    NoStalePrompt,
    EveryRequestSettled,
    HeldTabStaysInItsEngine,
}

impl fmt::Display for Invariant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ReplyStaysWithItsOrigin => {
                "no reply is applied to a context other than its origin"
            }
            Self::CountStaysInItsConsentEpoch => {
                "no count lands in a consent epoch other than its start's"
            }
            Self::UserSettingKept => "no user setting is lost",
            Self::StoreWriteKept => "no store write is lost",
            Self::NoStalePrompt => "no stale prompt appears",
            Self::EveryRequestSettled => "every request gets exactly one answer",
            Self::HeldTabStaysInItsEngine => {
                "a tab the ardia command holds stays in the engine it attached to"
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Broken {
    pub invariant: Invariant,
    pub detail: String,
}

impl Broken {
    pub fn new(invariant: Invariant, detail: impl Into<String>) -> Self {
        Self {
            invariant,
            detail: detail.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Release(String),
    Cancel(String),
    Inject(&'static str),
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Release(label) => write!(f, "release {label}"),
            Self::Cancel(label) => write!(f, "cancel {label}"),
            Self::Inject(name) => write!(f, "inject {name}"),
        }
    }
}

pub(crate) struct Worker {
    pub label: String,
    release: Box<dyn FnOnce(&Lab)>,
}

pub(crate) struct Lab {
    pub app: Arc<AppCoordinator>,
    pub engine: Arc<MockBrowserEngine>,
    _data: Option<tempfile::TempDir>,
    pub serial: u64,
    pub wakes: Arc<AtomicUsize>,
    workers: RefCell<Vec<Worker>>,
    shut: Cell<bool>,
    telemetry: RefCell<Option<crate::telemetry::test_client::Started>>,
    _quiet_telemetry: Option<parking_lot::MutexGuard<'static, ()>>,
    _scope: crate::control_scope::Entered,
}

pub(crate) struct HeldTime {
    passed: Arc<parking_lot::Mutex<Duration>>,
    clock: crate::clock::Clock,
}

impl HeldTime {
    pub fn advance(&self, lab: &Lab, by: Duration) {
        *self.passed.lock() += by;
        self.clock.moved();
        lab.settle();
    }
}

type Prepare = Box<dyn FnOnce(&std::path::Path)>;

#[derive(Default)]
pub(crate) struct LabOptions {
    pub data_dir: bool,
    pub telemetry: bool,
    pub prepare_data: Option<Prepare>,
}

impl Lab {
    pub fn new(options: LabOptions) -> Self {
        let serial = REPLAYS.fetch_add(1, Ordering::Relaxed);
        let scope = crate::control_scope::ControlScope::isolated();
        let quiet_telemetry = (!options.telemetry).then(crate::telemetry::test_client::serial);
        let telemetry = options
            .telemetry
            .then(|| crate::telemetry::test_client::start(true));
        let data = options
            .data_dir
            .then(|| tempfile::tempdir().expect("data dir"));
        if let (Some(dir), Some(prepare)) = (&data, options.prepare_data) {
            prepare(dir.path());
        }
        let mut session = SessionData::fresh(LoadOptions::default());
        session.settings.cli_control = false;
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(session, 1_795_000_000_000),
            IdGen::with_launch(format!("race{serial}")),
        ));
        let engine = Arc::new(MockBrowserEngine::started());
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(
            store,
            shared,
            CoordinatorConfig {
                data_dir: data.as_ref().map(|d| d.path().to_path_buf()),
                scratch: true,
                ..CoordinatorConfig::default()
            },
        );
        let wakes = Arc::new(AtomicUsize::new(0));
        let counter = wakes.clone();
        app.set_waker(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        });
        app.start();
        let lab = Self {
            app,
            engine,
            _data: data,
            serial,
            wakes,
            workers: RefCell::new(Vec::new()),
            shut: Cell::new(false),
            telemetry: RefCell::new(telemetry),
            _quiet_telemetry: quiet_telemetry,
            _scope: scope,
        };
        lab.settle();
        lab
    }

    #[cfg(not(windows))]
    pub fn data_dir(&self) -> Option<PathBuf> {
        self._data.as_ref().map(|d| d.path().to_path_buf())
    }

    pub fn origin(&self, name: &str) -> String {
        format!("https://{name}-{}.race.example", self.serial)
    }

    pub fn settle(&self) {
        let mut quiet = 0;
        let mut parked = usize::MAX;
        for _ in 0..32 {
            let rounds = self.app.pump().rounds;
            let left = self.app.poll_parked();
            if rounds == 0 && left == parked {
                quiet += 1;
                if quiet >= 2 {
                    break;
                }
            } else {
                quiet = 0;
            }
            parked = left;
        }
    }

    pub fn settle_until(&self, what: &str, done: impl Fn(&Lab) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done(self) {
            assert!(Instant::now() < deadline, "{what} never happened");
            self.settle();
            std::thread::sleep(Duration::from_millis(2));
        }
        self.settle();
    }

    pub fn hold_time(&self) -> HeldTime {
        let start = Instant::now();
        let passed = Arc::new(parking_lot::Mutex::new(Duration::ZERO));
        let reading = passed.clone();
        self.app.set_clock(move || start + *reading.lock());
        HeldTime {
            passed,
            clock: self.app.clock(),
        }
    }

    pub fn state(&self) -> Arc<BrowserState> {
        self.app.store().snapshot()
    }

    pub fn main_window(&self) -> WindowId {
        let state = self.state();
        state
            .window_order
            .iter()
            .find(|id| {
                state
                    .window(id.as_str())
                    .is_some_and(|w| w.kind == WindowKind::Main)
            })
            .cloned()
            .expect("a main window")
    }

    pub fn open(&self, url: &str) -> TabId {
        let window = self.main_window();
        let outcome = self
            .app
            .dispatch_action(Action::NewTab {
                window,
                tab: NewTab {
                    url: Some(url.into()),
                    ..NewTab::default()
                },
            })
            .expect("a new tab");
        self.settle();
        outcome.tab.expect("the new tab's id")
    }

    pub fn url_of(&self, tab: &TabId) -> Option<String> {
        self.state().tab(tab.as_str()).map(|t| t.url.clone())
    }

    pub fn navigate(&self, tab: &TabId, url: &str) {
        let Some(engine_tab) = self.app.engine_tab(tab) else {
            return;
        };
        let _ = self.engine.set_page(engine_tab, url, false);
        self.engine.emit(EngineEvent::UrlChanged {
            tab: engine_tab,
            url: url.into(),
        });
        self.engine
            .emit(EngineEvent::DocumentCommitted { tab: engine_tab });
    }

    pub fn activate(&self, tab: &TabId) {
        let _ = self
            .app
            .dispatch_action(Action::ActivateTab { tab: tab.clone() });
    }

    pub fn close(&self, tab: &TabId) {
        let _ = self.app.dispatch_action(Action::CloseTabs {
            tabs: vec![tab.clone()],
            last_closes_window: false,
        });
    }

    pub fn quit(&self) {
        if !self.shut.replace(true) {
            self.app.begin_shutdown();
        }
    }

    pub fn telemetry_client(&self) -> Option<Arc<ardia_telemetry::Client>> {
        self.telemetry
            .borrow()
            .as_ref()
            .map(|started| started.client.clone())
    }

    fn await_consent(&self, what: &str, done: impl Fn(Option<ardia_telemetry::Consent>) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !done(ardia_telemetry::consent_now()) {
            assert!(
                Instant::now() < deadline,
                "{what} never reached the consent period"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        if let Some(client) = self.telemetry_client() {
            let _ = client.dev_state();
        }
    }

    pub fn reset_anonymous_id(&self) {
        if let Some(client) = self.telemetry_client() {
            let before = ardia_telemetry::consent_now();
            ardia_telemetry::reset_anonymous_id(&client);
            self.await_consent("the anonymous id reset", |now| {
                now.is_some() && now != before
            });
        }
    }

    pub fn sharing(&self, on: bool) {
        if let Some(client) = self.telemetry_client() {
            client.set_sharing(on, ardia_telemetry::SharingSource::Settings, None);
            self.await_consent("the sharing change", |now| now.is_some() == on);
        }
    }

    pub fn thread<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> std::thread::JoinHandle<T> {
        let scope = ardia_telemetry::scope::Carried::here();
        std::thread::spawn(move || scope.run(job))
    }

    pub fn add_worker(&self, label: impl Into<String>, release: impl FnOnce(&Lab) + 'static) {
        self.workers.borrow_mut().push(Worker {
            label: label.into(),
            release: Box::new(release),
        });
    }

    pub fn held_replies(&self) -> Vec<HeldReply> {
        self.engine.gate().held()
    }

    fn pending_labels(&self) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        let mut labels: Vec<String> = self
            .held_replies()
            .iter()
            .filter(|held| seen.insert(fifo_key(&held.kind)))
            .map(|held| format!("#{} {}", held.id, held.kind.label()))
            .collect();
        labels.extend(self.workers.borrow().iter().map(|w| w.label.clone()));
        labels
    }

    fn held_called(&self, label: &str) -> Option<HeldReply> {
        self.held_replies().into_iter().find(|held| {
            let full = format!("#{} {}", held.id, held.kind.label());
            full == label || format!("#{}", held.id) == label
        })
    }

    fn cancel_label(&self, label: &str) -> bool {
        let Some(held) = self.held_called(label) else {
            return false;
        };
        self.engine.gate().cancel(held.id);
        self.settle();
        true
    }

    fn release_label(&self, label: &str) -> bool {
        if let Some(held) = self.held_called(label) {
            self.engine.gate().release(held.id);
            self.settle();
            return true;
        }
        let worker = {
            let mut workers = self.workers.borrow_mut();
            workers
                .iter()
                .position(|w| w.label == label)
                .map(|at| workers.remove(at))
        };
        match worker {
            Some(worker) => {
                (worker.release)(self);
                self.settle();
                true
            }
            None => false,
        }
    }

    pub fn drain(&self) {
        for _ in 0..64 {
            let labels = self.pending_labels();
            let Some(first) = labels.first() else {
                break;
            };
            self.release_label(first);
        }
        self.settle();
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        self.engine.gate().stop_holding();
        self.engine.gate().release_all();
        let workers = std::mem::take(&mut *self.workers.borrow_mut());
        for worker in workers {
            (worker.release)(self);
        }
        self.settle();
        let ours = format!("tab-race{}-", self.serial);
        for tab in crate::webkit::retiring::retired_tabs() {
            if tab.as_str().starts_with(&ours) {
                self.app.release_retiring(&tab);
            }
        }
        self.quit();
        self.telemetry.borrow_mut().take();
    }
}

fn fifo_key(kind: &ardia_engine::mock_gate::HeldKind) -> String {
    match kind {
        ardia_engine::mock_gate::HeldKind::DevTools { method, .. } => method.clone(),
        other => other.label(),
    }
}

pub(crate) type Inject<C> = (&'static str, fn(&Lab, &mut C));

pub(crate) struct Scenario<C> {
    pub name: &'static str,
    pub start: fn() -> (Lab, C),
    pub injections: Vec<Inject<C>>,
    pub max_injections: usize,
    pub cancels: bool,
    pub check: fn(&Lab, &C, bool) -> Vec<Broken>,
}

#[derive(Clone, Debug)]
pub(crate) struct Found {
    pub invariant: Invariant,
    pub detail: String,
    pub trace: Vec<Step>,
}

impl fmt::Display for Found {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let steps: Vec<String> = self.trace.iter().map(Step::to_string).collect();
        write!(
            f,
            "[{}] {} | {}",
            self.invariant,
            steps.join(" -> "),
            self.detail
        )
    }
}

#[derive(Debug, Default)]
pub(crate) struct Report {
    pub scenario: &'static str,
    pub runs: usize,
    pub found: Vec<Found>,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "race_lab {}: {} interleavings, {} broken invariants",
            self.scenario,
            self.runs,
            self.found.len()
        )?;
        for found in &self.found {
            write!(f, "\n  {found}")?;
        }
        Ok(())
    }
}

pub(crate) fn replay<C>(scenario: &Scenario<C>, trace: &[Step]) -> (Lab, C, Vec<Broken>) {
    let (lab, mut ctx) = (scenario.start)();
    let mut broken = (scenario.check)(&lab, &ctx, false);
    for step in trace {
        match step {
            Step::Release(label) => {
                assert!(
                    lab.release_label(label),
                    "{}: nothing pending is called {label}",
                    scenario.name
                );
            }
            Step::Cancel(label) => {
                assert!(
                    lab.cancel_label(label),
                    "{}: no held reply is called {label}",
                    scenario.name
                );
            }
            Step::Inject(name) => {
                let (_, run) = scenario
                    .injections
                    .iter()
                    .find(|(n, _)| n == name)
                    .unwrap_or_else(|| panic!("{}: no injection {name}", scenario.name));
                run(&lab, &mut ctx);
                lab.settle();
            }
        }
        broken.extend((scenario.check)(&lab, &ctx, false));
    }
    (lab, ctx, broken)
}

pub(crate) fn explore<C>(scenario: &Scenario<C>) -> Report {
    let mut report = Report {
        scenario: scenario.name,
        ..Report::default()
    };
    let mut frontier: Vec<Vec<Step>> = vec![Vec::new()];
    while let Some(trace) = frontier.pop() {
        assert!(
            report.runs < 4000,
            "{}: too many interleavings",
            scenario.name
        );
        let (lab, ctx, mut broken) = replay(scenario, &trace);
        let pending = lab.pending_labels();
        if pending.is_empty() {
            report.runs += 1;
            broken.extend((scenario.check)(&lab, &ctx, true));
            for b in broken {
                note(&mut report, b, &trace);
            }
            continue;
        }
        for b in broken {
            note(&mut report, b, &trace);
        }
        let used = trace
            .iter()
            .filter(|s| matches!(s, Step::Inject(_)))
            .count();
        let mut next: Vec<Step> = Vec::new();
        for label in pending {
            if scenario.cancels && label.starts_with('#') {
                next.push(Step::Cancel(label.clone()));
            }
            next.push(Step::Release(label));
        }
        if used < scenario.max_injections {
            next.extend(
                scenario
                    .injections
                    .iter()
                    .filter(|(name, _)| !trace.contains(&Step::Inject(name)))
                    .map(|(name, _)| Step::Inject(name)),
            );
        }
        for step in next.into_iter().rev() {
            let mut longer = trace.clone();
            longer.push(step);
            frontier.push(longer);
        }
    }
    report.found.sort_by_key(|f| f.invariant);
    report
}

fn note(report: &mut Report, broken: Broken, trace: &[Step]) {
    let shorter = |f: &Found| (f.trace.len(), f.detail.len()) > (trace.len(), broken.detail.len());
    match report
        .found
        .iter_mut()
        .find(|f| f.invariant == broken.invariant)
    {
        Some(found) if shorter(found) => {
            found.detail = broken.detail;
            found.trace = trace.to_vec();
        }
        Some(_) => {}
        None => report.found.push(Found {
            invariant: broken.invariant,
            detail: broken.detail,
            trace: trace.to_vec(),
        }),
    }
}

pub(crate) fn expect_only(report: &Report, known: &[Invariant]) {
    let _ = env_logger::builder()
        .is_test(true)
        .filter_level(log::LevelFilter::Info)
        .try_init();
    log::info!("{report}");
    let unexpected: Vec<String> = report
        .found
        .iter()
        .filter(|f| !known.contains(&f.invariant))
        .map(Found::to_string)
        .collect();
    assert!(
        unexpected.is_empty(),
        "{} broke invariants nobody has filed yet:\n{}",
        report.scenario,
        unexpected.join("\n")
    );
}

pub(crate) fn assert_holds<C>(scenario: &Scenario<C>, trace: &[Step], invariant: Invariant) {
    let (lab, ctx, mut broken) = replay(scenario, trace);
    lab.drain();
    broken.extend((scenario.check)(&lab, &ctx, true));
    let hits: Vec<String> = broken
        .iter()
        .filter(|b| b.invariant == invariant)
        .map(|b| b.detail.clone())
        .collect();
    assert!(
        hits.is_empty(),
        "{}: [{invariant}] after {:?}: {}",
        scenario.name,
        trace.iter().map(Step::to_string).collect::<Vec<_>>(),
        hits.join("; ")
    );
}

pub(crate) fn release(label: &str) -> Step {
    Step::Release(label.to_owned())
}

use std::collections::HashSet;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use ardia_state::store::{Interest, Subscription};
use ardia_state::{BrowserStore, Topics};
use ardia_ui::live::{
    CalendarAccess, CalendarCommand, CalendarEvent, CalendarView, is_meeting, request_failure,
};
use parking_lot::{Condvar, Mutex};

use crate::live::{LiveHub, now_ms};

mod alerts;
mod meeting_groups;
mod source;

use crate::platform::calendar as platform;

#[cfg(unix)]
#[path = "calendar/unix.rs"]
mod time;
#[cfg(not(unix))]
#[path = "calendar/non_unix.rs"]
mod time;

pub use alerts::notification_text;
pub use platform::*;
pub use source::{
    AccessRequest, CALENDAR_CONNECT_EVENT, CalendarSource, FixtureSource, Responsible, access_name,
    connect_properties,
};

pub const HORIZON_MS: i64 = 36 * 3_600_000;
pub const REFRESH_EVERY: Duration = Duration::from_secs(5 * 60);
pub const ALERT_EVERY: Duration = Duration::from_secs(10);
const ALERT_CUTOFF_MS: i64 = 5 * 60_000;
pub const FIXTURE_DOC: &str = "calendar-fixture.json";
pub const MEETING_FALLBACK_TITLE: &str = "Meeting";
pub const CLEANUP_IDLE_MS: i64 = 30 * 60_000;

#[derive(Default)]
struct CalendarWake {
    notified: Mutex<bool>,
    condvar: Condvar,
}

impl CalendarWake {
    fn notify(&self) {
        *self.notified.lock() = true;
        self.condvar.notify_all();
    }

    fn wait(&self, timeout: Option<Duration>) {
        let mut notified = self.notified.lock();
        if std::mem::take(&mut *notified) {
            return;
        }
        match timeout {
            Some(wait) => {
                if !wait.is_zero() {
                    self.condvar.wait_for(&mut notified, wait);
                }
            }
            None => {
                self.condvar.wait(&mut notified);
            }
        }
        *notified = false;
    }
}

pub struct CalendarHub {
    source: Arc<dyn CalendarSource>,
    view: Mutex<Arc<CalendarView>>,
    live: Arc<LiveHub>,
    store: Option<Arc<BrowserStore>>,
    notify: Mutex<Vec<Arc<dyn Fn() + Send + Sync>>>,
    app_active: Mutex<Option<bool>>,
    notifier: Arc<dyn crate::notifications::Notifier>,
    notified: Arc<Mutex<HashSet<String>>>,
    alert_delivery: Mutex<()>,
    refreshes: Mutex<RefreshOrder>,
    wake: Arc<CalendarWake>,
    store_watch: Mutex<Option<Subscription>>,
}

#[derive(Default)]
struct RefreshOrder {
    started: u64,
    published: u64,
    last_refresh: Option<Instant>,
}

fn start_of_today(now: i64) -> i64 {
    let offset = time::local_offset_ms(now);
    (now + offset).div_euclid(86_400_000) * 86_400_000 - offset
}

impl Drop for CalendarHub {
    fn drop(&mut self) {
        self.wake.notify();
    }
}

impl CalendarHub {
    pub fn new(
        source: Arc<dyn CalendarSource>,
        live: Arc<LiveHub>,
        store: Option<Arc<BrowserStore>>,
        notifier: Arc<dyn crate::notifications::Notifier>,
    ) -> Arc<CalendarHub> {
        Arc::new(CalendarHub {
            source,
            view: Mutex::new(Arc::new(CalendarView::default())),
            live,
            store,
            notify: Mutex::new(Vec::new()),
            app_active: Mutex::new(None),
            notifier,
            notified: Arc::default(),
            alert_delivery: Mutex::default(),
            refreshes: Mutex::new(RefreshOrder::default()),
            wake: Arc::default(),
            store_watch: Mutex::new(None),
        })
    }

    fn wake_loop(&self) {
        self.wake.notify();
    }

    fn publish_refresh(&self, ticket: u64, change: impl FnOnce(&mut CalendarView)) -> bool {
        {
            let mut order = self.refreshes.lock();
            if ticket < order.published {
                return false;
            }
            order.published = ticket;
            order.last_refresh = Some(Instant::now());
            let mut view = self.view.lock();
            change(Arc::make_mut(&mut view));
        }
        self.wake_loop();
        let listeners = self.notify.lock().clone();
        for listener in listeners {
            listener();
        }
        true
    }

    fn mark_loading(&self, ticket: u64) {
        {
            let order = self.refreshes.lock();
            if ticket < order.published {
                return;
            }
            let mut view = self.view.lock();
            Arc::make_mut(&mut view).loading = true;
        }
        let listeners = self.notify.lock().clone();
        for listener in listeners {
            listener();
        }
    }

    pub fn view(&self) -> Arc<CalendarView> {
        Arc::clone(&self.view.lock())
    }

    pub fn subscribe(&self, notify: Arc<dyn Fn() + Send + Sync>) {
        self.notify.lock().push(notify);
    }

    fn set(&self, change: impl FnOnce(&mut CalendarView)) {
        {
            let mut view = self.view.lock();
            change(Arc::make_mut(&mut view));
        }
        self.announce();
    }

    fn announce(&self) {
        self.wake_loop();
        let listeners = self.notify.lock().clone();
        for listener in listeners {
            listener();
        }
    }

    pub fn refresh(&self) {
        let ticket = {
            let mut order = self.refreshes.lock();
            order.started += 1;
            order.started
        };
        let access = self.source.access();
        if !access.connected() {
            self.publish_refresh(ticket, |v| {
                if v.access != access {
                    v.request_error = None;
                }
                v.access = access;
                v.calendars.clear();
                v.events.clear();
                v.error = None;
                v.loading = false;
            });
            self.check_alerts();
            return;
        }
        self.mark_loading(ticket);
        let calendars = self.source.calendars();
        let hidden = self.live.snapshot().calendar.hidden_calendar_ids.clone();
        let ids: Vec<String> = calendars
            .iter()
            .filter(|c| !hidden.contains(&c.id))
            .map(|c| c.id.clone())
            .collect();
        let now = now_ms();
        let mut events = if ids.is_empty() {
            Vec::new()
        } else {
            self.source
                .events(start_of_today(now), now + HORIZON_MS, &ids)
        };
        events.sort_by_key(|e| e.start);
        let published = self.publish_refresh(ticket, |v| {
            v.access = access;
            v.calendars = calendars;
            v.events = events;
            v.error = None;
            v.request_error = None;
            v.last_fetch = Some(now);
            v.loading = false;
        });
        if published {
            self.check_alerts();
        }
    }

    pub fn connect(self: &Arc<Self>) {
        let before = self.source.access();
        if before.connected() {
            self.refresh();
            return;
        }
        self.set(|v| {
            v.requesting = true;
            v.request_error = None;
        });
        let hub = Arc::clone(self);
        let consent = crate::counted::token();
        let finish = move |request: Option<AccessRequest>| {
            hub.refresh();
            let access = hub.source.access();
            let failure = request_failure(
                access,
                request.as_ref().and_then(|r| r.error.as_deref()),
                request
                    .as_ref()
                    .is_some_and(AccessRequest::responsible_other),
            );
            let open_settings = failure.is_some()
                && request.as_ref().is_none_or(|r| {
                    access == CalendarAccess::NotDetermined && !r.responsible_other()
                });
            ardia_telemetry::capture_for(
                CALENDAR_CONNECT_EVENT,
                connect_properties(before, access, request.as_ref(), open_settings),
                consent.as_ref(),
            );
            hub.set(|v| {
                v.requesting = false;
                v.request_error = failure;
            });
            if open_settings {
                open_privacy_settings();
            }
        };
        if before == CalendarAccess::NotDetermined {
            self.source
                .request_access(Box::new(move |request| finish(Some(request))));
        } else {
            finish(None);
        }
    }

    pub fn command(self: &Arc<Self>, command: CalendarCommand) {
        match command {
            CalendarCommand::Connect => self.connect(),
            CalendarCommand::Refresh => self.refresh(),
            CalendarCommand::SetHidden { calendar, hidden } => {
                self.live.update(true, |s| {
                    s.calendar.hidden_calendar_ids.retain(|c| *c != calendar);
                    if hidden {
                        s.calendar.hidden_calendar_ids.push(calendar);
                    }
                });
                self.refresh();
            }
            CalendarCommand::Join {
                occurrence,
                open_all,
                window,
            } => self.join(&occurrence, open_all, window),
            CalendarCommand::Dismiss { occurrence } => self.dismiss(&occurrence),
            CalendarCommand::OpenPrivacySettings => open_privacy_settings(),
        }
    }

    fn refresh_due(&self, now_instant: Instant) -> bool {
        self.refreshes
            .lock()
            .last_refresh
            .is_none_or(|at| now_instant.saturating_duration_since(at) >= REFRESH_EVERY)
    }

    fn next_wait(&self, now: i64, now_instant: Instant) -> Option<Duration> {
        let view = self.view();
        let connected = view.access.connected();
        let has_events = !view.events.is_empty();
        let meeting_tick = self.needs_meeting_tick();
        if !connected && !has_events && !meeting_tick {
            return None;
        }
        let mut best: Option<Duration> = None;
        let mut soonest = |candidate: Duration| {
            best = Some(best.map_or(candidate, |current| current.min(candidate)));
        };
        if meeting_tick {
            soonest(ALERT_EVERY);
        }
        if connected {
            let remaining = self
                .refreshes
                .lock()
                .last_refresh
                .map_or(Duration::ZERO, |at| {
                    REFRESH_EVERY.saturating_sub(now_instant.saturating_duration_since(at))
                });
            soonest(remaining);
        }
        if connected || has_events {
            let live = self.live.snapshot();
            if let Some(lead_minutes) = live.calendar.alert_minutes() {
                let lead_ms = lead_minutes * 60_000;
                let dismissed = &live.dismissed_alerts;
                if view.alert.is_some() {
                    soonest(ALERT_EVERY);
                }
                for event in &view.events {
                    if !is_meeting(event) || dismissed.contains(&event.occurrence) {
                        continue;
                    }
                    let alert_until = event.end.min(event.start + ALERT_CUTOFF_MS);
                    if alert_until <= now {
                        continue;
                    }
                    let alert_at = event.start - lead_ms;
                    if alert_at <= now {
                        soonest(ALERT_EVERY);
                        break;
                    }
                    let wait_ms = (alert_at - now).max(1) as u64;
                    soonest(Duration::from_millis(wait_ms));
                }
            } else if view.alert.is_some() {
                soonest(ALERT_EVERY);
            }
        }
        best
    }

    pub fn start(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        self.source.on_change(Arc::new(move || {
            if let Some(hub) = weak.upgrade() {
                hub.refresh();
            }
        }));
        let weak = Arc::downgrade(self);
        self.live.subscribe(Arc::new(move || {
            if let Some(hub) = weak.upgrade() {
                hub.wake_loop();
            }
        }));
        if let Some(store) = &self.store {
            let wake = Arc::clone(&self.wake);
            let watch = store.subscribe(Interest::Topics(watched_topics()), move |_| {
                wake.notify();
            });
            *self.store_watch.lock() = Some(watch);
        }
        let weak = Arc::downgrade(self);
        let wake = Arc::clone(&self.wake);
        let spawned = std::thread::Builder::new()
            .name("ardia-calendar".into())
            .spawn(move || {
                ardia_platform::scheduling::ThreadRole::Utility.apply();
                if let Some(hub) = weak.upgrade() {
                    hub.refresh();
                }
                loop {
                    let next_wait = {
                        let Some(hub) = weak.upgrade() else {
                            return;
                        };
                        hub.next_wait(now_ms(), Instant::now())
                    };
                    wake.wait(next_wait);
                    let Some(hub) = weak.upgrade() else {
                        return;
                    };
                    let (connected, has_events) = {
                        let view = hub.view();
                        (view.access.connected(), !view.events.is_empty())
                    };
                    if connected && hub.refresh_due(Instant::now()) {
                        hub.refresh();
                    } else if connected || has_events {
                        hub.check_alerts();
                    }
                    if hub.needs_meeting_tick() {
                        let target = Arc::clone(&hub);
                        hub.live
                            .on_main(Box::new(move |_| target.tick_meetings(now_ms())));
                    }
                }
            });
        if let Err(problem) = spawned {
            log::warn!("calendar timers couldn't start: {problem}");
            self.refresh();
        }
    }
}

fn watched_topics() -> Topics {
    Topics::TABS | Topics::GROUPS | Topics::SETTINGS
}

static HUB: OnceLock<Arc<CalendarHub>> = OnceLock::new();

pub fn hub() -> Option<&'static Arc<CalendarHub>> {
    HUB.get()
}

pub fn fixture_mode() -> bool {
    fixture_requested(std::env::var("ARDIA_CALENDAR_FIXTURE").ok().as_deref())
}

pub fn fixture_requested(value: Option<&str>) -> bool {
    value == Some("1")
}

pub fn has_system_source() -> bool {
    source_for(fixture_mode())
}

pub fn source_for(fixture: bool) -> bool {
    platform::HAS_SYSTEM_SOURCE || fixture
}

impl crate::coordinator::AppCoordinator {
    pub fn start_calendar(&self, live: Arc<LiveHub>) {
        if HUB.get().is_some() {
            return;
        }
        let source: Arc<dyn CalendarSource> = match (fixture_mode(), self.data_dir()) {
            (true, Some(dir)) => Arc::new(FixtureSource::new(dir.join(FIXTURE_DOC), now_ms())),
            _ => platform::system_source(),
        };
        let hub = CalendarHub::new(
            source,
            live,
            Some(Arc::clone(&self.store)),
            crate::notifications::system(self.config.background, None),
        );
        let weak = self.weak();
        hub.subscribe(Arc::new(move || {
            if let Some(coordinator) = weak.upgrade() {
                coordinator
                    .signal
                    .emit(ardia_ui::host_data::HostTopics::PEOPLE);
            }
        }));
        let hub = HUB.get_or_init(|| hub);
        platform::note_initial_activity(hub, self);
        hub.start();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::sources::Endpoints;
    use crate::secrets::SecretStore;
    use ardia_state::{Action, NewTab, WindowId};
    use ardia_ui::live::{SystemCalendar, join_link, related_links};

    #[test]
    fn only_macos_or_the_fixture_counts_as_a_calendar_source() {
        for (value, fixture) in [(None, false), (Some("0"), false), (Some("1"), true)] {
            assert_eq!(fixture_requested(value), fixture, "{value:?}");
            assert_eq!(
                source_for(fixture_requested(value)),
                ardia_platform::OsKind::current().is_mac() || fixture,
                "{value:?}"
            );
        }
        assert_eq!(has_system_source(), source_for(fixture_mode()));
    }

    #[test]
    fn a_connect_attempt_reports_the_old_apps_fields_and_names() {
        let request = AccessRequest {
            granted: false,
            error: Some("denied by the user".into()),
            responsible: Responsible::Other,
            ms: 900_000,
        };
        let props = connect_properties(
            CalendarAccess::NotDetermined,
            CalendarAccess::Denied,
            Some(&request),
            true,
        );
        assert_eq!(props["before"], "notDetermined");
        assert_eq!(props["after"], "denied");
        assert_eq!(props["responsible"], "other");
        assert_eq!(props["errored"], true);
        assert_eq!(props["settings_opened"], true);
        assert_eq!(props["ms"], 600_000);
        let mut keys: Vec<String> = props.keys().cloned().collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ardia_telemetry::schema::old_events()[CALENDAR_CONNECT_EVENT].fields
        );
        let unasked =
            connect_properties(CalendarAccess::Denied, CalendarAccess::Denied, None, true);
        assert_eq!(unasked["responsible"], "unknown");
        assert_eq!(unasked["ms"], 0);
        assert_eq!(unasked["errored"], false);
    }

    struct HeldSource {
        revoked: std::sync::atomic::AtomicBool,
        first_access: std::sync::Mutex<Option<std::sync::mpsc::Receiver<()>>>,
        first_events: std::sync::Mutex<Option<std::sync::mpsc::Receiver<()>>>,
        entered: std::sync::mpsc::SyncSender<()>,
    }

    impl CalendarSource for HeldSource {
        fn access(&self) -> CalendarAccess {
            let held = self.first_access.lock().expect("not poisoned").take();
            if let Some(release) = held {
                let _ = self.entered.send(());
                let _ = release.recv();
            }
            if self.revoked.load(std::sync::atomic::Ordering::SeqCst) {
                CalendarAccess::Denied
            } else {
                CalendarAccess::Fixture
            }
        }
        fn request_access(&self, _done: Box<dyn FnOnce(AccessRequest) + Send>) {}
        fn calendars(&self) -> Vec<SystemCalendar> {
            vec![SystemCalendar {
                id: "work".into(),
                ..SystemCalendar::default()
            }]
        }
        fn events(&self, start: i64, _end: i64, calendars: &[String]) -> Vec<CalendarEvent> {
            let held = self.first_events.lock().expect("not poisoned").take();
            if let Some(release) = held {
                let _ = self.entered.send(());
                let _ = release.recv();
            }
            calendars
                .iter()
                .map(|calendar| CalendarEvent {
                    id: format!("{calendar}-standup"),
                    calendar_id: calendar.clone(),
                    start: start + 3_600_000,
                    ..CalendarEvent::default()
                })
                .collect()
        }
        fn on_change(&self, _changed: Arc<dyn Fn() + Send + Sync>) {}
    }

    #[test]
    fn a_refresh_that_finishes_after_a_newer_one_doesnt_publish_its_stale_events() {
        let dir = tempfile::tempdir().expect("dir");
        let live = LiveHub::new(
            Some(dir.path().to_path_buf()),
            SecretStore::isolated(dir.path().to_path_buf()),
            None,
            Endpoints { mock: None },
            None,
        );
        let (release, held) = std::sync::mpsc::channel();
        let (entered, inside) = std::sync::mpsc::sync_channel(1);
        let hub = CalendarHub::new(
            Arc::new(HeldSource {
                revoked: std::sync::atomic::AtomicBool::new(false),
                first_access: std::sync::Mutex::new(None),
                first_events: std::sync::Mutex::new(Some(held)),
                entered,
            }),
            live,
            None,
            Arc::new(crate::notifications::Silent),
        );
        let startup = {
            let hub = Arc::clone(&hub);
            std::thread::spawn(move || hub.refresh())
        };
        inside
            .recv_timeout(Duration::from_secs(5))
            .expect("the startup refresh is fetching events");
        hub.command(CalendarCommand::SetHidden {
            calendar: "work".into(),
            hidden: true,
        });
        assert!(hub.view().events.is_empty(), "the newer refresh hid work");
        release.send(()).expect("release the startup refresh");
        startup.join().expect("the startup refresh finished");
        assert!(
            hub.view().events.is_empty(),
            "the older refresh, which still saw work, didn't overwrite it"
        );
    }

    #[test]
    fn a_refresh_overtaken_before_it_starts_loading_leaves_loading_off() {
        let dir = tempfile::tempdir().expect("dir");
        let live = LiveHub::new(
            Some(dir.path().to_path_buf()),
            SecretStore::isolated(dir.path().to_path_buf()),
            None,
            Endpoints { mock: None },
            None,
        );
        let (release, held) = std::sync::mpsc::channel();
        let (entered, inside) = std::sync::mpsc::sync_channel(1);
        let hub = CalendarHub::new(
            Arc::new(HeldSource {
                revoked: std::sync::atomic::AtomicBool::new(false),
                first_access: std::sync::Mutex::new(Some(held)),
                first_events: std::sync::Mutex::new(None),
                entered,
            }),
            live,
            None,
            Arc::new(crate::notifications::Silent),
        );
        let older = {
            let hub = Arc::clone(&hub);
            std::thread::spawn(move || hub.refresh())
        };
        inside
            .recv_timeout(Duration::from_secs(5))
            .expect("the older refresh is asking for access");
        hub.command(CalendarCommand::Refresh);
        assert!(!hub.view().loading, "the newer refresh finished");
        release.send(()).expect("release the older refresh");
        older.join().expect("the older refresh finished");
        assert!(
            !hub.view().loading,
            "the overtaken refresh doesn't leave the spinner on"
        );
        assert_eq!(hub.view().events.len(), 1);
    }

    #[test]
    fn revoking_access_mid_refresh_turns_loading_off() {
        let dir = tempfile::tempdir().expect("dir");
        let live = LiveHub::new(
            Some(dir.path().to_path_buf()),
            SecretStore::isolated(dir.path().to_path_buf()),
            None,
            Endpoints { mock: None },
            None,
        );
        let (release, held) = std::sync::mpsc::channel();
        let (entered, inside) = std::sync::mpsc::sync_channel(1);
        let source = Arc::new(HeldSource {
            revoked: std::sync::atomic::AtomicBool::new(false),
            first_access: std::sync::Mutex::new(None),
            first_events: std::sync::Mutex::new(Some(held)),
            entered,
        });
        let hub = CalendarHub::new(
            source.clone(),
            live,
            None,
            Arc::new(crate::notifications::Silent),
        );
        let older = {
            let hub = Arc::clone(&hub);
            std::thread::spawn(move || hub.refresh())
        };
        inside
            .recv_timeout(Duration::from_secs(5))
            .expect("the older refresh is fetching events");
        assert!(hub.view().loading);
        source
            .revoked
            .store(true, std::sync::atomic::Ordering::SeqCst);
        hub.command(CalendarCommand::Refresh);
        release.send(()).expect("release the older refresh");
        older.join().expect("the older refresh finished");
        let view = hub.view();
        assert_eq!(view.access, CalendarAccess::Denied);
        assert!(view.events.is_empty());
        assert!(
            !view.loading,
            "the disconnected refresh ends the loading state"
        );
    }

    #[derive(Default)]
    struct ThreadNotingSource {
        asked_on: std::sync::Mutex<Vec<std::thread::ThreadId>>,
    }

    impl CalendarSource for ThreadNotingSource {
        fn access(&self) -> CalendarAccess {
            self.asked_on
                .lock()
                .expect("not poisoned")
                .push(std::thread::current().id());
            CalendarAccess::Fixture
        }
        fn request_access(&self, _done: Box<dyn FnOnce(AccessRequest) + Send>) {}
        fn calendars(&self) -> Vec<SystemCalendar> {
            Vec::new()
        }
        fn events(&self, _start: i64, _end: i64, _calendars: &[String]) -> Vec<CalendarEvent> {
            Vec::new()
        }
        fn on_change(&self, _changed: Arc<dyn Fn() + Send + Sync>) {}
    }

    #[test]
    fn starting_the_hub_asks_the_calendar_off_the_thread_that_started_it() {
        let dir = tempfile::tempdir().expect("dir");
        let live = LiveHub::new(
            Some(dir.path().to_path_buf()),
            SecretStore::isolated(dir.path().to_path_buf()),
            None,
            Endpoints { mock: None },
            None,
        );
        let source = Arc::new(ThreadNotingSource::default());
        let hub = CalendarHub::new(
            source.clone(),
            live,
            None,
            Arc::new(crate::notifications::Silent),
        );
        hub.start();
        let starter = std::thread::current().id();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while hub.view().last_fetch.is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            hub.view().last_fetch.is_some(),
            "the first refresh still happens"
        );
        let asked_on = source.asked_on.lock().expect("not poisoned").clone();
        assert!(!asked_on.is_empty());
        assert!(
            asked_on.iter().all(|thread| *thread != starter),
            "the launch thread never waits on the calendar"
        );
    }

    fn fixture_hub(dir: &std::path::Path) -> Arc<CalendarHub> {
        fixture_hub_with(dir, Arc::new(crate::notifications::Silent))
    }

    fn fixture_hub_with(
        dir: &std::path::Path,
        notifier: Arc<dyn crate::notifications::Notifier>,
    ) -> Arc<CalendarHub> {
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures_calendar.json");
        let _ = std::fs::copy(fixture, dir.join(FIXTURE_DOC));
        let live = LiveHub::new(
            Some(dir.to_path_buf()),
            SecretStore::isolated(dir.to_path_buf()),
            None,
            Endpoints { mock: None },
            None,
        );
        CalendarHub::new(
            Arc::new(FixtureSource::new(dir.join(FIXTURE_DOC), now_ms())),
            live,
            None,
            notifier,
        )
    }

    #[test]
    fn inactive_app_gets_one_system_notification_per_alert() {
        let dir = tempfile::tempdir().expect("dir");
        let notifier = Arc::new(crate::notifications::mock::MockNotifier::default());
        let hub = fixture_hub_with(dir.path(), notifier.clone());
        if !dir.path().join(FIXTURE_DOC).exists() {
            return;
        }
        hub.live
            .update(false, |s| s.calendar.alert_lead = "5".into());
        hub.note_app_active(true);
        hub.refresh();
        hub.check_alerts();
        assert!(notifier.posted.lock().is_empty());
        hub.note_app_active(false);
        hub.check_alerts();
        let posted = notifier.posted.lock().clone();
        assert_eq!(posted.len(), 1);
        assert!(posted[0].0.starts_with("meeting:design@"));
        assert_eq!(posted[0].1, "Design review: Live folders");
        assert!(posted[0].2.starts_with("Starts in "));
        assert!(posted[0].2.ends_with(" · Join with Google Meet"));
        let occurrence = posted[0].0.trim_start_matches("meeting:").to_owned();
        hub.dismiss(&occurrence);
        assert_eq!(
            notifier.removed.lock().clone(),
            vec![format!("meeting:{occurrence}")]
        );
        *notifier.active.lock() = true;
    }

    #[test]
    fn a_calendar_post_rechecks_dismissal_and_app_activity_before_submission() {
        use crate::notifications::Notifier;
        use std::sync::mpsc;

        struct PausedNotifier {
            selected: mpsc::Sender<()>,
            resume: Mutex<mpsc::Receiver<()>>,
            posted: Mutex<Vec<String>>,
        }

        impl Notifier for PausedNotifier {
            fn post(&self, id: &str, _: &str, _: &str) {
                self.posted.lock().push(id.to_owned());
            }

            fn remove(&self, _: &[String]) {}

            fn app_active(&self) -> bool {
                self.selected.send(()).unwrap();
                self.resume
                    .lock()
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap();
                false
            }
        }

        for dismiss in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let (selected, selection) = mpsc::channel();
            let (resume, resume_wait) = mpsc::channel();
            let notifier = Arc::new(PausedNotifier {
                selected,
                resume: Mutex::new(resume_wait),
                posted: Mutex::default(),
            });
            let hub = fixture_hub_with(dir.path(), notifier.clone());
            hub.live
                .update(false, |s| s.calendar.alert_lead = "5".into());
            hub.note_app_active(true);
            hub.refresh();
            *hub.app_active.lock() = None;
            let timer = hub.clone();
            let pending = std::thread::spawn(move || timer.check_alerts());
            selection.recv_timeout(Duration::from_secs(5)).unwrap();
            let occurrence = hub.view().alert.as_ref().unwrap().occurrence.clone();
            if dismiss {
                hub.dismiss(&occurrence);
            } else {
                hub.note_app_active(true);
            }
            resume.send(()).unwrap();
            pending.join().unwrap();
            assert!(notifier.posted.lock().is_empty());
        }
    }

    #[test]
    fn a_calendar_post_retries_after_failure_but_not_while_pending_or_after_success() {
        use crate::notifications::{Notifier, PostDone, PostFailure, PostReport, RichNotification};

        struct DeferredPosts(std::sync::mpsc::Sender<(PostDone, PostFailure)>);

        impl Notifier for DeferredPosts {
            fn post(&self, _: &str, _: &str, _: &str) {
                panic!("calendar posts must report their outcomes");
            }

            fn post_rich_with_failure(
                &self,
                _: &RichNotification,
                done: PostDone,
                failed: PostFailure,
            ) {
                self.0
                    .send((done, failed))
                    .expect("the test receives the post");
            }

            fn remove(&self, _: &[String]) {}

            fn app_active(&self) -> bool {
                false
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let (sent, posts) = std::sync::mpsc::channel();
        let hub = fixture_hub_with(dir.path(), Arc::new(DeferredPosts(sent)));
        hub.live
            .update(false, |s| s.calendar.alert_lead = "5".into());
        hub.note_app_active(true);
        hub.refresh();
        hub.note_app_active(false);
        hub.check_alerts();
        let (failed, _) = posts.try_recv().unwrap();
        hub.check_alerts();
        assert!(posts.try_recv().is_err());
        failed(PostReport {
            failed: true,
            ..PostReport::default()
        });
        hub.check_alerts();
        let (done, failed_later) = posts.try_recv().unwrap();
        done(PostReport::default());
        hub.check_alerts();
        assert!(posts.try_recv().is_err());
        failed_later(PostReport {
            failed: true,
            error_domain: Some("WinRT".into()),
            ..PostReport::default()
        });
        hub.check_alerts();
        let (done, _) = posts.try_recv().unwrap();
        done(PostReport::default());
        hub.check_alerts();
        assert!(posts.try_recv().is_err());
    }

    #[test]
    fn fixture_events_load_hidden_calendars_drop_and_alerts_fire() {
        let dir = tempfile::tempdir().expect("dir");
        let hub = fixture_hub(dir.path());
        if !dir.path().join(FIXTURE_DOC).exists() {
            return;
        }
        hub.live
            .update(false, |s| s.calendar.alert_lead = "5".into());
        hub.refresh();
        let view = hub.view();
        assert_eq!(view.access, CalendarAccess::Fixture);
        assert!(!view.events.is_empty());
        assert!(view.events.windows(2).all(|w| w[0].start <= w[1].start));
        let alert = view.alert.clone().expect("the design review is due");
        assert_eq!(alert.title, "Design review: Live folders");
        hub.dismiss(&alert.occurrence);
        assert_ne!(
            hub.view().alert.as_ref().map(|a| a.occurrence.clone()),
            Some(alert.occurrence)
        );
        hub.command(CalendarCommand::SetHidden {
            calendar: "work".into(),
            hidden: true,
        });
        assert!(hub.view().events.iter().all(|e| e.calendar_id != "work"));
    }

    fn setup_meeting_tabs(
        dir: &std::path::Path,
    ) -> (Arc<CalendarHub>, Arc<BrowserStore>, WindowId) {
        setup_meeting_tabs_with(dir, Arc::new(crate::notifications::Silent))
    }

    fn setup_meeting_tabs_with(
        dir: &std::path::Path,
        notifier: Arc<dyn crate::notifications::Notifier>,
    ) -> (Arc<CalendarHub>, Arc<BrowserStore>, WindowId) {
        use ardia_state::windows::WindowKind;

        let mut hub = fixture_hub_with(dir, notifier);
        let store = Arc::new(BrowserStore::in_memory(
            ardia_state::BrowserState::default(),
            ardia_state::ids::IdGen::with_launch("meeting-tabs"),
        ));
        Arc::get_mut(&mut hub).expect("unshared hub").store = Some(store.clone());
        let window = store
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .expect("open window")
            .window
            .expect("window id");
        (hub, store, window)
    }

    fn open_meeting_tab(
        store: &BrowserStore,
        window: &WindowId,
        url: &str,
        opener: Option<ardia_state::TabId>,
    ) -> ardia_state::TabId {
        store
            .dispatch(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some(url.into()),
                    opener,
                    ..NewTab::default()
                },
            })
            .expect("open tab")
            .tab
            .expect("tab id")
    }

    fn set_meeting_option(store: &BrowserStore, key: &str, on: bool) {
        store
            .dispatch(Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set(key, on),
                from_sync: false,
            })
            .expect("set option");
    }

    fn design_review(hub: &CalendarHub) -> CalendarEvent {
        hub.view()
            .events
            .iter()
            .find(|e| e.title == "Design review: Live folders")
            .cloned()
            .expect("the design review is in the fixture")
    }

    #[test]
    fn a_meeting_alert_never_shows_while_its_call_is_already_open_in_a_tab() {
        let dir = tempfile::tempdir().expect("dir");
        let notifier = Arc::new(crate::notifications::mock::MockNotifier::default());
        let (hub, store, window) = setup_meeting_tabs_with(dir.path(), notifier.clone());
        hub.live
            .update(false, |s| s.calendar.alert_lead = "5".into());
        open_meeting_tab(
            &store,
            &window,
            "https://meet.google.com/ABC-DEFG-HIJ/?authuser=1&hs=179&ijlm=1700000000",
            None,
        );
        hub.note_app_active(false);
        hub.refresh();
        let design = design_review(&hub);
        assert!(hub.view().alert.is_none());
        hub.check_alerts();
        assert!(hub.view().alert.is_none());
        assert!(notifier.posted.lock().is_empty());
        assert!(
            hub.live
                .snapshot()
                .dismissed_alerts
                .contains(&design.occurrence)
        );
    }

    #[test]
    fn sleeping_peeked_and_private_tabs_on_the_call_leave_the_alert_up_and_unrecorded() {
        use ardia_state::windows::WindowKind;

        let dir = tempfile::tempdir().expect("dir");
        let notifier = Arc::new(crate::notifications::mock::MockNotifier::default());
        let (hub, store, window) = setup_meeting_tabs_with(dir.path(), notifier.clone());
        hub.live
            .update(false, |s| s.calendar.alert_lead = "5".into());
        let call = "https://meet.google.com/abc-defg-hij?authuser=0";
        let asleep = store
            .dispatch(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some(call.into()),
                    background: true,
                    ..NewTab::default()
                },
            })
            .expect("open tab")
            .tab
            .expect("tab id");
        store
            .dispatch(Action::SleepTabs {
                tabs: vec![asleep.clone()],
            })
            .expect("sleep the call tab");
        assert!(
            !store
                .snapshot()
                .tab(asleep.as_str())
                .expect("asleep")
                .page
                .has_page()
        );
        store
            .dispatch(Action::OpenPeek {
                window: window.clone(),
                url: call.into(),
                source: None,
            })
            .expect("peek the call");
        let private = store
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Incognito,
                profile: None,
                url: Some(call.into()),
                frame: None,
            })
            .expect("open a private window")
            .window
            .expect("window id");
        let private_tab = open_meeting_tab(&store, &private, call, None);
        assert!(
            store
                .snapshot()
                .tab(private_tab.as_str())
                .expect("private tab")
                .is_incognito()
        );
        hub.note_app_active(false);
        hub.refresh();
        hub.check_alerts();
        let design = design_review(&hub);
        assert_eq!(
            hub.view().alert.as_ref().map(|a| a.occurrence.clone()),
            Some(design.occurrence.clone())
        );
        assert_eq!(notifier.posted.lock().len(), 1);
        assert!(notifier.removed.lock().is_empty());
        assert!(
            !hub.live
                .snapshot()
                .dismissed_alerts
                .contains(&design.occurrence)
        );
        open_meeting_tab(&store, &window, call, None);
        hub.check_alerts();
        assert!(hub.view().alert.is_none());
        assert!(
            hub.live
                .snapshot()
                .dismissed_alerts
                .contains(&design.occurrence)
        );
        assert_eq!(
            notifier.removed.lock().clone(),
            vec![format!("meeting:{}", design.occurrence)]
        );
    }

    #[test]
    fn waking_a_sleeping_call_tab_at_its_url_reaches_the_watcher_and_dismisses_the_alert() {
        let dir = tempfile::tempdir().expect("dir");
        let notifier = Arc::new(crate::notifications::mock::MockNotifier::default());
        let (hub, store, window) = setup_meeting_tabs_with(dir.path(), notifier.clone());
        hub.live
            .update(false, |s| s.calendar.alert_lead = "5".into());
        let asleep = store
            .dispatch(Action::NewTab {
                window,
                tab: NewTab {
                    url: Some("https://meet.google.com/abc-defg-hij".into()),
                    background: true,
                    ..NewTab::default()
                },
            })
            .expect("open tab")
            .tab
            .expect("tab id");
        store
            .dispatch(Action::SleepTabs {
                tabs: vec![asleep.clone()],
            })
            .expect("sleep the call tab");
        hub.note_app_active(false);
        hub.refresh();
        let design = design_review(&hub);
        store
            .dispatch(Action::ActivateTab {
                tab: asleep.clone(),
            })
            .expect("switch to the sleeping call tab");
        hub.check_alerts();
        assert_eq!(
            hub.view().alert.as_ref().map(|a| a.occurrence.clone()),
            Some(design.occurrence.clone())
        );
        let url = store
            .snapshot()
            .tab(asleep.as_str())
            .expect("the call tab")
            .url
            .clone();
        let (seen, sightings) = std::sync::mpsc::channel();
        let _watch = store.subscribe(Interest::Topics(watched_topics()), move |_| {
            let _ = seen.send(());
        });
        store
            .dispatch(Action::UpdatePage {
                tab: asleep,
                update: ardia_state::actions::PageUpdate {
                    url: Some(url),
                    ..Default::default()
                },
            })
            .expect("the engine loads the call at its url");
        assert!(
            sightings.try_recv().is_ok(),
            "the calendar watcher hears the call tab wake"
        );
        hub.check_alerts();
        assert!(hub.view().alert.is_none());
        assert_eq!(
            notifier.removed.lock().clone(),
            vec![format!("meeting:{}", design.occurrence)]
        );
    }

    #[test]
    fn a_posted_meeting_notification_clears_when_the_call_is_joined_late() {
        let dir = tempfile::tempdir().expect("dir");
        let notifier = Arc::new(crate::notifications::mock::MockNotifier::default());
        let (hub, store, window) = setup_meeting_tabs_with(dir.path(), notifier.clone());
        hub.live
            .update(false, |s| s.calendar.alert_lead = "5".into());
        hub.note_app_active(false);
        hub.refresh();
        let design = design_review(&hub);
        hub.check_alerts_at(design.start - 60_000);
        assert_eq!(notifier.posted.lock().len(), 1);
        let late = design.start + 6 * 60_000;
        hub.check_alerts_at(late);
        assert!(hub.view().alert.is_none());
        assert!(notifier.removed.lock().is_empty());
        open_meeting_tab(
            &store,
            &window,
            "https://meet.google.com/abc-defg-hij/",
            None,
        );
        hub.check_alerts_at(late);
        assert_eq!(
            notifier.removed.lock().clone(),
            vec![format!("meeting:{}", design.occurrence)]
        );
        assert!(
            hub.live
                .snapshot()
                .dismissed_alerts
                .contains(&design.occurrence)
        );
    }

    #[test]
    fn a_showing_meeting_alert_and_its_notification_clear_once_another_tab_joins_the_call() {
        let dir = tempfile::tempdir().expect("dir");
        let notifier = Arc::new(crate::notifications::mock::MockNotifier::default());
        let (hub, store, window) = setup_meeting_tabs_with(dir.path(), notifier.clone());
        hub.live
            .update(false, |s| s.calendar.alert_lead = "5".into());
        let other = open_meeting_tab(&store, &window, "https://example.com", None);
        hub.note_app_active(false);
        hub.refresh();
        let alert = hub.view().alert.clone().expect("the design review is due");
        assert_eq!(alert.title, "Design review: Live folders");
        assert_eq!(notifier.posted.lock().len(), 1);
        let (changed, changes) = std::sync::mpsc::channel();
        hub.subscribe(Arc::new(move || {
            let _ = changed.send(());
        }));
        hub.start();
        store
            .dispatch(Action::UpdatePage {
                tab: other,
                update: ardia_state::actions::PageUpdate {
                    url: Some("https://meet.google.com/abc-defg-hij?authuser=0&hs=122".into()),
                    ..Default::default()
                },
            })
            .expect("the other tab joined the call");
        let deadline = Instant::now() + Duration::from_secs(5);
        while hub.view().alert.is_some() {
            let left = deadline.saturating_duration_since(Instant::now());
            if changes.recv_timeout(left).is_err() {
                break;
            }
        }
        assert!(hub.view().alert.is_none());
        assert!(
            hub.live
                .snapshot()
                .dismissed_alerts
                .contains(&alert.occurrence)
        );
        assert_eq!(
            notifier.removed.lock().clone(),
            vec![format!("meeting:{}", alert.occurrence)]
        );
        assert_eq!(notifier.posted.lock().len(), 1);
    }

    #[test]
    fn a_meeting_stays_ungrouped_until_it_has_another_tab_for_that_call() {
        let dir = tempfile::tempdir().expect("dir");
        let (hub, store, window) = setup_meeting_tabs(dir.path());
        let now = now_ms();
        let call_url = "https://meet.google.com/abc-defg-hij";
        let call = open_meeting_tab(&store, &window, "https://example.com", None);
        let unrelated = open_meeting_tab(
            &store,
            &window,
            "https://meet.google.com/jkl-mnop-qrs",
            None,
        );
        let prior_child = open_meeting_tab(
            &store,
            &window,
            "https://example.com/notes",
            Some(call.clone()),
        );
        store
            .dispatch(Action::UpdatePage {
                tab: call.clone(),
                update: ardia_state::actions::PageUpdate {
                    url: Some(call_url.into()),
                    ..Default::default()
                },
            })
            .expect("the opener followed a link into Meet");
        assert_eq!(
            store
                .snapshot()
                .tab(prior_child.as_str())
                .expect("prior child")
                .opener_id
                .as_ref(),
            Some(&call),
        );
        hub.tick_meetings(now);
        assert!(store.snapshot().groups.is_empty());

        set_meeting_option(&store, "autoGroupMeetingTabs", false);
        let same_call = open_meeting_tab(&store, &window, call_url, None);
        hub.tick_meetings(now);
        assert!(store.snapshot().groups.is_empty());

        set_meeting_option(&store, "autoGroupMeetingTabs", true);
        hub.tick_meetings(now);
        let state = store.snapshot();
        let group = state.group_of(call.as_str()).expect("meeting group");
        assert_eq!(group.tab_ids.len(), 2);
        assert!(group.tab_ids.contains(&same_call));
        assert!(state.group_of(unrelated.as_str()).is_none());
        assert!(state.group_of(prior_child.as_str()).is_none());
        assert_eq!(hub.live.snapshot().meeting_groups.len(), 1);
    }

    #[test]
    fn a_meeting_group_lets_go_of_a_call_left_alone() {
        let dir = tempfile::tempdir().expect("dir");
        let (hub, store, window) = setup_meeting_tabs(dir.path());
        let now = now_ms();
        let call_url = "https://meet.google.com/abc-defg-hij";
        let call = open_meeting_tab(&store, &window, call_url, None);
        let duplicate = open_meeting_tab(&store, &window, call_url, None);
        hub.tick_meetings(now);
        let group = store
            .snapshot()
            .group_of(call.as_str())
            .expect("the duplicate gave the call company")
            .clone();
        assert!(group.auto_ungroup);

        store
            .dispatch(Action::CloseTabs {
                tabs: vec![duplicate],
                last_closes_window: false,
            })
            .expect("close the duplicate");
        let state = store.snapshot();
        assert!(state.group_of(call.as_str()).is_none());
        assert!(state.groups.is_empty());
        hub.tick_meetings(now);
        assert!(store.snapshot().groups.is_empty());
        assert!(hub.live.snapshot().meeting_groups.is_empty());
    }

    #[test]
    fn an_ended_meetings_group_stays_until_its_call_tab_is_no_longer_in_use() {
        use ardia_state::tab_use::TabUse;
        for in_use in [
            TabUse::PICTURE_IN_PICTURE,
            TabUse::PLAYING,
            TabUse::CAPTURING,
            TabUse::SHARING,
        ] {
            let dir = tempfile::tempdir().expect("dir");
            let (hub, store, window) = setup_meeting_tabs(dir.path());
            let now = now_ms();
            let call_url = "https://meet.google.com/abc-defg-hij";
            let call = open_meeting_tab(&store, &window, call_url, None);
            open_meeting_tab(&store, &window, call_url, None);
            hub.tick_meetings(now);
            open_meeting_tab(&store, &window, "https://front.example/", None);
            hub.live.update(false, |s| {
                for meeting in s.meeting_groups.values_mut() {
                    meeting.ended_at = Some(now);
                }
            });
            let publish = |in_use| {
                store
                    .dispatch(Action::UpdatePage {
                        tab: call.clone(),
                        update: ardia_state::actions::PageUpdate {
                            in_use: Some(in_use),
                            ..Default::default()
                        },
                    })
                    .expect("the call tab updates")
            };
            publish(in_use);
            hub.tick_meetings(now + 10 * CLEANUP_IDLE_MS);
            assert!(store.snapshot().group_of(call.as_str()).is_some());
            assert_eq!(hub.live.snapshot().meeting_groups.len(), 1);
            publish(TabUse::NONE);
            hub.tick_meetings(now + 10 * CLEANUP_IDLE_MS);
            assert!(store.snapshot().tab(call.as_str()).is_none());
            assert!(hub.live.snapshot().meeting_groups.is_empty());
        }
    }

    #[test]
    fn a_saved_one_tab_meeting_group_is_ungrouped_on_the_next_tick() {
        let dir = tempfile::tempdir().expect("dir");
        let (hub, store, window) = setup_meeting_tabs(dir.path());
        let call = open_meeting_tab(
            &store,
            &window,
            "https://meet.google.com/abc-defg-hij",
            None,
        );
        let group = store
            .dispatch(Action::CreateGroup {
                tabs: vec![call.clone()],
                name: MEETING_FALLBACK_TITLE.into(),
            })
            .expect("a saved meeting group")
            .group
            .expect("group id");
        hub.live.update(true, |s| {
            s.set_meeting_group(
                Some(ardia_state::live::MeetingGroup {
                    group_id: group.as_str().to_owned(),
                    call_tab_id: call.as_str().to_owned(),
                    occurrence: None,
                    title: MEETING_FALLBACK_TITLE.into(),
                    start: None,
                    end: None,
                    ended_at: None,
                }),
                None,
            )
        });

        hub.tick_meetings(now_ms());
        let state = store.snapshot();
        assert!(state.tab(call.as_str()).is_some());
        assert!(state.group_of(call.as_str()).is_none());
        assert!(state.groups.is_empty());
        assert!(hub.live.snapshot().meeting_groups.is_empty());
    }

    #[test]
    fn open_all_adds_the_agenda_to_the_existing_meeting_group() {
        let dir = tempfile::tempdir().expect("dir");
        let (hub, store, window) = setup_meeting_tabs(dir.path());
        set_meeting_option(&store, "cmdClickCreatesTabGroup", true);
        hub.refresh();
        let event = hub
            .view()
            .events
            .iter()
            .find(|event| event.occurrence.starts_with("design@"))
            .expect("fixture event")
            .clone();
        let (url, _) = join_link(&event).expect("meeting URL");
        let call = open_meeting_tab(&store, &window, &url, None);
        open_meeting_tab(&store, &window, &url, None);
        hub.tick_meetings(now_ms());
        let original = store
            .snapshot()
            .group_of(call.as_str())
            .expect("meeting group")
            .id
            .clone();

        hub.join(&event.occurrence, true, Some(window));
        let state = store.snapshot();
        let group = state.group(original.as_str()).expect("same meeting group");
        assert_eq!(state.groups.len(), 1);
        let expected = related_links(&event);
        assert!(!expected.is_empty());
        assert_eq!(group.tab_ids.len(), 3 + expected.len());
        for url in expected {
            assert!(
                group
                    .tab_ids
                    .iter()
                    .any(|id| { state.tab(id.as_str()).is_some_and(|tab| tab.url == url) })
            );
        }
    }

    #[test]
    fn today_starts_at_local_midnight() {
        let now = now_ms();
        let start = start_of_today(now);
        assert!(start <= now && now - start < 86_400_000);
    }

    #[test]
    fn needs_meeting_tick_is_quiet_without_meeting_tabs_or_groups() {
        let dir = tempfile::tempdir().expect("dir");
        let store = Arc::new(BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(Default::default()),
                now_ms(),
            ),
            ardia_state::ids::IdGen::with_launch("cal-quiet"),
        ));
        let window = store
            .dispatch(Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .expect("window")
            .window
            .expect("id");
        let live = LiveHub::new(
            Some(dir.path().to_path_buf()),
            SecretStore::isolated(dir.path().to_path_buf()),
            None,
            Endpoints { mock: None },
            None,
        );
        let hub = CalendarHub::new(
            Arc::new(FixtureSource::new(
                dir.path().join("missing.json"),
                now_ms(),
            )),
            live,
            Some(store.clone()),
            Arc::new(crate::notifications::Silent),
        );
        assert!(!hub.needs_meeting_tick());
        store
            .dispatch(Action::NewTab {
                window,
                tab: NewTab {
                    url: Some("https://meet.google.com/abc-defg-hij".into()),
                    ..NewTab::default()
                },
            })
            .expect("meeting tab");
        assert!(hub.needs_meeting_tick());
    }

    #[test]
    fn open_all_preserves_companion_link_order_with_new_tab_position_top() {
        let dir = tempfile::tempdir().expect("dir");
        let (hub, store, window) = setup_meeting_tabs(dir.path());
        store
            .dispatch(Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new()
                    .set("newTabPosition", serde_json::json!("top")),
                from_sync: false,
            })
            .expect("top setting");
        hub.refresh();
        let mut event = hub
            .view()
            .events
            .iter()
            .find(|event| event.occurrence.starts_with("design@"))
            .expect("fixture event")
            .clone();
        event.notes = Some(
            "https://docs.example/one https://docs.example/two https://docs.example/three".into(),
        );
        let occurrence = event.occurrence.clone();
        let (call_url, _) = join_link(&event).expect("meeting URL");
        {
            let mut view = hub.view.lock();
            let mut next = (**view).clone();
            next.events = vec![event];
            *view = Arc::new(next);
        }
        hub.join(&occurrence, true, Some(window.clone()));
        let state = store.snapshot();
        let urls: Vec<&str> = state.windows[&window]
            .tab_ids
            .iter()
            .filter_map(|id| state.tabs.get(id))
            .filter(|t| !t.url.is_empty())
            .map(|t| t.url.as_str())
            .collect();
        assert_eq!(
            urls,
            vec![
                call_url.as_str(),
                "https://docs.example/one",
                "https://docs.example/two",
                "https://docs.example/three",
            ]
        );
    }

    struct DisconnectedSource;

    impl CalendarSource for DisconnectedSource {
        fn access(&self) -> CalendarAccess {
            CalendarAccess::NotDetermined
        }

        fn request_access(&self, done: Box<dyn FnOnce(AccessRequest) + Send>) {
            done(AccessRequest::default());
        }

        fn calendars(&self) -> Vec<SystemCalendar> {
            Vec::new()
        }

        fn events(&self, _start: i64, _end: i64, _calendars: &[String]) -> Vec<CalendarEvent> {
            Vec::new()
        }

        fn on_change(&self, _changed: Arc<dyn Fn() + Send + Sync>) {}
    }

    #[test]
    fn calendar_parks_indefinitely_when_disconnected_and_no_meetings_exist() {
        let dir = tempfile::tempdir().expect("dir");
        let base = 1_000_000i64;
        let store = Arc::new(BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(Default::default()),
                base,
            ),
            ardia_state::ids::IdGen::with_launch("cal-park"),
        ));
        let live = LiveHub::new(
            Some(dir.path().to_path_buf()),
            SecretStore::isolated(dir.path().to_path_buf()),
            None,
            Endpoints { mock: None },
            None,
        );
        let hub = CalendarHub::new(
            Arc::new(DisconnectedSource),
            live,
            Some(store),
            Arc::new(crate::notifications::Silent),
        );
        hub.refresh();
        assert_eq!(hub.next_wait(base, Instant::now()), None);
    }

    #[test]
    fn calendar_waits_for_next_alert_or_refresh_when_connected() {
        let dir = tempfile::tempdir().expect("dir");
        let base = 1_700_000_000_000i64;
        let fixture = dir.path().join("connected.json");
        std::fs::write(
            &fixture,
            serde_json::json!({
                "access": "full",
                "calendars": [{"id": "work", "title": "Work"}],
                "events": [{
                    "id": "later",
                    "calendarId": "work",
                    "title": "Later",
                    "startInMinutes": 3,
                    "durationMinutes": 30
                }]
            })
            .to_string(),
        )
        .expect("fixture");
        let store = Arc::new(BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(Default::default()),
                base,
            ),
            ardia_state::ids::IdGen::with_launch("cal-wait"),
        ));
        let live = LiveHub::new(
            Some(dir.path().to_path_buf()),
            SecretStore::isolated(dir.path().to_path_buf()),
            None,
            Endpoints { mock: None },
            None,
        );
        let hub = CalendarHub::new(
            Arc::new(FixtureSource::new(fixture, base)),
            live,
            Some(store),
            Arc::new(crate::notifications::Silent),
        );
        hub.refresh();
        assert_eq!(hub.view().events.len(), 1, "the fixture's event loads");
        let lead_ms = hub
            .live
            .snapshot()
            .calendar
            .alert_minutes()
            .expect("alerts are on by default")
            * 60_000;
        let start = base.div_euclid(60_000) * 60_000 + 3 * 60_000;
        let expected = Duration::from_millis((start - lead_ms - base) as u64);
        let wait = hub
            .next_wait(base, Instant::now())
            .expect("connected calendar schedules its next alert");
        assert_eq!(
            wait, expected,
            "the calendar waits exactly until the next alert is due"
        );
        assert!(wait < REFRESH_EVERY);
        assert!(
            wait > ALERT_EVERY,
            "connected calendar with no imminent event should not poll every 10s (got {wait:?})"
        );
    }

    #[test]
    fn calendar_ignores_non_meetings_and_ongoing_meetings_past_alert_cutoff() {
        let dir = tempfile::tempdir().expect("dir");
        let base = 1_700_000_000_000i64;
        let fixture = dir.path().join("non-alertable.json");
        std::fs::write(
            &fixture,
            serde_json::json!({
                "access": "full",
                "calendars": [{"id": "work", "title": "Work"}],
                "events": [
                    {
                        "id": "holiday",
                        "calendarId": "work",
                        "title": "All-Day Holiday",
                        "startInMinutes": -60,
                        "durationMinutes": 1440,
                        "allDay": true
                    },
                    {
                        "id": "ongoing",
                        "calendarId": "work",
                        "title": "Ongoing Standup",
                        "startInMinutes": -10,
                        "durationMinutes": 60,
                        "url": "https://meet.google.com/abc-defg-hij"
                    }
                ]
            })
            .to_string(),
        )
        .expect("fixture");
        let store = Arc::new(BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(Default::default()),
                base,
            ),
            ardia_state::ids::IdGen::with_launch("cal-cutoff"),
        ));
        let live = LiveHub::new(
            Some(dir.path().to_path_buf()),
            SecretStore::isolated(dir.path().to_path_buf()),
            None,
            Endpoints { mock: None },
            None,
        );
        let hub = CalendarHub::new(
            Arc::new(FixtureSource::new(fixture, base)),
            live,
            Some(store),
            Arc::new(crate::notifications::Silent),
        );
        hub.refresh();
        assert!(
            !hub.refresh_due(Instant::now()),
            "recent refresh must satisfy refresh_due so external refresh does not double-refresh"
        );
        assert_eq!(hub.view().events.len(), 2, "both fixture events load");
        assert!(hub.live.snapshot().calendar.alert_minutes().is_some());
        let wait = hub
            .next_wait(base, Instant::now())
            .expect("connected calendar schedules refresh");
        assert!(
            wait > ALERT_EVERY,
            "non-meeting and >5m ongoing meeting must not poll every 10s (got {wait:?})"
        );
    }
}

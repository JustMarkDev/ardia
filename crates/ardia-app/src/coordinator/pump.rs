use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::task::{Context, Poll};

use ardia_state::{Topics, Update, WindowId};

use super::{AppCoordinator, Job, LocalTask, ShellEffect};
use crate::links::Batch;

const MAX_PUMP_ROUNDS: usize = 16;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PumpReport {
    pub events: usize,
    pub jobs: usize,
    pub rounds: usize,
    pub refresh: Vec<WindowId>,
}

fn event_needs_reconcile(event: &ardia_engine::EngineEvent) -> bool {
    use ardia_engine::EngineEvent;
    match event {
        EngineEvent::PageScroll { .. }
        | EngineEvent::PageOverscroll { .. }
        | EngineEvent::StatusText { .. }
        | EngineEvent::ProgressChanged { .. }
        | EngineEvent::PageMessage { .. } => false,
        EngineEvent::Service(service) => !service.is_tab_strip(),
        _ => true,
    }
}

fn noop_poll(task: &mut LocalTask) -> Poll<()> {
    let waker = futures::task::noop_waker();
    let mut context = Context::from_waker(&waker);
    task.as_mut().poll(&mut context)
}

impl AppCoordinator {
    pub fn set_waker(&self, waker: impl Fn() + Send + Sync + 'static) {
        *self.waker.lock() = Some(Arc::new(waker));
        self.wake();
    }

    pub fn wake(&self) {
        let waker = self.waker.lock().clone();
        if let Some(waker) = waker {
            waker();
        }
    }

    pub fn attach_spawner(&self, spawner: impl Fn(LocalTask) + 'static) {
        let Some(side) = self.side.get() else {
            log::error!("the spawner must be attached on the main thread");
            return;
        };
        let parked = {
            let mut side = side.borrow_mut();
            side.spawner = Some(Box::new(spawner));
            std::mem::take(&mut side.parked)
        };
        let side = side.borrow();
        if let Some(spawner) = side.spawner.as_ref() {
            for task in parked {
                spawner(task);
            }
        }
    }

    pub(crate) fn has_spawner(&self) -> bool {
        self.side
            .get()
            .is_some_and(|side| side.borrow().spawner.is_some())
    }

    pub(crate) fn spawn(&self, task: impl Future<Output = ()> + 'static) {
        self.spawn_under(crate::counted::token(), task);
    }

    pub(crate) fn spawn_uncounted(&self, task: impl Future<Output = ()> + 'static) {
        let Some(side) = self.side.get() else {
            log::error!("async engine work was started off the main thread and dropped");
            return;
        };
        let mut task: LocalTask = Box::pin(task);
        {
            let side = side.borrow();
            if let Some(spawner) = side.spawner.as_ref() {
                spawner(task);
                return;
            }
        }
        if noop_poll(&mut task).is_pending() {
            side.borrow_mut().parked.push(task);
        }
    }

    pub fn poll_parked(&self) -> usize {
        let Some(side) = self.side.get() else {
            return 0;
        };
        let parked = std::mem::take(&mut side.borrow_mut().parked);
        let mut still = Vec::new();
        for mut task in parked {
            if noop_poll(&mut task).is_pending() {
                still.push(task);
            }
        }
        let left = still.len();
        side.borrow_mut().parked.extend(still);
        left
    }

    pub fn post(&self, job: impl FnOnce(&AppCoordinator) + Send + 'static) {
        self.post_under(crate::counted::token(), job);
    }

    pub fn queued_jobs(&self) -> usize {
        self.jobs.lock().len()
    }

    pub(crate) fn post_uncounted(&self, job: impl FnOnce(&AppCoordinator) + Send + 'static) {
        self.jobs.lock().push_back(Box::new(job));
        self.wake();
    }

    pub(crate) fn effect(&self, effect: ShellEffect) {
        self.effects.lock().push(effect);
        self.wake();
    }

    pub fn take_effects(&self) -> Vec<ShellEffect> {
        std::mem::take(&mut *self.effects.lock())
    }

    pub(crate) fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::Release);
        self.wake();
    }

    pub fn menu_revision(&self) -> u64 {
        self.menu_revision.load(Ordering::Acquire)
    }

    pub fn reconcile_runs(&self) -> u64 {
        self.reconcile_runs.load(Ordering::Relaxed)
    }

    pub(crate) fn note_menu_change(&self) {
        self.menu_revision.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn touch(&self, window: WindowId) {
        self.touched.lock().insert(window);
    }

    pub(crate) fn note_store_update(&self, update: &Update) {
        for &id in &update.changes.closed_cast_dialogs {
            if self.side.is_owner() {
                self.close_cast_dialog(id);
            } else {
                self.post(move |coordinator| coordinator.close_cast_dialog(id));
            }
        }
        {
            let mut touched = self.touched.lock();
            touched.extend(update.changes.windows.iter().cloned());
            for tab in &update.changes.tabs {
                if let Some(tab) = update.state.tab(tab.as_str()) {
                    touched.insert(tab.window_id.clone());
                }
            }
        }
        let structural = update.changes.topics.intersects(
            Topics::WINDOWS
                | Topics::TABS
                | Topics::SPLITS
                | Topics::PROFILES
                | Topics::FOCUS
                | Topics::CLOSED,
        );
        let page_details = update.changes.page_details_only
            && (Topics::TABS | Topics::LIVE).contains(update.changes.topics);
        if structural && !page_details {
            self.dirty.store(true, Ordering::Release);
        }
        let progress_only = update.changes.progress_only
            && (Topics::TABS | Topics::LIVE).contains(update.changes.topics);
        if !progress_only
            && update.changes.topics.intersects(
                Topics::PROFILES
                    | Topics::WINDOWS
                    | Topics::TABS
                    | Topics::GROUPS
                    | Topics::SPLITS
                    | Topics::CLOSED
                    | Topics::SETTINGS
                    | Topics::FOCUS
                    | Topics::PINS
                    | Topics::BOOKMARKS
                    | Topics::LIVE
                    | Topics::CHROME,
            )
        {
            self.note_menu_change();
        }
        if !progress_only
            && update.changes.topics.intersects(
                Topics::WINDOWS
                    | Topics::TABS
                    | Topics::SPLITS
                    | Topics::FOCUS
                    | Topics::LIVE
                    | Topics::SETTINGS,
            )
        {
            self.post(|coordinator| coordinator.report_cli_active_tab());
        }
        let topics = update.changes.topics;
        if topics.intersects(Topics::SETTINGS) {
            self.post(|coordinator| coordinator.sync_control_server());
            self.post(|coordinator| coordinator.note_lifecycle_settings());
            let hides = update.state.settings.hide_toolbar_while_scrolling;
            self.post(move |coordinator| coordinator.sync_page_scroll_direction(hides));
        }
        if topics.intersects(Topics::SETTINGS | Topics::PROFILES) {
            self.post(|coordinator| coordinator.sync_user_scripts());
        }
        self.sync_app_icon_on_update(topics);
        if topics.intersects(Topics::BOOKMARKS) && self.bookmarks_need_push(&update.state) {
            self.post(|coordinator| coordinator.push_engine_bookmarks());
        }
        if topics.intersects(Topics::TABS) {
            self.note_tabs_for_file_arms(&update.state);
            self.end_closed_handoffs();
        }
        self.wake();
    }

    pub(crate) fn after_first_windows(&self, job: impl FnOnce(&AppCoordinator) + Send + 'static) {
        self.launch_tail
            .lock()
            .push(crate::counted::Counted::new(Box::new(job)));
    }

    fn run_launch_tail(&self) {
        let jobs = std::mem::take(&mut *self.launch_tail.lock());
        for job in jobs {
            job.run(|job| job(self));
        }
    }

    pub fn show_windows_before_tabs(&self) {
        self.shows_windows_before_tabs
            .store(true, Ordering::Release);
    }

    pub fn is_started(&self) -> bool {
        self.started.load(Ordering::Acquire)
    }

    pub fn has_pending_work(&self) -> bool {
        !self.feed.is_idle() || !self.jobs.lock().is_empty() || self.dirty.load(Ordering::Acquire)
    }

    pub fn pump(&self) -> PumpReport {
        let mut report = PumpReport::default();
        if !self.side.is_owner() {
            return report;
        }
        let mut showing_windows = false;
        for _ in 0..MAX_PUMP_ROUNDS {
            let events = self.feed.take_counted();
            let jobs: Vec<Job> = self.jobs.lock().drain(..).collect();
            let urls: Vec<crate::counted::Counted<(String, Batch)>> = if self.is_started() {
                std::mem::take(&mut *self.pending_urls.lock())
            } else {
                Vec::new()
            };
            let dirty = self.dirty.swap(false, Ordering::AcqRel);
            if events.is_empty() && jobs.is_empty() && urls.is_empty() && !dirty {
                break;
            }
            report.rounds += 1;
            report.events += events.len();
            report.jobs += jobs.len();
            let events_need_reconcile = events
                .iter()
                .any(|event| event_needs_reconcile(event.get()));
            let had_jobs_or_urls = !jobs.is_empty() || !urls.is_empty();
            self.apply_counted_events(events);
            for job in jobs {
                job(self);
            }
            let front_incognito = (!urls.is_empty())
                .then(|| crate::links::front_incognito(&self.store.snapshot()))
                .flatten();
            for url in urls {
                url.run(|(url, batch)| self.open_url_seen(&url, batch, front_incognito.clone()));
            }
            let needs_reconcile = dirty
                || had_jobs_or_urls
                || events_need_reconcile
                || self.dirty.swap(false, Ordering::AcqRel);
            if self.is_started() && needs_reconcile {
                self.reconcile_showing_windows_first();
            }
            if self.windows_waiting_to_show.swap(false, Ordering::AcqRel) {
                showing_windows = true;
                break;
            }
        }
        if self.is_started() && !showing_windows {
            self.run_launch_tail();
            self.tend_readers();
            self.load_engine_history();
            self.watch_engine_downloads();
            self.load_engine_bookmarks();
            crate::sync_engine::ui_bridge::engine(self);
        }
        if self.has_pending_work() {
            self.wake();
        }
        report.refresh = self.touched.lock().drain().collect();
        report
    }
}

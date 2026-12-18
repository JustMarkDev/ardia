use std::path::Path;
use std::sync::Arc;

use ardia_state::ProfileId;
pub use ardia_sync::choices::{ChoiceAck, SyncChoice};
use ardia_sync::choices::{WriteChoices, write_choices_each};
use ardia_ui::host_data::{HostTopics, SyncDevice, SyncFolderState, SyncStatus, SyncedProfile};
use ardia_ui::sync_api::{SyncAction, SyncAnswer, SyncReply};

use super::SyncEngine;
use crate::coordinator::AppCoordinator;

type Waiter = Box<dyn FnOnce(Option<Arc<SyncEngine>>) + Send>;

pub struct HeldChoice {
    choice: SyncChoice,
    ack: Option<ChoiceAck>,
}

#[derive(Default)]
struct ColdStart {
    done: parking_lot::Mutex<bool>,
    ready: parking_lot::Condvar,
}

impl ColdStart {
    fn is_done(&self) -> bool {
        *self.done.lock()
    }

    fn finish(&self) {
        *self.done.lock() = true;
        self.ready.notify_all();
    }

    fn wait_by(&self, deadline: std::time::Instant) -> bool {
        let mut done = self.done.lock();
        while !*done {
            if self.ready.wait_until(&mut done, deadline).timed_out() {
                return *done;
            }
        }
        true
    }
}

struct FinishColdStart(Arc<ColdStart>);

impl Drop for FinishColdStart {
    fn drop(&mut self) {
        self.0.finish();
    }
}

#[derive(Default)]
pub struct SyncInit {
    building: bool,
    pub(super) closed: bool,
    waiters: Vec<Waiter>,
    choices: Vec<HeldChoice>,
    cold_start: Option<Arc<ColdStart>>,
    drain_save: Arc<parking_lot::Mutex<()>>,
    pub(super) folder_watch: super::folder_watch::SyncFolderWatch,
}

impl SyncInit {
    pub fn building(&self) -> bool {
        self.building
    }
}

pub fn engine(coordinator: &AppCoordinator) -> Option<Arc<SyncEngine>> {
    if let Some(engine) = running(coordinator) {
        return Some(engine);
    }
    warm(coordinator);
    None
}

pub fn when_ready(
    coordinator: &AppCoordinator,
    then: impl FnOnce(Option<Arc<SyncEngine>>) + Send + 'static,
) {
    if !can_build(coordinator) && running(coordinator).is_none() {
        then(None);
        return;
    }
    let known = {
        let mut bridge = coordinator.bridge.lock();
        let known = bridge.sync_engine.clone();
        if known.is_none() {
            bridge.sync_init.waiters.push(Box::new(then));
            None
        } else {
            Some((known, then))
        }
    };
    match known {
        Some((engine, then)) => then(engine),
        None => warm(coordinator),
    }
}

pub fn choose_then(coordinator: &AppCoordinator, choice: SyncChoice, ack: Option<ChoiceAck>) {
    let held = HeldChoice { choice, ack };
    let direct = {
        let mut bridge = coordinator.bridge.lock();
        if let Some(engine) = bridge.sync_engine.clone() {
            drop(bridge);
            apply_choice(&engine, held);
            return;
        }
        if !bridge.sync_init.closed && can_build(coordinator) {
            bridge.sync_init.choices.push(held);
            None
        } else {
            Some(held)
        }
    };
    match direct {
        None => {
            ardia_telemetry::counts::count("sync_choices_held_for_cold_init");
            coordinator.signal.emit(HostTopics::SYNC);
            warm(coordinator);
        }
        Some(held) => save_choices(coordinator, vec![held]),
    }
}

fn apply_choice(engine: &Arc<SyncEngine>, held: HeldChoice) {
    let HeldChoice { choice, ack } = held;
    match choice {
        SyncChoice::Type(data_type, on) => engine.queue_type_synced_then(&data_type, on, ack),
        SyncChoice::Profile(profile, on) => engine.queue_profile_synced_then(&profile, on, ack),
        SyncChoice::OpenTabs(profile, on) => engine.queue_open_tabs_synced_then(&profile, on, ack),
        SyncChoice::Stop => {
            if let Some(ack) = ack {
                ack.answer(true);
            }
        }
    }
}

fn take_choices(coordinator: &AppCoordinator) -> Vec<HeldChoice> {
    std::mem::take(&mut coordinator.bridge.lock().sync_init.choices)
}

fn restore_choices(coordinator: &AppCoordinator, mut unsaved: Vec<HeldChoice>) {
    if unsaved.is_empty() {
        return;
    }
    let mut bridge = coordinator.bridge.lock();
    unsaved.append(&mut bridge.sync_init.choices);
    bridge.sync_init.choices = unsaved;
}

fn save_choices(coordinator: &AppCoordinator, held: Vec<HeldChoice>) {
    let drain_save = coordinator.bridge.lock().sync_init.drain_save.clone();
    let _serial = drain_save.lock();
    let _ = save_choices_then(coordinator, held, false);
}

struct SaveChoices {
    ok: bool,
    unretried_error: bool,
    remaining: Vec<HeldChoice>,
}

fn save_choices_then(
    coordinator: &AppCoordinator,
    choices: Vec<HeldChoice>,
    closing: bool,
) -> SaveChoices {
    let list: Vec<SyncChoice> = choices.iter().map(|item| item.choice.clone()).collect();
    let written = write_held_choices(coordinator, &list, closing);
    let mut iter = choices.into_iter();
    for landed in written.landed.into_iter().take(written.processed) {
        if let Some(HeldChoice { ack: Some(ack), .. }) = iter.next() {
            ack.answer(landed);
        }
    }
    let remaining = iter.collect();
    SaveChoices {
        ok: written.ok,
        unretried_error: written.unretried_error,
        remaining,
    }
}

fn write_held_choices(
    coordinator: &AppCoordinator,
    choices: &[SyncChoice],
    closing: bool,
) -> WriteChoices {
    let Some(data_dir) = coordinator.config.data_dir.clone() else {
        return WriteChoices {
            landed: vec![false; choices.len()],
            ok: true,
            unretried_error: false,
            processed: choices.len(),
        };
    };
    let building = coordinator.bridge.lock().sync_init.building;
    if choices.is_empty() && !(closing && building) {
        return WriteChoices {
            landed: Vec::new(),
            ok: true,
            unretried_error: false,
            processed: 0,
        };
    }
    write_choices(coordinator, &data_dir, choices, closing)
}

fn write_choices(
    coordinator: &AppCoordinator,
    data_dir: &Path,
    choices: &[SyncChoice],
    closing: bool,
) -> WriteChoices {
    let key_store = super::keys::store_for(data_dir, coordinator.config.scratch);
    write_choices_each(
        &coordinator.store,
        Arc::from(key_store),
        Arc::new(super::store::RealFs),
        data_dir,
        choices,
        closing,
    )
}

fn preview_choices(coordinator: &AppCoordinator, status: &mut SyncStatus) {
    for held in &coordinator.bridge.lock().sync_init.choices {
        match &held.choice {
            SyncChoice::Type(data_type, on) => {
                status.data_types.insert(data_type.clone(), *on);
            }
            SyncChoice::Profile(profile, on) => {
                if let Some(link) = status
                    .profiles
                    .iter_mut()
                    .find(|link| link.profile_id == *profile)
                {
                    link.enabled = *on;
                }
            }
            SyncChoice::OpenTabs(..) => {}
            SyncChoice::Stop => {
                status.enabled = false;
                status.folder_state = SyncFolderState::Unset;
            }
        }
    }
}

pub(crate) fn can_build(coordinator: &AppCoordinator) -> bool {
    !coordinator.is_shutting_down() && coordinator.config.data_dir.is_some()
}

fn warm(coordinator: &AppCoordinator) {
    if !can_build(coordinator) {
        answer_waiters(coordinator, None);
        return;
    }
    let Some(data_dir) = coordinator.config.data_dir.clone() else {
        return;
    };
    let cold_start = Arc::new(ColdStart::default());
    let folder_watch = {
        let mut bridge = coordinator.bridge.lock();
        if bridge.sync_init.closed
            || !can_build(coordinator)
            || bridge.sync_engine.is_some()
            || bridge.sync_init.building
        {
            return;
        }
        bridge.sync_init.building = true;
        bridge.sync_init.cold_start = Some(cold_start.clone());
        bridge.sync_init.folder_watch.clone()
    };
    let scratch = coordinator.config.scratch;
    let store = coordinator.store.clone();
    let me = coordinator.weak();
    let consent = ardia_telemetry::counts::consent_in_scope();
    let finish = FinishColdStart(cold_start);
    let spawned = std::thread::Builder::new()
        .name("ardia-sync-init".into())
        .spawn(move || {
            let _finish = finish;
            let started = std::time::Instant::now();
            let engine = SyncEngine::with_parts(
                &data_dir,
                !super::keys::uses_keychain(&data_dir, scratch),
                store.clone(),
                Some(me.clone()),
                super::keys::store_for(&data_dir, scratch),
                super::vault::ubiquity(),
                super::device_name(),
                super::this_device_details(crate::cli::current_app_version()),
            );
            ardia_telemetry::counts::counting_under(consent.clone(), || {
                engine.prepare();
                folder_watch.start(&engine);
            });
            let shared =
                crate::shared_folders::SharedFolders::new(&data_dir, scratch, store, me.clone());
            ardia_telemetry::counts::add_for(
                consent.as_ref(),
                "sync_cold_init_ms",
                started.elapsed().as_millis().min(u128::from(u32::MAX)) as u64,
            );
            ardia_telemetry::counts::add_for(consent.as_ref(), "sync_cold_inits", 1);
            if let Some(coordinator) = me.upgrade() {
                coordinator.post_under(consent, move |app| install(app, engine, shared));
            }
        });
    if let Err(problem) = spawned {
        log::warn!("[sync] sync couldn't start in the background: {problem}");
        let mut bridge = coordinator.bridge.lock();
        bridge.sync_init.building = false;
        bridge.sync_init.cold_start = None;
        drop(bridge);
        let held = take_choices(coordinator);
        save_choices(coordinator, held);
        answer_waiters(coordinator, None);
    }
}

fn answer_waiters(coordinator: &AppCoordinator, engine: Option<Arc<SyncEngine>>) {
    let waiters = std::mem::take(&mut coordinator.bridge.lock().sync_init.waiters);
    for waiter in waiters {
        waiter(engine.clone());
    }
}

fn install(
    coordinator: &AppCoordinator,
    engine: Arc<SyncEngine>,
    shared: Arc<crate::shared_folders::SharedFolders>,
) {
    let (known, closed) = {
        let mut bridge = coordinator.bridge.lock();
        bridge.sync_init.building = false;
        (bridge.sync_engine.clone(), bridge.sync_init.closed)
    };
    if known.is_some() || closed || coordinator.is_shutting_down() {
        let held = take_choices(coordinator);
        match &known {
            Some(running) => held
                .into_iter()
                .for_each(|choice| apply_choice(running, choice)),
            None => save_choices(coordinator, held),
        }
        answer_waiters(coordinator, known);
        return;
    }
    let me = coordinator.weak();
    engine.set_sink(Arc::new(move |engine| {
        if let Some(coordinator) = me.upgrade() {
            super::folder_watch::SyncFolderWatch::sync_coordinator(&coordinator, engine);
            coordinator.signal.emit(HostTopics::SYNC);
        }
    }));
    let held = {
        let mut bridge = coordinator.bridge.lock();
        bridge.sync_engine = Some(engine.clone());
        bridge.shared_folders = Some(shared.clone());
        std::mem::take(&mut bridge.sync_init.choices)
    };
    for choice in held {
        apply_choice(&engine, choice);
    }
    super::recovery_kit::remove_temporary_kits_in_background();
    shared.start();
    watch_store(coordinator, &engine);
    engine.start_loop();
    coordinator.signal.emit(HostTopics::SYNC);
    answer_waiters(coordinator, Some(engine));
}

pub fn running(coordinator: &AppCoordinator) -> Option<Arc<SyncEngine>> {
    coordinator.bridge.lock().sync_engine.clone()
}

pub fn shutdown_by(
    coordinator: &AppCoordinator,
    deadline: std::time::Instant,
) -> ardia_state::settled::Settled {
    shutdown_saving_choices_by(
        coordinator,
        leaving_time_to_save_choices(deadline),
        deadline,
    )
}

pub fn shutdown_saving_choices_by(
    coordinator: &AppCoordinator,
    choices_by: std::time::Instant,
    deadline: std::time::Instant,
) -> ardia_state::settled::Settled {
    use ardia_state::settled::Settled;
    let (cold_start, drain_save, folder_watcher) = {
        let mut bridge = coordinator.bridge.lock();
        bridge.sync_init.closed = true;
        (
            bridge.sync_init.cold_start.clone(),
            bridge.sync_init.drain_save.clone(),
            bridge.sync_init.folder_watch.stop_handle(),
        )
    };
    if let Some(engine) = running(coordinator) {
        engine.host().stop_waiting_for_main();
    }
    let built_in_time =
        cold_start_finished_by(cold_start.as_deref(), choices_by.min(deadline), false).finished;
    let (mut choices_saved, unretried_error) = {
        let _serial = drain_save.lock();
        let held = take_choices(coordinator);
        let saved = save_choices_then(coordinator, held, true);
        restore_choices(coordinator, saved.remaining);
        (saved.ok, saved.unretried_error)
    };
    super::folder_watch::SyncFolderWatch::stop(folder_watcher);
    let cold_start_settled = if built_in_time {
        Settled::DONE
    } else {
        let late = cold_start_finished_by(cold_start.as_deref(), deadline, true);
        if late.finished {
            let _serial = drain_save.lock();
            let pending = take_choices(coordinator);
            let saved = save_choices_then(coordinator, pending, true);
            restore_choices(coordinator, saved.remaining);
            choices_saved = !unretried_error && saved.ok;
        }
        late
    };
    let folders =
        shared_folders(coordinator).map_or(Settled::DONE, |shared| shared.stop_by(deadline));
    let engine = running(coordinator).map_or(Settled::DONE, |engine| engine.shutdown_by(deadline));
    Settled::of(true, choices_saved)
        .and(cold_start_settled)
        .and(folders)
        .and(engine)
}

pub const COLD_STARTS_PENDING_AT_QUIT: &str = "sync_cold_inits_pending_at_quit";
const CHOICES_SAVE_TIME: std::time::Duration = std::time::Duration::from_secs(1);

fn leaving_time_to_save_choices(deadline: std::time::Instant) -> std::time::Instant {
    let left = deadline.saturating_duration_since(std::time::Instant::now());
    deadline - CHOICES_SAVE_TIME.min(left / 2)
}

pub fn note_cold_start_at_quit(coordinator: &AppCoordinator) {
    let still_building = coordinator
        .bridge
        .lock()
        .sync_init
        .cold_start
        .as_ref()
        .is_some_and(|cold_start| !cold_start.is_done());
    if still_building {
        ardia_telemetry::counts::count(COLD_STARTS_PENDING_AT_QUIT);
    }
}

fn cold_start_finished_by(
    cold_start: Option<&ColdStart>,
    deadline: std::time::Instant,
    final_wait: bool,
) -> ardia_state::settled::Settled {
    use ardia_state::settled::Settled;
    let Some(cold_start) = cold_start else {
        return Settled::DONE;
    };
    if cold_start.wait_by(deadline) {
        Settled::DONE
    } else {
        if final_wait {
            log::warn!("[sync] sync was still getting ready at the quit deadline");
        }
        Settled::RUNNING
    }
}

pub fn shared_folders(
    coordinator: &AppCoordinator,
) -> Option<Arc<crate::shared_folders::SharedFolders>> {
    coordinator.bridge.lock().shared_folders.clone()
}

fn watch_store(coordinator: &AppCoordinator, engine: &Arc<SyncEngine>) {
    use ardia_state::actions::Topics;
    let previous = parking_lot::Mutex::new(
        coordinator
            .store
            .read(ardia_state::BrowserState::tab_diff_snapshot),
    );
    let weak = Arc::downgrade(engine);
    let shared = shared_folders(coordinator).map(|s| Arc::downgrade(&s));
    let topics = Topics::TABS
        | Topics::BOOKMARKS
        | Topics::SETTINGS
        | Topics::PROFILES
        | Topics::GROUPS
        | Topics::WINDOWS
        | Topics::PINS
        | Topics::FOCUS;
    let subscription =
        coordinator
            .store
            .subscribe(ardia_state::Interest::Topics(topics), move |update| {
                if let Some(shared) = shared.as_ref().and_then(std::sync::Weak::upgrade)
                    && update
                        .changes
                        .topics
                        .intersects(Topics::TABS | Topics::GROUPS | Topics::WINDOWS | Topics::FOCUS)
                {
                    shared.note_store_change();
                }
                let Some(engine) = weak.upgrade() else { return };
                let next = update.state.tab_diff_snapshot();
                let prev = std::mem::replace(&mut *previous.lock(), next);
                engine.note_pin_choices(&prev, &update.state);
                if !engine.enabled() {
                    return;
                }
                let closes = super::adapters::pinned::open_tabs::closed_open_tabs(
                    &prev,
                    &update.state,
                    engine.host().quitting(),
                );
                engine.record_open_tab_closes(&closes);
                let edited = update.changes.topics.intersects(
                    Topics::BOOKMARKS | Topics::SETTINGS | Topics::PROFILES | Topics::GROUPS,
                );
                if edited {
                    engine.note_store_edit();
                }
            });
    std::mem::forget(subscription);
}

pub fn status(coordinator: &AppCoordinator) -> SyncStatus {
    let mut base = coordinator.bridge.lock().sync_status.clone();
    if let Some(shared) = shared_folders(coordinator) {
        base.shared_folders = shared.statuses();
    }
    let Some(engine) = running(coordinator) else {
        preview_choices(coordinator, &mut base);
        return base;
    };
    let published = engine.published();
    let fallback = if base.folder == published.folder {
        (base.folder_state.clone(), base.folder_exists)
    } else {
        (SyncFolderState::Reachable, published.folder.is_some())
    };
    let (probed_state, folder_exists) = if published
        .folder
        .as_deref()
        .and_then(ardia_ui::sync_api::google_drive_account)
        .is_some()
    {
        if published.status.data_missing {
            (SyncFolderState::Missing, false)
        } else if published.status.state == ardia_ui::sync_api::SyncState::Offline {
            (
                SyncFolderState::Unreadable(published.status.error.clone().unwrap_or_default()),
                false,
            )
        } else {
            (SyncFolderState::Reachable, true)
        }
    } else {
        crate::sync_status::probed_folder(coordinator, published.folder.as_deref(), fallback)
    };
    let folder_state = if published.enabled {
        probed_state
    } else {
        SyncFolderState::Unset
    };
    let mut status = SyncStatus {
        loaded: base.loaded,
        enabled: published.enabled,
        joining: published.joining,
        folder: published.folder.clone(),
        folder_exists,
        folder_state,
        device_id: published.device_id.clone(),
        last_synced_at: published.last_synced_at,
        setup_at: published.setup_at,
        data_types: published.types.clone(),
        profiles: published
            .profiles
            .iter()
            .map(|(profile_id, enabled)| SyncedProfile {
                profile_id: profile_id.clone(),
                enabled: *enabled,
            })
            .collect(),
        devices: published
            .view
            .devices
            .iter()
            .map(|d| SyncDevice {
                id: d.id.clone(),
                name: d.name.clone(),
                current: d.current,
                last_seen: d.last_seen,
                kind: d.kind,
                receives_tabs: d.receives_tabs,
                version: d.version.clone(),
                os: d.os.clone(),
            })
            .collect::<Vec<_>>(),
        errors: base.errors.clone(),
        engine: published.view.clone(),
        shared_folders: base.shared_folders.clone(),
    };
    if status.devices.is_empty() {
        status.devices = base.devices;
    }
    status
}

pub fn action(coordinator: &AppCoordinator, action: SyncAction) -> SyncReply {
    if matches!(action, SyncAction::Stop { .. }) {
        let held = {
            let mut bridge = coordinator.bridge.lock();
            if bridge.sync_engine.is_none() && !bridge.sync_init.closed && can_build(coordinator) {
                bridge.sync_init.choices.push(HeldChoice {
                    choice: SyncChoice::Stop,
                    ack: None,
                });
                true
            } else {
                false
            }
        };
        if held {
            ardia_telemetry::counts::count("sync_choices_held_for_cold_init");
        }
    }
    let app = coordinator.weak();
    on_sync_thread(
        coordinator,
        SyncAnswer::Failed("Sync isn’t available in this build.".to_owned()),
        move |engine| {
            super::actions::run(
                &super::actions::ActionContext {
                    engine: engine.clone(),
                    app,
                },
                action,
            )
        },
    )
}

pub fn add_remote_profile(
    coordinator: &AppCoordinator,
    sync_id: String,
    still_wanted: impl FnOnce() -> bool + Send + 'static,
) -> futures::channel::oneshot::Receiver<Option<ProfileId>> {
    on_sync_thread(coordinator, None, move |engine| {
        engine.add_remote_profile_if(&sync_id, still_wanted)
    })
}

pub fn send_tab(
    coordinator: &AppCoordinator,
    tab: ardia_state::TabId,
    device: String,
    checked_url: String,
    still_wanted: impl FnOnce() -> bool + Send + 'static,
) -> futures::channel::oneshot::Receiver<bool> {
    on_sync_thread(coordinator, false, move |engine| {
        engine.send_tab_if(&tab, &device, Some(&checked_url), still_wanted)
    })
}

pub fn remove_remote_profile(
    coordinator: &AppCoordinator,
    sync_id: String,
    still_wanted: impl FnOnce() -> bool + Send + 'static,
) -> futures::channel::oneshot::Receiver<Option<bool>> {
    on_sync_thread(coordinator, None, move |engine| {
        engine.remove_remote_profile_saved_if(&sync_id, still_wanted)
    })
}

fn on_sync_thread<T: Send + 'static>(
    coordinator: &AppCoordinator,
    unavailable: T,
    work: impl FnOnce(&Arc<SyncEngine>) -> T + Send + 'static,
) -> futures::channel::oneshot::Receiver<T> {
    let (sender, reply) = futures::channel::oneshot::channel();
    when_ready(coordinator, move |engine| {
        let Some(engine) = engine else {
            let _ = sender.send(unavailable);
            return;
        };
        let carried = crate::counted::carried();
        let spawned = std::thread::Builder::new()
            .name("ardia-sync-action".into())
            .spawn(move || {
                let _counting = carried.enter();
                let answer = work(&engine);
                engine.publish(None);
                let _ = sender.send(answer);
            });
        if let Err(problem) = spawned {
            log::warn!("[sync] the sync action couldn't start: {problem}");
        }
    });
    reply
}

#[cfg(test)]
mod deferred_choice_tests {
    use super::*;
    use crate::sync_engine::keys::FileKeyStore;
    use crate::sync_engine::store::RealFs;
    use ardia_state::{BrowserState, BrowserStore, IdGen};

    #[test]
    fn the_sync_folder_is_watched_before_the_main_thread_installs_the_engine() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(
            data.path().join("sync.json"),
            serde_json::json!({"v": 1, "enabled": true, "folder": folder.path(), "deviceId": "dev-1"})
                .to_string(),
        )
        .unwrap();
        let app = AppCoordinator::new(
            Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
                "sync-watch",
            ))),
            Arc::new(ardia_engine::MockBrowserEngine::started()),
            crate::CoordinatorConfig {
                data_dir: Some(data.path().to_owned()),
                scratch: true,
                ..Default::default()
            },
        );
        warm(&app);
        let cold = app.bridge.lock().sync_init.cold_start.clone().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        assert!(cold.wait_by(deadline));
        assert!(running(&app).is_none());
        let watch = app.bridge.lock().sync_init.folder_watch.clone();
        assert_eq!(watch.watched().as_deref(), folder.path().to_str());
        let (saved, receipt) = std::sync::mpsc::channel();
        let during_save = watch.clone();
        choose_then(
            &app,
            SyncChoice::Type("history".into(), false),
            Some(ChoiceAck::new(move |landed| {
                saved.send((landed, during_save.watched())).unwrap();
            })),
        );
        shutdown_by(&app, deadline);
        let (landed, watched) = receipt.try_recv().unwrap();
        assert!(landed);
        assert_eq!(watched.as_deref(), folder.path().to_str());
        assert!(watch.watched().is_none());
    }

    #[test]
    fn store_watcher_releases_cleared_history() {
        use ardia_state::Action;

        let _scope = crate::control_scope::ControlScope::isolated();
        let data = tempfile::tempdir().unwrap();
        let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
            "history",
        )));
        let engine = SyncEngine::with_parts(
            data.path(),
            true,
            store.clone(),
            None,
            Box::new(FileKeyStore::new(data.path())),
            Arc::new(ardia_sync::vault::PlainFolders),
            "history".into(),
            Default::default(),
        );
        engine.prepare();
        let app = AppCoordinator::new(
            store.clone(),
            Arc::new(ardia_engine::MockBrowserEngine::started()),
            crate::CoordinatorConfig::default(),
        );
        let profile = store.snapshot().last_active_profile();
        let visit = Action::RecordVisit {
            profile: profile.clone(),
            url: "https://example.test/".into(),
            title: "Example".into(),
            favicon: None,
        };
        store.dispatch(visit.clone()).unwrap();
        let history = || Arc::downgrade(store.snapshot().history_of(&profile).unwrap());
        let initial = history();
        watch_store(&app, &engine);
        store.dispatch(visit).unwrap();
        assert_eq!(initial.strong_count(), 0);
        store
            .dispatch(Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set("sidebarWidth", 300),
                from_sync: false,
            })
            .unwrap();
        let history = history();
        store
            .dispatch(Action::ClearHistory {
                profile,
                since: None,
                until: i64::MAX,
            })
            .unwrap();
        assert_eq!(history.strong_count(), 0);
    }

    #[test]
    fn a_choice_for_an_unreadable_deferred_profile_is_reported_and_keeps_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sync.json");
        let original = br#"{"v":1,"enabled":true,"deviceId":"WAIT","profiles":{"p:1":{"syncId":"x","enabled":"future"},"p:2":{"syncId":"y"}}}"#;
        std::fs::write(&path, original).unwrap();
        let browser = Arc::new(BrowserStore::in_memory(
            BrowserState::default(),
            IdGen::new(1),
        ));
        let choose = |choice| {
            write_choices_each(
                &browser,
                Arc::new(FileKeyStore::new(dir.path())),
                Arc::new(RealFs),
                dir.path(),
                &[choice],
                false,
            )
        };
        let profile = ProfileId::from("p:1");
        for choice in [
            SyncChoice::Profile(profile.clone(), true),
            SyncChoice::OpenTabs(profile, false),
        ] {
            let result = choose(choice);
            assert!(!result.ok);
            assert_eq!(result.processed, 0);
            assert_eq!(result.landed, [false]);
            assert_eq!(std::fs::read(&path).unwrap(), original);
        }

        let missing = choose(SyncChoice::Profile(ProfileId::from("p:missing"), true));
        assert!(missing.ok);
        assert_eq!(missing.processed, 1);
        assert_eq!(missing.landed, [false]);
        assert_eq!(std::fs::read(&path).unwrap(), original);

        let readable = choose(SyncChoice::Profile(ProfileId::from("p:2"), true));
        assert!(readable.ok);
        assert_eq!(readable.landed, [true]);
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["profiles"]["p:1"]["enabled"], "future");
        assert_eq!(saved["profiles"]["p:2"]["enabled"], true);
    }
}

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use ardia_state::automation_rules::{
    APPROVALS_DOC, ApprovalRule, Approvals, HOOKS_FILE, HookSpec, approval_for,
    launch_action_approval, link_hook_rows, parse_hooks_text, provider_rule,
};
use ardia_state::omnibox::providers::{QUERY_SLOT, provider_configs};
use ardia_ui::host_data::HostTopics;
use ardia_ui::settings::automations::AutomationRulesView;
use parking_lot::Mutex;
use serde_json::Value;

use crate::coordinator::AppCoordinator;

const MAX_HOOKS_BYTES: u64 = 1 << 20;
const MAX_APPROVALS_BYTES: u64 = 16 << 20;
const LAUNCH_UI_WAIT: Duration = Duration::from_millis(50);
const LAUNCH_UI_WAITS: u32 = 40;

fn ui_command_waiting(
    state: &ardia_state::BrowserState,
    window: Option<&ardia_state::WindowId>,
) -> bool {
    window
        .and_then(|w| state.window(w.as_str()))
        .and_then(|w| w.chrome.popover.as_ref())
        .is_some_and(|popover| {
            matches!(popover, ardia_state::windows::Popover::Custom(name) if name.starts_with("command:"))
        })
}
const OMNIBOX_PROVIDER_PREFIX: &str = "omniboxProvider:";
const SNAPSHOT_FRESH_FOR: Duration = Duration::from_millis(500);

type Stamp = Option<(SystemTime, u64)>;

#[derive(Clone, Default)]
struct Loaded {
    hooks_stamp: Stamp,
    hooks: Vec<HookSpec>,
    problems: Vec<String>,
    approvals_stamp: Stamp,
    approvals: Approvals,
    read: bool,
    refreshed_at: Option<Instant>,
    generation: u64,
    folders_stale: bool,
}

#[derive(Default)]
struct RuleSlot {
    loaded: Mutex<Option<Loaded>>,
    refreshing: AtomicBool,
    notices: Mutex<crate::approval_notices::Notices>,
}

type RuleSlots = std::collections::HashMap<(PathBuf, PathBuf), std::sync::Arc<RuleSlot>>;

static SLOTS: Mutex<Option<RuleSlots>> = Mutex::new(None);

fn slot_for(config: &Path, data: &Path) -> std::sync::Arc<RuleSlot> {
    SLOTS
        .lock()
        .get_or_insert_with(Default::default)
        .entry((config.to_path_buf(), data.to_path_buf()))
        .or_default()
        .clone()
}

fn refresh_in_background(slot: std::sync::Arc<RuleSlot>, config: PathBuf, data: PathBuf) {
    refresh_in_background_then(slot, config, data, None);
}

fn refresh_in_background_then(
    slot: std::sync::Arc<RuleSlot>,
    config: PathBuf,
    data: PathBuf,
    then: Option<Box<dyn FnOnce() + Send>>,
) {
    if slot.refreshing.swap(true, Ordering::AcqRel) {
        if let Some(then) = then {
            then();
        }
        return;
    }
    let running = slot.clone();
    let scope = crate::control_scope::ControlScope::current();
    let carried = crate::counted::carried();
    let spawned = std::thread::Builder::new()
        .name("ardia-automation-rules".into())
        .spawn(move || {
            let _counting = carried.enter();
            let _scope = scope.enter();
            refresh_detached(&running.loaded, &config, &data);
            running.refreshing.store(false, Ordering::Release);
            if let Some(then) = then {
                then();
            }
        });
    if spawned.is_err() {
        slot.refreshing.store(false, Ordering::Release);
    }
}

struct Snapshot<R> {
    read: R,
    stale: bool,
    folders: Option<Vec<String>>,
}

fn read_snapshot<R>(
    slot: &Mutex<Option<Loaded>>,
    read: impl FnOnce(&Loaded) -> R,
) -> Option<Snapshot<R>> {
    let mut guard = slot.lock();
    let loaded = guard.as_mut().filter(|loaded| loaded.read)?;
    let stale = loaded
        .refreshed_at
        .is_none_or(|at| at.elapsed() >= SNAPSHOT_FRESH_FOR);
    let folders = std::mem::take(&mut loaded.folders_stale).then(|| download_folders(loaded));
    Some(Snapshot {
        read: read(loaded),
        stale,
        folders,
    })
}

fn refresh_detached(slot: &Mutex<Option<Loaded>>, config_dir: &Path, data_dir: &Path) {
    let copy = slot.lock().clone().unwrap_or_default();
    commit_refresh(slot, reread(copy, config_dir, data_dir));
}

fn reread(mut copy: Loaded, config_dir: &Path, data_dir: &Path) -> (Loaded, u64, bool) {
    let generation = copy.generation;
    let before = (copy.read, copy.hooks_stamp, copy.approvals_stamp);
    refresh(&mut copy, config_dir, data_dir);
    let changed = before != (copy.read, copy.hooks_stamp, copy.approvals_stamp);
    (copy, generation, changed)
}

fn commit_refresh(
    slot: &Mutex<Option<Loaded>>,
    (mut copy, generation, changed): (Loaded, u64, bool),
) {
    let mut guard = slot.lock();
    let current = guard.get_or_insert_with(Loaded::default);
    if current.generation != generation {
        ardia_telemetry::counts::count("automation_rules_stale_refreshes_dropped");
        return;
    }
    copy.folders_stale = current.folders_stale || changed;
    copy.generation = generation + 1;
    *current = copy;
}

fn stamp_of(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn read_text(path: &Path, limit: u64) -> Result<String, String> {
    match crate::opened_file::open(path, crate::opened_file::Links::Follow) {
        crate::opened_file::Opened::File(file, meta) => {
            if !meta.is_file() {
                return Err("notAFile".into());
            }
            if meta.len() > limit {
                return Err("tooLarge".into());
            }
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(
                &mut std::io::Read::take(file, limit.saturating_add(1)),
                &mut bytes,
            )
            .map_err(|error| error.to_string())?;
            if bytes.len() as u64 > limit {
                return Err("tooLarge".into());
            }
            String::from_utf8(bytes).map_err(|_| "notText".into())
        }
        crate::opened_file::Opened::Missing => Err("missing".into()),
        crate::opened_file::Opened::Failed(error) => Err(error.to_string()),
    }
}

fn read_approvals(path: &Path) -> Approvals {
    crate::state_files::read_recovering(
        path,
        MAX_APPROVALS_BYTES,
        crate::state_files::json_object,
        crate::state_files::Restore::Queued,
    )
    .ok()
    .and_then(|recovered| recovered.bytes)
    .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    .map(|doc| Approvals::from_value(&doc))
    .unwrap_or_default()
}

fn refresh(loaded: &mut Loaded, config_dir: &Path, data_dir: &Path) {
    let hooks_path = config_dir.join(HOOKS_FILE);
    let hooks_stamp = stamp_of(&hooks_path);
    if !loaded.read || hooks_stamp != loaded.hooks_stamp {
        loaded.hooks_stamp = hooks_stamp;
        match hooks_stamp {
            None => {
                if loaded.read && !loaded.hooks.is_empty() {
                    crate::control_decide::cancel_all();
                }
                loaded.hooks.clear();
                loaded.problems.clear();
            }
            Some((_, len)) if len > MAX_HOOKS_BYTES => {
                loaded.problems = vec![format!("{HOOKS_FILE} can't be read (tooLarge)")];
            }
            Some(_) => match read_text(&hooks_path, MAX_HOOKS_BYTES) {
                Ok(text) => {
                    let parsed = parse_hooks_text(&text);
                    if parsed.problems.is_empty() {
                        if loaded.read && loaded.hooks != parsed.hooks {
                            crate::control_decide::cancel_all();
                        }
                        loaded.hooks = parsed.hooks;
                        loaded.problems.clear();
                    } else {
                        log::warn!(
                            "[automation] {HOOKS_FILE}: {}; keeping the hooks loaded before",
                            parsed.problems.join("; ")
                        );
                        loaded.problems = parsed.problems;
                    }
                }
                Err(problem) => {
                    loaded.problems = vec![format!("{HOOKS_FILE} can't be read ({problem})")];
                }
            },
        }
    }
    let approvals_path = data_dir.join(APPROVALS_DOC);
    let approvals_stamp = stamp_of(&approvals_path);
    if !loaded.read
        || (approvals_stamp != loaded.approvals_stamp
            && !ardia_fs::durable::is_pending(&approvals_path))
    {
        loaded.approvals_stamp = approvals_stamp;
        loaded.approvals = read_approvals(&approvals_path);
    }
    loaded.read = true;
    loaded.refreshed_at = Some(Instant::now());
}

fn endpoint_of(suggest: &str) -> Option<String> {
    url::Url::parse(&suggest.replace(QUERY_SLOT, "q"))
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
}

pub fn provider_rules(providers: &Value, approvals: &Approvals) -> Vec<ApprovalRule> {
    provider_configs(providers)
        .into_iter()
        .filter(|config| config.needs_approval())
        .map(|config| {
            provider_rule(
                &config.approval_key,
                &config.title,
                config.keyword.as_deref(),
                config.global,
                config.suggest.as_deref().and_then(endpoint_of).as_deref(),
            )
        })
        .filter(|rule| !approvals.is_approved(&rule.key))
        .collect()
}

pub fn offered(
    hooks: &[HookSpec],
    launch_actions: &[String],
    providers: &[ApprovalRule],
) -> Vec<ApprovalRule> {
    hooks
        .iter()
        .filter_map(approval_for)
        .chain(
            launch_actions
                .iter()
                .filter_map(|e| launch_action_approval(e)),
        )
        .chain(providers.iter().cloned())
        .collect()
}

pub fn is_key_approved(approvals: &Approvals, key: &str) -> bool {
    approvals.is_approved(key)
        || (!key.starts_with(OMNIBOX_PROVIDER_PREFIX)
            && approvals.is_approved(&format!("{OMNIBOX_PROVIDER_PREFIX}{key}")))
}

fn download_folders(loaded: &Loaded) -> Vec<String> {
    crate::control_decide::approved_download_folders(&loaded.hooks, &loaded.approvals)
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}

impl AppCoordinator {
    pub(crate) fn rule_dirs(&self) -> Option<(PathBuf, PathBuf)> {
        let data = self.config.data_dir.clone()?;
        let config = crate::plugins::folders::config_dir_for(&data, self.config.scratch);
        Some((config, data))
    }

    fn with_rules<R>(&self, read: impl FnOnce(&Loaded) -> R) -> Option<R> {
        let (config, data) = self.rule_dirs()?;
        let slot = slot_for(&config, &data);
        let (result, changed) = {
            let mut guard = slot.loaded.lock();
            let loaded = guard.get_or_insert_with(Loaded::default);
            let before = (loaded.read, loaded.hooks_stamp, loaded.approvals_stamp);
            refresh(loaded, &config, &data);
            loaded.generation += 1;
            let folders_stale = std::mem::take(&mut loaded.folders_stale);
            let changed = folders_stale
                || before != (loaded.read, loaded.hooks_stamp, loaded.approvals_stamp);
            (read(loaded), changed.then(|| download_folders(loaded)))
        };
        if let Some(folders) = changed {
            self.push_approved_download_folders(folders);
        }
        Some(result)
    }

    fn with_rules_snapshot<R>(&self, read: impl FnOnce(&Loaded) -> R) -> Option<R> {
        let (config, data) = self.rule_dirs()?;
        let slot = slot_for(&config, &data);
        let mut read = Some(read);
        let snapshot = read_snapshot(&slot.loaded, |loaded| read.take().map(|read| read(loaded)));
        let Some(Snapshot {
            read: Some(result),
            stale,
            folders,
        }) = snapshot
        else {
            ardia_telemetry::counts::count("automation_rules_cold_reads");
            return read.and_then(|read| self.with_rules(read));
        };
        if let Some(folders) = folders {
            self.push_approved_download_folders(folders);
        }
        if stale && !slot.refreshing.load(Ordering::Acquire) {
            ardia_telemetry::counts::count("automation_rules_background_refreshes");
            refresh_in_background(slot, config, data);
        }
        Some(result)
    }

    pub(crate) fn prewarm_automation_rules(&self) {
        let Some((config, data)) = self.rule_dirs() else {
            return;
        };
        let slot = slot_for(&config, &data);
        let weak = self.weak();
        let notice: Box<dyn FnOnce() + Send> = Box::new(move || {
            if let Some(c) = weak.upgrade() {
                c.post(|c| c.check_approval_notices(true));
            }
        });
        if slot.loaded.lock().is_none() {
            refresh_in_background_then(slot, config, data, Some(notice));
        } else {
            notice();
        }
    }

    pub(crate) fn with_rule_notices<R>(
        &self,
        run: impl FnOnce(&[HookSpec], &Approvals, &mut crate::approval_notices::Notices) -> R,
    ) -> Option<R> {
        let (config, data) = self.rule_dirs()?;
        let (hooks, approvals) =
            self.with_rules(|loaded| (loaded.hooks.clone(), loaded.approvals.clone()))?;
        let slot = slot_for(&config, &data);
        let mut notices = slot.notices.lock();
        Some(run(&hooks, &approvals, &mut notices))
    }

    pub(crate) fn rule_notices_waiting(&self) -> bool {
        self.rule_dirs()
            .is_some_and(|(config, data)| slot_for(&config, &data).notices.lock().waiting_release())
    }

    fn offered_rules(&self, loaded: &Loaded) -> Vec<ApprovalRule> {
        let state = self.store.snapshot();
        let providers = provider_rules(&state.settings.omnibox_providers, &loaded.approvals);
        offered(&loaded.hooks, &state.settings.launch_actions, &providers)
    }

    pub(crate) fn note_launch_window(&self) {
        self.launch_window_up.store(true, Ordering::Release);
        self.run_launch_actions_when_ready();
    }

    pub(crate) fn end_launch_config_read(&self) {
        self.launch_config_pending.store(false, Ordering::Release);
        self.run_launch_actions_when_ready();
    }

    fn run_launch_actions_when_ready(&self) {
        if self.launch_window_up.load(Ordering::Acquire)
            && !self.launch_config_pending.load(Ordering::Acquire)
        {
            self.run_launch_actions_once();
        }
    }

    fn run_launch_actions_once(&self) {
        if self.launch_actions_ran.swap(true, Ordering::AcqRel) {
            return;
        }
        let entries = self.store.snapshot().settings.launch_actions.clone();
        if entries.is_empty() {
            return;
        }
        let approvals = self
            .with_rules(|loaded| loaded.approvals.clone())
            .unwrap_or_default();
        let runnable: VecDeque<String> = entries
            .into_iter()
            .filter(|entry| {
                if launch_action_approval(entry)
                    .is_some_and(|rule| !approvals.is_approved(&rule.key))
                {
                    ardia_telemetry::counts::count("launch_actions_awaiting_approval");
                    return false;
                }
                if let Some(problem) = crate::config_settings::launch_action_problem(entry) {
                    log::warn!("[automation] launch action {entry} skipped: {problem}");
                    ardia_telemetry::counts::count("launch_actions_refused");
                    return false;
                }
                true
            })
            .collect();
        self.run_launch_actions_from(runnable, 0);
    }

    fn run_launch_actions_from(&self, mut queue: VecDeque<String>, waits: u32) {
        if queue.is_empty() {
            return;
        }
        let state = self.store.snapshot();
        let window = crate::control_methods::last_focused_eligible(&state);
        if waits < LAUNCH_UI_WAITS && ui_command_waiting(&state, window.as_ref()) {
            let waiting = self.later_under(
                "launch-actions",
                crate::counted::token(),
                LAUNCH_UI_WAIT,
                move |c| c.run_launch_actions_from(queue, waits + 1),
            );
            if !waiting {
                log::warn!("[automation] launch actions stopped: their timer didn't start");
            }
            return;
        }
        let Some(entry) = queue.pop_front() else {
            return;
        };
        match self.run_command_at(&entry, None, window, None) {
            Ok(_) => ardia_telemetry::counts::count("launch_actions_ran"),
            Err(problem) => {
                log::warn!("[automation] launch action {entry} failed: {problem}");
                ardia_telemetry::counts::count("launch_actions_failed");
            }
        }
        self.run_launch_actions_from(queue, 0);
    }

    pub(crate) fn automation_rules_view(&self) -> AutomationRulesView {
        self.with_rules(|loaded| AutomationRulesView {
            pending: loaded.approvals.pending(&self.offered_rules(loaded)),
            approved: loaded.approvals.approved_rules(),
            link_hooks: link_hook_rows(&loaded.hooks, &loaded.approvals),
        })
        .unwrap_or_default()
    }

    pub(crate) fn loaded_hooks(&self) -> Vec<HookSpec> {
        self.with_rules(|loaded| loaded.hooks.clone())
            .unwrap_or_default()
    }

    pub(crate) fn active_decide_hooks(&self) -> (Vec<HookSpec>, Approvals) {
        self.with_rules(|loaded| {
            (
                loaded
                    .hooks
                    .iter()
                    .filter(|h| h.decide.is_some())
                    .cloned()
                    .collect(),
                loaded.approvals.clone(),
            )
        })
        .unwrap_or_default()
    }

    pub(crate) fn active_omnibox_hooks(&self) -> Vec<HookSpec> {
        self.with_rules_snapshot(|loaded| {
            loaded
                .hooks
                .iter()
                .filter(|h| {
                    h.omnibox.is_some() && crate::control_decide::hook_active(&loaded.approvals, h)
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default()
    }

    pub(crate) fn is_automation_approved(&self, key: &str) -> bool {
        self.with_rules_snapshot(|loaded| is_key_approved(&loaded.approvals, key))
            .unwrap_or(false)
    }

    fn change_approvals(&self, change: impl FnOnce(&mut Approvals, &[ApprovalRule])) {
        let Some((config, data)) = self.rule_dirs() else {
            return;
        };
        let slot = slot_for(&config, &data);
        let path = data.join(APPROVALS_DOC);
        {
            let mut guard = slot.loaded.lock();
            let loaded = guard.get_or_insert_with(Loaded::default);
            refresh(loaded, &config, &data);
            let offered = self.offered_rules(loaded);
            change(&mut loaded.approvals, &offered);
            loaded.generation += 1;
            match serde_json::to_vec(&loaded.approvals.to_value()) {
                Ok(bytes) => ardia_fs::durable::save_later(
                    path.clone(),
                    bytes,
                    ardia_fs::durable::Options::keeping_backup(crate::state_files::json_object),
                ),
                Err(problem) => log::warn!("[automation] couldn't save the approvals: {problem}"),
            }
        }
        let folders = slot.loaded.lock().as_mut().map(|loaded| {
            loaded.approvals_stamp = stamp_of(&path);
            loaded.generation += 1;
            download_folders(loaded)
        });
        if let Some(folders) = folders {
            self.push_approved_download_folders(folders);
        }
        self.signal.emit(HostTopics::PEOPLE);
    }

    pub(crate) fn approve_rule(&self, key: &str) {
        self.change_approvals(|approvals, offered| {
            if let Some(rule) = offered.iter().find(|r| r.key == key) {
                approvals.approve(rule.clone(), now_ms());
            }
        });
    }

    pub(crate) fn revoke_approved_rule(&self, key: &str) {
        self.change_approvals(|approvals, _| approvals.remove(key));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    pub(crate) fn coordinator_with_hooks(
        hooks: &str,
    ) -> (tempfile::TempDir, std::sync::Arc<AppCoordinator>) {
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        let dir = tempfile::tempdir().expect("dir");
        std::fs::create_dir_all(dir.path().join("config")).expect("config");
        std::fs::write(dir.path().join("config").join(HOOKS_FILE), hooks).expect("hooks");
        let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("rules"),
        ));
        let engine: std::sync::Arc<dyn BrowserEngine> =
            std::sync::Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(
            store,
            engine,
            crate::CoordinatorConfig {
                data_dir: Some(dir.path().to_path_buf()),
                scratch: true,
                ..crate::CoordinatorConfig::default()
            },
        );
        (dir, app)
    }

    #[test]
    fn each_data_folder_keeps_its_own_rules() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let hook = r#"{"hooks": [{"name": "Ask", "on": "tab.opening", "match": ["*://ask.test/*"], "run": ["/bin/cat"]}]}"#;
        let (_a_dir, a) = coordinator_with_hooks(hook);
        let (_b_dir, b) = coordinator_with_hooks(r#"{"hooks": []}"#);
        assert_eq!(a.loaded_hooks().len(), 1);
        let key = a
            .automation_rules_view()
            .pending
            .first()
            .map(|rule| rule.key.clone())
            .expect("the hook asks for approval");
        a.approve_rule(&key);
        assert!(a.is_automation_approved(&key));
        assert!(b.loaded_hooks().is_empty());
        assert!(!b.is_automation_approved(&key));
        assert!(
            a.is_automation_approved(&key),
            "another folder's rules never replace this one's snapshot"
        );
        assert_eq!(a.loaded_hooks().len(), 1);
    }

    fn two_hooks() -> &'static str {
        r#"{"hooks": [
            {"name": "Ask", "on": "tab.opening", "match": ["*://ask.test/*"], "run": ["/bin/cat"]},
            {"name": "Echo", "on": "tab.opening", "match": ["*://echo.test/*"], "run": ["/bin/echo"]}
        ]}"#
    }

    fn pending_keys(app: &AppCoordinator) -> Vec<String> {
        app.automation_rules_view()
            .pending
            .iter()
            .map(|rule| rule.key.clone())
            .collect()
    }

    #[test]
    fn a_torn_approvals_file_comes_back_from_its_last_good_copy() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (dir, app) = coordinator_with_hooks(two_hooks());
        let keys = pending_keys(&app);
        assert_eq!(keys.len(), 2);
        let path = dir.path().join(APPROVALS_DOC);
        app.approve_rule(&keys[0]);
        assert!(ardia_fs::durable::flush_path(
            &path,
            Duration::from_secs(10)
        ));
        app.approve_rule(&keys[1]);
        assert!(ardia_fs::durable::flush_path(
            &path,
            Duration::from_secs(10)
        ));
        let saved = read_approvals(&path);
        assert!(keys.iter().all(|key| saved.is_approved(key)));
        let text = std::fs::read(&path).expect("saved");
        std::fs::write(&path, &text[..text.len() / 2]).expect("tear");
        let restored = read_approvals(&path);
        assert!(
            restored.is_approved(&keys[0]),
            "the approval saved before the torn write survives"
        );
    }

    #[test]
    fn approvals_changed_from_many_threads_land_on_disk_as_the_last_change() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (dir, app) = coordinator_with_hooks(two_hooks());
        let keys = pending_keys(&app);
        std::thread::scope(|scope| {
            for round in 0..8 {
                let (app, keys) = (&app, &keys);
                scope.spawn(move || {
                    for step in 0..20 {
                        let key = &keys[(round + step) % keys.len()];
                        if step % 2 == 0 {
                            app.approve_rule(key);
                        } else {
                            app.revoke_approved_rule(key);
                        }
                    }
                });
            }
        });
        let path = dir.path().join(APPROVALS_DOC);
        assert!(ardia_fs::durable::flush_path(
            &path,
            Duration::from_secs(10)
        ));
        let on_disk = read_approvals(&path);
        for key in &keys {
            assert_eq!(
                on_disk.is_approved(key),
                app.is_automation_approved(key),
                "{key}"
            );
        }
    }

    #[test]
    fn hooks_reload_when_the_file_changes_and_keep_the_last_good_set() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let dir = tempfile::tempdir().expect("dir");
        let config = dir.path().join("config");
        std::fs::create_dir_all(&config).expect("config");
        let mut loaded = Loaded::default();
        refresh(&mut loaded, &config, dir.path());
        assert!(loaded.hooks.is_empty());
        std::fs::write(
            config.join(HOOKS_FILE),
            r#"{"hooks": [{"name": "Work", "on": "link.opening", "route": {"profile": "Work"}}]}"#,
        )
        .expect("write");
        refresh(&mut loaded, &config, dir.path());
        assert_eq!(loaded.hooks.len(), 1);
        std::fs::write(config.join(HOOKS_FILE), r#"{"hooks": [{"name": "x"}, 1]}"#).expect("write");
        loaded.hooks_stamp = None;
        refresh(&mut loaded, &config, dir.path());
        assert_eq!(loaded.hooks.len(), 1);
        assert!(!loaded.problems.is_empty());
    }

    #[test]
    fn hot_reads_use_the_snapshot_and_a_detached_refresh_picks_up_edits() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let dir = tempfile::tempdir().expect("dir");
        let config = dir.path().join("config");
        std::fs::create_dir_all(&config).expect("config");
        let slot = Mutex::new(None);
        assert!(read_snapshot(&slot, |_| ()).is_none());
        refresh_detached(&slot, &config, dir.path());
        let first = read_snapshot(&slot, |loaded| loaded.hooks.len()).expect("a snapshot");
        assert_eq!(first.read, 0);
        assert!(!first.stale);
        std::fs::write(
            config.join(HOOKS_FILE),
            r#"{"hooks": [{"name": "Work", "on": "link.opening", "route": {"profile": "Work"}}]}"#,
        )
        .expect("write");
        let unread = read_snapshot(&slot, |loaded| loaded.hooks.len()).expect("a snapshot");
        assert_eq!(unread.read, 0, "a hot read never touches the files");
        refresh_detached(&slot, &config, dir.path());
        let fresh = read_snapshot(&slot, |loaded| loaded.hooks.len()).expect("a snapshot");
        assert_eq!(fresh.read, 1);
        assert!(
            fresh.folders.is_some(),
            "a change asks for the folders once"
        );
        let again = read_snapshot(&slot, |_| ()).expect("a snapshot");
        assert!(again.folders.is_none());
        if let Some(loaded) = slot.lock().as_mut() {
            loaded.refreshed_at = Some(Instant::now() - SNAPSHOT_FRESH_FOR);
        }
        assert!(read_snapshot(&slot, |_| ()).expect("a snapshot").stale);
    }

    #[test]
    fn a_detached_refresh_never_overwrites_an_approval_saved_meanwhile() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let dir = tempfile::tempdir().expect("dir");
        let config = dir.path().join("config");
        std::fs::create_dir_all(&config).expect("config");
        let slot = Mutex::new(None);
        refresh_detached(&slot, &config, dir.path());
        let started = slot.lock().clone().expect("loaded");
        let reread = reread(started, &config, dir.path());
        if let Some(loaded) = slot.lock().as_mut() {
            loaded.generation += 1;
            loaded.problems = vec!["saved meanwhile".into()];
        }
        commit_refresh(&slot, reread);
        assert_eq!(
            slot.lock().as_ref().map(|loaded| loaded.problems.clone()),
            Some(vec!["saved meanwhile".to_owned()])
        );
    }

    #[test]
    fn a_detached_refresh_never_overwrites_a_newer_read() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let dir = tempfile::tempdir().expect("dir");
        let config = dir.path().join("config");
        std::fs::create_dir_all(&config).expect("config");
        let slot = Mutex::new(None);
        refresh_detached(&slot, &config, dir.path());
        let started = slot.lock().clone().expect("loaded");
        let older = reread(started, &config, dir.path());
        std::fs::write(
            config.join(HOOKS_FILE),
            r#"{"hooks": [{"name": "Work", "on": "link.opening", "route": {"profile": "Work"}}]}"#,
        )
        .expect("write");
        if let Some(loaded) = slot.lock().as_mut() {
            refresh(loaded, &config, dir.path());
            loaded.generation += 1;
        }
        assert_eq!(slot.lock().as_ref().map(|l| l.hooks.len()), Some(1));
        commit_refresh(&slot, older);
        assert_eq!(
            slot.lock().as_ref().map(|l| l.hooks.len()),
            Some(1),
            "the older reread is dropped"
        );
        let fresh = reread(slot.lock().clone().expect("loaded"), &config, dir.path());
        commit_refresh(&slot, fresh);
        let again = reread(slot.lock().clone().expect("loaded"), &config, dir.path());
        commit_refresh(&slot, again);
        assert_eq!(slot.lock().as_ref().map(|l| l.hooks.len()), Some(1));
    }

    #[test]
    fn offered_rules_list_hooks_launch_actions_and_providers() {
        let parsed = parse_hooks_text(
            r#"{"hooks": [{"name": "Work", "on": "link.opening", "route": {"profile": "Work"}}]}"#,
        );
        let approvals = Approvals::default();
        let providers = provider_rules(
            &json!([{"title": "Links", "keyword": "l", "url": "https://links.example.com/?q={query}", "suggest": "https://api.example.com/s?q={query}"}]),
            &approvals,
        );
        let rules = offered(
            &parsed.hooks,
            &["newTab".into(), "openSettings".into()],
            &providers,
        );
        let kinds: Vec<&str> = rules.iter().map(|r| r.kind.as_str()).collect();
        assert_eq!(kinds, ["route", "launchAction", "omniboxProvider"]);
        assert_eq!(
            rules[2].summary,
            "Sends what you type after \u{201c}l\u{201d} to api.example.com"
        );
        let mut approved = Approvals::default();
        approved.approve(rules[2].clone(), 1.0);
        let key = rules[2].key.trim_start_matches(OMNIBOX_PROVIDER_PREFIX);
        assert!(is_key_approved(&approved, key));
        assert!(is_key_approved(&approved, &rules[2].key));
        assert!(!is_key_approved(&approved, "route:x"));
    }

    struct Blank;
    impl gpui::Render for Blank {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }

    fn launch_app(
        dir: &std::path::Path,
        reads_config_at_launch: bool,
        actions: &[&str],
        approved: &[&str],
    ) -> std::sync::Arc<AppCoordinator> {
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::actions::Action;
        use ardia_state::ids::IdGen;

        use ardia_state::settings::SettingsPatch;

        std::fs::create_dir_all(dir.join("config")).expect("config");
        let mut approvals = Approvals::default();
        for entry in approved {
            approvals.approve(launch_action_approval(entry).expect("needs approval"), 1.0);
        }
        std::fs::write(dir.join(APPROVALS_DOC), approvals.to_value().to_string())
            .expect("approvals");
        let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
            "bb8-launch",
        )));
        let engine: std::sync::Arc<dyn BrowserEngine> =
            std::sync::Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(
            store,
            engine,
            crate::coordinator::CoordinatorConfig {
                data_dir: Some(dir.to_path_buf()),
                scratch: true,
                reads_config_at_launch,
                ..crate::coordinator::CoordinatorConfig::default()
            },
        );
        app.set_waker(|| {});
        app.dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("launchActions", actions),
            from_sync: false,
        })
        .expect("saved");
        app.start();
        settle(&app);
        app
    }

    fn settle(app: &AppCoordinator) {
        for _ in 0..12 {
            if app.pump().rounds == 0 {
                break;
            }
        }
    }

    fn launch_window(app: &AppCoordinator) -> ardia_state::WindowId {
        crate::control_methods::last_focused_eligible(&app.store().snapshot())
            .expect("launch opens a window")
    }

    fn tab_count(app: &AppCoordinator, window: &ardia_state::WindowId) -> usize {
        app.store().snapshot().windows[window].tab_ids.len()
    }

    fn sidebar_hidden(app: &AppCoordinator, window: &ardia_state::WindowId) -> bool {
        app.store().snapshot().auto_hides_tabs(window.as_str())
    }

    #[gpui::test]
    fn approved_launch_actions_run_once_the_first_window_is_up(cx: &mut gpui::TestAppContext) {
        use ardia_ui::host::UiHost;

        let _scope = crate::control_scope::ControlScope::isolated();
        let started = crate::telemetry::test_client::start_isolated(true);
        let dir = tempfile::tempdir().expect("dir");
        let app = launch_app(
            dir.path(),
            false,
            &[
                "toggleSidebar",
                "duplicateTab",
                "bookmarkPage",
                "togglePageEngine",
                "newTab:x",
            ],
            &["duplicateTab"],
        );
        let window = launch_window(&app);
        let (tabs_before, hidden_before) =
            (tab_count(&app, &window), sidebar_hidden(&app, &window));
        assert!(tabs_before > 0, "the launch window has a tab to duplicate");
        assert_eq!(
            app.store().snapshot().settings.launch_actions.len(),
            5,
            "the actions survive the launch"
        );

        let first: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        app.register_gpui_window(window.clone(), first);
        settle(&app);
        assert_eq!(
            tab_count(&app, &window),
            tabs_before + 1,
            "the approved duplicateTab ran once"
        );
        assert_eq!(
            sidebar_hidden(&app, &window),
            !hidden_before,
            "toggleSidebar needs no approval and ran"
        );

        let second: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        app.register_gpui_window(window.clone(), second);
        settle(&app);
        assert_eq!(
            tab_count(&app, &window),
            tabs_before + 1,
            "a later window doesn't run them again"
        );
        assert_eq!(sidebar_hidden(&app, &window), !hidden_before);

        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(counts.get("launch_actions_ran"), Some(&json!(2)));
        assert_eq!(
            counts.get("launch_actions_awaiting_approval"),
            Some(&json!(2)),
            "approval is checked first, as in the old app"
        );
        assert_eq!(counts.get("launch_actions_refused"), Some(&json!(1)));
        assert_eq!(counts.get("launch_actions_failed"), None);
        drop(started);
    }

    #[gpui::test]
    fn launch_actions_wait_for_config_json_read_at_launch(cx: &mut gpui::TestAppContext) {
        use ardia_ui::host::UiHost;

        let _scope = crate::control_scope::ControlScope::isolated();
        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let dir = tempfile::tempdir().expect("dir");
        let app = launch_app(dir.path(), true, &["toggleSidebar"], &["duplicateTab"]);
        std::fs::write(
            dir.path().join("config").join("config.json"),
            json!({ "settings": { "launchActions": ["duplicateTab"] } }).to_string(),
        )
        .expect("config.json");
        let window = launch_window(&app);
        let (tabs_before, hidden_before) =
            (tab_count(&app, &window), sidebar_hidden(&app, &window));

        let handle: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        app.register_gpui_window(window.clone(), handle);
        settle(&app);
        assert_eq!(
            (tab_count(&app, &window), sidebar_hidden(&app, &window)),
            (tabs_before, hidden_before),
            "nothing runs from the saved list before config.json is read"
        );

        let theme = crate::config_theme::wired(&app, dir.path().join("config"));
        crate::config_theme::read_at_launch(&theme, &std::sync::Arc::downgrade(&app));
        settle(&app);
        assert_eq!(
            app.store().snapshot().settings.launch_actions,
            vec!["duplicateTab".to_owned()]
        );
        assert_eq!(
            tab_count(&app, &window),
            tabs_before + 1,
            "config.json's duplicateTab ran"
        );
        assert_eq!(
            sidebar_hidden(&app, &window),
            hidden_before,
            "the stale saved toggleSidebar didn't"
        );
    }

    #[gpui::test]
    fn a_launch_action_the_window_runs_is_taken_before_the_next_one(cx: &mut gpui::TestAppContext) {
        use ardia_state::actions::Action;
        use ardia_state::windows::Popover;
        use ardia_ui::host::UiHost;

        let _scope = crate::control_scope::ControlScope::isolated();
        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let dir = tempfile::tempdir().expect("dir");
        let app = launch_app(
            dir.path(),
            false,
            &["focusCommandBar", "toggleSidebar"],
            &[],
        );
        let window = launch_window(&app);
        let hidden_before = sidebar_hidden(&app, &window);
        let popover = |app: &AppCoordinator| {
            app.store()
                .snapshot()
                .window(window.as_str())
                .and_then(|w| w.chrome.popover.clone())
        };

        let handle: gpui::AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        app.register_gpui_window(window.clone(), handle);
        settle(&app);
        assert_eq!(
            popover(&app),
            Some(Popover::Custom("command:focusCommandBar".into()))
        );
        assert_eq!(
            sidebar_hidden(&app, &window),
            hidden_before,
            "toggleSidebar waits until the window takes focusCommandBar"
        );

        app.dispatch_action(Action::SetPopover {
            window: window.clone(),
            popover: None,
        })
        .expect("taken");
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while sidebar_hidden(&app, &window) == hidden_before && std::time::Instant::now() < until {
            settle(&app);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            sidebar_hidden(&app, &window),
            !hidden_before,
            "toggleSidebar ran once the window took the first one"
        );
    }
}

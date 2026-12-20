use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ardia_engine::{EngineProfileId, EngineTabId, ExtensionInstallPrompt, ServiceEvent};
use ardia_state::windows::{Toast, ToastKind};
use ardia_state::{Action, BrowserState, ProfileId, WindowId};
use ardia_ui::host_data::ExtensionItem;
use ardia_ui::platform_copy::{PLATFORM, Platform};
use ardia_ui::popovers::toast::{
    PASSWORD_APP_COPY, PASSWORD_APP_DISMISS, PASSWORD_APP_OPEN, is_password_app_action,
    next_toast_id,
};
use ardia_ui::settings::extras::{
    ONE_PASSWORD_APP, ONE_PASSWORD_EXTENSIONS, PAIRING_TITLE, in_applications_folder,
    linux_allow_command, pairing_steps_on, password_app_needs_pairing,
};
use serde_json::Value;

use crate::coordinator::AppCoordinator;

mod told_saves;

pub use told_saves::ToldSaves;

const PENDING: Duration = Duration::from_secs(10 * 60);
const ICON: &str = "key";
pub const TOLD_FILE: &str = "password-app-pairing.json";
pub const TOLD_LIMIT: u64 = 64 * 1024;

pub struct Asked {
    consent: crate::counted::Token,
    at: Instant,
    window: Option<WindowId>,
}

pub type AskKey = (String, String);

pub type Asks = HashMap<AskKey, Asked>;

pub type Told = BTreeSet<String>;

#[derive(Default)]
pub struct ToldState {
    folders: Told,
    saves: ToldSaves,
}

pub fn told_path(data_dir: &Path) -> PathBuf {
    data_dir.join(TOLD_FILE)
}

pub fn read_told(data_dir: Option<&Path>) -> Told {
    data_dir
        .and_then(|dir| {
            crate::opened_file::read_regular(
                &told_path(dir),
                TOLD_LIMIT,
                crate::opened_file::Links::Refuse,
            )
        })
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|value| {
            value.get("told").and_then(Value::as_array).map(|folders| {
                folders
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
        })
        .unwrap_or_default()
}

pub fn save_told(data_dir: &Path, told: &Told) -> bool {
    let body = serde_json::json!({ "told": told }).to_string();
    let Some((staged, mut file)) = create_staged(data_dir) else {
        return false;
    };
    let written = std::io::Write::write_all(&mut file, body.as_bytes())
        .and_then(|()| file.sync_all())
        .is_ok();
    drop(file);
    if written && std::fs::rename(&staged, told_path(data_dir)).is_ok() {
        return true;
    }
    let _ = std::fs::remove_file(&staged);
    false
}

fn create_staged(data_dir: &Path) -> Option<(PathBuf, std::fs::File)> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.subsec_nanos());
    for _ in 0..16 {
        let attempt = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let staged = data_dir.join(format!(
            ".{TOLD_FILE}.{}.{nanos:x}.{attempt}.tmp",
            std::process::id()
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)
        {
            Ok(file) => return Some((staged, file)),
            Err(problem) if problem.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return None,
        }
    }
    None
}

pub fn folders_with_password_extension<'a>(
    lists: impl IntoIterator<Item = (&'a String, &'a [(ExtensionItem, bool)])>,
    told: &Told,
) -> BTreeSet<String> {
    lists
        .into_iter()
        .filter(|(folder, items)| {
            !told.contains(*folder)
                && items
                    .iter()
                    .any(|(item, _)| item.enabled && pairs_with_password_app(&item.id))
        })
        .map(|(folder, _)| folder.clone())
        .collect()
}

#[cfg(test)]
thread_local! {
    static APP_PRESENT_FOR_TESTS: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

fn password_app_present() -> bool {
    #[cfg(test)]
    if let Some(present) = APP_PRESENT_FOR_TESTS.with(std::cell::Cell::get) {
        return present;
    }
    password_app_needs_pairing()
}

pub fn pairs_with_password_app(extension_id: &str) -> bool {
    ONE_PASSWORD_EXTENSIONS.contains(&extension_id)
}

pub fn pairing_toast(now: i64, in_applications: bool) -> Toast {
    pairing_toast_on(PLATFORM, now, in_applications)
}

pub fn pairing_toast_on(platform: Platform, now: i64, in_applications: bool) -> Toast {
    let action = match platform {
        Platform::Linux => PASSWORD_APP_COPY.to_owned(),
        _ => format!("{PASSWORD_APP_OPEN}{ONE_PASSWORD_APP}"),
    };
    Toast {
        id: next_toast_id(),
        kind: ToastKind::Info,
        message: format!(
            "{PAIRING_TITLE}\n{}",
            pairing_steps_on(platform, in_applications)
        ),
        action: Some(action),
        icon: Some(ICON.to_owned()),
        created_at: now,
        expires_at: None,
    }
}

pub(crate) fn shown_profiles(state: &BrowserState) -> Vec<ProfileId> {
    state
        .windows
        .values()
        .filter(|window| window.kind.has_tabs())
        .map(|window| window.profile_id.clone())
        .collect()
}

fn extension_folder(state: &BrowserState, profile: &ProfileId) -> String {
    let original = if profile.is_incognito() {
        profile.incognito_original()
    } else {
        profile.clone()
    };
    state.engine_profile(&original)
}

fn window_showing(
    state: &BrowserState,
    folder: &str,
    preferred: Option<&WindowId>,
) -> Option<WindowId> {
    preferred
        .into_iter()
        .chain(state.focus_order.iter())
        .chain(state.window_order.iter())
        .find(|id| {
            state.window(id.as_str()).is_some_and(|window| {
                window.kind.has_tabs() && extension_folder(state, &window.profile_id) == folder
            })
        })
        .cloned()
}

impl AppCoordinator {
    fn with_asked<R>(&self, run: impl FnOnce(&mut Asks) -> R) -> R {
        run(&mut self.bridge.lock().password_app_asks)
    }

    fn profile_of_engine(&self, state: &BrowserState, id: EngineProfileId) -> Option<ProfileId> {
        state
            .profiles
            .keys()
            .find(|profile| self.engine_profile(profile) == Some(id))
            .cloned()
    }

    fn lists_extension(&self, state: &BrowserState, folder: &str, extension_id: &str) -> bool {
        self.bridge
            .lock()
            .extension_lists
            .iter()
            .any(|(profile, items)| {
                extension_folder(state, profile) == folder
                    && items.iter().any(|(item, _)| item.id == extension_id)
            })
    }

    pub(crate) fn note_password_app_prompt(
        &self,
        profile: Option<EngineProfileId>,
        tab: Option<EngineTabId>,
        prompt: &ExtensionInstallPrompt,
    ) {
        if prompt.kind != "install" || !pairs_with_password_app(&prompt.id) {
            return;
        }
        let state = self.store().snapshot();
        let tab = tab.and_then(|tab| self.state_tab(tab));
        let owner = profile
            .and_then(|id| self.profile_of_engine(&state, id))
            .or_else(|| {
                tab.as_ref()
                    .and_then(|tab| state.tab(tab.as_str()))
                    .map(|tab| tab.profile_id.clone())
            });
        let Some(owner) = owner else {
            return;
        };
        let folder = extension_folder(&state, &owner);
        if self.lists_extension(&state, &folder, &prompt.id) {
            return;
        }
        let window = tab.and_then(|tab| self.window_of(&tab));
        self.with_asked(|asked| {
            asked.insert(
                (folder, prompt.id.clone()),
                Asked {
                    consent: crate::counted::token(),
                    at: Instant::now(),
                    window,
                },
            )
        });
    }

    pub(crate) fn password_app_extension_changed(&self, service: &ServiceEvent) {
        let Some(folder) = service
            .payload
            .get("profile")
            .and_then(Value::as_str)
            .or(service.profile.as_deref())
        else {
            return;
        };
        let changes = service
            .payload
            .get("changes")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_else(|| std::slice::from_ref(&service.payload));
        for change in changes {
            if change.get("event").and_then(Value::as_str) == Some("installed")
                && let Some(id) = change.get("id").and_then(Value::as_str)
            {
                self.show_password_app_pairing(&(folder.to_owned(), id.to_owned()));
            }
        }
    }

    pub(crate) fn password_app_lists_changed(&self) {
        let keys: Vec<AskKey> = self.with_asked(|asked| {
            asked.retain(|_, pending| pending.at.elapsed() <= PENDING);
            asked.keys().cloned().collect()
        });
        let state = self.store().snapshot();
        for key in keys {
            if self.lists_extension(&state, &key.0, &key.1) {
                self.show_password_app_pairing(&key);
            }
        }
        self.offer_pairing_for_existing();
    }

    pub(crate) fn password_app_profile_shown(&self) {
        self.offer_pairing_for_existing();
    }

    fn with_told<R>(&self, run: impl FnOnce(&mut ToldState) -> R) -> R {
        let mut bridge = self.bridge.lock();
        let told = bridge.password_app_told.get_or_insert_with(|| ToldState {
            folders: read_told(self.config.data_dir.as_deref()),
            saves: ToldSaves::default(),
        });
        run(told)
    }

    fn mark_told(&self, folder: &str) {
        self.with_told(|told| {
            if told.folders.insert(folder.to_owned()) {
                told.saves.changed();
            }
        });
        self.save_told_if_needed();
    }

    fn save_told_if_needed(&self) {
        let Some(dir) = self.config.data_dir.clone() else {
            return;
        };
        let Some((generation, snapshot)) = self.with_told(|told| {
            told.saves
                .start()
                .map(|generation| (generation, told.folders.clone()))
        }) else {
            return;
        };
        let me = self.weak();
        let token = crate::counted::token();
        let posted = token.clone();
        let started = crate::counted::thread_under("password-app-told", token, move || {
            let written = save_told(&dir, &snapshot);
            if !written {
                log::warn!("the 1Password pairing notice could not be remembered");
            }
            if let Some(me) = me.upgrade() {
                me.post_under(posted, move |me| me.told_saved(generation, written));
            }
        });
        if started.is_err() {
            self.with_told(|told| told.saves.finished(generation, false));
        }
    }

    fn told_saved(&self, generation: u64, written: bool) {
        self.with_told(|told| told.saves.finished(generation, written));
        if written {
            self.save_told_if_needed();
        }
    }

    fn offer_pairing_for_existing(&self) {
        self.save_told_if_needed();
        let state = self.store().snapshot();
        let lists: Vec<(String, Vec<(ExtensionItem, bool)>)> = self
            .bridge
            .lock()
            .extension_lists
            .iter()
            .map(|(profile, items)| (extension_folder(&state, profile), items.clone()))
            .collect();
        let folders = self.with_told(|told| {
            folders_with_password_extension(
                lists
                    .iter()
                    .map(|(folder, items)| (folder, items.as_slice())),
                &told.folders,
            )
        });
        if folders.is_empty() || !password_app_present() {
            return;
        }
        for folder in folders {
            let Some(window) = window_showing(&state, &folder, None) else {
                continue;
            };
            let consent = crate::counted::token();
            ardia_telemetry::counts::add_for(
                consent.as_ref(),
                "password_app_pairing_shown_existing",
                1,
            );
            self.push_pairing_toast(&state, window);
            self.mark_told(&folder);
        }
    }

    fn show_password_app_pairing(&self, key: &AskKey) {
        let Some(pending) = self.with_asked(|asked| asked.remove(key)) else {
            return;
        };
        if pending.at.elapsed() > PENDING || !password_app_present() {
            return;
        }
        let state = self.store().snapshot();
        let Some(window) = window_showing(&state, &key.0, pending.window.as_ref()) else {
            return;
        };
        ardia_telemetry::counts::add_for(pending.consent.as_ref(), "password_app_pairing_shown", 1);
        self.push_pairing_toast(&state, window);
        self.mark_told(&key.0);
    }

    fn push_pairing_toast(&self, state: &BrowserState, window: WindowId) {
        let shown: Vec<u64> = state
            .window(window.as_str())
            .map(|w| {
                w.chrome
                    .toasts
                    .iter()
                    .filter(|t| t.action.as_deref().is_some_and(is_password_app_action))
                    .map(|t| t.id)
                    .collect()
            })
            .unwrap_or_default();
        for id in shown {
            self.dispatch_quietly(Action::DismissToast {
                window: window.clone(),
                id,
            });
        }
        self.dispatch_quietly(Action::PushToast {
            window,
            toast: pairing_toast(ardia_state::store::now_ms(), in_applications_folder()),
        });
    }

    pub(crate) fn password_app_toast_command(&self, command: &str) -> bool {
        if command == PASSWORD_APP_DISMISS {
            return true;
        }
        if command == PASSWORD_APP_COPY {
            ardia_telemetry::counts::count("password_app_pairing_copied");
            self.copy_text(linux_allow_command());
            return true;
        }
        let Some(path) = command.strip_prefix(PASSWORD_APP_OPEN) else {
            return false;
        };
        ardia_telemetry::counts::count("password_app_pairing_opened");
        self.open_file_path(path);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_ui::popovers::toast::{title_lines, toast_buttons};
    use ardia_ui::settings::extras::LINUX_ALLOWED_BROWSERS;
    use serde_json::json;

    const ONE_PASSWORD: &str = "aeblfdkhhhdcdjpifhhbdiojplfjncoa";

    fn prompt(kind: &str, id: &str) -> ExtensionInstallPrompt {
        ExtensionInstallPrompt {
            request_id: "r".into(),
            id: id.into(),
            kind: kind.into(),
            ..ExtensionInstallPrompt::default()
        }
    }

    fn installed(folder: &str, id: &str) -> ServiceEvent {
        ServiceEvent {
            topic: "extensions.changed".into(),
            profile: Some(folder.into()),
            off_the_record: false,
            payload: json!({"profile": folder, "id": id, "event": "installed"}),
        }
    }

    fn shown() -> u64 {
        shown_counts().0
    }

    fn shown_counts() -> (u64, u64) {
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        let read = |name: &str| counts.get(name).and_then(Value::as_u64).unwrap_or(0);
        (
            read("password_app_pairing_shown"),
            read("password_app_pairing_shown_existing"),
        )
    }

    fn item(id: &str, enabled: bool) -> (ExtensionItem, bool) {
        (
            ExtensionItem {
                id: id.into(),
                enabled,
                ..Default::default()
            },
            false,
        )
    }

    fn pairing_toasts(app: &AppCoordinator, window: &WindowId) -> Vec<u64> {
        app.store()
            .snapshot()
            .window(window.as_str())
            .map(|w| {
                w.chrome
                    .toasts
                    .iter()
                    .filter(|t| t.action.as_deref().is_some_and(is_password_app_action))
                    .map(|t| t.id)
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn the_toast_reads_and_acts_like_the_old_one() {
        let toast = pairing_toast_on(Platform::Mac, 5, true);
        let action = toast.action.clone().expect("an action");
        assert_eq!(
            toast_buttons(&action),
            vec![
                (
                    "Open 1Password",
                    "openPasswordApp:/Applications/1Password.app".to_owned()
                ),
                ("Dismiss", PASSWORD_APP_DISMISS.to_owned()),
            ]
        );
        assert_eq!(title_lines(&toast), Some(1));
        assert_eq!(toast.expires_at, None, "sticky");
        assert_eq!(
            toast.message,
            "Connect to the 1Password app\nThe 1Password app unlocks its extension only in browsers it trusts. Until it trusts Ardia, the extension locks itself on its own timer. In the 1Password app, open Settings › Browser › Add Browser and choose Ardia."
        );
        assert!(
            pairing_toast_on(Platform::Mac, 5, false)
                .message
                .contains("Move Ardia to your Applications folder")
        );
    }

    #[test]
    fn on_linux_the_toast_copies_the_allowed_browsers_command() {
        let toast = pairing_toast_on(Platform::Linux, 5, false);
        let action = toast.action.clone().expect("an action");
        assert_eq!(
            toast_buttons(&action),
            vec![
                ("Copy Command", PASSWORD_APP_COPY.to_owned()),
                ("Dismiss", PASSWORD_APP_DISMISS.to_owned()),
            ]
        );
        assert_eq!(title_lines(&toast), Some(1));
        assert_eq!(toast.expires_at, None, "sticky");
        assert!(toast.message.starts_with(PAIRING_TITLE));
        assert!(toast.message.contains(LINUX_ALLOWED_BROWSERS));
        assert!(!toast.message.contains("Applications folder"));
    }

    #[test]
    fn only_enabled_1password_extensions_in_untold_profiles_ask() {
        let default = "Default".to_owned();
        let work = "Profile 1".to_owned();
        let other = "Profile 2".to_owned();
        let edge = vec![item("dppgmdbiimibapkepcbdbmkaabgiofem", true)];
        let off = vec![item(ONE_PASSWORD, false)];
        let unrelated = vec![item("someotherextensionid", true)];
        let lists = [
            (&default, edge.as_slice()),
            (&work, off.as_slice()),
            (&other, unrelated.as_slice()),
        ];
        assert_eq!(
            folders_with_password_extension(lists, &Told::new()),
            BTreeSet::from([default.clone()])
        );
        assert!(folders_with_password_extension(lists, &Told::from([default.clone()])).is_empty());
    }

    #[test]
    fn the_told_profiles_survive_a_relaunch() {
        let dir = tempfile::tempdir().expect("dir");
        assert!(read_told(None).is_empty());
        assert!(read_told(Some(dir.path())).is_empty());
        let told = Told::from(["Default".to_owned(), "Profile 1".to_owned()]);
        assert!(save_told(dir.path(), &told));
        assert_eq!(read_told(Some(dir.path())), told);
        std::fs::write(told_path(dir.path()), b"not json").expect("write");
        assert!(read_told(Some(dir.path())).is_empty());
        std::fs::write(told_path(dir.path()), br#"{"told": ["Default", 3]}"#).expect("write");
        assert_eq!(
            read_told(Some(dir.path())),
            Told::from(["Default".to_owned()])
        );
    }

    #[test]
    fn the_told_file_is_read_only_as_a_small_regular_file() {
        let dir = tempfile::tempdir().expect("dir");
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let real = elsewhere.path().join("real.json");
        std::fs::write(&real, br#"{"told": ["Default"]}"#).expect("write");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&real, told_path(dir.path())).expect("link");
            assert!(read_told(Some(dir.path())).is_empty(), "a link is refused");
            std::fs::remove_file(told_path(dir.path())).expect("unlink");
        }
        let padding = " ".repeat(usize::try_from(TOLD_LIMIT).expect("limit"));
        std::fs::write(
            told_path(dir.path()),
            format!(r#"{{"told": ["Default"]}}{padding}"#),
        )
        .expect("write");
        assert!(read_told(Some(dir.path())).is_empty(), "too big is refused");
        assert!(!save_told(
            &dir.path().join("missing"),
            &Told::from(["Default".to_owned()])
        ));
        assert!(
            std::fs::read_dir(dir.path())
                .expect("list")
                .flatten()
                .all(|entry| !entry.file_name().to_string_lossy().ends_with(".tmp")),
            "no staged file is left behind"
        );
    }

    #[cfg(unix)]
    #[test]
    fn saving_the_told_file_replaces_a_link_instead_of_writing_through_it() {
        let dir = tempfile::tempdir().expect("dir");
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let target = elsewhere.path().join("target");
        std::fs::write(&target, "keep me").expect("write");
        std::os::unix::fs::symlink(&target, told_path(dir.path())).expect("link");
        let told = Told::from(["Default".to_owned()]);
        assert!(save_told(dir.path(), &told));
        assert_eq!(std::fs::read_to_string(&target).expect("read"), "keep me");
        assert!(
            std::fs::symlink_metadata(told_path(dir.path()))
                .expect("meta")
                .is_file()
        );
        assert_eq!(read_told(Some(dir.path())), told);
        assert!(
            save_told(dir.path(), &Told::new()),
            "a second save replaces the first"
        );
        assert!(read_told(Some(dir.path())).is_empty());
        assert_eq!(
            std::fs::read_dir(dir.path()).expect("list").count(),
            1,
            "only the told file is left"
        );
    }

    #[cfg(unix)]
    fn make_fifo(path: &Path) {
        assert!(
            std::process::Command::new("mkfifo")
                .arg(path)
                .status()
                .expect("mkfifo runs")
                .success()
        );
    }

    #[cfg(unix)]
    fn run_allow_script(dir: &Path) -> bool {
        run_allow_script_with(dir, None)
    }

    #[cfg(unix)]
    fn run_allow_script_with(dir: &Path, tools_first: Option<&Path>) -> bool {
        let script = ardia_ui::settings::extras::linux_allow_script(
            dir.to_str().expect("utf-8 path"),
            false,
        );
        let mut command = std::process::Command::new("sh");
        if let Some(tools) = tools_first {
            let path = std::env::var("PATH").unwrap_or_default();
            command.env("PATH", format!("{}:{path}", tools.display()));
        }
        command
            .arg("-c")
            .arg(format!("umask 077; {script}"))
            .stderr(std::process::Stdio::null())
            .status()
            .expect("sh runs")
            .success()
    }

    #[cfg(unix)]
    #[test]
    fn the_linux_allow_script_adds_ardia_once_on_its_own_line_and_refuses_links() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().expect("dir");
        let dir = root.path().join("1password");
        let file = dir.join("custom_allowed_browsers");
        let mode =
            |path: &Path| std::fs::metadata(path).expect("meta").permissions().mode() & 0o777;

        assert!(run_allow_script(&dir));
        assert_eq!(std::fs::read_to_string(&file).expect("read"), "ardia\n");
        assert_eq!(mode(&dir), 0o755, "readable under a strict umask");
        assert_eq!(mode(&file), 0o644, "readable under a strict umask");
        assert!(run_allow_script(&dir));
        assert_eq!(
            std::fs::read_to_string(&file).expect("read"),
            "ardia\n",
            "a rerun adds nothing"
        );

        std::fs::write(&file, "vivaldi-bin").expect("write");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        assert!(run_allow_script(&dir));
        assert_eq!(
            std::fs::read_to_string(&file).expect("read"),
            "vivaldi-bin\nardia\n"
        );
        assert_eq!(mode(&file), 0o644);

        let elsewhere = root.path().join("elsewhere");
        std::fs::write(&elsewhere, "brave\n").expect("write");
        std::fs::remove_file(&file).expect("remove");
        std::os::unix::fs::symlink(&elsewhere, &file).expect("link");
        assert!(!run_allow_script(&dir), "a linked file is refused");
        assert_eq!(
            std::fs::read_to_string(&elsewhere).expect("read"),
            "brave\n"
        );

        let target = root.path().join("target");
        std::fs::create_dir(&target).expect("dir");
        let linked = root.path().join("linked");
        std::os::unix::fs::symlink(&target, &linked).expect("link");
        assert!(!run_allow_script(&linked), "a linked folder is refused");
        assert!(!target.join("custom_allowed_browsers").exists());
        std::fs::remove_file(&file).expect("unlink");
        std::fs::create_dir(&file).expect("dir");
        assert!(
            !run_allow_script(&dir),
            "a folder in place of the file is refused"
        );
        std::fs::remove_dir(&file).expect("rmdir");
        make_fifo(&file);
        assert!(
            !run_allow_script(&dir),
            "a pipe in place of the file is refused"
        );
        std::fs::remove_file(&file).expect("unlink");

        let outside = root.path().join("outside");
        std::fs::write(&outside, "secret\n").expect("write");
        std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        std::fs::hard_link(&outside, &file).expect("hard link");
        assert!(!run_allow_script(&dir), "a hard-linked file is refused");
        assert_eq!(std::fs::read_to_string(&outside).expect("read"), "secret\n");
        assert_eq!(mode(&outside), 0o600);
        std::fs::remove_file(&file).expect("unlink");

        for loose in [0o777, 0o775, 0o757] {
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(loose)).expect("chmod");
            assert!(!run_allow_script(&dir), "a {loose:o} folder is refused");
            assert_eq!(mode(&dir), loose, "a refused folder is left as it was");
            assert!(!file.exists(), "nothing is made inside it");
        }
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("chmod");

        let plain = root.path().join("plain");
        std::fs::write(&plain, "").expect("write");
        assert!(
            !run_allow_script(&plain),
            "a file in place of the folder is refused"
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_linux_allow_script_never_promotes_a_file_others_could_change() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().expect("dir");
        let dir = root.path().join("1password");
        let file = dir.join("custom_allowed_browsers");
        let chmod = |path: &Path, mode: u32| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
        };
        let mode =
            |path: &Path| std::fs::metadata(path).expect("meta").permissions().mode() & 0o777;
        std::fs::create_dir(&dir).expect("dir");
        chmod(&dir, 0o755);

        for writable in [0o666, 0o664, 0o646] {
            std::fs::write(&file, "brave\n").expect("write");
            chmod(&file, writable);
            assert!(!run_allow_script(&dir), "mode {writable:o} is refused");
            assert_eq!(std::fs::read_to_string(&file).expect("read"), "brave\n");
            assert_eq!(mode(&file), writable, "mode {writable:o} is left alone");
        }

        chmod(&file, 0o644);
        chmod(&dir, 0o777);
        for attempt in ["first", "second"] {
            assert!(
                !run_allow_script(&dir),
                "a folder others could write to is refused on the {attempt} run"
            );
            assert_eq!(std::fs::read_to_string(&file).expect("read"), "brave\n");
            assert_eq!(mode(&dir), 0o777, "the refused folder is left as it was");
            assert_eq!(mode(&file), 0o644);
        }

        chmod(&dir, 0o755);
        assert!(
            run_allow_script(&dir),
            "once its owner locks the folder down, its file is trusted"
        );
        assert_eq!(
            std::fs::read_to_string(&file).expect("read"),
            "brave\nardia\n"
        );

        for restricted in [0o700, 0o750] {
            chmod(&dir, restricted);
            assert_eq!(
                ardia_ui::settings::extras::read_allowed_browsers(&dir, false),
                None,
                "a {restricted:o} folder is hidden from the reader until opened"
            );
            assert!(
                run_allow_script(&dir),
                "a trusted {restricted:o} folder is opened to 0755"
            );
            assert_eq!(mode(&dir), 0o755);
            assert_eq!(
                ardia_ui::settings::extras::read_allowed_browsers(&dir, false).as_deref(),
                Some("brave\nardia\n")
            );
        }

        let tools = root.path().join("tools");
        std::fs::create_dir(&tools).expect("dir");
        let broken_find = tools.join("find");
        std::fs::write(&broken_find, "#!/bin/sh\nexit 1\n").expect("write");
        chmod(&broken_find, 0o755);
        std::fs::write(&file, "brave\n").expect("write");
        assert!(
            !run_allow_script_with(&dir, Some(&tools)),
            "an unreadable link count fails closed"
        );
        assert_eq!(std::fs::read_to_string(&file).expect("read"), "brave\n");
    }

    #[cfg(unix)]
    #[test]
    fn the_linux_allow_script_ends_a_line_that_ends_in_nul() {
        let root = tempfile::tempdir().expect("dir");
        let dir = root.path().join("1password");
        let file = dir.join("custom_allowed_browsers");
        assert!(run_allow_script(&dir));
        std::fs::write(&file, b"brave\0").expect("write");
        assert!(run_allow_script(&dir));
        assert_eq!(std::fs::read(&file).expect("read"), b"brave\0\nardia\n");
        assert!(run_allow_script(&dir));
        assert_eq!(
            std::fs::read(&file).expect("read"),
            b"brave\0\nardia\n",
            "a rerun adds nothing"
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_linux_allowlist_is_trusted_only_when_others_cannot_change_it() {
        use ardia_ui::settings::extras::{ALLOWED_BROWSERS_LIMIT, read_allowed_browsers};
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().expect("dir");
        let dir = root.path().join("1password");
        let file = dir.join("custom_allowed_browsers");
        let chmod = |path: &Path, mode: u32| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
        };
        std::fs::create_dir(&dir).expect("dir");
        std::fs::write(&file, "ardia\n").expect("write");
        chmod(&dir, 0o755);
        chmod(&file, 0o644);
        assert_eq!(
            read_allowed_browsers(&dir, false).as_deref(),
            Some("ardia\n")
        );
        assert_eq!(
            read_allowed_browsers(&dir, true),
            None,
            "a test user is not root"
        );

        chmod(&file, 0o666);
        assert_eq!(read_allowed_browsers(&dir, false), None, "world writable");
        chmod(&file, 0o600);
        assert_eq!(
            read_allowed_browsers(&dir, false),
            None,
            "unreadable to 1Password"
        );
        chmod(&file, 0o644);
        chmod(&dir, 0o775);
        assert_eq!(
            read_allowed_browsers(&dir, false),
            None,
            "group writable folder"
        );
        chmod(&dir, 0o755);

        let padding = "#".repeat(usize::try_from(ALLOWED_BROWSERS_LIMIT).expect("limit"));
        std::fs::write(&file, format!("ardia\n{padding}")).expect("write");
        assert_eq!(read_allowed_browsers(&dir, false), None, "too big");

        let elsewhere = root.path().join("elsewhere");
        std::fs::write(&elsewhere, "ardia\n").expect("write");
        chmod(&elsewhere, 0o644);
        std::fs::remove_file(&file).expect("remove");
        std::os::unix::fs::symlink(&elsewhere, &file).expect("link");
        assert_eq!(read_allowed_browsers(&dir, false), None, "a linked file");
        std::fs::remove_file(&file).expect("unlink");
        make_fifo(&file);
        chmod(&file, 0o644);
        assert_eq!(
            read_allowed_browsers(&dir, false),
            None,
            "a pipe is refused without blocking"
        );
        std::fs::remove_file(&file).expect("unlink");
        std::fs::create_dir(&file).expect("dir");
        chmod(&file, 0o755);
        assert_eq!(read_allowed_browsers(&dir, false), None, "a folder");
    }

    fn told_saves_of(app: &AppCoordinator) -> ToldSaves {
        app.with_told(|told| told.saves)
    }

    #[test]
    fn remembering_a_told_profile_writes_off_the_calling_thread_and_settles() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (app, _engine) = crate::coordinator::tests::unstarted_app_with(
            "told-off-thread",
            crate::CoordinatorConfig {
                data_dir: Some(dir.path().to_path_buf()),
                ..crate::CoordinatorConfig::default()
            },
        );
        app.mark_told("Default");
        app.mark_told("Work");
        let first = told_saves_of(&app);
        assert_eq!(
            first.writing(),
            Some(1),
            "the first save is still in flight when mark_told returns"
        );
        assert_eq!(first.latest(), 2);
        assert_eq!(first.saved(), 0);
        let deadline = Instant::now() + Duration::from_secs(10);
        while told_saves_of(&app).unsaved() {
            assert!(Instant::now() < deadline, "the told file settles");
            app.pump();
            std::thread::yield_now();
        }
        let settled = told_saves_of(&app);
        assert_eq!(settled.writing(), None);
        assert_eq!(settled.saved(), 2);
        assert_eq!(
            read_told(Some(dir.path())),
            Told::from(["Default".to_owned(), "Work".to_owned()])
        );
    }

    #[test]
    fn switching_a_window_to_a_profile_with_1password_asks_there() {
        let _started = crate::telemetry::test_client::start(true);
        APP_PRESENT_FOR_TESTS.with(|present| present.set(Some(true)));
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let window = app.window_of(&world.front).expect("a window");
        let work = app
            .dispatch_action(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .expect("created")
            .profile
            .expect("a profile");
        shown_counts();

        app.bridge
            .lock()
            .extension_lists
            .insert(work.clone(), vec![item(ONE_PASSWORD, true)]);
        app.password_app_lists_changed();
        assert!(
            pairing_toasts(app, &window).is_empty(),
            "no window shows Work yet"
        );
        assert_eq!(shown_counts(), (0, 0));

        app.dispatch_action(Action::SwitchProfile {
            window: window.clone(),
            profile: work,
        })
        .expect("switched");
        world.pump();
        assert_eq!(
            pairing_toasts(app, &window).len(),
            1,
            "asked once Work shows"
        );
        assert_eq!(shown_counts(), (0, 1));

        APP_PRESENT_FOR_TESTS.with(|present| present.set(None));
        app.bridge.lock().extension_lists.clear();
        app.with_asked(|asked| asked.clear());
    }

    #[test]
    fn opening_a_window_on_a_profile_with_1password_asks_there() {
        let _started = crate::telemetry::test_client::start(true);
        APP_PRESENT_FOR_TESTS.with(|present| present.set(Some(true)));
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let first = app.window_of(&world.front).expect("a window");
        let work = app
            .dispatch_action(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .expect("created")
            .profile
            .expect("a profile");
        shown_counts();

        app.bridge
            .lock()
            .extension_lists
            .insert(work.clone(), vec![item(ONE_PASSWORD, true)]);
        app.password_app_lists_changed();
        assert_eq!(shown_counts(), (0, 0), "no window shows Work yet");

        let opened = app
            .dispatch_action(Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: Some(work),
                url: None,
                frame: None,
            })
            .expect("opened")
            .window
            .expect("a window");
        world.pump();
        assert_eq!(
            pairing_toasts(app, &opened).len(),
            1,
            "asked in the new window"
        );
        assert!(pairing_toasts(app, &first).is_empty());
        assert_eq!(shown_counts(), (0, 1));

        APP_PRESENT_FOR_TESTS.with(|present| present.set(None));
        app.bridge.lock().extension_lists.clear();
        app.with_asked(|asked| asked.clear());
    }

    #[test]
    fn restoring_a_closed_window_asks_but_restoring_a_tab_does_not() {
        let _started = crate::telemetry::test_client::start(true);
        APP_PRESENT_FOR_TESTS.with(|present| present.set(Some(true)));
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let first = app.window_of(&world.front).expect("a window");
        let work = app
            .dispatch_action(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .expect("created")
            .profile
            .expect("a profile");
        let work_window = app
            .dispatch_action(Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: Some(work.clone()),
                url: Some("https://example.com/".into()),
                frame: None,
            })
            .expect("opened")
            .window
            .expect("a window");
        world.pump();
        app.dispatch_action(Action::CloseWindow {
            window: work_window,
        })
        .expect("closed");
        world.pump();
        let tab = app
            .dispatch_action(Action::NewTab {
                window: first.clone(),
                tab: ardia_state::actions::NewTab {
                    url: Some("https://example.org/".into()),
                    ..Default::default()
                },
            })
            .expect("tab")
            .tab
            .expect("a tab");
        world.pump();
        app.dispatch_action(Action::CloseTabs {
            tabs: vec![tab],
            last_closes_window: false,
        })
        .expect("closed");
        world.pump();
        shown_counts();

        app.bridge
            .lock()
            .extension_lists
            .insert(work, vec![item(ONE_PASSWORD, true)]);
        app.password_app_lists_changed();
        assert_eq!(shown_counts(), (0, 0), "no window shows Work yet");

        let reopened = app
            .dispatch_action(Action::ReopenClosed {
                window: Some(first.clone()),
            })
            .expect("reopened")
            .reopened;
        world.pump();
        assert!(matches!(
            reopened,
            Some(ardia_state::actions::Reopened::Tab(_))
        ));
        assert_eq!(shown_counts(), (0, 0), "a tab shows no new profile");

        let reopened = app
            .dispatch_action(Action::ReopenClosed { window: None })
            .expect("reopened")
            .reopened;
        world.pump();
        let Some(ardia_state::actions::Reopened::Window(restored)) = reopened else {
            panic!("expected the Work window back, got {reopened:?}");
        };
        assert_eq!(
            pairing_toasts(app, &restored).len(),
            1,
            "asked in the restored window"
        );
        assert!(pairing_toasts(app, &first).is_empty());
        assert_eq!(shown_counts(), (0, 1));

        APP_PRESENT_FOR_TESTS.with(|present| present.set(None));
        app.bridge.lock().extension_lists.clear();
        app.with_asked(|asked| asked.clear());
    }

    #[test]
    fn reopening_the_last_closed_window_from_the_dock_asks_there() {
        let _started = crate::telemetry::test_client::start(true);
        APP_PRESENT_FOR_TESTS.with(|present| present.set(Some(true)));
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let first = app.window_of(&world.front).expect("a window");
        let work = work_profile(app);
        let work_window = app
            .dispatch_action(Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: Some(work.clone()),
                url: Some("https://example.com/".into()),
                frame: None,
            })
            .expect("opened")
            .window
            .expect("a window");
        world.pump();
        app.dispatch_action(Action::CloseWindow { window: first })
            .expect("closed first");
        app.dispatch_action(Action::CloseWindow {
            window: work_window,
        })
        .expect("closed work");
        world.pump();
        shown_counts();

        app.bridge
            .lock()
            .extension_lists
            .insert(work.clone(), vec![item(ONE_PASSWORD, true)]);
        app.password_app_lists_changed();
        assert_eq!(shown_counts(), (0, 0), "no window shows Work yet");

        app.dispatch_quietly(Action::OpenLastWindowOrNew);
        world.pump();
        let restored = app
            .store()
            .snapshot()
            .main_window_for(Some(&work))
            .cloned()
            .expect("the Work window returns");
        assert_eq!(
            pairing_toasts(app, &restored).len(),
            1,
            "asked in the restored window"
        );
        assert_eq!(shown_counts(), (0, 1));

        app.dispatch_quietly(Action::OpenLastWindowOrNew);
        world.pump();
        assert_eq!(shown_counts(), (0, 0), "refocusing stays quiet");

        APP_PRESENT_FOR_TESTS.with(|present| present.set(None));
        app.bridge.lock().extension_lists.clear();
        app.with_asked(|asked| asked.clear());
    }

    fn work_profile(app: &AppCoordinator) -> ProfileId {
        app.dispatch_action(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .expect("created")
        .profile
        .expect("a profile")
    }

    fn closed_tab_entry(
        world: &crate::tab_lifecycle::tests::World,
        window: &WindowId,
        url: &str,
    ) -> ardia_state::EntryId {
        let app = &world.app;
        let tab = app
            .dispatch_action(Action::NewTab {
                window: window.clone(),
                tab: ardia_state::actions::NewTab {
                    url: Some(url.into()),
                    ..Default::default()
                },
            })
            .expect("tab")
            .tab
            .expect("a tab");
        world.pump();
        app.dispatch_action(Action::CloseTabs {
            tabs: vec![tab],
            last_closes_window: false,
        })
        .expect("closed");
        world.pump();
        app.store()
            .snapshot()
            .closed
            .tabs
            .iter()
            .find(|closed| closed.tab.url == url)
            .map(|closed| closed.id.clone())
            .expect("a closed tab")
    }

    fn all_pairing_toasts(app: &AppCoordinator) -> usize {
        let state = app.store().snapshot();
        state
            .window_order
            .iter()
            .map(|window| pairing_toasts(app, window).len())
            .sum()
    }

    #[test]
    fn restoring_a_closed_window_by_its_entry_asks_there() {
        let _started = crate::telemetry::test_client::start(true);
        APP_PRESENT_FOR_TESTS.with(|present| present.set(Some(true)));
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let work = work_profile(app);
        let work_window = app
            .dispatch_action(Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: Some(work.clone()),
                url: Some("https://example.com/".into()),
                frame: None,
            })
            .expect("opened")
            .window
            .expect("a window");
        world.pump();
        app.dispatch_action(Action::CloseWindow {
            window: work_window,
        })
        .expect("closed");
        world.pump();
        let entry = app
            .store()
            .snapshot()
            .closed
            .windows
            .iter()
            .find(|closed| closed.window.profile_id.as_ref() == Some(&work))
            .map(|closed| closed.id.clone())
            .expect("the closed Work window");
        shown_counts();

        app.bridge
            .lock()
            .extension_lists
            .insert(work, vec![item(ONE_PASSWORD, true)]);
        app.password_app_lists_changed();
        assert_eq!(shown_counts(), (0, 0), "no window shows Work yet");

        app.dispatch_action(Action::RestoreClosed {
            id: entry,
            window: None,
        })
        .expect("restored");
        world.pump();
        assert_eq!(all_pairing_toasts(app), 1, "asked in the restored window");
        assert_eq!(shown_counts(), (0, 1));

        APP_PRESENT_FOR_TESTS.with(|present| present.set(None));
        app.bridge.lock().extension_lists.clear();
        app.with_asked(|asked| asked.clear());
    }

    #[test]
    fn restoring_a_tab_asks_only_when_it_brings_another_profile_into_view() {
        let _started = crate::telemetry::test_client::start(true);
        APP_PRESENT_FOR_TESTS.with(|present| present.set(Some(true)));
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let first = app.window_of(&world.front).expect("a window");
        let home = app
            .store()
            .snapshot()
            .tab(world.front.as_str())
            .expect("tab")
            .profile_id
            .clone();
        let work = work_profile(app);
        app.dispatch_action(Action::SwitchProfile {
            window: first.clone(),
            profile: work.clone(),
        })
        .expect("switched");
        world.pump();
        let work_entry = closed_tab_entry(&world, &first, "https://example.net/");
        app.dispatch_action(Action::SwitchProfile {
            window: first.clone(),
            profile: home,
        })
        .expect("switched back");
        world.pump();
        let home_entry = closed_tab_entry(&world, &first, "https://example.org/");
        shown_counts();

        app.bridge
            .lock()
            .extension_lists
            .insert(work, vec![item(ONE_PASSWORD, true)]);
        app.password_app_lists_changed();
        assert_eq!(shown_counts(), (0, 0), "no window shows Work yet");

        app.dispatch_action(Action::RestoreClosed {
            id: home_entry,
            window: Some(first.clone()),
        })
        .expect("restored");
        world.pump();
        assert_eq!(
            shown_counts(),
            (0, 0),
            "a tab of the shown profile asks nothing"
        );

        app.dispatch_action(Action::RestoreClosed {
            id: work_entry,
            window: Some(first),
        })
        .expect("restored");
        world.pump();
        assert_eq!(all_pairing_toasts(app), 1, "asked where Work now shows");
        assert_eq!(shown_counts(), (0, 1));

        APP_PRESENT_FOR_TESTS.with(|present| present.set(None));
        app.bridge.lock().extension_lists.clear();
        app.with_asked(|asked| asked.clear());
    }

    #[test]
    fn an_imported_1password_extension_asks_once_per_profile() {
        let _started = crate::telemetry::test_client::start(true);
        APP_PRESENT_FOR_TESTS.with(|present| present.set(Some(true)));
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let state = app.store().snapshot();
        let window = app.window_of(&world.front).expect("a window");
        let profile = state
            .tab(world.front.as_str())
            .expect("tab")
            .profile_id
            .clone();
        shown_counts();

        app.bridge
            .lock()
            .extension_lists
            .insert(profile.clone(), vec![item(ONE_PASSWORD, false)]);
        app.password_app_lists_changed();
        assert!(pairing_toasts(app, &window).is_empty(), "a turned off one");

        APP_PRESENT_FOR_TESTS.with(|present| present.set(Some(false)));
        app.bridge
            .lock()
            .extension_lists
            .insert(profile, vec![item(ONE_PASSWORD, true)]);
        app.password_app_lists_changed();
        assert!(pairing_toasts(app, &window).is_empty(), "no 1Password app");

        APP_PRESENT_FOR_TESTS.with(|present| present.set(Some(true)));
        app.password_app_lists_changed();
        let toasts = pairing_toasts(app, &window);
        assert_eq!(toasts.len(), 1, "no store install, still asked");
        assert_eq!(shown_counts(), (0, 1));

        app.password_app_lists_changed();
        assert_eq!(pairing_toasts(app, &window), toasts, "asked once");
        app.dispatch_quietly(Action::DismissToast {
            window: window.clone(),
            id: toasts[0],
        });
        app.password_app_lists_changed();
        assert!(
            pairing_toasts(app, &window).is_empty(),
            "dismissed stays gone"
        );
        assert_eq!(shown_counts(), (0, 0));

        APP_PRESENT_FOR_TESTS.with(|present| present.set(None));
        app.bridge.lock().extension_lists.clear();
        app.with_asked(|asked| asked.clear());
    }

    #[test]
    fn a_store_install_of_1password_shows_the_pairing_toast_once_in_its_window() {
        let _started = crate::telemetry::test_client::start(true);
        APP_PRESENT_FOR_TESTS.with(|present| present.set(Some(true)));
        let world = crate::tab_lifecycle::tests::World::new(0);
        let app = &world.app;
        let state = app.store().snapshot();
        let window = app.window_of(&world.front).expect("a window");
        let profile = state
            .tab(world.front.as_str())
            .expect("tab")
            .profile_id
            .clone();
        let folder = extension_folder(&state, &profile);
        let pairing = || pairing_toasts(app, &window).len();
        shown();
        let tab = Some(world.engine_tab(&world.front));
        app.note_password_app_prompt(None, tab, &prompt("install", "someotherextensionid"));
        app.note_password_app_prompt(None, tab, &prompt("permissions", ONE_PASSWORD));
        app.password_app_extension_changed(&installed(&folder, "someotherextensionid"));
        app.password_app_extension_changed(&installed(&folder, ONE_PASSWORD));
        assert_eq!(pairing(), 0, "only a 1Password install asks");
        app.note_password_app_prompt(None, tab, &prompt("install", ONE_PASSWORD));
        app.password_app_extension_changed(&installed("someone-else", ONE_PASSWORD));
        assert_eq!(pairing(), 0, "another profile's install");
        let mut batch = installed(&folder, ONE_PASSWORD);
        batch.payload = json!({"changes": [
            {"id": "another", "event": "loaded"},
            {"id": ONE_PASSWORD, "event": "installed"}
        ]});
        app.password_app_extension_changed(&batch);
        assert_eq!(pairing(), 1);
        assert_eq!(shown(), 1);
        app.password_app_extension_changed(&installed(&folder, ONE_PASSWORD));
        assert_eq!(pairing(), 1, "shown once per install");
        assert!(app.password_app_toast_command(PASSWORD_APP_DISMISS));
        assert!(!app.password_app_toast_command("somethingElse"));

        app.note_password_app_prompt(None, tab, &prompt("install", ONE_PASSWORD));
        app.bridge.lock().extension_lists.insert(
            profile,
            vec![(
                ardia_ui::host_data::ExtensionItem {
                    id: ONE_PASSWORD.into(),
                    ..Default::default()
                },
                false,
            )],
        );
        app.password_app_lists_changed();
        assert_eq!(pairing(), 1, "the same window keeps one pairing toast");
        assert_eq!(shown(), 1, "a list refresh catches a missed install event");

        app.note_password_app_prompt(None, tab, &prompt("install", ONE_PASSWORD));
        app.password_app_extension_changed(&installed(&folder, ONE_PASSWORD));
        assert_eq!(shown(), 0, "already installed, nothing to ask");

        app.bridge.lock().extension_lists.clear();
        APP_PRESENT_FOR_TESTS.with(|present| present.set(Some(false)));
        app.note_password_app_prompt(None, tab, &prompt("install", ONE_PASSWORD));
        app.password_app_extension_changed(&installed(&folder, ONE_PASSWORD));
        assert_eq!(shown(), 0, "no 1Password app, no toast");
        APP_PRESENT_FOR_TESTS.with(|present| present.set(None));
        app.with_asked(|asked| asked.clear());
    }
}

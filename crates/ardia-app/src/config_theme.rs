use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

use ardia_theme::theme_file::{self, ThemeRoles};
use ardia_ui::host_data::HostTopics;
use parking_lot::Mutex;
use serde_json::Value;

use crate::coordinator::AppCoordinator;

pub const MAX_FILE: usize = 1 << 20;
pub const CONFIG_FILE: &str = "config.json";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThemeName {
    Own,
    File(String),
}

impl ThemeName {
    fn key(&self) -> String {
        match self {
            ThemeName::Own => String::new(),
            ThemeName::File(name) => name.clone(),
        }
    }
}

fn file_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

pub fn theme_name(value: Option<&Value>) -> Result<ThemeName, String> {
    match value {
        None | Some(Value::Null) => Ok(ThemeName::Own),
        Some(Value::String(name)) if name.starts_with("plugin:") => Err(format!(
            "{CONFIG_FILE}: plugin themes ({name}) are no longer supported; set theme to null or choose a file under themes/"
        )),
        Some(Value::String(name)) => file_name(name)
            .then(|| ThemeName::File(name.clone()))
            .ok_or_else(|| format!("{CONFIG_FILE}: theme {name} isn't a theme name")),
        Some(_) => Err(format!("{CONFIG_FILE}: theme must be a theme name or null")),
    }
}

pub enum Read {
    Missing,
    Text(String),
    Problem(&'static str),
}

pub fn read_regular(path: &Path) -> Read {
    use crate::fs_modes::OpenFlags;
    use std::io::Read as _;
    let file = match std::fs::OpenOptions::new()
        .read(true)
        .open_flags(crate::fs_modes::NO_WAIT)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Read::Missing,
        Err(_) => return Read::Problem("can't be read"),
    };
    let Ok(meta) = file.metadata() else {
        return Read::Problem("can't be read");
    };
    if !meta.is_file() {
        return Read::Problem("isn't a regular file");
    }
    if meta.len() > MAX_FILE as u64 {
        return Read::Problem("is over 1 MB");
    }
    let mut bytes = Vec::new();
    if file
        .take(MAX_FILE as u64 + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return Read::Problem("can't be read");
    }
    if bytes.len() > MAX_FILE {
        return Read::Problem("is over 1 MB");
    }
    match String::from_utf8(bytes) {
        Ok(text) => Read::Text(text),
        Err(_) => Read::Problem("can't be read"),
    }
}

#[derive(Default)]
struct Shown {
    choice: Option<(ThemeName, PathBuf)>,
    last_good: HashMap<PathBuf, ThemeRoles>,
    problems: Vec<String>,
}

pub struct ConfigTheme {
    config_dir: PathBuf,
    cli_dir: Option<PathBuf>,
    on_change: Box<dyn Fn() + Send + Sync>,
    shown: Mutex<Shown>,
    reconciling: Mutex<()>,
    stopped: std::sync::atomic::AtomicBool,
    watcher: Mutex<Option<crate::folder_watch::FolderWatcher>>,
    watched: Mutex<Vec<String>>,
    problems_hook: Mutex<Option<ProblemsHook>>,
    width_hook: Mutex<Option<WidthHook>>,
    settings_hook: Mutex<Option<SettingsHook>>,
    folder_hook: Mutex<Option<FolderHook>>,
}

type FolderHook = Arc<dyn Fn() + Send + Sync>;

type SettingsHook = Arc<dyn Fn(&serde_json::Map<String, Value>) -> Vec<String> + Send + Sync>;

type WidthHook = Arc<dyn Fn(f32) + Send + Sync>;

type ProblemsHook = Arc<dyn Fn(Vec<String>) + Send + Sync>;

impl ConfigTheme {
    pub fn new(config_dir: PathBuf, on_change: impl Fn() + Send + Sync + 'static) -> Self {
        ConfigTheme {
            config_dir,
            cli_dir: None,
            on_change: Box::new(on_change),
            shown: Mutex::new(Shown::default()),
            reconciling: Mutex::new(()),
            stopped: std::sync::atomic::AtomicBool::new(false),
            watcher: Mutex::new(None),
            watched: Mutex::new(Vec::new()),
            problems_hook: Mutex::new(None),
            width_hook: Mutex::new(None),
            settings_hook: Mutex::new(None),
            folder_hook: Mutex::new(None),
        }
    }

    fn with_linux_cli(mut self, config_home: Option<PathBuf>) -> Self {
        let root = config_home
            .filter(|path| path.is_absolute())
            .map(|home| home.join("ardia"))
            .unwrap_or_else(|| self.config_dir.clone());
        self.cli_dir = Some(root.join("config"));
        self
    }

    pub fn on_folder_changed(&self, hook: impl Fn() + Send + Sync + 'static) {
        *self.folder_hook.lock() = Some(Arc::new(hook));
    }

    fn tell_folder_changed(&self) {
        let hook = self.folder_hook.lock().clone();
        if let Some(hook) = hook {
            hook();
        }
    }

    pub fn on_problems(&self, hook: impl Fn(Vec<String>) + Send + Sync + 'static) {
        *self.problems_hook.lock() = Some(Arc::new(hook));
    }

    pub fn on_settings(
        &self,
        hook: impl Fn(&serde_json::Map<String, Value>) -> Vec<String> + Send + Sync + 'static,
    ) {
        *self.settings_hook.lock() = Some(Arc::new(hook));
    }

    fn read_settings(&self, doc: &serde_json::Map<String, Value>) -> Vec<String> {
        let hook = self.settings_hook.lock().clone();
        hook.map(|hook| hook(doc)).unwrap_or_default()
    }

    pub fn on_sidebar_width(&self, hook: impl Fn(f32) + Send + Sync + 'static) {
        *self.width_hook.lock() = Some(Arc::new(hook));
    }

    fn tell_sidebar_width(&self, width: f32) {
        let hook = self.width_hook.lock().clone();
        if let Some(hook) = hook {
            hook(width);
        }
    }

    fn tell_problems(&self, problems: &[String]) {
        let hook = self.problems_hook.lock().clone();
        if let Some(hook) = hook {
            hook(problems.to_vec());
        }
    }

    pub fn problems(&self) -> Vec<String> {
        self.shown.lock().problems.clone()
    }

    pub fn shown_name(&self) -> Option<ThemeName> {
        self.shown
            .lock()
            .choice
            .as_ref()
            .map(|(name, _)| name.clone())
    }

    fn named(
        &self,
        problems: &mut Vec<String>,
        settings: &mut Option<serde_json::Map<String, Value>>,
    ) -> Option<(ThemeName, PathBuf)> {
        let name = Self::named_in(&self.config_dir, problems, settings)?;
        if let Some(cli) = &self.cli_dir
            && !settings
                .as_ref()
                .is_some_and(|doc| doc.contains_key("theme"))
        {
            let name = Self::named_in(cli, problems, &mut None)?;
            return Some((name, cli.clone()));
        }
        Some((name, self.config_dir.clone()))
    }

    fn named_in(
        dir: &Path,
        problems: &mut Vec<String>,
        settings: &mut Option<serde_json::Map<String, Value>>,
    ) -> Option<ThemeName> {
        let path = dir.join(CONFIG_FILE);
        let text = match read_regular(&path) {
            Read::Missing => return Some(ThemeName::Own),
            Read::Problem(why) => {
                problems.push(format!("{CONFIG_FILE}: {why}"));
                return None;
            }
            Read::Text(text) => text,
        };
        let doc: Value = match serde_json::from_str(&text) {
            Ok(doc) => doc,
            Err(error) => {
                problems.push(format!("{CONFIG_FILE}: isn't valid JSON ({error})"));
                return None;
            }
        };
        let Value::Object(fields) = doc else {
            problems.push(format!("{CONFIG_FILE}: must be an object"));
            return None;
        };
        let named = match theme_name(fields.get("theme")) {
            Ok(name) => Some(name),
            Err(problem) => {
                problems.push(problem);
                None
            }
        };
        *settings = Some(fields);
        named
    }

    fn roles_of(
        dir: &Path,
        name: &ThemeName,
        last_good: &mut HashMap<PathBuf, ThemeRoles>,
        problems: &mut Vec<String>,
    ) -> Option<ThemeRoles> {
        let ThemeName::File(theme) = name else {
            return None;
        };
        let file = format!("themes/{theme}.json");
        let key = dir.join(&file);
        let text = match read_regular(&key) {
            Read::Missing => {
                problems.push(format!("{CONFIG_FILE}: theme {theme} has no file {file}"));
                return None;
            }
            Read::Problem(why) => {
                problems.push(format!("{file}: {why}"));
                return last_good.get(&key).cloned();
            }
            Read::Text(text) => text,
        };
        let parsed = theme_file::parse_theme_file(&file, &text);
        problems.extend(parsed.problems);
        match parsed.roles {
            Some(roles) => {
                last_good.insert(key, roles.clone());
                Some(roles)
            }
            None => last_good.get(&key).cloned(),
        }
    }

    pub fn reconcile(&self) -> bool {
        let _one_at_a_time = self.reconciling.lock();
        self.reconcile_held()
    }

    fn reconcile_held(&self) -> bool {
        if self.stopped.load(std::sync::atomic::Ordering::SeqCst) {
            return false;
        }
        let mut problems = Vec::new();
        let mut settings = None;
        let named = self.named(&mut problems, &mut settings);
        if let Some(doc) = &settings {
            problems.extend(self.read_settings(doc));
        }
        let ((name, dir), mut last_good) = {
            let mut shown = self.shown.lock();
            let Some(choice) = named.or_else(|| shown.choice.clone()) else {
                if shown.problems != problems {
                    for problem in &problems {
                        log::warn!("[config] {problem}");
                    }
                    shown.problems = problems.clone();
                }
                drop(shown);
                self.tell_problems(&problems);
                return false;
            };
            shown.choice = Some(choice.clone());
            (choice, std::mem::take(&mut shown.last_good))
        };
        let roles = Self::roles_of(&dir, &name, &mut last_good, &mut problems);
        self.follow_links(&name);
        let key = name.key();
        let mut shown = self.shown.lock();
        shown.last_good = last_good;
        if shown.problems != problems {
            for problem in &problems {
                log::warn!("[config] {problem}");
            }
            shown.problems = problems.clone();
        }
        drop(shown);
        if self.stopped.load(std::sync::atomic::Ordering::SeqCst) {
            return false;
        }
        self.tell_problems(&problems);
        let look = roles.as_ref().and_then(|r| r.look.clone());
        let (changed, next_sidebar_width) = {
            #[cfg(test)]
            let _base_theme_lock = lock_base_theme();
            let width_before = ardia_theme::theme_look::configured_width();
            let restyled = theme_file::set_base_theme(roles);
            let relooked = ardia_theme::theme_look::set_active_look(look.clone());
            let mut next_sidebar_width = None;
            if relooked {
                publish_font_and_symbols();
                if let Some(width) = look.as_ref().and_then(|l| l.sidebar_width)
                    && Some(width) != width_before
                {
                    next_sidebar_width = Some(width);
                }
            }
            (restyled || relooked, next_sidebar_width)
        };
        if let Some(width) = next_sidebar_width {
            self.tell_sidebar_width(width);
        }
        if changed {
            log::info!(
                "[config] theme {} applied",
                if key.is_empty() {
                    "(Ardia's own)"
                } else {
                    &key
                }
            );
            ardia_telemetry::counts::count("config_theme_applies");
            (self.on_change)();
        }
        changed
    }

    pub(crate) fn watch_paths(&self, name: &ThemeName) -> Vec<String> {
        let mut paths = Vec::new();
        let mut linked = Vec::new();
        for dir in std::iter::once(&self.config_dir).chain(&self.cli_dir) {
            paths.extend([dir.clone(), dir.join("themes")]);
            linked.extend([dir.join(CONFIG_FILE), dir.join("themes")]);
            if let ThemeName::File(theme) = name {
                linked.push(dir.join(format!("themes/{theme}.json")));
            }
        }
        for path in linked {
            if let Ok(real) = std::fs::canonicalize(&path) {
                paths.push(if real.is_dir() {
                    real
                } else {
                    real.parent().map(Path::to_path_buf).unwrap_or(real)
                });
            } else if let Ok(target) = std::fs::read_link(&path) {
                let target = path.parent().map_or(target.clone(), |at| at.join(&target));
                if let Some(folder) = target
                    .ancestors()
                    .skip(1)
                    .find_map(|folder| std::fs::canonicalize(folder).ok())
                {
                    paths.push(folder);
                }
            }
        }
        let mut paths: Vec<String> = paths
            .into_iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        paths.sort();
        paths.dedup();
        paths
    }

    fn follow_links(&self, name: &ThemeName) {
        let paths = self.watch_paths(name);
        let mut watched = self.watched.lock();
        if *watched == paths {
            return;
        }
        if let Some(watcher) = self.watcher.lock().as_ref() {
            watcher.watch(paths.clone());
            *watched = paths;
        }
    }

    pub fn watch(self: &Arc<Self>) {
        let _one_at_a_time = self.reconciling.lock();
        if self.stopped.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let me = Arc::downgrade(self);
        let watcher = crate::folder_watch::FolderWatcher::new(Box::new(move |_| {
            if let Some(me) = me.upgrade() {
                me.reconcile();
                me.tell_folder_changed();
            }
        }));
        let paths = self.watch_paths(&self.shown_name().unwrap_or(ThemeName::Own));
        watcher.watch(paths.clone());
        *self.watched.lock() = paths;
        *self.watcher.lock() = Some(watcher);
    }

    pub fn stop(&self) {
        {
            let _one_at_a_time = self.reconciling.lock();
            self.stopped
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let watcher = self.watcher.lock().take();
        if let Some(watcher) = watcher {
            watcher.stop();
        }
    }
}

pub(crate) fn publish_font_and_symbols() {
    static PUBLISH: Mutex<()> = Mutex::new(());
    let _guard = PUBLISH.lock();
    let look = ardia_theme::theme_look::active_look();
    gpui::set_font_weight_map(font_weights(look.as_ref()));
    ardia_ui::primitives::symbol_glyphs::set_symbol_names(
        look.map(|l| l.icons.into_iter().collect())
            .unwrap_or_default(),
    );
}

pub fn font_weights(
    look: Option<&ardia_theme::theme_look::ThemeLook>,
) -> [Option<gpui::FontWeight>; 4] {
    let stock = ["400", "500", "600", "700"];
    let mut out = [None; 4];
    if let Some(look) = look {
        for (index, given) in look.weights.iter().enumerate() {
            if given != stock[index] {
                out[index] = given.parse::<f32>().ok().map(gpui::FontWeight);
            }
        }
    }
    out
}

static CURRENT: Mutex<Option<Arc<ConfigTheme>>> = Mutex::new(None);

pub fn start(coordinator: &Arc<AppCoordinator>, config_dir: PathBuf) {
    let theme = wired(coordinator, config_dir);
    let old = CURRENT.lock().replace(Arc::clone(&theme));
    if let Some(old) = old {
        old.stop();
    }
    let carried = crate::counted::carried();
    let reader = Arc::downgrade(coordinator);
    let spawned = std::thread::Builder::new()
        .name("config-theme".into())
        .spawn(move || {
            let _counting = carried.enter();
            ardia_platform::scheduling::ThreadRole::Utility.apply();
            read_at_launch(&theme, &reader);
            theme.watch();
            theme.reconcile();
        });
    if let Err(error) = spawned {
        log::warn!("[config] the theme reader didn't start: {error}");
        coordinator.post(AppCoordinator::end_launch_config_read);
    }
}

pub(crate) fn read_at_launch(theme: &ConfigTheme, coordinator: &Weak<AppCoordinator>) {
    theme.reconcile();
    if let Some(c) = coordinator.upgrade() {
        c.post(AppCoordinator::end_launch_config_read);
    }
}

pub fn wired(coordinator: &Arc<AppCoordinator>, config_dir: PathBuf) -> Arc<ConfigTheme> {
    let signal: Weak<AppCoordinator> = Arc::downgrade(coordinator);
    let mut theme = ConfigTheme::new(config_dir, move || {
        if let Some(c) = signal.upgrade() {
            c.theme_stale();
            c.signal.emit(HostTopics::PLUGINS);
        }
    });
    if ardia_platform::OsKind::current().is_linux() && !coordinator.config.scratch {
        theme = theme.with_linux_cli(std::env::var_os("ARDIA_CONFIG_HOME").map(PathBuf::from));
    }
    let theme = Arc::new(theme);
    let sizer: Weak<AppCoordinator> = Arc::downgrade(coordinator);
    theme.on_sidebar_width(move |width| {
        if let Some(c) = sizer.upgrade() {
            c.post(move |c| {
                let width = f64::from(width.round());
                if (c.store().snapshot().settings.sidebar_width - width).abs() >= 0.5 {
                    let _ = c.dispatch_action(ardia_state::Action::UpdateSettings {
                        patch: ardia_state::settings::SettingsPatch::new()
                            .set("sidebarWidth", width),
                        from_sync: false,
                    });
                }
            });
        }
    });
    let reader: Weak<AppCoordinator> = Arc::downgrade(coordinator);
    let last_read_settings: Mutex<Option<Option<Value>>> = Mutex::new(None);
    theme.on_settings(move |doc| {
        let Some(c) = reader.upgrade() else {
            return Vec::new();
        };
        let state = c.store().snapshot();
        let read = crate::config_settings::read(doc, &state.settings, &state.profile_order);
        let file_settings = doc.get("settings").cloned();
        let file_changed = {
            let mut last = last_read_settings.lock();
            let changed = last.as_ref() != Some(&file_settings);
            *last = Some(file_settings);
            changed
        };
        let differs = !crate::config_settings::changed(&read.values, &state.settings).is_empty();
        if differs && !file_changed {
            let values = read.values.clone();
            c.post(move |c| {
                let settings = &c.store().snapshot().settings;
                if !crate::config_settings::changed(&values, settings).is_empty() {
                    ardia_telemetry::counts::count("config_settings_kept_your_choice");
                }
            });
        }
        if file_changed {
            let values = read.values;
            c.post(move |c| c.apply_config_settings(&values));
        }
        read.problems
    });
    let noticer: Weak<AppCoordinator> = Arc::downgrade(coordinator);
    theme.on_folder_changed(move || {
        if let Some(c) = noticer.upgrade() {
            c.post(|c| c.check_approval_notices(false));
        }
    });
    let poster: Weak<AppCoordinator> = Arc::downgrade(coordinator);
    theme.on_problems(move |problems| {
        if let Some(c) = poster.upgrade() {
            c.post(move |_| crate::config_problems::report(problems));
        }
    });
    theme
}

pub fn stop() {
    let current = CURRENT.lock().take();
    if let Some(theme) = current {
        theme.stop();
    }
}

#[cfg(test)]
pub(crate) fn lock_base_theme() -> parking_lot::ReentrantMutexGuard<'static, ()> {
    static LOCK: parking_lot::ReentrantMutex<()> = parking_lot::ReentrantMutex::new(());
    LOCK.lock()
}

#[cfg(test)]
fn reset_base_theme_globals() {
    theme_file::set_base_theme(None);
    ardia_theme::theme_look::set_active_look(None);
    gpui::set_font_weight_map([None; 4]);
    ardia_ui::primitives::symbol_glyphs::set_symbol_names(Default::default());
}

#[cfg(test)]
pub(crate) struct BaseThemeGuard {
    _lock: parking_lot::ReentrantMutexGuard<'static, ()>,
}

#[cfg(test)]
impl Drop for BaseThemeGuard {
    fn drop(&mut self) {
        reset_base_theme_globals();
    }
}

#[cfg(test)]
pub(crate) fn isolated_base_theme() -> BaseThemeGuard {
    let lock = lock_base_theme();
    reset_base_theme_globals();
    BaseThemeGuard { _lock: lock }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn linux_cli_theme_follows_the_config_that_selected_it() {
        let _isolated = isolated_base_theme();
        let root = tempfile::tempdir().unwrap();
        let cli = root.path().join("config");
        let theme = ConfigTheme::new(root.path().to_owned(), || {}).with_linux_cli(None);
        let primary = root.path().join(CONFIG_FILE);
        std::fs::write(&primary, r#"{"settings":{}}"#).unwrap();
        assert!(!theme.reconcile());
        std::fs::create_dir_all(cli.join("themes")).unwrap();
        std::fs::write(cli.join(CONFIG_FILE), r#"{"theme":"custom"}"#).unwrap();
        let file = cli.join("themes/custom.json");
        let border = json!(["#00000000", "#00000000"]);
        let colors = json!({"tabSelectedBorder": border});
        let doc = json!({"dark": colors, "light": colors});
        std::fs::write(&file, doc.to_string()).unwrap();
        assert!(theme.reconcile());
        for dark in [true, false] {
            let roles = theme_file::base_roles(dark);
            assert!(roles.tab_selected_border.iter().all(|color| color.a == 0.0));
            assert_eq!(
                roles.tab_selected,
                ardia_theme::tokens::roles(dark).tab_selected
            );
        }
        let paths = theme.watch_paths(&theme.shown_name().unwrap());
        for path in [&cli, &cli.join("themes")] {
            assert!(paths.contains(&path.to_string_lossy().into_owned()));
        }
        std::fs::write(&file, "{}").unwrap();
        assert!(theme.reconcile());
        std::fs::write(&file, doc.to_string()).unwrap();
        assert!(theme.reconcile());
        std::fs::write(&primary, r#"{"theme":null}"#).unwrap();
        assert!(theme.reconcile());
        assert_eq!(theme.shown_name(), Some(ThemeName::Own));
        std::fs::write(&primary, r#"{"theme":"custom"}"#).unwrap();
        std::fs::create_dir(root.path().join("themes")).unwrap();
        let local = root.path().join("themes/custom.json");
        std::fs::write(&local, "{").unwrap();
        assert!(!theme.reconcile());
        assert!(!theme.problems().is_empty());
        std::fs::write(&local, "{}").unwrap();
        assert!(!theme.reconcile());
        assert!(theme.problems().is_empty());
    }

    #[test]
    fn theme_weights_map_only_the_names_a_theme_changes() {
        assert_eq!(font_weights(None), [None; 4]);
        let mut look = ardia_theme::theme_look::ThemeLook::default();
        look.weights[1] = "600".into();
        assert_eq!(
            font_weights(Some(&look)),
            [None, Some(gpui::FontWeight(600.0)), None, None]
        );
    }

    #[test]
    fn theme_names_follow_the_config_rules() {
        assert_eq!(theme_name(None), Ok(ThemeName::Own));
        assert_eq!(theme_name(Some(&Value::Null)), Ok(ThemeName::Own));
        assert_eq!(
            theme_name(Some(&json!("nord-2_b"))),
            Ok(ThemeName::File("nord-2_b".into()))
        );
        for bad in [
            json!("Nord"),
            json!("-x"),
            json!("../x"),
            json!("plugin:A/b"),
            json!("plugin:w102probe/dusk"),
            json!(1),
        ] {
            assert!(theme_name(Some(&bad)).is_err(), "{bad}");
        }
        let retired = theme_name(Some(&json!("plugin:w102probe/dusk"))).unwrap_err();
        assert!(retired.contains("no longer supported"));
        assert!(retired.contains("null"));
    }
}

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::{ImportedTab, is_web_url};

pub const BUNDLE_ID: &str = "company.thebrowser.dia";
pub const LOCKED: &str = "macOS didn't allow Ardia to read Dia's tabs";
pub const NOT_RUNNING: &str = "Dia isn't running";
pub const DIDNT_OPEN: &str = "Dia didn't open";
pub const NOT_INSTALLED: &str = "Dia isn't installed";

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScriptTab {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    pub url: Option<String>,
    #[serde(default)]
    pub is_pinned: bool,
    #[serde(default)]
    pub is_focused: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ScriptProfile {
    #[serde(default)]
    pub name: String,
    pub index: usize,
    #[serde(default)]
    pub tabs: Vec<ScriptTab>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ScriptWindow {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub index: usize,
    #[serde(default)]
    pub profiles: Vec<ScriptProfile>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiaTabsProfile {
    pub id: String,
    pub name: String,
    pub index: usize,
    pub pinned: Vec<ImportedTab>,
    pub tabs: Vec<ImportedTab>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiaTabsResult {
    pub profiles: Vec<DiaTabsProfile>,
    pub window_count: usize,
    pub skipped: usize,
    pub duplicates: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiaError {
    Locked(String),
    NotRunning(String),
    NotFound(String),
    Unreadable(String),
}

impl DiaError {
    pub fn message(&self) -> &str {
        match self {
            DiaError::Locked(m)
            | DiaError::NotRunning(m)
            | DiaError::NotFound(m)
            | DiaError::Unreadable(m) => m,
        }
    }
}

fn dedupe_key(url: &str) -> Option<String> {
    let mut parsed = url::Url::parse(url).ok()?;
    if parsed.host_str().is_none_or(str::is_empty) {
        return None;
    }
    if parsed.fragment() == Some("") {
        parsed.set_fragment(None);
    }
    Some(parsed.to_string())
}

pub fn build(windows: &[ScriptWindow]) -> DiaTabsResult {
    struct Accumulator {
        name: String,
        index: usize,
        pinned: Vec<ImportedTab>,
        tabs: Vec<ImportedTab>,
        pinned_keys: HashSet<String>,
        tab_keys: HashSet<String>,
    }
    let mut order: Vec<String> = Vec::new();
    let mut profiles: HashMap<String, Accumulator> = HashMap::new();
    let mut out = DiaTabsResult {
        window_count: windows.len(),
        ..DiaTabsResult::default()
    };
    let mut sorted: Vec<&ScriptWindow> = windows.iter().collect();
    sorted.sort_by_key(|w| w.index);
    for (window_index, window) in sorted.into_iter().enumerate() {
        for profile in &window.profiles {
            let id = format!("{}:{}", profile.index, profile.name);
            let acc = profiles.entry(id.clone()).or_insert_with(|| {
                order.push(id.clone());
                Accumulator {
                    name: profile.name.clone(),
                    index: profile.index,
                    pinned: Vec::new(),
                    tabs: Vec::new(),
                    pinned_keys: HashSet::new(),
                    tab_keys: HashSet::new(),
                }
            });
            for tab in &profile.tabs {
                let url = tab.url.as_deref().unwrap_or_default().trim().to_owned();
                let Some(key) = is_web_url(&url).then(|| dedupe_key(&url)).flatten() else {
                    out.skipped += 1;
                    continue;
                };
                let imported = ImportedTab {
                    url,
                    title: tab.title.clone(),
                    pinned: tab.is_pinned,
                    window_index,
                    active: tab.is_focused,
                    ..ImportedTab::default()
                };
                if tab.is_pinned {
                    if !acc.pinned_keys.insert(key.clone()) {
                        out.duplicates += 1;
                        continue;
                    }
                    acc.pinned.push(imported);
                    if acc.tab_keys.remove(&key) {
                        acc.tabs
                            .retain(|t| dedupe_key(&t.url).as_ref() != Some(&key));
                        out.duplicates += 1;
                    }
                } else {
                    if acc.pinned_keys.contains(&key) || !acc.tab_keys.insert(key) {
                        out.duplicates += 1;
                        continue;
                    }
                    acc.tabs.push(imported);
                }
            }
        }
    }
    out.profiles = order
        .into_iter()
        .filter_map(|id| {
            let p = profiles.remove(&id)?;
            if p.pinned.is_empty() && p.tabs.is_empty() {
                return None;
            }
            Some(DiaTabsProfile {
                name: if p.name.is_empty() {
                    format!("Profile {}", p.index)
                } else {
                    p.name
                },
                id,
                index: p.index,
                pinned: p.pinned,
                tabs: p.tabs,
            })
        })
        .collect();
    out.profiles.sort_by_key(|p| p.index);
    out
}

fn name_key(name: &str) -> String {
    name.trim().to_lowercase()
}

pub fn profiles_for<'a>(
    dia: &'a DiaTabsResult,
    profiles: &[(String, String)],
) -> HashMap<String, &'a DiaTabsProfile> {
    let count = |names: Vec<String>| {
        names.into_iter().fold(HashMap::new(), |mut m, n| {
            *m.entry(n).or_insert(0usize) += 1;
            m
        })
    };
    let on_disk = count(profiles.iter().map(|(_, n)| name_key(n)).collect());
    let in_dia = count(dia.profiles.iter().map(|d| name_key(&d.name)).collect());
    let unique = |name: &str| on_disk.get(name) == Some(&1) && in_dia.get(name) == Some(&1);
    let mut out: HashMap<String, &DiaTabsProfile> = HashMap::new();
    let mut taken: HashSet<&str> = HashSet::new();
    for (id, name) in profiles {
        let key = name_key(name);
        if unique(&key)
            && let Some(named) = dia.profiles.iter().find(|d| name_key(&d.name) == key)
        {
            out.insert(id.clone(), named);
            taken.insert(named.id.as_str());
        }
    }
    let claimed: HashSet<&String> = on_disk.keys().filter(|n| in_dia.contains_key(*n)).collect();
    for (position, (id, _)) in profiles.iter().enumerate() {
        if out.contains_key(id) {
            continue;
        }
        let by_position = dia.profiles.iter().find(|d| {
            let key = name_key(&d.name);
            d.index == position + 1
                && !taken.contains(d.id.as_str())
                && !(unique(&key) && claimed.contains(&key))
        });
        if let Some(found) = by_position {
            out.insert(id.clone(), found);
            taken.insert(found.id.as_str());
        }
    }
    out
}

pub fn profiles_without_folder<'a>(
    dia: &'a DiaTabsResult,
    profiles: &[(String, String)],
    pinned: bool,
    open: bool,
) -> Vec<&'a DiaTabsProfile> {
    let matched: HashSet<&str> = profiles_for(dia, profiles)
        .values()
        .map(|d| d.id.as_str())
        .collect();
    dia.profiles
        .iter()
        .filter(|d| {
            !matched.contains(d.id.as_str())
                && ((pinned && !d.pinned.is_empty()) || (open && !d.tabs.is_empty()))
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Consent {
    Granted,
    Denied,
    NotRunning,
    NotInstalled,
}

pub trait DiaApp {
    fn is_running(&self) -> bool;
    fn launch_hidden(&mut self) -> Result<(), DiaError>;
    fn consent(&self) -> Consent;
    fn quit_if_launched(&mut self);
    fn windows(&self) -> Result<Vec<ScriptWindow>, DiaError>;
}

fn read_running(app: &dyn DiaApp) -> Result<DiaTabsResult, DiaError> {
    match app.consent() {
        Consent::Granted => app.windows().map(|w| build(&w)),
        Consent::Denied => Err(DiaError::Locked(LOCKED.into())),
        Consent::NotRunning => Err(DiaError::NotRunning(NOT_RUNNING.into())),
        Consent::NotInstalled => Err(DiaError::NotFound(NOT_INSTALLED.into())),
    }
}

pub fn read(
    app: &mut dyn DiaApp,
    launch_grace: Duration,
    poll: Duration,
) -> Result<DiaTabsResult, DiaError> {
    static ONE_AT_A_TIME: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock();
    if app.is_running() {
        return read_running(app);
    }
    app.launch_hidden()?;
    let deadline = Instant::now() + launch_grace;
    let outcome = loop {
        match read_running(app) {
            Ok(result) if result.window_count > 0 || Instant::now() >= deadline => {
                break Ok(result);
            }
            Ok(_) => {}
            Err(DiaError::Locked(m)) => break Err(DiaError::Locked(m)),
            Err(problem) if Instant::now() >= deadline => break Err(problem),
            Err(_) => {}
        }
        std::thread::sleep(poll);
    };
    app.quit_if_launched();
    outcome
}

pub fn script_error(stderr: &str) -> DiaError {
    let code = stderr
        .rsplit_once('(')
        .and_then(|(_, tail)| tail.trim_end().trim_end_matches(')').parse::<i32>().ok());
    match code {
        Some(-600) | Some(-609) => DiaError::NotRunning(NOT_RUNNING.into()),
        Some(-1743) | Some(-1744) => DiaError::Locked(LOCKED.into()),
        Some(-1712) => DiaError::Unreadable("Dia didn't answer within 10 seconds".into()),
        Some(code) => DiaError::Unreadable(format!("Dia couldn't list its tabs (error {code})")),
        None => DiaError::Unreadable("Dia couldn't list its tabs".into()),
    }
}

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{SystemDia, read_from_dia};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import_readers::fixture;

    fn fixture_windows() -> Vec<ScriptWindow> {
        serde_json::from_slice(&std::fs::read(fixture("dia/applescript-windows.json")).unwrap())
            .unwrap()
    }

    struct FakeDia {
        running: bool,
        denied: bool,
        launch_fails: bool,
        unreadable: bool,
        launches: usize,
        quits: usize,
    }

    impl FakeDia {
        fn new(running: bool) -> Self {
            FakeDia {
                running,
                denied: false,
                launch_fails: false,
                unreadable: false,
                launches: 0,
                quits: 0,
            }
        }
    }

    impl DiaApp for FakeDia {
        fn is_running(&self) -> bool {
            self.running
        }

        fn launch_hidden(&mut self) -> Result<(), DiaError> {
            self.launches += 1;
            if self.launch_fails {
                return Err(DiaError::NotFound(NOT_INSTALLED.into()));
            }
            self.running = true;
            Ok(())
        }

        fn consent(&self) -> Consent {
            match (self.running, self.denied) {
                (false, _) => Consent::NotRunning,
                (true, true) => Consent::Denied,
                (true, false) => Consent::Granted,
            }
        }

        fn quit_if_launched(&mut self) {
            self.quits += 1;
            self.running = false;
        }

        fn windows(&self) -> Result<Vec<ScriptWindow>, DiaError> {
            if self.unreadable {
                return Err(DiaError::Unreadable("Dia didn't answer".into()));
            }
            Ok(fixture_windows())
        }
    }

    const FAST: Duration = Duration::from_millis(10);

    #[test]
    fn a_closed_dia_is_opened_in_the_background_read_and_quit() {
        let mut app = FakeDia::new(false);
        let result = read(&mut app, Duration::from_secs(1), FAST).unwrap();
        assert_eq!(
            result
                .profiles
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Personal", "Work"]
        );
        assert_eq!(
            result.profiles[0].pinned.first().map(|t| t.url.as_str()),
            Some("https://mail.example.com/")
        );
        assert_eq!((app.launches, app.quits), (1, 1));
    }

    #[test]
    fn a_running_dia_is_left_running() {
        let mut app = FakeDia::new(true);
        read(&mut app, Duration::from_secs(1), FAST).unwrap();
        assert_eq!((app.launches, app.quits), (0, 0));
        assert!(app.running);
    }

    #[test]
    fn a_dia_we_opened_is_quit_even_when_its_tabs_cant_be_read() {
        let mut app = FakeDia::new(false);
        app.unreadable = true;
        let problem = read(&mut app, Duration::from_millis(50), FAST).unwrap_err();
        assert!(matches!(problem, DiaError::Unreadable(_)));
        assert_eq!((app.launches, app.quits), (1, 1));
    }

    #[test]
    fn refused_automation_fails_at_once_and_quits_dia() {
        let mut app = FakeDia::new(false);
        app.denied = true;
        let started = Instant::now();
        assert_eq!(
            read(&mut app, Duration::from_secs(5), FAST).unwrap_err(),
            DiaError::Locked(LOCKED.into())
        );
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(app.quits, 1);
    }

    #[test]
    fn a_dia_that_wont_open_is_never_quit() {
        let mut app = FakeDia::new(false);
        app.launch_fails = true;
        assert!(read(&mut app, Duration::from_secs(1), FAST).is_err());
        assert_eq!(app.quits, 0);
    }

    #[test]
    fn tabs_are_deduped_per_profile_and_pins_win() {
        let result = build(&fixture_windows());
        let personal = &result.profiles[0];
        assert!(personal.pinned.iter().all(|t| t.pinned));
        assert!(
            personal
                .tabs
                .iter()
                .all(|t| !personal.pinned.iter().any(|p| p.url == t.url))
        );
        assert!(result.skipped >= 1);
        assert!(result.duplicates >= 1);
        assert_eq!(result.window_count, 2);
    }

    fn dia(profiles: &[(&str, usize)]) -> DiaTabsResult {
        DiaTabsResult {
            profiles: profiles
                .iter()
                .map(|(name, index)| DiaTabsProfile {
                    id: format!("{index}:{name}"),
                    name: (*name).to_owned(),
                    index: *index,
                    ..DiaTabsProfile::default()
                })
                .collect(),
            window_count: 1,
            ..DiaTabsResult::default()
        }
    }

    fn on_disk() -> Vec<(String, String)> {
        vec![
            ("Default".into(), "Personal".into()),
            ("Profile 2".into(), "Work".into()),
        ]
    }

    fn ids(map: HashMap<String, &DiaTabsProfile>) -> Vec<(String, String)> {
        let mut out: Vec<_> = map.into_iter().map(|(k, v)| (k, v.id.clone())).collect();
        out.sort();
        out
    }

    #[test]
    fn dia_profiles_match_by_name_then_by_position() {
        assert_eq!(
            ids(profiles_for(
                &dia(&[("Work", 1), (" personal ", 2)]),
                &on_disk()
            )),
            vec![
                ("Default".into(), "2: personal ".into()),
                ("Profile 2".into(), "1:Work".into())
            ]
        );
        assert_eq!(
            ids(profiles_for(
                &dia(&[("Profile 1", 1), ("Work", 2)]),
                &on_disk()
            )),
            vec![
                ("Default".into(), "1:Profile 1".into()),
                ("Profile 2".into(), "2:Work".into())
            ]
        );
        assert_eq!(
            ids(profiles_for(&dia(&[("Work", 1)]), &on_disk())),
            vec![("Profile 2".into(), "1:Work".into())]
        );
    }

    #[test]
    fn folderless_dia_profiles_are_taken_only_for_wanted_kinds() {
        let mut result = dia(&[
            ("Personal", 1),
            ("Work", 2),
            ("Pins only", 3),
            ("Open only", 4),
        ]);
        result.profiles[2].pinned = vec![ImportedTab {
            url: "https://a.example/".into(),
            pinned: true,
            ..ImportedTab::default()
        }];
        result.profiles[3].tabs = vec![ImportedTab {
            url: "https://b.example/".into(),
            ..ImportedTab::default()
        }];
        let ids = |pinned, open| {
            profiles_without_folder(&result, &on_disk(), pinned, open)
                .iter()
                .map(|d| d.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(true, true), vec!["3:Pins only", "4:Open only"]);
        assert_eq!(ids(false, true), vec!["4:Open only"]);
        assert_eq!(ids(true, false), vec!["3:Pins only"]);
        assert!(ids(false, false).is_empty());
    }

    #[test]
    fn script_errors_map_to_the_old_codes() {
        assert_eq!(
            script_error("execution error: Not authorized to send Apple events to Dia. (-1743)"),
            DiaError::Locked(LOCKED.into())
        );
        assert_eq!(
            script_error("execution error: Application isn't running. (-600)"),
            DiaError::NotRunning(NOT_RUNNING.into())
        );
    }
}

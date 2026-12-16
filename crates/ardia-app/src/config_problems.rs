use std::collections::BTreeSet;
use std::sync::{Arc, Weak};

use ardia_state::windows::{Toast, ToastKind};
use ardia_state::{Action, BrowserState, Interest, Subscription, Topics, WindowId};
use parking_lot::Mutex;

use crate::coordinator::AppCoordinator;

pub use ardia_ui::popovers::toast::CONFIG_PROBLEMS_ACTION;

pub const PROBLEMS_SHOWN: usize = 2;
pub const PROBLEMS_ICON: &str = "exclamationmark.triangle";

fn file_of(problem: &str) -> &str {
    problem.find(": ").map_or("", |at| &problem[..at])
}

fn spoken_list(items: &[String]) -> String {
    match items {
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        [] => String::new(),
    }
}

fn unknown_key(line: &str) -> Option<(String, String, String, String)> {
    let (head, known) = line.strip_suffix(')')?.rsplit_once(" key (")?;
    let (before, noun) = head
        .rsplit_once(" isn't an ")
        .or_else(|| head.rsplit_once(" isn't a "))?;
    let at = before
        .rfind(|c: char| c.is_whitespace() || c == ':')
        .map_or(0, |at| at + 1);
    let key = &before[at..];
    if key.is_empty() || noun.is_empty() || known.is_empty() {
        return None;
    }
    Some((
        before[..at].to_owned(),
        key.to_owned(),
        noun.to_owned(),
        known.to_owned(),
    ))
}

fn grouped_unknown_keys(lines: &[String]) -> Vec<String> {
    let mut out: Vec<Option<String>> = Vec::new();
    let mut groups: Vec<(String, usize, String, Vec<String>, String, String)> = Vec::new();
    for line in lines {
        let Some((prefix, key, noun, known)) = unknown_key(line) else {
            out.push(Some(line.clone()));
            continue;
        };
        let id = format!("{prefix}\u{0}{noun}\u{0}{known}");
        match groups.iter_mut().find(|g| g.0 == id) {
            Some(group) => group.3.push(key),
            None => {
                out.push(None);
                groups.push((id, out.len() - 1, prefix, vec![key], noun, known));
            }
        }
    }
    for (_, at, prefix, keys, noun, known) in groups {
        let article = if noun.starts_with(['a', 'e', 'i', 'o', 'u']) {
            "an"
        } else {
            "a"
        };
        let verb = if keys.len() == 1 {
            format!("isn't {article} {noun} key")
        } else {
            format!("aren't {noun} keys")
        };
        out[at] = Some(format!("{prefix}{} {verb} ({known})", spoken_list(&keys)));
    }
    out.into_iter().flatten().collect()
}

pub fn problems_toast(problems: &[String]) -> (String, String) {
    let files: BTreeSet<&str> = problems.iter().map(|p| file_of(p)).collect();
    let file = if files.len() == 1 {
        files.into_iter().next().unwrap_or_default()
    } else {
        ""
    };
    let count = if problems.len() == 1 {
        "a problem".to_owned()
    } else {
        format!("{} problems", problems.len())
    };
    let title = if file.is_empty() {
        format!("Your config files have {count}")
    } else {
        format!("{file} has {count}")
    };
    let trimmed: Vec<String> = problems
        .iter()
        .map(|p| {
            if file.is_empty() {
                p.clone()
            } else {
                p.get(file.len() + 2..).unwrap_or(p).to_owned()
            }
        })
        .collect();
    let lines = grouped_unknown_keys(&trimmed);
    let shown = lines
        .iter()
        .take(PROBLEMS_SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    let message = match lines.len().saturating_sub(PROBLEMS_SHOWN) {
        0 => shown,
        rest => format!("{shown}; and {rest} more (ardia config check lists them all)"),
    };
    (title, message)
}

#[derive(Default)]
struct Shown {
    reported: Vec<String>,
    pending: bool,
    toast: Option<(WindowId, u64)>,
}

pub struct ProblemsToast {
    app: Weak<AppCoordinator>,
    shown: Mutex<Shown>,
    watching: Mutex<Option<Subscription>>,
}

static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1 << 40);

impl ProblemsToast {
    pub fn new(app: Weak<AppCoordinator>) -> Arc<Self> {
        Arc::new(ProblemsToast {
            app,
            shown: Mutex::new(Shown::default()),
            watching: Mutex::new(None),
        })
    }

    pub fn watch(self: &Arc<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let me = Arc::downgrade(self);
        let subscription = app.store().subscribe(
            Interest::Topics(Topics::CHROME | Topics::WINDOWS | Topics::FOCUS),
            move |_| {
                let me = me.clone();
                if let Some(app) = me.upgrade().and_then(|t| t.app.upgrade()) {
                    app.post(move |_| {
                        if let Some(me) = me.upgrade() {
                            me.toasts_changed();
                        }
                    });
                }
            },
        );
        *self.watching.lock() = Some(subscription);
    }

    pub fn report(&self, problems: Vec<String>) {
        let mut shown = self.shown.lock();
        let fresh = problems.iter().any(|p| !shown.reported.contains(p));
        let changed = fresh || problems.len() != shown.reported.len();
        shown.reported = problems;
        if fresh {
            shown.pending = true;
        }
        drop(shown);
        if changed {
            self.show();
        }
    }

    pub fn dismissed(&self) {
        let mut shown = self.shown.lock();
        shown.toast = None;
        shown.pending = false;
        ardia_telemetry::counts::count("config_problem_toast_dismissals");
    }

    pub fn shown_in(&self) -> Option<(WindowId, u64)> {
        self.shown.lock().toast.clone()
    }

    fn toasts_changed(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = app.store().snapshot();
        let mut shown = self.shown.lock();
        if shown.reported.is_empty() {
            return;
        }
        if let Some((window, id)) = shown.toast.clone() {
            let toasts = state.window(window.as_str()).map(|w| &w.chrome.toasts);
            let still = toasts.is_some_and(|t| t.iter().any(|t| t.id == id));
            if !still {
                shown.toast = None;
                shown.pending = toasts.is_some_and(|t| !t.is_empty());
            }
        }
        let wanted = shown.pending;
        drop(shown);
        if wanted {
            self.show();
        }
    }

    fn target(state: &BrowserState, shown: &Shown) -> Option<WindowId> {
        if !shown.pending {
            return shown.toast.as_ref().map(|(w, _)| w.clone());
        }
        state
            .focus_order
            .iter()
            .chain(state.window_order.iter())
            .find(|w| state.window(w.as_str()).is_some_and(|w| w.kind.has_tabs()))
            .cloned()
    }

    fn show(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = app.store().snapshot();
        let mut shown = self.shown.lock();
        if shown.reported.is_empty() {
            shown.pending = false;
            if let Some((window, id)) = shown.toast.take() {
                drop(shown);
                app.dispatch_quietly(Action::DismissToast { window, id });
            }
            return;
        }
        let Some(window) = Self::target(&state, &shown) else {
            return;
        };
        let others = state.window(window.as_str()).is_some_and(|w| {
            w.chrome
                .toasts
                .iter()
                .any(|t| shown.toast.as_ref().is_none_or(|(_, id)| *id != t.id))
        });
        if others {
            return;
        }
        let old = shown.toast.take();
        let first = old.is_none();
        let (title, message) = problems_toast(&shown.reported);
        let now = ardia_state::store::now_ms();
        let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        shown.pending = false;
        shown.toast = Some((window.clone(), id));
        drop(shown);
        if let Some((window, id)) = old {
            app.dispatch_quietly(Action::DismissToast { window, id });
        }
        if first {
            ardia_telemetry::counts::count("config_problem_toasts");
        }
        app.dispatch_quietly(Action::PushToast {
            window,
            toast: Toast {
                id,
                kind: ToastKind::Error,
                message: format!("{title}\n{message}"),
                action: Some(CONFIG_PROBLEMS_ACTION.to_owned()),
                icon: Some(PROBLEMS_ICON.to_owned()),
                created_at: now,
                expires_at: None,
            },
        });
    }
}

static CURRENT: Mutex<Option<Arc<ProblemsToast>>> = Mutex::new(None);

pub fn start(app: &Arc<AppCoordinator>) -> Arc<ProblemsToast> {
    let toast = ProblemsToast::new(Arc::downgrade(app));
    toast.watch();
    *CURRENT.lock() = Some(Arc::clone(&toast));
    toast
}

pub fn report(problems: Vec<String>) {
    let current = CURRENT.lock().clone();
    if let Some(toast) = current {
        toast.report(problems);
    }
}

pub fn toast_command(command: &str) -> bool {
    if command != CONFIG_PROBLEMS_ACTION {
        return false;
    }
    let current = CURRENT.lock().clone();
    if let Some(toast) = current {
        toast.dismissed();
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn the_toast_reads_like_the_old_one() {
        assert_eq!(
            problems_toast(&lines(&[
                "config.json: theme nord has no file themes/nord.json"
            ])),
            (
                "config.json has a problem".to_owned(),
                "theme nord has no file themes/nord.json".to_owned()
            )
        );
        assert_eq!(
            problems_toast(&lines(&[
                "themes/a.json: colors isn't a theme key (dark, light)",
                "themes/a.json: fonts isn't a theme key (dark, light)",
                "themes/a.json: dark.glow isn't a colour role",
            ])),
            (
                "themes/a.json has 3 problems".to_owned(),
                "colors and fonts aren't theme keys (dark, light); dark.glow isn't a colour role"
                    .to_owned()
            )
        );
        assert_eq!(
            problems_toast(&lines(&[
                "config.json: a",
                "themes/x.json: b",
                "themes/x.json: c",
            ])),
            (
                "Your config files have 3 problems".to_owned(),
                "config.json: a; themes/x.json: b; and 1 more (ardia config check lists them all)"
                    .to_owned()
            )
        );
    }

    #[test]
    fn the_toast_waits_for_other_toasts_and_goes_when_the_files_are_clean() {
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::ids::IdGen;

        let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
            "config-problems",
        )));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(
            store,
            engine,
            crate::coordinator::CoordinatorConfig::default(),
        );
        app.set_waker(|| {});
        app.start();
        let pump = || {
            for _ in 0..12 {
                if app.pump().rounds == 0 && app.poll_parked() == 0 {
                    break;
                }
            }
        };
        pump();
        let window = app.store().snapshot().window_order[0].clone();
        let toasts = || {
            app.store()
                .snapshot()
                .window(window.as_str())
                .map(|w| w.chrome.toasts.iter().cloned().collect::<Vec<_>>())
                .unwrap_or_default()
        };
        let problems = ProblemsToast::new(Arc::downgrade(&app));
        problems.watch();
        app.dispatch_quietly(Action::PushToast {
            window: window.clone(),
            toast: Toast {
                id: 7,
                kind: ToastKind::Undo,
                message: "Closed a tab".into(),
                action: None,
                icon: None,
                created_at: 0,
                expires_at: None,
            },
        });
        pump();
        problems.report(vec![
            "config.json: theme nord has no file themes/nord.json".into(),
        ]);
        pump();
        assert_eq!(
            toasts().len(),
            1,
            "the problems toast replaced another toast"
        );
        app.dispatch_quietly(Action::DismissToast {
            window: window.clone(),
            id: 7,
        });
        pump();
        let shown = toasts();
        assert_eq!(shown.len(), 1, "{shown:?}");
        assert_eq!(
            shown[0].message,
            "config.json has a problem\ntheme nord has no file themes/nord.json"
        );
        assert_eq!(shown[0].action.as_deref(), Some(CONFIG_PROBLEMS_ACTION));
        assert_eq!(shown[0].expires_at, None);
        problems.report(vec![
            "config.json: theme nord has no file themes/nord.json".into(),
        ]);
        pump();
        assert_eq!(toasts().len(), 1, "the same problems showed twice");
        problems.report(Vec::new());
        pump();
        assert!(
            toasts().is_empty(),
            "the toast stayed after the files were fixed"
        );
    }
}

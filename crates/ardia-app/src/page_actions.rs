use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

use ardia_engine::{EngineError, TabAction};
use ardia_state::actions::{Action, NewTab};
use ardia_state::model::PageEngine;
use ardia_state::windows::{ToastKind, WindowKind};
use ardia_state::{TabId, WindowId};
use ardia_ui::PageCommand;

use crate::coordinator::AppCoordinator;
use crate::menu_bridge::{
    IDC_BASIC_PRINT, IDC_INSTALL_PWA, IDC_OPEN_IN_PWA_WINDOW, IDC_PRINT, IDC_SAVE_PAGE,
    IDC_VIEW_SOURCE, focused_window,
};
use crate::webkit::page_file;

pub const MAX_FILES_OPENED_AT_ONCE: usize = 20;
pub const OPEN_IN_APP_FAILED: &str = "This page couldn't open in its app";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SavePageFailure {
    ArchiveFailed,
    WriteFailed,
}

pub const SAVE_PAGE_ARCHIVE_FAILED: &str =
    "Couldn't save page\nThe page archive couldn't be created.";
pub const SAVE_PAGE_WRITE_FAILED: &str = "Couldn't save page\nThe file couldn't be written.";

impl SavePageFailure {
    pub fn message(self) -> &'static str {
        match self {
            SavePageFailure::ArchiveFailed => SAVE_PAGE_ARCHIVE_FAILED,
            SavePageFailure::WriteFailed => SAVE_PAGE_WRITE_FAILED,
        }
    }
}

fn finish_webkit_page_archive(
    coordinator: Option<Arc<AppCoordinator>>,
    tab: &TabId,
    view: Option<u64>,
    name: String,
    source: Option<String>,
    archive: Option<Vec<u8>>,
) {
    match (coordinator, archive) {
        (Some(me), Some(bytes)) => me.save_webkit_file(tab, view, name, bytes, source, true),
        (Some(me), None) => {
            me.report_webkit_save_page_failure(tab, SavePageFailure::ArchiveFailed);
        }
        (None, _) => crate::webkit::telemetry::note_webkit_count("savePageFailure"),
    }
}

fn finish_webkit_page_save(
    coordinator: &Weak<AppCoordinator>,
    tab: &TabId,
    whole_page: bool,
    saved: bool,
) {
    if !whole_page {
        return;
    }
    if saved {
        crate::webkit::telemetry::note_webkit_count("savePage");
        return;
    }
    match coordinator.upgrade() {
        Some(me) => {
            let tab = tab.clone();
            me.post(move |coordinator| {
                coordinator.report_webkit_save_page_failure(&tab, SavePageFailure::WriteFailed);
            });
        }
        None => crate::webkit::telemetry::note_webkit_count("savePageFailure"),
    }
}

pub fn chrome_command_for(command: PageCommand) -> i32 {
    match command {
        PageCommand::Print => IDC_PRINT,
        PageCommand::PrintWithSystemDialog => IDC_BASIC_PRINT,
        PageCommand::SavePage => IDC_SAVE_PAGE,
        PageCommand::InstallPageAsApp => IDC_INSTALL_PWA,
        PageCommand::OpenInApp => IDC_OPEN_IN_PWA_WINDOW,
        PageCommand::ViewSource => IDC_VIEW_SOURCE,
    }
}

pub fn file_url(path: &Path) -> Option<String> {
    path.is_absolute()
        .then(|| url::Url::from_file_path(path).ok())
        .flatten()
        .map(String::from)
}

impl AppCoordinator {
    pub fn run_page_command(&self, tab: &TabId, command: PageCommand) -> Result<(), String> {
        if command == PageCommand::InstallPageAsApp {
            ardia_telemetry::counts::count("install_page_as_app");
            if self
                .store
                .snapshot()
                .tab(tab.as_str())
                .is_some_and(|t| t.profile_id.is_incognito())
            {
                return Err("incognito pages can't be installed as apps".into());
            }
        }
        if command == PageCommand::OpenInApp {
            ardia_telemetry::counts::count("open_in_app");
            if self
                .store
                .snapshot()
                .tab(tab.as_str())
                .is_none_or(|t| t.profile_id.is_incognito())
            {
                return Err("only an open, non-incognito page can open in its app".into());
            }
            if self.internal_page_of(tab).is_some() {
                return Err("Ardia's own pages don't support this command".into());
            }
            if self.runs_in_webkit(tab) {
                return self.run_webkit_page_command(tab, command);
            }
            let opened = self.open_in_app(tab);
            if opened.is_err() {
                self.show_page_command_toast(tab, OPEN_IN_APP_FAILED, ToastKind::Error);
            }
            return opened;
        }
        if self.internal_page_of(tab).is_some() {
            return Err("Ardia's own pages don't support this command".into());
        }
        if self.runs_in_webkit(tab) {
            return self.run_webkit_page_command(tab, command);
        }
        let (Some(engine), Some(engine_tab)) = (self.engine(), self.engine_tab(tab)) else {
            return Err("the page isn't open in the engine".into());
        };
        match engine.tab_action(
            engine_tab,
            TabAction::ExecuteChromeCommand {
                command: chrome_command_for(command),
            },
        ) {
            Ok(true) => Ok(()),
            Ok(false) => Err("the page can't do that right now".into()),
            Err(EngineError::Unsupported(_)) if command == PageCommand::ViewSource => {
                self.open_source_url(tab)
            }
            Err(problem) => Err(problem.to_string()),
        }
    }

    fn open_in_app(&self, tab: &TabId) -> Result<(), String> {
        let reparented = match (self.engine(), self.engine_tab(tab)) {
            (Some(engine), Some(engine_tab)) => {
                self.bridge.lock().reparenting_tabs.insert(engine_tab);
                let answer = engine.tab_action(
                    engine_tab,
                    TabAction::ExecuteChromeCommand {
                        command: IDC_OPEN_IN_PWA_WINDOW,
                    },
                );
                if !matches!(answer, Ok(true)) {
                    self.bridge.lock().reparenting_tabs.remove(&engine_tab);
                }
                answer
            }
            _ => Ok(false),
        };
        match reparented {
            Ok(true) => return Ok(()),
            Ok(false) | Err(EngineError::Unsupported(_)) => {}
            Err(problem) => log::debug!("open in app wasn't reparented: {problem}"),
        }
        let app = self
            .installed_app_for(tab)
            .ok_or("the page isn't an installed app")?;
        let failed_tab = tab.clone();
        if self.open_installed_app(&app, move |c| {
            c.show_page_command_toast(&failed_tab, OPEN_IN_APP_FAILED, ToastKind::Error)
        }) {
            Ok(())
        } else {
            Err(format!("{} didn't open", app.name))
        }
    }

    pub(crate) fn runs_in_webkit(&self, tab: &TabId) -> bool {
        self.page_engine_of(&self.store.snapshot(), tab) == PageEngine::Webkit
    }

    fn run_webkit_page_command(&self, tab: &TabId, command: PageCommand) -> Result<(), String> {
        let opened = match command {
            PageCommand::ViewSource => return self.open_source_url(tab),
            PageCommand::Print | PageCommand::PrintWithSystemDialog => page_file::print(tab),
            PageCommand::SavePage => self.save_webkit_page(tab)?,
            PageCommand::OpenInApp | PageCommand::InstallPageAsApp => {
                self.show_page_command_toast(
                    tab,
                    if command == PageCommand::OpenInApp {
                        "This page can't open in an app"
                    } else {
                        "This page can't be installed as an app"
                    },
                    ToastKind::Error,
                );
                return Ok(());
            }
        };
        opened
            .then_some(())
            .ok_or_else(|| "the page isn't open".into())
    }

    fn show_page_command_toast(&self, tab: &TabId, message: &str, kind: ToastKind) {
        let state = self.store.snapshot();
        let Some(window) = state
            .tab(tab.as_str())
            .map(|page| page.window_id.clone())
            .or_else(|| {
                state
                    .focus_order
                    .iter()
                    .find(|w| state.window(w.as_str()).is_some_and(|w| w.kind.has_tabs()))
                    .cloned()
            })
        else {
            return;
        };
        let toast = ardia_ui::popovers::toast::toast(
            message.to_owned(),
            kind,
            None,
            ardia_state::store::now_ms(),
        );
        self.dispatch_quietly(Action::PushToast { window, toast });
        self.mark_dirty();
    }

    pub(crate) fn report_webkit_save_page_failure(&self, tab: &TabId, failure: SavePageFailure) {
        crate::webkit::telemetry::note_webkit_count("savePageFailure");
        let state = self.store.snapshot();
        let window = state
            .tab(tab.as_str())
            .map(|page| page.window_id.clone())
            .or_else(|| {
                state
                    .focus_order
                    .iter()
                    .find(|w| state.window(w.as_str()).is_some_and(|w| w.kind.has_tabs()))
                    .cloned()
            });
        let Some(window) = window else {
            return;
        };
        let toast = ardia_ui::popovers::toast::toast(
            failure.message(),
            ToastKind::Error,
            None,
            ardia_state::store::now_ms(),
        );
        self.dispatch_quietly(Action::PushToast { window, toast });
        self.mark_dirty();
    }

    fn save_webkit_page(&self, tab: &TabId) -> Result<bool, String> {
        let state = self.store.snapshot();
        let page = state
            .tab(tab.as_str())
            .filter(|page| page_file::saves_page(&page.url))
            .ok_or("there's no web page to save")?;
        let name = page_file::page_file_name(&page.title, &page.url);
        let source = (!page.profile_id.is_incognito()).then(|| page.url.clone());
        let me = self.weak();
        let saving = tab.clone();
        let view = crate::webkit::page::generation(tab);
        Ok(page_file::web_archive(
            tab,
            Box::new(move |archive| {
                finish_webkit_page_archive(me.upgrade(), &saving, view, name, source, archive);
            }),
        ))
    }

    pub(crate) fn save_webkit_file(
        &self,
        tab: &TabId,
        view: Option<u64>,
        name: String,
        bytes: Vec<u8>,
        source: Option<String>,
        whole_page: bool,
    ) {
        let Some(profile) = crate::webkit::page::profile_of(tab) else {
            if whole_page {
                self.report_webkit_save_page_failure(tab, SavePageFailure::ArchiveFailed);
            }
            return;
        };
        let me = self.weak();
        let tab = tab.clone();
        self.resolve_webkit_download_folder(
            &profile,
            Box::new(move |folder, _| {
                if view.is_none() || crate::webkit::page::generation(&tab) != view {
                    log::info!("[webkit] the page changed before it could be saved");
                    if whole_page {
                        if let Some(me) = me.upgrade() {
                            me.report_webkit_save_page_failure(
                                &tab,
                                SavePageFailure::ArchiveFailed,
                            );
                        } else {
                            crate::webkit::telemetry::note_webkit_count("savePageFailure");
                        }
                    }
                    return;
                }
                let folder = folder.unwrap_or_else(|| {
                    std::env::var_os("HOME")
                        .map(PathBuf::from)
                        .unwrap_or_default()
                        .join("Downloads")
                });
                let me_done = me.clone();
                let tab_done = tab.clone();
                page_file::save(
                    &tab,
                    folder,
                    name,
                    bytes,
                    source,
                    Box::new(move |saved| {
                        finish_webkit_page_save(&me_done, &tab_done, whole_page, saved);
                    }),
                );
            }),
        );
    }

    fn open_source_url(&self, tab: &TabId) -> Result<(), String> {
        let state = self.store.snapshot();
        let page = state
            .tab(tab.as_str())
            .filter(|page| crate::history_sync::is_web_page_url(&page.url))
            .ok_or("there's no web page to show source for")?;
        self.dispatch_action(Action::NewTab {
            window: page.window_id.clone(),
            tab: NewTab {
                url: Some(format!("view-source:{}", page.url)),
                opener: Some(tab.clone()),
                profile: Some(page.profile_id.clone()),
                ..NewTab::default()
            },
        })
        .map(|_| ())
        .map_err(|problem| problem.to_string())
    }

    pub fn choose_files_to_open(&self, window: Option<WindowId>) -> Result<(), String> {
        let engine = self.engine().ok_or("there's no engine")?;
        let state = self.store.snapshot();
        let window = window.or_else(|| focused_window(&state));
        let private = window
            .as_ref()
            .and_then(|id| state.window(id.as_str()))
            .is_some_and(|shown| {
                shown.kind == WindowKind::Incognito || shown.profile_id.is_incognito()
            });
        let parent = window
            .as_ref()
            .filter(|_| self.config.hosts_native_windows)
            .and_then(|id| self.engine_window(id));
        let reply = engine.choose_files_to_open(parent);
        let me = self.weak();
        self.spawn(async move {
            match reply.await {
                Ok(paths) => {
                    if let Some(me) = me.upgrade() {
                        me.open_chosen_files(window.as_ref(), private, paths);
                    }
                }
                Err(problem) => log::debug!("the open panel didn't answer: {problem}"),
            }
        });
        Ok(())
    }

    fn files_window(&self, requested: Option<&WindowId>, private: bool) -> Option<WindowId> {
        let state = self.store.snapshot();
        if let Some(requested) = requested.filter(|id| state.window(id.as_str()).is_some()) {
            return Some(requested.clone());
        }
        if private {
            return None;
        }
        let main = |id: &&WindowId| {
            state
                .window(id.as_str())
                .is_some_and(|w| w.kind != WindowKind::LittleArdia && w.kind.has_tabs())
        };
        state
            .focus_order
            .iter()
            .find(main)
            .or_else(|| state.window_order.iter().find(main))
            .cloned()
    }

    pub fn open_chosen_files(
        &self,
        requested: Option<&WindowId>,
        private: bool,
        paths: Vec<PathBuf>,
    ) {
        let mut urls = paths
            .iter()
            .take(MAX_FILES_OPENED_AT_ONCE)
            .filter_map(|path| file_url(path))
            .peekable();
        if urls.peek().is_none() {
            return;
        }
        let (target, mut last) = match self.files_window(requested, private) {
            Some(target) => (target, None),
            None if private => {
                log::debug!("files chosen for a closed private window are dropped");
                return;
            }
            None => {
                let Some(first) = urls.next() else {
                    return;
                };
                match self.dispatch_action(Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: None,
                    url: Some(first),
                    frame: None,
                }) {
                    Ok(outcome) => match outcome.window {
                        Some(window) => {
                            let tab = outcome.tab.or_else(|| {
                                self.store
                                    .snapshot()
                                    .window(window.as_str())
                                    .and_then(|w| w.tab_ids.last().cloned())
                            });
                            (window, tab)
                        }
                        None => return,
                    },
                    Err(problem) => {
                        log::debug!("a chosen file didn't open: {problem}");
                        return;
                    }
                }
            }
        };
        for url in urls {
            match self.dispatch_action(Action::NewTab {
                window: target.clone(),
                tab: NewTab {
                    url: Some(url),
                    after: last.clone(),
                    ..NewTab::default()
                },
            }) {
                Ok(outcome) => last = outcome.tab.or(last),
                Err(problem) => log::debug!("a chosen file didn't open: {problem}"),
            }
        }
        if let Some(tab) = last {
            let _ = self.dispatch_action(Action::ActivateTab { tab });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn save_test_app(label: &str) -> (Arc<AppCoordinator>, WindowId, TabId) {
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        use ardia_state::ids::IdGen;

        let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(label)));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(
            store,
            engine,
            crate::coordinator::CoordinatorConfig::default(),
        );
        app.dispatch_action(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some("https://example.com/".into()),
            frame: None,
        })
        .expect("a window");
        let state = app.store().snapshot();
        let window = state.window_order.first().cloned().expect("a window");
        let tab = state.active_tab(window.as_str()).expect("a tab").id.clone();
        (app, window, tab)
    }

    #[test]
    #[cfg(unix)]
    fn files_become_file_urls() {
        assert_eq!(
            file_url(Path::new("/tmp/a b/c#d.html")).as_deref(),
            Some("file:///tmp/a%20b/c%23d.html")
        );
        assert_eq!(file_url(Path::new("relative.html")), None);
        assert_eq!(chrome_command_for(PageCommand::SavePage), IDC_SAVE_PAGE);
        assert_eq!(
            chrome_command_for(PageCommand::InstallPageAsApp),
            IDC_INSTALL_PWA
        );
    }

    struct WebkitTelemetryGuard;

    impl WebkitTelemetryGuard {
        fn allow() -> Self {
            crate::webkit::telemetry::set_allowed(true);
            Self
        }
    }

    impl Drop for WebkitTelemetryGuard {
        fn drop(&mut self) {
            crate::webkit::telemetry::set_allowed(false);
        }
    }

    #[test]
    fn webkit_save_page_archive_failure_surfaces_error_toast_and_telemetry() {
        use serde_json::Value;

        let _scope = crate::control_scope::ControlScope::isolated();
        let _telemetry = crate::telemetry::test_client::start_isolated(true);
        let _webkit_telemetry = WebkitTelemetryGuard::allow();
        let consent = ardia_telemetry::consent_now();
        let taken = || crate::webkit::telemetry::take_for(consent.as_ref());
        let count_of = |counts: &serde_json::Map<String, Value>, name: &str| {
            counts.get(name).and_then(Value::as_u64).unwrap_or(0)
        };
        let (app, window, tab) = save_test_app("save-page-archive-fail");
        taken();

        finish_webkit_page_archive(
            Some(Arc::clone(&app)),
            &tab,
            Some(1),
            "Example.webarchive".into(),
            Some("https://example.com/".into()),
            None,
        );

        let counts = taken();
        assert_eq!(count_of(&counts, "webkit_save_page_failures"), 1);
        assert_eq!(count_of(&counts, "webkit_pages_saved"), 0);
        let state = app.store().snapshot();
        let toast = state.windows[&window]
            .chrome
            .toasts
            .back()
            .expect("an archive failure toast");
        assert_eq!(toast.kind, ToastKind::Error);
        assert_eq!(toast.message, SAVE_PAGE_ARCHIVE_FAILED);
    }

    #[test]
    fn webkit_save_page_write_outcome_reports_failure_toast_and_success_telemetry() {
        use serde_json::Value;

        let _scope = crate::control_scope::ControlScope::isolated();
        let _telemetry = crate::telemetry::test_client::start_isolated(true);
        let _webkit_telemetry = WebkitTelemetryGuard::allow();
        let consent = ardia_telemetry::consent_now();
        let taken = || crate::webkit::telemetry::take_for(consent.as_ref());
        let count_of = |counts: &serde_json::Map<String, Value>, name: &str| {
            counts.get(name).and_then(Value::as_u64).unwrap_or(0)
        };
        let (app, window, tab) = save_test_app("save-page-write-fail");
        let weak = app.weak();
        taken();

        finish_webkit_page_save(&weak, &tab, true, false);
        app.pump();

        let counts = taken();
        assert_eq!(count_of(&counts, "webkit_save_page_failures"), 1);
        assert_eq!(count_of(&counts, "webkit_pages_saved"), 0);
        let state = app.store().snapshot();
        let toast = state.windows[&window]
            .chrome
            .toasts
            .back()
            .expect("a write failure toast");
        assert_eq!(toast.kind, ToastKind::Error);
        assert_eq!(toast.message, SAVE_PAGE_WRITE_FAILED);

        let toasts_before = state.windows[&window].chrome.toasts.len();
        finish_webkit_page_save(&weak, &tab, true, true);
        app.pump();

        let counts = taken();
        assert_eq!(count_of(&counts, "webkit_pages_saved"), 1);
        assert_eq!(count_of(&counts, "webkit_save_page_failures"), 0);
        assert_eq!(
            app.store().snapshot().windows[&window].chrome.toasts.len(),
            toasts_before
        );
    }

    #[test]
    fn open_in_app_that_finds_no_app_says_so() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, window, tab) = save_test_app("open-in-app-no-app");
        let toasts_before = app.store().snapshot().windows[&window].chrome.toasts.len();

        assert!(app.run_page_command(&tab, PageCommand::OpenInApp).is_err());

        let state = app.store().snapshot();
        let toasts = &state.windows[&window].chrome.toasts;
        assert_eq!(toasts.len(), toasts_before + 1);
        let toast = toasts.back().expect("an open in app failure toast");
        assert_eq!(toast.kind, ToastKind::Error);
        assert_eq!(toast.message, OPEN_IN_APP_FAILED);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn webkit_save_page_background_write_failure_notifies_coordinator() {
        use std::sync::mpsc;
        use std::time::Duration;

        use serde_json::Value;

        let _scope = crate::control_scope::ControlScope::isolated();
        let _telemetry = crate::telemetry::test_client::start_isolated(true);
        let _webkit_telemetry = WebkitTelemetryGuard::allow();
        let consent = ardia_telemetry::consent_now();
        let taken = || crate::webkit::telemetry::take_for(consent.as_ref());
        let count_of = |counts: &serde_json::Map<String, Value>, name: &str| {
            counts.get(name).and_then(Value::as_u64).unwrap_or(0)
        };
        let (app, window, tab) = save_test_app("save-page-bg-write-fail");
        let weak = app.weak();
        taken();

        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("missing").join("Page.webarchive");
        let caller = std::thread::current().id();
        let (done_tx, done_rx) = mpsc::channel();
        page_file::write_file_in_background(
            b"archive-bytes".to_vec(),
            missing,
            true,
            Some("https://example.com/".into()),
            Box::new(move |saved| {
                let worker = std::thread::current().id();
                finish_webkit_page_save(&weak, &tab, true, saved);
                let _ = done_tx.send((saved, worker));
            }),
        );

        let (saved, worker) = done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("background write completed");
        assert!(!saved);
        assert_ne!(worker, caller);
        app.pump();

        let counts = taken();
        assert_eq!(count_of(&counts, "webkit_save_page_failures"), 1);
        assert_eq!(count_of(&counts, "webkit_pages_saved"), 0);
        let state = app.store().snapshot();
        let toast = state.windows[&window]
            .chrome
            .toasts
            .back()
            .expect("a write failure toast");
        assert_eq!(toast.kind, ToastKind::Error);
        assert_eq!(toast.message, SAVE_PAGE_WRITE_FAILED);
    }
}

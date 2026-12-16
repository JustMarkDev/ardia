pub mod engine_offer;
pub mod steps;

pub use engine_offer::{OfferedEngine, offered_engine};

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::scale::px;
use crate::sidebar::motion_clock;
use ardia_state::{BrowserState, Interest, ProfileId, Topics};
use ardia_theme::layout::lights;
use gpui::{
    App, Context, FocusHandle, Focusable, FontWeight, IntoElement, MouseButton, ParentElement,
    PathPromptOptions, Render, SharedString, Styled, Window, div, prelude::*,
};

use crate::host::UiHost;
use crate::host_data::{
    HostLink, HostTopics, ImportBrowser, ImportBrowserProfile, ImportPlan, ImportProgress,
    ImportSidebar, ImportStage, StageState,
};
use crate::keybindings::{Dismiss, RunCommand, RunReservedCommand};
use crate::look::{Look, ui_font};
use crate::msg::{Emit, Msg};
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::controls::{
    ButtonKind, Checkbox, MenuRow, PopUp, PushButton, RadioLook, popover, radio, spinner,
};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::pop_up_menu::{self, PopUpChoice};
use crate::primitives::theme_bridge::traffic_light_origin;
use crate::store_link::StoreLink;
use crate::window::backdrop::BackdropDriver;
use ardia_theme::tokens::{TypeSize, radius, space};

pub const IMPORT_SIZE: [f32; 2] = [640.0, 600.0];
pub const BROWSER_ROW: f32 = 52.0;
pub const AVATAR: f32 = 28.0;
pub const LOADING_TOP: f32 = 80.0;
pub const CHOOSE_TITLE: &str = "Import from Another Browser";
pub const CHOOSE_SUBTITLE: &str = "Import once and stay in your flow. Your tabs, passwords, bookmarks and history come with you, and you stay signed in.";
pub const PROFILES_TITLE: &str = "Unlock your data for import";
pub const PROFILES_SUBTITLE: &str = "Select the profiles you want to import.";
pub const PROFILES_NOTE: &str = "Customize which profiles to bring over to Ardia. The first goes into your selected profile; the others become new profiles.";

pub fn no_browsers_note() -> &'static str {
    if cfg!(target_os = "macos") {
        "No other browsers with data to import were found on this Mac."
    } else {
        "No other browsers with data to import were found on this computer."
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stage {
    Choosing,
    Profiles,
    Access,
    Safari {
        error: Option<String>,
    },
    Unlock {
        error: Option<String>,
    },
    Started {
        source: String,
        at: Instant,
        after_run: Option<u64>,
    },
}

pub struct ImportWindowView {
    pub(crate) host: Arc<dyn UiHost>,
    pub(crate) state: Arc<BrowserState>,
    pub(crate) look: Look,
    pub(crate) emit: Emit,
    pub(crate) browsers: Option<Vec<ImportBrowser>>,
    pub(crate) source: Option<String>,
    pub(crate) source_profiles: Vec<String>,
    pub(crate) spaces: Vec<String>,
    pub(crate) kinds: Vec<String>,
    pub(crate) target: Option<ProfileId>,
    pub(crate) target_menu: bool,
    pub(crate) stage: Stage,
    pub(crate) progress: Option<ImportProgress>,
    pub(crate) done_pending: bool,
    pub(crate) done_ready: bool,
    pub(crate) safari_cookies: bool,
    pub(crate) unlocking: bool,
    pub(crate) plan_source: Option<String>,
    pub(crate) preferred: Option<PreferredSource>,
    pub(crate) first_setup: bool,
    focus: FocusHandle,
    backdrop: BackdropDriver,
    _store: StoreLink,
    _host: HostLink,
}

impl Focusable for ImportWindowView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ImportWindowView {
    pub fn new(host: Arc<dyn UiHost>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = crate::store_link::utility_snapshot(host.store());
        crate::scale::sync(&state, cx);
        let look = Look::new(&state, "", window.appearance());
        let store = StoreLink::new(
            host.store(),
            Interest::Topics(Topics::PROFILES | Topics::SETTINGS),
            window,
            cx,
            Self::sync,
        );
        let host_link = HostLink::new(
            host.host_signal(),
            HostTopics::IMPORT | HostTopics::FILE_ICONS,
            window,
            cx,
            Self::on_progress,
        );
        host.import_command(crate::host::ImportCommand::RefreshBrowsers);
        let target = Some(state.last_active_profile());
        let mut view = ImportWindowView {
            emit: Emit::new(cx.weak_entity(), Self::handle),
            host,
            state,
            look,
            browsers: None,
            source: None,
            source_profiles: Vec::new(),
            spaces: Vec::new(),
            kinds: Vec::new(),
            target,
            target_menu: false,
            stage: Stage::Choosing,
            progress: None,
            done_pending: false,
            done_ready: false,
            safari_cookies: true,
            unlocking: false,
            plan_source: None,
            preferred: None,
            first_setup: cx.try_global::<FirstSetupOpen>().is_some_and(|open| open.0),
            focus: cx.focus_handle(),
            backdrop: BackdropDriver::default(),
            _store: store,
            _host: host_link,
        };
        view.preferred = take_preferred_source(cx);
        view.take_browsers();
        cx.set_global(ImportWindowOpen(true));
        cx.on_release(|view: &mut ImportWindowView, cx| {
            let running = matches!(view.stage, Stage::Started { .. })
                && !view.progress.as_ref().is_some_and(|p| p.finished);
            if running {
                view.host.import_command(crate::host::ImportCommand::Cancel);
            }
            view.host
                .import_command(crate::host::ImportCommand::ForgetKeys);
            cx.set_global(ImportWindowOpen(false));
        })
        .detach();
        cx.observe_window_activation(window, |view, window, cx| {
            if window.is_window_active()
                && (view.waits_for_access() || view.missing_source().is_some())
            {
                view.host
                    .import_command(crate::host::ImportCommand::RefreshBrowsers);
                cx.notify();
            }
        })
        .detach();
        cx.observe_global::<FirstSetupOpen>(|view, cx| {
            view.first_setup = cx.global::<FirstSetupOpen>().0;
        })
        .detach();
        cx.observe_global_in::<PreferredSource>(window, |view, _, cx| {
            if view.stage != Stage::Choosing {
                return;
            }
            let Some(wanted) = take_preferred_source(cx) else {
                return;
            };
            view.preferred = Some(wanted);
            view.follow_request();
            cx.notify();
        })
        .detach();
        view.backdrop.aim(
            view.look.backdrop(crate::window::looks_active(window)),
            false,
            motion_clock::now(),
        );
        view.backdrop.apply(window, motion_clock::now());
        window.focus(&view.focus, cx);
        view
    }

    pub fn stage(&self) -> &Stage {
        &self.stage
    }

    fn waits_for_access(&self) -> bool {
        match self.stage {
            Stage::Access => true,
            Stage::Safari { .. } => !self.chosen().is_some_and(|b| b.safari_access),
            _ => false,
        }
    }

    pub fn progress(&self) -> Option<&ImportProgress> {
        self.progress.as_ref()
    }

    pub fn showing_done(&self) -> bool {
        self.done_ready
    }

    pub fn missing_source(&self) -> Option<&str> {
        if self.stage != Stage::Choosing {
            return None;
        }
        self.browsers.as_ref()?;
        self.preferred.as_ref().map(|wanted| wanted.name.as_str())
    }

    pub fn chosen(&self) -> Option<&ImportBrowser> {
        let id = self.source.as_ref()?;
        self.browsers
            .as_ref()?
            .iter()
            .find(|browser| &browser.id == id)
    }

    fn take_browsers(&mut self) {
        let fresh = self.host.import_browsers();
        if fresh == self.browsers {
            return;
        }
        self.browsers = fresh;
        if self.stage == Stage::Access
            && let Some(updated) = self.chosen().cloned()
            && !updated.needs_full_disk_access
        {
            self.choose(&updated);
            self.stage = Stage::Choosing;
        }
        self.follow_request();
        if self.chosen().is_none()
            && let Some(first) = self
                .browsers
                .as_deref()
                .and_then(|list| starting_source(list, self.preferred.as_ref()))
                .cloned()
        {
            self.choose(&first);
        }
    }

    fn follow_request(&mut self) {
        if self.stage != Stage::Choosing {
            return;
        }
        let Some(list) = self.browsers.as_deref() else {
            return;
        };
        let Some(wanted) = self.preferred.as_ref() else {
            return;
        };
        match starting_source(list, Some(wanted)).cloned() {
            Some(browser) => {
                self.preferred = None;
                self.choose(&browser);
            }
            None => self.source = None,
        }
    }

    fn choose(&mut self, browser: &ImportBrowser) {
        self.source = Some(browser.id.clone());
        self.source_profiles = browser.default_profiles();
        self.spaces = browser.default_spaces();
        self.kinds = browser.kinds.clone();
    }

    fn selected_profiles(&self, browser: &ImportBrowser) -> Vec<ImportBrowserProfile> {
        browser
            .profiles
            .iter()
            .filter(|profile| {
                self.source_profiles.contains(&profile.id)
                    || (browser.by_spaces()
                        && profile.spaces.iter().any(|s| self.spaces.contains(&s.id)))
            })
            .cloned()
            .collect()
    }

    fn tabs_locked(&self, browser: &ImportBrowser) -> bool {
        let sidebar_kinds = ["tabs", "pinnedTabs", "favorites"]
            .iter()
            .any(|k| self.kinds.iter().any(|picked| picked == k));
        self.selected_profiles(browser).iter().any(|p| {
            p.tabs_need_key
                && (self.kinds.iter().any(|k| k == "tabs") || (p.dia_sidebar && sidebar_kinds))
        })
    }

    fn needs_unlock(&self, browser: &ImportBrowser) -> bool {
        browser.needs_keychain && (steps::needs_unlock(&self.kinds) || self.tabs_locked(browser))
    }

    fn on_progress(&mut self, topics: HostTopics, _: &mut Window, cx: &mut Context<Self>) {
        if !topics.intersects(HostTopics::IMPORT) {
            cx.notify();
            return;
        }
        self.take_browsers();
        self.refresh_progress();
        if let Some(error) = self.safari_failure() {
            self.stage = Stage::Safari { error: Some(error) };
            self.progress = None;
            cx.notify();
            return;
        }
        let finished = self.progress.as_ref().is_some_and(|p| p.finished);
        if finished && !self.done_pending {
            self.done_pending = true;
            cx.spawn(async move |view, cx| {
                cx.background_executor().timer(DONE_DELAY).await;
                let _ = view.update(cx, |view, cx| {
                    view.done_ready = true;
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn refresh_progress(&mut self) {
        let Stage::Started { after_run, .. } = &self.stage else {
            self.progress = None;
            return;
        };
        let after_run = *after_run;
        let answered = self.progress.take().and_then(|progress| {
            let notice = progress.search_engine.filter(|n| !n.offered)?;
            Some((progress.run, notice))
        });
        self.progress = self
            .host
            .import_progress()
            .filter(|progress| Some(progress.run) != after_run);
        if let Some((run, notice)) = answered
            && let Some(progress) = self.progress.as_mut()
            && progress.run == run
            && progress.search_engine.as_ref().is_some_and(|n| n.offered)
        {
            progress.search_engine = Some(notice);
        }
    }

    fn sync(&mut self, _: Topics, window: &mut Window, cx: &mut Context<Self>) {
        self.state = crate::store_link::utility_snapshot(self.host.store());
        crate::scale::sync(&self.state, cx);
        if self.look.refresh(&self.state, "", window.appearance()) {
            self.backdrop.aim(
                self.look.backdrop(crate::window::looks_active(window)),
                false,
                motion_clock::now(),
            );
        }
        self.backdrop.apply(window, motion_clock::now());
        if self
            .target
            .as_ref()
            .is_some_and(|p| self.state.profile(p.as_str()).is_none())
        {
            self.target = Some(self.state.last_active_profile());
        }
        cx.notify();
    }

    fn safari_failure(&self) -> Option<String> {
        let progress = self.progress.as_ref()?;
        let problem = progress.error.as_deref()?;
        match self.plan_source.as_deref()? {
            SAFARI_EXPORT => Some(
                if problem == "Not a zip file"
                    || problem.contains("doesn't look like a Safari export")
                {
                    "Please select a folder or zip file.".to_owned()
                } else {
                    "The selected file is invalid. Please try again.".to_owned()
                },
            ),
            SAFARI => Some(if problem.contains("Full Disk Access") {
                "Ardia still doesn't have Full Disk Access. Grant it above, or use the export file below.".to_owned()
            } else {
                "Couldn't read Safari's data. Try the export file below.".to_owned()
            }),
            _ => None,
        }
    }

    fn unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(browser) = self.chosen().cloned() else {
            return;
        };
        if self.unlocking {
            return;
        }
        self.unlocking = true;
        self.stage = Stage::Unlock { error: None };
        let answer = self.host.unlock_import(browser.id.clone(), browser.name);
        cx.spawn_in(window, async move |view, cx| {
            let outcome = answer.await.unwrap_or_else(|_| Err("cancelled".into()));
            let _ = view.update(cx, |view, cx| {
                view.unlocking = false;
                if !matches!(view.stage, Stage::Unlock { .. }) {
                    return;
                }
                match outcome {
                    Ok(()) => {
                        if let Some(plan) = view.plan() {
                            view.start(plan);
                        }
                    }
                    Err(error) => view.stage = Stage::Unlock { error: Some(error) },
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start(&mut self, mut plan: ImportPlan) {
        plan.first_setup = self.first_setup;
        self.preferred = None;
        self.plan_source = Some(plan.source_id.clone());
        let after_run = self.host.import_progress().map(|progress| progress.run);
        self.stage = Stage::Started {
            source: plan.source_name.clone(),
            at: motion_clock::now(),
            after_run,
        };
        self.target_menu = false;
        self.host
            .import_command(crate::host::ImportCommand::Run(Box::new(plan)));
        self.refresh_progress();
    }

    fn plan(&self) -> Option<ImportPlan> {
        let browser = self.chosen()?;
        let by_spaces = browser.by_spaces();
        let mut wanted = self.kinds.clone();
        if by_spaces {
            wanted.retain(|k| !HIDDEN_KINDS.contains(&k.as_str()));
            if wanted.iter().any(|k| k == "tabs") {
                wanted.extend(["spaces".to_owned(), "pinnedTabs".to_owned()]);
            }
        }
        Some(ImportPlan {
            source_id: browser.id.clone(),
            source_name: browser.name.clone(),
            profiles: self.selected_profiles(browser),
            kinds: KIND_ORDER
                .iter()
                .filter(|kind| wanted.iter().any(|picked| picked == *kind))
                .map(|kind| (*kind).to_owned())
                .collect(),
            target: self.target.clone(),
            file: None,
            spaces: if by_spaces {
                self.spaces.clone()
            } else {
                Vec::new()
            },
            spaces_chosen: by_spaces,
            without_key: false,
            first_setup: self.first_setup,
        })
    }

    fn continue_import(&mut self) {
        let Some(browser) = self.chosen().cloned() else {
            return;
        };
        if self.stage == Stage::Choosing && browser.needs_full_disk_access {
            self.stage = Stage::Access;
            return;
        }
        if self.stage == Stage::Choosing && browser.id == SAFARI {
            self.stage = Stage::Safari { error: None };
            return;
        }
        if self.stage == Stage::Choosing
            && (browser.profiles.len() > 1 || (browser.by_spaces() && browser.spaces().len() > 1))
        {
            self.stage = Stage::Profiles;
            return;
        }
        if !matches!(self.stage, Stage::Unlock { .. }) && self.needs_unlock(&browser) {
            self.stage = Stage::Unlock { error: None };
            return;
        }
        if let Some(plan) = self.plan() {
            self.start(plan);
        }
    }

    pub fn profiles_ready(&self) -> bool {
        let Some(browser) = self.chosen() else {
            return false;
        };
        if !browser.by_spaces() {
            return !self.source_profiles.is_empty();
        }
        !self.spaces.is_empty()
            || (browser.sidebar == ImportSidebar::Zen
                && browser
                    .profiles
                    .iter()
                    .any(|p| p.spaces.is_empty() && self.source_profiles.contains(&p.id)))
    }

    fn skip_encrypted(&mut self) {
        self.kinds
            .retain(|kind| !steps::ENCRYPTED_KINDS.contains(&kind.as_str()));
        match self.plan().map(|mut plan| {
            plan.without_key = true;
            plan
        }) {
            Some(plan) if !plan.kinds.is_empty() => self.start(plan),
            _ => self.stage = Stage::Choosing,
        }
    }

    fn back_from_unlock(&mut self) {
        let many = self.chosen().is_some_and(|browser| {
            browser.profiles.len() > 1 || (browser.by_spaces() && browser.spaces().len() > 1)
        });
        self.stage = if many {
            Stage::Profiles
        } else {
            Stage::Choosing
        };
    }

    fn import_safari_direct(&mut self) {
        let Some(browser) = self.chosen().cloned() else {
            return;
        };
        self.start(ImportPlan {
            source_id: SAFARI.into(),
            source_name: browser.name,
            profiles: Vec::new(),
            kinds: browser
                .kinds
                .iter()
                .cloned()
                .chain(self.safari_cookies.then(|| "cookies".to_owned()))
                .collect(),
            target: self.target.clone(),
            file: None,
            ..ImportPlan::default()
        });
    }

    fn import_safari_export(&mut self, path: String) {
        if !path.to_lowercase().ends_with(".zip") && !std::path::Path::new(&path).is_dir() {
            self.stage = Stage::Safari {
                error: Some(
                    "This doesn't look like a Safari export. Choose the .zip file Safari saved."
                        .into(),
                ),
            };
            return;
        }
        self.start(ImportPlan {
            source_id: SAFARI_EXPORT.into(),
            source_name: "Safari".into(),
            profiles: Vec::new(),
            kinds: vec![
                "bookmarks".into(),
                "history".into(),
                "passwords".into(),
                "cards".into(),
            ],
            target: self.target.clone(),
            file: Some(path),
            ..ImportPlan::default()
        });
    }

    fn choose_safari_zip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |view, cx| {
            let Some(path) = crate::file_prompt::chosen_path(paths, "Safari export").await else {
                return;
            };
            let _ = view.update(cx, |view, cx| {
                view.import_safari_export(path.to_string_lossy().into_owned());
                cx.notify();
            });
        })
        .detach();
    }

    fn choose_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        let target = self.target.clone();
        cx.spawn_in(window, async move |view, cx| {
            let Some(path) = crate::file_prompt::chosen_path(paths, "bookmarks file").await else {
                return;
            };
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "file".to_owned());
            let _ = view.update(cx, |view, cx| {
                view.start(ImportPlan {
                    source_id: "html".into(),
                    source_name: name,
                    profiles: Vec::new(),
                    kinds: vec!["bookmarks".into()],
                    target,
                    file: Some(path.to_string_lossy().into_owned()),
                    ..ImportPlan::default()
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub fn handle_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.handle(
            Msg::Command(SharedString::from(command.to_owned())),
            window,
            cx,
        );
    }

    fn handle(&mut self, msg: Msg, window: &mut Window, cx: &mut Context<Self>) {
        let Some(msg) = msg.deliver(&*self.host, None, cx) else {
            self.sync(Topics::ALL, window, cx);
            return;
        };
        if let Msg::Command(id) = msg {
            match id.as_ref() {
                "import:start" => {
                    if matches!(self.stage, Stage::Unlock { .. }) {
                        self.unlock(window, cx);
                    } else {
                        self.continue_import();
                    }
                }
                "import:safariCookies" => self.safari_cookies = !self.safari_cookies,
                "import:file" => self.choose_file(window, cx),
                "import:back" => {
                    if matches!(self.stage, Stage::Unlock { .. }) {
                        self.back_from_unlock();
                    } else {
                        self.stage = Stage::Choosing;
                    }
                }
                "import:skipEncrypted" => self.skip_encrypted(),
                "import:safariDirect" => self.import_safari_direct(),
                "import:safariZip" => self.choose_safari_zip(window, cx),
                "import:openAccess" => self
                    .host
                    .import_command(crate::host::ImportCommand::OpenFullDiskAccess),
                "import:recheck" => self
                    .host
                    .import_command(crate::host::ImportCommand::RefreshBrowsers),
                "import:useEngine" => self.use_offered_engine(cx),
                "import:targetMenu" => self.target_menu = !self.target_menu,
                "import:again" => {
                    self.stage = Stage::Choosing;
                    self.progress = None;
                    self.done_pending = false;
                    self.done_ready = false;
                }
                "import:cancel" => {
                    if matches!(self.stage, Stage::Started { .. }) && !self.done_ready {
                        self.host.import_command(crate::host::ImportCommand::Cancel);
                    }
                    window.remove_window()
                }
                "std:closeWindow:" | "closeTab" | "import:done" => window.remove_window(),
                other => {
                    if let Some(id) = other.strip_prefix("import:source:") {
                        let found = self
                            .browsers
                            .as_ref()
                            .and_then(|list| list.iter().find(|b| b.id == id))
                            .cloned();
                        if let Some(browser) = found {
                            self.preferred = None;
                            self.choose(&browser);
                        }
                    } else if let Some(path) = other.strip_prefix("import:safariFile:") {
                        self.import_safari_export(path.to_owned());
                    } else if let Some(kind) = other.strip_prefix("import:kind:") {
                        toggle(&mut self.kinds, kind);
                    } else if let Some(profile) = other.strip_prefix("import:profile:") {
                        toggle(&mut self.source_profiles, profile);
                    } else if let Some(space) = other.strip_prefix("import:space:") {
                        toggle(&mut self.spaces, space);
                    } else if let Some(target) = other.strip_prefix("import:target:") {
                        self.target = Some(ProfileId::new(target));
                        self.target_menu = false;
                    }
                }
            }
            cx.notify();
        }
    }

    fn use_offered_engine(&mut self, cx: &mut Context<Self>) {
        let Some(progress) = self.progress.as_mut() else {
            return;
        };
        let Some(notice) = progress.search_engine.as_mut().filter(|n| n.offered) else {
            return;
        };
        let settings = self.host.store().snapshot().settings.clone();
        notice.offered = false;
        let offered = match offered_engine(&settings, &notice.choice) {
            Ok(offered) => offered,
            Err(reason) => {
                notice.failure = Some(reason);
                let _ =
                    Msg::Count("import_search_engine_offers_failed").deliver(&*self.host, None, cx);
                return;
            }
        };
        let mut actions: Vec<_> = offered
            .added
            .into_iter()
            .map(|patch| ardia_state::Action::UpdateSettings {
                patch,
                from_sync: false,
            })
            .collect();
        let id = offered.id;
        let renamed = offered.renamed;
        if settings.search_engine == id {
            return;
        }
        actions.push(ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("searchEngine", id.clone()),
            from_sync: false,
        });
        notice.choice = crate::host_data::EngineChoice::Known(id);
        let _ = Msg::Count("import_search_engine_offers_taken").deliver(&*self.host, None, cx);
        if renamed {
            let _ =
                Msg::Count("import_search_engine_offers_renamed").deliver(&*self.host, None, cx);
        }
        let _ = Msg::Stores(actions).deliver(&*self.host, None, cx);
    }

    fn on_run_command(&mut self, action: &RunCommand, window: &mut Window, cx: &mut Context<Self>) {
        self.handle(Msg::Command(action.id.clone()), window, cx);
    }

    fn on_reserved(
        &mut self,
        action: &RunReservedCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.handle(Msg::Command(action.id.clone()), window, cx);
    }

    fn on_dismiss(&mut self, _: &Dismiss, window: &mut Window, _: &mut Context<Self>) {
        window.remove_window();
    }
}

pub const KIND_ORDER: [&str; 12] = [
    "bookmarks",
    "history",
    "passwords",
    "cookies",
    "autofill",
    "tabs",
    "spaces",
    "pinnedTabs",
    "favorites",
    "linkRules",
    "archive",
    "extensions",
];

pub const HIDDEN_KINDS: [&str; 2] = ["spaces", "pinnedTabs"];

pub struct ImportWindowOpen(pub bool);

impl gpui::Global for ImportWindowOpen {}

pub struct FirstSetupOpen(pub bool);

impl gpui::Global for FirstSetupOpen {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreferredSource {
    pub id: String,
    pub name: String,
}

impl gpui::Global for PreferredSource {}

pub fn request_source(browser_id: &str, name: &str, cx: &mut App) {
    cx.set_global(PreferredSource {
        id: browser_id.to_owned(),
        name: name.to_owned(),
    });
}

fn take_preferred_source(cx: &mut App) -> Option<PreferredSource> {
    let wanted = cx.try_global::<PreferredSource>().cloned()?;
    cx.remove_global::<PreferredSource>();
    Some(wanted)
}

pub fn starting_source<'a>(
    list: &'a [ImportBrowser],
    requested: Option<&PreferredSource>,
) -> Option<&'a ImportBrowser> {
    match requested {
        Some(wanted) => list.iter().find(|b| b.id == wanted.id),
        None => list
            .iter()
            .find(|b| b.id != SAFARI && !b.needs_full_disk_access)
            .or(list.first()),
    }
}

pub fn missing_note(name: &str) -> String {
    crate::i18n::tf(
        "{name} has no data to import yet: open it once, or pick another browser.",
        &[("name", name)],
    )
}

fn missing_notice(name: &str, p: &crate::look::Palette) -> gpui::AnyElement {
    let note = missing_note(name);
    div()
        .id("import-missing-source")
        .a11y_raw(Role::Status, note.clone())
        .debug_selector(|| "import-missing-source".to_owned())
        .mb(px(space::L))
        .px(px(space::L))
        .py(px(space::M))
        .rounded(px(radius::card()))
        .border(px(1.))
        .border_color(p.group_stroke)
        .bg(p.group_box)
        .flex()
        .items_center()
        .gap(px(space::M))
        .child(icon(Icon::Info, 16., p.text_secondary))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(TypeSize::Body.points()))
                .text_color(p.text_secondary)
                .child(SharedString::from(note)),
        )
        .into_any_element()
}

pub fn kind_title(browser: &ImportBrowser, kind: &str) -> &'static str {
    let dia_tabs = browser.asks_app_for_tabs || browser.profiles.iter().any(|p| p.dia_sidebar);
    match kind {
        "tabs" if browser.by_spaces() => "Spaces and tabs",
        "tabs" if dia_tabs => "Open tabs",
        "favorites" if browser.sidebar == ImportSidebar::Zen => "Essentials",
        other => kind_look(other).0,
    }
}

pub fn shown_kinds(browser: &ImportBrowser) -> Vec<&'static str> {
    let dia_tabs = browser.asks_app_for_tabs || browser.profiles.iter().any(|p| p.dia_sidebar);
    KIND_ORDER
        .iter()
        .copied()
        .filter(|kind| browser.kinds.iter().any(|known| known == kind))
        .filter(|kind| !HIDDEN_KINDS.contains(kind) || (dia_tabs && *kind == "pinnedTabs"))
        .collect()
}
pub const SAFARI: &str = "safari";
pub const SAFARI_EXPORT: &str = "safari-export";

fn toggle(list: &mut Vec<String>, id: &str) {
    if let Some(at) = list.iter().position(|known| known == id) {
        list.remove(at);
    } else {
        list.push(id.to_owned());
    }
}

fn command(text: String) -> Msg {
    Msg::Command(SharedString::from(text))
}

fn browser_row(view: &ImportWindowView, browser: &ImportBrowser) -> gpui::AnyElement {
    let p = view.look.p;
    let selected = view.source.as_deref() == Some(browser.id.as_str());
    let detail = browser.detail();
    let key = browser.id.clone();
    let hover = p.row_hover;
    let choice = PushButton::choice(
        SharedString::from(format!("import-source:{}", browser.id)),
        browser.name.clone(),
        selected,
    );
    choice
        .debug_selector(move || format!("import-source:{key}"))
        .h(px(BROWSER_ROW))
        .px(px(space::L))
        .flex()
        .items_center()
        .gap(px(space::L))
        .rounded(px(radius::card()))
        .border(px(if selected { 2.0 } else { 1.0 }))
        .border_color(if selected {
            p.form_accent
        } else {
            p.group_stroke
        })
        .bg(if selected {
            p.form_accent.opacity(0x26 as f32 / 255.0)
        } else {
            p.group_box
        })
        .when(!selected, |this| this.hover(move |style| style.bg(hover)))
        .on_click(
            view.emit
                .click(command(format!("import:source:{}", browser.id))),
        )
        .child(radio(selected, RadioLook::Form, &p))
        .child(
            div()
                .size(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .child(steps::app_icon(view, &browser.id, 32.)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(TypeSize::Title.points()))
                .font_weight(FontWeight::MEDIUM)
                .child(SharedString::from(browser.name.clone())),
        )
        .when(!detail.is_empty(), |this| {
            this.child(
                div()
                    .text_size(px(TypeSize::Small.points()))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(detail)),
            )
        })
        .into_any_element()
}

fn choose_body(view: &ImportWindowView) -> gpui::AnyElement {
    let p = view.look.p;
    let Some(browsers) = view.browsers.as_ref() else {
        return div()
            .mt(px(LOADING_TOP))
            .flex()
            .justify_center()
            .child(spinner(16., p.text_secondary))
            .into_any_element();
    };
    let chosen = view.chosen();
    div()
        .child(title_block(
            CHOOSE_TITLE.to_owned(),
            Some(CHOOSE_SUBTITLE),
            false,
            &p,
        ))
        .when_some(view.missing_source(), |this, name| {
            this.child(missing_notice(name, &p))
        })
        .child(if browsers.is_empty() {
            div()
                .mt(px(space::XXL))
                .text_center()
                .text_size(px(TypeSize::Body.points()))
                .text_color(p.text_secondary)
                .child(no_browsers_note())
                .into_any_element()
        } else {
            div()
                .id("import-sources")
                .a11y(Role::RadioGroup, CHOOSE_TITLE)
                .flex()
                .flex_col()
                .gap(px(space::S))
                .children(browsers.iter().map(|browser| browser_row(view, browser)))
                .into_any_element()
        })
        .when_some(
            chosen.filter(|b| !b.needs_full_disk_access),
            |this, browser| {
                this.child(
                    div()
                        .mt(px(space::XXL))
                        .child(
                            div()
                                .mb(px(space::M))
                                .text_size(px(TypeSize::Body.points()))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(crate::i18n::t("What to import")),
                        )
                        .child(div().flex().flex_wrap().gap(px(space::XL)).children(
                            shown_kinds(browser).into_iter().map(|kind| {
                                let on = view.kinds.iter().any(|picked| picked == kind);
                                let emit = view.emit.clone();
                                let toggle = command(format!("import:kind:{kind}"));
                                div()
                                    .debug_selector(move || format!("import-data:{kind}"))
                                    .child(
                                        Checkbox::new(
                                            SharedString::from(format!("import-data:{kind}")),
                                            on,
                                            kind_title(browser, kind),
                                            &p,
                                        )
                                        .on_toggle(
                                            move |_, window, cx| {
                                                emit.send(toggle.clone(), window, cx)
                                            },
                                        ),
                                    )
                            }),
                        ))
                        .when_some(dia_tabs_note(browser), |this, note| {
                            this.child(
                                div()
                                    .mt(px(space::ML))
                                    .text_size(px(TypeSize::Caption.points()))
                                    .text_color(p.text_secondary)
                                    .child(note),
                            )
                        }),
                )
            },
        )
        .into_any_element()
}

const DIA_NOT_SHARED: &str =
    "Custom tab names, colors, spaces and folders stay in Dia: its AppleScript doesn't share them.";
const DIA_ASKED: &str = "Ardia asks Dia for its open and pinned tabs, opening it in the background if it isn't running.";
const DIA_READ: &str = "Ardia reads Dia's sidebar from its own files, without opening Dia: spaces, folders, groups, split views and renamed tabs come over as they are.";

pub fn dia_tabs_note(browser: &ImportBrowser) -> Option<String> {
    let files = browser.profiles.iter().filter(|p| p.dia_sidebar).count();
    if !browser.asks_app_for_tabs && files == 0 {
        return None;
    }
    Some(if files == 0 {
        format!("{DIA_ASKED} {DIA_NOT_SHARED}")
    } else if files == browser.profiles.len() {
        DIA_READ.to_owned()
    } else {
        format!(
            "{DIA_READ} For a profile last opened in an older Dia, Ardia asks Dia for its open and pinned tabs instead."
        )
    })
}

fn monogram(name: &str, p: &crate::look::Palette) -> gpui::AnyElement {
    let letter = name
        .trim()
        .chars()
        .next()
        .map_or_else(|| "?".to_owned(), |c| c.to_uppercase().collect());
    let _ = p;
    div()
        .flex_none()
        .size(px(AVATAR))
        .rounded_full()
        .bg(crate::primitives::theme_bridge::hsla(
            ardia_theme::ProfileColor::Neutral.spec().swatch,
        ))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(TypeSize::Body.points()))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(crate::primitives::theme_bridge::hsla(
            ardia_theme::RgbaColor::WHITE,
        ))
        .child(letter)
        .into_any_element()
}

pub const SPACES_TITLE: &str = "Select spaces to import";
const FIRST_SPACE_NOTE: &str = "The first space goes into your selected profile and the others become new profiles. If Personal is your only profile and you haven't changed it, it takes the first space's name, emoji and color instead.";

pub fn spaces_note(name: &str, zen: bool) -> String {
    if zen {
        format!(
            "Customize which spaces to bring over to {}. {FIRST_SPACE_NOTE} The spaces of one {name} profile share its logins, cookies and history, and a space tied to a container gets a profile of its own with that container's Essentials.",
            steps::APP
        )
    } else {
        format!(
            "Customize which spaces to bring over to {}. {FIRST_SPACE_NOTE} The spaces of one {name} profile share its logins, cookies, extensions and history, as in {name}.",
            steps::APP
        )
    }
}

pub fn space_subtitle(
    browser: &ImportBrowser,
    profile: &ImportBrowserProfile,
    space: &crate::host_data::ImportSpace,
) -> String {
    let many = browser
        .profiles
        .iter()
        .filter(|p| !p.spaces.is_empty())
        .count()
        > 1;
    [
        Some(plural(space.pinned_count, "pinned tab")),
        Some(plural(space.tab_count, "tab")),
        many.then(|| profile.name.clone()),
        space
            .container_name
            .as_ref()
            .map(|c| format!("{c} container")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

fn select_row(
    view: &ImportWindowView,
    key: String,
    on: bool,
    leading: gpui::AnyElement,
    title: String,
    subtitle: Option<String>,
    toggle: Msg,
) -> gpui::AnyElement {
    let p = view.look.p;
    let selector = key.clone();
    crate::primitives::controls::Checkbox::row(SharedString::from(key.clone()), title.clone(), on)
        .debug_selector(move || selector)
        .min_h(px(46.))
        .px(px(14.))
        .py(px(space::M))
        .items_center()
        .gap(px(space::ML))
        .border_b(px(0.5))
        .border_color(p.divider)
        .on_click(view.emit.click(toggle))
        .child({
            let boxed = format!("{key}-box");
            div().debug_selector(move || boxed).child(Checkbox::new(
                SharedString::from(format!("{key}-box")),
                on,
                "",
                &p,
            ))
        })
        .child(leading)
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(TypeSize::Body.points()))
                        .child(SharedString::from(title)),
                )
                .when_some(subtitle, |this, subtitle| {
                    this.child(
                        div()
                            .text_size(px(TypeSize::Caption.points()))
                            .text_color(p.text_secondary)
                            .child(SharedString::from(subtitle)),
                    )
                }),
        )
        .into_any_element()
}

fn space_icon(space: &crate::host_data::ImportSpace, p: &crate::look::Palette) -> gpui::AnyElement {
    match &space.emoji {
        Some(emoji) => div()
            .flex_none()
            .size(px(AVATAR))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(TypeSize::Title.points()))
            .child(SharedString::from(emoji.clone()))
            .into_any_element(),
        None => monogram(&space.name, p),
    }
}

fn profiles_body(view: &ImportWindowView) -> gpui::AnyElement {
    let p = view.look.p;
    let Some(browser) = view.chosen() else {
        return div().into_any_element();
    };
    if browser.by_spaces() {
        let zen = browser.sidebar == ImportSidebar::Zen;
        let mut rows: Vec<gpui::AnyElement> = browser
            .spaces()
            .into_iter()
            .map(|(profile, space)| {
                select_row(
                    view,
                    format!("import-space:{}", space.id),
                    view.spaces.contains(&space.id),
                    space_icon(space, &p),
                    if space.name.is_empty() {
                        "Space".to_owned()
                    } else {
                        space.name.clone()
                    },
                    Some(space_subtitle(browser, profile, space)),
                    command(format!("import:space:{}", space.id)),
                )
            })
            .collect();
        if zen {
            rows.extend(
                browser
                    .profiles
                    .iter()
                    .filter(|profile| profile.spaces.is_empty())
                    .map(|profile| {
                        select_row(
                            view,
                            format!("import-profile:{}", profile.id),
                            view.source_profiles.contains(&profile.id),
                            monogram(&profile.name, &p),
                            profile.name.clone(),
                            profile.is_default.then(|| "Default profile".to_owned()),
                            command(format!("import:profile:{}", profile.id)),
                        )
                    }),
            );
        }
        return div()
            .child(title_block(
                SPACES_TITLE.to_owned(),
                Some(
                    format!(
                        "We'll import your {} spaces, tabs, and folders to {}.",
                        browser.name,
                        steps::APP
                    )
                    .as_str(),
                ),
                false,
                &p,
            ))
            .child(
                div()
                    .mb(px(space::ML))
                    .text_size(px(TypeSize::Small.points()))
                    .text_color(p.text_secondary)
                    .child(spaces_note(&browser.name, zen)),
            )
            .child(
                div()
                    .rounded(px(ardia_theme::tokens::concentric(
                        ardia_theme::tokens::radius::card(),
                        ardia_theme::tokens::space::XXS,
                    )))
                    .bg(p.group_box)
                    .border(px(0.5))
                    .border_color(p.group_stroke)
                    .overflow_hidden()
                    .children(rows),
            )
            .into_any_element();
    }
    div()
        .child(title_block(
            PROFILES_TITLE.to_owned(),
            Some(PROFILES_SUBTITLE),
            false,
            &p,
        ))
        .child(
            div()
                .mb(px(space::ML))
                .text_size(px(TypeSize::Small.points()))
                .text_color(p.text_secondary)
                .child(PROFILES_NOTE),
        )
        .child(
            div()
                .rounded(px(ardia_theme::tokens::concentric(
                    ardia_theme::tokens::radius::card(),
                    ardia_theme::tokens::space::XXS,
                )))
                .bg(p.group_box)
                .border(px(0.5))
                .border_color(p.group_stroke)
                .overflow_hidden()
                .children(browser.profiles.iter().map(|profile| {
                    select_row(
                        view,
                        format!("import-profile:{}", profile.id),
                        view.source_profiles.contains(&profile.id),
                        monogram(&profile.name, &p),
                        profile.name.clone(),
                        profile
                            .email
                            .clone()
                            .or_else(|| profile.is_default.then(|| "Default profile".to_owned())),
                        command(format!("import:profile:{}", profile.id)),
                    )
                })),
        )
        .into_any_element()
}

fn target_picker(view: &ImportWindowView) -> gpui::AnyElement {
    let p = view.look.p;
    let profiles: Vec<(ProfileId, String)> = view
        .state
        .profile_order
        .iter()
        .filter_map(|id| Some((id.clone(), view.state.profile(id.as_str())?.name.clone())))
        .collect();
    if profiles.len() < 2 {
        return div().into_any_element();
    }
    let current = view
        .target
        .as_ref()
        .and_then(|target| profiles.iter().find(|(id, _)| id == target))
        .map(|(_, name)| name.clone())
        .unwrap_or_default();
    let choices: Vec<PopUpChoice> = profiles
        .iter()
        .map(|(id, name)| {
            PopUpChoice::raw(
                name.clone(),
                view.target.as_ref() == Some(id),
                vec![command(format!("import:target:{id}"))],
            )
            .value(id.to_string())
        })
        .collect();
    div()
        .relative()
        .flex()
        .items_center()
        .gap(px(space::M))
        .child(
            div()
                .text_size(px(TypeSize::Small.points()))
                .text_color(p.text_secondary)
                .child(crate::i18n::t("Import into")),
        )
        .child(
            div().debug_selector(|| "import-target".into()).child(
                PopUp::raw("import-target", SharedString::from(current), &p)
                    .min_width(130.)
                    .on_click(pop_up_menu::opener(
                        &view.host,
                        &view.emit,
                        choices,
                        command("import:targetMenu".into()),
                    )),
            ),
        )
        .when(view.target_menu, |this| {
            this.child(
                gpui::deferred(
                    popover("import-target-menu", p.glass, 180., &p)
                        .absolute()
                        .bottom(px(26.))
                        .right_0()
                        .children(profiles.iter().map(|(id, name)| {
                            MenuRow::raw(
                                SharedString::from(format!("import-target:{id}")),
                                name.clone(),
                                &p,
                            )
                            .checked(view.target.as_ref() == Some(id))
                            .on_click(view.emit.click(command(format!("import:target:{id}"))))
                        })),
                )
                .with_priority(2),
            )
        })
        .into_any_element()
}

pub const DONE_DELAY: Duration = Duration::from_millis(700);
pub const PAD_X: f32 = 32.0;
pub const PAD_TOP: f32 = 46.0;
pub const DRAG_REGION: f32 = 40.0;
pub const CATEGORY_ROW: f32 = 44.0;
pub const FOOTER_HEIGHT: f32 = 56.0;
pub const DISPLAY_TITLE: f32 = 22.0;
pub const DONE_TOP: f32 = 40.0;

pub fn kind_look(key: &str) -> (&'static str, Icon) {
    match key {
        "bookmarks" => ("Bookmarks", Icon::Bookmark),
        "history" => ("History", Icon::Clock),
        "passwords" => ("Passwords", Icon::Key),
        "cookies" => ("Cookies", Icon::Lock),
        "cards" => ("Payment Cards", Icon::CreditCard),
        "autofill" => ("Addresses and cards", Icon::CreditCard),
        "tabs" => ("Tabs", Icon::Tabs),
        "spaces" => ("Spaces", Icon::Tabs),
        "pinnedTabs" => ("Pinned tabs", Icon::Tabs),
        "favorites" => ("Favorites", Icon::Tabs),
        "linkRules" => ("Air Traffic Control", Icon::Globe),
        "archive" => ("Archived tabs", Icon::Clock),
        _ => ("Extensions", Icon::PuzzleExtension),
    }
}

pub fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

pub fn summary(progress: &ImportProgress) -> Vec<String> {
    let counted = |key: &str, word: &str| {
        progress
            .stage(key)
            .filter(|stage| stage.state != StageState::Waiting && stage.done > 0)
            .map(|stage| plural(stage.done, word))
    };
    let autofill = progress.stage("autofill").map_or(0, |stage| stage.done);
    let addresses = progress.addresses.min(autofill);
    let cards = autofill - addresses
        + progress
            .stage("cards")
            .filter(|stage| stage.state != StageState::Waiting)
            .map_or(0, |stage| stage.done);
    [
        counted("bookmarks", "bookmark"),
        counted("history", "history item"),
        counted("passwords", "password"),
        counted("cookies", "cookie"),
        (addresses > 0).then(|| {
            format!(
                "{addresses} {}",
                if addresses == 1 {
                    "address"
                } else {
                    "addresses"
                }
            )
        }),
        (cards > 0).then(|| plural(cards, "card")),
        counted("tabs", "tab"),
        counted("linkRules", "Air Traffic Control rule"),
        counted("archive", "archived tab"),
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub fn failures(progress: &ImportProgress) -> Vec<String> {
    progress
        .stages
        .iter()
        .filter(|stage| matches!(stage.state, StageState::Failed(_)))
        .map(|stage| format!("{} import failed", kind_look(&stage.key).0))
        .collect()
}

fn window_fill(dark: bool) -> gpui::Hsla {
    if dark {
        crate::primitives::theme_bridge::hsla(ardia_theme::tokens::system::WINDOW_GROUND_DARK)
    } else {
        crate::primitives::theme_bridge::hsla(ardia_theme::tokens::system::WINDOW_GROUND_LIGHT)
    }
}

pub(crate) fn title_block(
    title: String,
    subtitle: Option<&str>,
    spinning: bool,
    p: &crate::look::Palette,
) -> gpui::AnyElement {
    div()
        .mb(px(space::XXL))
        .child(
            div()
                .debug_selector(|| "import-title".into())
                .text_size(px(DISPLAY_TITLE))
                .font_weight(FontWeight::BOLD)
                .child(SharedString::from(title)),
        )
        .when_some(subtitle, |this, subtitle| {
            this.child(
                div()
                    .mt(px(space::S))
                    .flex()
                    .items_center()
                    .gap(px(space::M))
                    .when(spinning, |this| this.child(spinner(16., p.text_secondary)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(TypeSize::Body.points()))
                            .text_color(p.text_secondary)
                            .child(SharedString::from(subtitle.to_owned())),
                    ),
            )
        })
        .into_any_element()
}

fn category_row(stage: &ImportStage, p: &crate::look::Palette) -> gpui::AnyElement {
    let (title, glyph) = kind_look(&stage.key);
    let pending = stage.state == StageState::Waiting;
    let active = stage.state == StageState::Running;
    let key = stage.key.clone();
    let selected_fill = p.form_accent.opacity(0x26 as f32 / 255.0);
    div()
        .debug_selector(move || format!("import-stage:{key}"))
        .h(px(CATEGORY_ROW))
        .px(px(space::L))
        .flex()
        .items_center()
        .gap(px(space::L))
        .rounded(px(radius::card()))
        .border(px(if active { 2.0 } else { 1.0 }))
        .border_color(if active {
            p.form_accent
        } else {
            p.group_stroke
        })
        .bg(if active { selected_fill } else { p.group_box })
        .child(
            div()
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(
                    glyph,
                    13.,
                    if pending { p.text_tertiary } else { p.icon },
                )),
        )
        .child(
            div()
                .flex_1()
                .text_size(px(TypeSize::Body.points()))
                .text_color(if pending { p.text_secondary } else { p.text })
                .child(title),
        )
        .child(match &stage.state {
            StageState::Running => spinner(16., p.text_secondary).into_any_element(),
            StageState::Waiting => div().into_any_element(),
            StageState::Done => div()
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(Icon::CheckCircleFill, 15., p.success))
                .into_any_element(),
            StageState::Failed(_) => div()
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(Icon::WarningFill, 15., p.warning))
                .into_any_element(),
        })
        .into_any_element()
}

fn progress_body(
    view: &ImportWindowView,
    source: &str,
    p: &crate::look::Palette,
) -> gpui::AnyElement {
    let stages: Vec<ImportStage> = view
        .progress
        .as_ref()
        .map(|progress| progress.stages.clone())
        .unwrap_or_default();
    div()
        .child(title_block(
            format!("Importing from {source}"),
            Some(if view.progress.as_ref().is_some_and(|p| p.preparing > 1) {
                "Preparing several profiles"
            } else {
                "Preparing your profile"
            }),
            true,
            p,
        ))
        .child(
            div()
                .mb(px(space::L))
                .text_size(px(TypeSize::Small.points()))
                .text_color(p.text_secondary)
                .child(crate::i18n::t("Hold on while we fetch your data…")),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(space::S))
                .children(stages.iter().map(|stage| category_row(stage, p))),
        )
        .into_any_element()
}

pub fn engine_line(progress: &ImportProgress) -> Option<String> {
    let notice = progress.search_engine.as_ref()?;
    let from = if progress.source.is_empty() {
        "Your other browser"
    } else {
        progress.source.as_str()
    };
    Some(if let Some(reason) = &notice.failure {
        format!(
            "{} couldn't switch to {}. {reason} Check Settings › Profiles.",
            steps::APP,
            notice.name
        )
    } else if notice.offered {
        format!(
            "{from} searches with {}. {} kept the search engine you chose.",
            notice.name,
            steps::APP
        )
    } else {
        format!(
            "Search uses {} now, as in {from}. You can change it in Settings › Profiles.",
            notice.name
        )
    })
}

fn engine_block(
    view: &ImportWindowView,
    progress: &ImportProgress,
    failed: bool,
    p: &crate::look::Palette,
) -> Option<gpui::AnyElement> {
    let line = engine_line(progress)?;
    let offer = progress
        .search_engine
        .as_ref()
        .filter(|n| n.offered)
        .map(|n| format!("Use {} for Search", n.name));
    Some(
        div()
            .debug_selector(|| "import-engine".into())
            .flex()
            .flex_col()
            .gap(px(space::M))
            .when(failed, |this| this.mt(px(space::S)).items_start())
            .when(!failed, |this| this.items_center())
            .child(
                div()
                    .text_size(px(TypeSize::Small.points()))
                    .text_color(p.text_secondary)
                    .when(!failed, |this| this.text_center())
                    .child(line),
            )
            .when_some(offer, |this, title| {
                this.child(
                    div().debug_selector(|| "import-use-engine".into()).child(
                        PushButton::new("import-use-engine", SharedString::from(title), p)
                            .on_click(
                                view.emit.click(Msg::Command(SharedString::new_static(
                                    "import:useEngine",
                                ))),
                            ),
                    ),
                )
            })
            .into_any_element(),
    )
}

fn done_body(
    view: &ImportWindowView,
    progress: &ImportProgress,
    p: &crate::look::Palette,
) -> gpui::AnyElement {
    let summary = summary(progress);
    let failed = failures(progress);
    if !failed.is_empty() {
        return div()
            .child(title_block(
                if summary.is_empty() {
                    "Import failed".to_owned()
                } else {
                    "Partially imported".to_owned()
                },
                Some("Only some of your data imported. Please try again!"),
                false,
                p,
            ))
            .child(
                div()
                    .mb(px(space::S))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(TypeSize::Body.points()))
                    .child(crate::i18n::t("Some import steps failed:")),
            )
            .children(failed.into_iter().map(|line| {
                div()
                    .mb(px(space::XS))
                    .text_size(px(TypeSize::Body.points()))
                    .text_color(p.text_secondary)
                    .child(line)
            }))
            .when(!summary.is_empty(), |this| {
                this.child(
                    div()
                        .mt(px(space::L))
                        .text_size(px(TypeSize::Small.points()))
                        .text_color(p.text_secondary)
                        .child(format!("Imported {}.", summary.join(", "))),
                )
            })
            .children(engine_block(view, progress, true, p))
            .when(!progress.notes.is_empty(), |this| {
                this.child(
                    div()
                        .debug_selector(|| "import-notes".into())
                        .mt(px(space::ML))
                        .text_size(px(TypeSize::Caption.points()))
                        .text_color(p.text_secondary)
                        .child(progress.notes.join(" ")),
                )
            })
            .child(
                div()
                    .mt(px(space::L))
                    .text_size(px(TypeSize::Small.points()))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t(
                        "You can retry the import later from the app menu.",
                    )),
            )
            .into_any_element();
    }
    div()
        .debug_selector(|| "import-done".into())
        .mt(px(DONE_TOP))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(space::L))
        .child(
            div()
                .size(px(60.))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(Icon::CheckCircleFill, 46., p.success)),
        )
        .child(
            div()
                .text_size(px(DISPLAY_TITLE))
                .font_weight(FontWeight::SEMIBOLD)
                .child(crate::i18n::t("You're all set")),
        )
        .child(
            div()
                .text_size(px(TypeSize::Body.points()))
                .text_color(p.text_secondary)
                .text_center()
                .child(if summary.is_empty() {
                    "There was nothing new to import.".to_owned()
                } else {
                    format!("Imported {}.", summary.join(", "))
                }),
        )
        .children(engine_block(view, progress, false, p))
        .when(!progress.notes.is_empty(), |this| {
            this.child(
                div()
                    .debug_selector(|| "import-notes".into())
                    .mt(px(space::ML))
                    .text_size(px(TypeSize::Caption.points()))
                    .text_color(p.text_secondary)
                    .text_center()
                    .child(progress.notes.join(" ")),
            )
        })
        .when_some(progress.extensions.as_ref(), |this, listing| {
            this.child(steps::listing_body(view, listing))
        })
        .into_any_element()
}

fn footer_button(
    id: &'static str,
    title: &'static str,
    primary: bool,
    disabled: bool,
    command: &'static str,
    view: &ImportWindowView,
) -> gpui::AnyElement {
    let p = view.look.p;
    div()
        .debug_selector(move || id.into())
        .child(
            PushButton::new(id, title, &p)
                .kind(if primary {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Plain
                })
                .disabled(disabled)
                .on_click(
                    view.emit
                        .click(Msg::Command(SharedString::new_static(command))),
                ),
        )
        .into_any_element()
}

impl Render for ImportWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.backdrop
            .place_lights(traffic_light_origin(lights::SETTINGS_CENTER), window);
        self.backdrop.apply(window, motion_clock::now());
        let p = self.look.p;
        let done = self
            .progress
            .clone()
            .filter(|progress| progress.finished && self.showing_done());
        let failed = done
            .as_ref()
            .is_some_and(|progress| !failures(progress).is_empty());
        let footer: Vec<gpui::AnyElement> = match (&self.stage, &done) {
            (Stage::Choosing, _) => {
                let ready = self
                    .chosen()
                    .is_some_and(|b| b.needs_full_disk_access || !self.kinds.is_empty());
                vec![
                    footer_button(
                        "import-file",
                        "Bookmarks HTML File…",
                        false,
                        false,
                        "import:file",
                        self,
                    ),
                    div().flex_1().into_any_element(),
                    target_picker(self),
                    footer_button("import-cancel", "Cancel", false, false, "import:done", self),
                    footer_button(
                        "import-start",
                        "Continue",
                        true,
                        !ready,
                        "import:start",
                        self,
                    ),
                ]
            }
            (Stage::Profiles, _) => vec![
                footer_button("import-back", "Back", false, false, "import:back", self),
                div().flex_1().into_any_element(),
                target_picker(self),
                footer_button(
                    "import-start",
                    "Continue",
                    true,
                    !self.profiles_ready(),
                    "import:start",
                    self,
                ),
            ],
            (Stage::Access, _) => vec![
                footer_button("import-back", "Back", false, false, "import:back", self),
                div().flex_1().into_any_element(),
                footer_button("import-cancel", "Cancel", false, false, "import:done", self),
            ],
            (Stage::Safari { .. }, _) => vec![
                footer_button("import-back", "Back", false, false, "import:back", self),
                div().flex_1().into_any_element(),
                target_picker(self),
                footer_button("import-cancel", "Cancel", false, false, "import:done", self),
            ],
            (Stage::Unlock { .. }, _) => vec![
                footer_button("import-back", "Back", false, false, "import:back", self),
                div().flex_1().into_any_element(),
                footer_button(
                    "import-skip-encrypted",
                    "Skip Encrypted Data",
                    false,
                    false,
                    "import:skipEncrypted",
                    self,
                ),
                footer_button(
                    "import-unlock",
                    if self.unlocking {
                        "Waiting for password…"
                    } else {
                        "Continue"
                    },
                    true,
                    self.unlocking,
                    "import:start",
                    self,
                ),
            ],
            (Stage::Started { .. }, None) => vec![
                div().flex_1().into_any_element(),
                footer_button(
                    "import-cancel",
                    "Cancel",
                    false,
                    false,
                    "import:cancel",
                    self,
                ),
            ],
            (Stage::Started { .. }, Some(_)) => {
                let mut buttons = vec![div().flex_1().into_any_element()];
                if failed {
                    buttons.push(footer_button(
                        "import-again",
                        "Try Again",
                        false,
                        false,
                        "import:again",
                        self,
                    ));
                }
                buttons.push(footer_button(
                    "import-done",
                    if failed {
                        "Continue"
                    } else {
                        "Finish importing"
                    },
                    true,
                    false,
                    "import:done",
                    self,
                ));
                buttons
            }
        };
        let body = match &self.stage {
            Stage::Started { source, .. } => match &done {
                Some(progress) => done_body(self, progress, &p),
                None => progress_body(self, source, &p),
            },
            Stage::Profiles => profiles_body(self),
            Stage::Access => steps::access_body(
                self,
                &self.chosen().map(|b| b.name.clone()).unwrap_or_default(),
            ),
            Stage::Choosing => choose_body(self),
            Stage::Safari { error } => steps::safari_body(
                self,
                self.chosen().is_some_and(|b| b.safari_access),
                error.as_deref(),
            ),
            Stage::Unlock { error } => {
                let (id, service, name, many) = self
                    .chosen()
                    .map(|b| {
                        (
                            b.id.clone(),
                            b.keychain_service
                                .clone()
                                .unwrap_or_else(|| steps::keychain_service(&b.id, &b.name)),
                            b.name.clone(),
                            self.source_profiles.len() > 1,
                        )
                    })
                    .unwrap_or_default();
                steps::unlock_body(self, &id, &service, &name, many, error.as_deref())
            }
        };
        div()
            .id("import-window")
            .children(self.backdrop.fallback(window))
            .key_context("ArdiaWindow ImportWindow")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .relative()
            .font_family(ui_font())
            .text_color(p.text)
            .on_action(cx.listener(Self::on_run_command))
            .on_action(cx.listener(Self::on_reserved))
            .on_action(cx.listener(Self::on_dismiss))
            .bg(window_fill(self.look.dark))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(DRAG_REGION))
                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                        crate::sidebar::header::move_window_natively(window)
                    }),
            )
            .child(
                div()
                    .id("import-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(PAD_X))
                    .pt(px(PAD_TOP))
                    .pb(px(space::XXL))
                    .child(body),
            )
            .child(
                div()
                    .h(px(FOOTER_HEIGHT))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(space::XXL))
                    .gap(px(space::M))
                    .border_t(px(1.))
                    .border_color(p.divider)
                    .children(footer),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_done_step_reads_like_the_old_one() {
        let mut progress = ImportProgress::new(
            1,
            "Chrome",
            vec![
                ImportStage::new("bookmarks", "Bookmarks"),
                ImportStage::new("history", "History"),
            ],
        );
        progress.stages[0].state = StageState::Done;
        progress.stages[0].done = 1;
        progress.stages[1].state = StageState::Failed("Not available yet".into());
        assert_eq!(summary(&progress), vec!["1 bookmark".to_owned()]);
        assert_eq!(
            failures(&progress),
            vec!["History import failed".to_owned()]
        );
        progress.stages[0].done = 12;
        assert_eq!(summary(&progress), vec!["12 bookmarks".to_owned()]);
        assert_eq!(kind_look("tabs").0, "Tabs");
    }

    #[test]
    fn addresses_cards_and_the_search_engine_read_like_the_old_done_step() {
        let mut progress = ImportProgress::new(
            1,
            "Arc",
            vec![
                ImportStage::new("autofill", "Addresses and cards"),
                ImportStage::new("history", "History"),
            ],
        );
        progress.stages[0].state = StageState::Done;
        progress.stages[0].done = 3;
        progress.addresses = 2;
        progress.stages[1].state = StageState::Failed("disk full".into());
        progress.stages[1].done = 5;
        assert_eq!(
            summary(&progress),
            vec![
                "5 history items".to_owned(),
                "2 addresses".to_owned(),
                "1 card".to_owned()
            ]
        );
        progress.search_engine = Some(crate::host_data::EngineNotice {
            name: "DuckDuckGo".into(),
            offered: false,
            failure: None,
            choice: crate::host_data::EngineChoice::Known("duckduckgo".into()),
        });
        assert_eq!(
            engine_line(&progress).as_deref(),
            Some(
                "Search uses DuckDuckGo now, as in Arc. You can change it in Settings › Profiles."
            )
        );
        if let Some(notice) = progress.search_engine.as_mut() {
            notice.offered = true;
        }
        assert_eq!(
            engine_line(&progress).as_deref(),
            Some("Arc searches with DuckDuckGo. Ardia kept the search engine you chose.")
        );
        assert_eq!(kind_look("autofill").0, "Addresses and cards");
    }

    fn settings_with_taken_shortcuts() -> ardia_state::settings::Settings {
        use ardia_state::omnibox::engines::CustomSearchEngine;
        use ardia_state::omnibox::site_search::CustomSiteSearch;
        let mut settings = ardia_state::settings::Settings::default();
        settings.custom_site_searches.push(CustomSiteSearch {
            id: "site-1".into(),
            name: "Foo".into(),
            keyword: "www.foo.example".into(),
            url: "https://www.foo.example/search?q=%s".into(),
            brand_color: None,
        });
        for (id, keyword) in [("engine-1", "bar.example"), ("engine-2", "bar.example-2")] {
            settings.custom_search_engines.push(CustomSearchEngine {
                id: id.into(),
                name: "Bar".into(),
                keyword: keyword.into(),
                url: format!("https://{keyword}/?q=%s"),
                brand_color: None,
            });
        }
        settings
    }

    fn take_offer(name: &str, keyword: &str, url: &str) -> Option<(OfferedEngine, String)> {
        let mut settings = settings_with_taken_shortcuts();
        let offered = offered_engine(
            &settings,
            &crate::host_data::EngineChoice::Custom {
                name: name.into(),
                keyword: keyword.into(),
                url: url.into(),
            },
        )
        .ok()?;
        let mut meta = ardia_state::settings::SettingsMeta::default();
        if let Some(patch) = offered.added.as_ref() {
            settings.apply(&mut meta, patch, false, false);
        }
        let added = settings
            .custom_search_engines
            .iter()
            .find(|e| e.id == offered.id)?
            .keyword
            .clone();
        Some((offered, added))
    }

    #[test]
    fn an_offer_whose_shortcut_matches_a_site_search_after_www_takes_a_free_shortcut() {
        let (offered, keyword) =
            take_offer("Foo", "foo.example", "https://foo.example/?q=%s").unwrap();
        assert_eq!(keyword, "foo.example-2");
        assert!(offered.renamed);
    }

    #[test]
    fn an_offer_whose_shortcut_another_engine_took_takes_a_free_shortcut() {
        let (offered, keyword) =
            take_offer("Bar", "bar.example", "https://search.bar.example/?q=%s").unwrap();
        assert_eq!(keyword, "bar.example-3");
        assert!(offered.renamed);
        let (offered, keyword) = take_offer("Baz", "baz", "https://baz.example/?q=%s").unwrap();
        assert_eq!(keyword, "baz");
        assert!(!offered.renamed);
    }

    #[test]
    fn an_extension_taking_over_search_blocks_an_existing_offer() {
        let settings = ardia_state::settings::Settings::from_value(Some(&serde_json::json!({
            "extensionSearchEngines": [{
                "profile": "p", "extensionId": "ext", "extensionName": "Search",
                "name": "Search", "keyword": "s", "url": "https://search.example/?q=%s",
                "isDefault": true
            }]
        })));
        let choice = crate::host_data::EngineChoice::Known("duckduckgo".into());
        assert_eq!(
            offered_engine(&settings, &choice).unwrap_err(),
            "An extension controls search."
        );
    }

    #[test]
    fn browsers_preselect_their_default_profiles() {
        let browser = ImportBrowser {
            id: "chrome".into(),
            name: "Chrome".into(),
            profiles: vec![
                crate::host_data::ImportBrowserProfile {
                    id: "Profile 1".into(),
                    ..Default::default()
                },
                crate::host_data::ImportBrowserProfile {
                    id: "Default".into(),
                    is_default: true,
                    ..Default::default()
                },
            ],
            kinds: vec!["bookmarks".into()],
            ..Default::default()
        };
        assert_eq!(browser.default_profiles(), vec!["Default".to_owned()]);
        assert_eq!(browser.detail(), "2 profiles");
    }

    #[test]
    fn browser_rows_and_dia_notes_read_like_the_old_ones() {
        let blocked = ImportBrowser {
            id: "chrome".into(),
            needs_full_disk_access: true,
            ..Default::default()
        };
        assert_eq!(blocked.detail(), "Needs Full Disk Access");
        let safari = ImportBrowser {
            id: "safari".into(),
            ..Default::default()
        };
        assert_eq!(safari.detail(), "Direct or from an exported .zip");
        let profile = |sidebar: bool| crate::host_data::ImportBrowserProfile {
            dia_sidebar: sidebar,
            ..Default::default()
        };
        let mut dia = ImportBrowser {
            id: "dia".into(),
            asks_app_for_tabs: true,
            profiles: vec![profile(false)],
            ..Default::default()
        };
        assert!(dia_tabs_note(&dia).unwrap().starts_with("Ardia asks Dia"));
        dia.profiles = vec![profile(true)];
        assert!(
            dia_tabs_note(&dia)
                .unwrap()
                .starts_with("Ardia reads Dia's sidebar")
        );
        dia.profiles.push(profile(false));
        assert!(dia_tabs_note(&dia).unwrap().ends_with("instead."));
        assert!(dia_tabs_note(&ImportBrowser::default()).is_none());
    }
}

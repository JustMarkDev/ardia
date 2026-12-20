use crate::primitives::tokens::typography::TextRole;
mod programs;

use std::collections::HashMap;
use std::time::Instant;

use ardia_state::model::TabPin;
use ardia_state::omnibox::url::host_of;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, BrowserState, NewTab, ProfileId, WindowId};
use gpui::{
    AnyElement, ClipboardItem, Context, Entity, IntoElement, ParentElement, SharedString, Styled,
    Subscription, Window, div, prelude::*,
};

use crate::host::{OfficialPlugin, OfficialPluginState, PluginCommand, PluginDetail, UiHost};
use crate::msg::Msg;
use crate::onboarding::setup_code::{self, SetupChoices};
use crate::plugins::model::{PluginPrograms, ProgramsStatus};
use crate::primitives::controls::{ButtonKind, PopUp, PushButton, Toggle, spinner, text_field};
use crate::primitives::icons::{Icon, symbol_icon};
use crate::primitives::list::{Row, group};
use crate::primitives::shapes::{IconTile, IconTileSize};
use crate::primitives::text_input::{InputEvent, InputStyle, TextInput};
use crate::primitives::tokens::space;
use crate::scale::px;
use crate::settings::SettingsWindowView;
use crate::settings::data::{InstalledExtension, SettingsQuery};
use crate::settings::panes;
use crate::settings::rows::Pane;
use crate::settings::subpages::{self, Detail};
use crate::sidebar::motion_clock;

pub const COMMAND: &str = "settings:extras:";
pub const SETUP_CODE_HINT: &str = "Paste the code from the demo on ardia.dev to bring over the layout, look and pinned apps you picked there.";
pub const FULL_CONTROL_SUMMARY: &str = "Can fully control Ardia";
pub const CONTROL_PLUGIN: &str = "cli";
pub const NO_ACCESS_SYMBOL: &str = "checkmark.shield";
pub const NO_ACCESS_LINE: &str = "No special access: it only keeps its own data";
pub const UNSAVED: &str = "plugins.json couldn't be saved. Try again.";
pub use ardia_theme::motion::COPY_FEEDBACK as COPIED_FOR;
pub const SETUP_FIELD_WIDTH: f32 = 170.0;
pub const MANAGER_POPUP_WIDTH: f32 = 210.0;
pub const PLUGIN_ICON: f32 = 14.0;
pub const PLUGIN_ICON_BOX: f32 = 18.0;
const PASSWORD_MANAGER_MENU: &str = "passwordManager";
const PASSWORD_MANAGER_MENU_ID: &str = "popup-menu:passwordManager";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovalNote {
    pub removed: bool,
    pub title: String,
    pub reason: String,
}

pub struct Extras {
    pub setup_input: Entity<TextInput>,
    pub setup_typed: String,
    pub setup_result: Option<Result<Vec<String>, &'static str>>,
    pub how_to_add: bool,
    pub official_failures: HashMap<String, String>,
    pub removal_notes: HashMap<String, RemovalNote>,
    pub official_busy: Vec<String>,
    pub copied: Option<(String, Instant)>,
    _subscriptions: Vec<Subscription>,
}

impl Extras {
    pub fn new(
        style: InputStyle,
        window: &mut Window,
        cx: &mut Context<SettingsWindowView>,
    ) -> Extras {
        let placeholder = format!("{}…", setup_code::SETUP_CODE_PREFIX);
        let setup_input = cx.new(|cx| TextInput::new(placeholder, cx).tab_to_next());
        setup_input.update(cx, |input, cx| input.set_style(style, cx));
        let subscription = cx.subscribe_in(
            &setup_input,
            window,
            |view: &mut SettingsWindowView, input, event: &InputEvent, window, cx| match event {
                InputEvent::Changed { .. } => {
                    view.extras.setup_typed = input.read(cx).text().to_owned();
                    view.extras.setup_result = None;
                    cx.notify();
                }
                InputEvent::Submit(_) => {
                    apply_setup_code(view, cx);
                    window.focus(&view.focus, cx);
                }
                _ => {}
            },
        );
        Extras {
            setup_input,
            setup_typed: String::new(),
            setup_result: None,
            how_to_add: false,
            official_failures: HashMap::new(),
            removal_notes: HashMap::new(),
            official_busy: Vec::new(),
            copied: None,
            _subscriptions: vec![subscription],
        }
    }

    pub fn set_style(&self, style: InputStyle, cx: &mut Context<SettingsWindowView>) {
        self.setup_input
            .update(cx, |input, cx| input.set_style(style, cx));
    }
}

fn cmd(text: impl Into<String>) -> Msg {
    Msg::Command(SharedString::from(format!("{COMMAND}{}", text.into())))
}

fn row(id: impl Into<SharedString>, p: &crate::look::Palette) -> Row {
    let id: SharedString = id.into();
    Row::new(gpui::ElementId::Name(id), p)
}

fn tagged(selector: String, element: impl IntoElement) -> AnyElement {
    div()
        .debug_selector(move || selector)
        .child(element)
        .into_any_element()
}

pub fn setup_code_description(result: Option<&Result<Vec<String>, &'static str>>) -> String {
    match result {
        Some(Ok(lines)) => format!("Applied: {}.", lines.join(", ")),
        Some(Err(problem)) => (*problem).to_owned(),
        None => SETUP_CODE_HINT.to_owned(),
    }
}

pub fn setup_code_row(view: &SettingsWindowView) -> AnyElement {
    let p = view.look.p;
    let empty = view.extras.setup_typed.trim().is_empty();
    let failed = matches!(view.extras.setup_result, Some(Err(_)));
    tagged(
        "setup-code".into(),
        row("setup-code", &p)
            .title("Apply a setup code")
            .description_element(
                crate::primitives::list::row_description(
                    setup_code_description(view.extras.setup_result.as_ref()),
                    &p,
                )
                .when(failed, |this| this.text_color(p.text_secondary)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::M))
                    .child(
                        text_field(&view.extras.setup_input, &p, false)
                            .debug_selector(|| "setup-code-field".into())
                            .w(px(SETUP_FIELD_WIDTH)),
                    )
                    .child(
                        PushButton::new("setup-code-apply", "Apply", &p)
                            .disabled(empty)
                            .on_click(view.emit.click(cmd("setupCode:apply"))),
                    ),
            ),
    )
}

pub fn apply_choices(host: &dyn UiHost, state: &BrowserState, choices: &SetupChoices) {
    if !choices.settings.is_empty() {
        host.dispatch(crate::settings::panes::update_settings(SettingsPatch(
            choices.settings.clone().into_iter().collect(),
        )));
    }
    let window = state.main_window_for(None).cloned();
    let profile = window
        .as_ref()
        .and_then(|id| state.window(id.as_str()))
        .map(|w| w.profile_id.clone());
    if let (Some(profile), Some(color)) = (
        profile,
        choices.color.as_deref().and_then(|key| {
            ardia_theme::ProfileColor::ALL
                .into_iter()
                .find(|c| c.key() == key)
        }),
    ) && state.profiles.contains_key(&profile)
    {
        host.dispatch(Action::UpdateProfile {
            profile,
            patch: ardia_state::ProfilePatch {
                color: Some(color),
                theme: Some(None),
                ..ardia_state::ProfilePatch::default()
            },
        });
    }
    let Some(window) = window else {
        return;
    };
    let pins = choices.pins.clone().unwrap_or_default();
    pin_sites(host, state, &window, &pins);
}

pub fn pinned_hosts(state: &BrowserState, window: &WindowId) -> Vec<String> {
    let Some(w) = state.window(window.as_str()) else {
        return Vec::new();
    };
    let grouped: Vec<&str> = state
        .groups
        .values()
        .filter(|g| g.pinned && g.profile_id == w.profile_id)
        .flat_map(|g| g.tab_ids.iter().map(|id| id.as_str()))
        .collect();
    state
        .tabs
        .values()
        .filter(|t| {
            t.profile_id == w.profile_id && (t.pin.is_some() || grouped.contains(&t.id.as_str()))
        })
        .map(|t| host_of(t.pinned_url.as_deref().unwrap_or(&t.url)))
        .filter(|h| !h.is_empty())
        .collect()
}

pub fn pin_sites(host: &dyn UiHost, state: &BrowserState, window: &WindowId, ids: &[String]) {
    let pinned = pinned_hosts(state, window);
    let profile = state.window(window.as_str()).map(|w| w.profile_id.clone());
    for site in crate::onboarding::copy::PINNABLE_SITES {
        if ids.iter().any(|id| id == site.id) && !pinned.contains(&host_of(site.url)) {
            host.dispatch(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some(site.url.to_owned()),
                    profile: profile.clone(),
                    background: true,
                    pin: Some(TabPin::TILE),
                    ..NewTab::default()
                },
            });
        }
    }
}

fn apply_setup_code(view: &mut SettingsWindowView, cx: &mut Context<SettingsWindowView>) {
    let code = view.extras.setup_typed.clone();
    if code.trim().is_empty() {
        return;
    }
    let result = match setup_code::decode(&code) {
        Ok(choices) => {
            apply_choices(view.host.as_ref(), &view.state, &choices);
            Ok(setup_code::describe(&choices))
        }
        Err(problem) => Err(problem),
    };
    if result.is_ok() {
        view.extras.setup_typed.clear();
        view.extras
            .setup_input
            .update(cx, |input, cx| input.set_text("", false, cx));
    }
    view.extras.setup_result = Some(result);
    cx.notify();
}

pub fn official_in_settings(plugins: &[OfficialPlugin]) -> bool {
    plugins
        .iter()
        .any(|p| p.state != OfficialPluginState::Unsupported)
}

pub fn official_offered(plugins: &[OfficialPlugin], name: &str) -> bool {
    plugins
        .iter()
        .any(|p| p.name == name && p.state != OfficialPluginState::Unsupported)
}

pub fn official_plugins(view: &SettingsWindowView) -> Vec<OfficialPlugin> {
    view.host
        .official_plugins()
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.state != OfficialPluginState::Unsupported)
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OfficialView {
    pub installed: bool,
    pub coming_soon: bool,
    pub status: Option<String>,
    pub failed: bool,
    pub busy: bool,
    pub action: Option<&'static str>,
    pub opens: bool,
}

pub fn installed_label(plugin: &OfficialPlugin) -> String {
    match &plugin.version {
        Some(version) => format!("Installed · {version}"),
        None => "Installed".to_owned(),
    }
}

pub fn official_view(
    plugin: &OfficialPlugin,
    programs: Option<&ProgramsStatus>,
    busy: bool,
    failure: Option<&str>,
    progress: Option<crate::host::OfficialInstallPhase>,
) -> OfficialView {
    let download = progress.and_then(|phase| match phase {
        crate::host::OfficialInstallPhase::Downloading { received, total } => {
            Some(match received.saturating_mul(100).checked_div(total) {
                Some(percent) => format!("Downloading… {}%", percent.min(100)),
                None => "Downloading…".to_owned(),
            })
        }
        crate::host::OfficialInstallPhase::Installing => Some("Installing…".to_owned()),
        crate::host::OfficialInstallPhase::Asking => None,
    });
    let asking = matches!(progress, Some(crate::host::OfficialInstallPhase::Asking));
    match plugin.state {
        OfficialPluginState::Unsupported => OfficialView::default(),
        OfficialPluginState::ComingSoon => OfficialView {
            coming_soon: true,
            ..OfficialView::default()
        },
        OfficialPluginState::Installed => {
            let base = OfficialView {
                installed: true,
                opens: true,
                ..OfficialView::default()
            };
            let working = if plugin.update.is_some() {
                "Updating…"
            } else {
                "Installing…"
            };
            if let Some(status) = download {
                let status = match progress {
                    Some(crate::host::OfficialInstallPhase::Installing) => working.to_owned(),
                    _ => status,
                };
                return OfficialView {
                    status: Some(status),
                    busy: true,
                    ..base
                };
            }
            if busy || matches!(programs, Some(ProgramsStatus::Linking)) {
                return OfficialView {
                    status: Some(working.to_owned()),
                    busy: true,
                    ..base
                };
            }
            match programs {
                Some(status @ ProgramsStatus::Failed { .. }) => {
                    return OfficialView {
                        status: link_problem(status),
                        failed: true,
                        action: Some("again"),
                        ..base
                    };
                }
                _ if plugin.update.is_some() => {
                    return match failure {
                        Some(reason) => OfficialView {
                            status: Some(reason.to_owned()),
                            failed: true,
                            action: Some("update"),
                            ..base
                        },
                        None => OfficialView {
                            status: Some(format!(
                                "Version {} is ready. Review what it gets to update.",
                                plugin.update.as_deref().unwrap_or_default()
                            )),
                            action: Some("update"),
                            ..base
                        },
                    };
                }
                Some(
                    status @ ProgramsStatus::Linked {
                        linked, refused, ..
                    },
                ) => {
                    if !refused.is_empty() {
                        return OfficialView {
                            status: link_problem(status),
                            failed: true,
                            action: Some("again"),
                            ..base
                        };
                    }
                    if !linked.is_empty() {
                        return base;
                    }
                }
                _ => {}
            }
            if let Some(reason) = failure {
                return OfficialView {
                    status: Some(reason.to_owned()),
                    failed: true,
                    action: Some("again"),
                    ..base
                };
            }
            base
        }
        OfficialPluginState::Available => {
            let base = OfficialView {
                opens: true,
                ..OfficialView::default()
            };
            if let Some(status) = download {
                return OfficialView {
                    status: Some(status),
                    busy: true,
                    ..base
                };
            }
            if asking {
                return OfficialView { busy: true, ..base };
            }
            if busy {
                return OfficialView {
                    status: Some("Installing…".to_owned()),
                    busy: true,
                    ..base
                };
            }
            if let Some(reason) = failure {
                return OfficialView {
                    status: Some(reason.to_owned()),
                    failed: true,
                    action: Some("again"),
                    ..base
                };
            }
            OfficialView {
                action: Some("install"),
                ..base
            }
        }
    }
}

fn programs_of(view: &SettingsWindowView, name: &str) -> Option<ProgramsStatus> {
    view.host
        .plugin_programs()
        .into_iter()
        .find(|entry| entry.plugin == name)
        .map(|entry: PluginPrograms| entry.status)
}

pub fn link_problem(status: &ProgramsStatus) -> Option<String> {
    let reasons = match status {
        ProgramsStatus::Failed { reason } => reason.clone(),
        ProgramsStatus::Linked { refused, .. } if !refused.is_empty() => refused
            .iter()
            .map(|(_, reason)| reason.as_str())
            .collect::<Vec<_>>()
            .join("; "),
        ProgramsStatus::Linked { .. } | ProgramsStatus::Linking => return None,
    };
    Some(format!("Not on your PATH: {reasons}"))
}

fn lists_commands(detail: &PluginDetail) -> bool {
    detail.active && !detail.programs.is_empty()
}

fn joined(parts: impl IntoIterator<Item = String>) -> String {
    let mut shown: Vec<String> = Vec::new();
    for part in parts {
        if !part.is_empty() && !shown.contains(&part) {
            shown.push(part);
        }
    }
    shown.join(" · ")
}

pub fn official_rows(view: &SettingsWindowView) -> Vec<AnyElement> {
    official_plugins(view)
        .into_iter()
        .map(|plugin| official_row(view, &plugin))
        .collect()
}

fn official_row(view: &SettingsWindowView, plugin: &OfficialPlugin) -> AnyElement {
    let p = view.look.p;
    let name = plugin.name.clone();
    let detail = view.host.plugin_detail(&name);
    let shown = official_shown(
        view,
        plugin,
        detail.as_ref(),
        programs_of(view, &name).as_ref(),
    );
    let full_control = detail.as_ref().is_some_and(|d| d.full_control);
    let problem = detail
        .as_ref()
        .filter(|detail| !detail.active && !detail.problems.is_empty())
        .map(|detail| status_of(detail, false));
    let failed = shown.failed || problem.is_some();
    let control_note = control_note(view, &name, shown.installed);
    let line = joined(
        full_control
            .then(|| FULL_CONTROL_SUMMARY.to_owned())
            .into_iter()
            .chain(problem)
            .chain(
                shown
                    .status
                    .clone()
                    .or_else(|| (!shown.installed).then(|| plugin.blurb.clone())),
            )
            .chain(control_note),
    );
    let label = if plugin.title.is_empty() {
        plugin.name.clone()
    } else {
        plugin.title.clone()
    };
    let title = div()
        .flex()
        .items_baseline()
        .gap(px(space::S))
        .child(
            crate::settings::panes::body_text()
                .text_color(p.text)
                .child(label.clone()),
        )
        .when(shown.installed, |this| {
            this.child(
                div()
                    .text_size(px(crate::primitives::tokens::type_size::caption()))
                    .text_color(p.text_secondary)
                    .child(installed_label(plugin)),
            )
        });
    let description = (!shown.coming_soon && !line.is_empty()).then(|| {
        TextRole::Caption
            .apply(div())
            .mt(px(space::XXS))
            .text_color(if failed {
                p.destructive
            } else {
                p.text_secondary
            })
            .when(!failed, |this| this.line_clamp(2))
            .child(line)
    });
    let searched = match name.as_str() {
        CONTROL_PLUGIN => "plugins.cli",
        "ai" => "plugins.ai",
        _ => "plugins.official",
    };
    let mut built = row(format!("official:{name}"), &p)
        .reveal(
            view.flash_glow(searched)
                .max(view.flash_glow("plugins.official")),
        )
        .title_element(title)
        .label(label)
        .icon(
            IconTile::holding(
                symbol_icon(plugin.icon.clone(), Icon::Puzzle, 18., p.icon),
                &p,
            )
            .size(IconTileSize::L),
        );
    if let Some(description) = description {
        built = built.description_element(description);
    }
    if shown.opens && detail.is_some() {
        let emit = view.emit.clone();
        let open = name.clone();
        built =
            built.on_click(move |_, window, cx| emit.send(cmd(format!("open:{open}")), window, cx));
    }
    let controls = div()
        .flex()
        .items_center()
        .gap(px(space::L))
        .when(
            !shown.installed && shown.busy && shown.status.is_some(),
            |this| this.child(spinner(14., p.text_secondary)),
        )
        .when(shown.coming_soon, |this| {
            this.child(
                div()
                    .text_size(px(crate::primitives::tokens::type_size::small()))
                    .text_color(p.text_tertiary)
                    .child(crate::i18n::t("Coming soon")),
            )
        })
        .when(
            !shown.installed
                && (shown.action == Some("install") || (shown.busy && shown.status.is_none())),
            |this| {
                this.child(
                    PushButton::new(
                        SharedString::from(format!("official-install:{name}")),
                        "Install…",
                        &p,
                    )
                    .disabled(shown.busy)
                    .on_click(view.emit.click(cmd(format!("install:{name}")))),
                )
            },
        )
        .when(!shown.installed && shown.action == Some("again"), |this| {
            this.child(official_action(view, &name, "again"))
        })
        .when_some(
            detail.as_ref().filter(|_| shown.installed),
            |this, detail| this.child(plugin_toggle(view, detail)),
        );
    tagged(format!("official:{name}"), built.child(controls))
}

pub fn control_note(view: &SettingsWindowView, name: &str, installed: bool) -> Option<String> {
    (installed && name == CONTROL_PLUGIN)
        .then(|| view.host.program_control_note())
        .flatten()
}

fn official_action(view: &SettingsWindowView, name: &str, action: &'static str) -> AnyElement {
    let p = view.look.p;
    let (label, verb) = match action {
        "update" => ("Update…", "install"),
        _ => ("Try Again", "again"),
    };
    PushButton::new(
        SharedString::from(format!("official-{action}:{name}")),
        label,
        &p,
    )
    .on_click(view.emit.click(cmd(format!("{verb}:{name}"))))
    .into_any_element()
}

pub(crate) fn official_shown(
    view: &SettingsWindowView,
    plugin: &OfficialPlugin,
    detail: Option<&PluginDetail>,
    programs: Option<&ProgramsStatus>,
) -> OfficialView {
    let name = &plugin.name;
    let failure = view
        .extras
        .official_failures
        .get(name)
        .map(String::as_str)
        .or(detail.is_some_and(|d| d.unsaved).then_some(UNSAVED));
    official_view(
        plugin,
        programs,
        view.extras.official_busy.contains(name),
        failure,
        view.host.official_install_progress(name.clone()),
    )
}

fn official_status_row(view: &SettingsWindowView, detail: &PluginDetail) -> Option<AnyElement> {
    let p = view.look.p;
    let name = detail.name.as_str();
    let plugin = official_plugins(view)
        .into_iter()
        .find(|plugin| plugin.name == name)?;
    let programs = programs_of(view, name);
    let on_commands_row = lists_commands(detail)
        && programs.as_ref().is_some_and(|status| {
            matches!(status, ProgramsStatus::Linking) || link_problem(status).is_some()
        });
    let shown = official_shown(
        view,
        &plugin,
        Some(detail),
        programs.as_ref().filter(|_| !on_commands_row),
    );
    if !shown.installed {
        return None;
    }
    let (title, line, control) = match shown.action {
        Some("again") if on_commands_row => return None,
        Some("again") => (
            "Needs attention".to_owned(),
            shown.status,
            official_action(view, name, "again"),
        ),
        Some(action) => (
            "Update".to_owned(),
            shown.status,
            official_action(view, name, action),
        ),
        None if shown.busy => (
            shown.status?,
            None,
            spinner(14., p.text_secondary).into_any_element(),
        ),
        None => return None,
    };
    let mut status = row("plugin-official-status", &p)
        .title(title)
        .child(control);
    if let Some(line) = line {
        status = status.description(line);
    }
    Some(tagged("plugin-official-status".into(), status))
}

pub fn user_plugin_names(view: &SettingsWindowView) -> Vec<String> {
    let installed_official: Vec<String> = official_plugins(view)
        .into_iter()
        .filter(|plugin| plugin.state == OfficialPluginState::Installed)
        .map(|plugin| plugin.name)
        .collect();
    view.host
        .plugin_rows()
        .into_iter()
        .map(|row| row.name)
        .filter(|name| !installed_official.contains(name))
        .collect()
}

mod status;
pub use status::*;

fn plugin_toggle(view: &SettingsWindowView, detail: &PluginDetail) -> AnyElement {
    let emit = view.emit.clone();
    let name = detail.name.clone();
    let reviewed = detail.access_hash.clone();
    let selector = format!("toggle:plugin:{name}");
    div()
        .debug_selector(move || selector)
        .child(
            Toggle::new(
                SharedString::from(format!("toggle:plugin:{name}")),
                detail.enabled,
                &view.look.p,
            )
            .label(if detail.title.is_empty() {
                detail.name.clone()
            } else {
                detail.title.clone()
            })
            .disabled(!detail.loads && !detail.enabled)
            .asks_first(!detail.enabled)
            .on_toggle(move |on, window, cx| {
                let command = if on {
                    format!("on:{reviewed}:{name}")
                } else {
                    format!("off:{name}")
                };
                emit.send(cmd(command), window, cx)
            }),
        )
        .into_any_element()
}

fn plugin_row(view: &SettingsWindowView, name: &str) -> AnyElement {
    let p = view.look.p;
    let detail = view
        .host
        .plugin_detail(name)
        .unwrap_or_else(|| PluginDetail {
            name: name.to_owned(),
            title: name.to_owned(),
            ..PluginDetail::default()
        });
    let title = match &detail.version {
        Some(version) if detail.loads => format!("{} {version}", detail.title),
        _ => detail.title.clone(),
    };
    let emit = view.emit.clone();
    let open = name.to_owned();
    tagged(
        format!("plugin:{name}"),
        row(format!("plugin:{name}"), &p)
            .title(title)
            .description(plugin_row_line(&detail))
            .icon(
                div()
                    .size(px(PLUGIN_ICON_BOX))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(symbol_icon(
                        detail
                            .icon
                            .clone()
                            .unwrap_or_else(|| "puzzlepiece".to_owned()),
                        Icon::Puzzle,
                        PLUGIN_ICON,
                        p.icon,
                    )),
            )
            .on_click(move |_, window, cx| emit.send(cmd(format!("open:{open}")), window, cx))
            .child(plugin_toggle(view, &detail)),
    )
}

fn removed_rows(view: &SettingsWindowView) -> Vec<AnyElement> {
    let p = view.look.p;
    let mut notes: Vec<(&String, &RemovalNote)> = view
        .extras
        .removal_notes
        .iter()
        .filter(|(name, note)| note.removed && view.host.plugin_detail(name).is_none())
        .collect();
    notes.sort_by(|a, b| a.0.cmp(b.0));
    notes
        .into_iter()
        .map(|(name, note)| {
            let id = format!("plugin-removed:{name}");
            tagged(
                id.clone(),
                row(id, &p)
                    .title(format!("{} was removed", note.title))
                    .description(note.reason.clone()),
            )
        })
        .collect()
}

pub fn plugin_list_rows(view: &SettingsWindowView) -> Vec<AnyElement> {
    let p = view.look.p;
    let names = user_plugin_names(view);
    let removed = removed_rows(view);
    if !names.is_empty() {
        return names
            .iter()
            .map(|name| plugin_row(view, name))
            .chain(removed)
            .collect();
    }
    if !removed.is_empty() {
        return removed;
    }
    let folder = view.host.plugin_folder();
    let mut none = row("plugins-none", &p)
        .title("No plugins added")
        .description(how_to_add_text(
            folder.as_deref().filter(|_| view.extras.how_to_add),
        ));
    if folder.is_some() && !view.extras.how_to_add {
        none = none.child(
            PushButton::new("plugins-how-to-add", "How to add one", &p)
                .kind(ButtonKind::Link)
                .on_click(view.emit.click(cmd("howToAdd"))),
        );
    }
    vec![tagged("plugins-none".into(), none)]
}

pub fn how_to_add_text(folder: Option<&str>) -> String {
    match folder {
        Some(folder) => crate::i18n::tf(
            "Put a plugin's folder in {folder}, then turn it on here. With the ardia command installed, you can also run ardia plugins install <folder>.",
            &[("folder", folder)],
        ),
        None => {
            crate::i18n::t("Put a plugin's folder in Ardia's plugins folder, then turn it on here.")
                .to_owned()
        }
    }
}

pub fn inspector_link(view: &SettingsWindowView) -> Option<AnyElement> {
    if view.host.access_disclosures().is_empty() {
        return None;
    }
    let p = view.look.p;
    Some(
        div()
            .debug_selector(|| "plugins-inspector".to_owned())
            .mt(px(space::M))
            .px(px(space::S))
            .child(
                PushButton::new("plugins-open-inspector", "Open Plugin Inspector", &p)
                    .kind(ButtonKind::Link)
                    .on_click(view.emit.click(cmd("inspector"))),
            )
            .into_any_element(),
    )
}

pub fn plugin_title(view: &SettingsWindowView) -> Option<SharedString> {
    let Some(Detail::Plugin(name)) = view.sub.detail.as_ref() else {
        return None;
    };
    if view.pane != Pane::Plugins {
        return None;
    }
    let detail = view.host.plugin_detail(name)?;
    Some(SharedString::from(detail.title))
}

pub(crate) fn section(_: &crate::look::Palette, title: &'static str) -> AnyElement {
    TextRole::Label
        .apply(div())
        .mt(px(subpages::SECTION_TOP))
        .mb(px(space::S))
        .px(px(space::S))
        .child(crate::i18n::t(title))
        .into_any_element()
}

pub(crate) fn rows_group(p: &crate::look::Palette, rows: Vec<AnyElement>) -> AnyElement {
    group(p, rows).into_any_element()
}

pub fn plugin_page(view: &SettingsWindowView, name: &str) -> AnyElement {
    let p = view.look.p;
    let Some(detail) = view.host.plugin_detail(name) else {
        let again = official_plugins(view)
            .into_iter()
            .find(|plugin| plugin.name == name)
            .map(|plugin| rows_group(&p, vec![official_row(view, &plugin)]));
        return div()
            .child(intro(
                &p,
                crate::i18n::t("This plugin isn't installed any more."),
            ))
            .children(again)
            .into_any_element();
    };
    let mut blocks: Vec<AnyElement> = Vec::new();
    if !detail.description.is_empty() {
        blocks.push(intro(&p, &detail.description));
    }
    if let Some(note) = view
        .extras
        .removal_notes
        .get(name)
        .filter(|note| !note.removed)
    {
        blocks.push(tagged(
            "plugin-removal-note".into(),
            intro(&p, &note.reason),
        ));
    }
    let mut top: Vec<AnyElement> = Vec::new();
    let state_title = if detail.enabled {
        "On"
    } else if detail.needs_review {
        "Changed since you turned it on"
    } else {
        "Off"
    };
    let state_line = joined(
        [
            origin_text(&detail),
            Some(page_status(&detail)),
            control_note(view, name, detail.official),
        ]
        .into_iter()
        .flatten(),
    );
    let mut state_row = row("plugin-state", &p).title(state_title);
    if !state_line.is_empty() {
        state_row = state_row.description(state_line);
    }
    top.push(tagged(
        "plugin-state".into(),
        state_row.child(plugin_toggle(view, &detail)),
    ));
    if let Some((title, description)) = detail.auto_update.clone() {
        top.push(tagged(
            "plugin-auto-update".into(),
            row("plugin-auto-update", &p)
                .title(title)
                .description(description),
        ));
    }
    if let Some((title, run)) = detail.program.clone() {
        top.push(tagged(
            "plugin-program".into(),
            row("plugin-program", &p)
                .title(title)
                .description(run)
                .child(
                    div()
                        .flex()
                        .gap(px(space::M))
                        .child(
                            PushButton::new("plugin-show-log", "Show Log", &p)
                                .on_click(view.emit.click(cmd(format!("log:{name}")))),
                        )
                        .child(
                            PushButton::new("plugin-restart", "Restart", &p)
                                .on_click(view.emit.click(cmd(format!("restart:{name}")))),
                        ),
                ),
        ));
    }
    if detail.official
        && let Some(status) = official_status_row(view, &detail)
    {
        top.push(status);
    }
    let control_plugin = detail.official && name == CONTROL_PLUGIN;
    if lists_commands(&detail) {
        programs::rows(view, name, &detail, &mut top);
    }
    if control_plugin {
        top.push(tagged(
            "plugin-control-pill".into(),
            row("plugin-control-pill", &p)
                .title("Show the control pill")
                .description(crate::settings::rows::CONTROL_PILL_LINE)
                .child(crate::settings::panes::setting_toggle(view, "showCliPill")),
        ));
        top.push(tagged(
            "plugin-private-windows".into(),
            row("plugin-private-windows", &p)
                .title("Let it open private windows")
                .description(crate::settings::rows::CLI_PRIVATE_WINDOWS_LINE)
                .child(crate::settings::panes::setting_toggle(
                    view,
                    "cliPrivateWindows",
                )),
        ));
    }
    blocks.push(rows_group(&p, top));
    if !detail.problems.is_empty() {
        blocks.push(section(&p, "Problems"));
        let lines = detail
            .problems
            .iter()
            .enumerate()
            .map(|(index, problem)| {
                tagged(
                    format!("plugin-problem:{index}"),
                    row(format!("plugin-problem:{index}"), &p).title(problem.clone()),
                )
            })
            .collect();
        blocks.push(rows_group(&p, lines));
    }
    if control_plugin {
        let allowed = crate::settings::general_subpages::approval_rows(view);
        if !allowed.is_empty() {
            blocks.push(rows_group(&p, allowed));
        }
    }
    if detail.password_manager && detail.active {
        blocks.push(section(&p, "Password manager"));
        let using = profiles_using(view, name);
        let line = if using.is_empty() {
            "No profile uses it yet. Pick it in Settings › Profiles › Passwords.".to_owned()
        } else {
            format!("Used in {}.", using.join(", "))
        };
        blocks.push(rows_group(
            &p,
            vec![tagged(
                "plugin-manager-profiles".into(),
                row("plugin-manager-profiles", &p)
                    .title("Profiles")
                    .description(line)
                    .child(
                        PushButton::new("plugin-manager-profiles-button", "Profiles…", &p)
                            .on_click(view.emit.click(Msg::SettingsPane(Pane::Profiles.index()))),
                    ),
            )],
        ));
    }
    if detail.loads {
        blocks.push(section(&p, "What it gets"));
        let fallback = [crate::host::PluginLine {
            icon: NO_ACCESS_SYMBOL.to_owned(),
            text: NO_ACCESS_LINE.to_owned(),
        }];
        let consent: &[crate::host::PluginLine] = if detail.consent.is_empty() {
            &fallback
        } else {
            &detail.consent
        };
        let lines = consent
            .iter()
            .enumerate()
            .map(|(index, line)| {
                tagged(
                    format!("plugin-gets:{index}"),
                    row(format!("plugin-gets:{index}"), &p)
                        .title(line.text.clone())
                        .icon(
                            div()
                                .size(px(PLUGIN_ICON_BOX))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(symbol_icon(line.icon.clone(), Icon::Puzzle, 13., p.icon)),
                        ),
                )
            })
            .collect();
        blocks.push(rows_group(&p, lines));
    }
    if !detail.removable {
        return div().flex().flex_col().children(blocks).into_any_element();
    }
    let remove_line = if detail.official {
        "Removes its download and its commands on your PATH. Its data stays.".to_owned()
    } else {
        "Removes it and the access you gave it. Its data stays.".to_owned()
    };
    blocks.push(
        div()
            .mt(px(subpages::SECTION_TOP))
            .child(rows_group(
                &p,
                vec![tagged(
                    "plugin-remove".into(),
                    row("plugin-remove", &p)
                        .title("Remove")
                        .description(remove_line)
                        .child(
                            PushButton::new("plugin-remove-button", "Remove…", &p)
                                .kind(ButtonKind::Destructive)
                                .on_click(view.emit.click(cmd(format!("remove:{name}")))),
                        ),
                )],
            ))
            .into_any_element(),
    );
    div().flex().flex_col().children(blocks).into_any_element()
}

fn intro(p: &crate::look::Palette, text: &str) -> AnyElement {
    TextRole::Supporting
        .apply(div())
        .px(px(space::S))
        .mb(px(space::XS))
        .text_color(p.text_secondary)
        .child(text.to_owned())
        .into_any_element()
}

pub fn programs_text(entry: &PluginPrograms) -> String {
    if let Some(problem) = link_problem(&entry.status) {
        return problem;
    }
    match &entry.status {
        ProgramsStatus::Linking => "Putting its commands on PATH…".to_owned(),
        ProgramsStatus::Linked {
            linked, bin_dir, ..
        } if !linked.is_empty() => {
            format!("On your PATH: {} ({bin_dir})", linked.join(", "))
        }
        ProgramsStatus::Linked { .. } | ProgramsStatus::Failed { .. } => entry.programs.join(", "),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagerPlugin {
    pub name: String,
    pub title: String,
    pub built_in: bool,
}

pub fn manager_plugins(view: &SettingsWindowView) -> &[ManagerPlugin] {
    view.sub
        .memo
        .frame
        .manager_plugins
        .get_or_init(|| host_manager_plugins(view.host.as_ref()))
}

fn sharing_profiles(view: &SettingsWindowView, profile: &ProfileId) -> std::rc::Rc<Vec<ProfileId>> {
    view.sub
        .memo
        .frame
        .sharing
        .get(profile.clone(), |id| sharing_data(&view.state, id))
}

pub fn host_manager_plugins(host: &dyn UiHost) -> Vec<ManagerPlugin> {
    host.plugin_rows()
        .into_iter()
        .filter_map(|row| host.plugin_detail(&row.name))
        .filter(|detail| detail.active && detail.password_manager)
        .map(|detail| ManagerPlugin {
            name: detail.name,
            title: detail.title,
            built_in: detail.official,
        })
        .collect()
}

pub fn choice_plugin(choice: &str) -> Option<&str> {
    choice.strip_prefix("plugin:")
}

pub fn is_choice(value: &str) -> bool {
    value == "ardia"
        || value == "none"
        || choice_plugin(value).is_some_and(|name| {
            let mut chars = name.chars();
            chars
                .next()
                .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                && name.len() <= 40
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
}

pub fn sharing_data(state: &BrowserState, profile: &ProfileId) -> Vec<ProfileId> {
    let own = if profile.is_incognito() {
        profile.incognito_original()
    } else {
        profile.clone()
    };
    let Some(owner) = state.profiles.get(&own) else {
        return Vec::new();
    };
    let data_of = |p: &ardia_state::profiles::Profile| {
        p.data_id
            .clone()
            .unwrap_or_else(|| p.id.as_str().to_owned())
    };
    let data = data_of(owner);
    let mut order: Vec<ProfileId> = vec![ProfileId::new(&data)];
    let mut ids: Vec<&ProfileId> = state.profiles.keys().collect();
    ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    for id in ids {
        if !order.contains(id) {
            order.push(id.clone());
        }
    }
    order
        .into_iter()
        .filter(|id| state.profiles.get(id).is_some_and(|p| data_of(p) == data))
        .collect()
}

pub fn stored_choice(state: &BrowserState, profile: &ProfileId) -> Option<String> {
    shared_choice(state, &sharing_data(state, profile)).map(str::to_owned)
}

fn shared_choice<'a>(state: &'a BrowserState, sharing: &[ProfileId]) -> Option<&'a str> {
    sharing
        .iter()
        .filter_map(|id| state.profiles.get(id)?.password_manager.as_deref())
        .find(|choice| is_choice(choice))
}

pub fn effective_choice(stored: Option<&str>, plugins: &[ManagerPlugin]) -> String {
    match stored {
        None => plugins
            .iter()
            .find(|p| p.built_in)
            .map_or_else(|| "ardia".to_owned(), |p| format!("plugin:{}", p.name)),
        Some(stored) => match choice_plugin(stored) {
            Some(name) if !plugins.iter().any(|p| p.name == name) => "ardia".to_owned(),
            _ => stored.to_owned(),
        },
    }
}

pub fn effective_manager(host: &dyn UiHost, state: &BrowserState, profile: &ProfileId) -> String {
    let plugins = host_manager_plugins(host);
    effective_choice(stored_choice(state, profile).as_deref(), &plugins)
}

pub fn offers_password_saving(effective: &str) -> bool {
    effective == "ardia"
}

pub fn ardia_offers_password_saving(
    host: &dyn UiHost,
    state: &BrowserState,
    profile: &ProfileId,
) -> bool {
    offers_password_saving(&effective_manager(host, state, profile))
}

pub fn handed_over_note(effective: &str, plugins: &[ManagerPlugin]) -> Option<String> {
    if offers_password_saving(effective) {
        return None;
    }
    if effective == "none" {
        return Some("Your password manager extension handles logins in this profile, so Ardia doesn't offer to save them.".to_owned());
    }
    let title = plugins
        .iter()
        .find(|p| format!("plugin:{}", p.name) == effective)
        .map_or("Another password manager", |p| p.title.as_str());
    Some(format!(
        "{title} handles logins in this profile, so Ardia doesn't offer to save them. Logins already saved in Ardia still fill."
    ))
}

pub fn shared_choice_note(names: &[String]) -> Option<String> {
    let others = match names {
        [] => return None,
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [first, rest @ ..] => format!("{first} and {} others", rest.len()),
    };
    let verb = if names.len() == 1 { "shares" } else { "share" };
    Some(format!(
        "Also applies to {others}, which {verb} this profile's browser data."
    ))
}

pub struct StoredPlugin {
    pub title: String,
    pub installed: bool,
}

pub fn unavailable_note(
    stored: Option<&str>,
    effective: &str,
    plugin: Option<&StoredPlugin>,
) -> Option<String> {
    let stored = stored?;
    choice_plugin(stored)?;
    if stored == effective {
        return None;
    }
    let plugin = plugin?;
    Some(if plugin.installed {
        format!(
            "{} is off, so this profile uses Ardia until you turn it back on in Plugins or pick another password manager.",
            plugin.title
        )
    } else {
        format!(
            "{} isn't installed, so this profile uses Ardia. Pick another password manager, or install it again.",
            plugin.title
        )
    })
}

pub fn manager_options(
    plugins: &[ManagerPlugin],
    stored: Option<&str>,
    effective: &str,
    stored_plugin: Option<&StoredPlugin>,
) -> (String, Vec<(String, String, bool)>) {
    let off_plugin = stored
        .filter(|stored| *stored != effective && choice_plugin(stored).is_some())
        .map(str::to_owned);
    let mut options = vec![("ardia".to_owned(), "Ardia".to_owned(), false)];
    options.extend(
        plugins
            .iter()
            .map(|p| (format!("plugin:{}", p.name), p.title.clone(), false)),
    );
    if let Some(off) = &off_plugin {
        let title = stored_plugin.map_or_else(
            || choice_plugin(off).unwrap_or_default().to_owned(),
            |p| p.title.clone(),
        );
        let state = if stored_plugin.is_some_and(|p| !p.installed) {
            "not installed"
        } else {
            "off"
        };
        options.push((off.clone(), format!("{title} ({state})"), false));
    }
    options.push((
        "none".to_owned(),
        "None (an extension handles logins)".to_owned(),
        true,
    ));
    (off_plugin.unwrap_or_else(|| effective.to_owned()), options)
}

fn stored_plugin(view: &SettingsWindowView, stored: Option<&str>) -> Option<StoredPlugin> {
    let name = choice_plugin(stored?)?;
    let detail = view.host.plugin_detail(name);
    Some(StoredPlugin {
        title: detail
            .as_ref()
            .map_or_else(|| name.to_owned(), |d| d.title.clone()),
        installed: detail.is_some(),
    })
}

pub fn profiles_using(view: &SettingsWindowView, name: &str) -> Vec<String> {
    let plugins = manager_plugins(view);
    let wanted = format!("plugin:{name}");
    view.state
        .profile_order
        .iter()
        .filter_map(|id| {
            let profile = view.state.profiles.get(id)?;
            let stored = shared_choice(&view.state, &sharing_profiles(view, id));
            (effective_choice(stored, plugins) == wanted).then(|| profile.name.clone())
        })
        .collect()
}

pub fn password_manager_description(
    view: &SettingsWindowView,
    profile: &ProfileId,
) -> Option<String> {
    let plugins = manager_plugins(view);
    let profiles = sharing_profiles(view, profile);
    let stored = shared_choice(&view.state, &profiles);
    let effective = effective_choice(stored, plugins);
    let stored_plugin = stored_plugin(view, stored);
    let sharing: Vec<String> = profiles
        .iter()
        .filter(|id| *id != profile)
        .filter_map(|id| view.state.profiles.get(id).map(|p| p.name.clone()))
        .collect();
    let parts: Vec<String> = [
        unavailable_note(stored, &effective, stored_plugin.as_ref()),
        shared_choice_note(&sharing),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

pub fn handed_over(view: &SettingsWindowView, profile: &ProfileId) -> Option<String> {
    let plugins = manager_plugins(view);
    let stored = shared_choice(&view.state, &sharing_profiles(view, profile));
    handed_over_note(&effective_choice(stored, plugins), plugins)
}

pub fn kept_off_by_extensions_note(names: &[&str]) -> Option<String> {
    Some(match names {
        [] => return None,
        [one] => crate::i18n::tf(
            "{name} can change this setting. If it won't stay on, turn off {name} in Extensions.",
            &[("name", one)],
        ),
        [first, second] => crate::i18n::tf(
            "{first} and {second} can change this setting. If it won't stay on, turn them off in Extensions.",
            &[("first", first), ("second", second)],
        ),
        [first, rest @ ..] => crate::i18n::tf(
            "{first} and {count} others can change this setting. If it won't stay on, turn them off in Extensions.",
            &[("first", first), ("count", &rest.len().to_string())],
        ),
    })
}

pub fn privacy_controlling_extensions(extensions: &[InstalledExtension]) -> Vec<&str> {
    extensions
        .iter()
        .filter(|ext| ext.enabled && can_change_privacy_settings(ext))
        .map(|ext| ext.name.as_str())
        .collect()
}

fn can_change_privacy_settings(ext: &InstalledExtension) -> bool {
    match &ext.api_permissions {
        Some(apis) => apis.iter().any(|api| api == "privacy"),
        None => ext
            .permissions
            .iter()
            .any(|p| p == ardia_state::extension_rules::PRIVACY_WARNING),
    }
}

pub fn passwords_kept_off_note(view: &SettingsWindowView, profile: &ProfileId) -> Option<String> {
    let kept_off = view
        .host
        .profile_flags(profile)
        .is_some_and(|flags| !flags.passwords_offered);
    if !kept_off {
        return None;
    }
    let keepers = view.sub.memo.password_keepers.get(
        view.host.as_ref(),
        SettingsQuery::Extensions(profile.clone()),
        |value| {
            value
                .as_ref()
                .map(|value| {
                    privacy_controlling_extensions(&crate::settings::data::extensions_of(value))
                        .into_iter()
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default()
        },
    );
    let names: Vec<&str> = keepers.iter().map(String::as_str).collect();
    kept_off_by_extensions_note(&names)
}

pub fn password_manager_popup(view: &SettingsWindowView, profile: &ProfileId) -> AnyElement {
    let p = view.look.p;
    let plugins = manager_plugins(view);
    let stored = shared_choice(&view.state, &sharing_profiles(view, profile));
    let effective = effective_choice(stored, plugins);
    let stored_plugin = stored_plugin(view, stored);
    let (value, options) = manager_options(plugins, stored, &effective, stored_plugin.as_ref());
    let label = options
        .iter()
        .find(|(choice, _, _)| *choice == value)
        .map(|(_, title, _)| title.clone())
        .unwrap_or_default();
    let open = view.menu.as_deref() == Some(PASSWORD_MANAGER_MENU);
    let id = profile.clone();
    div()
        .relative()
        .child(
            div()
                .debug_selector(|| "popup:passwordManager".into())
                .child(
                    PopUp::new("popup:passwordManager", label, &p)
                        .min_width(MANAGER_POPUP_WIDTH)
                        .native(true)
                        .on_popup(crate::primitives::pop_up_menu::popup_opener(
                            &view.host,
                            &view.emit,
                            options
                                .iter()
                                .map(|(choice, title, split)| {
                                    crate::primitives::pop_up_menu::PopUpChoice::new(
                                        title.clone(),
                                        *choice == value,
                                        vec![cmd(format!("manager:{}:{choice}", id.as_str()))],
                                    )
                                    .separated(*split)
                                    .value(choice.to_string())
                                })
                                .collect(),
                            Msg::Command(panes::fitted_menu_command(PASSWORD_MANAGER_MENU)),
                        )),
                ),
        )
        .child(panes::menu_trigger(
            view,
            SharedString::new_static(PASSWORD_MANAGER_MENU_ID),
            open,
        ))
        .when(open, |this| {
            let items = options
                .into_iter()
                .enumerate()
                .map(|(index, (choice, title, split))| panes::FittedItem {
                    id: SharedString::from(format!("popup-item:passwordManager:{index}")),
                    label: title.into(),
                    checked: choice == value,
                    msgs: vec![cmd(format!("manager:{}:{choice}", id.as_str()))],
                    separated: split,
                    ..panes::FittedItem::default()
                })
                .collect();
            this.child(panes::fitted_menu(
                view,
                SharedString::new_static(PASSWORD_MANAGER_MENU_ID),
                MANAGER_POPUP_WIDTH,
                items,
            ))
        })
        .into_any_element()
}

pub const ONE_PASSWORD_EXTENSIONS: &[&str] = &[
    "aeblfdkhhhdcdjpifhhbdiojplfjncoa",
    "khgocmkkpikpnmmkgmdnfckapcdkgfaf",
    "gejiddohjgogedgjnonbofjigllpkmbf",
    "hjlinigoblmkhjejkmbegnoaljkphmgo",
    "dppgmdbiimibapkepcbdbmkaabgiofem",
];
pub const ONE_PASSWORD_APP: &str = "/Applications/1Password.app";
pub const ONE_PASSWORD_LINUX_APPS: &[&str] = &["/opt/1Password/1password", "/usr/bin/1password"];
pub const LINUX_ALLOWED_BROWSERS_DIR: &str = "/etc/1password";
pub const LINUX_ALLOWED_BROWSERS_FILE: &str = "custom_allowed_browsers";
pub const LINUX_ALLOWED_BROWSERS: &str = "/etc/1password/custom_allowed_browsers";
pub const LINUX_BROWSER_NAME: &str = "ardia";
pub const ALLOWED_BROWSERS_LIMIT: u64 = 64 * 1024;
pub const PAIRING_TITLE: &str = "Connect to the 1Password app";
const PAIRING_TRUST: &str = "The 1Password app unlocks its extension only in browsers it trusts. Until it trusts Ardia, the extension locks itself on its own timer.";

pub fn pairing_steps(in_applications: bool) -> String {
    if in_applications {
        format!(
            "{PAIRING_TRUST} In the 1Password app, open Settings › Browser › Add Browser and choose Ardia."
        )
    } else {
        format!(
            "{PAIRING_TRUST} Move Ardia to your Applications folder and reopen it (1Password only connects to browsers there), then in the 1Password app open Settings › Browser › Add Browser and choose Ardia."
        )
    }
}

pub fn linux_pairing_steps() -> String {
    format!(
        "{PAIRING_TRUST} On Linux, 1Password trusts a browser once its name, {LINUX_BROWSER_NAME}, is in {LINUX_ALLOWED_BROWSERS}. Copy the command, run it in a terminal, then quit and reopen 1Password."
    )
}

pub fn pairing_steps_on(platform: crate::platform_copy::Platform, in_applications: bool) -> String {
    match platform {
        crate::platform_copy::Platform::Linux => linux_pairing_steps(),
        _ => pairing_steps(in_applications),
    }
}

pub fn in_applications_folder() -> bool {
    std::env::current_exe()
        .map(|path| path.starts_with("/Applications"))
        .unwrap_or(true)
}

pub fn linux_allow_script(dir: &str, as_root: bool) -> String {
    let own_dir = if as_root { " -o root -g root" } else { "" };
    let own_file = if as_root {
        "chown root:root \"$f\" && "
    } else {
        ""
    };
    format!(
        "d={dir}; f=$d/{LINUX_ALLOWED_BROWSERS_FILE}; u=$(id -u) || exit 1; \
         refuse() {{ echo \"refusing $1\" >&2; exit 1; }}; \
         safe() {{ [ \"$(find \"$1\" -prune -type \"$2\" -user \"$u\" ! -perm -020 ! -perm -002 -links \"$3\" -print)\" = \"$1\" ]; }}; \
         if [ -L \"$d\" ] || [ -e \"$d\" ]; then safe \"$d\" d +0 || refuse \"$d\"; chmod 0755 \"$d\" || exit 1; \
         else install -d{own_dir} -m 0755 \"$d\" && safe \"$d\" d +0 || refuse \"$d\"; fi; \
         if [ -L \"$f\" ] || [ -e \"$f\" ]; then safe \"$f\" f 1 || refuse \"$f\"; fi; \
         touch \"$f\" && \
         if ! grep -qx {LINUX_BROWSER_NAME} \"$f\"; then \
         if [ -s \"$f\" ] && [ \"$(tail -c 1 \"$f\" | od -An -tx1 | tr -d \" \\n\")\" != 0a ]; then echo >> \"$f\"; fi; \
         echo {LINUX_BROWSER_NAME} >> \"$f\"; fi && \
         {own_file}chmod 0644 \"$f\""
    )
}

pub fn linux_allow_command() -> String {
    format!(
        "sudo sh -c '{}'",
        linux_allow_script(LINUX_ALLOWED_BROWSERS_DIR, true)
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryFacts {
    pub symlink: bool,
    pub dir: bool,
    pub file: bool,
    pub uid: u32,
    pub mode: u32,
}

pub fn trusted_entry(facts: &EntryFacts, want_dir: bool, require_root: bool) -> bool {
    let kind = if want_dir { facts.dir } else { facts.file };
    let others_may = if want_dir { 0o005 } else { 0o004 };
    !facts.symlink
        && kind
        && (!require_root || facts.uid == 0)
        && facts.mode & 0o022 == 0
        && facts.mode & others_may == others_may
}

#[cfg(unix)]
fn entry_facts(meta: &std::fs::Metadata) -> EntryFacts {
    use std::os::unix::fs::MetadataExt;
    EntryFacts {
        symlink: meta.file_type().is_symlink(),
        dir: meta.is_dir(),
        file: meta.is_file(),
        uid: meta.uid(),
        mode: meta.mode(),
    }
}

#[cfg(unix)]
pub fn read_allowed_browsers(dir: &std::path::Path, require_root: bool) -> Option<String> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let dir_meta = std::fs::symlink_metadata(dir).ok()?;
    if !trusted_entry(&entry_facts(&dir_meta), true, require_root) {
        return None;
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(dir.join(LINUX_ALLOWED_BROWSERS_FILE))
        .ok()?;
    let opened = file.metadata().ok()?;
    if !trusted_entry(&entry_facts(&opened), false, require_root)
        || opened.len() > ALLOWED_BROWSERS_LIMIT
    {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(ALLOWED_BROWSERS_LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > ALLOWED_BROWSERS_LIMIT {
        return None;
    }
    String::from_utf8(bytes).ok()
}

#[cfg(not(unix))]
pub fn read_allowed_browsers(_dir: &std::path::Path, _require_root: bool) -> Option<String> {
    None
}

pub fn linux_allows_ardia(allowed_browsers: &str) -> bool {
    allowed_browsers
        .lines()
        .any(|line| line.trim() == LINUX_BROWSER_NAME)
}

pub fn password_app_needs_pairing_on(
    platform: crate::platform_copy::Platform,
    exists: impl Fn(&str) -> bool,
    read: impl FnOnce(&str) -> Option<String>,
) -> bool {
    use crate::platform_copy::Platform;
    match platform {
        Platform::Mac => exists(ONE_PASSWORD_APP),
        Platform::Linux => {
            ONE_PASSWORD_LINUX_APPS.iter().any(|app| exists(app))
                && !read(LINUX_ALLOWED_BROWSERS).is_some_and(|listed| linux_allows_ardia(&listed))
        }
        Platform::Windows => false,
    }
}

pub fn password_app_needs_pairing() -> bool {
    password_app_needs_pairing_on(
        crate::platform_copy::PLATFORM,
        |path| std::path::Path::new(path).exists(),
        |_| read_allowed_browsers(std::path::Path::new(LINUX_ALLOWED_BROWSERS_DIR), true),
    )
}

#[path = "extras/pairing_probe.rs"]
pub(super) mod pairing_probe;

pub fn pairing_rows(view: &SettingsWindowView, extension_id: &str) -> Vec<AnyElement> {
    use crate::platform_copy::{PLATFORM, Platform};
    let p = view.look.p;
    if !ONE_PASSWORD_EXTENSIONS.contains(&extension_id)
        || !pairing_probe::cached_password_app_needs_pairing()
    {
        return Vec::new();
    }
    let button = if PLATFORM == Platform::Linux {
        let command = linux_allow_command();
        let copied =
            view.extras.copied.as_ref().is_some_and(|(text, at)| {
                *text == command && motion_clock::since(*at) < COPIED_FOR
            });
        PushButton::new(
            "pairing-copy",
            if copied { "Copied" } else { "Copy Command" },
            &p,
        )
        .on_click(view.emit.click(cmd(format!("copy:{command}"))))
    } else {
        PushButton::new("pairing-open", "Open 1Password", &p)
            .on_click(view.emit.click(cmd(format!("openApp:{ONE_PASSWORD_APP}"))))
    };
    vec![
        section(&p, "Desktop app"),
        rows_group(
            &p,
            vec![tagged(
                "pairing".into(),
                row("pairing", &p)
                    .title(PAIRING_TITLE)
                    .description(pairing_steps_on(PLATFORM, in_applications_folder()))
                    .child(button),
            )],
        ),
    ]
}

pub fn run(
    view: &mut SettingsWindowView,
    command: &str,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) {
    let Some(rest) = command.strip_prefix(COMMAND) else {
        return;
    };
    let (verb, argument) = rest.split_once(':').unwrap_or((rest, ""));
    match verb {
        "setupCode" => apply_setup_code(view, cx),
        "howToAdd" => {
            view.extras.how_to_add = true;
        }
        "inspector" => view
            .host
            .open_utility_window(crate::host::UtilityWindowKind::PluginInspector),
        "open" => {
            if !argument.is_empty() {
                subpages::open_detail(view, Some(Detail::Plugin(argument.to_owned())), window, cx);
            }
        }
        "on" => {
            if let Some((reviewed, name)) = argument.split_once(':') {
                turn_plugin_on(view, name.to_owned(), reviewed.to_owned(), window, cx);
            }
        }
        "off" => view.host.turn_plugin_off(argument.to_owned()),
        "log" => view.host.plugin_command(argument, PluginCommand::ShowLog),
        "restart" => view.host.plugin_command(argument, PluginCommand::Restart),
        "remove" => remove_plugin(view, argument.to_owned(), window, cx),
        "install" | "again" => install_official(view, argument.to_owned(), cx),
        "copy" => {
            cx.write_to_clipboard(ClipboardItem::new_string(argument.to_owned()));
            let copied_at = motion_clock::now();
            view.extras.copied = Some((argument.to_owned(), copied_at));
            cx.spawn(async move |this, cx| {
                motion_clock::sleep_until(cx.background_executor().clone(), copied_at + COPIED_FOR)
                    .await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        "manager" => {
            if let Some((profile, choice)) = argument.split_once(':')
                && is_choice(choice)
            {
                ardia_telemetry::counts::count(match choice {
                    "ardia" => "password_manager_chose_ardia",
                    "none" => "password_manager_chose_none",
                    _ => "password_manager_chose_plugin",
                });
                let profile = ProfileId::new(profile);
                for id in sharing_data(&view.state, &profile) {
                    view.host.dispatch(Action::UpdateProfile {
                        profile: id,
                        patch: ardia_state::ProfilePatch {
                            password_manager: Some(Some(choice.to_owned())),
                            ..ardia_state::ProfilePatch::default()
                        },
                    });
                }
            }
        }
        "openApp" => {
            ardia_telemetry::counts::count("password_app_pairing_opened");
            view.host
                .send(crate::HostCommand::OpenPath(argument.to_owned()))
        }
        _ => {}
    }
    cx.notify();
}

fn install_official(
    view: &mut SettingsWindowView,
    name: String,
    cx: &mut Context<SettingsWindowView>,
) {
    if view.extras.official_busy.contains(&name) {
        return;
    }
    let programs = programs_of(view, &name);
    let installed = official_plugins(view)
        .iter()
        .any(|p| p.name == name && p.state == OfficialPluginState::Installed && p.update.is_none());
    if installed
        && programs
            .as_ref()
            .is_some_and(|status| !matches!(status, ProgramsStatus::Linking))
    {
        if view.host.relink_programs(&name).is_ok() {
            view.extras.official_failures.remove(&name);
        }
        return;
    }
    let Some(reply) = view.host.install_official_plugin(name.clone()) else {
        return;
    };
    view.extras.official_busy.push(name.clone());
    view.extras.official_failures.remove(&name);
    cx.spawn(async move |this, cx| {
        let outcome = reply.await.unwrap_or_else(|_| Err(String::new()));
        let _ = this.update(cx, |view, cx| {
            view.extras.official_busy.retain(|busy| *busy != name);
            match outcome {
                Ok(()) => {
                    crate::onboarding::plugins_step::note_official_plugin(
                        "settings",
                        "installed",
                        &name,
                    );
                    view.extras.official_failures.remove(&name);
                    view.extras.removal_notes.remove(&name);
                }
                Err(reason) if !reason.is_empty() && reason != "Cancelled" => {
                    crate::onboarding::plugins_step::note_official_plugin(
                        "settings", "failed", &name,
                    );
                    view.extras.official_failures.insert(name.clone(), reason);
                }
                Err(_) => {}
            }
            cx.notify();
        });
    })
    .detach();
}

fn turn_plugin_on(
    view: &mut SettingsWindowView,
    name: String,
    reviewed: String,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) {
    let Some(detail) = view
        .host
        .plugin_detail(&name)
        .filter(|detail| !detail.official)
    else {
        view.host.turn_plugin_on(name, reviewed);
        return;
    };
    let answer = view
        .host
        .confirm_attached(window, cx, turn_on_question(&detail));
    cx.spawn(async move |this, cx| {
        if !answer.await.unwrap_or(false) {
            return;
        }
        let _ = this.update(cx, |view, cx| {
            view.host.turn_plugin_on(name, detail.access_hash);
            cx.notify();
        });
    })
    .detach();
}

pub fn turn_on_question(detail: &PluginDetail) -> crate::host::Confirmation {
    let title = if detail.title.is_empty() {
        &detail.name
    } else {
        &detail.title
    };
    let gets: Vec<&str> = detail
        .consent
        .iter()
        .map(|line| line.text.as_str())
        .collect();
    crate::host::Confirmation {
        title: format!("Turn on {title}?"),
        message: if gets.is_empty() {
            NO_ACCESS_LINE.to_owned()
        } else {
            gets.join("\n")
        },
        confirm: "Turn On".to_owned(),
        destructive: false,
    }
}

fn remove_plugin(
    view: &mut SettingsWindowView,
    name: String,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) {
    let Some(detail) = view.host.plugin_detail(&name) else {
        return;
    };
    let official = detail.official;
    let title = detail.title.clone();
    let consent = ardia_telemetry::counts::consent_in_scope();
    view.extras.removal_notes.remove(&name);
    let confirmed = view.host.plugin_removal_identity(&name);
    let answer = view
        .host
        .confirm_attached(window, cx, removal_question(&detail));
    cx.spawn(async move |this, cx| {
        if !answer.await.unwrap_or(false) {
            ardia_telemetry::counts::add_for(consent.as_ref(), "plugin_removals_cancelled", 1);
            return;
        }
        let _ = this.update(cx, |view, cx| {
            let removal = match &confirmed {
                Some(confirmed) => {
                    let removal = view.host.remove_confirmed_plugin(&name, confirmed);
                    if removal.removed {
                        ardia_telemetry::counts::add_for(consent.as_ref(), "plugin_removals", 1);
                    }
                    removal
                }
                None => {
                    view.host.plugin_command(&name, PluginCommand::Remove);
                    crate::plugins::model::PluginRemoval {
                        removed: true,
                        reason: None,
                    }
                }
            };
            if removal.removed {
                view.leave_detail(cx);
            }
            match (official, removal.reason) {
                (true, Some(reason)) => {
                    view.extras.official_failures.insert(name.clone(), reason);
                }
                (true, None) => {
                    view.extras.official_failures.remove(&name);
                }
                (false, Some(reason)) => {
                    view.extras.removal_notes.insert(
                        name.clone(),
                        RemovalNote {
                            removed: removal.removed,
                            title,
                            reason,
                        },
                    );
                }
                (false, None) => {}
            }
            cx.notify();
        });
    })
    .detach();
}

pub fn removal_question(detail: &PluginDetail) -> crate::host::Confirmation {
    crate::host::Confirmation {
        title: format!("Remove {}?", detail.title),
        message: if detail.official {
            "Its download and its commands on your PATH are removed. Its data and secrets stay, so installing it again picks up where you left off.".to_owned()
        } else {
            "It's deleted from Ardia's plugins folder along with the access you gave it. Its data stays."
                .to_owned()
        },
        confirm: "Remove".to_owned(),
        destructive: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform_copy::Platform;

    #[test]
    fn linux_pairs_1password_through_its_allowed_browsers_file() {
        let installed = |path: &str| path == "/opt/1Password/1password";
        let missing = |_: &str| false;
        assert!(password_app_needs_pairing_on(
            Platform::Linux,
            installed,
            |_| None
        ));
        assert!(password_app_needs_pairing_on(
            Platform::Linux,
            installed,
            |_| Some("vivaldi-bin\n".into())
        ));
        assert!(!password_app_needs_pairing_on(
            Platform::Linux,
            installed,
            |_| Some("vivaldi-bin\n  ardia  \n".into())
        ));
        assert!(!password_app_needs_pairing_on(
            Platform::Linux,
            missing,
            |_| None
        ));
        assert!(!password_app_needs_pairing_on(
            Platform::Linux,
            |path: &str| path == ONE_PASSWORD_APP,
            |_| None
        ));
        assert!(!linux_allows_ardia("ardia-beta\n# ardia\n"));
        let steps = pairing_steps_on(Platform::Linux, false);
        assert!(steps.contains(LINUX_ALLOWED_BROWSERS));
        assert!(!steps.contains("Applications folder"));
        let command = linux_allow_command();
        assert!(command.starts_with("sudo sh -c 'd=/etc/1password; "));
        assert!(command.ends_with("chown root:root \"$f\" && chmod 0644 \"$f\"'"));
        assert!(command.contains("install -d -o root -g root -m 0755 \"$d\""));
        let folder_checked = command.find("safe \"$d\" d").expect("checks the folder");
        let folder_chmod = command
            .find("chmod 0755 \"$d\"")
            .expect("opens a trusted folder");
        let first_file_look = command.find("[ -L \"$f\" ]").expect("checks the file");
        assert!(
            folder_checked < folder_chmod && folder_chmod < first_file_look,
            "the folder is trusted before it is opened and before its entries are checked"
        );
        assert_eq!(command.matches('\'').count(), 2);
    }

    #[test]
    fn the_allowlist_counts_only_when_root_owns_it_and_others_cannot_write() {
        let file = EntryFacts {
            symlink: false,
            dir: false,
            file: true,
            uid: 0,
            mode: 0o100644,
        };
        let dir = EntryFacts {
            dir: true,
            file: false,
            mode: 0o040755,
            ..file
        };
        assert!(trusted_entry(&file, false, true));
        assert!(trusted_entry(&dir, true, true));
        assert!(
            !trusted_entry(&file, true, true),
            "a file is not the folder"
        );
        assert!(
            !trusted_entry(&dir, false, true),
            "a folder is not the file"
        );
        assert!(!trusted_entry(
            &EntryFacts { uid: 501, ..file },
            false,
            true
        ));
        assert!(trusted_entry(
            &EntryFacts { uid: 501, ..file },
            false,
            false
        ));
        assert!(!trusted_entry(
            &EntryFacts {
                mode: 0o100664,
                ..file
            },
            false,
            true
        ));
        assert!(!trusted_entry(
            &EntryFacts {
                mode: 0o100646,
                ..file
            },
            false,
            true
        ));
        assert!(!trusted_entry(
            &EntryFacts {
                mode: 0o100640,
                ..file
            },
            false,
            true
        ));
        assert!(!trusted_entry(
            &EntryFacts {
                mode: 0o040750,
                ..dir
            },
            true,
            true
        ));
        assert!(!trusted_entry(
            &EntryFacts {
                mode: 0o040775,
                ..dir
            },
            true,
            true
        ));
        assert!(!trusted_entry(
            &EntryFacts {
                symlink: true,
                ..file
            },
            false,
            true
        ));
    }

    #[test]
    fn mac_pairs_1password_when_its_app_is_installed() {
        assert!(password_app_needs_pairing_on(
            Platform::Mac,
            |path: &str| path == ONE_PASSWORD_APP,
            |_| None
        ));
        assert!(!password_app_needs_pairing_on(
            Platform::Mac,
            |_: &str| false,
            |_| None
        ));
        assert!(!password_app_needs_pairing_on(
            Platform::Windows,
            |_: &str| true,
            |_| None
        ));
        assert_eq!(pairing_steps_on(Platform::Mac, true), pairing_steps(true));
    }

    fn official(state: OfficialPluginState) -> OfficialPlugin {
        OfficialPlugin {
            name: "cli".into(),
            title: "Command Line".into(),
            blurb: "Drive Ardia".into(),
            icon: "terminal.fill".into(),
            state,
            version: Some("0.6.0".into()),
            update: None,
            example: Some("ardia tabs".into()),
        }
    }

    #[test]
    fn each_official_plugin_is_offered_by_its_own_entry() {
        let mut ai = official(OfficialPluginState::ComingSoon);
        ai.name = "ai".into();
        let windows = [official(OfficialPluginState::Unsupported), ai];
        assert!(official_in_settings(&windows));
        assert!(!official_offered(&windows, "cli"));
        assert!(official_offered(&windows, "ai"));
        let linux = [official(OfficialPluginState::Available)];
        assert!(official_offered(&linux, "cli"));
        assert!(!official_offered(&linux, "ai"));
    }

    #[test]
    fn official_rows_follow_the_old_official_view() {
        assert_eq!(
            installed_label(&official(OfficialPluginState::Installed)),
            "Installed · 0.6.0"
        );
        let available = official_view(
            &official(OfficialPluginState::Available),
            None,
            false,
            None,
            None,
        );
        assert_eq!(available.action, Some("install"));
        assert!(available.opens);
        let failed = official_view(
            &official(OfficialPluginState::Installed),
            Some(&ProgramsStatus::Failed {
                reason: "no PATH".into(),
            }),
            false,
            None,
            None,
        );
        assert_eq!(failed.status.as_deref(), Some("Not on your PATH: no PATH"));
        assert_eq!(failed.action, Some("again"));
        assert!(failed.failed && failed.installed);
        let linked = official_view(
            &official(OfficialPluginState::Installed),
            Some(&ProgramsStatus::Linked {
                linked: vec!["ardia".into()],
                refused: vec![],
                bin_dir: "/bin".into(),
            }),
            false,
            None,
            None,
        );
        assert_eq!(linked.action, None);
        assert!(linked.installed && linked.status.is_none());
        let update = OfficialPlugin {
            update: Some("0.7.0".into()),
            ..official(OfficialPluginState::Installed)
        };
        let ready = official_view(&update, None, false, None, None);
        assert_eq!(
            ready.status.as_deref(),
            Some("Version 0.7.0 is ready. Review what it gets to update.")
        );
        assert_eq!(ready.action, Some("update"));
        let refused = official_view(&update, None, false, Some("Canceled."), None);
        assert_eq!(refused.action, Some("update"));
        assert!(refused.failed);
        let updating_on_its_own = official_view(
            &update,
            None,
            false,
            None,
            Some(crate::host::OfficialInstallPhase::Installing),
        );
        assert_eq!(updating_on_its_own.status.as_deref(), Some("Updating…"));
        assert!(updating_on_its_own.busy && updating_on_its_own.installed);
        assert_eq!(
            updating_on_its_own.action, None,
            "no Update… while it updates"
        );
        let updated = official_view(
            &OfficialPlugin {
                version: Some("0.7.0".into()),
                ..official(OfficialPluginState::Installed)
            },
            None,
            false,
            None,
            None,
        );
        assert_eq!(updated.action, None);
        assert!(!updated.busy && updated.status.is_none());
        let downloading = official_view(
            &official(OfficialPluginState::Available),
            None,
            true,
            None,
            Some(crate::host::OfficialInstallPhase::Downloading {
                received: 50,
                total: 200,
            }),
        );
        assert_eq!(downloading.status.as_deref(), Some("Downloading… 25%"));
        let soon = official_view(
            &official(OfficialPluginState::ComingSoon),
            None,
            false,
            None,
            None,
        );
        assert!(soon.coming_soon && !soon.opens);
        assert_eq!(
            official_view(
                &official(OfficialPluginState::Unsupported),
                None,
                false,
                None,
                None
            ),
            OfficialView::default()
        );
    }

    #[test]
    fn setup_code_lines_read_like_the_old_row() {
        assert_eq!(setup_code_description(None), SETUP_CODE_HINT);
        assert_eq!(
            setup_code_description(Some(&Ok(vec!["Sidebar".into(), "Dark".into()]))),
            "Applied: Sidebar, Dark."
        );
        assert_eq!(
            setup_code_description(Some(&Err(setup_code::ERROR_SHAPE))),
            setup_code::ERROR_SHAPE
        );
    }

    #[test]
    fn an_extension_that_can_keep_passwords_off_is_named() {
        assert_eq!(kept_off_by_extensions_note(&[]), None);
        assert_eq!(
            kept_off_by_extensions_note(&["iCloud Passwords"]).as_deref(),
            Some(
                "iCloud Passwords can change this setting. If it won't stay on, turn off iCloud Passwords in Extensions."
            )
        );
        assert_eq!(
            kept_off_by_extensions_note(&["A", "B"]).as_deref(),
            Some(
                "A and B can change this setting. If it won't stay on, turn them off in Extensions."
            )
        );
        assert_eq!(
            kept_off_by_extensions_note(&["A", "B", "C"]).as_deref(),
            Some(
                "A and 2 others can change this setting. If it won't stay on, turn them off in Extensions."
            )
        );
    }

    #[test]
    fn the_kept_off_note_is_translated_and_keeps_extension_names() {
        let note = crate::i18n::with_locale(crate::i18n::Locale::SimplifiedChinese, || {
            kept_off_by_extensions_note(&["iCloud Passwords", "B", "C"])
        })
        .unwrap();
        assert_eq!(
            note,
            "iCloud Passwords 和其他 2 个扩展程序可以更改此设置。如果此项无法保持开启，请在“扩展程序”中停用它们。"
        );
        let one = crate::i18n::with_locale(crate::i18n::Locale::SimplifiedChinese, || {
            kept_off_by_extensions_note(&["iCloud Passwords"])
        });
        assert_eq!(
            one.as_deref(),
            Some(
                "iCloud Passwords 可以更改此设置。如果此项无法保持开启，请在“扩展程序”中停用 iCloud Passwords。"
            )
        );
    }

    #[test]
    fn only_enabled_extensions_with_the_privacy_permission_are_named() {
        let extension = |name: &str, enabled: bool, permissions: &[&str]| InstalledExtension {
            id: name.to_owned(),
            name: name.to_owned(),
            enabled,
            permissions: permissions.iter().map(|p| (*p).to_owned()).collect(),
            ..InstalledExtension::default()
        };
        let extensions = [
            extension(
                "iCloud Passwords",
                true,
                &[
                    "Read and change your bookmarks",
                    ardia_state::extension_rules::PRIVACY_WARNING,
                ],
            ),
            extension(
                "Paused",
                false,
                &[ardia_state::extension_rules::PRIVACY_WARNING],
            ),
            extension("Reader", true, &["Read and change your bookmarks"]),
        ];
        assert_eq!(
            privacy_controlling_extensions(&extensions),
            vec!["iCloud Passwords"]
        );
        assert_eq!(privacy_controlling_extensions(&[]), Vec::<&str>::new());
    }

    #[test]
    fn chromiums_granted_apis_outrank_the_permission_wording() {
        let extension =
            |name: &str, apis: Option<&[&str]>, permissions: &[&str]| InstalledExtension {
                id: name.to_owned(),
                name: name.to_owned(),
                enabled: true,
                permissions: permissions.iter().map(|p| (*p).to_owned()).collect(),
                api_permissions: apis.map(|apis| apis.iter().map(|a| (*a).to_owned()).collect()),
                ..InstalledExtension::default()
            };
        let extensions = [
            extension(
                "German iCloud",
                Some(&["nativeMessaging", "privacy"]),
                &["Ändern Ihrer datenschutzbezogenen Einstellungen"],
            ),
            extension(
                "Lookalike",
                Some(&["storage"]),
                &[ardia_state::extension_rules::PRIVACY_WARNING],
            ),
            extension(
                "Older Engine",
                None,
                &[ardia_state::extension_rules::PRIVACY_WARNING],
            ),
            extension("Unread", None, &["更改您的隐私相关设置"]),
        ];
        assert_eq!(
            privacy_controlling_extensions(&extensions),
            vec!["German iCloud", "Older Engine"]
        );
    }

    #[test]
    fn an_extension_name_that_looks_like_a_placeholder_stays_verbatim() {
        assert_eq!(
            kept_off_by_extensions_note(&["{second}", "B"]).as_deref(),
            Some(
                "{second} and B can change this setting. If it won't stay on, turn them off in Extensions."
            )
        );
    }

    #[test]
    fn password_manager_choices_match_the_old_row() {
        let plugins = vec![ManagerPlugin {
            name: "vault".into(),
            title: "Vault".into(),
            built_in: false,
        }];
        assert_eq!(effective_choice(None, &plugins), "ardia");
        let built_in = vec![ManagerPlugin {
            built_in: true,
            ..plugins[0].clone()
        }];
        assert_eq!(effective_choice(None, &built_in), "plugin:vault");
        assert_eq!(effective_choice(Some("plugin:gone"), &plugins), "ardia");
        assert_eq!(effective_choice(Some("none"), &plugins), "none");
        assert!(is_choice("plugin:vault-2"));
        assert!(!is_choice("plugin:Vault"));
        assert!(!is_choice("other"));
        let (value, options) = manager_options(
            &plugins,
            Some("plugin:gone"),
            "ardia",
            Some(&StoredPlugin {
                title: "Gone".into(),
                installed: false,
            }),
        );
        assert_eq!(value, "plugin:gone");
        let titles: Vec<&str> = options.iter().map(|(_, t, _)| t.as_str()).collect();
        assert_eq!(
            titles,
            vec![
                "Ardia",
                "Vault",
                "Gone (not installed)",
                "None (an extension handles logins)"
            ]
        );
        assert!(options.last().is_some_and(|(_, _, split)| *split));
        assert_eq!(
            unavailable_note(
                Some("plugin:gone"),
                "ardia",
                Some(&StoredPlugin {
                    title: "Gone".into(),
                    installed: true
                })
            )
            .as_deref(),
            Some(
                "Gone is off, so this profile uses Ardia until you turn it back on in Plugins or pick another password manager."
            )
        );
        assert_eq!(handed_over_note("ardia", &plugins), None);
        assert!(
            handed_over_note("plugin:vault", &plugins)
                .is_some_and(|n| n.starts_with("Vault handles logins"))
        );
        assert_eq!(shared_choice_note(&[]), None);
        assert_eq!(
            shared_choice_note(&["Work".into()]).as_deref(),
            Some("Also applies to Work, which shares this profile's browser data.")
        );
        assert_eq!(
            shared_choice_note(&["A".into(), "B".into(), "C".into()]).as_deref(),
            Some("Also applies to A and 2 others, which share this profile's browser data.")
        );
    }

    #[test]
    fn settings_and_the_save_prompts_agree_on_whether_ardia_offers_to_save() {
        let mut state = BrowserState::from_session(
            ardia_state::persistence::session::SessionData::fresh(Default::default()),
            1_795_000_000_000,
        );
        let profile = state.profile_order[0].clone();
        let host = crate::mock::MockUiHost::new(std::sync::Arc::new(
            ardia_state::BrowserStore::in_memory(state.clone(), ardia_state::ids::IdGen::new(1)),
        ));
        for official in [false, true] {
            host.set_plugin_details(vec![PluginDetail {
                name: "vault".into(),
                title: "Vault".into(),
                active: true,
                password_manager: true,
                official,
                ..PluginDetail::default()
            }]);
            for (stored, offers) in [
                (None, !official),
                (Some("ardia"), true),
                (Some("none"), false),
                (Some("plugin:vault"), false),
                (Some("plugin:gone"), true),
            ] {
                if let Some(listed) =
                    std::sync::Arc::make_mut(&mut state.profiles).get_mut(&profile)
                {
                    std::sync::Arc::make_mut(listed).password_manager = stored.map(str::to_owned);
                }
                let effective = effective_manager(host.as_ref(), &state, &profile);
                let plugins = host_manager_plugins(host.as_ref());
                assert_eq!(
                    ardia_offers_password_saving(host.as_ref(), &state, &profile),
                    offers,
                    "{stored:?} official={official}"
                );
                assert_eq!(
                    handed_over_note(&effective, &plugins).is_none(),
                    offers,
                    "{stored:?} official={official}: the switch and the prompts agree"
                );
            }
        }
    }

    #[test]
    fn plugin_lines_follow_the_old_plugins_pane() {
        let detail = PluginDetail {
            name: "demo".into(),
            title: "Demo".into(),
            description: "Does things".into(),
            loads: true,
            official: true,
            active: true,
            full_control: true,
            status: Some("Running".into()),
            ..PluginDetail::default()
        };
        assert_eq!(
            plugin_row_line(&detail),
            "Official · Can fully control Ardia · Does things · Running"
        );
        assert_eq!(status_of(&detail, false), "Running");
        let broken = PluginDetail {
            name: "broken".into(),
            problems: vec!["a".into(), "b".into(), "c".into()],
            ..PluginDetail::default()
        };
        assert_eq!(status_of(&broken, true), "a; b");
        let review = PluginDetail {
            loads: true,
            needs_review: true,
            ..PluginDetail::default()
        };
        assert_eq!(
            status_of(&review, true),
            "Its plugin.json changed. Review it to turn it back on."
        );
    }

    #[test]
    fn the_page_state_points_at_problems_instead_of_repeating_them() {
        let failed = PluginDetail {
            loads: true,
            enabled: true,
            problems: vec!["main.ts threw: boom".into()],
            ..PluginDetail::default()
        };
        assert_eq!(status_of(&failed, false), "main.ts threw: boom");
        assert_eq!(page_status(&failed), "Not running. See Problems below.");
        let off = PluginDetail {
            enabled: false,
            ..failed.clone()
        };
        assert_eq!(page_status(&off), "");
        let broken = PluginDetail {
            loads: false,
            ..failed.clone()
        };
        assert_eq!(page_status(&broken), "This plugin can't load");
        let running = PluginDetail {
            active: true,
            status: Some("Running".into()),
            ..failed
        };
        assert_eq!(page_status(&running), "Running");
    }

    #[test]
    fn a_line_says_each_thing_once() {
        assert_eq!(
            joined(["Official", "", UNSAVED, UNSAVED].map(str::to_owned)),
            format!("Official · {UNSAVED}")
        );
    }

    #[test]
    fn the_list_and_the_commands_row_word_a_path_problem_alike() {
        let entry = |status| PluginPrograms {
            plugin: "cli".into(),
            title: "Command Line".into(),
            programs: vec!["ardia".into(), "rda".into()],
            status,
        };
        for status in [
            ProgramsStatus::Failed {
                reason: "its folder couldn't be read".into(),
            },
            ProgramsStatus::Linked {
                linked: vec!["rda".into()],
                refused: vec![("ardia".into(), "/bin/ardia is someone else's".into())],
                bin_dir: "~/.local/bin".into(),
            },
        ] {
            let listed = official_view(
                &official(OfficialPluginState::Installed),
                Some(&status),
                false,
                None,
                None,
            );
            let problem = listed.status.expect("a problem");
            assert!(problem.starts_with("Not on your PATH: "), "{problem}");
            assert_eq!(programs_text(&entry(status)), problem);
        }
        assert_eq!(
            programs_text(&entry(ProgramsStatus::Linked {
                linked: vec!["ardia".into(), "rda".into()],
                refused: vec![],
                bin_dir: "~/.local/bin".into(),
            })),
            "On your PATH: ardia, rda (~/.local/bin)"
        );
        assert_eq!(link_problem(&ProgramsStatus::Linking), None);
    }

    #[test]
    fn adding_a_plugin_never_names_a_folder_ardia_does_not_have() {
        assert!(how_to_add_text(Some("/config/plugins")).contains("in /config/plugins, then"));
        assert!(!how_to_add_text(None).contains("{folder}"));
    }
}

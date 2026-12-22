use std::sync::Arc;

use ardia_state::commands::Command;
use ardia_state::tabs::Tab;
use gpui::Image;

use crate::msg::{FindMsg, MenuTarget, Msg};
use crate::settings::SettingsDestination;
use crate::site::SiteMsg;
use crate::site::SiteUi;
use crate::site::controls::{
    featured_permissions, permission_value_title, site_sound, video_state,
};
use crate::site::menus::SiteMenu;
use crate::site::model::{self, SecurityLevel, SiteAnswer, SitePanel};
use crate::window::chrome::Chrome;

#[derive(Clone, Debug, PartialEq)]
pub enum Run {
    Msgs(Vec<Msg>),
    Menu(MenuTarget),
}

pub struct ActionSpec {
    pub id: &'static str,
    pub symbol: &'static str,
    pub title: &'static str,
    pub on: bool,
    pub msgs: Vec<Msg>,
}

pub struct ExtensionSpec {
    pub id: String,
    pub name: String,
    pub icon: Option<Arc<Image>>,
    pub symbol: &'static str,
    pub msgs: Vec<Msg>,
    pub menu: Option<MenuTarget>,
}

pub struct RowSpec {
    pub id: String,
    pub symbol: &'static str,
    pub title: String,
    pub value: String,
    pub on: bool,
    pub run: Option<Run>,
}

pub struct PanelSpec {
    pub actions: Vec<ActionSpec>,
    pub extensions: Vec<ExtensionSpec>,
    pub manage: Vec<Msg>,
    pub rows: Option<Vec<RowSpec>>,
    pub level: SecurityLevel,
    pub connection: MenuTarget,
    pub more: MenuTarget,
}

fn closing(msgs: Vec<Msg>) -> Vec<Msg> {
    let mut all = vec![Msg::CloseOverlays];
    all.extend(msgs);
    all
}

fn answer(tab: &ardia_state::TabId, answer: SiteAnswer) -> Msg {
    Msg::Site(SiteMsg::Answer(tab.clone(), answer))
}

fn menu(menu: SiteMenu) -> Run {
    Run::Menu(MenuTarget::Site(menu))
}

fn actions(c: &Chrome, tab: &Tab, data: &SitePanel) -> Vec<ActionSpec> {
    let origin = model::site_origin(&tab.url);
    let (pip, video) = video_state(c, tab, data);
    let web = origin.is_some();
    let mut actions = Vec::new();
    if web && Command::Share.refusal().is_none() {
        actions.push(ActionSpec {
            id: "site-share",
            symbol: "square.and.arrow.up",
            title: "Share…",
            on: false,
            msgs: closing(vec![Msg::Share(tab.id.clone())]),
        });
    }
    let has_peek = c.state.shown_peek(c.window.id.as_str()).is_some();
    let copy = if has_peek {
        Msg::command("copyUrl")
    } else {
        Msg::CopyTabUrl {
            tab: tab.id.clone(),
            markdown: false,
        }
    };
    actions.push(ActionSpec {
        id: "site-copy",
        symbol: "link",
        title: "Copy Clean Link",
        on: false,
        msgs: closing(vec![copy]),
    });
    if web {
        let find = if has_peek {
            Msg::Find(FindMsg::Open)
        } else {
            Msg::FindIn(tab.id.clone(), FindMsg::Open)
        };
        actions.push(ActionSpec {
            id: "site-find",
            symbol: "text.magnifyingglass",
            title: "Find on Page",
            on: false,
            msgs: closing(vec![find]),
        });
    }
    if video {
        actions.push(ActionSpec {
            id: "site-pip",
            symbol: if pip { "pip.exit" } else { "pip.enter" },
            title: if pip {
                "Exit Picture in Picture"
            } else {
                "Picture in Picture"
            },
            on: pip,
            msgs: vec![Msg::Pip(tab.id.clone()), Msg::CloseOverlays],
        });
    } else if web && Command::Cast.refusal().is_none() {
        actions.push(ActionSpec {
            id: "site-cast",
            symbol: "tv.and.mediabox",
            title: "Cast…",
            on: false,
            msgs: closing(vec![Msg::Cast(crate::host::CastCommand::Show(
                tab.id.clone(),
            ))]),
        });
    }
    actions
}

fn extensions(c: &Chrome, tab: &Tab) -> Vec<ExtensionSpec> {
    let list = c.host.extensions(&c.window.id);
    let mut cells: Vec<ExtensionSpec> = list
        .items
        .iter()
        .filter(|item| item.enabled)
        .map(|item| {
            let title = if item.action_title.is_empty() {
                item.name.clone()
            } else {
                item.action_title.clone()
            };
            let name = if item.pinned {
                format!("{title} (pinned)")
            } else {
                title
            };
            ExtensionSpec {
                id: format!("site-extension:{}", item.id),
                name,
                icon: item.icon.clone(),
                symbol: "puzzlepiece.extension",
                msgs: closing(vec![Msg::Extension {
                    tab: tab.id.clone(),
                    extension: item.id.clone(),
                }]),
                menu: Some(MenuTarget::Extension(item.id.clone())),
            }
        })
        .collect();
    cells.push(ExtensionSpec {
        id: "site-extension-add".to_owned(),
        name: "Add Extension".to_owned(),
        icon: None,
        symbol: "plus",
        msgs: closing(vec![Msg::command("addExtension")]),
        menu: Some(MenuTarget::Site(SiteMenu::AddExtension)),
    });
    cells
}

fn rows(c: &Chrome, ui: &SiteUi, tab: &Tab, data: &SitePanel) -> Vec<RowSpec> {
    let url = &tab.url;
    let settings = &c.state.settings;
    let (_, video) = video_state(c, tab, data);
    let engine_choice = c.host.offers_engine_choice();
    let webkit_page = engine_choice
        && ardia_state::engines::tab_engine(c.state, tab.id.as_str())
            == ardia_state::model::PageEngine::Webkit;
    let switchable = ardia_state::engines::switchable_engine(settings, url);
    let sound = site_sound(c, tab, data);
    let everywhere = settings.block_autoplay_everywhere;
    let featured = featured_permissions(c, ui, tab, data);
    let mut rows = Vec::new();
    let blocker = data.blocker;
    rows.push(RowSpec {
        id: "site-blocker".to_owned(),
        symbol: "shield.lefthalf.filled",
        title: "Block Ads & Trackers".to_owned(),
        value: model::blocker_label(blocker, tab.live.blocked_requests),
        on: blocker.is_some_and(|b| b.enabled && !b.allowed),
        run: match blocker {
            None => None,
            Some(b) if b.enabled => Some(Run::Msgs(vec![answer(
                &tab.id,
                SiteAnswer::SetBlocking(b.allowed),
            )])),
            Some(_) => Some(Run::Msgs(closing(vec![Msg::SettingsTo(
                SettingsDestination::content_blocking(),
            )]))),
        },
    });
    if crate::content::developer_bar::DEVELOPER_BAR_IN_CORE
        && crate::content::developer_bar::can_choose_developer_mode(url)
        && !tab.profile_id.is_incognito()
    {
        let on = crate::content::developer_bar::developer_mode_shown(c.state, url);
        rows.push(RowSpec {
            id: "site-developer-mode".to_owned(),
            symbol: "hammer",
            title: "Developer Mode".to_owned(),
            value: if on { "On" } else { "Off" }.to_owned(),
            on,
            run: Some(Run::Msgs(
                crate::content::developer_bar::set_developer_mode(c.state, url, !on),
            )),
        });
    }
    if model::adaptive_dark_offered(c.state, tab, c.look.app_dark(c.state)) {
        let on = ardia_state::adaptive_dark::chosen_for(c.state, url);
        rows.push(RowSpec {
            id: "site-adaptive-dark".to_owned(),
            symbol: "circle.lefthalf.filled",
            title: "Adaptive Dark Mode".to_owned(),
            value: if on { "On" } else { "Off" }.to_owned(),
            on,
            run: Some(Run::Msgs(vec![Msg::Site(SiteMsg::ToggleAdaptiveDarkMode(
                tab.id.clone(),
            ))])),
        });
    }
    if engine_choice && switchable {
        let choice = crate::site::menus::EngineChoice::of(c.state, tab);
        rows.push(RowSpec {
            id: "site-engine".to_owned(),
            symbol: ardia_state::engines::engine_symbol(choice.page_engine),
            title: "Opens in".to_owned(),
            value: choice.opens_in(),
            on: choice.rule.is_some(),
            run: Some(menu(SiteMenu::Engine(tab.id.clone()))),
        });
    }
    let auto_pip = model::SiteAutoPip::of(settings.auto_picture_in_picture, data.settings.as_ref());
    if !webkit_page
        && !tab.profile_id.is_incognito()
        && model::SiteAutoPip::offered_by(data.settings.as_ref())
        && (video || auto_pip.site_off)
    {
        let current = auto_pip.current();
        rows.push(RowSpec {
            id: "site-auto-pip".to_owned(),
            symbol: "pip.fill",
            title: "Automatic Picture in Picture".to_owned(),
            value: current.label().to_string(),
            on: current == model::AutoPip::On,
            run: Some(menu(SiteMenu::AutoPip(tab.id.clone()))),
        });
    }
    for permission in
        model::site_permissions_for(webkit_page).filter(|p| featured.contains(&p.kind))
    {
        rows.push(RowSpec {
            id: format!("site-permission:{}", permission.kind),
            symbol: permission.badge,
            title: permission.title.to_owned(),
            value: permission_value_title(permission.kind, data, sound, everywhere).to_owned(),
            on: model::permission_value(permission.kind, data.settings.as_ref(), sound, everywhere)
                == Some(model::SettingValue::Allow),
            run: Some(menu(SiteMenu::Permission {
                tab: tab.id.clone(),
                kind: permission.kind,
            })),
        });
    }
    rows
}

pub fn panel_spec(c: &Chrome, ui: &SiteUi, tab: &Tab, data: &SitePanel) -> PanelSpec {
    PanelSpec {
        actions: actions(c, tab, data),
        extensions: extensions(c, tab),
        manage: closing(vec![
            Msg::Count("extensions_manage_opens_from_site_controls"),
            Msg::command("manageExtensions"),
        ]),
        rows: model::site_origin(&tab.url).map(|_| rows(c, ui, tab, data)),
        level: data
            .security
            .as_ref()
            .map_or(SecurityLevel::None, |s| s.level),
        connection: MenuTarget::Site(SiteMenu::Connection(tab.id.clone())),
        more: MenuTarget::Site(SiteMenu::More(tab.id.clone())),
    }
}

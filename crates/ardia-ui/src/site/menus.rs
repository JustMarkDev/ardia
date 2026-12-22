use ardia_state::TabId;
use ardia_state::commands::Command;
use ardia_state::tabs::Tab;

use crate::msg::Msg;
use crate::popovers::context_menu::{MenuEntry, MenuItem};
use crate::popovers::site_controls::reader_entries;
use crate::primitives::icons::Icon;
use crate::settings::SettingsDestination;
use crate::site::SiteMsg;
use crate::site::controls;
use crate::site::model::{self, ReloadBlocker, SiteAnswer, SiteSound};
use crate::window::chrome::Chrome;

#[derive(Clone, Debug, PartialEq)]
pub enum SiteMenu {
    Permission { tab: TabId, kind: &'static str },
    AddExtension,
    Translate(TabId),
    Engine(TabId),
    AutoPip(TabId),
    Connection(TabId),
    More(TabId),
}

pub fn permission_menu(c: &Chrome, tab: &Tab, kind: &'static str) -> Vec<MenuEntry> {
    let Some(permission) = model::SITE_PERMISSIONS.iter().find(|p| p.kind == kind) else {
        return Vec::new();
    };
    let data = c.host.site_panel(&tab.id);
    let sound = SiteSound {
        site_muted: ardia_state::mute::site_muted(c.state, tab),
        sound_blocked: data
            .settings
            .as_ref()
            .and_then(|s| s.get("sound"))
            .is_some_and(|s| s.value == model::SettingValue::Block),
    };
    let current = model::permission_value(
        kind,
        data.settings.as_ref(),
        sound,
        c.state.settings.block_autoplay_everywhere,
    );
    permission
        .choices
        .iter()
        .map(|value| {
            MenuItem::new(
                format!("site-choice:{kind}:{}", value.as_str()),
                model::choice_title(kind, *value),
            )
            .checked(Some(*value) == current)
            .msg(Msg::Site(SiteMsg::Answer(
                tab.id.clone(),
                SiteAnswer::SetPermission {
                    kind: kind.to_owned(),
                    value: *value,
                },
            )))
            .entry()
        })
        .collect()
}

pub fn auto_pip_menu(c: &Chrome, tab: &Tab) -> Vec<MenuEntry> {
    let data = c.host.site_panel(&tab.id);
    let state = model::SiteAutoPip::of(
        c.state.settings.auto_picture_in_picture,
        data.settings.as_ref(),
    );
    let current = state.current();
    model::AUTO_PIP_CHOICES
        .iter()
        .map(|&choice| {
            let mut item = MenuItem::new(
                format!("site-auto-pip:{}", choice.id()),
                choice.menu_title(),
            )
            .checked(choice == current);
            if let Some(everywhere) = state.everywhere_for(choice) {
                item = item.msg(Msg::Store(ardia_state::Action::UpdateSettings {
                    patch: ardia_state::settings::SettingsPatch::new()
                        .set("autoPictureInPicture", everywhere),
                    from_sync: false,
                }));
            }
            if choice == model::AutoPip::OffEverywhere {
                item = item.msg(Msg::Site(SiteMsg::Answer(
                    tab.id.clone(),
                    SiteAnswer::AutoPipOffEverywhere,
                )));
            }
            if state.blocks_here_before_turning_on(choice) {
                item = item.msg(Msg::Site(SiteMsg::Answer(
                    tab.id.clone(),
                    SiteAnswer::AutoPipOffOnlyHere,
                )));
            }
            if let Some(value) = state.site_value_for(choice) {
                item = item.msg(Msg::Site(SiteMsg::Answer(
                    tab.id.clone(),
                    SiteAnswer::SetPermission {
                        kind: model::AUTO_PIP.to_owned(),
                        value,
                    },
                )));
            }
            item = item.msg(if choice == current {
                Msg::Noop
            } else {
                Msg::Count(choice.count())
            });
            item.entry()
        })
        .collect()
}

pub fn reload_blocker(c: &Chrome, tab: &TabId) -> ReloadBlocker {
    let host = c
        .state
        .tab(tab.as_str())
        .map(|tab| ardia_state::omnibox::url::host_of(&tab.url))
        .unwrap_or_default();
    ReloadBlocker::of(c.host.content_blocker().as_ref(), &host)
}

pub fn blocking_item(tab: &TabId, blocker: ReloadBlocker) -> MenuEntry {
    let item = MenuItem::new("blocking", "Block Ads & Trackers")
        .icon(Icon::Shield)
        .checked(blocker == ReloadBlocker::On)
        .enabled(blocker != ReloadBlocker::Unavailable);
    match blocker {
        ReloadBlocker::Unavailable => item,
        ReloadBlocker::OffInSettings => {
            item.msg(Msg::SettingsTo(SettingsDestination::content_blocking()))
        }
        ReloadBlocker::On | ReloadBlocker::Off => item.msg(Msg::Site(SiteMsg::Answer(
            tab.clone(),
            SiteAnswer::SetBlocking(blocker == ReloadBlocker::Off),
        ))),
    }
    .entry()
}

pub fn add_extension_menu() -> Vec<MenuEntry> {
    vec![
        MenuItem::new("manage", "Manage Extensions…")
            .icon(Icon::PuzzleExtension)
            .msg(Msg::CloseOverlays)
            .msg(Msg::command("manageExtensions"))
            .entry(),
        MenuItem::new("add", "Add Extension…")
            .icon(Icon::Plus)
            .msg(Msg::CloseOverlays)
            .msg(Msg::command("addExtension"))
            .entry(),
    ]
}

pub fn site_menu(c: &Chrome, menu: &SiteMenu) -> Option<Vec<MenuEntry>> {
    match menu {
        SiteMenu::Permission { tab, kind } => {
            let tab = c.state.tab(tab.as_str())?;
            Some(permission_menu(c, tab, kind))
        }
        SiteMenu::AddExtension => Some(add_extension_menu()),
        SiteMenu::Engine(tab) => {
            let tab = c.state.tab(tab.as_str())?;
            Some(engine_menu(c, tab))
        }
        SiteMenu::Translate(tab) => {
            let tab = c.state.tab(tab.as_str())?;
            Some(translate_menu(c, tab))
        }
        SiteMenu::AutoPip(tab) => {
            let tab = c.state.tab(tab.as_str())?;
            Some(auto_pip_menu(c, tab))
        }
        SiteMenu::Connection(tab) => {
            let tab = c.state.tab(tab.as_str())?;
            Some(connection_menu(c, tab))
        }
        SiteMenu::More(tab) => {
            let tab = c.state.tab(tab.as_str())?;
            Some(more_menu(c, tab))
        }
    }
}

pub fn connection_menu(c: &Chrome, tab: &Tab) -> Vec<MenuEntry> {
    let data = c.host.site_panel(&tab.id);
    let (title, detail) = controls::connection_copy(data.security.as_ref());
    let mut entries = vec![MenuEntry::Header(title.into())];
    if let Some(detail) = detail {
        entries.push(MenuEntry::Header(detail.into()));
    }
    if let Some(security) = data.security.as_ref()
        && let Some(cert) = security.certificate.as_ref()
    {
        let rows = controls::certificate_rows(cert, security.protocol.as_deref())
            .into_iter()
            .map(|(key, value)| MenuEntry::Header(format!("{key}: {value}").into()))
            .collect();
        entries.push(MenuEntry::Separator);
        entries.push(
            MenuEntry::submenu("site-certificate", "Certificate", None, rows).symbol("lock.doc"),
        );
    }
    entries
}

pub fn more_menu(c: &Chrome, tab: &Tab) -> Vec<MenuEntry> {
    use ardia_state::engines;
    use ardia_state::model::PageEngine;
    let data = c.host.site_panel(&tab.id);
    let origin = model::site_origin(&tab.url);
    let (_, video) = controls::video_state(c, tab, &data);
    let cast_tile = !video && origin.is_some();
    let engine_choice = c.host.offers_engine_choice();
    let page_engine = engines::tab_engine(c.state, tab.id.as_str());
    let webkit_page = engine_choice && page_engine == PageEngine::Webkit;
    let switchable = engines::switchable_engine(&c.state.settings, &tab.url);
    let close_then = |msgs: Vec<Msg>| {
        let mut all = vec![Msg::CloseOverlays];
        all.extend(msgs);
        all
    };
    let with = |item: MenuItem, msgs: Vec<Msg>| msgs.into_iter().fold(item, MenuItem::msg).entry();
    let zoom = |key: &'static str, title: &'static str, step: i32| {
        with(
            MenuItem::new(key, title),
            vec![Msg::Zoom {
                tab: tab.id.clone(),
                step,
            }],
        )
    };
    let mut page = vec![
        MenuEntry::submenu(
            "site-zoom",
            "Zoom",
            None,
            vec![
                MenuEntry::Header(model::zoom_percent(tab.zoom).into()),
                zoom("site-zoom-in", "Zoom In", 1),
                zoom("site-zoom-out", "Zoom Out", -1),
                zoom("site-zoom-reset", "Actual Size", 0),
            ],
        )
        .symbol("plus.magnifyingglass"),
    ];
    if origin.is_some() && !cast_tile && Command::Cast.refusal().is_none() {
        page.push(with(
            MenuItem::new("site-cast-row", "Cast…").symbol("tv.and.mediabox"),
            close_then(vec![Msg::Cast(crate::host::CastCommand::Show(
                tab.id.clone(),
            ))]),
        ));
    }
    if engine_choice && origin.is_some() && switchable {
        let other = engines::other_engine(page_engine);
        page.push(with(
            MenuItem::new(
                "site-other-engine",
                format!("Open Page in {}", engines::engine_name(other)),
            )
            .symbol(engines::engine_symbol(other)),
            close_then(vec![Msg::Site(SiteMsg::TogglePageEngine(tab.id.clone()))]),
        ));
    }
    if origin.is_some() && page_engine == PageEngine::Chromium && !tab.profile_id.is_incognito() {
        page.push(with(
            MenuItem::new("site-install-app", "Install Page as App…")
                .symbol("square.and.arrow.down.on.square"),
            close_then(vec![Msg::Command(
                format!("installPageAsApp:{}", tab.id).into(),
            )]),
        ));
    }
    let mut site = Vec::new();
    let mut settings = Vec::new();
    let mut clear = Vec::new();
    if let Some(origin) = origin {
        site.extend(reader_entries(c, tab));
        let view = &data.translate;
        if view.available && (view.source.is_some() || view.translated || view.never) {
            site.extend(translate_menu_entries(
                &tab.id,
                view,
                c.host.translate_languages(&tab.id),
                tab.profile_id.is_incognito(),
            ));
        }
        let featured = controls::menu_featured_permissions(c, tab, &data);
        for permission in
            model::site_permissions_for(webkit_page).filter(|p| !featured.contains(&p.kind))
        {
            site.push(
                MenuEntry::submenu(
                    format!("site-other:{}", permission.kind),
                    permission.title,
                    None,
                    permission_menu(c, tab, permission.kind),
                )
                .symbol(permission.icon),
            );
        }
        if page_engine == PageEngine::Chromium {
            settings.push(with(
                MenuItem::new("site-settings", "Site Settings…").symbol("slider.horizontal.3"),
                close_then(vec![
                    Msg::Count("site_settings_opens_from_site_controls"),
                    Msg::SettingsTo(SettingsDestination::site(tab.profile_id.clone(), origin)),
                ]),
            ));
        }
        settings.extend(unread_entry(c, tab));
        clear.push(with(
            MenuItem::new("site-clear", "Clear Cookies and Site Data…").symbol("trash"),
            vec![Msg::Site(SiteMsg::Answer(
                tab.id.clone(),
                SiteAnswer::ClearData,
            ))],
        ));
        clear.extend(
            data.cleared
                .clone()
                .map(|note| MenuEntry::Header(note.into())),
        );
    }
    crate::popovers::context_menu::sections(vec![page, site, settings, clear])
}

fn unread_entry(c: &Chrome, tab: &Tab) -> Option<MenuEntry> {
    use crate::popovers::tab_menu_extras::{can_choose_site_unread, unread_site_hidden};
    use ardia_state::Action;
    use ardia_state::settings::SettingsPatch;
    if !can_choose_site_unread(tab) {
        return None;
    }
    let settings = &c.state.settings;
    let update = |patch: SettingsPatch| {
        Msg::Store(Action::UpdateSettings {
            patch,
            from_sync: false,
        })
    };
    if !settings.show_unread_counts {
        return Some(
            MenuItem::new("site-unread-all", "Show Unread Counts on All Sites")
                .symbol("app.badge")
                .msg(update(
                    SettingsPatch::new().set("showUnreadCounts", serde_json::Value::Bool(true)),
                ))
                .entry(),
        );
    }
    let host = ardia_state::omnibox::url::host_of(&tab.url);
    let hidden = unread_site_hidden(settings, &tab.url);
    let mut sites = settings.unread_hidden_sites.clone();
    sites.retain(|site| *site != host);
    if !hidden {
        sites.push(host);
    }
    Some(
        MenuItem::new("site-unread", "Show Unread Count")
            .symbol("app.badge")
            .checked(!hidden)
            .msg(update(SettingsPatch::new().set(
                "unreadHiddenSites",
                serde_json::to_value(sites).unwrap_or_default(),
            )))
            .entry(),
    )
}

fn language_items(tab: &TabId, languages: Vec<model::TranslateLanguage>) -> Vec<MenuEntry> {
    languages
        .into_iter()
        .map(|language| {
            MenuItem::new(format!("translate-language:{}", language.id), language.name)
                .checked(language.current)
                .msg(Msg::Site(SiteMsg::Answer(
                    tab.clone(),
                    SiteAnswer::TranslateTo(language.id),
                )))
                .entry()
        })
        .collect()
}

pub fn translate_menu(c: &Chrome, tab: &Tab) -> Vec<MenuEntry> {
    translate_menu_entries(
        &tab.id,
        &c.host.translate_view(&tab.id),
        c.host.translate_languages(&tab.id),
        tab.profile_id.is_incognito(),
    )
}

pub fn translate_menu_entries(
    tab: &TabId,
    view: &model::TranslateView,
    languages: Vec<model::TranslateLanguage>,
    incognito: bool,
) -> Vec<MenuEntry> {
    let answer = |answer: SiteAnswer| Msg::Site(SiteMsg::Answer(tab.clone(), answer));
    let first = if view.translated {
        MenuItem::new("original", "Show Original")
            .icon(Icon::Undo)
            .msg(answer(SiteAnswer::ShowOriginal))
            .entry()
    } else {
        MenuItem::new("translate", format!("Translate to {}", view.target_name))
            .icon(Icon::Globe)
            .msg(answer(SiteAnswer::Translate))
            .entry()
    };
    let languages = language_items(tab, languages);
    let mut lead = vec![first];
    if !languages.is_empty() {
        lead.push(MenuEntry::submenu(
            "choose",
            "Choose Another Language",
            Some(Icon::Globe),
            languages,
        ));
    }
    let never = (!incognito).then(|| {
        MenuItem::new("never", "Never Translate This Site")
            .checked(view.never)
            .msg(answer(SiteAnswer::NeverTranslate(!view.never)))
            .entry()
    });
    crate::popovers::context_menu::sections(vec![lead, never.into_iter().collect()])
}

pub struct EngineChoice {
    pub page_engine: ardia_state::model::PageEngine,
    pub rule: Option<ardia_state::model::PageEngine>,
    pub recommended: ardia_state::model::PageEngine,
    pub streaming: bool,
    pub private: bool,
}

impl EngineChoice {
    pub fn of(state: &ardia_state::BrowserState, tab: &Tab) -> Self {
        use ardia_state::engines;
        let settings = &state.settings;
        let rules = engines::site_rules(settings, &tab.url);
        EngineChoice {
            page_engine: engines::tab_engine(state, tab.id.as_str()),
            rule: rules.exact,
            recommended: rules.recommended(settings, &tab.url),
            streaming: rules.inherited.is_none()
                && engines::built_in_engine(settings, &tab.url).is_some(),
            private: tab.profile_id.is_incognito(),
        }
    }

    pub fn recommended_title(&self) -> String {
        let name = ardia_state::engines::engine_name(self.recommended);
        if self.streaming {
            format!("Recommended ({name})")
        } else {
            format!("Default ({name})")
        }
    }

    pub fn opens_in(&self) -> String {
        use ardia_state::engines::engine_name;
        if self.private {
            engine_name(self.page_engine).to_owned()
        } else if let Some(rule) = self.rule {
            engine_name(rule).to_owned()
        } else {
            self.recommended_title()
        }
    }

    pub fn checked(&self, engine: ardia_state::model::PageEngine) -> bool {
        if self.private {
            self.page_engine == engine
        } else {
            self.rule == Some(engine)
        }
    }
}

pub fn engine_menu(c: &Chrome, tab: &Tab) -> Vec<MenuEntry> {
    use ardia_state::model::PageEngine;
    let choice = EngineChoice::of(c.state, tab);
    let mut entries = Vec::new();
    if !choice.private {
        entries.push(
            MenuItem::new("site-engine:default", choice.recommended_title())
                .checked(choice.rule.is_none())
                .msg(Msg::CloseOverlays)
                .msg(Msg::Site(SiteMsg::OpenIn(tab.id.clone(), None)))
                .entry(),
        );
        entries.push(MenuEntry::Separator);
    }
    for (id, engine) in [
        ("site-engine:chromium", PageEngine::Chromium),
        ("site-engine:webkit", PageEngine::Webkit),
    ] {
        entries.push(
            MenuItem::new(id, ardia_state::engines::engine_name(engine))
                .checked(choice.checked(engine))
                .msg(Msg::CloseOverlays)
                .msg(Msg::Site(SiteMsg::OpenIn(tab.id.clone(), Some(engine))))
                .entry(),
        );
    }
    entries
}

pub fn engine_titles(state: &ardia_state::BrowserState, tab: &Tab) -> Vec<(String, bool)> {
    use ardia_state::model::PageEngine;
    let choice = EngineChoice::of(state, tab);
    let mut titles = Vec::new();
    if !choice.private {
        titles.push((choice.recommended_title(), choice.rule.is_none()));
    }
    for engine in [PageEngine::Chromium, PageEngine::Webkit] {
        titles.push((
            ardia_state::engines::engine_name(engine).to_owned(),
            choice.checked(engine),
        ));
    }
    titles
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::popovers::context_menu::titles;

    #[test]
    fn translate_menu_matches_the_old_button_menu() {
        let tab = TabId::new("t");
        let view = model::TranslateView {
            available: true,
            target_name: "English".into(),
            ..model::TranslateView::default()
        };
        let languages = vec![model::TranslateLanguage {
            id: "de".into(),
            name: "German".into(),
            current: false,
        }];
        let entries = translate_menu_entries(&tab, &view, languages.clone(), false);
        assert_eq!(
            titles(&entries),
            vec![
                "Translate to English",
                "Choose Another Language",
                "-",
                "Never Translate This Site"
            ]
        );
        let translated = model::TranslateView {
            translated: true,
            ..view
        };
        let entries = translate_menu_entries(&tab, &translated, Vec::new(), true);
        assert_eq!(titles(&entries), vec!["Show Original"]);
        let MenuEntry::Item(item) = &language_items(&tab, languages)[0] else {
            panic!("a language row");
        };
        assert_eq!(
            item.msgs,
            vec![Msg::Site(SiteMsg::Answer(
                tab,
                SiteAnswer::TranslateTo("de".into())
            ))]
        );
    }
}

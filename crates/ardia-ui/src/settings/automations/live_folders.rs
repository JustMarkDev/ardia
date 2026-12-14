use ardia_state::ProfileId;
use ardia_state::live::{LiveAccount, LiveCommand, LiveFolder, LiveFolderKind, LiveSourceId};
use ardia_state::{Action, WindowId};
use gpui::{AnyElement, IntoElement, ParentElement, SharedString, Styled, div, prelude::*};

use crate::primitives::controls::{ButtonKind, PushButton, Toggle};
use crate::scale::px;
use crate::settings::SettingsWindowView;
use crate::settings::panes::Block;

use super::parts::{RowSpec, block, command, group, section_header};

pub const ACCOUNTS: [LiveSourceId; 5] = [
    LiveSourceId::Github,
    LiveSourceId::Bitbucket,
    LiveSourceId::Notion,
    LiveSourceId::Confluence,
    LiveSourceId::Gdrive,
];

pub const PR_OPTIONS: [(&str, &str, &str); 2] = [
    (
        "groupStacks",
        "Group stacked pull requests",
        "Pull requests based on each other's branches sit together under one row.",
    ),
    (
        "showCompleted",
        "Show completed pull requests",
        "Merged, closed and reviewed pull requests stay listed for a day under Completed.",
    ),
];

pub fn source_of(key: &str) -> Option<LiveSourceId> {
    ACCOUNTS.into_iter().find(|source| source.key() == key)
}

pub fn connected_as(source: LiveSourceId, account: &LiveAccount) -> String {
    match account.name.as_deref() {
        Some(name) if !name.is_empty() && name != account.login => match source {
            LiveSourceId::Github | LiveSourceId::Gdrive => format!("{name} ({})", account.login),
            _ => name.to_owned(),
        },
        _ => account.login.clone(),
    }
}

pub fn folder_line(view: &SettingsWindowView, folder: &LiveFolder) -> String {
    let profile = view
        .state
        .profile(&folder.profile_id)
        .map_or_else(|| crate::i18n::t("Profile").to_owned(), |p| p.name.clone());
    let sources: Vec<&str> = folder.sources.iter().map(|s| s.name()).collect();
    format!(
        "{profile} \u{b7} {} \u{b7} {}",
        sources.join(", "),
        view.host.live_status_text(&folder.id)
    )
}

pub fn refresh(view: &SettingsWindowView, folder: &str) {
    view.host.live_command(LiveCommand::Refresh {
        folder: folder.to_owned(),
        manual: true,
    });
}

pub fn delete(view: &SettingsWindowView, folder: &str) {
    view.host.live_command(LiveCommand::RemoveFolder {
        folder: folder.to_owned(),
    });
}

pub fn set_option(view: &SettingsWindowView, argument: &str) {
    let mut parts = argument.rsplitn(3, '=');
    let (Some(on), Some(option), Some(folder)) = (parts.next(), parts.next(), parts.next()) else {
        return;
    };
    let on = on == "true";
    let (group_stacks, show_completed) = match option {
        "groupStacks" => (Some(on), None),
        "showCompleted" => (None, Some(on)),
        _ => return,
    };
    view.host.live_command(LiveCommand::SetOptions {
        folder: folder.to_owned(),
        group_stacks,
        show_completed,
        filters: None,
        sources: None,
    });
}

pub fn disconnect(view: &SettingsWindowView, source: &str) {
    if let Some(source) = source_of(source) {
        view.host.live_command(LiveCommand::Disconnect { source });
    }
}

pub fn set_github_session(view: &SettingsWindowView, argument: &str) {
    view.host.live_command(LiveCommand::SetGithubSession {
        on: argument == "true",
    });
}

pub fn settings_profile(view: &SettingsWindowView) -> ProfileId {
    let state = &view.state;
    let fallback = || {
        state
            .main_window_for(None)
            .and_then(|w| state.window(w.as_str()))
            .map(|w| w.profile_id.clone())
    };
    crate::settings::panes::selected_profile(view)
        .or_else(fallback)
        .unwrap_or_else(|| state.last_active_profile())
}

pub fn sign_in_github(
    view: &SettingsWindowView,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<SettingsWindowView>,
) {
    let profile = settings_profile(view);
    let Some(window_id) = view
        .state
        .main_window_for(Some(&profile))
        .or_else(|| view.state.main_window_for(None))
        .map(WindowId::new)
    else {
        return;
    };
    let live = view.host.live();
    let connected = live
        .as_ref()
        .is_some_and(|l| l.accounts.contains_key(&LiveSourceId::Github));
    if connected
        || matches!(
            live.and_then(|l| l.github_sessions.get(profile.as_str()).cloned()),
            Some(ardia_state::live::GithubSessionStatus::SignedIn { .. })
        )
    {
        return;
    }
    view.emit.defer(
        crate::live::github_login_tab(&window_id, profile.as_str()),
        window,
        cx,
    );
    view.host.dispatch(Action::FocusWindow {
        window: window_id.clone(),
    });
    if let Some(handle) = crate::window::WindowRegistry::get(&window_id, cx) {
        let _ = handle.update(cx, |_, window, _| window.activate_window());
    }
}

pub fn check_github_session(view: &SettingsWindowView) {
    let profile = settings_profile(view);
    view.host.live_command(LiveCommand::CheckGithubSession {
        profile: profile.as_str().to_owned(),
    });
}

pub fn source_icon(view: &SettingsWindowView, source: LiveSourceId, side: f32) -> AnyElement {
    let p = view.look.p;
    let site = source.site();
    let profile = view
        .state
        .profile_order
        .first()
        .cloned()
        .unwrap_or_else(|| ProfileId::from("default".to_owned()));
    let found = crate::primitives::site_icons::site_icon(site)
        .is_none()
        .then(|| view.host.page_favicon(&profile, site))
        .flatten();
    match found {
        Some(image) => gpui::img(image)
            .size(px(side))
            .rounded(px(crate::primitives::favicon::favicon_radius(side)))
            .into_any_element(),
        None => crate::primitives::favicon::render_favicon(
            &crate::primitives::favicon::favicon_of(site, None, None, source.name()),
            side,
            &p,
        ),
    }
}

fn folder_group(view: &SettingsWindowView, folder: &LiveFolder) -> AnyElement {
    let p = view.look.p;
    let id = folder.id.clone();
    let mut rows = vec![
        RowSpec::new(SharedString::from(format!("live-folder:{id}")))
            .title(folder.name.clone())
            .description(Some(folder_line(view, folder)))
            .control(
                div()
                    .debug_selector({
                        let id = id.clone();
                        move || format!("live-refresh:{id}")
                    })
                    .child(
                        PushButton::new(
                            SharedString::from(format!("live-refresh:{id}")),
                            "Refresh",
                            &p,
                        )
                        .on_click(view.emit.click(command("refresh", &id))),
                    ),
            )
            .control(
                div()
                    .debug_selector({
                        let id = id.clone();
                        move || format!("live-delete:{id}")
                    })
                    .child(
                        PushButton::new(
                            SharedString::from(format!("live-delete:{id}")),
                            "Delete",
                            &p,
                        )
                        .kind(ButtonKind::Destructive)
                        .on_click(view.emit.click(command("deleteFolder", &id))),
                    ),
            )
            .render(view),
    ];
    if folder.kind == LiveFolderKind::PullRequests {
        for (key, title, description) in PR_OPTIONS {
            let on = if key == "groupStacks" {
                folder.group_stacks
            } else {
                folder.show_completed
            };
            let emit = view.emit.clone();
            let folder_id = id.clone();
            rows.push(
                RowSpec::new(SharedString::from(format!("live-option:{id}:{key}")))
                    .title(crate::i18n::t(title))
                    .description(Some(crate::i18n::t(description)))
                    .control(
                        div()
                            .debug_selector({
                                let id = id.clone();
                                move || format!("toggle:{id}:{key}")
                            })
                            .child(
                                Toggle::new(
                                    SharedString::from(format!("toggle:{id}:{key}")),
                                    on,
                                    &p,
                                )
                                .label(title)
                                .native(true)
                                .on_toggle(
                                    move |on, window, cx| {
                                        emit.send(
                                            command(
                                                "folderOption",
                                                &format!("{folder_id}={key}={on}"),
                                            ),
                                            window,
                                            cx,
                                        )
                                    },
                                ),
                            ),
                    )
                    .render(view),
            );
        }
    }
    group(&p, rows)
}

fn github_token_button(view: &SettingsWindowView) -> AnyElement {
    let p = view.look.p;
    div()
        .debug_selector(move || "account:github-token".to_owned())
        .child(
            PushButton::new(
                SharedString::from("account:github-token"),
                "Use Token\u{2026}",
                &p,
            )
            .on_click(
                view.emit
                    .click(command("connect", LiveSourceId::Github.key())),
            ),
        )
        .into_any_element()
}

fn github_controls(
    view: &SettingsWindowView,
    session_off: bool,
    primary: AnyElement,
) -> AnyElement {
    if !session_off {
        return primary;
    }
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(github_token_button(view))
        .child(primary)
        .into_any_element()
}

fn github_session_row(view: &SettingsWindowView) -> AnyElement {
    let p = view.look.p;
    let live = view.host.live();
    let status = live.as_ref().and_then(|l| {
        let profile = settings_profile(view);
        l.github_sessions.get(profile.as_str()).cloned()
    });
    let session_off = live.as_ref().is_some_and(|l| l.github_session_off);
    match status {
        Some(ardia_state::live::GithubSessionStatus::SignedIn { login }) => {
            let emit = view.emit.clone();
            let toggle = div()
                .debug_selector(move || "account:github".to_owned())
                .child(
                    Toggle::new(SharedString::from("account:github"), !session_off, &p)
                        .label(LiveSourceId::Github.name())
                        .native(true)
                        .on_toggle(move |on, window, cx| {
                            emit.send(
                                command("githubSession", if on { "true" } else { "false" }),
                                window,
                                cx,
                            )
                        }),
                )
                .into_any_element();
            RowSpec::new(SharedString::from("setting:automations.github"))
                .anchor("automations.github")
                .icon(source_icon(view, LiveSourceId::Github, 18.))
                .title(LiveSourceId::Github.name())
                .description(Some(crate::i18n::tf(
                    "Signed in on github.com as {login}",
                    &[("login", &login)],
                )))
                .control(github_controls(view, session_off, toggle))
                .render(view)
        }
        Some(ardia_state::live::GithubSessionStatus::SignedOut) => {
            let sign_in = div()
                .debug_selector(move || "account:github".to_owned())
                .child(
                    PushButton::new(SharedString::from("account:github"), "Sign In\u{2026}", &p)
                        .on_click(view.emit.click(command("githubSignIn", ""))),
                )
                .into_any_element();
            RowSpec::new(SharedString::from("setting:automations.github"))
                .anchor("automations.github")
                .icon(source_icon(view, LiveSourceId::Github, 18.))
                .title(LiveSourceId::Github.name())
                .description(Some(crate::i18n::t(
                    "Sign in on github.com to see your pull requests.",
                )))
                .control(github_controls(view, session_off, sign_in))
                .render(view)
        }
        Some(ardia_state::live::GithubSessionStatus::CheckFailed { message }) => {
            let description = if message.is_empty() {
                crate::i18n::t("Couldn't check github.com sign-in.").to_owned()
            } else {
                message
            };
            let retry = div()
                .debug_selector(move || "account:github".to_owned())
                .child(
                    PushButton::new(SharedString::from("account:github"), "Try Again", &p)
                        .on_click(view.emit.click(command("githubCheck", ""))),
                )
                .into_any_element();
            RowSpec::new(SharedString::from("setting:automations.github"))
                .anchor("automations.github")
                .icon(source_icon(view, LiveSourceId::Github, 18.))
                .title(LiveSourceId::Github.name())
                .description(Some(description))
                .control(github_controls(view, session_off, retry))
                .render(view)
        }
        None => {
            let row = RowSpec::new(SharedString::from("setting:automations.github"))
                .anchor("automations.github")
                .icon(source_icon(view, LiveSourceId::Github, 18.))
                .title(LiveSourceId::Github.name())
                .description(Some(crate::i18n::t("Checking github.com\u{2026}")));
            if session_off {
                row.control(github_token_button(view)).render(view)
            } else {
                row.render(view)
            }
        }
    }
}

fn account_row(
    view: &SettingsWindowView,
    source: LiveSourceId,
    account: Option<&LiveAccount>,
) -> AnyElement {
    let p = view.look.p;
    let key = source.key();
    let anchor: &'static str = match source {
        LiveSourceId::Github => "automations.github",
        LiveSourceId::Bitbucket => "automations.bitbucket",
        LiveSourceId::Notion => "automations.notion",
        LiveSourceId::Confluence => "automations.confluence",
        LiveSourceId::Gdrive => "automations.gdrive",
    };
    if source == LiveSourceId::Github && account.is_none() {
        return github_session_row(view);
    }
    let button = match account {
        Some(_) => PushButton::new(
            SharedString::from(format!("account:{key}")),
            "Disconnect",
            &p,
        )
        .on_click(view.emit.click(command("disconnect", key))),
        None => PushButton::new(
            SharedString::from(format!("account:{key}")),
            "Connect\u{2026}",
            &p,
        )
        .on_click(view.emit.click(command("connect", key))),
    };
    RowSpec::new(SharedString::from(format!("setting:{anchor}")))
        .anchor(anchor)
        .icon(source_icon(view, source, 18.))
        .title(source.name())
        .description(account.map(|a| {
            crate::i18n::tf(
                "Connected as {account}",
                &[("account", &connected_as(source, a))],
            )
        }))
        .control(
            div()
                .debug_selector(move || format!("account:{key}"))
                .child(button),
        )
        .render(view)
}

pub fn blocks(view: &SettingsWindowView) -> Vec<Block> {
    let p = view.look.p;
    let live = view.host.live();
    let folders: Vec<LiveFolder> = live
        .as_ref()
        .map(|l| {
            l.folder_order
                .iter()
                .filter_map(|id| l.folders.get(id).cloned())
                .collect()
        })
        .unwrap_or_default();
    let folders_element = if folders.is_empty() {
        group(
            &p,
            vec![
                RowSpec::new("live-folders-none")
                    .title(crate::i18n::t("No live folders yet"))
                    .render(view),
            ],
        )
    } else {
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .children(folders.iter().map(|folder| folder_group(view, folder)))
            .into_any_element()
    };
    let accounts = ACCOUNTS
        .iter()
        .map(|source| {
            account_row(
                view,
                *source,
                live.as_ref().and_then(|l| l.accounts.get(source)),
            )
        })
        .collect();
    vec![
        block(
            vec!["automations.liveFolders"],
            section_header(
                view,
                Some("automations.liveFolders"),
                "Live folders",
                Some("Right-click the sidebar and choose New Live Folder."),
            ),
        ),
        block(vec![], folders_element),
        block(
            vec![],
            section_header(
                view,
                None,
                "Connected accounts",
                Some("Live folders read from these accounts."),
            ),
        ),
        block(
            vec![
                "automations.github",
                "automations.bitbucket",
                "automations.notion",
                "automations.confluence",
                "automations.gdrive",
            ],
            group(&p, accounts),
        ),
    ]
}

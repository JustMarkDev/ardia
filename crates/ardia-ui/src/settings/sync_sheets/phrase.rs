use super::*;
use crate::primitives::text_input::multiline_text_field;
use crate::sync_api::{
    RemoteProfile, WORDS, joined_message, phrase_problem_text, phrase_word_count,
    remote_profile_description,
};
use ardia_state::ProfileId;
use ardia_theme::ProfileColor;

pub fn phrase_folder_ready(change: PhraseChange, info: Option<&FolderInfo>) -> bool {
    phrase_folder_ready_on(PLATFORM, change, info)
}

pub fn phrase_folder_ready_on(
    platform: Platform,
    change: PhraseChange,
    info: Option<&FolderInfo>,
) -> bool {
    info.is_some_and(|info| match change {
        PhraseChange::None => !info.path.trim().is_empty(),
        PhraseChange::PickThenEnter | PhraseChange::ChooseThenReenter => {
            !needs_folder_on(platform, Some(info))
        }
    })
}

pub const NO_FOLDER_LABEL: &str = "No sync folder chosen";

pub const NO_SAVED_FOLDER_LABEL: &str = "No saved sync folder. Stop syncing, then set it up again.";

pub fn phrase_folder_placeholder(change: PhraseChange) -> &'static str {
    match change {
        PhraseChange::None => NO_SAVED_FOLDER_LABEL,
        PhraseChange::PickThenEnter | PhraseChange::ChooseThenReenter => NO_FOLDER_LABEL,
    }
}

pub fn locked_phrase_folder(info: Option<FolderInfo>, saved: Option<String>) -> Option<FolderInfo> {
    let saved = saved.filter(|path| !path.trim().is_empty())?;
    Some(
        info.filter(|info| info.path == saved)
            .unwrap_or_else(|| FolderInfo {
                path: saved,
                ..FolderInfo::default()
            }),
    )
}

pub(super) fn enter_phrase(
    view: &mut SettingsWindowView,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) {
    let info = info_of(&view.sync_status, &view.sync);
    open(
        view,
        SyncSheet::Phrase {
            folder: info,
            change: PhraseChange::ChooseThenReenter,
            busy: false,
            error: None,
        },
        window,
        cx,
    );
}

pub(super) fn submit_phrase(view: &mut SettingsWindowView, cx: &mut Context<SettingsWindowView>) {
    let Some(SyncSheet::Phrase {
        folder: Some(folder),
        change,
        busy: false,
        ..
    }) = view.sync.sheet.clone()
    else {
        return;
    };
    if !phrase_folder_ready(change, Some(&folder)) {
        return;
    }
    let Some(input) = view.sync.phrase_input.clone() else {
        return;
    };
    let text = input.read(cx).text().to_owned();
    if phrase_word_count(&text) != WORDS {
        return;
    }
    if let Some(SyncSheet::Phrase { busy, error, .. }) = view.sync.sheet.as_mut() {
        *busy = true;
        *error = None;
    }
    let joining = !view.sync_status.enabled;
    ask(
        view,
        SyncAction::EnterPhrase {
            folder: folder.path,
            phrase: PhraseText(text),
        },
        cx,
        move |view, answer, cx| {
            let problem = match answer {
                SyncAnswer::Phrase(Ok(())) | SyncAnswer::Done => None,
                SyncAnswer::Phrase(Err(problem)) => {
                    Some(phrase_problem_text(&problem, SECRET_STORE))
                }
                SyncAnswer::Failed(problem) => Some(problem),
                _ => None,
            };
            match problem {
                Some(message) => {
                    if let Some(SyncSheet::Phrase { busy, error, .. }) = view.sync.sheet.as_mut() {
                        *busy = false;
                        *error = Some(message);
                    }
                }
                None => {
                    if let Some(input) = view.sync.phrase_input.clone() {
                        input.update(cx, |input, cx| input.set_text("", false, cx));
                    }
                    view.sync.sheet = if joining {
                        Some(SyncSheet::Joined)
                    } else {
                        None
                    };
                    view.sync.seen = None;
                    refresh(view, cx);
                }
            }
        },
    );
}

pub fn word_counter(count: usize) -> String {
    if count > WORDS {
        "too many words".to_owned()
    } else {
        format!("{count}/{WORDS} words")
    }
}

pub const PHRASE_FIELD_DROP: f32 = 1.0;
pub const PHRASE_COUNT_LIFT: f32 = 2.5;
pub const PHRASE_FOLDER_LIFT: f32 = 5.0;
pub const PHRASE_ACTIONS_LIFT: f32 = 1.5;

pub(super) fn phrase_sheet(
    view: &SettingsWindowView,
    folder: Option<FolderInfo>,
    change: PhraseChange,
    busy: bool,
    error: Option<String>,
    cx: &gpui::App,
) -> AnyElement {
    let p = view.look.p;
    let text = view
        .sync
        .phrase_input
        .as_ref()
        .map(|i| i.read(cx).text().to_owned())
        .unwrap_or_default();
    let count = phrase_word_count(&text);
    let field = view.sync.phrase_input.clone().map(|input| {
        div()
            .debug_selector(|| "sync-phrase-field".into())
            .mt(px(space::L + PHRASE_FIELD_DROP))
            .font_family(crate::look::mono_font())
            .child(multiline_text_field(&input, &p, error.is_some()))
    });
    let foot = div()
        .mt(px(space::S - PHRASE_COUNT_LIFT))
        .flex()
        .child(
            div()
                .debug_selector(|| "sync-phrase-error".into())
                .flex_1()
                .min_w_0()
                .text_size(px(type_size::caption()))
                .line_height(px(line_height::caption()))
                .text_color(if error.is_some() {
                    p.destructive
                } else {
                    p.text_secondary
                })
                .child(SharedString::from(error.unwrap_or_default())),
        )
        .child(
            div()
                .debug_selector(|| "sync-phrase-count".into())
                .text_size(px(type_size::caption()))
                .text_color(if count > WORDS {
                    p.destructive
                } else {
                    p.text_tertiary
                })
                .child(SharedString::from(word_counter(count))),
        );
    let chosen = folder
        .as_ref()
        .filter(|info| phrase_folder_ready(change, Some(info)));
    let folder_label = chosen.map(label_of);
    let folder_row = div()
        .debug_selector(|| "sync-phrase-folder".into())
        .mt(px(space::ML - PHRASE_FOLDER_LIFT))
        .mb(px(-PHRASE_ACTIONS_LIFT))
        .flex()
        .items_center()
        .gap(px(space::S))
        .child(
            div()
                .flex_none()
                .size(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .child(symbol_icon("folder", Icon::Folder, 11., p.text_secondary)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(type_size::caption()))
                .text_color(p.text_secondary)
                .when(
                    folder_label.is_none() && change == PhraseChange::None,
                    |this| this.debug_selector(|| "sync-phrase-no-saved-folder".into()),
                )
                .child(SharedString::from(folder_label.clone().unwrap_or_else(
                    || phrase_folder_placeholder(change).to_owned(),
                ))),
        )
        .when(change != PhraseChange::None, |this| {
            this.child(button(
                view,
                "sync-phrase-change",
                if folder_label.is_some() {
                    "Change…"
                } else {
                    "Choose…"
                },
                ButtonKind::Link,
                false,
                cmd("phraseChange"),
            ))
        });
    Dialog::sheet("sync-phrase-sheet", SheetSize::M, &p)
        .on_dismiss(view.emit.dismiss(command("close")))
        .child(sheet_title(
            "Connect with Recovery Phrase",
            Some("Enter your 24-word recovery phrase to sync with another device.".into()),
            None,
            &p,
        ))
        .children(field)
        .child(foot)
        .child(folder_row)
        .child(dialog_actions(
            None,
            None,
            [
                button(
                    view,
                    "sync-phrase-cancel",
                    "Cancel",
                    ButtonKind::Plain,
                    false,
                    cmd("close"),
                ),
                button(
                    view,
                    "sync-phrase-connect",
                    if busy { "Connecting…" } else { "Connect" },
                    ButtonKind::Primary,
                    busy || count != WORDS || chosen.is_none(),
                    cmd("phraseConnect"),
                ),
            ],
            &p,
        ))
        .into_any_element()
}

pub fn remote_profile_row(view: &SettingsWindowView, profile: &RemoteProfile) -> AnyElement {
    let p = view.look.p;
    let mut shown = Profile::new(
        ProfileId::new(profile.sync_id.as_str()),
        &profile.name,
        ProfileColor::from_key(&profile.color).unwrap_or(ProfileColor::Plum),
        Default::default(),
    );
    shown.icon = profile.icon.clone();
    let id = profile.sync_id.clone();
    row(
        &p,
        Some(crate::profiles::profile_badge(
            view.host.as_ref(),
            &shown,
            24.,
        )),
        Some(profile.name.clone()),
        Some(remote_profile_description(profile)),
        vec![
            div()
                .flex()
                .gap(px(space::S))
                .child(button(
                    view,
                    format!("sync-remote-remove:{id}"),
                    "Remove…",
                    ButtonKind::Plain,
                    profile.shared_by_others,
                    cmd(&format!("remove:{id}")),
                ))
                .child(button(
                    view,
                    format!("sync-remote-add:{id}"),
                    format!("Add to This {COMPUTER_TITLE}"),
                    ButtonKind::Plain,
                    profile.waiting,
                    cmd(&format!("add:{id}")),
                ))
                .into_any_element(),
        ],
    )
}

pub(super) fn joined_sheet(view: &SettingsWindowView) -> AnyElement {
    let p = view.look.p;
    let engine = &view.sync_status.engine;
    let remote = &engine.remote_profiles;
    let error = (engine.state == SyncState::Stalled)
        .then(|| engine.error.clone())
        .flatten();
    let addable = remote.iter().filter(|r| !r.waiting).count();
    let subtitle = joined_message(
        remote.len(),
        view.sync_status.joining,
        engine.pending,
        error.as_deref(),
        COMPUTER,
        true,
    );
    let mut buttons = vec![button(
        view,
        "sync-joined-done",
        "Done",
        if addable > 1 {
            ButtonKind::Plain
        } else {
            ButtonKind::Primary
        },
        false,
        cmd("close"),
    )];
    if addable > 1 {
        buttons.push(button(
            view,
            "sync-joined-add-all",
            "Add All",
            ButtonKind::Primary,
            false,
            cmd("addAll"),
        ));
    }
    Dialog::sheet("sync-joined-sheet", SheetSize::L, &p)
        .on_dismiss(view.emit.dismiss(command("close")))
        .child(sheet_title(
            format!("This {COMPUTER_TITLE} Is Syncing"),
            Some(subtitle.into()),
            None,
            &p,
        ))
        .when(!remote.is_empty(), |this| {
            this.child(
                div()
                    .mt(px(space::XL))
                    .child(crate::primitives::list::group(
                        &p,
                        remote
                            .iter()
                            .map(|r| remote_profile_row(view, r))
                            .collect::<Vec<_>>(),
                    )),
            )
        })
        .child(dialog_actions(None, None, buttons, &p))
        .into_any_element()
}

use crate::primitives::tokens::typography::TextRole;
use std::sync::Arc;
use std::time::Duration;

use crate::primitives::a11y::Accessible;
use crate::scale::px;
use ardia_state::ProfileId;
use ardia_state::profiles::Profile;
use ardia_theme::ProfileColor;
use gpui::{
    AnyElement, Context, Entity, HighlightStyle, Image, IntoElement, ParentElement, SharedString,
    Styled, StyledText, UnderlineStyle, Window, div, prelude::*,
};

use crate::host::{Confirmation, NativeMenuItem};
use crate::host_data::{SyncStatus, ago, folder_label_on};
use crate::look::Palette;
use crate::msg::Msg;
use crate::platform_copy::{PLATFORM, Platform};
use crate::primitives::controls::{ButtonKind, Checkbox, Notice, NoticeTone, PushButton};
use crate::primitives::icons::{Icon, icon, symbol_icon};
use crate::primitives::sheets::{Dialog, dialog_actions};
use crate::primitives::text_input::{InputEvent, TextInput, multiline_text_field};
use crate::primitives::tokens::{SheetSize, line_height, radius, space, type_size};
use crate::settings::SettingsWindowView;
use crate::sync_api::{
    FolderInfo, PhraseText, RemoteProfile, SyncAction, SyncAnswer, SyncState, SyncedDevice, WORDS,
    device_detail, joined_message, looking_for_profiles, phrase_problem_text, phrase_word_count,
    remote_profile_description,
};

pub use crate::platform_copy::{COMPUTER, COMPUTER_TITLE, FILE_MANAGER, SECRET_STORE};
pub const CLOUD_DRIVE: &str = "iCloud Drive";
pub const TURN_ON_CLOUD_DRIVE: &str = "Turn on iCloud Drive in System Settings";
pub const PREVIEW_WIDTH: f32 = 168.;
pub const PREVIEW_HEIGHT: f32 = 217.;
pub const SYNC_CODE_SIZE: f32 = 176.;
pub const SYNC_CODE_QUIET: f32 = 16.;
pub const SYNC_ICON: f32 = 28.;
pub const TICK: Duration = Duration::from_secs(30);
pub const PREFIX: &str = "settings:sync:";

pub fn platform_copy() -> Vec<String> {
    platform_copy_on(PLATFORM)
}

pub fn platform_copy_on(platform: Platform) -> Vec<String> {
    let mut copy = vec![stop_subtitle_on(platform), off_detail_on(platform, None)];
    let off = FolderInfo {
        in_icloud: true,
        icloud_available: false,
        ..FolderInfo::default()
    };
    if cloud_drive_off_on(platform, Some(&off)) {
        let shown = cloud_drive_off_copy();
        copy.extend([shown.title, shown.detail, shown.button.to_owned()]);
    }
    if offers_folder_prompt(platform, None) {
        copy.extend([
            CHOOSE_FOLDER_TITLE.to_owned(),
            choose_folder_detail(platform),
        ]);
    }
    copy
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhraseChange {
    None,
    PickThenEnter,
    ChooseThenReenter,
}

#[derive(Clone, Copy, Debug)]
pub enum RecoveryFeedback {
    CodeHidden,
    WordsHidden,
    Failed,
}

#[derive(Clone, Debug)]
pub enum SyncSheet {
    RecoveryKit {
        preview: Option<Arc<Image>>,
        saved: Option<String>,
        error: Option<String>,
    },
    Phrase {
        folder: Option<FolderInfo>,
        change: PhraseChange,
        busy: bool,
        error: Option<String>,
    },
    Joined,
    Connect {
        qr: Option<Arc<Image>>,
        words: Option<Vec<String>>,
        feedback: Option<RecoveryFeedback>,
    },
    Stop,
    DeleteData {
        understood: bool,
        busy: bool,
    },
}

impl SyncSheet {
    fn recovery_kit() -> Self {
        Self::RecoveryKit {
            preview: None,
            saved: None,
            error: None,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            SyncSheet::RecoveryKit { .. } => "recoveryKit",
            SyncSheet::Phrase { .. } => "phrase",
            SyncSheet::Joined => "joined",
            SyncSheet::Connect { .. } => "connect",
            SyncSheet::Stop => "stop",
            SyncSheet::DeleteData { .. } => "deleteData",
        }
    }
}

#[derive(Default)]
pub struct SyncUi {
    pub sheet: Option<SyncSheet>,
    sheet_generation: u64,
    pub phrase_input: Option<Entity<TextInput>>,
    pub folder: Option<FolderInfo>,
    pub choosing_google_drive: bool,
    pub turning_on: bool,
    pub failure: Option<String>,
    pub recreating: bool,
    pub recreated: Option<(String, bool)>,
    seen: Option<(bool, SyncState, Option<String>)>,
    tick: Option<gpui::Task<()>>,
    phrase_watch: Option<gpui::Subscription>,
}

impl SyncUi {
    pub fn sheet_name(&self) -> Option<&'static str> {
        self.sheet.as_ref().map(SyncSheet::name)
    }

    pub fn set_style(
        &self,
        style: crate::primitives::text_input::InputStyle,
        cx: &mut Context<SettingsWindowView>,
    ) {
        if let Some(input) = &self.phrase_input {
            input.update(cx, |input, cx| input.set_style(style, cx));
        }
    }
}

pub fn ask(
    view: &mut SettingsWindowView,
    action: SyncAction,
    cx: &mut Context<SettingsWindowView>,
    then: impl FnOnce(&mut SettingsWindowView, SyncAnswer, &mut Context<SettingsWindowView>) + 'static,
) {
    let reply = view.host.sync_action(action);
    cx.spawn(async move |this, cx| {
        let answer = reply
            .await
            .unwrap_or_else(|_| SyncAnswer::Failed("the browser didn't answer".to_owned()));
        let _ = this.update(cx, |view, cx| {
            then(view, answer, cx);
            cx.notify();
        });
    })
    .detach();
}

fn info_of(status: &SyncStatus, ui: &SyncUi) -> Option<FolderInfo> {
    status
        .engine
        .folder_info
        .clone()
        .or_else(|| ui.folder.clone())
}

pub fn start(view: &mut SettingsWindowView, cx: &mut Context<SettingsWindowView>) {
    refresh(view, cx);
    view.sync.tick = Some(cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(TICK).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        }
    }));
}

pub fn refresh(view: &mut SettingsWindowView, cx: &mut Context<SettingsWindowView>) -> bool {
    let status = &view.sync_status;
    let key = (status.enabled, status.engine.state, status.folder.clone());
    if view.sync.seen.as_ref() == Some(&key) {
        return false;
    }
    view.sync.seen = Some(key);
    reload_folder(view, cx);
    true
}

fn reload_folder(view: &mut SettingsWindowView, cx: &mut Context<SettingsWindowView>) {
    let folder = view.sync_status.folder.clone();
    ask(
        view,
        SyncAction::FolderInfo(folder),
        cx,
        |view, answer, _| {
            if let SyncAnswer::Folder(info) = answer {
                view.sync.folder = info;
            }
        },
    );
}

fn open(
    view: &mut SettingsWindowView,
    sheet: SyncSheet,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) {
    let phrase = matches!(sheet, SyncSheet::Phrase { .. });
    let kit = matches!(sheet, SyncSheet::RecoveryKit { .. });
    view.sync.sheet_generation = view.sync.sheet_generation.wrapping_add(1);
    view.sync.sheet = Some(sheet);
    if phrase {
        let input = phrase_input(view, window, cx);
        input.update(cx, |input, cx| input.set_text("", false, cx));
        cx.defer_in(window, move |_, window, cx| {
            crate::primitives::text_input::focus_input(&input, window, cx)
        });
    }
    if kit {
        ask(
            view,
            SyncAction::RecoveryKitPreview {
                width: PREVIEW_WIDTH,
            },
            cx,
            |view, answer, _| {
                if let (SyncAnswer::Image(image), Some(SyncSheet::RecoveryKit { preview, .. })) =
                    (answer, view.sync.sheet.as_mut())
                {
                    *preview = image;
                }
            },
        );
    }
    cx.notify();
}

fn phrase_input(
    view: &mut SettingsWindowView,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) -> Entity<TextInput> {
    if let Some(input) = view.sync.phrase_input.clone() {
        return input;
    }
    let style = crate::primitives::text_input::text_field_style(&view.look);
    let input = cx.new(|cx| TextInput::new("Enter your 24-word recovery phrase", cx).multiline());
    input.update(cx, |input, cx| input.set_style(style, cx));
    view.sync.phrase_watch = Some(cx.subscribe_in(
        &input,
        window,
        |view, _, event: &InputEvent, window, cx| match event {
            InputEvent::Changed { .. } => {
                if let Some(SyncSheet::Phrase { error, .. }) = view.sync.sheet.as_mut() {
                    *error = None;
                }
                cx.notify();
            }
            InputEvent::Cancel => view.dismiss_top(window, cx),
            _ => {}
        },
    ));
    view.sync.phrase_input = Some(input.clone());
    input
}

pub fn close(
    view: &mut SettingsWindowView,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) {
    if close_menu(view, window, cx) {
        return;
    }
    if matches!(
        view.sync.sheet,
        Some(SyncSheet::DeleteData { busy: false, .. })
    ) {
        finish_stop(view, false, cx);
        return;
    }
    view.sync.sheet = None;
    window.focus(&view.focus, cx);
    cx.notify();
}

fn finish_stop(
    view: &mut SettingsWindowView,
    delete_data: bool,
    cx: &mut Context<SettingsWindowView>,
) {
    if let Some(SyncSheet::DeleteData { busy, .. }) = view.sync.sheet.as_mut() {
        *busy = true;
    }
    ask(
        view,
        SyncAction::Stop { delete_data },
        cx,
        |view, answer, cx| {
            if let SyncAnswer::Failed(problem) = answer {
                view.sync.failure = Some(problem);
            }
            view.sync.sheet = None;
            view.sync.seen = None;
            refresh(view, cx);
        },
    );
}

fn show_menu(
    view: &mut SettingsWindowView,
    menu: &'static str,
    items: Vec<NativeMenuItem>,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) {
    let Some(choice) = view.host.show_menu(items) else {
        view.run_command(
            &crate::settings::panes::fitted_menu_command(menu),
            window,
            cx,
        );
        return;
    };
    cx.spawn_in(window, async move |view, cx| {
        if let Ok(Some(choice)) = choice.await {
            let _ = view.update_in(cx, |view, window, cx| {
                run(view, &format!("{PREFIX}menu:{choice}"), window, cx);
            });
        }
    })
    .detach();
}

mod in_window_menus;
mod menus;

pub use in_window_menus::close_menu;
use in_window_menus::{
    ADVANCED_MENU, KIT_MENU, MORE_MENU, advanced_items, menu_button, more_items,
};

pub use menus::{
    advanced_menu_items, advanced_menu_items_on, kit_menu_items, kit_menu_items_on, more_menu_items,
};

pub fn no_icloud(info: Option<&FolderInfo>) -> bool {
    no_icloud_on(PLATFORM, info)
}

pub fn no_icloud_on(platform: Platform, info: Option<&FolderInfo>) -> bool {
    platform.is_mac()
        && info.is_some_and(|info| info.path == info.default_path && !info.icloud_available)
}

pub fn cloud_drive_off_on(platform: Platform, info: Option<&FolderInfo>) -> bool {
    platform.is_mac() && info.is_some_and(|i| i.in_icloud && !i.icloud_available)
}

pub fn needs_folder(info: Option<&FolderInfo>) -> bool {
    needs_folder_on(PLATFORM, info)
}

pub fn needs_folder_on(platform: Platform, info: Option<&FolderInfo>) -> bool {
    info.is_none_or(|info| {
        crate::sync_api::chosen_folder(platform, Some(info.path.clone()), |_| info.has_sync_data)
            .is_none()
    })
}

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

pub fn offers_folder_prompt(platform: Platform, info: Option<&FolderInfo>) -> bool {
    !platform.is_mac() && needs_folder_on(platform, info)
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

pub const CHOOSE_FOLDER_TITLE: &str = "Choose a sync folder";

pub fn choose_folder_detail(platform: Platform) -> String {
    format!(
        "Pick any folder that syncs across your devices, {}.",
        crate::platform_copy::synced_folder_examples(platform)
    )
}

pub struct CloudDriveOffCopy {
    pub title: String,
    pub detail: String,
    pub button: &'static str,
}

pub fn cloud_drive_off_copy() -> CloudDriveOffCopy {
    CloudDriveOffCopy {
        title: format!("{CLOUD_DRIVE} is off on this {COMPUTER}"),
        detail: format!("{TURN_ON_CLOUD_DRIVE}, or pick any folder that syncs, like Dropbox."),
        button: "Open iCloud Settings",
    }
}

fn turn_on(
    view: &mut SettingsWindowView,
    path: Option<String>,
    cx: &mut Context<SettingsWindowView>,
) {
    let Some(folder) = path.or_else(|| {
        info_of(&view.sync_status, &view.sync)
            .filter(|info| !needs_folder(Some(info)))
            .map(|info| info.path)
    }) else {
        return;
    };
    view.sync.turning_on = true;
    view.sync.failure = None;
    ask(
        view,
        SyncAction::TurnOn { folder },
        cx,
        |view, answer, cx| {
            view.sync.turning_on = false;
            match answer {
                SyncAnswer::Failed(problem) => view.sync.failure = Some(problem),
                _ => {
                    view.sync.sheet = Some(SyncSheet::recovery_kit());
                    ask(
                        view,
                        SyncAction::RecoveryKitPreview {
                            width: PREVIEW_WIDTH,
                        },
                        cx,
                        |view, answer, _| {
                            if let (
                                SyncAnswer::Image(image),
                                Some(SyncSheet::RecoveryKit { preview, .. }),
                            ) = (answer, view.sync.sheet.as_mut())
                            {
                                *preview = image;
                            }
                        },
                    );
                }
            }
        },
    );
}

fn choose_then(
    view: &mut SettingsWindowView,
    cx: &mut Context<SettingsWindowView>,
    then: impl FnOnce(&mut SettingsWindowView, String, &mut Context<SettingsWindowView>) + 'static,
) {
    ask(
        view,
        SyncAction::ChooseFolder,
        cx,
        move |view, answer, cx| {
            if let SyncAnswer::Path(Some(picked)) = answer {
                view.sync.seen = None;
                then(view, picked, cx);
            }
        },
    );
}

fn enter_phrase(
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

fn request_recovery(
    view: &mut SettingsWindowView,
    action: SyncAction,
    cx: &mut Context<SettingsWindowView>,
) {
    let generation = view.sync.sheet_generation;
    let show_code = matches!(action, SyncAction::RecoveryQrCode);
    ask(view, action, cx, move |view, answer, _| {
        if view.sync.sheet_generation == generation
            && let Some(SyncSheet::Connect {
                qr,
                words,
                feedback,
            }) = view.sync.sheet.as_mut()
        {
            *feedback = match answer {
                SyncAnswer::Image(image) if show_code => {
                    *qr = image;
                    qr.is_none().then_some(RecoveryFeedback::CodeHidden)
                }
                SyncAnswer::Words(found) if !show_code => {
                    *words = found;
                    words.is_none().then_some(RecoveryFeedback::WordsHidden)
                }
                _ => Some(RecoveryFeedback::Failed),
            };
        }
    });
}

pub fn run(
    view: &mut SettingsWindowView,
    id: &str,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) {
    let Some(command) = id.strip_prefix(PREFIX) else {
        return;
    };
    let status = view.sync_status.clone();
    let info = info_of(&status, &view.sync);
    let locked = status.engine.state == SyncState::Locked;
    match command {
        "turnOn" => turn_on(view, None, cx),
        "more" => show_menu(view, MORE_MENU, more_items(info.as_ref()), window, cx),
        "advanced" => show_menu(
            view,
            ADVANCED_MENU,
            advanced_items(locked, info.as_ref()),
            window,
            cx,
        ),
        "phrase" | "menu:phrase" => enter_phrase(view, window, cx),
        "lockedPhrase" => open(
            view,
            SyncSheet::Phrase {
                folder: locked_phrase_folder(info, status.folder),
                change: PhraseChange::None,
                busy: false,
                error: None,
            },
            window,
            cx,
        ),
        "menu:folder" | "chooseFolder" => {
            choose_then(view, cx, |view, _, cx| reload_folder(view, cx))
        }
        "chooseGoogleDrive" | "finishDriveCleanup" => {
            if !view.sync.choosing_google_drive {
                view.sync.choosing_google_drive = true;
                view.sync.failure = None;
                ask(
                    view,
                    SyncAction::ChooseGoogleDrive {
                        cleanup: command == "finishDriveCleanup",
                    },
                    cx,
                    |view, answer, cx| {
                        view.sync.choosing_google_drive = false;
                        match answer {
                            SyncAnswer::Path(Some(_)) => {
                                view.sync.seen = None;
                                reload_folder(view, cx);
                            }
                            SyncAnswer::Failed(problem) => view.sync.failure = Some(problem),
                            _ => (),
                        }
                    },
                );
            }
        }
        "menu:new" => turn_on(view, None, cx),
        "menu:kit" | "kit" => open(view, SyncSheet::recovery_kit(), window, cx),
        "menu:copy" => ask(view, SyncAction::CopyRecoveryPhrase, cx, |_, _, _| {}),
        "menu:now" => ask(view, SyncAction::SyncNow, cx, |_, _, _| {}),
        "menu:reveal" => {
            if let Some(info) = info {
                ask(view, SyncAction::RevealFolder(info.path), cx, |_, _, _| {});
            }
        }
        "menu:stop" | "stop" => open(view, SyncSheet::Stop, window, cx),
        "connect" => open(
            view,
            SyncSheet::Connect {
                qr: None,
                words: None,
                feedback: None,
            },
            window,
            cx,
        ),
        "openICloud" => ask(view, SyncAction::OpenCloudSettings, cx, |_, _, _| {}),
        "recreate" => recreate(view, window, cx),
        "close" => close(view, window, cx),
        "kitSave" | "menu:kitText" => {
            let text = command == "menu:kitText";
            ask(
                view,
                SyncAction::SaveRecoveryKit { text },
                cx,
                |view, answer, _| {
                    if let Some(SyncSheet::RecoveryKit { saved, error, .. }) =
                        view.sync.sheet.as_mut()
                    {
                        match answer {
                            SyncAnswer::Path(Some(path)) => {
                                *saved = Some(path);
                                *error = None;
                            }
                            SyncAnswer::Failed(problem) => {
                                *saved = None;
                                *error = Some(problem);
                            }
                            _ => (),
                        }
                    }
                },
            );
        }
        "kitMore" => show_menu(view, KIT_MENU, kit_menu_items(), window, cx),
        "menu:kitCopy" => ask(view, SyncAction::CopyRecoveryKit, cx, |view, answer, _| {
            if let Some(SyncSheet::RecoveryKit { error, .. }) = view.sync.sheet.as_mut() {
                *error = match answer {
                    SyncAnswer::Flag(true) => None,
                    SyncAnswer::Failed(problem) => Some(problem),
                    SyncAnswer::Flag(false) => Some("Couldn't copy the recovery kit.".into()),
                    _ => error.take(),
                };
            }
        }),
        "menu:kitShare" => ask(view, SyncAction::ShareRecoveryKit, cx, |_, _, _| {}),
        "phraseChange" => match view.sync.sheet.clone() {
            Some(SyncSheet::Phrase {
                change: PhraseChange::PickThenEnter,
                ..
            }) => {
                choose_then(view, cx, |view, picked, cx| {
                    view.sync.sheet = None;
                    let reply = view.host.sync_action(SyncAction::FolderInfo(Some(picked)));
                    cx.spawn(async move |this, cx| {
                        let folder = match reply.await {
                            Ok(SyncAnswer::Folder(info)) => info,
                            _ => None,
                        };
                        let _ = this.update(cx, |view, cx| {
                            view.sync.sheet = Some(SyncSheet::Phrase {
                                folder,
                                change: PhraseChange::PickThenEnter,
                                busy: false,
                                error: None,
                            });
                            cx.notify();
                        });
                    })
                    .detach();
                });
            }
            Some(SyncSheet::Phrase {
                change: PhraseChange::ChooseThenReenter,
                ..
            }) => {
                choose_then(view, cx, |view, picked, cx| {
                    let reply = view.host.sync_action(SyncAction::FolderInfo(Some(picked)));
                    cx.spawn(async move |this, cx| {
                        let folder = match reply.await {
                            Ok(SyncAnswer::Folder(info)) => info,
                            _ => None,
                        };
                        let _ = this.update(cx, |view, cx| {
                            view.sync.folder = folder.clone();
                            view.sync.sheet = Some(SyncSheet::Phrase {
                                folder,
                                change: PhraseChange::ChooseThenReenter,
                                busy: false,
                                error: None,
                            });
                            cx.notify();
                        });
                    })
                    .detach();
                });
            }
            _ => {}
        },
        "phraseConnect" => submit_phrase(view, cx),
        "showCode" => request_recovery(view, SyncAction::RecoveryQrCode, cx),
        "toggleWords" => {
            if let Some(SyncSheet::Connect { words, .. }) = view.sync.sheet.as_mut()
                && words.take().is_none()
            {
                request_recovery(view, SyncAction::RecoveryWords, cx);
            }
        }
        "copyWords" => ask(view, SyncAction::CopyRecoveryPhrase, cx, |_, _, _| {}),
        "stopConfirm" => open(
            view,
            SyncSheet::DeleteData {
                understood: false,
                busy: false,
            },
            window,
            cx,
        ),
        "stopKit" => open(view, SyncSheet::recovery_kit(), window, cx),
        "understood" => {
            if let Some(SyncSheet::DeleteData { understood, .. }) = view.sync.sheet.as_mut() {
                *understood = !*understood;
            }
        }
        "keepData" => finish_stop(view, false, cx),
        "deleteData" => {
            if matches!(
                view.sync.sheet,
                Some(SyncSheet::DeleteData {
                    understood: true,
                    busy: false
                })
            ) {
                finish_stop(view, true, cx);
            }
        }
        "addAll" => {
            for profile in status.engine.remote_profiles.iter().filter(|p| !p.waiting) {
                ask(
                    view,
                    SyncAction::AddRemoteProfile(profile.sync_id.clone()),
                    cx,
                    |_, _, _| {},
                );
            }
        }
        other => {
            if let Some(sync_id) = other.strip_prefix("add:") {
                ask(
                    view,
                    SyncAction::AddRemoteProfile(sync_id.to_owned()),
                    cx,
                    |_, _, _| {},
                );
            } else if let Some(sync_id) = other.strip_prefix("remove:") {
                if let Some(profile) = status
                    .engine
                    .remote_profiles
                    .iter()
                    .find(|p| p.sync_id == sync_id)
                {
                    confirm_then(
                        view,
                        remove_profile_question(&profile.name),
                        SyncAction::RemoveRemoteProfile(sync_id.to_owned()),
                        window,
                        cx,
                    );
                }
            } else if let Some(id) = other.strip_prefix("removeDevice:")
                && let Some(device) = status.engine.devices.iter().find(|d| d.id == id)
            {
                confirm_then(
                    view,
                    remove_device_question(&device.name),
                    SyncAction::RemoveDevice(id.to_owned()),
                    window,
                    cx,
                );
            }
        }
    }
    cx.notify();
}

pub fn remove_profile_question(name: &str) -> Confirmation {
    Confirmation {
        title: format!("Remove “{name}” from Sync?"),
        message: "It leaves this list on all your devices. A device that still has this profile keeps it, and it comes back here.".to_owned(),
        confirm: "Remove".to_owned(),
        destructive: true,
    }
}

pub fn remove_device_question(name: &str) -> Confirmation {
    Confirmation {
        title: format!("Remove “{name}” from Sync?"),
        message: "It leaves this list on all your devices, with the tabs it shared. Its data stays on it, and if it still syncs, it comes back here.".to_owned(),
        confirm: "Remove".to_owned(),
        destructive: true,
    }
}

pub fn recreate_question(label: &str) -> Confirmation {
    Confirmation {
        title: "Recreate Sync Folder?".to_owned(),
        message: format!(
            "Ardia will create a new sync folder at {label} and upload your synced data from this {COMPUTER}. If the folder is on a disconnected drive or still downloading from another device, reconnect it or wait instead."
        ),
        confirm: "Recreate Folder".to_owned(),
        destructive: false,
    }
}

fn recreate(
    view: &mut SettingsWindowView,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) {
    if view.sync.recreating {
        return;
    }
    let Some(info) = info_of(&view.sync_status, &view.sync) else {
        return;
    };
    let label = label_of(&info);
    let answer = view
        .host
        .confirm_attached(window, cx, recreate_question(&label));
    cx.spawn(async move |this, cx| {
        if !answer.await.unwrap_or(false) {
            return;
        }
        let _ = this.update(cx, move |view, cx| {
            view.sync.recreating = true;
            view.sync.recreated = None;
            ask(
                view,
                SyncAction::RecreateFolder,
                cx,
                move |view, answer, cx| {
                    view.sync.recreating = false;
                    if let SyncAnswer::Recreated(result) = answer
                        && let Some(text) = result.message(&label, COMPUTER)
                    {
                        view.sync.recreated = Some((text, !result.ok()));
                    }
                    reload_folder(view, cx);
                },
            );
            cx.notify();
        });
    })
    .detach();
}

fn confirm_then(
    view: &mut SettingsWindowView,
    question: Confirmation,
    action: SyncAction,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) {
    let answer = view.host.confirm_attached(window, cx, question);
    let host = view.host.clone();
    cx.spawn(async move |_, _| {
        if answer.await.unwrap_or(false) {
            let _ = host.sync_action(action).await;
        }
    })
    .detach();
}

fn submit_phrase(view: &mut SettingsWindowView, cx: &mut Context<SettingsWindowView>) {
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

fn command(id: &str) -> Msg {
    Msg::Command(SharedString::from(format!("{PREFIX}{id}")))
}

fn button(
    view: &SettingsWindowView,
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    kind: ButtonKind,
    disabled: bool,
    cmd: String,
) -> AnyElement {
    let p = view.look.p;
    let id = id.into();
    div()
        .debug_selector(|| id.to_string())
        .child(
            PushButton::new(id, title.into(), &p)
                .kind(kind)
                .disabled(disabled)
                .on_click(view.emit.click(Msg::Command(SharedString::from(cmd)))),
        )
        .into_any_element()
}

fn cmd(id: &str) -> String {
    format!("{PREFIX}{id}")
}

fn body(color: gpui::Hsla, text: impl Into<SharedString>) -> AnyElement {
    div()
        .mt(px(space::ML))
        .text_size(px(type_size::small()))
        .line_height(px(line_height::PROSE_SMALL))
        .text_color(color)
        .child(text.into())
        .into_any_element()
}

pub fn home() -> Option<String> {
    std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .filter(|path| !path.is_empty())
}

pub fn label_of(info: &FolderInfo) -> String {
    label_of_on(PLATFORM, info)
}

pub fn label_of_on(platform: Platform, info: &FolderInfo) -> String {
    if crate::sync_api::google_drive_account(&info.path).is_some() {
        "Google Drive".into()
    } else {
        folder_label_on(platform, &info.path, home().as_deref())
    }
}

pub fn saved_label(path: &str) -> String {
    if let Some(rest) = path
        .strip_prefix("/Users/")
        .and_then(|r| r.find('/').map(|i| &r[i..]))
    {
        return format!("~{rest}");
    }
    folder_label_on(PLATFORM, path, home().as_deref())
}

fn recovery_kit_sheet(
    view: &SettingsWindowView,
    preview: Option<Arc<Image>>,
    saved: Option<String>,
    error: Option<String>,
) -> AnyElement {
    let p = view.look.p;
    let warning = "Save a copy of your Recovery Kit to another device or to the cloud. You’ll need it if you lose access to this device.";
    let start = warning.find("another").unwrap_or(0);
    let underline = HighlightStyle {
        underline: Some(UnderlineStyle {
            thickness: px(1.),
            color: None,
            wavy: false,
        }),
        ..HighlightStyle::default()
    };
    let feedback = error
        .map(|text| ("sync-kit-error", text, p.destructive))
        .or_else(|| {
            saved.map(|path| {
                (
                    "sync-kit-saved",
                    format!("Saved to {}.", saved_label(&path)),
                    p.text_secondary,
                )
            })
        });
    let left = div()
        .flex_1()
        .min_w_0()
        .child(sheet_title(
            "Save Your Recovery Kit",
            Some("Your Recovery Kit contains all you need to recover your data should you lose access to this device.".into()),
            None,
            &p,
        ))
        .child(
            div().mt(px(space::XL)).child(
                Notice::new("sync-kit-warning", NoticeTone::Warning, warning, &p)
                    .body(StyledText::new(warning).with_highlights([(start..start + "another".len(), underline)])),
            ),
        )
        .when_some(feedback, |this, (selector, text, color)| {
            this.child(
                div()
                    .debug_selector(move || selector.into())
                    .child(body(color, text)),
            )
        });
    let frame = div()
        .id("sync-kit-preview")
        .a11y(crate::primitives::a11y::Role::Group, "Recovery kit preview")
        .debug_selector(|| "sync-kit-preview".into())
        .flex_none()
        .w(px(PREVIEW_WIDTH))
        .h(px(PREVIEW_HEIGHT))
        .rounded(px(radius::badge()))
        .overflow_hidden()
        .border_1()
        .border_color(p.group_border)
        .bg(crate::primitives::theme_bridge::hsla(
            ardia_theme::RgbaColor::WHITE,
        ))
        .children(preview.map(|image| gpui::img(image).w(px(PREVIEW_WIDTH)).h(px(PREVIEW_HEIGHT))));
    Dialog::sheet("sync-kit-sheet", SheetSize::L, &p)
        .on_dismiss(view.emit.dismiss(command("close")))
        .child(div().flex().gap(px(space::XL)).child(left).child(frame))
        .child(dialog_actions(
            Some(menu_button(
                view,
                "sync-kit-more",
                "Other Options",
                "kitMore",
                KIT_MENU,
                kit_menu_items,
            )),
            None,
            [
                button(
                    view,
                    "sync-kit-close",
                    "Close",
                    ButtonKind::Plain,
                    false,
                    cmd("close"),
                ),
                button(
                    view,
                    "sync-kit-save",
                    "Save…",
                    ButtonKind::Primary,
                    false,
                    cmd("kitSave"),
                ),
            ],
            &p,
        ))
        .into_any_element()
}

pub fn word_counter(count: usize) -> String {
    if count > WORDS {
        "too many words".to_owned()
    } else {
        format!("{count}/{WORDS} words")
    }
}

pub const TITLE_LIFT: f32 = 1.5;
pub const SUBTITLE_LIFT: f32 = 1.5;
pub const PHRASE_FIELD_DROP: f32 = 1.0;
pub const PHRASE_COUNT_LIFT: f32 = 2.5;
pub const PHRASE_FOLDER_LIFT: f32 = 5.0;
pub const PHRASE_ACTIONS_LIFT: f32 = 1.5;

fn sheet_title(
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    _leading: Option<AnyElement>,
    p: &Palette,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .debug_selector(|| "sync-sheet-title".into())
        .child(
            TextRole::Title
                .apply(div())
                .mt(px(-TITLE_LIFT))
                .text_color(p.text)
                .child(title.into()),
        )
        .when_some(subtitle, |this, subtitle| {
            this.child(
                div()
                    .mt(px(space::S - SUBTITLE_LIFT))
                    .text_size(px(type_size::small()))
                    .line_height(px(line_height::PROSE_SMALL))
                    .text_color(p.text_secondary)
                    .child(subtitle),
            )
        })
}

fn phrase_sheet(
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
            TextRole::Caption
                .apply(div())
                .debug_selector(|| "sync-phrase-error".into())
                .flex_1()
                .min_w_0()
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
    keyed_row(
        remote_profile_row_id(profile),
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

fn joined_sheet(view: &SettingsWindowView) -> AnyElement {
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

pub const QR_NOTE: &str = qr_note(PLATFORM);

pub const fn qr_note(platform: Platform) -> &'static str {
    match platform {
        Platform::Mac => {
            "Click Show Code. On your iPhone, open Ardia, tap Sync With Mac, and scan the code. For another Mac, you can also scan it with your iPhone’s camera and paste the words there with Universal Clipboard."
        }
        Platform::Windows | Platform::Linux => {
            "Click Show Code. On your phone, open Ardia and scan the code. For another computer, enter the 24 words there instead."
        }
    }
}

pub fn connect_subtitle() -> String {
    connect_subtitle_on(PLATFORM)
}

pub fn connect_subtitle_on(platform: Platform) -> String {
    format!(
        "On your other {}, open Ardia › Settings › General › Sync and choose the same sync folder. Then click Enter Recovery Phrase and enter the 24 words of your recovery phrase.",
        crate::platform_copy::computer(platform)
    )
}

pub fn numbered(index: usize) -> String {
    format!("{:>2} ", index + 1)
}

fn connect_sheet(
    view: &SettingsWindowView,
    qr: Option<Arc<Image>>,
    words: Option<Vec<String>>,
    feedback: Option<RecoveryFeedback>,
) -> AnyElement {
    let p = view.look.p;
    let frame = SYNC_CODE_SIZE + SYNC_CODE_QUIET * 2.;
    let shown = qr.is_some();
    let code = div()
        .debug_selector(|| "sync-code".into())
        .flex_none()
        .size(px(frame))
        .rounded(px(radius::control()))
        .border_1()
        .border_color(p.group_border)
        .bg(if shown {
            crate::primitives::theme_bridge::hsla(ardia_theme::RgbaColor::WHITE)
        } else {
            p.group_fill
        })
        .flex()
        .items_center()
        .justify_center()
        .child(match qr {
            Some(image) => gpui::img(image).size(px(SYNC_CODE_SIZE)).into_any_element(),
            None => button(
                view,
                "sync-show-code",
                "Show Code",
                ButtonKind::Plain,
                false,
                cmd("showCode"),
            ),
        });
    let note = div()
        .flex_1()
        .min_w_0()
        .text_size(px(type_size::small()))
        .line_height(px(line_height::body()))
        .text_color(p.text_secondary)
        .child(QR_NOTE)
        .children(feedback.map(|feedback| {
            let notice = match feedback {
                RecoveryFeedback::CodeHidden => Notice::new(
                    "sync-connect-verification",
                    NoticeTone::Info,
                    "The code wasn’t shown. Check that device authentication is available, then try Show Code again.",
                    &p,
                ),
                RecoveryFeedback::WordsHidden => Notice::new(
                    "sync-connect-verification",
                    NoticeTone::Info,
                    "The words weren’t shown. Check that device authentication is available, then try Show Words again.",
                    &p,
                ),
                RecoveryFeedback::Failed => Notice::new(
                    "sync-connect-failed",
                    NoticeTone::Error,
                    "Couldn’t load your recovery information. Check that Sync is on and try again.",
                    &p,
                ),
            };
            div().mt(px(space::M)).child(notice)
        }));
    let grid = words.as_ref().map(|words| {
        div()
            .debug_selector(|| "sync-words".into())
            .mt(px(space::XL))
            .p(px(space::ML))
            .rounded(px(radius::control()))
            .bg(p.group_fill)
            .flex()
            .flex_wrap()
            .children(words.iter().enumerate().map(|(i, word)| {
                TextRole::Supporting
                    .apply(div())
                    .w(gpui::relative(0.25))
                    .py(px(space::XS))
                    .font_family(crate::look::mono_font())
                    .flex()
                    .child(
                        div()
                            .text_color(p.text_tertiary)
                            .child(SharedString::from(numbered(i))),
                    )
                    .child(
                        div()
                            .text_color(p.text)
                            .child(SharedString::from(word.clone())),
                    )
            }))
    });
    Dialog::sheet("sync-connect-sheet", SheetSize::L, &p)
        .on_dismiss(view.emit.dismiss(command("close")))
        .child(sheet_title(
            "Connect Another Device",
            Some(connect_subtitle().into()),
            None,
            &p,
        ))
        .child(
            div()
                .mt(px(space::XL))
                .flex()
                .items_center()
                .gap(px(space::XL))
                .child(code)
                .child(note),
        )
        .children(grid)
        .child(dialog_actions(
            Some(
                div()
                    .flex()
                    .gap(px(space::M))
                    .child(button(
                        view,
                        "sync-toggle-words",
                        if words.is_some() {
                            "Hide Words"
                        } else {
                            "Show Words"
                        },
                        ButtonKind::Plain,
                        false,
                        cmd("toggleWords"),
                    ))
                    .child(button(
                        view,
                        "sync-copy-words",
                        "Copy Words",
                        ButtonKind::Plain,
                        matches!(PLATFORM, Platform::Linux),
                        cmd("copyWords"),
                    ))
                    .into_any_element(),
            ),
            None,
            [button(
                view,
                "sync-connect-done",
                "Done",
                ButtonKind::Primary,
                false,
                cmd("close"),
            )],
            &p,
        ))
        .into_any_element()
}

pub fn stop_subtitle() -> String {
    stop_subtitle_on(PLATFORM)
}

pub fn stop_subtitle_on(platform: Platform) -> String {
    format!(
        "Syncing will stop on this device. To sync with your other devices again, you’ll need one that is still syncing, or the recovery phrase from your Recovery Kit. You can also set up sync from scratch in an empty folder. Everything on this {} stays as it is.",
        crate::platform_copy::computer(platform)
    )
}

pub fn delete_subtitle() -> String {
    delete_subtitle_on(PLATFORM)
}

pub fn delete_subtitle_on(platform: Platform) -> String {
    format!(
        "Would you also like to permanently delete your synced data from the sync folder? This will stop syncing on all your other devices too. To sync again, you’ll need to set up each device from scratch. Your data on each {} stays.",
        crate::platform_copy::computer(platform)
    )
}

fn stop_sheet(view: &SettingsWindowView) -> AnyElement {
    let p = view.look.p;
    Dialog::sheet("sync-stop-sheet", SheetSize::S, &p)
        .on_dismiss(view.emit.dismiss(command("close")))
        .child(sheet_title(
            "Stop Syncing This Device?",
            Some(stop_subtitle().into()),
            None,
            &p,
        ))
        .child(dialog_actions(
            Some(button(
                view,
                "sync-stop-kit",
                "Save Recovery Kit",
                ButtonKind::Plain,
                false,
                cmd("stopKit"),
            )),
            None,
            [
                button(
                    view,
                    "sync-stop-cancel",
                    "Cancel",
                    ButtonKind::Plain,
                    false,
                    cmd("close"),
                ),
                button(
                    view,
                    "sync-stop-confirm",
                    "Stop Syncing",
                    ButtonKind::Destructive,
                    false,
                    cmd("stopConfirm"),
                ),
            ],
            &p,
        ))
        .into_any_element()
}

fn delete_sheet(view: &SettingsWindowView, understood: bool, busy: bool) -> AnyElement {
    let p = view.look.p;
    let emit = view.emit.clone();
    Dialog::sheet("sync-delete-sheet", SheetSize::S, &p)
        .on_dismiss(view.emit.dismiss(command("close")))
        .child(sheet_title(
            "Delete Sync Data?",
            Some(if view.sync_status.folder.as_deref().and_then(crate::sync_api::google_drive_account).is_some() {
                "Remove the shared sync from Google Drive? This stops sync on all devices. Uploads that were already in progress can leave encrypted files in Drive. Your data on each device stays.".into()
            } else {
                delete_subtitle().into()
            }),
            None,
            &p,
        ))
        .child(
            div()
                .debug_selector(|| "sync-understood".into())
                .mt(px(space::L))
                .child(
                    Checkbox::new(
                        "sync-understood",
                        understood,
                        "I understand this cannot be undone",
                        &p,
                    )
                    .on_toggle(move |_, window, cx| emit.send(command("understood"), window, cx)),
                ),
        )
        .child(dialog_actions(
            None,
            None,
            [
                button(
                    view,
                    "sync-keep-data",
                    "Keep Sync Data",
                    ButtonKind::Plain,
                    busy,
                    cmd("keepData"),
                ),
                button(
                    view,
                    "sync-delete-data",
                    "Delete My Sync Data",
                    ButtonKind::Destructive,
                    !understood || busy,
                    cmd("deleteData"),
                ),
            ],
            &p,
        ))
        .into_any_element()
}

pub fn sheet(view: &SettingsWindowView, cx: &gpui::App) -> Option<AnyElement> {
    Some(match view.sync.sheet.clone()? {
        SyncSheet::RecoveryKit {
            preview,
            saved,
            error,
        } => recovery_kit_sheet(view, preview, saved, error),
        SyncSheet::Phrase {
            folder,
            change,
            busy,
            error,
        } => phrase_sheet(view, folder, change, busy, error, cx),
        SyncSheet::Joined => joined_sheet(view),
        SyncSheet::Connect {
            qr,
            words,
            feedback,
        } => connect_sheet(view, qr, words, feedback),
        SyncSheet::Stop => stop_sheet(view),
        SyncSheet::DeleteData { understood, busy } => delete_sheet(view, understood, busy),
    })
}

pub fn row(
    p: &Palette,
    glyph: Option<AnyElement>,
    title: Option<String>,
    detail: Option<String>,
    buttons: Vec<AnyElement>,
) -> AnyElement {
    let id = SharedString::from(format!(
        "sync-row:{}",
        title.as_deref().or(detail.as_deref()).unwrap_or_default()
    ));
    keyed_row(id, p, glyph, title, detail, buttons)
}

fn remote_profile_row_id(profile: &RemoteProfile) -> SharedString {
    format!("sync-remote-row:{}", profile.sync_id).into()
}

fn device_row_id(device: &SyncedDevice) -> SharedString {
    format!("sync-device-row:{}", device.id).into()
}

pub fn keyed_row(
    id: SharedString,
    p: &Palette,
    glyph: Option<AnyElement>,
    title: Option<String>,
    detail: Option<String>,
    buttons: Vec<AnyElement>,
) -> AnyElement {
    crate::primitives::list::Row::new(id, p)
        .when_some(glyph, |row, glyph| row.icon(glyph))
        .when_some(title, |row, title| {
            row.title_element(crate::settings::panes::body_text().child(SharedString::from(title)))
        })
        .when_some(detail, |row, detail| row.description(detail))
        .children(buttons)
        .into_any_element()
}

pub fn sync_icon(on: bool, p: &Palette) -> AnyElement {
    div()
        .debug_selector(move || {
            if on {
                "sync-icon-on".into()
            } else {
                "sync-icon-off".into()
            }
        })
        .flex_none()
        .size(px(SYNC_ICON))
        .rounded_full()
        .bg(if on { p.form_accent } else { p.control })
        .when(!on, |this| {
            this.border(px(crate::primitives::tokens::HAIRLINE))
                .border_color(p.control_border)
        })
        .flex()
        .items_center()
        .justify_center()
        .child(
            icon(Icon::Sync, 13., if on { p.on_accent } else { p.icon })
                .weight(crate::icon_picker::symbols::SymbolWeight::Semibold),
        )
        .into_any_element()
}

pub fn off_detail(info: Option<&FolderInfo>) -> String {
    off_detail_on(PLATFORM, info)
}

pub fn off_detail_on(platform: Platform, info: Option<&FolderInfo>) -> String {
    if info.is_some_and(|i| i.has_sync_data) {
        return "Synced data found. Enter your recovery phrase to join.".to_owned();
    }
    match info.filter(|info| !needs_folder_on(platform, Some(info))) {
        Some(info) => format!(
            "End-to-end encrypted through {}.",
            label_of_on(platform, info)
        ),
        None => "End-to-end encrypted through a synced folder you choose.".to_owned(),
    }
}

fn lit(view: &SettingsWindowView, rows: Vec<AnyElement>) -> Vec<AnyElement> {
    let parts = [
        "general.sync",
        "general.syncFolder",
        "general.whatSyncs",
        "general.syncDevices",
    ];
    let glow = |index: usize| parts.get(index).map_or(0.0, |id| view.flash_glow(id));
    rows.into_iter()
        .enumerate()
        .map(|(index, row)| {
            crate::primitives::list::revealed_row(row, glow(index), &view.look.p).into_any_element()
        })
        .collect()
}

fn header(
    p: &Palette,
    title: &'static str,
    detail: Option<String>,
    action: Option<AnyElement>,
) -> AnyElement {
    crate::primitives::list::group_header(p, title, detail.map(Into::into))
        .children(action)
        .into_any_element()
}

fn caption(p: &Palette, text: String, destructive: bool) -> AnyElement {
    TextRole::Caption
        .apply(div())
        .debug_selector(|| "sync-failure".into())
        .mt(px(space::M))
        .text_color(if destructive {
            p.destructive
        } else {
            p.text_secondary
        })
        .child(SharedString::from(text))
        .into_any_element()
}

fn error_row(p: &Palette, error: String) -> AnyElement {
    div()
        .debug_selector(|| "sync-error".into())
        .mt(px(space::M))
        .px(px(space::XXS))
        .flex()
        .gap(px(space::S))
        .child(
            div()
                .flex_none()
                .w(px(14.))
                .h(px(15.))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(Icon::ExclamationCircleFill, 11., p.destructive)),
        )
        .child(
            TextRole::Caption
                .apply(div())
                .debug_selector(|| "sync-error-text".into())
                .flex_1()
                .min_w_0()
                .text_color(p.text_secondary)
                .child(SharedString::from(error)),
        )
        .into_any_element()
}

pub fn section(view: &SettingsWindowView) -> AnyElement {
    let p = view.look.p;
    let status = &view.sync_status;
    let engine = &status.engine;
    let info = info_of(status, &view.sync);
    let now = ardia_state::store::now_ms();
    let since = |at| ago(now, at);
    let mut out = div()
        .debug_selector(|| "sync-section".into())
        .relative()
        .child(header(&p, "Sync", None, None));
    if engine.state == SyncState::Unavailable {
        return out
            .child(crate::primitives::list::group(
                &p,
                lit(
                    view,
                    vec![row(
                        &p,
                        None,
                        Some("Sync".into()),
                        Some("Sync isn’t available in this build.".into()),
                        Vec::new(),
                    )],
                ),
            ))
            .into_any_element();
    }
    if !status.enabled {
        let has_data = info.as_ref().is_some_and(|i| i.has_sync_data);
        let no_icloud = no_icloud(info.as_ref());
        let busy = view.sync.turning_on;
        let primary = if has_data {
            button(
                view,
                "sync-phrase",
                "Enter Recovery Phrase…",
                ButtonKind::Primary,
                false,
                cmd("phrase"),
            )
        } else {
            button(
                view,
                "sync-turn-on",
                if busy { "Turning On…" } else { "Turn On" },
                ButtonKind::Primary,
                busy || no_icloud || needs_folder(info.as_ref()),
                cmd("turnOn"),
            )
        };
        let mut rows = vec![row(
            &p,
            Some(sync_icon(false, &p)),
            Some("Sync".into()),
            Some(off_detail(info.as_ref())),
            vec![
                menu_button(view, "sync-more", "More", "more", MORE_MENU, || {
                    more_items(info.as_ref())
                }),
                primary,
            ],
        )];
        if crate::sync_api::google_drive_offered() {
            let choosing = view.sync.choosing_google_drive;
            rows.push(row(
                &p,
                None,
                Some("Sync location".into()),
                info.as_ref().map(label_of),
                vec![
                    button(
                        view,
                        "sync-choose-folder",
                        "Choose Folder…",
                        ButtonKind::Plain,
                        choosing,
                        cmd("chooseFolder"),
                    ),
                    button(
                        view,
                        "sync-choose-drive",
                        if choosing {
                            "Signing In…"
                        } else {
                            "Use Google Drive…"
                        },
                        ButtonKind::Plain,
                        choosing || busy,
                        cmd("chooseGoogleDrive"),
                    ),
                ],
            ));
        }
        if crate::sync_api::google_drive_offered()
            && info.as_ref().is_some_and(|info| info.drive_cleanup_pending)
        {
            let choosing = view.sync.choosing_google_drive;
            rows.push(row(
                &p,
                None,
                Some("Google Drive cleanup".into()),
                Some(format!(
                    "Your {COMPUTER} still has a cleanup request for your Google Drive sync."
                )),
                vec![button(
                    view,
                    "sync-finish-drive-cleanup",
                    "Retry…",
                    ButtonKind::Plain,
                    choosing,
                    cmd("finishDriveCleanup"),
                )],
            ));
        }
        if no_icloud {
            let copy = cloud_drive_off_copy();
            rows.push(row(
                &p,
                Some(
                    div()
                        .flex_none()
                        .w(px(28.))
                        .h(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(symbol_icon(
                            "exclamationmark.icloud",
                            Icon::ExclamationCircleFill,
                            14.,
                            p.panel_text.warning_glyph,
                        ))
                        .into_any_element(),
                ),
                Some(copy.title),
                Some(copy.detail),
                vec![
                    button(
                        view,
                        "sync-open-icloud",
                        copy.button,
                        ButtonKind::Plain,
                        false,
                        cmd("openICloud"),
                    ),
                    button(
                        view,
                        "sync-choose",
                        "Choose…",
                        ButtonKind::Plain,
                        false,
                        cmd("chooseFolder"),
                    ),
                ],
            ));
        } else if offers_folder_prompt(PLATFORM, info.as_ref())
            && !crate::sync_api::google_drive_offered()
        {
            rows.push(row(
                &p,
                None,
                Some(CHOOSE_FOLDER_TITLE.into()),
                Some(choose_folder_detail(PLATFORM)),
                vec![button(
                    view,
                    "sync-choose",
                    "Choose…",
                    ButtonKind::Plain,
                    false,
                    cmd("chooseFolder"),
                )],
            ));
        }
        out = out.child(crate::primitives::list::group(&p, lit(view, rows)));
        if let Some(failure) = view.sync.failure.clone() {
            out = out.child(caption(&p, failure, true));
        }
        return out.into_any_element();
    }
    let locked = engine.state == SyncState::Locked;
    let synced: Vec<&Arc<Profile>> = status
        .profiles
        .iter()
        .filter(|l| l.enabled)
        .filter_map(|l| view.state.profile(l.profile_id.as_str()))
        .collect();
    let all_tabs = synced.iter().filter(|profile| profile.sync_tabs).count();
    let offline = engine.state == SyncState::Offline;
    let cloud_drive_off = cloud_drive_off_on(PLATFORM, info.as_ref());
    let uses_drive = info
        .as_ref()
        .is_some_and(|i| crate::sync_api::google_drive_account(&i.path).is_some());
    let folder_missing =
        !uses_drive && offline && info.as_ref().is_some_and(|i| !i.exists) && !cloud_drive_off;
    let first = if locked {
        button(
            view,
            "sync-phrase",
            "Enter Recovery Phrase…",
            ButtonKind::Primary,
            false,
            cmd("lockedPhrase"),
        )
    } else if offline && cloud_drive_off {
        button(
            view,
            "sync-open-icloud",
            cloud_drive_off_copy().button,
            ButtonKind::Primary,
            false,
            cmd("openICloud"),
        )
    } else if folder_missing {
        let recreating = view.sync.recreating;
        button(
            view,
            "sync-recreate",
            if recreating {
                "Recreating…"
            } else {
                "Recreate Folder…"
            },
            ButtonKind::Primary,
            recreating,
            cmd("recreate"),
        )
    } else {
        button(
            view,
            "sync-connect",
            "Connect Another Device…",
            ButtonKind::Plain,
            offline || engine.reseeding || engine.data_missing,
            cmd("connect"),
        )
    };
    let mut rows = vec![
        row(
            &p,
            Some(sync_icon(!locked, &p)),
            Some("Sync".into()),
            Some(engine.status_line(status.last_synced_at, engine.pending, since)),
            vec![
                first,
                menu_button(
                    view,
                    "sync-advanced",
                    "Advanced…",
                    "advanced",
                    ADVANCED_MENU,
                    || advanced_items(locked, info.as_ref()),
                ),
            ],
        ),
        row(
            &p,
            None,
            Some(if uses_drive {
                "Sync location".into()
            } else {
                "Sync folder".into()
            }),
            Some(info.as_ref().map_or_else(|| " ".to_owned(), label_of)),
            if uses_drive && crate::sync_api::google_drive_offered() {
                let choosing = view.sync.choosing_google_drive;
                vec![button(
                    view,
                    "sync-reconnect-drive",
                    if choosing {
                        "Signing In…"
                    } else {
                        "Reconnect Google Drive…"
                    },
                    ButtonKind::Plain,
                    choosing,
                    cmd("chooseGoogleDrive"),
                )]
            } else {
                Vec::new()
            },
        ),
        crate::settings::panes::what_syncs(view, synced.len(), all_tabs),
        row(
            &p,
            None,
            Some("Devices".into()),
            engine.devices.is_empty().then(|| {
                format!("Just this {COMPUTER} so far. Other devices show here once they sync.")
            }),
            Vec::new(),
        ),
    ];
    for device in &engine.devices {
        let title = if device.current {
            format!("{} (This {COMPUTER_TITLE})", device.name)
        } else {
            device.name.clone()
        };
        let detail = if device.current {
            engine.status_line(status.last_synced_at, 0, since)
        } else {
            device_detail(device, since)
        };
        let remove = (!device.current).then(|| {
            button(
                view,
                format!("sync-device-remove:{}", device.id),
                "Remove…",
                ButtonKind::Plain,
                false,
                cmd(&format!("removeDevice:{}", device.id)),
            )
        });
        rows.push(keyed_row(
            device_row_id(device),
            &p,
            None,
            Some(title),
            Some(detail),
            remove.into_iter().collect(),
        ));
    }
    out = out.child(crate::primitives::list::group(&p, lit(view, rows)));
    if let Some(failure) = view.sync.failure.clone() {
        out = out.child(caption(&p, failure, true));
    }
    if let Some((text, failed)) = view.sync.recreated.clone() {
        out = out.child(caption(&p, text, failed));
    }
    if let Some(error) = engine
        .error
        .clone()
        .filter(|_| engine.state != SyncState::Updated)
    {
        out = out.child(error_row(&p, error));
    }
    let remote = &engine.remote_profiles;
    if status.joining || !remote.is_empty() {
        let detail = if status.joining {
            looking_for_profiles(engine.pending)
        } else {
            format!(
                "Add them to this {COMPUTER}. Choose which profiles sync on each profile's page."
            )
        };
        let add_all = (remote.iter().filter(|r| !r.waiting).count() > 1).then(|| {
            button(
                view,
                "sync-add-all",
                "Add All",
                ButtonKind::Plain,
                false,
                cmd("addAll"),
            )
        });
        out = out.child(header(
            &p,
            "Profiles on your other devices",
            Some(detail),
            add_all,
        ));
        if !remote.is_empty() {
            out = out.child(crate::primitives::list::group(
                &p,
                remote
                    .iter()
                    .map(|r| remote_profile_row(view, r))
                    .collect::<Vec<_>>(),
            ));
        }
    }
    out.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_reads_like_the_old_sheets() {
        assert_eq!(word_counter(3), "3/24 words");
        assert_eq!(word_counter(25), "too many words");
        assert_eq!(numbered(0), " 1 ");
        assert_eq!(numbered(23), "24 ");
        assert_eq!(
            saved_label("/Users/me/Desktop/Ardia Recovery Kit.pdf"),
            "~/Desktop/Ardia Recovery Kit.pdf"
        );
        assert!(
            stop_subtitle_on(Platform::Mac).ends_with("Everything on this Mac stays as it is.")
        );
        assert!(delete_subtitle_on(Platform::Mac).ends_with("Your data on each Mac stays."));
        assert!(
            connect_subtitle_on(Platform::Mac)
                .starts_with("On your other Mac, open Ardia › Settings")
        );
        assert_eq!(
            remove_profile_question("Work").title,
            "Remove “Work” from Sync?"
        );
        let info = FolderInfo {
            path: "/x/Ardia Sync".into(),
            default_path: "/x/Ardia Sync".into(),
            ..FolderInfo::default()
        };
        assert!(no_icloud_on(Platform::Mac, Some(&info)));
        assert!(!no_icloud_on(Platform::Windows, Some(&info)));
        assert!(!no_icloud_on(Platform::Linux, Some(&info)));
        let ids: Vec<String> = more_menu_items(true, true)
            .into_iter()
            .map(|i| {
                if i.separator {
                    "-".into()
                } else {
                    format!("{}{}", i.id, if i.enabled { "" } else { "!" })
                }
            })
            .collect();
        assert_eq!(ids, ["folder", "-", "new!", "phrase"]);
        let adv_ids = |platform| -> Vec<String> {
            advanced_menu_items_on(platform, true, false)
                .into_iter()
                .map(|i| {
                    if i.separator {
                        "-".into()
                    } else {
                        format!("{}{}", i.id, if i.enabled { "" } else { "!" })
                    }
                })
                .collect()
        };
        assert_eq!(
            adv_ids(Platform::Mac),
            ["kit!", "copy!", "-", "now", "reveal!", "-", "stop"]
        );
        assert_eq!(
            adv_ids(Platform::Windows),
            ["kit!", "copy!", "-", "now", "reveal!", "-", "stop"]
        );
        assert_eq!(
            adv_ids(Platform::Linux),
            ["kit!", "-", "now", "reveal!", "-", "stop"]
        );
    }

    #[test]
    fn same_named_profiles_and_devices_keep_distinct_row_ids() {
        let profile = |sync_id: &str| RemoteProfile {
            sync_id: sync_id.into(),
            name: "Personal".into(),
            ..RemoteProfile::default()
        };
        assert_ne!(
            remote_profile_row_id(&profile("a")),
            remote_profile_row_id(&profile("b"))
        );
        let device = |id: &str| SyncedDevice {
            id: id.into(),
            name: "MacBook".into(),
            ..SyncedDevice::default()
        };
        assert_ne!(device_row_id(&device("a")), device_row_id(&device("b")));
        assert_ne!(
            remote_profile_row_id(&profile("a")),
            device_row_id(&device("a"))
        );
    }

    #[test]
    fn the_off_row_explains_the_folder() {
        for platform in [Platform::Mac, Platform::Windows, Platform::Linux] {
            assert_eq!(
                off_detail_on(platform, None),
                "End-to-end encrypted through a synced folder you choose."
            );
        }
        let mut info = FolderInfo {
            path: "/Users/me/Library/Mobile Documents/com~apple~CloudDocs/Ardia Sync".into(),
            ..FolderInfo::default()
        };
        assert_eq!(
            off_detail_on(Platform::Mac, Some(&info)),
            "End-to-end encrypted through iCloud Drive › Ardia Sync."
        );
        info.has_sync_data = true;
        for platform in [Platform::Mac, Platform::Windows, Platform::Linux] {
            assert_eq!(
                off_detail_on(platform, Some(&info)),
                "Synced data found. Enter your recovery phrase to join."
            );
        }
    }

    #[test]
    fn an_empty_folder_path_never_renders_as_a_broken_path() {
        let info = FolderInfo::default();
        assert!(needs_folder(Some(&info)) && needs_folder(None));
        assert_eq!(
            off_detail_on(Platform::Linux, Some(&info)),
            "End-to-end encrypted through a synced folder you choose."
        );
        let chosen = FolderInfo {
            path: "/home/me/Dropbox/Ardia Sync".into(),
            exists: true,
            ..FolderInfo::default()
        };
        assert!(!needs_folder(Some(&chosen)));
        assert!(off_detail_on(Platform::Linux, Some(&chosen)).ends_with("Ardia Sync."));
    }

    fn windows_and_linux_sync_copy(platform: Platform) -> Vec<String> {
        let cloud_folder = FolderInfo {
            path: "/home/me/Library/Mobile Documents/com~apple~CloudDocs/Ardia Sync".into(),
            default_path: "/home/me/Library/Mobile Documents/com~apple~CloudDocs/Ardia Sync".into(),
            in_icloud: true,
            ..FolderInfo::default()
        };
        let mut copy = vec![
            off_detail_on(platform, None),
            off_detail_on(platform, Some(&FolderInfo::default())),
            off_detail_on(platform, Some(&cloud_folder)),
            choose_folder_detail(platform),
            CHOOSE_FOLDER_TITLE.to_owned(),
            stop_subtitle_on(platform),
            delete_subtitle_on(platform),
            connect_subtitle_on(platform),
            qr_note(platform).to_owned(),
            format!(
                "This {} Is Syncing",
                crate::platform_copy::computer_title(platform)
            ),
            format!(
                "Show Sync Folder in {}",
                crate::platform_copy::file_manager(platform)
            ),
        ];
        assert!(!no_icloud_on(platform, Some(&cloud_folder)));
        assert!(!cloud_drive_off_on(platform, Some(&cloud_folder)));
        copy.retain(|text| !text.is_empty());
        copy
    }

    #[test]
    fn windows_and_linux_sync_copy_has_no_mac_only_words_or_broken_paths() {
        for platform in [Platform::Windows, Platform::Linux] {
            for text in windows_and_linux_sync_copy(platform) {
                assert_eq!(
                    crate::platform_copy::mac_only_words_in(&text),
                    Vec::<&str>::new(),
                    "{platform:?}: {text}"
                );
                assert!(!text.contains("through \\"), "{platform:?}: {text}");
                assert!(!text.contains(" \\Ardia Sync"), "{platform:?}: {text}");
            }
            assert!(
                choose_folder_detail(platform)
                    .contains("OneDrive, Dropbox, Google Drive, or Syncthing")
            );
        }
        let ids = |platform| -> Vec<String> {
            kit_menu_items_on(platform)
                .into_iter()
                .map(|i| if i.separator { "-".into() } else { i.id })
                .collect()
        };
        assert_eq!(ids(Platform::Mac), ["kitCopy", "kitShare", "-", "kitText"]);
        assert_eq!(ids(Platform::Windows), ["kitCopy", "-", "kitText"]);
        assert_eq!(ids(Platform::Linux), ["kitText"]);
    }

    #[test]
    fn a_legacy_icloud_default_counts_as_no_folder_off_the_mac() {
        let stale = [
            "Library/Mobile Documents/com~apple~CloudDocs\\Ardia Sync",
            "/home/me/Library/Mobile Documents/com~apple~CloudDocs/Ardia Sync",
            "Library/Mobile Documents/com~apple~CloudDocs/Netnyahoo Sync",
        ];
        for platform in [Platform::Windows, Platform::Linux] {
            for path in stale {
                let info = FolderInfo {
                    path: path.into(),
                    ..FolderInfo::default()
                };
                assert!(needs_folder_on(platform, Some(&info)), "{path}");
                assert!(offers_folder_prompt(platform, Some(&info)), "{path}");
                assert_eq!(
                    off_detail_on(Platform::Linux, Some(&info)),
                    "End-to-end encrypted through a synced folder you choose."
                );
            }
            let chosen = FolderInfo {
                path: "/home/me/Dropbox/Ardia Sync".into(),
                ..FolderInfo::default()
            };
            assert!(!needs_folder_on(platform, Some(&chosen)));
            for path in stale {
                let populated = FolderInfo {
                    path: path.into(),
                    has_sync_data: true,
                    ..FolderInfo::default()
                };
                assert!(!needs_folder_on(platform, Some(&populated)), "{path}");
            }
        }
        let mac = FolderInfo {
            path: "/Users/me/Library/Mobile Documents/com~apple~CloudDocs/Ardia Sync".into(),
            ..FolderInfo::default()
        };
        assert!(!needs_folder_on(Platform::Mac, Some(&mac)));
        assert!(!offers_folder_prompt(Platform::Mac, None));
        assert!(offers_folder_prompt(Platform::Linux, None));
    }

    #[test]
    fn a_locked_phrase_sheet_retries_its_saved_legacy_folder_after_a_disconnect() {
        let disconnected = FolderInfo {
            path: "/home/me/Library/Mobile Documents/com~apple~CloudDocs/Ardia Sync".into(),
            ..FolderInfo::default()
        };
        let blank = FolderInfo {
            path: "  ".into(),
            ..FolderInfo::default()
        };
        assert_eq!(
            phrase_folder_placeholder(PhraseChange::None),
            NO_SAVED_FOLDER_LABEL
        );
        assert_eq!(
            phrase_folder_placeholder(PhraseChange::PickThenEnter),
            NO_FOLDER_LABEL
        );
        let pending = locked_phrase_folder(None, Some(disconnected.path.clone()));
        assert_eq!(
            pending.map(|info| info.path),
            Some(disconnected.path.clone())
        );
        let stale = locked_phrase_folder(Some(blank.clone()), Some(disconnected.path.clone()));
        assert_eq!(stale.map(|info| info.path), Some(disconnected.path.clone()));
        assert_eq!(locked_phrase_folder(None, None), None);
        let other = FolderInfo {
            path: "/home/me/Dropbox/Old Sync".into(),
            exists: true,
            has_sync_data: true,
            ..FolderInfo::default()
        };
        assert_eq!(
            locked_phrase_folder(Some(other.clone()), Some(disconnected.path.clone())),
            Some(FolderInfo {
                path: disconnected.path.clone(),
                ..FolderInfo::default()
            })
        );
        let matching = FolderInfo {
            exists: true,
            ..disconnected.clone()
        };
        assert_eq!(
            locked_phrase_folder(Some(matching.clone()), Some(disconnected.path.clone())),
            Some(matching)
        );
        assert_eq!(locked_phrase_folder(Some(other.clone()), None), None);
        assert_eq!(locked_phrase_folder(Some(other), Some("  ".into())), None);
        for platform in [Platform::Windows, Platform::Linux, Platform::Mac] {
            assert!(
                phrase_folder_ready_on(platform, PhraseChange::None, Some(&disconnected)),
                "{platform:?}"
            );
            assert!(!phrase_folder_ready_on(
                platform,
                PhraseChange::None,
                Some(&blank)
            ));
            assert!(!phrase_folder_ready_on(
                platform,
                PhraseChange::None,
                Some(&FolderInfo::default())
            ));
            assert!(!phrase_folder_ready_on(platform, PhraseChange::None, None));
        }
        for platform in [Platform::Windows, Platform::Linux] {
            for change in [PhraseChange::PickThenEnter, PhraseChange::ChooseThenReenter] {
                assert!(
                    !phrase_folder_ready_on(platform, change, Some(&disconnected)),
                    "{platform:?} {change:?}"
                );
            }
        }
    }

    #[test]
    fn stopping_anywhere_offers_a_fresh_start_in_an_empty_folder() {
        for platform in [Platform::Mac, Platform::Windows, Platform::Linux] {
            let subtitle = stop_subtitle_on(platform);
            assert!(
                subtitle.contains("from scratch in an empty folder") && !subtitle.contains("first"),
                "{subtitle}"
            );
        }
    }

    #[test]
    fn the_mac_keeps_its_icloud_drive_copy() {
        let copy = cloud_drive_off_copy();
        if Platform::current().is_mac() {
            assert_eq!(copy.title, "iCloud Drive is off on this Mac");
        }
        assert_eq!(copy.button, "Open iCloud Settings");
        assert!(
            copy.detail
                .starts_with("Turn on iCloud Drive in System Settings")
        );
        let off = FolderInfo {
            path: "/Users/me/Library/Mobile Documents/com~apple~CloudDocs/Ardia Sync".into(),
            in_icloud: true,
            ..FolderInfo::default()
        };
        assert!(cloud_drive_off_on(Platform::Mac, Some(&off)));
        assert!(qr_note(Platform::Mac).contains("Universal Clipboard"));
    }
}

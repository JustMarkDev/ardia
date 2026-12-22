use ardia_state::{ProfileId, WindowId};
use gpui::{Context, Window};
use serde_json::Value;

use crate::host::{NativeMenuItem, TextPrompt};
use crate::settings::data::{CallReply, SettingsCall};
use crate::settings::subpages::{Sheet, open_sheet};
use crate::settings::{SETTINGS_PEOPLE_WINDOW, SettingsWindowView};

pub fn more_menu_items() -> Vec<NativeMenuItem> {
    vec![
        NativeMenuItem::new("link", "Add from a Link…", "link"),
        NativeMenuItem::new("unpacked", "Load Unpacked Extension…", "folder"),
    ]
}

pub(super) fn open_more_menu(
    view: &mut SettingsWindowView,
    profile: ProfileId,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) {
    let trigger = view
        .menu_anchors
        .borrow()
        .get("extensions-more")
        .copied()
        .unwrap_or_default();
    let choice = crate::settings::fitted_menu::Popup::show(
        &view.popup,
        view.host.as_ref(),
        more_menu_items(),
        trigger,
        view.look.p,
        window,
        cx,
    );
    cx.spawn_in(window, async move |this, cx| {
        let Ok(Some(choice)) = choice.await else {
            return;
        };
        let _ = this.update_in(cx, |view, window, cx| {
            pick_more(view, profile, &choice, window, cx);
        });
    })
    .detach();
}

fn pick_more(
    view: &mut SettingsWindowView,
    profile: ProfileId,
    choice: &str,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) {
    match choice {
        "link" => ask_for_extension_link(view, profile, window, cx),
        "unpacked" => {
            let reply = view
                .host
                .settings_call(SettingsCall::ChooseUnpackedExtension(profile));
            show_install_answer(reply, window, cx);
        }
        _ => {}
    }
}

fn ask_for_extension_link(
    view: &SettingsWindowView,
    profile: ProfileId,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) {
    let prompt = TextPrompt {
        title: "Add Extension from a Link".into(),
        message: "Paste a Chrome Web Store link or extension ID.".into(),
        value: String::new(),
        placeholder: "https://chromewebstore.google.com/detail/…".into(),
        confirm: "Add".into(),
    };
    let own = WindowId::new(SETTINGS_PEOPLE_WINDOW);
    let Some(asked) = view.host.prompt_in_window(own, prompt, window, cx) else {
        return;
    };
    cx.spawn_in(window, async move |this, cx| {
        let Some(link) = asked
            .await
            .ok()
            .flatten()
            .map(|typed| typed.trim().to_owned())
            .filter(|typed| !typed.is_empty())
        else {
            return;
        };
        let _ = this.update_in(cx, |view, window, cx| {
            let reply = view
                .host
                .settings_call(SettingsCall::AddExtensionFromLink(profile, link));
            show_install_answer(reply, window, cx);
        });
    })
    .detach();
}

fn show_install_answer(
    reply: CallReply,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) {
    cx.spawn_in(window, async move |this, cx| {
        let result = reply
            .await
            .unwrap_or_else(|_| Err("the browser didn't answer".to_owned()));
        let _ = this.update_in(cx, |view, window, cx| {
            if let Some(sheet) = install_sheet_for(&result) {
                open_sheet(view, sheet, &[], window, cx);
            }
        });
    })
    .detach();
}

pub fn install_sheet_for(result: &Result<Value, String>) -> Option<Sheet> {
    let failed = |error: String| Sheet::ExtensionInstall {
        name: String::new(),
        icon: None,
        warnings: Vec::new(),
        path: String::new(),
        error: Some(error),
        busy: false,
    };
    match result {
        Err(problem) => Some(failed(problem.clone())),
        Ok(info) => {
            if let Some(error) = info.get("error").and_then(Value::as_str) {
                return Some(failed(error.to_owned()));
            }
            let path = info.get("path").and_then(Value::as_str)?.to_owned();
            let text = |key: &str| info.get(key).and_then(Value::as_str).map(str::to_owned);
            Some(Sheet::ExtensionInstall {
                name: text("name")
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| "Extension".into()),
                icon: text("icon"),
                warnings: info
                    .get("warnings")
                    .and_then(Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default(),
                path,
                error: None,
                busy: false,
            })
        }
    }
}

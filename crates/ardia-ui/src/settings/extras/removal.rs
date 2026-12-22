use gpui::{Context, Window};

use super::RemovalNote;
use crate::host::{Confirmation, PluginCommand, PluginDetail};
use crate::plugins::model::PluginRemoval;
use crate::settings::SettingsWindowView;

pub(super) fn remove_plugin(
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
                    PluginRemoval {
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

fn removal_question(detail: &PluginDetail) -> Confirmation {
    Confirmation {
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

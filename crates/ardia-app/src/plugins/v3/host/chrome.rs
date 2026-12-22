use std::sync::Arc;

use ardia_shell::{HostModule, MountSpec, Signature};
use ardia_state::docks::{DockEdge, valid_panel_id};
use ardia_ui::chrome_slots::{Composition, SlotId, SlotPolicy, valid_panel_title};
use serde_json::{Map, Value, json};

use super::super::manifest::valid_entry;
use super::super::ui::{DockMount, SlotMount, UiOp, ViewMount};
use super::{PluginCtx, STOPPED, number_arg, options_arg, text_arg};

pub const MODULE: &str = "ardia/chrome";
pub const COMMAND: &str = "command";

pub fn policy(ctx: &PluginCtx) -> SlotPolicy {
    SlotPolicy {
        window_root: ctx.effective.window_root,
        ui_overrides: ctx.effective.ui_overrides,
    }
}

fn view_of(ctx: &Arc<PluginCtx>, options: &Map<String, Value>) -> Result<ViewMount, String> {
    let view = options
        .get("view")
        .and_then(Value::as_str)
        .filter(|view| valid_entry(view))
        .ok_or("view must be a relative .ts, .tsx, .js or .jsx path inside the plugin")?;
    let export = match options.get("export") {
        None => "default".to_owned(),
        Some(Value::String(name))
            if name == "default" || ardia_shell::host_module::is_identifier(name) =>
        {
            name.clone()
        }
        Some(_) => return Err("export must be a JavaScript export name".into()),
    };
    let runtime = ctx.runtime().ok_or(STOPPED)?;
    Ok(ViewMount {
        owner: ctx.owner(),
        runtime,
        spec: MountSpec::new(view)
            .export(export)
            .props(options.get("props").cloned().unwrap_or(json!({}))),
        live: Some(Arc::downgrade(ctx)),
    })
}

pub fn slot_mount(ctx: &Arc<PluginCtx>, options: &Map<String, Value>) -> Result<SlotMount, String> {
    let slot = options
        .get("slot")
        .and_then(Value::as_str)
        .and_then(SlotId::parse)
        .ok_or("slot must name a chrome slot like sidebar.footer")?;
    let mode = match options.get("mode") {
        None => Composition::Append,
        Some(value) => value
            .as_str()
            .and_then(Composition::parse)
            .ok_or("mode must be prepend, append, wrap or replace")?,
    };
    let priority = options
        .get("priority")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .clamp(-1000, 1000) as i32;
    let key = super::super::manifest::slot_key(Some(slot), options.get("key"))?;
    super::super::manifest::check_page(&ctx.id, slot, mode, key.as_deref())?;
    Ok(SlotMount {
        key,
        view: view_of(ctx, options)?,
        slot,
        mode,
        priority,
        policy: policy(ctx),
    })
}

pub fn dock_mount(ctx: &Arc<PluginCtx>, options: &Map<String, Value>) -> Result<DockMount, String> {
    let id = options
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| valid_panel_id(id))
        .ok_or("id must be 1 to 128 bytes with no spaces")?;
    let title = options
        .get("title")
        .and_then(Value::as_str)
        .filter(|title| !title.is_empty() && valid_panel_title(title))
        .ok_or("title must be 1 to 256 bytes")?;
    let edge = options
        .get("edge")
        .and_then(Value::as_str)
        .and_then(DockEdge::parse)
        .ok_or("edge must be left, right, top or bottom")?;
    Ok(DockMount {
        view: view_of(ctx, options)?,
        id: id.to_owned(),
        title: title.to_owned(),
        edge,
    })
}

pub fn module(ctx: &Arc<PluginCtx>) -> HostModule {
    let action_ctx = Arc::clone(ctx);
    let slot_ctx = Arc::clone(ctx);
    let dock_ctx = Arc::clone(ctx);
    let drop_ctx = Arc::clone(ctx);
    let commands_ctx = Arc::clone(ctx);
    let notify_ctx = Arc::clone(ctx);
    HostModule::new(MODULE)
        .doc("Adds views to Ardia's chrome slots and dock rails, and shows notifications.")
        .sync_fn("actions", Signature::new().returns("string[]"), |_| {
            use ardia_ui::plugins::hooks;
            let commands = ardia_state::commands::COMMANDS.iter()
                .filter(|spec| spec.command.refusal().is_none())
                .map(|spec| spec.command.id())
                .filter(|id| hooks::supported(id));
            Ok(json!(commands.chain(hooks::GESTURES.iter().copied()).collect::<Vec<_>>()))
        })
        .async_fn(
            "bindAction",
            Signature::new()
                .param("event", "string")
                .param("command", "string | null")
                .opt_param("mode", "'observe' | 'replace'")
                .returns("boolean"),
            move |args, responder| {
                if !action_ctx.alive() {
                    return responder.reject(STOPPED);
                }
                if !action_ctx
                    .manifest
                    .capabilities
                    .has(super::super::capabilities::Capability::Chrome)
                {
                    return responder.reject("Action hooks require capabilities.chrome");
                }
                let Ok(event) = text_arg(&args, 0, "event") else {
                    return responder.reject("Expected an action id");
                };
                let binding = match args.get(1) {
                    Some(Value::Null) => None,
                    Some(Value::String(command)) if action_ctx.manifest.commands.iter().any(|entry| entry.id == *command) => {
                        let replace = match args.get(2) {
                            None => false,
                            Some(Value::String(mode)) if mode == "observe" => false,
                            Some(Value::String(mode))
                                if mode == "replace"
                                    && action_ctx
                                        .manifest
                                        .capabilities
                                        .has(super::super::capabilities::Capability::UiOverrides)
                                    && action_ctx.effective.ui_overrides =>
                            {
                                true
                            }
                            _ => return responder.reject("Expected observe or replace with UI Overrides"),
                        };
                        Some((command.clone(), replace))
                    }
                    _ => return responder.reject("Expected a declared plugin command or null"),
                };
                action_ctx.ui.send(UiOp::ActionHook {
                    owner: action_ctx.owner(),
                    event,
                    binding,
                    live: Some(Arc::downgrade(&action_ctx)),
                    reply: responder,
                });
            },
        )
        .sync_fn(
            "slots",
            Signature::new().returns("{ slot: string; keyed: boolean; layout: 'layers' | 'row' | 'column' }[]"),
            |_| Ok(Value::Array(SlotId::ALL.iter().map(|slot| json!({
                "slot": slot.as_str(), "keyed": slot.accepts_key(),
                "layout": if slot.layered() { "layers" } else if slot.horizontal() { "row" } else { "column" }
            })).collect())),
        )
        .async_fn(
            "registerSlot",
            Signature::new()
                .param(
                    "options",
                    "{ slot: string; key?: string; mode?: \"prepend\" | \"append\" | \"wrap\" | \"replace\"; view: string; export?: string; props?: unknown; priority?: number }",
                )
                .returns("number"),
            move |args, responder| {
                if !slot_ctx.alive() {
                    return responder.reject(STOPPED);
                }
                match slot_mount(&slot_ctx, &options_arg(&args, 0)) {
                    Ok(mount) => slot_ctx
                        .ui
                        .send(UiOp::Slot(Box::new(mount), Some(responder))),
                    Err(problem) => responder.reject(problem),
                }
            },
        )
        .async_fn(
            "registerDock",
            Signature::new()
                .param(
                    "options",
                    "{ id: string; title: string; edge: \"left\" | \"right\" | \"top\" | \"bottom\"; view: string; export?: string; props?: unknown }",
                )
                .returns("number"),
            move |args, responder| {
                if !dock_ctx.alive() {
                    return responder.reject(STOPPED);
                }
                match dock_mount(&dock_ctx, &options_arg(&args, 0)) {
                    Ok(mount) => dock_ctx
                        .ui
                        .send(UiOp::Dock(Box::new(mount), Some(responder))),
                    Err(problem) => responder.reject(problem),
                }
            },
        )
        .async_fn(
            "unregister",
            Signature::new().param("handle", "number").returns("boolean"),
            move |args, responder| match number_arg(&args, 0, "handle") {
                Ok(handle) => drop_ctx.ui.send(UiOp::Unmount {
                    owner: drop_ctx.owner(),
                    handle,
                    reply: Some(responder),
                }),
                Err(problem) => responder.reject(problem),
            },
        )
        .sync_fn(
            "commands",
            Signature::new().returns("{ id: string; title: string }[]"),
            move |_| {
                Ok(Value::Array(
                    commands_ctx
                        .manifest
                        .commands
                        .iter()
                        .map(|command| json!({ "id": command.id, "title": command.title }))
                        .collect(),
                ))
            },
        )
        .async_fn(
            "notify",
            Signature::new()
                .param("title", "string")
                .param("body", "string")
                .returns("void"),
            move |args, responder| {
                let raw_title = match text_arg(&args, 0, "title") {
                    Ok(title) if !title.is_empty() && title.len() <= 200 => title,
                    _ => return responder.reject("title must be 1 to 200 bytes"),
                };
                let (title, body) = sanitize_toast(
                    &raw_title,
                    args.get(1).and_then(Value::as_str).unwrap_or_default(),
                );
                if title.is_empty() {
                    return responder.reject("title must hold visible text");
                }
                let heading = format!(
                    "{}: {title}",
                    crate::control_doorbell::prompt_text(&notify_ctx.manifest.name, 100)
                );
                notify_ctx.env.toast(&heading, &body);
                responder.resolve(Value::Null);
            },
        )
        .event(COMMAND, "{ command: string }")
}

fn sanitize_toast(title: &str, body: &str) -> (String, String) {
    (
        crate::control_doorbell::prompt_text(title, 200),
        crate::control_doorbell::prompt_text(body, 1000),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_sanitizer_strips_control_and_bidi_characters() {
        let (title, body) =
            sanitize_toast("Alert\n\u{202e}spoof", "line1\r\nline2\u{200f}\u{0000}");
        assert_eq!(title, "Alertspoof");
        assert_eq!(body, "line1line2");
        let (_, long_body) = sanitize_toast("ok", &"a".repeat(5000));
        assert_eq!(long_body.chars().count(), 1000);
        assert!(long_body.ends_with('…'));
    }
}

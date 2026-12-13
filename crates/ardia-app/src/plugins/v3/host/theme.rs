use std::sync::Arc;

use ardia_shell::{HostModule, Signature};
use serde_json::{Value, json};

use super::super::pillars::{OVERRIDES, Pillars};
use super::super::themes::{Override, PluginThemes, parse_override};
use super::{PluginCtx, STOPPED, text_arg};

pub const MODULE: &str = "ardia/theme";
pub const CHANGED: &str = "changed";
pub const UI_OVERRIDES_OFF: &str =
    "turn on UI Overrides for this plugin in Settings › Plugins to change Ardia's theme";

const OVERRIDE_TS: &str = "string | null | { mode?: \"light\" | \"dark\" | \"any\"; tokens?: Record<string, string | number>; type?: { family?: string; mono?: string; scale?: number; sizes?: Record<string, number>; weights?: Record<string, number | string> }; metrics?: { rowHeight?: number; rowGap?: number; pinnedHeight?: number; sidebarWidth?: number; radius?: Record<string, number> }; layout?: { hide?: string[]; addressField?: 'top' | 'bottom'; newTab?: 'top' | 'bottom' }; icons?: Record<string, string>; spacingScale?: number; motion?: { durationScale?: number; responseScale?: number; dampingScale?: number }; glass?: { intensity?: number; tint?: string }; backdrop?: { tint?: string; grain?: number; shadow?: number } }";

pub fn resolve(
    pillars: &Pillars,
    given: Option<&Value>,
) -> Result<(String, Option<Override>), String> {
    match given {
        None | Some(Value::Null) => Ok((String::new(), None)),
        Some(Value::String(id)) => {
            let theme = pillars
                .manifest()
                .contributions
                .themes
                .iter()
                .find(|theme| &theme.id == id)
                .ok_or_else(|| format!("there's no contributed theme {id}"))?;
            let spec: Value =
                serde_json::from_str(&theme.spec).map_err(|error| error.to_string())?;
            let overlay = parse_override(&spec).map_err(|problems| problems.join("; "))?;
            Ok((theme.id.clone(), Some(overlay)))
        }
        Some(spec) => parse_override(spec)
            .map(|overlay| ("runtime".to_owned(), Some(overlay)))
            .map_err(|problems| problems.join("; ")),
    }
}

fn granted(ctx: &PluginCtx, pillars: Option<&Arc<Pillars>>) -> Result<Arc<Pillars>, String> {
    if !ctx.alive() {
        return Err(STOPPED.into());
    }
    pillars
        .filter(|pillars| pillars.ui_overrides() && !pillars.is_retired())
        .cloned()
        .ok_or_else(|| UI_OVERRIDES_OFF.into())
}

pub fn module(ctx: &Arc<PluginCtx>, pillars: Option<&Arc<Pillars>>) -> HostModule {
    let theme = Arc::clone(&ctx.theme);
    let dark = Arc::clone(&ctx.theme);
    let apply = (Arc::clone(ctx), pillars.cloned());
    let site = (Arc::clone(ctx), pillars.cloned());
    let clear = (Arc::clone(ctx), pillars.cloned());
    let list = pillars.cloned();
    HostModule::new(MODULE)
        .doc("Ardia's active theme tokens, light or dark mode, and this plugin's live theme overrides.")
        .sync_fn(
            "current",
            Signature::new()
                .returns("{ dark: boolean; tokens: Record<string, string>; revision: number }"),
            move |_| Ok(theme.read().to_json()),
        )
        .sync_fn("isDark", Signature::new().returns("boolean"), move |_| {
            Ok(Value::Bool(dark.read().dark))
        })
        .sync_fn(
            "apply",
            Signature::new().param("spec", OVERRIDE_TS).returns("boolean"),
            move |args| {
                let pillars = granted(&apply.0, apply.1.as_ref())?;
                let (label, overlay) = resolve(&pillars, args.first())?;
                let generation = pillars.generation();
                let themes = pillars.themes();
                Ok(Value::Bool(themes.set_base(&pillars.id, Some(generation), &label, overlay)))
            },
        )
        .sync_fn(
            "applyForSite",
            Signature::new()
                .param("site", "string")
                .param("spec", OVERRIDE_TS)
                .returns("boolean"),
            move |args| {
                let pillars = granted(&site.0, site.1.as_ref())?;
                let host = text_arg(&args, 0, "site")?;
                let (label, overlay) = resolve(&pillars, args.get(1))?;
                pillars
                    .themes()
                    .set_site(&pillars.id, Some(pillars.generation()), &host, &label, overlay)
                    .map(Value::Bool)
            },
        )
        .sync_fn("clear", Signature::new().returns("boolean"), move |_| {
            let pillars = granted(&clear.0, clear.1.as_ref())?;
            Ok(Value::Bool(
                pillars
                    .themes()
                    .replace(&pillars.id, Some(pillars.generation()), PluginThemes::default()),
            ))
        })
        .sync_fn(
            "list",
            Signature::new().returns("{ contributed: { id: string; name: string; sites: string[] }[]; overrides: unknown }"),
            move |_| {
                let Some(pillars) = list.as_ref() else {
                    return Ok(json!({ "contributed": [], "overrides": null }));
                };
                let contributed: Vec<Value> = pillars
                    .manifest()
                    .contributions
                    .themes
                    .iter()
                    .map(|theme| json!({ "id": theme.id, "name": theme.name, "sites": theme.sites }))
                    .collect();
                Ok(json!({
                    "contributed": contributed,
                    "overrides": pillars.themes().describe(&pillars.id),
                }))
            },
        )
        .event(
            CHANGED,
            "{ dark: boolean; tokens: Record<string, string>; revision: number }",
        )
        .event(OVERRIDES, "{ active: boolean; layered: boolean }")
}

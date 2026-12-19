//! A document's scripts as one report, for a person, an agent or a UI: what it carries, where
//! each script sits, and which form fields have actions. Static reading only: nothing here runs a
//! script, opens a URI, prints or launches anything.

use crate::edit::forms;
use crate::pdf::doc::EditDoc;
use crate::pdf::obj::{Dict, Obj};
use reader_core::action::{ActionChain, DocumentAction};
use schemars::JsonSchema;
use serde::Serialize;
use std::collections::HashMap;

/// The characters of a script shown without `--source`.
const PREVIEW_CHARS: usize = 200;

/// One script's text, its byte length and a one-line preview (always), and its source when asked.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct ScriptText {
    /// The source's length in bytes.
    pub bytes: usize,
    /// Its first line's worth of text, whitespace collapsed.
    pub preview: String,
    /// The whole source when the caller asked for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl ScriptText {
    fn new(text: &str, source: bool) -> ScriptText {
        let preview: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(PREVIEW_CHARS).collect();
        ScriptText { bytes: text.len(), preview, source: source.then(|| text.to_string()) }
    }
}

/// One `/Names /JavaScript` entry, in tree order.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct NamedScript {
    pub name: String,
    pub script: ScriptText,
}

/// The catalog's `/OpenAction`.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct OpenActionReport {
    /// Whether the action, or one it chains to, is JavaScript.
    pub javascript: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub script: Option<ScriptText>,
}

/// One additional action (`/AA`) trigger and its script.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct TriggerScript {
    /// The trigger's PDF key (`WS`, `O`, `C`, `K`, `V`, `F`, `A`, `U`, ...).
    pub trigger: String,
    pub script: ScriptText,
}

/// A page's additional action.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct PageTriggerScript {
    /// The page, 1-based.
    pub page: usize,
    pub trigger: String,
    pub script: ScriptText,
}

/// A form field's actions, and its place in the calculation order.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct FieldScripts {
    pub name: String,
    /// Its index in `/CO`, 0-based, when it is listed there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calculate_index: Option<usize>,
    pub triggers: Vec<TriggerScript>,
}

/// The form's `/CO` order (names, or none for an object that isn't a terminal field) and the
/// fields that carry actions.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct FieldActionsReport {
    pub calculation_order: Vec<Option<String>>,
    pub fields: Vec<FieldScripts>,
}

/// `reader.scripts/1`'s body: everything a document's scripts are, read without running one.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct ScriptsReport {
    pub has_scripts: bool,
    /// How many scripts the document carries.
    pub count: usize,
    /// The form is also XFA (its scripts are not read here).
    pub xfa: bool,
    /// True when action collection stopped early because a count, node, or byte cap was hit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    pub names: Vec<NamedScript>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_action: Option<OpenActionReport>,
    pub document_aa: Vec<TriggerScript>,
    pub page_aa: Vec<PageTriggerScript>,
    pub field_actions: FieldActionsReport,
}

/// Read every script a document carries, in the order a viewer would meet it. Nothing runs.
pub fn script_inventory(doc: &EditDoc, source: bool) -> ScriptsReport {
    let actions = super::parse::document_actions(doc);
    let names: Vec<NamedScript> = actions.names.iter().map(|(name, text)| NamedScript { name: name.clone(), script: ScriptText::new(text, source) }).collect();
    let open_action = actions.open_action.as_ref().map(|chain| {
        let js = first_js(chain).filter(|s| !s.is_empty());
        OpenActionReport { javascript: js.is_some(), script: js.map(|s| ScriptText::new(s, source)) }
    });
    let document_aa = aa_scripts(doc, source);
    let page_aa = page_scripts(doc, source);
    let (calculation_order, fields) = field_scripts(doc, source);
    let count = actions.scripts.len();
    let xfa = doc.catalog().and_then(|c| doc.dget(&c, b"AcroForm")).and_then(|a| a.as_dict().cloned()).is_some_and(|af| af.get(b"XFA").is_some());
    ScriptsReport { has_scripts: count > 0, count, xfa, truncated: actions.truncated, names, open_action, document_aa, page_aa, field_actions: FieldActionsReport { calculation_order, fields } }
}

/// The first JavaScript action in a chain (depth first), if any.
fn first_js(chain: &ActionChain) -> Option<&str> {
    match &chain.action {
        DocumentAction::JavaScript { source } => Some(source),
        _ => chain.next.iter().find_map(first_js),
    }
}

/// The JavaScript actions of an action object, in chain order.
fn chain_scripts(doc: &EditDoc, value: &Obj, out: &mut Vec<String>) {
    let Some(chain) = super::parse::action_chain(doc, value) else { return };
    let mut stack = vec![&chain];
    while let Some(c) = stack.pop() {
        if let DocumentAction::JavaScript { source } = &c.action
            && !source.is_empty()
        {
            out.push(source.clone());
        }
        stack.extend(c.next.iter().rev());
    }
}

/// A dictionary's `/AA` scripts, keyed by their actions' PDF names.
fn aa_of(doc: &EditDoc, dict: &Dict) -> Vec<(String, String)> {
    let Some(Obj::Dict(aa)) = doc.dget(dict, b"AA") else { return Vec::new() };
    let mut out = Vec::new();
    // Regression guard (T03-001): cap `/AA` entries inspected per dictionary.
    for (key, value) in aa.iter().take(super::parse::MAX_AA_ENTRIES) {
        let key = String::from_utf8_lossy(key).into_owned();
        let mut scripts = Vec::new();
        chain_scripts(doc, value, &mut scripts);
        for source in scripts {
            out.push((key.clone(), source));
        }
    }
    out
}

fn triggers(doc: &EditDoc, dict: &Dict, source: bool) -> Vec<TriggerScript> {
    aa_of(doc, dict).into_iter().map(|(trigger, text)| TriggerScript { trigger, script: ScriptText::new(&text, source) }).collect()
}

/// The catalog's own `/AA`.
fn aa_scripts(doc: &EditDoc, source: bool) -> Vec<TriggerScript> {
    let Some(cat) = doc.catalog() else { return Vec::new() };
    triggers(doc, &cat, source)
}

fn page_scripts(doc: &EditDoc, source: bool) -> Vec<PageTriggerScript> {
    let mut out = Vec::new();
    for page in 0..doc.page_count() {
        let Some(dict) = doc.page(page).ok().and_then(|r| doc.get_dict(r)) else { continue };
        for t in triggers(doc, &dict, source) {
            out.push(PageTriggerScript { page: page + 1, trigger: t.trigger, script: t.script });
        }
    }
    out
}

fn field_scripts(doc: &EditDoc, source: bool) -> (Vec<Option<String>>, Vec<FieldScripts>) {
    let all = forms::fields(doc);
    let by_ref: HashMap<_, _> = all.iter().map(|f| (f.field, f.name.clone())).collect();
    let order: Vec<Option<String>> = forms::calculation_order(doc).into_iter().map(|r| by_ref.get(&r).cloned()).collect();
    let mut fields = Vec::new();
    for f in &all {
        let mut found = Vec::new();
        for (key, chain) in &f.actions {
            let mut stack = vec![chain];
            while let Some(c) = stack.pop() {
                if let DocumentAction::JavaScript { source: text } = &c.action
                    && !text.is_empty()
                {
                    found.push(TriggerScript { trigger: key.clone(), script: ScriptText::new(text, source) });
                }
                stack.extend(c.next.iter().rev());
            }
        }
        // `f.actions` already collects `/A` and `/AA` from the field and every widget, deduplicated.
        if found.is_empty() {
            continue;
        }
        let calculate_index = order.iter().position(|n| n.as_deref() == Some(f.name.as_str()));
        fields.push(FieldScripts { name: f.name.clone(), calculate_index, triggers: found });
    }
    (order, fields)
}

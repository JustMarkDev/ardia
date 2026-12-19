//! Interactive form fields (AcroForm).

use super::{Inspector, id_str, name, page_transform, rect_of, text, user_rect};
use crate::util::{decode_text, rect4};
use hayro_interpret::hayro_syntax::object::{Array, Dict, Object, ObjectIdentifier};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct Form {
    pub fields: Vec<Field>,
    /// The document also has an XFA form (dynamic forms this tool doesn't render or fill).
    pub xfa: bool,
    /// Viewers should regenerate field appearances.
    pub need_appearances: bool,
    /// The document carries digital signatures (`/SigFlags` bit 1).
    pub signatures_exist: bool,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct Field {
    /// Fully qualified name: the partial names from the root, joined by dots.
    pub name: String,
    /// `text`, `checkbox`, `radio`, `button`, `combo`, `list`, `signature`, or `unknown`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The current value: text, the selected option(s), or a check box's on-state (`Off` when unchecked).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<serde_json::Value>,
    /// Check boxes and radio buttons: whether one is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
    /// Choices (combo and list boxes) or on-state names (check boxes and radio buttons).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    /// `/TU`: the name shown to users (tooltip).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    /// `/Ff` bit 4: a submit doesn't send its value.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_export: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub multiline: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub password: bool,
    /// A text field set one character per cell (`/Ff` bit 25, with `/MaxLen`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub comb: bool,
    /// `/Q`: 0 left, 1 centre, 2 right.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<i32>,
    /// A list box's `/TI`: the first option shown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_index: Option<i32>,
    /// Combo and list boxes: each option's export value and the text shown.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
    /// A list box's `/I`: the chosen options' indices.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub selected: Vec<usize>,
    /// `/MaxLen`, inherited.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_len: Option<i32>,
    /// `/DA`, inherited: the font and colour its text is drawn in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_appearance: Option<String>,
    /// The triggers of its `/AA` (inherited): `K` keystroke, `F` format, `V` validate, `C` calculate.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<String>,
    /// Signature fields: signed (has a value).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signed: Option<bool>,
    /// Where it appears; a field can have several widgets (radio groups, repeated fields). Empty
    /// for a field with no widget of its own (a calculated total a script reads and writes).
    pub widgets: Vec<Widget>,
}

/// A choice's export value and its displayed text.
#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct Choice {
    pub export: String,
    pub display: String,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct Widget {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
    pub rect: [f32; 4],
    /// The on-state this widget sets (check boxes and radio buttons).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_state: Option<String>,
    /// The widget's own `/Ff` bit 1 (a field's own read-only flag is the field's).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    /// `/AS`: the appearance state it shows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// `/F`: its annotation flags (bit 2 hidden, bit 3 print, bit 6 not shown).
    #[serde(skip_serializing_if = "is_zero")]
    pub flags: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// Inheritable field attributes.
#[derive(Clone, Default)]
struct Inherit {
    name: String,
    ft: Option<String>,
    ff: i32,
}

fn value_json(o: Option<Object<'_>>) -> Option<serde_json::Value> {
    match o? {
        Object::String(s) => Some(serde_json::Value::String(decode_text(&s))),
        Object::Name(n) => Some(serde_json::Value::String(String::from_utf8_lossy(&n).into_owned())),
        Object::Array(a) => Some(serde_json::Value::Array(a.iter::<Object<'_>>().filter_map(|o| value_json(Some(o))).collect())),
        Object::Number(n) => Some(serde_json::json!(n.as_f64())),
        Object::Stream(s) => s.decoded().ok().map(|d| serde_json::Value::String(String::from_utf8_lossy(&d).into_owned())),
        _ => None,
    }
}

impl Inspector {
    fn widget_pages(&self) -> HashMap<ObjectIdentifier, usize> {
        let mut m = HashMap::new();
        for (i, p) in self.pdf.pages().iter().enumerate() {
            if let Some(a) = p.raw().get::<Array<'_>>(b"Annots") {
                for r in a.raw_iter().filter_map(|m| m.as_obj_ref()) {
                    m.insert(r.into(), i);
                }
            }
        }
        m
    }

    /// The fully qualified field name of a widget or field dictionary.
    pub(crate) fn field_name(&self, d: &Dict<'_>) -> Option<String> {
        let mut parts = Vec::new();
        let mut cur = Some(d.clone());
        let mut n = 0;
        while let Some(c) = cur {
            if n > 64 {
                break;
            }
            n += 1;
            if let Some(t) = text(&c, b"T") {
                parts.push(t);
            }
            cur = c.get::<Dict<'_>>(b"Parent");
        }
        if parts.is_empty() {
            return None;
        }
        parts.reverse();
        Some(parts.join("."))
    }

    pub(crate) fn form_summary(&self) -> (usize, bool, usize) {
        let Some(af) = self.catalog().and_then(|c| c.get::<Dict<'_>>(b"AcroForm")) else { return (0, false, 0) };
        let f = self.form();
        let sigs = f.fields.iter().filter(|f| f.kind == "signature" && f.signed == Some(true)).count();
        (f.fields.len(), af.contains_key(b"XFA"), sigs)
    }

    /// Every terminal field of the form, in document order.
    pub fn form(&self) -> Form {
        let empty = Form { fields: vec![], xfa: false, need_appearances: false, signatures_exist: false };
        let Some(af) = self.catalog().and_then(|c| c.get::<Dict<'_>>(b"AcroForm")) else { return empty };
        let pages = self.widget_pages();
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        if let Some(fields) = af.get::<Array<'_>>(b"Fields") {
            for f in fields.iter::<Dict<'_>>() {
                self.field(&f, &Inherit::default(), &pages, &mut seen, &mut out, 0);
            }
        }
        Form {
            fields: out,
            xfa: af.contains_key(b"XFA"),
            need_appearances: af.get::<bool>(b"NeedAppearances").unwrap_or(false),
            signatures_exist: af.get::<i32>(b"SigFlags").unwrap_or(0) & 1 != 0,
        }
    }

    fn field(&self, d: &Dict<'_>, parent: &Inherit, pages: &HashMap<ObjectIdentifier, usize>, seen: &mut HashSet<ObjectIdentifier>, out: &mut Vec<Field>, depth: usize) {
        if depth > 32 {
            return;
        }
        if let Some(id) = d.obj_id()
            && !seen.insert(id)
        {
            return;
        }
        let mut inh = parent.clone();
        if let Some(t) = text(d, b"T") {
            inh.name = if inh.name.is_empty() { t } else { format!("{}.{t}", inh.name) };
        }
        if let Some(ft) = name(d, b"FT") {
            inh.ft = Some(ft);
        }
        if let Some(ff) = d.get::<i32>(b"Ff") {
            inh.ff = ff;
        }
        // Kids with their own names are child fields; kids without are this field's widgets.
        let kids: Vec<Dict<'_>> = d.get::<Array<'_>>(b"Kids").map(|a| a.iter::<Dict<'_>>().collect()).unwrap_or_default();
        let (children, widgets): (Vec<_>, Vec<_>) = kids.into_iter().partition(|k| k.contains_key(b"T"));
        for c in &children {
            self.field(c, &inh, pages, seen, out, depth + 1);
        }
        let mut widgets: Vec<Dict<'_>> = widgets;
        if name(d, b"Subtype").as_deref() == Some("Widget") {
            widgets.insert(0, d.clone());
        }
        if widgets.is_empty() && !children.is_empty() {
            return;
        }
        let ft = inh.ft.clone().unwrap_or_default();
        let ff = inh.ff;
        let kind = match ft.as_str() {
            "Tx" => "text",
            "Btn" if ff & (1 << 16) != 0 => "button",
            "Btn" if ff & (1 << 15) != 0 => "radio",
            "Btn" => "checkbox",
            "Ch" if ff & (1 << 17) != 0 => "combo",
            "Ch" => "list",
            "Sig" => "signature",
            _ => "unknown",
        };
        // Values inherit too: walk up until one is found.
        let lookup = |key: &[u8]| -> Option<serde_json::Value> {
            let mut cur = Some(d.clone());
            let mut n = 0;
            while let Some(c) = cur {
                if n > 32 {
                    break;
                }
                n += 1;
                if let Some(v) = c.get::<Object<'_>>(key) {
                    return value_json(Some(v));
                }
                cur = c.get::<Dict<'_>>(b"Parent");
            }
            None
        };
        let value = if kind == "signature" { None } else { lookup(b"V") };
        let on_state = |w: &Dict<'_>| -> Option<String> {
            let n = w.get::<Dict<'_>>(b"AP")?.get::<Dict<'_>>(b"N")?;
            let mut names: Vec<String> = n.keys().map(|k| String::from_utf8_lossy(&k).into_owned()).filter(|k| k != "Off" && !k.is_empty()).collect();
            names.sort();
            names.into_iter().next()
        };
        let mut options: Vec<String> = Vec::new();
        let mut choices: Vec<Choice> = Vec::new();
        if kind == "combo" || kind == "list" {
            // /Opt is inheritable: a parent field's list is the child's.
            if let Some(serde_json::Value::Array(opt)) = lookup(b"Opt") {
                for o in opt {
                    match o {
                        serde_json::Value::String(t) => {
                            options.push(t.clone());
                            choices.push(Choice { export: t.clone(), display: t });
                        }
                        serde_json::Value::Array(pair) => {
                            let text = |v: Option<&serde_json::Value>| v.and_then(|x| x.as_str()).map(str::to_string);
                            let export = text(pair.first());
                            let display = text(pair.get(1)).or_else(|| export.clone());
                            if let Some(display) = display {
                                options.push(display.clone());
                                choices.push(Choice { export: export.unwrap_or_else(|| display.clone()), display });
                            }
                        }
                        _ => {}
                    }
                }
            }
        } else if kind == "checkbox" || kind == "radio" {
            for w in &widgets {
                if let Some(s) = on_state(w)
                    && !options.contains(&s)
                {
                    options.push(s);
                }
            }
        }
        // /AA is inheritable too: the nearest field's triggers (or its parent's) name the scripts.
        let actions = {
            let mut cur = Some(d.clone());
            let mut found = Vec::new();
            let mut n = 0;
            while let Some(c) = cur {
                if n > 32 {
                    break;
                }
                n += 1;
                if let Some(aa) = c.get::<Dict<'_>>(b"AA") {
                    found = aa.keys().map(|k| String::from_utf8_lossy(&k).into_owned()).collect();
                    break;
                }
                cur = c.get::<Dict<'_>>(b"Parent");
            }
            found
        };
        let selected = match lookup(b"I") {
            Some(serde_json::Value::Array(a)) => a.iter().filter_map(|v| v.as_f64()).filter(|i| *i >= 0.0).map(|i| i as usize).collect(),
            _ => Vec::new(),
        };
        let checked = matches!(kind, "checkbox" | "radio").then(|| value.as_ref().and_then(|v| v.as_str()).is_some_and(|v| v != "Off" && !v.is_empty()));
        out.push(Field {
            name: inh.name.clone(),
            kind: kind.into(),
            default: lookup(b"DV"),
            checked,
            options,
            label: lookup(b"TU").and_then(|v| v.as_str().map(str::to_string)),
            read_only: ff & 1 != 0,
            required: ff & 2 != 0,
            no_export: ff & 4 != 0,
            multiline: kind == "text" && ff & (1 << 12) != 0,
            password: kind == "text" && ff & (1 << 13) != 0,
            comb: kind == "text" && ff & (1 << 24) != 0,
            align: lookup(b"Q").and_then(|v| v.as_f64()).map(|v| v as i32),
            top_index: (kind == "list").then(|| lookup(b"TI").and_then(|v| v.as_f64()).map(|v| v as i32)).flatten(),
            choices,
            selected,
            max_len: lookup(b"MaxLen").and_then(|v| v.as_f64()).map(|v| v as i32),
            default_appearance: lookup(b"DA").and_then(|v| v.as_str().map(str::to_string)),
            actions,
            signed: (kind == "signature").then(|| d.contains_key(b"V")),
            widgets: widgets
                .iter()
                .map(|w| {
                    let page = w.obj_id().and_then(|id| pages.get(&id).copied()).or_else(|| w.get_ref(b"P").and_then(|r| self.page_index(r.into())));
                    let rect = match (page.and_then(|p| self.pdf.pages().get(p)), rect_of(w, b"Rect")) {
                        (Some(p), Some(r)) => rect4(user_rect(page_transform(p), r)),
                        (None, Some(r)) => r.map(crate::util::r2),
                        _ => [0.0; 4],
                    };
                    Widget {
                        page: page.map(|p| p + 1),
                        rect,
                        on_state: if kind == "checkbox" || kind == "radio" { on_state(w) } else { None },
                        read_only: w.get::<i32>(b"Ff").unwrap_or(0) & 1 != 0,
                        state: name(w, b"AS"),
                        flags: w.get::<i32>(b"F").unwrap_or(0).max(0) as u32,
                        id: w.obj_id().map(id_str),
                    }
                })
                .collect(),
            value,
        });
    }
}

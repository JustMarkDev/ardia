use std::collections::HashSet;

use parking_lot::RwLock;
use serde_json::Value;

use crate::types::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NewBrowserWindow {
    Refuse,
    Create,
    Use(EngineWindowId),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FilePanelAsk {
    pub save: bool,
    pub multiple: bool,
    pub files: bool,
    pub message: bool,
    pub accessory: bool,
    pub name: String,
}

impl FilePanelAsk {
    pub fn from_question(question: &Value) -> Self {
        let flag = |key: &str| question.get(key).and_then(Value::as_bool).unwrap_or(false);
        Self {
            save: flag("save"),
            multiple: flag("multiple"),
            files: question
                .get("files")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            message: flag("message"),
            accessory: flag("accessory"),
            name: question
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileChooserAsk {
    pub multiple: bool,
    pub files: bool,
    pub main_frame: bool,
    pub origin: String,
    pub documents: i32,
    pub window: Option<EngineWindowId>,
}

impl FileChooserAsk {
    pub fn from_question(question: &Value) -> Option<Self> {
        let (multiple, files) = match question.get("mode").and_then(Value::as_str)? {
            "open" => (false, true),
            "openMultiple" => (true, true),
            "folder" => (false, false),
            _ => return None,
        };
        let documents = question.get("documents").and_then(Value::as_i64)?;
        Some(Self {
            multiple,
            files,
            main_frame: question
                .get("mainFrame")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            origin: question
                .get("origin")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            documents: i32::try_from(documents).ok()?,
            window: question
                .get("window")
                .and_then(Value::as_u64)
                .and_then(EngineWindowId::from_raw),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArmedPanel {
    NotArmed,
    Cancel,
    Chose(Vec<String>),
}

impl ArmedPanel {
    pub fn to_answer(&self) -> Value {
        match self {
            Self::NotArmed => Value::Null,
            Self::Cancel => serde_json::json!({ "handled": true, "paths": [] }),
            Self::Chose(paths) => serde_json::json!({ "handled": true, "paths": paths }),
        }
    }
}

pub trait HostPolicy: Send + Sync {
    fn new_browser_window(
        &self,
        profile: Option<EngineProfileId>,
        kind: NewBrowserKind,
    ) -> NewBrowserWindow {
        let _ = profile;
        match kind {
            NewBrowserKind::Normal | NewBrowserKind::Popup => NewBrowserWindow::Create,
            NewBrowserKind::App | NewBrowserKind::Devtools | NewBrowserKind::Other => {
                NewBrowserWindow::Refuse
            }
        }
    }

    fn is_reserved_key(&self, chord: &KeyChord) -> bool {
        let _ = chord;
        false
    }

    fn window_should_close(&self, window: EngineWindowId) -> bool {
        let _ = window;
        true
    }

    fn pre_handle_key(&self, window: EngineWindowId, event: &KeyEvent) -> bool {
        let _ = (window, event);
        false
    }

    fn handle_key(&self, window: EngineWindowId, event: &KeyEvent) -> bool {
        let _ = (window, event);
        false
    }

    fn takes_extension_popup(&self, tab: Option<EngineTabId>, popup: &Value) -> bool {
        let _ = popup;
        tab.is_some()
    }

    fn takes_extension_shortcut(&self, tab: Option<EngineTabId>, shortcut: &Value) -> bool {
        let _ = shortcut;
        tab.is_some()
    }

    fn context_menu_items(
        &self,
        tab: EngineTabId,
        target: &ContextMenuTarget,
    ) -> Vec<ContextMenuItem> {
        let _ = (tab, target);
        Vec::new()
    }

    fn run_context_menu(&self, tab: EngineTabId, menu: &Value) -> Option<Value> {
        let _ = (tab, menu);
        None
    }

    fn link_to_copy(&self, tab: EngineTabId, link: &str) -> Option<String> {
        let _ = (tab, link);
        None
    }

    fn menu_item_enabled(&self, command: &str, arg: Option<&str>) -> bool {
        let _ = arg;
        command != "noop"
    }

    fn armed_file_panel(&self, window: EngineWindowId, ask: &FilePanelAsk) -> ArmedPanel {
        let _ = (window, ask);
        ArmedPanel::NotArmed
    }

    fn armed_file_chooser(&self, tab: EngineTabId, ask: &FileChooserAsk) -> ArmedPanel {
        let _ = (tab, ask);
        ArmedPanel::NotArmed
    }

    fn dialog_parent(&self) -> Option<u64> {
        None
    }

    fn holds_terminate(&self) -> bool {
        false
    }
}

#[derive(Debug, Default)]
pub struct DefaultPolicy {
    reserved: RwLock<HashSet<KeyChord>>,
}

impl DefaultPolicy {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_reserved_shortcuts(&self, chords: impl IntoIterator<Item = KeyChord>) {
        *self.reserved.write() = chords.into_iter().map(|chord| chord.normalized()).collect();
    }

    pub fn reserved_shortcut_count(&self) -> usize {
        self.reserved.read().len()
    }
}

impl HostPolicy for DefaultPolicy {
    fn is_reserved_key(&self, chord: &KeyChord) -> bool {
        self.reserved.read().contains(&chord.normalized())
    }
}

fn key_event(question: &Value) -> Option<KeyEvent> {
    question
        .get("event")
        .and_then(|event| serde_json::from_value(event.clone()).ok())
}

pub fn decide(
    policy: &dyn HostPolicy,
    listening: &dyn Fn() -> bool,
    question: &Value,
) -> Option<bool> {
    let window = question
        .get("window")
        .and_then(Value::as_u64)
        .and_then(EngineWindowId::from_raw);
    let tab = question
        .get("tab")
        .and_then(Value::as_u64)
        .and_then(EngineTabId::from_raw);
    let payload = question.get("payload").cloned().unwrap_or(Value::Null);
    Some(match question.get("question")?.as_str()? {
        "listening" => listening(),
        "reservedKey" => {
            let modifiers = Modifiers(
                question
                    .get("modifiers")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32,
            );
            ["key", "unshiftedKey"]
                .iter()
                .filter_map(|field| question.get(*field).and_then(Value::as_str))
                .any(|key| {
                    !key.is_empty() && policy.is_reserved_key(&KeyChord::new(key, modifiers))
                })
        }
        "reservedKeyEvent" => policy.is_reserved_key(&key_event(question)?.chord()),
        "windowShouldClose" => policy.window_should_close(window?),
        "preHandleKey" => policy.pre_handle_key(window?, &key_event(question)?),
        "handleKey" => policy.handle_key(window?, &key_event(question)?),
        "extensionActionPopup" => listening() && policy.takes_extension_popup(tab, &payload),
        "extensionActionShortcut" => listening() && policy.takes_extension_shortcut(tab, &payload),
        "holdsTerminate" => policy.holds_terminate(),
        "validateMenuItem" => policy.menu_item_enabled(
            question.get("command")?.as_str()?,
            question.get("arg").and_then(Value::as_str),
        ),
        _ => return None,
    })
}

pub fn answer_json(policy: &dyn HostPolicy, question: &Value) -> Option<Value> {
    if question.get("question")?.as_str()? == "armedFilePanel" {
        let window = question
            .get("window")
            .and_then(Value::as_u64)
            .and_then(EngineWindowId::from_raw)?;
        let ask = FilePanelAsk::from_question(question);
        return Some(policy.armed_file_panel(window, &ask).to_answer());
    }
    let tab = question
        .get("tab")
        .and_then(Value::as_u64)
        .and_then(EngineTabId::from_raw)?;
    match question.get("question")?.as_str()? {
        "armedFileChooser" => {
            let ask = FileChooserAsk::from_question(question)?;
            Some(policy.armed_file_chooser(tab, &ask).to_answer())
        }
        "contextMenuItems" => {
            let value = question
                .get("value")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let target = match question.get("on").and_then(Value::as_str)? {
                "selection" => ContextMenuTarget::Selection(value),
                "page" => ContextMenuTarget::Page(value),
                _ => return None,
            };
            serde_json::to_value(policy.context_menu_items(tab, &target)).ok()
        }
        "runContextMenu" => {
            policy.run_context_menu(tab, question.get("menu").unwrap_or(&Value::Null))
        }
        "linkToCopy" => policy
            .link_to_copy(tab, question.get("value")?.as_str()?)
            .map(Value::String),
        _ => None,
    }
}

pub fn answer(
    policy: &dyn HostPolicy,
    listening: &dyn Fn() -> bool,
    question: &Value,
) -> Option<Value> {
    decide(policy, listening, question)
        .map(Value::Bool)
        .or_else(|| answer_json(policy, question))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn default_policy_creates_normal_and_popup_windows_only() {
        let policy = DefaultPolicy::new();
        assert_eq!(
            policy.new_browser_window(None, NewBrowserKind::Normal),
            NewBrowserWindow::Create
        );
        assert_eq!(
            policy.new_browser_window(None, NewBrowserKind::Popup),
            NewBrowserWindow::Create
        );
        assert_eq!(
            policy.new_browser_window(None, NewBrowserKind::App),
            NewBrowserWindow::Refuse
        );
        assert_eq!(
            policy.new_browser_window(None, NewBrowserKind::Devtools),
            NewBrowserWindow::Refuse
        );
        assert!(policy.window_should_close(EngineWindowId::from_raw(1).unwrap()));
        assert!(!policy.takes_extension_popup(None, &json!({})));
        assert!(policy.takes_extension_popup(EngineTabId::from_raw(1), &json!({})));
        let window = EngineWindowId::from_raw(1).unwrap();
        let ask = FilePanelAsk::from_question(&json!({ "save": false, "multiple": true }));
        assert!(ask.files && ask.multiple && !ask.save);
        assert_eq!(policy.armed_file_panel(window, &ask), ArmedPanel::NotArmed);
        let chooser = FileChooserAsk::from_question(&json!({
            "mode": "openMultiple", "mainFrame": true, "origin": "https://a.test", "documents": 3, "window": 7
        }))
        .expect("an open chooser");
        assert!(chooser.multiple && chooser.files && chooser.main_frame);
        assert_eq!(
            (chooser.origin.as_str(), chooser.documents, chooser.window),
            ("https://a.test", 3, EngineWindowId::from_raw(7))
        );
        let folder = FileChooserAsk::from_question(&json!({
            "mode": "folder", "mainFrame": true, "origin": "https://a.test", "documents": 3
        }))
        .expect("a folder chooser");
        assert!(!folder.multiple && !folder.files);
        assert_eq!(
            policy.armed_file_chooser(EngineTabId::from_raw(1).unwrap(), &chooser),
            ArmedPanel::NotArmed
        );
        for refused in [
            json!({ "mode": "save", "documents": 1 }),
            json!({ "mode": "open" }),
            json!({ "mode": "open", "documents": 4_294_967_296_i64 }),
            json!({ "documents": 1 }),
        ] {
            assert_eq!(FileChooserAsk::from_question(&refused), None, "{refused}");
        }
        assert_eq!(ArmedPanel::NotArmed.to_answer(), Value::Null);
        assert_eq!(
            ArmedPanel::Chose(vec!["/a".into()]).to_answer(),
            json!({ "handled": true, "paths": ["/a"] })
        );
    }

    #[test]
    fn reserved_shortcuts_match_regardless_of_shift_spelling() {
        let policy = DefaultPolicy::new();
        policy.set_reserved_shortcuts([
            KeyChord::new("t", Modifiers::COMMAND),
            KeyChord::new("T", Modifiers::COMMAND),
        ]);
        assert_eq!(policy.reserved_shortcut_count(), 2);
        assert!(policy.is_reserved_key(&KeyChord::new("t", Modifiers::COMMAND)));
        assert!(policy.is_reserved_key(&KeyChord::new("t", Modifiers::COMMAND | Modifiers::SHIFT)));
        assert!(!policy.is_reserved_key(&KeyChord::new("t", Modifiers::CONTROL)));
        assert!(policy.is_reserved_key(&KeyChord::new(
            "t",
            Modifiers::COMMAND | Modifiers::CAPS_LOCK
        )));
    }
}

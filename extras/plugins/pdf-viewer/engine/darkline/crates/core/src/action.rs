//! PDF actions (ISO 32000-1 12.6.4 / 32000-2), as data: what a link, an outline entry, a
//! form event or a document event would do, decoded once and shared by the core and the editor.
//!
//! Nothing here runs: a JavaScript action carries its source, a launch carries its target, and a
//! caller decides what may happen. The editor parses these (`reader-ops::action`); reader-core
//! only names them, so the core stays free of an editor, a script engine and a UI.

use crate::outline::LinkTarget;

/// An action and the actions its `/Next` chains to (a single action dictionary or an array),
/// depth first. A chain is bounded by the parser: 16 links deep, each action dictionary once.
#[derive(Clone, Debug, PartialEq)]
pub struct ActionChain {
    pub action: DocumentAction,
    pub next: Vec<ActionChain>,
}

/// What activating something does. Unknown action types are kept by their `/S` name rather than
/// dropped, so a caller can report them and a writer can keep them.
#[derive(Clone, Debug, PartialEq)]
pub enum DocumentAction {
    /// `/S /JavaScript`: its source, decoded from a string or a (bounded) stream.
    JavaScript { source: String },
    /// `/S /GoTo`: a place in this document.
    GoTo(LinkTarget),
    /// `/S /URI`: a link, or a button's map area (`/IsMap`).
    Uri { uri: String, is_map: bool },
    /// `/S /Named`: a viewer command (`/N`).
    Named(NamedAction),
    /// `/S /ResetForm`: reset these fields, or every field but these (`/Flags` bit 1).
    ResetForm { fields: Vec<String>, exclude: bool },
    /// `/S /Hide`: hide these annotations or fields (`/H` false shows them).
    Hide { targets: Vec<HideTarget>, hide: bool },
    /// `/S /SubmitForm`: post these fields to `url`.
    SubmitForm { url: String, fields: Vec<String>, flags: u32 },
    /// `/S /GoToR`: a place in another file. `file` is the display name (the first non-empty
    /// key); `spec` keeps every key for `gotor::parse` and `gotor::resolve`.
    GoToR { file: String, spec: Option<crate::gotor::FileSpec>, dest: Option<crate::gotor::RemoteDest>, new_window: Option<bool> },
    /// `/S /GoToE`: a place in an attached file.
    GoToE { target: String, dest: Option<LinkTarget>, new_window: Option<bool> },
    /// `/S /SetOCGState`: turn optional content groups on, off or over.
    SetOCGState { state_changes: Vec<OcgStateChange>, preserve_rb: bool },
    /// `/S /Rendition`: play (0), stop (1), pause (2) or resume (3) a rendition.
    Rendition { op: i32, rendition: Option<String>, screen_annot: Option<u64>, js: Option<String> },
    /// `/S /GoTo3DView`: a 3D annotation's view.
    GoTo3DView { target_annot: u64, view: String },
    /// `/S /ImportData`: import a form data file.
    ImportData { file: String },
    /// `/S /Launch`: a file or command, kept as data and never run by a viewer here.
    Launch { target: String },
    /// An action type this build doesn't name.
    Unknown { subtype: String },
}

/// A named action (`/N`): a small set viewers agree on, else the name as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NamedAction {
    NextPage,
    PrevPage,
    FirstPage,
    LastPage,
    Print,
    /// The tab's own Back, when the viewer keeps one.
    GoBack,
    GoForward,
    Custom(String),
}

impl NamedAction {
    /// The `/N` name, byte-exact.
    pub fn as_pdf_name(&self) -> &str {
        match self {
            Self::NextPage => "NextPage",
            Self::PrevPage => "PrevPage",
            Self::FirstPage => "FirstPage",
            Self::LastPage => "LastPage",
            Self::Print => "Print",
            Self::GoBack => "GoBack",
            Self::GoForward => "GoForward",
            Self::Custom(name) => name,
        }
    }

    /// Decode a `/N` name. An unknown name is kept (it is still data a writer may keep), and
    /// later does nothing.
    pub fn from_pdf_name(name: &str) -> Self {
        match name {
            "NextPage" => Self::NextPage,
            "PrevPage" => Self::PrevPage,
            "FirstPage" => Self::FirstPage,
            "LastPage" => Self::LastPage,
            "Print" => Self::Print,
            "GoBack" => Self::GoBack,
            "GoForward" => Self::GoForward,
            other => Self::Custom(other.to_string()),
        }
    }

    /// The page this goes to from `current`, or `None` when it doesn't move (the end of the
    /// document) or isn't a page action. No wrapping: a named action is not a loop.
    pub fn target_page(&self, current: usize, page_count: usize) -> Option<usize> {
        if page_count == 0 {
            return None;
        }
        let cur = current.min(page_count - 1);
        match self {
            Self::NextPage => (cur + 1 < page_count).then_some(cur + 1),
            Self::PrevPage => cur.checked_sub(1),
            Self::FirstPage => (cur > 0).then_some(0),
            Self::LastPage => (cur + 1 < page_count).then_some(page_count - 1),
            _ => None,
        }
    }
}

/// What a `/Hide` action targets: a field's name or an annotation's name (`/NM`). The two
/// namespaces overlap in practice, so the name is kept as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HideTarget {
    Name(String),
}

/// One of a `/SetOCGState` action's three lists: groups turned on, off, or toggled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OcgStateChange {
    On(Vec<String>),
    Off(Vec<String>),
    Toggle(Vec<String>),
}

/// What a document or field event belongs to. `Annotation` and `Field` hold an object number
/// (a direct dictionary gets a synthetic one above every real object number).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActionOwner {
    /// The catalog's `/Names /JavaScript` tree.
    NameTree,
    /// The catalog: `/OpenAction`, `/AA`.
    Catalog,
    /// A page, 0-based.
    Page(usize),
    Annotation(u32),
    Field(u32),
    /// An outline item's `/A`, or its `/AA`.
    Outline,
}

/// Which event runs an action. The PDF keys repeat across owners (`/C` is a page's close and a
/// field's calculate), so an owner says which one this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActionTrigger {
    /// `/Names /JavaScript`, in tree order, at open.
    NamesInit,
    /// The catalog's `/OpenAction`.
    OpenAction,
    /// An annotation's, widget's or outline item's `/A`.
    Action,
    // Catalog /AA (ISO 32000-1 Table 194).
    DocWillClose,
    DocWillSave,
    DocDidSave,
    DocWillPrint,
    DocDidPrint,
    // Page /AA.
    PageOpen,
    PageClose,
    // Annotation /AA.
    MouseEnter,
    MouseExit,
    MouseDown,
    MouseUp,
    Focus,
    Blur,
    PageOpenAnnot,
    PageCloseAnnot,
    PageVisible,
    PageInvisible,
    // Field /AA.
    Keystroke,
    Format,
    Validate,
    Calculate,
}

/// What a document's catalog says about scripts, read when it opens: a `u16` of hints, so a PDF
/// without scripts costs a few dictionary lookups and no script engine, page scan or stream decode.
///
/// This is only a hint: a page's, annotation's or field's `/AA` isn't in the catalog, and a
/// `/Names /JavaScript` tree may be empty. `has_any_js_hint` is the fast "worth looking" answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct JsProbe(u16);

impl JsProbe {
    pub const EMPTY: JsProbe = JsProbe(0);
    /// The catalog's `/Names` dictionary has a `/JavaScript` entry.
    pub const HAS_NAMES_JS: JsProbe = JsProbe(1 << 0);
    /// The catalog has an `/OpenAction`.
    pub const HAS_OPEN_ACTION: JsProbe = JsProbe(1 << 1);
    /// Its `/OpenAction`, or an action its `/Next` chains to, is JavaScript.
    pub const HAS_OPEN_ACTION_JS: JsProbe = JsProbe(1 << 2);
    /// The catalog has `/AA` (document additional actions).
    pub const HAS_DOC_AA: JsProbe = JsProbe(1 << 3);
    /// The catalog has an `/AcroForm`.
    pub const HAS_ACROFORM: JsProbe = JsProbe(1 << 4);
    /// The `/AcroForm` has a calculation order (`/CO`).
    pub const HAS_CO: JsProbe = JsProbe(1 << 5);
    /// The form is (also) XFA.
    pub const HAS_XFA: JsProbe = JsProbe(1 << 6);

    pub const fn from_bits(bits: u16) -> JsProbe {
        JsProbe(bits)
    }
    pub const fn bits(self) -> u16 {
        self.0
    }
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
    /// Every bit of `other` is set.
    pub const fn contains(self, other: JsProbe) -> bool {
        self.0 & other.0 == other.0
    }
    pub fn insert(&mut self, other: JsProbe) {
        self.0 |= other.0;
    }
    pub const fn union(self, other: JsProbe) -> JsProbe {
        JsProbe(self.0 | other.0)
    }
    /// Whether a document may run a script at all: a names JavaScript, a JavaScript open action,
    /// or document additional actions. (Page and field events need a page or a form, which a
    /// viewer only reads when it shows or fills one.)
    pub const fn has_any_js_hint(self) -> bool {
        let js = Self::HAS_NAMES_JS.0 | Self::HAS_OPEN_ACTION_JS.0 | Self::HAS_DOC_AA.0;
        self.0 & js != 0
    }
}

impl std::ops::BitOr for JsProbe {
    type Output = JsProbe;
    fn bitor(self, other: JsProbe) -> JsProbe {
        self.union(other)
    }
}

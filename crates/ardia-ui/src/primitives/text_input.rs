use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::look::{Look, Palette};
use crate::primitives::controls::multiline_field_box;
use crate::primitives::text_editing::{
    self as editing, CaseChange, EditKind, FieldEditState, KillBuffer, LookUp, SecureInputClaim,
    SmartPasteMemory, Substitutions, TextMenuContext, TextServices, TextState, UndoHistory,
    menu_ids, word_pieces,
};
use crate::primitives::tokens::{line_height, type_size};
use crate::scale::px;
use crate::sidebar::motion_clock;
use ardia_theme::FieldSurface;
use gpui::{
    A11ySubtreeBuilder, App, Bounds, ClipboardItem, Context, CursorStyle, Element,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, ExternalItems, FocusHandle,
    Focusable, FontWeight, GlobalElementId, Hsla, InspectorElementId, IntoElement, KeyBinding,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point,
    Render, Role, ScrollEvent, ShapedLine, SharedString, Style, TextAlign, TextRun, UTF16Selection,
    UnderlineStyle, Window, WrappedLine, accesskit, actions, div, fill, hsla, point, prelude::*,
    relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

mod limits;
mod selection_drag;

actions!(
    ardia_input,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteBackwardDecomposing,
        DeleteToStart,
        Left,
        Right,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        SelectHome,
        SelectEnd,
        SelectAll,
        Copy,
        Cut,
        Paste,
        Submit,
        SubmitAlternate,
        SubmitShift,
        Cancel,
        MoveUp,
        MoveDown,
        AcceptCompletion,
        ShowCharacterPalette,
        SelectUp,
        SelectDown,
        DocumentStart,
        DocumentEnd,
        SelectDocumentStart,
        SelectDocumentEnd,
        Undo,
        Redo,
        PasteAndMatchStyle,
        DeleteWordRight,
        DeleteToEnd,
        KillToEnd,
        Yank,
        Transpose,
        OpenLine,
        PreviousLine,
        NextLine,
        PageDownLine,
        CheckSpelling,
        ToggleSpellChecking,
        UppercaseWord,
        LowercaseWord,
        CapitalizeWord,
        StartSpeaking,
        StopSpeaking,
        DeleteSelection,
        ScrollToStart,
        ScrollToEnd,
        SelectToStart,
        SelectToEnd,
        ShowSpellingPanel,
        RefreshSpelling,
        ShowSubstitutions,
        ToggleSmartInsert,
        ToggleSmartQuotes,
        ToggleSmartDashes,
        ToggleSmartLinks,
        ToggleDataDetectors,
        ToggleTextReplacement,
        ReplaceQuotes,
        ReplaceDashes,
        ReplaceText,
        ShareSelection,
    ]
);

pub const CONTEXT: &str = "TextInput";

#[derive(Clone, Debug, PartialEq, Eq, gpui::Action)]
#[action(namespace = ardia_input, no_json)]
pub struct ReplaceSelection {
    pub text: String,
}

pub const FIELD_SELECTORS: &[&str] = &[
    "undo:",
    "redo:",
    "cut:",
    "copy:",
    "paste:",
    "pasteAsPlainText:",
    "delete:",
    "selectAll:",
    "checkSpelling:",
    "toggleContinuousSpellChecking:",
    "uppercaseWord:",
    "lowercaseWord:",
    "capitalizeWord:",
    "startSpeaking:",
    "stopSpeaking:",
    "showGuessPanel:",
    "changeSpelling:",
    "ignoreSpelling:",
    "orderFrontSubstitutionsPanel:",
    "toggleSmartInsertDelete:",
    "toggleAutomaticQuoteSubstitution:",
    "toggleAutomaticDashSubstitution:",
    "toggleAutomaticLinkDetection:",
    "toggleAutomaticDataDetection:",
    "toggleAutomaticTextReplacement:",
    "replaceQuotesInSelection:",
    "replaceDashesInSelection:",
    "replaceTextInSelection:",
];

pub fn action_for_selector(selector: &str) -> Option<Box<dyn gpui::Action>> {
    Some(match selector {
        "undo:" => Box::new(Undo),
        "redo:" => Box::new(Redo),
        "cut:" => Box::new(Cut),
        "copy:" => Box::new(Copy),
        "paste:" => Box::new(Paste),
        "pasteAsPlainText:" => Box::new(PasteAndMatchStyle),
        "delete:" => Box::new(DeleteSelection),
        "selectAll:" => Box::new(SelectAll),
        "checkSpelling:" => Box::new(CheckSpelling),
        "toggleContinuousSpellChecking:" => Box::new(ToggleSpellChecking),
        "uppercaseWord:" => Box::new(UppercaseWord),
        "lowercaseWord:" => Box::new(LowercaseWord),
        "capitalizeWord:" => Box::new(CapitalizeWord),
        "startSpeaking:" => Box::new(StartSpeaking),
        "stopSpeaking:" => Box::new(StopSpeaking),
        "showGuessPanel:" => Box::new(ShowSpellingPanel),
        "ignoreSpelling:" | "changeSpelling:" => Box::new(RefreshSpelling),
        "orderFrontSubstitutionsPanel:" => Box::new(ShowSubstitutions),
        "toggleSmartInsertDelete:" => Box::new(ToggleSmartInsert),
        "toggleAutomaticQuoteSubstitution:" => Box::new(ToggleSmartQuotes),
        "toggleAutomaticDashSubstitution:" => Box::new(ToggleSmartDashes),
        "toggleAutomaticLinkDetection:" => Box::new(ToggleSmartLinks),
        "toggleAutomaticDataDetection:" => Box::new(ToggleDataDetectors),
        "toggleAutomaticTextReplacement:" => Box::new(ToggleTextReplacement),
        "replaceQuotesInSelection:" => Box::new(ReplaceQuotes),
        "replaceDashesInSelection:" => Box::new(ReplaceDashes),
        "replaceTextInSelection:" => Box::new(ReplaceText),
        _ => return None,
    })
}

pub fn selector_checked(selector: &str, field: &FieldEditState) -> Option<bool> {
    let subs = field.substitutions;
    Some(match selector {
        "toggleContinuousSpellChecking:" => field.checks_spelling,
        "toggleSmartInsertDelete:" => subs.smart_insert,
        "toggleAutomaticQuoteSubstitution:" => subs.quotes,
        "toggleAutomaticDashSubstitution:" => subs.dashes,
        "toggleAutomaticLinkDetection:" => subs.links,
        "toggleAutomaticDataDetection:" => subs.data,
        "toggleAutomaticTextReplacement:" => subs.replacement,
        _ => return None,
    })
}

pub fn selector_enabled(
    selector: &str,
    field: &FieldEditState,
    can_paste: bool,
    speaking: bool,
) -> bool {
    let readable = !field.secure;
    match selector {
        "undo:" => field.can_undo,
        "redo:" => field.can_redo,
        "cut:" | "copy:" => readable && field.has_selection,
        "paste:" | "pasteAsPlainText:" => can_paste,
        "delete:" => field.has_selection,
        "selectAll:" => field.has_text,
        "checkSpelling:" | "uppercaseWord:" | "lowercaseWord:" | "capitalizeWord:"
        | "startSpeaking:" => readable && field.has_text,
        "toggleContinuousSpellChecking:" | "showGuessPanel:" | "orderFrontSubstitutionsPanel:" => {
            readable
        }
        "changeSpelling:" | "ignoreSpelling:" => readable && field.has_text,
        "toggleSmartInsertDelete:"
        | "toggleAutomaticQuoteSubstitution:"
        | "toggleAutomaticDashSubstitution:"
        | "toggleAutomaticLinkDetection:"
        | "toggleAutomaticDataDetection:"
        | "toggleAutomaticTextReplacement:" => readable,
        "replaceQuotesInSelection:" | "replaceDashesInSelection:" | "replaceTextInSelection:" => {
            readable && field.has_selection
        }
        "stopSpeaking:" => speaking,
        _ => false,
    }
}

pub fn focus_input(input: &Entity<TextInput>, window: &mut Window, cx: &mut App) {
    let handle = input.read(cx).focus.clone();
    window.focus(&handle, cx);
}
const DOUBLE_CLICK: Duration = Duration::from_millis(450);

pub fn bindings() -> Vec<KeyBinding> {
    bindings_for(ardia_state::platform::Platform::current())
}

pub fn bindings_for(platform: ardia_state::platform::Platform) -> Vec<KeyBinding> {
    let context = Some(CONTEXT);
    let mut list = vec![
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("shift-backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("enter", Submit, context),
        KeyBinding::new("shift-enter", SubmitShift, context),
        KeyBinding::new("escape", Cancel, context),
        KeyBinding::new("up", MoveUp, context),
        KeyBinding::new("down", MoveDown, context),
        KeyBinding::new("tab", AcceptCompletion, context),
        KeyBinding::new("shift-up", SelectUp, context),
        KeyBinding::new("shift-down", SelectDown, context),
    ];
    if platform.is_mac() {
        list.extend([
            KeyBinding::new("alt-backspace", DeleteWordLeft, context),
            KeyBinding::new("cmd-backspace", DeleteToStart, context),
            KeyBinding::new("alt-left", WordLeft, context),
            KeyBinding::new("alt-right", WordRight, context),
            KeyBinding::new("alt-shift-left", SelectWordLeft, context),
            KeyBinding::new("alt-shift-right", SelectWordRight, context),
            KeyBinding::new("cmd-left", Home, context),
            KeyBinding::new("cmd-right", End, context),
            KeyBinding::new("cmd-shift-left", SelectHome, context),
            KeyBinding::new("cmd-shift-right", SelectEnd, context),
            KeyBinding::new("cmd-a", SelectAll, context),
            KeyBinding::new("cmd-c", Copy, context),
            KeyBinding::new("cmd-x", Cut, context),
            KeyBinding::new("cmd-v", Paste, context),
            KeyBinding::new("cmd-enter", SubmitAlternate, context),
            KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, context),
            KeyBinding::new("ctrl-a", Home, context),
            KeyBinding::new("ctrl-e", End, context),
            KeyBinding::new("cmd-up", DocumentStart, context),
            KeyBinding::new("cmd-down", DocumentEnd, context),
            KeyBinding::new("cmd-shift-up", SelectDocumentStart, context),
            KeyBinding::new("cmd-shift-down", SelectDocumentEnd, context),
            KeyBinding::new("home", ScrollToStart, context),
            KeyBinding::new("end", ScrollToEnd, context),
            KeyBinding::new("shift-home", SelectToStart, context),
            KeyBinding::new("shift-end", SelectToEnd, context),
            KeyBinding::new("cmd-z", Undo, context),
            KeyBinding::new("cmd-shift-z", Redo, context),
            KeyBinding::new("cmd-shift-v", PasteAndMatchStyle, context),
            KeyBinding::new("cmd-alt-shift-v", PasteAndMatchStyle, context),
            KeyBinding::new("cmd-;", CheckSpelling, context),
            KeyBinding::new("alt-delete", DeleteWordRight, context),
            KeyBinding::new("cmd-delete", DeleteToEnd, context),
            KeyBinding::new("ctrl-b", Left, context),
            KeyBinding::new("ctrl-f", Right, context),
            KeyBinding::new("ctrl-shift-b", SelectLeft, context),
            KeyBinding::new("ctrl-shift-f", SelectRight, context),
            KeyBinding::new("ctrl-shift-a", SelectHome, context),
            KeyBinding::new("ctrl-shift-e", SelectEnd, context),
            KeyBinding::new("ctrl-d", Delete, context),
            KeyBinding::new("ctrl-h", Backspace, context),
            KeyBinding::new("ctrl-backspace", DeleteBackwardDecomposing, context),
            KeyBinding::new("ctrl-k", KillToEnd, context),
            KeyBinding::new("ctrl-y", Yank, context),
            KeyBinding::new("ctrl-t", Transpose, context),
            KeyBinding::new("ctrl-o", OpenLine, context),
            KeyBinding::new("ctrl-p", PreviousLine, context),
            KeyBinding::new("ctrl-n", NextLine, context),
            KeyBinding::new("ctrl-v", PageDownLine, context),
            KeyBinding::new("ctrl-shift-p", SelectUp, context),
            KeyBinding::new("ctrl-shift-n", SelectDown, context),
        ]);
    } else {
        list.extend([
            KeyBinding::new("ctrl-backspace", DeleteWordLeft, context),
            KeyBinding::new("ctrl-left", WordLeft, context),
            KeyBinding::new("ctrl-right", WordRight, context),
            KeyBinding::new("ctrl-shift-left", SelectWordLeft, context),
            KeyBinding::new("ctrl-shift-right", SelectWordRight, context),
            KeyBinding::new("ctrl-a", SelectAll, context),
            KeyBinding::new("ctrl-c", Copy, context),
            KeyBinding::new("ctrl-x", Cut, context),
            KeyBinding::new("ctrl-v", Paste, context),
            KeyBinding::new("ctrl-enter", SubmitAlternate, context),
            KeyBinding::new("ctrl-home", DocumentStart, context),
            KeyBinding::new("ctrl-end", DocumentEnd, context),
            KeyBinding::new("ctrl-shift-home", SelectDocumentStart, context),
            KeyBinding::new("ctrl-shift-end", SelectDocumentEnd, context),
            KeyBinding::new("home", Home, context),
            KeyBinding::new("end", End, context),
            KeyBinding::new("shift-home", SelectHome, context),
            KeyBinding::new("shift-end", SelectEnd, context),
            KeyBinding::new("ctrl-z", Undo, context),
            KeyBinding::new("ctrl-shift-z", Redo, context),
            KeyBinding::new("ctrl-y", Redo, context),
            KeyBinding::new("ctrl-shift-v", PasteAndMatchStyle, context),
            KeyBinding::new("ctrl-delete", DeleteWordRight, context),
        ]);
    }
    list
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Character,
    Word,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeleteBy {
    Character,
    Word,
    Line,
    Paragraph,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitKind {
    Plain,
    Alternate,
    Shift,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputEvent {
    Changed { deleting: bool },
    Submit(SubmitKind),
    Cancel,
    Up,
    Down,
    Tab,
}

macro_rules! input_actions {
    (@window) => { _ };
    (@window $window:ident) => { $window };
    (|$this:ident, $cx:ident| $($name:ident($action:ty $(, $window:ident)?) => $body:expr;)*) => {
        $(fn $name(
            &mut self,
            _: &$action,
            input_actions!(@window $($window)?): &mut Window,
            $cx: &mut Context<Self>,
        ) {
            let $this = self;
            $body;
        })*
    };
}

macro_rules! listen_actions {
    ($field:expr, $cx:ident { $($handler:ident)* }) => {
        $field$(.on_action($cx.listener(Self::$handler)))*
    };
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputStyle {
    pub text: Hsla,
    pub placeholder: Hsla,
    pub caret: Hsla,
    pub selection: Hsla,
    pub font_size: f32,
    pub weight: FontWeight,
}

impl InputStyle {
    pub fn palette(p: &Palette) -> Self {
        InputStyle {
            text: p.text,
            placeholder: p.placeholder,
            caret: p.caret,
            selection: p.selection,
            font_size: type_size::body(),
            weight: FontWeight::NORMAL,
        }
    }

    pub fn themed(look: &Look, surface: FieldSurface) -> Self {
        InputStyle {
            caret: crate::primitives::theme_bridge::hsla(look.theme.caret_color(surface)),
            ..InputStyle::palette(&look.p)
        }
    }

    pub fn command(look: &Look, surface: FieldSurface, font_size: f32) -> Self {
        InputStyle {
            text: look.p.command_text,
            placeholder: look.p.command_placeholder,
            font_size,
            ..InputStyle::themed(look, surface)
        }
    }
}

impl Default for InputStyle {
    fn default() -> Self {
        use crate::primitives::theme_bridge::hsla as ink;
        use ardia_theme::tokens::{CARET_DARK, DIA_DARK, system::INPUT_SELECTION_HSLA};
        let (h, s, l, a) = INPUT_SELECTION_HSLA;
        InputStyle {
            text: ink(DIA_DARK.command_bar_primary_text),
            placeholder: ink(DIA_DARK.command_bar_placeholder),
            caret: ink(CARET_DARK),
            selection: hsla(h, s, l, a),
            font_size: crate::primitives::tokens::type_size::body(),
            weight: FontWeight::NORMAL,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct PublishedFingerprint {
    window: u64,
    text_revision: u64,
    selection_start: usize,
    selection_end: usize,
    substitutions: Substitutions,
    flags: u8,
}

pub struct TextInput {
    focus: FocusHandle,
    session: Option<FocusSession>,
    text: String,
    text_revision: u64,
    selection: Range<usize>,
    reversed: bool,
    granularity: Step,
    inline: InlineText,
    history: UndoHistory,
    undo_open_run: Option<EditKind>,
    published_fingerprint: Option<PublishedFingerprint>,
    cached_shown: Option<(u64, bool, SharedString)>,
    placeholder: SharedString,
    spoken_label: SharedString,
    style: InputStyle,
    options: TextInputOptions,
    viewport: Viewport,
    pointer: PointerState,
    paste: PasteSession,
    spelling: Spelling,
    words: Option<std::sync::Arc<dyn editing::TextFieldServices>>,
    refused_long: bool,
}

#[derive(Default)]
struct TextInputOptions {
    secure: bool,
    multiline: bool,
    verbatim_placeholder: bool,
    folds_pasted_lines: bool,
    passes_idle_history: bool,
    tab_to_next: bool,
    max_len: Option<usize>,
    accepts: Option<fn(&str) -> bool>,
    substitutions: Substitutions,
}

#[derive(Default)]
struct FocusSession {
    secure_claim: Option<SecureInputClaim>,
}

#[derive(Default)]
struct Spelling {
    enabled: bool,
    checked: Option<String>,
    ranges: Vec<Range<usize>>,
}

#[derive(Default)]
struct PasteSession {
    generation: u64,
    held_returns: Option<Vec<SubmitKind>>,
}

impl PasteSession {
    fn begin(&mut self) -> u64 {
        self.generation += 1;
        self.held_returns.get_or_insert_default();
        self.generation
    }

    fn cancel(&mut self) {
        self.generation += 1;
        self.held_returns = None;
    }
}

#[derive(Default)]
struct Viewport {
    shape: Option<Rc<InputShape>>,
    bounds: Option<Bounds<Pixels>>,
    x: Pixels,
    y: Pixels,
    goal_x: Option<Pixels>,
    reveal_caret: bool,
    free_scroll: bool,
    swipe: SwipeClaim,
    phased_sources: PhasedSources,
    gesture_bounds: GestureBounds,
}

impl Viewport {
    fn layout(&self) -> Option<&ShapedLine> {
        let shape = self.shape.as_ref()?;
        shape.line.as_ref().filter(|_| !shape.placeholder)
    }

    fn wrapped(&self) -> Option<&WrappedText> {
        let shape = self.shape.as_ref()?;
        shape.wrapped.as_ref().filter(|_| !shape.placeholder)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum InlineText {
    None,
    Marked(Range<usize>),
    Completion,
}

impl InlineText {
    fn marked(&self) -> Option<&Range<usize>> {
        match self {
            Self::Marked(range) => Some(range),
            _ => None,
        }
    }

    fn dismiss_completion(&mut self) {
        if *self == Self::Completion {
            *self = Self::None;
        }
    }
}

#[derive(Default)]
struct PointerState {
    last_click: Option<(Instant, usize, u8)>,
    drag: PointerDrag,
    edge_timer_running: bool,
}

#[derive(Debug, Default, PartialEq)]
enum PointerDrag {
    #[default]
    Idle,
    Selecting {
        word_anchor: Option<Range<usize>>,
        position: Option<Point<Pixels>>,
    },
    Pressed {
        moved: Range<usize>,
        pressed_at: Point<Pixels>,
        click_index: usize,
    },
    Dragging {
        moved: Range<usize>,
        drop_caret: usize,
    },
}

impl PointerDrag {
    fn selecting(&self) -> bool {
        matches!(self, Self::Selecting { .. })
    }

    fn drop_caret(&self) -> Option<usize> {
        match self {
            Self::Dragging { drop_caret, .. } => Some(*drop_caret),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum SwipeStage {
    Touching,
    Lifted,
    Coasting,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum SwipeClaim {
    #[default]
    Unseen,
    Starting,
    Owned {
        sideways: bool,
        stage: SwipeStage,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct PhasedSources {
    pointer: bool,
    touch: bool,
}

impl PhasedSources {
    fn note(&mut self, event: &ScrollEvent) -> bool {
        let phased = match event.source {
            gpui::ScrollSource::Pointer => &mut self.pointer,
            gpui::ScrollSource::Touch => &mut self.touch,
        };
        *phased |= SwipeClaim::reports_touch_phases_only(event);
        *phased
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct GestureBounds {
    in_window: u64,
    reached_field: u64,
}

impl GestureBounds {
    fn note_in_window(&mut self) {
        self.in_window = self.in_window.wrapping_add(1);
    }

    fn missed_before(&mut self, event: &ScrollEvent) -> bool {
        let this_one = u64::from(SwipeClaim::bounds_a_gesture(event));
        let missed = self.in_window.wrapping_sub(self.reached_field) > this_one;
        self.reached_field = self.in_window;
        missed
    }
}

impl SwipeClaim {
    fn lifts(event: &ScrollEvent) -> bool {
        matches!(
            event.touch_phase,
            gpui::TouchPhase::Ended | gpui::TouchPhase::Cancelled
        ) || matches!(
            event.gesture_phase,
            gpui::ScrollPhase::Ended | gpui::ScrollPhase::Cancelled
        )
    }

    fn bounds_a_gesture(event: &ScrollEvent) -> bool {
        event.touch_phase == gpui::TouchPhase::Started || Self::lifts(event)
    }

    fn reports_touch_phases_only(event: &ScrollEvent) -> bool {
        event.touch_phase == gpui::TouchPhase::Started
            && event.gesture_phase == gpui::ScrollPhase::None
            && event.momentum_phase == gpui::ScrollPhase::None
    }

    fn next(
        self,
        event: &ScrollEvent,
        delta: Point<Pixels>,
        wants: bool,
        phased_device: bool,
    ) -> (Self, bool) {
        use gpui::ScrollPhase;
        let momentum = event.momentum_phase != ScrollPhase::None;
        let coasting_starts = event.momentum_phase == ScrollPhase::Began;
        let claim = match self {
            _ if event.touch_phase == gpui::TouchPhase::Started => Self::Starting,
            Self::Owned {
                stage: SwipeStage::Touching,
                ..
            } => self,
            Self::Owned {
                sideways,
                stage: SwipeStage::Lifted,
            } if coasting_starts => Self::Owned {
                sideways,
                stage: SwipeStage::Coasting,
            },
            Self::Owned {
                stage: SwipeStage::Coasting,
                ..
            } if momentum && !coasting_starts => self,
            Self::Owned { .. } => Self::Unseen,
            claim => claim,
        };
        let claim = match claim {
            Self::Starting if delta != Point::default() => Self::Owned {
                sideways: wants,
                stage: SwipeStage::Touching,
            },
            claim => claim,
        };
        let lifted = Self::lifts(event);
        let coasted = matches!(
            event.momentum_phase,
            ScrollPhase::Ended | ScrollPhase::Cancelled
        );
        let phased = phased_device || momentum || event.gesture_phase != ScrollPhase::None;
        let takes = !lifted
            && !coasted
            && delta != Point::default()
            && match claim {
                Self::Owned {
                    stage: SwipeStage::Touching,
                    ..
                } if momentum => false,
                Self::Owned { sideways, .. } => sideways,
                Self::Starting => false,
                Self::Unseen => !phased && wants,
            };
        let claim = match claim {
            Self::Owned {
                stage: SwipeStage::Lifted | SwipeStage::Coasting,
                ..
            } if coasted => Self::Unseen,
            Self::Owned { sideways, .. } if lifted => Self::Owned {
                sideways,
                stage: SwipeStage::Lifted,
            },
            Self::Starting if lifted => Self::Unseen,
            claim => claim,
        };
        (claim, takes)
    }
}

const TEXT_DRAG_SLOP: f32 = 3.0;
const EDGE_SCROLL_TICK: Duration = Duration::from_millis(16);
const PASTE_HOLDS_RETURN_FOR: Duration = Duration::from_secs(1);
const MENU_WAITS_FOR_CLIPBOARD_AT_MOST: Duration = Duration::from_millis(300);
const EDGE_SCROLL_MAX_STEP: f32 = 40.0;

fn edge_scroll_step(x: Pixels, left: Pixels, right: Pixels) -> Pixels {
    let outside = if x < left {
        x - left
    } else if x > right {
        x - right
    } else {
        return gpui::px(0.);
    };
    let points = f32::from(outside) / crate::scale::current();
    let step = (points.abs() / 4.).ceil().clamp(1., EDGE_SCROLL_MAX_STEP);
    px(step.copysign(points))
}

pub const MULTILINE_INSET_X: f32 = 1.0;

pub fn text_field_style(look: &Look) -> InputStyle {
    InputStyle {
        placeholder: crate::primitives::controls::field_inks(&look.p).placeholder,
        ..InputStyle::themed(look, FieldSurface::Field)
    }
}

pub fn multiline_text_field(input: &Entity<TextInput>, p: &Palette, invalid: bool) -> gpui::Div {
    multiline_field_box(input, p, invalid).child(input.clone())
}

pub const SECURE_BULLET: char = '\u{2022}';

pub fn secure_display(text: &str) -> String {
    text.graphemes(true).map(|_| SECURE_BULLET).collect()
}

pub fn secure_display_offset(text: &str, offset: usize) -> usize {
    text.grapheme_indices(true)
        .take_while(|(index, _)| *index < offset)
        .count()
        * SECURE_BULLET.len_utf8()
}

pub fn secure_text_offset(text: &str, shown: usize) -> usize {
    let graphemes = shown / SECURE_BULLET.len_utf8();
    text.grapheme_indices(true)
        .nth(graphemes)
        .map_or(text.len(), |(index, _)| index)
}

impl EventEmitter<InputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub use super::text_input_wrap::{
    TextRow, WrappedText, clamp_scroll, decomposed_without_last_scalar, reveal_scroll,
    visual_target,
};
use super::text_input_wrap::{
    clamp_to_boundary, next_boundary, normalize_newlines, previous_boundary,
};

fn is_word(piece: &str) -> bool {
    piece.chars().any(char::is_alphanumeric)
}

pub fn previous_word(text: &str, offset: usize) -> usize {
    let mut found = 0;
    for (index, piece) in word_pieces(text) {
        if index >= offset {
            break;
        }
        if is_word(piece) {
            found = index;
        }
    }
    found
}

pub fn next_word(text: &str, offset: usize) -> usize {
    word_pieces(text)
        .into_iter()
        .find_map(|(index, piece)| {
            let end = index + piece.len();
            (end > offset && is_word(piece)).then_some(end)
        })
        .unwrap_or(text.len())
}

fn word_at(text: &str, offset: usize) -> Range<usize> {
    let pieces: Vec<Range<usize>> = word_pieces(text)
        .into_iter()
        .map(|(index, piece)| index..index + piece.len())
        .collect();
    pieces
        .iter()
        .find(|range| range.contains(&offset))
        .or_else(|| pieces.iter().find(|range| range.end == offset))
        .cloned()
        .unwrap_or(offset..offset)
}

pub fn pasteboard_text(item: &ClipboardItem) -> Option<String> {
    let entries = item.entries();
    entries
        .iter()
        .find_map(|entry| match entry {
            gpui::ClipboardEntry::String(text) => Some(text.text().to_owned()),
            _ => None,
        })
        .or_else(|| {
            entries.iter().find_map(|entry| match entry {
                gpui::ClipboardEntry::ExternalPaths(paths) => paths
                    .paths()
                    .first()
                    .and_then(|path| crate::window::page_overlays::file_url(path)),
                _ => None,
            })
        })
}

fn clipboard_text(cx: &mut App) -> Option<String> {
    TextServices::get(cx)
        .and_then(|services| services.pasteboard_text())
        .or_else(|| cx.read_from_clipboard().as_ref().and_then(pasteboard_text))
}

#[derive(Clone)]
pub struct EngineClipboard(
    pub std::rc::Rc<dyn Fn() -> futures::future::LocalBoxFuture<'static, Option<String>>>,
);

impl gpui::Global for EngineClipboard {}

type PasteboardRead = futures::future::BoxFuture<'static, Option<String>>;

#[derive(Clone)]
pub struct PasteboardLater(pub std::sync::Arc<dyn Fn() -> Option<PasteboardRead> + Send + Sync>);

impl gpui::Global for PasteboardLater {}

fn engine_answer_or(
    answer: Option<String>,
    unanswered: impl FnOnce() -> Option<String>,
) -> Option<String> {
    match answer {
        Some(text) => Some(text).filter(|text| !text.is_empty()),
        None => unanswered(),
    }
}

fn copied_text(cx: &App) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

pub fn with_clipboard_text(
    window: &mut Window,
    cx: &mut App,
    then: impl FnOnce(Option<String>, &mut Window, &mut App) + 'static,
) {
    let Some(engine) = cx.try_global::<EngineClipboard>().cloned() else {
        let text = copied_text(cx);
        then(text, window, cx);
        return;
    };
    let mut reading = (engine.0)();
    if let Some(answer) = futures::FutureExt::now_or_never(&mut reading) {
        let text = engine_answer_or(answer, || copied_text(cx));
        then(text, window, cx);
        return;
    }
    let gave_up = cx
        .background_executor()
        .timer(MENU_WAITS_FOR_CLIPBOARD_AT_MOST);
    window
        .spawn(cx, async move |cx| {
            let answer = match futures::future::select(reading, gave_up).await {
                futures::future::Either::Left((answer, _)) => Some(answer),
                futures::future::Either::Right(_) => None,
            };
            cx.update(|window, cx| {
                let text = answer.and_then(|answer| engine_answer_or(answer, || copied_text(cx)));
                then(text, window, cx);
            })
            .ok();
        })
        .detach();
}

pub fn read_clipboard_text(cx: &mut App, then: impl FnOnce(Option<String>, &mut App) + 'static) {
    let Some(engine) = cx.try_global::<EngineClipboard>().cloned() else {
        let text = copied_text(cx);
        then(text, cx);
        return;
    };
    let mut reading = (engine.0)();
    if let Some(answer) = futures::FutureExt::now_or_never(&mut reading) {
        let text = engine_answer_or(answer, || copied_text(cx));
        then(text, cx);
        return;
    }
    cx.spawn(async move |cx| {
        let answer = reading.await;
        cx.update(|cx| {
            let text = engine_answer_or(answer, || copied_text(cx));
            then(text, cx);
        });
    })
    .detach();
}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        let words = TextServices::get(cx);
        TextInput {
            focus: cx.focus_handle().tab_stop(true),
            session: None,
            text: String::new(),
            text_revision: 0,
            selection: 0..0,
            reversed: false,
            granularity: Step::Character,
            inline: InlineText::None,
            history: UndoHistory::default(),
            undo_open_run: None,
            published_fingerprint: None,
            cached_shown: None,
            placeholder: placeholder.into(),
            spoken_label: SharedString::default(),
            style: InputStyle::default(),
            options: TextInputOptions {
                substitutions: words
                    .as_ref()
                    .map(|services| services.substitution_defaults())
                    .unwrap_or_default(),
                ..Default::default()
            },
            viewport: Viewport::default(),
            pointer: PointerState::default(),
            paste: PasteSession::default(),
            spelling: Spelling::default(),
            words,
            refused_long: false,
        }
    }

    pub fn set_verbatim_placeholder(&mut self, raw: bool) {
        self.options.verbatim_placeholder = raw;
    }

    pub fn substitutions(&self) -> Substitutions {
        self.options.substitutions
    }

    pub fn set_substitutions(&mut self, substitutions: Substitutions, cx: &mut Context<Self>) {
        self.options.substitutions = substitutions;
        cx.notify();
    }

    fn toggle_substitution(
        &mut self,
        change: impl FnOnce(&mut Substitutions),
        cx: &mut Context<Self>,
    ) {
        change(&mut self.options.substitutions);
        cx.notify();
    }

    input_actions! { |this, cx|
        scroll_to_start(ScrollToStart) => this.scroll_to_edge(false, cx);
        scroll_to_end(ScrollToEnd) => this.scroll_to_edge(true, cx);
        select_to_start(SelectToStart) => this.select_to(0, cx);
        select_to_end(SelectToEnd) => this.select_to(this.text.len(), cx);
        toggle_smart_insert(ToggleSmartInsert) => this.toggle_substitution(|s| s.smart_insert = !s.smart_insert, cx);
        toggle_smart_quotes(ToggleSmartQuotes) => this.toggle_substitution(|s| s.quotes = !s.quotes, cx);
        toggle_smart_dashes(ToggleSmartDashes) => this.toggle_substitution(|s| s.dashes = !s.dashes, cx);
        toggle_data_detectors(ToggleDataDetectors) => this.toggle_substitution(|s| s.data = !s.data, cx);
        toggle_text_replacement(ToggleTextReplacement) => this.toggle_substitution(|s| s.replacement = !s.replacement, cx);
        toggle_smart_links(ToggleSmartLinks) => this.toggle_substitution(|s| s.links = !s.links, cx);
        replace_quotes(ReplaceQuotes) => this.transform_selection(editing::smart_quotes_in, cx);
        replace_dashes(ReplaceDashes) => this.transform_selection(editing::smart_dashes_in, cx);
        share_selection(ShareSelection) => this.share(cx);
        delete_decomposing_action(DeleteBackwardDecomposing) => this.delete_decomposing(cx);
        select_document_start(SelectDocumentStart) => this.select_to(0, cx);
        select_document_end(SelectDocumentEnd) => this.select_to(this.text.len(), cx);
        backspace(Backspace) => this.delete_with(DeleteBy::Character, false, cx);
        delete(Delete) => this.delete_with(DeleteBy::Character, true, cx);
        delete_word_left(DeleteWordLeft) => this.delete_with(DeleteBy::Word, false, cx);
        delete_to_start(DeleteToStart) => this.delete_with(DeleteBy::Line, false, cx);
        delete_word_right(DeleteWordRight) => this.delete_with(DeleteBy::Word, true, cx);
        delete_to_end(DeleteToEnd) => this.delete_with(DeleteBy::Line, true, cx);
        kill_to_end(KillToEnd) => this.kill_paragraph_end(cx);
        yank(Yank) => this.yank_kill_buffer(cx);
        transpose(Transpose) => this.transpose_at_caret(cx);
        page_down_line(PageDownLine) => this.vertical(1, false, cx);
        previous_line(PreviousLine) => this.vertical(-1, false, cx);
        next_line(NextLine) => this.vertical(1, false, cx);
        select_up(SelectUp) => this.vertical(-1, true, cx);
        select_down(SelectDown) => this.vertical(1, true, cx);
        left(Left) => this.move_visually(true, cx);
        right(Right) => this.move_visually(false, cx);
        delete_selection_action(DeleteSelection) => this.delete_selection(cx);
        paste_and_match_style(PasteAndMatchStyle, window) => this.paste_clipboard(window, cx);
        toggle_spell_checking(ToggleSpellChecking) => this.set_checks_spelling(!this.spelling.enabled, cx);
        uppercase_word(UppercaseWord) => this.change_case(CaseChange::Upper, cx);
        lowercase_word(LowercaseWord) => this.change_case(CaseChange::Lower, cx);
        capitalize_word(CapitalizeWord) => this.change_case(CaseChange::Capitalize, cx);
        check_spelling(CheckSpelling) => this.select_next_misspelling(cx);
        document_start(DocumentStart) => this.move_to(0, cx);
        document_end(DocumentEnd) => this.move_to(this.text.len(), cx);
        word_left(WordLeft) => this.move_to(this.visual_step(true, Step::Word), cx);
        word_right(WordRight) => this.move_to(this.visual_step(false, Step::Word), cx);
        select_left(SelectLeft) => this.select_to(this.visual_step(true, Step::Character), cx);
        select_right(SelectRight) => this.select_to(this.visual_step(false, Step::Character), cx);
        select_word_left(SelectWordLeft) => this.select_to(this.visual_step(true, Step::Word), cx);
        select_word_right(SelectWordRight) => this.select_to(this.visual_step(false, Step::Word), cx);
        home(Home) => this.move_to(this.line_start(), cx);
        end(End) => this.move_to(this.line_end(), cx);
        select_home(SelectHome) => this.select_to(this.line_start(), cx);
        select_end(SelectEnd) => this.select_to(this.line_end(), cx);
        select_all(SelectAll) => this.select_all_text(cx);
        copy(Copy) => this.copy_selection(cx);
        paste(Paste, window) => this.paste_clipboard(window, cx);
        submit(Submit) => this.press_return(SubmitKind::Plain, cx);
        submit_alternate(SubmitAlternate) => this.press_return(SubmitKind::Alternate, cx);
        submit_shift(SubmitShift) => this.press_return(SubmitKind::Shift, cx);
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(InputEvent::Cancel);
    }

    fn scroll_to_edge(&mut self, end: bool, cx: &mut Context<Self>) {
        self.viewport.reveal_caret = false;
        let edge = if end { px(f32::MAX / 4.) } else { px(0.) };
        if self.wraps() {
            self.viewport.y = edge;
        } else {
            self.viewport.x = edge;
            self.viewport.free_scroll = true;
        }
        cx.notify();
    }

    fn show_spelling_panel(
        &mut self,
        _: &ShowSpellingPanel,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.options.secure {
            return;
        }
        if let Some(services) = TextServices::get(cx) {
            services.show_spelling_panel();
        }
        self.select_next_misspelling(cx);
    }

    fn refresh_spelling_action(
        &mut self,
        _: &RefreshSpelling,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.spelling.checked = None;
        self.refresh_spelling(cx);
        cx.notify();
    }

    fn show_substitutions(
        &mut self,
        _: &ShowSubstitutions,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(services) = TextServices::get(cx) {
            services.show_substitutions_panel();
        }
    }

    pub fn transform_selection(
        &mut self,
        change: impl FnOnce(&str) -> String,
        cx: &mut Context<Self>,
    ) {
        if self.options.secure || self.selection.is_empty() {
            return;
        }
        let range = self.selection.clone();
        let Some(original) = self.text.get(range.clone()) else {
            return;
        };
        let changed = change(original);
        if changed == original {
            return;
        }
        let start = range.start;
        if !self.edit_as(Some(EditKind::Discrete), range, &changed, false, cx) {
            return;
        }
        self.selection = start..start + changed.len();
        cx.notify();
    }

    fn replace_text(&mut self, _: &ReplaceText, _: &mut Window, cx: &mut Context<Self>) {
        let table = TextServices::get(cx)
            .map(|services| services.text_replacements())
            .unwrap_or_default();
        self.transform_selection(|text| editing::replace_words(text, &table), cx);
    }

    pub fn share(&mut self, cx: &mut Context<Self>) {
        if self.options.secure || self.selection.is_empty() {
            return;
        }
        let Some(selected) = self.text.get(self.selection.clone()).map(str::to_owned) else {
            return;
        };
        if let Some(services) = TextServices::get(cx) {
            let request = self.look_up_request(&selected);
            let height = px(self.style.font_size * 1.3);
            let anchor = Bounds::new(
                point(
                    request.baseline_origin.x,
                    request.baseline_origin.y - height,
                ),
                size(px(1.), height),
            );
            services.share(&selected, anchor);
        }
    }

    fn typed_substitution(&self, typed: &str) -> Option<(Range<usize>, String)> {
        if self.options.secure || self.inline.marked().is_some() || !self.selection.is_empty() {
            return None;
        }
        let caret = self.selection.start;
        let before = self.text[..caret].chars().next_back();
        let subs = self.options.substitutions;
        if subs.quotes
            && let Some(quote) = editing::smart_quote(typed, before)
        {
            return Some((caret..caret, quote.to_owned()));
        }
        if subs.dashes && typed == "-" && before == Some('-') {
            return Some((caret - 1..caret, "\u{2014}".to_owned()));
        }
        None
    }

    fn replacement_before(&self, typed: &str, cx: &App) -> Option<(Range<usize>, String)> {
        if !self.options.substitutions.replacement
            || self.options.secure
            || self.inline.marked().is_some()
            || !self.selection.is_empty()
            || !editing::ends_word(typed)
        {
            return None;
        }
        let word = editing::word_before(&self.text, self.selection.start)?;
        let key = &self.text[word.clone()];
        let table = TextServices::get(cx)?.text_replacements();
        let (_, to) = table.iter().find(|(from, _)| from == key)?;
        Some((word, format!("{to}{typed}")))
    }

    pub fn folding_pasted_lines(mut self) -> Self {
        self.options.folds_pasted_lines = true;
        self
    }

    pub fn passing_idle_history(mut self) -> Self {
        self.options.passes_idle_history = true;
        self
    }

    fn passes_on_history_key(&self) -> bool {
        self.options.passes_idle_history && self.text.is_empty()
    }

    fn bump_text_revision(&mut self) {
        self.text_revision = self.text_revision.wrapping_add(1);
    }

    fn record_history(&mut self, before: impl FnOnce(&Self) -> TextState, kind: EditKind) -> bool {
        let coalesce = kind != EditKind::Discrete
            && self.undo_open_run == Some(kind)
            && self.history.can_undo();
        let before_state = if coalesce {
            TextState {
                text: String::new(),
                selection: 0..0,
            }
        } else {
            before(self)
        };
        let coalesced = self.history.record(before_state, kind);
        self.undo_open_run = (kind != EditKind::Discrete).then_some(kind);
        coalesced
    }

    fn break_history_typing(&mut self) {
        self.history.break_typing();
        self.undo_open_run = None;
    }

    fn clear_history_state(&mut self) {
        self.history.clear();
        self.undo_open_run = None;
    }

    pub fn clear_history(&mut self) {
        self.clear_history_state();
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    pub fn checks_spelling(&self) -> bool {
        self.spelling.enabled
    }

    pub fn misspelled_ranges(&self) -> &[Range<usize>] {
        &self.spelling.ranges
    }

    fn snapshot(&self) -> TextState {
        TextState {
            text: self.text.clone(),
            selection: self.selection.clone(),
        }
    }

    fn restore(&mut self, state: TextState, cx: &mut Context<Self>) {
        let deleting = state.text.len() < self.text.len();
        self.text = state.text;
        self.bump_text_revision();
        self.selection = clamp_to_boundary(&self.text, state.selection.start)
            ..clamp_to_boundary(&self.text, state.selection.end);
        self.finish_edit(deleting, cx);
    }

    fn finish_edit(&mut self, deleting: bool, cx: &mut Context<Self>) {
        self.reversed = false;
        self.inline = InlineText::None;
        self.granularity = Step::Character;
        self.viewport.goal_x = None;
        self.viewport.reveal_caret = true;
        cx.emit(InputEvent::Changed { deleting });
        cx.notify();
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) -> bool {
        if self.inline.marked().is_some() || !self.history.can_undo() {
            return false;
        }
        let current = self.snapshot();
        match self.history.undo(current) {
            Some(mut previous) => {
                self.undo_open_run = None;
                let restored_end = previous.selection.end;
                previous.selection = restored_end..restored_end;
                self.restore(previous, cx);
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) -> bool {
        if self.inline.marked().is_some() || !self.history.can_redo() {
            return false;
        }
        let current = self.snapshot();
        match self.history.redo(current) {
            Some(next) => {
                self.undo_open_run = None;
                self.restore(next, cx);
                true
            }
            None => false,
        }
    }

    pub fn set_checks_spelling(&mut self, checks: bool, cx: &mut Context<Self>) {
        if self.spelling.enabled != checks {
            self.spelling.enabled = checks;
            self.spelling.checked = None;
            self.spelling.ranges.clear();
            self.refresh_spelling(cx);
            cx.notify();
        }
    }

    fn refresh_spelling(&mut self, cx: &mut Context<Self>) {
        if !self.spelling.enabled || self.options.secure {
            self.spelling.ranges.clear();
            self.spelling.checked = None;
            return;
        }
        if self.spelling.checked.as_deref() == Some(self.text.as_str()) {
            return;
        }
        self.spelling.ranges = TextServices::get(cx)
            .map(|services| services.misspelled_ranges(&self.text))
            .unwrap_or_default()
            .into_iter()
            .filter(|range| {
                range.start < range.end
                    && range.end <= self.text.len()
                    && self.text.is_char_boundary(range.start)
                    && self.text.is_char_boundary(range.end)
            })
            .collect();
        self.spelling.checked = Some(self.text.clone());
    }

    pub fn edit_state(&self) -> FieldEditState {
        let selected = if self.options.secure {
            String::new()
        } else {
            self.text
                .get(self.selection.clone())
                .unwrap_or_default()
                .to_owned()
        };
        FieldEditState {
            owner: self.focus_owner(),
            window: 0,
            substitutions: self.options.substitutions,
            can_undo: self.history.can_undo(),
            can_redo: self.history.can_redo(),
            has_selection: !self.selection.is_empty(),
            has_text: !self.text.is_empty(),
            secure: self.options.secure,
            checks_spelling: self.spelling.enabled,
            selected_text: selected,
            text: if self.options.secure {
                String::new()
            } else {
                self.text.clone()
            },
        }
    }

    fn focus_owner(&self) -> u64 {
        let pointer = &self.focus as *const FocusHandle as usize;
        pointer as u64
    }

    pub fn max_len(mut self, max_len: usize) -> Self {
        self.options.max_len = Some(max_len);
        self
    }

    pub fn refused_long(&self) -> bool {
        self.refused_long
    }

    pub fn reset_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.set_text(text, false, cx);
        self.clear_history_state();
    }

    pub fn multiline(mut self) -> Self {
        self.options.multiline = true;
        self
    }

    pub fn tab_to_next(mut self) -> Self {
        self.options.tab_to_next = true;
        self
    }

    fn wraps(&self) -> bool {
        self.options.multiline && !self.options.secure
    }

    fn normalized<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if self.wraps() {
            normalize_newlines(text)
        } else if !text.as_bytes().iter().any(|&b| b == b'\n' || b == b'\r') {
            Cow::Borrowed(text)
        } else {
            Cow::Owned(text.replace(['\n', '\r'], " "))
        }
    }

    pub fn set_secure(&mut self, secure: bool, cx: &mut Context<Self>) {
        if self.options.secure != secure {
            self.options.secure = secure;
            self.inline = InlineText::None;
            cx.notify();
        }
    }

    pub fn is_secure(&self) -> bool {
        self.options.secure
    }

    fn shown_offset(&self, offset: usize) -> usize {
        if self.options.secure {
            secure_display_offset(&self.text, offset)
        } else {
            offset
        }
    }

    fn text_offset(&self, shown: usize) -> usize {
        if self.options.secure {
            secure_text_offset(&self.text, shown)
        } else {
            shown
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn typed(&self) -> &str {
        if self.has_completion() {
            &self.text[..self.selection.start]
        } else {
            &self.text
        }
    }

    pub fn selection(&self) -> Range<usize> {
        self.selection.clone()
    }

    pub fn has_completion(&self) -> bool {
        self.inline == InlineText::Completion
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    pub fn labelled(mut self, label: impl Into<SharedString>) -> Self {
        self.spoken_label = label.into();
        self
    }

    pub fn set_label(&mut self, label: impl Into<SharedString>) {
        self.spoken_label = label.into();
    }

    pub fn spoken_label(&self) -> &SharedString {
        if self.spoken_label.is_empty() {
            &self.placeholder
        } else {
            &self.spoken_label
        }
    }

    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    pub fn style(&self) -> &InputStyle {
        &self.style
    }

    pub fn set_style(&mut self, style: InputStyle, cx: &mut Context<Self>) {
        if self.style != style {
            self.style = style;
            cx.notify();
        }
    }

    pub fn set_text(&mut self, text: impl Into<String>, select_all: bool, cx: &mut Context<Self>) {
        let raw = text.into();
        let text = match self.normalized(&raw) {
            Cow::Borrowed(_) => raw,
            Cow::Owned(owned) => owned,
        };
        if self.inline.marked().is_some() && text == self.text {
            return;
        }
        self.paste.cancel();
        if self.session.is_some() && text != self.text {
            self.record_history(Self::snapshot, EditKind::Discrete);
        } else if self.session.is_none() {
            self.clear_history_state();
        }
        self.granularity = Step::Character;
        self.viewport.free_scroll = false;
        self.text = text;
        self.bump_text_revision();
        self.selection = if select_all {
            0..self.text.len()
        } else {
            self.text.len()..self.text.len()
        };
        self.reversed = false;
        self.inline = InlineText::None;
        self.viewport.x = px(0.);
        self.viewport.y = px(0.);
        self.viewport.goal_x = None;
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.reset_text("", cx);
    }

    pub fn set_completion(&mut self, suffix: &str, cx: &mut Context<Self>) {
        let typed_end = match self.inline {
            InlineText::Completion => self.selection.start,
            InlineText::None
                if self.selection.is_empty() && self.selection.end == self.text.len() =>
            {
                self.selection.end
            }
            _ => return,
        };
        self.text.truncate(typed_end);
        self.inline = if suffix.is_empty() {
            InlineText::None
        } else {
            if !suffix.as_bytes().iter().any(|&b| b == b'\n' || b == b'\r') {
                self.text.push_str(suffix);
            } else {
                self.text.push_str(&suffix.replace(['\n', '\r'], " "));
            }
            InlineText::Completion
        };
        self.bump_text_revision();
        self.selection = typed_end..self.text.len();
        self.reversed = false;
        cx.notify();
    }

    pub fn accept_completion(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.has_completion() {
            return false;
        }
        self.inline = InlineText::None;
        self.selection = self.text.len()..self.text.len();
        cx.notify();
        true
    }

    pub fn select_all_text(&mut self, cx: &mut Context<Self>) {
        self.break_history_typing();
        self.inline.dismiss_completion();
        self.selection = 0..self.text.len();
        self.reversed = false;
        cx.notify();
    }

    fn cursor(&self) -> usize {
        if self.reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let offset = clamp_to_boundary(&self.text, offset);
        KillBuffer::end_run(cx);
        self.selection = offset..offset;
        self.reversed = false;
        self.selection_changed(cx);
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let offset = clamp_to_boundary(&self.text, offset);
        KillBuffer::end_run(cx);
        if self.reversed {
            self.selection.start = offset;
        } else {
            self.selection.end = offset;
        }
        if self.selection.end < self.selection.start {
            self.reversed = !self.reversed;
            self.selection = self.selection.end..self.selection.start;
        }
        self.selection_changed(cx);
    }

    fn edit(&mut self, range: Range<usize>, insert: &str, deleting: bool, cx: &mut Context<Self>) {
        let kind = if deleting {
            EditKind::Deleting
        } else {
            EditKind::Typing
        };
        self.edit_as(Some(kind), range, insert, deleting, cx);
    }

    fn edit_as(
        &mut self,
        kind: Option<EditKind>,
        range: Range<usize>,
        insert: &str,
        deleting: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let start = clamp_to_boundary(&self.text, range.start);
        let end = clamp_to_boundary(&self.text, range.end.max(start));
        let insert = self.normalized(insert);
        if start == end && insert.is_empty() {
            return false;
        }
        if self.over_max_len(end - start, insert.len(), deleting, cx)
            || self.refuses(start..end, &insert)
        {
            return false;
        }
        if let Some(kind) = kind {
            let deletes = insert.is_empty() && self.inline.marked().is_none();
            let coalesced = self.record_history(
                |this| {
                    let mut before = this.snapshot();
                    if let Some(marked) = this.inline.marked() {
                        before.text.replace_range(marked.clone(), "");
                        before.selection = marked.start..marked.start;
                    }
                    if this.inline.marked().is_none() && start < end {
                        before.selection = start..end;
                    }
                    before
                },
                kind,
            );
            if coalesced && deletes {
                self.history.grow_deleted_span(start..end);
            }
        }
        self.text.replace_range(start..end, &insert);
        self.bump_text_revision();
        let cursor = start + insert.len();
        self.selection = cursor..cursor;
        self.finish_edit(deleting, cx);
        true
    }

    fn delete_with(&mut self, by: DeleteBy, forward: bool, cx: &mut Context<Self>) {
        let cursor = self.cursor();
        let selected = (!self.selection.is_empty()).then(|| self.selection.clone());
        let (range, kind) = match (by, forward) {
            (DeleteBy::Character, false) => (
                selected.unwrap_or(previous_boundary(&self.text, cursor)..cursor),
                EditKind::Deleting,
            ),
            (DeleteBy::Character, true) => (
                selected.unwrap_or(cursor..next_boundary(&self.text, cursor)),
                EditKind::Discrete,
            ),
            (DeleteBy::Word, false) => (
                selected.unwrap_or(self.word_before(cursor)..cursor),
                EditKind::Discrete,
            ),
            (DeleteBy::Word, true) => (
                selected.unwrap_or(cursor..self.word_after(cursor)),
                EditKind::Discrete,
            ),
            (DeleteBy::Line | DeleteBy::Paragraph, _) if selected.is_some() => {
                (selected.unwrap_or(cursor..cursor), EditKind::Discrete)
            }
            (DeleteBy::Line | DeleteBy::Paragraph, false) => {
                let start = if by == DeleteBy::Line {
                    self.visual_line(cursor).map_or(0, |line| line.start)
                } else {
                    self.paragraph_start(cursor)
                };
                (start.min(cursor)..cursor, EditKind::Discrete)
            }
            (DeleteBy::Line | DeleteBy::Paragraph, true) => {
                let end = if by == DeleteBy::Line {
                    self.visual_line(cursor)
                        .map_or(self.text.len(), |line| line.end)
                } else {
                    self.paragraph_end(cursor)
                };
                (cursor..end.max(cursor), EditKind::Discrete)
            }
        };
        if range.is_empty() {
            return;
        }
        self.edit_as(Some(kind), range, "", true, cx);
    }

    fn delete_decomposing(&mut self, cx: &mut Context<Self>) {
        if !self.selection.is_empty() {
            self.delete_with(DeleteBy::Character, false, cx);
            return;
        }
        let cursor = self.cursor();
        let start = previous_boundary(&self.text, cursor);
        if start == cursor {
            return;
        }
        match decomposed_without_last_scalar(&self.text[start..cursor]) {
            Some(kept) => self.edit_as(Some(EditKind::Discrete), start..cursor, &kept, true, cx),
            None => self.edit_as(Some(EditKind::Deleting), start..cursor, "", true, cx),
        };
    }

    fn paragraph_end(&self, from: usize) -> usize {
        if self.wraps() {
            self.text[from..]
                .find('\n')
                .map_or(self.text.len(), |at| from + at)
        } else {
            self.text.len()
        }
    }

    fn kill_paragraph_end(&mut self, cx: &mut Context<Self>) {
        let (start, end) = if self.selection.is_empty() {
            let start = self.cursor();
            let mut end = self.paragraph_end(start);
            if end == start && end < self.text.len() {
                end = next_boundary(&self.text, end);
            }
            (start, end)
        } else {
            (self.selection.start, self.selection.end)
        };
        if end <= start {
            return;
        }
        let killed = self.text[start..end].to_owned();
        if !self.options.secure {
            KillBuffer::kill(&killed, cx);
        }
        self.edit_as(Some(EditKind::Discrete), start..end, "", true, cx);
        if !self.options.secure {
            KillBuffer::kill("", cx);
        }
    }

    fn yank_kill_buffer(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = KillBuffer::yank(cx) {
            let text = if self.wraps() {
                text
            } else {
                text.replace(['\n', '\r'], " ")
            };
            self.edit_as(
                Some(EditKind::Discrete),
                self.selection.clone(),
                &text,
                false,
                cx,
            );
        }
    }

    fn transpose_at_caret(&mut self, cx: &mut Context<Self>) {
        if !self.selection.is_empty() {
            return;
        }
        if let Some((range, swapped, caret)) = editing::transpose_at(&self.text, self.cursor()) {
            self.edit_as(Some(EditKind::Discrete), range, &swapped, false, cx);
            self.selection = caret..caret;
            cx.notify();
        }
    }

    fn open_line(&mut self, _: &OpenLine, _: &mut Window, cx: &mut Context<Self>) {
        if !self.wraps() {
            return;
        }
        let at = self.selection.start;
        self.edit_as(
            Some(EditKind::Typing),
            self.selection.clone(),
            "\n",
            false,
            cx,
        );
        self.selection = at..at;
        cx.notify();
    }

    fn undo_action(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if !self.undo(cx) && self.passes_on_history_key() {
            cx.propagate();
        }
    }

    fn redo_action(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if !self.redo(cx) && self.passes_on_history_key() {
            cx.propagate();
        }
    }

    fn transform_range(&self) -> Range<usize> {
        if self.selection.is_empty() {
            editing::word_range_at(&self.text, self.cursor())
        } else {
            self.selection.clone()
        }
    }

    pub fn change_case(&mut self, change: CaseChange, cx: &mut Context<Self>) {
        if self.options.secure {
            return;
        }
        let range = self.transform_range();
        let Some(original) = self.text.get(range.clone()) else {
            return;
        };
        let changed = editing::change_case(original, change);
        if changed == original {
            return;
        }
        let start = range.start;
        if !self.edit_as(Some(EditKind::Discrete), range, &changed, false, cx) {
            return;
        }
        self.selection = start..start + changed.len();
        cx.notify();
    }

    fn spoken_text(&self) -> Option<String> {
        if self.options.secure {
            return None;
        }
        let text = if self.selection.is_empty() {
            self.text.as_str()
        } else {
            self.text.get(self.selection.clone()).unwrap_or_default()
        };
        (!text.trim().is_empty()).then(|| text.to_owned())
    }

    fn start_speaking(&mut self, _: &StartSpeaking, _: &mut Window, cx: &mut Context<Self>) {
        if let (Some(services), Some(text)) = (TextServices::get(cx), self.spoken_text()) {
            services.speak(&text);
        }
    }

    fn stop_speaking(&mut self, _: &StopSpeaking, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(services) = TextServices::get(cx) {
            services.stop_speaking();
        }
    }

    pub fn select_next_misspelling(&mut self, cx: &mut Context<Self>) -> bool {
        if self.options.secure {
            return false;
        }
        let ranges = TextServices::get(cx)
            .map(|services| services.misspelled_ranges(&self.text))
            .unwrap_or_default();
        let from = self.selection.end;
        let next = ranges
            .iter()
            .find(|range| range.start >= from)
            .or_else(|| ranges.first())
            .filter(|range| range.end <= self.text.len())
            .cloned();
        match next {
            Some(range) => {
                if let Some(services) = TextServices::get(cx) {
                    services
                        .update_spelling_panel(self.text.get(range.clone()).unwrap_or_default());
                }
                self.break_history_typing();
                self.selection = range;
                self.reversed = false;
                self.inline.dismiss_completion();
                self.viewport.reveal_caret = true;
                cx.notify();
                true
            }
            None => {
                if let Some(services) = TextServices::get(cx) {
                    services.update_spelling_panel("");
                }
                false
            }
        }
    }

    fn wrapped_text(&self) -> Option<&WrappedText> {
        self.viewport
            .wrapped()
            .filter(|_| self.wraps() && !self.text.is_empty())
    }

    fn visual_line(&self, index: usize) -> Option<Range<usize>> {
        let wrapped = self.wrapped_text()?;
        let range = wrapped.row_caret_range(wrapped.row_for_index(index));
        Some(range.start.min(self.text.len())..range.end.min(self.text.len()))
    }

    fn line_start(&self) -> usize {
        self.visual_line(self.cursor()).map_or(0, |line| line.start)
    }

    fn line_end(&self) -> usize {
        self.visual_line(self.cursor())
            .map_or(self.text.len(), |line| line.end)
    }

    fn vertical(&mut self, rows: isize, select: bool, cx: &mut Context<Self>) {
        let from = if select || self.selection.is_empty() {
            self.cursor()
        } else if rows < 0 {
            self.selection.start
        } else {
            self.selection.end
        };
        let edge = if rows < 0 { 0 } else { self.text.len() };
        let (target, goal) = match self.wrapped_text() {
            Some(wrapped) => {
                let goal = self
                    .viewport
                    .goal_x
                    .unwrap_or_else(|| wrapped.position_for_index(from).x);
                (
                    wrapped
                        .vertical_target(from, goal, rows)
                        .min(self.text.len()),
                    Some(goal),
                )
            }
            None => (edge, None),
        };
        if select {
            self.select_to(target, cx);
        } else {
            self.move_to(target, cx);
        }
        self.viewport.goal_x = goal;
    }

    fn paragraph_back_from(&self, from: usize) -> usize {
        let start = self.paragraph_start(from);
        if start < from || from == 0 {
            start
        } else {
            self.paragraph_start(previous_boundary(&self.text, from))
        }
    }

    fn paragraph_ahead_from(&self, from: usize) -> usize {
        let end = self.paragraph_end(from);
        if end > from || from >= self.text.len() {
            end
        } else {
            self.paragraph_end(next_boundary(&self.text, from))
        }
    }

    fn paragraph_start(&self, from: usize) -> usize {
        if self.wraps() {
            self.text[..from].rfind('\n').map_or(0, |at| at + 1)
        } else {
            0
        }
    }

    fn perform_movement(&mut self, selector: &str, cx: &mut Context<Self>) -> bool {
        let Some(command) = selector.strip_suffix(':') else {
            return false;
        };
        let (movement, extend) = match command.strip_suffix("AndModifySelection") {
            Some(movement) => (movement, true),
            None => (command, false),
        };
        let collapse = !extend && !self.selection.is_empty();
        let cursor = self.cursor();
        let target = match movement {
            "moveLeft" | "moveRight" if !extend => {
                self.move_visually(movement == "moveLeft", cx);
                return true;
            }
            "moveBackward" if collapse => self.selection.start,
            "moveForward" if collapse => self.selection.end,
            "moveLeft" => self.visual_step(true, Step::Character),
            "moveRight" => self.visual_step(false, Step::Character),
            "moveBackward" => previous_boundary(&self.text, cursor),
            "moveForward" => next_boundary(&self.text, cursor),
            "moveWordLeft" => self.visual_step(true, Step::Word),
            "moveWordRight" => self.visual_step(false, Step::Word),
            "moveWordBackward" => self.word_before(cursor),
            "moveWordForward" => self.word_after(cursor),
            "moveToBeginningOfLine" | "moveToLeftEndOfLine" => self.line_start(),
            "moveToEndOfLine" | "moveToRightEndOfLine" => self.line_end(),
            "moveToBeginningOfParagraph" => self.paragraph_start(cursor),
            "moveToEndOfParagraph" => self.paragraph_end(cursor),
            "moveParagraphBackward" => self.paragraph_back_from(cursor),
            "moveParagraphForward" => self.paragraph_ahead_from(cursor),
            "moveUp" | "moveDown" => {
                self.vertical(if movement == "moveUp" { -1 } else { 1 }, extend, cx);
                return true;
            }
            "moveToBeginningOfDocument" => 0,
            "moveToEndOfDocument" => self.text.len(),
            _ => return false,
        };
        if extend {
            self.select_to(target, cx);
        } else {
            self.move_to(target, cx);
        }
        true
    }

    pub fn perform_text_command(&mut self, selector: &str, cx: &mut Context<Self>) -> bool {
        match selector {
            "deleteBackward:" => self.delete_with(DeleteBy::Character, false, cx),
            "deleteBackwardByDecomposingPreviousCharacter:" => self.delete_decomposing(cx),
            "deleteForward:" => self.delete_with(DeleteBy::Character, true, cx),
            "deleteWordBackward:" => self.delete_with(DeleteBy::Word, false, cx),
            "deleteWordForward:" => self.delete_with(DeleteBy::Word, true, cx),
            "deleteToBeginningOfLine:" => self.delete_with(DeleteBy::Line, false, cx),
            "deleteToEndOfLine:" => self.delete_with(DeleteBy::Line, true, cx),
            "deleteToBeginningOfParagraph:" => self.delete_with(DeleteBy::Paragraph, false, cx),
            "deleteToEndOfParagraph:" => self.kill_paragraph_end(cx),
            "yank:" => self.yank_kill_buffer(cx),
            "transpose:" => self.transpose_at_caret(cx),
            _ if selector.starts_with("move") => return self.perform_movement(selector, cx),
            "selectAll:" | "selectLine:" | "selectParagraph:" if !self.wraps() => {
                self.select_all_text(cx)
            }
            "selectAll:" => self.select_all_text(cx),
            "selectWord:" => {
                let word = editing::word_range_at(&self.text, self.cursor());
                self.select_range(word, cx)
            }
            "uppercaseWord:" => self.change_case(CaseChange::Upper, cx),
            "lowercaseWord:" => self.change_case(CaseChange::Lower, cx),
            "capitalizeWord:" => self.change_case(CaseChange::Capitalize, cx),
            "centerSelectionInVisibleArea:" => {
                self.viewport.reveal_caret = true;
                cx.notify();
            }
            "scrollToBeginningOfDocument:" => self.scroll_to_edge(false, cx),
            "scrollToEndOfDocument:" => self.scroll_to_edge(true, cx),
            _ => return false,
        }
        true
    }

    fn select_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.selection =
            clamp_to_boundary(&self.text, range.start)..clamp_to_boundary(&self.text, range.end);
        self.reversed = false;
        self.selection_changed(cx);
    }

    fn selection_changed(&mut self, cx: &mut Context<Self>) {
        self.break_history_typing();
        self.granularity = Step::Character;
        self.inline.dismiss_completion();
        self.viewport.goal_x = None;
        self.viewport.reveal_caret = true;
        cx.notify();
    }

    pub fn word_before(&self, from: usize) -> usize {
        if self.options.secure {
            return 0;
        }
        self.words
            .as_ref()
            .and_then(|words| words.word_boundary(&self.text, from, false))
            .filter(|&at| at <= from && self.text.is_char_boundary(at))
            .unwrap_or_else(|| previous_word(&self.text, from))
    }

    pub fn word_after(&self, from: usize) -> usize {
        if self.options.secure {
            return self.text.len();
        }
        self.words
            .as_ref()
            .and_then(|words| words.word_boundary(&self.text, from, true))
            .filter(|&at| at >= from && at <= self.text.len() && self.text.is_char_boundary(at))
            .unwrap_or_else(|| next_word(&self.text, from))
    }

    pub fn word_around(&self, at: usize) -> Range<usize> {
        self.words
            .as_ref()
            .and_then(|words| words.word_around(&self.text, at))
            .filter(|range| {
                range.start <= range.end
                    && range.end <= self.text.len()
                    && self.text.is_char_boundary(range.start)
                    && self.text.is_char_boundary(range.end)
            })
            .unwrap_or_else(|| word_at(&self.text, at))
    }

    fn caret_point(&self, index: usize) -> Option<(Pixels, Pixels)> {
        if self.wraps() {
            let wrapped = self.wrapped_text()?;
            let at = wrapped.position_for_index(index.min(self.text.len()));
            return Some((at.x, at.y));
        }
        let line = self.viewport.layout()?;
        Some((line.x_for_index(self.shown_offset(index)), px(0.)))
    }

    pub fn visual_step(&self, leftward: bool, step: Step) -> usize {
        let from = self.cursor();
        let (backward, forward) = match step {
            Step::Character => (
                previous_boundary(&self.text, from),
                next_boundary(&self.text, from),
            ),
            Step::Word => (self.word_before(from), self.word_after(from)),
        };
        visual_target(
            leftward,
            [backward, forward],
            [
                self.caret_point(from),
                self.caret_point(backward),
                self.caret_point(forward),
            ],
        )
    }

    fn move_visually(&mut self, leftward: bool, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            self.move_to(self.visual_step(leftward, Step::Character), cx);
            return;
        }
        let (start, end) = (self.selection.start, self.selection.end);
        let to = match (self.caret_point(start), self.caret_point(end)) {
            (Some(a), Some(b)) if a.1 == b.1 && (a.0 > b.0) == leftward => end,
            _ if leftward => start,
            _ => end,
        };
        self.move_to(to, cx);
    }

    pub fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        if self.options.secure {
            return false;
        }
        match self
            .text
            .get(self.selection.clone())
            .filter(|s| !s.is_empty())
        {
            Some(selected) => {
                let selected = selected.to_owned();
                SmartPasteMemory::remember(
                    (self.granularity == Step::Word).then(|| selected.clone()),
                    cx,
                );
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
                true
            }
            None => false,
        }
    }

    pub fn delete_selection(&mut self, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            return;
        }
        let range = if self.granularity == Step::Word
            && !self.options.secure
            && self.options.substitutions.smart_insert
        {
            editing::smart_delete_range(&self.text, self.selection.clone())
        } else {
            self.selection.clone()
        };
        self.edit_as(Some(EditKind::Discrete), range, "", true, cx);
    }

    fn replace_selection_action(
        &mut self,
        action: &ReplaceSelection,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let start = self.selection.start;
        let text = self.normalized(&action.text);
        if !self.edit_as(
            Some(EditKind::Discrete),
            self.selection.clone(),
            &text,
            false,
            cx,
        ) {
            return;
        }
        self.selection = start..start + text.len();
        cx.notify();
    }

    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        if self.copy_selection(cx) {
            self.delete_selection(cx);
        }
    }

    fn pasted_text(&self, text: &str) -> String {
        if self.wraps() {
            text.to_owned()
        } else if self.options.folds_pasted_lines {
            editing::fold_pasted_lines(text)
        } else {
            text.trim_end_matches(['\n', '\r']).to_owned()
        }
    }

    pub fn insert_pasted(&mut self, text: &str, cx: &mut Context<Self>) {
        let mut pasted = self.pasted_text(text);
        if !self.options.secure
            && self.options.substitutions.smart_insert
            && self.selection.is_empty()
            && SmartPasteMemory::was_word(text, cx)
        {
            pasted = editing::smart_insert(&self.text, &self.selection, &pasted);
        }
        self.edit_as(
            Some(EditKind::Discrete),
            self.selection.clone(),
            &pasted,
            false,
            cx,
        );
    }

    fn paste_clipboard(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(engine) = cx.try_global::<EngineClipboard>().cloned() else {
            let later = cx
                .try_global::<PasteboardLater>()
                .and_then(|later| (later.0)());
            if let Some(reading) = later {
                self.paste_when_ready(reading, None, window, cx);
            } else if let Some(text) = clipboard_text(cx) {
                self.paste.cancel();
                self.insert_pasted(&text, cx);
            }
            return;
        };
        self.paste_when_ready((engine.0)(), Some(clipboard_text), window, cx);
    }

    fn paste_when_ready(
        &mut self,
        mut reading: futures::future::LocalBoxFuture<'static, Option<String>>,
        fallback: Option<fn(&mut App) -> Option<String>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let paste = move |input: &mut Self, answer, cx: &mut Context<Self>| {
            let text = engine_answer_or(answer, || fallback.and_then(|read| read(cx)));
            if let Some(text) = text {
                input.insert_pasted(&text, cx);
            }
        };
        if let Some(answer) = futures::FutureExt::now_or_never(&mut reading) {
            self.paste.cancel();
            paste(self, answer, cx);
            return;
        }
        let engine_paste = fallback.is_some();
        let session = self.paste.begin();
        let revision = self.text_revision;
        let selection = self.selection.clone();
        cx.spawn_in(window, async move |input, cx| {
            let answer = reading.await;
            input
                .update_in(cx, |input, window, cx| {
                    if input.paste.generation != session {
                        return;
                    }
                    let focused = input.focus.is_focused(window);
                    let current = input.text_revision == revision && input.selection == selection;
                    if focused && current {
                        paste(input, answer, cx);
                    }
                    let inserted = current && input.text_revision != revision;
                    input.release_held_returns(focused && (engine_paste || inserted), cx);
                })
                .ok();
        })
        .detach();
        cx.spawn_in(window, async move |input, cx| {
            cx.background_executor().timer(PASTE_HOLDS_RETURN_FOR).await;
            input
                .update_in(cx, |input, window, cx| {
                    if input.paste.generation == session
                        && let Some(held) = &input.paste.held_returns
                    {
                        if !held.is_empty() {
                            input.paste.generation += 1;
                        }
                        let replay = engine_paste && input.focus.is_focused(window);
                        input.release_held_returns(replay, cx);
                    }
                })
                .ok();
        })
        .detach();
    }

    fn release_held_returns(&mut self, replay: bool, cx: &mut Context<Self>) {
        if let Some(held) = self.paste.held_returns.take()
            && replay
        {
            for kind in held {
                self.press_return(kind, cx);
            }
        }
    }

    fn insert_newline(&mut self, cx: &mut Context<Self>) {
        self.edit(self.selection.clone(), "\n", false, cx);
    }

    fn press_return(&mut self, kind: SubmitKind, cx: &mut Context<Self>) {
        if let Some(held) = &mut self.paste.held_returns {
            held.push(kind);
            return;
        }
        if kind != SubmitKind::Alternate && self.wraps() {
            self.insert_newline(cx);
            return;
        }
        cx.emit(InputEvent::Submit(kind));
    }

    fn move_up(&mut self, _: &MoveUp, _: &mut Window, cx: &mut Context<Self>) {
        if self.wraps() {
            self.vertical(-1, false, cx);
            return;
        }
        cx.emit(InputEvent::Up);
    }

    fn move_down(&mut self, _: &MoveDown, _: &mut Window, cx: &mut Context<Self>) {
        if self.wraps() {
            self.vertical(1, false, cx);
            return;
        }
        cx.emit(InputEvent::Down);
    }

    fn accept(&mut self, _: &AcceptCompletion, window: &mut Window, cx: &mut Context<Self>) {
        if self.accept_completion(cx) {
            return;
        }
        if self.wraps() {
            self.edit(self.selection.clone(), "\t", false, cx);
        } else if self.options.tab_to_next {
            window.focus_next(cx);
        } else {
            cx.emit(InputEvent::Tab);
        }
    }

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    fn wrapped_local(&self, position: Point<Pixels>, bounds: Bounds<Pixels>) -> Point<Pixels> {
        point(
            position.x - bounds.left() - px(MULTILINE_INSET_X),
            position.y - bounds.top() + self.viewport.y,
        )
    }

    fn index_for_position(&self, position: Point<Pixels>) -> usize {
        if self.wraps() {
            let (Some(bounds), Some(wrapped)) = (self.viewport.bounds, self.viewport.wrapped())
            else {
                return if self.text.is_empty() {
                    0
                } else {
                    self.text.len()
                };
            };
            return wrapped
                .index_for_position(self.wrapped_local(position, bounds))
                .min(self.text.len());
        }
        let (Some(bounds), Some(line)) = (self.viewport.bounds, self.viewport.layout()) else {
            return self.text.len();
        };
        if self.text.is_empty() {
            return 0;
        }
        if position.x <= bounds.left() {
            return if self.viewport.x > px(0.) {
                self.text_offset(line.closest_index_for_x(self.viewport.x))
            } else {
                0
            };
        }
        self.text_offset(line.closest_index_for_x(position.x - bounds.left() + self.viewport.x))
            .min(self.text.len())
    }

    fn character_at(&self, position: Point<Pixels>) -> usize {
        let caret = self.index_for_position(position);
        if self.wraps() {
            return caret;
        }
        let (Some(bounds), Some(line)) = (self.viewport.bounds, self.viewport.layout()) else {
            return caret;
        };
        let x = position.x - bounds.left() + self.viewport.x;
        if x < px(0.) {
            return caret;
        }
        line.index_for_x(x)
            .map_or(caret, |shown| self.text_offset(shown).min(self.text.len()))
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        let index = self.index_for_position(event.position);
        self.pointer.drag = PointerDrag::Idle;
        let in_selection = !self.selection.is_empty()
            && index >= self.selection.start
            && index <= self.selection.end;
        if event.click_count <= 1
            && in_selection
            && !event.modifiers.shift
            && !self.options.secure
            && !self.has_completion()
        {
            self.pointer.drag = PointerDrag::Pressed {
                moved: self.selection.clone(),
                pressed_at: event.position,
                click_index: index,
            };
            self.pointer.last_click = Some((motion_clock::now(), index, 1));
            return;
        }
        let now = motion_clock::now();
        let clicks = match self.pointer.last_click {
            Some((at, previous, count))
                if now.duration_since(at) < DOUBLE_CLICK && previous == index =>
            {
                count.saturating_add(1).min(3)
            }
            _ => 1,
        };
        self.pointer.last_click = Some((now, index, clicks));
        match clicks {
            2 if self.options.secure => self.select_all_text(cx),
            2 => {
                let word = self.word_around(self.character_at(event.position));
                self.break_history_typing();
                self.pointer.drag = PointerDrag::Selecting {
                    word_anchor: Some(word.clone()),
                    position: None,
                };
                self.selection = word;
                self.reversed = false;
                self.inline.dismiss_completion();
                self.granularity = Step::Word;
                cx.notify();
            }
            3.. => self.select_all_text(cx),
            _ => {
                self.pointer.drag = PointerDrag::Selecting {
                    word_anchor: None,
                    position: None,
                };
                if event.modifiers.shift {
                    self.select_to(index, cx);
                } else {
                    self.move_to(index, cx);
                }
            }
        }
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        match self.pointer.drag {
            PointerDrag::Selecting { .. } => self.select_dragged_to(event.position, cx),
            PointerDrag::Pressed { click_index, .. } => self.move_to(click_index, cx),
            PointerDrag::Dragging { ref moved, .. } => {
                let target = self.index_for_position(event.position);
                self.finish_text_drag(moved.clone(), target, event.modifiers.alt, cx);
            }
            PointerDrag::Idle => {}
        }
        self.pointer.drag = PointerDrag::Idle;
    }

    fn finish_text_drag(
        &mut self,
        moved: Range<usize>,
        target: usize,
        copy: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(piece) = self.text.get(moved.clone()).map(str::to_owned) else {
            return;
        };
        let target = clamp_to_boundary(&self.text, target);
        if !copy && target >= moved.start && target <= moved.end {
            self.selection = moved;
            cx.notify();
            return;
        }
        if copy && self.over_max_len(0, piece.len(), false, cx) {
            return;
        }
        let insert_at = if !copy && target > moved.end {
            target - piece.len()
        } else {
            target
        };
        let apply = |text: &mut String| {
            if !copy {
                text.replace_range(moved, "");
            }
            text.insert_str(insert_at, &piece);
        };
        if let Some(accepts) = self.options.accepts {
            let mut next = self.text.clone();
            apply(&mut next);
            if !accepts(&next) {
                return;
            }
            self.record_history(Self::snapshot, EditKind::Discrete);
            self.text = next;
        } else {
            self.record_history(Self::snapshot, EditKind::Discrete);
            apply(&mut self.text);
        }
        self.bump_text_revision();
        self.selection = insert_at..insert_at + piece.len();
        self.break_history_typing();
        self.finish_edit(false, cx);
    }

    fn on_drop_items(
        &mut self,
        items: &ExternalItems,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.focus.is_focused(window) {
            return;
        }
        let text = match items.text() {
            Some(text) if !text.is_empty() => text.to_owned(),
            _ => items
                .urls()
                .iter()
                .map(|url| url.to_string())
                .collect::<Vec<_>>()
                .join(" "),
        };
        if text.is_empty() {
            return;
        }
        let index = self.index_for_position(window.mouse_position());
        self.selection = index..index;
        self.insert_pasted(&text, cx);
        let end = self.selection.end;
        self.selection = index.min(end)..end;
        cx.notify();
    }

    fn on_right_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        cx.stop_propagation();
        let index = self.index_for_position(event.position);
        let inside = !self.selection.is_empty()
            && index >= self.selection.start
            && index <= self.selection.end;
        if !inside {
            let word = if self.options.secure {
                index..index
            } else {
                self.word_around(self.character_at(event.position))
            };
            self.break_history_typing();
            self.selection = word;
            self.reversed = false;
            self.inline.dismiss_completion();
            self.granularity = if self.selection.is_empty() {
                Step::Character
            } else {
                Step::Word
            };
            cx.notify();
        }
        self.show_text_menu(window, cx);
    }

    pub fn text_menu_context(&self, cx: &App) -> TextMenuContext {
        let services = TextServices::get(cx);
        let selected = self
            .text
            .get(self.selection.clone())
            .unwrap_or_default()
            .to_owned();
        let single_word = !selected.is_empty()
            && !selected.chars().any(char::is_whitespace)
            && selected.chars().any(char::is_alphabetic);
        let misspelled = !self.options.secure
            && single_word
            && services
                .as_ref()
                .is_some_and(|services| !services.misspelled_ranges(&selected).is_empty());
        let guesses = if misspelled {
            services
                .as_ref()
                .map(|services| services.guesses(&self.text, self.selection.clone()))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        TextMenuContext {
            secure: self.options.secure,
            has_selection: !self.selection.is_empty(),
            has_text: !self.text.is_empty(),
            can_paste: services
                .as_ref()
                .is_none_or(|services| services.can_paste()),
            editable: true,
            word: (!self.options.secure && !selected.is_empty()).then_some(selected),
            guesses,
            misspelled,
            checks_while_typing: self.spelling.enabled,
            speaking: services
                .as_ref()
                .is_some_and(|services| services.is_speaking()),
            substitutions: self.options.substitutions,
        }
    }

    pub fn show_text_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(services) = TextServices::get(cx) else {
            return;
        };
        let context = self.text_menu_context(cx);
        let Some(reply) = services.show_menu(editing::text_menu_items(&context)) else {
            return;
        };
        let guesses = context.guesses;
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Some(id)) = reply.await {
                let _ = this.update_in(cx, |input, window, cx| {
                    input.run_menu_item(&id, &guesses, window, cx)
                });
            }
        })
        .detach();
    }

    pub fn run_menu_item(
        &mut self,
        id: &str,
        guesses: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let services = TextServices::get(cx);
        if let Some(index) = id.strip_prefix(menu_ids::GUESS_PREFIX) {
            if let Some(guess) = index.parse::<usize>().ok().and_then(|i| guesses.get(i)) {
                let start = self.selection.start;
                if self.edit_as(
                    Some(EditKind::Discrete),
                    self.selection.clone(),
                    guess,
                    false,
                    cx,
                ) {
                    self.selection = start..start + guess.len();
                }
                self.spelling.checked = None;
                self.refresh_spelling(cx);
                cx.notify();
            }
            return;
        }
        let selected = self
            .text
            .get(self.selection.clone())
            .unwrap_or_default()
            .to_owned();
        match id {
            menu_ids::IGNORE_SPELLING | menu_ids::LEARN_SPELLING => {
                if let Some(services) = services {
                    if id == menu_ids::LEARN_SPELLING {
                        services.learn_word(&selected);
                    } else {
                        services.ignore_word(&selected);
                    }
                }
                self.spelling.checked = None;
                self.refresh_spelling(cx);
                cx.notify();
            }
            menu_ids::LOOK_UP => {
                if let Some(services) = services {
                    services.look_up(self.look_up_request(&selected));
                }
            }
            menu_ids::SEARCH_WEB => {
                if let Some(services) = services {
                    services.search_web(&selected);
                }
            }
            menu_ids::CUT => self.cut(&Cut, window, cx),
            menu_ids::COPY => self.copy(&Copy, window, cx),
            menu_ids::PASTE => self.paste(&Paste, window, cx),
            menu_ids::PASTE_AND_MATCH_STYLE => {
                self.paste_and_match_style(&PasteAndMatchStyle, window, cx)
            }
            menu_ids::DELETE => self.delete_selection(cx),
            menu_ids::SELECT_ALL => self.select_all_text(cx),
            menu_ids::CHECK_DOCUMENT => {
                self.select_next_misspelling(cx);
            }
            menu_ids::CHECK_WHILE_TYPING => {
                let checks = !self.spelling.enabled;
                self.set_checks_spelling(checks, cx);
            }
            menu_ids::UPPERCASE => self.change_case(CaseChange::Upper, cx),
            menu_ids::LOWERCASE => self.change_case(CaseChange::Lower, cx),
            menu_ids::CAPITALIZE => self.change_case(CaseChange::Capitalize, cx),
            menu_ids::SHARE => self.share(cx),
            menu_ids::SHOW_SPELLING_PANEL => {
                self.show_spelling_panel(&ShowSpellingPanel, window, cx)
            }
            menu_ids::REPLACE_QUOTES => self.replace_quotes(&ReplaceQuotes, window, cx),
            menu_ids::REPLACE_DASHES => self.replace_dashes(&ReplaceDashes, window, cx),
            menu_ids::REPLACE_TEXT => self.replace_text(&ReplaceText, window, cx),
            menu_ids::SHOW_SUBSTITUTIONS => self.show_substitutions(&ShowSubstitutions, window, cx),
            menu_ids::SMART_INSERT => self.toggle_smart_insert(&ToggleSmartInsert, window, cx),
            menu_ids::SMART_QUOTES => self.toggle_smart_quotes(&ToggleSmartQuotes, window, cx),
            menu_ids::SMART_DASHES => self.toggle_smart_dashes(&ToggleSmartDashes, window, cx),
            menu_ids::SMART_LINKS => self.toggle_smart_links(&ToggleSmartLinks, window, cx),
            menu_ids::DATA_DETECTORS => {
                self.toggle_data_detectors(&ToggleDataDetectors, window, cx)
            }
            menu_ids::TEXT_REPLACEMENT => {
                self.toggle_text_replacement(&ToggleTextReplacement, window, cx)
            }
            menu_ids::START_SPEAKING => self.start_speaking(&StartSpeaking, window, cx),
            menu_ids::STOP_SPEAKING => self.stop_speaking(&StopSpeaking, window, cx),
            _ => {}
        }
    }

    fn look_up_request(&self, text: &str) -> LookUp {
        let bounds = self.viewport.bounds.unwrap_or_default();
        let x = match (self.viewport.layout(), self.wraps()) {
            (Some(line), false) => {
                line.x_for_index(self.shown_offset(self.selection.start)) - self.viewport.x
            }
            _ => self.viewport.wrapped().map_or(px(0.), |wrapped| {
                wrapped.position_for_index(self.selection.start).x
            }),
        };
        let line_height = if self.wraps() {
            px(line_height::PROSE_BODY)
        } else {
            bounds.size.height
        };
        let row_top = match (self.viewport.wrapped(), self.wraps()) {
            (Some(wrapped), true) => {
                wrapped.position_for_index(self.selection.start).y - self.viewport.y
            }
            _ => px(0.),
        };
        let baseline = row_top + (line_height + px(self.style.font_size * 0.76)) / 2.;
        LookUp {
            text: text.to_owned(),
            baseline_origin: point(bounds.left() + x, bounds.top() + baseline),
            font_size: self.style.font_size,
        }
    }

    fn line_scroll_limit(&self) -> Option<Pixels> {
        let (bounds, line) = (self.viewport.bounds?, self.viewport.layout()?);
        let limit = line.width - bounds.size.width + px(2.);
        (limit > px(0.)).then_some(limit)
    }

    fn on_scroll_wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.wraps() {
            self.scroll_line(event, cx);
            return;
        }
        let (Some(bounds), Some(wrapped)) = (self.viewport.bounds, self.viewport.wrapped()) else {
            return;
        };
        let viewport = bounds.size.height;
        let content = wrapped.height();
        if content <= viewport {
            return;
        }
        cx.stop_propagation();
        let delta = event.delta.pixel_delta(wrapped.line_height());
        let next = clamp_scroll(self.viewport.y - delta.y, viewport, content);
        if next != self.viewport.y {
            self.viewport.y = next;
            cx.notify();
        }
    }

    fn scroll_line(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let Some(bounds) = self.viewport.bounds else {
            return;
        };
        let delta = event.delta.pixel_delta(bounds.size.height);
        let limit = self.line_scroll_limit();
        let can_move = limit.is_some_and(|limit| {
            (delta.x > px(0.) && self.viewport.x > px(0.))
                || (delta.x < px(0.) && self.viewport.x < limit)
        });
        let wants = can_move && delta.x.abs() > delta.y.abs();
        let takes = if event.delta.precise() {
            let phased_device = self.viewport.phased_sources.note(event);
            if self.viewport.gesture_bounds.missed_before(event)
                || self.swipe_was_interrupted(event)
            {
                self.viewport.swipe = SwipeClaim::Unseen;
            }
            let (swipe, takes) = self.viewport.swipe.next(event, delta, wants, phased_device);
            self.viewport.swipe = swipe;
            takes
        } else {
            wants
        };
        if !takes {
            return;
        }
        cx.stop_propagation();
        let Some(limit) = limit else {
            return;
        };
        let next = (self.viewport.x - delta.x).clamp(px(0.), limit);
        if next != self.viewport.x {
            self.viewport.x = next;
            self.viewport.free_scroll = true;
            self.viewport.reveal_caret = false;
            cx.notify();
        }
    }

    fn swipe_was_interrupted(&self, event: &ScrollEvent) -> bool {
        let coasting = matches!(
            self.viewport.swipe,
            SwipeClaim::Owned {
                stage: SwipeStage::Lifted | SwipeStage::Coasting,
                ..
            }
        );
        let caret_wants_view = self.viewport.reveal_caret || !self.viewport.free_scroll;
        coasting && event.momentum_phase != gpui::ScrollPhase::None && caret_wants_view
    }

    fn end_selection_drag(&mut self) {
        if self.pointer.drag.selecting() {
            self.pointer.drag = PointerDrag::Idle;
        }
    }

    fn drag_select_to(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_dragged_to(position, cx);
        let Some(step) = self.edge_scroll_toward(position) else {
            return;
        };
        if let PointerDrag::Selecting {
            position: pointer, ..
        } = &mut self.pointer.drag
        {
            *pointer = Some(position);
        }
        if self.pointer.edge_timer_running || !self.can_edge_scroll(step) {
            return;
        }
        self.pointer.edge_timer_running = true;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(EDGE_SCROLL_TICK).await;
                let more = this
                    .update_in(cx, |input, window, cx| input.edge_scroll_tick(window, cx))
                    .unwrap_or(false);
                if !more {
                    break;
                }
            }
            this.update(cx, |input, _| input.pointer.edge_timer_running = false)
                .ok();
        })
        .detach();
    }

    fn edge_scroll_tick(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        if !self.focus.is_focused(window) || !window.is_window_active() {
            self.end_selection_drag();
            return false;
        }
        self.step_edge_scroll(cx)
    }

    fn edge_scroll_toward(&self, pointer: Point<Pixels>) -> Option<Pixels> {
        let bounds = self.viewport.bounds?;
        Some(if self.wraps() {
            edge_scroll_step(pointer.y, bounds.top(), bounds.bottom())
        } else {
            edge_scroll_step(pointer.x, bounds.left(), bounds.right())
        })
    }

    fn edge_scroll_limit(&self) -> Option<Pixels> {
        if !self.wraps() {
            return self.line_scroll_limit();
        }
        let (bounds, wrapped) = (self.viewport.bounds?, self.viewport.wrapped()?);
        let limit = wrapped.height() - bounds.size.height;
        (limit > px(0.)).then_some(limit)
    }

    fn edge_scroll_offset(&self) -> Pixels {
        if self.wraps() {
            self.viewport.y
        } else {
            self.viewport.x
        }
    }

    fn can_edge_scroll(&self, step: Pixels) -> bool {
        let Some(limit) = self.edge_scroll_limit() else {
            return false;
        };
        let offset = self.edge_scroll_offset();
        (step < px(0.) && offset > px(0.)) || (step > px(0.) && offset < limit)
    }

    fn step_edge_scroll(&mut self, cx: &mut Context<Self>) -> bool {
        let PointerDrag::Selecting {
            position: Some(pointer),
            ..
        } = self.pointer.drag
        else {
            return false;
        };
        let (Some(step), Some(limit)) =
            (self.edge_scroll_toward(pointer), self.edge_scroll_limit())
        else {
            return false;
        };
        let offset = self.edge_scroll_offset();
        let next = (offset + step).clamp(px(0.), limit);
        if step == px(0.) || next == offset {
            return false;
        }
        if self.wraps() {
            self.viewport.y = next;
        } else {
            self.viewport.x = next;
        }
        self.select_dragged_to(pointer, cx);
        cx.notify();
        true
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pointer.drag.selecting() {
            if event.pressed_button == Some(MouseButton::Left) {
                self.drag_select_to(event.position, window, cx);
            } else {
                self.end_selection_drag();
            }
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let moved = match &self.pointer.drag {
            PointerDrag::Pressed {
                moved, pressed_at, ..
            } => {
                let delta = event.position - *pressed_at;
                let beyond_slop = f32::from(delta.x).abs() > TEXT_DRAG_SLOP
                    || f32::from(delta.y).abs() > TEXT_DRAG_SLOP;
                if !beyond_slop {
                    return;
                }
                moved
            }
            PointerDrag::Dragging { moved, .. } => moved,
            _ => return,
        };
        let index = self.index_for_position(event.position);
        if self.pointer.drag.drop_caret() != Some(index) {
            self.pointer.drag = PointerDrag::Dragging {
                moved: moved.clone(),
                drop_caret: index,
            };
            cx.notify();
        }
    }

    fn replacement_range(&self, explicit: Option<&Range<usize>>) -> Range<usize> {
        explicit
            .map(|range| self.range_from_utf16(range))
            .unwrap_or_else(|| self.inline.marked().unwrap_or(&self.selection).clone())
    }

    fn utf16_to_offset(&self, utf16: usize) -> usize {
        if self.text.is_ascii() {
            return utf16.min(self.text.len());
        }
        let mut utf8 = 0;
        let mut count = 0;
        for c in self.text.chars() {
            if count >= utf16 {
                break;
            }
            count += c.len_utf16();
            utf8 += c.len_utf8();
        }
        utf8
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        if self.text.is_ascii() {
            return offset.min(self.text.len());
        }
        let mut utf16 = 0;
        let mut count = 0;
        for c in self.text.chars() {
            if count >= offset {
                break;
            }
            count += c.len_utf8();
            utf16 += c.len_utf16();
        }
        utf16
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.utf16_to_offset(range.start)..self.utf16_to_offset(range.end)
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        if self.options.secure {
            return None;
        }
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        self.text.get(range).map(str::to_owned)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selection),
            reversed: self.reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selection = self.range_from_utf16(&range_utf16);
        self.reversed = false;
        self.inline.dismiss_completion();
        self.break_history_typing();
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        if self.text.is_ascii() {
            Some(self.text.len())
        } else {
            Some(self.text.encode_utf16().count())
        }
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.inline.marked().map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let InlineText::Marked(_) = self.inline {
            self.inline = InlineText::None;
        }
        cx.notify();
    }

    fn do_command_by_selector(
        &mut self,
        selector: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.inline.marked().is_none()
            && self.focus.is_focused(window)
            && self.perform_text_command(selector, cx)
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.replacement_range(range_utf16.as_ref());
        let kind = if self.inline.marked().is_some() {
            None
        } else if range_utf16.is_some() && !range.is_empty() {
            Some(EditKind::Discrete)
        } else {
            Some(EditKind::Typing)
        };
        if kind == Some(EditKind::Typing) && range_utf16.is_none() {
            if let Some((range, text)) = self.replacement_before(new_text, cx) {
                self.edit_as(Some(EditKind::Discrete), range, &text, false, cx);
                return;
            }
            if let Some((range, text)) = self.typed_substitution(new_text) {
                self.edit_as(kind, range, &text, false, cx);
                return;
            }
        }
        self.edit_as(kind, range, new_text, false, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.replacement_range(range_utf16.as_ref());
        let start = clamp_to_boundary(&self.text, range.start);
        let end = clamp_to_boundary(&self.text, range.end.max(start));
        if self.over_max_len(end - start, new_text.len(), false, cx) {
            return;
        }
        if self.inline.marked().is_none() {
            self.record_history(Self::snapshot, EditKind::Typing);
        }
        let previous_len = self.text.len();
        self.text.replace_range(start..end, new_text);
        self.bump_text_revision();
        self.inline = if new_text.is_empty() {
            InlineText::None
        } else {
            InlineText::Marked(start..start + new_text.len())
        };
        let base = self.offset_to_utf16(start);
        let inserted = new_text.encode_utf16().count();
        self.selection = new_selected_range_utf16
            .map(|selected| {
                self.range_from_utf16(
                    &(base + selected.start.min(inserted)..base + selected.end.min(inserted)),
                )
            })
            .unwrap_or_else(|| start + new_text.len()..start + new_text.len());
        self.reversed = false;
        self.viewport.goal_x = None;
        self.viewport.reveal_caret = true;
        cx.emit(InputEvent::Changed {
            deleting: self.text.len() < previous_len,
        });
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if self.wraps() {
            let range = self.range_from_utf16(&range_utf16);
            let origin = point(
                bounds.left() + px(MULTILINE_INSET_X),
                bounds.top() - self.viewport.y,
            );
            let Some(wrapped) = self.wrapped_text() else {
                let height = px(line_height::PROSE_BODY);
                return Some(Bounds::new(origin, size(px(0.), height)));
            };
            let start = wrapped.position_for_index(range.start);
            let end = wrapped.position_for_index(range.end);
            let right = if end.y == start.y { end.x } else { start.x };
            return Some(Bounds::from_corners(
                origin + start,
                origin + point(right, start.y + wrapped.line_height()),
            ));
        }
        let line = self.viewport.layout()?;
        let range = self.range_from_utf16(&range_utf16);
        Some(Bounds::from_corners(
            point(
                bounds.left() + line.x_for_index(self.shown_offset(range.start)) - self.viewport.x,
                bounds.top(),
            ),
            point(
                bounds.left() + line.x_for_index(self.shown_offset(range.end)) - self.viewport.x,
                bounds.bottom(),
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let local = self.viewport.bounds?.localize(&point)?;
        if self.wraps() {
            let wrapped = self.viewport.wrapped()?;
            let index = wrapped
                .index_for_position(gpui::point(
                    local.x - px(MULTILINE_INSET_X),
                    local.y + self.viewport.y,
                ))
                .min(self.text.len());
            return Some(self.offset_to_utf16(index));
        }
        let line = self.viewport.layout()?;
        let shown = line.closest_index_for_x(local.x + self.viewport.x);
        Some(self.offset_to_utf16(self.text_offset(shown)))
    }
}

impl TextInput {
    fn a11y_role(&self) -> Role {
        if self.options.secure {
            Role::PasswordInput
        } else if self.wraps() {
            Role::MultilineTextInput
        } else {
            Role::TextInput
        }
    }

    fn a11y_shown_text(&mut self) -> SharedString {
        let secure = self.options.secure;
        if let Some((rev, was_secure, ref cached)) = self.cached_shown
            && rev == self.text_revision
            && was_secure == secure
        {
            return cached.clone();
        }
        let shown = if secure {
            SharedString::from(secure_display(&self.text))
        } else if let Some(shape) = &self.viewport.shape
            && shape.text.as_ref() == self.text
        {
            shape.text.clone()
        } else {
            SharedString::new(&self.text)
        };
        self.cached_shown = Some((self.text_revision, secure, shown.clone()));
        shown
    }

    fn a11y_selection(&self) -> (usize, usize) {
        let anchor = if self.reversed {
            self.selection.end
        } else {
            self.selection.start
        };
        let cursor = self.cursor();
        if !self.options.secure && self.text.is_ascii() {
            let len = self.text.len();
            return (anchor.min(len), cursor.min(len));
        }
        let chars = |offset: usize| {
            if self.options.secure {
                self.text
                    .get(..offset)
                    .map_or(0, |head| head.graphemes(true).count())
            } else {
                self.text
                    .get(..offset)
                    .map_or(0, |head| head.chars().count())
            }
        };
        (chars(anchor), chars(cursor))
    }

    fn publish_session(&mut self, focused: bool, window: &Window, cx: &mut Context<Self>) {
        let active = focused && window.is_window_active();
        if focused {
            let session = self.session.get_or_insert_default();
            if active && self.options.secure {
                if session.secure_claim.is_none() {
                    session.secure_claim = SecureInputClaim::claim(cx);
                }
            } else {
                session.secure_claim = None;
            }
        } else if self.session.take().is_some() {
            self.paste.cancel();
            self.clear_history_state();
            self.pointer.drag = PointerDrag::Idle;
            self.granularity = Step::Character;
            KillBuffer::end_run(cx);
        }
        let owner = self.focus_owner();
        let published = editing::focused_field_owner();
        if focused && (active || published.is_none() || published == Some(owner)) {
            let window_id = window.window_handle().window_id().as_u64();
            let flags = u8::from(self.history.can_undo())
                | (u8::from(self.history.can_redo()) << 1)
                | (u8::from(self.options.secure) << 2)
                | (u8::from(self.spelling.enabled) << 3);
            let fp = PublishedFingerprint {
                window: window_id,
                text_revision: self.text_revision,
                selection_start: self.selection.start,
                selection_end: self.selection.end,
                substitutions: self.options.substitutions,
                flags,
            };
            if published != Some(owner) || self.published_fingerprint != Some(fp) {
                let mut state = self.edit_state();
                state.window = window_id;
                editing::publish_focused_field(Some(state));
                self.published_fingerprint = Some(fp);
            }
        } else if !focused {
            self.published_fingerprint = None;
            editing::withdraw_focused_field(owner);
        }
        self.refresh_spelling(cx);
    }
}

impl Drop for TextInput {
    fn drop(&mut self) {
        editing::withdraw_focused_field(self.focus_owner());
    }
}

pub fn a11y_text_children(
    builder: &mut A11ySubtreeBuilder,
    shown: &str,
    selection: (usize, usize),
) {
    let mut run = accesskit::Node::new(Role::TextRun);
    run.set_value(shown.to_owned());
    let lengths: Vec<u8> = shown
        .chars()
        .map(|c| u8::try_from(c.len_utf8()).unwrap_or(4))
        .collect();
    run.set_character_lengths(lengths);
    let run_id = builder.synthetic_node_id("text-run");
    builder.push_child(run_id, run);
    let position = |character_index: usize| accesskit::TextPosition {
        node: run_id,
        character_index,
    };
    builder
        .parent_node()
        .set_text_selection(accesskit::TextSelection {
            anchor: position(selection.0),
            focus: position(selection.1),
        });
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        self.publish_session(focused, window, cx);
        let shown = self.a11y_shown_text();
        let selection = self.a11y_selection();
        let role = self.a11y_role();
        let placeholder = if self.options.verbatim_placeholder {
            self.placeholder.clone()
        } else {
            crate::i18n::shared(self.placeholder.clone())
        };
        let spoken = if self.spoken_label.is_empty() {
            placeholder.clone()
        } else {
            crate::i18n::shared(self.spoken_label.clone())
        };
        let wraps = self.wraps();
        let line_height = if wraps {
            line_height::PROSE_BODY
        } else {
            (self.style.font_size * 1.3).round()
        };
        let displayed = if self.text.is_empty() {
            placeholder.clone()
        } else {
            shown.clone()
        };
        let field = div()
            .id("text-input")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .role(role)
            .when(!spoken.is_empty(), |this| this.aria_label(spoken))
            .aria_value(shown.clone())
            .when(!placeholder.is_empty(), |this| {
                this.aria_placeholder(placeholder)
            })
            .a11y_synthetic_children(move |builder| a11y_text_children(builder, &shown, selection))
            .cursor(CursorStyle::IBeam)
            .flex()
            .w_full()
            .when(wraps, |this| this.h_full().items_start())
            .when(!wraps, |this| this.items_center().h(px(line_height)))
            .overflow_hidden();
        listen_actions!(field, cx {
            backspace delete delete_word_left delete_decomposing_action delete_to_start left right
            word_left word_right select_left select_right select_word_left select_word_right home
            end select_home select_end select_all copy cut paste submit submit_alternate
            submit_shift cancel move_up move_down accept show_character_palette select_up
            select_down document_start document_end select_document_start select_document_end
            undo_action redo_action paste_and_match_style delete_word_right delete_to_end
            kill_to_end yank transpose open_line previous_line next_line page_down_line
            check_spelling toggle_spell_checking uppercase_word lowercase_word capitalize_word
            start_speaking stop_speaking delete_selection_action replace_selection_action
            scroll_to_start scroll_to_end select_to_start select_to_end show_spelling_panel
            refresh_spelling_action show_substitutions toggle_smart_insert toggle_smart_quotes
            toggle_smart_dashes toggle_smart_links toggle_data_detectors toggle_text_replacement
            replace_quotes replace_dashes replace_text share_selection
        })
        .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_mouse_down))
        .when(focused, |this| {
            this.drag_over::<ExternalItems>(|style, _, _, _| style)
                .on_drop(cx.listener(Self::on_drop_items))
        })
        .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
        .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
        .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
        .on_mouse_move(cx.listener(|input, event, window, cx| {
            if !input.pointer.drag.selecting() {
                input.on_mouse_move(event, window, cx);
            }
        }))
        .on_scroll(cx.listener(Self::on_scroll_wheel))
        .child(InputLine {
            displayed,
            input: cx.entity(),
            line_height: px(line_height),
            fills_height: wraps,
        })
    }
}

pub const MISSPELLING_UNDERLINE: Hsla = Hsla {
    h: 0.0,
    s: 0.85,
    l: 0.55,
    a: 1.0,
};

pub fn styled_runs(
    base: &TextRun,
    len: usize,
    marked: Option<Range<usize>>,
    misspelled: &[Range<usize>],
) -> smallvec::SmallVec<[TextRun; 1]> {
    if len == 0 {
        return smallvec::SmallVec::new();
    }
    if marked.is_none() && misspelled.is_empty() {
        return smallvec::smallvec![TextRun {
            len,
            underline: None,
            ..base.clone()
        }];
    }
    let mut cuts: smallvec::SmallVec<[usize; 8]> = smallvec::smallvec![0, len];
    for range in marked.iter().chain(misspelled.iter()) {
        cuts.push(range.start.min(len));
        cuts.push(range.end.min(len));
    }
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .filter(|pair| pair[1] > pair[0])
        .map(|pair| {
            let (start, end) = (pair[0], pair[1]);
            let inside = |range: &Range<usize>| range.start <= start && end <= range.end;
            let underline = if marked.as_ref().is_some_and(inside) {
                Some(UnderlineStyle {
                    color: Some(base.color),
                    thickness: px(1.),
                    wavy: false,
                })
            } else if misspelled.iter().any(inside) {
                Some(UnderlineStyle {
                    color: Some(MISSPELLING_UNDERLINE),
                    thickness: px(1.),
                    wavy: true,
                })
            } else {
                None
            };
            TextRun {
                len: end - start,
                underline,
                ..base.clone()
            }
        })
        .collect()
}

struct InputShape {
    text: SharedString,
    placeholder: bool,
    font: gpui::Font,
    font_size: Pixels,
    color: Hsla,
    scale: f32,
    line_height: Pixels,
    wrap_width: Option<Pixels>,
    marked: Option<Range<usize>>,
    misspelled: Vec<Range<usize>>,
    line: Option<ShapedLine>,
    wrapped: Option<WrappedText>,
}

struct InputLine {
    displayed: SharedString,
    input: Entity<TextInput>,
    line_height: Pixels,
    fills_height: bool,
}

struct InputPaint {
    shape: Rc<InputShape>,
    selection: smallvec::SmallVec<[PaintQuad; 1]>,
    caret: Option<PaintQuad>,
    scroll: Pixels,
    scroll_y: Pixels,
}

impl InputLine {
    fn shape(&self, input: &TextInput, bounds: Bounds<Pixels>, window: &Window) -> Rc<InputShape> {
        let placeholder = input.text.is_empty();
        let style = input.style;
        let color = if placeholder {
            style.placeholder
        } else {
            style.text
        };
        let mut font = window.text_style().font();
        font.weight = style.weight;
        let font_size = px(style.font_size);
        let scale = window.scale_factor();
        let wrap_width = input
            .wraps()
            .then(|| (bounds.size.width - px(MULTILINE_INSET_X) * 2.).max(px(1.)));
        let styled = !placeholder && !input.options.secure;
        let marked = input
            .inline
            .marked()
            .cloned()
            .filter(|range| styled && range.end <= self.displayed.len());
        let misspelled: &[Range<usize>] = if styled { &input.spelling.ranges } else { &[] };
        if let Some(shape) = &input.viewport.shape
            && shape.placeholder == placeholder
            && shape.text == self.displayed
            && shape.font == font
            && shape.font_size == font_size
            && shape.color == color
            && shape.scale == scale
            && shape.line_height == self.line_height
            && shape.wrap_width == wrap_width
            && shape.marked == marked
            && shape.misspelled == misspelled
            && shape
                .wrapped
                .as_ref()
                .is_none_or(|wrapped| shape.text.is_empty() || !wrapped.paragraphs.is_empty())
        {
            return shape.clone();
        }
        let text = self.displayed.clone();
        let run = TextRun {
            len: text.len(),
            font: font.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = styled_runs(&run, text.len(), marked.clone(), misspelled);
        let (line, wrapped) = if let Some(width) = wrap_width {
            let reused_lines = if !text.is_empty()
                && marked.is_none()
                && misspelled.is_empty()
                && let Some(prev) = &input.viewport.shape
                && prev.placeholder == placeholder
                && prev.font == font
                && prev.font_size == font_size
                && prev.color == color
                && prev.scale == scale
                && prev.line_height == self.line_height
                && prev.wrap_width == wrap_width
                && prev.marked.is_none()
                && prev.misspelled.is_empty()
                && let Some(prev_wrapped) = &prev.wrapped
                && !prev_wrapped.paragraphs.is_empty()
            {
                let prev_paras = &prev_wrapped.paragraphs;
                let new_slices: smallvec::SmallVec<[&str; 16]> = text.split('\n').collect();
                let mut prefix = 0;
                while prefix < new_slices.len()
                    && prefix < prev_paras.len()
                    && prev_paras[prefix].line.text.as_ref() == new_slices[prefix]
                {
                    prefix += 1;
                }
                let mut suffix = 0;
                while suffix < new_slices.len() - prefix
                    && suffix < prev_paras.len() - prefix
                    && prev_paras[prev_paras.len() - 1 - suffix].line.text.as_ref()
                        == new_slices[new_slices.len() - 1 - suffix]
                {
                    suffix += 1;
                }
                if prefix + suffix > 0 {
                    let mut out: Vec<Rc<WrappedLine>> = Vec::with_capacity(new_slices.len());
                    for para in &prev_paras[..prefix] {
                        out.push(para.line.clone());
                    }
                    let mut ok = true;
                    for &slice in &new_slices[prefix..new_slices.len() - suffix] {
                        let piece_run = TextRun {
                            len: slice.len(),
                            ..run.clone()
                        };
                        match window.text_system().shape_text(
                            SharedString::new(slice),
                            font_size,
                            std::slice::from_ref(&piece_run),
                            Some(width),
                            None,
                        ) {
                            Ok(mut shaped) if shaped.len() == 1 => {
                                out.push(Rc::new(shaped.remove(0)));
                            }
                            _ => {
                                ok = false;
                                break;
                            }
                        }
                    }
                    if ok {
                        for para in &prev_paras[prev_paras.len() - suffix..] {
                            out.push(para.line.clone());
                        }
                        Some(out)
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            };
            let wrapped = if let Some(rc_lines) = reused_lines {
                WrappedText::from_rc_lines(text.clone(), rc_lines, self.line_height)
            } else {
                let lines = if text.is_empty() {
                    Default::default()
                } else {
                    window
                        .text_system()
                        .shape_text(text.clone(), font_size, &runs, Some(width), None)
                        .unwrap_or_else(|error| {
                            log::debug!("text input failed to wrap: {error}");
                            Default::default()
                        })
                };
                WrappedText::new(text.clone(), lines, self.line_height)
            };
            (None, Some(wrapped))
        } else {
            let line = (!text.is_empty()).then(|| {
                window
                    .text_system()
                    .shape_line(text.clone(), font_size, &runs, None)
            });
            (line, None)
        };
        Rc::new(InputShape {
            text,
            placeholder,
            font,
            font_size,
            color,
            scale,
            line_height: self.line_height,
            wrap_width,
            marked,
            misspelled: misspelled.to_vec(),
            line,
            wrapped,
        })
    }

    fn prepaint_wrapped(
        &self,
        bounds: Bounds<Pixels>,
        shape: Rc<InputShape>,
        wrapped: &WrappedText,
        window: &mut Window,
        cx: &mut App,
    ) -> InputPaint {
        let input = self.input.read(cx);
        let style = input.style;
        let focused = input.focus.is_focused(window);
        let inset = px(MULTILINE_INSET_X);
        let has_text = !input.text.is_empty();
        let caret_at = if has_text {
            wrapped.position_for_index(input.cursor())
        } else {
            point(px(0.), px(0.))
        };
        let viewport = bounds.size.height;
        let content = if has_text {
            wrapped.height()
        } else {
            self.line_height
        };
        let scroll_y = if input.viewport.reveal_caret {
            reveal_scroll(
                input.viewport.y,
                caret_at.y,
                self.line_height,
                viewport,
                content,
            )
        } else {
            clamp_scroll(input.viewport.y, viewport, content)
        };
        let origin = point(bounds.left() + inset, bounds.top() - scroll_y);
        let right_edge = bounds.right() - inset;
        let selection = if has_text {
            wrapped
                .selection_spans(&input.selection)
                .into_iter()
                .map(|(row, left, right)| {
                    let top = origin.y + self.line_height * row as f32;
                    fill(
                        Bounds::from_corners(
                            point(origin.x + left, top),
                            point(
                                right.map_or(right_edge, |right| origin.x + right),
                                top + self.line_height,
                            ),
                        ),
                        style.selection,
                    )
                })
                .collect()
        } else {
            smallvec::SmallVec::new()
        };
        let caret_at = match input.pointer.drag.drop_caret().filter(|_| has_text) {
            Some(index) => Some(wrapped.position_for_index(index)),
            None => (focused && input.selection.is_empty()).then_some(caret_at),
        };
        let caret = caret_at.map(|caret_at| {
            fill(
                Bounds::new(
                    point(origin.x + caret_at.x, origin.y + caret_at.y + px(1.)),
                    size(px(1.5), self.line_height - px(2.)),
                ),
                style.caret,
            )
        });
        InputPaint {
            shape,
            selection,
            caret,
            scroll: px(0.),
            scroll_y,
        }
    }
}

impl Element for InputLine {
    type RequestLayoutState = ();
    type PrepaintState = InputPaint;

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = if self.fills_height {
            relative(1.).into()
        } else {
            self.line_height.into()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let style = input.style;
        let focused = input.focus.is_focused(window);
        let shape = self.shape(input, bounds, window);
        if let Some(wrapped) = &shape.wrapped {
            return self.prepaint_wrapped(bounds, shape.clone(), wrapped, window, cx);
        }
        let line = &shape.line;
        let cursor = input.cursor();
        let caret_x = match (line, input.text.is_empty()) {
            (Some(line), false) => line.x_for_index(input.shown_offset(cursor)),
            _ => px(0.),
        };
        let width = bounds.size.width;
        let free_scroll = input.viewport.free_scroll && !input.viewport.reveal_caret;
        let mut scroll = input.viewport.x;
        if !free_scroll {
            if caret_x - scroll > width - px(2.) {
                scroll = caret_x - width + px(2.);
            }
            if caret_x < scroll {
                scroll = caret_x;
            }
        }
        let text_width = line
            .as_ref()
            .filter(|_| !input.text.is_empty())
            .map_or(px(0.), |line| line.width);
        if text_width - scroll < width {
            scroll = (text_width - width + px(2.)).max(px(0.));
        }
        if free_scroll {
            scroll = scroll.max(px(0.));
        }
        let selection = (!input.selection.is_empty() && !input.text.is_empty())
            .then(|| {
                line.as_ref().map(|line| {
                    fill(
                        Bounds::from_corners(
                            point(
                                bounds.left()
                                    + line.x_for_index(input.shown_offset(input.selection.start))
                                    - scroll,
                                bounds.top(),
                            ),
                            point(
                                bounds.left()
                                    + line.x_for_index(input.shown_offset(input.selection.end))
                                    - scroll,
                                bounds.bottom(),
                            ),
                        ),
                        style.selection,
                    )
                })
            })
            .flatten();
        let drop_x = input.pointer.drag.drop_caret().and_then(|index| {
            line.as_ref()
                .map(|line| line.x_for_index(input.shown_offset(index)))
        });
        let caret = match drop_x {
            Some(x) => Some(fill(
                Bounds::new(
                    point(bounds.left() + x - scroll, bounds.top() + px(1.)),
                    size(px(1.5), bounds.size.height - px(2.)),
                ),
                style.caret,
            )),
            None => (focused && input.selection.is_empty()).then(|| {
                fill(
                    Bounds::new(
                        point(bounds.left() + caret_x - scroll, bounds.top() + px(1.)),
                        size(px(1.5), bounds.size.height - px(2.)),
                    ),
                    style.caret,
                )
            }),
        };
        InputPaint {
            shape,
            selection: selection.into_iter().collect(),
            caret,
            scroll,
            scroll_y: px(0.),
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let field = self.input.read(cx);
        let focused = field.focus.is_focused(window);
        let input = self.input.clone();
        window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
            if phase.capture() && input.read(cx).pointer.drag.selecting() {
                input.update(cx, |input, _| input.end_selection_drag());
            }
        });
        let input = self.input.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase.capture() && input.read(cx).pointer.drag.selecting() {
                input.update(cx, |input, cx| input.on_mouse_move(event, window, cx));
            }
        });
        if !field.wraps()
            && (focused
                || field.viewport.swipe != SwipeClaim::Unseen
                || (!prepaint.shape.placeholder
                    && prepaint
                        .shape
                        .line
                        .as_ref()
                        .is_some_and(|line| line.width + px(2.) > bounds.size.width)))
        {
            let input = self.input.clone();
            window.on_mouse_event(move |event: &ScrollEvent, phase, _, cx| {
                if phase.capture() && SwipeClaim::bounds_a_gesture(event) {
                    input.update(cx, |input, _| {
                        input.viewport.gesture_bounds.note_in_window()
                    });
                }
            });
        }
        if focused {
            window.handle_input(
                &field.focus,
                ElementInputHandler::new(bounds, self.input.clone()),
                cx,
            );
        }
        let scroll = prepaint.scroll;
        let scroll_y = prepaint.scroll_y;
        let line_height = self.line_height;
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for selection in prepaint.selection.drain(..) {
                window.paint_quad(selection);
            }
            if let Some(line) = prepaint.shape.line.as_ref() {
                let painted = line.paint(
                    point(bounds.left() - scroll, bounds.top()),
                    line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
                if let Err(error) = painted {
                    log::debug!("text input failed to paint: {error}");
                }
            }
            if let Some(wrapped) = prepaint.shape.wrapped.as_ref() {
                let left = bounds.left() + px(MULTILINE_INSET_X);
                let top = bounds.top() - scroll_y;
                for paragraph in &wrapped.paragraphs {
                    let y = top + line_height * paragraph.first_row as f32;
                    let rows = paragraph.line.wrap_boundaries().len() + 1;
                    if y > bounds.bottom() || y + line_height * (rows as f32) < bounds.top() {
                        continue;
                    }
                    let painted = paragraph.line.paint(
                        point(left, y),
                        line_height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                    if let Err(error) = painted {
                        log::debug!("text input failed to paint: {error}");
                    }
                }
            }
            if let Some(caret) = prepaint.caret.take() {
                window.paint_quad(caret);
            }
        });
        let viewport = &self.input.read(cx).viewport;
        if !viewport.reveal_caret
            && viewport.bounds == Some(bounds)
            && viewport.x == scroll
            && viewport.y == scroll_y
            && viewport
                .shape
                .as_ref()
                .is_some_and(|shape| Rc::ptr_eq(shape, &prepaint.shape))
        {
            return;
        }
        self.input.update(cx, |input, _| {
            input.viewport.shape = Some(prepaint.shape.clone());
            input.viewport.bounds = Some(bounds);
            input.viewport.x = scroll;
            input.viewport.y = scroll_y;
            input.viewport.free_scroll = input.viewport.free_scroll && !input.viewport.reveal_caret;
            input.viewport.reveal_caret = false;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};

    const CHAR: f32 = 7.8;
    const FIELD_WIDTH: f32 = 82.;
    const FIELD_HEIGHT: f32 = 54.;

    struct Field {
        input: Entity<TextInput>,
        height: f32,
    }

    impl Render for Field {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .w(px(FIELD_WIDTH))
                .h(px(self.height))
                .flex()
                .child(self.input.clone())
        }
    }

    fn field(
        cx: &mut TestAppContext,
        multiline: bool,
    ) -> (Entity<TextInput>, &mut VisualTestContext) {
        sized_field(cx, multiline, FIELD_HEIGHT)
    }

    fn field_on(
        cx: &mut TestAppContext,
        multiline: bool,
        platform: ardia_state::platform::Platform,
    ) -> (Entity<TextInput>, &mut VisualTestContext) {
        sized_field_on(cx, multiline, FIELD_HEIGHT, platform)
    }

    fn mac_field(
        cx: &mut TestAppContext,
        multiline: bool,
    ) -> (Entity<TextInput>, &mut VisualTestContext) {
        field_on(cx, multiline, ardia_state::platform::Platform::Mac)
    }

    fn sized_field(
        cx: &mut TestAppContext,
        multiline: bool,
        height: f32,
    ) -> (Entity<TextInput>, &mut VisualTestContext) {
        sized_field_on(
            cx,
            multiline,
            height,
            ardia_state::platform::Platform::current(),
        )
    }

    fn sized_field_on(
        cx: &mut TestAppContext,
        multiline: bool,
        height: f32,
        platform: ardia_state::platform::Platform,
    ) -> (Entity<TextInput>, &mut VisualTestContext) {
        cx.update(|cx| {
            cx.clear_key_bindings();
            cx.bind_keys(bindings_for(platform));
        });
        let (view, cx) = cx.add_window_view(|_, cx| {
            let input = cx.new(|cx| {
                let input = TextInput::new("", cx);
                if multiline { input.multiline() } else { input }
            });
            Field { input, height }
        });
        let input = view.read_with(cx, |field, _| field.input.clone());
        cx.update(|window, cx| focus_input(&input, window, cx));
        cx.run_until_parked();
        (input, cx)
    }

    #[gpui::test]
    fn caret_changes_reuse_shaping_but_text_and_style_changes_do_not(cx: &mut TestAppContext) {
        for multiline in [false, true] {
            let (input, cx) = field(cx, multiline);
            type_text(&input, cx, "these words wrap onto more rows");
            let shape = |cx: &mut VisualTestContext| {
                input.read_with(cx, |input, _| input.viewport.shape.clone().unwrap())
            };
            let initial = shape(cx);
            assert_eq!(initial.wrapped.is_some(), multiline);
            input.update(cx, |input, cx| input.move_to(1, cx));
            cx.run_until_parked();
            assert!(Rc::ptr_eq(&initial, &shape(cx)));
            type_text(&input, cx, "these words wrap onto more rows!");
            let edited = shape(cx);
            assert!(!Rc::ptr_eq(&initial, &edited));
            input.update(cx, |input, cx| {
                let mut style = input.style;
                style.font_size += 1.;
                input.set_style(style, cx);
            });
            cx.run_until_parked();
            assert!(!Rc::ptr_eq(&edited, &shape(cx)));
        }
    }

    type Answers =
        std::rc::Rc<std::cell::RefCell<Vec<futures::channel::oneshot::Sender<Option<String>>>>>;

    fn engine_clipboard(cx: &mut TestAppContext) -> Answers {
        let answers: Answers = Default::default();
        let pending = answers.clone();
        cx.update(|cx| {
            cx.set_global(EngineClipboard(std::rc::Rc::new(move || {
                let (send, receive) = futures::channel::oneshot::channel();
                pending.borrow_mut().push(send);
                futures::FutureExt::boxed_local(async move { receive.await.ok().flatten() })
            })))
        });
        answers
    }

    fn type_text(input: &Entity<TextInput>, cx: &mut VisualTestContext, text: &str) {
        input.update(cx, |input, cx| input.set_text(text, false, cx));
        cx.run_until_parked();
    }

    fn cols(x: Pixels) -> f32 {
        (f32::from(x) / CHAR * 100.).round() / 100.
    }

    fn at(position: Point<Pixels>) -> (f32, f32) {
        (cols(position.x), f32::from(position.y))
    }

    fn spans(wrapped: &WrappedText, range: Range<usize>) -> Vec<(usize, f32, Option<f32>)> {
        wrapped
            .selection_spans(&range)
            .into_iter()
            .map(|(row, left, right)| (row, cols(left), right.map(cols)))
            .collect()
    }

    fn shaped(cx: &mut VisualTestContext, text: &str, wrap: f32) -> WrappedText {
        cx.update(|window, _| {
            let shared = SharedString::from(text.to_owned());
            let run = TextRun {
                len: text.len(),
                font: window.text_style().font(),
                color: hsla(0., 0., 0., 1.),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let lines = window
                .text_system()
                .shape_text(shared.clone(), px(13.), &[run], Some(px(wrap)), None)
                .unwrap_or_default();
            WrappedText::new(shared, lines, px(18.))
        })
    }

    #[gpui::test]
    fn wrapped_rows_follow_word_wraps_and_newlines(cx: &mut TestAppContext) {
        let (_, cx) = field(cx, true);
        let text = "aaaa bbbb cccc\n\nxy";
        let wrapped = shaped(cx, text, CHAR * 10.5);
        let rows: Vec<(usize, usize, bool)> = wrapped
            .rows()
            .iter()
            .map(|row| (row.start, row.end, row.ends_paragraph))
            .collect();
        assert_eq!(
            rows,
            vec![
                (0, 10, false),
                (10, 14, true),
                (15, 15, true),
                (16, 18, true)
            ]
        );
        assert_eq!(wrapped.height(), px(18. * 4.));
        assert_eq!(at(wrapped.position_for_index(10)), (0., 18.));
        assert_eq!(at(wrapped.position_for_index(14)), (4., 18.));
        assert_eq!(at(wrapped.position_for_index(15)), (0., 36.));
        assert_eq!(at(wrapped.position_for_index(17)), (1., 54.));
        assert_eq!(wrapped.index_for_position(point(px(500.), px(2.))), 9);
        assert_eq!(
            wrapped.index_for_position(point(px(CHAR * 2.2), px(20.))),
            12
        );
        assert_eq!(wrapped.index_for_position(point(px(30.), px(40.))), 15);
        assert_eq!(wrapped.index_for_position(point(px(-4.), px(999.))), 16);
        assert_eq!(wrapped.index_for_position(point(px(5.), px(-9.))), 1);
        assert_eq!(wrapped.row_caret_range(0), 0..9);
        assert_eq!(wrapped.row_caret_range(1), 10..14);
    }

    #[gpui::test]
    fn selection_spans_cover_wraps_and_newlines(cx: &mut TestAppContext) {
        let (_, cx) = field(cx, true);
        let wrapped = shaped(cx, "aaaa bbbb cccc\n\nxy", CHAR * 10.5);
        assert_eq!(
            spans(&wrapped, 2..17),
            vec![
                (0, 2., None),
                (1, 0., None),
                (2, 0., None),
                (3, 0., Some(1.))
            ]
        );
        assert_eq!(spans(&wrapped, 10..12), vec![(1, 0., Some(2.))]);
        assert!(wrapped.selection_spans(&(4..4)).is_empty());
    }

    #[test]
    fn scroll_keeps_the_caret_row_inside_the_viewport() {
        let line = px(18.);
        let viewport = px(78.);
        let content = px(18. * 10.);
        assert_eq!(
            reveal_scroll(px(0.), px(0.), line, viewport, content),
            px(0.)
        );
        assert_eq!(
            reveal_scroll(px(0.), px(18. * 5.), line, viewport, content),
            px(18. * 6.) - viewport
        );
        assert_eq!(
            reveal_scroll(px(90.), px(36.), line, viewport, content),
            px(36.)
        );
        assert_eq!(
            reveal_scroll(px(500.), px(18. * 9.), line, viewport, content),
            content - viewport
        );
        assert_eq!(clamp_scroll(px(40.), viewport, px(50.)), px(0.));
        assert_eq!(clamp_scroll(px(-5.), viewport, content), px(0.));
    }

    #[gpui::test]
    fn return_inserts_a_newline_only_when_multiline(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, true);
        let submits = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = submits.clone();
        cx.update(|_, cx| {
            cx.subscribe(&input, move |_, event: &InputEvent, _| {
                if matches!(event, InputEvent::Submit(_)) {
                    seen.set(seen.get() + 1);
                }
            })
            .detach()
        });
        cx.simulate_input("ab");
        cx.simulate_keystrokes("enter");
        cx.simulate_input("c");
        cx.simulate_keystrokes("shift-enter");
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        assert_eq!(input.read_with(cx, |i, _| i.text().to_owned()), "ab\nc\n\t");
        assert_eq!(submits.get(), 0);
        input.update(cx, |i, cx| i.set_text("one\r\ntwo\rthree", false, cx));
        assert_eq!(
            input.read_with(cx, |i, _| i.text().to_owned()),
            "one\ntwo\nthree"
        );
    }

    #[gpui::test]
    fn single_line_keeps_submit_and_flattens_newlines(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, false);
        let submits = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = submits.clone();
        cx.update(|_, cx| {
            cx.subscribe(&input, move |_, event: &InputEvent, _| {
                if matches!(event, InputEvent::Submit(SubmitKind::Plain)) {
                    seen.set(seen.get() + 1);
                }
            })
            .detach()
        });
        type_text(&input, cx, "a\nb");
        cx.simulate_keystrokes("enter");
        cx.simulate_keystrokes("shift-up");
        cx.run_until_parked();
        assert_eq!(input.read_with(cx, |i, _| i.text().to_owned()), "a b");
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 0..3);
        assert_eq!(submits.get(), 1);
    }

    #[gpui::test]
    fn arrows_move_by_visual_line_and_keep_the_goal_x(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, true);
        type_text(&input, cx, "abcdefgh\nab\nabcdefgh");
        input.update(cx, |i, cx| i.move_to(6, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("down");
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 11..11);
        cx.simulate_keystrokes("down");
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 18..18);
        cx.simulate_keystrokes("up up");
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 6..6);
        cx.simulate_keystrokes("up");
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 0..0);
        cx.simulate_keystrokes("shift-down shift-down");
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 0..18);
        cx.simulate_keystrokes("cmd-down");
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 20..20);
        cx.simulate_keystrokes("cmd-shift-up");
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 0..20);
        cx.simulate_keystrokes("cmd-up");
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 0..0);
    }

    #[gpui::test]
    fn caret_moves_scroll_the_field_and_clicks_land_on_rows(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, true);
        type_text(&input, cx, "1\n2\n3\n4\n5\n6");
        input.update(cx, |i, cx| i.move_to(0, cx));
        cx.run_until_parked();
        assert_eq!(input.read_with(cx, |i, _| i.viewport.y), px(0.));
        cx.simulate_keystrokes("cmd-down");
        cx.run_until_parked();
        assert_eq!(
            input.read_with(cx, |i, _| i.viewport.y),
            px(18. * 6. - FIELD_HEIGHT)
        );
        let origin = input.read_with(cx, |i, _| i.viewport.bounds.map(|b| b.origin));
        let origin = origin.unwrap_or_default();
        cx.simulate_click(origin + point(px(1.), px(1.)), gpui::Modifiers::none());
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 6..6);
    }

    #[test]
    fn word_motion_skips_spaces_and_punctuation() {
        let text = "hello, big world";
        assert_eq!(previous_word(text, text.len()), 11);
        assert_eq!(previous_word(text, 11), 7);
        assert_eq!(previous_word(text, 7), 0);
        assert_eq!(previous_word(text, 0), 0);
        assert_eq!(next_word(text, 0), 5);
        assert_eq!(next_word(text, 5), 10);
        assert_eq!(next_word(text, 10), text.len());
    }

    #[test]
    fn grapheme_boundaries_keep_emoji_whole() {
        let text = "a👍🏽b";
        let after_emoji = next_boundary(text, 1);
        assert_eq!(&text[1..after_emoji], "👍🏽");
        assert_eq!(previous_boundary(text, after_emoji), 1);
        assert_eq!(clamp_to_boundary(text, 2), 1);
    }

    #[test]
    fn secure_text_shows_one_bullet_per_character_and_maps_offsets_back() {
        let text = "pa\u{e9}ss\u{1f44d}";
        let shown = secure_display(text);
        assert_eq!(shown.chars().count(), 6);
        assert!(shown.chars().all(|c| c == SECURE_BULLET));
        assert_eq!(secure_display_offset(text, 0), 0);
        assert_eq!(secure_display_offset(text, 2), 6);
        assert_eq!(secure_display_offset(text, 4), 9);
        assert_eq!(secure_display_offset(text, text.len()), 18);
        assert_eq!(secure_text_offset(text, 9), 4);
        assert_eq!(secure_text_offset(text, 18), text.len());
        assert_eq!(secure_text_offset(text, 99), text.len());
        assert_eq!(secure_text_offset("", 3), 0);
    }

    struct FakeServices {
        menus: parking_lot::Mutex<Vec<Vec<String>>>,
        pick: parking_lot::Mutex<Option<String>>,
        secure: std::sync::atomic::AtomicIsize,
    }

    impl FakeServices {
        fn new(pick: Option<&str>) -> std::sync::Arc<Self> {
            std::sync::Arc::new(FakeServices {
                menus: parking_lot::Mutex::new(Vec::new()),
                pick: parking_lot::Mutex::new(pick.map(str::to_owned)),
                secure: std::sync::atomic::AtomicIsize::new(0),
            })
        }
    }

    impl editing::TextFieldServices for FakeServices {
        fn show_menu(
            &self,
            items: Vec<crate::host::NativeMenuItem>,
        ) -> Option<futures::channel::oneshot::Receiver<Option<String>>> {
            self.menus.lock().push(
                items
                    .iter()
                    .map(|i| {
                        if i.separator {
                            "-".into()
                        } else {
                            i.title.clone()
                        }
                    })
                    .collect(),
            );
            let (answer, reply) = futures::channel::oneshot::channel();
            let _ = answer.send(self.pick.lock().clone());
            Some(reply)
        }
        fn can_paste(&self) -> bool {
            true
        }
        fn misspelled_ranges(&self, text: &str) -> Vec<Range<usize>> {
            text.match_indices("wrold")
                .map(|(at, w)| at..at + w.len())
                .collect()
        }
        fn guesses(&self, _: &str, _: Range<usize>) -> Vec<String> {
            vec!["world".into(), "wold".into()]
        }
        fn ignore_word(&self, _: &str) {}
        fn learn_word(&self, _: &str) {}
        fn look_up(&self, _: LookUp) {}
        fn search_web(&self, _: &str) {}
        fn speak(&self, _: &str) {}
        fn stop_speaking(&self) {}
        fn is_speaking(&self) -> bool {
            false
        }
        fn text_replacements(&self) -> Vec<(String, String)> {
            vec![("omw".into(), "On my way!".into())]
        }
        fn set_secure_input(&self, on: bool) {
            self.secure
                .fetch_add(if on { 1 } else { -1 }, std::sync::atomic::Ordering::SeqCst);
        }
    }

    fn text_of(input: &Entity<TextInput>, cx: &mut VisualTestContext) -> String {
        input.read_with(cx, |i, _| i.text().to_owned())
    }

    #[gpui::test]
    fn a_capped_field_refuses_a_drag_copy_past_it_but_still_moves_text(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, true);
        input.update(cx, |i, cx| {
            i.options.max_len = Some(5);
            i.set_text("abcd", false, cx);
            i.finish_text_drag(0..2, 4, true, cx);
        });
        assert_eq!(text_of(&input, cx), "abcd");
        assert!(input.read_with(cx, |i, _| i.refused_long()));
        input.update(cx, |i, cx| i.finish_text_drag(0..2, 4, false, cx));
        assert_eq!(text_of(&input, cx), "cdab");
    }

    #[gpui::test]
    fn hex_drags_validate_the_result_and_backspace_can_repair_an_invalid_draft(
        cx: &mut TestAppContext,
    ) {
        let (input, cx) = field(cx, true);
        input.update(cx, |i, cx| {
            i.options.accepts = Some(crate::theme_editor::hex::hex_draft);
            i.reset_text("abcdef", cx);
            i.selection = 0..2;
            i.finish_text_drag(0..2, 6, true, cx);
            assert_eq!(i.text(), "abcdef");
            assert_eq!(i.selection, 0..2);
            assert!(!i.can_undo());
            i.reset_text("#abcdef", cx);
            i.finish_text_drag(0..1, 7, false, cx);
            assert_eq!(i.text(), "#abcdef");
            assert!(!i.can_undo());
            i.finish_text_drag(1..3, 7, false, cx);
            assert_eq!(i.text(), "#cdefab");
            i.set_text("abcdefab", false, cx);
        });
        cx.simulate_keystrokes("backspace");
        assert_eq!(text_of(&input, cx), "abcdefa");
        cx.simulate_keystrokes("backspace");
        assert_eq!(text_of(&input, cx), "abcdef");
    }

    #[gpui::test]
    fn a_refused_case_change_keeps_a_selection_inside_the_text(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, true);
        input.update(cx, |i, cx| {
            i.options.max_len = Some(3);
            i.set_text("a\u{130}", false, cx);
            i.selection = 1..3;
            i.change_case(CaseChange::Lower, cx);
        });
        assert_eq!(text_of(&input, cx), "a\u{130}");
        assert!(input.read_with(cx, |i, _| i.refused_long()));
        assert_eq!(input.read_with(cx, |i, _| i.selection.clone()), 1..3);
        input.update(cx, |i, cx| i.kill_paragraph_end(cx));
        assert_eq!(text_of(&input, cx), "a");
    }

    #[gpui::test]
    fn a_capped_field_refuses_composed_text_that_would_grow_past_it(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, true);
        input.update(cx, |i, cx| {
            i.options.max_len = Some(7);
            i.set_text("ab", false, cx);
        });
        cx.update(|window, cx| {
            input.update(cx, |i, cx| {
                i.replace_and_mark_text_in_range(None, "\u{3042}", Some(1..1), window, cx);
                i.replace_and_mark_text_in_range(None, "\u{3042}\u{3044}", Some(2..2), window, cx);
            })
        });
        assert_eq!(text_of(&input, cx), "ab\u{3042}");
        assert!(input.read_with(cx, |i, _| i.refused_long()));
    }

    #[gpui::test]
    fn resetting_the_text_leaves_nothing_to_undo_back_into(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, true);
        cx.simulate_input("first profile");
        input.update(cx, |i, cx| i.reset_text("second profile", cx));
        assert!(!input.read_with(cx, |i, _| i.can_undo()));
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_of(&input, cx), "second profile");
    }

    #[gpui::test]
    fn a_capped_field_refuses_growing_edits_but_still_deletes(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, true);
        input.update(cx, |i, _| i.options.max_len = Some(5));
        cx.simulate_input("abcdefg");
        assert_eq!(text_of(&input, cx), "abcde");
        assert!(input.read_with(cx, |i, _| i.refused_long()));
        cx.simulate_keystrokes("backspace");
        assert_eq!(text_of(&input, cx), "abcd");
        assert!(!input.read_with(cx, |i, _| i.refused_long()));
    }

    #[gpui::test]
    fn typing_undoes_as_one_step_and_redo_brings_it_back(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, false);
        cx.simulate_input("hello");
        cx.simulate_keystrokes("left");
        cx.simulate_input("X");
        cx.simulate_keystrokes("backspace backspace");
        assert_eq!(text_of(&input, cx), "helo");
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_of(&input, cx), "hellXo");
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_of(&input, cx), "hello");
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_of(&input, cx), "");
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_of(&input, cx), "");
        cx.simulate_keystrokes("cmd-shift-z cmd-shift-z");
        assert_eq!(text_of(&input, cx), "hellXo");
        assert!(input.read_with(cx, |i, _| i.can_redo()));
    }

    #[gpui::test]
    fn an_empty_field_passes_on_only_the_history_keys_it_cannot_use(cx: &mut TestAppContext) {
        for platform in ardia_state::platform::Platform::ALL {
            let (undo, redo) = if platform.is_mac() {
                ("cmd-z", "cmd-shift-z")
            } else {
                ("ctrl-z", "ctrl-shift-z")
            };
            let (input, cx) = field_on(cx, false, platform);
            let passed = std::rc::Rc::new(std::cell::Cell::new((0, 0)));
            cx.update(|_, cx| {
                let undos = passed.clone();
                cx.on_action(move |_: &Undo, _| undos.set((undos.get().0 + 1, undos.get().1)));
                let redos = passed.clone();
                cx.on_action(move |_: &Redo, _| redos.set((redos.get().0, redos.get().1 + 1)));
            });
            cx.simulate_keystrokes(&format!("{undo} {redo}"));
            assert_eq!(
                passed.get(),
                (0, 0),
                "{platform:?}: an ordinary empty field keeps both keys off tab history"
            );
            input.update(cx, |input, _| input.options.passes_idle_history = true);
            cx.simulate_keystrokes(&format!("{undo} {redo}"));
            assert_eq!(passed.get(), (1, 1), "{platform:?}");
            cx.simulate_input("a");
            cx.simulate_keystrokes(undo);
            assert_eq!(text_of(&input, cx), "", "{platform:?}");
            cx.simulate_keystrokes(redo);
            assert_eq!(text_of(&input, cx), "a", "{platform:?}");
            cx.simulate_keystrokes(redo);
            assert_eq!(passed.get(), (1, 1), "{platform:?}");
        }
    }

    #[gpui::test]
    fn an_edit_session_ends_when_the_field_loses_focus(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, false);
        cx.simulate_input("abc");
        assert!(input.read_with(cx, |i, _| i.can_undo()));
        let bounds = field_bounds(&input, cx);
        cx.simulate_mouse_down(bounds.center(), MouseButton::Left, gpui::Modifiers::none());
        assert!(input.read_with(cx, |i, _| i.pointer.drag.selecting()));
        cx.update(|window, cx| window.blur(cx));
        cx.run_until_parked();
        input.read_with(cx, |i, _| assert_eq!(i.pointer.drag, PointerDrag::Idle));
        assert!(!input.read_with(cx, |i, _| i.can_undo()));
        input.update(cx, |i, cx| i.set_text("set from outside", false, cx));
        assert!(!input.read_with(cx, |i, _| i.can_undo()));
    }

    #[gpui::test]
    fn text_set_while_editing_can_be_undone(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, false);
        cx.simulate_input("query");
        input.update(cx, |i, cx| i.set_text("", false, cx));
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_of(&input, cx), "query");
    }

    #[gpui::test]
    fn emacs_keys_kill_yank_and_transpose(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, false);
        cx.simulate_input("hello world");
        cx.simulate_keystrokes("ctrl-a ctrl-f ctrl-f ctrl-f ctrl-f ctrl-f ctrl-k");
        assert_eq!(text_of(&input, cx), "hello");
        cx.simulate_keystrokes("ctrl-a ctrl-y");
        assert_eq!(text_of(&input, cx), " worldhello");
        cx.simulate_keystrokes("ctrl-e ctrl-t");
        assert_eq!(text_of(&input, cx), " worldhelol");
        cx.simulate_keystrokes("ctrl-b ctrl-b ctrl-d ctrl-h");
        assert_eq!(text_of(&input, cx), " worldhel");
        cx.simulate_keystrokes("ctrl-a ctrl-shift-e");
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 0..9);
        cx.simulate_keystrokes("ctrl-p");
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 0..0);
        cx.simulate_keystrokes("ctrl-n alt-left alt-delete");
        assert_eq!(text_of(&input, cx), " ");
    }

    #[gpui::test]
    fn consecutive_kills_join_in_the_kill_buffer(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, true);
        type_text(&input, cx, "one\ntwo");
        input.update(cx, |i, cx| i.move_to(0, cx));
        cx.simulate_keystrokes("ctrl-k ctrl-k ctrl-k");
        assert_eq!(text_of(&input, cx), "");
        cx.simulate_keystrokes("ctrl-y");
        assert_eq!(text_of(&input, cx), "one\ntwo");
    }

    #[gpui::test]
    fn the_command_bar_folds_pasted_lines(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, false);
        input.update(cx, |i, _| i.options.folds_pasted_lines = true);
        cx.write_to_clipboard(ClipboardItem::new_string(
            "  https://exa\nmple.com/a\n".to_owned(),
        ));
        cx.simulate_keystrokes("cmd-v");
        assert_eq!(text_of(&input, cx), "https://example.com/a");
        cx.write_to_clipboard(ClipboardItem::new_string("two\nwords".to_owned()));
        cx.simulate_keystrokes("cmd-a cmd-shift-v");
        assert_eq!(text_of(&input, cx), "twowords");
        cx.write_to_clipboard(ClipboardItem::new_string("a b\nc".to_owned()));
        cx.simulate_keystrokes("cmd-a cmd-v");
        assert_eq!(text_of(&input, cx), "a b c");
    }

    #[gpui::test]
    fn paste_reads_the_engine_clipboard_and_falls_back_only_when_the_engine_cannot_answer(
        cx: &mut TestAppContext,
    ) {
        let engine_text = std::rc::Rc::new(std::cell::RefCell::new(None::<String>));
        let answer = engine_text.clone();
        cx.update(|cx| {
            cx.set_global(EngineClipboard(std::rc::Rc::new(move || {
                let text = answer.borrow().clone();
                futures::FutureExt::boxed_local(async move { text })
            })))
        });
        let (input, cx) = field(cx, false);
        input.update(cx, |i, _| i.options.folds_pasted_lines = true);
        cx.write_to_clipboard(ClipboardItem::new_string("from gpui".to_owned()));
        *engine_text.borrow_mut() = Some("  https://exa\nmple.com/a\n".to_owned());
        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        assert_eq!(text_of(&input, cx), "https://example.com/a");
        *engine_text.borrow_mut() = Some(String::new());
        input.update_in(cx, |i, window, cx| {
            i.paste_and_match_style(&PasteAndMatchStyle, window, cx)
        });
        cx.run_until_parked();
        assert_eq!(text_of(&input, cx), "https://example.com/a");
        *engine_text.borrow_mut() = None;
        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        cx.run_until_parked();
        assert_eq!(text_of(&input, cx), "https://example.com/afrom gpui");
    }

    #[gpui::test]
    fn url_bar_menus_and_plugins_read_the_engine_clipboard_not_gpuis_own(cx: &mut TestAppContext) {
        let answers = engine_clipboard(cx);
        let answer = |answers: &Answers, text: Option<&str>| {
            let send = answers.borrow_mut().remove(0);
            send.send(text.map(str::to_owned)).ok();
        };
        let (_input, cx) = field(cx, false);
        cx.write_to_clipboard(ClipboardItem::new_string("from gpui".to_owned()));
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<Option<String>>::new()));

        for (engine, expected) in [
            (Some("https://ardia.dev/"), Some("https://ardia.dev/")),
            (Some(""), None),
            (None, Some("from gpui")),
        ] {
            let record = seen.clone();
            cx.update(|window, cx| {
                with_clipboard_text(window, cx, move |text, _, _| record.borrow_mut().push(text))
            });
            assert!(seen.borrow().is_empty(), "the menu waits for the engine");
            answer(&answers, engine);
            cx.run_until_parked();
            assert_eq!(
                seen.borrow_mut().drain(..).collect::<Vec<_>>(),
                vec![expected.map(str::to_owned)]
            );

            let record = seen.clone();
            cx.update(|_, cx| {
                read_clipboard_text(cx, move |text, _| record.borrow_mut().push(text))
            });
            answer(&answers, engine);
            cx.run_until_parked();
            assert_eq!(
                seen.borrow_mut().drain(..).collect::<Vec<_>>(),
                vec![expected.map(str::to_owned)]
            );
        }

        let record = seen.clone();
        cx.update(|window, cx| {
            with_clipboard_text(window, cx, move |text, _, _| record.borrow_mut().push(text))
        });
        cx.run_until_parked();
        assert!(seen.borrow().is_empty());
        cx.executor()
            .advance_clock(MENU_WAITS_FOR_CLIPBOARD_AT_MOST);
        cx.run_until_parked();
        assert_eq!(
            seen.borrow_mut().drain(..).collect::<Vec<_>>(),
            vec![None],
            "a stalled engine opens the menu without a paste item instead of never"
        );
        answers.borrow_mut().clear();

        let (emit, sent) = crate::msg::Emit::recording();
        cx.update(|window, cx| {
            emit.open_url_bar_menu(
                ardia_state::TabId::new("a"),
                gpui::point(gpui::px(4.), gpui::px(5.)),
                window,
                cx,
            )
        });
        assert!(matches!(
            sent.borrow().as_slice(),
            [crate::msg::Msg::Menu(Some((crate::msg::MenuTarget::UrlBar(tab, None), _)))]
                if tab.as_str() == "a"
        ));
        answer(&answers, Some("https://ardia.dev/"));
        cx.run_until_parked();
        assert!(matches!(
            &sent.borrow()[1..],
            [crate::msg::Msg::RefineMenu {
                open: (crate::msg::MenuTarget::UrlBar(_, None), _),
                into: (crate::msg::MenuTarget::UrlBar(tab, Some(_)), _),
            }] if tab.as_str() == "a"
        ));
    }

    #[gpui::test]
    fn a_late_engine_paste_lands_only_in_the_editing_session_that_asked(cx: &mut TestAppContext) {
        let answers = engine_clipboard(cx);
        let answer = |answers: &Answers, text: &str| {
            let send = answers.borrow_mut().remove(0);
            send.send(Some(text.to_owned())).ok();
        };
        let (input, cx) = field(cx, false);

        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        cx.simulate_input("typed");
        answer(&answers, "late");
        cx.run_until_parked();
        assert_eq!(text_of(&input, cx), "typed");

        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        input.update(cx, |i, cx| i.reset_text("typed", cx));
        answer(&answers, "late");
        cx.run_until_parked();
        assert_eq!(text_of(&input, cx), "typed");

        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        input.update_in(cx, |i, window, cx| i.select_all(&SelectAll, window, cx));
        answer(&answers, "late");
        cx.run_until_parked();
        assert_eq!(text_of(&input, cx), "typed");
        input.update(cx, |i, cx| i.reset_text("typed", cx));

        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        cx.update(|window, cx| window.blur(cx));
        cx.run_until_parked();
        cx.update(|window, cx| focus_input(&input, window, cx));
        cx.run_until_parked();
        answer(&answers, "late");
        cx.run_until_parked();
        assert_eq!(text_of(&input, cx), "typed");

        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        answer(&answers, "first");
        answer(&answers, "second");
        cx.run_until_parked();
        assert_eq!(text_of(&input, cx), "typedsecond");
    }

    #[gpui::test]
    fn a_pasteboard_read_off_the_main_thread_lands_only_in_the_field_that_asked(
        cx: &mut TestAppContext,
    ) {
        type Reads = std::sync::Arc<
            std::sync::Mutex<Vec<futures::channel::oneshot::Sender<Option<String>>>>,
        >;
        let reads: Reads = Default::default();
        let pending = reads.clone();
        cx.update(|cx| {
            cx.set_global(PasteboardLater(std::sync::Arc::new(move || {
                let (send, receive) = futures::channel::oneshot::channel();
                pending.lock().ok()?.push(send);
                Some(futures::FutureExt::boxed(async move {
                    receive.await.ok().flatten()
                }))
            })))
        });
        let answer = |text: &str| {
            let send = reads.lock().unwrap().remove(0);
            send.send(Some(text.to_owned())).ok();
        };
        let (input, cx) = field(cx, false);

        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        cx.simulate_input("x");
        assert!(input.update(cx, |i, cx| i.undo(cx)));
        answer("stale after undo");
        cx.run_until_parked();
        assert_eq!(text_of(&input, cx), "");

        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        cx.run_until_parked();
        assert_eq!(
            text_of(&input, cx),
            "",
            "the field does not wait on the read"
        );
        answer("from the phone");
        cx.run_until_parked();
        assert_eq!(text_of(&input, cx), "from the phone");

        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        cx.simulate_input(" typed");
        answer("late");
        cx.run_until_parked();
        assert_eq!(text_of(&input, cx), "from the phone typed");

        let submissions = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = submissions.clone();
        cx.update(|_, cx| {
            cx.subscribe(&input, move |_, event: &InputEvent, _| {
                if matches!(event, InputEvent::Submit(_)) {
                    seen.set(seen.get() + 1);
                }
            })
            .detach()
        });
        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        input.update_in(cx, |i, window, cx| i.submit(&Submit, window, cx));
        answer("");
        cx.run_until_parked();
        assert_eq!(submissions.get(), 0);

        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        input.update_in(cx, |i, window, cx| i.submit(&Submit, window, cx));
        cx.executor().advance_clock(PASTE_HOLDS_RETURN_FOR);
        cx.run_until_parked();
        answer("too late");
        cx.run_until_parked();
        assert_eq!(submissions.get(), 0);
        assert_eq!(text_of(&input, cx), "from the phone typed");

        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        input.update_in(cx, |i, window, cx| i.submit(&Submit, window, cx));
        answer(" and pasted");
        cx.run_until_parked();
        assert_eq!(submissions.get(), 1);
        assert_eq!(text_of(&input, cx), "from the phone typed and pasted");
    }

    #[gpui::test]
    fn a_synchronous_paste_releases_return_from_an_older_remote_read(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, true);
        cx.write_to_clipboard(ClipboardItem::new_string("local".to_owned()));
        for text in ["local", "ready"] {
            input.update(cx, |i, cx| i.reset_text("", cx));
            let (send, read) = futures::channel::oneshot::channel();
            let pending = Box::pin(async move { read.await.ok() });
            input.update_in(cx, |i, window, cx| {
                i.paste_when_ready(pending, None, window, cx)
            });
            if text == "ready" {
                cx.update(|_, cx| {
                    cx.set_global(PasteboardLater(std::sync::Arc::new(|| {
                        Some(Box::pin(async { Some("ready".to_owned()) }))
                    })))
                });
            }
            input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
            input.update_in(cx, |i, window, cx| i.submit(&Submit, window, cx));
            assert_eq!(text_of(&input, cx), format!("{text}\n"));
            send.send("stale".to_owned()).unwrap();
            cx.run_until_parked();
            assert_eq!(text_of(&input, cx), format!("{text}\n"));
        }
    }

    #[gpui::test]
    fn enter_during_a_pending_paste_submits_the_pasted_text(cx: &mut TestAppContext) {
        let answers = engine_clipboard(cx);
        let (input, cx) = field(cx, false);
        let submitted = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let seen = submitted.clone();
        cx.update(|_, cx| {
            cx.subscribe(&input, move |input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Submit(SubmitKind::Plain)) {
                    seen.borrow_mut().push(input.read(cx).text().to_owned());
                }
            })
            .detach()
        });

        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        input.update_in(cx, |i, window, cx| i.submit(&Submit, window, cx));
        cx.run_until_parked();
        assert!(submitted.borrow().is_empty());
        answers
            .borrow_mut()
            .remove(0)
            .send(Some("https://ardia.dev/".to_owned()))
            .ok();
        cx.run_until_parked();
        assert_eq!(*submitted.borrow(), vec!["https://ardia.dev/".to_owned()]);

        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        input.update_in(cx, |i, window, cx| i.submit(&Submit, window, cx));
        input.update(cx, |i, cx| i.reset_text("", cx));
        answers
            .borrow_mut()
            .remove(0)
            .send(Some("late".to_owned()))
            .ok();
        cx.run_until_parked();
        assert_eq!(submitted.borrow().len(), 1);
        input.update_in(cx, |i, window, cx| i.submit(&Submit, window, cx));
        assert_eq!(submitted.borrow().len(), 2);

        cx.write_to_clipboard(ClipboardItem::new_string("from gpui".to_owned()));
        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        input.update_in(cx, |i, window, cx| i.submit(&Submit, window, cx));
        answers.borrow_mut().remove(0).send(None).ok();
        cx.run_until_parked();
        assert_eq!(submitted.borrow().last().unwrap(), "from gpui");

        input.update(cx, |i, cx| i.reset_text("", cx));
        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        cx.simulate_input("x");
        let before = submitted.borrow().len();
        input.update_in(cx, |i, window, cx| i.submit(&Submit, window, cx));
        assert_eq!(submitted.borrow().len(), before);
        answers
            .borrow_mut()
            .remove(0)
            .send(Some("stale".to_owned()))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(submitted.borrow().len(), before + 1);
        assert_eq!(submitted.borrow().last().unwrap(), "x");
        assert_eq!(text_of(&input, cx), "x");

        let before = submitted.borrow().len();
        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        input.update_in(cx, |i, window, cx| i.submit(&Submit, window, cx));
        cx.update(|window, cx| window.blur(cx));
        cx.run_until_parked();
        answers
            .borrow_mut()
            .remove(0)
            .send(Some("late".to_owned()))
            .ok();
        cx.run_until_parked();
        assert_eq!(submitted.borrow().len(), before);
    }

    #[gpui::test]
    fn return_during_a_pending_paste_in_a_multiline_field_lands_after_the_paste(
        cx: &mut TestAppContext,
    ) {
        let answers = engine_clipboard(cx);
        let (input, cx) = field(cx, true);
        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        input.update_in(cx, |i, window, cx| i.submit(&Submit, window, cx));
        answers
            .borrow_mut()
            .remove(0)
            .send(Some("pasted".to_owned()))
            .ok();
        cx.run_until_parked();
        assert_eq!(text_of(&input, cx), "pasted\n");
        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        input.update_in(cx, |i, window, cx| i.submit_shift(&SubmitShift, window, cx));
        answers
            .borrow_mut()
            .remove(0)
            .send(Some("again".to_owned()))
            .ok();
        cx.run_until_parked();
        assert_eq!(text_of(&input, cx), "pasted\nagain\n");
    }

    #[gpui::test]
    fn held_returns_replay_in_order_and_never_wait_past_the_limit(cx: &mut TestAppContext) {
        let answers = engine_clipboard(cx);
        let (input, cx) = field(cx, true);
        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        input.update_in(cx, |i, window, cx| i.submit(&Submit, window, cx));
        input.update_in(cx, |i, window, cx| i.submit(&Submit, window, cx));
        answers
            .borrow_mut()
            .remove(0)
            .send(Some("pasted".to_owned()))
            .ok();
        cx.run_until_parked();
        assert_eq!(text_of(&input, cx), "pasted\n\n");

        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        input.update_in(cx, |i, window, cx| i.submit(&Submit, window, cx));
        cx.executor().advance_clock(PASTE_HOLDS_RETURN_FOR);
        cx.run_until_parked();
        assert_eq!(text_of(&input, cx), "pasted\n\n\n");
        answers
            .borrow_mut()
            .remove(0)
            .send(Some("late".to_owned()))
            .ok();
        cx.run_until_parked();
        assert_eq!(text_of(&input, cx), "pasted\n\n\n");

        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        cx.executor().advance_clock(PASTE_HOLDS_RETURN_FOR);
        cx.run_until_parked();
        answers
            .borrow_mut()
            .remove(0)
            .send(Some("slow".to_owned()))
            .ok();
        cx.run_until_parked();
        assert_eq!(text_of(&input, cx), "pasted\n\n\nslow");
    }

    struct HideableField {
        input: Entity<TextInput>,
        shown: bool,
    }

    impl Render for HideableField {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .w(px(FIELD_WIDTH))
                .h(px(FIELD_HEIGHT))
                .flex()
                .when(self.shown, |this| this.child(self.input.clone()))
        }
    }

    #[gpui::test]
    fn a_late_engine_paste_skips_a_field_that_stopped_rendering(cx: &mut TestAppContext) {
        let answers = std::rc::Rc::new(std::cell::RefCell::new(Vec::<
            futures::channel::oneshot::Sender<Option<String>>,
        >::new()));
        let pending = answers.clone();
        cx.update(|cx| {
            cx.bind_keys(bindings());
            cx.set_global(EngineClipboard(std::rc::Rc::new(move || {
                let (send, receive) = futures::channel::oneshot::channel();
                pending.borrow_mut().push(send);
                futures::FutureExt::boxed_local(async move { receive.await.ok().flatten() })
            })))
        });
        let (view, cx) = cx.add_window_view(|_, cx| HideableField {
            input: cx.new(|cx| TextInput::new("", cx)),
            shown: true,
        });
        let input = view.read_with(cx, |field, _| field.input.clone());
        input.update(cx, |i, cx| i.reset_text("find me", cx));
        cx.update(|window, cx| focus_input(&input, window, cx));
        cx.run_until_parked();

        input.update_in(cx, |i, window, cx| i.paste(&Paste, window, cx));
        view.update_in(cx, |field, window, cx| {
            field.shown = false;
            window.blur(cx);
            cx.notify();
        });
        cx.run_until_parked();
        let send = answers.borrow_mut().remove(0);
        send.send(Some("late".to_owned())).ok();
        cx.run_until_parked();
        assert_eq!(text_of(&input, cx), "find me");
    }

    #[gpui::test]
    fn a_secure_field_never_copies_and_holds_secure_input_while_focused(cx: &mut TestAppContext) {
        let services = FakeServices::new(None);
        cx.update(|cx| TextServices::install(services.clone(), cx));
        let (input, cx) = field(cx, false);
        input.update(cx, |i, cx| i.set_secure(true, cx));
        cx.update(|window, _| window.activate_window());
        cx.simulate_input("hunter2");
        cx.run_until_parked();
        cx.write_to_clipboard(ClipboardItem::new_string("before".to_owned()));
        cx.simulate_keystrokes("cmd-a cmd-c cmd-x");
        assert_eq!(text_of(&input, cx), "hunter2");
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("before")
        );
        assert_eq!(services.secure.load(std::sync::atomic::Ordering::SeqCst), 1);
        cx.update(|window, cx| window.blur(cx));
        cx.run_until_parked();
        assert_eq!(services.secure.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[gpui::test]
    fn right_click_selects_the_word_and_a_guess_replaces_it(cx: &mut TestAppContext) {
        let services = FakeServices::new(Some("spelling.guess:0"));
        cx.update(|cx| TextServices::install(services.clone(), cx));
        let (input, cx) = mac_field(cx, false);
        type_text(&input, cx, "a wrold");
        let origin = input.read_with(cx, |i, _| {
            i.viewport.bounds.map(|b| b.origin).unwrap_or_default()
        });
        cx.simulate_mouse_down(
            origin + point(px(CHAR * 4.), px(4.)),
            MouseButton::Right,
            gpui::Modifiers::none(),
        );
        cx.run_until_parked();
        assert_eq!(text_of(&input, cx), "a world");
        let menus = services.menus.lock().clone();
        assert_eq!(menus.len(), 1);
        assert_eq!(&menus[0][..3], &["world", "wold", "-"]);
        assert!(menus[0].contains(&"Look Up \u{201C}wrold\u{201D}".to_owned()));
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_of(&input, cx), "a wrold");
    }

    #[gpui::test]
    fn transformations_change_the_word_or_selection(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, false);
        type_text(&input, cx, "make it loud");
        input.update(cx, |i, cx| {
            i.move_to(9, cx);
            i.change_case(CaseChange::Upper, cx);
        });
        assert_eq!(text_of(&input, cx), "make it LOUD");
        input.update(cx, |i, cx| {
            i.select_all_text(cx);
            i.change_case(CaseChange::Capitalize, cx);
        });
        assert_eq!(text_of(&input, cx), "Make It Loud");
    }

    #[gpui::test]
    fn dragging_selected_text_only_shows_a_drop_caret_after_motion(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, false);
        type_text(&input, cx, "abcd");
        input.update(cx, |i, cx| i.select_range(0..2, cx));
        let bounds = field_bounds(&input, cx);
        let press = point(bounds.left() + px(1.), bounds.center().y);
        let drop_at = point(bounds.right() - px(1.), press.y);
        let none = gpui::Modifiers::none();
        cx.simulate_mouse_down(press, MouseButton::Left, none);
        input.read_with(cx, |i, _| {
            assert!(matches!(i.pointer.drag, PointerDrag::Pressed { .. }))
        });
        cx.simulate_mouse_move(drop_at, MouseButton::Left, none);
        assert_eq!(
            input.read_with(cx, |i, _| i.pointer.drag.drop_caret()),
            Some(4)
        );
        cx.simulate_mouse_up(drop_at, MouseButton::Left, none);
        input.read_with(cx, |i, _| assert_eq!(i.pointer.drag, PointerDrag::Idle));
        assert_eq!(text_of(&input, cx), "cdab");
    }

    #[gpui::test]
    fn composition_replaces_a_completion_and_blocks_new_suggestions_until_unmarked(
        cx: &mut TestAppContext,
    ) {
        let (input, cx) = field(cx, false);
        input.update_in(cx, |i, window, cx| {
            i.set_text("a", false, cx);
            i.set_completion("bc", cx);
            assert_eq!(i.typed(), "a");
            i.replace_and_mark_text_in_range(None, "😀", None, window, cx);
            assert_eq!(i.marked_text_range(window, cx), Some(1..3));
            i.set_completion("ignored", cx);
            assert_eq!(i.typed(), "a😀");
            i.replace_and_mark_text_in_range(None, "日", None, window, cx);
            assert_eq!(i.marked_text_range(window, cx), Some(1..2));
            i.unmark_text(window, cx);
            i.set_completion("本", cx);
            i.unmark_text(window, cx);
            assert!(i.accept_completion(cx));
            assert_eq!(i.text(), "a日本");
        });
    }

    #[gpui::test]
    fn reset_cancels_held_returns_and_inline_text(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, true);
        input.update(cx, |i, cx| {
            i.set_completion("suffix", cx);
            let pending = i.paste.begin();
            i.press_return(SubmitKind::Plain, cx);
            i.reset_text("new", cx);
            assert_ne!(i.paste.generation, pending);
            assert_eq!(i.inline, InlineText::None);
            i.release_held_returns(true, cx);
            assert_eq!(i.text(), "new");
        });
    }

    #[gpui::test]
    fn dragging_selected_text_moves_it(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, false);
        type_text(&input, cx, "ab cd");
        input.update(cx, |i, cx| i.finish_text_drag(0..2, 5, false, cx));
        assert_eq!(text_of(&input, cx), " cdab");
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 3..5);
        input.update(cx, |i, cx| i.finish_text_drag(3..5, 0, true, cx));
        assert_eq!(text_of(&input, cx), "ab cdab");
        cx.simulate_keystrokes("cmd-z cmd-z");
        assert_eq!(text_of(&input, cx), "ab cd");
    }

    #[gpui::test]
    fn composition_reports_changes_and_survives_an_echo(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, false);
        let changes = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = changes.clone();
        cx.update(|_, cx| {
            cx.subscribe(&input, move |_, event: &InputEvent, _| {
                if matches!(event, InputEvent::Changed { .. }) {
                    seen.set(seen.get() + 1);
                }
            })
            .detach()
        });
        cx.update(|window, cx| {
            input.update(cx, |i, cx| {
                i.replace_and_mark_text_in_range(None, "\u{3042}", Some(1..1), window, cx)
            })
        });
        assert_eq!(changes.get(), 1);
        input.update(cx, |i, cx| i.set_text("\u{3042}", false, cx));
        assert!(input.read_with(cx, |i, _| i.inline.marked().is_some()));
        cx.update(|window, cx| {
            input.update(cx, |i, cx| {
                i.replace_text_in_range(None, "\u{611B}", window, cx)
            })
        });
        assert_eq!(text_of(&input, cx), "\u{611B}");
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_of(&input, cx), "");
    }

    #[gpui::test]
    fn home_and_end_scroll_without_moving_the_caret(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, false);
        cx.simulate_input("a long line that is wider than the narrow test field");
        cx.run_until_parked();
        let end = input.read_with(cx, |i, _| i.text().len());
        assert!(input.read_with(cx, |i, _| i.viewport.x) > px(0.));
        cx.simulate_keystrokes("home");
        cx.run_until_parked();
        assert_eq!(input.read_with(cx, |i, _| i.selection()), end..end);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), px(0.));
        cx.simulate_keystrokes("end");
        cx.run_until_parked();
        assert!(input.read_with(cx, |i, _| i.viewport.x) > px(0.));
        cx.simulate_keystrokes("home shift-end");
        assert_eq!(input.read_with(cx, |i, _| i.selection()), end..end);
        cx.simulate_keystrokes("shift-home");
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 0..end);
        cx.simulate_keystrokes("left");
        cx.run_until_parked();
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), px(0.));
    }

    const LONG_LINE: &str = "a long line that is wider than the narrow test field";

    fn field_bounds(input: &Entity<TextInput>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
        input
            .read_with(cx, |i, _| i.viewport.bounds)
            .expect("the field painted")
    }

    fn swipe(cx: &mut VisualTestContext, at: Point<Pixels>, x: f32, y: f32) {
        swipe_gesture(cx, at, &[(x, y)]);
    }

    fn swipe_gesture(cx: &mut VisualTestContext, at: Point<Pixels>, steps: &[(f32, f32)]) {
        let moves = steps.iter().enumerate().map(|(step, &(x, y))| {
            let phase = if step == 0 {
                gpui::TouchPhase::Started
            } else {
                gpui::TouchPhase::Moved
            };
            (phase, x, y)
        });
        for (touch_phase, x, y) in moves.chain([(gpui::TouchPhase::Ended, 0., 0.)]) {
            cx.simulate_event(ScrollEvent {
                position: at,
                delta: gpui::ScrollDelta::Pixels(point(gpui::px(x), gpui::px(y))),
                touch_phase,
                ..ScrollEvent::default()
            });
        }
        cx.run_until_parked();
    }

    struct SwipeHost {
        input: Entity<TextInput>,
        behind: std::rc::Rc<std::cell::Cell<usize>>,
    }

    impl Render for SwipeHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let behind = self.behind.clone();
            div()
                .w(px(FIELD_WIDTH))
                .h(px(FIELD_HEIGHT))
                .flex()
                .on_scroll(move |_, _, _| behind.set(behind.get() + 1))
                .child(self.input.clone())
        }
    }

    struct RoomyHost {
        input: Entity<TextInput>,
        behind: std::rc::Rc<std::cell::Cell<usize>>,
    }

    impl Render for RoomyHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let behind = self.behind.clone();
            div()
                .w(px(FIELD_WIDTH))
                .h(px(FIELD_HEIGHT * 3.))
                .flex()
                .flex_col()
                .on_scroll(move |_, _, _| behind.set(behind.get() + 1))
                .child(div().h(px(FIELD_HEIGHT)).flex().child(self.input.clone()))
        }
    }

    fn swipe_host(
        cx: &mut TestAppContext,
    ) -> (
        Entity<TextInput>,
        std::rc::Rc<std::cell::Cell<usize>>,
        &mut VisualTestContext,
    ) {
        let behind = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = behind.clone();
        let (view, cx) = cx.add_window_view(|_, cx| SwipeHost {
            input: cx.new(|cx| TextInput::new("", cx)),
            behind: seen,
        });
        let input = view.read_with(cx, |host, _| host.input.clone());
        cx.update(|window, cx| focus_input(&input, window, cx));
        cx.simulate_input(LONG_LINE);
        cx.run_until_parked();
        (input, behind, cx)
    }

    #[gpui::test]
    fn a_swipe_stays_with_the_axis_it_started_on(cx: &mut TestAppContext) {
        let (input, behind, cx) = swipe_host(cx);
        let at_end = input.read_with(cx, |i, _| i.viewport.x);
        assert!(at_end > px(0.));
        let center = field_bounds(&input, cx).center();

        swipe_gesture(cx, center, &[(1., 8.), (4., 3.), (1., 8.)]);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), at_end);
        assert_eq!(behind.get(), 4);

        swipe_gesture(cx, center, &[(8., 1.), (3., 4.), (0., 2.), (8., 1.)]);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), at_end - px(19.));
        assert_eq!(
            behind.get(),
            5,
            "only the motionless lift reaches the view behind"
        );
    }

    #[gpui::test]
    fn a_swipe_the_text_cannot_follow_latches_onto_the_view_behind(cx: &mut TestAppContext) {
        let (input, behind, cx) = swipe_host(cx);
        let at_end = input.read_with(cx, |i, _| i.viewport.x);
        let center = field_bounds(&input, cx).center();
        let notch = |cx: &mut VisualTestContext| {
            cx.simulate_event(ScrollEvent {
                position: center,
                delta: gpui::ScrollDelta::Lines(point(-1., 0.)),
                ..ScrollEvent::default()
            });
            cx.run_until_parked();
        };

        swipe_gesture(cx, center, &[(-8., 1.), (12., 1.), (12., 1.)]);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), at_end);
        assert_eq!(behind.get(), 4);

        swipe(cx, center, 8., 1.);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), at_end - px(8.));
        assert_eq!(behind.get(), 5);
        notch(cx);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), at_end);
        assert_eq!(behind.get(), 5);
        notch(cx);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), at_end);
        assert_eq!(behind.get(), 6);
    }

    #[gpui::test]
    fn typing_during_a_fling_lets_the_caret_win_over_the_momentum(cx: &mut TestAppContext) {
        let (input, behind, cx) = swipe_host(cx);
        let at_end = input.read_with(cx, |i, _| i.viewport.x);
        let center = field_bounds(&input, cx).center();
        let coast = |phase| ScrollEvent {
            position: center,
            delta: gpui::ScrollDelta::Pixels(point(gpui::px(6.), gpui::px(0.))),
            momentum_phase: phase,
            ..ScrollEvent::default()
        };

        swipe_gesture(cx, center, &[(20., 0.)]);
        cx.simulate_event(coast(gpui::ScrollPhase::Began));
        cx.run_until_parked();
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), at_end - px(26.));
        let seen = behind.get();

        cx.simulate_input("!");
        cx.run_until_parked();
        let revealed = input.read_with(cx, |i, _| i.viewport.x);
        cx.simulate_event(coast(gpui::ScrollPhase::Changed));
        cx.run_until_parked();
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), revealed);
        assert_eq!(behind.get(), seen + 1);
    }

    #[gpui::test]
    fn a_keystroke_in_the_same_frame_as_momentum_keeps_its_caret_reveal(cx: &mut TestAppContext) {
        let (input, _, cx) = swipe_host(cx);
        let center = field_bounds(&input, cx).center();
        let coast = |phase| ScrollEvent {
            position: center,
            delta: gpui::ScrollDelta::Pixels(point(gpui::px(6.), gpui::px(0.))),
            momentum_phase: phase,
            ..ScrollEvent::default()
        };
        swipe_gesture(cx, center, &[(20., 0.)]);
        cx.simulate_event(coast(gpui::ScrollPhase::Began));
        cx.run_until_parked();

        let (scroll, reveal) = input.update(cx, |i, cx| {
            let before = i.viewport.x;
            i.move_to(i.text.len(), cx);
            i.scroll_line(&coast(gpui::ScrollPhase::Changed), cx);
            (i.viewport.x == before, i.viewport.reveal_caret)
        });
        assert!(scroll, "the momentum must not scroll past a pending reveal");
        assert!(reveal);
    }

    #[gpui::test]
    fn a_taken_swipe_stays_taken_after_the_text_stops_overflowing(cx: &mut TestAppContext) {
        let (input, behind, cx) = swipe_host(cx);
        let center = field_bounds(&input, cx).center();
        let step = |touch_phase, x: f32| ScrollEvent {
            position: center,
            delta: gpui::ScrollDelta::Pixels(point(gpui::px(x), gpui::px(1.))),
            touch_phase,
            ..ScrollEvent::default()
        };

        cx.simulate_event(step(gpui::TouchPhase::Started, 8.));
        cx.run_until_parked();
        input.update(cx, |i, cx| i.set_text("short", false, cx));
        cx.run_until_parked();
        cx.simulate_event(step(gpui::TouchPhase::Moved, 8.));
        cx.run_until_parked();
        assert_eq!(behind.get(), 0);
    }

    #[gpui::test]
    fn a_sideways_swipe_over_text_that_fits_reaches_the_view_behind(cx: &mut TestAppContext) {
        let (input, behind, cx) = swipe_host(cx);
        input.update(cx, |i, cx| i.set_text("short", false, cx));
        cx.run_until_parked();
        let center = field_bounds(&input, cx).center();

        swipe_gesture(cx, center, &[(8., 1.), (8., 1.)]);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), px(0.));
        assert_eq!(behind.get(), 3);
    }

    #[gpui::test]
    fn a_lost_mouse_up_ends_the_window_wide_drag(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, false);
        cx.simulate_input(LONG_LINE);
        input.update(cx, |i, cx| i.move_to(0, cx));
        cx.run_until_parked();
        let bounds = field_bounds(&input, cx);
        let y = bounds.center().y;
        let none = gpui::Modifiers::none();

        cx.simulate_mouse_down(point(bounds.left() + px(1.), y), MouseButton::Left, none);
        cx.run_until_parked();
        cx.simulate_mouse_move(point(bounds.right() + px(40.), y), None, none);
        cx.run_until_parked();
        assert!(!input.read_with(cx, |i, _| i.pointer.drag.selecting()));
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 0..0);

        cx.simulate_mouse_move(point(bounds.right() + px(40.), y), MouseButton::Left, none);
        hold_for_ticks(cx, 10);
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 0..0);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), px(0.));
    }

    #[gpui::test]
    fn a_new_press_elsewhere_ends_a_drag_whose_release_was_lost(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, false);
        cx.simulate_input(LONG_LINE);
        input.update(cx, |i, cx| i.move_to(0, cx));
        cx.run_until_parked();
        let bounds = field_bounds(&input, cx);
        let y = bounds.center().y;
        let none = gpui::Modifiers::none();

        cx.simulate_mouse_down(point(bounds.left() + px(1.), y), MouseButton::Left, none);
        cx.run_until_parked();
        let elsewhere = point(bounds.right() + px(40.), y);
        cx.simulate_mouse_down(elsewhere, MouseButton::Left, none);
        cx.run_until_parked();
        assert!(!input.read_with(cx, |i, _| i.pointer.drag.selecting()));

        cx.simulate_mouse_move(elsewhere + point(px(20.), px(0.)), MouseButton::Left, none);
        hold_for_ticks(cx, 10);
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 0..0);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), px(0.));
    }

    #[gpui::test]
    fn releasing_a_drag_selects_up_to_where_the_button_came_up(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, false);
        cx.simulate_input("abcdef");
        input.update(cx, |i, cx| i.move_to(0, cx));
        cx.run_until_parked();
        let bounds = field_bounds(&input, cx);
        let y = bounds.center().y;
        let none = gpui::Modifiers::none();

        cx.simulate_mouse_down(point(bounds.left() + px(1.), y), MouseButton::Left, none);
        cx.simulate_mouse_up(point(bounds.right() + px(40.), y), MouseButton::Left, none);
        cx.run_until_parked();
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 0..6);
        assert!(!input.read_with(cx, |i, _| i.pointer.drag.selecting()));
    }

    #[gpui::test]
    fn dragging_past_an_edge_the_text_cannot_scroll_toward_starts_no_timer(
        cx: &mut TestAppContext,
    ) {
        let (input, cx) = field(cx, false);
        cx.simulate_input(LONG_LINE);
        input.update(cx, |i, cx| i.move_to(0, cx));
        cx.run_until_parked();
        let bounds = field_bounds(&input, cx);
        let y = bounds.center().y;
        let none = gpui::Modifiers::none();

        cx.simulate_mouse_down(point(bounds.left() + px(1.), y), MouseButton::Left, none);
        cx.simulate_mouse_move(point(bounds.left() - px(40.), y), MouseButton::Left, none);
        cx.run_until_parked();
        assert!(!input.read_with(cx, |i, _| i.pointer.edge_timer_running));
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), px(0.));

        cx.simulate_mouse_up(point(bounds.left() - px(40.), y), MouseButton::Left, none);
        input.read_with(cx, |i, _| assert_eq!(i.pointer.drag, PointerDrag::Idle));
    }

    fn hold_for_ticks(cx: &mut VisualTestContext, ticks: usize) {
        for _ in 0..ticks {
            cx.executor().advance_clock(EDGE_SCROLL_TICK);
            cx.run_until_parked();
        }
    }

    #[gpui::test]
    fn a_sideways_swipe_scrolls_a_long_line_without_moving_the_caret(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, false);
        cx.simulate_input(LONG_LINE);
        cx.run_until_parked();
        let end = LONG_LINE.len();
        let at_end = input.read_with(cx, |i, _| i.viewport.x);
        assert!(at_end > px(0.));
        let center = field_bounds(&input, cx).center();

        swipe(cx, center, 30., 0.);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), at_end - px(30.));
        assert_eq!(input.read_with(cx, |i, _| i.selection()), end..end);

        swipe(cx, center, 0., 30.);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), at_end - px(30.));

        swipe(cx, center, 10_000., 0.);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), px(0.));
        swipe(cx, center, -10_000., 0.);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), at_end);
    }

    #[gpui::test]
    fn holding_a_selection_drag_past_an_edge_keeps_scrolling(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, false);
        cx.update(|window, _| window.activate_window());
        cx.simulate_input(LONG_LINE);
        input.update(cx, |i, cx| i.move_to(0, cx));
        cx.run_until_parked();
        let bounds = field_bounds(&input, cx);
        let y = bounds.center().y;
        let left = gpui::Modifiers::none();

        cx.simulate_mouse_down(point(bounds.left() + px(1.), y), MouseButton::Left, left);
        let past_right = point(bounds.right() + px(40.), y);
        cx.simulate_mouse_move(past_right, MouseButton::Left, left);
        cx.run_until_parked();
        let reached = input.read_with(cx, |i, _| i.selection());
        assert!(
            reached.start == 0 && reached.end > 0 && reached.end < 20,
            "{reached:?}"
        );

        hold_for_ticks(cx, 60);
        assert_eq!(
            input.read_with(cx, |i, _| i.selection()),
            0..LONG_LINE.len()
        );
        let at_end = input.read_with(cx, |i, _| i.viewport.x);
        assert!(at_end > px(0.));

        cx.simulate_mouse_up(past_right, MouseButton::Left, left);
        input.update(cx, |i, cx| i.move_to(LONG_LINE.len(), cx));
        cx.run_until_parked();
        cx.simulate_mouse_down(point(bounds.right() - px(1.), y), MouseButton::Left, left);
        cx.simulate_mouse_move(point(bounds.left() - px(40.), y), MouseButton::Left, left);
        hold_for_ticks(cx, 60);
        let back = input.read_with(cx, |i, _| i.selection());
        assert_eq!(back.start, 0, "{back:?}");
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), px(0.));
    }

    #[gpui::test]
    fn letting_go_outside_the_field_stops_the_edge_scroll(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, false);
        cx.update(|window, _| window.activate_window());
        cx.simulate_input(LONG_LINE);
        input.update(cx, |i, cx| i.move_to(0, cx));
        cx.run_until_parked();
        let bounds = field_bounds(&input, cx);
        let y = bounds.center().y;
        let left = gpui::Modifiers::none();
        let past_right = point(bounds.right() + px(8.), y);

        cx.simulate_mouse_down(point(bounds.left() + px(1.), y), MouseButton::Left, left);
        cx.simulate_mouse_move(past_right, MouseButton::Left, left);
        hold_for_ticks(cx, 3);
        cx.simulate_mouse_up(past_right, MouseButton::Left, left);
        cx.run_until_parked();
        let held = (
            input.read_with(cx, |i, _| i.viewport.x),
            input.read_with(cx, |i, _| i.selection()),
        );
        assert!(held.0 > px(0.));

        hold_for_ticks(cx, 30);
        assert_eq!(
            (
                input.read_with(cx, |i, _| i.viewport.x),
                input.read_with(cx, |i, _| i.selection()),
            ),
            held
        );
    }

    #[gpui::test]
    fn switching_apps_mid_drag_stops_the_edge_scroll(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, false);
        cx.update(|window, _| window.activate_window());
        cx.simulate_input(LONG_LINE);
        input.update(cx, |i, cx| i.move_to(0, cx));
        cx.run_until_parked();
        let bounds = field_bounds(&input, cx);
        let y = bounds.center().y;
        let left = gpui::Modifiers::none();

        cx.simulate_mouse_down(point(bounds.left() + px(1.), y), MouseButton::Left, left);
        cx.simulate_mouse_move(point(bounds.right() + px(8.), y), MouseButton::Left, left);
        hold_for_ticks(cx, 3);
        cx.deactivate_window();
        let held = (
            input.read_with(cx, |i, _| i.viewport.x),
            input.read_with(cx, |i, _| i.selection()),
        );
        assert!(held.0 > px(0.));

        hold_for_ticks(cx, 30);
        assert_eq!(
            (
                input.read_with(cx, |i, _| i.viewport.x),
                input.read_with(cx, |i, _| i.selection()),
            ),
            held
        );
        assert!(!input.read_with(cx, |i, _| i.pointer.drag.selecting()));
        assert!(!input.read_with(cx, |i, _| i.pointer.edge_timer_running));
    }

    #[gpui::test]
    fn a_swipe_that_lifts_outside_the_field_leaves_no_claim_for_the_next_one(
        cx: &mut TestAppContext,
    ) {
        let behind = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = behind.clone();
        let (view, cx) = cx.add_window_view(|_, cx| RoomyHost {
            input: cx.new(|cx| TextInput::new("", cx)),
            behind: seen,
        });
        let input = view.read_with(cx, |host, _| host.input.clone());
        cx.update(|window, cx| focus_input(&input, window, cx));
        cx.simulate_input(LONG_LINE);
        cx.run_until_parked();
        let at_end = input.read_with(cx, |i, _| i.viewport.x);
        assert!(at_end > px(0.));
        let bounds = field_bounds(&input, cx);
        let over = bounds.center();
        let outside = point(over.x, bounds.bottom() + px(FIELD_HEIGHT));
        let scroll = |cx: &mut VisualTestContext,
                      at: Point<Pixels>,
                      touch_phase: gpui::TouchPhase,
                      (x, y): (f32, f32)| {
            cx.simulate_event(ScrollEvent {
                position: at,
                delta: gpui::ScrollDelta::Pixels(point(px(x), px(y))),
                touch_phase,
                ..ScrollEvent::default()
            });
            cx.run_until_parked();
        };

        scroll(cx, over, gpui::TouchPhase::Started, (8., 1.));
        scroll(cx, over, gpui::TouchPhase::Moved, (8., 1.));
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), at_end - px(16.));
        assert_eq!(behind.get(), 0);
        scroll(cx, outside, gpui::TouchPhase::Ended, (0., 0.));
        scroll(cx, outside, gpui::TouchPhase::Started, (1., 8.));
        assert_eq!(behind.get(), 2);

        scroll(cx, over, gpui::TouchPhase::Moved, (1., 8.));
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), at_end - px(16.));
        assert_eq!(behind.get(), 3);
    }

    #[gpui::test]
    fn a_touch_pan_leaves_later_trackpad_scrolls_moving_the_text(cx: &mut TestAppContext) {
        let (input, behind, cx) = swipe_host(cx);
        let at_end = input.read_with(cx, |i, _| i.viewport.x);
        assert!(at_end > px(0.));
        let center = field_bounds(&input, cx).center();
        let scroll = |cx: &mut VisualTestContext,
                      touch_phase: gpui::TouchPhase,
                      source: gpui::ScrollSource,
                      x: f32,
                      y: f32| {
            cx.simulate_event(ScrollEvent {
                position: center,
                delta: gpui::ScrollDelta::Pixels(point(px(x), px(y))),
                touch_phase,
                source,
                ..ScrollEvent::default()
            });
            cx.run_until_parked();
        };

        scroll(
            cx,
            gpui::TouchPhase::Started,
            gpui::ScrollSource::Touch,
            1.,
            8.,
        );
        scroll(
            cx,
            gpui::TouchPhase::Ended,
            gpui::ScrollSource::Touch,
            0.,
            0.,
        );
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), at_end);
        let reached_behind = behind.get();

        scroll(
            cx,
            gpui::TouchPhase::Moved,
            gpui::ScrollSource::Pointer,
            8.,
            1.,
        );
        assert_eq!(input.read_with(cx, |i, _| i.viewport.x), at_end - px(8.));
        assert_eq!(behind.get(), reached_behind);
    }

    #[gpui::test]
    fn dragging_below_a_wrapping_field_stops_at_its_last_visible_row(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, true);
        type_text(&input, cx, "1\n2\n3\n4\n5\n6");
        input.update(cx, |i, cx| i.move_to(0, cx));
        cx.run_until_parked();
        let bounds = field_bounds(&input, cx);
        let none = gpui::Modifiers::none();

        cx.simulate_mouse_down(
            bounds.origin + point(px(1.), px(1.)),
            MouseButton::Left,
            none,
        );
        cx.simulate_mouse_move(
            point(bounds.left() + px(1.), bounds.bottom() + px(200.)),
            MouseButton::Left,
            none,
        );
        cx.run_until_parked();
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 0..4);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.y), px(0.));
        cx.simulate_mouse_up(bounds.origin, MouseButton::Left, none);
    }

    #[gpui::test]
    fn dragging_below_a_wrapping_field_keeps_a_clipped_last_row_in_place(cx: &mut TestAppContext) {
        let (input, cx) = sized_field(cx, true, 50.);
        type_text(&input, cx, "1\n2\n3\n4\n5\n6");
        input.update(cx, |i, cx| i.move_to(0, cx));
        cx.run_until_parked();
        let bounds = field_bounds(&input, cx);
        let none = gpui::Modifiers::none();
        let below = point(bounds.left() + px(1.), bounds.bottom() + px(200.));

        cx.simulate_mouse_down(
            bounds.origin + point(px(1.), px(1.)),
            MouseButton::Left,
            none,
        );
        cx.simulate_mouse_move(below, MouseButton::Left, none);
        cx.run_until_parked();
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 0..4);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.y), px(0.));

        cx.simulate_mouse_up(below, MouseButton::Left, none);
        cx.run_until_parked();
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 0..4);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.y), px(0.));

        input.update(cx, |i, cx| i.move_to(4, cx));
        cx.run_until_parked();
        assert_eq!(input.read_with(cx, |i, _| i.viewport.y), px(4.));
    }

    const TWELVE_ROWS: &str = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12";

    fn twelve_row_field(cx: &mut TestAppContext) -> (Entity<TextInput>, &mut VisualTestContext) {
        let (input, cx) = field(cx, true);
        cx.update(|window, _| window.activate_window());
        type_text(&input, cx, TWELVE_ROWS);
        input.update(cx, |i, cx| i.move_to(0, cx));
        cx.run_until_parked();
        assert_eq!(input.read_with(cx, |i, _| i.viewport.y), px(0.));
        (input, cx)
    }

    #[gpui::test]
    fn holding_a_selection_drag_past_a_wrapping_fields_edges_scrolls_its_rows(
        cx: &mut TestAppContext,
    ) {
        let (input, cx) = twelve_row_field(cx);
        let bounds = field_bounds(&input, cx);
        let none = gpui::Modifiers::none();
        let below = point(bounds.left() + px(1.), bounds.bottom() + px(40.));
        let last_row_start = TWELVE_ROWS.len() - 2;
        let bottom_scroll = px(18. * 12.) - bounds.size.height;

        cx.simulate_mouse_down(
            bounds.origin + point(px(1.), px(1.)),
            MouseButton::Left,
            none,
        );
        cx.simulate_mouse_move(below, MouseButton::Left, none);
        cx.run_until_parked();
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 0..4);

        hold_for_ticks(cx, 3);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.y), px(30.));
        let reached = input.read_with(cx, |i, _| i.selection());
        assert!(reached.start == 0 && reached.end > 4, "{reached:?}");

        hold_for_ticks(cx, 60);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.y), bottom_scroll);
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 0..last_row_start);
        assert!(!input.read_with(cx, |i, _| i.pointer.edge_timer_running));
        cx.simulate_mouse_up(below, MouseButton::Left, none);
        input.update(cx, |i, cx| i.move_to(TWELVE_ROWS.len(), cx));
        cx.run_until_parked();
        assert_eq!(input.read_with(cx, |i, _| i.viewport.y), bottom_scroll);

        cx.simulate_mouse_down(
            point(bounds.left() + px(1.), bounds.bottom() - px(2.)),
            MouseButton::Left,
            none,
        );
        let above = point(bounds.left() + px(1.), bounds.top() - px(40.));
        cx.simulate_mouse_move(above, MouseButton::Left, none);
        hold_for_ticks(cx, 60);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.y), px(0.));
        assert_eq!(input.read_with(cx, |i, _| i.selection()), 0..last_row_start);
        cx.simulate_mouse_up(above, MouseButton::Left, none);
    }

    #[gpui::test]
    fn a_wrapping_fields_edge_scroll_speeds_up_with_distance_and_stops_on_release(
        cx: &mut TestAppContext,
    ) {
        let (input, cx) = twelve_row_field(cx);
        let bounds = field_bounds(&input, cx);
        let none = gpui::Modifiers::none();
        let near = point(bounds.left() + px(1.), bounds.bottom() + px(8.));
        let far = point(bounds.left() + px(1.), bounds.bottom() + px(40.));

        cx.simulate_mouse_down(
            bounds.origin + point(px(1.), px(1.)),
            MouseButton::Left,
            none,
        );
        cx.simulate_mouse_move(near, MouseButton::Left, none);
        hold_for_ticks(cx, 2);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.y), px(4.));

        cx.simulate_mouse_move(far, MouseButton::Left, none);
        hold_for_ticks(cx, 2);
        assert_eq!(input.read_with(cx, |i, _| i.viewport.y), px(24.));

        cx.simulate_mouse_up(far, MouseButton::Left, none);
        cx.run_until_parked();
        let held = (
            input.read_with(cx, |i, _| i.viewport.y),
            input.read_with(cx, |i, _| i.selection()),
        );
        hold_for_ticks(cx, 30);
        assert_eq!(
            (
                input.read_with(cx, |i, _| i.viewport.y),
                input.read_with(cx, |i, _| i.selection()),
            ),
            held
        );
        assert!(!input.read_with(cx, |i, _| i.pointer.edge_timer_running));
    }

    #[gpui::test]
    fn a_selection_drag_extends_before_the_next_repaint(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, false);
        type_text(&input, cx, "hello world");
        input.update(cx, |i, cx| i.move_to(0, cx));
        cx.run_until_parked();
        let bounds = field_bounds(&input, cx);
        let y = bounds.center().y;
        let none = gpui::Modifiers::none();
        let reached = cx.update(|window, cx| {
            window.dispatch_event(
                gpui::PlatformInput::MouseDown(MouseDownEvent {
                    position: point(bounds.left() + px(1.), y),
                    modifiers: none,
                    button: MouseButton::Left,
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            window.dispatch_event(
                gpui::PlatformInput::MouseMove(MouseMoveEvent {
                    position: point(bounds.left() + px(CHAR * 5.), y),
                    modifiers: none,
                    pressed_button: Some(MouseButton::Left),
                }),
                cx,
            );
            window.dispatch_event(
                gpui::PlatformInput::MouseMove(MouseMoveEvent {
                    position: point(bounds.left() + px(CHAR * 8.), y),
                    modifiers: none,
                    pressed_button: Some(MouseButton::Left),
                }),
                cx,
            );
            input.read(cx).selection()
        });
        assert!(reached.start == 0 && reached.end >= 7, "{reached:?}");
        cx.simulate_mouse_up(
            point(bounds.left() + px(CHAR * 8.), y),
            MouseButton::Left,
            none,
        );
    }

    fn swipe_event(
        touch_phase: gpui::TouchPhase,
        gesture_phase: gpui::ScrollPhase,
        momentum_phase: gpui::ScrollPhase,
        x: f32,
        y: f32,
    ) -> ScrollEvent {
        ScrollEvent {
            delta: gpui::ScrollDelta::Pixels(point(gpui::px(x), gpui::px(y))),
            touch_phase,
            gesture_phase,
            momentum_phase,
            ..ScrollEvent::default()
        }
    }

    fn claims(events: &[ScrollEvent]) -> Vec<bool> {
        let mut claim = SwipeClaim::Unseen;
        let mut phased_sources = PhasedSources::default();
        events
            .iter()
            .map(|event| {
                let phased_device = phased_sources.note(event);
                let delta = event.delta.pixel_delta(gpui::px(1.));
                let wants = delta.x.abs() > delta.y.abs();
                let (next, takes) = claim.next(event, delta, wants, phased_device);
                claim = next;
                takes
            })
            .collect()
    }

    #[test]
    fn a_swipe_is_claimed_by_the_axis_it_started_on_and_keeps_its_momentum() {
        use gpui::ScrollPhase::{Began, Changed, Ended, MayBegin, None as Off};
        use gpui::TouchPhase::{Ended as Lift, Moved, Started};
        let sideways = [
            swipe_event(Started, MayBegin, Off, 0., 0.),
            swipe_event(Started, Began, Off, -8., -1.),
            swipe_event(Moved, Changed, Off, -3., -4.),
            swipe_event(Moved, Changed, Off, 0., -2.),
            swipe_event(Lift, Ended, Off, 0., 0.),
            swipe_event(Moved, Off, Began, -6., -1.),
            swipe_event(Moved, Off, Changed, -2., -2.),
            swipe_event(Moved, Off, Ended, 0., 0.),
        ];
        assert_eq!(
            claims(&sideways),
            [false, true, true, true, false, true, true, false]
        );
        let upright = [
            swipe_event(Started, Began, Off, -1., -8.),
            swipe_event(Moved, Changed, Off, -9., -3.),
            swipe_event(Lift, Ended, Off, 0., 0.),
            swipe_event(Moved, Off, Began, -6., -1.),
        ];
        assert_eq!(claims(&upright), [false, false, false, false]);
    }

    #[test]
    fn a_stray_momentum_end_leaves_a_live_swipe_claimed() {
        use gpui::ScrollPhase::{Began, Changed, Ended, None as Off};
        use gpui::TouchPhase::{Moved, Started};
        assert_eq!(
            claims(&[
                swipe_event(Started, Began, Off, -8., -1.),
                swipe_event(Moved, Off, Ended, 0., 0.),
                swipe_event(Moved, Off, Changed, -4., 0.),
                swipe_event(Moved, Changed, Off, -8., -1.),
            ]),
            [true, false, false, true]
        );
    }

    #[test]
    fn a_trackpad_gesture_does_not_mute_a_later_phaseless_precise_scroll() {
        use gpui::ScrollPhase::{Began, Ended, None as Off};
        use gpui::TouchPhase::{Ended as Lift, Moved, Started};
        assert_eq!(
            claims(&[
                swipe_event(Started, Began, Off, -1., -8.),
                swipe_event(Lift, Ended, Off, 0., 0.),
                swipe_event(Moved, Off, Off, -8., -1.),
            ]),
            [false, false, true]
        );
    }

    #[test]
    fn a_touch_pan_does_not_mute_later_phaseless_pointer_scrolls() {
        use gpui::ScrollPhase::None as Off;
        use gpui::TouchPhase::{Ended as Lift, Moved, Started};
        let touch = |event: ScrollEvent| ScrollEvent {
            source: gpui::ScrollSource::Touch,
            ..event
        };
        assert_eq!(
            claims(&[
                touch(swipe_event(Started, Off, Off, -1., -8.)),
                touch(swipe_event(Lift, Off, Off, 0., 0.)),
                swipe_event(Moved, Off, Off, -8., -1.),
                touch(swipe_event(Moved, Off, Off, -8., -1.)),
            ]),
            [false, false, true, false]
        );
    }

    #[test]
    fn a_swipe_that_began_elsewhere_is_never_claimed_midway() {
        use gpui::ScrollPhase::{Began, Changed, Ended, None as Off};
        use gpui::TouchPhase::{Ended as Lift, Moved, Started};
        assert_eq!(
            claims(&[
                swipe_event(Moved, Changed, Off, -8., -1.),
                swipe_event(Moved, Off, Changed, -8., -1.),
            ]),
            [false, false]
        );
        assert_eq!(
            claims(&[
                swipe_event(Started, Began, Off, -8., -1.),
                swipe_event(Lift, Ended, Off, 0., 0.),
                swipe_event(Moved, Changed, Off, -8., -1.),
            ]),
            [true, false, false]
        );
        assert_eq!(
            claims(&[
                swipe_event(Started, Began, Off, -8., -1.),
                swipe_event(Lift, Ended, Off, 0., 0.),
                swipe_event(Moved, Off, Changed, -8., -1.),
                swipe_event(Moved, Off, Began, -8., -1.),
            ]),
            [true, false, false, false]
        );
        assert_eq!(
            claims(&[
                swipe_event(Started, Off, Off, -1., -8.),
                swipe_event(Lift, Off, Off, 0., 0.),
                swipe_event(Moved, Off, Off, -8., -1.),
            ]),
            [false, false, false]
        );
        assert_eq!(
            claims(&[
                swipe_event(Moved, Off, Off, -8., -1.),
                swipe_event(Moved, Off, Off, -1., -8.),
            ]),
            [true, false]
        );
    }

    #[test]
    fn edge_scroll_speeds_up_with_distance_past_the_edge() {
        let (left, right) = (gpui::px(100.), gpui::px(300.));
        assert_eq!(edge_scroll_step(gpui::px(200.), left, right), gpui::px(0.));
        assert_eq!(edge_scroll_step(left, left, right), gpui::px(0.));
        assert_eq!(edge_scroll_step(gpui::px(301.), left, right), gpui::px(1.));
        assert_eq!(edge_scroll_step(gpui::px(340.), left, right), gpui::px(10.));
        assert_eq!(edge_scroll_step(gpui::px(60.), left, right), gpui::px(-10.));
        assert_eq!(
            edge_scroll_step(gpui::px(2_000.), left, right),
            gpui::px(EDGE_SCROLL_MAX_STEP)
        );
    }

    #[gpui::test]
    fn substitutions_apply_while_typing_when_turned_on(cx: &mut TestAppContext) {
        let services = FakeServices::new(None);
        cx.update(|cx| TextServices::install(services.clone(), cx));
        let (input, cx) = mac_field(cx, false);
        cx.simulate_input("say \"hi\" -- it's");
        assert_eq!(text_of(&input, cx), "say \"hi\" -- it's");
        input.update(cx, |i, cx| {
            i.set_text("", false, cx);
            i.set_substitutions(
                Substitutions {
                    quotes: true,
                    dashes: true,
                    replacement: true,
                    ..Substitutions::default()
                },
                cx,
            )
        });
        cx.simulate_input("say \"hi\" -- it's omw ");
        assert_eq!(
            text_of(&input, cx),
            "say \u{201C}hi\u{201D} \u{2014} it\u{2019}s On my way! "
        );
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(
            text_of(&input, cx),
            "say \u{201C}hi\u{201D} \u{2014} it\u{2019}s omw"
        );
    }

    #[gpui::test]
    fn replace_in_selection_and_smart_insert_toggle(cx: &mut TestAppContext) {
        let services = FakeServices::new(None);
        cx.update(|cx| TextServices::install(services.clone(), cx));
        let (input, cx) = field(cx, false);
        type_text(&input, cx, "\"a\"--omw");
        cx.update(|window, cx| {
            input.update(cx, |i, cx| {
                i.select_all_text(cx);
                i.replace_quotes(&ReplaceQuotes, window, cx);
                i.select_all_text(cx);
                i.replace_dashes(&ReplaceDashes, window, cx);
                i.select_all_text(cx);
                i.replace_text(&ReplaceText, window, cx);
            })
        });
        assert_eq!(text_of(&input, cx), "\u{201C}a\u{201D}\u{2014}On my way!");
        assert!(input.read_with(cx, |i, _| i.substitutions().smart_insert));
        cx.update(|window, cx| {
            input.update(cx, |i, cx| {
                i.toggle_smart_insert(&ToggleSmartInsert, window, cx)
            })
        });
        assert!(!input.read_with(cx, |i, _| i.substitutions().smart_insert));
        let state = input.read_with(cx, |i, _| i.edit_state());
        assert_eq!(
            selector_checked("toggleSmartInsertDelete:", &state),
            Some(false)
        );
        assert_eq!(selector_checked("cut:", &state), None);
    }

    #[test]
    fn menu_selectors_map_to_field_actions() {
        for selector in FIELD_SELECTORS {
            assert!(action_for_selector(selector).is_some(), "{selector}");
        }
        assert!(action_for_selector("startDictation:").is_none());
        let state = FieldEditState {
            can_undo: true,
            has_text: true,
            has_selection: true,
            secure: true,
            ..FieldEditState::default()
        };
        assert!(selector_enabled("undo:", &state, false, false));
        assert!(!selector_enabled("copy:", &state, true, false));
        assert!(!selector_enabled("cut:", &state, true, false));
        assert!(selector_enabled("paste:", &state, true, false));
        assert!(!selector_enabled("redo:", &state, true, false));
    }

    #[test]
    fn runs_mark_composition_and_misspellings() {
        let base = TextRun {
            len: 0,
            font: gpui::font("Helvetica"),
            color: hsla(0., 0., 0., 1.),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let plain = styled_runs(&base, 14, None, &[]);
        assert!(!plain.spilled());
        assert_eq!(plain.len(), 1);
        assert_eq!(plain[0].len, 14);
        assert!(styled_runs(&base, 0, None, &[]).is_empty());
        let runs = styled_runs(&base, 14, Some(0..2), &[6..11, 12..14]);
        let shape: Vec<(usize, Option<bool>)> = runs
            .iter()
            .map(|run| (run.len, run.underline.map(|u| u.wavy)))
            .collect();
        assert_eq!(
            shape,
            vec![
                (2, Some(false)),
                (4, None),
                (5, Some(true)),
                (1, None),
                (2, Some(true))
            ]
        );
    }

    #[gpui::test]
    fn a_secure_field_gives_the_input_client_no_text(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, false);
        input.update(cx, |i, cx| i.set_secure(true, cx));
        cx.simulate_input("hunter2");
        let read = cx.update(|window, cx| {
            input.update(cx, |i, cx| {
                let mut actual = None;
                i.text_for_range(0..7, &mut actual, window, cx)
            })
        });
        assert_eq!(read, None);
    }

    #[gpui::test]
    fn typing_over_select_all_undoes_back_to_the_replaced_text(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, false);
        cx.simulate_input("abc");
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input("x");
        assert_eq!(text_of(&input, cx), "x");
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_of(&input, cx), "abc");
    }

    #[gpui::test]
    fn composing_in_a_secure_field_replaces_the_provisional_text(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, false);
        input.update(cx, |i, cx| i.set_secure(true, cx));
        cx.update(|window, cx| {
            input.update(cx, |i, cx| {
                i.replace_and_mark_text_in_range(None, "k", Some(1..1), window, cx);
                i.replace_and_mark_text_in_range(None, "ka", Some(2..2), window, cx);
                i.replace_text_in_range(None, "\u{304B}", window, cx);
            })
        });
        assert_eq!(text_of(&input, cx), "\u{304B}");
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_of(&input, cx), "");
    }

    #[gpui::test]
    fn pasting_finder_files_inserts_the_first_file_url(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, false);
        cx.write_to_clipboard(ClipboardItem {
            entries: vec![gpui::ClipboardEntry::ExternalPaths(gpui::ExternalPaths(
                vec![
                    std::path::PathBuf::from("/tmp/a b.txt"),
                    std::path::PathBuf::from("/tmp/c.txt"),
                ]
                .into(),
            ))],
        });
        cx.simulate_keystrokes("cmd-v");
        assert_eq!(text_of(&input, cx), "file:///tmp/a%20b.txt");
    }

    struct WordServices;

    impl editing::TextFieldServices for WordServices {
        fn show_menu(
            &self,
            _: Vec<crate::host::NativeMenuItem>,
        ) -> Option<futures::channel::oneshot::Receiver<Option<String>>> {
            None
        }
        fn can_paste(&self) -> bool {
            false
        }
        fn misspelled_ranges(&self, _: &str) -> Vec<Range<usize>> {
            Vec::new()
        }
        fn guesses(&self, _: &str, _: Range<usize>) -> Vec<String> {
            Vec::new()
        }
        fn ignore_word(&self, _: &str) {}
        fn learn_word(&self, _: &str) {}
        fn look_up(&self, _: LookUp) {}
        fn search_web(&self, _: &str) {}
        fn speak(&self, _: &str) {}
        fn stop_speaking(&self) {}
        fn is_speaking(&self) -> bool {
            false
        }
        fn set_secure_input(&self, _: bool) {}
        fn word_boundary(&self, text: &str, from: usize, forward: bool) -> Option<usize> {
            let stops = [0, 6, 9, text.len()];
            if forward {
                stops
                    .into_iter()
                    .find(|&stop| stop > from)
                    .or(Some(text.len()))
            } else {
                stops
                    .into_iter()
                    .rev()
                    .find(|&stop| stop < from)
                    .or(Some(0))
            }
        }
        fn word_around(&self, _: &str, at: usize) -> Option<Range<usize>> {
            Some(if at < 6 { 0..6 } else { 6..9 })
        }
    }

    #[gpui::test]
    fn platform_word_stops_drive_word_moves_and_deletes(cx: &mut TestAppContext) {
        cx.update(|cx| TextServices::install(std::sync::Arc::new(WordServices), cx));
        let (input, cx) = mac_field(cx, false);
        cx.simulate_input("\u{6211}\u{559C}\u{6D4F}\u{89C8}\u{5668}");
        assert_eq!(input.read_with(cx, |i, _| i.word_around(7)), 6..9);
        cx.simulate_keystrokes("alt-left");
        assert_eq!(selection_of(&input, cx), 9..9);
        cx.simulate_keystrokes("alt-left");
        assert_eq!(selection_of(&input, cx), 6..6);
        cx.simulate_keystrokes("alt-right");
        assert_eq!(selection_of(&input, cx), 9..9);
        cx.simulate_keystrokes("cmd-right alt-backspace");
        assert_eq!(text_of(&input, cx), "\u{6211}\u{559C}\u{6D4F}");
        input.update(cx, |i, cx| i.move_to(0, cx));
        cx.simulate_keystrokes("alt-delete");
        assert_eq!(text_of(&input, cx), "\u{6D4F}");
    }

    #[gpui::test]
    fn forward_deletes_undo_one_press_at_a_time(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, false);
        cx.simulate_input("aa bb cc");
        input.update(cx, |i, cx| i.move_to(0, cx));
        cx.simulate_keystrokes("alt-delete alt-delete");
        assert_eq!(text_of(&input, cx), " cc");
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_of(&input, cx), " bb cc");
        assert_eq!(selection_of(&input, cx), 3..3);
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_of(&input, cx), "aa bb cc");
        input.update(cx, |i, cx| {
            i.set_text("aaaa", false, cx);
            i.move_to(1, cx)
        });
        cx.simulate_keystrokes("delete delete");
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_of(&input, cx), "aaa");
        assert_eq!(selection_of(&input, cx), 2..2);
    }

    #[gpui::test]
    fn a_secure_field_moves_by_whole_field_not_words(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, false);
        input.update(cx, |i, cx| i.set_secure(true, cx));
        cx.simulate_input("pass word.here");
        cx.simulate_keystrokes("alt-left");
        assert_eq!(selection_of(&input, cx), 0..0);
        cx.simulate_keystrokes("alt-right");
        assert_eq!(selection_of(&input, cx), 14..14);
    }

    #[test]
    fn double_click_finds_the_word_under_the_pointer() {
        assert_eq!(word_at("open the door", 6), 5..8);
        assert_eq!(word_at("open", 4), 0..4);
        assert_eq!(word_at("example.com", 2), 0..11);
        assert_eq!(word_at("example.com", 9), 0..11);
    }

    #[test]
    fn word_stops_match_ns_text_view() {
        let measured: &[(&str, &[usize])] = &[
            ("https://example.com/path", &[20, 8, 0]),
            ("see foo.bar", &[4, 0]),
            ("pi 3.14", &[3, 0]),
            ("it don't", &[3, 0]),
            ("key:value", &[4, 0]),
            ("10:30", &[3, 0]),
            ("a.b", &[0]),
            ("foo..bar", &[5, 0]),
            ("go to example.com now", &[18, 6, 3, 0]),
            ("v1.2.3", &[0]),
            ("a/b", &[2, 0]),
            ("a_b", &[0]),
            ("a-b", &[2, 0]),
            ("e.g. this", &[5, 0]),
            ("user@example.com", &[5, 0]),
            ("x.Y", &[0]),
        ];
        for (text, stops) in measured {
            let mut caret = text.len();
            let mut seen = Vec::new();
            while caret > 0 {
                caret = previous_word(text, caret);
                seen.push(caret);
            }
            assert_eq!(seen, *stops, "{text:?}");
        }
        let url = "https://example.com/path";
        assert_eq!(next_word(url, 0), 5);
        assert_eq!(next_word(url, 5), 19);
        assert_eq!(next_word(url, 19), 24);
        let accented = "a:\u{0301}b";
        assert_eq!(word_pieces(accented), [(0, accented)]);
    }

    fn selection_of(input: &Entity<TextInput>, cx: &mut VisualTestContext) -> Range<usize> {
        input.read_with(cx, |i, _| i.selection())
    }

    #[gpui::test]
    fn option_backspace_and_option_arrows_walk_url_words(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, false);
        cx.simulate_input("https://example.com/path");
        cx.simulate_keystrokes("alt-backspace");
        assert_eq!(text_of(&input, cx), "https://example.com/");
        cx.simulate_keystrokes("alt-backspace");
        assert_eq!(text_of(&input, cx), "https://");
        cx.simulate_input("example.com/path");
        cx.simulate_keystrokes("alt-left alt-left");
        assert_eq!(selection_of(&input, cx), 8..8);
        cx.simulate_keystrokes("alt-shift-right");
        assert_eq!(selection_of(&input, cx), 8..19);
        cx.simulate_keystrokes("cmd-backspace");
        assert_eq!(text_of(&input, cx), "https:///path");
    }

    #[gpui::test]
    fn undo_puts_the_caret_after_the_text_it_restores(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, false);
        cx.simulate_input("aaaa");
        input.update(cx, |i, cx| i.move_to(1, cx));
        cx.simulate_keystrokes("backspace");
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_of(&input, cx), "aaaa");
        assert_eq!(selection_of(&input, cx), 1..1);
        input.update(cx, |i, cx| i.move_to(3, cx));
        cx.simulate_keystrokes("backspace backspace");
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_of(&input, cx), "aaaa");
        assert_eq!(selection_of(&input, cx), 3..3);
    }

    #[gpui::test]
    fn control_backspace_takes_off_one_accent(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, false);
        cx.simulate_input("cafe\u{0301}");
        cx.simulate_keystrokes("ctrl-backspace");
        assert_eq!(text_of(&input, cx), "cafe");
        cx.simulate_keystrokes("ctrl-backspace");
        assert_eq!(text_of(&input, cx), "caf");
        cx.simulate_input("\u{1F468}\u{200D}\u{1F469}");
        cx.simulate_keystrokes("ctrl-backspace");
        assert_eq!(text_of(&input, cx), "caf\u{1F468}\u{200D}");
        cx.simulate_keystrokes("ctrl-backspace");
        assert_eq!(text_of(&input, cx), "caf\u{1F468}");
        cx.simulate_keystrokes("ctrl-backspace");
        assert_eq!(text_of(&input, cx), "caf");
        cx.simulate_input("\u{D55C}");
        cx.simulate_keystrokes("ctrl-backspace");
        assert_eq!(text_of(&input, cx), "caf\u{1112}\u{1161}");
    }

    #[test]
    fn decomposing_delete_matches_ns_text_view() {
        let measured: &[(&str, Option<&str>)] = &[
            ("e\u{301}", Some("e")),
            ("\u{e9}", Some("e")),
            ("\u{1EBF}", Some("e\u{302}")),
            ("e\u{301}\u{323}", Some("e\u{323}")),
            ("\u{1EC7}", Some("e\u{323}")),
            ("\u{5E9}\u{5B8}\u{5C1}", Some("\u{5E9}\u{5B8}")),
            ("\u{915}\u{93F}", Some("\u{915}")),
            ("\u{915}\u{94D}\u{937}", Some("\u{915}\u{94D}")),
            ("\u{D55C}", Some("\u{1112}\u{1161}")),
            ("\u{1100}\u{1161}\u{11AB}", Some("\u{1100}\u{1161}")),
            ("\u{1F468}\u{200D}\u{1F469}", Some("\u{1F468}\u{200D}")),
            ("\u{1F44D}\u{1F3FD}", Some("\u{1F44D}")),
            ("\u{2764}\u{FE0F}", Some("\u{2764}")),
            ("\u{1F1FA}\u{1F1F8}", Some("\u{1F1FA}")),
            ("1\u{FE0F}\u{20E3}", Some("1\u{FE0F}")),
            (
                "\u{1F3F3}\u{FE0F}\u{200D}\u{1F308}",
                Some("\u{1F3F3}\u{FE0F}\u{200D}"),
            ),
            ("a\u{30A}", Some("a")),
            ("\u{C5}", Some("A")),
            ("\u{304C}", Some("\u{304B}")),
            ("\u{30AC}", Some("\u{30AB}")),
            ("\u{E01}\u{E35}", Some("\u{E01}")),
            ("\u{E19}\u{E49}\u{E33}", Some("\u{E19}\u{E49}")),
            ("x", None),
            ("\u{1F600}", None),
        ];
        for (input, expected) in measured {
            assert_eq!(
                decomposed_without_last_scalar(input).as_deref(),
                *expected,
                "{input:?}"
            );
        }
    }

    #[gpui::test]
    fn line_deletes_with_a_selection_delete_only_the_selection(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, false);
        cx.simulate_input("hello brave world");
        input.update(cx, |i, cx| i.select_range(6..11, cx));
        cx.simulate_keystrokes("cmd-backspace");
        assert_eq!(text_of(&input, cx), "hello  world");
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(selection_of(&input, cx), 11..11);
        input.update(cx, |i, cx| i.select_range(0..5, cx));
        cx.simulate_keystrokes("cmd-delete");
        assert_eq!(text_of(&input, cx), " brave world");
        cx.simulate_keystrokes("cmd-z");
        input.update(cx, |i, cx| i.select_range(6..11, cx));
        cx.simulate_keystrokes("ctrl-k");
        assert_eq!(text_of(&input, cx), "hello  world");
        cx.simulate_keystrokes("ctrl-a ctrl-y");
        assert_eq!(text_of(&input, cx), "bravehello  world");
    }

    #[gpui::test]
    fn undoing_a_decomposing_delete_puts_the_caret_after_the_character(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, false);
        cx.simulate_input("caf\u{e9}");
        cx.simulate_keystrokes("ctrl-backspace");
        assert_eq!(text_of(&input, cx), "cafe");
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_of(&input, cx), "caf\u{e9}");
        assert_eq!(selection_of(&input, cx), 5..5);
        cx.simulate_keystrokes("cmd-shift-z");
        cx.simulate_input("x");
        cx.simulate_keystrokes("backspace ctrl-backspace");
        assert_eq!(text_of(&input, cx), "caf");
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_of(&input, cx), "cafex");
        assert_eq!(selection_of(&input, cx), 5..5);
    }

    #[gpui::test]
    fn smart_cut_undo_puts_the_caret_after_what_it_removed(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, false);
        cx.simulate_input("one two three");
        input.update(cx, |i, cx| {
            i.select_range(4..7, cx);
            i.granularity = Step::Word;
            i.delete_selection(cx);
        });
        assert_eq!(text_of(&input, cx), "one three");
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_of(&input, cx), "one two three");
        assert_eq!(selection_of(&input, cx), 8..8);
    }

    #[gpui::test]
    fn paragraph_selection_crosses_paragraphs_on_repeat(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, true);
        type_text(&input, cx, "one\ntwo\nthree");
        input.update(cx, |i, cx| i.move_to(5, cx));
        let run = |selector: &str, cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                input.update(cx, |i, cx| i.do_command_by_selector(selector, window, cx))
            });
        };
        run("moveParagraphBackwardAndModifySelection:", cx);
        assert_eq!(selection_of(&input, cx), 4..5);
        run("moveParagraphBackwardAndModifySelection:", cx);
        assert_eq!(selection_of(&input, cx), 0..5);
        input.update(cx, |i, cx| i.move_to(5, cx));
        run("moveParagraphForwardAndModifySelection:", cx);
        assert_eq!(selection_of(&input, cx), 5..7);
        run("moveParagraphForwardAndModifySelection:", cx);
        assert_eq!(selection_of(&input, cx), 5..13);
        input.update(cx, |i, cx| i.move_to(8, cx));
        run("moveParagraphBackward:", cx);
        assert_eq!(selection_of(&input, cx), 4..4);
        run("moveParagraphBackward:", cx);
        assert_eq!(selection_of(&input, cx), 0..0);
        run("moveParagraphForward:", cx);
        assert_eq!(selection_of(&input, cx), 3..3);
        run("moveParagraphForward:", cx);
        assert_eq!(selection_of(&input, cx), 7..7);
    }

    fn press_again(cx: &mut VisualTestContext, position: Point<Pixels>, click_count: usize) {
        cx.simulate_event(MouseDownEvent {
            position,
            button: MouseButton::Left,
            modifiers: gpui::Modifiers::none(),
            click_count,
            first_mouse: false,
        });
    }

    #[gpui::test]
    fn double_click_drag_keeps_the_url_word_when_reversing(cx: &mut TestAppContext) {
        let _clock = crate::tests::support::SteppedClock::start();
        let (input, cx) = field(cx, false);
        input.update(cx, |i, cx| i.set_text("a.b/cd/ef", true, cx));
        cx.run_until_parked();
        let bounds = field_bounds(&input, cx);
        let at = |col: f32| point(bounds.left() + px(CHAR * col), bounds.center().y);
        let none = gpui::Modifiers::none();
        let left = MouseButton::Left;
        cx.simulate_click(at(4.2), none);
        press_again(cx, at(4.2), 2);
        assert_eq!(selection_of(&input, cx), 4..6);
        for (col, expected, cursor) in [
            (7.2, 4..9, 9),
            (6.2, 4..7, 7),
            (5.8, 4..6, 6),
            (2.2, 0..6, 0),
        ] {
            cx.simulate_mouse_move(at(col), left, none);
            assert_eq!(selection_of(&input, cx), expected);
            assert_eq!(input.read_with(cx, |i, _| i.cursor()), cursor);
        }
        cx.simulate_mouse_up(at(2.2), left, none);
        cx.simulate_mouse_move(at(8.2), left, none);
        assert_eq!(selection_of(&input, cx), 0..6);
    }

    #[gpui::test]
    fn double_click_drag_uses_the_release_word_without_a_move(cx: &mut TestAppContext) {
        let _clock = crate::tests::support::SteppedClock::start();
        let (input, cx) = field(cx, false);
        type_text(&input, cx, "אב/café");
        let bounds = field_bounds(&input, cx);
        let anchor = bounds.center();
        let none = gpui::Modifiers::none();
        cx.simulate_click(anchor, none);
        press_again(cx, anchor, 2);
        assert_eq!(selection_of(&input, cx), 5..10);
        cx.simulate_mouse_up(
            bounds.origin + point(px(2.), px(4.)),
            MouseButton::Left,
            none,
        );
        assert_eq!(selection_of(&input, cx), 0..10);
    }

    #[gpui::test]
    fn single_click_drag_selects_characters_and_triple_click_drag_keeps_all(
        cx: &mut TestAppContext,
    ) {
        let _clock = crate::tests::support::SteppedClock::start();
        let (input, cx) = field(cx, false);
        type_text(&input, cx, "one two");
        let bounds = field_bounds(&input, cx);
        let at = |col: f32| point(bounds.left() + px(CHAR * col), bounds.center().y);
        let none = gpui::Modifiers::none();
        let left = MouseButton::Left;
        cx.simulate_mouse_down(at(1.), left, none);
        cx.simulate_mouse_move(at(5.), left, none);
        cx.simulate_mouse_up(at(5.), left, none);
        assert_eq!(selection_of(&input, cx), 1..5);
        cx.simulate_click(at(5.), none);
        press_again(cx, at(5.), 2);
        cx.simulate_mouse_up(at(5.), left, none);
        assert_eq!(selection_of(&input, cx), 4..7);
        press_again(cx, at(5.), 3);
        cx.simulate_mouse_move(at(2.), left, none);
        assert_eq!(selection_of(&input, cx), 0..7);
        cx.simulate_mouse_up(at(2.), left, none);
        assert_eq!(selection_of(&input, cx), 0..7);
    }

    #[gpui::test]
    fn clicks_pick_the_word_of_the_character_under_the_pointer(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, false);
        type_text(&input, cx, "example.com");
        cx.run_until_parked();
        let origin = input.read_with(cx, |i, _| {
            i.viewport.bounds.map(|b| b.origin).unwrap_or_default()
        });
        let lefts: Vec<Pixels> = input.read_with(cx, |i, _| {
            (0..=11)
                .map(|ix| i.caret_point(ix).map_or(px(0.), |(x, _)| x) - i.viewport.x)
                .collect()
        });
        let at_char = |ix: usize| origin + point(lefts[ix] + px(2.), px(4.));
        for (ix, word) in [(8, 0..11), (7, 0..11), (6, 0..11)] {
            cx.simulate_click(at_char(ix), gpui::Modifiers::none());
            press_again(cx, at_char(ix), 2);
            cx.simulate_event(MouseUpEvent {
                position: at_char(ix),
                button: MouseButton::Left,
                modifiers: gpui::Modifiers::none(),
                click_count: 2,
            });
            assert_eq!(selection_of(&input, cx), word, "double-click on char {ix}");
            cx.simulate_keystrokes("right");
            cx.simulate_mouse_down(at_char(ix), MouseButton::Right, gpui::Modifiers::none());
            cx.simulate_mouse_up(at_char(ix), MouseButton::Right, gpui::Modifiers::none());
            cx.run_until_parked();
            assert_eq!(selection_of(&input, cx), word, "right-click on char {ix}");
            cx.simulate_keystrokes("escape right");
        }
        assert_eq!(word_at("example.com", 8), 0..11);
        assert_eq!(word_at("example.com", 7), 0..11);
        assert_eq!(word_at("example.com", 11), 0..11);
    }

    #[gpui::test]
    fn an_unfocused_field_declines_text_commands(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, false);
        cx.simulate_input("hello world");
        cx.update(|window, cx| window.blur(cx));
        let taken = cx.update(|window, cx| {
            input.update(cx, |i, cx| {
                i.do_command_by_selector("deleteWordBackward:", window, cx)
            })
        });
        assert!(!taken);
        assert_eq!(text_of(&input, cx), "hello world");
    }

    #[test]
    fn arrows_follow_the_text_on_screen_in_right_to_left_words() {
        let at = |x: f32| Some((px(x), px(0.)));
        let right_to_left = [at(23.4), at(54.6), at(0.)];
        assert_eq!(visual_target(true, [0, 13], right_to_left), 13);
        assert_eq!(visual_target(false, [0, 13], right_to_left), 0);
        let left_to_right = [at(31.2), at(0.), at(54.6)];
        assert_eq!(visual_target(true, [0, 13], left_to_right), 0);
        assert_eq!(visual_target(false, [0, 13], left_to_right), 13);
        let wrapped = [at(31.2), Some((px(80.), px(18.))), at(54.6)];
        assert_eq!(visual_target(true, [0, 13], wrapped), 0);
        assert_eq!(visual_target(true, [0, 13], [None, at(0.), at(1.)]), 0);
    }

    #[gpui::test]
    fn left_to_right_arrows_keep_moving_by_logical_words(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, false);
        cx.simulate_input("hello brave world");
        cx.run_until_parked();
        input.update(cx, |i, cx| i.move_to(9, cx));
        let steps = input.read_with(cx, |i, _| {
            [
                i.visual_step(true, Step::Word),
                i.visual_step(false, Step::Word),
                i.visual_step(true, Step::Character),
                i.visual_step(false, Step::Character),
            ]
        });
        assert_eq!(steps, [6, 11, 8, 10]);
    }

    #[gpui::test]
    fn undoing_a_word_delete_puts_the_caret_after_the_word(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, false);
        cx.simulate_input("hello brave world");
        cx.simulate_keystrokes("alt-backspace");
        assert_eq!(text_of(&input, cx), "hello brave ");
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text_of(&input, cx), "hello brave world");
        assert_eq!(selection_of(&input, cx), 17..17);
        cx.simulate_keystrokes("cmd-shift-z");
        assert_eq!(text_of(&input, cx), "hello brave ");
        assert_eq!(selection_of(&input, cx), 12..12);
    }

    #[gpui::test]
    fn single_line_fields_move_to_their_ends_on_vertical_keys(cx: &mut TestAppContext) {
        let (input, cx) = mac_field(cx, false);
        cx.simulate_input("hello brave world");
        cx.simulate_keystrokes("cmd-up");
        assert_eq!(selection_of(&input, cx), 0..0);
        cx.simulate_keystrokes("cmd-down");
        assert_eq!(selection_of(&input, cx), 17..17);
        cx.simulate_keystrokes("cmd-shift-up");
        assert_eq!(selection_of(&input, cx), 0..17);
        input.update(cx, |i, cx| i.move_to(9, cx));
        cx.simulate_keystrokes("shift-up");
        assert_eq!(selection_of(&input, cx), 0..9);
        input.update(cx, |i, cx| i.move_to(9, cx));
        cx.simulate_keystrokes("shift-down");
        assert_eq!(selection_of(&input, cx), 9..17);
    }

    #[gpui::test]
    fn appkit_text_commands_edit_the_field(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, false);
        cx.simulate_input("hello brave world");
        let run = |selector: &str, cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                input.update(cx, |i, cx| i.do_command_by_selector(selector, window, cx))
            })
        };
        assert!(run("moveToBeginningOfParagraph:", cx));
        assert_eq!(selection_of(&input, cx), 0..0);
        assert!(run("moveWordForwardAndModifySelection:", cx));
        assert_eq!(selection_of(&input, cx), 0..5);
        assert!(run("moveToEndOfDocument:", cx));
        assert!(run("deleteWordBackward:", cx));
        assert_eq!(text_of(&input, cx), "hello brave ");
        assert!(run("moveParagraphBackwardAndModifySelection:", cx));
        assert_eq!(selection_of(&input, cx), 0..12);
        assert!(run("moveRight:", cx));
        assert!(run("deleteToBeginningOfLine:", cx));
        assert_eq!(text_of(&input, cx), "");
        assert!(run("centerSelectionInVisibleArea:", cx));
        assert!(run("scrollToEndOfDocument:", cx));
        assert!(run("scrollToBeginningOfDocument:", cx));
        assert!(!run("insertNewline:", cx));
        assert!(!run("insertTab:", cx));
        assert!(!run("cancelOperation:", cx));
        assert!(!run("scrollPageDown:", cx));
    }

    #[gpui::test]
    fn text_commands_wait_while_composing(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, false);
        cx.simulate_input("ab");
        cx.update(|window, cx| {
            input.update(cx, |i, cx| {
                i.replace_and_mark_text_in_range(None, "\u{306B}", Some(1..1), window, cx)
            })
        });
        let taken = cx.update(|window, cx| {
            input.update(cx, |i, cx| {
                i.do_command_by_selector("deleteBackward:", window, cx)
            })
        });
        assert!(!taken);
        assert_eq!(text_of(&input, cx), "ab\u{306B}");
    }

    #[gpui::test]
    fn multiline_paragraph_commands_stay_in_their_paragraph(cx: &mut TestAppContext) {
        let (input, cx) = field(cx, true);
        type_text(&input, cx, "one two\nthree four");
        input.update(cx, |i, cx| i.move_to(14, cx));
        cx.update(|window, cx| {
            input.update(cx, |i, cx| {
                i.do_command_by_selector("moveToBeginningOfParagraph:", window, cx)
            })
        });
        assert_eq!(selection_of(&input, cx), 8..8);
        cx.update(|window, cx| {
            input.update(cx, |i, cx| {
                i.do_command_by_selector("deleteToEndOfParagraph:", window, cx)
            })
        });
        assert_eq!(text_of(&input, cx), "one two\n");
    }

    #[gpui::test]
    fn verbatim_placeholder_preserves_a11y_label_and_placeholder_in_chinese(
        cx: &mut TestAppContext,
    ) {
        let (input, cx) = field(cx, false);
        cx.update(|window, _| window.activate_a11y_for_tests());
        crate::i18n::with_locale(crate::i18n::Locale::SimplifiedChinese, || {
            input.update(cx, |i, cx| {
                i.set_verbatim_placeholder(true);
                i.set_placeholder("Ask", cx);
            });
            cx.refresh().expect("refresh");
            cx.run_until_parked();
            let (label, placeholder) = cx.update(|window, _| {
                let tree = window
                    .a11y_tree_for_tests()
                    .expect("a11y tree when enabled");
                let (_, node) = tree
                    .nodes
                    .iter()
                    .find(|(_, node)| node.role() == gpui::accesskit::Role::TextInput)
                    .expect("text input accessibility node");
                (
                    node.label().map(str::to_owned),
                    node.placeholder().map(str::to_owned),
                )
            });
            assert_eq!(label.as_deref(), Some("Ask"));
            assert_eq!(placeholder.as_deref(), Some("Ask"));

            input.update(cx, |i, cx| {
                i.set_verbatim_placeholder(false);
                i.set_placeholder("Ask", cx);
            });
            cx.refresh().expect("refresh");
            cx.run_until_parked();
            let (label, placeholder) = cx.update(|window, _| {
                let tree = window
                    .a11y_tree_for_tests()
                    .expect("a11y tree when enabled");
                let (_, node) = tree
                    .nodes
                    .iter()
                    .find(|(_, node)| node.role() == gpui::accesskit::Role::TextInput)
                    .expect("text input accessibility node");
                (
                    node.label().map(str::to_owned),
                    node.placeholder().map(str::to_owned),
                )
            });
            assert_eq!(label.as_deref(), Some("询问"));
            assert_eq!(placeholder.as_deref(), Some("询问"));
        });
    }
}

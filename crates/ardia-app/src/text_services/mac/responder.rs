use ardia_ui::primitives::text_editing::focused_field;
use ardia_ui::primitives::text_input::{FIELD_SELECTORS, selector_checked, selector_enabled};
use objc2::runtime::{Imp, NSObject};
use objc2::{MainThreadOnly, define_class};

use super::*;
use crate::text_services::{FieldCommand, send};

thread_local! {
    static ACTIONS: RefCell<Option<Retained<FieldEditActions>>> = const { RefCell::new(None) };
}

fn selector_name(selector: Sel) -> String {
    selector.name().to_string_lossy().into_owned()
}

fn handles(selector: Sel) -> bool {
    let name = selector_name(selector);
    FIELD_SELECTORS.contains(&name.as_str())
}

unsafe fn is_first_responder(view: *mut AnyObject) -> bool {
    if view.is_null() {
        return false;
    }
    unsafe {
        let window: *mut AnyObject = msg_send![view, window];
        if window.is_null() {
            return false;
        }
        let responder: *mut AnyObject = msg_send![window, firstResponder];
        responder == view
    }
}

fn actions_object() -> Option<*mut AnyObject> {
    let mtm = MainThreadMarker::new()?;
    ACTIONS.with(|slot| {
        let mut slot = slot.borrow_mut();
        let actions = slot.get_or_insert_with(|| FieldEditActions::new(mtm));
        Some(Retained::as_ptr(actions) as *mut AnyObject)
    })
}

fn speaking() -> bool {
    SPEECH.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(|synth| unsafe { msg_send![&**synth, isSpeaking] })
    })
}

const PASTE_TYPES: [&str; 6] = [
    PLAIN_TEXT,
    "public.url",
    "public.file-url",
    "com.apple.flat-rtfd",
    "public.rtf",
    "public.html",
];

pub(super) fn pasteboard_has_text() -> bool {
    let board: *mut AnyObject = unsafe { msg_send![class!(NSPasteboard), generalPasteboard] };
    board_can_paste(board)
}

fn board_can_paste(board: *mut AnyObject) -> bool {
    if board.is_null() {
        return false;
    }
    PASTE_TYPES.iter().any(|kind| unsafe {
        let types: *mut AnyObject = msg_send![class!(NSArray), arrayWithObject: &*ns(kind)];
        let found: *mut AnyObject = msg_send![board, availableTypeFromArray: types];
        !found.is_null()
    })
}

#[cfg(test)]
mod paste_tests {
    use super::*;

    fn private_board(kind: &str, value: &str) -> *mut AnyObject {
        unsafe {
            let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithUniqueName];
            let _: isize = msg_send![board, clearContents];
            let _: bool = msg_send![board, setString: &*ns(value), forType: &*ns(kind)];
            board
        }
    }

    fn release(board: *mut AnyObject) {
        unsafe {
            let _: () = msg_send![board, releaseGlobally];
        }
    }

    #[test]
    fn paste_validation_accepts_what_the_paste_handler_reads() {
        for (kind, value) in [
            (PLAIN_TEXT, "words"),
            ("public.url", "https://example.com/"),
            ("public.file-url", "file:///tmp/a.txt"),
            ("public.rtf", "{\\rtf1\\ansi words}"),
            ("public.html", "<b>words</b>"),
        ] {
            let board = private_board(kind, value);
            assert!(board_can_paste(board), "{kind} enables Paste");
            release(board);
        }
        let board = private_board("public.png", "not text");
        assert!(!board_can_paste(board));
        release(board);
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaGpuiFieldEditActions"]
    pub struct FieldEditActions;

    impl FieldEditActions {
        #[unsafe(method(undo:))]
        fn undo(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("undo:".into()));
        }

        #[unsafe(method(redo:))]
        fn redo(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("redo:".into()));
        }

        #[unsafe(method(cut:))]
        fn cut(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("cut:".into()));
        }

        #[unsafe(method(copy:))]
        fn copy(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("copy:".into()));
        }

        #[unsafe(method(paste:))]
        fn paste(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("paste:".into()));
        }

        #[unsafe(method(pasteAsPlainText:))]
        fn paste_plain(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("pasteAsPlainText:".into()));
        }

        #[unsafe(method(delete:))]
        fn delete(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("delete:".into()));
        }

        #[unsafe(method(selectAll:))]
        fn select_all(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("selectAll:".into()));
        }

        #[unsafe(method(checkSpelling:))]
        fn check_spelling(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("checkSpelling:".into()));
        }

        #[unsafe(method(toggleContinuousSpellChecking:))]
        fn toggle_spelling(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("toggleContinuousSpellChecking:".into()));
        }

        #[unsafe(method(uppercaseWord:))]
        fn uppercase(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("uppercaseWord:".into()));
        }

        #[unsafe(method(lowercaseWord:))]
        fn lowercase(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("lowercaseWord:".into()));
        }

        #[unsafe(method(capitalizeWord:))]
        fn capitalize(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("capitalizeWord:".into()));
        }

        #[unsafe(method(startSpeaking:))]
        fn start_speaking(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("startSpeaking:".into()));
        }

        #[unsafe(method(stopSpeaking:))]
        fn stop_speaking(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("stopSpeaking:".into()));
        }

        #[unsafe(method(showGuessPanel:))]
        fn show_guess_panel(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("showGuessPanel:".into()));
        }

        #[unsafe(method(changeSpelling:))]
        fn change_spelling(&self, sender: Option<&AnyObject>) {
            if let Some(word) = sender.and_then(selected_cell_text) {
                send(FieldCommand::Replace(word));
                send(FieldCommand::Selector("changeSpelling:".into()));
            }
        }

        #[unsafe(method(ignoreSpelling:))]
        fn ignore_spelling(&self, sender: Option<&AnyObject>) {
            if let (Some(word), Some(checker)) =
                (sender.and_then(selected_cell_text), spell_checker())
            {
                let _: () = unsafe {
                    msg_send![checker, ignoreWord: &*ns(&word), inSpellDocumentWithTag: spell_tag()]
                };
                send(FieldCommand::Selector("ignoreSpelling:".into()));
            }
        }

        #[unsafe(method(orderFrontSubstitutionsPanel:))]
        fn substitutions_panel(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("orderFrontSubstitutionsPanel:".into()));
        }

        #[unsafe(method(toggleSmartInsertDelete:))]
        fn toggle_smart_insert(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("toggleSmartInsertDelete:".into()));
        }

        #[unsafe(method(toggleAutomaticQuoteSubstitution:))]
        fn toggle_quotes(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("toggleAutomaticQuoteSubstitution:".into()));
        }

        #[unsafe(method(toggleAutomaticDashSubstitution:))]
        fn toggle_dashes(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("toggleAutomaticDashSubstitution:".into()));
        }

        #[unsafe(method(toggleAutomaticLinkDetection:))]
        fn toggle_links(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("toggleAutomaticLinkDetection:".into()));
        }

        #[unsafe(method(toggleAutomaticDataDetection:))]
        fn toggle_data(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("toggleAutomaticDataDetection:".into()));
        }

        #[unsafe(method(toggleAutomaticTextReplacement:))]
        fn toggle_replacement(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("toggleAutomaticTextReplacement:".into()));
        }

        #[unsafe(method(replaceQuotesInSelection:))]
        fn replace_quotes(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("replaceQuotesInSelection:".into()));
        }

        #[unsafe(method(replaceDashesInSelection:))]
        fn replace_dashes(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("replaceDashesInSelection:".into()));
        }

        #[unsafe(method(replaceTextInSelection:))]
        fn replace_text(&self, _sender: Option<&AnyObject>) {
            send(FieldCommand::Selector("replaceTextInSelection:".into()));
        }

        #[unsafe(method(validateMenuItem:))]
        fn validate_menu_item(&self, item: &AnyObject) -> bool {
            validate_item(item)
        }

        #[unsafe(method(writeSelectionToPasteboard:types:))]
        fn write_selection(&self, board: &AnyObject, _types: Option<&AnyObject>) -> bool {
            write_selection_to(board)
        }

        #[unsafe(method(readSelectionFromPasteboard:))]
        fn read_selection(&self, board: &AnyObject) -> bool {
            read_selection_from(board)
        }
    }
);

fn validate_item(item: &AnyObject) -> bool {
    let action: Option<Sel> = unsafe { msg_send![item, action] };
    let (Some(action), Some(field)) = (action, focused_field()) else {
        return false;
    };
    let name = selector_name(action);
    if let Some(checked) = selector_checked(&name, &field) {
        let state: isize = if checked { 1 } else { 0 };
        let _: () = unsafe { msg_send![item, setState: state] };
    }
    let can_paste =
        matches!(name.as_str(), "paste:" | "pasteAsPlainText:") && pasteboard_has_text();
    selector_enabled(&name, &field, can_paste, speaking())
}

fn selected_cell_text(sender: &AnyObject) -> Option<String> {
    unsafe {
        let responds: bool = msg_send![sender, respondsToSelector: sel!(selectedCell)];
        if !responds {
            return None;
        }
        let cell: *mut AnyObject = msg_send![sender, selectedCell];
        if cell.is_null() {
            return None;
        }
        let value: *mut AnyObject = msg_send![cell, stringValue];
        string_of(value).filter(|text| !text.is_empty())
    }
}

fn write_selection_to(board: &AnyObject) -> bool {
    let Some(field) = focused_field().filter(|f| !f.secure && f.has_selection) else {
        return false;
    };
    unsafe {
        let _: isize = msg_send![board, clearContents];
        msg_send![board, setString: &*ns(&field.selected_text), forType: &*ns(PLAIN_TEXT)]
    }
}

fn read_selection_from(board: &AnyObject) -> bool {
    let text: *mut AnyObject = unsafe { msg_send![board, stringForType: &*ns(PLAIN_TEXT)] };
    match unsafe { string_of(text) } {
        Some(text) => send(FieldCommand::Replace(text)),
        None => false,
    }
}

impl FieldEditActions {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), init] }
    }
}

type SupplementalTarget =
    unsafe extern "C-unwind" fn(*mut AnyObject, Sel, Sel, *mut AnyObject) -> *mut AnyObject;
type ValidRequestor = unsafe extern "C-unwind" fn(
    *mut AnyObject,
    Sel,
    *mut AnyObject,
    *mut AnyObject,
) -> *mut AnyObject;

fn inherited(selector: Sel) -> Option<Imp> {
    AnyClass::get(c"NSView")?
        .instance_method(selector)
        .map(|method| method.implementation())
}

unsafe extern "C-unwind" fn supplemental_target(
    this: *mut AnyObject,
    cmd: Sel,
    action: Sel,
    sender: *mut AnyObject,
) -> *mut AnyObject {
    if handles(action)
        && focused_field().is_some()
        && unsafe { is_first_responder(this) }
        && let Some(actions) = actions_object()
    {
        return actions;
    }
    match inherited(cmd) {
        Some(imp) => unsafe {
            let next: SupplementalTarget = std::mem::transmute(imp);
            next(this, cmd, action, sender)
        },
        None => std::ptr::null_mut(),
    }
}

unsafe fn is_plain_text_type(kind: *mut AnyObject) -> bool {
    if kind.is_null() {
        return true;
    }
    let name = unsafe { string_of(kind) }.unwrap_or_default();
    name == PLAIN_TEXT || name == "NSStringPboardType"
}

unsafe extern "C-unwind" fn valid_requestor(
    this: *mut AnyObject,
    cmd: Sel,
    send_type: *mut AnyObject,
    return_type: *mut AnyObject,
) -> *mut AnyObject {
    let serves = unsafe {
        is_first_responder(this)
            && is_plain_text_type(send_type)
            && is_plain_text_type(return_type)
            && (!send_type.is_null() || !return_type.is_null())
    };
    if serves
        && let Some(field) = focused_field().filter(|field| !field.secure)
        && (send_type.is_null() || field.has_selection)
        && let Some(actions) = actions_object()
    {
        return actions;
    }
    match inherited(cmd) {
        Some(imp) => unsafe {
            let next: ValidRequestor = std::mem::transmute(imp);
            next(this, cmd, send_type, return_type)
        },
        None => std::ptr::null_mut(),
    }
}

pub fn install_responder_hooks() {
    static INSTALLED: OnceLock<bool> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        if MainThreadMarker::new().is_none() {
            return false;
        }
        let Some(view) = AnyClass::get(c"GPUIView") else {
            log::warn!("text field menu hooks: GPUIView isn't registered");
            return false;
        };
        let class = view as *const AnyClass as *mut AnyClass;
        let supplemental: SupplementalTarget = supplemental_target;
        let requestor: ValidRequestor = valid_requestor;
        let added = unsafe {
            let first = objc2::ffi::class_addMethod(
                class,
                sel!(supplementalTargetForAction:sender:),
                std::mem::transmute::<SupplementalTarget, Imp>(supplemental),
                c"@@::@".as_ptr(),
            );
            let second = objc2::ffi::class_addMethod(
                class,
                sel!(validRequestorForSendType:returnType:),
                std::mem::transmute::<ValidRequestor, Imp>(requestor),
                c"@@:@@".as_ptr(),
            );
            first.as_bool() && second.as_bool()
        };
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let types: *mut AnyObject =
                msg_send![class!(NSArray), arrayWithObject: &*ns(PLAIN_TEXT)];
            if !app.is_null() {
                let _: () =
                    msg_send![app, registerServicesMenuSendTypes: types, returnTypes: types];
            }
        }
        if added {
            log::info!("text field menu hooks installed on GPUIView");
        } else {
            log::warn!("text field menu hooks: GPUIView already answers these selectors");
        }
        added
    });
}

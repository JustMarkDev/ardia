use std::cell::RefCell;
use std::ffi::{CStr, c_char};
use std::ops::Range;
use std::sync::Arc;
use std::sync::OnceLock;

use ardia_ui::NativeMenuItem;
use ardia_ui::primitives::text_editing::{LookUp, Substitutions, TextFieldServices};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Sel};
use objc2::{MainThreadMarker, class, msg_send, sel};
use objc2_foundation::{NSPoint, NSRange, NSString};

use crate::coordinator::AppCoordinator;
use crate::text_services::{utf8_to_utf16, utf16_range_to_utf8};

mod responder;
pub use responder::{FieldEditActions, install_responder_hooks};

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn EnableSecureEventInput() -> i32;
    fn DisableSecureEventInput() -> i32;
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    fn NSPerformService(item: *mut AnyObject, pasteboard: *mut AnyObject) -> Bool;
}

const NOT_FOUND: usize = isize::MAX as usize;
const PLAIN_TEXT: &str = "public.utf8-plain-text";
const SEARCH_SERVICE: &str = "Search With Google";

thread_local! {
    static SPEECH: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
}

fn ns(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}

unsafe fn string_of(object: *mut AnyObject) -> Option<String> {
    if object.is_null() {
        return None;
    }
    let utf8: *const c_char = unsafe { msg_send![object, UTF8String] };
    (!utf8.is_null()).then(|| {
        unsafe { CStr::from_ptr(utf8) }
            .to_string_lossy()
            .into_owned()
    })
}

fn spell_checker() -> Option<*mut AnyObject> {
    MainThreadMarker::new()?;
    let checker: *mut AnyObject = unsafe { msg_send![class!(NSSpellChecker), sharedSpellChecker] };
    (!checker.is_null()).then_some(checker)
}

fn spell_tag() -> isize {
    static TAG: OnceLock<isize> = OnceLock::new();
    *TAG.get_or_init(|| unsafe { msg_send![class!(NSSpellChecker), uniqueSpellDocumentTag] })
}

fn attributed(text: &str) -> Option<Retained<AnyObject>> {
    let string = ns(text);
    unsafe {
        let allocated: *mut AnyObject = msg_send![class!(NSAttributedString), alloc];
        let attributed: *mut AnyObject = msg_send![allocated, initWithString: &*string];
        Retained::from_raw(attributed)
    }
}

pub fn appkit_word_boundary(text: &str, from: usize, forward: bool) -> Option<usize> {
    let attributed = attributed(text)?;
    let length: usize = unsafe { msg_send![&*attributed, length] };
    let from = utf8_to_utf16(text, from).min(length);
    let stop: usize =
        unsafe { msg_send![&*attributed, nextWordFromIndex: from, forward: Bool::new(forward)] };
    utf16_range_to_utf8(text, stop.min(length), 0).map(|range| range.start)
}

pub fn appkit_word_around(text: &str, at: usize) -> Option<Range<usize>> {
    let attributed = attributed(text)?;
    let length: usize = unsafe { msg_send![&*attributed, length] };
    if length == 0 {
        return None;
    }
    let at = utf8_to_utf16(text, at).min(length - 1);
    let range: NSRange = unsafe { msg_send![&*attributed, doubleClickAtIndex: at] };
    utf16_range_to_utf8(text, range.location, range.length)
}

pub fn misspellings(text: &str) -> Vec<Range<usize>> {
    let Some(checker) = spell_checker() else {
        return Vec::new();
    };
    let string = ns(text);
    let total = utf8_to_utf16(text, text.len());
    let tag = spell_tag();
    let mut found = Vec::new();
    let mut start = 0usize;
    while start < total {
        let range: NSRange = unsafe {
            msg_send![
                checker,
                checkSpellingOfString: &*string,
                startingAt: start as isize,
                language: std::ptr::null_mut::<AnyObject>(),
                wrap: false,
                inSpellDocumentWithTag: tag,
                wordCount: std::ptr::null_mut::<isize>()
            ]
        };
        if range.location == NOT_FOUND || range.length == 0 || range.location < start {
            break;
        }
        if let Some(utf8) = utf16_range_to_utf8(text, range.location, range.length) {
            found.push(utf8);
        }
        start = range.location + range.length;
    }
    found
}

pub fn guesses(text: &str, word: Range<usize>) -> Vec<String> {
    let Some(checker) = spell_checker() else {
        return Vec::new();
    };
    if word.end > text.len()
        || !text.is_char_boundary(word.start)
        || !text.is_char_boundary(word.end)
    {
        return Vec::new();
    }
    let range = NSRange::new(
        utf8_to_utf16(text, word.start),
        utf8_to_utf16(text, word.end) - utf8_to_utf16(text, word.start),
    );
    let string = ns(text);
    let list: *mut AnyObject = unsafe {
        msg_send![
            checker,
            guessesForWordRange: range,
            inString: &*string,
            language: std::ptr::null_mut::<AnyObject>(),
            inSpellDocumentWithTag: spell_tag()
        ]
    };
    if list.is_null() {
        return Vec::new();
    }
    let count: usize = unsafe { msg_send![list, count] };
    (0..count.min(8))
        .filter_map(|index| unsafe {
            let item: *mut AnyObject = msg_send![list, objectAtIndex: index];
            string_of(item)
        })
        .collect()
}

fn key_gpui_view() -> Option<*mut AnyObject> {
    MainThreadMarker::new()?;
    let app: *mut AnyObject = unsafe { msg_send![class!(NSApplication), sharedApplication] };
    if app.is_null() {
        return None;
    }
    let window: *mut AnyObject = unsafe { msg_send![app, keyWindow] };
    if window.is_null() {
        return None;
    }
    let gpui_view = AnyClass::get(c"GPUIView")?;
    let responder: *mut AnyObject = unsafe { msg_send![window, firstResponder] };
    if !responder.is_null() {
        let is_view: bool = unsafe { msg_send![responder, isKindOfClass: gpui_view] };
        if is_view {
            return Some(responder);
        }
    }
    None
}

fn default_flag(key: &str, fallback: bool) -> bool {
    if MainThreadMarker::new().is_none() {
        return fallback;
    }
    unsafe {
        let defaults: *mut AnyObject = msg_send![class!(NSUserDefaults), standardUserDefaults];
        if defaults.is_null() {
            return fallback;
        }
        let value: *mut AnyObject = msg_send![defaults, objectForKey: &*ns(key)];
        if value.is_null() {
            fallback
        } else {
            msg_send![defaults, boolForKey: &*ns(key)]
        }
    }
}

pub fn substitution_defaults() -> Substitutions {
    Substitutions {
        quotes: default_flag("NSAutomaticQuoteSubstitutionEnabled", false),
        dashes: default_flag("NSAutomaticDashSubstitutionEnabled", false),
        replacement: false,
        smart_insert: default_flag("NSSmartInsertDeleteEnabled", true),
        links: false,
        data: false,
    }
}

pub fn text_replacements() -> Vec<(String, String)> {
    let Some(checker) = spell_checker() else {
        return Vec::new();
    };
    unsafe {
        let table: *mut AnyObject = msg_send![checker, userReplacementsDictionary];
        if table.is_null() {
            return Vec::new();
        }
        let keys: *mut AnyObject = msg_send![table, allKeys];
        if keys.is_null() {
            return Vec::new();
        }
        let count: usize = msg_send![keys, count];
        (0..count.min(4096))
            .filter_map(|index| {
                let key: *mut AnyObject = msg_send![keys, objectAtIndex: index];
                let value: *mut AnyObject = msg_send![table, objectForKey: key];
                Some((string_of(key)?, string_of(value)?))
            })
            .filter(|(from, _)| !from.is_empty())
            .collect()
    }
}

fn order_front_panel(selector: Sel) {
    let Some(checker) = spell_checker() else {
        return;
    };
    unsafe {
        let panel: *mut AnyObject = msg_send![checker, performSelector: selector];
        if !panel.is_null() {
            let _: () = msg_send![panel, orderFront: std::ptr::null_mut::<AnyObject>()];
        }
    }
}

pub struct MacTextServices {
    coordinator: Arc<AppCoordinator>,
}

impl MacTextServices {
    pub fn new(coordinator: Arc<AppCoordinator>) -> Self {
        MacTextServices { coordinator }
    }
}

impl TextFieldServices for MacTextServices {
    fn show_menu(
        &self,
        items: Vec<NativeMenuItem>,
    ) -> Option<futures::channel::oneshot::Receiver<Option<String>>> {
        Some(self.coordinator.native_menu(items))
    }

    fn can_paste(&self) -> bool {
        if MainThreadMarker::new().is_none() {
            return true;
        }
        responder::pasteboard_has_text()
    }

    fn pasteboard_text(&self) -> Option<String> {
        MainThreadMarker::new()?;
        super::remote_paste::board_text(super::remote_paste::general_pasteboard())
    }

    fn misspelled_ranges(&self, text: &str) -> Vec<Range<usize>> {
        misspellings(text)
    }

    fn word_boundary(&self, text: &str, from: usize, forward: bool) -> Option<usize> {
        appkit_word_boundary(text, from, forward)
    }

    fn word_around(&self, text: &str, at: usize) -> Option<Range<usize>> {
        appkit_word_around(text, at)
    }

    fn guesses(&self, text: &str, word: Range<usize>) -> Vec<String> {
        guesses(text, word)
    }

    fn ignore_word(&self, word: &str) {
        if let Some(checker) = spell_checker() {
            let _: () = unsafe {
                msg_send![checker, ignoreWord: &*ns(word), inSpellDocumentWithTag: spell_tag()]
            };
        }
    }

    fn learn_word(&self, word: &str) {
        if let Some(checker) = spell_checker() {
            let _: () = unsafe { msg_send![checker, learnWord: &*ns(word)] };
        }
    }

    fn look_up(&self, request: LookUp) {
        let Some(view) = key_gpui_view() else {
            return;
        };
        unsafe {
            let font: *mut AnyObject =
                msg_send![class!(NSFont), systemFontOfSize: f64::from(request.font_size)];
            let attributes: *mut AnyObject = msg_send![
                class!(NSDictionary),
                dictionaryWithObject: font,
                forKey: &*ns("NSFont")
            ];
            let allocated: *mut AnyObject = msg_send![class!(NSAttributedString), alloc];
            let made: *mut AnyObject = msg_send![
                allocated,
                initWithString: &*ns(&request.text),
                attributes: attributes
            ];
            let Some(text) = Retained::from_raw(made) else {
                return;
            };
            let flipped: bool = msg_send![view, isFlipped];
            let bounds: objc2_foundation::NSRect = msg_send![view, bounds];
            let x = f64::from(f32::from(request.baseline_origin.x));
            let y = f64::from(f32::from(request.baseline_origin.y));
            let point = NSPoint::new(x, if flipped { y } else { bounds.size.height - y });
            let _: () = msg_send![view, showDefinitionForAttributedString: &*text, atPoint: point];
        }
    }

    fn search_web(&self, text: &str) {
        if MainThreadMarker::new().is_none() || text.trim().is_empty() {
            return;
        }
        unsafe {
            let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithUniqueName];
            if board.is_null() {
                return;
            }
            let _: isize = msg_send![board, clearContents];
            let _: bool = msg_send![board, setString: &*ns(text), forType: &*ns(PLAIN_TEXT)];
            let service = ns(SEARCH_SERVICE);
            let performed = NSPerformService(
                Retained::as_ptr(&service).cast::<AnyObject>().cast_mut(),
                board,
            );
            if !performed.as_bool() {
                log::debug!("the Search With Google service didn't run");
            }
        }
    }

    fn speak(&self, text: &str) {
        if MainThreadMarker::new().is_none() {
            return;
        }
        SPEECH.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot.is_none() {
                let created: Option<Retained<AnyObject>> = unsafe {
                    let allocated: *mut AnyObject = msg_send![class!(NSSpeechSynthesizer), alloc];
                    let made: *mut AnyObject =
                        msg_send![allocated, initWithVoice: std::ptr::null_mut::<AnyObject>()];
                    Retained::from_raw(made)
                };
                *slot = created;
            }
            if let Some(synth) = slot.as_ref() {
                let _: bool = unsafe { msg_send![&**synth, startSpeakingString: &*ns(text)] };
            }
        });
    }

    fn stop_speaking(&self) {
        SPEECH.with(|slot| {
            if let Some(synth) = slot.borrow().as_ref() {
                let _: () = unsafe { msg_send![&**synth, stopSpeaking] };
            }
        });
    }

    fn is_speaking(&self) -> bool {
        SPEECH.with(|slot| {
            slot.borrow()
                .as_ref()
                .is_some_and(|synth| unsafe { msg_send![&**synth, isSpeaking] })
        })
    }

    fn substitution_defaults(&self) -> Substitutions {
        substitution_defaults()
    }

    fn text_replacements(&self) -> Vec<(String, String)> {
        text_replacements()
    }

    fn show_spelling_panel(&self) {
        order_front_panel(sel!(spellingPanel));
    }

    fn update_spelling_panel(&self, word: &str) {
        if let Some(checker) = spell_checker() {
            let _: () =
                unsafe { msg_send![checker, updateSpellingPanelWithMisspelledWord: &*ns(word)] };
        }
    }

    fn show_substitutions_panel(&self) {
        order_front_panel(sel!(substitutionsPanel));
    }

    fn share(&self, text: &str, anchor: gpui::Bounds<gpui::Pixels>) {
        let Some(view) = key_gpui_view() else {
            return;
        };
        unsafe {
            let items: *mut AnyObject = msg_send![class!(NSArray), arrayWithObject: &*ns(text)];
            let allocated: *mut AnyObject = msg_send![class!(NSSharingServicePicker), alloc];
            let made: *mut AnyObject = msg_send![allocated, initWithItems: items];
            let Some(picker) = Retained::from_raw(made) else {
                return;
            };
            let flipped: bool = msg_send![view, isFlipped];
            let bounds: objc2_foundation::NSRect = msg_send![view, bounds];
            let x = f64::from(f32::from(anchor.origin.x));
            let top = f64::from(f32::from(anchor.origin.y));
            let height = f64::from(f32::from(anchor.size.height));
            let width = f64::from(f32::from(anchor.size.width)).max(1.0);
            let y = if flipped {
                top
            } else {
                bounds.size.height - top - height
            };
            let rect = objc2_foundation::NSRect::new(
                NSPoint::new(x, y),
                objc2_foundation::NSSize::new(width, height),
            );
            let min_y_edge: usize = if flipped { 3 } else { 1 };
            let _: () = msg_send![
                &*picker,
                showRelativeToRect: rect,
                ofView: view,
                preferredEdge: min_y_edge
            ];
        }
    }

    fn set_secure_input(&self, on: bool) {
        let status = unsafe {
            if on {
                EnableSecureEventInput()
            } else {
                DisableSecureEventInput()
            }
        };
        if status != 0 {
            log::debug!("secure event input {on} failed: {status}");
        }
    }
}

#[cfg(test)]
mod word_tests {
    use super::*;

    fn utf16_stops(text: &str, forward: bool) -> Vec<usize> {
        let mut at = if forward { 0 } else { text.len() };
        let mut stops = Vec::new();
        while let Some(next) = appkit_word_boundary(text, at, forward) {
            if next == at {
                break;
            }
            stops.push(utf8_to_utf16(text, next));
            at = next;
        }
        stops
    }

    #[test]
    fn word_stops_are_ns_text_views_for_every_script() {
        let measured: &[(&str, &[usize], &[usize])] = &[
            (
                "\u{6211}\u{559C}\u{6B22}\u{6D4F}\u{89C8}\u{5668}",
                &[5, 3, 1, 0],
                &[1, 3, 5, 6],
            ),
            (
                "\u{4ECA}\u{65E5}\u{306F}\u{3044}\u{3044}\u{5929}\u{6C17}\u{3067}\u{3059}",
                &[7, 5, 3, 2, 0],
                &[2, 3, 5, 7, 9],
            ),
            (
                "\u{C624}\u{B298}\u{C740} \u{B0A0}\u{C528}\u{AC00} \u{C88B}\u{B2E4}",
                &[8, 4, 0],
                &[3, 7, 10],
            ),
            (
                "\u{0E20}\u{0E32}\u{0E29}\u{0E32}\u{0E44}\u{0E17}\u{0E22}\u{0E07}\u{0E48}\u{0E32}\u{0E22}\u{0E19}\u{0E34}\u{0E14}\u{0E40}\u{0E14}\u{0E35}\u{0E22}\u{0E27}",
                &[14, 11, 7, 4, 0],
                &[4, 7, 11, 14, 19],
            ),
            ("hello \u{4E16}\u{754C} world", &[9, 6, 0], &[5, 8, 14]),
            ("https://example.com/path", &[20, 8, 0], &[5, 19, 24]),
            ("see foo.bar", &[4, 0], &[3, 11]),
            ("key:value", &[4, 0], &[3, 9]),
        ];
        for (text, back, forward) in measured {
            assert_eq!(utf16_stops(text, false), *back, "backward through {text:?}");
            assert_eq!(
                utf16_stops(text, true),
                *forward,
                "forward through {text:?}"
            );
        }
    }

    #[test]
    fn double_click_takes_appkit_s_word() {
        assert_eq!(appkit_word_around("example.com", 7), Some(0..11));
        assert_eq!(appkit_word_around("hello brave world", 8), Some(6..11));
        assert_eq!(appkit_word_around("", 0), None);
        let text = "\u{6211}\u{559C}\u{6B22}\u{6D4F}\u{89C8}\u{5668}";
        let word = appkit_word_around(text, 9).expect("a word");
        assert_eq!(&text[word], "\u{6D4F}\u{89C8}");
    }
}

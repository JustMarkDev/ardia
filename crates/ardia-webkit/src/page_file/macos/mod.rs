use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::time::Duration;

use ardia_state::TabId;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{class, msg_send, sel};
use objc2_foundation::{NSData, NSError, NSRect, NSString, NSURL};
use objc2_web_kit::WKWebView;

use crate::page;
use crate::page_file::InspectorPanel;

mod writer;
#[cfg(any(test, feature = "test-hooks"))]
pub use writer::write_file_in_background;

const SELECT_AFTER_SHOWING: Duration = Duration::from_millis(500);

fn background() -> bool {
    std::env::var("ARDIA_BACKGROUND").is_ok_and(|v| !v.is_empty() && v != "0")
}

fn responds(object: &AnyObject, selector: Sel) -> bool {
    unsafe { msg_send![object, respondsToSelector: selector] }
}

pub fn print_web(web: &WKWebView) -> bool {
    if background() {
        log::info!("[webkit] print panel (background mode, not shown)");
        return true;
    }
    unsafe {
        let info: Retained<AnyObject> = msg_send![class!(NSPrintInfo), sharedPrintInfo];
        let operation: Option<Retained<AnyObject>> =
            msg_send![web, printOperationWithPrintInfo: &*info];
        let Some(operation) = operation else {
            log::info!("[webkit] the page has nothing to print yet");
            return false;
        };
        let view: Option<Retained<AnyObject>> = msg_send![&*operation, view];
        let bounds: NSRect = msg_send![web, bounds];
        if let Some(view) = view {
            let _: () = msg_send![&*view, setFrame: bounds];
        }
        let window: Option<Retained<AnyObject>> = msg_send![web, window];
        match window {
            Some(window) => {
                let _: () = msg_send![
                    &*operation,
                    runOperationModalForWindow: &*window,
                    delegate: Option::<&AnyObject>::None,
                    didRunSelector: Option::<Sel>::None,
                    contextInfo: std::ptr::null_mut::<c_void>()
                ];
            }
            None => {
                let _: bool = msg_send![&*operation, runOperation];
            }
        }
    }
    true
}

pub fn print(tab: &TabId) -> bool {
    page::web_of(tab).is_some_and(|web| print_web(&web))
}

#[derive(Clone, Copy)]
enum Verb {
    Show,
    Close,
    ShowConsole,
    ToggleElementSelection,
}

fn inspector_of(tab: &TabId) -> Option<Retained<AnyObject>> {
    let web = page::web_of(tab)?;
    if !responds(&web, sel!(_inspector)) {
        return None;
    }
    unsafe { msg_send![&*web, _inspector] }
}

fn is_visible(inspector: &AnyObject) -> bool {
    responds(inspector, sel!(isVisible)) && unsafe { msg_send![inspector, isVisible] }
}

fn is_selecting(inspector: &AnyObject) -> bool {
    responds(inspector, sel!(isElementSelectionActive))
        && unsafe { msg_send![inspector, isElementSelectionActive] }
}

fn send(inspector: &AnyObject, verb: Verb) {
    let selector = match verb {
        Verb::Show => sel!(show),
        Verb::Close => sel!(close),
        Verb::ShowConsole => sel!(showConsole),
        Verb::ToggleElementSelection => sel!(toggleElementSelection),
    };
    if !responds(inspector, selector) {
        return;
    }
    unsafe {
        match verb {
            Verb::Show => msg_send![inspector, show],
            Verb::Close => msg_send![inspector, close],
            Verb::ShowConsole => msg_send![inspector, showConsole],
            Verb::ToggleElementSelection => msg_send![inspector, toggleElementSelection],
        }
    }
}

fn select_element(tab: &TabId) {
    if let Some(inspector) = inspector_of(tab)
        && is_visible(&inspector)
        && !is_selecting(&inspector)
    {
        send(&inspector, Verb::ToggleElementSelection);
    }
}

pub fn show_inspector(tab: &TabId, panel: InspectorPanel) -> bool {
    let Some(web) = page::web_of(tab) else {
        return false;
    };
    unsafe {
        let preferences = web.configuration().preferences();
        if responds(&preferences, sel!(_setDeveloperExtrasEnabled:)) {
            let _: () = msg_send![&*preferences, _setDeveloperExtrasEnabled: true];
        }
    }
    let Some(inspector) = inspector_of(tab) else {
        log::info!("[webkit] Web Inspector isn't available");
        return false;
    };
    let visible = is_visible(&inspector);
    let closing = panel == InspectorPanel::Toggle && visible;
    if !closing {
        crate::telemetry::note_webkit_count("devTools");
    }
    if background() {
        log::info!("[webkit] Web Inspector (background mode, not shown): {panel:?}");
        return true;
    }
    match panel {
        _ if closing => send(&inspector, Verb::Close),
        InspectorPanel::Console => send(&inspector, Verb::ShowConsole),
        InspectorPanel::Inspect => {
            send(&inspector, Verb::Show);
            if visible {
                select_element(tab);
            } else {
                let tab = tab.clone();
                crate::counted::main_queue::later_under(
                    crate::counted::token(),
                    SELECT_AFTER_SHOWING,
                    move || select_element(&tab),
                );
            }
        }
        InspectorPanel::Show | InspectorPanel::Toggle => send(&inspector, Verb::Show),
    }
    true
}

pub fn web_archive(tab: &TabId, done: Box<dyn FnOnce(Option<Vec<u8>>)>) -> bool {
    let Some(web) = page::web_of(tab) else {
        return false;
    };
    let done = RefCell::new(Some(done));
    let carried = crate::counted::carried();
    let block = RcBlock::new(move |data: *mut NSData, _error: *mut NSError| {
        let _counting = carried.enter();
        let bytes = unsafe { data.as_ref() }.map(|data| data.to_vec());
        if let Some(done) = done.borrow_mut().take() {
            done(bytes);
        }
    });
    unsafe {
        let _: () = msg_send![&*web, createWebArchiveDataWithCompletionHandler: &*block];
    }
    true
}

pub fn save(
    tab: &TabId,
    folder: PathBuf,
    name: String,
    bytes: Vec<u8>,
    source: Option<String>,
    saved: Box<dyn FnOnce(bool) + Send>,
) {
    if background() {
        log::info!("[webkit] save panel (background mode, not shown): {name}");
        writer::write_file_in_background(bytes, folder.join(&name), false, source, saved);
        return;
    }
    let window: Option<Retained<AnyObject>> =
        page::web_of(tab).and_then(|web| unsafe { msg_send![&*web, window] });
    let Some(window) = window else {
        log::info!("[webkit] the page left its window before it could be saved");
        saved(false);
        return;
    };
    unsafe {
        let panel: Retained<AnyObject> = msg_send![class!(NSSavePanel), savePanel];
        let directory = NSURL::fileURLWithPath(&NSString::from_str(&folder.to_string_lossy()));
        let _: () = msg_send![&*panel, setDirectoryURL: &*directory];
        let _: () = msg_send![&*panel, setNameFieldStringValue: &*NSString::from_str(&name)];
        let _: () = msg_send![&*panel, setCanCreateDirectories: true];
        let keep = panel.clone();
        let pending = RefCell::new(Some((bytes, source, saved)));
        let carried = crate::counted::carried();
        let block = RcBlock::new(move |response: isize| {
            let _counting = carried.enter();
            let Some((bytes, source, saved)) = pending.borrow_mut().take() else {
                return;
            };
            if response != 1 {
                return;
            }
            let url: Option<Retained<NSURL>> = msg_send![&*keep, URL];
            let target = url
                .and_then(|url| url.path())
                .map(|p| PathBuf::from(p.to_string()));
            let Some(target) = target else {
                saved(false);
                return;
            };
            writer::write_file_in_background(bytes, target, true, source, saved);
        });
        let _: () = msg_send![
            &*panel,
            beginSheetModalForWindow: &*window,
            completionHandler: &*block
        ];
    }
}

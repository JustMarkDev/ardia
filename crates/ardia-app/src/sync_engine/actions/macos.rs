use std::path::PathBuf;
use std::sync::mpsc;

use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use crate::sync_engine::actions::{
    ActionContext, CHOOSE_MESSAGE, CHOOSE_PROMPT, CONCEALED_TYPE, PANEL_WAIT,
};
use crate::sync_engine::{SyncEngine, owner_check, recovery_kit};

pub(crate) fn confirm_disclosure(_engine: &ActionContext, reason: &str) -> bool {
    owner_check::confirm(reason)
}

fn ns(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}

fn file_url(path: &str) -> Option<Retained<AnyObject>> {
    let class = AnyClass::get(c"NSURL")?;
    unsafe { msg_send![class, fileURLWithPath: &*ns(path)] }
}

fn path_of(url: *mut AnyObject) -> Option<String> {
    if url.is_null() {
        return None;
    }
    let path: Option<Retained<NSString>> = unsafe { msg_send![url, path] };
    path.map(|p| p.to_string())
}

fn array(items: &[*const AnyObject]) -> Option<Retained<AnyObject>> {
    let class = AnyClass::get(c"NSArray")?;
    unsafe { msg_send![class, arrayWithObjects: items.as_ptr(), count: items.len()] }
}

fn panel_answer(
    engine: &SyncEngine,
    start: impl FnOnce(mpsc::SyncSender<Option<String>>) + Send + 'static,
) -> Option<String> {
    if owner_check::background() {
        log::info!("[sync] a file panel was asked for in a hidden instance; not showing it");
        return None;
    }
    let (sender, receiver) = mpsc::sync_channel(1);
    engine
        .host()
        .on_main(crate::sync_engine::host::MAIN_TIMEOUT, move |_| {
            start(sender)
        })?;
    receiver.recv_timeout(PANEL_WAIT).ok().flatten()
}

pub fn choose_folder(engine: &SyncEngine, current: Option<String>) -> Option<String> {
    pick_folder(engine, current, CHOOSE_PROMPT, Some(CHOOSE_MESSAGE))
}

pub fn pick_folder(
    engine: &SyncEngine,
    current: Option<String>,
    prompt: &'static str,
    message: Option<&'static str>,
) -> Option<String> {
    panel_answer(engine, move |sender| {
        let Some(class) = AnyClass::get(c"NSOpenPanel") else {
            let _ = sender.send(None);
            return;
        };
        unsafe {
            let panel: Option<Retained<AnyObject>> = msg_send![class, openPanel];
            let Some(panel) = panel else {
                let _ = sender.send(None);
                return;
            };
            let _: () = msg_send![&*panel, setCanChooseFiles: Bool::NO];
            let _: () = msg_send![&*panel, setCanChooseDirectories: Bool::YES];
            let _: () = msg_send![&*panel, setCanCreateDirectories: Bool::YES];
            let _: () = msg_send![&*panel, setAllowsMultipleSelection: Bool::NO];
            let _: () = msg_send![&*panel, setPrompt: &*ns(prompt)];
            if let Some(message) = message {
                let _: () = msg_send![&*panel, setMessage: &*ns(message)];
            }
            if let Some(url) = current.as_deref().and_then(file_url) {
                let _: () = msg_send![&*panel, setDirectoryURL: &*url];
            }
            let shown = panel.clone();
            let block = RcBlock::new(move |response: isize| {
                let url: *mut AnyObject = if response == 1 {
                    msg_send![&*shown, URL]
                } else {
                    std::ptr::null_mut()
                };
                let _ = sender.send(path_of(url));
            });
            let _: () = msg_send![&*panel, beginWithCompletionHandler: &*block];
        }
    })
}

pub fn save_panel(
    engine: &SyncEngine,
    name: &'static str,
    text: bool,
) -> Result<Option<PathBuf>, String> {
    Ok(panel_answer(engine, move |sender| {
        let Some(class) = AnyClass::get(c"NSSavePanel") else {
            let _ = sender.send(None);
            return;
        };
        unsafe {
            let panel: Option<Retained<AnyObject>> = msg_send![class, savePanel];
            let Some(panel) = panel else {
                let _ = sender.send(None);
                return;
            };
            let _: () = msg_send![&*panel, setNameFieldStringValue: &*ns(name)];
            if let Some(types) = AnyClass::get(c"UTType") {
                let kind: Option<Retained<AnyObject>> = msg_send![types, typeWithIdentifier: &*ns(if text { "public.plain-text" } else { "com.adobe.pdf" })];
                if let Some(list) = kind.as_ref().and_then(|k| array(&[Retained::as_ptr(k)])) {
                    let _: () = msg_send![&*panel, setAllowedContentTypes: &*list];
                }
            }
            let _: () = msg_send![&*panel, setCanCreateDirectories: Bool::YES];
            let shown = panel.clone();
            let block = RcBlock::new(move |response: isize| {
                let url: *mut AnyObject = if response == 1 {
                    msg_send![&*shown, URL]
                } else {
                    std::ptr::null_mut()
                };
                let _ = sender.send(path_of(url));
            });
            let _: () = msg_send![&*panel, beginWithCompletionHandler: &*block];
        }
    })
    .map(PathBuf::from))
}

fn pasteboard() -> Option<Retained<AnyObject>> {
    let class = AnyClass::get(c"NSPasteboard")?;
    unsafe { msg_send![class, generalPasteboard] }
}

pub fn copy_concealed(engine: &SyncEngine, text: &str) -> bool {
    let text = text.to_owned();
    engine
        .host()
        .on_main(crate::sync_engine::host::MAIN_TIMEOUT, move |_| {
            let Some(board) = pasteboard() else {
                return false;
            };
            let string_type = ns("public.utf8-plain-text");
            let concealed = ns(CONCEALED_TYPE);
            let Some(types) = array(&[
                Retained::as_ptr(&string_type).cast(),
                Retained::as_ptr(&concealed).cast(),
            ]) else {
                return false;
            };
            unsafe {
                let _: isize = msg_send![&*board, clearContents];
                let _: isize =
                    msg_send![&*board, declareTypes: &*types, owner: std::ptr::null::<AnyObject>()];
                let set: bool = msg_send![&*board, setString: &*ns(&text), forType: &*string_type];
                let _: bool = msg_send![&*board, setString: &*ns(""), forType: &*concealed];
                set
            }
        })
        .unwrap_or(false)
}

pub fn copy_file(engine: &SyncEngine, mut kit: recovery_kit::TempKit) -> bool {
    engine
        .host()
        .on_main(crate::sync_engine::host::MAIN_TIMEOUT, move |_| {
            let Some(path) = kit.path().map(|p| p.to_string_lossy().into_owned()) else {
                return false;
            };
            let (Some(board), Some(url)) = (pasteboard(), file_url(&path)) else {
                return false;
            };
            let Some(items) = array(&[Retained::as_ptr(&url)]) else {
                return false;
            };
            let ok: bool = unsafe {
                let _: isize = msg_send![&*board, clearContents];
                msg_send![&*board, writeObjects: &*items]
            };
            if ok {
                kit.keep();
            }
            ok
        })
        .unwrap_or(false)
}

pub fn share_file(engine: &SyncEngine, mut kit: recovery_kit::TempKit) -> bool {
    if owner_check::background() {
        log::info!("[sync] sharing the recovery kit in a hidden instance; not showing the picker");
        return false;
    }
    engine
        .host()
        .on_main(crate::sync_engine::host::MAIN_TIMEOUT, move |_| unsafe {
            let Some(path) = kit.path().map(|p| p.to_string_lossy().into_owned()) else {
                return false;
            };
            let Some(app_class) = AnyClass::get(c"NSApplication") else { return false };
            let app: *mut AnyObject = msg_send![app_class, sharedApplication];
            if app.is_null() {
                return false;
            }
            let window: *mut AnyObject = msg_send![app, keyWindow];
            if window.is_null() {
                return false;
            }
            let view: *mut AnyObject = msg_send![window, contentView];
            let Some(url) = file_url(&path) else { return false };
            let Some(items) = array(&[Retained::as_ptr(&url)]) else { return false };
            let Some(picker_class) = AnyClass::get(c"NSSharingServicePicker") else { return false };
            let allocated: *mut AnyObject = msg_send![picker_class, alloc];
            let picker: Option<Retained<AnyObject>> = Retained::from_raw(msg_send![allocated, initWithItems: &*items]);
            let Some(picker) = picker else { return false };
            let mouse: NSPoint = msg_send![window, mouseLocationOutsideOfEventStream];
            let point: NSPoint = msg_send![view, convertPoint: mouse, fromView: std::ptr::null::<AnyObject>()];
            const MIN_Y: usize = 1;
            let _: () = msg_send![&*picker, showRelativeToRect: NSRect::new(point, NSSize::new(0.0, 0.0)), ofView: view, preferredEdge: MIN_Y];
            kit.keep();
            true
        })
        .unwrap_or(false)
}

pub fn reveal(path: &str) {
    if let Err(problem) =
        ardia_engine::macos::platform::reveal_in_finder(&[std::path::PathBuf::from(path)])
    {
        log::warn!("couldn't show {path} in Finder: {problem}");
    }
}

pub fn open_url(url: &str) {
    let (Some(workspace_class), Some(url_class)) =
        (AnyClass::get(c"NSWorkspace"), AnyClass::get(c"NSURL"))
    else {
        return;
    };
    unsafe {
        let workspace: *mut AnyObject = msg_send![workspace_class, sharedWorkspace];
        let target: Option<Retained<AnyObject>> = msg_send![url_class, URLWithString: &*ns(url)];
        if let (false, Some(target)) = (workspace.is_null(), target) {
            let _: bool = msg_send![workspace, openURL: &*target];
        }
    }
}

pub fn backing_scale() -> f64 {
    let Some(class) = AnyClass::get(c"NSScreen") else {
        return 2.0;
    };
    unsafe {
        let screen: *mut AnyObject = msg_send![class, mainScreen];
        if screen.is_null() {
            return 2.0;
        }
        let scale: f64 = msg_send![screen, backingScaleFactor];
        if scale > 0.0 { scale } else { 2.0 }
    }
}

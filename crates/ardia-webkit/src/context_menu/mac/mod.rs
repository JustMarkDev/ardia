use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use block2::RcBlock;
use objc2::Message;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, class, define_class, msg_send, sel};
use objc2_app_kit::{NSControlStateValueOff, NSControlStateValueOn, NSMenu, NSMenuItem};
use objc2_foundation::{NSData, NSError, NSString};
use objc2_web_kit::{WKContentWorld, WKFrameInfo, WKWebView};
use serde_json::{Value, json};

use super::{
    Act, Entry, MenuCommand, OpenMode, PageAction, Target, VideoFrameFailure, build,
    finish_video_frame_capture, finish_video_frame_save, frame_file_name, media_script,
    opens_from_page, pick_label, png_of_data_url, test_file, titles,
};
use crate::answer::Answer;

mod hit_test;

use hit_test::{target_of, value};

const NATIVE_PREFIX: &str = "WKMenuItemIdentifier";
const SHIFT_KEY: usize = 1 << 17;
const OPTION_KEY: usize = 1 << 19;
const COMMAND_KEY: usize = 1 << 20;

pub(crate) type Emit = Rc<dyn Fn(MenuCommand)>;
type Reply = Answer<Option<Retained<NSMenu>>>;

pub struct ActionIvars {
    run: Box<dyn Fn()>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaGpuiWebKitMenuAction"]
    #[ivars = ActionIvars]
    pub struct MenuAction;

    unsafe impl NSObjectProtocol for MenuAction {}

    impl MenuAction {
        #[unsafe(method(activate:))]
        fn activate(&self, _sender: Option<&AnyObject>) {
            (self.ivars().run)();
        }
    }
);

impl MenuAction {
    fn make(mtm: MainThreadMarker, run: Box<dyn Fn()>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ActionIvars { run });
        unsafe { msg_send![super(this), init] }
    }
}

struct Ctx {
    mtm: MainThreadMarker,
    emit: Emit,
    web: Weak<WKWebView>,
    frame: Option<Retained<WKFrameInfo>>,
    page: Option<String>,
    media: String,
    media_point: (f64, f64),
}

fn native_id(item: &NSMenuItem) -> Option<String> {
    let id: Option<Retained<NSString>> = unsafe { msg_send![item, identifier] };
    id?.to_string()
        .strip_prefix(NATIVE_PREFIX)
        .map(str::to_owned)
}

fn take_natives(menu: &NSMenu) -> HashMap<String, Retained<NSMenuItem>> {
    let found = menu
        .itemArray()
        .iter()
        .filter_map(|item| Some((native_id(&item)?, item)))
        .collect();
    menu.removeAllItems();
    found
}

fn background() -> bool {
    std::env::var("ARDIA_BACKGROUND").is_ok_and(|v| !v.is_empty() && v != "0")
}

fn held_open_mode() -> OpenMode {
    let flags: usize = unsafe {
        let app: Option<Retained<AnyObject>> = msg_send![class!(NSApplication), sharedApplication];
        let event: Option<Retained<AnyObject>> = app.and_then(|app| msg_send![&*app, currentEvent]);
        event.map_or(0, |event| msg_send![&*event, modifierFlags])
    };
    crate::host::current().map_or(OpenMode::Foreground, |host| {
        host.selection_open_mode(
            flags & COMMAND_KEY != 0,
            flags & SHIFT_KEY != 0,
            flags & OPTION_KEY != 0,
        )
    })
}

fn general_pasteboard() -> Option<Retained<AnyObject>> {
    unsafe { msg_send![class!(NSPasteboard), generalPasteboard] }
}

fn pasteable() -> bool {
    let Some(board) = general_pasteboard() else {
        return false;
    };
    let kinds: Vec<Retained<NSString>> = [
        "public.utf8-plain-text",
        "public.rtf",
        "public.html",
        "public.url",
        "public.file-url",
        "public.tiff",
        "public.png",
    ]
    .iter()
    .map(|kind| NSString::from_str(kind))
    .collect();
    let refs: Vec<&NSString> = kinds.iter().map(|k| &**k).collect();
    let list = objc2_foundation::NSArray::from_slice(&refs);
    let found: Option<Retained<NSString>> =
        unsafe { msg_send![&*board, availableTypeFromArray: &*list] };
    found.is_some()
}

fn copy_address(url: &str) {
    let Some(copy) = crate::link_menu::link_copy(url) else {
        return;
    };
    if crate::link_menu::mac::write_text(&copy.url) {
        crate::link_menu::note_copied(&copy);
    }
}

fn write_png(bytes: &[u8]) {
    let Some(board) = general_pasteboard() else {
        return;
    };
    let data = NSData::with_bytes(bytes);
    let kind = NSString::from_str("public.png");
    unsafe {
        let _: isize = msg_send![&*board, clearContents];
        let _: bool = msg_send![&*board, setData: &*data, forType: &*kind];
    }
}

fn run_media(ctx: &Ctx, body: &str, done: impl Fn(Option<Retained<AnyObject>>) + 'static) {
    let Some(web) = ctx.web.load() else {
        return done(None);
    };
    let script = NSString::from_str(&media_script(ctx.media_point, &ctx.media, body));
    let world = unsafe { WKContentWorld::defaultClientWorld(ctx.mtm) };
    let carried = crate::counted::carried();
    let block = RcBlock::new(move |result: *mut AnyObject, _error: *mut NSError| {
        let _counting = carried.enter();
        done(unsafe { Retained::retain(result) });
    });
    unsafe {
        web.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
            &script,
            None,
            ctx.frame.as_deref(),
            &world,
            Some(&block),
        );
    }
}

fn captured_data_url(value: Option<Retained<AnyObject>>) -> Option<String> {
    value
        .and_then(|v| v.downcast::<NSString>().ok())
        .map(|v| v.to_string())
}

fn save_frame(
    web: Option<Retained<WKWebView>>,
    name: &str,
    bytes: &[u8],
    page: Option<&str>,
    emit: Emit,
) {
    if background() {
        log::info!(
            "[webkit] save panel (background mode, not shown): {name}, {} bytes",
            bytes.len()
        );
        return;
    }
    let Some(web) = web else {
        return;
    };
    let window: Option<Retained<AnyObject>> = unsafe { msg_send![&*web, window] };
    let Some(window) = window else {
        return;
    };
    let private = unsafe {
        let configuration: Retained<AnyObject> = msg_send![&*web, configuration];
        let store: Retained<AnyObject> = msg_send![&*configuration, websiteDataStore];
        let persistent: bool = msg_send![&*store, isPersistent];
        !persistent
    };
    let source = page.unwrap_or_default().to_owned();
    let data = NSData::with_bytes(bytes);
    unsafe {
        let panel: Retained<AnyObject> = msg_send![class!(NSSavePanel), savePanel];
        let _: () = msg_send![&*panel, setNameFieldStringValue: &*NSString::from_str(name)];
        if let Some(png) = objc2_uniform_type_identifiers::UTType::typeWithIdentifier(
            &NSString::from_str("public.png"),
        ) {
            let types = objc2_foundation::NSArray::from_retained_slice(&[png]);
            let _: () = msg_send![&*panel, setAllowedContentTypes: &*types];
        }
        let keep = panel.clone();
        let sheet_window = window.clone();
        let carried = crate::counted::carried();
        let block = RcBlock::new(move |response: isize| {
            let _counting = carried.enter();
            let target = if response == 1 {
                let url: Option<Retained<objc2_foundation::NSURL>> = msg_send![&*keep, URL];
                url
            } else {
                None
            };
            finish_video_frame_save(
                target,
                |url| {
                    let mut error: *mut NSError = std::ptr::null_mut();
                    let written: bool = msg_send![
                        &*data,
                        writeToURL: &**url,
                        options: 1usize,
                        error: std::ptr::addr_of_mut!(error)
                    ];
                    if written {
                        Ok(())
                    } else {
                        Err(Retained::retain(error))
                    }
                },
                |url| {
                    if let Some(path) = url.path() {
                        crate::downloads::mark_downloaded(
                            std::path::Path::new(&path.to_string()),
                            &source,
                            None,
                            private,
                        );
                    }
                },
                |error| {
                    if let Some(error) = error {
                        let _: bool = msg_send![&*sheet_window, presentError: &*error];
                    } else {
                        emit(MenuCommand::VideoFrameSaveFailed(
                            VideoFrameFailure::WriteFailed,
                        ));
                    }
                },
            );
        });
        let _: () = msg_send![
            &*panel,
            beginSheetModalForWindow: &*window,
            completionHandler: &*block
        ];
    }
}
fn page_action(ctx: &Ctx, action: PageAction) {
    match action {
        PageAction::ToggleLoop => run_media(ctx, super::TOGGLE_LOOP, |_| {}),
        PageAction::ToggleControls => run_media(ctx, super::TOGGLE_CONTROLS, |_| {}),
        PageAction::CopyVideoFrame => run_media(ctx, super::FRAME_CAPTURE, |value| {
            let url = captured_data_url(value);
            if let Some(bytes) = url.as_deref().and_then(png_of_data_url) {
                write_png(&bytes);
            }
        }),
        PageAction::SaveVideoFrame => {
            let web = ctx.web.clone();
            let page = ctx.page.clone();
            let emit = Rc::clone(&ctx.emit);
            let name = frame_file_name(&ctx.media);
            run_media(ctx, super::FRAME_CAPTURE, move |value| {
                let url = captured_data_url(value);
                finish_video_frame_capture(
                    url.as_deref(),
                    |bytes| {
                        save_frame(web.load(), &name, &bytes, page.as_deref(), Rc::clone(&emit));
                    },
                    || {
                        emit(MenuCommand::VideoFrameSaveFailed(
                            VideoFrameFailure::Unavailable,
                        ));
                    },
                );
            })
        }
        PageAction::Print => {
            if let Some(web) = ctx.web.load() {
                crate::page_file::print_web(&web);
            }
        }
    }
}

fn run_of(ctx: &Rc<Ctx>, act: &Act) -> Box<dyn Fn()> {
    let ctx = Rc::clone(ctx);
    match act.clone() {
        Act::Command(command) => Box::new(move || {
            if let MenuCommand::Open { url, .. } = &command
                && !opens_from_page(url, ctx.page.as_deref())
            {
                return;
            }
            (ctx.emit)(command.clone());
        }),
        Act::Search { text, engine } => Box::new(move || {
            (ctx.emit)(MenuCommand::Search {
                text: text.clone(),
                engine: engine.clone(),
                mode: held_open_mode(),
            });
        }),
        Act::CopyAddress(url) => Box::new(move || {
            ardia_telemetry::counts::count("webkit_context_menu_items_used");
            copy_address(&url);
        }),
        Act::Page(action) => Box::new(move || {
            ardia_telemetry::counts::count("webkit_context_menu_items_used");
            page_action(&ctx, action);
        }),
        Act::Nothing => Box::new(|| {}),
    }
}

fn titled(mtm: MainThreadMarker, title: &str) -> Retained<NSMenuItem> {
    unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            None,
            &NSString::from_str(""),
        )
    }
}

fn to_menu(
    ctx: &Rc<Ctx>,
    title: &str,
    entries: &[Entry],
    natives: &mut HashMap<String, Retained<NSMenuItem>>,
) -> Retained<NSMenu> {
    let mtm = ctx.mtm;
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(title));
    menu.setAutoenablesItems(false);
    for entry in entries {
        let item = match entry {
            Entry::Separator => NSMenuItem::separatorItem(mtm),
            Entry::Item {
                title,
                act,
                enabled,
                checked,
            } => {
                let item = titled(mtm, title);
                if *enabled {
                    let action = MenuAction::make(mtm, run_of(ctx, act));
                    let object: &AnyObject = &action;
                    unsafe {
                        item.setTarget(Some(object));
                        item.setAction(Some(sel!(activate:)));
                        item.setRepresentedObject(Some(object));
                    }
                }
                item.setEnabled(*enabled);
                if let Some(on) = checked {
                    item.setState(if *on {
                        NSControlStateValueOn
                    } else {
                        NSControlStateValueOff
                    });
                }
                item
            }
            Entry::Native { id, title, enabled } => {
                let Some(item) = natives.remove(*id) else {
                    continue;
                };
                if let Some(title) = title {
                    item.setTitle(&NSString::from_str(title));
                }
                if let Some(on) = enabled {
                    item.setEnabled(*on);
                }
                item
            }
            Entry::Responder {
                title,
                selector,
                enabled,
            } => {
                let item = titled(mtm, title);
                unsafe { item.setAction(Some(Sel::register(selector))) };
                item.setEnabled(*enabled);
                item
            }
            Entry::Submenu { title, children } => {
                let item = titled(mtm, title);
                let submenu = to_menu(ctx, title, children, natives);
                item.setSubmenu(Some(&submenu));
                item
            }
        };
        menu.addItem(&item);
    }
    menu
}

fn describe(menu: &NSMenu) -> Vec<Value> {
    menu.itemArray()
        .iter()
        .map(|item| {
            let separator = item.isSeparatorItem();
            let submenu = item.submenu();
            let mut entry = json!({
                "id": item.tag(),
                "label": if separator { String::new() } else { item.title().to_string() },
                "enabled": separator || item.isEnabled(),
                "type": if separator { 4 } else if submenu.is_some() { 5 } else { 1 },
                "visible": !item.isHidden(),
            });
            if let Some(submenu) = submenu {
                entry["submenu"] = Value::Array(describe(&submenu));
            }
            entry
        })
        .collect()
}

fn find(menu: &NSMenu, label: &str) -> Option<(Retained<NSMenu>, isize)> {
    for (index, item) in menu.itemArray().iter().enumerate() {
        if !item.isSeparatorItem() && item.title().to_string() == label {
            return item.isEnabled().then(|| (menu.retain(), index as isize));
        }
        if let Some(submenu) = item.submenu()
            && let Some(found) = find(&submenu, label)
        {
            return Some(found);
        }
    }
    None
}

fn dump_and_pick(file: &std::path::Path, target: &Target, menu: &NSMenu) -> Option<String> {
    let dump = json!({
        "url": target.page.clone().unwrap_or_default(),
        "link": target.link.clone().unwrap_or_default(),
        "items": describe(menu),
    });
    if let Ok(bytes) = serde_json::to_vec(&dump) {
        let staged = file.with_extension("json.tmp");
        if std::fs::write(&staged, bytes).is_ok() {
            let _ = std::fs::rename(&staged, file);
        }
    }
    let mut pick_name = file.as_os_str().to_owned();
    pick_name.push(".pick");
    let pick_file = std::path::PathBuf::from(pick_name);
    let pick = std::fs::read_to_string(&pick_file).ok();
    let _ = std::fs::remove_file(&pick_file);
    pick.as_deref().and_then(pick_label).map(str::to_owned)
}

fn finish(ctx: &Rc<Ctx>, proposed: &NSMenu, target: &Target, reply: Reply) {
    let entries = build(target);
    crate::telemetry::note_webkit_count("contextMenu");
    let mut natives = take_natives(proposed);
    let menu = to_menu(ctx, "", &entries, &mut natives);
    let empty = || Some(NSMenu::new(ctx.mtm));
    if let Some(file) = test_file() {
        let pick = dump_and_pick(&file, target, &menu);
        reply.give(empty());
        if let Some(label) = pick
            && let Some((owner, index)) = find(&menu, &label)
        {
            log::info!("[webkit] context menu pick: {label}");
            owner.performActionForItemAtIndex(index);
        }
        return;
    }
    if background() {
        log::info!("[webkit] context menu (not shown): {}", titles(&entries));
        reply.give(empty());
        return;
    }
    reply.give(Some(menu));
}

fn is_kind(object: &AnyObject, class: &objc2::runtime::AnyClass) -> bool {
    unsafe { msg_send![object, isKindOfClass: class] }
}

fn media_flags(value: Option<&AnyObject>) -> Option<(bool, bool)> {
    let list = value.filter(|v| is_kind(v, class!(NSArray)))?;
    let count: usize = unsafe { msg_send![list, count] };
    if count != 2 {
        return None;
    }
    let flag = |at: usize| -> Option<bool> {
        let item: Option<Retained<AnyObject>> = unsafe { msg_send![list, objectAtIndex: at] };
        let item = item.filter(|n| is_kind(n, class!(NSNumber)))?;
        Some(unsafe { msg_send![&*item, boolValue] })
    };
    Some((flag(0)?, flag(1)?))
}

fn read_media(ctx: Rc<Ctx>, proposed: Retained<NSMenu>, target: Target, reply: Reply) {
    if target.media_kind.is_none() {
        return finish(&ctx, &proposed, &target, reply);
    }
    let slot = RefCell::new(Some((target, reply)));
    let again = Rc::clone(&ctx);
    run_media(&ctx, super::MEDIA_FLAGS, move |value| {
        let Some((mut target, reply)) = slot.borrow_mut().take() else {
            return;
        };
        if let Some((loops, controls)) = media_flags(value.as_deref()) {
            target.media_loops = Some(loops);
            target.media_shows_controls = Some(controls);
        }
        finish(&again, &proposed, &target, reply);
    });
}

fn read_selection(ctx: Rc<Ctx>, proposed: Retained<NSMenu>, target: Target, reply: Reply) {
    let web = ctx.web.load();
    let Some(web) = web.filter(|_| target.wants_selection()) else {
        return read_media(ctx, proposed, target, reply);
    };
    let slot = RefCell::new(Some((Rc::clone(&ctx), proposed, target, reply)));
    let carried = crate::counted::carried();
    let block = RcBlock::new(move |result: *mut AnyObject, _error: *mut NSError| {
        let _counting = carried.enter();
        let Some((ctx, proposed, mut target, reply)) = slot.borrow_mut().take() else {
            return;
        };
        if let Some(text) =
            unsafe { Retained::retain(result) }.and_then(|r| r.downcast::<NSString>().ok())
        {
            target.selection = text.to_string();
        }
        read_media(ctx, proposed, target, reply);
    });
    let world = unsafe { WKContentWorld::defaultClientWorld(ctx.mtm) };
    unsafe {
        web.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(super::SELECTION_SCRIPT),
            ctx.frame.as_deref(),
            &world,
            Some(&block),
        );
    }
}

pub(crate) fn present(
    web: &WKWebView,
    proposed: &NSMenu,
    element: &AnyObject,
    handler: &block2::DynBlock<dyn Fn(*mut AnyObject)>,
    emit: Emit,
    tab_can_go_back: bool,
) {
    let handler = handler.copy();
    let reply: Reply = Answer::new(
        Some(proposed.retain()),
        move |menu: Option<Retained<NSMenu>>| {
            let pointer = menu.as_ref().map_or(std::ptr::null_mut(), |m| {
                Retained::as_ptr(m).cast_mut().cast::<AnyObject>()
            });
            handler.call((pointer,));
        },
    );
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let (mut target, media_point) = target_of(web, proposed, element);
    target.can_go_back |= tab_can_go_back;
    let frame = value(element, c"hitTestResult")
        .and_then(|hit| value(&hit, c"frameInfo"))
        .and_then(|frame| frame.downcast::<WKFrameInfo>().ok());
    let ctx = Rc::new(Ctx {
        mtm,
        emit,
        web: Weak::new(web),
        frame,
        page: target.page.clone(),
        media: target.media.clone().unwrap_or_default(),
        media_point,
    });
    read_selection(ctx, proposed.retain(), target, reply);
}

#[cfg(test)]
mod tests {
    use super::super::FRAME_CAPTURE;
    use super::{captured_data_url, media_flags};

    #[test]
    fn captured_data_url_treats_null_and_non_strings_as_unavailable() {
        use objc2::rc::Retained;
        use objc2::runtime::AnyObject;
        use objc2_foundation::{NSNumber, NSString};

        let null: Retained<AnyObject> = unsafe { objc2::msg_send![objc2::class!(NSNull), null] };
        assert_eq!(captured_data_url(Some(null)), None);
        assert_eq!(captured_data_url(None), None);
        let number: Retained<AnyObject> =
            NSNumber::new_bool(false).into_super().into_super().into();
        assert_eq!(captured_data_url(Some(number)), None);
        let text: Retained<AnyObject> = NSString::from_str("data:image/png;base64,AAEC")
            .into_super()
            .into();
        assert_eq!(
            captured_data_url(Some(text)),
            Some("data:image/png;base64,AAEC".to_owned())
        );
        assert!(FRAME_CAPTURE.contains("!m.videoWidth || !m.videoHeight"));
        assert!(FRAME_CAPTURE.contains("try { g.drawImage(m, 0, 0); return c.toDataURL('image/png'); } catch (e) { return null; }"));
    }

    #[test]
    fn media_flags_read_only_a_two_boolean_list() {
        use objc2::rc::Retained;
        use objc2::runtime::AnyObject;
        use objc2_foundation::{NSArray, NSNumber, NSString};

        let flags = |object: Option<&AnyObject>| media_flags(object);
        let null: Retained<AnyObject> = unsafe { objc2::msg_send![objc2::class!(NSNull), null] };
        assert_eq!(flags(Some(&null)), None, "a vanished video answers NSNull");
        assert_eq!(flags(None), None);
        let text = NSString::from_str("x");
        assert_eq!(flags(Some(&text)), None);
        let pair =
            NSArray::from_retained_slice(&[NSNumber::new_bool(true), NSNumber::new_bool(false)]);
        assert_eq!(flags(Some(&pair)), Some((true, false)));
        let one = NSArray::from_retained_slice(&[NSNumber::new_bool(true)]);
        assert_eq!(flags(Some(&one)), None);
        let strings =
            NSArray::from_retained_slice(&[NSString::from_str("a"), NSString::from_str("b")]);
        assert_eq!(flags(Some(&strings)), None);
    }
}

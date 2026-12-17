use futures::future::BoxFuture;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSString;

pub const REMOTE_CLIPBOARD: &str = "com.apple.is-remote-clipboard";
const TEXT_TYPES: [&str; 2] = ["public.utf8-plain-text", "public.url"];

pub fn general_pasteboard() -> *mut AnyObject {
    unsafe { msg_send![class!(NSPasteboard), generalPasteboard] }
}

pub fn is_remote(board: *mut AnyObject) -> bool {
    if board.is_null() {
        return false;
    }
    let types: Option<Retained<AnyObject>> = unsafe { msg_send![board, types] };
    types.is_some_and(|types| {
        let marker = NSString::from_str(REMOTE_CLIPBOARD);
        unsafe { msg_send![&*types, containsObject: &*marker] }
    })
}

pub fn board_text(board: *mut AnyObject) -> Option<String> {
    if board.is_null() {
        return None;
    }
    TEXT_TYPES.iter().find_map(|kind| {
        let kind = NSString::from_str(kind);
        let text: Option<Retained<NSString>> = unsafe { msg_send![board, stringForType: &*kind] };
        text.map(|text| text.to_string())
    })
}

fn board_named(name: &NSString) -> *mut AnyObject {
    unsafe { msg_send![class!(NSPasteboard), pasteboardWithName: name] }
}

fn revision(board: *mut AnyObject) -> Option<isize> {
    (!board.is_null()).then(|| unsafe { msg_send![board, changeCount] })
}

fn read_revision(name: &str, expected: isize) -> Option<String> {
    let board = board_named(&NSString::from_str(name));
    if revision(board)? != expected {
        return None;
    }
    let text = board_text(board).or_else(|| {
        gpui_macos::read_pasteboard_with_name(name)
            .as_ref()
            .and_then(ardia_ui::primitives::text_input::pasteboard_text)
    })?;
    (revision(board)? == expected).then_some(text)
}

pub fn read_later(board: *mut AnyObject) -> Option<BoxFuture<'static, Option<String>>> {
    let expected = revision(board)?;
    if !is_remote(board) {
        return None;
    }
    let name: Option<Retained<NSString>> = unsafe { msg_send![board, name] };
    let name = name?.to_string();
    let (send, receive) = futures::channel::oneshot::channel();
    let carried = crate::counted::carried();
    std::thread::Builder::new()
        .name("ardia-pasteboard-read".into())
        .spawn(move || {
            let _counting = carried.enter();
            let text = autoreleasepool(|_| read_revision(&name, expected));
            let _ = send.send(text);
        })
        .ok()?;
    Some(Box::pin(async move { receive.await.ok().flatten() }))
}

pub fn install(cx: &mut gpui::App) {
    cx.set_global(ardia_ui::primitives::text_input::PasteboardLater(
        std::sync::Arc::new(|| read_later(general_pasteboard())),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board_with(entries: &[(&str, &str)]) -> *mut AnyObject {
        unsafe {
            let board: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithUniqueName];
            let _: isize = msg_send![board, clearContents];
            for (kind, value) in entries {
                let _: bool = msg_send![
                    board,
                    setString: &*NSString::from_str(value),
                    forType: &*NSString::from_str(kind)
                ];
            }
            board
        }
    }

    fn release(board: *mut AnyObject) {
        let _: () = unsafe { msg_send![board, releaseGlobally] };
    }

    #[test]
    fn a_local_pasteboard_pastes_at_once_and_a_continuity_one_reads_off_the_main_thread() {
        let local = board_with(&[("public.utf8-plain-text", "typed here")]);
        assert!(!is_remote(local));
        assert!(read_later(local).is_none());
        assert_eq!(board_text(local).as_deref(), Some("typed here"));
        release(local);

        let remote = board_with(&[
            ("public.utf8-plain-text", "from the phone"),
            (REMOTE_CLIPBOARD, ""),
        ]);
        assert!(is_remote(remote));
        let reading = read_later(remote).expect("a remote pasteboard reads later");
        assert_eq!(
            futures::executor::block_on(reading).as_deref(),
            Some("from the phone")
        );
        let name: Retained<NSString> = unsafe { msg_send![remote, name] };
        let requested = revision(remote).unwrap();
        unsafe {
            let _: isize = msg_send![remote, clearContents];
            let _: bool = msg_send![
                remote,
                setString: &*NSString::from_str("replacement"),
                forType: &*NSString::from_str(TEXT_TYPES[0])
            ];
        }
        assert_eq!(board_text(remote).as_deref(), Some("replacement"));
        assert_eq!(read_revision(&name.to_string(), requested), None);
        release(remote);

        let url_only = board_with(&[("public.url", "https://ardia.dev/"), (REMOTE_CLIPBOARD, "")]);
        let reading = read_later(url_only).expect("a remote URL reads later");
        assert_eq!(
            futures::executor::block_on(reading).as_deref(),
            Some("https://ardia.dev/")
        );
        release(url_only);

        for (kind, data) in [
            ("public.html", "<p>From <b>another</b> device</p>"),
            ("public.rtf", r"{\rtf1 From another device}"),
        ] {
            let board = board_with(&[(kind, data), (REMOTE_CLIPBOARD, "")]);
            let reading = read_later(board).expect("remote rich text reads later");
            let text = futures::executor::block_on(reading).expect("plain text");
            assert_eq!(text.trim(), "From another device");
            release(board);
        }

        assert!(!is_remote(std::ptr::null_mut()));
        assert!(read_later(std::ptr::null_mut()).is_none());
    }
}

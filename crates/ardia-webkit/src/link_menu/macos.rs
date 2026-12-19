#[path = "../link_menu.rs"]
mod shared;
pub use shared::*;

pub(crate) mod mac {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_foundation::NSString;

    pub(crate) fn write_text(text: &str) -> bool {
        unsafe {
            let class = objc2::class!(NSPasteboard);
            let board: Option<Retained<AnyObject>> = msg_send![class, generalPasteboard];
            let Some(board) = board else {
                return false;
            };
            let text = NSString::from_str(text);
            let _: isize = msg_send![&*board, clearContents];
            let url_kind = NSString::from_str("public.url");
            let _: bool = msg_send![&*board, setString: &*text, forType: &*url_kind];
            let text_kind = NSString::from_str("public.utf8-plain-text");
            msg_send![&*board, setString: &*text, forType: &*text_kind]
        }
    }
}

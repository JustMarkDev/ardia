use ardia_app::private_pasteboard::{GENERAL_NAME, isolate, private_name};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSString;

fn name_of(board: *mut AnyObject) -> String {
    assert!(!board.is_null());
    let name: *mut NSString = unsafe { msg_send![board, name] };
    unsafe { &*name }.to_string()
}

#[test]
fn a_hidden_instance_reaches_only_its_private_pasteboard() {
    let private = format!("dev.ardia.test.{}", std::process::id());
    assert!(isolate(private.clone()));
    assert_eq!(private_name(), Some(private.as_str()));
    let general: *mut AnyObject = unsafe { msg_send![class!(NSPasteboard), generalPasteboard] };
    assert_eq!(name_of(general), private);
    let general_name = NSString::from_str(GENERAL_NAME);
    let by_name: *mut AnyObject =
        unsafe { msg_send![class!(NSPasteboard), pasteboardWithName: &*general_name] };
    assert_eq!(name_of(by_name), private);
    let find_name = NSString::from_str("Apple CFPasteboard find");
    let find: *mut AnyObject =
        unsafe { msg_send![class!(NSPasteboard), pasteboardWithName: &*find_name] };
    assert_eq!(name_of(find), "Apple CFPasteboard find");
    let text = NSString::from_str("kept private");
    let kind = NSString::from_str("public.utf8-plain-text");
    unsafe {
        let _: isize = msg_send![general, clearContents];
        let _: bool = msg_send![general, setString: &*text, forType: &*kind];
        let read: *mut NSString = msg_send![by_name, stringForType: &*kind];
        assert_eq!((&*read).to_string(), "kept private");
        let _: isize = msg_send![general, clearContents];
        let _: () = msg_send![general, releaseGlobally];
    }
}

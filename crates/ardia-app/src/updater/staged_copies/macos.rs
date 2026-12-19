use std::path::Path;

pub(crate) fn bundle_version(app: &Path) -> Option<String> {
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    let plist = app.join("Contents/Info.plist");
    let text = plist.to_str()?;
    autoreleasepool(|_| {
        let path = NSString::from_str(text);
        let dict: Option<Retained<objc2::runtime::AnyObject>> =
            unsafe { msg_send![class!(NSDictionary), dictionaryWithContentsOfFile: &*path] };
        let dict = dict?;
        let key = NSString::from_str("CFBundleVersion");
        let value: Option<Retained<objc2::runtime::AnyObject>> =
            unsafe { msg_send![&*dict, objectForKey: &*key] };
        let version = value?.downcast::<NSString>().ok()?;
        Some(version.to_string())
    })
}

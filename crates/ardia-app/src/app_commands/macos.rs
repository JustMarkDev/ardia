pub(crate) fn info_string(key: &str) -> Option<String> {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    let bundle: Option<Retained<AnyObject>> = unsafe { msg_send![class!(NSBundle), mainBundle] };
    let bundle = bundle?;
    let key = NSString::from_str(key);
    let value: Option<Retained<AnyObject>> =
        unsafe { msg_send![&*bundle, objectForInfoDictionaryKey: &*key] };
    let value = value?;
    let is_string: bool = unsafe { msg_send![&*value, isKindOfClass: class!(NSString)] };
    if !is_string {
        return None;
    }
    let text: Retained<NSString> = unsafe { Retained::cast_unchecked(value) };
    Some(text.to_string())
}

pub(crate) fn open_external(url: &str, background: bool) {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    use objc2_foundation::{NSString, NSURL};
    if background {
        log::info!("an external link wasn't opened in background mode");
        return;
    }
    let Some(target) = NSURL::URLWithString(&NSString::from_str(url)) else {
        return;
    };
    unsafe {
        let workspace: *mut AnyObject = msg_send![objc2::class!(NSWorkspace), sharedWorkspace];
        let _: bool = msg_send![workspace, openURL: &*target];
    }
}

pub fn arrange_in_front(cx: &mut gpui::App) {
    unsafe {
        use objc2::msg_send;
        use objc2::runtime::AnyObject;
        let app: *mut AnyObject = msg_send![objc2::class!(NSApplication), sharedApplication];
        let none: *mut AnyObject = std::ptr::null_mut();
        let _: () = msg_send![app, arrangeInFront: none];
        let _ = cx;
    }
}

pub(crate) fn show_about_panel(coordinator: &crate::coordinator::AppCoordinator) {
    if !coordinator.config().background {
        native::show_about();
    }
}

pub mod native {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_foundation::{NSAttributedString, NSMutableAttributedString, NSString};

    pub use crate::window_roles::{FLOATING_LEVEL, NORMAL_LEVEL};

    pub fn toggle_keep_on_top(window: &mut gpui::Window) -> Option<bool> {
        crate::host_window::backend::toggle_keep_on_top(window)
    }

    pub fn check_command(bar: &mut ardia_engine::macos::menu::MenuBar, id: &str, on: bool) {
        use ardia_engine::macos::menu::MenuItem;
        fn walk(items: &mut [MenuItem], id: &str, on: bool) {
            for item in items {
                match item {
                    MenuItem::Command(command) if command.command == id => command.checked = on,
                    MenuItem::Submenu(menu) => walk(&mut menu.items, id, on),
                    _ => {}
                }
            }
        }
        for menu in &mut bar.menus {
            walk(&mut menu.items, id, on);
        }
    }

    fn ns(text: &str) -> Retained<NSString> {
        NSString::from_str(text)
    }

    pub fn about_credits(version: &str) -> Option<Retained<NSMutableAttributedString>> {
        use objc2::AnyThread;
        use objc2_app_kit::NSTextAlignment;
        unsafe {
            let small: f64 = msg_send![objc2::class!(NSFont), smallSystemFontSize];
            let font: *mut AnyObject = msg_send![objc2::class!(NSFont), systemFontOfSize: small];
            let color: *mut AnyObject = msg_send![objc2::class!(NSColor), secondaryLabelColor];
            let centered: Retained<AnyObject> =
                msg_send![objc2::class!(NSMutableParagraphStyle), new];
            let _: () = msg_send![&*centered, setAlignment: NSTextAlignment::Center];
            let plain: Retained<AnyObject> = msg_send![objc2::class!(NSMutableDictionary), new];
            let _: () = msg_send![&*plain, setObject: font, forKey: &*ns("NSFont")];
            let _: () = msg_send![&*plain, setObject: color, forKey: &*ns("NSColor")];
            let _: () = msg_send![&*plain, setObject: &*centered, forKey: &*ns("NSParagraphStyle")];
            let opening = ns(&format!("{}\n\n", crate::app_commands::ABOUT_NOTICE));
            let credits: Option<Retained<NSMutableAttributedString>> = msg_send![
                NSMutableAttributedString::alloc(),
                initWithString: &*opening,
                attributes: &*plain
            ];
            let credits = credits?;
            let append = |text: &str, attributes: &AnyObject| {
                let part: Option<Retained<NSAttributedString>> = msg_send![
                    NSAttributedString::alloc(),
                    initWithString: &*ns(text),
                    attributes: attributes
                ];
                if let Some(part) = part {
                    credits.appendAttributedString(&part);
                }
            };
            for (index, (title, url)) in
                crate::app_commands::about_links(version).iter().enumerate()
            {
                if index > 0 {
                    append("  ·  ", &plain);
                }
                let linked: Retained<AnyObject> = msg_send![&*plain, mutableCopy];
                let _: () = msg_send![&*linked, setObject: &*ns(url), forKey: &*ns("NSLink")];
                append(title, &linked);
            }
            Some(credits)
        }
    }

    pub fn show_about() {
        let version = crate::cli::current_app_version();
        let Some(credits) = about_credits(&version) else {
            return;
        };
        unsafe {
            let options: Retained<AnyObject> = msg_send![objc2::class!(NSMutableDictionary), new];
            let shown = ns(&crate::app_commands::display_version(&version));
            let _: () =
                msg_send![&*options, setObject: &*shown, forKey: &*ns("ApplicationVersion")];
            let _: () = msg_send![&*options, setObject: &*credits, forKey: &*ns("Credits")];
            let app: *mut AnyObject = msg_send![objc2::class!(NSApplication), sharedApplication];
            let _: () = msg_send![app, orderFrontStandardAboutPanelWithOptions: &*options];
        }
    }

    #[cfg(test)]
    mod tests {
        use objc2::msg_send;
        use objc2::runtime::AnyObject;
        use objc2_app_kit::NSTextAlignment;

        #[test]
        fn every_line_of_the_about_credits_is_centered_on_this_architecture() {
            let credits = super::about_credits("0.9.0").expect("credits");
            let text = super::ns("NSParagraphStyle");
            let length = credits.length();
            assert!(length > 0);
            let mut at = 0;
            while at < length {
                let mut range = objc2_foundation::NSRange::new(0, 0);
                let style: *mut AnyObject = unsafe {
                    msg_send![&*credits, attribute: &*text, atIndex: at, effectiveRange: &mut range]
                };
                assert!(!style.is_null(), "character {at} has no paragraph style");
                let alignment: NSTextAlignment = unsafe { msg_send![style, alignment] };
                assert_eq!(alignment, NSTextAlignment::Center, "character {at}");
                assert_ne!(alignment, NSTextAlignment::Right, "character {at}");
                at = (range.location + range.length).max(at + 1);
            }
        }
    }
}

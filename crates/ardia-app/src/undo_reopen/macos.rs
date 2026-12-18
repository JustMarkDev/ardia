pub fn key_responder_edits_text() -> bool {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send, sel};

    unsafe {
        let app: Option<Retained<AnyObject>> = msg_send![class!(NSApplication), sharedApplication];
        let Some(app) = app else {
            return false;
        };
        let window: Option<Retained<AnyObject>> = msg_send![&*app, keyWindow];
        let Some(window) = window else {
            return false;
        };
        let responder: Option<Retained<AnyObject>> = msg_send![&*window, firstResponder];
        let Some(responder) = responder else {
            return false;
        };
        let is_text: Bool = msg_send![&*responder, isKindOfClass: class!(NSText)];
        if is_text.as_bool() {
            return true;
        }
        let answers: Bool = msg_send![&*responder, respondsToSelector: sel!(textInputType)];
        if !answers.as_bool() {
            return false;
        }
        let kind: i32 = msg_send![&*responder, textInputType];
        kind != 0
    }
}

fn send_to_responder(action: objc2::runtime::Sel) {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};

    unsafe {
        let app: Option<Retained<AnyObject>> = msg_send![class!(NSApplication), sharedApplication];
        if let Some(app) = app {
            let nothing: *const AnyObject = std::ptr::null();
            let _: Bool = msg_send![&*app, sendAction: action, to: nothing, from: nothing];
        }
    }
}

pub fn forward_undo() {
    send_to_responder(objc2::sel!(undo:));
}

pub fn forward_redo() {
    send_to_responder(objc2::sel!(redo:));
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_undo_item_runs_through_ardia_when_it_reopens_tabs() {
        use ardia_engine::macos::menu::{MenuContext, MenuItem};
        fn find(items: &[MenuItem]) -> Option<&MenuItem> {
            items.iter().find_map(|item| match item {
                MenuItem::Command(c) if c.command == "undo" => Some(item),
                MenuItem::Standard(s) if s.action == "undo:" => Some(item),
                MenuItem::Submenu(menu) => find(&menu.items),
                _ => None,
            })
        }
        let mut bar = crate::menu_bridge::native::menu_bar(&MenuContext {
            app_name: "Ardia".into(),
            ..MenuContext::default()
        });
        let undo = |bar: &ardia_engine::macos::menu::MenuBar| {
            bar.menus.iter().find_map(|m| find(&m.items)).cloned()
        };
        assert!(matches!(undo(&bar), Some(MenuItem::Standard(_))));
        crate::menu_bridge::native::route_undo(&mut bar);
        match undo(&bar) {
            Some(MenuItem::Command(command)) => {
                assert_eq!(command.title, "Undo");
                assert!(command.shortcut.is_some());
            }
            other => panic!("undo stayed {other:?}"),
        }
        fn redo(items: &[MenuItem]) -> bool {
            items.iter().any(|item| match item {
                MenuItem::Command(c) => c.command == "redo" && c.shortcut.is_some(),
                MenuItem::Submenu(menu) => redo(&menu.items),
                _ => false,
            })
        }
        assert!(bar.menus.iter().any(|m| redo(&m.items)));
    }
}

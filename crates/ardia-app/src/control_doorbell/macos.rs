use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use ardia_state::WindowId;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSString;

use crate::control_doorbell::{PromptResult, Question, shown_window_unavailable};
use crate::coordinator::AppCoordinator;

const FIRST_BUTTON: isize = 1000;
const ESCAPE: &str = "\u{1b}";

struct ShownSheet {
    alert: Retained<AnyObject>,
    parent: Retained<AnyObject>,
}

thread_local! {
    static SHOWN: RefCell<HashMap<u64, ShownSheet>> = RefCell::new(HashMap::new());
}

use crate::host_window::backend::ns_window_of;

fn visible(window: &AnyObject) -> bool {
    unsafe {
        let shown: bool = msg_send![window, isVisible];
        let minimized: bool = msg_send![window, isMiniaturized];
        shown && !minimized
    }
}

pub fn present(
    coordinator: &Arc<AppCoordinator>,
    question: Question,
    window: Option<WindowId>,
    cx: &mut gpui::App,
) {
    let ask = question.ask;
    let policy = coordinator.control_policy();
    let parent = (!shown_window_unavailable(coordinator.config().background, &policy))
        .then_some(window)
        .flatten()
        .and_then(|window| coordinator.gpui_window(&window))
        .and_then(|handle| handle.update(cx, |_, window, _| ns_window_of(window)).ok())
        .flatten()
        .filter(|window| visible(window));
    let Some(parent) = parent else {
        let _counting = question.asked_under.enter();
        coordinator.answer_control_peer(ask, PromptResult::Unshown);
        return;
    };
    let alert = unsafe { build(&question) };
    let weak = Arc::downgrade(coordinator);
    let count = question.choices().len() as isize;
    let block = RcBlock::new(move |response: isize| {
        SHOWN.with(|shown| shown.borrow_mut().remove(&ask));
        let index = response - FIRST_BUTTON;
        let choice = (0..count).contains(&index).then_some(index as usize);
        if let Some(coordinator) = weak.upgrade() {
            coordinator.answer_control_peer(ask, PromptResult::Chose(choice));
        }
    });
    SHOWN.with(|shown| {
        shown.borrow_mut().insert(
            ask,
            ShownSheet {
                alert: alert.clone(),
                parent: parent.clone(),
            },
        )
    });
    let hidden = coordinator.config().background;
    unsafe {
        if hidden {
            let _: () = msg_send![&*alert, layout];
            let sheet: *mut AnyObject = msg_send![&*alert, window];
            let _: () = msg_send![&*parent, beginSheet: sheet, completionHandler: &*block];
        } else {
            let _: () =
                msg_send![&*alert, beginSheetModalForWindow: &*parent, completionHandler: &*block];
        }
    }
}

unsafe fn build(question: &Question) -> Retained<AnyObject> {
    unsafe {
        let alert: Retained<AnyObject> = msg_send![class!(NSAlert), new];
        let title = NSString::from_str(crate::control_doorbell::TITLE);
        let message = NSString::from_str(&question.message());
        let _: () = msg_send![&*alert, setMessageText: &*title];
        let _: () = msg_send![&*alert, setInformativeText: &*message];
        let cancel = question.cancel_choice();
        let mut cancel_button: *mut AnyObject = std::ptr::null_mut();
        for (index, title) in question.titles().into_iter().enumerate() {
            let title = NSString::from_str(title);
            let button: *mut AnyObject = msg_send![&*alert, addButtonWithTitle: &*title];
            if index == 0 {
                let none = NSString::from_str("");
                let _: () = msg_send![button, setKeyEquivalent: &*none];
            }
            if index == cancel {
                let escape = NSString::from_str(ESCAPE);
                let _: () = msg_send![button, setKeyEquivalent: &*escape];
                cancel_button = button;
            }
        }
        if !cancel_button.is_null() {
            let window: *mut AnyObject = msg_send![&*alert, window];
            let _: () = msg_send![window, setInitialFirstResponder: cancel_button];
        }
        alert
    }
}

pub fn dismiss(ask: u64, _: &mut gpui::App) {
    let shown = SHOWN.with(|shown| {
        shown
            .borrow()
            .get(&ask)
            .map(|sheet| (sheet.alert.clone(), sheet.parent.clone()))
    });
    if let Some((alert, parent)) = shown {
        unsafe {
            let sheet: *mut AnyObject = msg_send![&*alert, window];
            let _: () = msg_send![&*parent, endSheet: sheet, returnCode: 0isize];
        }
    }
}

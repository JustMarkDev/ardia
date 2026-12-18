pub mod shell;

pub use shell::{Opening, move_to_trash, open_file_path, reveal_path};

#[cfg_attr(target_os = "macos", path = "macos.rs")]
pub(crate) mod platform;

pub use platform::file_icon_png;
#[cfg(target_os = "macos")]
pub(crate) use platform::{self as mac, route_little_zoom};

pub const PICKS_AFTER_CLOSE: &str = "menu_picks_after_close";

pub fn picked(ids: &[String], chosen: isize) -> Option<String> {
    usize::try_from(chosen)
        .ok()
        .and_then(|at| ids.get(at).cloned())
}

pub fn after_menu_actions(
    later: impl FnOnce(Box<dyn FnOnce() + Send>),
    read: Box<dyn FnOnce() + Send>,
) {
    later(read);
}

pub use crate::popup_host::popup_menu;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trashed {
    NotMoved,
    Moved { landed: Option<std::path::PathBuf> },
}

impl Trashed {
    pub fn moved(&self) -> bool {
        matches!(self, Trashed::Moved { .. })
    }
}

pub type MoveToTrash = fn(&str) -> Trashed;

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::sync::{Arc, Mutex};

    use super::{after_menu_actions, picked};

    type Queue = Rc<RefCell<VecDeque<Box<dyn FnOnce() + Send>>>>;

    fn drain(queue: &Queue) {
        loop {
            let next = queue.borrow_mut().pop_front();
            match next {
                Some(work) => work(),
                None => break,
            }
        }
    }

    #[test]
    fn a_submenu_pick_appkit_sends_after_the_menu_closes_still_answers() {
        let queue: Queue = Rc::default();
        let chosen = Arc::new(AtomicIsize::new(-1));
        let ids = vec!["copy".to_owned(), "reopenAtPin".to_owned()];
        let late = Arc::clone(&chosen);
        queue
            .borrow_mut()
            .push_back(Box::new(move || late.store(1, Ordering::SeqCst)));
        let answer: Arc<Mutex<Option<Option<String>>>> = Arc::default();
        let read = {
            let answer = Arc::clone(&answer);
            Box::new(move || {
                *answer.lock().unwrap() = Some(picked(&ids, chosen.load(Ordering::SeqCst)))
            })
        };
        let pending = Rc::clone(&queue);
        after_menu_actions(move |work| pending.borrow_mut().push_back(work), read);
        assert_eq!(
            *answer.lock().unwrap(),
            None,
            "the pick waits for a later turn"
        );
        drain(&queue);
        assert_eq!(
            *answer.lock().unwrap(),
            Some(Some("reopenAtPin".to_owned())),
            "the action AppKit queued while the submenu closed counts"
        );
    }

    #[test]
    fn a_dismissed_menu_answers_nothing() {
        assert_eq!(picked(&["a".to_owned()], -1), None);
        assert_eq!(picked(&["a".to_owned()], 3), None);
        assert_eq!(picked(&["a".to_owned()], 0).as_deref(), Some("a"));
    }
}

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui::App;
use parking_lot::Mutex;

use crate::platform::text_services as platform;

pub use platform::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldCommand {
    Selector(String),
    Replace(String),
}

static COMMANDS: Mutex<Option<UnboundedSender<FieldCommand>>> = Mutex::new(None);

#[cfg(test)]
pub(crate) struct CommandsForTest {
    _alone: parking_lot::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl CommandsForTest {
    pub(crate) fn hold() -> Self {
        static ALONE: Mutex<()> = Mutex::new(());
        CommandsForTest {
            _alone: ALONE.lock(),
        }
    }
}

#[cfg(test)]
impl Drop for CommandsForTest {
    fn drop(&mut self) {
        *COMMANDS.lock() = None;
    }
}

pub fn send(command: FieldCommand) -> bool {
    COMMANDS
        .lock()
        .as_ref()
        .is_some_and(|sender| sender.unbounded_send(command).is_ok())
}

pub fn utf16_range_to_utf8(text: &str, start: usize, len: usize) -> Option<std::ops::Range<usize>> {
    let mut utf16 = 0;
    let mut begin = None;
    let end_utf16 = start.checked_add(len)?;
    for (index, c) in text.char_indices() {
        if utf16 == start {
            begin = Some(index);
        }
        if utf16 == end_utf16 {
            return begin.map(|begin| begin..index);
        }
        utf16 += c.len_utf16();
    }
    if utf16 == start {
        begin = Some(text.len());
    }
    (utf16 == end_utf16).then_some(begin?..text.len())
}

pub fn utf8_to_utf16(text: &str, offset: usize) -> usize {
    text.get(..offset)
        .map_or(0, |head| head.chars().map(char::len_utf16).sum())
}

fn apply(command: FieldCommand, cx: &mut App) {
    let action: Option<Box<dyn gpui::Action>> = match command {
        FieldCommand::Selector(selector) => {
            ardia_ui::primitives::text_input::action_for_selector(&selector)
        }
        FieldCommand::Replace(text) => Some(Box::new(
            ardia_ui::primitives::text_input::ReplaceSelection { text },
        )),
    };
    let focused_window = ardia_ui::primitives::text_editing::focused_field().map(|f| f.window);
    let window = focused_window
        .and_then(|id| {
            cx.windows()
                .into_iter()
                .find(|handle| handle.window_id().as_u64() == id)
        })
        .or_else(|| cx.active_window());
    let (Some(action), Some(window)) = (action, window) else {
        return;
    };
    let _ = window.update(cx, |_, window, cx| window.dispatch_action(action, cx));
}

pub(crate) fn install_commands(cx: &mut App) {
    let (sender, receiver): (
        UnboundedSender<FieldCommand>,
        UnboundedReceiver<FieldCommand>,
    ) = unbounded();
    *COMMANDS.lock() = Some(sender);
    let mut receiver = receiver;
    cx.spawn(async move |cx| {
        while let Some(command) = receiver.next().await {
            cx.update(|cx| apply(command, cx));
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_ranges_map_back_to_utf8() {
        let text = "h\u{e9}llo w\u{1F44D}rld";
        assert_eq!(utf16_range_to_utf8(text, 0, 5), Some(0..6));
        assert_eq!(utf16_range_to_utf8(text, 6, 6), Some(7..text.len()));
        assert_eq!(utf16_range_to_utf8(text, 7, 2), Some(8..12));
        assert_eq!(utf16_range_to_utf8(text, 8, 1), None);
        assert_eq!(utf16_range_to_utf8("", 0, 0), Some(0..0));
        assert_eq!(utf8_to_utf16(text, 12), 9);
    }

    #[test]
    fn commands_queue_only_after_install() {
        let _commands = CommandsForTest::hold();
        *COMMANDS.lock() = None;
        assert!(!send(FieldCommand::Selector("undo:".into())));
        let (sender, mut receiver) = unbounded();
        *COMMANDS.lock() = Some(sender);
        assert!(send(FieldCommand::Replace("x".into())));
        assert_eq!(
            receiver.try_recv().ok(),
            Some(FieldCommand::Replace("x".into()))
        );
    }
}

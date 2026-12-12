use std::cell::Cell;
use std::rc::Rc;

use ardia_state::TabId;
use gpui::{Context, Subscription, Window};

use crate::content::toolbar::shows_extension_new_tab_page;
use crate::primitives::text_input::{InputEvent, SubmitKind, TextInput};
use crate::window::browser_window::BrowserWindowView;

fn function_key_name(key: &str) -> bool {
    key.strip_prefix('f')
        .filter(|number| !number.is_empty() && !number.starts_with('0'))
        .and_then(|number| number.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n))
}

fn typeable_extension_key(key: &gpui::Keystroke) -> Option<&str> {
    if key.modifiers.control
        || key.modifiers.platform
        || key.modifiers.function
        || function_key_name(&key.key)
    {
        return None;
    }
    key.key_char.as_deref().filter(|text| {
        let mut chars = text.chars();
        matches!(
            chars.next(),
            Some(ch) if !ch.is_whitespace() && !ch.is_control() && chars.next().is_none()
        )
    })
}

pub(crate) fn paste_extension_key_on(
    platform: ardia_state::shortcuts::Platform,
    key: &gpui::Keystroke,
) -> bool {
    if key.key != "v" || key.modifiers.function {
        return false;
    }
    if platform.is_mac() {
        key.modifiers.platform
            && !key.modifiers.control
            && (!key.modifiers.alt || key.modifiers.shift)
    } else {
        key.modifiers.control && !key.modifiers.platform && !key.modifiers.alt
    }
}

#[derive(Default)]
pub(crate) struct ExtensionPaste {
    issued: u64,
    pending: Option<PendingPaste>,
    keys_elsewhere: Rc<Cell<u64>>,
}

struct PendingPaste {
    id: u64,
    tab: TabId,
    enter: bool,
    keys_elsewhere_at: u64,
}

impl ExtensionPaste {
    pub(crate) fn cancel(&mut self) {
        self.pending = None;
    }

    fn begin(&mut self, tab: TabId) -> u64 {
        self.issued += 1;
        self.pending = Some(PendingPaste {
            id: self.issued,
            tab,
            enter: false,
            keys_elsewhere_at: self.keys_elsewhere.get(),
        });
        self.issued
    }

    fn live(&mut self) -> Option<&mut PendingPaste> {
        let keys_elsewhere = self.keys_elsewhere.get();
        self.pending
            .as_mut()
            .filter(|pending| pending.keys_elsewhere_at == keys_elsewhere)
    }

    fn holds_pending(&mut self) -> bool {
        self.live().is_some()
    }

    fn hold_enter(&mut self, tab: &TabId) -> bool {
        match self.live() {
            Some(pending) if &pending.tab == tab => {
                pending.enter = true;
                true
            }
            _ => false,
        }
    }

    fn finish(&mut self, id: u64) -> Option<PendingPaste> {
        if self.pending.as_ref().is_none_or(|pending| pending.id != id) {
            return None;
        }
        let live = self.live().is_some();
        self.pending.take().filter(|_| live)
    }
}

fn plain_enter(key: &gpui::Keystroke) -> bool {
    key.key == "enter" && !key.modifiers.modified()
}

fn keeps_a_pending_paste(key: &gpui::Keystroke) -> bool {
    key.is_modifier_key()
        || plain_enter(key)
        || paste_extension_key_on(ardia_state::shortcuts::Platform::current(), key)
}

pub(crate) fn pending_paste_interceptor(
    paste: &ExtensionPaste,
    window: &Window,
    cx: &mut Context<BrowserWindowView>,
) -> Subscription {
    let me = window.window_handle().window_id();
    let keys_elsewhere = paste.keys_elsewhere.clone();
    cx.intercept_keystrokes(move |event, window, _| {
        if window.window_handle().window_id() == me && !keeps_a_pending_paste(&event.keystroke) {
            keys_elsewhere.set(keys_elsewhere.get().wrapping_add(1));
        }
    })
}

impl BrowserWindowView {
    fn extension_new_tab_taking_keys(&self, window: &Window) -> Option<TabId> {
        if self.panel.is_open()
            || !self.focus.is_focused(window)
            || self.state.shown_peek(self.window_id.as_str()).is_some()
            || crate::sidebar::tab_switcher::is_open(self.window_id.as_str())
        {
            return None;
        }
        let tab = self.state.active_tab(self.window_id.as_str())?;
        let home = self.host.extension_new_tab_page(&self.window_id, &tab.id);
        shows_extension_new_tab_page(Some(tab.as_ref()), home.as_deref()).then(|| tab.id.clone())
    }

    pub(crate) fn key_opens_extension_bar(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paste = paste_extension_key_on(
            ardia_state::shortcuts::Platform::current(),
            &event.keystroke,
        );
        let typed = typeable_extension_key(&event.keystroke);
        if plain_enter(&event.keystroke) && self.extension_paste.holds_pending() {
            if let Some(tab) = self.extension_new_tab_taking_keys(window)
                && self.extension_paste.hold_enter(&tab)
            {
                cx.stop_propagation();
                return;
            }
            self.extension_paste.cancel();
        }
        if !paste && typed.is_none() {
            return;
        }
        let Some(pressed_on) = self.extension_new_tab_taking_keys(window) else {
            return;
        };
        cx.stop_propagation();
        if let Some(typed) = typed.map(str::to_owned) {
            self.open_extension_bar(typed.clone(), window, cx, |input, cx| {
                input.set_text(typed, false, cx)
            });
            return;
        }
        let id = self.extension_paste.begin(pressed_on);
        let (send, receive) = futures::channel::oneshot::channel();
        crate::primitives::text_input::read_clipboard_text(cx, move |text, _| {
            let _ = send.send(text);
        });
        cx.spawn_in(window, async move |view, cx| {
            let text = receive.await.ok().flatten();
            let _ = view.update_in(cx, |this, window, cx| {
                this.finish_extension_paste(id, text, window, cx);
            });
        })
        .detach();
    }

    fn finish_extension_paste(
        &mut self,
        id: u64,
        text: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.extension_paste.finish(id) else {
            return;
        };
        let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
            return;
        };
        if self.extension_new_tab_taking_keys(window) != Some(pending.tab) {
            return;
        }
        ardia_telemetry::counts::count("extension_new_tab_pastes");
        self.open_extension_bar(String::new(), window, cx, |input, cx| {
            input.insert_pasted(&text, cx)
        });
        if pending.enter {
            self.panel
                .input
                .update(cx, |_, cx| cx.emit(InputEvent::Submit(SubmitKind::Plain)));
        }
    }

    fn open_extension_bar(
        &mut self,
        seed: String,
        window: &mut Window,
        cx: &mut Context<Self>,
        fill: impl FnOnce(&mut TextInput, &mut Context<TextInput>),
    ) {
        let placement = self.key_placement();
        self.open_panel_placed(false, Some(seed), Some(placement), window, cx);
        self.panel.input.update(cx, fill);
        self.panel.refresh(
            &self.state,
            &self.window_id,
            false,
            ardia_state::store::now_ms(),
            cx,
        );
    }
}

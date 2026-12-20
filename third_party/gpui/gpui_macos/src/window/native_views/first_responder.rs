#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InputHolder<Id> {
    Window,
    GpuiView,
    NativeView(Id),
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Responder<Id> {
    Nothing,
    Window,
    GpuiView,
    InsideNativeView(Id),
    EnclosingGpuiView,
    Unrelated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FocusedNativeView<Id> {
    pub(super) id: Id,
    pub(super) shown: bool,
    pub(super) declined: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InputTarget<Id> {
    GpuiView,
    NativeView(Id),
}

pub(super) const FIRST_RESPONDER_REQUESTS: usize = 3;

pub(super) fn holder_of<Id>(responder: Responder<Id>) -> InputHolder<Id> {
    match responder {
        Responder::Nothing | Responder::Window | Responder::EnclosingGpuiView => {
            InputHolder::Window
        }
        Responder::GpuiView => InputHolder::GpuiView,
        Responder::InsideNativeView(id) => InputHolder::NativeView(id),
        Responder::Unrelated => InputHolder::Other,
    }
}

pub(super) fn reclaims_before_key_down<Id>(current: InputHolder<Id>) -> bool {
    matches!(current, InputHolder::Window)
}

pub(super) fn input_target_for_focus<Id: Copy + PartialEq>(
    focused: Option<FocusedNativeView<Id>>,
    current: InputHolder<Id>,
) -> Option<InputTarget<Id>> {
    let (target, holder) = match focused {
        Some(FocusedNativeView {
            id,
            shown: true,
            declined: false,
        }) => (InputTarget::NativeView(id), InputHolder::NativeView(id)),
        Some(_) | None => (InputTarget::GpuiView, InputHolder::GpuiView),
    };
    (current != InputHolder::Other && current != holder).then_some(target)
}

pub(super) fn may_take_input<Id: Copy + PartialEq>(
    requested: InputHolder<Id>,
    current: InputHolder<Id>,
    focused: Option<FocusedNativeView<Id>>,
    clicked: Option<Id>,
    voice_over_reaches_it: bool,
) -> bool {
    match requested {
        InputHolder::GpuiView => !matches!(
            focused,
            Some(FocusedNativeView { id, shown: true, .. }) if current == InputHolder::NativeView(id)
        ),
        InputHolder::NativeView(requested) => {
            focused.is_some_and(|focused| focused.id == requested)
                || clicked == Some(requested)
                || voice_over_reaches_it
        }
        InputHolder::Window | InputHolder::Other => true,
    }
}

#[cfg(any(test, kani))]
pub(super) mod model {
    use super::{
        FIRST_RESPONDER_REQUESTS, FocusedNativeView, InputHolder, InputTarget, Responder,
        holder_of, input_target_for_focus, may_take_input, reclaims_before_key_down,
    };

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) struct Window {
        pub(crate) responder: Responder<u8>,
        pub(crate) focused: Option<FocusedNativeView<u8>>,
        pub(crate) refuses: Option<u8>,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Event {
        HostTakesFirstResponder,
        AppKitDropsFirstResponder,
        TitlebarControlTakesInput,
        PressInGpuiView,
        PageAsksForInput { view: u8, clicked: bool },
        FocusGpuiContent,
        FocusNativeView { view: u8, shown: bool },
        BecomeKey,
        KeyDown,
    }

    impl Window {
        pub(crate) fn holder(&self) -> InputHolder<u8> {
            holder_of(self.responder)
        }

        fn make_first_responder(&mut self, requested: Responder<u8>, clicked: Option<u8>) {
            let wanted = holder_of(requested);
            if !may_take_input(wanted, self.holder(), self.focused, clicked, false) {
                return;
            }
            self.accept(requested);
            if let InputHolder::NativeView(view) = self.holder()
                && self.focused.is_none_or(|focused| focused.id != view)
            {
                self.focused = Some(FocusedNativeView {
                    id: view,
                    shown: true,
                    declined: false,
                });
            }
            self.reconcile();
        }

        fn accept(&mut self, requested: Responder<u8>) {
            match requested {
                Responder::InsideNativeView(view) if self.refuses == Some(view) => {
                    self.responder = Responder::Window;
                    if let Some(focused) = self.focused.as_mut().filter(|f| f.id == view) {
                        focused.declined = true;
                    }
                }
                _ => self.responder = requested,
            }
        }

        pub(crate) fn reconcile(&mut self) -> usize {
            let mut requests = 0;
            while requests < FIRST_RESPONDER_REQUESTS {
                let Some(target) = input_target_for_focus(self.focused, self.holder()) else {
                    break;
                };
                requests += 1;
                match target {
                    InputTarget::GpuiView => self.responder = Responder::GpuiView,
                    InputTarget::NativeView(view) => self.accept(Responder::InsideNativeView(view)),
                }
            }
            requests
        }

        pub(crate) fn key_down(&mut self) -> InputHolder<u8> {
            if reclaims_before_key_down(self.holder()) {
                self.reconcile();
            }
            self.holder()
        }

        pub(crate) fn apply(&mut self, event: Event) -> Option<InputHolder<u8>> {
            match event {
                Event::HostTakesFirstResponder => {
                    self.make_first_responder(Responder::EnclosingGpuiView, None)
                }
                Event::AppKitDropsFirstResponder => self.responder = Responder::Nothing,
                Event::TitlebarControlTakesInput => {
                    self.make_first_responder(Responder::Unrelated, None)
                }
                Event::PressInGpuiView => {
                    if self.focused.is_some_and(|f| f.shown) {
                        self.focused = None;
                    }
                    self.make_first_responder(Responder::GpuiView, None)
                }
                Event::PageAsksForInput { view, clicked } => {
                    let clicked = clicked.then_some(view);
                    self.make_first_responder(Responder::InsideNativeView(view), clicked);
                }
                Event::FocusGpuiContent => {
                    self.focused = None;
                    self.reconcile();
                }
                Event::FocusNativeView { view, shown } => {
                    self.focused = Some(FocusedNativeView {
                        id: view,
                        shown,
                        declined: false,
                    });
                    self.reconcile();
                }
                Event::BecomeKey => {
                    self.reconcile();
                }
                Event::KeyDown => return Some(self.key_down()),
            }
            None
        }
    }

    pub(crate) fn receives_key(window: &Window, receiver: InputHolder<u8>) -> bool {
        match receiver {
            InputHolder::Window => false,
            InputHolder::Other => window.responder == Responder::Unrelated,
            InputHolder::GpuiView => window
                .focused
                .is_none_or(|focused| !focused.shown || focused.declined),
            InputHolder::NativeView(view) => window
                .focused
                .is_some_and(|focused| focused.id == view && focused.shown && !focused.declined),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::model::{Event, Window, receives_key};
    use super::*;

    const VIEWS: [u8; 2] = [1, 2];

    fn events() -> Vec<Event> {
        let mut events = vec![
            Event::HostTakesFirstResponder,
            Event::AppKitDropsFirstResponder,
            Event::TitlebarControlTakesInput,
            Event::PressInGpuiView,
            Event::FocusGpuiContent,
            Event::BecomeKey,
            Event::KeyDown,
        ];
        for view in VIEWS {
            for clicked in [false, true] {
                events.push(Event::PageAsksForInput { view, clicked });
            }
            for shown in [false, true] {
                events.push(Event::FocusNativeView { view, shown });
            }
        }
        events
    }

    fn starts() -> Vec<Window> {
        let responders = [
            Responder::Nothing,
            Responder::Window,
            Responder::GpuiView,
            Responder::EnclosingGpuiView,
            Responder::Unrelated,
        ];
        let mut focus = vec![None];
        for id in VIEWS {
            for shown in [false, true] {
                focus.push(Some(FocusedNativeView {
                    id,
                    shown,
                    declined: false,
                }));
            }
        }
        let mut starts = Vec::new();
        for responder in responders {
            for focused in &focus {
                for refuses in [None, Some(2)] {
                    let shown_view_focused = focused.is_some_and(|f| f.shown);
                    if responder == Responder::GpuiView && shown_view_focused {
                        continue;
                    }
                    starts.push(Window {
                        responder,
                        focused: *focused,
                        refuses,
                    });
                }
            }
        }
        starts
    }

    fn walk(
        window: Window,
        depth: usize,
        events: &[Event],
        trail: &mut Vec<Event>,
        seen: &mut u64,
    ) {
        *seen += 1;
        if depth == 0 {
            return;
        }
        for event in events {
            let mut next = window;
            trail.push(*event);
            if let Some(receiver) = next.apply(*event) {
                assert!(
                    receives_key(&next, receiver),
                    "a key press reached {receiver:?} from {window:?} after {trail:?}"
                );
                assert_ne!(next.responder, Responder::EnclosingGpuiView, "{trail:?}");
                assert_ne!(next.responder, Responder::Nothing, "{trail:?}");
            }
            walk(next, depth - 1, events, trail, seen);
            trail.pop();
        }
    }

    #[test]
    fn every_key_press_in_every_reachable_window_state_reaches_the_focused_view() {
        let events = events();
        let mut seen = 0;
        for start in starts() {
            walk(start, 4, &events, &mut Vec::new(), &mut seen);
        }
        assert!(seen > 1_000_000, "{seen}");
    }

    #[test]
    fn a_host_content_view_holding_first_responder_gives_key_presses_to_gpui() {
        let mut window = Window {
            responder: Responder::EnclosingGpuiView,
            focused: None,
            refuses: None,
        };
        assert_eq!(holder_of(window.responder), InputHolder::Window);
        assert_eq!(window.key_down(), InputHolder::GpuiView);
        window.responder = Responder::EnclosingGpuiView;
        window.focused = Some(FocusedNativeView {
            id: 1,
            shown: true,
            declined: false,
        });
        assert_eq!(window.key_down(), InputHolder::NativeView(1));
    }

    #[test]
    fn only_the_window_root_is_reclaimed_before_a_key_press() {
        assert!(reclaims_before_key_down::<u8>(InputHolder::Window));
        assert!(!reclaims_before_key_down::<u8>(InputHolder::GpuiView));
        assert!(!reclaims_before_key_down(InputHolder::NativeView(1u8)));
        assert!(!reclaims_before_key_down::<u8>(InputHolder::Other));
        assert_eq!(holder_of::<u8>(Responder::Unrelated), InputHolder::Other);
        assert_eq!(holder_of::<u8>(Responder::Nothing), InputHolder::Window);
    }
}

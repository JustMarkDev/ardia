#![cfg(kani)]

mod first_responder {
    include!("../src/window/native_views/first_responder.rs");
}

use first_responder::model::{Event, Window, receives_key};
use first_responder::{
    FIRST_RESPONDER_REQUESTS, FocusedNativeView, InputHolder, Responder, holder_of,
    reclaims_before_key_down,
};

fn any_view() -> u8 {
    let view: u8 = kani::any();
    kani::assume(view == 1 || view == 2);
    view
}

fn any_responder() -> Responder<u8> {
    match kani::any::<u8>() % 6 {
        0 => Responder::Nothing,
        1 => Responder::Window,
        2 => Responder::GpuiView,
        3 => Responder::InsideNativeView(any_view()),
        4 => Responder::EnclosingGpuiView,
        _ => Responder::Unrelated,
    }
}

fn any_root_responder() -> Responder<u8> {
    match kani::any::<u8>() % 3 {
        0 => Responder::Nothing,
        1 => Responder::Window,
        _ => Responder::EnclosingGpuiView,
    }
}

fn any_focus(declined: bool) -> Option<FocusedNativeView<u8>> {
    kani::any::<bool>().then(|| FocusedNativeView {
        id: any_view(),
        shown: kani::any(),
        declined,
    })
}

fn any_refusal() -> Option<u8> {
    kani::any::<bool>().then(any_view)
}

fn any_event() -> Event {
    match kani::any::<u8>() % 9 {
        0 => Event::HostTakesFirstResponder,
        1 => Event::AppKitDropsFirstResponder,
        2 => Event::TitlebarControlTakesInput,
        3 => Event::PressInGpuiView,
        4 => Event::PageAsksForInput {
            view: any_view(),
            clicked: kani::any(),
        },
        5 => Event::FocusGpuiContent,
        6 => Event::FocusNativeView {
            view: any_view(),
            shown: kani::any(),
        },
        7 => Event::BecomeKey,
        _ => Event::KeyDown,
    }
}

#[kani::proof]
#[kani::unwind(5)]
fn a_key_press_held_by_the_window_root_reaches_the_view_gpui_focused() {
    let mut window = Window {
        responder: any_responder(),
        focused: any_focus(kani::any()),
        refuses: any_refusal(),
    };
    let before = window;
    let root = reclaims_before_key_down(window.holder());
    let receiver = window.key_down();
    if root {
        assert!(receiver != InputHolder::Window);
        assert!(receives_key(&window, receiver));
    } else {
        assert!(window == before);
    }
}

#[kani::proof]
#[kani::unwind(5)]
fn a_view_enclosing_the_gpui_view_never_keeps_keyboard_input() {
    assert!(holder_of::<u8>(Responder::EnclosingGpuiView) == InputHolder::Window);
    let mut window = Window {
        responder: Responder::EnclosingGpuiView,
        focused: any_focus(kani::any()),
        refuses: any_refusal(),
    };
    let requests = window.reconcile();
    assert!(requests <= FIRST_RESPONDER_REQUESTS);
    assert!(window.responder != Responder::EnclosingGpuiView);
    assert!(window.responder != Responder::Nothing);
    assert!(window.responder != Responder::Window);
}

#[kani::proof]
#[kani::unwind(6)]
fn every_key_press_after_a_background_open_reaches_the_view_gpui_focused() {
    let mut window = Window {
        responder: any_root_responder(),
        focused: any_focus(false),
        refuses: any_refusal(),
    };
    for _ in 0..3 {
        if let Some(receiver) = window.apply(any_event()) {
            assert!(receives_key(&window, receiver));
        }
    }
    let receiver = window.key_down();
    assert!(receives_key(&window, receiver));
}

use std::cell::Cell;
use std::rc::Rc;

use ardia_state::TabId;
use ardia_state::actions::PageUpdate;
use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    TestAppContext, Window, div, px,
};

use super::ambient_frames::step;
use super::support::{Browser, FRAME, SteppedClock};
use crate::chrome_slots::{self, Composition, SlotId, view_contribution};

const SETTLE_FRAMES: usize = 30;

struct Counted {
    renders: Rc<Cell<u64>>,
}

impl Render for Counted {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.renders.set(self.renders.get() + 1);
        div().w(px(24.)).h(px(24.)).child(div().size_full())
    }
}

fn settled(cx: &mut TestAppContext) -> Browser {
    let browser = Browser::open(cx);
    settle(&browser, cx);
    browser
}

fn settle(browser: &Browser, cx: &mut TestAppContext) {
    for _ in 0..SETTLE_FRAMES {
        step(browser, cx, FRAME);
    }
}

fn root_renders(browser: &Browser, cx: &mut TestAppContext) -> u64 {
    browser.view(cx, |view| view.root_renders())
}

fn plugin(
    browser: &Browser,
    cx: &mut TestAppContext,
    slot: SlotId,
) -> (Entity<Counted>, Rc<Cell<u64>>, chrome_slots::SlotHandle) {
    let renders = Rc::new(Cell::new(0));
    let counted = Rc::clone(&renders);
    let view = cx.update(|cx| cx.new(|_| Counted { renders: counted }));
    let handle = cx.update(|cx| {
        chrome_slots::register(
            view_contribution("counted", slot, Composition::Append, view.clone().into()),
            cx,
        )
    });
    browser.redraw(cx);
    settle(browser, cx);
    (view, renders, handle)
}

#[gpui::test]
fn a_pane_redrawn_on_its_own_leaves_the_browser_window_spliced(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = settled(cx);
    let shown = browser.update(cx, |view, _, cx| {
        view.pane_ids()
            .into_iter()
            .zip(view.pane_render_counts(cx))
            .filter(|(_, (renders, _))| *renders > 0)
            .map(|(pane, _)| pane)
            .collect::<Vec<_>>()
    });
    assert!(shown.len() >= 2, "the sidebar and card panes are shown");
    for pane in shown {
        let drawn = browser.update(cx, |view, _, cx| view.pane_render_counts(cx));
        let roots = root_renders(&browser, cx);
        cx.update(|cx| cx.notify(pane));
        step(&browser, cx, FRAME);
        let after = browser.update(cx, |view, _, cx| view.pane_render_counts(cx));
        assert_ne!(after, drawn, "the notified pane draws again");
        assert_eq!(
            root_renders(&browser, cx) - roots,
            0,
            "a pane redrawn on its own splices the browser window around it"
        );
    }
}

#[gpui::test]
fn a_plugin_view_redrawn_on_its_own_leaves_the_browser_window_spliced(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for slot in [SlotId::WindowRoot, SlotId::SidebarFooter] {
        let browser = settled(cx);
        let (view, renders, handle) = plugin(&browser, cx, slot);
        assert!(renders.get() > 0, "the {slot:?} plugin view is drawn");
        for _ in 0..3 {
            let (drawn, roots) = (renders.get(), root_renders(&browser, cx));
            cx.update(|cx| view.update(cx, |_, cx| cx.notify()));
            step(&browser, cx, FRAME);
            assert_eq!(
                renders.get(),
                drawn + 1,
                "the {slot:?} plugin view draws again"
            );
            assert_eq!(
                root_renders(&browser, cx) - roots,
                0,
                "a {slot:?} plugin view redrawn on its own splices the browser window around it"
            );
        }
        cx.update(|cx| assert!(handle.dispose(cx)));
        browser.remove_window(cx);
    }
}

#[gpui::test]
fn a_store_change_the_panes_draw_still_renders_the_browser_window(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = settled(cx);
    let tab: TabId = browser.active();
    let roots = root_renders(&browser, cx);
    browser.update_page(
        cx,
        &tab,
        PageUpdate {
            title: Some("Renamed in place".into()),
            ..PageUpdate::default()
        },
    );
    step(&browser, cx, FRAME);
    assert!(
        root_renders(&browser, cx) > roots,
        "the panes are placed from the store state the browser window hands them, so it renders"
    );
    assert_eq!(
        browser.view(cx, |view| view
            .sidebar_drawn()
            .and_then(|state| state.tab(tab.as_str()).map(|t| t.title.clone()))),
        Some("Renamed in place".into()),
        "the sidebar draws the new title"
    );
}

#[gpui::test]
fn a_hover_card_left_by_a_sidebar_scroll_still_renders_the_browser_window(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = settled(cx);
    let window = browser.window.as_str().to_owned();
    let left = Rc::new(Cell::new(false));
    let seen = Rc::clone(&left);
    crate::sidebar::hover_card::set_leave_hook(
        &window,
        browser.active(),
        Rc::new(move |_, _| seen.set(true)),
    );
    let sidebar = browser.update(cx, |view, _, _| view.pane_ids()[0]);
    let roots = root_renders(&browser, cx);
    crate::sidebar::scroll_hold::note_scrolled(&window, crate::sidebar::motion_clock::now());
    cx.update(|cx| cx.notify(sidebar));
    step(&browser, cx, FRAME);
    assert!(
        left.get(),
        "the browser window runs the card's leave once the sidebar scrolls"
    );
    assert!(root_renders(&browser, cx) > roots);
    let roots = root_renders(&browser, cx);
    cx.update(|cx| cx.notify(sidebar));
    step(&browser, cx, FRAME);
    assert_eq!(
        root_renders(&browser, cx) - roots,
        0,
        "once the leave ran, a sidebar redraw splices the browser window again"
    );
}

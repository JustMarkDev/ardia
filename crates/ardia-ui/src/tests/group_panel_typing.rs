use std::time::Duration;

use ardia_state::{Action, GroupId, TabId};
use gpui::EntityInputHandler;
use gpui::{Modifiers, Pixels, Point, TestAppContext, VisualTestContext, point, px};

use super::nested_fold::set_folded;
use super::support::{Browser, SteppedClock};
use crate::sidebar::group_list::{
    group_panel_input_focused, group_panel_key, group_panel_palette, group_panel_query,
    group_panel_rows, group_panel_search_input, group_panel_selected_row,
};
use crate::sidebar::hover_card::{holds_card, shown_tab};

struct Folded {
    browser: Browser,
    group: GroupId,
    page: TabId,
    views: std::cell::RefCell<Vec<std::rc::Rc<u64>>>,
    _clock: SteppedClock,
}

impl Folded {
    fn open(cx: &mut TestAppContext) -> Folded {
        let clock = SteppedClock::start();
        let browser = Browser::open(cx);
        let tabs: Vec<TabId> = [
            "https://alpha.test/",
            "https://beta.test/",
            "https://gamma.test/",
        ]
        .iter()
        .map(|url| browser.new_tab(cx, url))
        .collect();
        let page = browser.new_tab(cx, "https://outside.test/");
        browser.act(
            cx,
            Action::GroupTabs {
                tabs,
                name: "Folded".into(),
                pinned: false,
            },
        );
        browser.redraw(cx);
        let group = browser
            .state()
            .groups
            .values()
            .find(|g| g.name == "Folded")
            .map(|g| g.id.clone())
            .expect("the group");
        set_folded(&browser, cx, &group, true);
        browser.settle_rows(cx);
        Folded {
            browser,
            group,
            page,
            views: std::cell::RefCell::new(Vec::new()),
            _clock: clock,
        }
    }

    fn with_focused_page(cx: &mut TestAppContext) -> Folded {
        let folded = Folded::open(cx);
        folded.give_native_view(cx, &folded.page);
        let page = folded.page.clone();
        folded
            .browser
            .handle
            .update(cx, |view, window, cx| view.natives.focus(&page, window, cx))
            .expect("the window is open");
        cx.run_until_parked();
        assert!(folded.page_focused(cx), "the page starts with the keyboard");
        folded
    }

    fn give_native_view(&self, cx: &mut TestAppContext, tab: &TabId) {
        let view = std::rc::Rc::new(0u64);
        let pointer = std::rc::Rc::as_ptr(&view).cast_mut();
        self.views.borrow_mut().push(view);
        self.browser.host.set_native_views(
            tab.clone(),
            Some(ardia_engine::NativeViewHandle(pointer.cast())),
            None,
        );
        self.browser.redraw(cx);
    }

    fn key(&self) -> TabId {
        group_panel_key(&self.group)
    }

    fn window(&self) -> String {
        self.browser.window.as_str().to_owned()
    }

    fn visual(&self, cx: &mut TestAppContext) -> VisualTestContext {
        VisualTestContext::from_window(self.browser.handle.into(), cx)
    }

    fn header(&self, cx: &mut TestAppContext) -> Point<Pixels> {
        self.browser
            .bounds(cx, "group-header")
            .expect("the header")
            .center()
    }

    fn hover_header(&self, cx: &mut TestAppContext) -> VisualTestContext {
        let header = self.header(cx);
        let mut visual = self.visual(cx);
        visual.simulate_mouse_move(header, None, Modifiers::none());
        visual.run_until_parked();
        visual.simulate_mouse_move(header + point(px(2.), px(0.)), None, Modifiers::none());
        wait_for_panel(&mut visual);
        visual
    }

    fn query(&self, visual: &mut VisualTestContext) -> Option<String> {
        let (window, key) = (self.window(), self.key());
        visual.update(|_, cx| group_panel_query(&window, &key, cx))
    }

    fn field_focused(&self, visual: &mut VisualTestContext) -> bool {
        let (window, key) = (self.window(), self.key());
        visual.update(|w, cx| group_panel_input_focused(&window, &key, w, cx))
    }

    fn page_focused(&self, cx: &mut TestAppContext) -> bool {
        self.tab_focused(cx, &self.page)
    }

    fn tab_focused(&self, cx: &mut TestAppContext, tab: &TabId) -> bool {
        let page = tab.clone();
        self.browser
            .handle
            .update(cx, |view, window, cx| {
                view.natives
                    .focus_handle(&page, cx)
                    .is_some_and(|handle| handle.is_focused(window))
            })
            .expect("the window is open")
    }

    fn shown(&self) -> bool {
        shown_tab(&self.window()) == Some(self.key())
    }
}

#[gpui::test]
fn a_shown_group_panel_replaces_a_pending_custom_icon_without_another_hover(
    cx: &mut TestAppContext,
) {
    use crate::primitives::favicon::{Favicon, cached_data_uri, start_data_uri_decoder};
    use crate::sidebar::group_list::{group_panel_body, panel::GroupPanel};

    let folded = Folded::open(cx);
    let tab = folded.browser.state().groups[&folded.group].tab_ids[0].clone();
    let uri = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='16' height='16'><rect width='16' height='16' fill='blue'/></svg>";
    folded.browser.act(
        cx,
        Action::SetTabIcon {
            tab: tab.clone(),
            icon: Some(uri.to_owned()),
        },
    );
    let mut visual = folded.hover_header(cx);
    let panel = group_panel_body(&folded.window(), &folded.key())
        .unwrap()
        .downcast::<GroupPanel>()
        .unwrap();
    visual.update(|_, cx| {
        assert!(matches!(
            panel.read(cx).favicon_of(&tab),
            Some(Favicon::Letter(_))
        ));
        start_data_uri_decoder(cx, |_, _| {});
        assert!(cached_data_uri(uri).is_none());
    });
    visual.run_until_parked();
    let image = cached_data_uri(uri).expect("the background decoder finished");
    visual.update(|_, cx| {
        assert!(matches!(
            panel.read(cx).favicon_of(&tab),
            Some(Favicon::Image(shown)) if std::sync::Arc::ptr_eq(shown, &image)
        ));
    });
}

fn wait_for_panel(visual: &mut VisualTestContext) {
    let mut waited = 0;
    while visual.debug_bounds("group-panel").is_none() {
        visual.executor().advance_clock(Duration::from_millis(10));
        visual.run_until_parked();
        waited += 10;
        assert!(waited < 2000, "the panel shows once the pointer rests");
    }
    let_frames_pass(visual);
}

fn let_frames_pass(visual: &mut VisualTestContext) {
    for _ in 0..30 {
        visual.executor().advance_clock(Duration::from_millis(16));
        crate::sidebar::motion_clock::advance(Duration::from_millis(16));
        visual.run_until_parked();
    }
}

fn glide(visual: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    for i in 1..=20 {
        let t = i as f32 / 20.0;
        let at = point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
        visual.simulate_mouse_move(at, None, Modifiers::none());
        visual.run_until_parked();
    }
}

fn leave_behind(visual: &mut VisualTestContext, header: Point<Pixels>) {
    visual.simulate_mouse_move(point(px(1.), header.y), None, Modifiers::none());
}

#[gpui::test]
fn typing_in_a_folded_groups_panel_keeps_the_panel_open(cx: &mut TestAppContext) {
    let folded = Folded::open(cx);
    let header = folded.header(cx);
    let mut visual = folded.hover_header(cx);
    let panel = visual.debug_bounds("group-panel").expect("panel").center();
    glide(&mut visual, header, panel);
    let_frames_pass(&mut visual);
    assert!(folded.shown(), "the panel is up");

    visual.simulate_input("be");
    let_frames_pass(&mut visual);
    assert_eq!(
        folded.query(&mut visual),
        Some("be".to_owned()),
        "the keys reached the panel's search field"
    );
    assert!(
        folded.shown(),
        "typing with the pointer resting on the panel keeps it open"
    );
}

#[gpui::test]
fn the_panel_takes_typing_while_the_pointer_rests_on_the_folder(cx: &mut TestAppContext) {
    let folded = Folded::with_focused_page(cx);
    let header = folded.header(cx);
    let mut visual = folded.hover_header(cx);
    assert!(
        folded.field_focused(&mut visual),
        "the search field is ready for typing as soon as the panel shows"
    );

    visual.simulate_input("be");
    let_frames_pass(&mut visual);
    assert_eq!(
        folded.query(&mut visual),
        Some("be".to_owned()),
        "keys typed over the folder go to the panel's search field"
    );
    assert!(
        folded.shown(),
        "typing with the pointer resting on the folder keeps the panel open"
    );

    leave_behind(&mut visual, header);
    let_frames_pass(&mut visual);
    assert!(
        visual.debug_bounds("group-panel").is_none(),
        "leaving the folder closes the panel"
    );
    assert!(
        folded.page_focused(cx),
        "the page gets the keyboard back once the panel closes"
    );
}

#[gpui::test]
fn a_page_field_being_typed_in_keeps_the_keyboard(cx: &mut TestAppContext) {
    let folded = Folded::with_focused_page(cx);
    folded
        .browser
        .host
        .set_page_editing_text(&folded.page, Some(true));
    let mut visual = folded.hover_header(cx);
    assert!(
        !folded.field_focused(&mut visual),
        "the panel doesn't take the keyboard from a page text field"
    );
    visual.simulate_input("be");
    let_frames_pass(&mut visual);
    assert_eq!(
        folded.query(&mut visual),
        Some(String::new()),
        "keys meant for the page don't land in the panel"
    );
    assert!(folded.page_focused(cx), "the page keeps the keyboard");
}

#[gpui::test]
fn a_page_whose_editing_state_is_unknown_keeps_the_keyboard(cx: &mut TestAppContext) {
    let folded = Folded::with_focused_page(cx);
    folded
        .browser
        .host
        .set_page_editing_text(&folded.page, None);
    let mut visual = folded.hover_header(cx);
    assert!(
        !folded.field_focused(&mut visual),
        "a page the engine can't answer for keeps the keyboard"
    );
    assert!(folded.page_focused(cx), "the page keeps the keyboard");
}

#[gpui::test]
fn another_focused_control_keeps_the_keyboard(cx: &mut TestAppContext) {
    let folded = Folded::open(cx);
    let other = folded
        .browser
        .handle
        .update(cx, |_, window, cx| {
            let other = cx.focus_handle();
            window.focus(&other, cx);
            other
        })
        .expect("the window is open");
    let mut visual = folded.hover_header(cx);
    assert!(
        !folded.field_focused(&mut visual),
        "the panel takes the keyboard only from the page or the window itself"
    );
    assert!(
        visual.update(|w, _| other.is_focused(w)),
        "the control that had the keyboard keeps it"
    );
}

#[gpui::test]
fn escape_closes_the_panel_and_gives_the_page_its_keys_back(cx: &mut TestAppContext) {
    let folded = Folded::with_focused_page(cx);
    let mut visual = folded.hover_header(cx);
    visual.simulate_input("be");
    let_frames_pass(&mut visual);

    visual.simulate_keystrokes("escape");
    assert!(!folded.shown(), "Escape closes the panel");
    assert!(
        folded.page_focused(cx),
        "Escape hands the keyboard straight back to the page"
    );
    let_frames_pass(&mut visual);
    assert!(visual.debug_bounds("group-panel").is_none());
}

#[gpui::test]
fn a_click_on_the_search_field_just_after_escape_leaves_the_keyboard_with_the_page(
    cx: &mut TestAppContext,
) {
    let folded = Folded::with_focused_page(cx);
    let header = folded.header(cx);
    let mut visual = folded.hover_header(cx);
    let panel = visual.debug_bounds("group-panel").expect("panel");
    let field = point(panel.center().x, panel.origin.y + px(22.));
    glide(&mut visual, header, field);
    let_frames_pass(&mut visual);
    assert!(
        folded.field_focused(&mut visual),
        "the field has the keyboard"
    );

    visual.simulate_keystrokes("escape");
    visual.simulate_mouse_down(field, gpui::MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_up(field, gpui::MouseButton::Left, Modifiers::none());
    assert!(
        !folded.field_focused(&mut visual),
        "a press on the closing panel's field doesn't take the keyboard back"
    );
    assert!(folded.page_focused(cx), "the page keeps the keyboard");
}

#[gpui::test]
fn enter_while_the_panel_fades_out_picks_nothing(cx: &mut TestAppContext) {
    let folded = Folded::with_focused_page(cx);
    let header = folded.header(cx);
    let active = folded.browser.active();
    let mut visual = folded.hover_header(cx);
    let panel = visual.debug_bounds("group-panel").expect("panel");
    let first_row = point(panel.center().x, panel.origin.y + px(80.));
    visual.simulate_input("be");
    let_frames_pass(&mut visual);

    leave_behind(&mut visual, header);
    visual.run_until_parked();
    assert!(!folded.shown(), "the panel is on its way out");
    visual.simulate_keystrokes("enter");
    let field = point(panel.center().x, panel.origin.y + px(22.));
    visual.simulate_mouse_move(field, None, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_click(field, Modifiers::none());
    visual.run_until_parked();
    assert!(
        folded.page_focused(cx),
        "a click on the fading panel's field leaves the keyboard with the page"
    );
    visual.simulate_mouse_move(first_row, None, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_click(first_row, Modifiers::none());
    visual.run_until_parked();
    assert!(
        !folded.field_focused(&mut visual),
        "a click on the fading panel doesn't take the keyboard back"
    );
    let_frames_pass(&mut visual);
    assert_eq!(
        folded.browser.active(),
        active,
        "a key or click while the panel fades doesn't open one of its tabs"
    );
    assert!(folded.page_focused(cx), "the page has the keyboard");
}

#[gpui::test]
fn coming_back_to_the_folder_from_its_panel_keeps_the_search(cx: &mut TestAppContext) {
    let folded = Folded::open(cx);
    let header = folded.header(cx);
    let mut visual = folded.hover_header(cx);
    let panel = visual.debug_bounds("group-panel").expect("panel").center();
    glide(&mut visual, header, panel);
    visual.simulate_input("be");
    let_frames_pass(&mut visual);

    glide(&mut visual, panel, header);
    let mut waited = 0;
    while !folded.shown() || !folded.field_focused(&mut visual) {
        visual.executor().advance_clock(Duration::from_millis(10));
        crate::sidebar::motion_clock::advance(Duration::from_millis(10));
        visual.run_until_parked();
        waited += 10;
        assert!(waited < 3000, "the panel comes back with its field ready");
    }
    visual.simulate_input("t");
    let_frames_pass(&mut visual);
    assert_eq!(
        folded.query(&mut visual),
        Some("bet".to_owned()),
        "going back to the folder keeps the search and lets you go on typing"
    );
}

#[gpui::test]
fn the_group_panel_shows_with_the_tab_hover_menu_turned_off(cx: &mut TestAppContext) {
    let folded = Folded::open(cx);
    folded.browser.act(
        cx,
        Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("showTabHoverMenu", false),
            from_sync: false,
        },
    );
    folded.browser.redraw(cx);
    let _visual = folded.hover_header(cx);
    assert!(
        folded.shown(),
        "a folded group's panel shows on hover whatever the tab hover menu setting says"
    );
}

#[gpui::test]
fn the_page_gets_the_keyboard_back_as_soon_as_the_panel_starts_to_leave(cx: &mut TestAppContext) {
    let folded = Folded::with_focused_page(cx);
    let header = folded.header(cx);
    let mut visual = folded.hover_header(cx);
    assert!(
        folded.field_focused(&mut visual),
        "the field has the keyboard"
    );

    leave_behind(&mut visual, header);
    assert!(!folded.shown(), "the panel is on its way out");
    assert!(
        folded.page_focused(cx),
        "the keyboard is back on the page before the fading panel paints again"
    );
}

#[gpui::test]
fn coming_back_to_the_folder_shows_the_groups_current_tabs(cx: &mut TestAppContext) {
    let folded = Folded::open(cx);
    let header = folded.header(cx);
    let mut visual = folded.hover_header(cx);
    let panel = visual.debug_bounds("group-panel").expect("panel").center();
    glide(&mut visual, header, panel);
    let_frames_pass(&mut visual);
    let gone = folded.browser.state().groups[&folded.group].tab_ids[0].clone();
    folded.browser.act(
        cx,
        Action::CloseTabs {
            tabs: vec![gone.clone()],
            last_closes_window: false,
        },
    );
    let mut visual = folded.visual(cx);
    let_frames_pass(&mut visual);

    glide(&mut visual, panel, header);
    let mut waited = 0;
    while !folded.shown() {
        visual.executor().advance_clock(Duration::from_millis(10));
        crate::sidebar::motion_clock::advance(Duration::from_millis(10));
        visual.run_until_parked();
        waited += 10;
        assert!(waited < 3000, "the panel comes back");
    }
    let (window, key) = (folded.window(), folded.key());
    let rows = visual
        .update(|_, cx| group_panel_rows(&window, &key, cx))
        .expect("the panel");
    assert!(
        !rows.contains(&gone),
        "a tab that left the group is gone from the panel: {rows:?}"
    );
    assert_eq!(rows.len(), 2, "the group's other tabs are still listed");
}

fn come_back(
    folded: &Folded,
    visual: &mut VisualTestContext,
    from: Point<Pixels>,
    header: Point<Pixels>,
) {
    glide(visual, from, header);
    let mut waited = 0;
    while !folded.shown() || !folded.field_focused(visual) {
        visual.executor().advance_clock(Duration::from_millis(10));
        crate::sidebar::motion_clock::advance(Duration::from_millis(10));
        visual.run_until_parked();
        waited += 10;
        assert!(waited < 3000, "the panel comes back with its field ready");
    }
}

#[gpui::test]
fn enter_after_the_panel_drops_a_tab_opens_the_highlighted_row(cx: &mut TestAppContext) {
    let folded = Folded::open(cx);
    let header = folded.header(cx);
    let mut visual = folded.hover_header(cx);
    let panel = visual.debug_bounds("group-panel").expect("panel");
    let field = point(panel.center().x, panel.origin.y + px(22.));
    glide(&mut visual, header, field);
    visual.simulate_keystrokes("down down");
    let_frames_pass(&mut visual);
    let (window, key) = (folded.window(), folded.key());
    let rows = visual
        .update(|_, cx| group_panel_rows(&window, &key, cx))
        .expect("the panel");
    assert_eq!(
        visual.update(|_, cx| group_panel_selected_row(&window, &key, cx)),
        Some(rows[2].clone()),
        "the last row is highlighted"
    );
    folded.browser.act(
        cx,
        Action::CloseTabs {
            tabs: vec![rows[0].clone()],
            last_closes_window: false,
        },
    );
    let mut visual = folded.visual(cx);
    let_frames_pass(&mut visual);

    come_back(&folded, &mut visual, field, header);
    let highlighted = visual
        .update(|_, cx| group_panel_selected_row(&window, &key, cx))
        .expect("a row stays highlighted after the panel drops a tab");
    visual.simulate_keystrokes("enter");
    let_frames_pass(&mut visual);
    assert_eq!(
        folded.browser.active(),
        highlighted,
        "Enter opens the row the panel highlights"
    );
}

#[gpui::test]
fn coming_back_to_the_folder_shows_the_panel_in_the_current_appearance(cx: &mut TestAppContext) {
    let folded = Folded::open(cx);
    let appearance = |browser: &Browser, cx: &mut TestAppContext, mode: &str| {
        browser.act(
            cx,
            Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new()
                    .set("appearance", mode)
                    .set("spacesFollowAppearance", false),
                from_sync: false,
            },
        );
        browser.redraw(cx);
    };
    appearance(&folded.browser, cx, "dark");
    let header = folded.header(cx);
    let mut visual = folded.hover_header(cx);
    let panel = visual.debug_bounds("group-panel").expect("panel").center();
    glide(&mut visual, header, panel);
    let_frames_pass(&mut visual);
    let (window, key) = (folded.window(), folded.key());
    let dark = visual
        .update(|_, cx| group_panel_palette(&window, &key, cx))
        .expect("the panel");

    appearance(&folded.browser, cx, "light");
    let mut visual = folded.visual(cx);
    let_frames_pass(&mut visual);
    come_back(&folded, &mut visual, panel, header);
    let now = visual
        .update(|_, cx| group_panel_palette(&window, &key, cx))
        .expect("the panel");
    assert_ne!(
        now.popover_fill, dark.popover_fill,
        "the panel takes the new appearance when you come back to it"
    );
}

#[gpui::test]
fn enter_opens_the_highlighted_tab_and_hands_it_the_keyboard(cx: &mut TestAppContext) {
    let folded = Folded::with_focused_page(cx);
    let members = folded.browser.state().groups[&folded.group].tab_ids.clone();
    for tab in &members {
        folded.give_native_view(cx, tab);
    }
    let mut visual = folded.hover_header(cx);
    assert!(
        folded.field_focused(&mut visual),
        "the field has the keyboard"
    );
    visual.simulate_keystrokes("down");
    let (window, key) = (folded.window(), folded.key());
    let chosen = visual
        .update(|_, cx| group_panel_selected_row(&window, &key, cx))
        .expect("a row is highlighted");

    assert!(
        !folded.tab_focused(cx, &chosen),
        "the highlighted tab doesn't have the keyboard before Enter"
    );

    visual.simulate_keystrokes("enter");
    assert_eq!(
        folded.browser.active(),
        chosen,
        "Enter opens the highlighted row"
    );
    assert!(!folded.shown(), "Enter puts the panel away");
    assert!(
        !folded.field_focused(&mut visual),
        "the panel's field lets go of the keyboard"
    );
    let mut waited = 0;
    while !folded.tab_focused(cx, &chosen) {
        let_frames_pass(&mut visual);
        waited += 480;
        assert!(waited < 3000, "the opened tab gets the keyboard");
    }
    assert!(
        !folded.page_focused(cx),
        "the page that had the keyboard lets go of it"
    );

    visual.simulate_input("x");
    let_frames_pass(&mut visual);
    assert_eq!(
        folded.query(&mut visual),
        Some(String::new()),
        "typing after Enter goes to the opened page, not the panel"
    );
    assert!(
        visual.debug_bounds("group-panel").is_none(),
        "the panel stays away"
    );
}

#[gpui::test]
fn tab_while_the_panel_fades_out_skips_its_search_field(cx: &mut TestAppContext) {
    let folded = Folded::open(cx);
    let header = folded.header(cx);
    let mut visual = folded.hover_header(cx);
    visual.simulate_input("be");
    let_frames_pass(&mut visual);
    assert_eq!(folded.query(&mut visual), Some("be".to_owned()));

    leave_behind(&mut visual, header);
    visual.run_until_parked();
    assert!(!folded.shown(), "the panel is on its way out");
    assert!(
        visual.debug_bounds("group-panel").is_some(),
        "the panel is still fading"
    );
    assert!(
        visual.debug_bounds("group-panel-search-text").is_some(),
        "the fading panel shows its search as plain text"
    );
    folded
        .browser
        .handle
        .update(cx, |view, window, cx| window.focus(&view.focus, cx))
        .expect("the window is open");
    for _ in 0..32 {
        visual.simulate_keystrokes("tab");
        visual.run_until_parked();
        assert!(
            !folded.field_focused(&mut visual),
            "Tab never lands on the fading panel's search field"
        );
    }
    visual.simulate_input("x");
    visual.run_until_parked();
    assert_eq!(
        folded.query(&mut visual),
        Some("be".to_owned()),
        "keys while the panel fades don't change its search"
    );

    let (window, key) = (folded.window(), folded.key());
    let field = visual
        .update(|_, cx| group_panel_search_input(&window, &key, cx))
        .expect("the fading panel");
    visual.update(|window, cx| {
        field.update(cx, |input, cx| {
            input.replace_text_in_range(None, "late", window, cx)
        })
    });
    visual.run_until_parked();
    assert_eq!(
        folded.query(&mut visual),
        Some("be".to_owned()),
        "a late edit while the panel fades doesn't change its search"
    );
    assert_eq!(
        visual.update(|_, cx| field.read(cx).text().to_owned()),
        "be",
        "the field goes back to the search the panel kept"
    );
}

#[gpui::test]
fn opening_the_group_under_its_panel_puts_the_panel_away(cx: &mut TestAppContext) {
    let folded = Folded::with_focused_page(cx);
    let header = folded.header(cx);
    let mut visual = folded.hover_header(cx);
    assert!(
        folded.field_focused(&mut visual),
        "the field has the keyboard"
    );
    visual.simulate_input("be");
    let_frames_pass(&mut visual);

    set_folded(&folded.browser, cx, &folded.group, false);
    let mut visual = folded.visual(cx);
    let_frames_pass(&mut visual);
    let (window, key) = (folded.window(), folded.key());
    assert!(!folded.shown(), "opening the group puts its panel away");
    assert!(
        !holds_card(&window, &key),
        "nothing is left waiting to bring the panel back"
    );
    assert_eq!(
        folded.query(&mut visual),
        None,
        "the put-away panel is forgotten"
    );
    assert!(
        folded.page_focused(cx),
        "the page gets the keyboard back once the panel goes"
    );

    set_folded(&folded.browser, cx, &folded.group, true);
    let mut visual = folded.visual(cx);
    let_frames_pass(&mut visual);
    assert_ne!(
        folded.query(&mut visual),
        Some("be".to_owned()),
        "folding the group again under the pointer doesn't bring the old panel back"
    );

    leave_behind(&mut visual, header);
    let_frames_pass(&mut visual);
    let mut visual = folded.hover_header(cx);
    assert!(
        folded.shown(),
        "hovering the folder again shows a fresh panel"
    );
    assert!(
        folded.field_focused(&mut visual),
        "the fresh panel's field takes the keyboard"
    );
    assert_eq!(
        folded.query(&mut visual),
        Some(String::new()),
        "the fresh panel starts with an empty search"
    );
    visual.simulate_input("ga");
    let_frames_pass(&mut visual);
    assert_eq!(folded.query(&mut visual), Some("ga".to_owned()));
}

#[gpui::test]
fn leaving_the_panel_onto_the_page_dismisses_it_and_returns_focus(cx: &mut TestAppContext) {
    let folded = Folded::with_focused_page(cx);
    let header = folded.header(cx);
    let page = folded
        .browser
        .bounds(cx, "page")
        .expect("the page")
        .center();
    let mut visual = folded.hover_header(cx);
    let panel = visual.debug_bounds("group-panel").expect("panel").center();
    glide(&mut visual, header, panel);
    let_frames_pass(&mut visual);
    assert!(folded.shown(), "the panel stays up while hovered");
    assert!(
        folded.field_focused(&mut visual),
        "the panel field has the keyboard while hovered"
    );

    glide(&mut visual, panel, page);
    let_frames_pass(&mut visual);
    assert!(
        !folded.shown(),
        "leaving the panel onto the page dismisses it"
    );
    assert!(
        visual.debug_bounds("group-panel").is_none(),
        "the panel fades away after the pointer leaves it"
    );
    assert!(
        folded.page_focused(cx),
        "the page gets the keyboard back once the pointer leaves the panel"
    );
}

#[gpui::test]
fn clicking_the_page_while_the_panel_is_open_dismisses_it_immediately(cx: &mut TestAppContext) {
    let folded = Folded::with_focused_page(cx);
    let page = folded
        .browser
        .bounds(cx, "page")
        .expect("the page")
        .center();
    let mut visual = folded.hover_header(cx);
    assert!(folded.shown(), "the panel is open");
    assert!(
        folded.field_focused(&mut visual),
        "the panel field has the keyboard"
    );

    visual.simulate_mouse_move(page, None, Modifiers::none());
    visual.simulate_mouse_down(page, gpui::MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_up(page, gpui::MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert!(
        !folded.shown(),
        "clicking outside the panel dismisses it without waiting for the leave grace"
    );
    assert!(
        folded.page_focused(cx),
        "clicking the page returns the keyboard to the page right away"
    );
    let_frames_pass(&mut visual);
    assert!(
        visual.debug_bounds("group-panel").is_none(),
        "the panel finishes leaving after an outside click"
    );
}

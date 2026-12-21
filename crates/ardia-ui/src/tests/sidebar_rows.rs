use std::ops::Deref;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_state::actions::PageUpdate;
use ardia_state::model::{Orientation, TabPin};
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::Popover;
use ardia_state::{Action, NewTab, TabId};
use ardia_theme::{IconTheme, ProfileColor, RgbaColor, layout};
use gpui::{
    Bounds, Modifiers, MouseButton, MouseDownEvent, Pixels, Point, RenderImage, ScrollPhase,
    TestAppContext, VisualTestContext, point, px,
};
use serde_json::{Value, json};

use super::support::{Browser, SteppedClock, release, swipe_event};
use crate::mock::HostCall;
use crate::msg::Msg;
use crate::sidebar::{dock_drag, drag, drag_motion, hover_card, pager, strip_hover, strip_layout};
use crate::window::hover_hold;

fn sel(prefix: &str, tab: &TabId) -> &'static str {
    Box::leak(format!("{prefix}:{}", tab.as_str()).into_boxed_str())
}

struct H(Browser);

impl Deref for H {
    type Target = Browser;

    fn deref(&self) -> &Browser {
        &self.0
    }
}

impl H {
    fn open(cx: &mut TestAppContext) -> Self {
        Self(Browser::open(cx))
    }

    fn open_tabs<const N: usize>(cx: &mut TestAppContext, urls: [&str; N]) -> (Self, [TabId; N]) {
        let b = Self::open(cx);
        let tabs = urls.map(|u| b.new_tab(cx, u));
        (b, tabs)
    }

    fn open_hosts<const N: usize>(cx: &mut TestAppContext, hosts: [&str; N]) -> (Self, [TabId; N]) {
        let b = Self::open(cx);
        let tabs = hosts.map(|h| b.new_tab(cx, &format!("https://{h}.test/")));
        (b, tabs)
    }

    fn shown(&self, cx: &mut TestAppContext, s: &'static str) -> bool {
        self.bounds(cx, s).is_some()
    }

    fn rect(&self, cx: &mut TestAppContext, s: &'static str) -> Bounds<Pixels> {
        self.bounds(cx, s).unwrap_or_else(|| panic!("{s} missing"))
    }

    fn box_of(&self, cx: &mut TestAppContext, prefix: &str, tab: &TabId) -> Bounds<Pixels> {
        self.rect(cx, sel(prefix, tab))
    }

    fn row(&self, cx: &mut TestAppContext, tab: &TabId) -> Bounds<Pixels> {
        self.box_of(cx, "tab-row", tab)
    }

    fn order(&self) -> Vec<TabId> {
        self.state()
            .window(self.window.as_str())
            .map(|w| w.tab_ids.clone())
            .unwrap_or_default()
    }

    fn pin_of(&self, tab: &TabId) -> Option<TabPin> {
        self.state().tab(tab.as_str()).and_then(|t| t.pin.clone())
    }

    fn is_tile(&self, tab: &TabId) -> bool {
        matches!(self.pin_of(tab), Some(TabPin::Tile { .. }))
    }

    fn pin_tabs(&self, cx: &mut TestAppContext, tabs: &[&TabId], pin: TabPin) {
        for &tab in tabs {
            self.set_pin(cx, tab, Some(pin.clone()));
        }
    }

    fn activate(&self, cx: &mut TestAppContext, tab: &TabId) {
        self.activate_tab(cx, tab);
    }

    fn send(&self, cx: &mut TestAppContext, msg: Msg) {
        self.update(cx, |v, w, cx| v.handle(msg, w, cx));
        cx.run_until_parked();
    }

    fn set(&self, cx: &mut TestAppContext, pairs: &[(&str, Value)]) {
        let mut patch = SettingsPatch::new();
        for (k, v) in pairs {
            patch = patch.set(k, v.clone());
        }
        self.act(
            cx,
            Action::UpdateSettings {
                patch,
                from_sync: false,
            },
        );
    }

    fn set1(&self, cx: &mut TestAppContext, key: &str, val: impl Into<Value>) {
        self.set(cx, &[(key, val.into())]);
    }

    fn dock_ids(&self) -> Vec<TabId> {
        strip_layout::strip_entries(&self.state(), self.window.as_str())
            .into_iter()
            .find_map(|e| match e {
                strip_layout::Entry::Dock(ids) => Some(ids),
                _ => None,
            })
            .expect("a dock")
    }

    fn split_of(&self, cx: &mut TestAppContext, tabs: &[&TabId]) -> &'static str {
        self.split_tabs(
            cx,
            tabs.iter().map(|t| (*t).clone()).collect(),
            Orientation::Horizontal,
        );
        self.redraw(cx);
        self.settle_rows(cx);
        self.split_row_of(tabs[0])
    }

    fn split_row_of(&self, tab: &TabId) -> &'static str {
        let id = self
            .state()
            .split_of(tab.as_str())
            .expect("split")
            .id
            .clone();
        Box::leak(format!("split-row:{}", id.as_str()).into_boxed_str())
    }

    fn one_docked_tile(&self, cx: &mut TestAppContext) -> TabId {
        self.set1(cx, "addressBar", "sidebar");
        let tile = self.new_tab(cx, "https://www.google.com/");
        self.pin_tabs(cx, &[&tile], TabPin::TILE);
        tile
    }

    fn hidden(&self, tab: &TabId) -> bool {
        drag_motion::row_room(self.window.as_str(), tab).is_some_and(|r| r.hidden)
    }

    fn drag(&self, cx: &mut TestAppContext, from: Point<Pixels>, to: Point<Pixels>, steps: usize) {
        let mut v = self.visual(cx);
        lift(&mut v, from, 12.);
        drag_to(&mut v, to, steps);
        release(&mut v, to);
    }

    fn drag_probe(
        &self,
        cx: &mut TestAppContext,
        from: Point<Pixels>,
        to: Point<Pixels>,
        probe: &'static str,
    ) -> bool {
        let mut v = self.visual(cx);
        lift(&mut v, from, -12.);
        drag_to(&mut v, to, 3);
        let shown = v.debug_bounds(probe).is_some();
        release(&mut v, to);
        shown
    }
}

fn pos(tabs: &[TabId], tab: &TabId) -> usize {
    tabs.iter().position(|x| x == tab).expect("listed")
}

fn assert_before(ord: &[TabId], pairs: &[(&TabId, &TabId)]) {
    for &(a, b) in pairs {
        assert!(pos(ord, a) < pos(ord, b), "{ord:?}");
    }
}

fn mv(v: &mut VisualTestContext, at: Point<Pixels>, btn: Option<MouseButton>) {
    v.simulate_mouse_move(at, btn, Modifiers::none());
    v.run_until_parked();
}

fn advance(v: &mut VisualTestContext, ms: u64) {
    v.executor().advance_clock(Duration::from_millis(ms));
    v.run_until_parked();
}

fn hover_nudge(v: &mut VisualTestContext, at: Point<Pixels>, dx: f32) {
    mv(v, at, None);
    mv(v, at + point(px(dx), px(0.)), None);
}

fn hover_wait(v: &mut VisualTestContext, at: Point<Pixels>, dx: f32, ms: u64) {
    hover_nudge(v, at, dx);
    advance(v, ms);
}

fn lift(v: &mut VisualTestContext, from: Point<Pixels>, dy: f32) {
    v.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    mv(v, from + point(px(0.), px(dy)), Some(MouseButton::Left));
}

fn drag_to(v: &mut VisualTestContext, at: Point<Pixels>, steps: usize) {
    for _ in 0..steps {
        mv(v, at, Some(MouseButton::Left));
    }
}

fn rest_on(v: &mut VisualTestContext, at: Point<Pixels>) {
    drag_to(v, at, 2);
    std::thread::sleep(Duration::from_millis(drag::SPLIT_HOLD_DEBOUNCE_MS + 40));
    mv(v, at + point(px(1.), px(0.)), Some(MouseButton::Left));
}

fn open_three_tiles(cx: &mut TestAppContext, top_strip: bool) -> (H, [TabId; 3]) {
    let (b, [a, mid, c]) = H::open_hosts(cx, ["a", "b", "c"]);
    b.pin_tabs(cx, &[&a, &mid, &c], TabPin::TILE);
    if top_strip {
        b.keys(cx, "shift-cmd-s");
    }
    (b, [a, mid, c])
}

fn strip_with_two_tabs(cx: &mut TestAppContext) -> (H, TabId, TabId) {
    let b = H::open(cx);
    let first = b.active();
    let a = b.new_tab(cx, "https://a.test/");
    let c = b.new_tab(cx, "https://b.test/");
    b.activate(cx, &first);
    b.keys(cx, "shift-cmd-s");
    (b, a, c)
}

fn empty_new_tab(b: &H, cx: &mut TestAppContext) -> TabId {
    let tab = crate::UiHost::store(&*b.host)
        .dispatch(Action::NewTab {
            window: b.window.clone(),
            tab: NewTab::default(),
        })
        .expect("a new tab")
        .tab
        .expect("a tab id");
    cx.run_until_parked();
    assert!(
        b.state()
            .tab(tab.as_str())
            .is_some_and(|t| t.url.is_empty())
    );
    tab
}

fn wait_landing(b: &H, cx: &mut TestAppContext) {
    std::thread::sleep(Duration::from_millis(250));
    b.redraw(cx);
    b.settle_rows(cx);
}

fn drop_below_tile(b: &H, cx: &mut TestAppContext, tile: &TabId, tab: &TabId) {
    let (tile, row) = (b.box_of(cx, "tile", tile), b.row(cx, tab));
    let below = point(tile.center().x, tile.bottom() + px(10.));
    let mut v = b.visual(cx);
    v.simulate_mouse_down(row.center(), MouseButton::Left, Modifiers::none());
    for at in [
        row.center() + point(px(0.), px(-12.)),
        tile.center(),
        tile.center(),
        below,
        below,
    ] {
        mv(&mut v, at, Some(MouseButton::Left));
    }
    release(&mut v, below);
}

#[gpui::test]
fn row_close_button_and_double_click_rename(cx: &mut TestAppContext) {
    let (b, [tab]) = H::open_tabs(cx, ["https://example.org/"]);
    b.settle_rows(cx);
    let row = b.row(cx, &tab);
    let mut v = b.visual(cx);
    v.simulate_click(row.center(), Modifiers::none());
    v.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: row.center(),
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    v.run_until_parked();
    assert!(v.debug_bounds("rename-input").is_some());
    let _ = b.handle.update(cx, |_, w, _| w.remove_window());
    cx.run_until_parked();

    let (b, [tab, next]) = H::open_tabs(cx, ["https://example.org/", "https://example.net/"]);
    b.settle_rows(cx);
    let row = b.row(cx, &tab);
    let before = b.tab_count();
    let close = point(row.right() - px(17.), row.center().y);
    let mut v = b.visual(cx);
    mv(&mut v, close, None);
    v.simulate_click(close, Modifiers::none());
    v.run_until_parked();
    assert_eq!(b.tab_count(), before - 1);
    b.settle_rows(cx);
    let row = b.row(cx, &next);
    let mut v = b.visual(cx);
    v.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: row.center(),
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    v.run_until_parked();
    assert!(v.debug_bounds("rename-input").is_none());
}

#[gpui::test]
fn the_hover_card_waits_for_the_pointer_to_rest(cx: &mut TestAppContext) {
    let (b, [first, second]) = H::open_tabs(cx, ["https://example.org/", "https://example.net/"]);
    let (row, other) = (b.row(cx, &first), b.row(cx, &second));
    let mut v = b.visual(cx);
    hover_wait(&mut v, row.center(), 2., 500);
    assert!(v.debug_bounds("tab-hover-card").is_none());
    advance(&mut v, 400);
    assert!(v.debug_bounds("tab-hover-card").expect("card").origin.x >= row.right());
    v.simulate_mouse_move(other.center(), None, Modifiers::none());
    advance(&mut v, hover_card::AIM_HOLD_DEBOUNCE_MS + 10);
    advance(&mut v, ardia_theme::motion::HOVER_CARD_FADE_MS + 40);
    assert!(v.debug_bounds("tab-hover-card").is_none());
}

#[gpui::test]
fn the_hover_card_wears_the_sidebar_backdrop(cx: &mut TestAppContext) {
    let (b, [tab]) = H::open_tabs(cx, ["https://example.org/"]);
    let row = b.row(cx, &tab);
    let mut v = b.visual(cx);
    hover_wait(&mut v, row.center(), 2., 500);
    advance(&mut v, 400);
    advance(&mut v, ardia_theme::motion::HOVER_CARD_FADE_MS + 40);
    let card = v.debug_bounds("tab-hover-card").expect("card");
    let backdrop = v
        .debug_bounds("hover-card-backdrop")
        .expect("sidebar backdrop");
    assert_eq!(backdrop, card);
    assert!(v.debug_bounds("hover-card-pin").is_some());
}

#[gpui::test]
fn row_drag_cancels_with_escape_or_reorders_on_release(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (b, [a, mid, c]) = H::open_hosts(cx, ["a", "b", "c"]);
    b.settle_rows(cx);
    let (from, onto) = (b.row(cx, &a), b.row(cx, &c));
    let target = onto.center() + point(px(0.), px(8.));
    let mut v = b.visual(cx);
    lift(&mut v, from.center(), 12.);
    drag_to(&mut v, target, 2);
    let window = b.window.as_str().to_owned();
    assert!(drag::live_drag(&window).is_some());
    v.simulate_keystrokes("escape");
    v.run_until_parked();
    assert!(drag::live_drag(&window).is_none() && !v.update(|_, cx| cx.has_active_drag()));
    release(&mut v, target);
    let ord = b.order();
    assert_before(&ord, &[(&a, &mid), (&a, &c)]);

    b.settle_rows(cx);
    b.drag(cx, from.center(), target, 2);
    let ord = b.order();
    assert_before(&ord, &[(&mid, &a), (&c, &a)]);
}

#[gpui::test]
fn tile_letters_save_cleaned_from_sidebar_and_top_strip(cx: &mut TestAppContext) {
    for (top_strip, typed) in [(false, "gh x"), (true, "gh")] {
        let (b, [tab]) = H::open_tabs(cx, ["https://github.com/"]);
        b.pin_tabs(cx, &[&tab], TabPin::TILE);
        if top_strip {
            b.keys(cx, "shift-cmd-s");
            assert!(b.shown(cx, "tab-strip") && !b.shown(cx, "sidebar"));
        }
        b.send(cx, Msg::TileLetters(Some(tab.clone())));
        b.redraw(cx);
        let panel = b.rect(cx, "tile-letters");
        if top_strip {
            let pin = b.box_of(cx, "strip-pin", &tab);
            assert!(panel.origin.y >= pin.origin.y + pin.size.height);
        }
        b.typed(cx, typed);
        b.keys(cx, "enter");
        assert_eq!(
            b.state()
                .tab(tab.as_str())
                .and_then(|t| t.tile_letters.as_deref()),
            Some("GH")
        );
        assert!(!b.shown(cx, "tile-letters"));
    }
}

#[gpui::test]
fn retired_image_evicts_only_its_tile_and_keeps_panes_and_parts(cx: &mut TestAppContext) {
    use gpui::{AppContext, Styled};

    for horizontal in [false, true] {
        let (b, _) = H::open_hosts(cx, ["first", "second", "third"]);
        if horizontal {
            b.keys(cx, "shift-cmd-s");
            assert!(b.shown(cx, "tab-strip"));
        }
        b.settle_rows(cx);
        let raster = || RenderImage::new([image::Frame::new(image::RgbaImage::new(2, 2))]);
        let image = Arc::new(raster());
        let mut probe = raster();
        probe.id = image.id;
        b.visual(cx).draw(
            Point::default(),
            gpui::size(px(16.), px(16.)).map(gpui::AvailableSpace::Definite),
            |_, _| gpui::img(Arc::clone(&image)).size(px(16.)),
        );
        let root = b.handle.entity(cx).unwrap();
        let draw = |cx: &mut TestAppContext| {
            cx.update_window(b.handle.into(), |_, window, cx| {
                window.invalidate_view_cache(root.entity_id());
                window.draw(cx).clear(cx);
                (
                    root.read(cx).pane_render_counts(cx),
                    window.scene_snapshot_epoch(),
                    window.has_image_atlas_entry(&probe),
                )
            })
            .unwrap()
        };
        for _ in 0..4 {
            draw(cx);
        }
        let (warm, epoch, present) = draw(cx);
        assert!(present);
        assert!(warm[1].0 > 0);
        if horizontal {
            assert!(warm[2].0 > 0);
        } else {
            assert!(warm[0].0 > 0 && warm[0].1 > 0);
        }
        drop(image);
        let (evicting, changed, present) = draw(cx);
        assert!(!present);
        assert_ne!(epoch, changed);
        assert_eq!(warm, evicting);
        assert_eq!(draw(cx).0, warm);
    }
}

#[gpui::test]
fn colourful_tile_asks_for_backdrop_and_retired_backdrop_leaves_atlas(cx: &mut TestAppContext) {
    let (b, [colourful, plain]) =
        H::open_tabs(cx, ["https://www.google.com/", "https://github.com/"]);
    b.pin_tabs(cx, &[&colourful, &plain], TabPin::TILE);
    b.host.set_icon_theme(
        colourful.clone(),
        IconTheme::Blur {
            mean: RgbaColor::new(0.4, 0.5, 0.6, 1.0),
            spread: 0.2,
        },
    );
    b.host.set_icon_theme(
        plain.clone(),
        IconTheme::Template {
            mean: RgbaColor::new(0.1, 0.1, 0.1, 1.0),
            spread: 0.01,
        },
    );
    b.activate(cx, &plain);
    assert!(b.host.pinned_backdrop_asks().is_empty());
    b.activate(cx, &colourful);
    let asks = b.host.pinned_backdrop_asks();
    let (_, look) = asks.last().expect("asked for backdrop");
    assert_eq!(look.height, layout::sidebar::PINNED_TILE_HEIGHT);
    assert_eq!(look.radius, layout::sidebar::PINNED_TILE_RADIUS);
    assert!(look.width > 0.0);

    let raster = |rgba: [u8; 4]| {
        Arc::new(RenderImage::new([image::Frame::new(
            image::RgbaImage::from_pixel(4, 4, image::Rgba(rgba)),
        )]))
    };
    let (shown, next) = (raster([255, 0, 0, 255]), raster([0, 0, 255, 255]));
    b.host.set_pinned_backdrop(Some(shown.clone()));
    b.activate(cx, &plain);
    b.activate(cx, &colourful);
    let handle = b.handle;
    let in_atlas = |cx: &mut TestAppContext, img: &Arc<RenderImage>| {
        handle
            .update(cx, |_, w, _| w.has_image_atlas_entry(img))
            .unwrap()
    };
    assert!(in_atlas(cx, &shown));
    b.host.set_pinned_backdrop(Some(next.clone()));
    b.host.retire_backdrop(shown.clone());
    handle.update(cx, |_, w, _| w.refresh()).unwrap();
    cx.run_until_parked();
    assert_eq!(b.host.retired_backdrops_left(), 1);
    assert!(in_atlas(cx, &shown));
    cx.simulate_display_frame(handle.into());
    cx.run_until_parked();
    assert_eq!(b.host.retired_backdrops_left(), 0);
    assert!(!in_atlas(cx, &shown) && in_atlas(cx, &next));
}

#[gpui::test]
fn peek_badge_row_icon_insets_and_tile_icon_rounding(cx: &mut TestAppContext) {
    let b = H::open(cx);
    let source = b.active();
    let mark = sel("peek-mark", &source);
    assert!(!b.shown(cx, mark));
    b.open_peek(cx, "https://peek.example/page", Some(source));
    assert!(b.shown(cx, mark));

    let (b, [first, second]) = H::open_tabs(cx, ["https://example.org/", "https://example.com/"]);
    b.settle_rows(cx);
    let inset = |cx: &mut TestAppContext, tab: &TabId| {
        let (r, i) = (b.row(cx, tab), b.box_of(cx, "tab-icon", tab));
        (i.origin.x - r.origin.x, i.origin.y - r.origin.y)
    };
    assert_eq!(b.active(), second);
    let (first_idle, second_active) = (inset(cx, &first), inset(cx, &second));
    assert_eq!(first_idle, second_active);
    b.click(cx, sel("tab-row", &first));
    assert_eq!(b.active(), first);
    assert_eq!(
        (inset(cx, &first), inset(cx, &second)),
        (first_idle, second_active)
    );

    let (b, [tab]) = H::open_tabs(cx, ["https://example.org/"]);
    b.pin_tabs(cx, &[&tab], TabPin::TILE);
    let (tile, icon) = (b.box_of(cx, "tile", &tab), b.box_of(cx, "tile-icon", &tab));
    let scale = crate::primitives::cap_letter::RETINA_PIXELS_PER_POINT;
    let inset_x = (f32::from(tile.size.width) - f32::from(icon.size.width)) / 2.0;
    let shown_x = f32::from(icon.origin.x - tile.origin.x);
    assert!((shown_x - (inset_x * scale + 0.5).floor() / scale).abs() <= 0.5 / scale);
    assert!(shown_x >= inset_x);
}

#[gpui::test]
fn a_profile_swipe_that_ends_over_the_page_still_settles_on_a_page(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let b = H::open(cx);
    b.create_profile(cx, "Work", Some(ProfileColor::Green));
    b.redraw(cx);
    let (over_sidebar, over_page) = (b.rect(cx, "sidebar").center(), b.rect(cx, "page").center());
    let mut v = b.visual(cx);
    v.simulate_mouse_move(over_sidebar, None, Modifiers::none());
    for (dx, phase) in [
        (0.0, ScrollPhase::Began),
        (-30.0, ScrollPhase::Changed),
        (-30.0, ScrollPhase::Changed),
    ] {
        v.simulate_event(swipe_event(over_sidebar, dx, phase));
    }
    v.run_until_parked();
    let window = b.window.as_str().to_owned();
    assert!(pager::with_pager(&window, |p| p.engaged()));
    v.simulate_mouse_move(over_page, None, Modifiers::none());
    v.simulate_event(swipe_event(over_page, 0.0, ScrollPhase::Ended));
    v.run_until_parked();
    assert!(!pager::with_pager(&window, |p| p.engaged()));
    b.settle_rows(cx);
    assert!(!pager::paging(&window));
    let state = b.state();
    let active = &state.window(b.window.as_str()).expect("window").profile_id;
    let index = state
        .profile_order
        .iter()
        .position(|p| p == active)
        .expect("profile");
    assert_eq!(
        pager::with_pager(&window, |p| p.position(crate::sidebar::motion_clock::now())),
        index as f32
    );
}

#[gpui::test]
fn tile_folder_occupies_one_dock_cell_and_renames_via_prompt(cx: &mut TestAppContext) {
    let (b, [a, mid, c]) = open_three_tiles(cx, false);
    b.act(
        cx,
        Action::AddToTileFolder {
            tabs: vec![mid.clone()],
            onto: a.clone(),
            before: None,
        },
    );
    assert_eq!(b.dock_ids(), vec![a.clone(), c]);

    let folder_of = |t: &TabId| {
        b.state()
            .tab(t.as_str())
            .and_then(|t| t.pin.as_ref().and_then(TabPin::folder).cloned())
    };
    let folder = folder_of(&a).expect("a folder");
    b.host.set_prompt_answer(Some(Some("Reading".into())));
    b.send(cx, Msg::RenameTileFolder(folder.id));
    let asked = b
        .host
        .calls()
        .into_iter()
        .find_map(|c| match c {
            HostCall::Prompt(p) => Some(p),
            _ => None,
        })
        .expect("a prompt");
    assert_eq!(
        (asked.title.as_str(), asked.value.as_str()),
        ("Rename Folder", "")
    );
    for tab in [&a, &mid] {
        assert_eq!(folder_of(tab).map(|f| f.name).as_deref(), Some("Reading"));
    }
}

#[gpui::test]
fn single_move_onto_the_page_splits_from_sidebar_and_tab_strip(cx: &mut TestAppContext) {
    for top_strip in [false, true] {
        let b = H::open(cx);
        let first = b.active();
        let other = b.new_tab(cx, "https://other.test/");
        b.activate(cx, &first);
        if top_strip {
            b.keys(cx, "shift-cmd-s");
        }
        let source = b.box_of(cx, if top_strip { "strip-tab" } else { "tab-row" }, &other);
        let page = b.rect(cx, "page");
        let edge = point(page.origin.x + px(24.), page.center().y);
        let mut v = b.visual(cx);
        v.simulate_mouse_down(source.center(), MouseButton::Left, Modifiers::none());
        mv(&mut v, edge, Some(MouseButton::Left));
        assert!(b.shown(cx, "pane-drop-preview"));
        let mut v = b.visual(cx);
        release(&mut v, edge);
        assert!(b.state().split_of(other.as_str()).is_some());
    }
}

#[gpui::test]
fn unpinned_sidebar_divider_meets_the_toolbar_hairline(cx: &mut TestAppContext) {
    let b = H::open(cx);
    b.new_tab(cx, "https://page.test/");
    for compact in [false, true] {
        b.set(
            cx,
            &[
                ("addressBar", json!("toolbar")),
                ("showClearButton", json!(true)),
                ("compactToolbar", json!(compact)),
            ],
        );
        b.settle_rows(cx);
        let divider = b.rect(cx, "clear-divider");
        let toolbar = b.rect(cx, "toolbar");
        assert!(
            (divider.center().y - toolbar.bottom()).abs() <= px(0.5),
            "compact={compact} divider={divider:?} toolbar={toolbar:?}"
        );
    }
}

#[gpui::test]
fn sidebar_field_load_fill_and_drop_pinning_zones(cx: &mut TestAppContext) {
    let b = H::open(cx);
    b.set1(cx, "addressBar", "sidebar");
    let tab = b.new_tab(cx, "https://slow.test/");
    b.update_page(
        cx,
        &tab,
        PageUpdate {
            loading: Some(true),
            progress: Some(0.4),
            ..Default::default()
        },
    );
    b.settle_rows(cx);
    assert_eq!(b.rect(cx, "sidebar-field-load"), b.rect(cx, "arc-address"));

    let (row, field) = (b.row(cx, &tab), b.rect(cx, "arc-address"));
    assert!(!b.shown(cx, "pin-field-zone"));
    assert!(b.drag_probe(cx, row.center(), field.center(), "pin-field-zone"));
    assert!(b.is_tile(&tab) && !b.shown(cx, "pin-field-zone"));

    let b = H::open(cx);
    b.set1(cx, "addressBar", "toolbar");
    let tab = b.new_tab(cx, "https://b.test/");
    b.settle_rows(cx);
    let first = b.order()[0].clone();
    let (top, row) = (b.row(cx, &first), b.row(cx, &tab));
    let list_top = b
        .bounds(cx, "clear-divider")
        .map_or(top.origin.y, |d| d.origin.y);
    let above = point(top.center().x, list_top - px(4.));
    assert!(b.drag_probe(cx, row.center(), above, "pin-slot-zone"));
    assert!(b.is_tile(&tab) && !b.shown(cx, "pin-slot-zone"));
}

#[gpui::test]
fn glow_room_above_docked_tile_and_dragging_tile_into_list_unpins_it(cx: &mut TestAppContext) {
    let b = H::open(cx);
    let tab = b.one_docked_tile(cx);
    let other = b.new_tab(cx, "https://b.test/");
    b.settle_rows(cx);
    let (tile, pages) = (b.box_of(cx, "tile", &tab), b.rect(cx, "sidebar-pages"));
    assert!(tile.origin.y - pages.origin.y >= px(crate::sidebar::GLOW_ROOM));
    let row = b.row(cx, &other);
    b.drag_probe(
        cx,
        tile.center(),
        point(row.center().x, row.bottom() + px(8.)),
        "tab-row-ghost-none",
    );
    assert_eq!(b.pin_of(&tab), None);
}

#[gpui::test]
fn dock_cell_drag_reorders_and_ticks_haptics(cx: &mut TestAppContext) {
    let (b, [a, mid, c]) = open_three_tiles(cx, true);
    let pitch = px(dock_drag::DOCK_PITCH);
    assert_eq!(b.dock_ids(), vec![a.clone(), mid.clone(), c.clone()]);
    let window = b.window.as_str().to_owned();
    let first = b.box_of(cx, "strip-pin", &a).center();
    let mut v = b.visual(cx);
    v.simulate_mouse_down(first, MouseButton::Left, Modifiers::none());
    mv(
        &mut v,
        first + point(px(4.), px(0.)),
        Some(MouseButton::Left),
    );
    assert!(dock_drag::active(&window));
    let past = first + point(pitch * 2.0, px(0.));
    mv(&mut v, past, Some(MouseButton::Left));
    let _ = dock_drag::cell_offset(&window, 1, &mid, Instant::now());
    assert!(dock_drag::active(&window));
    release(&mut v, past);
    let tiles: Vec<TabId> = b
        .order()
        .into_iter()
        .filter(|t| [a.clone(), mid.clone(), c.clone()].contains(t))
        .collect();
    assert_eq!(tiles, vec![mid, c, a]);
    assert!(!dock_drag::active(&window));

    let (b, [a, mid, _]) = open_three_tiles(cx, true);
    let drag_two = |cx: &mut TestAppContext, from: &TabId| -> usize {
        let before = crate::primitives::haptics::reorder_ticks();
        let start = b.box_of(cx, "strip-pin", from).center();
        let mut v = b.visual(cx);
        v.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
        for step in 1..=8 {
            mv(
                &mut v,
                start + point(pitch * (step as f32 * 0.25), px(0.)),
                Some(MouseButton::Left),
            );
        }
        release(&mut v, start + point(pitch * 2.0, px(0.)));
        crate::primitives::haptics::reorder_ticks() - before
    };
    assert_eq!(drag_two(cx, &a), 2);
    b.set1(cx, "tabReorderHaptics", false);
    assert_eq!(drag_two(cx, &mid), 0);
}

#[gpui::test]
fn strip_tiles_and_corner_radius_follow_settings(cx: &mut TestAppContext) {
    let b = H::open(cx);
    let tile = b.new_tab(cx, "https://mail.example/");
    b.pin_tabs(cx, &[&tile], TabPin::TILE);
    b.update_page(
        cx,
        &tile,
        PageUpdate {
            unread_count: Some(3),
            engine_tab_id: Some(Some("engine-1".into())),
            ..Default::default()
        },
    );
    b.set(
        cx,
        &[
            ("showUnreadCounts", json!(true)),
            ("showTopAppBadges", json!(true)),
        ],
    );
    b.keys(cx, "shift-cmd-s");
    let has = |cx: &mut TestAppContext, p| b.shown(cx, sel(p, &tile));
    assert!(has(cx, "strip-pin") && has(cx, "strip-pin-unread") && !has(cx, "strip-pin-letters"));
    b.set(
        cx,
        &[
            ("showTopAppBadges", json!(false)),
            ("minimalismMode", json!(true)),
            ("minimalismPinnedIcons", json!("letters")),
        ],
    );
    assert!(!has(cx, "strip-pin-unread") && has(cx, "strip-pin-letters"));
    b.set1(cx, "minimalismPinnedIcons", "logos");
    assert!(!has(cx, "strip-pin-letters"));
    b.set1(cx, "minimalismMode", false);

    assert_eq!(strip_layout::tab_radius(), 10.0);
    assert_eq!(strip_layout::pinned_face_radius(), 8.0);
    b.set1(cx, "tabCornerRadius", 4);
    assert_eq!(strip_layout::tab_radius(), 4.0);
    assert_eq!(strip_layout::pinned_face_radius(), 2.0);
    for (outer, close, speaker) in [(4, 2.0, 2.0), (0, 0.0, 0.0), (20, 10.0, 8.0)] {
        b.set1(cx, "tabCornerRadius", outer);
        assert_eq!(
            strip_layout::strip_control_radius(strip_layout::CLOSE_BOX),
            close
        );
        assert_eq!(
            strip_layout::strip_control_radius(strip_layout::SPEAKER_BOX),
            speaker
        );
    }
    b.set1(cx, "tabCornerRadius", Value::Null);
    assert_eq!(strip_layout::tab_radius(), 10.0);
}

#[test]
fn the_strip_hover_card_shows_the_host_unless_the_full_url_is_chosen() {
    let url = "https://www.other.test/a/b?c=d";
    let host = hover_card::card_address(url, false);
    assert!(!host.contains("/a/b") && host.contains("other.test"));
    assert!(hover_card::card_address(url, true).contains("/a/b"));
}

#[gpui::test]
fn the_strip_hover_card_cuts_its_hole_in_the_native_page_below_the_strip(cx: &mut TestAppContext) {
    let b = H(Browser::open_with(cx, |host| host.enable_page_slots()));
    let first = b.active();
    let other = b.new_tab(cx, "https://other.test/");
    b.activate(cx, &first);
    b.keys(cx, "shift-cmd-s");
    let chip = b.box_of(cx, "strip-tab", &other);
    let mut v = b.visual(cx);
    hover_wait(&mut v, chip.center(), 1., 1500);
    let card = v.debug_bounds("strip-hover-card").expect("card");
    let scale = v.update(|window, _| window.scale_factor()) as f64;
    drop(v);
    let (_, page) = b
        .host
        .measured_page_slots()
        .into_iter()
        .find(|(tab, _)| *tab == first)
        .expect("the active page has a native slot");
    let device = |value: Pixels| f64::from(value) * scale;
    let (card_left, card_right) = (device(card.left()), device(card.right()));
    let card_bottom = device(card.bottom());
    assert!(
        device(card.top()) < page.y + 1.0 && card_bottom > page.y + 10.0,
        "the card reaches down over the page: {card:?} {page:?}"
    );
    let holes = b.host.measured_page_holes_for(&first);
    let cut = |x: f64, y: f64| {
        holes.iter().any(|hole| {
            let f = hole.frame;
            x >= f.x && x < f.x + f.width && y >= f.y && y < f.y + f.height
        })
    };
    let middle = (card_left + card_right) / 2.0;
    for y in [
        page.y + 1.0,
        (page.y + card_bottom) / 2.0,
        card_bottom - 4.0,
    ] {
        assert!(
            cut(middle, y),
            "the page under the strip card at y {y} is cut away so the card shows over it: {holes:?}"
        );
    }
}

#[gpui::test]
fn strip_hover_card_follows_setting_timing_switching_and_press(cx: &mut TestAppContext) {
    let (b, a, c) = strip_with_two_tabs(cx);
    let (chip_a, chip_b, strip) = (
        b.box_of(cx, "strip-tab", &a),
        b.box_of(cx, "strip-tab", &c),
        b.rect(cx, "tab-strip"),
    );
    let window = b.window.as_str().to_owned();
    let mut v = b.visual(cx);
    hover_wait(&mut v, chip_a.center(), 1., 450);
    assert!(v.debug_bounds("strip-hover-card").is_none());
    advance(&mut v, 100);
    let card = v.debug_bounds("strip-hover-card").expect("card");
    assert_eq!(v.debug_bounds("hover-card-backdrop"), Some(card));
    assert_eq!(
        (card.origin.x, card.origin.y, card.size.width),
        (
            chip_a.origin.x,
            strip.origin.y + px(strip_layout::STRIP_HEIGHT + 4.),
            px(264.)
        )
    );
    assert_eq!(strip_hover::shown_tab(&window), Some(a));

    hover_nudge(&mut v, chip_b.center(), 1.);
    assert_eq!(strip_hover::shown_tab(&window), Some(c));
    assert_eq!(
        v.debug_bounds("strip-hover-card").expect("card").origin.x,
        chip_b.origin.x
    );

    v.simulate_mouse_down(chip_b.center(), MouseButton::Left, Modifiers::none());
    release(&mut v, chip_b.center());
    assert!(strip_hover::shown_tab(&window).is_none());
    hover_wait(&mut v, chip_b.center(), 1., 600);
    assert!(strip_hover::shown_tab(&window).is_none());

    let b = H::open(cx);
    let first = b.active();
    let other = b.new_tab(cx, "https://other.test/a/b?c=d");
    b.activate(cx, &first);
    b.keys(cx, "shift-cmd-s");
    let card_shown = |cx: &mut TestAppContext| {
        let chip = b.box_of(cx, "strip-tab", &other);
        let mut v = b.visual(cx);
        hover_wait(&mut v, chip.center(), 1., 1500);
        let shown = v.debug_bounds("strip-hover-card").is_some();
        v.simulate_mouse_move(point(px(400.), px(400.)), None, Modifiers::none());
        advance(&mut v, 500);
        shown
    };
    assert!(card_shown(cx));
    b.set1(cx, "showTabHoverMenu", false);
    assert!(!card_shown(cx));
}

#[gpui::test]
fn open_popover_or_sliding_sidebar_holds_hover_cards_back(cx: &mut TestAppContext) {
    let (b, a, _) = strip_with_two_tabs(cx);
    let window = b.window.as_str().to_owned();
    let set_pop = |cx: &mut TestAppContext, popover: Option<Popover>| {
        b.act(
            cx,
            Action::SetPopover {
                window: b.window.clone(),
                popover,
            },
        );
    };
    set_pop(cx, Some(Popover::SiteControls));
    assert!(hover_hold::hover_held(&window));
    let chip = b.box_of(cx, "strip-tab", &a);
    let mut v = b.visual(cx);
    hover_wait(&mut v, chip.center(), 1., 600);
    assert!(strip_hover::shown_tab(&window).is_none());
    set_pop(cx, None);
    assert!(!hover_hold::hover_held(&window));
    b.keys(cx, "shift-cmd-s");
    set_pop(cx, Some(Popover::History));
    let row = b.row(cx, &a);
    let mut v = b.visual(cx);
    hover_wait(&mut v, row.center(), 2., 1200);
    assert!(v.debug_bounds("tab-hover-card").is_none());

    let (b, [first, second]) = H::open_tabs(cx, ["https://example.org/", "https://example.net/"]);
    let (row, other) = (b.row(cx, &first), b.row(cx, &second));
    let window = b.window.as_str().to_owned();
    hover_hold::note_peek_arrived(&window, Instant::now());
    let mut v = b.visual(cx);
    hover_wait(&mut v, row.center(), 2., 1200);
    assert!(v.debug_bounds("tab-hover-card").is_none());
    let (rest, gone) = (
        crate::window::motion::Motion::rest(1.0),
        crate::window::motion::Motion::rest(0.0),
    );
    hover_hold::note_slides(&window, &rest, &gone, Instant::now());
    hover_wait(&mut v, other.center(), 2., 1200);
    assert!(v.debug_bounds("tab-hover-card").is_some());
}

#[gpui::test]
fn selected_rows_drag_together_and_plain_click_clears_selection(cx: &mut TestAppContext) {
    let (b, [a, mid, c, d]) = H::open_hosts(cx, ["a", "b", "c", "d"]);
    let select = |cx: &mut TestAppContext| {
        b.select_tabs(cx, vec![a.clone(), mid.clone()]);
    };
    select(cx);
    b.redraw(cx);
    let (from, onto) = (b.row(cx, &a), b.row(cx, &d));
    b.drag(cx, from.center(), onto.center() + point(px(0.), px(8.)), 2);
    let ord = b.order();
    assert_before(&ord, &[(&d, &a), (&d, &mid), (&c, &a), (&a, &mid)]);

    select(cx);
    b.click(cx, sel("tab-row", &a));
    let state = b.state();
    let w = state.window(b.window.as_str()).expect("window");
    assert!(w.chrome.selection.is_empty() && w.active_tab() == Some(&a));
}

#[gpui::test]
fn dropping_tabs_just_below_the_docked_tile_pins_them(cx: &mut TestAppContext) {
    let b = H::open(cx);
    let tile = b.one_docked_tile(cx);
    let (above, tab, below) = (
        empty_new_tab(&b, cx),
        empty_new_tab(&b, cx),
        empty_new_tab(&b, cx),
    );
    b.settle_rows(cx);
    let tops = |cx: &mut TestAppContext, tabs: &[&TabId]| -> Vec<f32> {
        tabs.iter()
            .map(|t| f32::from(b.row(cx, t).origin.y))
            .collect()
    };
    let start = tops(cx, &[&above, &tab, &below]);
    let pitch = start[1] - start[0];
    drop_below_tile(&b, cx, &tile, &tab);
    assert!(b.is_tile(&tab));
    wait_landing(&b, cx);
    assert!(!b.hidden(&tab) && b.shown(cx, sel("tile", &tab)));
    let end = tops(cx, &[&above, &below]);
    assert!(
        (end[1] - end[0] - pitch).abs() < 0.5,
        "no gap: {start:?} -> {end:?}"
    );

    let b = H::open(cx);
    let tile = b.one_docked_tile(cx);
    let real = b.new_tab(cx, "https://a.test/");
    b.settle_rows(cx);
    drop_below_tile(&b, cx, &tile, &real);
    assert!(b.is_tile(&real));
    assert_eq!(
        b.state()
            .tab(real.as_str())
            .and_then(|t| t.pinned_url.as_deref()),
        Some("https://a.test/")
    );
}

#[gpui::test]
fn a_drop_that_changes_nothing_shows_the_row_once_the_ghost_lands(cx: &mut TestAppContext) {
    let (b, [first, second]) = H::open_hosts(cx, ["a", "b"]);
    b.settle_rows(cx);
    let before = b.order();
    let row = b.row(cx, &second);
    let mut v = b.visual(cx);
    v.simulate_mouse_down(row.center(), MouseButton::Left, Modifiers::none());
    for (dx, dy) in [(0., -12.), (30., -6.), (30., 0.), (0., 0.), (0., 0.)] {
        mv(
            &mut v,
            row.center() + point(px(dx), px(dy)),
            Some(MouseButton::Left),
        );
    }
    release(&mut v, row.center());
    assert_eq!(b.order(), before);
    assert!(b.hidden(&second));
    wait_landing(&b, cx);
    assert!(!b.hidden(&second) && !b.hidden(&first));
}

#[gpui::test]
fn split_row_drags_move_pin_and_group_both_panes(cx: &mut TestAppContext) {
    let (b, [a, mid, c, d]) = H::open_hosts(cx, ["a", "b", "c", "d"]);
    let row = b.split_of(cx, &[&a, &mid]);
    let (from, onto) = (b.rect(cx, row), b.row(cx, &d));
    let target = onto.center() + point(px(0.), px(8.));
    let mut v = b.visual(cx);
    lift(&mut v, from.center(), 12.);
    drag_to(&mut v, target, 2);
    assert!(v.debug_bounds("drag-ghost-count").is_none());
    release(&mut v, target);
    let ord = b.order();
    assert_before(&ord, &[(&c, &a), (&d, &a)]);
    assert_eq!(pos(&ord, &a) + 1, pos(&ord, &mid));
    assert_eq!(
        b.state().split_of(a.as_str()).map(|s| s.tab_ids()),
        Some(vec![a, mid])
    );

    let (b, [pinned, a, mid]) = H::open_hosts(cx, ["pinned", "a", "b"]);
    b.pin_tabs(cx, &[&pinned], TabPin::Row);
    b.redraw(cx);
    let row = b.split_of(cx, &[&a, &mid]);
    let (from, onto) = (b.rect(cx, row), b.row(cx, &pinned));
    b.drag(cx, from.center(), onto.center() - point(px(0.), px(8.)), 3);
    assert_eq!(
        (b.pin_of(&a), b.pin_of(&mid)),
        (Some(TabPin::Row), Some(TabPin::Row))
    );
    let ord = b.order();
    assert!(pos(&ord, &a) < pos(&ord, &pinned) && pos(&ord, &a) + 1 == pos(&ord, &mid));

    let (b, [g1, g2, a, mid]) = H::open_hosts(cx, ["g1", "g2", "a", "b"]);
    b.create_group(cx, vec![g1.clone(), g2.clone()], "Work");
    b.redraw(cx);
    let group = b.state().group_of(g1.as_str()).expect("group").id.clone();
    let row = b.split_of(cx, &[&a, &mid]);
    let (from, onto) = (b.rect(cx, row), b.row(cx, &g2));
    b.drag(cx, from.center(), onto.center() - point(px(0.), px(8.)), 3);
    let state = b.state();
    assert_eq!(
        state.group_of(a.as_str()).map(|g| g.id.clone()),
        Some(group.clone())
    );
    assert_eq!(
        state.group_of(mid.as_str()).map(|g| g.id.clone()),
        Some(group)
    );
    assert!(state.split_of(a.as_str()).is_some());
}

#[gpui::test]
fn resting_a_tab_on_a_split_row_adds_until_full_then_shows_limit_toast(cx: &mut TestAppContext) {
    let (b, [a, mid, c]) = H::open_hosts(cx, ["a", "b", "c"]);
    b.hold_makes(cx, "split");
    let row = b.split_of(cx, &[&a, &mid]);
    let rest_split = |cx: &mut TestAppContext,
                      tab: &TabId,
                      split_row: &'static str,
                      frac: f32,
                      check: fn(&mut VisualTestContext)| {
        let (from, onto) = (b.row(cx, tab), b.rect(cx, split_row));
        let mut v = b.visual(cx);
        lift(&mut v, from.center(), 12.);
        let target = point(onto.origin.x + onto.size.width * frac, onto.center().y);
        rest_on(&mut v, target);
        check(&mut v);
        release(&mut v, target + point(px(1.), px(0.)));
    };
    rest_split(cx, &c, row, 0.75, |v| {
        assert!(v.debug_bounds("split-row-preview").is_some());
    });
    assert_eq!(
        b.state().split_of(c.as_str()).map(|s| s.tab_ids()),
        Some(vec![a.clone(), mid, c])
    );

    let d = b.new_tab(cx, "https://d.test/");
    b.redraw(cx);
    b.settle_rows(cx);
    rest_split(cx, &d, b.split_row_of(&a), 0.25, |v| {
        assert!(v.debug_bounds("split-drop-half").is_some());
        assert!(v.debug_bounds("split-row-preview").is_none());
    });
    let state = b.state();
    assert!(state.split_of(d.as_str()).is_none());
    assert_eq!(state.split_of(a.as_str()).map(|s| s.pane_count()), Some(3));
    let toasts = &state
        .window(b.window.as_str())
        .expect("window")
        .chrome
        .toasts;
    assert_eq!(
        toasts.back().map(|t| t.message.as_str()),
        Some("Cannot Add New Pane\nSplit View can show up to 3 tabs at once.")
    );
}

#[gpui::test]
fn pinned_tiles_are_painted_with_continuous_corners(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://example.org/");
    browser.act(
        cx,
        ardia_state::Action::SetPin {
            tab: tab.clone(),
            pin: Some(ardia_state::model::TabPin::TILE),
        },
    );
    browser.settle_rows(cx);
    let tile = browser.drawn(cx, sel("tile", &tab));
    let (quads, scale) = browser.update(cx, |_, window, _| {
        (window.painted_quads(), window.scale_factor())
    });
    let width = f32::from(tile.size.width) * scale;
    let height = f32::from(tile.size.height) * scale;
    let on_the_tile: Vec<_> = quads
        .iter()
        .filter(|quad| {
            (quad.bounds.size.width.0 - width).abs() < 1.0
                && (quad.bounds.size.height.0 - height).abs() < 1.0
                && (quad.bounds.origin.x.0 - f32::from(tile.origin.x) * scale).abs() < 1.0
                && (quad.bounds.origin.y.0 - f32::from(tile.origin.y) * scale).abs() < 1.0
                && quad.corner_radii.top_left.0 > 0.0
        })
        .collect();
    assert!(!on_the_tile.is_empty(), "the tile paints a rounded quad");
    let reach = ardia_theme::layout::sidebar::PINNED_TILE_RADIUS
        * gpui::BorderStyle::CONTINUOUS_EXTENT
        * scale;
    for quad in on_the_tile {
        let drawn = if cfg!(target_vendor = "apple") {
            gpui::BorderStyle::Continuous
        } else {
            gpui::BorderStyle::Solid
        };
        assert_eq!(quad.border_style, drawn);
        assert!((quad.corner_radii.top_left.0 - reach).abs() < 0.01);
    }
}

#[gpui::test]
fn a_colourful_top_app_warms_its_backdrop_before_it_is_clicked(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let colourful = browser.new_tab(cx, "https://www.google.com/");
    let plain = browser.new_tab(cx, "https://github.com/");
    for tab in [&colourful, &plain] {
        browser.act(
            cx,
            ardia_state::Action::SetPin {
                tab: tab.clone(),
                pin: Some(ardia_state::model::TabPin::TILE),
            },
        );
    }
    browser.host.set_icon_theme(
        colourful.clone(),
        ardia_theme::IconTheme::Blur {
            mean: ardia_theme::RgbaColor::new(0.4, 0.5, 0.6, 1.0),
            spread: 0.2,
        },
    );
    browser.host.set_icon_theme(
        plain.clone(),
        ardia_theme::IconTheme::Template {
            mean: ardia_theme::RgbaColor::new(0.1, 0.1, 0.1, 1.0),
            spread: 0.01,
        },
    );
    browser.act(cx, ardia_state::Action::ActivateTab { tab: plain });
    let warms = browser.host.pinned_backdrop_warms();
    assert!(
        !warms.is_empty(),
        "the unselected colourful Top App blurs its icon ahead of its first click"
    );
    let state = browser.state();
    let listed = state.tab(colourful.as_str()).unwrap();
    let colourful_icon = crate::primitives::favicon::resolve_tab_favicon(
        crate::primitives::favicon::tab_favicon_of(listed),
        &listed.url,
        listed.live.engine_tab_id.is_some(),
        browser.host.as_ref(),
        &listed.profile_id,
    );
    assert!(
        warms.iter().all(|(icon, _)| *icon == colourful_icon),
        "only Top Apps whose ring is blurred warm a backdrop"
    );
    assert!(browser.host.pinned_backdrop_asks().is_empty());
    let before = browser.host.pinned_backdrop_warms().len();
    browser.act(
        cx,
        ardia_state::Action::ActivateTab {
            tab: colourful.clone(),
        },
    );
    assert!(!browser.host.pinned_backdrop_asks().is_empty());
    assert_eq!(
        browser.host.pinned_backdrop_warms().len(),
        before,
        "the selected tile asks for its backdrop instead of warming it"
    );
}

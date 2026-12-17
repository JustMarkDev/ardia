use std::sync::Arc;
use std::time::Duration;

use ardia_state::windows::WindowKind;
use gpui::{Bounds, Modifiers, Pixels, TestAppContext, VisualTestContext, WindowHandle};

use super::support::{SteppedClock, settings_window};
use crate::UiHost;
use crate::mock::MockUiHost;
use crate::primitives::reveal_highlight::{
    REVEAL_MS, REVEAL_SELECTOR, reveal_inset, reveal_outset,
};
use crate::settings::{PREVIEW_DELAY_MS, SettingsWindowView};
use crate::sidebar::motion_clock;

const MID_HOLD: Duration = Duration::from_millis(500);

struct Settings<'a> {
    handle: WindowHandle<SettingsWindowView>,
    cx: &'a mut TestAppContext,
}

impl<'a> Settings<'a> {
    fn open(cx: &'a mut TestAppContext) -> Self {
        let host = MockUiHost::fresh();
        host.open_window(WindowKind::Main, Some("https://example.com"))
            .expect("main");
        let shared: Arc<dyn UiHost> = host;
        let handle = settings_window(cx, shared);
        cx.run_until_parked();
        Settings { handle, cx }
    }

    fn visual(&mut self) -> VisualTestContext {
        let v = VisualTestContext::from_window(self.handle.into(), self.cx);
        v.run_until_parked();
        v
    }

    fn bounds(&mut self, sel: &str) -> Option<Bounds<Pixels>> {
        let sel: &'static str = Box::leak(sel.to_owned().into_boxed_str());
        self.visual().debug_bounds(sel)
    }

    fn click(&mut self, sel: &str) {
        let at = self.bounds(sel).unwrap_or_else(|| panic!("{sel}")).center();
        let mut v = self.visual();
        v.simulate_click(at, Modifiers::none());
        v.run_until_parked();
    }

    fn search_and_open(&mut self, query: &str, row: &str) {
        self.click("settings-search");
        self.cx.simulate_input(self.handle.into(), query);
        self.cx.run_until_parked();
        self.advance(Duration::from_millis(PREVIEW_DELAY_MS * 2));
        self.click(&format!("settings-result:{row}"));
    }

    fn reveal(&mut self, row: &'static str) {
        self.handle
            .update(self.cx, |v, _, cx| v.reveal(row, cx))
            .expect("open");
        self.cx.run_until_parked();
    }

    fn advance(&mut self, by: Duration) {
        motion_clock::advance(by);
        self.cx.executor().advance_clock(by);
        let mut v = self.visual();
        v.update(|w, _| w.refresh());
        v.run_until_parked();
    }

    fn highlight(&mut self) -> Option<Bounds<Pixels>> {
        self.bounds(REVEAL_SELECTOR)
    }
}

fn room(outer: Bounds<Pixels>, inner: Bounds<Pixels>) -> [f32; 4] {
    [
        f32::from(inner.left() - outer.left()),
        f32::from(inner.top() - outer.top()),
        f32::from(outer.right() - inner.right()),
        f32::from(outer.bottom() - inner.bottom()),
    ]
}

fn assert_room(outer: Bounds<Pixels>, inner: Bounds<Pixels>, least: f32, what: &str) {
    let sides = room(outer, inner);
    assert!(
        sides.iter().all(|side| *side >= least - 0.01),
        "{what}: wanted at least {least}px on left, top, right, bottom, got {sides:?}"
    );
}

#[gpui::test]
fn a_searched_picture_field_is_outlined_with_room_on_every_side(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let mut s = Settings::open(cx);
    s.search_and_open("theme", "appearance.theme");
    s.advance(MID_HOLD);
    let content = s
        .bounds("setting:appearance.theme")
        .expect("theme field shown");
    let lit = s.highlight().expect("the revealed field is lit");
    assert_room(
        lit,
        content,
        reveal_outset(),
        "theme highlight around its field",
    );
}

#[gpui::test]
fn a_revealed_toggle_row_lights_inside_its_own_card(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let mut s = Settings::open(cx);
    s.search_and_open("adaptive dark", "appearance.adaptiveDarkMode");
    s.advance(MID_HOLD);
    let card = s
        .bounds("setting:appearance.adaptiveDarkMode")
        .expect("row shown");
    let toggle = s.bounds("toggle:adaptiveDarkMode").expect("toggle shown");
    let lit = s.highlight().expect("the revealed row is lit");
    assert_room(card, lit, reveal_inset(), "row highlight inside its card");
    assert_room(
        lit,
        toggle,
        reveal_inset(),
        "row highlight around its toggle",
    );
}

#[gpui::test]
fn a_revealed_section_header_is_outlined_with_room_on_every_side(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let mut s = Settings::open(cx);
    s.reveal("automations.liveFolders");
    s.advance(MID_HOLD);
    let header = s
        .bounds("setting:automations.liveFolders")
        .expect("header shown");
    let lit = s.highlight().expect("the revealed header is lit");
    assert_room(
        lit,
        header,
        reveal_outset(),
        "section highlight around its header",
    );
}

#[gpui::test]
fn the_reveal_highlight_is_gone_once_its_envelope_ends(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let mut s = Settings::open(cx);
    s.search_and_open("theme", "appearance.theme");
    s.advance(MID_HOLD);
    assert!(s.highlight().is_some());
    s.advance(Duration::from_millis(REVEAL_MS) - MID_HOLD);
    assert!(s.highlight().is_none(), "still lit after {REVEAL_MS}ms");
    assert_eq!(
        s.handle
            .read_with(&*s.cx, |v, _| v.flashed())
            .expect("open"),
        None
    );
}

#[gpui::test]
fn revealing_the_lit_row_again_keeps_it_lit_instead_of_blinking(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let mut s = Settings::open(cx);
    s.reveal("appearance.theme");
    s.advance(MID_HOLD);
    s.reveal("appearance.theme");
    s.advance(Duration::from_millis(1));
    let glow = s
        .handle
        .read_with(&*s.cx, |v, _| v.flash_glow("appearance.theme"))
        .expect("open");
    assert_eq!(glow, 1.0);
}

#[gpui::test]
fn a_clicked_result_is_not_overtaken_by_the_pending_preview(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let mut s = Settings::open(cx);
    s.click("settings-search");
    s.cx.simulate_input(s.handle.into(), "theme");
    s.cx.run_until_parked();
    let second = s
        .handle
        .read_with(&*s.cx, |v, _| crate::settings::panes::result_rows(v)[1].id)
        .expect("open");
    s.click(&format!("settings-result:{second}"));
    s.advance(MID_HOLD);
    let flashed = s
        .handle
        .read_with(&*s.cx, |v, _| v.flashed())
        .expect("open");
    assert_eq!(flashed, Some(second));
}

fn searchable_rows(s: &mut Settings) -> Vec<&'static str> {
    s.handle
        .read_with(&*s.cx, |v, _| {
            crate::settings::rows::ROWS
                .iter()
                .filter(|row| row.searchable_in(&v.state.settings, &v.system))
                .map(|row| row.id)
                .collect()
        })
        .expect("open")
}

fn unlit_or_out_of_view(s: &mut Settings) -> Vec<String> {
    let mut misses = Vec::new();
    for id in searchable_rows(s) {
        s.reveal(id);
        s.advance(MID_HOLD);
        let viewport = s.bounds("settings-content").expect("pane content shown");
        let top = viewport.top() + gpui::px(crate::settings::TITLEBAR);
        match s.highlight() {
            None => misses.push(format!("{id}: nothing lit")),
            Some(lit) if lit.top() < top - gpui::px(0.5) || lit.bottom() > viewport.bottom() => {
                misses.push(format!(
                    "{id}: lit {:?}..{:?} outside {:?}..{:?}",
                    lit.top(),
                    lit.bottom(),
                    top,
                    viewport.bottom()
                ))
            }
            Some(_) => {}
        }
        s.advance(Duration::from_millis(REVEAL_MS));
    }
    misses
}

#[gpui::test]
fn every_searchable_row_lights_a_block_inside_the_scrolled_viewport(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let mut s = Settings::open(cx);
    let misses = unlit_or_out_of_view(&mut s);
    assert!(misses.is_empty(), "{misses:#?}");
}

fn syncing() -> crate::host_data::SyncStatus {
    use crate::host_data::SyncStatus;
    use crate::sync_api::{FolderInfo, SyncEngineView, SyncState, SyncedDevice};
    let folder = FolderInfo {
        path: "/tmp/sync-test/Ardia Sync".into(),
        default_path: "/tmp/sync-test/Ardia Sync".into(),
        icloud_available: true,
        exists: true,
        writable: true,
        ..FolderInfo::default()
    };
    SyncStatus {
        loaded: true,
        enabled: true,
        folder: Some(folder.path.clone()),
        engine: SyncEngineView {
            state: SyncState::Updated,
            folder_info: Some(folder),
            devices: (0..6)
                .map(|n| SyncedDevice {
                    id: format!("D{n}"),
                    name: format!("Mac {n}"),
                    current: n == 0,
                    ..SyncedDevice::default()
                })
                .collect(),
            ..SyncEngineView::default()
        },
        ..SyncStatus::default()
    }
}

#[gpui::test]
fn every_searchable_row_lights_inside_the_viewport_while_syncing(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("main");
    host.set_sync_status(syncing());
    let shared: Arc<dyn UiHost> = host;
    let handle = settings_window(cx, shared);
    cx.run_until_parked();
    let mut s = Settings { handle, cx };
    assert!(
        s.handle
            .read_with(&*s.cx, |v, _| v.system.sync_on)
            .expect("open")
    );
    let misses = unlit_or_out_of_view(&mut s);
    assert!(misses.is_empty(), "{misses:#?}");
}

#[gpui::test]
fn a_hidden_result_lights_the_setting_that_turns_it_on(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let mut s = Settings::open(cx);
    for (hidden, enabler) in [
        (
            "appearance.minimalismPinnedIcons",
            "appearance.minimalismMode",
        ),
        ("general.syncFolder", "general.sync"),
        ("general.whatSyncs", "general.sync"),
        ("general.syncDevices", "general.sync"),
    ] {
        s.reveal(hidden);
        s.advance(MID_HOLD);
        let flashed = s
            .handle
            .read_with(&*s.cx, |v, _| v.flashed())
            .expect("open");
        assert_eq!(flashed, Some(enabler), "{hidden}");
        let shown = s
            .bounds(&format!("setting:{enabler}"))
            .or_else(|| s.bounds("sync-section"));
        let lit = s
            .highlight()
            .unwrap_or_else(|| panic!("{hidden} lit nothing"));
        let shown = shown.unwrap_or_else(|| panic!("{enabler} not shown"));
        assert!(
            shown.intersects(&lit),
            "{hidden}: {lit:?} away from {shown:?}"
        );
        s.advance(Duration::from_millis(REVEAL_MS));
    }
}

#[gpui::test]
fn every_search_result_keeps_its_place_on_one_line(cx: &mut TestAppContext) {
    use crate::primitives::tokens::line_height;
    let _clock = SteppedClock::start();
    let mut s = Settings::open(cx);
    s.click("settings-search");
    s.cx.simulate_input(s.handle.into(), "autofill");
    s.cx.run_until_parked();
    let plain: Vec<&'static str> = s
        .handle
        .read_with(&*s.cx, |v, _| {
            crate::settings::panes::result_rows(v)
                .into_iter()
                .filter(|row| row.shown_in(&v.state.settings, &v.system))
                .filter(|row| crate::settings::rows::keyword_note(row, "autofill").is_none())
                .map(|row| row.id)
                .collect()
        })
        .expect("open");
    let one_line = line_height::caption();
    let mut checked = 0;
    for id in plain {
        let Some(place) = s.bounds(&format!("settings-place:{id}")) else {
            continue;
        };
        checked += 1;
        assert!(
            f32::from(place.size.height) <= one_line + 0.5,
            "{id} wraps its place: {:?} tall, one line is {one_line}",
            place.size.height
        );
    }
    assert!(checked > 2, "only {checked} results checked");
}

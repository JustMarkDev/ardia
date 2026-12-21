use std::path::{Path, PathBuf};

use ardia_state::DownloadId;
use ardia_state::downloads::{Download, DownloadState};
use ardia_state::windows::Popover;
use gpui::{
    InputEvent as _, Modifiers, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    TestAppContext,
};

use super::support::{InWindow, SteppedClock, popover};
use crate::mock::HostCall;
use crate::primitives::file_drag::PrivateFileDrag;
use crate::tests::support::Browser;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ardia-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::canonicalize(&dir).expect("canonical dir")
}

fn download(id: &str, path: &Path, state: DownloadState, start_time: f64) -> Download {
    Download {
        id: DownloadId::new(id),
        url: format!("https://files.example/{id}"),
        filename: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        path: path.to_string_lossy().into_owned(),
        state,
        failure_reason: None,
        paused: false,
        dangerous: None,
        received: 10.0,
        total: 10.0,
        speed: 0.0,
        mime_type: "image/png".into(),
        profile: None,
        off_the_record: None,
        staging: None,
        start_time: Some(start_time),
        file: None,
        extra: Default::default(),
    }
}

fn add(browser: &Browser, cx: &mut TestAppContext, download: Download) {
    browser.upsert_download(cx, download);
    crate::pages::downloads::recheck_files();
    browser.redraw(cx);
}

#[gpui::test]
fn download_actions_have_equal_top_bottom_and_trailing_insets(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let dir = scratch("popover-action-insets");
    let path = dir.join("report.pdf");
    std::fs::write(&path, b"report").expect("demo download");
    add(
        &browser,
        cx,
        download("ready", &path, DownloadState::Finished, 1.0),
    );
    add(
        &browser,
        cx,
        download("busy", &path, DownloadState::Downloading, 2.0),
    );
    browser.set_popover(cx, Some(Popover::Downloads));
    browser.redraw(cx);
    for (row, button) in [
        ("download-row-ready", "download-reveal:ready"),
        ("download-row-busy", "download-cancel:busy"),
    ] {
        let outer = browser.drawn(cx, row);
        let action = browser.drawn(cx, button);
        let gap = outer.right() - action.right();
        assert_eq!(gap, action.top() - outer.top(), "{button}");
        assert_eq!(gap, outer.bottom() - action.bottom(), "{button}");
    }
    std::fs::remove_dir_all(dir).expect("remove demo download");
}

fn button(browser: &Browser, cx: &mut TestAppContext) -> Point<Pixels> {
    browser.drawn(cx, "downloads-button").center()
}

fn press_and_move_off_button(browser: &Browser, cx: &mut TestAppContext) -> Option<PathBuf> {
    let at = button(browser, cx);
    let away = gpui::point(at.x + gpui::px(40.), at.y);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(
            MouseMoveEvent {
                position: away,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::none(),
            }
            .to_platform_input(),
            cx,
        );
        cx.active_drag_value::<PrivateFileDrag>()
            .map(|drag| drag.0.clone())
    })
}

fn release_at(browser: &Browser, cx: &mut TestAppContext, position: Point<Pixels>) {
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(
            MouseMoveEvent {
                position,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::none(),
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            MouseUpEvent {
                position,
                button: MouseButton::Left,
                modifiers: Modifiers::none(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
    });
    cx.run_until_parked();
}

fn still_dragging(browser: &Browser, cx: &mut TestAppContext) -> bool {
    cx.in_window(browser.handle.into(), |_, _, cx| cx.has_active_drag())
}

#[gpui::test]
fn the_downloads_button_drags_out_the_newest_finished_file(cx: &mut TestAppContext) {
    let dir = scratch("button-drag");
    let older = dir.join("older.png");
    let newest = dir.join("photo.png");
    std::fs::write(&older, b"png").expect("file");
    std::fs::write(&newest, b"png").expect("file");
    let browser = Browser::open(cx);
    add(
        &browser,
        cx,
        download("older", &older, DownloadState::Finished, 1_000.0),
    );
    add(
        &browser,
        cx,
        download("newest", &newest, DownloadState::Finished, 2_000.0),
    );
    let tabs_before = browser.state().tabs.len();
    assert_eq!(
        press_and_move_off_button(&browser, cx),
        Some(newest.clone()),
        "the circle drags the newest download's file"
    );
    assert!(
        crate::primitives::file_drag::outbound(&newest).is_none(),
        "nothing is offered before the file is checked off the UI thread"
    );
    cx.run_until_parked();
    assert!(
        still_dragging(&browser, cx),
        "the checked file keeps dragging"
    );
    assert_eq!(
        crate::primitives::file_drag::outbound(&newest).map(|files| files.entries().to_vec()),
        Some(vec![(newest.clone(), false)])
    );
    let at = button(&browser, cx);
    release_at(&browser, cx, at);
    assert_eq!(
        browser.state().tabs.len(),
        tabs_before,
        "dropping back on the circle opens nothing"
    );
    assert_eq!(
        popover(&browser),
        Some(Popover::Downloads),
        "a drag let go on the circle counts as its click"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn the_downloads_button_does_not_drag_an_unfinished_newest_download(cx: &mut TestAppContext) {
    let dir = scratch("button-drag-busy");
    let done = dir.join("done.png");
    let partial = dir.join("partial.zip");
    std::fs::write(&done, b"png").expect("file");
    std::fs::write(&partial, b"zip").expect("file");
    let browser = Browser::open(cx);
    add(
        &browser,
        cx,
        download("done", &done, DownloadState::Finished, 1_000.0),
    );
    add(
        &browser,
        cx,
        download("busy", &partial, DownloadState::Downloading, 2_000.0),
    );
    assert_eq!(press_and_move_off_button(&browser, cx), None);
    let at = button(&browser, cx);
    release_at(&browser, cx, at);
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn a_file_deleted_after_the_button_drew_stops_the_drag_and_disarms_it(cx: &mut TestAppContext) {
    let dir = scratch("button-drag-gone");
    let file = dir.join("gone.png");
    std::fs::write(&file, b"png").expect("file");
    let browser = Browser::open(cx);
    add(
        &browser,
        cx,
        download("gone", &file, DownloadState::Finished, 1_000.0),
    );
    std::fs::remove_file(&file).expect("delete");
    assert_eq!(
        press_and_move_off_button(&browser, cx),
        Some(file.clone()),
        "the drag starts before the file is checked"
    );
    cx.run_until_parked();
    assert!(
        !still_dragging(&browser, cx),
        "the check stops the drag once the file is gone"
    );
    assert!(crate::primitives::file_drag::outbound(&file).is_none());
    let at = button(&browser, cx);
    release_at(&browser, cx, at);
    browser.redraw(cx);
    assert_eq!(
        press_and_move_off_button(&browser, cx),
        None,
        "the circle no longer drags a file it found gone"
    );
    release_at(&browser, cx, at);
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn a_file_dropped_on_the_downloads_button_from_another_app_still_reaches_the_window(
    cx: &mut TestAppContext,
) {
    let dir = scratch("button-drop-through");
    let extension = dir.join("extension.crx");
    std::fs::write(&extension, b"crx").expect("file");
    let browser = Browser::open(cx);
    add(
        &browser,
        cx,
        download("ext", &extension, DownloadState::Finished, 1_000.0),
    );
    let at = button(&browser, cx);
    let mut visual = browser.visual(cx);
    visual.simulate_event(gpui::FileDropEvent::Entered {
        position: at,
        paths: gpui::ExternalPaths(smallvec::smallvec![extension.clone()]),
    });
    visual.simulate_event(gpui::FileDropEvent::Pending { position: at });
    visual.simulate_event(gpui::FileDropEvent::Submit { position: at });
    visual.run_until_parked();
    let installed: Vec<String> = browser
        .host
        .calls()
        .iter()
        .filter_map(|call| match call {
            HostCall::InstallCrx { path, .. } => Some(path.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        installed,
        vec![extension.to_string_lossy().into_owned()],
        "the window's own drop handler still gets the file"
    );
    assert_eq!(
        popover(&browser),
        None,
        "an outside drop never toggles the panel"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn a_download_that_starts_mid_drag_still_lets_the_circle_take_its_drag_back(
    cx: &mut TestAppContext,
) {
    let dir = scratch("button-drag-new");
    let first = dir.join("first.png");
    let second = dir.join("second.zip");
    std::fs::write(&first, b"png").expect("file");
    let browser = Browser::open(cx);
    add(
        &browser,
        cx,
        download("first", &first, DownloadState::Finished, 1_000.0),
    );
    assert_eq!(press_and_move_off_button(&browser, cx), Some(first));
    cx.run_until_parked();
    browser.upsert_download(
        cx,
        download("second", &second, DownloadState::Downloading, 2_000.0),
    );
    browser.redraw(cx);
    assert!(still_dragging(&browser, cx));
    let at = button(&browser, cx);
    release_at(&browser, cx, at);
    assert_eq!(
        popover(&browser),
        Some(Popover::Downloads),
        "the circle takes back the drag it started, whatever is newest now"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn a_check_that_lands_after_its_drag_ended_leaves_the_next_drag_alone(cx: &mut TestAppContext) {
    let dir = scratch("card-drag-late");
    let file = dir.join("late.png");
    let other = dir.join("other.png");
    std::fs::write(&file, b"png").expect("file");
    let browser = Browser::open(cx);
    add(
        &browser,
        cx,
        download("late", &file, DownloadState::Finished, 1_000.0),
    );
    browser.new_tab(cx, "ardia://downloads");
    browser.redraw(cx);
    let card = browser.drawn(cx, "download-card");
    std::fs::remove_file(&file).expect("delete");
    let away = gpui::point(card.center().x + gpui::px(40.), card.center().y);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(card.center(), MouseButton::Left, Modifiers::none());
    let dragged = |cx: &mut gpui::App| {
        cx.active_drag_value::<gpui::ExternalPaths>()
            .map(|paths| paths.paths().to_vec())
    };
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(
            MouseMoveEvent {
                position: away,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::none(),
            }
            .to_platform_input(),
            cx,
        );
        assert_eq!(dragged(cx), Some(vec![file.clone()]), "the card drags");
        window.dispatch_event(
            MouseUpEvent {
                position: away,
                button: MouseButton::Left,
                modifiers: Modifiers::none(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
        assert!(!cx.has_active_drag(), "letting go ends the card's drag");
        window.dispatch_event(
            gpui::FileDropEvent::Entered {
                position: away,
                paths: gpui::ExternalPaths(smallvec::smallvec![other.clone()]),
            }
            .to_platform_input(),
            cx,
        );
        assert_eq!(dragged(cx), Some(vec![other.clone()]), "another app's drag");
    });
    cx.run_until_parked();
    let still = cx.in_window(browser.handle.into(), |_, _, cx| dragged(cx));
    assert_eq!(
        still,
        Some(vec![other]),
        "the card's late check doesn't cancel another app's drag"
    );
    assert!(
        !crate::primitives::file_drag::rejected(&file),
        "and records nothing about the card's file"
    );
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(gpui::FileDropEvent::Exited.to_platform_input(), cx);
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[derive(Clone, Copy, Debug)]
enum DragOutSource {
    PopoverRow,
    ToolbarButton,
    DownloadsPageCard,
}

fn press_point(browser: &Browser, cx: &mut TestAppContext, source: DragOutSource) -> Point<Pixels> {
    let selector = match source {
        DragOutSource::PopoverRow => {
            browser
                .handle
                .update(cx, |view, window, cx| {
                    view.handle(
                        crate::msg::Msg::TogglePopover(Popover::Downloads),
                        window,
                        cx,
                    )
                })
                .expect("open");
            cx.run_until_parked();
            browser.redraw(cx);
            "download-row-held"
        }
        DragOutSource::ToolbarButton => "downloads-button",
        DragOutSource::DownloadsPageCard => {
            browser.new_tab(cx, "ardia://downloads");
            browser.redraw(cx);
            "download-card"
        }
    };
    browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{source:?} shows"))
        .center()
}

#[gpui::test]
fn a_file_dragged_out_of_downloads_survives_switching_apps_mid_drag(cx: &mut TestAppContext) {
    for source in [
        DragOutSource::PopoverRow,
        DragOutSource::ToolbarButton,
        DragOutSource::DownloadsPageCard,
    ] {
        let dir = scratch(&format!("app-switch-drag-{source:?}"));
        let file = dir.join("held.png");
        std::fs::write(&file, b"png").expect("file");
        let browser = Browser::open(cx);
        add(
            &browser,
            cx,
            download("held", &file, DownloadState::Finished, 1_000.0),
        );
        browser
            .handle
            .update(cx, |_, window, _| window.activate_window())
            .expect("open");
        cx.run_until_parked();
        let at = press_point(&browser, cx, source);
        let within = gpui::point(at.x - gpui::px(20.), at.y);
        let mut visual = browser.visual(cx);
        visual.accept_external_drags();
        visual.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        cx.in_window(browser.handle.into(), |_, window, cx| {
            window.dispatch_event(
                MouseMoveEvent {
                    position: within,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: Modifiers::none(),
                }
                .to_platform_input(),
                cx,
            );
        });
        cx.run_until_parked();
        let visual = browser.visual(cx);
        assert!(
            visual.external_drag_files().is_empty(),
            "{source:?}: the checked file still drags inside the active window"
        );
        assert!(still_dragging(&browser, cx), "{source:?}");
        browser.visual(cx).deactivate_window();
        cx.run_until_parked();
        let visual = browser.visual(cx);
        assert_eq!(
            visual.external_drag_files(),
            vec![(file, false)],
            "{source:?}: switching apps hands the held file to macOS, which carries it into the next app"
        );
        assert!(
            !still_dragging(&browser, cx),
            "{source:?}: the platform owns the drag, nothing cancels it"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[derive(Clone, Copy, Debug)]
enum PageLayout {
    DockedSidebar,
    FloatingSidebar,
    TopTabs,
}

fn browser_on_a_page(cx: &mut TestAppContext, layout: PageLayout) -> Browser {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://upload.example/");
    let raw = std::ptr::NonNull::<u32>::dangling().as_ptr() as usize;
    browser.host.set_native_views(
        tab,
        Some(ardia_engine::NativeViewHandle(raw as *mut std::ffi::c_void)),
        None,
    );
    match layout {
        PageLayout::DockedSidebar => {}
        PageLayout::FloatingSidebar => {
            super::sidebar_peek_holds::hide_sidebar(&browser, cx);
            super::sidebar_peek_holds::peek_out(&browser, cx);
        }
        PageLayout::TopTabs => browser.keys(cx, "shift-cmd-s"),
    }
    browser.redraw(cx);
    browser
}

fn move_held(browser: &Browser, cx: &mut TestAppContext, position: Point<Pixels>) {
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(
            MouseMoveEvent {
                position,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::none(),
            }
            .to_platform_input(),
            cx,
        );
    });
    cx.run_until_parked();
    browser.redraw(cx);
}

fn download_reaches_the_page(cx: &mut TestAppContext, layout: PageLayout, source: DragOutSource) {
    let _clock = SteppedClock::start();
    let dir = scratch(&format!("page-drag-{layout:?}-{source:?}"));
    let file = dir.join("held.docx");
    std::fs::write(&file, b"docx").expect("file");
    let browser = browser_on_a_page(cx, layout);
    add(
        &browser,
        cx,
        download("held", &file, DownloadState::Finished, 1_000.0),
    );
    let page = browser.drawn(cx, "page").center();
    let at = press_point(&browser, cx, source);
    let mut visual = browser.visual(cx);
    visual.accept_external_drags();
    visual.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    move_held(&browser, cx, gpui::point(at.x - gpui::px(12.), at.y));
    assert!(still_dragging(&browser, cx));
    assert!(
        browser.visual(cx).external_drag_files().is_empty(),
        "the file stays in the window over its own chrome"
    );
    move_held(&browser, cx, page);
    assert_eq!(
        browser.visual(cx).external_drag_files(),
        vec![(file, false)],
        "over the page the platform carries the file itself"
    );
    assert!(!still_dragging(&browser, cx));
    let _ = std::fs::remove_dir_all(&dir);
}

fn another_apps_file_reaches_the_page(cx: &mut TestAppContext, layout: PageLayout) {
    let _clock = SteppedClock::start();
    let dir = scratch(&format!("chrome-crossing-{layout:?}"));
    let saved = dir.join("saved.png");
    std::fs::write(&saved, b"png").expect("file");
    let browser = browser_on_a_page(cx, layout);
    add(
        &browser,
        cx,
        download("saved", &saved, DownloadState::Finished, 1_000.0),
    );
    let page = browser.drawn(cx, "page").center();
    let chrome = button(&browser, cx);
    let mut visual = browser.visual(cx);
    visual.simulate_event(gpui::FileDropEvent::Entered {
        position: chrome,
        paths: gpui::ExternalPaths(smallvec::smallvec![PathBuf::from("/tmp/report.docx")]),
    });
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(still_dragging(&browser, cx));
    assert!(
        cx.hit_test_native_view(browser.handle.into(), page)
            .is_some(),
        "the page takes the drag once it is over it"
    );
    browser
        .visual(cx)
        .simulate_event(gpui::FileDropEvent::Exited);
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn a_downloads_row_reaches_the_page_beside_a_docked_sidebar(cx: &mut TestAppContext) {
    download_reaches_the_page(cx, PageLayout::DockedSidebar, DragOutSource::PopoverRow);
}

#[gpui::test]
fn a_downloads_row_reaches_the_page_under_a_floating_sidebar(cx: &mut TestAppContext) {
    download_reaches_the_page(cx, PageLayout::FloatingSidebar, DragOutSource::PopoverRow);
}

#[gpui::test]
fn a_downloads_row_reaches_the_page_below_top_tabs(cx: &mut TestAppContext) {
    download_reaches_the_page(cx, PageLayout::TopTabs, DragOutSource::PopoverRow);
}

#[gpui::test]
fn the_downloads_circle_reaches_the_page_beside_a_docked_sidebar(cx: &mut TestAppContext) {
    download_reaches_the_page(cx, PageLayout::DockedSidebar, DragOutSource::ToolbarButton);
}

#[gpui::test]
fn the_downloads_circle_reaches_the_page_under_a_floating_sidebar(cx: &mut TestAppContext) {
    download_reaches_the_page(
        cx,
        PageLayout::FloatingSidebar,
        DragOutSource::ToolbarButton,
    );
}

#[gpui::test]
fn the_downloads_circle_reaches_the_page_below_top_tabs(cx: &mut TestAppContext) {
    download_reaches_the_page(cx, PageLayout::TopTabs, DragOutSource::ToolbarButton);
}

#[gpui::test]
fn another_apps_file_reaches_the_page_after_crossing_a_docked_sidebar(cx: &mut TestAppContext) {
    another_apps_file_reaches_the_page(cx, PageLayout::DockedSidebar);
}

#[gpui::test]
fn another_apps_file_reaches_the_page_after_crossing_a_floating_sidebar(cx: &mut TestAppContext) {
    another_apps_file_reaches_the_page(cx, PageLayout::FloatingSidebar);
}

#[gpui::test]
fn another_apps_file_reaches_the_page_after_crossing_top_tabs(cx: &mut TestAppContext) {
    another_apps_file_reaches_the_page(cx, PageLayout::TopTabs);
}

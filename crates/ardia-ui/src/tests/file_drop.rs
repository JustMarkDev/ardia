use std::path::{Path, PathBuf};

use ardia_state::splits::SplitSide;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, TabId};
use gpui::{Pixels, Point, TestAppContext, point, px};

use super::support::{Browser, InWindow, SteppedClock, peeking};
use crate::mock::HostCall;
use crate::msg::Msg;

fn scratch_dir(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("ardia-ui-file-drop-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::canonicalize(dir).unwrap()
}

fn touch(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, b"dropped").unwrap();
    path
}

fn documents(dir: &Path) -> Vec<PathBuf> {
    vec![
        touch(dir, "Quarterly report.pdf"),
        touch(dir, "photo.png"),
        touch(dir, "Résumé 日本 #1.html"),
    ]
}

fn encoded(path: &Path) -> String {
    ardia_state::omnibox::local_file::local_file_url_of_path(path.to_str().unwrap()).unwrap()
}

fn drop_files_at(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>, paths: &[PathBuf]) {
    let mut visual = browser.visual(cx);
    visual.simulate_event(gpui::FileDropEvent::Entered {
        position: at,
        paths: gpui::ExternalPaths(paths.iter().cloned().collect()),
    });
    assert!(
        visual.update(|_, cx| cx.has_active_drag()),
        "the file drag is live"
    );
    visual.simulate_event(gpui::FileDropEvent::Pending { position: at });
    visual.simulate_event(gpui::FileDropEvent::Submit { position: at });
    visual.run_until_parked();
    assert!(
        !visual.update(|_, cx| cx.has_active_drag()),
        "the release ends the file drag"
    );
    browser.redraw(cx);
}

fn file_tabs(browser: &Browser) -> Vec<(TabId, String)> {
    let state = browser.state();
    state
        .windows
        .get(&browser.window)
        .expect("the window")
        .tab_ids
        .iter()
        .filter_map(|id| state.tabs.get(id))
        .filter(|tab| tab.url.starts_with("file://"))
        .map(|tab| (tab.id.clone(), tab.url.clone()))
        .collect()
}

fn file_urls(browser: &Browser) -> Vec<String> {
    file_tabs(browser).into_iter().map(|(_, url)| url).collect()
}

fn installed(browser: &Browser) -> Vec<String> {
    browser
        .host
        .calls()
        .iter()
        .filter_map(|call| match call {
            HostCall::InstallCrx { path, .. } => Some(path.clone()),
            _ => None,
        })
        .collect()
}

fn navigations(browser: &Browser) -> Vec<(TabId, String)> {
    browser
        .host
        .calls()
        .iter()
        .filter_map(|call| match call {
            HostCall::Navigate { tab, input, .. } => Some((tab.clone(), input.clone())),
            _ => None,
        })
        .collect()
}

fn two_tabs_first_shown(cx: &mut TestAppContext) -> (Browser, TabId) {
    let browser = Browser::open(cx);
    let first = browser.active();
    browser.new_tab(cx, "https://other.test/");
    browser.activate_tab(cx, &first);
    browser.redraw(cx);
    browser.settle_rows(cx);
    (browser, first)
}

fn empty_sidebar_point(browser: &Browser, cx: &mut TestAppContext) -> Point<Pixels> {
    let empty = browser.drawn(cx, "sidebar-empty");
    assert!(
        empty.size.height > px(8.),
        "the empty area is tall enough to drop on"
    );
    empty.center()
}

fn assert_opened_in_order(browser: &Browser, paths: &[PathBuf], tabs_before: usize) {
    let expected: Vec<String> = paths.iter().map(|path| encoded(path)).collect();
    assert_eq!(
        file_urls(browser),
        expected,
        "every file opens once, in drop order"
    );
    assert_eq!(browser.tab_count(), tabs_before + paths.len());
    let opened = file_tabs(browser);
    assert_eq!(
        browser.active(),
        opened[0].0,
        "the first dropped file is brought to the front"
    );
}

#[gpui::test]
fn files_dropped_on_the_empty_sidebar_open_as_encoded_file_tabs_at_the_end(
    cx: &mut TestAppContext,
) {
    let dir = scratch_dir("sidebar");
    let paths = documents(&dir);
    let (browser, _) = two_tabs_first_shown(cx);
    let before = browser.tab_count();
    let at = empty_sidebar_point(&browser, cx);
    drop_files_at(&browser, cx, at, &paths);
    assert_opened_in_order(&browser, &paths, before);
    for url in file_urls(&browser) {
        assert!(url.starts_with("file:///"), "{url} is a hostless file URL");
        assert!(!url.contains(' '), "{url} is percent-encoded");
    }
    assert!(file_urls(&browser)[2].ends_with("/R%C3%A9sum%C3%A9%20%E6%97%A5%E6%9C%AC%20%231.html"));
    let state = browser.state();
    let order = &state.windows.get(&browser.window).unwrap().tab_ids;
    assert_eq!(
        order[order.len() - paths.len()..].to_vec(),
        file_tabs(&browser)
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>(),
        "a drop below the rows lands at the end of the list"
    );
    assert!(installed(&browser).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn a_file_dropped_on_the_floating_sidebar_opens(cx: &mut TestAppContext) {
    let dir = scratch_dir("floating");
    let pdf = touch(&dir, "guide.pdf");
    let (browser, _) = two_tabs_first_shown(cx);
    browser.keys(cx, "cmd-s");
    browser.update(cx, |view, _, _| view.snap_dock(0.0));
    browser.redraw(cx);
    browser.update(cx, |view, window, cx| {
        view.handle(Msg::EdgeHover(false), window, cx);
        view.handle(Msg::EdgeHover(true), window, cx);
        view.peek.snap(1.0);
    });
    browser.redraw(cx);
    assert!(peeking(&browser), "the floating sidebar is out");
    let panel = browser.drawn(cx, "peek-sidebar");
    let at = empty_sidebar_point(&browser, cx);
    assert!(
        panel.contains(&at),
        "the empty area sits in the floating sidebar"
    );
    let before = browser.tab_count();
    drop_files_at(&browser, cx, at, std::slice::from_ref(&pdf));
    assert_opened_in_order(&browser, &[pdf], before);
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn a_file_dropped_where_no_chrome_target_claims_it_opens_through_the_window(
    cx: &mut TestAppContext,
) {
    let dir = scratch_dir("window");
    let html = touch(&dir, "index.html");
    let (browser, _) = two_tabs_first_shown(cx);
    let before = browser.tab_count();
    let page = browser.drawn(cx, "page");
    drop_files_at(&browser, cx, page.center(), std::slice::from_ref(&html));
    assert_opened_in_order(&browser, &[html], before);
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn files_dropped_on_an_empty_split_pane_open_in_that_pane(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let dir = scratch_dir("split");
    let paths = documents(&dir);
    let (browser, first) = two_tabs_first_shown(cx);
    let empty = open_empty_split(&browser, cx, &first);
    assert_ne!(empty, first);
    let panel = browser.drawn(cx, "split-empty-panel");
    browser.host.take_calls();
    drop_files_at(&browser, cx, panel.center(), &paths);
    let urls: Vec<String> = paths.iter().map(|path| encoded(path)).collect();
    assert_eq!(
        navigations(&browser).first(),
        Some(&(empty.clone(), urls[0].clone())),
        "the first file opens in the empty pane"
    );
    assert_eq!(
        file_urls(&browser),
        urls,
        "the rest open as tabs right after it"
    );
    assert!(
        browser
            .state()
            .split_of(empty.as_str())
            .is_some_and(|split| split.contains(first.as_str())),
        "the pane stays in its split"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn a_file_dropped_on_a_new_tab_page_at_the_new_tab_address_opens_there(cx: &mut TestAppContext) {
    let dir = scratch_dir("new-tab");
    let pdf = touch(&dir, "slides.pdf");
    let browser = Browser::open(cx);
    let restored = browser.new_tab(cx, ardia_state::omnibox::new_tab::NEW_TAB_ADDRESS);
    browser.activate_tab(cx, &restored);
    browser.redraw(cx);
    let page = browser.drawn(cx, "new-tab-page");
    browser.host.take_calls();
    drop_files_at(&browser, cx, page.center(), std::slice::from_ref(&pdf));
    assert_eq!(navigations(&browser), vec![(restored, encoded(&pdf))]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn missing_relative_and_folder_paths_open_nothing(cx: &mut TestAppContext) {
    let dir = scratch_dir("refused");
    let bundle = dir.join("Calculator.app");
    std::fs::create_dir_all(bundle.join("Contents")).unwrap();
    let (browser, first) = two_tabs_first_shown(cx);
    let before = browser.tab_count();
    let at = empty_sidebar_point(&browser, cx);
    for paths in [
        vec![dir.join("gone.pdf")],
        vec![PathBuf::from("relative.pdf")],
        vec![bundle.clone()],
        vec![dir.clone()],
        vec![dir.join("gone.pdf"), PathBuf::new(), bundle],
    ] {
        drop_files_at(&browser, cx, at, &paths);
        assert_eq!(browser.tab_count(), before, "{paths:?} opened a tab");
        assert_eq!(browser.active(), first);
    }
    assert!(installed(&browser).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn extensions_dropped_on_the_sidebar_install_only_outside_private_windows(cx: &mut TestAppContext) {
    let dir = scratch_dir("private");
    let crx = touch(&dir, "tool.crx");
    let pdf = touch(&dir, "notes.pdf");
    let (main, _) = two_tabs_first_shown(cx);
    let before = main.tab_count();
    let at = empty_sidebar_point(&main, cx);
    drop_files_at(&main, cx, at, std::slice::from_ref(&crx));
    assert_eq!(installed(&main), vec![crx.to_string_lossy().into_owned()]);
    assert_eq!(
        main.tab_count(),
        before,
        "an extension never opens as a page"
    );

    let private = Browser::open_kind(cx, WindowKind::Incognito, |_| {});
    private.redraw(cx);
    private.settle_rows(cx);
    let before = private.tab_count();
    let at = empty_sidebar_point(&private, cx);
    drop_files_at(&private, cx, at, std::slice::from_ref(&crx));
    assert!(
        installed(&private).is_empty(),
        "a private window installs nothing"
    );
    assert_eq!(private.tab_count(), before);
    drop_files_at(&private, cx, at, std::slice::from_ref(&pdf));
    assert_opened_in_order(&private, &[pdf], before);
    let _ = std::fs::remove_dir_all(&dir);
}

fn window_size(browser: &Browser, cx: &mut TestAppContext) -> gpui::Size<Pixels> {
    cx.in_window(browser.handle.into(), |_, window, _| window.viewport_size())
}

fn grid(size: gpui::Size<Pixels>, step: f32) -> Vec<Point<Pixels>> {
    let (width, height) = (f32::from(size.width), f32::from(size.height));
    let across = (width / step).floor() as usize;
    let down = (height / step).floor() as usize;
    (0..down)
        .flat_map(|row| {
            (0..across).map(move |column| {
                point(
                    px(step / 2.0 + column as f32 * step),
                    px(step / 2.0 + row as f32 * step),
                )
            })
        })
        .collect()
}

#[gpui::test]
fn a_file_dropped_anywhere_on_the_window_opens_it_once(cx: &mut TestAppContext) {
    let dir = scratch_dir("sweep");
    let pdf = touch(&dir, "sweep.pdf");
    let url = encoded(&pdf);
    for layout in ["sidebar", "top"] {
        let (browser, first) = two_tabs_first_shown(cx);
        if layout == "top" {
            browser.keys(cx, "shift-cmd-s");
            browser.redraw(cx);
        }
        let before = browser.tab_count();
        let mut missed = Vec::new();
        let points = grid(window_size(&browser, cx), 96.0);
        assert!(points.len() >= 40, "the sweep covers the whole window");
        for at in points {
            drop_files_at(&browser, cx, at, std::slice::from_ref(&pdf));
            let opened = file_tabs(&browser);
            if opened.len() != 1 || opened[0].1 != url || browser.tab_count() != before + 1 {
                missed.push((f32::from(at.x), f32::from(at.y), opened.len()));
            }
            browser.close_tabs(cx, opened.into_iter().map(|(id, _)| id).collect());
            browser.activate_tab(cx, &first);
            browser.redraw(cx);
        }
        assert_eq!(
            missed,
            Vec::new(),
            "{layout}: points where a dropped file did not open exactly once"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

fn open_empty_split(browser: &Browser, cx: &mut TestAppContext, first: &TabId) -> TabId {
    browser.activate_tab(cx, first);
    browser.act(
        cx,
        Action::OpenSplitPane {
            window: browser.window.clone(),
            side: SplitSide::Right,
            url: None,
        },
    );
    browser.settle_split_motion(cx);
    browser.redraw(cx);
    browser.active()
}

fn open_new_tab_page(browser: &Browser, cx: &mut TestAppContext) -> TabId {
    let tab = browser.new_tab(cx, ardia_state::omnibox::new_tab::NEW_TAB_ADDRESS);
    browser.activate_tab(cx, &tab);
    browser.redraw(cx);
    tab
}

fn sweep_inside(bounds: gpui::Bounds<Pixels>, step: f32) -> Vec<Point<Pixels>> {
    grid(bounds.size, step)
        .into_iter()
        .map(|at| bounds.origin + at)
        .collect()
}

#[gpui::test]
fn a_file_dropped_anywhere_on_an_empty_pane_opens_in_that_pane(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let dir = scratch_dir("pane-sweep");
    let pdf = touch(&dir, "pane.pdf");
    let url = encoded(&pdf);
    for surface in ["split-empty", "new-tab-page"] {
        let (browser, first) = two_tabs_first_shown(cx);
        let probe = match surface {
            "split-empty" => open_empty_split(&browser, cx, &first),
            _ => open_new_tab_page(&browser, cx),
        };
        let bounds = browser.drawn(
            cx,
            if surface == "split-empty" {
                "split-empty"
            } else {
                "new-tab-page"
            },
        );
        browser.close_tabs(cx, vec![probe]);
        let short_side = f32::from(bounds.size.width).min(f32::from(bounds.size.height));
        let points = sweep_inside(bounds, (short_side / 6.0).max(4.0));
        assert!(points.len() >= 30, "{surface}: the sweep covers the pane");
        let mut missed = Vec::new();
        for at in points {
            let pane = match surface {
                "split-empty" => open_empty_split(&browser, cx, &first),
                _ => open_new_tab_page(&browser, cx),
            };
            browser.host.take_calls();
            drop_files_at(&browser, cx, at, std::slice::from_ref(&pdf));
            if navigations(&browser) != vec![(pane.clone(), url.clone())] {
                missed.push((f32::from(at.x), f32::from(at.y)));
            }
            let mut opened: Vec<TabId> =
                file_tabs(&browser).into_iter().map(|(id, _)| id).collect();
            opened.push(pane);
            browser.close_tabs(cx, opened);
            browser.activate_tab(cx, &first);
            browser.redraw(cx);
        }
        assert_eq!(
            missed,
            Vec::new(),
            "{surface}: points where a dropped file did not open in the pane"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

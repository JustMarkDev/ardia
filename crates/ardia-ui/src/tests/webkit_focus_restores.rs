use ardia_state::TabId;
use gpui::TestAppContext;

use super::support::{
    Browser, Telemetry, outlast_page_focus_wait, retry_frames, sleep_frames as frames,
    start_telemetry,
};

struct Sharing {
    dir: std::path::PathBuf,
    on: Option<ardia_telemetry::consent::Consent>,
    _scope: ardia_telemetry::scope::Entered,
}

impl Drop for Sharing {
    fn drop(&mut self) {
        ardia_telemetry::client::stop();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn sharing_on(tag: &str) -> Sharing {
    let Telemetry { dir, on, scope } = start_telemetry(tag, "11111111-2222-4333-8444-555555555560");
    Sharing {
        dir,
        on,
        _scope: scope,
    }
}

fn taken(sharing: &Sharing) -> impl Fn(&str) -> u64 {
    let counts = ardia_telemetry::counts::take(sharing.on.as_ref());
    move |field| {
        counts
            .get(field)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    }
}

fn webkit_tabs(cx: &mut TestAppContext, sharing: &Sharing, count: usize) -> (Browser, Vec<TabId>) {
    let browser = Browser::open(cx);
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("engineMode", "webkit"),
    );
    let tabs: Vec<TabId> = (0..count)
        .map(|i| browser.new_tab(cx, &format!("https://webkit{i}.test/page")))
        .collect();
    browser.redraw(cx);
    browser.settle_rows(cx);
    outlast_page_focus_wait(cx);
    frames(&browser, cx, 6);
    let _ = ardia_telemetry::counts::take(sharing.on.as_ref());
    (browser, tabs)
}

#[gpui::test]
fn a_webkit_page_that_takes_the_keyboard_on_activation_is_counted(cx: &mut TestAppContext) {
    let sharing = sharing_on("webkit-focus-restored");
    let (browser, tabs) = webkit_tabs(cx, &sharing, 3);
    let tab = tabs[1].clone();
    browser.activate_tab(cx, &tab);
    assert!(browser.view(cx, |view| view.waits_for_page_focus()));
    browser.host.set_native_views(
        tab,
        Some(ardia_engine::NativeViewHandle(
            std::ptr::NonNull::<u8>::dangling().as_ptr().cast(),
        )),
        None,
    );
    frames(&browser, cx, retry_frames());
    assert!(!browser.view(cx, |view| view.waits_for_page_focus()));
    let field = taken(&sharing);
    assert_eq!(field("webkit_focus_restores"), 1);
    assert_eq!(field("webkit_focus_restores_gave_up"), 0);
    assert_eq!(field("webkit_focus_restores_kept"), 0);
}

fn attach_page(browser: &Browser, tab: &TabId) {
    browser.host.set_native_views(
        tab.clone(),
        Some(ardia_engine::NativeViewHandle(
            std::ptr::NonNull::<u8>::dangling().as_ptr().cast(),
        )),
        None,
    );
}

#[gpui::test]
fn a_webkit_page_that_refuses_the_keyboard_on_activation_is_counted_as_refused(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("webkit-focus-refused");
    let (browser, tabs) = webkit_tabs(cx, &sharing, 3);
    let tab = tabs[1].clone();
    browser.host.refuse_page_focus(tab.clone());
    browser.activate_tab(cx, &tab);
    assert!(browser.view(cx, |view| view.waits_for_page_focus()));
    attach_page(&browser, &tab);
    frames(&browser, cx, retry_frames() + 3);
    assert!(!browser.view(cx, |view| view.waits_for_page_focus()));
    let field = taken(&sharing);
    assert_eq!(field("webkit_focus_restores_refused"), 1);
    assert_eq!(field("webkit_focus_restores"), 0);
    assert_eq!(field("webkit_focus_restores_gave_up"), 0);
    assert_eq!(field("webkit_focus_restores_kept"), 0);
}

#[gpui::test]
fn webkit_pages_already_shown_count_whether_they_took_the_keyboard_or_refused_it(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("webkit-focus-attached");
    let (browser, tabs) = webkit_tabs(cx, &sharing, 3);
    for tab in &tabs {
        attach_page(&browser, tab);
    }
    browser.host.refuse_page_focus(tabs[0].clone());
    frames(&browser, cx, retry_frames() + 3);
    let _ = taken(&sharing);

    browser.activate_tab(cx, &tabs[0]);
    frames(&browser, cx, retry_frames() + 3);
    let field = taken(&sharing);
    assert_eq!(field("webkit_focus_restores_refused"), 1);
    assert_eq!(field("webkit_focus_restores"), 0);

    browser.activate_tab(cx, &tabs[1]);
    frames(&browser, cx, retry_frames() + 3);
    let field = taken(&sharing);
    assert_eq!(field("webkit_focus_restores"), 1);
    assert_eq!(field("webkit_focus_restores_refused"), 0);
}

#[gpui::test]
fn a_webkit_page_whose_view_never_arrives_gives_up(cx: &mut TestAppContext) {
    let sharing = sharing_on("webkit-focus-gave-up");
    let (browser, tabs) = webkit_tabs(cx, &sharing, 3);
    browser.activate_tab(cx, &tabs[0]);
    assert!(browser.view(cx, |view| view.waits_for_page_focus()));
    outlast_page_focus_wait(cx);
    frames(&browser, cx, retry_frames());
    assert!(!browser.view(cx, |view| view.waits_for_page_focus()));
    let field = taken(&sharing);
    assert_eq!(field("webkit_focus_restores_gave_up"), 1);
    assert_eq!(field("webkit_focus_restores"), 0);
}

#[gpui::test]
fn a_webkit_page_activated_while_a_rename_holds_the_keyboard_leaves_it_there(
    cx: &mut TestAppContext,
) {
    let sharing = sharing_on("webkit-focus-kept");
    let (browser, tabs) = webkit_tabs(cx, &sharing, 3);
    browser.update(cx, |view, window, cx| {
        view.handle(
            crate::msg::Msg::Rename(Some(crate::msg::RenameTarget::Tab(tabs[2].clone()))),
            window,
            cx,
        )
    });
    cx.run_until_parked();
    browser.activate_tab(cx, &tabs[0]);
    assert!(!browser.view(cx, |view| view.waits_for_page_focus()));
    let field = taken(&sharing);
    assert_eq!(field("webkit_focus_restores_kept"), 1);
    assert_eq!(field("webkit_focus_restores"), 0);
}

#[gpui::test]
fn chromium_pages_count_no_webkit_restores(cx: &mut TestAppContext) {
    let sharing = sharing_on("webkit-focus-chromium");
    let browser = Browser::open(cx);
    let tabs: Vec<TabId> = (0..2)
        .map(|i| browser.new_tab(cx, &format!("https://chromium{i}.test/page")))
        .collect();
    browser.redraw(cx);
    let _ = ardia_telemetry::counts::take(sharing.on.as_ref());
    browser.activate_tab(cx, &tabs[0]);
    outlast_page_focus_wait(cx);
    frames(&browser, cx, retry_frames());
    let field = taken(&sharing);
    assert_eq!(field("webkit_focus_restores_gave_up"), 0);
    assert_eq!(field("webkit_focus_restores_kept"), 0);
    assert_eq!(field("webkit_focus_restores"), 0);
}

use ardia_state::ProfileId;
use ardia_state::settings::SettingsPatch;
use gpui::{Bounds, Pixels, Point, TestAppContext, px};

use super::support::{Browser, active_profile as profile, bar_titles};
use crate::UiHost;
use crate::mock::HostCall;
use crate::msg::Msg;
use crate::pages::bookmarks::edits;
use crate::profiles::layer::PeopleMsg;
use crate::report::state::{ReportCommand, ReportView};

fn beside(dialog: Bounds<Pixels>) -> Point<Pixels> {
    gpui::point(dialog.left() - px(40.), dialog.center().y)
}

fn clears(browser: &Browser) -> usize {
    browser
        .host
        .calls()
        .iter()
        .filter(|call| matches!(call, HostCall::ClearBrowsingData { .. }))
        .count()
}

fn report_closes(browser: &Browser) -> usize {
    browser
        .host
        .calls()
        .iter()
        .filter(|call| matches!(call, HostCall::Report(ReportCommand::Close)))
        .count()
}

fn open_clear_dialog(browser: &Browser, cx: &mut TestAppContext) {
    browser.click(cx, "history-clear-data");
    assert!(browser.bounds(cx, "clear-data-dialog").is_some());
}

#[gpui::test]
fn return_clears_from_historys_clear_dialog_and_its_backdrop_closes_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.open_history_by_keyboard(cx);
    browser.redraw(cx);
    open_clear_dialog(&browser, cx);
    let dialog = browser.drawn(cx, "clear-data-dialog");
    browser.click_at(cx, beside(dialog));
    browser.redraw(cx);
    assert!(browser.bounds(cx, "clear-data-dialog").is_none());
    assert_eq!(clears(&browser), 0, "the backdrop closes without clearing");
    open_clear_dialog(&browser, cx);
    browser.keys(cx, "enter");
    browser.redraw(cx);
    assert_eq!(clears(&browser), 1, "Return presses Clear Data");
    assert!(browser.bounds(cx, "clear-data-dialog").is_none());
}

#[gpui::test]
fn escape_and_the_backdrop_close_the_report_sheet(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.host.set_report(Some(ReportView {
        window: Some(browser.window.clone()),
        ..ReportView::default()
    }));
    browser.redraw(cx);
    let sheet = browser.drawn(cx, "report-sheet");
    browser.keys(cx, "escape");
    assert_eq!(report_closes(&browser), 1, "Escape closes the sheet");
    browser.click_at(cx, beside(sheet));
    assert_eq!(report_closes(&browser), 2, "the backdrop closes the sheet");
}

#[gpui::test]
fn the_backdrop_closes_a_profile_sheet(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.update(cx, |view, window, cx| {
        view.handle(
            Msg::People(PeopleMsg::Rename(ProfileId::default_profile())),
            window,
            cx,
        )
    });
    cx.run_until_parked();
    let sheet = browser.drawn(cx, "rename-profile");
    browser.click_at(cx, beside(sheet));
    let layer = browser.view(cx, |view| view.people.clone());
    assert!(!layer.read_with(cx, |layer, _| layer.is_open()));
}

fn open_new_folder_prompt(browser: &Browser, cx: &mut TestAppContext) {
    edits::add_url_to_bar(
        browser.host.store(),
        &profile(browser),
        "Alpha",
        "https://alpha.example/",
    )
    .expect("a bookmark");
    let bar = browser
        .state()
        .bookmarks_of(&profile(browser))
        .map(|tree| tree.bar())
        .expect("a bookmarks bar");
    browser.update(cx, |view, _, cx| {
        let ctx = crate::bookmarks_bar::BarCtx::for_window(
            &view.host,
            &view.emit,
            &view.window_id,
            &view.look.p,
            false,
            cx,
        )
        .expect("the bar's context");
        crate::bookmarks_bar::dialog::prompt_new_folder(&ctx, bar.clone(), None, None, cx);
    });
    browser.redraw(cx);
    assert!(browser.bounds(cx, "bookmark-prompt").is_some());
}

#[gpui::test]
fn the_new_folder_prompt_ignores_its_backdrop_and_escape_cancels_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.patch(cx, SettingsPatch::new().set("bookmarksBar", "always"));
    open_new_folder_prompt(&browser, cx);
    browser.typed(cx, "Reading");
    let prompt = browser.drawn(cx, "bookmark-prompt");
    browser.click_at(cx, beside(prompt));
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "bookmark-prompt").is_some(),
        "a stray click keeps the typed name"
    );
    browser.keys(cx, "escape");
    browser.redraw(cx);
    assert!(browser.bounds(cx, "bookmark-prompt").is_none());
    assert!(!bar_titles(&browser).contains(&"Reading".to_owned()));
}

#[gpui::test]
fn escape_and_the_backdrop_close_the_bookmark_editor_without_saving(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    edits::add_url_to_bar(
        browser.host.store(),
        &profile(&browser),
        "Alpha",
        "https://alpha.example/",
    )
    .expect("a bookmark");
    browser.patch(cx, SettingsPatch::new().set("bookmarksBar", "always"));
    browser.new_tab(cx, "ardia://bookmarks");
    for close_with_escape in [true, false] {
        browser.click(cx, "bookmarks-organize");
        browser.click(cx, "bookmark-menu:Add Page…");
        let editor = browser.drawn(cx, "bookmark-dialog");
        assert!(
            browser
                .bounds(cx, "bookmark-dialog-title:Add Bookmark")
                .is_some()
        );
        browser.click(cx, "bookmark-dialog-field:URL");
        browser.typed(cx, "https://unsaved.example/");
        if close_with_escape {
            browser.keys(cx, "escape");
        } else {
            browser.click_at(cx, beside(editor));
        }
        browser.redraw(cx);
        assert!(browser.bounds(cx, "bookmark-dialog").is_none());
        assert_eq!(bar_titles(&browser), vec!["Alpha".to_owned()]);
    }
}

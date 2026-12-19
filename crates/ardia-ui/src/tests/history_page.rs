use ardia_state::Action;
use ardia_state::DownloadId;
use ardia_state::downloads::{Download, DownloadState};
use gpui::{Modifiers, MouseButton, TestAppContext};

use super::support::{Browser, active_profile as profile};
use crate::mock::HostCall;

fn visit(browser: &Browser, cx: &mut TestAppContext, url: &str, title: &str) {
    let profile = profile(browser);
    browser.act(
        cx,
        Action::RecordVisit {
            profile,
            url: url.into(),
            title: title.into(),
            favicon: None,
        },
    );
}

fn history_urls(browser: &Browser) -> Vec<String> {
    let profile = profile(browser);
    browser
        .state()
        .history_of(&profile)
        .map(|history| history.entries().map(|e| e.url.clone()).collect())
        .unwrap_or_default()
}

fn hover(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) {
    let bounds = browser.drawn(cx, selector);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(bounds.center(), None, Modifiers::none());
    visual.run_until_parked();
}

fn open_history(browser: &Browser, cx: &mut TestAppContext) {
    browser.open_history_by_keyboard(cx);
    browser.redraw(cx);
}

#[gpui::test]
fn history_lists_days_and_opens_rows_in_the_tab(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    visit(&browser, cx, "https://one.example/", "One");
    open_history(&browser, cx);
    let history = browser.active();
    assert!(browser.bounds(cx, "history-list").is_some());
    assert!(browser.bounds(cx, "history-clear-data").is_some());
    browser.click(cx, "history-link-0");
    assert!(browser.host.calls().iter().any(|call| matches!(call,
        HostCall::Navigate { tab, input, .. } if *tab == history && input == "https://one.example/")));
}

#[gpui::test]
fn the_empty_history_says_so(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    open_history(&browser, cx);
    assert!(browser.bounds(cx, "history-page").is_some());
    assert!(browser.bounds(cx, "history-list").is_none());
}

#[gpui::test]
fn selected_rows_are_deleted_after_confirming(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    visit(&browser, cx, "https://keep.example/", "Keep");
    visit(&browser, cx, "https://drop.example/", "Drop");
    open_history(&browser, cx);
    let first = {
        let profile = profile(&browser);
        let state = browser.state();
        let entries = crate::pages::history_model::entries_newest_first(
            state.history_of(&profile).map(|h| h.as_ref()),
        );
        entries[0].url.clone()
    };
    hover(&browser, cx, "history-link-0");
    browser.click(cx, "history-check-0");
    assert!(browser.bounds(cx, "history-delete-selection").is_some());
    browser.host.set_confirm_answer(false);
    browser.click(cx, "history-delete-selection");
    assert_eq!(history_urls(&browser).len(), 2, "Cancel keeps the pages");
    browser.host.set_confirm_answer(true);
    browser.click(cx, "history-delete-selection");
    let left = history_urls(&browser);
    assert_eq!(left.len(), 1);
    assert!(!left.contains(&first), "the checked page is gone");
    assert!(browser.host.calls().iter().any(|call| matches!(call,
        HostCall::Confirm { question, .. } if question.title == "Remove selected items?")));
    assert!(browser.bounds(cx, "history-clear-data").is_some());
}

#[gpui::test]
fn the_row_menu_removes_one_page_without_asking(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    visit(&browser, cx, "https://menu.example/", "Menu");
    open_history(&browser, cx);
    let row = browser.drawn(cx, "history-link-0");
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(row.center(), MouseButton::Right, Modifiers::none());
    visual.simulate_mouse_up(row.center(), MouseButton::Right, Modifiers::none());
    visual.run_until_parked();
    assert!(browser.bounds(cx, "history-menu").is_some());
    browser.click(cx, "history-menu-Remove");
    assert!(history_urls(&browser).is_empty());
    assert!(
        !browser
            .host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::Confirm { .. }))
    );
}

#[gpui::test]
fn clear_browsing_data_asks_the_host_for_the_last_hour(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    visit(&browser, cx, "https://recent.example/", "Recent");
    open_history(&browser, cx);
    browser.click(cx, "history-clear-data");
    assert!(browser.bounds(cx, "clear-data-dialog").is_some());
    browser.click(cx, "clear-data-confirm");
    let request = browser
        .host
        .calls()
        .into_iter()
        .find_map(|call| match call {
            HostCall::ClearBrowsingData { request, .. } => Some(request),
            _ => None,
        })
        .expect("the host clears data");
    assert!(request.history && request.site_data);
    assert_eq!(request.since, Some(request.started_at - 3_600_000));
    assert!(browser.bounds(cx, "clear-data-dialog").is_none());
    assert!(history_urls(&browser).is_empty());
}

#[gpui::test]
fn the_clear_command_opens_history_with_the_dialog(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.update(cx, |view, window, cx| {
        view.run_command("clearBrowsingData", window, cx)
    });
    cx.run_until_parked();
    browser.redraw(cx);
    assert_eq!(
        browser.state().tab(browser.active().as_str()).unwrap().url,
        "ardia://history"
    );
    assert!(browser.bounds(cx, "clear-data-dialog").is_some());
}

fn finished(id: &str, name: &str) -> Download {
    Download {
        id: DownloadId::new(id),
        url: format!("https://files.example/{name}"),
        filename: name.into(),
        path: format!("/nowhere/{name}"),
        state: DownloadState::Finished,
        failure_reason: None,
        paused: false,
        dangerous: None,
        received: 10.0,
        total: 10.0,
        speed: 0.0,
        mime_type: String::new(),
        profile: None,
        off_the_record: None,
        staging: None,
        start_time: None,
        file: None,
        extra: Default::default(),
    }
}

#[gpui::test]
fn hovering_a_download_does_not_paint_a_card_wide_action(cx: &mut TestAppContext) {
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    browser.upsert_download(cx, finished("d1", "report.pdf"));
    browser.new_tab(cx, "ardia://downloads");
    let card = browser.drawn(cx, "download-card");
    let fills = |cx: &mut TestAppContext| {
        browser.update(cx, |_, window, _| {
            let scale = window.scale_factor();
            window
                .painted_quads()
                .iter()
                .filter(|quad| {
                    let bounds = quad.bounds;
                    (bounds.size.width.0 / scale - f32::from(card.size.width)).abs() < 1.
                        && (bounds.size.height.0 / scale - f32::from(card.size.height)).abs() < 1.
                        && (bounds.origin.y.0 / scale - f32::from(card.origin.y)).abs() < 1.
                })
                .count()
        })
    };
    let resting = fills(cx);
    hover(&browser, cx, "download-card");
    browser.redraw(cx);
    crate::sidebar::motion_clock::advance(crate::primitives::tokens::hover_fade::show());
    browser.redraw(cx);
    assert_eq!(fills(cx), resting);
}

#[gpui::test]
fn the_downloads_page_lists_and_clears_downloads(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.upsert_download(cx, finished("d1", "report.pdf"));
    browser.new_tab(cx, "ardia://downloads");
    browser.redraw(cx);
    assert!(browser.bounds(cx, "downloads-page").is_some());
    assert!(browser.bounds(cx, "download-card").is_some());
    browser.click(cx, "downloads-clear-all");
    assert!(browser.state().downloads.items().is_empty());
    browser.redraw(cx);
    assert!(browser.bounds(cx, "download-card").is_none());
}

#[gpui::test]
fn view_all_downloads_opens_the_page(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.upsert_download(cx, finished("d2", "notes.txt"));
    browser.redraw(cx);
    browser.click(cx, "downloads-button");
    let panel = browser.drawn(cx, "downloads-popover");
    let footer = browser.drawn(cx, "downloads-view-all");
    assert_eq!(
        panel.bottom() - footer.bottom(),
        panel.right() - footer.right()
    );
    browser.click(cx, "downloads-view-all");
    browser.redraw(cx);
    assert_eq!(
        browser.state().tab(browser.active().as_str()).unwrap().url,
        "ardia://downloads"
    );
    assert!(browser.bounds(cx, "downloads-page").is_some());
}

#[gpui::test]
fn row_controls_wait_for_hover(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    visit(&browser, cx, "https://hover.example/", "Hover");
    open_history(&browser, cx);
    assert!(browser.bounds(cx, "history-more-0").is_none());
    hover(&browser, cx, "history-link-0");
    let row = browser.drawn(cx, "history-row-0");
    let button = browser.drawn(cx, "history-more-0");
    let inset = button.top() - row.top();
    assert_eq!(row.bottom() - button.bottom(), inset);
    assert_eq!(row.right() - button.right(), inset);
}

#[gpui::test]
fn native_row_menus_run_the_chosen_item(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    visit(&browser, cx, "https://native.example/", "Native");
    open_history(&browser, cx);
    browser.host.set_menu_pick(Some(Some("remove".to_owned())));
    let row = browser.drawn(cx, "history-link-0");
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(row.center(), MouseButton::Right, Modifiers::none());
    visual.simulate_mouse_up(row.center(), MouseButton::Right, Modifiers::none());
    visual.run_until_parked();
    let shown = browser
        .host
        .calls()
        .into_iter()
        .find_map(|call| match call {
            HostCall::ShowMenu(items) => Some(items),
            _ => None,
        })
        .expect("a native menu");
    let titles: Vec<String> = shown.iter().map(|item| item.title.clone()).collect();
    assert_eq!(
        titles,
        [
            "Open in New Tab",
            "Open in Split View",
            "Open in",
            "",
            "Copy Link",
            "Copy Link as Markdown",
            "More from This Site",
            "",
            "Remove from History"
        ]
    );
    assert!(shown[5].alternate);
    assert!(history_urls(&browser).is_empty());
    assert!(browser.bounds(cx, "history-menu").is_none());
}

#[gpui::test]
fn copying_a_download_link_from_its_menu_is_counted_as_uncleaned(cx: &mut TestAppContext) {
    let _scope = ardia_telemetry::scope::isolated();
    let dir = std::env::temp_dir().join(format!(
        "ardia-ui-url-copies-uncleaned-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(
        dir.join("telemetry.json"),
        serde_json::json!({"version": 2, "sharing": true, "installId": "11111111-2222-4333-8444-555555555560", "decidedAt": 1, "askDoneAt": 1, "epoch": "url-copies-uncleaned"}).to_string(),
    )
    .expect("doc");
    let _ = ardia_telemetry::client::start(ardia_telemetry::Config {
        data_dir: dir.clone(),
        info: ardia_telemetry::AppInfo {
            isolated: true,
            ..ardia_telemetry::AppInfo::default()
        },
        url: None,
        poster: None,
        continuing: true,
        launch_props: serde_json::Map::new(),
    });
    let on = ardia_telemetry::consent_now();
    assert!(on.is_some(), "sharing is on for this test");
    let browser = Browser::open(cx);
    browser.upsert_download(cx, finished("d4", "signed.zip"));
    browser.new_tab(cx, "ardia://downloads");
    browser.redraw(cx);
    let _ = ardia_telemetry::counts::take(on.as_ref());
    browser.host.set_menu_pick(Some(Some("copy".to_owned())));
    browser.click(cx, "download-more-d4");
    cx.run_until_parked();
    let counted = ardia_telemetry::counts::take(on.as_ref());
    ardia_telemetry::client::stop();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        counted
            .get("url_copies_uncleaned")
            .and_then(serde_json::Value::as_u64),
        Some(1)
    );
}

#[gpui::test]
fn native_download_menu_trashes_and_opens_when_done(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let mut active = finished("d3", "big.iso");
    active.state = DownloadState::Downloading;
    browser.upsert_download(cx, active);
    browser.new_tab(cx, "ardia://downloads");
    browser.redraw(cx);
    browser
        .host
        .set_menu_pick(Some(Some("whenDone".to_owned())));
    browser.click(cx, "download-more-d3");
    assert!(
        browser
            .host
            .calls()
            .contains(&HostCall::OpenWhenDone("d3".into()))
    );
}

#[gpui::test]
#[cfg(unix)]
fn a_finished_download_drags_out_as_its_file_and_drops_into_the_tab_list(cx: &mut TestAppContext) {
    use super::support::InWindow;
    use gpui::{InputEvent as _, MouseMoveEvent, MouseUpEvent};
    let dir = std::env::temp_dir().join(format!("ardia-download-drag-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("report.pdf");
    std::fs::write(&file, b"pdf").unwrap();
    let browser = Browser::open(cx);
    let mut download = finished("d1", "report.pdf");
    download.path = file.to_string_lossy().into_owned();
    browser.upsert_download(cx, download);
    let page = browser.new_tab(cx, "ardia://downloads");
    browser.redraw(cx);
    let card = browser.drawn(cx, "download-card");
    let row = browser.drawn(cx, Box::leak(format!("tab-row:{page}").into_boxed_str()));
    let tabs_before = browser.state().tabs.len();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(card.center(), MouseButton::Left, Modifiers::none());
    let path = file;
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.dispatch_event(
            MouseMoveEvent {
                position: row.center(),
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::none(),
            }
            .to_platform_input(),
            cx,
        );
        assert_eq!(
            cx.active_drag_value::<gpui::ExternalPaths>()
                .map(|p| p.paths().to_vec()),
            Some(vec![path]),
            "the card drags its file"
        );
        window.dispatch_event(
            MouseUpEvent {
                position: row.center(),
                button: MouseButton::Left,
                modifiers: Modifiers::none(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
    });
    cx.run_until_parked();
    let state = browser.state();
    assert_eq!(state.tabs.len(), tabs_before + 1, "the drop opened a tab");
    assert!(
        state
            .tabs
            .values()
            .any(|t| t.url.starts_with("file://") && t.url.ends_with("report.pdf")),
        "the new tab shows the file"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn large_history_page_renders_selects_and_navigates_with_items_with_revision(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let prof = profile(&browser);
    let now = ardia_state::store::now_ms();
    let entries: Vec<ardia_state::history::HistoryEntry> = (0..2_000)
        .map(|i| ardia_state::history::HistoryEntry {
            url: format!("https://site{}.example/page/{i}", i % 50),
            title: format!("{} Entry {i}", if i % 10 == 0 { "Rust" } else { "Docs" }),
            favicon: None,
            visits: 1,
            last_visit: now - (i as i64) * 60_000,
            visit_times: vec![now - (i as i64) * 60_000],
        })
        .collect();
    browser.act(
        cx,
        Action::ReplaceHistory {
            profile: prof,
            entries,
        },
    );
    open_history(&browser, cx);
    assert!(browser.bounds(cx, "history-list").is_some());
    assert!(browser.bounds(cx, "history-link-0").is_some());
    hover(&browser, cx, "history-link-0");
    browser.click(cx, "history-check-0");
    assert!(browser.bounds(cx, "history-delete-selection").is_some());
    for _ in 0..5 {
        browser.redraw(cx);
    }
    assert!(browser.bounds(cx, "history-list").is_some());
}

fn six_pages(browser: &Browser, cx: &mut TestAppContext) -> Vec<String> {
    let now = ardia_state::store::now_ms();
    let entries: Vec<ardia_state::history::HistoryEntry> = (0..6)
        .map(|i| ardia_state::history::HistoryEntry {
            url: format!("https://page{i}.example/"),
            title: format!("{} Page {i}", if i % 2 == 0 { "Rust" } else { "Docs" }),
            favicon: None,
            visits: 1,
            last_visit: now - (i as i64) * 60_000,
            visit_times: vec![now - (i as i64) * 60_000],
        })
        .collect();
    let urls = entries.iter().map(|entry| entry.url.clone()).collect();
    browser.act(
        cx,
        Action::ReplaceHistory {
            profile: profile(browser),
            entries,
        },
    );
    open_history(browser, cx);
    urls
}

fn delete_selected(browser: &Browser, cx: &mut TestAppContext) -> Vec<String> {
    browser.host.set_confirm_answer(true);
    browser.click(cx, "history-delete-selection");
    let left = history_urls(browser);
    let mut removed: Vec<String> = (0..6)
        .map(|i| format!("https://page{i}.example/"))
        .filter(|url| !left.contains(url))
        .collect();
    removed.sort();
    removed
}

fn pages(list: &[usize], urls: &[String]) -> Vec<String> {
    let mut picked: Vec<String> = list.iter().map(|at| urls[*at].clone()).collect();
    picked.sort();
    picked
}

#[gpui::test]
fn shift_clicking_a_checkbox_selects_the_range_down_from_the_anchor(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let urls = six_pages(&browser, cx);
    hover(&browser, cx, "history-link-1");
    browser.click(cx, "history-check-1");
    browser.click_with(cx, "history-check-4", Modifiers::shift());
    assert_eq!(delete_selected(&browser, cx), pages(&[1, 2, 3, 4], &urls));
}

#[gpui::test]
fn shift_clicking_upward_selects_the_range_and_a_second_shift_click_shrinks_it(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let urls = six_pages(&browser, cx);
    hover(&browser, cx, "history-link-4");
    browser.click(cx, "history-check-4");
    browser.click_with(cx, "history-check-0", Modifiers::shift());
    browser.click_with(cx, "history-check-2", Modifiers::shift());
    assert_eq!(delete_selected(&browser, cx), pages(&[2, 3, 4], &urls));
}

#[gpui::test]
fn shift_clicking_a_title_while_selecting_extends_the_range(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let urls = six_pages(&browser, cx);
    hover(&browser, cx, "history-link-2");
    browser.click(cx, "history-check-2");
    browser.click_with(cx, "history-link-0", Modifiers::shift());
    browser.click_with(cx, "history-link-5", Modifiers::shift());
    assert!(
        !browser
            .host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::Navigate { .. })),
        "a click while selecting selects instead of opening"
    );
    assert_eq!(delete_selected(&browser, cx), pages(&[2, 3, 4, 5], &urls));
}

#[gpui::test]
fn command_click_toggles_one_row_and_moves_the_anchor(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let urls = six_pages(&browser, cx);
    hover(&browser, cx, "history-link-0");
    browser.click(cx, "history-check-0");
    browser.click_with(cx, "history-check-2", Modifiers::shift());
    browser.click_with(cx, "history-link-1", Modifiers::command());
    browser.click_with(cx, "history-check-4", Modifiers::command());
    browser.click_with(cx, "history-check-5", Modifiers::shift());
    assert_eq!(delete_selected(&browser, cx), pages(&[0, 2, 4, 5], &urls));
}

#[gpui::test]
fn cancel_forgets_the_anchor_so_the_next_shift_click_selects_one_row(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let urls = six_pages(&browser, cx);
    hover(&browser, cx, "history-link-0");
    browser.click(cx, "history-check-0");
    browser.click(cx, "history-cancel-selection");
    hover(&browser, cx, "history-link-3");
    browser.click_with(cx, "history-check-3", Modifiers::shift());
    assert_eq!(delete_selected(&browser, cx), pages(&[3], &urls));
}

#[gpui::test]
fn escape_forgets_the_anchor_so_the_next_shift_click_selects_one_row(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let urls = six_pages(&browser, cx);
    hover(&browser, cx, "history-link-1");
    browser.click(cx, "history-check-1");
    browser.keys(cx, "escape");
    assert!(browser.bounds(cx, "history-delete-selection").is_none());
    hover(&browser, cx, "history-link-4");
    browser.click_with(cx, "history-check-4", Modifiers::shift());
    assert_eq!(delete_selected(&browser, cx), pages(&[4], &urls));
}

#[gpui::test]
fn deleting_a_range_forgets_the_anchor(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let urls = six_pages(&browser, cx);
    hover(&browser, cx, "history-link-0");
    browser.click(cx, "history-check-0");
    browser.click_with(cx, "history-check-1", Modifiers::shift());
    assert_eq!(delete_selected(&browser, cx), pages(&[0, 1], &urls));
    hover(&browser, cx, "history-link-2");
    browser.click_with(cx, "history-check-2", Modifiers::shift());
    assert_eq!(delete_selected(&browser, cx), pages(&[0, 1, 4], &urls));
}

#[gpui::test]
fn a_new_search_forgets_the_anchor_but_keeps_visible_checked_rows(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let urls = six_pages(&browser, cx);
    hover(&browser, cx, "history-link-0");
    browser.click(cx, "history-check-0");
    browser.open_history_by_keyboard(cx);
    browser.redraw(cx);
    browser.typed(cx, "rust");
    browser.redraw(cx);
    browser.click_with(cx, "history-check-2", Modifiers::shift());
    assert_eq!(delete_selected(&browser, cx), pages(&[0, 4], &urls));
}

#[gpui::test]
fn the_delete_key_removes_a_shift_clicked_range_instead_of_editing_the_search(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let urls = six_pages(&browser, cx);
    hover(&browser, cx, "history-link-3");
    browser.click(cx, "history-check-3");
    browser.click_with(cx, "history-check-5", Modifiers::shift());
    browser.host.set_confirm_answer(true);
    browser.keys(cx, "backspace");
    let left = history_urls(&browser);
    let mut removed: Vec<String> = urls
        .iter()
        .filter(|url| !left.contains(url))
        .cloned()
        .collect();
    removed.sort();
    assert_eq!(removed, pages(&[3, 4, 5], &urls));
}

#[gpui::test]
fn unchecking_the_only_row_forgets_the_anchor(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let urls = six_pages(&browser, cx);
    hover(&browser, cx, "history-link-0");
    browser.click(cx, "history-check-0");
    browser.click_with(cx, "history-check-0", Modifiers::command());
    assert!(browser.bounds(cx, "history-delete-selection").is_none());
    browser.keys(cx, "escape");
    hover(&browser, cx, "history-link-3");
    browser.click_with(cx, "history-check-3", Modifiers::shift());
    assert_eq!(delete_selected(&browser, cx), pages(&[3], &urls));
}

#[gpui::test]
fn escape_in_the_search_field_clears_the_checked_rows(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let urls = six_pages(&browser, cx);
    hover(&browser, cx, "history-link-1");
    browser.click(cx, "history-check-1");
    browser.click_with(cx, "history-check-2", Modifiers::shift());
    browser.open_history_by_keyboard(cx);
    browser.redraw(cx);
    browser.keys(cx, "escape");
    assert!(browser.bounds(cx, "history-delete-selection").is_none());
    hover(&browser, cx, "history-link-4");
    browser.click_with(cx, "history-check-4", Modifiers::shift());
    assert_eq!(delete_selected(&browser, cx), pages(&[4], &urls));
}

#[gpui::test]
fn escape_closes_the_close_prompt_before_clearing_checked_rows(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let urls = six_pages(&browser, cx);
    hover(&browser, cx, "history-link-1");
    browser.click(cx, "history-check-1");
    browser.click_with(cx, "history-check-2", Modifiers::shift());
    browser.update(cx, |view, _, cx| {
        view.confirm_close = true;
        cx.notify();
    });
    browser.redraw(cx);
    browser.keys(cx, "escape");
    assert!(
        !browser.view(cx, |view| view.confirm_close),
        "the first Escape closes the prompt"
    );
    assert!(
        browser.bounds(cx, "history-delete-selection").is_some(),
        "the checked rows stay checked"
    );
    assert_eq!(delete_selected(&browser, cx), pages(&[1, 2], &urls));
}

#[gpui::test]
fn a_keyboard_toggle_keeps_focus_on_the_checkbox(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let urls = six_pages(&browser, cx);
    hover(&browser, cx, "history-link-0");
    browser.click(cx, "history-check-0");
    browser.click_with(cx, "history-check-1", Modifiers::command());
    let list = crate::pages::history::last_list_focus().expect("the History list");
    let checkbox = browser
        .update(cx, |_, window, cx| {
            for _ in 0..200 {
                window.focus_next(cx);
                if let Some(focused) = window.focused(cx)
                    && focused != list
                    && list.contains_focused(window, cx)
                {
                    return Some(focused);
                }
            }
            None
        })
        .expect("Tab reaches a checkbox in the History list");
    browser.redraw(cx);
    let keystroke = gpui::Keystroke::parse("space").expect("a key");
    let mut visual = browser.visual(cx);
    visual.simulate_event(gpui::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    visual.simulate_event(gpui::KeyUpEvent { keystroke });
    visual.run_until_parked();
    browser.redraw(cx);
    let after = browser.update(cx, |_, window, cx| window.focused(cx));
    assert_eq!(after, Some(checkbox), "focus stays on the toggled checkbox");
    assert_eq!(delete_selected(&browser, cx), pages(&[1], &urls));
}

#[gpui::test]
fn escape_in_the_search_field_closes_the_close_prompt_first(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let urls = six_pages(&browser, cx);
    hover(&browser, cx, "history-link-1");
    browser.click(cx, "history-check-1");
    browser.click_with(cx, "history-check-2", Modifiers::shift());
    browser.open_history_by_keyboard(cx);
    browser.redraw(cx);
    browser.update(cx, |view, _, cx| {
        view.confirm_close = true;
        cx.notify();
    });
    browser.redraw(cx);
    browser.keys(cx, "escape");
    assert!(
        !browser.view(cx, |view| view.confirm_close),
        "the first Escape closes the prompt"
    );
    assert!(
        browser.bounds(cx, "history-delete-selection").is_some(),
        "the checked rows stay checked"
    );
    assert_eq!(delete_selected(&browser, cx), pages(&[1, 2], &urls));
}

#[gpui::test]
fn unchecking_the_last_row_by_keyboard_hands_focus_to_the_list(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let _ = six_pages(&browser, cx);
    hover(&browser, cx, "history-link-0");
    browser.click(cx, "history-check-0");
    hover(&browser, cx, "history-delete-selection");
    let list = crate::pages::history::last_list_focus().expect("the History list");
    browser.update(cx, |_, window, cx| {
        for _ in 0..200 {
            window.focus_next(cx);
            if window.focused(cx).is_some_and(|focused| focused != list)
                && list.contains_focused(window, cx)
            {
                return;
            }
        }
        panic!("Tab reaches a checkbox in the History list");
    });
    browser.redraw(cx);
    let keystroke = gpui::Keystroke::parse("space").expect("a key");
    let mut visual = browser.visual(cx);
    visual.simulate_event(gpui::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    visual.simulate_event(gpui::KeyUpEvent { keystroke });
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(browser.bounds(cx, "history-delete-selection").is_none());
    let focused = browser.update(cx, |_, window, cx| window.focused(cx));
    assert_eq!(focused, Some(list), "focus lands on the History list");
}

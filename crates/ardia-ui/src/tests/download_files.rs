use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use ardia_state::downloads::{Download, DownloadState};
use ardia_state::windows::WindowKind;
use ardia_state::{Action, DownloadId, NewTab};
use gpui::TestAppContext;

use super::support::Browser;
use crate::host_data::HostTopics;
use crate::mock::{HostCall, MockUiHost};
use crate::{OpenWindowTarget, UiHost, open_browser_window};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ardia-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    dir
}

fn finished(id: &str, path: &str) -> Download {
    Download {
        id: DownloadId::new(id),
        url: format!("https://files.example/{id}"),
        filename: format!("{id}.zip"),
        path: path.to_owned(),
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
        start_time: Some(1_000.0),
        file: None,
        extra: Default::default(),
    }
}

fn trashes(browser: &Browser, cx: &mut TestAppContext, download: &Download) -> bool {
    let request = crate::pages::downloads::trash_request(download).expect("the file is there");
    let host: Arc<dyn UiHost> = browser.host.clone();
    cx.update(|cx| crate::pages::downloads::trash_download(host.as_ref(), request, cx));
    true
}

#[gpui::test]
fn move_to_trash_keeps_a_row_that_changed_while_its_file_moved(cx: &mut TestAppContext) {
    let dir = scratch("trash-row");
    let browser = Browser::open(cx);
    let path = dir.join("a.zip").to_string_lossy().into_owned();
    std::fs::write(&path, b"a").expect("file");
    let chosen = finished("a", &path);
    browser.upsert_download(cx, chosen.clone());
    assert!(trashes(&browser, cx, &chosen));
    let mut again = chosen.clone();
    again.state = DownloadState::Downloading;
    again.start_time = Some(2_000.0);
    browser
        .host
        .store()
        .dispatch(Action::UpsertDownload {
            download: Box::new(again),
        })
        .expect("downloading again");
    cx.run_until_parked();
    assert!(
        browser.state().downloads.get("a").is_some(),
        "a row that started again isn't the one that was moved"
    );
    let other = dir.join("b.zip").to_string_lossy().into_owned();
    std::fs::write(&other, b"b").expect("file");
    let kept = finished("b", &other);
    browser.upsert_download(cx, kept.clone());
    assert!(trashes(&browser, cx, &kept));
    cx.run_until_parked();
    assert!(
        browser.state().downloads.get("b").is_none(),
        "an unchanged row goes once its file moved"
    );
    assert!(browser.host.calls().contains(&HostCall::Trash(other)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn opening_a_download_menu_looks_at_its_file_again(cx: &mut TestAppContext) {
    let dir = scratch("menu-recheck");
    let browser = Browser::open(cx);
    let path = dir.join("late.zip").to_string_lossy().into_owned();
    browser.upsert_download(cx, finished("late", &path));
    browser.new_tab(cx, "ardia://downloads");
    browser.redraw(cx);
    assert!(browser.bounds(cx, "download-card").is_some());
    std::fs::write(&path, b"x").expect("the file arrives");
    browser.host.set_menu_pick(Some(Some("copy".into())));
    browser.click(cx, "download-more-late");
    let offered: Vec<String> = browser
        .host
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            HostCall::ShowMenu(items) => Some(items.into_iter().map(|item| item.id)),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(
        offered.iter().any(|id| id == "trash"),
        "the menu offers Move to Trash for the file now there: {offered:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn notices_file_icons<V: 'static>(
    host: &MockUiHost,
    view: gpui::Entity<V>,
    cx: &mut TestAppContext,
) -> usize {
    let seen = Rc::new(Cell::new(0));
    let counter = Rc::clone(&seen);
    let _watch = cx.update(|cx| cx.observe(&view, move |_, _| counter.set(counter.get() + 1)));
    host.signal().emit(HostTopics::FILE_ICONS);
    cx.run_until_parked();
    seen.get()
}

#[gpui::test]
fn import_and_onboarding_redraw_when_a_file_icon_is_drawn(cx: &mut TestAppContext) {
    let (host, onboarding) = super::a11y_scenes_onboarding::onboarding_window(cx);
    let view = onboarding.entity(cx).expect("onboarding view");
    assert!(
        notices_file_icons(&host, view, cx) > 0,
        "onboarding redraws for a drawn file icon"
    );
    let shared: Arc<dyn UiHost> = host.clone();
    let import = cx
        .update(|cx| crate::open_import_window(shared, cx))
        .expect("import opens")
        .downcast::<crate::import::ImportWindowView>()
        .expect("an import window");
    cx.run_until_parked();
    let view = import.entity(cx).expect("import view");
    assert!(
        notices_file_icons(&host, view, cx) > 0,
        "import redraws for a drawn file icon"
    );
}

#[gpui::test]
fn a_closed_window_forgets_its_downloads_page_list(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.upsert_download(cx, finished("listed", "/nowhere/listed.zip"));
    let second = browser
        .host
        .open_window(WindowKind::Main, Some("https://example.com/second"))
        .expect("a second window");
    browser
        .host
        .store()
        .dispatch(Action::NewTab {
            window: second.clone(),
            tab: NewTab {
                url: Some("ardia://downloads".to_owned()),
                ..NewTab::default()
            },
        })
        .expect("a downloads tab");
    let shared: Arc<dyn UiHost> = browser.host.clone();
    let handle = cx
        .update(|cx| {
            open_browser_window(
                shared,
                OpenWindowTarget {
                    window_id: second.clone(),
                    background: true,
                    ..OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("the second window opens");
    let visual = gpui::VisualTestContext::from_window(handle, cx);
    visual.run_until_parked();
    let tab = browser
        .state()
        .tabs
        .values()
        .find(|tab| tab.window_id == second && tab.url == "ardia://downloads")
        .map(|tab| tab.id.to_string())
        .expect("the downloads tab");
    let page_list =
        move |key: &str| key.starts_with("downloads-page:") && key.ends_with(&format!(":{tab}"));
    assert!(
        crate::primitives::virtual_list::keeps_key(&page_list),
        "the downloads page drew its list"
    );
    browser.act(
        cx,
        Action::CloseWindow {
            window: second.clone(),
        },
    );
    assert!(browser.state().window(second.as_str()).is_none());
    assert!(
        !crate::primitives::virtual_list::keeps_key(&page_list),
        "the closed window's downloads list is gone"
    );
}

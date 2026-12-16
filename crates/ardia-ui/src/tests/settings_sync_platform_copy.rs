use gpui::{TestAppContext, VisualTestContext};

use super::a11y_scenes::{settings_window, tree};
use super::support::OpenWindow;
use crate::platform_copy::mac_only_words_in;
use crate::settings::sync_sheets;
use crate::sync_api::{FolderInfo, SyncAnswer};

struct Rendered {
    labels: Vec<String>,
    detail: String,
    open_icloud: bool,
    choose: bool,
    turn_on: bool,
}

fn render(cx: &mut TestAppContext, answer: SyncAnswer) -> Rendered {
    let (_, handle) = settings_window(cx, |host| host.queue_sync_answer(answer));
    let labels = tree(cx, handle.into())
        .into_iter()
        .map(|node| node.label)
        .filter(|label| !label.is_empty())
        .collect();
    let detail = handle.read_view(cx, |view, _| {
        sync_sheets::off_detail(view.sync.folder.as_ref())
    });
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    Rendered {
        labels,
        detail,
        open_icloud: visual.debug_bounds("sync-open-icloud").is_some(),
        choose: visual.debug_bounds("sync-choose").is_some(),
        turn_on: visual.debug_bounds("sync-turn-on").is_some(),
    }
}

fn assert_clean(rendered: &Rendered) {
    assert!(
        !rendered.open_icloud,
        "the Open iCloud Settings button shows"
    );
    assert!(rendered.turn_on, "the Turn On button is missing");
    assert_eq!(
        mac_only_words_in(&rendered.detail),
        Vec::<&str>::new(),
        "{}",
        rendered.detail
    );
    assert!(!rendered.detail.contains(" \\"), "{}", rendered.detail);
    for label in &rendered.labels {
        assert_eq!(mac_only_words_in(label), Vec::<&str>::new(), "{label}");
        assert!(!label.contains(" \\Ardia Sync"), "{label}");
    }
}

#[gpui::test]
fn sync_settings_without_a_folder_offer_a_folder_and_no_icloud(cx: &mut TestAppContext) {
    let rendered = render(cx, SyncAnswer::Folder(None));
    assert_clean(&rendered);
    assert!(rendered.choose, "the Choose… button is missing");
    assert!(
        rendered
            .labels
            .iter()
            .all(|label| label != sync_sheets::cloud_drive_off_copy().button)
    );
}

#[gpui::test]
fn sync_settings_ignore_a_stale_icloud_default_on_windows_and_linux(cx: &mut TestAppContext) {
    let stale = "Library/Mobile Documents/com~apple~CloudDocs\\Ardia Sync".to_owned();
    let rendered = render(
        cx,
        SyncAnswer::Folder(Some(FolderInfo {
            path: stale.clone(),
            default_path: stale,
            icloud_available: false,
            in_icloud: true,
            ..FolderInfo::default()
        })),
    );
    assert_clean(&rendered);
    assert!(rendered.choose, "the Choose… button is missing");
    assert!(
        !rendered.detail.contains("CloudDocs"),
        "{}",
        rendered.detail
    );
}

#[gpui::test]
fn sync_settings_name_a_chosen_folder(cx: &mut TestAppContext) {
    let rendered = render(
        cx,
        SyncAnswer::Folder(Some(FolderInfo {
            path: "/tmp/sync-test/Ardia Sync".into(),
            default_path: String::new(),
            exists: true,
            writable: true,
            ..FolderInfo::default()
        })),
    );
    assert_clean(&rendered);
    assert!(!rendered.choose);
    if cfg!(target_os = "windows") {
        assert!(
            rendered.detail.contains("Mac or Linux computer first"),
            "{}",
            rendered.detail
        );
    } else {
        assert_eq!(
            rendered.detail,
            "End-to-end encrypted through /tmp/sync-test/Ardia Sync."
        );
    }
}

#[test]
fn settings_passwords_and_data_copy_fit_this_platform() {
    use crate::settings::data;
    for text in [
        crate::settings::subpages::passwords_detail(crate::platform_copy::PLATFORM),
        data::KEPT_ON_THIS_MAC,
        data::DAILY_COUNT_SHORT,
        data::SHARING_FOOTNOTE,
        data::VIEW_DATA_DETAIL,
        data::RESET_BODY,
        sync_sheets::QR_NOTE,
    ] {
        assert_eq!(mac_only_words_in(text), Vec::<&str>::new(), "{text}");
    }
}

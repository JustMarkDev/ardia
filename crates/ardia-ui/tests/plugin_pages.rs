mod common;

use ardia_state::{Action, windows::WindowKind};
use ardia_ui::chrome_slots::{self, Composition, Contribution, SlotHandle, SlotId};
use ardia_ui::settings::{SettingsWindowView, rows::Pane};
use ardia_ui::{InternalPage, open_settings_window};
use common::Opened;
use gpui::{TestAppContext, VisualTestContext, div, prelude::*, px};

fn replace(cx: &mut TestAppContext, slot: SlotId, key: &str) -> SlotHandle {
    cx.update(|cx| {
        chrome_slots::register(
            Contribution::new(
                "plugin:reading",
                slot,
                Composition::Replace,
                move |context, _| {
                    let id = format!(
                        "{}:{}",
                        context.slot.as_str(),
                        context.key.unwrap_or_default()
                    );
                    div()
                        .w_full()
                        .h(px(60.))
                        .debug_selector(move || id)
                        .into_any_element()
                },
            )
            .for_key(key.to_owned()),
            cx,
        )
    })
}

#[test]
fn plugin_page_addresses_round_trip_and_cannot_alias_builtins() {
    let url = "ardia://plugin/reading/progress";
    let page = InternalPage::of(url).unwrap();
    assert_eq!(page.url(), url);
    assert_eq!(
        page,
        InternalPage::Plugin {
            key: Some("reading/progress".into())
        }
    );
    for url in [
        "ardia://plugin",
        "ardia://plugin/reading/../history",
        "ardia://plugin/reading/progress#hash",
        "ardia://plugin/reading/progress?x=1",
        "ardia://plugin/reading%2fprogress",
    ] {
        assert_eq!(
            InternalPage::of(url),
            Some(InternalPage::Plugin { key: None })
        );
    }
}

#[gpui::test]
fn page_routes_track_their_owner_view_and_restore_after_muting(cx: &mut TestAppContext) {
    let opened = Opened::launch(
        cx,
        WindowKind::Main,
        "ardia://plugin/reading/progress",
        |_| {},
    );
    let check = |cx: &mut TestAppContext| {
        opened.settle(cx);
        assert!(opened.bounds(cx, "page.root:reading/other").is_none());
        opened.bounds(cx, "page.root:reading/progress").is_some()
    };
    let _other = replace(cx, SlotId::PageRoot, "reading/other");
    assert!(!check(cx));
    let handle = replace(cx, SlotId::PageRoot, "reading/progress");
    assert!(check(cx));
    cx.update(|cx| chrome_slots::set_muted(SlotId::PageRoot, true, cx));
    assert!(!check(cx));
    cx.update(|cx| chrome_slots::set_muted(SlotId::PageRoot, false, cx));
    assert!(check(cx));
    cx.update(|cx| handle.dispose(cx));
    assert!(!check(cx));
}

#[gpui::test]
fn native_managers_accept_keyed_page_views(cx: &mut TestAppContext) {
    let opened = Opened::launch(cx, WindowKind::Main, "ardia://newtab", |_| {});
    for (slot, url) in [
        (SlotId::HistoryRoot, "ardia://history?q=rust"),
        (SlotId::BookmarksRoot, "ardia://bookmarks"),
        (SlotId::DownloadsRoot, "ardia://downloads"),
    ] {
        let id = opened.new_tab(cx, url);
        opened.act(cx, Action::ActivateTab { tab: id.clone() });
        let handle = replace(cx, slot, id.as_str());
        opened.settle(cx);
        let name = format!("{}:{id}", slot.as_str());
        assert!(opened.bounds(cx, &name).is_some(), "{name}");
        cx.update(|cx| handle.dispose(cx));
        opened.settle(cx);
        assert!(opened.bounds(cx, &name).is_none());
    }
}

#[gpui::test]
fn settings_extensions_keep_navigation_and_plugin_management_native(cx: &mut TestAppContext) {
    let opened = Opened::launch(cx, WindowKind::Main, "https://example.org/", |_| {});
    let handle = cx
        .update(|cx| open_settings_window(opened.host.clone(), cx))
        .unwrap()
        .downcast::<SettingsWindowView>()
        .unwrap();
    let pane = |cx: &mut TestAppContext, pane| {
        handle
            .update(cx, |view, _, cx| view.select(pane, cx))
            .unwrap();
        cx.run_until_parked();
        let visual = VisualTestContext::from_window(handle.into(), cx);
        visual.run_until_parked();
        visual
    };
    let _section = replace(cx, SlotId::SettingsSection, "appearance");
    let mut visual = pane(cx, Pane::Appearance);
    assert!(visual.debug_bounds("settings.section:appearance").is_some());
    let _body = replace(cx, SlotId::SettingsRoot, "tabs");
    let mut visual = pane(cx, Pane::Tabs);
    assert!(visual.debug_bounds("settings.root:tabs").is_some());
    let _plugins = replace(cx, SlotId::SettingsRoot, "plugins");
    let _extra = replace(cx, SlotId::SettingsSection, "plugins");
    let mut visual = pane(cx, Pane::Plugins);
    assert!(visual.debug_bounds("settings.root:plugins").is_none());
    assert!(visual.debug_bounds("settings.section:plugins").is_none());
    assert!(visual.debug_bounds("settings-card").is_some());
}

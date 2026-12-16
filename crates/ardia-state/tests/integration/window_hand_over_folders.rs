use crate::common::{World, check_invariants};
use ardia_state::actions::{Action, NewTab};
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use ardia_state::{GroupId, ProfileId, TabId, WindowId};

fn profile(w: &mut World, name: &str) -> ProfileId {
    w.act(Action::CreateProfile {
        name: name.into(),
        color: None,
        icon: None,
    })
    .profile
    .expect("a profile")
}

fn window_for(w: &mut World, profile: &ProfileId) -> WindowId {
    w.act(Action::OpenWindow {
        kind: WindowKind::Main,
        profile: Some(profile.clone()),
        url: None,
        frame: None,
    })
    .window
    .expect("a window")
}

fn tab_in(w: &mut World, window: &WindowId, profile: &ProfileId, url: &str) -> TabId {
    w.act(Action::NewTab {
        window: window.clone(),
        tab: NewTab {
            url: Some(url.into()),
            profile: Some(profile.clone()),
            background: true,
            ..NewTab::default()
        },
    })
    .tab
    .expect("a tab")
}

fn folder(w: &mut World, tabs: &[&TabId], name: &str) -> GroupId {
    w.act(Action::GroupTabs {
        tabs: tabs.iter().map(|t| (*t).clone()).collect(),
        name: name.into(),
        pinned: false,
    })
    .group
    .expect("a group")
}

struct Closed {
    w: World,
    kept: WindowId,
    blank: TabId,
    page: TabId,
}

fn work_window_with_a_blank_tab() -> (World, WindowId, WindowId, ProfileId, TabId) {
    let mut w = World::new();
    let kept = w.open();
    w.open_tab(&kept, "https://a1.com/");
    let work = profile(&mut w, "Work");
    let closing = window_for(&mut w, &work);
    let blank = w
        .order(&closing)
        .into_iter()
        .find(|t| w.state.tabs[t].profile_id == work)
        .expect("the window's blank tab");
    assert!(w.state.tabs[&blank].url.is_empty(), "a blank New Tab");
    (w, kept, closing, work, blank)
}

fn share_and_close(
    mut w: World,
    kept: WindowId,
    closing: WindowId,
    blank: TabId,
    page: TabId,
) -> Closed {
    w.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set("shareTabsAcrossWindows", true),
        from_sync: false,
    });
    w.act(Action::CloseWindow { window: closing });
    Closed {
        w,
        kept,
        blank,
        page,
    }
}

#[test]
fn a_folder_with_a_blank_tab_moves_with_its_page_when_its_window_closes() {
    let (mut w, kept, closing, work, blank) = work_window_with_a_blank_tab();
    let page = tab_in(&mut w, &closing, &work, "https://work.com/");
    let group = folder(&mut w, &[&blank, &page], "Work");

    let c = share_and_close(w, kept, closing, blank, page);

    let g = &c.w.state.groups[&group];
    assert_eq!(g.window_id, c.kept, "the folder moved to the open window");
    assert_eq!(g.tab_ids, std::slice::from_ref(&c.page));
    assert_eq!(
        c.w.state.group_of(c.page.as_str()).map(|g| &g.id),
        Some(&group)
    );
    assert!(
        !c.w.state.tabs.contains_key(&c.blank),
        "the blank tab closed"
    );
    check_invariants(&c.w.state);
}

#[test]
fn a_parent_folder_holding_only_a_blank_tab_moves_with_its_nested_folder() {
    let (mut w, kept, closing, work, blank) = work_window_with_a_blank_tab();
    let page = tab_in(&mut w, &closing, &work, "https://work.com/");
    let outer = folder(&mut w, &[&blank], "Outer");
    let inner = folder(&mut w, &[&page], "Inner");
    w.act(Action::MoveGroup {
        group: inner.clone(),
        before: None,
        pinned: false,
        parent: Some(outer.clone()),
    });

    let c = share_and_close(w, kept, closing, blank, page);

    let groups = &c.w.state.groups;
    assert_eq!(groups[&inner].window_id, c.kept);
    assert_eq!(groups[&inner].parent_id.as_ref(), Some(&outer));
    assert_eq!(groups[&outer].window_id, c.kept, "the parent moved too");
    assert_eq!(
        c.w.state.group_of(c.page.as_str()).map(|g| &g.id),
        Some(&inner)
    );
    check_invariants(&c.w.state);
}

use super::*;

pub(super) fn film_holding_a_tab_on_another() {
    let mut tabs: Vec<TabId> = Vec::new();
    let mut shot = Shot::open(|host, window| tabs = titled_tabs(host, window, 6));
    shot.act(Action::ActivateTab {
        tab: tabs[4].clone(),
    });
    let from = row_centre(&mut shot, tabs[5].as_str());
    let onto = row_centre(&mut shot, tabs[1].as_str());
    let lifted = nudge(from, 0.0, -12.0);
    let mut steps = vec![Step::Down(from), Step::Move(lifted)];
    steps.extend(path(lifted, onto, 8));
    steps.push(Step::Wait(6));
    steps.push(Step::Wait(12));
    steps.push(Step::Move(nudge(onto, 1.0, 0.0)));
    steps.push(Step::Wait(6));
    steps.push(Step::Up(nudge(onto, 1.0, 0.0)));
    steps.push(Step::Wait(14));
    drive(&mut shot, "hold-on-tab", steps, 220, 420);
}

pub(super) fn film_a_row_dropped_under_a_pinned_group() {
    let mut tabs: Vec<TabId> = Vec::new();
    let mut shot = Shot::open(|host, window| tabs = titled_tabs(host, window, 5));
    shot.act(Action::GroupTabs {
        tabs: vec![tabs[0].clone(), tabs[1].clone()],
        name: "Work".into(),
        pinned: true,
    });
    shot.act(Action::ActivateTab {
        tab: tabs[3].clone(),
    });
    let last = row_centre(&mut shot, tabs[1].as_str());
    let from = row_centre(&mut shot, tabs[4].as_str());
    let list_top = ardia_ui::sidebar::list_motion::row_frames(shot.window.as_str())
        .into_iter()
        .filter(|(id, ..)| *id != tabs[0] && *id != tabs[1] && !id.as_str().starts_with('~'))
        .map(|(_, top, ..)| top)
        .fold(f32::MAX, f32::min);
    let under = gpui::point(last.x, gpui::px(list_top - 8.0));
    let lifted = nudge(from, 0.0, -12.0);
    let mut steps = vec![Step::Down(from), Step::Move(lifted)];
    steps.extend(path(lifted, under, 16));
    steps.push(Step::Wait(10));
    steps.push(Step::Up(under));
    steps.push(Step::Wait(14));
    drive(&mut shot, "drop-under-pinned-group", steps, 220, 420);
}

pub(super) fn film_a_pinned_folder_opening() {
    let mut tabs: Vec<TabId> = Vec::new();
    let mut shot = Shot::open(|host, window| tabs = titled_tabs(host, window, 6));
    for tab in &tabs[..4] {
        shot.act(Action::SetPin {
            tab: tab.clone(),
            pin: Some(ardia_state::model::TabPin::TILE),
        });
    }
    shot.act(Action::AddToTileFolder {
        tabs: tabs[1..4].to_vec(),
        onto: tabs[0].clone(),
        before: None,
    });
    shot.act(Action::ActivateTab {
        tab: tabs[5].clone(),
    });
    let (top, left, width) = placed(&mut shot, tabs[4].as_str());
    let tile = gpui::point(gpui::px(left + width / 2.0), gpui::px(top - 76.0));
    let steps = vec![
        Step::Move(tile),
        Step::Wait(4),
        Step::Down(tile),
        Step::Wait(3),
        Step::Up(tile),
        Step::Wait(14),
    ];
    drive(&mut shot, "pinned-folder-open", steps, 260, 420);
}

pub(super) fn stacked_pr(
    number: u64,
    title: &str,
    section: ardia_state::live::PullRequestSection,
    branches: (&str, &str),
) -> ardia_state::live::LiveItem {
    use ardia_state::live::{LiveItem, LiveSourceId, Mergeable, PullRequestInfo};
    LiveItem {
        id: format!("acme/app#{number}"),
        source: LiveSourceId::Github,
        url: format!("https://github.com/acme/app/pull/{number}"),
        title: title.into(),
        subtitle: String::new(),
        icon: None,
        updated_at: 0,
        section: Some(section),
        pr: Some(PullRequestInfo {
            number,
            repo: "acme/app".into(),
            author: "sam".into(),
            author_avatar: None,
            draft: false,
            head_ref: branches.0.into(),
            base_ref: branches.1.into(),
            review: None,
            mergeable: Mergeable::Unknown,
            checks: Vec::new(),
            comments: 0,
            comments_unknown: false,
            unresolved_threads: 0,
            additions: 0,
            deletions: 0,
            changed_files: 0,
            labels: Vec::new(),
            stack: None,
        }),
        doc: None,
    }
}

pub(super) fn film_a_cross_section_stack_in_a_live_folder() {
    use ardia_state::live::github::with_stacks;
    use ardia_state::live::{LiveFolderKind, LiveState, PullRequestSection};
    use std::collections::{HashMap, HashSet};
    const NAME: &str = "live-folder-cross-section-stack";
    const SIZE: (u32, u32) = (300, 560);
    let mut live = LiveState::default();
    let mut shot = Shot::open(|host, window| {
        let profile = host
            .store()
            .snapshot()
            .window(window.as_str())
            .expect("the window")
            .profile_id
            .clone();
        let folder = live.create_folder(
            "lf".into(),
            profile.as_str(),
            LiveFolderKind::PullRequests,
            None,
            0,
        );
        live.update_folder(&folder, |f| f.collapsed = true);
        let fetched = with_stacks(vec![
            stacked_pr(
                812,
                "Docs: refresh the setup guide",
                PullRequestSection::Authored,
                ("docs", "main"),
            ),
            stacked_pr(
                901,
                "Sessions: extract the store",
                PullRequestSection::Review,
                ("store", "main"),
            ),
            stacked_pr(
                902,
                "Sessions: move the API onto the store",
                PullRequestSection::Team,
                ("store-api", "store"),
            ),
            stacked_pr(
                903,
                "Sessions: rebuild the panel on the API",
                PullRequestSection::Team,
                ("store-ui", "store-api"),
            ),
            stacked_pr(
                870,
                "Uploads: deflake the resume test",
                PullRequestSection::Team,
                ("uploads", "main"),
            ),
        ]);
        live.apply_fetch(
            &folder,
            fetched,
            &HashMap::new(),
            1,
            &HashSet::new(),
            &HashSet::new(),
        );
        host.set_live(live.clone());
    });
    let header = shot
        .cx
        .update_window(shot.handle, |_, window, _| {
            window.debug_bounds("live-folder-header")
        })
        .expect("the window is open")
        .expect("the live folder header is drawn");
    let at = header.center();
    let mut n = 0;
    let mut roll_frames = |shot: &mut Shot, count: usize| {
        for _ in 0..count {
            shot.film_frame(NAME, n, SIZE.0, SIZE.1);
            ardia_ui::sidebar::motion_clock::advance(FRAME);
            n += 1;
        }
    };
    roll_frames(&mut shot, 20);
    mouse(
        &mut shot,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        }),
    );
    mouse(
        &mut shot,
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count: 1,
        }),
    );
    for call in shot.host.take_calls() {
        if let ardia_ui::mock::HostCall::Live(command) = call {
            live.apply_local(&command, 2);
        }
    }
    assert!(
        !live.folders["lf"].collapsed,
        "the click on the header opens the folder"
    );
    shot.host.set_live(live);
    roll_frames(&mut shot, 60);
}

pub(super) fn shoot_grouping_across_a_nested_group() {
    let mut shot = Shot::open(|host, window| {
        let tabs = titled_tabs(host, window, 4);
        let group = |tabs: Vec<TabId>, name: &str| {
            host.dispatch(Action::GroupTabs {
                tabs,
                name: name.into(),
                pinned: false,
            });
        };
        group(tabs[..3].to_vec(), "Work");
        group(vec![tabs[0].clone(), tabs[1].clone()], "Inner");
        group(vec![tabs[1].clone(), tabs[2].clone()], "Picked");
    });
    shot.settle();
    shot.save("nested-group", 0, 420);
}

use super::*;

use ardia_ui::window::page_overlays::{ControlCaller, HandoffCard, PageOverlay, ProgramControl};

const LAYOUTS: [&str; 2] = ["toolbar", "sidebar"];
const FILM_STEP: std::time::Duration = std::time::Duration::from_micros(33_333);

fn open_in(address_bar: &str, prepare: impl FnOnce(&MockUiHost)) -> Shot {
    Shot::open(|host, _| {
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("appearance", "light")
                .set("addressBar", address_bar),
            from_sync: false,
        });
        prepare(host);
    })
}

fn agent_control(host: &MockUiHost) {
    host.stage(|data| {
        data.program_control = Some(ProgramControl {
            connected: true,
            runs: 1,
            caller: Some(ControlCaller {
                name: "Claude Code".into(),
                app: None,
                title: None,
            }),
            hidden: false,
        });
    });
}

fn active_tab(shot: &Shot) -> TabId {
    shot.host
        .store()
        .snapshot()
        .active_tab(shot.window.as_str())
        .map(|tab| tab.id.clone())
        .expect("an active tab")
}

fn open_find(shot: &mut Shot) {
    let tab = active_tab(shot);
    shot.host.dispatch(Action::SetFind {
        tab,
        find: ardia_state::tabs::FindState {
            open: true,
            query: "overlay".into(),
            ..Default::default()
        },
    });
}

fn close_find(shot: &mut Shot) {
    let tab = active_tab(shot);
    shot.host.dispatch(Action::SetFind {
        tab,
        find: ardia_state::tabs::FindState::default(),
    });
}

fn handoff_pill(shot: &mut Shot) {
    let tab = active_tab(shot);
    shot.host.set_page_overlay(
        tab,
        PageOverlay {
            handoff: Some(HandoffCard {
                id: "shot".into(),
                site: "example.com".into(),
                reason: "Solve the CAPTCHA to continue".into(),
                hint: None,
                collapsed: true,
            }),
            ..Default::default()
        },
    );
}

fn new_tab_toast(shot: &mut Shot) {
    let opened = shot
        .host
        .store()
        .dispatch(Action::NewTab {
            window: shot.window.clone(),
            tab: NewTab {
                url: Some("https://opened.example/".into()),
                background: true,
                ..NewTab::default()
            },
        })
        .expect("a tab")
        .tab
        .expect("a tab id");
    shot.host.dispatch(Action::PushToast {
        window: shot.window.clone(),
        toast: ardia_ui::popovers::toast::new_tab_toast(&opened, ardia_state::store::now_ms()),
    });
}

pub(super) fn shoot_the_top_corner_overlays() {
    for layout in LAYOUTS {
        let mut shot = open_in(layout, |_| {});
        open_find(&mut shot);
        shot.settle();
        key(&mut shot, "cmd-=");
        handoff_pill(&mut shot);
        shot.settle();
        shot.save(&format!("overlay-top-{layout}"), 0, 2000);
    }
}

pub(super) fn shoot_the_centred_overlays() {
    for layout in LAYOUTS {
        let mut shot = open_in(layout, agent_control);
        new_tab_toast(&mut shot);
        shot.settle();
        shot.save(&format!("overlay-centre-{layout}"), 0, 2000);
    }
}

fn film_frames(shot: &mut Shot, name: &str, next: &mut usize, frames: usize) {
    let (width, height) = shot
        .cx
        .update_window(shot.handle, |_, window, _| {
            let size = window.viewport_size();
            (f32::from(size.width) as u32, f32::from(size.height) as u32)
        })
        .expect("the window is open");
    for _ in 0..frames {
        shot.cx.run_until_parked();
        shot.film_frame(name, *next, width, height);
        *next += 1;
        std::thread::sleep(FILM_STEP);
        ardia_ui::sidebar::motion_clock::advance(FILM_STEP);
        shot.cx.advance_clock(FILM_STEP);
    }
}

pub(super) fn film_overlays_arriving_and_leaving() {
    for layout in LAYOUTS {
        let name = format!("overlay-film-{layout}");
        let mut shot = open_in(layout, |_| {});
        let mut next = 0;
        film_frames(&mut shot, &name, &mut next, 10);
        open_find(&mut shot);
        film_frames(&mut shot, &name, &mut next, 18);
        press_key(&mut shot, "cmd-=");
        film_frames(&mut shot, &name, &mut next, 18);
        handoff_pill(&mut shot);
        film_frames(&mut shot, &name, &mut next, 24);
        agent_control(&shot.host);
        new_tab_toast(&mut shot);
        shot.settle();
        film_frames(&mut shot, &name, &mut next, 30);
        close_find(&mut shot);
        film_frames(&mut shot, &name, &mut next, 30);
    }
}

fn pane_handoff(shot: &mut Shot, tab: &TabId) {
    shot.host.set_page_overlay(
        tab.clone(),
        PageOverlay {
            handoff: Some(HandoffCard {
                id: format!("shot-{tab}"),
                site: "example.com".into(),
                reason: "Solve the CAPTCHA to continue".into(),
                hint: None,
                collapsed: true,
            }),
            ..Default::default()
        },
    );
}

pub(super) fn film_handoffs_in_both_split_panes() {
    let name = "overlay-split-film";
    let mut shot = open_in("toolbar", |_| {});
    let left = active_tab(&shot);
    let right = shot
        .host
        .store()
        .dispatch(Action::NewTab {
            window: shot.window.clone(),
            tab: NewTab {
                url: Some("https://second.example/".into()),
                ..NewTab::default()
            },
        })
        .expect("a tab")
        .tab
        .expect("a tab id");
    shot.act(Action::SplitTabs {
        tabs: vec![left.clone(), right.clone()],
        orientation: ardia_state::model::Orientation::Horizontal,
    });
    pane_handoff(&mut shot, &left);
    pane_handoff(&mut shot, &right);
    for tab in [&left, &right] {
        shot.host.dispatch(Action::SetFind {
            tab: tab.clone(),
            find: ardia_state::tabs::FindState {
                open: true,
                query: "overlay".into(),
                ..Default::default()
            },
        });
    }
    shot.act(Action::ActivateTab { tab: right.clone() });
    shot.settle();
    let mut next = 0;
    film_frames(&mut shot, name, &mut next, 15);
    for focus in [&left, &right, &left] {
        shot.host
            .dispatch(Action::ActivateTab { tab: focus.clone() });
        film_frames(&mut shot, name, &mut next, 24);
    }
}

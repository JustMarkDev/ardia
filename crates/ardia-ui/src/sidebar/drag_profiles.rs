use std::time::{Duration, Instant};

use ardia_state::{Action, ProfileId, TabId, WindowId};
use gpui::{App, Bounds, Pixels, Point, Window};

use crate::msg::{Emit, Msg};
use crate::sidebar::drag::{self, ActiveDrag, DragKind, with_drag};
use crate::sidebar::motion_clock;
use crate::window::chrome::TabDrag;

pub const PROFILE_HOLD_DEBOUNCE_MS: u64 = 500;
const HOLD_RECHECK: Duration = Duration::from_millis(16);
pub const GHOST_OVER_PROFILES: f32 = 0.3;

#[derive(Clone)]
pub struct DotTarget {
    pub window: WindowId,
    pub profile: ProfileId,
    pub shown: ProfileId,
    pub index: usize,
    pub emit: Emit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DotAim {
    pub changed: bool,
    pub hold_started: bool,
}

pub fn carries_profile(s: &ActiveDrag) -> bool {
    s.grip.lift.is_lifted() && s.kind != DragKind::Group && !drag::drags_split(s)
}

pub fn aim_dot(s: &mut ActiveDrag, profile: &ProfileId, shown: &ProfileId, inside: bool) -> DotAim {
    if !carries_profile(s) {
        return DotAim::default();
    }
    let mine = s.profiles.dot_at(profile);
    if !inside {
        let changed = mine.is_some();
        if changed {
            s.profiles.dot = None;
        }
        return DotAim {
            changed,
            hold_started: false,
        };
    }
    let hold_started = profile != shown && mine.is_none_or(|dot| dot.hold_since.is_none());
    if mine.is_some() && !hold_started {
        return DotAim::default();
    }
    s.profiles.dot = Some(drag::ProfileDot {
        profile: profile.clone(),
        hold_since: hold_started.then(motion_clock::now),
    });
    DotAim {
        changed: true,
        hold_started,
    }
}

pub fn hold_ripe(s: &mut ActiveDrag, profile: &ProfileId, now: Instant) -> bool {
    let Some(dot) = s
        .profiles
        .dot
        .as_mut()
        .filter(|dot| &dot.profile == profile)
    else {
        return false;
    };
    if !dot.hold_since.is_some_and(|since| {
        now.saturating_duration_since(since) >= Duration::from_millis(PROFILE_HOLD_DEBOUNCE_MS)
    }) {
        return false;
    }
    dot.hold_since = None;
    s.profiles.hop = Some(drag::ProfileHop::Icon(profile.clone()));
    true
}

pub fn hold_left(s: &ActiveDrag, profile: &ProfileId, now: Instant) -> Option<Duration> {
    let since = s.profiles.held_since(profile)?;
    Some(
        Duration::from_millis(PROFILE_HOLD_DEBOUNCE_MS)
            .saturating_sub(now.saturating_duration_since(since)),
    )
}

pub fn holding(window: &str, profile: &ProfileId) -> bool {
    with_drag(window, |s| s.profiles.held_since(profile).is_some())
}

pub fn drop_messages(s: &ActiveDrag, tab: &TabId, profile: &ProfileId) -> Vec<Msg> {
    if !carries_profile(s) || s.profiles.dot_at(profile).is_none() || &s.profiles.home == profile {
        return Vec::new();
    }
    let tabs = match s.subject.folder() {
        Some((_, members)) if !members.is_empty() => members.as_ref().clone(),
        _ if s.moving.contains(tab) => s.moving.to_vec(),
        _ => vec![tab.clone()],
    };
    vec![Msg::Store(Action::MoveTabsToProfile {
        tabs,
        profile: profile.clone(),
        before: None,
        background: false,
    })]
}

impl DotTarget {
    pub fn moved(
        &self,
        bounds: Bounds<Pixels>,
        pointer: Point<Pixels>,
        win: &mut Window,
        cx: &mut App,
    ) {
        let key = self.window.as_str().to_owned();
        let inside = bounds.contains(&pointer);
        let aim = with_drag(&key, |s| aim_dot(s, &self.profile, &self.shown, inside));
        if !aim.changed {
            return;
        }
        drag::retarget(&key, win, cx);
        win.refresh();
        if aim.hold_started {
            self.switch_after_hold(win, cx);
        }
    }

    fn switch_after_hold(&self, win: &mut Window, cx: &mut App) {
        let target = self.clone();
        win.spawn(cx, async move |cx| {
            let mut wait = Duration::from_millis(PROFILE_HOLD_DEBOUNCE_MS);
            loop {
                cx.background_executor().timer(wait).await;
                let left = cx.update(|window, cx| {
                    let key = target.window.as_str().to_owned();
                    let now = motion_clock::now();
                    if !with_drag(&key, |s| hold_ripe(s, &target.profile, now)) {
                        return with_drag(&key, |s| hold_left(s, &target.profile, now));
                    }
                    crate::sidebar::footer::page_to_profile(
                        &target.window,
                        &target.profile,
                        target.index,
                        &target.emit,
                        window,
                        cx,
                    );
                    None
                });
                match left {
                    Ok(Some(left)) => wait = left.max(HOLD_RECHECK),
                    _ => return,
                }
            }
        })
        .detach();
    }

    pub fn dropped(&self, drag: &TabDrag, win: &mut Window, cx: &mut App) {
        let key = self.window.as_str().to_owned();
        let Some(state) = drag::take_drag(&key) else {
            return;
        };
        let messages = drop_messages(&state, drag.dragged(), &self.profile);
        crate::press_telemetry::note_drag_ended(
            (!messages.is_empty()).then_some(crate::press_telemetry::SidebarDrop::ProfileIcon),
            !messages.is_empty(),
            state.grip.lift.is_lifted(),
        );
        for msg in messages {
            self.emit.send(msg, win, cx);
        }
        win.refresh();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::drag::{DragSubject, LiftPhase};

    fn dragging(home: &str) -> ActiveDrag {
        let mut s = drag::tests::test_row("t");
        s.profiles = drag::DragProfiles::new(ProfileId::new(home));
        s.grip.lift = LiftPhase::Lifted;
        s
    }

    #[test]
    fn resting_on_another_profiles_dot_starts_a_hold_and_fades_the_ghost() {
        let mut s = dragging("a");
        let b = ProfileId::new("b");
        let a = ProfileId::new("a");
        let aim = aim_dot(&mut s, &b, &a, true);
        assert!(aim.changed && aim.hold_started);
        assert!(s.profiles.dot_at(&b).is_some());
        let again = aim_dot(&mut s, &b, &a, true);
        assert!(!again.changed && !again.hold_started);
        let left = aim_dot(&mut s, &b, &a, false);
        assert!(left.changed);
        assert!(s.profiles.dot.is_none());
    }

    #[test]
    fn the_shown_profiles_own_dot_holds_nothing() {
        let mut s = dragging("a");
        let a = ProfileId::new("a");
        let aim = aim_dot(&mut s, &a, &a, true);
        assert!(aim.changed && !aim.hold_started);
        assert!(s.profiles.held_since(&a).is_none());
        assert!(drop_messages(&s, &TabId::new("t"), &a).is_empty());
    }

    #[test]
    fn a_group_or_an_unlifted_press_never_reaches_the_dots() {
        let b = ProfileId::new("b");
        let a = ProfileId::new("a");
        let mut group = dragging("a");
        group.kind = DragKind::Group;
        assert!(!aim_dot(&mut group, &b, &a, true).changed);
        let mut pressed = dragging("a");
        pressed.grip.lift = LiftPhase::Pressed(None);
        assert!(!aim_dot(&mut pressed, &b, &a, true).changed);
    }

    #[test]
    fn a_profile_shown_mid_drag_is_tallied_by_what_switched_it() {
        use crate::press_telemetry::DragProfileHold;
        let mut s = dragging("a");
        let b = ProfileId::new("b");
        let c = ProfileId::new("c");
        aim_dot(&mut s, &b, &ProfileId::new("a"), true);
        let since = s.profiles.held_since(&b).expect("held");
        assert!(hold_ripe(&mut s, &b, since + Duration::from_millis(500)));
        assert_eq!(
            drag::profile_shown(&mut s, &b),
            drag::ProfileSwitchOrigin::Hold(DragProfileHold::Icon)
        );
        assert_eq!(
            drag::profile_shown(&mut s, &c),
            drag::ProfileSwitchOrigin::Direct
        );
        s.profiles.hop = Some(drag::ProfileHop::Icon(b.clone()));
        assert_eq!(
            drag::profile_shown(&mut s, &c),
            drag::ProfileSwitchOrigin::Direct
        );
        s.profiles.hop = Some(drag::ProfileHop::Edge);
        assert_eq!(
            drag::profile_shown(&mut s, &c),
            drag::ProfileSwitchOrigin::Hold(DragProfileHold::Edge)
        );
        assert_eq!(
            with_drag("idle-profile", |s| Some(drag::profile_shown(s, &c))),
            None
        );
    }

    #[test]
    fn the_hold_ripens_after_half_a_second_once() {
        let mut s = dragging("a");
        let b = ProfileId::new("b");
        aim_dot(&mut s, &b, &ProfileId::new("a"), true);
        let since = s.profiles.held_since(&b).expect("held");
        assert!(!hold_ripe(&mut s, &b, since + Duration::from_millis(499)));
        assert!(hold_ripe(&mut s, &b, since + Duration::from_millis(500)));
        assert!(!hold_ripe(&mut s, &b, since + Duration::from_millis(900)));
    }

    #[test]
    fn letting_go_on_another_profiles_dot_moves_the_tab_or_the_whole_folder_there() {
        let mut s = dragging("a");
        let b = ProfileId::new("b");
        aim_dot(&mut s, &b, &ProfileId::new("a"), true);
        let tab = TabId::new("t");
        match drop_messages(&s, &tab, &b).as_slice() {
            [Msg::Store(Action::MoveTabsToProfile { tabs, profile, .. })] => {
                assert_eq!(tabs, &vec![tab.clone()]);
                assert_eq!(profile, &b);
            }
            other => panic!("unexpected {other:?}"),
        }
        s.subject = DragSubject::Folder {
            id: "f".into(),
            members: std::rc::Rc::new(vec![TabId::new("x"), TabId::new("y")]),
        };
        match drop_messages(&s, &tab, &b).as_slice() {
            [Msg::Store(Action::MoveTabsToProfile { tabs, .. })] => assert_eq!(tabs.len(), 2),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn letting_a_selection_go_on_another_profiles_dot_moves_every_selected_tab() {
        let mut s = dragging("a");
        let b = ProfileId::new("b");
        let (lead, other) = (TabId::new("t"), TabId::new("u"));
        s.moving = std::rc::Rc::new(vec![lead.clone(), other.clone()]);
        aim_dot(&mut s, &b, &ProfileId::new("a"), true);
        match drop_messages(&s, &lead, &b).as_slice() {
            [Msg::Store(Action::MoveTabsToProfile { tabs, .. })] => {
                assert_eq!(tabs, &vec![lead.clone(), other]);
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}

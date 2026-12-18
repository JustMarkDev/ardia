use std::collections::HashSet;

#[cfg_attr(target_os = "macos", path = "link_activation/mac/mod.rs")]
mod platform;

pub use platform::{install, link_arrived, little_opened, reopened};

pub const OVERLAY_LAYER: i64 = 500;
pub const PAIRING_SECONDS: f64 = 3.0;
pub const ARRIVAL_PAIRING_SECONDS: f64 = 1.0;
pub const HIDDEN_LIMIT_SECONDS: f64 = 0.5;
pub const HOLD_LIMIT_SECONDS: f64 = 0.8;
pub const ACTIVATED_WITHOUT_WINDOWS_FLAG: isize = 0x400;
pub const WINDOW_MANAGER_EXECUTABLES: [&str; 2] = [
    "/System/Library/CoreServices/Dock.app/Contents/MacOS/Dock",
    "/System/Library/CoreServices/WindowManager.app/Contents/MacOS/WindowManager",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    AtActivation,
    OnArrival,
    OnOpen,
    Released,
    StageManager,
    WindowManager,
    KeyRestored,
    RaiseSkipped,
}

impl Kept {
    pub fn field(self) -> &'static str {
        match self {
            Kept::AtActivation => "little_ardia_link_windows_kept_at_activation",
            Kept::OnArrival => "little_ardia_link_windows_kept_on_arrival",
            Kept::OnOpen => "little_ardia_link_windows_kept_on_open",
            Kept::Released => "little_ardia_link_holds_without_link",
            Kept::StageManager => "little_ardia_link_holds_left_to_stage_manager",
            Kept::WindowManager => "little_ardia_link_holds_left_to_window_manager",
            Kept::KeyRestored => "little_ardia_link_hold_key_restored",
            Kept::RaiseSkipped => "little_ardia_link_raises_skipped",
        }
    }
}

pub fn report(kept: Kept) {
    log::info!("Little Ardia link activation: {kept:?}");
    ardia_telemetry::counts::count(kept.field());
}

pub fn opens_in_little_ardia(links_open_in_little_ardia: bool, urls: &[String]) -> bool {
    let [url] = urls else {
        return false;
    };
    if !links_open_in_little_ardia {
        return false;
    }
    let Some((scheme, _)) = url.split_once(':') else {
        return false;
    };
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && crate::links::admit_incoming_url(url).is_some()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Listed {
    pub number: i64,
    pub owner: i32,
    pub layer: i64,
    pub window_server: bool,
}

pub fn under_pointer(
    front_to_back: &[Listed],
    refresh: impl FnMut() -> Vec<Listed>,
    clicked_below: impl FnMut(i64) -> i64,
) -> Option<Listed> {
    resolve(front_to_back.to_vec(), refresh, clicked_below).0
}

pub fn window_manager_executable(path: &str) -> bool {
    WINDOW_MANAGER_EXECUTABLES.contains(&path)
}

pub fn left_to_window_manager(
    own: i32,
    mut is_window_manager: impl FnMut(i32) -> bool,
    front_to_back: &[Listed],
    refresh: impl FnMut() -> Vec<Listed>,
    clicked_below: impl FnMut(i64) -> i64,
) -> bool {
    if front_to_back.is_empty() {
        return true;
    }
    let (hit, list) = resolve(front_to_back.to_vec(), refresh, clicked_below);
    let Some(hit) = hit else {
        return false;
    };
    if hit.owner != own && is_window_manager(hit.owner) {
        return true;
    }
    hit.owner == own && list.iter().find(|listed| listed.layer == 0) == Some(&hit)
}

fn resolve(
    list: Vec<Listed>,
    mut refresh: impl FnMut() -> Vec<Listed>,
    mut clicked_below: impl FnMut(i64) -> i64,
) -> (Option<Listed>, Vec<Listed>) {
    let mut current = list;
    let mut refreshed = false;
    let mut below = 0;
    let mut seen = HashSet::new();
    loop {
        let number = clicked_below(below);
        if number <= 0 || !seen.insert(number) {
            return (None, current);
        }
        let mut hit = current.iter().copied().find(|l| l.number == number);
        if hit.is_none() && !refreshed {
            refreshed = true;
            let updated = refresh();
            if !updated.is_empty() {
                current = updated;
                hit = current.iter().copied().find(|l| l.number == number);
            }
        }
        let Some(hit) = hit else {
            return (None, current);
        };
        if !hit.window_server && (0..OVERLAY_LAYER).contains(&hit.layer) {
            return (Some(hit), current);
        }
        below = number;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyCandidate {
    pub visible: bool,
    pub miniaturized: bool,
    pub can_become_key: bool,
    pub normal_level: bool,
    pub browser: bool,
    pub on_active_space: bool,
}

pub fn pick_key(has_key: bool, front_to_back: &[KeyCandidate]) -> Option<usize> {
    if has_key {
        return None;
    }
    front_to_back.iter().position(|c| {
        c.visible
            && !c.miniaturized
            && c.can_become_key
            && c.normal_level
            && c.browser
            && c.on_active_space
    })
}

pub fn little_links_possible(
    links_open_in_little_ardia: bool,
    air_traffic: &ardia_state::air_traffic::AirTrafficConfig,
) -> bool {
    use ardia_state::air_traffic::OpenAs;
    links_open_in_little_ardia
        || air_traffic
            .fallback
            .as_ref()
            .is_some_and(|target| target.open == OpenAs::LittleArdia)
        || air_traffic
            .rules
            .iter()
            .any(|rule| rule.enabled && rule.target.open == OpenAs::LittleArdia)
}

pub fn listed_for_activation(
    expected: bool,
    little_links_possible: impl FnOnce() -> bool,
    list: impl FnOnce() -> Vec<Listed>,
) -> Option<Vec<Listed>> {
    (expected || little_links_possible()).then(list)
}

pub fn within(since: Option<std::time::Instant>, seconds: f64) -> bool {
    since.is_some_and(|at| at.elapsed().as_secs_f64() < seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: i32 = 100;
    const LINK_SOURCE: i32 = 200;
    const DOCK: i32 = 300;
    const STAGE_MANAGER: i32 = 400;
    const WINDOW_SERVER: i32 = 500;
    const NOTIFICATION_CENTER: i32 = 600;
    const CURSOR_LAYER: i64 = 2147483630;
    const DOCK_LAYER: i64 = 20;
    const ASSISTIVE_TECH_HIGH_LAYER: i64 = 1500;
    const DRAGGING_LAYER: i64 = 500;
    const POINTER: (f64, f64) = (500.0, 400.0);
    const SCREEN: Rect = Rect(0.0, 0.0, 1512.0, 982.0);
    const DOCK_BAR: Rect = Rect(400.0, 900.0, 700.0, 80.0);

    #[derive(Clone, Copy)]
    struct Rect(f64, f64, f64, f64);

    impl Rect {
        fn contains(self, (x, y): (f64, f64)) -> bool {
            x >= self.0 && x < self.0 + self.2 && y >= self.1 && y < self.1 + self.3
        }
    }

    #[derive(Clone, Copy)]
    struct Placed {
        listed: Listed,
        clickable: Option<Rect>,
    }

    struct Scene {
        next: i64,
    }

    impl Scene {
        fn new() -> Self {
            Self { next: 1 }
        }

        fn window(&mut self, owner: i32, layer: i64, clickable: Option<Rect>) -> Placed {
            self.next += 1;
            Placed {
                listed: Listed {
                    number: self.next,
                    owner,
                    layer,
                    window_server: owner == WINDOW_SERVER,
                },
                clickable,
            }
        }

        fn normal(&mut self, owner: i32, clickable: Rect) -> Placed {
            self.window(owner, 0, Some(clickable))
        }

        fn cursor(&mut self) -> Placed {
            self.window(
                WINDOW_SERVER,
                CURSOR_LAYER,
                Some(Rect(POINTER.0 - 8.0, POINTER.1 - 8.0, 32.0, 32.0)),
            )
        }

        fn visible_dock(&mut self) -> Placed {
            self.window(DOCK, DOCK_LAYER, Some(DOCK_BAR))
        }
    }

    fn clicked_below(scene: &[Placed], at: (f64, f64)) -> impl FnMut(i64) -> i64 + '_ {
        move |below| {
            let start = if below == 0 {
                0
            } else {
                scene
                    .iter()
                    .position(|p| p.listed.number == below)
                    .map_or(scene.len(), |i| i + 1)
            };
            scene[start..]
                .iter()
                .find(|p| p.clickable.is_some_and(|r| r.contains(at)))
                .map_or(0, |p| p.listed.number)
        }
    }

    fn is_manager(pid: i32) -> bool {
        [DOCK, STAGE_MANAGER].contains(&pid)
    }

    fn listed(scene: &[Placed]) -> Vec<Listed> {
        scene.iter().map(|p| p.listed).collect()
    }

    fn left(scene: &[Placed], at: Option<(f64, f64)>) -> bool {
        left_to_window_manager(
            OWN,
            is_manager,
            &listed(scene),
            Vec::new,
            clicked_below(scene, at.unwrap_or(POINTER)),
        )
    }

    #[test]
    fn only_the_system_dock_and_stage_manager_executables_are_window_managers() {
        assert!(window_manager_executable(
            "/System/Library/CoreServices/Dock.app/Contents/MacOS/Dock"
        ));
        assert!(window_manager_executable(
            "/System/Library/CoreServices/WindowManager.app/Contents/MacOS/WindowManager"
        ));
        assert!(!window_manager_executable(
            "/System/Library/CoreServices/Dock.app/Contents/XPCServices/DockHelper.xpc/Contents/MacOS/DockHelper"
        ));
        assert!(!window_manager_executable(
            "/Applications/WattDock.app/Contents/MacOS/WattDock"
        ));
        assert!(!window_manager_executable(""));
    }

    #[test]
    fn a_link_clicked_in_another_app_holds_while_the_dock_is_shown() {
        let mut s = Scene::new();
        let full = Rect(0.0, 33.0, 1512.0, 859.0);
        let scene = [
            s.visible_dock(),
            s.normal(LINK_SOURCE, full),
            s.normal(OWN, full),
        ];
        assert!(!left(&scene, None));
    }

    #[test]
    fn a_full_screen_notification_center_window_that_takes_no_clicks_is_looked_through() {
        let mut s = Scene::new();
        let scene = [
            s.window(NOTIFICATION_CENTER, 23, None),
            s.visible_dock(),
            s.normal(LINK_SOURCE, Rect(100.0, 100.0, 900.0, 700.0)),
            s.normal(OWN, Rect(300.0, 80.0, 1100.0, 800.0)),
        ];
        assert!(!left(&scene, None));
    }

    #[test]
    fn a_link_opened_with_the_pointer_on_the_dock_bar_is_left_to_the_dock() {
        let mut s = Scene::new();
        let scene = [
            s.visible_dock(),
            s.normal(LINK_SOURCE, SCREEN),
            s.normal(OWN, SCREEN),
        ];
        assert!(left(&scene, Some((700.0, 940.0))));
    }

    #[test]
    fn a_click_in_mission_control_is_left_to_the_dock() {
        let mut s = Scene::new();
        let scene = [
            s.window(DOCK, 20, Some(SCREEN)),
            s.normal(LINK_SOURCE, Rect(100.0, 100.0, 900.0, 700.0)),
            s.normal(OWN, Rect(300.0, 80.0, 1100.0, 800.0)),
        ];
        assert!(left(&scene, None));
    }

    #[test]
    fn a_recorded_cursor_above_mission_control_still_leaves_it_to_the_dock() {
        let mut s = Scene::new();
        let scene = [
            s.cursor(),
            s.window(DOCK, 20, Some(SCREEN)),
            s.normal(LINK_SOURCE, Rect(100.0, 100.0, 900.0, 700.0)),
        ];
        assert!(left(&scene, None));
    }

    #[test]
    fn a_recorded_cursor_above_the_link_app_still_holds() {
        let mut s = Scene::new();
        let scene = [
            s.cursor(),
            s.visible_dock(),
            s.normal(LINK_SOURCE, Rect(100.0, 100.0, 900.0, 700.0)),
            s.normal(OWN, Rect(300.0, 80.0, 1100.0, 800.0)),
        ];
        assert!(!left(&scene, None));
    }

    #[test]
    fn overlays_above_everything_are_looked_through() {
        let mut s = Scene::new();
        let scene = [
            s.window(
                NOTIFICATION_CENTER,
                ASSISTIVE_TECH_HIGH_LAYER,
                Some(Rect(300.0, 200.0, 400.0, 400.0)),
            ),
            s.window(
                LINK_SOURCE,
                DRAGGING_LAYER,
                Some(Rect(480.0, 380.0, 64.0, 64.0)),
            ),
            s.window(WINDOW_SERVER, 25, Some(Rect(0.0, 380.0, 1512.0, 40.0))),
            s.window(DOCK, 20, Some(SCREEN)),
        ];
        let hit = under_pointer(&listed(&scene), Vec::new, clicked_below(&scene, POINTER));
        assert_eq!(hit.map(|h| h.owner), Some(DOCK));
    }

    #[test]
    fn a_window_mission_control_already_put_in_front_under_the_pointer_is_left_alone() {
        let mut s = Scene::new();
        let scene = [
            s.visible_dock(),
            s.normal(OWN, Rect(300.0, 80.0, 1100.0, 800.0)),
            s.normal(LINK_SOURCE, Rect(100.0, 100.0, 900.0, 700.0)),
        ];
        assert!(left(&scene, None));
    }

    #[test]
    fn a_stage_manager_strip_click_is_left_to_stage_manager() {
        let mut s = Scene::new();
        let scene = [
            s.normal(STAGE_MANAGER, Rect(0.0, 200.0, 180.0, 500.0)),
            s.normal(LINK_SOURCE, Rect(200.0, 100.0, 900.0, 700.0)),
        ];
        assert!(left(&scene, Some((90.0, 400.0))));
    }

    #[test]
    fn a_pointer_resting_on_ardia_behind_the_app_in_front_keeps_the_hold() {
        let mut s = Scene::new();
        let scene = [
            s.visible_dock(),
            s.normal(LINK_SOURCE, Rect(0.0, 0.0, 600.0, 900.0)),
            s.normal(OWN, Rect(300.0, 80.0, 1100.0, 800.0)),
        ];
        assert!(!left(&scene, Some((900.0, 400.0))));
    }

    #[test]
    fn another_ardia_window_behind_the_app_in_front_keeps_the_hold_even_when_one_ardia_window_is_frontmost()
     {
        let mut s = Scene::new();
        let scene = [
            s.normal(OWN, Rect(1200.0, 0.0, 300.0, 300.0)),
            s.normal(LINK_SOURCE, Rect(0.0, 0.0, 600.0, 900.0)),
            s.normal(OWN, Rect(300.0, 80.0, 1100.0, 800.0)),
        ];
        assert!(!left(&scene, Some((900.0, 400.0))));
    }

    #[test]
    fn a_pointer_over_no_window_keeps_the_hold() {
        let mut s = Scene::new();
        let scene = [
            s.visible_dock(),
            s.normal(LINK_SOURCE, Rect(100.0, 100.0, 300.0, 300.0)),
        ];
        assert!(!left(&scene, Some((900.0, 700.0))));
    }

    #[test]
    fn a_window_the_list_does_not_know_keeps_the_hold() {
        let mut s = Scene::new();
        let scene = [s.normal(LINK_SOURCE, Rect(100.0, 100.0, 900.0, 700.0))];
        let mut refreshes = 0;
        let held = !left_to_window_manager(
            OWN,
            is_manager,
            &listed(&scene),
            || {
                refreshes += 1;
                listed(&scene)
            },
            |_| 9999,
        );
        assert!(held);
        assert_eq!(refreshes, 1);
    }

    #[test]
    fn a_transient_overlay_after_the_snapshot_refreshes_once_and_finds_mission_control() {
        let mut s = Scene::new();
        let mission_control = s.window(DOCK, 20, Some(SCREEN));
        let source = s.normal(LINK_SOURCE, Rect(100.0, 100.0, 900.0, 700.0));
        let transient = s.window(600, ASSISTIVE_TECH_HIGH_LAYER, Some(SCREEN));
        let stale = [mission_control, source];
        let live = [transient, mission_control, source];
        let mut refreshes = 0;
        assert!(left_to_window_manager(
            OWN,
            is_manager,
            &listed(&stale),
            || {
                refreshes += 1;
                listed(&live)
            },
            clicked_below(&live, POINTER),
        ));
        assert_eq!(refreshes, 1);
    }

    #[test]
    fn a_shrunk_refreshed_snapshot_still_walks_past_skipped_overlays_to_mission_control() {
        let mut s = Scene::new();
        let old1 = s.window(601, ASSISTIVE_TECH_HIGH_LAYER, Some(SCREEN));
        let old2 = s.window(602, ASSISTIVE_TECH_HIGH_LAYER, Some(SCREEN));
        let old3 = s.window(603, ASSISTIVE_TECH_HIGH_LAYER, Some(SCREEN));
        let fresh = s.window(604, ASSISTIVE_TECH_HIGH_LAYER, Some(SCREEN));
        let mission_control = s.window(DOCK, 20, Some(SCREEN));
        let ardia = s.normal(OWN, SCREEN);
        let stale = [old1, old2, old3, mission_control, ardia];
        let refreshed = [fresh, mission_control, ardia];
        let sequence = [old1, old2, old3, fresh, mission_control];
        let mut index = 0;
        assert!(left_to_window_manager(
            OWN,
            is_manager,
            &listed(&stale),
            || listed(&refreshed),
            |_| {
                let Some(next) = sequence.get(index) else {
                    return 0;
                };
                index += 1;
                next.listed.number
            },
        ));
    }

    #[test]
    fn a_hit_test_that_repeats_itself_ends() {
        let mut s = Scene::new();
        let scene = [s.window(WINDOW_SERVER, 25, Some(SCREEN))];
        let number = scene[0].listed.number;
        assert_eq!(under_pointer(&listed(&scene), Vec::new, |_| number), None);
    }

    #[test]
    fn an_empty_window_list_holds_nothing() {
        assert!(left_to_window_manager(
            OWN,
            is_manager,
            &[],
            Vec::new,
            |_| 0
        ));
    }

    #[test]
    fn windows_below_the_normal_layer_are_skipped() {
        let mut s = Scene::new();
        let scene = [
            s.window(DOCK, -2147483623, Some(SCREEN)),
            s.normal(LINK_SOURCE, Rect(100.0, 100.0, 900.0, 700.0)),
        ];
        let hit = under_pointer(&listed(&scene), Vec::new, clicked_below(&scene, POINTER));
        assert_eq!(hit.map(|h| h.owner), Some(LINK_SOURCE));
    }

    const BROWSER: KeyCandidate = KeyCandidate {
        visible: true,
        miniaturized: false,
        can_become_key: true,
        normal_level: true,
        browser: true,
        on_active_space: true,
    };

    #[test]
    fn a_popup_or_a_browser_window_on_another_space_is_never_made_key() {
        let popup = KeyCandidate {
            browser: false,
            ..BROWSER
        };
        let elsewhere = KeyCandidate {
            on_active_space: false,
            ..BROWSER
        };
        assert_eq!(pick_key(false, &[popup, elsewhere, BROWSER]), Some(2));
        assert_eq!(pick_key(false, &[popup, elsewhere]), None);
    }

    #[test]
    fn a_release_with_no_key_window_makes_the_front_browser_window_key() {
        assert_eq!(pick_key(false, &[BROWSER, BROWSER]), Some(0));
    }

    #[test]
    fn a_release_that_already_has_a_key_window_leaves_it_alone() {
        assert_eq!(pick_key(true, &[BROWSER]), None);
    }

    #[test]
    fn hidden_minimized_keyless_and_floating_windows_are_skipped() {
        let hidden = KeyCandidate {
            visible: false,
            ..BROWSER
        };
        let minimized = KeyCandidate {
            miniaturized: true,
            ..BROWSER
        };
        let panel = KeyCandidate {
            can_become_key: false,
            ..BROWSER
        };
        let floating = KeyCandidate {
            normal_level: false,
            ..BROWSER
        };
        assert_eq!(
            pick_key(false, &[hidden, minimized, panel, floating, BROWSER]),
            Some(4)
        );
        assert_eq!(pick_key(false, &[hidden, panel]), None);
    }

    #[test]
    fn only_a_single_web_link_with_the_setting_on_opens_in_little_ardia() {
        let one = |url: &str| vec![url.to_owned()];
        assert!(opens_in_little_ardia(true, &one("https://ardia.dev")));
        assert!(opens_in_little_ardia(true, &one("HTTP://ardia.dev")));
        assert!(!opens_in_little_ardia(false, &one("https://ardia.dev")));
        assert!(!opens_in_little_ardia(true, &one("mailto:a@b.c")));
        assert!(!opens_in_little_ardia(true, &one("file:///tmp/a.html")));
        assert!(!opens_in_little_ardia(true, &one("ardia")));
        assert!(
            !opens_in_little_ardia(true, &one("https:")),
            "a link Ardia refuses to open doesn't end a hold as a Little Ardia link"
        );
        assert!(!opens_in_little_ardia(
            true,
            &["https://a.dev".to_owned(), "https://b.dev".to_owned()]
        ));
        assert!(!opens_in_little_ardia(true, &[]));
    }

    #[test]
    fn each_kept_outcome_counts_the_old_apps_field_for_that_moment() {
        let fields = [
            (
                Kept::AtActivation,
                "little_ardia_link_windows_kept_at_activation",
            ),
            (Kept::OnArrival, "little_ardia_link_windows_kept_on_arrival"),
            (Kept::OnOpen, "little_ardia_link_windows_kept_on_open"),
            (Kept::Released, "little_ardia_link_holds_without_link"),
            (
                Kept::StageManager,
                "little_ardia_link_holds_left_to_stage_manager",
            ),
            (
                Kept::WindowManager,
                "little_ardia_link_holds_left_to_window_manager",
            ),
            (Kept::KeyRestored, "little_ardia_link_hold_key_restored"),
            (Kept::RaiseSkipped, "little_ardia_link_raises_skipped"),
        ];
        for (kept, field) in fields {
            assert_eq!(kept.field(), field, "{kept:?}");
        }
    }

    #[test]
    fn activation_lists_windows_only_when_a_little_ardia_link_can_follow() {
        use std::cell::Cell;
        for (expected, possible, lists, asks) in [
            (false, false, 0, 1),
            (false, true, 1, 1),
            (true, false, 1, 0),
            (true, true, 1, 0),
        ] {
            let listed = Cell::new(0);
            let asked = Cell::new(0);
            let on_screen = listed_for_activation(
                expected,
                || {
                    asked.set(asked.get() + 1);
                    possible
                },
                || {
                    listed.set(listed.get() + 1);
                    vec![Listed {
                        number: 1,
                        owner: OWN,
                        layer: 0,
                        window_server: false,
                    }]
                },
            );
            assert_eq!(
                listed.get(),
                lists,
                "expected={expected} possible={possible}"
            );
            assert_eq!(asked.get(), asks, "expected={expected} possible={possible}");
            assert_eq!(on_screen.is_some(), lists == 1);
        }
    }

    #[test]
    fn little_links_are_possible_from_the_setting_or_a_little_ardia_route() {
        use ardia_state::air_traffic::{AirTrafficConfig, OpenAs, Target};
        let routed = |open| AirTrafficConfig {
            fallback: Some(Target {
                profile_id: None,
                open,
                group_key: None,
            }),
            ..AirTrafficConfig::default()
        };
        let none = AirTrafficConfig::default();
        assert!(!little_links_possible(false, &none));
        assert!(little_links_possible(true, &none));
        assert!(!little_links_possible(false, &routed(OpenAs::Tab)));
        assert!(little_links_possible(false, &routed(OpenAs::LittleArdia)));
    }
}

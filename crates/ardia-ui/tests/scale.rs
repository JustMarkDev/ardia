#[cfg(target_os = "macos")]
mod mac {
    use std::path::Path;
    use std::process::Command;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use ardia_state::persistence::session::LoadOptions;
    use ardia_state::store::{load_state, now_ms};
    use ardia_state::{Action, BrowserStore, DataDir, ProfileId, WindowId};
    use gpui::{AnyWindowHandle, HeadlessAppContext, PendingFrameDemand};
    use serde_json::{Value, json};

    use ardia_ui::mock::MockUiHost;
    use ardia_ui::{OpenWindowTarget, UiHost, bind_global_keybindings, open_browser_window};

    const IDLE_FRAMES: usize = 240;
    const SETTLE_FRAMES: usize = 900;
    const SWIPE_FRAMES: usize = 900;
    const STEADY_DRAWS: usize = 40;
    const SWIPE_SETTLES_WITHIN: usize = 60;
    const TABLE_BUILDS_PER_INTERACTION: u64 = 4;
    const SLOWED_FRAME: Duration = Duration::from_millis(40);
    const SLOWED: &str = " (slowed frames)";
    const SLOWED_FRAMES_DIFFER_BY: usize = 1;
    const GROUP_EDIT_SETTLES_WITHIN: usize = 60;
    const TAB_SWITCH_SETTLES_WITHIN: usize = 40;
    const SIDEBAR_TOGGLE_SETTLES_WITHIN: usize = 90;
    const STRIP_PEEK_SETTLES_WITHIN: usize = 60;
    const STRIP_PEEK_AT_X: f32 = 400.0;
    const STRIP_PEEK_EDGE_Y: f32 = 2.0;
    const STRIP_PEEK_AWAY_Y: f32 = 450.0;
    const FRAME: Duration = Duration::from_micros(8_333);
    const QUIET_TAIL_FRAMES: usize = 60;
    const SWIPE_STEPS: u32 = 30;
    const SWIPE_STEP: f32 = 12.0;
    const SWIPE_AT_X: f32 = 120.0;

    #[derive(Clone, Copy)]
    pub struct Shape {
        pub profiles: usize,
        pub tabs: usize,
        pub groups: usize,
        pub tabs_per_group: usize,
        pub tiles: usize,
        pub pinned_rows: usize,
        pub auto_hide: bool,
        pub tabs_on_top: bool,
    }

    impl Shape {
        pub fn owner() -> Shape {
            Shape {
                profiles: 4,
                tabs: 50,
                groups: 18,
                tabs_per_group: 7,
                tiles: 12,
                pinned_rows: 6,
                auto_hide: false,
                tabs_on_top: false,
            }
        }

        pub fn auto_hiding(self) -> Shape {
            Shape {
                auto_hide: true,
                ..self
            }
        }

        pub fn on_top(self) -> Shape {
            Shape {
                auto_hide: true,
                tabs_on_top: true,
                ..self
            }
        }

        pub fn times(self, k: usize) -> Shape {
            Shape {
                profiles: self.profiles,
                tabs: self.tabs * k,
                groups: self.groups * k,
                tabs_per_group: self.tabs_per_group,
                tiles: self.tiles,
                pinned_rows: self.pinned_rows * k,
                auto_hide: self.auto_hide,
                tabs_on_top: self.tabs_on_top,
            }
        }
    }

    pub fn session(shape: Shape) -> Value {
        let window = "w-scale-main";
        let mut tabs = Vec::new();
        let mut groups = Vec::new();
        let mut window_tabs = Vec::new();
        let mut active = serde_json::Map::new();
        let mut profiles = serde_json::Map::new();
        let mut order = Vec::new();
        let colors = ["blue", "purple", "green", "orange", "pink", "red"];
        for p in 0..shape.profiles {
            let profile = if p == 0 {
                "default".to_owned()
            } else {
                format!("p-scale-{p}")
            };
            order.push(json!(profile));
            profiles.insert(
                profile.clone(),
                json!({
                    "id": profile,
                    "name": format!("Space {p}"),
                    "color": colors[p % colors.len()],
                    "icon": null,
                    "createdAt": p,
                    "theme": null,
                    "pinnedCollapsed": false,
                    "syncTabs": false,
                }),
            );
            let mut tab = |n: usize, pin: Value| {
                let id = format!("tab-{p}-{n}");
                tabs.push(json!({
                    "id": id,
                    "windowId": window,
                    "profileId": profile,
                    "url": format!("https://site{}.example/{p}/{n}", n % 37),
                    "title": format!("Page {n} of space {p} with a long enough title to wrap"),
                    "favicon": null,
                    "pin": pin,
                    "muted": false,
                    "zoom": 1,
                    "customTitle": null,
                    "customIcon": null,
                    "pinnedUrl": null,
                    "page": { "kind": "idle" },
                    "openerId": null,
                    "createdAt": 1_000 + n,
                    "lastActiveAt": 2_000 + n,
                    "restoredAt": 1_000 + n,
                }));
                window_tabs.push(json!(id));
                id
            };
            let mut n = 0;
            for _ in 0..shape.tiles {
                tab(n, json!({ "as": "tile" }));
                n += 1;
            }
            for _ in 0..shape.pinned_rows {
                tab(n, json!({ "as": "row" }));
                n += 1;
            }
            for g in 0..shape.groups {
                let ids: Vec<Value> = (0..shape.tabs_per_group)
                    .map(|_| {
                        let id = tab(n, Value::Null);
                        n += 1;
                        json!(id)
                    })
                    .collect();
                groups.push(json!({
                    "id": format!("g-{p}-{g}"),
                    "windowId": window,
                    "profileId": profile,
                    "name": format!("Group {g}"),
                    "icon": null,
                    "color": null,
                    "collapsed": g % 3 != 0,
                    "pinned": g % 2 == 0,
                    "tabIds": ids,
                    "createdAt": 3_000 + g,
                }));
            }
            let mut last = String::new();
            for _ in 0..shape.tabs {
                last = tab(n, Value::Null);
                n += 1;
            }
            if p >= 2
                && let Some(newest) = tabs.last_mut()
            {
                newest["url"] = json!("");
                newest["title"] = json!("New Tab");
            }
            active.insert(profile.clone(), json!(last));
        }
        json!({
            "version": 11,
            "profiles": profiles,
            "profileOrder": order,
            "settings": {
                "tabLayout": if shape.tabs_on_top { "top" } else { "sidebar" },
                "autoHideTabs": shape.auto_hide,
            },
            "windows": [{
                "id": window,
                "kind": "main",
                "profileId": "default",
                "tabIds": window_tabs,
                "activeTabIds": active,
                "autoHideTabs": shape.auto_hide,
                "frame": [0, 0, 1440, 900],
                "createdAt": 0,
            }],
            "windowOrder": [window],
            "focusedWindowId": window,
            "tabs": tabs,
            "groups": groups,
            "splits": [],
            "closedTabs": [],
        })
    }

    pub struct Run {
        cx: HeadlessAppContext,
        host: Arc<MockUiHost>,
        window: WindowId,
        handle: AnyWindowHandle,
        slow: Duration,
    }

    impl Drop for Run {
        fn drop(&mut self) {
            ardia_ui::sidebar::motion_clock::run_freely();
        }
    }

    #[derive(Debug, Default)]
    pub struct Frames {
        pub drawn: usize,
        pub times: Vec<Duration>,
        pub max_layout_nodes: usize,
        pub last_demand: PendingFrameDemand,
        pub went_quiet: bool,
        pub sites: std::collections::BTreeMap<String, usize>,
        pub same_turn_presents: usize,
        pub group_index_builds: u64,
        pub drop_table_builds: u64,
    }

    impl Frames {
        pub fn percentile(&self, p: f64) -> Duration {
            if self.times.is_empty() {
                return Duration::ZERO;
            }
            let mut sorted = self.times.clone();
            sorted.sort();
            sorted[((sorted.len() - 1) as f64 * p).round() as usize]
        }

        fn absorb(&mut self, later: Frames) {
            self.drawn += later.drawn;
            self.times.extend(later.times);
            self.max_layout_nodes = self.max_layout_nodes.max(later.max_layout_nodes);
            self.last_demand = later.last_demand;
            self.went_quiet = later.went_quiet;
            for (site, n) in later.sites {
                *self.sites.entry(site).or_default() += n;
            }
        }

        fn note_sites(&mut self) {
            for id in gpui::take_animation_frame_requests() {
                *self.sites.entry(format!("animation {id}")).or_default() += 1;
            }
            for site in gpui::take_frame_request_sites() {
                let file = site.file().rsplit("/src/").next().unwrap_or(site.file());
                *self
                    .sites
                    .entry(format!("{file}:{}", site.line()))
                    .or_default() += 1;
            }
        }

        pub fn top_sites(&self) -> String {
            let mut sites: Vec<_> = self.sites.iter().collect();
            sites.sort_by(|a, b| b.1.cmp(a.1));
            sites
                .iter()
                .take(6)
                .map(|(site, n)| format!("{site} x{n}"))
                .collect::<Vec<_>>()
                .join(", ")
        }

        pub fn summary(&self) -> String {
            format!(
                "{} frames, p50 {:.2} ms, p95 {:.2} ms, max {:.2} ms, {} layout nodes, group index built {}x, drop tables built {}x",
                self.drawn,
                self.percentile(0.5).as_secs_f64() * 1e3,
                self.percentile(0.95).as_secs_f64() * 1e3,
                self.percentile(1.0).as_secs_f64() * 1e3,
                self.max_layout_nodes,
                self.group_index_builds,
                self.drop_table_builds,
            )
        }
    }

    impl Run {
        pub fn open(dir: &Path) -> Run {
            let (state, _, _) = load_state(&DataDir::new(dir), LoadOptions::default(), now_ms());
            let window = state
                .focus_order
                .iter()
                .chain(state.window_order.iter())
                .find(|id| {
                    state
                        .window(id.as_str())
                        .is_some_and(|w| w.kind == ardia_state::windows::WindowKind::Main)
                })
                .cloned()
                .expect("the session has a main window");
            let store = Arc::new(BrowserStore::in_memory(
                state,
                ardia_state::ids::IdGen::with_launch("scale"),
            ));
            let host = MockUiHost::new(store);
            ardia_ui::sidebar::motion_clock::step_by_hand();
            let platform = gpui_platform::current_platform(true);
            let mut cx =
                HeadlessAppContext::with_platform(platform.text_system(), Arc::new(()), || {
                    Ok(None)
                });
            cx.update(bind_global_keybindings);
            let shared: Arc<dyn UiHost> = host.clone();
            let handle = cx
                .update(|cx| {
                    open_browser_window(
                        shared,
                        OpenWindowTarget {
                            window_id: window.clone(),
                            ..OpenWindowTarget::default()
                        },
                        cx,
                    )
                })
                .expect("the window opens");
            cx.simulate_window_activation(handle, true);
            Run {
                cx,
                host,
                window,
                handle,
                slow: Duration::ZERO,
            }
        }

        fn tick(&mut self) {
            self.cx.advance_clock(FRAME);
            ardia_ui::sidebar::motion_clock::advance(FRAME);
        }

        fn demand(&mut self) -> PendingFrameDemand {
            self.cx.run_until_parked();
            self.cx
                .update_window(self.handle, |_, window, _| window.pending_frame_demand())
                .expect("the window is open")
        }

        pub fn frames(&mut self, limit: usize, pace: bool) -> Frames {
            self.frames_watching(limit, QUIET_TAIL_FRAMES, pace)
        }

        fn frames_watching(&mut self, limit: usize, quiet_tail: usize, pace: bool) -> Frames {
            let mut frames = Frames::default();
            gpui::take_frame_request_sites();
            gpui::take_animation_frame_requests();
            let mut quiet = 0;
            for _ in 0..limit {
                let demand = self.demand();
                frames.last_demand = demand;
                if !demand.wants_frame() {
                    if quiet >= quiet_tail {
                        break;
                    }
                    quiet += 1;
                    self.tick();
                    continue;
                }
                quiet = 0;
                self.tick();
                let started = Instant::now();
                self.cx.simulate_display_frame(self.handle);
                let took = started.elapsed();
                let after = self.demand();
                frames.drawn += 1;
                frames.times.push(took);
                frames.max_layout_nodes =
                    frames.max_layout_nodes.max(after.layout_nodes_last_frame);
                frames.note_sites();
                if pace {
                    std::thread::sleep(FRAME.saturating_sub(took) + self.slow);
                }
            }
            frames.last_demand = self.demand();
            frames.went_quiet = quiet >= quiet_tail && !frames.last_demand.wants_frame();
            frames
        }

        pub fn settle(&mut self) -> Frames {
            self.frames(SETTLE_FRAMES, true)
        }

        pub fn idle(&mut self) -> Frames {
            self.frames_watching(IDLE_FRAMES, IDLE_FRAMES, true)
        }

        fn scroll(&mut self, phase: gpui::ScrollPhase, dx: f32, step: u32) {
            self.cx
                .update_window(self.handle, |_, window, cx| {
                    let height = f32::from(window.viewport_size().height);
                    let at = gpui::point(gpui::px(SWIPE_AT_X), gpui::px(height * 0.5));
                    if phase == gpui::ScrollPhase::Began {
                        window.dispatch_event(
                            gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                                position: at,
                                pressed_button: None,
                                modifiers: gpui::Modifiers::none(),
                            }),
                            cx,
                        );
                    }
                    window.dispatch_event(
                        gpui::PlatformInput::Scroll(gpui::ScrollEvent {
                            position: at,
                            delta: gpui::ScrollDelta::Pixels(gpui::point(
                                gpui::px(dx),
                                gpui::px(0.0),
                            )),
                            gesture_phase: phase,
                            timestamp: Some(FRAME * step),
                            ..gpui::ScrollEvent::default()
                        }),
                        cx,
                    );
                })
                .expect("the window is open");
            self.cx.run_until_parked();
        }

        pub fn swipe_profile(&mut self, toward_next: bool) -> Frames {
            let group_builds = ardia_state::groups::innermost_index_builds();
            let table_builds = ardia_ui::sidebar::drag::drop_table_builds();
            let dx = if toward_next { -SWIPE_STEP } else { SWIPE_STEP };
            let mut frames = Frames::default();
            self.scroll(gpui::ScrollPhase::Began, 0.0, 0);
            for step in 1..=SWIPE_STEPS {
                self.scroll(gpui::ScrollPhase::Changed, dx, step);
                frames.absorb(self.frames_watching(1, 0, true));
            }
            self.scroll(gpui::ScrollPhase::Ended, 0.0, SWIPE_STEPS + 1);
            frames.absorb(self.frames(SWIPE_FRAMES, true));
            frames.group_index_builds =
                ardia_state::groups::innermost_index_builds() - group_builds;
            frames.drop_table_builds = ardia_ui::sidebar::drag::drop_table_builds() - table_builds;
            frames
        }

        pub fn window_profile(&self) -> Option<ProfileId> {
            let state = self.host.store().snapshot();
            state
                .window(self.window.as_str())
                .map(|window| window.profile_id.clone())
        }

        pub fn steady(&mut self) -> Frames {
            let mut frames = Frames::default();
            for _ in 0..STEADY_DRAWS {
                self.cx
                    .update_window(self.handle, |_, window, _| window.refresh())
                    .expect("the window is open");
                let started = Instant::now();
                self.cx.simulate_display_frame(self.handle);
                frames.times.push(started.elapsed());
                frames.drawn += 1;
                let after = self.demand();
                frames.max_layout_nodes =
                    frames.max_layout_nodes.max(after.layout_nodes_last_frame);
            }
            frames
        }

        pub fn profiles(&self) -> Vec<ProfileId> {
            self.host.store().snapshot().profile_order.to_vec()
        }

        pub fn visible_tabs(&self, count: usize) -> Vec<ardia_state::TabId> {
            let state = self.host.store().snapshot();
            let Some(window) = state.window(self.window.as_str()) else {
                return Vec::new();
            };
            state
                .tabs
                .values()
                .filter(|tab| tab.profile_id == window.profile_id && tab.pin.is_none())
                .filter(|tab| window.active_tab() != Some(&tab.id))
                .map(|tab| tab.id.clone())
                .take(count)
                .collect()
        }

        fn present_same_turn(&mut self) -> Frames {
            let mut frames = Frames::default();
            if self.cx.take_commit_draw_requests(self.handle) == 0 {
                return frames;
            }
            gpui::take_frame_request_sites();
            gpui::take_animation_frame_requests();
            self.cx.take_presents(self.handle);
            let before = self.demand().layout_nodes_last_frame;
            let started = Instant::now();
            self.cx.simulate_display_frame(self.handle);
            let took = started.elapsed();
            self.cx.run_until_parked();
            frames.same_turn_presents = self.cx.take_presents(self.handle);
            if frames.same_turn_presents > 0 {
                frames.drawn = 1;
                frames.times.push(took);
                frames.max_layout_nodes = before.max(self.demand().layout_nodes_last_frame);
            }
            frames.note_sites();
            frames
        }

        fn measured(&mut self, cause: impl FnOnce(&mut Run), linger: Duration) -> Frames {
            let group_builds = ardia_state::groups::innermost_index_builds();
            let table_builds = ardia_ui::sidebar::drag::drop_table_builds();
            self.cx.take_commit_draw_requests(self.handle);
            cause(self);
            self.cx.run_until_parked();
            let mut frames = self.present_same_turn();
            let mut lingered = Duration::ZERO;
            while lingered < linger && !self.demand().wants_frame() {
                std::thread::sleep(FRAME);
                self.tick();
                self.cx.run_until_parked();
                lingered += FRAME;
            }
            frames.absorb(self.frames(SWIPE_FRAMES, true));
            frames.group_index_builds =
                ardia_state::groups::innermost_index_builds() - group_builds;
            frames.drop_table_builds = ardia_ui::sidebar::drag::drop_table_builds() - table_builds;
            frames
        }

        pub fn point_at(&mut self, x: f32, y_fraction: f32, linger: Duration) -> Frames {
            self.measured(
                |run| {
                    run.cx
                        .update_window(run.handle, |_, window, cx| {
                            let height = f32::from(window.viewport_size().height);
                            window.dispatch_event(
                                gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                                    position: gpui::point(
                                        gpui::px(x),
                                        gpui::px(height * y_fraction),
                                    ),
                                    pressed_button: None,
                                    modifiers: gpui::Modifiers::none(),
                                }),
                                cx,
                            );
                        })
                        .expect("the window is open");
                },
                linger,
            )
        }

        pub fn point_at_top(&mut self, points: f32, linger: Duration) -> Frames {
            let y_fraction = self
                .cx
                .update_window(self.handle, |_, window, _| {
                    f32::from(ardia_ui::scale::px(points))
                        / f32::from(window.viewport_size().height)
                })
                .expect("the window is open");
            self.point_at(STRIP_PEEK_AT_X, y_fraction, linger)
        }

        pub fn act(&mut self, action: Action) -> Frames {
            self.measured(|run| run.host.dispatch(action), Duration::ZERO)
        }
    }

    pub struct Interaction {
        pub name: String,
        pub budget: usize,
        pub frames: Frames,
    }

    pub struct Report {
        pub label: String,
        pub settle: Frames,
        pub idle: Frames,
        pub steady: Frames,
        pub interactions: Vec<Interaction>,
    }

    fn interact(
        run: &mut Run,
        out: &mut Vec<Interaction>,
        name: String,
        budget: usize,
        action: Action,
    ) {
        let frames = run.act(action);
        run.settle();
        out.push(Interaction {
            name,
            budget,
            frames,
        });
    }

    fn swipe_through(
        run: &mut Run,
        out: &mut Vec<Interaction>,
        profiles: usize,
        auto_hide: bool,
        suffix: &str,
    ) {
        let swipes = profiles.saturating_sub(1);
        if let Some(first) = run.profiles().first().cloned()
            && run.window_profile().as_ref() != Some(&first)
        {
            let window = run.window.clone();
            run.act(Action::SwitchProfile {
                window,
                profile: first,
            });
            run.settle();
        }
        for (n, toward_next) in (0..swipes)
            .map(|_| true)
            .chain((0..swipes).map(|_| false))
            .enumerate()
        {
            if auto_hide {
                run.point_at(1.0, 0.5, Duration::from_secs(2));
                run.settle();
            }
            let before = run.window_profile();
            let frames = run.swipe_profile(toward_next);
            run.settle();
            assert_ne!(
                run.window_profile(),
                before,
                "profile swipe {n}{suffix} didn't change the window's profile; the swipe missed the sidebar"
            );
            out.push(Interaction {
                name: format!("profile swipe {n}{suffix}"),
                budget: SWIPE_STEPS as usize + SWIPE_SETTLES_WITHIN,
                frames,
            });
        }
    }

    fn peek_strip(run: &mut Run, out: &mut Vec<Interaction>, suffix: &str) {
        for n in 0..2 {
            use ardia_ui::sidebar::tab_strip::{
                PEEK_CLOSE_DEBOUNCE, PEEK_HEIGHT, PEEK_IN, PEEK_OUT,
            };
            let at_least = |motion: Duration| (motion.as_micros() / FRAME.as_micros()) as usize;
            let closed = run.demand().layout_nodes_last_frame;
            let reveal = run.point_at_top(STRIP_PEEK_EDGE_Y, Duration::from_secs(2));
            run.settle();
            let open = run.demand().layout_nodes_last_frame;
            assert!(
                open > closed,
                "strip peek reveal {n}{suffix} left {open} layout nodes on screen, no more than the {closed} before it; the peek isn't drawn"
            );
            assert!(
                reveal.drawn >= at_least(PEEK_IN),
                "strip peek reveal {n}{suffix} drew {} frames, fewer than its {} ms slide; the peek didn't open or skipped ahead",
                reveal.drawn,
                PEEK_IN.as_millis()
            );
            let peek_top = f32::from(ardia_theme::layout::PAGE_FRAME_DEFAULT);
            run.point_at_top(peek_top + PEEK_HEIGHT / 2.0, Duration::ZERO);
            run.settle();
            let hide = run.point_at_top(STRIP_PEEK_AWAY_Y, Duration::from_secs(2));
            run.settle();
            let left = run.demand().layout_nodes_last_frame;
            assert!(
                left < open,
                "strip peek hide {n}{suffix} left {left} layout nodes on screen, as many as the open peek's {open}; the peek is still drawn"
            );
            assert!(
                hide.drawn >= at_least(PEEK_CLOSE_DEBOUNCE + PEEK_OUT),
                "strip peek hide {n}{suffix} drew {} frames, fewer than its {} ms delay and slide; the open peek didn't close from there or skipped ahead",
                hide.drawn,
                (PEEK_CLOSE_DEBOUNCE + PEEK_OUT).as_millis()
            );
            for (name, frames) in [("strip peek reveal", reveal), ("strip peek hide", hide)] {
                out.push(Interaction {
                    name: format!("{name} {n}{suffix}"),
                    budget: STRIP_PEEK_SETTLES_WITHIN,
                    frames,
                });
            }
        }
    }

    pub fn measure(label: &str, dir: &Path) -> Report {
        let mut run = Run::open(dir);
        let settle = run.settle();
        let idle = run.idle();
        let steady = run.steady();
        run.settle();
        let mut interactions = Vec::new();
        for tab in run.visible_tabs(6) {
            interact(
                &mut run,
                &mut interactions,
                "tab switch".into(),
                TAB_SWITCH_SETTLES_WITHIN,
                Action::ActivateTab { tab },
            );
        }
        let auto_hide = run
            .host
            .store()
            .snapshot()
            .auto_hides_tabs(run.window.as_str());
        let tabs_on_top = run.host.store().snapshot().tab_layout(run.window.as_str())
            == ardia_state::model::TabLayout::Top;
        let profiles = run.profiles();
        if tabs_on_top {
            if auto_hide {
                peek_strip(&mut run, &mut Vec::new(), "");
                peek_strip(&mut run, &mut interactions, "");
                run.slow = SLOWED_FRAME;
                peek_strip(&mut run, &mut interactions, SLOWED);
                run.slow = Duration::ZERO;
            }
            let report = Report {
                label: label.to_owned(),
                settle,
                idle,
                steady,
                interactions,
            };
            report.print();
            return report;
        }
        swipe_through(&mut run, &mut interactions, profiles.len(), auto_hide, "");
        let edited = ardia_state::GroupId::new("g-0-0");
        if run
            .host
            .store()
            .snapshot()
            .groups
            .get(&edited)
            .is_some_and(|group| !group.collapsed)
        {
            for (name, patch) in [
                (
                    "group rename",
                    ardia_state::GroupPatch {
                        name: Some("Renamed".into()),
                        ..ardia_state::GroupPatch::default()
                    },
                ),
                (
                    "group collapse",
                    ardia_state::GroupPatch {
                        collapsed: Some(true),
                        ..ardia_state::GroupPatch::default()
                    },
                ),
                (
                    "group expand",
                    ardia_state::GroupPatch {
                        collapsed: Some(false),
                        ..ardia_state::GroupPatch::default()
                    },
                ),
            ] {
                interact(
                    &mut run,
                    &mut interactions,
                    name.into(),
                    GROUP_EDIT_SETTLES_WITHIN,
                    Action::UpdateGroup {
                        group: edited.clone(),
                        patch,
                    },
                );
            }
        }
        for n in 0..2 {
            if auto_hide {
                for (name, x) in [("sidebar reveal", 1.0), ("sidebar hide", 900.0)] {
                    let frames = run.point_at(x, 0.5, Duration::from_secs(2));
                    run.settle();
                    interactions.push(Interaction {
                        name: format!("{name} {n}"),
                        budget: SIDEBAR_TOGGLE_SETTLES_WITHIN,
                        frames,
                    });
                }
            } else {
                let window = run.window.clone();
                interact(
                    &mut run,
                    &mut interactions,
                    format!("sidebar toggle {n}"),
                    SIDEBAR_TOGGLE_SETTLES_WITHIN,
                    Action::ToggleSidebar { window },
                );
            }
        }
        run.slow = SLOWED_FRAME;
        swipe_through(
            &mut run,
            &mut interactions,
            profiles.len(),
            auto_hide,
            SLOWED,
        );
        for n in 0..2 {
            if auto_hide {
                for (name, x) in [("sidebar reveal", 1.0), ("sidebar hide", 900.0)] {
                    let frames = run.point_at(x, 0.5, Duration::from_secs(2));
                    run.settle();
                    interactions.push(Interaction {
                        name: format!("{name} {n}{SLOWED}"),
                        budget: SIDEBAR_TOGGLE_SETTLES_WITHIN,
                        frames,
                    });
                }
            } else {
                let window = run.window.clone();
                interact(
                    &mut run,
                    &mut interactions,
                    format!("sidebar toggle {n}{SLOWED}"),
                    SIDEBAR_TOGGLE_SETTLES_WITHIN,
                    Action::ToggleSidebar { window },
                );
            }
        }
        run.slow = Duration::ZERO;
        let report = Report {
            label: label.to_owned(),
            settle,
            idle,
            steady,
            interactions,
        };
        report.print();
        report
    }

    impl Report {
        fn print(&self) {
            eprintln!("scale {}:", self.label);
            eprintln!("  settle  {}", self.settle.summary());
            eprintln!(
                "  idle    {} (still wanting frames: {:?})",
                self.idle.summary(),
                self.idle.last_demand
            );
            eprintln!("  idle frame requests: {}", self.idle.top_sites());
            eprintln!("  redraw  {}", self.steady.summary());
            for interaction in &self.interactions {
                eprintln!(
                    "  {} {}, {} presented in the same turn",
                    interaction.name,
                    interaction.frames.summary(),
                    interaction.frames.same_turn_presents
                );
                eprintln!("    frame requests: {}", interaction.frames.top_sites());
            }
        }

        pub fn nodes(&self, kind: &str) -> usize {
            self.interactions
                .iter()
                .filter(|i| i.name.starts_with(kind))
                .map(|i| i.frames.max_layout_nodes)
                .max()
                .unwrap_or(0)
        }
    }

    fn fixture(shape: Shape) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("the fixture folder");
        std::fs::write(
            dir.path().join("session.json"),
            serde_json::to_vec(&session(shape)).expect("the session serializes"),
        )
        .expect("the session is written");
        dir
    }

    #[derive(serde::Serialize, serde::Deserialize)]
    struct OwnerSummary {
        steady_max_layout_nodes: usize,
        tab_switch_nodes: usize,
        profile_swipe_nodes: usize,
        sidebar_toggle_nodes: usize,
        problems: Vec<String>,
    }

    fn measure_owner(label: &str, dir: &Path) {
        let report = measure(label, dir);
        let summary = OwnerSummary {
            steady_max_layout_nodes: report.steady.max_layout_nodes,
            tab_switch_nodes: report.nodes("tab switch"),
            profile_swipe_nodes: report.nodes("profile swipe"),
            sidebar_toggle_nodes: report.nodes("sidebar toggle"),
            problems: report_problems(&[report]),
        };
        std::fs::write(
            dir.join("summary.json"),
            serde_json::to_vec(&summary).expect("the owner summary serializes"),
        )
        .expect("the owner summary is written");
    }

    fn owner_problems() -> Vec<String> {
        let exe = &std::env::current_exe().expect("the scale executable");
        let slices = [
            ("owner-sized", fixture(Shape::owner())),
            ("4x owner", fixture(Shape::owner().times(4))),
        ];
        let outputs = std::thread::scope(|scope| {
            let children = slices.each_ref().map(|(label, dir)| {
                scope.spawn(move || {
                    Command::new(exe)
                        .env("ARDIA_SCALE_OWNER_SLICE", label)
                        .env("ARDIA_SCALE_OWNER_DIR", dir.path())
                        .output()
                })
            });
            children.map(|child| child.join().expect("the owner worker"))
        });
        for output in outputs.iter().flatten() {
            eprint!("{}", String::from_utf8_lossy(&output.stderr));
        }
        let [small, large] = std::array::from_fn(|i| {
            let (label, dir) = &slices[i];
            let output = outputs[i].as_ref().expect("the owner slice starts");
            assert!(output.status.success(), "{label} failed: {}", output.status);
            serde_json::from_slice::<OwnerSummary>(
                &std::fs::read(dir.path().join("summary.json")).expect("the owner summary exists"),
            )
            .expect("the owner summary parses")
        });
        let mut problems = small.problems;
        problems.extend(large.problems);
        let grow = |what: &str, small: usize, large: usize| {
            (large > small + small / 4 + 64).then(|| {
                format!(
                    "{what}: {small} layout nodes at owner size became {large} at 4x; a frame must cost what is on screen, not the profile's size"
                )
            })
        };
        problems.extend(grow(
            "redraw",
            small.steady_max_layout_nodes,
            large.steady_max_layout_nodes,
        ));
        problems.extend(grow(
            "tab switch",
            small.tab_switch_nodes,
            large.tab_switch_nodes,
        ));
        problems.extend(grow(
            "profile swipe",
            small.profile_swipe_nodes,
            large.profile_swipe_nodes,
        ));
        problems.extend(grow(
            "sidebar toggle",
            small.sidebar_toggle_nodes,
            large.sidebar_toggle_nodes,
        ));
        problems
    }

    const SCALE_PARTS: &[&str] = &["owner", "auto-hiding-sidebar", "tabs-on-top"];

    pub fn main() {
        if let Some(dir) = std::env::var_os("ARDIA_SCALE_SESSION_DIR") {
            measure("session", Path::new(&dir));
            return;
        }
        if let Ok(label) = std::env::var("ARDIA_SCALE_OWNER_SLICE") {
            let dir = std::env::var_os("ARDIA_SCALE_OWNER_DIR").expect("the owner fixture");
            measure_owner(&label, Path::new(&dir));
            return;
        }
        let part = std::env::var("ARDIA_SCALE_PART").ok();
        let wanted = |name: &str| part.as_deref().is_none_or(|only| only == name);
        if part
            .as_deref()
            .is_some_and(|only| !SCALE_PARTS.contains(&only))
        {
            eprintln!("FAIL ARDIA_SCALE_PART={part:?} is none of {SCALE_PARTS:?}");
            std::process::exit(1);
        }
        let mut problems = Vec::new();
        if wanted("owner") {
            problems.extend(owner_problems());
        }
        let mut reports = Vec::new();
        if wanted("auto-hiding-sidebar") {
            let dir = fixture(Shape::owner().auto_hiding());
            reports.push(measure("owner-sized, auto-hiding sidebar", dir.path()));
        }
        if wanted("tabs-on-top") {
            let dir = fixture(Shape::owner().on_top());
            reports.push(measure("owner-sized, auto-hiding tabs on top", dir.path()));
        }
        problems.extend(report_problems(&reports));
        if !problems.is_empty() {
            for problem in &problems {
                eprintln!("FAIL {problem}");
            }
            std::process::exit(1);
        }
    }

    fn report_problems(reports: &[Report]) -> Vec<String> {
        let mut problems = Vec::new();
        for report in reports {
            if report.idle.drawn > 0 {
                problems.push(format!(
                    "{}: an idle window drew {} frames, requested by {}",
                    report.label,
                    report.idle.drawn,
                    report.idle.top_sites()
                ));
            }
            if report.settle.drawn >= SETTLE_FRAMES || !report.settle.went_quiet {
                problems.push(format!("{}: the window never settled", report.label));
            }
            if !report.idle.went_quiet {
                problems.push(format!(
                    "{}: an idle window still wanted a frame at the end of its watch: {:?}",
                    report.label, report.idle.last_demand
                ));
            }
            for interaction in &report.interactions {
                if !interaction.frames.went_quiet {
                    problems.push(format!(
                        "{}: {} never went quiet for {QUIET_TAIL_FRAMES} frames; something keeps asking for redraws ({})",
                        report.label,
                        interaction.name,
                        interaction.frames.top_sites()
                    ));
                }
                if interaction.name == "tab switch" && interaction.frames.same_turn_presents == 0 {
                    problems.push(format!(
                        "{}: a tab switch didn't present its page in the same run-loop turn (no Window::draw_this_turn request, or the frame it asked for drew nothing); it waited for the next display frame",
                        report.label
                    ));
                }
                let per_row = interaction.frames.drawn.max(1) as u64;
                for (what, built) in [
                    (
                        "the tab-to-group index",
                        interaction.frames.group_index_builds,
                    ),
                    (
                        "the sidebar drop tables",
                        interaction.frames.drop_table_builds,
                    ),
                ] {
                    if built > TABLE_BUILDS_PER_INTERACTION && built >= per_row {
                        problems.push(format!(
                            "{}: {} rebuilt {what} {built} times over {} frames; it is built once per state change, never per row or per frame",
                            report.label, interaction.name, interaction.frames.drawn
                        ));
                    }
                }
                if let Some(normal) = interaction.name.strip_suffix(SLOWED)
                    && let Some(paced) = report.interactions.iter().find(|i| i.name == normal)
                    && interaction.frames.drawn.abs_diff(paced.frames.drawn)
                        > SLOWED_FRAMES_DIFFER_BY
                {
                    problems.push(format!(
                        "{}: {normal} drew {} frames at the display's pace but {} when each frame took {} ms longer; motion must advance by the frame, never by wall time",
                        report.label,
                        paced.frames.drawn,
                        interaction.frames.drawn,
                        SLOWED_FRAME.as_millis()
                    ));
                }
                if interaction.frames.drawn > interaction.budget {
                    problems.push(format!(
                        "{}: {} drew {} frames before settling (at most {}); requested by {}",
                        report.label,
                        interaction.name,
                        interaction.frames.drawn,
                        interaction.budget,
                        interaction.frames.top_sites()
                    ));
                }
            }
        }
        problems
    }
}

#[cfg(target_os = "macos")]
fn main() {
    mac::main();
}

#[cfg(not(target_os = "macos"))]
fn main() {}

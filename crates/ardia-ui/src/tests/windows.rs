use std::sync::Arc;
use std::time::Duration;

use ardia_state::model::TabLayout;
use ardia_state::profiles::Profile;
use ardia_state::settings::{Appearance, SelectedTabGlowSetting, Settings};
use ardia_state::shortcuts::{Platform, ShiftLayer, Shortcut};
use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserState, PageUpdate, ProfilePatch, WindowId};
use ardia_theme::ProfileColor;
use gpui::{
    AnyWindowHandle, App, Bounds, Context, Modifiers, MouseButton, MouseDownEvent, Pixels, Point,
    TestAppContext, VisualTestContext, Window, WindowHandle, point, px,
};

use super::support::{Browser, SteppedClock, chord, default_profile};
use crate::host::{DownloadSettings, OfficialPlugin, OfficialPluginState};
use crate::host_data::{
    HostTopics, ImportBrowser, ImportBrowserProfile, ImportProgress, ImportStage, StageState,
};
use crate::import::{ImportWindowOpen, ImportWindowView, PreferredSource, Stage};
use crate::little_ardia::LittleArdiaWindowView;
use crate::mock::{HostCall, MockUiHost};
use crate::onboarding::flow::Source;
use crate::onboarding::plugins_step::Phase;
use crate::onboarding::{OnboardingWindowView, Step};
use crate::settings::panes::{
    ShortcutEntry, conflict_names, description, key_hits, shortcut_entries, shown_tab_layout,
};
use crate::settings::rows::{self, Pane};
use crate::settings::{SettingsWindowView, request_pane};
use crate::sidebar::motion_clock;
use crate::site::model::{BlockerList, BlockerStats, ContentBlockerView};
use crate::{
    OpenWindowTarget, UiHost, bind_global_keybindings, keybindings, open_import_window,
    open_little_ardia_window, open_onboarding_window, open_settings_window,
};

fn with_live_folder(cx: &mut TestAppContext) -> Browser {
    Browser::open_with(cx, |host| {
        let mut live = ardia_state::live::LiveState::default();
        live.create_folder(
            "lf".into(),
            default_profile(host).as_str(),
            ardia_state::live::LiveFolderKind::PullRequests,
            None,
            0,
        );
        host.set_live(live);
    })
}

#[gpui::test]
fn live_folders_follow_the_host_even_when_profiles_match(cx: &mut TestAppContext) {
    let first = with_live_folder(cx);
    assert!(first.bounds(cx, "live-folder-header").is_some());
    let second = Browser::open(cx);
    assert!(second.bounds(cx, "live-folder-header").is_none());
    first.redraw(cx);
    assert!(first.bounds(cx, "live-folder-header").is_some());
    first.host.stage(|staged| staged.live = None);
    first.redraw(cx);
    assert!(first.bounds(cx, "live-folder-header").is_none());
}

#[gpui::test]
fn live_folder_parts_survive_another_app_rendering_the_same_folder(cx: &mut TestAppContext) {
    let first = with_live_folder(cx);
    let mut other = cx.new_app();
    let second = with_live_folder(&mut other);
    assert!(second.bounds(&mut other, "live-folder-header").is_some());
    second.host.set_live(Default::default());
    second.redraw(&mut other);
    assert!(second.bounds(&mut other, "live-folder-header").is_none());
    other.quit();
    first.click(cx, "live-folder-header");
    assert!(first.host.calls().contains(&HostCall::Live(
        ardia_state::live::LiveCommand::SetCollapsed {
            folder: "lf".into(),
            collapsed: true
        }
    )));
    first.update(cx, |_, window, _| window.remove_window());
    cx.run_until_parked();
    let reopened = Browser::open(cx);
    assert!(reopened.bounds(cx, "live-folder-header").is_none());
}

fn open_focused_picker(host: Arc<dyn UiHost>, cx: &mut App) -> anyhow::Result<AnyWindowHandle> {
    crate::open_onboarding_picker(host, true, cx)
}

struct Win<'a, V: 'static> {
    host: Arc<MockUiHost>,
    handle: WindowHandle<V>,
    cx: &'a mut TestAppContext,
}

impl<'a, V: gpui::Render + 'static> Win<'a, V> {
    fn open_with(
        cx: &'a mut TestAppContext,
        prepare: impl FnOnce(&MockUiHost),
        open: impl FnOnce(Arc<dyn UiHost>, &mut App) -> anyhow::Result<AnyWindowHandle>,
    ) -> Self {
        for w in cx.update(|cx| cx.windows()) {
            let _ = w.update(cx, |_, w, _| w.remove_window());
        }
        cx.run_until_parked();
        cx.update(bind_global_keybindings);
        let host = MockUiHost::fresh();
        host.open_window(WindowKind::Main, Some("https://example.com"))
            .expect("main");
        prepare(&host);
        let shared: Arc<dyn UiHost> = host.clone();
        let raw = cx.update(|cx| open(shared, cx)).expect("window opens");
        let handle = raw.downcast::<V>().expect("expected view");
        cx.run_until_parked();
        Self { host, handle, cx }
    }

    fn state(&self) -> Arc<BrowserState> {
        self.host.store().snapshot()
    }

    fn cfg(&self) -> Arc<Settings> {
        self.state().settings.clone()
    }

    fn bounds(&mut self, sel: &'static str) -> Option<Bounds<Pixels>> {
        let mut v = VisualTestContext::from_window(self.handle.into(), self.cx);
        v.run_until_parked();
        v.debug_bounds(sel)
    }

    fn has(&mut self, sel: &'static str) -> bool {
        self.bounds(sel).is_some()
    }

    fn click_at(&mut self, at: Point<Pixels>) {
        let mut v = VisualTestContext::from_window(self.handle.into(), self.cx);
        v.simulate_click(at, Modifiers::none());
        v.run_until_parked();
    }

    fn click(&mut self, sel: &'static str) {
        let at = self.bounds(sel).unwrap_or_else(|| panic!("{sel}")).center();
        self.click_at(at);
    }

    fn clicks(&mut self, sels: &[&'static str]) {
        for &sel in sels {
            self.click(sel);
        }
    }

    fn keys(&mut self, keys: &str) {
        let k = super::support::chord_on(self.cx.read(crate::platform::current), keys);
        self.cx.simulate_keystrokes(self.handle.into(), &k);
        self.cx.run_until_parked();
    }

    fn typed(&mut self, text: &str) {
        self.cx.simulate_input(self.handle.into(), text);
        self.cx.run_until_parked();
    }

    fn replace_field(&mut self, sel: &'static str, text: &str) {
        self.click(sel);
        self.keys("cmd-a");
        self.typed(text);
    }

    fn dispatch(&mut self, action: Action) {
        self.host.dispatch(action);
        self.cx.run_until_parked();
    }

    fn app_update<R>(&mut self, f: impl FnOnce(&mut App) -> R) -> R {
        let out = self.cx.update(f);
        self.cx.run_until_parked();
        out
    }

    fn has_call(&self, call: &HostCall) -> bool {
        self.host.calls().contains(call)
    }

    fn map_calls<T>(&self, f: impl FnMut(HostCall) -> Option<T>) -> Vec<T> {
        self.host.take_calls().into_iter().filter_map(f).collect()
    }

    fn read_cx<R>(&self, f: impl FnOnce(&V, &App) -> R) -> R {
        self.handle.read_with(&*self.cx, f).expect("open")
    }

    fn read<R>(&self, f: impl FnOnce(&V) -> R) -> R {
        self.read_cx(|v, _| f(v))
    }

    fn update<R>(&mut self, f: impl FnOnce(&mut V, &mut Window, &mut Context<V>) -> R) -> R {
        self.handle.update(self.cx, f).expect("open")
    }
}

impl<'a> Win<'a, SettingsWindowView> {
    fn settings(cx: &'a mut TestAppContext) -> Self {
        Self::open_with(cx, |_| {}, open_settings_window)
    }

    fn settings_on(cx: &'a mut TestAppContext, sel: &'static str) -> Self {
        let mut s = Self::settings(cx);
        s.click(sel);
        s
    }

    fn settings_search(cx: &'a mut TestAppContext, query: &str) -> Self {
        let mut s = Self::settings_on(cx, "settings-search");
        s.typed(query);
        s
    }

    fn pane(&self) -> Pane {
        self.read(SettingsWindowView::pane)
    }

    fn reveal(&mut self, id: &'static str) {
        self.update(|v, _, cx| v.reveal(id, cx));
    }

    fn bind(&mut self, id: &str, glyphs: &str) {
        let act = Action::SetShortcut {
            id: id.into(),
            shortcut: Shortcut::parse_glyphs(glyphs),
        };
        self.host.store().dispatch(act).expect("bound");
        self.cx.run_until_parked();
    }

    fn shift_layer(&mut self, layer: ShiftLayer) {
        self.app_update(|cx| keybindings::set_shift_layer(layer, cx));
    }

    fn shortcut(&self, id: &str) -> Option<ShortcutEntry> {
        self.read(|v| shortcut_entries(v).into_iter().find(|e| e.id == id))
    }

    fn primary_shortcut(&self, id: &str) -> Option<Shortcut> {
        let map = self.state().shortcut_map(Platform::current());
        map.primary(id).copied()
    }

    fn first_profile(&self) -> Arc<Profile> {
        let s = self.state();
        s.profile(s.profile_order[0].as_str()).expect("p").clone()
    }

    fn profile_field(&self) -> String {
        self.read_cx(|v, cx| v.profile_name.read(cx).text().to_owned())
    }

    fn rename_externally(&mut self, name: &str) {
        let profile = self.state().profile_order[0].clone();
        let patch = ProfilePatch {
            name: Some(name.into()),
            ..Default::default()
        };
        self.dispatch(Action::UpdateProfile { profile, patch });
    }

    fn type_profile_name(&mut self, name: &str) {
        self.click("settings-pane:Profiles");
        self.replace_field("profile-name", name);
    }
}

impl<'a> Win<'a, OnboardingWindowView> {
    fn onboarding(cx: &'a mut TestAppContext, prepare: impl FnOnce(&MockUiHost)) -> Self {
        Self::open_with(cx, prepare, open_onboarding_window)
    }

    fn settle(&mut self) {
        let mut v = VisualTestContext::from_window(self.handle.into(), self.cx);
        v.run_until_parked();
        for (ticks, step) in [(4, Duration::from_millis(16)), (2, Duration::from_secs(2))] {
            for _ in 0..ticks {
                motion_clock::advance(step);
                v.update(|w, _| w.refresh());
                v.run_until_parked();
            }
        }
    }
}

fn open_little<'a>(
    cx: &'a mut TestAppContext,
    prepare: impl FnOnce(&MockUiHost),
) -> (Win<'a, LittleArdiaWindowView>, WindowId) {
    let win = Win::open_with(
        cx,
        |h| {
            prepare(h);
            let url = Some("https://news.example");
            h.open_window(WindowKind::LittleArdia, url).expect("little");
        },
        |shared, cx| {
            let window_id = shared.store().snapshot().window_order[1].clone();
            let target = OpenWindowTarget {
                window_id,
                ..Default::default()
            };
            open_little_ardia_window(shared, target, cx)
        },
    );
    let id = win.state().window_order[1].clone();
    (win, id)
}

fn norwegian() -> ShiftLayer {
    ShiftLayer::from_keys([('7', '/'), ('0', '='), ('+', '?')])
}

fn import_run(id: u64, source: &str, finished: bool) -> ImportProgress {
    let mut p = ImportProgress::new(id, source, vec![ImportStage::new("bookmarks", "Bookmarks")]);
    if finished {
        p.stages[0].state = StageState::Done;
        p.finished = true;
    }
    p
}

fn import_browser(id: &str, name: &str, profiles: &[(&str, bool)]) -> ImportBrowser {
    let profile = |&(p, is_default): &(&str, bool)| ImportBrowserProfile {
        id: p.into(),
        name: p.into(),
        path: format!("/browsers/{p}"),
        is_default,
        ..Default::default()
    };
    ImportBrowser {
        id: id.into(),
        name: name.into(),
        profiles: profiles.iter().map(profile).collect(),
        kinds: vec!["bookmarks".into()],
        ..Default::default()
    }
}

fn official_cli(blurb: &str, version: Option<&str>) -> Vec<OfficialPlugin> {
    vec![OfficialPlugin {
        name: "cli".into(),
        title: "Command Line".into(),
        blurb: blurb.into(),
        icon: "terminal.fill".into(),
        state: OfficialPluginState::Available,
        version: version.map(str::to_owned),
        update: None,
        example: None,
    }]
}

fn visit_for_history_test(host: &MockUiHost) {
    let profile = host.store().snapshot().profile_order[0].clone();
    for _ in 0..3 {
        host.store()
            .dispatch(Action::RecordVisit {
                profile: profile.clone(),
                url: "https://github.com/".into(),
                title: "GitHub".into(),
                favicon: None,
            })
            .unwrap();
    }
}

fn clear_while_open<V: gpui::Render + 'static>(win: &mut Win<'_, V>) {
    let profile = win.state().profile_order[0].clone();
    let history = Arc::downgrade(win.state().history_of(&profile).unwrap());
    win.dispatch(Action::ClearHistory {
        profile: profile.clone(),
        since: None,
        until: i64::MAX,
    });
    assert!(win.state().history_of(&profile).unwrap().is_empty());
    assert_eq!(history.strong_count(), 0);
}

#[gpui::test]
fn settings_releases_cleared_history(cx: &mut TestAppContext) {
    let mut win =
        Win::<SettingsWindowView>::open_with(cx, visit_for_history_test, open_settings_window);
    let profile = win.state().profile_order[0].clone();
    let stats = |view: &SettingsWindowView| crate::settings::panes::profile_stats(view, &profile);
    assert!(win.read(stats).starts_with("1 page in history"));
    clear_while_open(&mut win);
    assert!(win.read(stats).starts_with("0 pages in history"));
}

#[gpui::test]
fn import_releases_cleared_history(cx: &mut TestAppContext) {
    let mut win =
        Win::<ImportWindowView>::open_with(cx, visit_for_history_test, open_import_window);
    clear_while_open(&mut win);
}

#[gpui::test]
fn onboarding_releases_cleared_history(cx: &mut TestAppContext) {
    let mut win = Win::onboarding(cx, visit_for_history_test);
    assert_eq!(win.read(OnboardingWindowView::chosen_pins), ["github"]);
    clear_while_open(&mut win);
    assert!(win.read(OnboardingWindowView::chosen_pins).is_empty());
}

#[gpui::test]
fn onboarding_pin_suggestions_follow_history_while_visible(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let mut win = Win::onboarding(cx, |_| {});
    win.update(|view, window, cx| {
        window.activate_a11y_for_tests();
        view.flow.go_to(Step::Pins, 0);
        cx.notify();
    });
    win.settle();
    let check = |win: &mut Win<'_, OnboardingWindowView>, selected: bool| {
        let tree = win.update(|_, window, _| window.a11y_tree_for_tests().unwrap());
        let github = tree.nodes.iter().find(|(_, n)| n.label() == Some("GitHub"));
        assert_eq!(github.and_then(|(_, n)| n.toggled()), Some(selected.into()));
        let button = if selected { "Pin 1 Tab" } else { "Continue" };
        assert!(tree.nodes.iter().any(|(_, n)| n.label() == Some(button)));
    };
    check(&mut win, false);
    visit_for_history_test(&win.host);
    win.cx.run_until_parked();
    check(&mut win, true);
    clear_while_open(&mut win);
    check(&mut win, false);
}

#[gpui::test]
fn settings_reset_requires_consent_and_clears_keyboard_and_mouse_together(cx: &mut TestAppContext) {
    let mut s = Win::settings_on(cx, "settings-pane:Shortcuts");
    s.bind("newTab", "⌘⇧9");
    s.dispatch(Action::UpdateSettings {
        patch: ardia_state::settings::SettingsPatch::new().set(
            "mouseShortcuts",
            serde_json::json!({"downloads":["mouse:middle"]}),
        ),
        from_sync: false,
    });
    let before = s.cfg();
    assert!(!before.shortcuts.is_empty() && !before.mouse_shortcuts.is_empty());
    s.host.set_confirm_answer(false);
    s.click("shortcuts-reset-all");
    assert_eq!(s.cfg().shortcuts, before.shortcuts);
    assert_eq!(s.cfg().mouse_shortcuts, before.mouse_shortcuts);
    s.host.set_confirm_answer(true);
    s.click("shortcuts-reset-all");
    assert!(s.cfg().shortcuts.is_empty() && s.cfg().mouse_shortcuts.is_empty());
}

#[gpui::test]
fn settings_invalid_address_keeps_the_last_valid_page(cx: &mut TestAppContext) {
    let mut s = Win::settings_on(cx, "settings-pane:Tabs");
    s.reveal("tabs.newTabUrl");
    s.replace_field("new-tab-url", "example.org");
    s.keys("enter");
    assert_eq!(s.cfg().new_tab_url, "example.org");
    s.replace_field("new-tab-url", "javascript:alert(1)");
    s.keys("enter");
    let row = crate::settings::rows::find("tabs.newTabUrl").unwrap();
    assert!(
        s.read(|v| crate::settings::panes::description(v, row))
            .is_some()
    );
    s.click("settings-pane:General");
    assert_eq!(s.cfg().new_tab_url, "example.org");
}

#[gpui::test]
fn settings_shortcuts_detect_mouse_conflicts_regardless_of_modifier_order(cx: &mut TestAppContext) {
    let mut s = Win::settings_on(cx, "settings-pane:Shortcuts");
    s.host
        .store()
        .dispatch(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set(
                "mouseShortcuts",
                serde_json::json!({
                    "downloads":["mouse:middle", "shift", "command"],
                    "searchTabs":["mouse:middle", "command", "shift"],
                    "newTab":["mouse:middle", "shift"]
                }),
            ),
            from_sync: false,
        })
        .unwrap();
    s.cx.run_until_parked();
    let downloads = s.shortcut("downloads").unwrap();
    let search = s.shortcut("searchTabs").unwrap();
    assert_eq!(downloads.conflicts, [(search.id, search.title)]);
    assert_eq!(search.conflicts, [(downloads.id, downloads.title)]);
    assert!(s.shortcut("newTab").unwrap().conflicts.is_empty());
    s.update(|view, window, cx| {
        view.shortcut_filter = crate::settings::panes::ShortcutFilter::Conflicts;
        view.handle(
            crate::msg::Msg::command("settings:revealKeys:⌘T"),
            window,
            cx,
        );
        assert_eq!(
            view.shortcut_filter,
            crate::settings::panes::ShortcutFilter::All
        );
    });
}

#[gpui::test]
fn shortcuts_list_and_conflicts_follow_the_active_keyboard_layout(cx: &mut TestAppContext) {
    let mut s = Win::settings_on(cx, "settings-pane:Shortcuts");
    let listed = |s: &mut Win<'_, SettingsWindowView>, q: &str, id: &str| {
        s.update(|v, _, _| v.shortcut_query = q.into());
        s.shortcut(id).is_some()
    };
    s.shift_layer(ShiftLayer::us());
    s.bind("downloads", "⌘{");
    assert!(listed(&mut s, "⇧⌘[", "downloads"));
    s.bind("downloads", "⌘/");
    assert!(!listed(&mut s, "⇧⌘7", "downloads"));
    s.shift_layer(norwegian());
    assert!(listed(&mut s, "⇧⌘7", "downloads") && !listed(&mut s, "⇧⌘8", "downloads"));

    let mut s = Win::settings(cx);
    let keys = [('+', '*'), ('0', '='), ('7', '/'), ('ß', '?')];
    s.shift_layer(ShiftLayer::from_keys(keys));
    s.bind("bookmarkPage", "⇧⌘=");
    let has_hit = |s: &mut Win<'_, SettingsWindowView>, q: &str, id: &str| {
        s.update(|v, _, _| {
            v.query = q.into();
            key_hits(v).iter().any(|h| h.id == id)
        })
    };
    assert!(has_hit(&mut s, "⌘+", "zoomIn") && has_hit(&mut s, "⇧⌘=", "bookmarkPage"));

    let mut s = Win::settings_on(cx, "settings-pane:Shortcuts");
    let entry = |s: &Win<'_, SettingsWindowView>, id: &str| s.shortcut(id).expect("listed");
    s.shift_layer(ShiftLayer::us());
    s.bind("downloads", "⌘{");
    s.bind("searchTabs", "⇧⌘[");
    let named = |s: &Win<'_, SettingsWindowView>, id: &str| {
        let found = entry(s, id);
        (found.id, found.title)
    };
    let (search_tabs, downloads) = (named(&s, "searchTabs"), named(&s, "downloads"));
    assert_eq!(
        entry(&s, "downloads").conflicts,
        std::slice::from_ref(&search_tabs)
    );
    assert_eq!(entry(&s, "searchTabs").conflicts, [downloads]);
    s.bind("downloads", "⌘/");
    s.bind("searchTabs", "⇧⌘7");
    assert!(entry(&s, "downloads").conflicts.is_empty());
    s.shift_layer(norwegian());
    assert_eq!(entry(&s, "downloads").conflicts, [search_tabs]);
}

#[gpui::test]
fn shortcut_conflict_notes_keep_profile_names_verbatim_in_simplified_chinese(
    cx: &mut TestAppContext,
) {
    let mut s = Win::settings_on(cx, "settings-pane:Shortcuts");
    s.rename_externally("Default");
    let profile_row = format!("switchProfile:{}", s.state().profile_order[0]);
    s.bind("downloads", "⌃⌥⌘J");
    s.bind(&profile_row, "⌃⌥⌘J");
    let note = |s: &Win<'_, SettingsWindowView>, id: &str| {
        let entry = s.shortcut(id).expect("listed");
        crate::i18n::with_locale(crate::i18n::Locale::SimplifiedChinese, || {
            conflict_names(&entry.conflicts)
        })
    };
    assert_eq!(note(&s, "downloads"), "Default");
    assert_eq!(note(&s, &profile_row), "下载");
}

#[gpui::test]
fn settings_panes_controls_popups_and_history_work_end_to_end(cx: &mut TestAppContext) {
    let mut s = Win::settings(cx);
    assert_eq!(s.pane(), Pane::General);
    s.click("settings-pane:Appearance");
    assert!(s.pane() == Pane::Appearance && s.cfg().element_outlines);
    s.click("toggle:elementOutlines");
    assert!(!s.cfg().element_outlines && !s.cfg().borderless_mode);
    s.reveal("appearance.pageFrame");
    let slider = s.bounds("slider:pageFrame").expect("slider");
    s.click_at(point(slider.left() + px(8.), slider.center().y));
    assert!(s.cfg().borderless_mode);
    s.reveal("appearance.theme");
    s.click("card:appearance.theme:dark");
    assert_eq!(s.cfg().appearance, Appearance::Dark);
    s.click("settings-pane:Profiles");
    s.reveal("profiles.themeColor");
    s.click("preset:green");
    assert_eq!(s.first_profile().color.preset(), ProfileColor::Green);

    let mut s = Win::settings(cx);
    assert!(!s.read(SettingsWindowView::can_go_back));
    let scroll_to = |s: &mut Win<'_, SettingsWindowView>, y: f32| {
        s.update(|v, w, _| {
            v.scroll.set_offset(point(px(0.), px(-y)));
            w.refresh();
        });
        s.cx.run_until_parked();
    };
    let offset = |s: &Win<'_, SettingsWindowView>| s.read(|v| v.scroll.offset().y);
    s.click("settings-pane:Tabs");
    scroll_to(&mut s, 240.);
    let tabs_y = offset(&s);
    assert!(tabs_y < px(0.));
    s.click("settings-pane:Advanced");
    assert_eq!(offset(&s), px(0.));
    scroll_to(&mut s, 120.);
    let adv_y = offset(&s);
    s.click("settings-back");
    assert_eq!((s.pane(), offset(&s)), (Pane::Tabs, tabs_y));
    s.click("settings-back");
    assert_eq!(s.pane(), Pane::General);
    s.click("settings-forward");
    assert_eq!(s.pane(), Pane::Tabs);
    s.click("settings-forward");
    assert_eq!((s.pane(), offset(&s)), (Pane::Advanced, adv_y));
    s.clicks(&["settings-back", "settings-pane:Shortcuts"]);
    assert!(!s.read(SettingsWindowView::can_go_forward));
}

#[gpui::test]
fn tab_layout_shows_the_front_window_and_private_window_drives_previews(cx: &mut TestAppContext) {
    let set_layout = |s: &mut Win<'_, SettingsWindowView>, w: WindowId, layout| {
        let act = Action::SetTabLayout {
            window: Some(w),
            layout,
        };
        s.dispatch(act);
    };
    let mut s = Win::settings(cx);
    let front = s.state().main_window_for(None).cloned().expect("main");
    set_layout(&mut s, front.clone(), TabLayout::Top);
    s.reveal("tabs.layout");
    assert_eq!(s.read(|v| shown_tab_layout(v.state())), TabLayout::Top);
    for (card, exp) in [
        ("card:tabs.layout:sidebar", TabLayout::Sidebar),
        ("card:tabs.layout:top", TabLayout::Top),
    ] {
        s.click(card);
        let st = s.state();
        let pair = (st.settings.tab_layout, st.tab_layout(front.as_str()));
        assert_eq!(pair, (exp, exp));
    }

    let mut s = Win::settings(cx);
    let priv_win = s.host.open_window(WindowKind::Incognito, None).expect("p");
    set_layout(&mut s, priv_win.clone(), TabLayout::Top);
    s.dispatch(Action::FocusWindow { window: priv_win });
    assert_eq!(s.cfg().tab_layout, TabLayout::Sidebar);
    let (shown, side_row, hide_tabs, buttons) = s.read(|v| {
        let f = |id| rows::find(id).expect("row");
        (
            shown_tab_layout(v.state()),
            f("tabs.sidebarSide").shown_in(&v.state().settings, &v.system),
            description(v, f("tabs.autoHideTabs")),
            description(v, f("tabs.buttons")),
        )
    });
    assert_eq!((shown, side_row), (TabLayout::Top, false));
    assert!(
        hide_tabs
            .as_deref()
            .is_some_and(|text| text.contains("top edge"))
    );
    assert_eq!(buttons.as_deref(), Some("Hide Tabs in the toolbar."));
    s.reveal("tabs.buttons");
    assert!(s.has("check:showSidebarButton"));
    assert!(!s.has("check:showClearButton"));
}

#[gpui::test]
fn settings_popups_pick_values_and_use_native_menus_when_available(cx: &mut TestAppContext) {
    let mut s = Win::settings(cx);
    s.reveal("tabs.sleepingTabs");
    assert!(!s.has("popup-menu:tabs.sleepingTabs"));
    s.click("popup:tabs.sleepingTabs");
    let item = s.bounds("popup-menu:tabs.sleepingTabs").expect("menu");
    s.click_at(point(item.center().x, item.bottom() - px(14.)));
    let cfg = s.cfg();
    assert!(cfg.fade_unloaded_tabs && !cfg.strike_sleeping_tabs);
    assert_eq!(crate::settings::panes::sleeping_look(&cfg), "fade");
    assert!(!s.has("popup-menu:tabs.sleepingTabs"));
    s.reveal("tabs.buttons");
    s.click("check:showClearButton");
    assert!(!s.cfg().show_clear_button);

    let mut s = Win::settings(cx);
    s.reveal("appearance.selectedTabGlow");
    s.host.take_calls();
    s.host.set_menu_pick(Some(Some("soft".into())));
    s.click("popup:appearance.selectedTabGlow");
    assert!(!s.has("popup-menu:appearance.selectedTabGlow"));
    let menus = s.map_calls(|c| match c {
        HostCall::ShowMenu(it) => Some(it),
        _ => None,
    });
    assert_eq!(menus.len(), 1);
    let got: Vec<_> = menus[0]
        .iter()
        .map(|i| (i.id.as_str(), i.title.as_str(), i.checked))
        .collect();
    let exp = [
        ("full", "Full", true),
        ("soft", "Soft", false),
        ("off", "Off", false),
    ];
    assert_eq!(got, exp);
    for _ in 0..2 {
        assert_eq!(s.cfg().selected_tab_glow, SelectedTabGlowSetting::Soft);
        s.host.set_menu_pick(Some(Some("soft".into())));
        s.click("popup:appearance.selectedTabGlow");
    }
}

#[gpui::test]
fn compact_new_tab_is_configurable_entirely_from_appearance(cx: &mut TestAppContext) {
    let mut settings = Win::settings_on(cx, "settings-pane:Appearance");
    settings.reveal("appearance.newTabOpens");
    assert!(
        settings
            .bounds("card:appearance.newTabCommandBar:compact")
            .is_none()
    );
    assert!(settings.bounds("toggle:commandBarShowPinned").is_none());
    settings.host.set_menu_pick(Some(Some("commandBar".into())));
    settings.click("popup:appearance.newTabOpens");
    assert_eq!(
        settings.cfg().new_tab_opens(),
        ardia_state::settings::NewTabOpens::CommandBar
    );
    assert!(
        settings
            .bounds("card:appearance.newTabCommandBar:compact")
            .is_some()
    );
    assert!(settings.bounds("toggle:commandBarShowPinned").is_none());
    settings.reveal("appearance.newTabCommandBar");
    let compact_picture = settings
        .bounds("card:appearance.newTabCommandBar:compact:picture")
        .expect("Compact picture");
    let expanded_picture = settings
        .bounds("card:appearance.newTabCommandBar:expanded:picture")
        .expect("Expanded picture");
    let compact_panel = settings
        .bounds("compact-preview-panel")
        .expect("Compact illustration");
    assert_eq!(compact_picture.size.height, expanded_picture.size.height);
    assert!((compact_panel.center().x - compact_picture.center().x).abs() <= px(0.5));
    assert!((compact_panel.center().y - compact_picture.center().y).abs() <= px(0.5));
    settings.click("card:appearance.newTabCommandBar:compact");
    assert_eq!(
        settings.cfg().new_tab_command_bar,
        ardia_state::settings::NewTabCommandBar::Compact,
    );
    assert!(settings.bounds("toggle:commandBarShowPinned").is_some());
    settings.reveal("appearance.commandBarShowPinned");
    settings.click("toggle:commandBarShowPinned");
    assert_eq!(settings.cfg().command_bar_show_pinned, Some(true));
    settings.click("toggle:commandBarShowPinned");
    assert_eq!(settings.cfg().command_bar_show_pinned, Some(false));

    settings.click("card:appearance.newTabCommandBar:expanded");
    assert_eq!(settings.cfg().command_bar_show_pinned, None);
    assert!(settings.cfg().command_bar_shows_pinned());
    assert!(settings.bounds("toggle:commandBarShowPinned").is_none());
    settings.click("card:appearance.newTabCommandBar:compact");
    settings.host.set_menu_pick(Some(Some("page".into())));
    settings.click("popup:appearance.newTabOpens");
    assert!(
        settings
            .bounds("card:appearance.newTabCommandBar:compact")
            .is_none()
    );
    assert!(settings.bounds("toggle:commandBarShowPinned").is_none());
}

#[gpui::test]
fn sidebar_text_size_slider_keys_and_menu_resize_the_sidebar_live(cx: &mut TestAppContext) {
    use ardia_theme::SidebarTextSize;
    use ardia_theme::layout::sidebar;
    let shown = |s: &mut Win<'_, SettingsWindowView>| {
        let size = s.cfg().sidebar_text_size;
        let saved = s.cfg().get("sidebarTextSize");
        (size.pt(), saved, sidebar::row_height())
    };
    let mut s = Win::settings_on(cx, "settings-pane:Appearance");
    s.reveal("appearance.sidebarTextSize");
    assert_eq!(shown(&mut s), (13, Some("default".into()), 34.0));
    assert!(!s.has("sidebar-text-size-reset"));

    let slider = s.bounds("slider:sidebarTextSize").expect("slider");
    s.click_at(point(slider.right() - px(8.), slider.center().y));
    assert_eq!(shown(&mut s), (20, Some(20.into()), 52.0));
    let slider = s.bounds("slider:sidebarTextSize").expect("slider");
    s.click_at(point(slider.left() + px(8.), slider.center().y));
    assert_eq!(shown(&mut s), (11, Some(11.into()), 29.0));
    assert!(s.has("sidebar-text-size-reset"));

    let ring_on_slider = |s: &mut Win<'_, SettingsWindowView>| {
        let slider = s.bounds("slider:sidebarTextSize").expect("slider");
        s.bounds("focus-ring").is_some_and(|ring| {
            (ring.center().y - slider.center().y).abs() < px(2.)
                && ring.left() <= slider.center().x
                && slider.center().x <= ring.right()
        })
    };
    let mut tabs = 0;
    while !ring_on_slider(&mut s) {
        assert!(tabs < 400, "Tab never reaches the sidebar text size slider");
        s.keys("tab");
        tabs += 1;
    }
    for (key, points) in [("right", 12), ("right", 13), ("right", 14), ("left", 13)] {
        s.keys(key);
        assert_eq!(s.cfg().sidebar_text_size.pt(), points, "{key}");
    }
    assert_eq!(shown(&mut s), (13, Some("default".into()), 34.0));
    s.keys("end");
    assert_eq!(shown(&mut s), (20, Some(20.into()), 52.0));
    s.keys("home");
    assert_eq!(s.cfg().sidebar_text_size.pt(), 11);

    s.host.take_calls();
    s.host.set_menu_pick(Some(Some("15".into())));
    s.click("popup:appearance.sidebarTextSize");
    let menus = s.map_calls(|c| match c {
        HostCall::ShowMenu(it) => Some(it),
        _ => None,
    });
    let listed: Vec<_> = menus[0]
        .iter()
        .map(|i| (i.id.as_str(), i.title.as_str(), i.checked))
        .collect();
    assert_eq!(
        listed,
        [
            ("11", "11 pt", true),
            ("12", "12 pt", false),
            ("13", "Default", false),
            ("14", "14 pt", false),
            ("15", "Large", false),
            ("16", "16 pt", false),
            ("17", "Larger", false),
            ("18", "18 pt", false),
            ("19", "19 pt", false),
            ("20", "20 pt", false),
        ]
    );
    assert_eq!(shown(&mut s), (15, Some("large".into()), 39.0));
    s.click("sidebar-text-size-reset");
    assert_eq!(shown(&mut s), (13, Some("default".into()), 34.0));
    assert_eq!(s.cfg().sidebar_text_size, SidebarTextSize::DEFAULT);
    assert!(!s.has("sidebar-text-size-reset"));
}

#[gpui::test]
fn dragging_the_sidebar_text_size_slider_keeps_it_under_the_pointer(cx: &mut TestAppContext) {
    let mut s = Win::settings_on(cx, "settings-pane:Appearance");
    s.reveal("appearance.sidebarTextSize");
    let resting = s.bounds("slider:sidebarTextSize").expect("slider");
    let track_left = resting.left() + px(7.);
    let track_width = resting.size.width - px(14.);
    let at = |points: u8| {
        let fraction = f32::from(points - 11) / 9.0;
        point(track_left + track_width * fraction, resting.center().y)
    };
    let mut v = VisualTestContext::from_window(s.handle.into(), s.cx);
    v.simulate_mouse_down(at(13), MouseButton::Left, Modifiers::none());
    v.simulate_mouse_move(
        at(13) + point(px(3.), px(0.)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    v.run_until_parked();
    let mut seen = Vec::new();
    for points in (13..=20).chain((11..=19).rev()) {
        for _ in 0..3 {
            v.simulate_mouse_move(at(points), Some(MouseButton::Left), Modifiers::none());
            v.run_until_parked();
            let shown = s.host.store().snapshot().settings.sidebar_text_size.pt();
            let slider = v.debug_bounds("slider:sidebarTextSize").expect("slider");
            seen.push((points, shown, slider == resting));
        }
    }
    v.simulate_mouse_up(at(11), MouseButton::Left, Modifiers::none());
    v.run_until_parked();
    let wanted: Vec<_> = seen
        .iter()
        .map(|&(points, _, _)| (points, points, true))
        .collect();
    assert_eq!(seen, wanted);
}

struct DrawnAs;

impl DrawnAs {
    fn on(platform: Platform) -> DrawnAs {
        crate::window::caption_buttons::draw_as(Some(platform));
        DrawnAs
    }
}

impl Drop for DrawnAs {
    fn drop(&mut self) {
        crate::window::caption_buttons::draw_as(None);
    }
}

#[gpui::test]
fn linux_settings_choose_native_buttons_traffic_lights_or_none(cx: &mut TestAppContext) {
    use ardia_state::settings::WindowButtons;
    let _linux = DrawnAs::on(Platform::Linux);
    let mut s = Win::settings(cx);
    s.reveal("appearance.windowButtons");
    assert!(s.has("popup:appearance.windowButtons"));
    for (pick, expected) in [
        ("trafficLights", WindowButtons::TrafficLights),
        ("hidden", WindowButtons::Hidden),
        ("native", WindowButtons::Native),
    ] {
        s.host.take_calls();
        s.host.set_menu_pick(Some(Some(pick.into())));
        s.click("popup:appearance.windowButtons");
        let menus = s.map_calls(|c| match c {
            HostCall::ShowMenu(it) => Some(it),
            _ => None,
        });
        let offered: Vec<_> = menus[0]
            .iter()
            .map(|i| (i.id.as_str(), i.title.as_str()))
            .collect();
        assert_eq!(
            offered,
            [
                ("native", "Native"),
                ("trafficLights", "Traffic lights"),
                ("hidden", "From the desktop"),
            ]
        );
        assert_eq!(s.cfg().window_buttons, expected, "{pick}");
    }
    let row = rows::find("appearance.windowButtons").expect("the row");
    let settings = Settings::default();
    for platform in [Platform::Mac, Platform::Windows] {
        let _drawn = DrawnAs::on(platform);
        assert!(
            !row.shown_in(&settings, &rows::System::default()),
            "{platform:?} has no window buttons choice"
        );
    }
}

#[gpui::test]
fn the_custom_clean_up_sheet_checks_and_saves_its_time(cx: &mut TestAppContext) {
    let mut s = Win::settings(cx);
    s.update(|v, w, cx| v.open_clean_up_sheet(w, cx));
    s.cx.run_until_parked();
    assert_eq!(
        s.bounds("clean-up-amount")
            .expect("amount field")
            .size
            .height,
        s.bounds("clean-up-save").expect("save button").size.height
    );
    s.replace_field("clean-up-amount", "0");
    let typed = s.read_cx(|v, cx| (v.sheet_amount.read(cx).text().to_owned(), v.clean_up_sheet));
    assert_eq!(typed, ("0".to_owned(), Some(("days", false))));
    s.click("clean-up-save");
    assert_eq!(s.read(|v| v.clean_up_sheet), Some(("days", true)));
    assert!(s.has("clean-up-invalid") && s.cfg().clean_up_inactive_tabs_after_minutes.is_none());
    s.replace_field("clean-up-amount", "3");
    s.click("clean-up-save");
    let mins = s.cfg().clean_up_inactive_tabs_after_minutes;
    assert_eq!(mins, Some(3.0 * 1440.0));
    assert!(!s.has("clean-up-save"));
}

#[gpui::test]
fn the_profile_name_field_saves_on_enter_blur_close_and_trims_padding(cx: &mut TestAppContext) {
    let mut s = Win::settings_on(cx, "settings-pane:Profiles");
    assert_eq!(s.profile_field(), s.first_profile().name);
    s.replace_field("profile-name", "Work");
    s.keys("enter");
    assert_eq!(s.first_profile().name, "Work");

    let mut s = Win::settings(cx);
    s.update(|_, w, _| w.activate_window());
    s.type_profile_name("Work");
    s.update(|v, w, cx| {
        w.focus(&v.focus, cx);
        cx.notify();
    });
    s.cx.run_until_parked();
    assert_eq!(s.first_profile().name, "Work");

    let mut s = Win::settings(cx);
    s.type_profile_name("Home");
    s.update(|_, w, _| w.remove_window());
    s.cx.run_until_parked();
    assert_eq!(s.first_profile().name, "Home");

    let mut s = Win::settings(cx);
    s.type_profile_name("  Work  ");
    s.keys("enter");
    assert_eq!(s.first_profile().name, "Work");
    assert_eq!(s.profile_field(), "Work");
    s.rename_externally("Renamed Elsewhere");
    assert_eq!(s.profile_field(), "Renamed Elsewhere");
}

#[gpui::test]
fn settings_profile_contrast_and_download_policy_behave_correctly(cx: &mut TestAppContext) {
    let mut s = Win::settings_on(cx, "settings-pane:Profiles");
    s.rename_externally("Renamed Elsewhere");
    s.click("profile-name");
    s.keys("enter");
    assert_eq!(s.first_profile().name, "Renamed Elsewhere");
    assert_eq!(s.profile_field(), "Renamed Elsewhere");

    let mut s = Win::settings(cx);
    assert!(!s.read(|v| v.look.high_contrast));
    for enabled in [true, false] {
        s.app_update(|cx| {
            crate::look::DisplayOptions {
                increase_contrast: enabled,
                reduce_transparency: false,
            }
            .apply(cx)
        });
        assert_eq!(s.read(|v| v.look.high_contrast), enabled);
    }

    let mut s = Win::settings(cx);
    s.reveal("general.askWhereToSave");
    for (managed, expected) in [(None, 0), (Some(true), 0), (Some(false), 1)] {
        if let Some(managed) = managed {
            let dl = DownloadSettings {
                folder: "/tmp/downloads".into(),
                ask_where_to_save: false,
                managed,
            };
            s.host.set_downloads(Some(dl));
            s.host.signal().emit(HostTopics::SYNC);
        }
        s.click("toggle:askWhereToSave");
        let n = s
            .map_calls(|c| matches!(c, HostCall::SetDownloads { .. }).then_some(()))
            .len();
        assert_eq!(n, expected);
    }
}

#[gpui::test]
fn shortcut_recorder_captures_keyboard_mouse_and_ignores_other_windows(cx: &mut TestAppContext) {
    fn record_new_tab(cx: &mut TestAppContext) -> Win<'_, SettingsWindowView> {
        let mut s = Win::settings_on(cx, "settings-pane:Shortcuts");
        s.click("shortcuts-search");
        s.typed("new tab");
        s.click("shortcut:newTab");
        assert_eq!(
            s.read(|v| v.recording().map(ToString::to_string))
                .as_deref(),
            Some("newTab")
        );
        s
    }
    let rec = |s: &Win<'_, SettingsWindowView>| s.read(|v| v.recording().map(ToString::to_string));

    let mut s = record_new_tab(cx);
    let position = s.bounds("shortcut:newTab").expect("field").center();
    let mut v = VisualTestContext::from_window(s.handle.into(), s.cx);
    let ev = MouseDownEvent {
        button: MouseButton::Middle,
        position,
        modifiers: Modifiers::command(),
        click_count: 1,
        first_mouse: false,
    };
    v.simulate_event(ev);
    v.run_until_parked();
    assert_eq!(
        s.cfg().mouse_shortcuts["newTab"],
        ["mouse:middle", "command"]
    );
    assert!(s.has("shortcut-mouse:newTab") && rec(&s).is_none());

    let mut s = record_new_tab(cx);
    assert_eq!(rec(&s).as_deref(), Some("newTab"));
    s.keys("cmd-shift-y");
    assert_eq!(s.primary_shortcut("newTab"), Shortcut::parse_glyphs("⇧⌘Y"));
    assert!(rec(&s).is_none());

    let mut s = record_new_tab(cx);
    let target = OpenWindowTarget {
        window_id: s.state().window_order[0].clone(),
        background: true,
        ..Default::default()
    };
    let shared: Arc<dyn UiHost> = s.host.clone();
    let browser = s
        .app_update(|cx| crate::open_browser_window(shared, target, cx))
        .expect("open");
    s.cx.simulate_keystrokes(browser, &chord("cmd-shift-y"));
    s.cx.run_until_parked();
    assert_eq!(s.primary_shortcut("newTab"), Shortcut::parse_glyphs("⌘T"));
    assert!(rec(&s).is_some());
    s.click("settings-pane:General");
    assert!(rec(&s).is_none());
}

#[gpui::test]
fn settings_slash_focuses_search_once_and_leaves_typing_alone(cx: &mut TestAppContext) {
    let sharing = super::usage_sharing::sharing_on("settings-slash");
    let mut s = Win::settings(cx);
    s.keys("cmd-,");
    s.keys("/");
    assert!(s.update(|v, window, cx| v.search.read(cx).is_focused(window)));
    assert!(s.read(|v| v.query.is_empty()));
    assert!(!s.has("settings-search-hint"));
    s.typed("tabs/");
    assert_eq!(s.read(|v| v.query.clone()), "tabs/");
    assert_eq!(sharing.take_one("settings_search_slash_focuses"), 1);
    s.keys("tab");
    assert!(!s.update(|v, window, cx| v.search.read(cx).is_focused(window)));
    assert!(!s.has("settings-search-hint"));
    s.keys("escape");
    assert!(s.has("settings-search-hint"));
}

#[gpui::test]
fn settings_slash_follows_the_character_on_the_active_layout(cx: &mut TestAppContext) {
    let mut s = Win::settings(cx);
    s.keys("/->é");
    assert!(s.update(|v, window, _| v.focus.is_focused(window)));
    for (key_char, prefer_character_input) in [(None, false), (Some("/".into()), true)] {
        let mut visual = VisualTestContext::from_window(s.handle.into(), s.cx);
        visual.simulate_event(gpui::KeyDownEvent {
            keystroke: gpui::Keystroke {
                key: "/".into(),
                key_char,
                ..Default::default()
            },
            is_held: false,
            prefer_character_input,
        });
        visual.run_until_parked();
        assert!(s.update(|v, window, _| v.focus.is_focused(window)));
    }
    s.keys("7->/");
    assert!(s.update(|v, window, cx| v.search.read(cx).is_focused(window)));
    assert!(s.read(|v| v.query.is_empty()));
    s.keys("7->/");
    assert_eq!(s.read(|v| v.query.clone()), "/");
    s.keys("escape");
    assert!(s.has("settings-search-hint"));
}

#[gpui::test]
fn settings_slash_hint_only_offers_an_available_shortcut(cx: &mut TestAppContext) {
    let mut s = Win::settings(cx);
    let hint = s.bounds("settings-search-hint").expect("slash hint");
    assert_eq!(hint.size, gpui::size(px(16.), px(16.)));
    for keys in [
        "cmd-/", "ctrl-/", "super-/", "alt-/", "shift-/", "?", "fn-/",
    ] {
        s.keys(keys);
        assert!(s.has("settings-search-hint"), "{keys}");
        assert!(s.update(|v, window, _| v.focus.is_focused(window)));
    }
    s.click("settings-search-hint");
    assert!(!s.has("settings-search-hint"));
    s.keys("/");
    assert_eq!(s.read(|v| v.query.clone()), "/");

    let mut s = Win::settings_on(cx, "settings-pane:Profiles");
    s.click("profile-name");
    s.keys("cmd-a /");
    assert_eq!(s.profile_field(), "/");

    let mut s = Win::settings_on(cx, "settings-pane:Shortcuts");
    s.click("shortcuts-search");
    assert!(!s.has("settings-search-hint"));
    s.typed("a/b");
    assert_eq!(s.read(|v| v.shortcut_query.clone()), "a/b");
    assert!(s.read(|v| v.query.is_empty()));
}

#[gpui::test]
fn settings_slash_leaves_popups_and_multiline_editors_alone(cx: &mut TestAppContext) {
    let mut s = Win::settings(cx);
    s.reveal("tabs.sleepingTabs");
    s.click("popup:tabs.sleepingTabs");
    s.keys("/");
    assert!(s.has("popup-menu:tabs.sleepingTabs"));
    assert!(!s.has("settings-search-hint"));
    assert!(!s.update(|v, window, cx| v.search.read(cx).is_focused(window)));

    let mut s = Win::settings(cx);
    s.host
        .reply_to_settings("ReadUserFilters", serde_json::json!(""));
    super::support::send_settings_command(
        s.cx,
        s.handle,
        crate::settings::general_subpages::OPEN_FILTER_LISTS,
    );
    s.click("my-filters-field");
    s.keys("/");
    assert_eq!(s.read(|v| v.sub.filters_typed.clone()), "/");
    assert!(!s.has("settings-search-hint"));
}

#[gpui::test]
fn settings_slash_hint_tracks_interface_style_and_focus(cx: &mut TestAppContext) {
    use super::support::MacGlass;
    use ardia_state::settings::SettingsPatch;

    let mut s = Win::settings(cx);
    VisualTestContext::from_window(s.handle.into(), s.cx).composite_mac_glass(true);
    crate::look::note_liquid_glass_available(true);
    let hint = s.bounds("settings-search-hint").expect("slash hint");
    let field = s.bounds("settings-search").unwrap();
    let has_glass = |s: &mut Win<SettingsWindowView>| {
        assert_eq!(s.bounds("settings-search"), Some(field));
        s.update(|_, window, _| {
            let scene = window.rendered_scene();
            let center = hint.scale(window.scale_factor()).center();
            assert!(
                !scene
                    .liquid_glass_regions
                    .iter()
                    .any(|region| region.bounds.contains(&center))
            );
            scene
                .groups
                .iter()
                .any(|group| group.surface.is_some() && group.bounds.contains(&center))
        })
    };
    for style in ["classic", "glass", "classic"] {
        s.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new().set("interfaceStyle", style),
            from_sync: false,
        });
        assert_eq!(s.bounds("settings-search-hint"), Some(hint));
        assert_eq!(
            has_glass(&mut s),
            style == "glass",
            "the Settings nav search field wears glass only in the glass style, as in macOS System Settings ({style})"
        );
        if style == "glass" {
            s.keys("/");
            assert!(!s.has("settings-search-hint"));
            s.keys("escape");
            assert_eq!(s.bounds("settings-search-hint"), Some(hint));
        }
    }
}

#[gpui::test]
fn settings_slash_keeps_focus_inside_a_sheet(cx: &mut TestAppContext) {
    let mut s = Win::settings(cx);
    s.update(|v, window, cx| v.open_kept_site_sheet(window, cx));
    s.cx.run_until_parked();
    s.keys("tab");
    let button = s.update(|_, window, cx| window.focused(cx).expect("Cancel"));
    s.keys("/");
    assert!(s.update(|_, window, _| button.is_focused(window)));
    assert!(!s.has("settings-search-hint"));
}

#[gpui::test]
fn settings_slash_leaves_both_shortcut_capture_modes_in_charge(cx: &mut TestAppContext) {
    for selector in ["shortcut:newTab", "shortcuts-key-search"] {
        let mut s = Win::settings_on(cx, "settings-pane:Shortcuts");
        if selector == "shortcut:newTab" {
            s.click("shortcuts-search");
            s.typed("new tab");
        }
        s.click(selector);
        assert!(!s.has("settings-search-hint"));
        s.keys("/");
        assert!(!s.update(|v, window, cx| v.search.read(cx).is_focused(window)));
        assert!(s.read(|v| v.recording().is_some() || v.key_searching));
        s.keys("escape");
        assert!(s.has("settings-search-hint"));
    }
}

#[gpui::test]
fn settings_sidebar_empty_space_drags_and_double_clicks_like_the_titlebar(cx: &mut TestAppContext) {
    let sharing = super::usage_sharing::sharing_on("settings-sidebar-drag");
    let mut s = Win::settings(cx);
    let search = s.bounds("settings-search").unwrap();
    let toolbar = s.bounds("settings-toolbar").unwrap();
    let last = s.bounds("settings-pane:Advanced").unwrap();
    let mut visual = VisualTestContext::from_window(s.handle.into(), s.cx);
    let button = MouseButton::Left;
    let modifiers = Modifiers::none();
    for at in [
        point(search.right(), (toolbar.top() + search.top()) / 2.),
        point(last.center().x, last.bottom() + px(24.)),
    ] {
        let end = at + point(px(30.), px(10.));
        visual.simulate_mouse_down(at, button, modifiers);
        visual.simulate_mouse_move(end, button, modifiers);
        visual.simulate_mouse_up(end, button, modifiers);
        assert_eq!(sharing.take_one("window_drags_native"), 1, "{at:?}");

        let before = visual.titlebar_double_clicks();
        visual.simulate_click(at, modifiers);
        visual.simulate_event(MouseDownEvent {
            position: at,
            button,
            modifiers,
            click_count: 2,
            first_mouse: false,
        });
        visual.simulate_mouse_up(at, button, modifiers);
        assert_eq!(visual.titlebar_double_clicks(), before + 1, "{at:?}");
        assert_eq!(sharing.take_one("window_drags_native"), 1, "{at:?}");
    }
}

#[gpui::test]
fn settings_sidebar_controls_take_clicks_without_dragging_the_window(cx: &mut TestAppContext) {
    let sharing = super::usage_sharing::sharing_on("settings-sidebar-controls");
    let mut s = Win::settings(cx);
    s.click("settings-pane:Profiles");
    assert_eq!(s.pane(), Pane::Profiles);
    s.click("settings-search");
    assert!(s.update(|v, window, cx| v.search.read(cx).is_focused(window)));
    s.typed("borderless");
    s.click("settings-result:appearance.pageFrame");
    assert_eq!(s.pane(), Pane::Appearance);
    s.replace_field("settings-search", "⌘T");
    s.click("settings-keys:newTab");
    assert_eq!(s.pane(), Pane::Shortcuts);
    assert_eq!(sharing.take_one("window_drags_native"), 0);
}

#[gpui::test]
fn settings_search_finds_commands_and_counts_usage(cx: &mut TestAppContext) {
    let mut s = Win::settings_search(cx, "⌘T");
    assert!(s.has("settings-keys:newTab"));
    s.keys("enter");
    assert_eq!(s.pane(), Pane::Shortcuts);

    let sharing = super::usage_sharing::sharing_on("settings-search-dropped");
    let mut s = Win::settings_search(cx, "borderless");
    let _ = sharing.taken();
    for (pane, dropped) in [(Pane::Shortcuts, 1), (Pane::General, 0)] {
        s.app_update(|cx| request_pane(pane, cx));
        assert!(s.pane() == pane && s.has("settings-pane:General"));
        assert_eq!(sharing.take_one("settings_searches_dropped"), dropped);
    }

    let sharing = super::usage_sharing::sharing_on("content-blocker-unavailable");
    let mut s = Win::settings(cx);
    s.host
        .set_content_blocker(Some(ContentBlockerView::default()));
    s.click("settings-pane:Tabs");
    let _ = sharing.taken();
    s.click("settings-pane:General");
    s.update(|_, w, _| w.refresh());
    s.cx.run_until_parked();
    assert_eq!(sharing.take_one("content_blocker_unavailable"), 1);
    for (ready, expected) in [(false, 1), (true, 0)] {
        if ready {
            let stats = BlockerStats {
                ready: true,
                ..Default::default()
            };
            let view = ContentBlockerView {
                lists: vec![BlockerList::default()],
                stats,
                ..Default::default()
            };
            s.host.set_content_blocker(Some(view));
        }
        s.clicks(&["settings-pane:Tabs", "settings-pane:General"]);
        assert_eq!(sharing.take_one("content_blocker_unavailable"), expected);
    }
}

#[gpui::test]
#[cfg(target_os = "macos")]
fn mac_settings_search_filters_shortcuts_lists_app_menu_and_reveals_rows(cx: &mut TestAppContext) {
    let mut s = Win::settings_on(cx, "settings-pane:Shortcuts");
    s.click("settings-search");
    assert!(s.update(|v, window, cx| v.search.read(cx).is_focused(window)));
    s.click("shortcuts-key-search");
    assert!(s.read(|v| v.key_searching));
    assert!(!s.update(|v, window, cx| v.search.read(cx).is_focused(window)));
    s.keys("alt-l");
    assert!(s.read(|v| !v.key_searching && v.shortcut_query == "⌥L"));
    assert!(s.update(|v, _, cx| v.search_text(cx).is_empty()));
    s.click("shortcuts-key-search");
    assert!(s.read(|v| v.key_searching));
    s.keys("cmd-t");
    assert!(s.read(|v| !v.key_searching && v.shortcut_query == "⌘T"));
    assert!(s.has("shortcut:newTab") && !s.has("shortcut:newWindow"));
    s.click("shortcuts-key-search");
    s.keys("cmd-shift-l");
    assert!(s.has("shortcut:toggleSidebar"));
    let also = s.shortcut("toggleSidebar").expect("listed").also;
    assert_eq!(also, ["⇧⌘L", "⇧⌘F"]);

    let s = Win::settings_on(cx, "settings-pane:Shortcuts");
    let ids: Vec<_> = s.read(|v| {
        shortcut_entries(v)
            .into_iter()
            .filter(|e| e.menu == "Ardia")
            .map(|e| e.id.to_string())
            .collect()
    });
    let pos = |t| ids.iter().position(|id| id == t).expect(t);
    assert!(pos("std:hide:") < pos("std:unhideAllApplications:"));
    assert!(pos("std:unhideAllApplications:") < pos("std:quit:"));

    let mut s = Win::settings_search(cx, "borderless");
    assert!(s.has("settings-result:appearance.pageFrame") && !s.has("settings-pane:General"));
    s.keys("enter");
    let flashed = s.read(SettingsWindowView::flashed);
    assert_eq!(
        (s.pane(), flashed),
        (Pane::Appearance, Some("appearance.pageFrame"))
    );
    s.keys("escape");
    assert!(s.has("settings-pane:General"));
    s.keys("cmd-f");
    s.typed("zzzz");
    assert!(s.has("settings-no-results"));
}

#[gpui::test]
fn settings_no_results_wraps_inside_the_search_column(cx: &mut TestAppContext) {
    let mut s = Win::settings_search(cx, "zzqxv");
    let column = s.bounds("settings-no-results").expect("no results shown");
    for part in ["empty-state-title", "empty-state-subtitle"] {
        let drawn = s.bounds(part).expect(part);
        assert!(
            drawn.left() >= column.left() && drawn.right() <= column.right(),
            "{part} {drawn:?} stays inside the search column {column:?}"
        );
    }
}

#[gpui::test]
fn little_ardia_offers_keep_window_on_top_where_the_desktop_supports_it(cx: &mut TestAppContext) {
    let (mut w, little) = open_little(cx, |_| {});
    let offered = crate::window::offers_keep_on_top_button_on(Platform::current(), false);
    assert_eq!(w.has("little-keep-on-top"), offered);
    if !offered {
        return;
    }
    let copy = w.bounds("little-copy").expect("Copy Link");
    let pin = w.bounds("little-keep-on-top").expect("Keep Window on Top");
    assert!(pin.origin.x < copy.origin.x);
    w.click("little-keep-on-top");
    assert!(w.has_call(&HostCall::AppCommand {
        window: little,
        command: "toggleKeepOnTop".into(),
    }));
}

#[test]
fn keep_window_on_top_shows_whether_little_ardia_is_pinned() {
    use crate::little_ardia::KeepOnTopButton;
    assert_eq!(KeepOnTopButton::shown(false, true), KeepOnTopButton::Hidden);
    assert_eq!(
        KeepOnTopButton::shown(false, false),
        KeepOnTopButton::Hidden
    );
    assert_eq!(KeepOnTopButton::shown(true, true), KeepOnTopButton::Pinned);
    assert_eq!(
        KeepOnTopButton::shown(true, false),
        KeepOnTopButton::Unpinned
    );
    assert_eq!(KeepOnTopButton::default(), KeepOnTopButton::Hidden);
    let pinned = crate::little_ardia::keep_on_top_button(true);
    let loose = crate::little_ardia::keep_on_top_button(false);
    assert_eq!(pinned.glyph, crate::primitives::icons::Icon::PinFill);
    assert_eq!(loose.glyph, crate::primitives::icons::Icon::Pin);
    assert_eq!(pinned.tooltip.as_ref(), "Stop Keeping Window on Top");
    assert_eq!(loose.tooltip.as_ref(), "Keep Window on Top");
    assert_eq!(pinned.msg, loose.msg);
    assert_eq!(
        pinned.msg,
        crate::msg::Msg::Command(crate::little_ardia::KEEP_ON_TOP_COMMAND.into())
    );
}

#[gpui::test]
fn little_ardia_shows_page_and_promotes_in_active_or_switched_profile(cx: &mut TestAppContext) {
    let (mut w, little) = open_little(cx, |_| {});
    let bar = w.bounds("little-ardia-bar").map(|b| b.size.height);
    let card = w.bounds("little-ardia-card").expect("card").origin.y;
    assert_eq!((bar, card), (Some(px(38.)), px(38.)));
    w.click("little-ardia-address");
    assert!(w.read(|v| v.panel().is_open()));
    w.keys("escape");
    assert!(!w.read(|v| v.panel().is_open()));
    w.click("little-open");
    assert!(w.has_call(&HostCall::LittleToMain(little)));

    for by_number_key in [false, true] {
        let (mut w, little) = open_little(cx, |h| {
            let act = Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            };
            h.store().dispatch(act).expect("profile");
        });
        let st = w.state();
        let (main, work) = (st.window_order[0].clone(), st.profile_order[1].clone());
        w.app_update(|cx| keybindings::sync(&st, cx));
        w.update(|_, win, _| win.activate_window());
        w.cx.run_until_parked();
        let press = |w: &mut Win<'_, LittleArdiaWindowView>, cmd: &str| {
            let map = w.state().shortcut_map(Platform::current());
            let keys = keybindings::keystroke(map.primary(cmd).expect("bound")).expect("keys");
            w.cx.simulate_keystrokes(w.handle.into(), &keys);
            w.cx.run_until_parked();
        };
        let cmd = if by_number_key {
            format!("switchProfile:{work}")
        } else {
            "nextProfile".into()
        };
        press(&mut w, &cmd);
        let st = w.state();
        let page = st.active_tab(little.as_str()).expect("page").clone();
        assert!(page.profile_id == work && page.url == "https://news.example");
        assert_eq!(st.windows[&little].tab_ids, std::slice::from_ref(&page.id));
        if by_number_key {
            w.click("little-open");
        } else {
            press(&mut w, "openFile");
        }
        assert!(w.has_call(&HostCall::LittleToMain(little.clone())));
        let st = w.state();
        assert!(!st.windows.contains_key(&little));
        assert_eq!(st.tabs[&page.id].window_id, main);
        assert_eq!(st.windows[&main].profile_id, work);
        let active = st.active_tab(main.as_str()).map(|t| t.id.clone());
        assert_eq!(active, Some(page.id.clone()));
    }
}

fn little_ardia_page_corners(cx: &mut TestAppContext, page_frame: u8) -> gpui::Corners<Pixels> {
    let (mut w, little) = open_little(cx, |h| {
        h.dispatch(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("pageFrame", page_frame),
            from_sync: false,
        });
        h.set_window_corner(Some(crate::WindowCorner::same(16.0)));
    });
    let page = w
        .state()
        .active_tab(little.as_str())
        .expect("a page")
        .id
        .clone();
    let raw = std::ptr::NonNull::<u8>::dangling().as_ptr().cast();
    let view = Some(ardia_engine::NativeViewHandle(raw));
    w.host.set_native_views(page.clone(), view, None);
    w.update(|_, window, cx| {
        window.refresh();
        cx.notify();
    });
    w.cx.run_until_parked();
    w.read_cx(|v, cx| v.natives.corners(&page, cx))
        .expect("the page is mounted")
}

#[gpui::test]
fn little_ardia_edge_to_edge_has_square_bottom_corners_and_round_top_ones(cx: &mut TestAppContext) {
    let c = little_ardia_page_corners(cx, 0);
    assert_eq!((c.top_left, c.top_right), (px(6.), px(6.)));
    assert_eq!((c.bottom_left, c.bottom_right), (px(0.), px(0.)));
}

#[gpui::test]
fn little_ardias_framed_page_nests_in_the_window_corner(cx: &mut TestAppContext) {
    let c = little_ardia_page_corners(cx, 9);
    let all = (c.top_left, c.top_right, c.bottom_left, c.bottom_right);
    assert_eq!(all, (px(7.), px(7.), px(7.), px(7.)));
}

#[gpui::test]
fn little_ardia_window_title_follows_its_page(cx: &mut TestAppContext) {
    let (mut w, little) = open_little(cx, |_| {});
    let page = w
        .state()
        .active_tab(little.as_str())
        .expect("page")
        .id
        .clone();
    let title = "Picture-in-Picture · ardia";
    w.dispatch(Action::UpdatePage {
        tab: page,
        update: PageUpdate {
            title: Some(title.into()),
            ..PageUpdate::default()
        },
    });
    let mut v = VisualTestContext::from_window(w.handle.into(), w.cx);
    v.run_until_parked();
    assert_eq!(
        v.window_title().as_deref(),
        Some(title),
        "a Little Ardia window is titled by its page, like a main window"
    );
}

#[gpui::test]
fn import_walks_the_old_choose_and_profiles_steps(cx: &mut TestAppContext) {
    let mut w =
        Win::<ImportWindowView>::open_with(cx, |h| h.set_import_browsers(None), open_import_window);
    assert!(w.has_call(&HostCall::RefreshImportBrowsers) && !w.has("import-source:chrome"));
    let arc = import_browser("arc", "Arc", &[("Default", true)]);
    let chrome = import_browser(
        "chrome",
        "Chrome",
        &[("Default", true), ("Profile 1", false)],
    );
    w.host.set_import_browsers(Some(vec![arc, chrome]));
    w.cx.run_until_parked();
    assert!(w.has("import-data:bookmarks"));
    w.clicks(&["import-source:chrome", "import-start"]);
    assert_eq!(w.read(|v| v.stage().clone()), Stage::Profiles);
    w.clicks(&["import-profile:Profile 1", "import-start"]);
    let plan = w
        .map_calls(|c| match c {
            HostCall::RunImport(p) => Some(p),
            _ => None,
        })
        .pop()
        .expect("import runs");
    assert_eq!(plan.source_name, "Chrome");
    assert_eq!(plan.kinds, ["bookmarks"]);
    let prof_ids: Vec<_> = plan.profiles.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(prof_ids, ["Default", "Profile 1"]);
    assert_eq!(plan.target, Some(w.state().last_active_profile()));
    w.click("import-cancel");
    assert!(w.has_call(&HostCall::CancelImport));
}

#[gpui::test]
fn onboarding_keeps_the_selected_style_on_later_preview_controls(cx: &mut TestAppContext) {
    use crate::onboarding::flow::QuestionId;

    let _clock = SteppedClock::start();
    let mut o = Win::<OnboardingWindowView>::open_with(cx, |_| {}, open_focused_picker);
    let previous = crate::look::liquid_glass_available();
    crate::look::note_liquid_glass_available(true);
    for source in [Source::Chrome, Source::Arc] {
        for (option, expected) in [
            ("onboarding-style-classic", "onboarding-preview-classic"),
            ("onboarding-style-glass", "onboarding-preview-glass"),
        ] {
            o.update(|v, w, cx| {
                v.flow.go_to(Step::Source, 0);
                v.flow.choose_source(Some(source));
                v.forward(w, cx);
                v.forward(w, cx);
                assert_eq!(v.current(), Some(QuestionId::Style));
                cx.notify();
            });
            o.settle();
            o.click(option);
            o.settle();
            assert!(o.has(expected), "{option} on Style");
            o.click("onboarding-next");
            o.settle();
            assert_eq!(
                o.read(OnboardingWindowView::current),
                Some(QuestionId::Pins)
            );
            assert!(o.has(expected), "{source:?} {option} on Pins");
            o.update(|v, w, cx| v.back(w, cx));
            o.settle();
            assert!(o.has(expected), "{source:?} {option} after Back");
        }
    }
    crate::look::note_liquid_glass_available(previous);
}

#[gpui::test]
fn onboarding_previews_follow_the_checked_radio_across_pointer_moves(cx: &mut TestAppContext) {
    use crate::onboarding::flow::QuestionId;
    use crate::onboarding::mock::preview_for;

    let _clock = SteppedClock::start();
    let mut o = Win::<OnboardingWindowView>::open_with(cx, |_| {}, open_focused_picker);
    let previous = crate::look::liquid_glass_available();
    crate::look::note_liquid_glass_available(true);
    let groups: &[(QuestionId, &str, &[&str])] = &[
        (QuestionId::NewTab, "newtab", &["page", "commandBar"]),
        (QuestionId::Address, "address", &["toolbar", "sidebar"]),
        (QuestionId::Tabs, "tabs", &["sidebar", "top"]),
        (QuestionId::Cmdl, "cmdl", &["field", "centred"]),
        (
            QuestionId::NewTabPosition,
            "newtabpos",
            &["bottom", "top", "nextToCurrent"],
        ),
        (QuestionId::CtrlTab, "ctrltab", &["step", "switcher"]),
        (QuestionId::Tidy, "tidy", &["keep", "tidy"]),
        (QuestionId::Quit, "quit", &["true", "false"]),
        (QuestionId::Windows, "windows", &["false", "true"]),
        (
            QuestionId::Appearance,
            "appearance",
            &["auto", "light", "dark"],
        ),
        (QuestionId::Style, "style", &["glass", "classic"]),
        (QuestionId::SiteColor, "sitecolor", &["true", "false"]),
        (QuestionId::Links, "links", &["true", "false"]),
    ];
    for &(id, prefix, values) in groups {
        o.update(|v, _, cx| {
            v.flow.mode = crate::onboarding::flow::SetupMode::Custom;
            let (step, sub, _) = v
                .flow
                .sections(&v.context())
                .into_iter()
                .find(|s| s.2 == id)
                .unwrap();
            v.flow.go_to(step, sub);
            cx.notify();
        });
        o.settle();
        for &value in values {
            let row = |v: &mut VisualTestContext, name: &str| {
                let selector = format!("onboarding-{prefix}-{name}");
                v.update(|w, _| w.debug_bounds(&selector))
                    .unwrap_or_else(|| panic!("{selector}"))
                    .center()
            };
            let mut visual = VisualTestContext::from_window(o.handle.into(), o.cx);
            let at = row(&mut visual, value);
            visual.simulate_click(at, Modifiers::none());
            o.settle();
            let selected = preview_for(prefix, value).unwrap();
            assert_eq!(o.read(|v| v.selected_preview), Some(selected));
            for target in values
                .iter()
                .copied()
                .filter(|other| *other != value)
                .map(Some)
                .chain([None])
            {
                let mut visual = VisualTestContext::from_window(o.handle.into(), o.cx);
                let at = target.map_or(point(px(5.), px(5.)), |name| row(&mut visual, name));
                visual.simulate_mouse_move(at, None, Modifiers::none());
                visual.run_until_parked();
                assert_eq!(
                    o.read(|v| v.selected_preview),
                    Some(selected),
                    "{prefix} {value} over {target:?}"
                );
            }
        }
    }
    crate::look::note_liquid_glass_available(previous);
    o.update(|v, _, cx| {
        v.flow.go_to(Step::Source, 0);
        cx.notify();
    });
    o.settle();
    assert_eq!(o.read(|v| v.selected_preview), None);
}

#[gpui::test]
fn onboarding_continue_stays_under_the_pointer_when_back_becomes_available(
    cx: &mut TestAppContext,
) {
    use crate::onboarding::flow::{QuestionId, SetupMode};
    let _clock = SteppedClock::start();
    let mut o = Win::<OnboardingWindowView>::open_with(cx, |_| {}, open_focused_picker);
    for mode in [SetupMode::Quick, SetupMode::Custom] {
        o.update(|v, _, cx| {
            v.flow.go_to(Step::Source, 0);
            v.flow.mode = mode;
            v.flow.choose_source(Some(Source::Chrome));
            cx.notify();
        });
        o.settle();
        let back = o.bounds("onboarding-back").unwrap();
        let next = o.bounds("onboarding-next").unwrap();
        o.click_at(back.center());
        o.settle();
        assert_eq!(
            o.read(OnboardingWindowView::current),
            Some(QuestionId::Source)
        );
        let at = point(next.left() + px(16.), next.center().y);
        for index in 1..=2 {
            o.click_at(at);
            o.settle();
            assert_eq!(o.read(|v| v.flow.section_index(&v.context())), index);
            assert_eq!(o.bounds("onboarding-back"), Some(back));
            assert_eq!(o.bounds("onboarding-next"), Some(next));
        }
        o.click_at(back.center());
        o.settle();
        assert_eq!(o.read(|v| v.flow.section_index(&v.context())), 1);
    }
}

#[gpui::test]
fn onboarding_actions_and_section_gaps_stay_aligned_through_both_flows(cx: &mut TestAppContext) {
    use crate::onboarding::flow::SetupMode;
    use crate::onboarding::parts::{BUTTON_HEIGHT, SECTION_GAP};

    let _clock = SteppedClock::start();
    let cli = official_cli("Command Line", Some("0.8.0"));
    let mut o = Win::<OnboardingWindowView>::open_with(
        cx,
        |h| h.set_official_plugins(Some(cli), None),
        open_focused_picker,
    );
    let previous = crate::look::liquid_glass_available();
    crate::look::note_liquid_glass_available(true);
    for (mode, source, width, height) in [
        (SetupMode::Quick, Source::Chrome, 1360., 860.),
        (SetupMode::Custom, Source::Arc, 1360., 860.),
        (SetupMode::Custom, Source::Chrome, 780., 540.),
    ] {
        VisualTestContext::from_window(o.handle.into(), o.cx)
            .simulate_resize(gpui::size(px(width), px(height)));
        let steps = o.update(|v, _, cx| {
            v.flow.mode = mode;
            v.flow.choose_source(Some(source));
            cx.set_reduce_motion(true);
            v.flow.sections(&v.context())
        });
        let mut anchor = None;
        for (step, sub, id) in steps {
            o.update(|v, _, cx| {
                v.flow.go_to(step, sub);
                cx.notify();
            });
            o.settle();
            let back = o.bounds("onboarding-back").unwrap();
            let next = o.bounds("onboarding-next").unwrap();
            assert_eq!(back.size.width, px(BUTTON_HEIGHT));
            assert_eq!(back.size.height, next.size.height);
            assert_eq!(back.center().y, next.center().y);
            assert_eq!(next.origin, *anchor.get_or_insert(next.origin), "{id:?}");
            if id == crate::onboarding::flow::QuestionId::LookMore {
                let choices = [
                    "onboarding-bookmarks-bar:0",
                    "onboarding-bookmarks-bar:1",
                    "onboarding-bookmarks-bar:2",
                ];
                let initial = choices.map(|key| o.bounds(key).unwrap());
                for key in choices {
                    o.click(key);
                    o.settle();
                    assert_eq!(choices.map(|name| o.bounds(name).unwrap()), initial);
                }
            }
            let active = o.bounds("onboarding-active").unwrap();
            if let Some(after) = o.bounds("onboarding-peek-after") {
                let gap = f32::from(after.top() - active.bottom());
                assert!((gap - SECTION_GAP).abs() <= 1., "{id:?} gap {gap}");
            }
        }
    }
    crate::look::note_liquid_glass_available(previous);
}

#[gpui::test]
fn onboarding_setup_code_keeps_the_primary_action_in_place(cx: &mut TestAppContext) {
    use crate::onboarding::setup_code::{SetupChoices, encode};
    let _clock = SteppedClock::start();
    let mut o = Win::<OnboardingWindowView>::open_with(cx, |_| {}, open_focused_picker);
    o.settle();
    let next = o.bounds("onboarding-next").unwrap();
    o.click("onboarding-setup-code-link");
    o.settle();
    let apply = o.bounds("onboarding-setup-apply").unwrap();
    assert_eq!(next.origin, apply.origin);
    o.typed("invalid");
    o.click("onboarding-setup-apply");
    o.settle();
    assert_eq!(o.bounds("onboarding-setup-apply"), Some(apply));
    o.click("onboarding-setup-back");
    o.click("onboarding-setup-code-link");
    o.typed(&encode(&SetupChoices {
        color: Some("blue".into()),
        ..Default::default()
    }));
    o.click("onboarding-setup-apply");
    o.settle();
    assert_eq!(
        o.bounds("onboarding-setup-continue").unwrap().origin,
        next.origin
    );
}

#[gpui::test]
fn onboarding_choices_become_native_glass_surfaces_with_stable_bounds_when_glass_is_enabled(
    cx: &mut TestAppContext,
) {
    use super::support::MacGlass;

    let _clock = SteppedClock::start();
    let mut o = Win::<OnboardingWindowView>::open_with(cx, |_| {}, open_focused_picker);
    o.update(|v, _, cx| {
        v.look.glass = false;
        cx.notify();
    });
    o.settle();
    let card = o.bounds("onboarding-source-chrome").unwrap();
    VisualTestContext::from_window(o.handle.into(), o.cx).composite_mac_glass(true);
    o.update(|v, _, cx| {
        v.look.glass = true;
        cx.notify();
    });
    for selected in [false, true] {
        if selected {
            o.click("onboarding-source-chrome");
        }
        o.settle();
        assert_eq!(o.bounds("onboarding-source-chrome"), Some(card));
        o.update(|_, window, _| {
            let scale = window.scale_factor();
            let inside = card.inset(px(1.)).scale(scale);
            let scene = window.rendered_scene();
            assert!(
                !scene
                    .liquid_glass_regions
                    .iter()
                    .any(|region| region.bounds.intersects(&inside))
            );
            let face = card.scale(scale);
            let close = |a: gpui::ScaledPixels, b: gpui::ScaledPixels| (a.0 - b.0).abs() <= 1.;
            assert!(scene.groups.iter().any(|group| {
                group.surface.is_some()
                    && close(group.bounds.origin.x, face.origin.x)
                    && close(group.bounds.origin.y, face.origin.y)
                    && close(group.bounds.size.width, face.size.width)
                    && close(group.bounds.size.height, face.size.height)
            }));
        });
    }
}

#[gpui::test]
fn onboarding_setup_thumb_slides_inside_the_track_and_respects_reduced_motion(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    let mut o = Win::<OnboardingWindowView>::open_with(cx, |_| {}, open_focused_picker);
    o.update(|_, _, cx| cx.set_reduce_motion(false));
    o.settle();
    let track = o.bounds("onboarding-setup-mode").unwrap();
    let quick = o.bounds("onboarding-setup-mode:thumb").unwrap();
    assert!(quick.left() > track.left() && quick.top() > track.top());
    assert_eq!(quick.right(), track.center().x);
    o.click_at(point(
        track.center().x + quick.size.width * 0.5,
        track.center().y,
    ));
    motion_clock::advance(Duration::from_millis(48));
    o.update(|_, w, _| w.refresh());
    let moving = o.bounds("onboarding-setup-mode:thumb").unwrap();
    assert!(moving.left() > quick.left() && moving.left() < quick.right());
    o.settle();
    let custom = o.bounds("onboarding-setup-mode:thumb").unwrap();
    assert_eq!(quick.size, custom.size);
    assert_eq!(custom.left(), track.center().x);
    assert_eq!(track.right() - custom.right(), quick.left() - track.left());
    o.update(|_, _, cx| cx.set_reduce_motion(true));
    o.click_at(quick.center());
    assert_eq!(o.bounds("onboarding-setup-mode:thumb"), Some(quick));
}

#[gpui::test]
fn onboarding_setup_mode_changes_the_next_question_without_resetting_the_browser(
    cx: &mut TestAppContext,
) {
    use crate::onboarding::flow::QuestionId;
    let _clock = SteppedClock::start();
    let mut o = Win::<OnboardingWindowView>::open_with(cx, |_| {}, open_focused_picker);
    o.update(|v, _, cx| {
        v.flow.choose_source(Some(Source::Chrome));
        cx.notify();
    });
    o.settle();
    assert_eq!(
        o.read(|v| v.flow.mode),
        crate::onboarding::flow::SetupMode::Quick
    );
    for (fraction, question) in [(0.75, QuestionId::Tabs), (0.25, QuestionId::Color)] {
        let mode = o.bounds("onboarding-setup-mode").unwrap();
        o.click_at(point(
            mode.left() + mode.size.width * fraction,
            mode.center().y,
        ));
        o.settle();
        assert_eq!(o.read(|v| v.flow.source), Some(Source::Chrome));
        o.click("onboarding-next");
        o.settle();
        assert_eq!(o.read(OnboardingWindowView::current), Some(question));
        o.update(|v, w, cx| v.back(w, cx));
        o.settle();
    }
}

#[gpui::test]
fn onboarding_import_exposes_only_the_selected_browser_during_fades(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let mut o = Win::<OnboardingWindowView>::open_with(cx, |_| {}, open_focused_picker);
    o.update(|v, w, cx| {
        v.tiles = crate::onboarding::source::source_tiles_on(
            false,
            |_| false,
            &["arc".into(), "chrome".into()],
        );
        w.activate_a11y_for_tests();
        cx.notify();
    });
    o.settle();
    o.click("onboarding-source-arc");
    o.settle();
    for (tile, expected) in [
        ("onboarding-source-chrome", Some("Import from Chrome")),
        ("onboarding-source-arc", Some("Import from Arc")),
        ("onboarding-source-fresh", None),
        ("onboarding-source-chrome", Some("Import from Chrome")),
    ] {
        o.click(tile);
        motion_clock::advance(Duration::from_millis(50));
        o.update(|_, w, _| w.refresh());
        o.cx.run_until_parked();
        let tree = o.update(|_, w, _| w.a11y_tree_for_tests().unwrap());
        let labels: Vec<_> = tree
            .nodes
            .iter()
            .filter_map(|(_, n)| n.label())
            .filter(|label| label.starts_with("Import from "))
            .collect();
        assert_eq!(labels, expected.as_slice(), "{tile}");
    }
    o.click("onboarding-import");
    assert_eq!(o.read(|v| v.importing), Some(Source::Chrome));
}

#[gpui::test]
fn onboarding_picker_keeps_the_header_still_while_switching_browsers(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let mut o = Win::<OnboardingWindowView>::open_with(cx, |_| {}, open_focused_picker);
    o.settle();
    let lights = o.bounds("onboarding-preview-lights").unwrap();
    let page = o.bounds("onboarding-import-page").unwrap();
    for source in [
        Source::Chrome,
        Source::Arc,
        Source::Dia,
        Source::Safari,
        Source::Fresh,
    ] {
        o.update(|v, _, cx| {
            v.flow.choose_source(Some(source));
            cx.notify();
        });
        for _ in 0..5 {
            motion_clock::advance(Duration::from_millis(100));
            o.update(|_, w, _| w.refresh());
            assert_eq!(o.bounds("onboarding-import-page"), Some(page), "{source:?}");
            assert_eq!(
                o.bounds("onboarding-preview-lights"),
                Some(lights),
                "{source:?}"
            );
        }
    }
}

#[gpui::test]
fn onboarding_switching_browsers_replaces_the_previous_live_layout(cx: &mut TestAppContext) {
    let mut o = Win::onboarding(cx, |_| {});
    o.update(|v, w, cx| {
        v.flow.go_to(Step::Source, 0);
        for (source, layout) in [
            (Source::Arc, TabLayout::Sidebar),
            (Source::Chrome, TabLayout::Top),
            (Source::Arc, TabLayout::Sidebar),
        ] {
            v.flow.choose_source(Some(source));
            let preview = v.mock_inputs_settings_in(&v.context());
            assert_eq!(preview.tab_layout, layout);
            v.forward(w, cx);
            let context = v.context();
            let journal = v.mock_inputs_settings_in(&context);
            assert_eq!(preview.tab_layout, journal.tab_layout);
            assert_eq!(preview.address_bar, journal.address_bar);
            assert_eq!(v.step(), Step::Layout);
            assert_eq!(context.window_layout, Some(layout));
            for key in ["tabLayout", "addressBar", "commandBarPlacement"] {
                assert_eq!(v.flow.resolve(key, &context), source.preset()[key]);
            }
            v.back(w, cx);
            assert_eq!(v.step(), Step::Source);
        }
    });
}

#[gpui::test]
fn onboarding_only_defaults_sharing_for_new_undecided_installs(cx: &mut TestAppContext) {
    use ardia_state::ntp_extras::{NtpExtras, TelemetryChoice};
    for (redo, existing_user, decided, ask_done, sharing, expected) in [
        (false, false, false, false, false, true),
        (true, false, false, false, false, false),
        (false, true, false, false, false, false),
        (false, false, true, false, false, false),
        (false, false, false, true, false, false),
        (false, false, false, false, true, false),
    ] {
        let mut o = Win::onboarding(cx, |host| {
            host.stage(|s| {
                s.ntp_extras = Some(NtpExtras {
                    existing_user,
                    telemetry: TelemetryChoice {
                        sharing,
                        decided,
                        ask_done,
                    },
                    ..Default::default()
                })
            });
        });
        assert!(!o.has_call(&HostCall::Sharing(true)));
        o.update(|v, w, cx| {
            v.flow.redo = redo;
            v.flow.go_to(Step::Outro, 0);
            v.finish(w, cx);
        });
        assert_eq!(o.has_call(&HostCall::Sharing(true)), expected);
        assert!(!o.has_call(&HostCall::Sharing(false)));
    }
}

#[gpui::test]
fn onboarding_intro_search_and_theme_fade_work_end_to_end(cx: &mut TestAppContext) {
    let mut o = Win::onboarding(cx, |_| {});
    let intro_w = o.bounds("onboarding-intro").map(|b| b.size.width);
    assert!(intro_w.is_some_and(|w| w > px(100.)));
    o.cx.simulate_keystrokes(o.handle.into(), "escape");
    o.cx.executor().advance_clock(Duration::from_millis(400));
    o.cx.run_until_parked();
    o.update(|_, w, _| w.refresh());
    o.cx.run_until_parked();
    let _ = o.read(OnboardingWindowView::step);
    for sel in [
        "onboarding-active",
        "onboarding-actions",
        "onboarding-stage",
    ] {
        let _ = o.bounds(sel);
    }

    o.update(|v, w, cx| {
        v.flow.mode = crate::onboarding::flow::SetupMode::Custom;
        v.flow.go_to(Step::SearchPrivacy, 0);
        v.forward(w, cx);
        assert_eq!(v.step(), Step::Pins);
    });

    let _clock = SteppedClock::start();
    motion_clock::advance(Duration::from_secs(10));
    let mut o = Win::onboarding(cx, |_| {});
    let probe = |o: &mut Win<'_, OnboardingWindowView>| {
        o.update(|v, _, cx| {
            v.wants_frame = false;
            assert!(v.theme_editor_card(cx).is_some());
            v.wants_frame
        })
    };
    assert!(probe(&mut o));
    motion_clock::advance(Duration::from_millis(200));
    assert!(!probe(&mut o));
}

#[gpui::test]
fn the_plugins_step_installs_the_picked_plugins_then_continues(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let cli = official_cli("Drive Ardia from your terminal or an agent.", Some("0.7.0"));
    let mut o = Win::onboarding(cx, |h| {
        h.set_official_plugins(Some(cli), Some("offline".into()))
    });
    o.update(|v, _, cx| {
        v.flow.go_to(Step::Plugins, 0);
        cx.notify();
    });
    o.settle();
    assert!(o.has("onboarding-plugin-cli"));
    o.click("onboarding-next");
    assert_eq!(o.read(|v| v.plugins_step.phase), Phase::Failed);
    o.settle();
    assert!(o.has("onboarding-plugin-retry-cli"));
    let retry = official_cli("", None);
    o.host.set_official_plugins(Some(retry), None);
    o.settle();
    o.click("onboarding-plugin-retry-cli");
    assert_eq!(o.read(|v| v.plugins_step.phase), Phase::Installed);
    o.settle();
    assert!(!o.has("onboarding-skip"));
    o.click("onboarding-next");
    let done = o.read(|v| (v.flow.step, v.plugins_step.phase));
    assert_eq!(done, (Step::Outro, Phase::Offer));
}

#[gpui::test]
fn onboarding_at_outro_does_not_requery_official_plugins_on_every_redraw(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let mut cli = official_cli("Drive Ardia from your terminal or an agent.", Some("0.8.0"));
    cli[0].state = crate::host::OfficialPluginState::Installed;
    let mut o = Win::onboarding(cx, |h| h.set_official_plugins(Some(cli), None));
    o.update(|v, _, cx| {
        v.flow.go_to(Step::Outro, 0);
        cx.notify();
    });
    o.settle();
    o.host.reset_official_plugins_calls();
    for _ in 0..4 {
        o.update(|_, _, cx| cx.notify());
        o.settle();
    }
    assert_eq!(
        o.host.official_plugins_calls(),
        0,
        "redraws at Outro must not re-query official_plugins"
    );
    let updated = official_cli("Drive Ardia from your terminal or an agent.", Some("0.9.0"));
    o.host.set_official_plugins(Some(updated), None);
    o.settle();
    assert_eq!(
        o.host.official_plugins_calls(),
        1,
        "a PLUGINS host change refreshes the cached catalog once"
    );
    o.host.reset_official_plugins_calls();
    o.update(|_, _, cx| cx.notify());
    o.settle();
    assert_eq!(o.host.official_plugins_calls(), 0);
}

#[gpui::test]
fn onboarding_imports_watch_only_their_own_run_and_keep_completed_results(cx: &mut TestAppContext) {
    fn start_safari(cx: &mut TestAppContext) -> Win<'_, OnboardingWindowView> {
        let prev = Some(import_run(7, "Chrome", true));
        let mut o = Win::onboarding(cx, |h| h.set_import_progress(prev));
        o.update(|v, _, cx| v.open_import(Source::Safari, cx));
        o
    }

    let mut o = start_safari(cx);
    let init = o.read(|v| (v.importing, v.this_import().is_some()));
    assert_eq!(init, (Some(Source::Safari), false));
    let pref =
        o.cx.update(|cx| cx.try_global::<PreferredSource>().cloned());
    let wanted = PreferredSource {
        id: "safari".to_owned(),
        name: "Safari".to_owned(),
    };
    assert_eq!(pref, Some(wanted));
    o.app_update(|cx| cx.set_global(ImportWindowOpen(false)));
    assert_eq!(o.read(|v| v.importing), None);

    let o = start_safari(cx);
    let ok = Some(import_run(8, "Safari", true));
    o.host.set_import_progress(ok);
    assert_eq!(o.read(|v| v.this_import().map(|p| p.run)), Some(8));
    let other = Some(import_run(9, "Arc", false));
    o.host.set_import_progress(other);
    let shown = o.read(|v| {
        v.this_import()
            .map(|p| (p.run, p.source.clone(), p.succeeded()))
    });
    assert_eq!(shown, Some((8, "Safari".to_owned(), true)));
}

fn opened_kind<V: 'static>(w: &mut Win<'_, V>) -> gpui::WindowKind {
    VisualTestContext::from_window(w.handle.into(), w.cx).window_kind()
}

#[gpui::test]
fn settings_import_and_alerts_float_over_the_browser_on_linux_while_little_ardia_stays_regular(
    cx: &mut TestAppContext,
) {
    let floating = crate::window::floating_kind_on(cx.read(crate::platform::current));
    {
        let mut settings = Win::settings(cx);
        assert_eq!(opened_kind(&mut settings), floating, "Settings");
    }
    {
        let mut import = Win::<ImportWindowView>::open_with(
            cx,
            |h| h.set_import_browsers(None),
            open_import_window,
        );
        assert_eq!(opened_kind(&mut import), floating, "Import");
    }
    {
        let (mut little, _) = open_little(cx, |_| {});
        assert_eq!(
            opened_kind(&mut little),
            gpui::WindowKind::Normal,
            "Little Ardia is a regular window that Keep Window on Top pins, not a dialog of the browser window"
        );
    }
    {
        let mut onboarding = Win::onboarding(cx, |_| {});
        assert_eq!(
            opened_kind(&mut onboarding),
            gpui::WindowKind::Normal,
            "Onboarding opens before any browser window, so it stays an ordinary window"
        );
    }
    let alert = crate::alert::window_options(gpui::Bounds::default());
    assert_eq!(alert.kind, floating, "an alert");
}

#[gpui::test]
fn every_settings_slider_track_is_the_same_width(cx: &mut TestAppContext) {
    let mut s = Win::settings_on(cx, "settings-pane:Appearance");
    s.reveal("appearance.pageFrame");
    let frame = s.bounds("slider:pageFrame").expect("page frame slider");
    let value_and_gap = 36. + crate::primitives::tokens::space::M;
    let frame_track = frame.size.width - px(value_and_gap);
    s.reveal("appearance.sidebarTextSize");
    let text_size = s
        .bounds("slider:sidebarTextSize")
        .expect("text size slider");
    assert_eq!(text_size.size.width, frame_track);
}

fn onboarding_texture_menu(cx: &mut TestAppContext) -> Win<'_, OnboardingWindowView> {
    let mut o = Win::onboarding(cx, |_| {});
    o.update(|v, _, cx| {
        v.flow.mode = crate::onboarding::flow::SetupMode::Custom;
        v.flow.go_to(Step::Layout, 1);
        cx.notify();
    });
    o.settle();
    super::settings_profiles::open_color_controls(&mut VisualTestContext::from_window(
        o.handle.into(),
        o.cx,
    ));
    o.click("theme-finish");
    o
}

#[gpui::test]
fn fitted_popup_onboarding_texture(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let mut o = onboarding_texture_menu(cx);
    o.click("onboarding-theme-texture");
    o.click("menu-item:sand");
    assert_eq!(
        o.state()
            .profile(default_profile(&o.host).as_str())
            .unwrap()
            .theme
            .as_ref()
            .unwrap()
            .look
            .texture,
        ardia_theme::ThemeTexture::Sand
    );
}

#[gpui::test]
fn onboarding_texture_pick_uses_the_live_theme(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let mut o = onboarding_texture_menu(cx);
    o.host.hold_menus();
    o.click("onboarding-theme-texture");
    let profile = o.read(OnboardingWindowView::profile);
    let mut changed = crate::theme_editor::preset_starting_theme(ProfileColor::Green.spec().swatch);
    changed.look.grain = 0.85;
    o.dispatch(Action::UpdateProfile {
        profile: profile.clone(),
        patch: ProfilePatch {
            theme: Some(Some(Arc::new(changed.clone()))),
            ..Default::default()
        },
    });
    assert!(o.host.resolve_menu(Some("denim".into())));
    o.cx.run_until_parked();
    changed.look.texture = ardia_theme::ThemeTexture::Denim;
    assert_eq!(
        o.state()
            .profile(profile.as_str())
            .unwrap()
            .theme
            .as_deref(),
        Some(&changed)
    );
}

#[gpui::test]
fn fitted_popup_arc_space_names_are_verbatim(cx: &mut TestAppContext) {
    crate::i18n::with_locale(crate::i18n::active(), || {
        let mut s = Win::settings_on(cx, "settings-pane:Profiles");
        s.host.set_arc_themes(vec![crate::host::ArcThemeChoice {
            id: "space".into(),
            title: "Settings".into(),
            swatch: ProfileColor::Green.spec().swatch.to_u32() >> 8,
            theme: crate::theme_editor::preset_starting_theme(ProfileColor::Green.spec().swatch),
        }]);
        s.dispatch(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("language", "zh-Hans"),
            from_sync: false,
        });
        s.update(|_, w, _| w.activate_a11y_for_tests());
        s.reveal("profiles.themeColor");
        super::settings_profiles::open_color_controls(&mut VisualTestContext::from_window(
            s.handle.into(),
            s.cx,
        ));
        s.click("theme-profile");
        s.click("theme-import-arc");
        assert!(s.has("menu-item:space"));
        let menu_label = |s: &mut Win<'_, SettingsWindowView>| {
            let tree = s.update(|_, w, _| w.a11y_tree_for_tests().unwrap());
            tree.nodes
                .iter()
                .find(|(_, node)| node.role() == gpui::accesskit::Role::MenuItem)
                .and_then(|(_, node)| node.label())
                .unwrap()
                .to_owned()
        };
        assert_eq!(crate::i18n::t("Settings"), "设置");
        assert_eq!(menu_label(&mut s), "Settings");
        s.keys("escape");
        s.host.set_arc_themes(Vec::new());
        s.click("theme-import-arc");
        assert_eq!(menu_label(&mut s), "未找到带有主题的 Arc 空间");
    });
}

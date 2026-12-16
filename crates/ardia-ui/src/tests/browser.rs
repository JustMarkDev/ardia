use std::ops::Deref;
use std::sync::Arc;
use std::time::Duration;

use ardia_engine::{DevToolsLayout, DownloadCommand, PermissionResult, Rect};
use ardia_state::downloads::{Download, DownloadState};
use ardia_state::model::{EffectiveLayout, Orientation};
use ardia_state::omnibox::site_search::{ScopeKind, SearchScope};
use ardia_state::settings::SettingsPatch;
use ardia_state::shortcuts::{Platform, ShiftLayer, Shortcut};
use ardia_state::tabs::{PermissionKind, SitePrompt, Tab};
use ardia_state::windows::{
    BrowserWindow, CommandBarState, NewTabTarget, Popover, Toast, ToastKind, WindowKind,
};
use ardia_state::{Action, DownloadId, NewTab, TabId};
use ardia_theme::{ProfileColor, layout, tokens};
use gpui::{
    App, BackdropAppearance, Bounds, Context, Corners, Modifiers, MouseButton, MouseDownEvent,
    Pixels, TestAppContext, Window, point, px,
};

use super::support::{Browser, OpenWindow, SteppedClock, handle_of};
use crate::UiHost;
use crate::host_data::HostTopics;
use crate::mock::HostCall;
use crate::msg::{MenuTarget, Msg, RenameTarget};
use crate::omnibox::PanelMsg;
use crate::popovers::toast::{
    COPIED_ICON, COPY_URL_HINT, HoldBy, TOAST_MS, hinted_keys, new_tab_toast, opened_tab,
};
use crate::popovers::toast_motion::LEAVE_MS;
use crate::sidebar::motion_clock;
use crate::window::browser_window::BrowserWindowView;
use crate::window::native_views::{NativeViews, set_held_elsewhere};

const START_URL: &str = "https://example.com/docs/start";
const ARDIA_GH: &str = "https://github.com/ardia-browser/ardia";

fn advance(cx: &mut TestAppContext, ms: u64) {
    motion_clock::advance(Duration::from_millis(ms));
    executor_only(cx, ms);
}

fn executor_only(cx: &mut TestAppContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

fn arrive(b: &Browser, cx: &mut TestAppContext) {
    for _ in 0..1_000 / 16 {
        advance(cx, 16);
        b.redraw(cx);
    }
}

fn expire(cx: &mut TestAppContext, ms: u64) {
    advance(cx, ms);
    advance(cx, LEAVE_MS as u64);
}

fn ptr<T>() -> usize {
    std::ptr::NonNull::<T>::dangling().as_ptr() as usize
}

fn owner_of(cx: &mut TestAppContext, raw: usize) -> Option<gpui::WindowId> {
    cx.read(|cx| NativeViews::owner_of(handle_of(raw), cx))
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Rect {
        x: x.into(),
        y: y.into(),
        width: width.into(),
        height: height.into(),
    }
}

fn mk_toast(id: u64, message: impl Into<String>, created_at: i64, life: Option<i64>) -> Toast {
    Toast {
        id,
        kind: ToastKind::Info,
        message: message.into(),
        action: None,
        icon: None,
        created_at,
        expires_at: life.map(|d| created_at + d),
    }
}

fn set_shift(cx: &mut TestAppContext, layer: ShiftLayer) -> bool {
    cx.update(|cx| crate::keybindings::set_shift_layer(layer, cx))
}

struct H(Browser);

impl Deref for H {
    type Target = Browser;

    fn deref(&self) -> &Browser {
        &self.0
    }
}

impl H {
    fn open(cx: &mut TestAppContext) -> Self {
        Self(Browser::open(cx))
    }

    fn open_gh(cx: &mut TestAppContext, extra: &[(&str, &str)], typed: &str) -> Self {
        let b = Self::open(cx);
        b.visit(cx, ARDIA_GH, "Ardia on GitHub");
        for &(url, title) in extra {
            b.visit(cx, url, title);
        }
        b.keys(cx, "cmd-l");
        b.typed(cx, typed);
        b
    }

    fn hosts<const N: usize>(&self, cx: &mut TestAppContext, names: [&str; N]) -> [TabId; N] {
        names.map(|n| self.new_tab(cx, &format!("https://{n}.example")))
    }

    fn win(&self) -> BrowserWindow {
        self.state()
            .window(self.window.as_str())
            .expect("win")
            .as_ref()
            .clone()
    }

    fn tab(&self, id: &TabId) -> Tab {
        self.state().tab(id.as_str()).expect("tab").as_ref().clone()
    }

    fn active_tab(&self) -> Tab {
        self.state()
            .active_tab(self.window.as_str())
            .expect("active")
            .as_ref()
            .clone()
    }

    fn zoom(&self, id: &TabId) -> f64 {
        self.tab(id).zoom
    }

    fn shown(&self, cx: &mut TestAppContext, sel: &'static str) -> bool {
        self.bounds(cx, sel).is_some()
    }

    fn rect(&self, cx: &mut TestAppContext, sel: &'static str) -> Bounds<Pixels> {
        self.drawn(cx, sel)
    }

    fn has_call(&self, call: &HostCall) -> bool {
        self.host.calls().contains(call)
    }

    fn toasts(&self) -> Vec<Toast> {
        self.win().chrome.toasts.into_iter().collect()
    }

    fn toast_ids(&self) -> Vec<u64> {
        self.win().chrome.toasts.iter().map(|t| t.id).collect()
    }

    fn read<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&BrowserWindowView, &App) -> R) -> R {
        self.handle.read_view(cx, f)
    }

    fn update<R>(
        &self,
        cx: &mut TestAppContext,
        f: impl FnOnce(&mut BrowserWindowView, &mut Window, &mut Context<BrowserWindowView>) -> R,
    ) -> R {
        let out = self.handle.with_view(cx, f);
        cx.run_until_parked();
        out
    }

    fn send(&self, cx: &mut TestAppContext, msg: Msg) {
        self.update(cx, |v, w, cx| v.handle(msg, w, cx));
    }

    fn keys_all(&self, cx: &mut TestAppContext, seq: &str) {
        for k in seq.split_whitespace() {
            self.keys(cx, k);
        }
    }

    fn submit(&self, cx: &mut TestAppContext, text: &str) {
        self.typed(cx, text);
        self.keys(cx, "enter");
    }

    fn activate(&self, cx: &mut TestAppContext, tab: &TabId) {
        self.activate_tab(cx, tab);
    }

    fn set(&self, cx: &mut TestAppContext, key: &str, value: impl Into<serde_json::Value>) {
        let (patch, from_sync) = (SettingsPatch::new().set(key, value.into()), false);
        self.act(cx, Action::UpdateSettings { patch, from_sync });
    }

    fn visit(&self, cx: &mut TestAppContext, url: &str, title: &str) {
        let action = Action::RecordVisit {
            profile: self.win().profile_id,
            url: url.into(),
            title: title.into(),
            favicon: None,
        };
        self.act(cx, action);
    }

    fn push_toast(&self, cx: &mut TestAppContext, toast: Toast) {
        let window = self.window.clone();
        self.act(cx, Action::PushToast { window, toast });
    }

    fn toast_action(&self, cx: &mut TestAppContext, id: u64, command: &str) {
        let command = command.into();
        self.send(cx, Msg::ToastAction { id, command });
    }

    fn open_behind_toasted(&self, cx: &mut TestAppContext, url: &str) -> TabId {
        let tab = NewTab {
            url: Some(url.into()),
            background: true,
            ..NewTab::default()
        };
        let window = self.window.clone();
        let out = self.host.store().dispatch(Action::NewTab { window, tab });
        let id = out.expect("a tab").tab.expect("a tab id");
        cx.run_until_parked();
        self.push_toast(cx, new_tab_toast(&id, ardia_state::store::now_ms()));
        id
    }

    fn panel_open(&self, cx: &mut TestAppContext) -> bool {
        self.view(cx, |v| v.panel().is_open())
    }

    fn panel_text(&self, cx: &mut TestAppContext) -> String {
        self.read(cx, |v, cx| v.panel().input.read(cx).text().to_owned())
    }

    fn panel_sel(&self, cx: &mut TestAppContext) -> usize {
        self.view(cx, |v| v.panel().selected_index())
    }

    fn cmd_bar(&self, cx: &mut TestAppContext, initial_text: &str, new_tab: Option<NewTabTarget>) {
        let state = CommandBarState {
            open: true,
            initial_text: initial_text.into(),
            new_tab,
            ..CommandBarState::default()
        };
        let window = self.window.clone();
        self.act(cx, Action::SetCommandBar { window, state });
    }

    fn rebind(&self, cx: &mut TestAppContext, id: &str, glyphs: &str) {
        let shortcut = Some(Shortcut::parse_glyphs(glyphs).expect("keys"));
        let id = id.into();
        self.act(cx, Action::SetShortcut { id, shortcut });
        self.redraw(cx);
    }

    fn hover_divider(&self, cx: &mut TestAppContext) {
        let center = self.rect(cx, "clear-divider").center();
        let mut visual = self.visual(cx);
        visual.simulate_mouse_move(center, None, Modifiers::none());
        visual.run_until_parked();
    }

    fn hide_sidebar(&self, cx: &mut TestAppContext) {
        self.keys(cx, "cmd-s");
        self.update(cx, |v, _, _| v.snap_dock(0.0));
        self.redraw(cx);
    }

    fn edges(&self, cx: &mut TestAppContext, seq: &[bool]) {
        self.update(cx, |v, w, cx| {
            for &over in seq {
                v.handle(Msg::EdgeHover(over), w, cx);
            }
        });
    }

    fn start_rename(&self, cx: &mut TestAppContext, tab: &TabId) {
        self.send(cx, Msg::Rename(Some(RenameTarget::Tab(tab.clone()))));
    }

    fn group(&self, cx: &mut TestAppContext, tabs: Vec<TabId>, name: &str) {
        let name = name.into();
        self.act(cx, Action::CreateGroup { tabs, name });
    }

    fn split(&self, cx: &mut TestAppContext, tabs: Vec<TabId>) {
        let orientation = Orientation::Horizontal;
        self.act(cx, Action::SplitTabs { tabs, orientation });
    }

    fn create_profile(&self, cx: &mut TestAppContext, name: &str, color: ProfileColor) {
        let (name, color, icon) = (name.into(), Some(color), None);
        self.act(cx, Action::CreateProfile { name, color, icon });
    }

    fn lights_hidden(&self, cx: &mut TestAppContext) -> bool {
        self.view(cx, |v| v.backdrop().lights()).expect("lights").x < px(-100.)
    }

    fn set_native(&self, cx: &mut TestAppContext, tab: &TabId, raw: usize, dt: Option<usize>) {
        self.host
            .set_native_views(tab.clone(), Some(handle_of(raw)), dt.map(handle_of));
        self.redraw(cx);
    }

    fn add_download(&self, cx: &mut TestAppContext, id: &str, name: &str, path: &str, mime: &str) {
        let (received, total, speed) = if path.is_empty() {
            (1.0, 10.0, 0.0)
        } else {
            (5e6, 1e7, 1e6)
        };
        let download = Box::new(Download {
            id: DownloadId::new(id),
            url: format!("https://example.com/{name}"),
            filename: name.into(),
            path: path.into(),
            state: DownloadState::Downloading,
            failure_reason: None,
            paused: false,
            dangerous: None,
            received,
            total,
            speed,
            mime_type: mime.into(),
            profile: None,
            off_the_record: None,
            staging: None,
            start_time: None,
            file: None,
            extra: Default::default(),
        });
        self.act(cx, Action::UpsertDownload { download });
        self.land_downloads(cx);
    }
}

fn move_native_tab_to_second_window(
    cx: &mut TestAppContext,
    raw: usize,
    hold_before_move: bool,
) -> (H, gpui::WindowId) {
    let b = H::open(cx);
    let tab = b.active();
    b.set_native(cx, &tab, raw, None);
    let first = b.update(cx, |_, w, _| w.window_handle().window_id());
    assert_eq!(owner_of(cx, raw), Some(first));
    if hold_before_move {
        assert!(matches!(
            set_held_elsewhere(handle_of(raw), true),
            crate::window::native_views::HeldRelease::None
        ));
    }
    b.new_tab(cx, "https://stays.example");
    b.activate(cx, &tab);
    let url = Some("https://two.example");
    let other = b.host.open_window(WindowKind::Main, url).expect("window");
    let target = crate::OpenWindowTarget {
        window_id: other.clone(),
        ..Default::default()
    };
    let win = cx
        .update(|cx| crate::open_browser_window(b.host.clone(), target, cx))
        .expect("opens");
    let second = win.downcast::<BrowserWindowView>().expect("browser");
    cx.run_until_parked();
    let mv = Action::MoveTab {
        tab: tab.clone(),
        window: other,
        index: 0,
    };
    b.host.store().dispatch(mv).expect("moves");
    let second_id = second.with_view(cx, |v, w, cx| {
        v.handle(Msg::Store(Action::ActivateTab { tab }), w, cx);
        w.refresh();
        w.window_handle().window_id()
    });
    cx.run_until_parked();
    (b, second_id)
}

#[gpui::test]
fn the_browser_window_mounts_lays_out_and_closes(cx: &mut TestAppContext) {
    use BackdropAppearance::{Dark, Light};
    let b = H::open(cx);
    let (spec, dark, lights) = b.view(cx, |v| {
        let shown = *v.backdrop().shown().expect("backdrop");
        (shown, v.look().dark, v.backdrop().lights())
    });
    let want = if dark { Dark } else { Light };
    assert!(spec.appearance == want && spec.top.a > 0.0);
    assert!(b.has_call(&HostCall::Register(b.window.clone())));
    let options = crate::window::window_options(crate::window::WindowSpec {
        bounds: Bounds::default(),
        class: crate::window::WindowClass::Main,
        title: "Ardia",
        lights: point(px(18.), px(23.)),
        min: gpui::size(px(500.), px(400.)),
        background: true,
        host_window: None,
        resizable: true,
        deep_color: true,
    });
    let bg = crate::window::chrome_background();
    assert!(options.deep_color && !options.focus && options.window_background == bg);

    let (sb, card) = (b.rect(cx, "sidebar"), b.rect(cx, "content-card"));
    assert_eq!((sb.origin.x, sb.size.width), (px(0.), px(190.)));
    assert!(card.origin == point(px(190.), px(9.)) && b.rect(cx, "toolbar").size.height == px(41.));
    assert_eq!(lights, Some(point(px(18.), px(23.))));

    let window = b.window.clone();
    b.act(cx, Action::CloseWindow { window });
    assert!(b.handle.read_with(cx, |_, _| ()).is_err());
    assert!(b.has_call(&HostCall::Unregister(b.window.clone())));
}

#[gpui::test]
fn command_t_opens_a_new_tab_and_the_command_panel(cx: &mut TestAppContext) {
    let b = H::open(cx);
    let before = b.tab_count();
    b.keys(cx, "cmd-t");
    assert_eq!(b.tab_count(), before + 1);
    assert!(b.panel_open(cx) && b.shown(cx, "command-panel") && b.shown(cx, "new-tab-page"));
    b.submit(cx, "ardia.dev");
    assert!(!b.panel_open(cx));
    let tab = b.active();
    let calls = b.host.calls();
    let nav = calls.iter().any(|c| {
        matches!(c, HostCall::Navigate { tab: t, input, .. } if *t == tab && input.contains("ardia.dev"))
    });
    assert!(nav && b.tab(&tab).url.contains("ardia.dev"), "{calls:?}");
}

#[gpui::test]
fn command_bar_opens_preselected_replaces_and_honours_target_tab(cx: &mut TestAppContext) {
    let b = H::open(cx);
    b.keys(cx, "cmd-l");
    let (open, sel, shown, range) = b.read(cx, |v, cx| {
        let (p, i) = (v.panel(), v.panel().input.read(cx));
        (p.is_open(), p.selected, i.text().to_owned(), i.selection())
    });
    assert!(open && sel.is_none() && shown == START_URL && range == (0..shown.len()));
    b.cmd_bar(cx, "replaced", None);
    assert_eq!(b.panel_text(cx), "replaced");
    b.keys(cx, "escape");
    assert!(!b.panel_open(cx) && !b.win().chrome.command_bar.open);

    let popover = Some(Popover::Custom("command:focusCommandBar".into()));
    let window = b.window.clone();
    b.act(cx, Action::SetPopover { window, popover });
    assert!(b.panel_open(cx) && b.panel_text(cx) == START_URL);
    b.keys(cx, "escape");
    assert!(!b.panel_open(cx));

    let blank = b.new_tab(cx, "");
    let count = b.tab_count();
    b.cmd_bar(cx, "", Some(NewTabTarget::Into(blank.clone())));
    assert!(b.panel_open(cx));
    b.submit(cx, "into.example");
    assert!(b.tab_count() == count && b.tab(&blank).url.contains("into.example"));
}

fn shortcut_hints(b: &H) -> Vec<(String, String)> {
    b.toasts()
        .iter()
        .filter_map(|t| hinted_keys(t).map(|keys| (t.message.clone(), keys.to_owned())))
        .collect()
}

fn copied_text(cx: &mut TestAppContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

fn close_bar(b: &H, cx: &mut TestAppContext) {
    for _ in 0..3 {
        if !b.panel_open(cx) {
            return;
        }
        b.keys(cx, "escape");
    }
    assert!(!b.panel_open(cx), "escape closes the bar");
}

#[gpui::test]
fn copy_url_uses_the_highlighted_address_without_opening_it(cx: &mut TestAppContext) {
    use crate::omnibox::Variant;
    for (placement, address, variant) in [
        ("centred", "toolbar", Variant::Floating),
        ("field", "toolbar", Variant::Panel),
        ("field", "sidebar", Variant::Dropdown),
    ] {
        let b = H::open(cx);
        b.set(cx, "commandBarPlacement", placement);
        b.set(cx, "addressBar", address);
        b.keys(cx, "cmd-l");
        assert_eq!(b.view(cx, |v| v.panel().variant), variant);
        b.typed(cx, "google.com");
        b.keys(cx, "cmd-shift-c");
        assert_eq!(copied_text(cx).as_deref(), Some("https://google.com"));
        assert!(b.panel_open(cx));
        assert_eq!(b.active_tab().url, START_URL);
        assert_eq!(b.tab_count(), 1);
        let toasts = b.toasts();
        assert_eq!(toasts[0].message, "Copied URL");
        assert_eq!(toasts[0].icon.as_deref(), Some(COPIED_ICON));

        close_bar(&b, cx);
        b.keys(cx, "cmd-shift-c");
        assert_eq!(copied_text(cx).as_deref(), Some(START_URL));
    }
}

#[gpui::test]
fn copy_url_translates_the_highlighted_address_notice(cx: &mut TestAppContext) {
    let b = H::open(cx);
    b.set(cx, "language", "zh-Hans");
    b.keys(cx, "cmd-l");
    b.typed(cx, "google.com");
    b.keys(cx, "cmd-shift-c");
    assert_eq!(copied_text(cx).as_deref(), Some("https://google.com"));
    assert_eq!(b.toasts()[0].message, "已拷贝网址");
}

#[gpui::test]
fn copy_url_translates_page_clean_link_and_multiple_link_notices(cx: &mut TestAppContext) {
    let b = H::open(cx);
    b.set(cx, "language", "zh-Hans");
    let first = b.active();
    b.keys(cx, "cmd-shift-c");
    assert_eq!(b.toasts()[0].message, "已拷贝当前网址");
    let other = b.new_tab(cx, "https://example.org/story?utm_source=test");
    b.keys(cx, "cmd-shift-c");
    assert!(
        b.toasts()
            .iter()
            .any(|t| t.message == "已拷贝不含跟踪参数的净化链接")
    );
    b.select_tabs(cx, vec![first, other]);
    b.keys(cx, "cmd-shift-c");
    assert!(b.toasts().iter().any(|t| t.message == "已拷贝 2 个链接"));
}

#[gpui::test]
fn rebound_copy_url_follows_the_highlight_to_an_open_tab(cx: &mut TestAppContext) {
    let b = H::open(cx);
    let first = b.active();
    b.visit(cx, ARDIA_GH, "Ardia on GitHub");
    b.new_tab(cx, ARDIA_GH);
    b.activate(cx, &first);
    b.rebind(cx, "copyUrl", "⇧⌘E");
    b.keys(cx, "cmd-l");
    b.typed(cx, "github");
    b.keys(cx, "cmd-shift-e");
    assert_eq!(copied_text(cx).as_deref(), Some(ARDIA_GH));
    b.keys_all(cx, "down cmd-shift-e");
    assert_eq!(copied_text(cx).as_deref(), Some("https://github.com/"));
    assert_eq!(b.panel_sel(cx), 1);
    assert_eq!(b.active(), first);
}

#[gpui::test]
fn copy_url_keeps_the_page_for_an_empty_bar_or_search(cx: &mut TestAppContext) {
    let b = H::open(cx);
    b.keys_all(cx, "cmd-l backspace cmd-shift-c");
    assert!(b.panel_text(cx).is_empty());
    assert_eq!(copied_text(cx).as_deref(), Some(START_URL));
    b.typed(cx, "weather this weekend");
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new()));
    b.keys(cx, "cmd-shift-c");
    assert_eq!(copied_text(cx).as_deref(), Some(START_URL));
    assert!(b.panel_open(cx));
}

#[gpui::test]
fn copying_the_page_address_from_the_bar_teaches_the_copy_url_shortcut(cx: &mut TestAppContext) {
    let b = H::open(cx);
    b.keys(cx, "cmd-l");
    b.keys(cx, "cmd-c");
    assert_eq!(copied_text(cx).as_deref(), Some(START_URL));
    assert!(b.panel_open(cx), "copying leaves the bar open");
    assert!(
        shortcut_hints(&b).is_empty(),
        "the hint waits for the bar to close, where it can't cover it"
    );
    close_bar(&b, cx);
    let keys = crate::keybindings::hint(&b.state(), "copyUrl").expect("Copy URL has a shortcut");
    if Platform::current().is_mac() {
        assert_eq!(keys, "⇧⌘C");
    }
    assert_eq!(
        shortcut_hints(&b),
        vec![(COPY_URL_HINT.to_owned(), keys.clone())]
    );
    b.redraw(cx);
    assert!(
        b.shown(cx, "toast-keys"),
        "the hint draws the shortcut as a keycap"
    );
    assert!(!b.shown(cx, "toast-action"), "the keycap is not a button");

    b.rebind(cx, "copyUrl", "⌥⌘U");
    b.keys(cx, "cmd-l");
    b.keys(cx, "cmd-c");
    close_bar(&b, cx);
    let rebound = crate::keybindings::hint(&b.state(), "copyUrl").expect("rebound");
    assert_ne!(rebound, keys, "the rebind took");
    assert!(
        shortcut_hints(&b).iter().any(|(_, keys)| *keys == rebound),
        "the hint names the user's own binding: {:?}",
        shortcut_hints(&b)
    );
}

#[gpui::test]
fn a_hint_shown_as_a_tab_switch_closes_the_bar_still_expires(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let b = H::open(cx);
    let first = b.active();
    let other = b.new_tab(cx, "https://other.example/");
    b.activate(cx, &first);
    b.keys(cx, "cmd-l");
    b.keys(cx, "cmd-c");
    b.activate(cx, &other);
    assert!(!b.panel_open(cx), "switching tabs closes the bar");
    assert_eq!(
        shortcut_hints(&b).len(),
        1,
        "the hint shows once the bar closes"
    );
    arrive(&b, cx);
    expire(cx, crate::popovers::toast::TOAST_ACTION_MS as u64);
    assert!(shortcut_hints(&b).is_empty(), "the hint keeps its expiry");
}

#[gpui::test]
fn opening_a_new_tab_bar_after_copying_still_hints_once(cx: &mut TestAppContext) {
    let b = H::open(cx);
    b.keys(cx, "cmd-l");
    b.keys(cx, "cmd-c");
    b.keys(cx, "cmd-t");
    assert!(b.panel_open(cx), "the new tab bar takes over");
    close_bar(&b, cx);
    assert_eq!(
        shortcut_hints(&b).len(),
        1,
        "the copy hints once, when the address bar gives way"
    );
}

#[gpui::test]
fn a_new_tab_command_bar_that_replaces_the_copied_one_still_hints(cx: &mut TestAppContext) {
    let b = H::open(cx);
    b.set(cx, "newTabOpens", "commandBar");
    b.keys(cx, "cmd-l");
    b.keys(cx, "cmd-c");
    b.keys(cx, "cmd-t");
    assert!(b.panel_open(cx), "the new tab bar takes over in place");
    assert!(shortcut_hints(&b).is_empty(), "no bar has closed yet");
    close_bar(&b, cx);
    assert_eq!(shortcut_hints(&b).len(), 1);
}

#[gpui::test]
fn the_shortcut_hint_reads_its_message_and_keys_to_assistive_tech(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let b = H::open(cx);
    b.keys(cx, "cmd-l");
    b.keys(cx, "cmd-c");
    close_bar(&b, cx);
    let keys = crate::keybindings::hint(&b.state(), "copyUrl").expect("Copy URL has a shortcut");
    super::a11y_scenes::frames(&b, cx, 400);
    let nodes = super::a11y_scenes::tree(cx, b.handle.into());
    let hint = nodes
        .iter()
        .find(|node| node.label == format!("{COPY_URL_HINT} {keys}"))
        .unwrap_or_else(|| {
            panic!(
                "the hint in the tree: {:?}",
                nodes.iter().map(|n| &n.label).collect::<Vec<_>>()
            )
        });
    assert_eq!(hint.role, gpui::accesskit::Role::Status);
    assert!(!hint.presses, "the hint is not a button");
}

#[gpui::test]
fn closing_the_bar_without_copying_shows_no_shortcut_hint(cx: &mut TestAppContext) {
    let b = H::open(cx);
    b.keys(cx, "cmd-l");
    b.keys(cx, "cmd-c");
    close_bar(&b, cx);
    let window = b.window.clone();
    let shown: Vec<u64> = b
        .toasts()
        .iter()
        .filter(|t| hinted_keys(t).is_some())
        .map(|t| t.id)
        .collect();
    for id in shown {
        b.act(
            cx,
            Action::DismissToast {
                window: window.clone(),
                id,
            },
        );
    }
    b.keys(cx, "cmd-l");
    close_bar(&b, cx);
    assert!(
        shortcut_hints(&b).is_empty(),
        "a copy from an earlier bar doesn't hint again"
    );
}

#[gpui::test]
fn copying_part_of_the_address_or_typed_text_shows_no_shortcut_hint(cx: &mut TestAppContext) {
    let b = H::open(cx);
    b.keys(cx, "cmd-l");
    b.keys(cx, "right");
    b.keys(cx, "shift-left");
    b.keys(cx, "cmd-c");
    assert_eq!(copied_text(cx).as_deref(), Some("t"));
    close_bar(&b, cx);
    assert!(shortcut_hints(&b).is_empty());

    b.keys(cx, "cmd-l");
    b.typed(cx, "rust ownership");
    b.keys(cx, "cmd-a");
    b.keys(cx, "cmd-c");
    assert_eq!(copied_text(cx).as_deref(), Some("rust ownership"));
    close_bar(&b, cx);
    assert!(shortcut_hints(&b).is_empty());

    b.keys(cx, "cmd-t");
    b.typed(cx, "example.com");
    b.keys(cx, "cmd-a");
    b.keys(cx, "cmd-c");
    close_bar(&b, cx);
    assert!(
        shortcut_hints(&b).is_empty(),
        "a new tab's bar holds no page address"
    );

    b.cmd_bar(cx, "@", None);
    b.keys(cx, "cmd-a");
    b.keys(cx, "cmd-c");
    assert_eq!(copied_text(cx).as_deref(), Some("@"));
    close_bar(&b, cx);
    assert!(
        shortcut_hints(&b).is_empty(),
        "a bar opened on typed text holds no page address"
    );
}

#[gpui::test]
fn the_copy_url_hint_speaks_the_chosen_language(cx: &mut TestAppContext) {
    let b = H::open(cx);
    let keys = crate::keybindings::hint(&b.state(), "copyUrl").expect("Copy URL has a shortcut");
    let hint = crate::i18n::with_locale(crate::i18n::Locale::SimplifiedChinese, || {
        crate::popovers::toast::copy_url_hint(&b.state(), 0)
    })
    .expect("a hint");
    assert_eq!(hint.message, "更快拷贝链接，请按");
    assert_eq!(hinted_keys(&hint), Some(keys.as_str()));
}

#[gpui::test]
fn the_copy_url_hint_gives_way_to_a_plain_confirmation_after_a_few_copies(cx: &mut TestAppContext) {
    let b = H::open(cx);
    for shown in 1..=crate::popovers::copy_url_feedback::HINT_LIMIT {
        b.keys(cx, "cmd-l");
        b.keys(cx, "cmd-c");
        close_bar(&b, cx);
        assert_eq!(
            b.state().settings.copy_url_hints_shown,
            shown,
            "each hint is counted"
        );
    }
    b.keys(cx, "cmd-l");
    b.keys(cx, "cmd-c");
    close_bar(&b, cx);
    assert_eq!(
        b.state().settings.copy_url_hints_shown,
        crate::popovers::copy_url_feedback::HINT_LIMIT
    );
    let last = b.toasts().pop().expect("a confirmation");
    assert_eq!(hinted_keys(&last), None, "the hint stops after the limit");
    assert_eq!(last.message, "Copied URL");
    assert_eq!(last.icon.as_deref(), Some(COPIED_ICON));
}

#[gpui::test]
fn suggestions_complete_inline_respect_scopes_and_navigate(cx: &mut TestAppContext) {
    let b = H::open_gh(cx, &[], "githu");
    let r = b.view(cx, |v| {
        (
            v.panel().result.items.len(),
            v.panel().result.completion.len(),
        )
    });
    assert!(r.0 >= 1 && r.1 > 0);
    let asks = |kind: Option<ScopeKind>, cx: &mut TestAppContext| {
        b.update(cx, |v, _, _| {
            v.panel.scope = kind.map(|kind| SearchScope {
                kind,
                name: "Notes".into(),
                host: String::new(),
                url: String::new(),
                engine_id: None,
                provider_id: Some("notes".into()),
                custom_site_id: None,
                brand_color: None,
            });
            let state = Arc::clone(&v.state);
            v.panel.remote_request(&state, &v.window_id).is_some()
        })
    };
    assert!(asks(None, cx) && !asks(Some(ScopeKind::History), cx));
    assert!(!asks(Some(ScopeKind::Provider), cx) && asks(None, cx));
    let site_asks = |custom_site_id: Option<&str>, cx: &mut TestAppContext| {
        b.update(cx, |v, _, _| {
            v.panel.scope = Some(SearchScope {
                kind: ScopeKind::Site,
                name: "Intranet".into(),
                host: "intranet.example".into(),
                url: "https://intranet.example/search?q=%s".into(),
                engine_id: None,
                provider_id: None,
                custom_site_id: custom_site_id.map(str::to_owned),
                brand_color: None,
            });
            let state = Arc::clone(&v.state);
            let asked = v.panel.remote_request(&state, &v.window_id).is_some();
            v.panel.scope = None;
            asked
        })
    };
    assert!(site_asks(None, cx) && !site_asks(Some("site-intranet"), cx));

    let comp =
        |cx: &mut TestAppContext| b.read(cx, |v, cx| v.panel().input.read(cx).has_completion());
    let typed = b.read(cx, |v, cx| v.panel().input.read(cx).typed().to_owned());
    assert!(typed == "githu" && comp(cx));
    b.keys(cx, "backspace");
    assert!(!comp(cx));
    b.typed(cx, "b");
    assert!(comp(cx));
    b.keys_all(cx, "down up enter");
    let calls = b.host.calls();
    assert!(b.active_tab().url.contains("github.com"), "{calls:?}");
}

#[gpui::test]
fn tab_fills_a_title_match_and_leaves_the_url_editable(cx: &mut TestAppContext) {
    let url = "https://github.com/example/shadowroom/tree/main?view=full#guide";
    let b = H::open_gh(cx, &[(url, "Shadowroom guide")], "shadowroom");
    let before = b.active_tab().url;
    assert_eq!(b.panel_text(cx), "shadowroom");
    b.keys(cx, "tab");
    assert_eq!(b.panel_text(cx), url);
    assert_eq!(b.active_tab().url, before);
    b.typed(cx, "-two");
    assert_eq!(b.panel_text(cx), format!("{url}-two"));
    b.keys(cx, "enter");
    assert_eq!(b.active_tab().url, format!("{url}-two"));
}

#[gpui::test]
fn tab_fills_the_highlighted_open_tab_without_switching(cx: &mut TestAppContext) {
    let b = H::open(cx);
    let first = b.active();
    b.visit(cx, ARDIA_GH, "Ardia on GitHub");
    b.new_tab(cx, "https://github.com/");
    let target = b.new_tab(cx, ARDIA_GH);
    b.activate(cx, &first);
    b.keys(cx, "cmd-l");
    b.typed(cx, "github");
    let index = b.view(cx, |v| {
        use ardia_state::omnibox::suggest::Suggestion;
        v.panel()
            .result
            .items
            .iter()
            .position(
                |row| matches!(row, Suggestion::Page { tab_id: Some(id), .. } if id == &target),
            )
            .expect("the open tab is a suggestion")
    });
    assert!(
        index > 0,
        "the open page must be below the site search offer"
    );
    for _ in 0..index {
        b.keys(cx, "down");
    }
    assert_eq!(b.panel_sel(cx), index);
    b.keys(cx, "tab");
    assert_eq!(b.panel_text(cx), ARDIA_GH);
    assert_eq!(b.view(cx, |v| v.panel().typed().to_owned()), ARDIA_GH);
    assert_eq!(b.active(), first);
}

#[gpui::test]
fn a_typed_path_shows_and_opens_one_segment(cx: &mut TestAppContext) {
    let b = H::open_gh(
        cx,
        &[("https://github.com/rust-lang/rust/issues", "Issues")],
        "github.com/ru",
    );
    assert_eq!(b.panel_text(cx), "github.com/rust-lang/");
    b.keys(cx, "enter");
    assert_eq!(b.active_tab().url, "https://github.com/rust-lang/");
}

#[gpui::test]
fn custom_site_search_tab_to_search_uses_site_url_while_keeping_google_default(
    cx: &mut TestAppContext,
) {
    let b = H::open_gh(cx, &[("https://prshv.com/", "Prshv")], "");
    b.set(
        cx,
        "customSiteSearches",
        serde_json::json!([{
            "id": "site-prshv",
            "name": "Prshv",
            "keyword": "p",
            "url": "https://prshv.com/search?q=%s",
            "brandColor": "#6366F1"
        }]),
    );
    b.typed(cx, "prshv.com");
    super::omnibox_hooks::let_typing_pause(cx);
    assert!(
        !b.host.take_suggestion_asks().is_empty(),
        "typing outside a scope asks the default engine"
    );
    b.keys(cx, "tab");
    let scope = b.view(cx, |v| v.panel().scope.clone()).expect("scope");
    assert_eq!(scope.kind, ScopeKind::Site);
    assert_eq!(scope.name, "Prshv");
    assert_eq!(scope.custom_site_id.as_deref(), Some("site-prshv"));
    assert_eq!(scope.brand_color.as_deref(), Some("#6366F1"));
    b.host.take_suggestion_asks();
    b.typed(cx, "test xyz");
    super::omnibox_hooks::let_typing_pause(cx);
    let leaked: Vec<String> = b
        .host
        .take_suggestion_asks()
        .into_iter()
        .map(|ask| ask.url)
        .collect();
    assert!(
        leaked.is_empty(),
        "a custom site query reached a suggestion endpoint: {leaked:?}"
    );
    let asks_in_scope = b.update(cx, |v, _, _| {
        let state = Arc::clone(&v.state);
        v.panel.remote_request(&state, &v.window_id).is_some()
    });
    assert!(!asks_in_scope);
    b.keys(cx, "enter");
    assert_eq!(b.active_tab().url, "https://prshv.com/search?q=test%20xyz");
    assert_eq!(b.state().default_search_engine().id, "google");
}

#[gpui::test]
fn control_n_and_p_walk_the_command_bar_suggestions(cx: &mut TestAppContext) {
    cx.update(|cx| crate::platform::set(ardia_state::platform::Platform::Mac, cx));
    let zed = [("https://github.com/zed-industries/zed", "Zed on GitHub")];
    let b = H::open_gh(cx, &zed, "github");
    let (rows, first) = b.view(cx, |v| {
        (v.panel().result.items.len(), v.panel().selected_index())
    });
    assert!(rows >= 2, "{rows} rows");
    let sel = |cx: &mut TestAppContext| b.read(cx, |v, cx| v.panel().input.read(cx).selection());
    let caret = sel(cx);
    for (key, expected) in [("ctrl-n", first + 1), ("ctrl-p", first), ("ctrl-v", first)] {
        b.keys(cx, key);
        assert_eq!(b.panel_sel(cx), expected, "{key}");
    }
    assert!(b.panel_text(cx).starts_with("github") && sel(cx).start <= caret.end);
}

#[gpui::test]
fn late_rows_wait_while_the_pointer_is_over_the_list(cx: &mut TestAppContext) {
    let b = H::open_gh(cx, &[], "githu");
    let keys = |cx: &mut TestAppContext| {
        b.view(cx, |v| {
            let items = &v.panel().result.items;
            items.iter().map(|s| s.key()).collect::<Vec<_>>()
        })
    };
    let before = keys(cx);
    assert!(!before.is_empty());
    let late = |cx: &mut TestAppContext, body: &'static str| {
        b.update(cx, |v, _, cx| {
            let (s, w) = (Arc::clone(&v.state), v.window_id.clone());
            let ask = v.panel.begin_remote(&s, &w).expect("req");
            v.panel.take_remote(&ask, Some(body), &s, &w, 0, cx);
        });
    };
    let hover = |cx: &mut TestAppContext, o| {
        b.update(cx, |v, w, cx| v.panel_msg(PanelMsg::RowsHovered(o), w, cx))
    };
    let held = |cx: &mut TestAppContext| b.view(cx, |v| v.panel().rows_held());
    hover(cx, true);
    late(cx, r#"["githu",["github desktop","github copilot"]]"#);
    assert!(keys(cx) == before && held(cx));
    b.keys(cx, "down");
    let released = keys(cx);
    assert!(released != before && released.get(b.panel_sel(cx)) == before.get(1));
    late(cx, r#"["githu",["github desktop"]]"#);
    assert!(!held(cx));
    hover(cx, false);
    hover(cx, true);
    let shown = keys(cx);
    let more = r#"["githu",["github desktop","github copilot","github status"]]"#;
    late(cx, more);
    assert_eq!(keys(cx), shown);
    hover(cx, false);
    assert!(keys(cx) != shown && !held(cx));
}

#[gpui::test]
fn folder_title_alignment_and_multiline_names(cx: &mut TestAppContext) {
    use layout::sidebar as sb;
    let b = H::open(cx);
    let [first, second, lines] = b.hosts(cx, ["one", "two", "lines"]);
    b.group(cx, vec![first, second], "Kyrra");
    b.redraw(cx);
    let dx = f32::from(b.rect(cx, "folder-title").origin.x - b.rect(cx, "group-header").origin.x);
    let want = sb::ROW_CONTENT_LEFT + sb::ROW_FAVICON + sb::ROW_TITLE_GAP;
    assert_eq!(dx, want);
    let gap = sb::ROW_TITLE_GAP + crate::primitives::fade_label::LABEL_CELL_INSET;
    assert_eq!(gap, sb::DIA_ROW_TITLE_GAP);
    b.group(cx, vec![lines], "Work\nReading");
    b.redraw(cx);
    assert!(b.shown(cx, "sidebar"));
}

#[gpui::test]
fn closing_and_reopening_tabs_from_the_keyboard(cx: &mut TestAppContext) {
    cx.update(|cx| crate::platform::set(ardia_state::platform::Platform::Mac, cx));
    let b = H::open(cx);
    b.hosts(cx, ["one", "two"]);
    assert_eq!(b.tab_count(), 3);
    b.keys(cx, "cmd-w");
    assert_eq!(b.tab_count(), 2);
    b.keys(cx, "shift-cmd-t");
    let reopened = b.active_tab();
    assert!(b.tab_count() == 3 && reopened.url.contains("two.example"));
    let update = ardia_state::actions::PageUpdate {
        url: Some(reopened.url),
        ..Default::default()
    };
    let tab = reopened.id;
    b.act(cx, Action::UpdatePage { tab, update });
    b.keys(cx, "cmd-1");
    assert!(b.active_tab().url.contains("example.com"));
    b.keys(cx, "ctrl-tab");
    b.send(cx, Msg::command(crate::sidebar::tab_switcher::COMMIT_ID));
    assert!(b.active_tab().url.contains("two.example"));
}

#[gpui::test]
fn command_s_hides_the_sidebar_and_the_edge_peeks_it_back(cx: &mut TestAppContext) {
    let _mac = super::support::DrawnPlatform::on(cx, ardia_state::platform::Platform::Mac);
    let b = H::open(cx);
    b.hide_sidebar(cx);
    let hidden = !b.state().sidebar_shown(b.window.as_str()) && !b.shown(cx, "sidebar");
    assert!(hidden && b.lights_hidden(cx) && b.rect(cx, "content-card").origin.x == px(9.));
    b.update(cx, |v, w, cx| {
        v.handle(Msg::EdgeHover(true), w, cx);
        if w.is_window_hovered() {
            assert!(!v.sidebar_edge.peek.gate.is_out());
        }
        v.handle(Msg::EdgeHover(false), w, cx);
        v.handle(Msg::EdgeHover(true), w, cx);
        v.peek.snap(1.0);
    });
    b.redraw(cx);
    let peek = b.rect(cx, "peek-sidebar").origin;
    assert!(peek == point(px(9.), px(9.)) && b.win().chrome.sidebar_peeking);
    b.keys(cx, "cmd-s");
    assert!(b.state().sidebar_shown(b.window.as_str()));
}

#[gpui::test]
fn the_sidebar_peek_closes_as_soon_as_the_pointer_leaves(cx: &mut TestAppContext) {
    let b = H::open(cx);
    b.hide_sidebar(cx);
    b.edges(cx, &[false, true, false]);
    assert!(b.win().chrome.sidebar_peeking);
    b.edges(cx, &[true]);
    advance(cx, 250);
    assert!(b.win().chrome.sidebar_peeking);
    b.edges(cx, &[false]);
    assert!(!b.win().chrome.sidebar_peeking);
}

#[gpui::test]
fn tab_layouts_swap_and_top_strip_hides_cleanly(cx: &mut TestAppContext) {
    let b = H::open(cx);
    let cy = |cx: &mut TestAppContext| b.rect(cx, "content-card").origin.y;
    b.keys(cx, "shift-cmd-s");
    assert!(b.shown(cx, "tab-strip") && !b.shown(cx, "sidebar") && cy(cx) == px(42.));
    b.hide_sidebar(cx);
    assert!(!b.shown(cx, "tab-strip") && b.lights_hidden(cx) && cy(cx) == px(9.));

    let b = H::open(cx);
    b.keys_all(cx, "shift-cmd-s shift-cmd-s");
    assert!(b.shown(cx, "sidebar"));
    b.set(cx, "addressBar", "sidebar");
    assert!(!b.shown(cx, "toolbar") && b.rect(cx, "content-card").origin.y == px(9.));
    let layout = b.view(cx, |v| v.chrome_layout().map(|l| l.layout));
    assert_eq!(layout, Some(EffectiveLayout::ArcSidebar));
}

#[gpui::test]
fn a_calendar_alert_sits_beside_the_tile_then_in_the_page_corner_once_the_sidebar_hides(
    cx: &mut TestAppContext,
) {
    use crate::live::{CalendarEvent, CalendarView};

    let browser = Browser::open_with(cx, |host| {
        host.dispatch(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("addressBar", "sidebar"),
            from_sync: false,
        });
        host.stage(|data| {
            data.calendar = Some(std::sync::Arc::new(CalendarView {
                alert: Some(CalendarEvent {
                    occurrence: "appointment".into(),
                    title: "Appointment".into(),
                    ..CalendarEvent::default()
                }),
                ..CalendarView::default()
            }));
        });
    });
    let page = browser.active();
    let calendar = browser.new_tab(cx, "https://calendar.google.com/calendar/u/0/r");
    browser.pin_tabs(
        cx,
        vec![calendar.clone()],
        Some(ardia_state::model::TabPin::TILE),
    );
    browser.activate_tab(cx, &page);
    assert_eq!(browser.active(), page);
    cx.executor()
        .advance_clock(crate::live::views::ALERT_APPEAR + std::time::Duration::from_millis(1));
    browser.redraw(cx);
    browser.redraw(cx);

    let sidebar = browser.drawn(cx, "sidebar");
    let tile_selector: &'static str =
        Box::leak(format!("tile:{}", calendar.as_str()).into_boxed_str());
    let tile = browser.drawn(cx, tile_selector);
    let docked = browser.drawn(cx, "meeting-alert");
    assert_eq!(
        docked.left() - sidebar.right(),
        px(crate::sidebar::hover_card::GAP)
    );
    let above_tile = tile.top() - docked.top();
    assert!(
        above_tile > px(0.) && above_tile <= px(4.),
        "{above_tile:?}"
    );

    motion_clock::step_by_hand();
    browser.toggle_sidebar(cx);
    browser.redraw(cx);
    motion_clock::advance(std::time::Duration::from_secs(2));
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    browser.redraw(cx);
    browser.redraw(cx);
    motion_clock::run_freely();
    assert!(browser.bounds(cx, "sidebar").is_none());

    let content = browser.drawn(cx, "content-card");
    let alert = browser.drawn(cx, "meeting-alert");
    let close = browser.drawn(cx, "meeting-alert-ignore");
    let view = browser.drawn(cx, "meeting-alert-view");
    let edge = browser
        .bounds(cx, "caption-corner-plate")
        .map_or(content.top(), |plate| plate.bottom());
    assert_eq!(alert.top() - edge, px(8.));
    assert_eq!(content.right() - alert.right(), px(8.));
    assert_eq!(close.top() - alert.top(), px(8.));
    assert_eq!(alert.right() - close.right(), px(8.));
    assert_eq!(alert.right() - view.right(), px(12.));
    assert_eq!(alert.bottom() - view.bottom(), px(12.));

    browser.click(cx, "meeting-alert-view");
    assert_eq!(browser.active(), calendar);
}

#[gpui::test]
fn with_top_tabs_and_no_calendar_tile_the_alert_sits_below_the_toolbar_in_the_page_corner(
    cx: &mut TestAppContext,
) {
    use crate::live::{CalendarEvent, CalendarView};

    let browser = Browser::open_with(cx, |host| {
        host.stage(|data| {
            data.calendar = Some(std::sync::Arc::new(CalendarView {
                alert: Some(CalendarEvent {
                    occurrence: "standup".into(),
                    title: "Standup".into(),
                    ..CalendarEvent::default()
                }),
                ..CalendarView::default()
            }));
        });
    });
    browser.keys(cx, "shift-cmd-s");
    cx.executor()
        .advance_clock(crate::live::views::ALERT_APPEAR + std::time::Duration::from_millis(1));
    browser.redraw(cx);
    browser.redraw(cx);
    assert!(browser.bounds(cx, "tab-strip").is_some());
    assert!(browser.bounds(cx, "sidebar").is_none());

    let content = browser.drawn(cx, "content-card");
    let toolbar = browser.drawn(cx, "toolbar");
    let alert = browser.drawn(cx, "meeting-alert");
    assert_eq!(alert.top() - toolbar.bottom(), px(8.));
    assert_eq!(content.right() - alert.right(), px(8.));
}

#[gpui::test]
fn switching_profiles_repaints_the_backdrop_and_the_tabs(cx: &mut TestAppContext) {
    cx.update(|cx| crate::platform::set(ardia_state::platform::Platform::Mac, cx));
    let b = H::open(cx);
    b.create_profile(cx, "Work", ProfileColor::Green);
    let top = |cx: &mut TestAppContext| b.view(cx, |v| v.backdrop().target().expect("bg").top);
    let before = top(cx);
    b.keys(cx, "ctrl-2");
    let order = b.state().profile_order.clone();
    assert!(b.win().profile_id == order[1] && before != top(cx) && b.tab_count() == 1);
    b.keys(cx, "ctrl-1");
    assert_eq!(b.win().profile_id, order[0]);
}

#[gpui::test]
fn divider_actions_clear_and_tidy_tabs_with_undo_toasts(cx: &mut TestAppContext) {
    let b = H::open(cx);
    b.hosts(cx, ["one", "two", "three"]);
    assert_eq!(b.tab_count(), 4);
    b.hover_divider(cx);
    b.click(cx, "clear-unpinned");
    let toasts = b.toasts();
    assert!(b.tab_count() == 1 && toasts.len() == 1);
    assert!(toasts[0].message == "Cleared 3 Tabs" && b.shown(cx, "toasts"));
    b.keys(cx, "shift-cmd-k");
    assert_eq!(b.tab_count(), 1);
    b.toast_action(cx, toasts[0].id, "undoClearTabs");
    assert!(b.tab_count() == 4 && b.toasts().is_empty());

    let b = H::open(cx);
    b.new_tab(cx, "https://github.com/a");
    b.new_tab(cx, "https://github.com/b");
    b.hosts(cx, ["one", "two", "three", "four", "five"]);
    assert!(!b.shown(cx, "tidy-tabs"));
    b.set(cx, "tidyTabs", true);
    b.hover_divider(cx);
    b.click(cx, "tidy-tabs");
    let toasts = b.toasts();
    assert!(b.state().groups.len() == 1 && toasts.len() == 1 && !b.shown(cx, "tidy-tabs"));
    assert_eq!(toasts[0].message, "Tidied 2 Tabs into 1 Group");
    let cmd = toasts[0].action.as_deref().unwrap_or_default();
    b.toast_action(cx, toasts[0].id, cmd);
    assert!(b.state().groups.is_empty());
}

#[gpui::test]
fn toasts_expire_stack_and_dismiss_with_their_tabs(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let b = H::open(cx);
    b.keys(cx, "shift-cmd-c");
    let clip = cx.read_from_clipboard().and_then(|i| i.text());
    assert!(b.toasts().len() == 1 && clip.as_deref() == Some(START_URL));
    arrive(&b, cx);
    expire(cx, TOAST_MS as u64);
    assert!(b.toasts().is_empty());

    b.keys_all(cx, "shift-cmd-c shift-cmd-c");
    let shown = b.toasts();
    assert!(shown.len() == 1 && shown[0].icon.as_deref() == Some(COPIED_ICON));
    let opened = b.open_behind_toasted(cx, "https://opened.example/");
    assert_eq!(b.toasts().len(), 2);
    b.redraw(cx);
    let page = b.rect(cx, "page");
    let bars = [b.bounds(cx, "toolbar"), b.bounds(cx, "bookmarks-bar")]
        .into_iter()
        .flatten()
        .map(|bar| bar.bottom())
        .fold(page.top(), Pixels::max);
    let (first, second) = (b.rect(cx, "toast-slot:0"), b.rect(cx, "toast-slot:1"));
    let margin = px(layout::panel::POPOVER_MARGIN);
    let window_centre = b
        .view(cx, |view| {
            view.chrome_layout().map(|layout| layout.width / 2.0)
        })
        .map(crate::scale::px)
        .expect("a laid out window");
    for slot in [first, second] {
        assert!((slot.center().x - window_centre).abs() <= px(1.0));
    }
    assert!((first.top() - (bars + margin)).abs() <= px(1.0) && second.top() >= first.bottom());
    assert_eq!(first.size.height, px(tokens::toast_layout::CAPSULE_HEIGHT));
    b.click(cx, "new-tab-toast");
    assert!(b.active() == opened && b.toasts().iter().all(|t| opened_tab(t).is_none()));

    let b = H::open(cx);
    let shown_tab = b.open_behind_toasted(cx, "https://shown.example/");
    assert_eq!(b.toasts().len(), 1);
    b.activate(cx, &shown_tab);
    b.redraw(cx);
    assert!(b.toasts().is_empty());
    let closed_tab = b.open_behind_toasted(cx, "https://closed.example/");
    assert_eq!(b.toasts().len(), 1);
    let act = Action::CloseTabs {
        tabs: vec![closed_tab],
        last_closes_window: false,
    };
    b.act(cx, act);
    b.redraw(cx);
    assert!(b.toasts().is_empty());
}

#[gpui::test]
fn toast_focus_pointer_holds_and_stacking_timers(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let b = H::open(cx);
    let now = motion_clock::now_ms();
    let mut toast = mk_toast(4242, "“Spinner” is using a lot of power", now, Some(20_000));
    toast.action = Some("busyTab:4242".into());
    toast.icon = Some("bolt.fill".into());
    let window = b.window.clone();
    b.update(cx, |v, w, cx| {
        w.focus(&v.focus, cx);
        v.handle(Msg::Store(Action::PushToast { window, toast }), w, cx)
    });
    assert!(b.toast_ids().contains(&4242));
    arrive(&b, cx);
    let focused = |cx: &mut TestAppContext| b.view(cx, |v| v.ui().toast_hold.focused);
    b.keys(cx, "tab");
    assert_eq!(focused(cx), Some(4242));
    advance(cx, 30_000);
    assert!(b.toast_ids().contains(&4242));
    b.keys(cx, "tab");
    assert_eq!(focused(cx), Some(4242));
    b.update(cx, |v, w, cx| w.focus(&v.focus, cx));
    let hold = b.view(cx, |v| v.ui().toast_hold);
    assert!(
        hold.focused.is_none() && hold.restarted(4242).is_some() && b.toast_ids().contains(&4242)
    );
    expire(cx, 30_000);
    assert!(!b.toast_ids().contains(&4242));

    let b = H::open(cx);
    let now = motion_clock::now_ms();
    let make = |id: u64, life| {
        let mut t = mk_toast(id, format!("toast {id}"), now, Some(life));
        t.action = Some(format!("busyTab:{id}"));
        t
    };
    let hold_ptr = |cx: &mut TestAppContext, held| {
        let (id, by) = (5001, HoldBy::Pointer);
        b.send(cx, Msg::ToastHeld { id, by, held });
    };
    b.push_toast(cx, make(5001, 60_000));
    hold_ptr(cx, true);
    b.push_toast(cx, make(5002, 4_000));
    assert_eq!(b.toast_ids(), vec![5001, 5002]);
    assert_eq!(b.view(cx, |v| v.ui().toast_hold.hovered), Some(5001));
    arrive(&b, cx);
    expire(cx, 10_000);
    assert_eq!(b.toast_ids(), vec![5001]);
    hold_ptr(cx, false);
    expire(cx, 61_000);
    assert!(b.toast_ids().is_empty());
}

#[gpui::test]
fn pins_groups_and_splits_reshape_the_sidebar(cx: &mut TestAppContext) {
    let b = H::open(cx);
    let first = b.active();
    let [second, third] = b.hosts(cx, ["two", "three"]);
    b.keys(cx, "cmd-1");
    assert_eq!(b.active(), first);
    b.update(cx, |v, w, cx| v.run_command("togglePin", w, cx));
    assert!(b.tab(&first).is_pinned() && (b.shown(cx, "pinned-grid") || b.shown(cx, "sidebar")));
    b.group(cx, vec![second.clone(), third.clone()], "Reading");
    let sections = crate::sidebar::model::sections(&b.state(), b.window.as_str());
    assert!(sections.tiles.len() == 1 && sections.unpinned.iter().any(
        |e| matches!(e, crate::sidebar::model::Entry::Group { group, .. } if group.name == "Reading")
    ));
    let tabs = vec![second.clone(), third.clone()];
    b.act(cx, Action::RemoveFromGroups { tabs });
    b.split(cx, vec![second.clone(), third]);
    b.activate(cx, &second);
    let sx = b.rect(cx, "split-view").origin.x;
    assert_eq!(sx, b.rect(cx, "content-card").origin.x);
    let id = b.state().split_of(second.as_str()).expect("s").id.clone();
    let drag = Msg::SplitDrag {
        split: id.clone(),
        handle: 0,
        fraction: 0.7,
    };
    b.send(cx, drag);
    let first_size = b.state().split(id.as_str()).expect("split").slots[0].size();
    assert!((first_size - 0.7).abs() < 1e-6, "{first_size}");
}

#[gpui::test]
fn popovers_open_stay_clickable_and_close_on_outside_click(cx: &mut TestAppContext) {
    let b = H::open(cx);
    b.add_download(cx, "d-1", "file.zip", "/tmp/file.zip", "application/zip");
    b.click(cx, "downloads-button");
    assert!(b.shown(cx, "downloads-popover"));
    let (id, command) = ("d-1".to_owned(), DownloadCommand::Pause);
    b.send(cx, Msg::Download { id, command });
    let id = "d-1".to_owned();
    assert!(b.has_call(&HostCall::Download { id, command }));
    b.keys(cx, "escape");
    assert!(b.win().chrome.popover.is_none());

    b.send(cx, Msg::TogglePopover(Popover::SiteControls));
    assert!(b.shown(cx, "site-controls"));
    let active = b.active();
    let (tab, step) = (active.clone(), 1);
    b.send(cx, Msg::Zoom { tab, step });
    assert_eq!(b.zoom(&active), 1.1);
    b.keys(cx, "cmd-0");
    assert_eq!(b.zoom(&active), 1.0);
    b.click(cx, "site-controls");
    assert!(b.shown(cx, "site-controls"));
    b.click(cx, "sidebar-empty");
    assert!(b.win().chrome.popover.is_none() && b.shown(cx, "site-controls"));
    let wait = crate::primitives::tokens::duration::FAST + Duration::from_millis(20);
    cx.executor().advance_clock(wait);
    b.redraw(cx);
    assert!(!b.shown(cx, "site-controls") && b.active() == active);
}

#[gpui::test]
fn find_in_page_counts_steps_follows_active_tab_and_clears(cx: &mut TestAppContext) {
    let b = H::open(cx);
    b.keys(cx, "cmd-f");
    assert!(b.shown(cx, "find-bar"));
    b.typed(cx, "docs");
    let first = b.active();
    let find = b.tab(&first).live.find;
    assert!(find.open && find.query == "docs" && find.count == Some(3) && find.active == 1);
    for (key, active) in [("enter", 2), ("shift-enter", 1)] {
        b.keys(cx, key);
        assert_eq!(b.tab(&first).live.find.active, active);
    }
    b.keys(cx, "escape");
    assert!(!b.tab(&first).live.find.open && b.has_call(&HostCall::StopFinding(first.clone())));

    b.keys(cx, "cmd-f");
    b.typed(cx, "alpha");
    let second = b.new_tab(cx, "https://second.example");
    b.keys(cx, "cmd-f");
    b.typed(cx, "beta");
    b.activate(cx, &first);
    let shown = b.read(cx, |v, cx| v.find_input.read(cx).text().to_owned());
    assert_eq!(shown, "alpha");
    b.keys_all(cx, "cmd-f backspace");
    let find = b.tab(&first).live.find;
    assert!(find.open && find.query.is_empty() && b.has_call(&HostCall::StopFinding(first)));
    assert_eq!(b.tab(&second).live.find.query, "beta");
}

#[gpui::test]
fn tab_context_menu_renames_mutes_and_top_strip_renames(cx: &mut TestAppContext) {
    let b = H::open(cx);
    let active = b.active();
    let target = (MenuTarget::Tab(active.clone()), point(px(60.), px(80.)));
    b.send(cx, Msg::Menu(Some(target)));
    assert!(b.shown(cx, "context-menu"));
    b.start_rename(cx, &active);
    assert!(!b.shown(cx, "context-menu"));
    b.submit(cx, "Docs Home");
    assert_eq!(b.tab(&active).custom_title.as_deref(), Some("Docs Home"));
    let (tab, muted) = (active.clone(), true);
    b.send(cx, Msg::Mute { tab, muted });
    assert!(b.tab(&active).muted);

    let b = H::open(cx);
    b.keys(cx, "shift-cmd-s");
    let tab = b.active();
    b.start_rename(cx, &tab);
    assert!(b.shown(cx, "rename-input"));
    b.submit(cx, "Strip");
    assert_eq!(b.tab(&tab).custom_title.as_deref(), Some("Strip"));
}

#[gpui::test]
fn site_prompts_sidebar_resize_and_peek_card(cx: &mut TestAppContext) {
    let b = H::open(cx);
    let active = b.active();
    let prompt = SitePrompt::Permission {
        kind: PermissionKind::Camera,
        origin: "https://meet.example".into(),
    };
    let (tab, prompts) = (active.clone(), vec![prompt]);
    b.act(cx, Action::SetPrompts { tab, prompts });
    assert!(b.shown(cx, "site-prompts"));
    let request = crate::popovers::prompts::request_id(&b.tab(&active), 0);
    let perm = Msg::Permission {
        request,
        result: PermissionResult::Accept,
        remember: true,
    };
    b.send(cx, perm);
    assert!(b.host.calls().iter().any(|c| matches!(
        c,
        HostCall::Permission { request, result: PermissionResult::Accept, .. } if request.ends_with("#0")
    )));

    let resize = |cx: &mut TestAppContext, width: f32| {
        b.update(cx, |v, w, cx| {
            v.handle(Msg::SidebarWidth(width), w, cx);
            v.handle(Msg::SidebarResized, w, cx)
        });
    };
    resize(cx, 260.0);
    assert_eq!(b.state().settings.sidebar_width, 260.0);
    assert_eq!(b.rect(cx, "sidebar").size.width, px(260.));
    resize(cx, 20.0);
    let min_w = f64::from(layout::SIDEBAR_MIN_WIDTH);
    assert_eq!(b.state().settings.sidebar_width, min_w);

    let open_peek = |cx: &mut TestAppContext, url: &str| {
        let act = Action::OpenPeek {
            window: b.window.clone(),
            url: url.into(),
            source: None,
        };
        b.act(cx, act);
    };
    open_peek(cx, "https://peek.example");
    assert!(b.shown(cx, "peek-overlay"));
    b.keys(cx, "escape");
    assert!(!b.shown(cx, "peek-overlay"));
    let before = b.tab_count();
    open_peek(cx, "https://kept.example");
    b.keys(cx, "cmd-o");
    b.settle_peek(cx);
    assert!(!b.shown(cx, "peek-overlay") && b.tab_count() == before + 1);
    assert!(b.active_tab().url.contains("kept.example"));
}

#[gpui::test]
fn native_page_views_mount_receive_clicks_and_focus_panes(cx: &mut TestAppContext) {
    let b = H::open(cx);
    let left = b.active();
    b.set_native(cx, &left, ptr::<u8>(), None);
    let want = Corners {
        bottom_right: px(7.),
        bottom_left: px(7.),
        ..Default::default()
    };
    let got = b.read(cx, |v, cx| v.natives.corners(&left, cx));
    assert!(got == Some(want) && !b.shown(cx, "web-placeholder"));

    b.set_native(cx, &left, ptr::<u16>(), None);
    let center = b.rect(cx, "page").center();
    assert!(cx.hit_test_native_view(b.handle.into(), center).is_some());

    let right = b.new_tab(cx, "https://right.example");
    let raw3 = ptr::<u32>();
    b.set_native(cx, &left, raw3, None);
    b.set_native(cx, &right, raw3 + 64, None);
    b.split(cx, vec![left.clone(), right.clone()]);
    b.activate(cx, &left);
    b.redraw(cx);
    b.update(cx, |v, w, cx| {
        w.focus(&v.natives.focus_handle(&right, cx).expect("pane"), cx)
    });
    b.redraw(cx);
    assert_eq!(b.active(), right);
}

#[gpui::test]
fn the_native_page_corner_nests_in_the_window_corner_at_every_page_frame(cx: &mut TestAppContext) {
    let b = H::open(cx);
    let tab = b.active();
    b.set_native(cx, &tab, ptr::<u8>(), None);
    let same = |radius: f32| Some(crate::WindowCorner::same(radius));
    let full_screen = Some(crate::WindowCorner {
        current: 0.0,
        windowed: 16.0,
    });
    for (window_corner, page_frame, radius, edge) in [
        (same(16.0), 0u8, 0.0, 16.0),
        (same(16.0), 1, 15.0, 16.0),
        (same(16.0), 4, 12.0, 16.0),
        (same(16.0), 9, 7.0, 16.0),
        (same(16.0), 12, 4.0, 16.0),
        (same(26.0), 9, 17.0, 26.0),
        (same(26.0), 12, 14.0, 26.0),
        (
            Some(crate::WindowCorner {
                current: 8.0,
                windowed: 16.0,
            }),
            9,
            7.0,
            8.0,
        ),
        (full_screen, 9, 7.0, 0.0),
        (full_screen, 0, 0.0, 0.0),
        (None, 9, 7.0, 16.0),
    ] {
        b.host.set_window_corner(window_corner);
        b.set(cx, "pageFrame", page_frame);
        b.redraw(cx);
        let (inset, laid, laid_edge, corners) = b.read(cx, |v, cx| {
            let layout = v.chrome_layout().expect("laid out");
            let corners = v.natives.corners(&tab, cx).expect("the page is mounted");
            let frame = &layout.frame;
            (
                frame.inset,
                frame.radius,
                layout.window_edge_radius,
                corners,
            )
        });
        let case = format!("window {window_corner:?} frame {page_frame}");
        assert_eq!(inset, f32::from(page_frame), "{case}");
        assert_eq!(laid, radius, "{case}");
        assert_eq!(laid_edge, edge, "{case}");
        let bottom = (corners.bottom_left, corners.bottom_right);
        assert_eq!(bottom, (px(radius), px(radius)), "{case}");
    }
}

#[gpui::test]
fn a_rebound_shift_and_base_key_fires_on_its_symbol_where_the_layout_is_known(
    cx: &mut TestAppContext,
) {
    let b = H::open(cx);
    let tab = b.active();
    let mac = Platform::current().is_mac();
    b.rebind(cx, "zoomIn", "⇧⌘=");
    b.keys(cx, "cmd-+");
    assert_eq!(b.zoom(&tab), if mac { 1.1 } else { 1.0 });
    b.keys(cx, "cmd-=");
    assert_eq!(b.zoom(&tab) > 1.0, mac);
}

#[gpui::test]
fn shifted_shortcuts_follow_active_keyboard_layout_and_exact_symbols(cx: &mut TestAppContext) {
    let b = H::open(cx);
    let tab = b.active();
    b.rebind(cx, "zoomIn", "⇧⌘7");
    b.keys(cx, "cmd-/");
    assert_eq!(b.zoom(&tab), 1.0);
    let norwegian = ShiftLayer::from_keys([('7', '/'), ('0', '='), ('+', '?')]);
    assert!(set_shift(cx, norwegian.clone()) && !set_shift(cx, norwegian));
    b.redraw(cx);
    b.keys(cx, "cmd-/");
    assert_eq!(b.zoom(&tab), 1.1);

    let b = H::open(cx);
    let tab = b.active();
    set_shift(cx, ShiftLayer::us());
    b.rebind(cx, "zoomIn", "⇧⌘[");
    b.rebind(cx, "zoomOut", "⇧⌘{");
    b.keys(cx, "cmd-{");
    assert!(b.zoom(&tab) < 1.0);

    let b = H::open(cx);
    b.hosts(cx, ["two", "three"]);
    let before = b.active();
    let azerty = ShiftLayer::from_keys([('&', '1'), ('é', '2'), ('-', '_'), ('=', '+')]);
    set_shift(cx, azerty.clone());
    b.redraw(cx);
    super::capture::capture_calls(&b);
    b.keys(cx, "cmd-2");
    let offered = ardia_state::commands::Command::Capture.refusal().is_none();
    let captured = !super::capture::capture_calls(&b).is_empty();
    assert_eq!(captured, offered);
    assert_eq!(
        b.active() == before,
        offered,
        "Select Tab 2 takes the press only where Capture isn't offered"
    );

    let b = H::open(cx);
    b.hosts(cx, ["two", "three"]);
    let tab = b.active();
    set_shift(cx, azerty);
    b.rebind(cx, "zoomIn", "⇧⌘2");
    b.keys(cx, "cmd-2");
    assert_eq!(b.active(), tab, "Zoom In's own ⇧⌘2 beats Select Tab 2");
    assert_eq!(b.zoom(&tab), 1.1);
}

#[gpui::test]
fn every_core_shortcut_and_zoom_key_reaches_its_command(cx: &mut TestAppContext) {
    let b = H::open(cx);
    let tab = b.active();
    let before = b.state().window_order.len();
    b.keys(cx, "cmd-n");
    assert_eq!(b.state().window_order.len(), before + 1);
    for (keys, kind) in [
        ("shift-cmd-n", WindowKind::Incognito),
        ("alt-cmd-n", WindowKind::LittleArdia),
    ] {
        b.keys(cx, keys);
        assert!(b.state().windows.values().any(|w| w.kind == kind));
    }
    b.keys_all(cx, "cmd-r shift-cmd-r cmd-[ cmd-] alt-cmd-i cmd-,");
    let calls = b.host.calls();
    let has = |c| assert!(calls.contains(&c), "{c:?} in {calls:?}");
    for hard in [false, true] {
        let tab = tab.clone();
        has(HostCall::Reload { tab, hard });
    }
    has(HostCall::Back(tab.clone()));
    has(HostCall::Forward(tab.clone()));
    has(HostCall::DevTools(tab.clone()));
    has(HostCall::Utility(crate::UtilityWindowKind::Settings));
    let zooms = if Platform::current() == Platform::Linux {
        "cmd-= cmd-- cmd-+ cmd-0 ctrl-add ctrl-subtract ctrl-add ctrl-0"
    } else {
        "cmd-= cmd-- cmd-+ cmd-0"
    };
    for (i, key) in zooms.split_whitespace().enumerate() {
        b.keys(cx, key);
        assert_eq!(b.zoom(&tab), if i % 2 == 0 { 1.1 } else { 1.0 }, "{key}");
    }
    let mac = Platform::current().is_mac();
    let unbound = if mac { "ctrl-=" } else { "super-=" };
    b.keys(cx, unbound);
    assert_eq!(b.zoom(&tab), 1.0, "{unbound} on {:?}", Platform::current());
    b.keys(cx, "cmd-d");
    let s = b.state();
    let p = b.tab(&tab).profile_id;
    assert!(
        s.bookmarks_of(&p)
            .is_some_and(|t| t.find_url(START_URL).is_some())
    );
    b.keys(cx, "shift-cmd-w");
    assert!(b.has_call(&HostCall::CloseWindow(b.window.clone())));
}

#[gpui::test]
fn control_arrows_step_profiles_and_double_click_empty_opens_tab(cx: &mut TestAppContext) {
    let b = H::open(cx);
    b.create_profile(cx, "Work", ProfileColor::Blue);
    let order = b.state().profile_order.clone();
    for (key, idx) in [("alt-cmd-right", 1), ("alt-cmd-left", 0)] {
        b.keys(cx, key);
        assert_eq!(b.win().profile_id, order[idx]);
    }
    let _ = b.handle.update(cx, |_, w, _| w.remove_window());
    cx.run_until_parked();

    let b = H::open(cx);
    let before = b.tab_count();
    let position = b.rect(cx, "sidebar-empty").center();
    let mut visual = b.visual(cx);
    visual.simulate_click(position, Modifiers::none());
    visual.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        click_count: 2,
        ..Default::default()
    });
    visual.run_until_parked();
    assert_eq!(b.tab_count(), before + 1);
}

#[gpui::test]
fn native_views_move_between_windows_unless_held_in_full_screen(cx: &mut TestAppContext) {
    let raw = 0x4000_0010usize;
    let (b, second_id) = move_native_tab_to_second_window(cx, raw, true);
    b.redraw(cx);
    assert_ne!(owner_of(cx, raw), Some(second_id));
    assert!(matches!(
        set_held_elsewhere(handle_of(raw), false),
        crate::window::native_views::HeldRelease::Deferred(_)
    ));
    cx.run_until_parked();
    assert_eq!(owner_of(cx, raw), Some(second_id));

    let raw2 = ptr::<u64>();
    let (b2, second_id2) = move_native_tab_to_second_window(cx, raw2, false);
    assert_eq!(owner_of(cx, raw2), Some(second_id2));
    b2.redraw(cx);
    assert_eq!(owner_of(cx, raw2), Some(second_id2));
}

#[gpui::test]
fn devtools_follows_engine_dock_layout_instead_of_fixed_right_split(cx: &mut TestAppContext) {
    let b = H::open(cx);
    let tab = b.active();
    let raw = ptr::<u32>();
    b.set_native(cx, &tab, raw, Some(raw + 64));
    let c = b.rect(cx, "page");
    let (w, h) = (f32::from(c.size.width), f32::from(c.size.height));
    let eq =
        |got: Pixels, want: f32| assert!((f32::from(got) - want).abs() < 2.0, "{got:?}!={want}");
    let apply = |cx: &mut TestAppContext, page: Rect| {
        let devtools = rect(0.0, 0.0, w, h);
        b.host
            .set_devtools_layout(tab.clone(), Some(DevToolsLayout { devtools, page }));
        b.host.signal().emit(HostTopics::PAGE);
        cx.run_until_parked();
        b.redraw(cx);
    };

    apply(cx, rect(0.0, 0.0, w, (h * 0.5).round()));
    let (page, dt) = (b.rect(cx, "page-pane"), b.rect(cx, "devtools-pane"));
    eq(page.size.width, w);
    eq(page.size.height, (h * 0.5).round());
    eq(dt.size.width, w);
    eq(dt.size.height, h);

    let dock_w = (w * 0.35).round();
    apply(cx, rect(dock_w, 0.0, w - dock_w, h));
    let left = b.rect(cx, "page-pane");
    eq(left.origin.x - c.origin.x, dock_w);
    eq(left.size.width, w - dock_w);
    eq(left.size.height, h);
}

#[gpui::test]
fn shift_ranges_and_grouped_tab_drop(cx: &mut TestAppContext) {
    let b = H::open(cx);
    let a = b.active();
    let [t_b, c, d, e] = b.hosts(cx, ["b", "c", "d", "e"]);
    b.activate(cx, &c);
    let pick = |cx: &mut TestAppContext, id: &TabId| {
        let (tab, toggle, range) = (id.clone(), false, true);
        b.send(cx, Msg::PickTab { tab, toggle, range });
    };
    pick(cx, &a);
    let sel = b.win().chrome.selection;
    assert!(sel.len() == 3 && sel.contains(&a) && sel.contains(&t_b) && sel.contains(&c));
    pick(cx, &e);
    assert_eq!(b.win().chrome.selection, vec![c, d, e]);

    let b = H::open(cx);
    let [t_b, c, _, _, f] = b.hosts(cx, ["b", "c", "d", "e", "f"]);
    b.group(cx, vec![t_b, c.clone()], "Pair");
    let drop = Msg::DropTab {
        tab: c.clone(),
        before: Some(f.clone()),
        group: None,
        pin: Some(false),
    };
    b.send(cx, drop);
    let state = b.state();
    let order = &state.window(b.window.as_str()).expect("window").tab_ids;
    let at = |id: &TabId| order.iter().position(|t| t == id).expect("listed");
    assert!(
        at(&c) + 1 == at(&f) && state.group_of(c.as_str()).is_none(),
        "{order:?}"
    );
}

#[gpui::test]
fn the_rename_field_takes_option_backspace_and_line_deletes(cx: &mut TestAppContext) {
    cx.update(|cx| crate::platform::set(ardia_state::platform::Platform::Mac, cx));
    let b = H::open(cx);
    let tab = b.active();
    b.start_rename(cx, &tab);
    b.typed(cx, "Team docs.home x");
    b.keys_all(cx, "alt-backspace alt-left cmd-backspace enter");
    assert_eq!(b.tab(&tab).custom_title.as_deref(), Some("docs.home"));
}

#[gpui::test]
fn closing_with_a_download_in_flight_asks_first(cx: &mut TestAppContext) {
    let b = H::open(cx);
    b.add_download(cx, "d-2", "big.iso", "", "");
    let mut visual = b.visual(cx);
    assert!(!visual.simulate_close(), "red button waits");
    visual.run_until_parked();
    let close = HostCall::CloseWindow(b.window.clone());
    assert!(!b.has_call(&close) && b.view(cx, |v| v.confirm_close));
    b.send(cx, Msg::ConfirmClose(true));
    assert!(b.has_call(&close));
}

#[gpui::test]
fn toast_rise_out_updates_and_unpainted_deadline(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for later in [Some(60_000), None] {
        let b = H::open(cx);
        let now = motion_clock::now_ms();
        let progress = |life| mk_toast(6001, "Translating to English…\n40%", now, life);
        b.push_toast(cx, progress(Some(1_000)));
        b.redraw(cx);
        advance(cx, 1_001);
        let leaving = b.view(cx, |v| v.toast_leaving_since(6001));
        b.push_toast(cx, progress(later));
        b.redraw(cx);
        advance(cx, LEAVE_MS as u64 + 50);
        b.redraw(cx);
        let ok = leaving.is_some()
            && b.toast_ids().contains(&6001)
            && b.view(cx, |v| v.toast_leaving_since(6001)).is_none();
        assert!(ok);
    }

    let b = H::open(cx);
    let now = motion_clock::now_ms();
    b.push_toast(cx, mk_toast(6101, "Saved", now, Some(1_000)));
    b.update(cx, |v, _, _| v.forget_toast_paint());
    advance(cx, 1_001);
    let armed = b.view(cx, |v| v.toast_timers_armed());
    advance(cx, 5_000);
    let ok =
        !b.toast_ids().contains(&6101) && (armed, b.view(cx, |v| v.toast_timers_armed())) == (0, 0);
    assert!(ok);
}

#[gpui::test]
fn a_toast_leaves_only_once_the_motion_clock_reaches_its_deadline(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let b = H::open(cx);
    b.push_toast(
        cx,
        mk_toast(6201, "Saved", motion_clock::now_ms(), Some(TOAST_MS)),
    );
    arrive(&b, cx);
    let leaving = |b: &H, cx: &mut TestAppContext| b.view(cx, |v| v.toast_leaving_since(6201));
    executor_only(cx, 10_000);
    b.redraw(cx);
    assert!(
        b.toast_ids().contains(&6201) && leaving(&b, cx).is_none(),
        "executor-only time leaves a toast in place while the motion clock holds"
    );
    advance(cx, TOAST_MS as u64);
    b.redraw(cx);
    assert!(
        leaving(&b, cx).is_some(),
        "the toast leaves once the motion clock reaches its deadline"
    );
    executor_only(cx, LEAVE_MS as u64 + 50);
    b.redraw(cx);
    assert!(
        b.toast_ids().contains(&6201),
        "the leave waits for the motion clock to finish it"
    );
    advance(cx, LEAVE_MS as u64);
    b.redraw(cx);
    assert!(!b.toast_ids().contains(&6201));
}

#[gpui::test]
fn the_url_bar_menu_opens_at_once_and_a_late_clipboard_answer_never_reopens_it(
    cx: &mut TestAppContext,
) {
    type Answers =
        std::rc::Rc<std::cell::RefCell<Vec<futures::channel::oneshot::Sender<Option<String>>>>>;
    let answers: Answers = Default::default();
    let pending = answers.clone();
    cx.update(|cx| {
        cx.set_global(crate::primitives::text_input::EngineClipboard(
            std::rc::Rc::new(move || {
                let (send, receive) = futures::channel::oneshot::channel();
                pending.borrow_mut().push(send);
                futures::FutureExt::boxed_local(async move { receive.await.ok().flatten() })
            }),
        ))
    });
    let answer = |text: &str| {
        let send = answers.borrow_mut().remove(0);
        send.send(Some(text.to_owned())).ok();
    };
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://news.example/story");
    let at = point(px(40.), px(12.));
    let right_click = |browser: &Browser, cx: &mut TestAppContext| {
        let emit = browser.view(cx, |view| view.emit.clone());
        let tab = tab.clone();
        gpui::AppContext::update_window(cx, browser.handle.into(), move |_, window, cx| {
            emit.open_url_bar_menu(tab, at, window, cx)
        })
        .expect("the window is open");
        cx.run_until_parked();
    };
    let menu =
        |browser: &Browser, cx: &mut TestAppContext| browser.view(cx, |view| view.ui.menu.clone());
    let offers_paste = |menu: Option<(MenuTarget, gpui::Point<Pixels>)>| match menu {
        Some((MenuTarget::UrlBar(_, paste), _)) => Some(paste.is_some()),
        _ => None,
    };

    right_click(&browser, cx);
    assert_eq!(
        offers_paste(menu(&browser, cx)),
        Some(false),
        "the menu opens before the clipboard answers"
    );
    answer("https://ardia.dev/");
    cx.run_until_parked();
    assert_eq!(
        offers_paste(menu(&browser, cx)),
        Some(true),
        "the answer adds Paste and Go to the open menu"
    );

    super::support::send_and_park(&browser, cx, Msg::Menu(None));
    right_click(&browser, cx);
    super::support::send_and_park(&browser, cx, Msg::Menu(None));
    answer("https://ardia.dev/");
    cx.run_until_parked();
    assert_eq!(menu(&browser, cx), None, "a dismissed menu stays closed");

    right_click(&browser, cx);
    let other = (MenuTarget::Tab(tab.clone()), point(px(5.), px(5.)));
    super::support::send_and_park(&browser, cx, Msg::Menu(Some(other.clone())));
    answer("https://ardia.dev/");
    cx.run_until_parked();
    assert_eq!(
        menu(&browser, cx),
        Some(other),
        "a newer menu is never replaced"
    );
}

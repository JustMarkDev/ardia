use std::time::{Duration, Instant};

use ardia_engine::EngineTabId;
use serde_json::{Value, json};

use crate::coordinator::AppCoordinator;

pub const MENU_TITLE: &str = "Hide Element\u{2026}";
pub const MENU_POINT_LIFETIME: Duration = Duration::from_secs(60);
pub const NO_POINT: [f64; 2] = [-1.0, -1.0];

pub const TAKE_FRAME_CLICK: &str = r#"new Promise((resolve) => {
  const until = Date.now() + 3000;
  const look = () => {
    const ublock = chrome.extension.getBackgroundPage()?.µBlock;
    const click = ublock?.ardiaHideElementFrameClick;
    if (click && Date.now() - click.at < 5000) {
      ublock.ardiaHideElementFrameClick = null;
      return resolve({tabId: click.tabId, pageUrl: click.pageUrl, frameId: click.frameId});
    }
    if (Date.now() > until) return resolve(null);
    setTimeout(look, 25);
  };
  look();
})"#;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MenuPoint {
    pub tab: EngineTabId,
    pub point: Option<[f64; 2]>,
    pub at: Instant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameClick {
    pub tab_id: i32,
    pub page_url: String,
    pub frame_id: i64,
}

pub fn frame_click(value: &Value) -> Option<FrameClick> {
    let tab_id = value.get("tabId")?.as_i64()?;
    let page_url = value.get("pageUrl")?.as_str()?;
    let frame_id = value.get("frameId").and_then(Value::as_i64).unwrap_or(-1);
    Some(FrameClick {
        tab_id: i32::try_from(tab_id).ok()?,
        page_url: page_url.to_owned(),
        frame_id,
    })
}

pub fn start_point(
    menu: Option<MenuPoint>,
    tab: EngineTabId,
    frame_id: i64,
    now: Instant,
) -> [f64; 2] {
    menu.filter(|menu| {
        frame_id == 0
            && menu.tab == tab
            && now.saturating_duration_since(menu.at) < MENU_POINT_LIFETIME
    })
    .and_then(|menu| menu.point)
    .unwrap_or(NO_POINT)
}

pub fn page_point(local: [f64; 2], size: [f64; 2], flipped: bool, zoom: f64) -> Option<[f64; 2]> {
    let [x, y] = local;
    let [width, height] = size;
    if !(x.is_finite() && y.is_finite()) || x < 0.0 || y < 0.0 || x > width || y > height {
        return None;
    }
    let zoom = if zoom.is_finite() && zoom > 0.0 {
        zoom
    } else {
        1.0
    };
    let from_top = if flipped { y } else { height - y };
    Some([x / zoom, from_top / zoom])
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RightPress {
    pub window: isize,
    pub at_point: [f64; 2],
    pub at: Instant,
}

static RIGHT_PRESS: std::sync::Mutex<Option<RightPress>> = std::sync::Mutex::new(None);

pub fn note_right_press(window: isize, at_point: [f64; 2], at: Instant) {
    if let Ok(mut press) = RIGHT_PRESS.lock() {
        *press = Some(RightPress {
            window,
            at_point,
            at,
        });
    }
}

pub fn fresh_right_press(now: Instant) -> Option<RightPress> {
    RIGHT_PRESS
        .lock()
        .ok()
        .and_then(|press| *press)
        .filter(|press| now.saturating_duration_since(press.at) < MENU_POINT_LIFETIME)
}

#[cfg(target_os = "macos")]
fn pointer_in_view(
    view: ardia_engine::NativeViewHandle,
    press: Option<RightPress>,
) -> Option<([f64; 2], [f64; 2], bool)> {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2_foundation::{NSPoint, NSRect};

    let view = view.0.cast::<AnyObject>();
    if view.is_null() {
        return None;
    }
    unsafe {
        let window: Option<Retained<AnyObject>> = msg_send![view, window];
        let window = window?;
        let in_window: NSPoint = match press {
            Some(press) => {
                let number: isize = msg_send![&*window, windowNumber];
                if number != press.window {
                    return None;
                }
                NSPoint::new(press.at_point[0], press.at_point[1])
            }
            None => msg_send![&*window, mouseLocationOutsideOfEventStream],
        };
        let nothing: *const AnyObject = std::ptr::null();
        let local: NSPoint = msg_send![view, convertPoint: in_window, fromView: nothing];
        let bounds: NSRect = msg_send![view, bounds];
        let flipped: Bool = msg_send![view, isFlipped];
        Some((
            [local.x - bounds.origin.x, local.y - bounds.origin.y],
            [bounds.size.width, bounds.size.height],
            flipped.as_bool(),
        ))
    }
}

#[cfg(not(target_os = "macos"))]
fn pointer_in_view(
    _view: ardia_engine::NativeViewHandle,
    _press: Option<RightPress>,
) -> Option<([f64; 2], [f64; 2], bool)> {
    None
}

#[cfg(target_os = "macos")]
pub fn watch_menu_picks(me: std::sync::Weak<AppCoordinator>) {
    use std::ptr::NonNull;
    use std::sync::Once;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Sel};
    use objc2::{class, msg_send, sel};
    use objc2_foundation::NSString;

    static WATCHING: Once = Once::new();
    WATCHING.call_once(|| unsafe {
        let block = RcBlock::new(move |note: NonNull<AnyObject>| {
            let info: Option<Retained<AnyObject>> = msg_send![note.as_ptr(), userInfo];
            let Some(info) = info else {
                return;
            };
            let key = NSString::from_str("MenuItem");
            let item: Option<Retained<AnyObject>> = msg_send![&*info, objectForKey: &*key];
            let Some(item) = item else {
                return;
            };
            let is_item: bool = msg_send![&*item, isKindOfClass: class!(NSMenuItem)];
            if !is_item {
                return;
            }
            let action: Option<Sel> = msg_send![&*item, action];
            if action != Some(sel!(itemSelected:)) {
                return;
            }
            let title: Option<Retained<NSString>> = msg_send![&*item, title];
            if title.is_none_or(|title| title.to_string() != MENU_TITLE) {
                return;
            }
            if let Some(coordinator) = me.upgrade() {
                coordinator.hide_element_menu_picked();
            }
        });
        crate::note_center::observe_forever(
            crate::note_center::Center::App,
            "NSMenuDidSendActionNotification",
            crate::note_center::Queue::Main,
            &block,
        );
    });
}

#[cfg(not(target_os = "macos"))]
pub fn watch_menu_picks(_me: std::sync::Weak<AppCoordinator>) {}

impl AppCoordinator {
    pub(crate) fn note_context_menu_point(&self, tab: EngineTabId) {
        let point = self.page_point_of(tab, None);
        self.bridge.lock().blocker.menu_point = Some(MenuPoint {
            tab,
            point,
            at: Instant::now(),
        });
    }

    fn page_point_of(&self, tab: EngineTabId, press: Option<RightPress>) -> Option<[f64; 2]> {
        let engine = self.engine()?;
        let zoom = engine.tab_info(tab).map_or(1.0, |info| info.zoom_factor);
        let view = engine.native_view_handle(tab).ok()?;
        let (local, size, flipped) = pointer_in_view(view.handle(), press)?;
        page_point(local, size, flipped, zoom)
    }

    pub(crate) fn hide_element_menu_picked(&self) {
        let press = fresh_right_press(Instant::now());
        let profiles: Vec<ardia_engine::EngineProfileId> =
            self.bridge.lock().blocker.loaded.keys().copied().collect();
        for profile in profiles {
            let read = self.blocker_call(profile, TAKE_FRAME_CLICK.into(), false);
            let me = self.weak();
            let consent = crate::counted::token();
            self.spawn(async move {
                let answer = read.await;
                let Some(me) = me.upgrade() else {
                    return;
                };
                let click = match answer {
                    Ok(value) => frame_click(&value),
                    Err(error) => {
                        log::info!("[blocker] Hide Element from the page menu: {error}");
                        None
                    }
                };
                let Some(click) = click else {
                    return;
                };
                ardia_telemetry::counts::counting_under(consent, || {
                    me.start_picker_for_frame_click(&click, press)
                });
            });
        }
    }

    fn start_picker_for_frame_click(&self, click: &FrameClick, press: Option<RightPress>) {
        let Some(engine) = self.engine() else {
            return;
        };
        let state = self.store.snapshot();
        let found = state.tabs.keys().find_map(|tab| {
            let engine_tab = self.engine_tab(tab)?;
            let info = engine.tab_info(engine_tab).ok()?;
            (info.tab_id == click.tab_id && !info.closed && info.url == click.page_url)
                .then(|| (tab.clone(), engine_tab))
        });
        let Some((tab, engine_tab)) = found else {
            log::debug!("[blocker] Hide Element's page is gone");
            return;
        };
        let now = Instant::now();
        let noted = self.bridge.lock().blocker.menu_point.take().filter(|menu| {
            menu.tab == engine_tab && now.saturating_duration_since(menu.at) < MENU_POINT_LIFETIME
        });
        let menu = noted.or_else(|| {
            press.map(|press| MenuPoint {
                tab: engine_tab,
                point: self.page_point_of(engine_tab, Some(press)),
                at: press.at,
            })
        });
        let point = start_point(menu, engine_tab, click.frame_id, now);
        self.start_hiding_element_at(&tab, Some(point));
    }
}

pub fn start_args(point: Option<[f64; 2]>) -> Vec<Value> {
    point.map(|point| vec![json!(point)]).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_engine::BrowserEngine;

    fn tab(n: u64) -> EngineTabId {
        EngineTabId::from_raw(n).expect("a tab id")
    }

    #[test]
    fn the_blocker_record_reads_as_a_frame_click() {
        let click =
            frame_click(&json!({"tabId": 12, "pageUrl": "https://a.example/", "frameId": 0}));
        assert_eq!(
            click,
            Some(FrameClick {
                tab_id: 12,
                page_url: "https://a.example/".into(),
                frame_id: 0
            })
        );
        assert_eq!(frame_click(&Value::Null), None);
        assert_eq!(frame_click(&json!({"tabId": "12", "pageUrl": "x"})), None);
        assert_eq!(
            frame_click(&json!({"tabId": 1_i64 << 40, "pageUrl": "x"})),
            None
        );
    }

    #[test]
    fn the_picker_starts_at_the_menu_point_only_in_the_main_frame_of_that_page_within_a_minute() {
        let now = Instant::now();
        let menu = MenuPoint {
            tab: tab(4),
            point: Some([10.0, 20.0]),
            at: now,
        };
        assert_eq!(start_point(Some(menu), tab(4), 0, now), [10.0, 20.0]);
        assert_eq!(start_point(Some(menu), tab(4), 3, now), NO_POINT);
        assert_eq!(start_point(Some(menu), tab(5), 0, now), NO_POINT);
        assert_eq!(
            start_point(Some(menu), tab(4), 0, now + MENU_POINT_LIFETIME),
            NO_POINT
        );
        assert_eq!(start_point(None, tab(4), 0, now), NO_POINT);
        let pointless = MenuPoint {
            point: None,
            ..menu
        };
        assert_eq!(start_point(Some(pointless), tab(4), 0, now), NO_POINT);
    }

    #[test]
    fn a_view_point_becomes_page_pixels_from_the_top_at_the_page_zoom() {
        assert_eq!(
            page_point([10.0, 30.0], [100.0, 200.0], true, 1.0),
            Some([10.0, 30.0])
        );
        assert_eq!(
            page_point([10.0, 30.0], [100.0, 200.0], false, 1.0),
            Some([10.0, 170.0])
        );
        assert_eq!(
            page_point([20.0, 40.0], [100.0, 200.0], true, 2.0),
            Some([10.0, 20.0])
        );
        assert_eq!(
            page_point([20.0, 40.0], [100.0, 200.0], true, 0.0),
            Some([20.0, 40.0])
        );
        assert_eq!(page_point([-1.0, 40.0], [100.0, 200.0], true, 1.0), None);
        assert_eq!(page_point([10.0, 201.0], [100.0, 200.0], true, 1.0), None);
        assert_eq!(page_point([f64::NAN, 1.0], [100.0, 200.0], true, 1.0), None);
    }

    fn app() -> (
        std::sync::Arc<AppCoordinator>,
        std::sync::Arc<ardia_engine::MockBrowserEngine>,
        ardia_state::TabId,
    ) {
        let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("menu-pick"),
        ));
        let mock = std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> = mock.clone();
        let app = AppCoordinator::new(
            store,
            engine,
            crate::coordinator::CoordinatorConfig::default(),
        );
        app.start();
        app.pump();
        let window = app
            .dispatch_action(ardia_state::Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: None,
                url: Some("https://a.example/".into()),
                frame: None,
            })
            .expect("a window")
            .window
            .expect("its id");
        app.pump();
        let tab = app
            .store()
            .snapshot()
            .window(window.as_str())
            .expect("the window")
            .tab_ids[0]
            .clone();
        (app, mock, tab)
    }

    #[test]
    fn hide_element_from_the_page_menu_starts_the_picker_at_the_menu_point() {
        let _started = crate::telemetry::test_client::start_isolated(true);
        let (app, mock, tab) = app();
        let engine_tab = app.engine_tab(&tab).expect("a page");
        mock.set_page(engine_tab, "https://a.example/", false)
            .expect("page");
        let asked = std::sync::Arc::new(parking_lot::Mutex::new(Vec::<String>::new()));
        let seen = std::sync::Arc::clone(&asked);
        mock.set_evaluator(move |_, code| {
            seen.lock().push(code.to_owned());
            Ok(None)
        });
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        app.bridge.lock().blocker.menu_point = Some(MenuPoint {
            tab: engine_tab,
            point: Some([12.0, 34.0]),
            at: Instant::now(),
        });
        let chrome_tab = mock.tab_info(engine_tab).expect("info").tab_id;
        app.start_picker_for_frame_click(
            &FrameClick {
                tab_id: chrome_tab,
                page_url: "https://a.example/".into(),
                frame_id: 0,
            },
            None,
        );
        app.pump();
        let started = asked
            .lock()
            .iter()
            .find(|code| code.contains("picker.start("))
            .cloned()
            .expect("the picker started");
        assert!(started.contains("[[12.0,34.0]]"), "{started}");
        assert!(
            app.bridge.lock().blocker.menu_point.is_none(),
            "the point is used once"
        );
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(
            counts
                .get("element_picker_context_menu_starts")
                .and_then(Value::as_u64),
            Some(1),
            "{counts:?}"
        );
    }

    #[test]
    fn a_record_for_another_page_starts_nothing() {
        let _started = crate::telemetry::test_client::start(true);
        let (app, mock, tab) = app();
        let engine_tab = app.engine_tab(&tab).expect("a page");
        mock.set_page(engine_tab, "https://a.example/", false)
            .expect("page");
        let asked = std::sync::Arc::new(parking_lot::Mutex::new(0usize));
        let seen = std::sync::Arc::clone(&asked);
        mock.set_evaluator(move |_, _| {
            *seen.lock() += 1;
            Ok(None)
        });
        let chrome_tab = mock.tab_info(engine_tab).expect("info").tab_id;
        app.start_picker_for_frame_click(
            &FrameClick {
                tab_id: chrome_tab,
                page_url: "https://elsewhere.example/".into(),
                frame_id: 0,
            },
            None,
        );
        app.pump();
        assert_eq!(*asked.lock(), 0);
    }

    #[test]
    fn the_last_right_press_is_kept_for_a_minute() {
        let then = Instant::now();
        note_right_press(7, [3.0, 4.0], then);
        assert_eq!(
            fresh_right_press(then).map(|p| (p.window, p.at_point)),
            Some((7, [3.0, 4.0]))
        );
        assert_eq!(fresh_right_press(then + MENU_POINT_LIFETIME), None);
    }

    #[test]
    fn start_passes_the_point_only_when_there_is_one() {
        assert!(start_args(None).is_empty());
        assert_eq!(start_args(Some([1.0, 2.0])), vec![json!([1.0, 2.0])]);
    }
}

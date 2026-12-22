mod style;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use ardia_state::tabs::Tab;
use ardia_state::windows::Popover;
use ardia_state::{Action, TabId};
use base64::Engine as _;
use futures::StreamExt as _;
use gpui::{App, Context, Image, Window};
use serde::Serialize;

use crate::msg::{MenuTarget, Msg};
use crate::site::SiteUi;
use crate::site::spec::{PanelSpec, Run};
use crate::window::browser_window::BrowserWindowView;
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    Below,
    Above,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PopoverEvent {
    Press(String),
    PressAt(String, [f32; 4]),
    Menu(String),
    Closed,
}

impl PopoverEvent {
    pub fn parse(text: &str) -> Option<Self> {
        if text == "closed" {
            return Some(Self::Closed);
        }
        let (kind, id) = text.split_once(':')?;
        match kind {
            "press" => Some(Self::Press(id.to_owned())),
            "press-at" => {
                let (bounds, id) = id.split_once(':')?;
                let bounds: [f32; 4] = serde_json::from_str(bounds).ok()?;
                let [_, _, width, height] = bounds;
                (bounds.iter().all(|value| value.is_finite()) && width > 0.0 && height > 0.0)
                    .then(|| Self::PressAt(id.to_owned(), bounds))
            }
            "menu" => Some(Self::Menu(id.to_owned())),
            _ => None,
        }
    }
}

fn fits(kind: &Popover, chrome: &Chrome, window: &Window, cx: &App) -> bool {
    match kind {
        Popover::SiteControls => true,
        Popover::Downloads => crate::popovers::downloads::native_pointer_fits(chrome, window, cx),
        _ => false,
    }
}

type Answers = HashMap<String, Vec<Msg>>;

pub struct Wanted {
    pub popover: Popover,
    pub json: String,
    pub presses: Answers,
    pub menus: Answers,
}

pub struct Shown {
    popover: Popover,
    tab: Option<TabId>,
    generation: u64,
    json: String,
    presses: Rc<RefCell<Answers>>,
    menus: Rc<RefCell<Answers>>,
}

const REOPEN_GUARD: Duration = Duration::from_millis(400);

#[derive(Default)]
pub struct NativePopovers {
    shown: Option<Shown>,
    generation: u64,
    dismissed: Option<(Popover, Option<TabId>, Instant)>,
}

impl NativePopovers {
    pub fn is_open(&self) -> bool {
        self.shown.is_some()
    }

    pub fn closed_by_user(&mut self, generation: u64, now: Instant) -> bool {
        let Some(shown) = self.shown.take_if(|shown| shown.generation == generation) else {
            return false;
        };
        self.dismissed = Some((shown.popover, shown.tab, now));
        true
    }

    pub fn just_dismissed(&mut self, popover: &Popover, tab: Option<&TabId>, now: Instant) -> bool {
        let recent = self.dismissed.take_if(|(was, _, at)| {
            &*was == popover && now.saturating_duration_since(*at) < REOPEN_GUARD
        });
        recent.is_some_and(|(_, owner, _)| tab.is_none() || owner.as_ref() == tab)
    }
}

#[derive(Serialize)]
struct Envelope<'a, T: Serialize> {
    kind: &'a str,
    dark: bool,
    glass: bool,
    style: style::PopoverStyle,
    anchor: [f32; 4],
    edge: Edge,
    body: &'a T,
}

pub fn envelope<T: Serialize>(
    kind: &str,
    c: &Chrome,
    anchor: Rect,
    edge: Edge,
    body: &T,
) -> String {
    let scaled = |value: f32| f32::from(crate::scale::px(value));
    serde_json::to_string(&Envelope {
        kind,
        dark: c.p.dark,
        glass: c.look.glass,
        style: style::PopoverStyle::new(c.p, kind),
        anchor: [
            scaled(anchor.x),
            scaled(anchor.y),
            scaled(anchor.w),
            scaled(anchor.h),
        ],
        edge,
        body,
    })
    .unwrap_or_default()
}

pub fn menu_msg(target: MenuTarget) -> Msg {
    Msg::Menu(Some((target, gpui::Point::default())))
}

#[derive(Serialize)]
struct ActionJson {
    id: String,
    symbol: &'static str,
    title: &'static str,
    on: bool,
}

#[derive(Serialize)]
struct ExtensionJson {
    id: String,
    name: String,
    symbol: &'static str,
    icon: Option<String>,
}

#[derive(Serialize)]
struct RowJson {
    id: String,
    symbol: &'static str,
    title: String,
    value: String,
    on: bool,
    clickable: bool,
}

#[derive(Serialize)]
struct ChipJson {
    id: &'static str,
    symbol: &'static str,
    title: &'static str,
    tone: &'static str,
}

#[derive(Serialize)]
struct SiteJson {
    actions: Vec<ActionJson>,
    extensions: Vec<ExtensionJson>,
    manage: &'static str,
    rows: Option<Vec<RowJson>>,
    chip: ChipJson,
    more: &'static str,
}

const MANAGE: &str = "site-extensions-manage";
const MORE: &str = "site-more";
const CONNECTION: &str = "site-connection";

fn icon_data(icon: &Image) -> String {
    base64::engine::general_purpose::STANDARD.encode(&icon.bytes)
}

fn run_msgs(run: &Run) -> Vec<Msg> {
    match run {
        Run::Msgs(msgs) => msgs.clone(),
        Run::Menu(target) => vec![menu_msg(target.clone())],
    }
}

pub fn site_wanted(c: &Chrome, spec: &PanelSpec, anchor: Rect) -> Wanted {
    use crate::site::controls::connection_look;
    use crate::site::model::SecurityLevel;
    let mut presses = Answers::new();
    let mut menus = Answers::new();
    let actions = spec
        .actions
        .iter()
        .map(|action| {
            presses.insert(action.id.to_owned(), action.msgs.clone());
            ActionJson {
                id: action.id.to_owned(),
                symbol: action.symbol,
                title: action.title,
                on: action.on,
            }
        })
        .collect();
    let extensions = spec
        .extensions
        .iter()
        .map(|item| {
            presses.insert(
                item.id.clone(),
                item.msgs
                    .iter()
                    .cloned()
                    .map(|msg| msg.at_extension_anchor(anchor))
                    .collect(),
            );
            if let Some(target) = &item.menu {
                menus.insert(item.id.clone(), vec![menu_msg(target.clone())]);
            }
            ExtensionJson {
                id: item.id.clone(),
                name: item.name.clone(),
                symbol: item.symbol,
                icon: item.icon.as_deref().map(icon_data),
            }
        })
        .collect();
    presses.insert(MANAGE.to_owned(), spec.manage.clone());
    let rows = spec.rows.as_ref().map(|rows| {
        rows.iter()
            .map(|row| {
                if let Some(run) = &row.run {
                    presses.insert(row.id.clone(), run_msgs(run));
                }
                RowJson {
                    id: row.id.clone(),
                    symbol: row.symbol,
                    title: row.title.clone(),
                    value: row.value.clone(),
                    on: row.on,
                    clickable: row.run.is_some(),
                }
            })
            .collect()
    });
    presses.insert(
        CONNECTION.to_owned(),
        vec![menu_msg(spec.connection.clone())],
    );
    presses.insert(MORE.to_owned(), vec![menu_msg(spec.more.clone())]);
    let look = connection_look(spec.level, c.p.destructive);
    let tone = match spec.level {
        SecurityLevel::Mixed => "caution",
        SecurityLevel::Insecure | SecurityLevel::CertificateError => "danger",
        _ => "normal",
    };
    let body = SiteJson {
        actions,
        extensions,
        manage: MANAGE,
        rows,
        chip: ChipJson {
            id: CONNECTION,
            symbol: look.icon,
            title: look.chip,
            tone,
        },
        more: MORE,
    };
    Wanted {
        popover: Popover::SiteControls,
        json: envelope("site", c, anchor, Edge::Below, &body),
        presses,
        menus,
    }
}

pub struct Surface<'a> {
    pub site: &'a SiteUi,
    pub tab: Option<&'a Tab>,
    pub page: Rect,
    pub sidebar_toggle: bool,
}

pub(crate) struct Presentation<'a> {
    pub gpui: Option<&'a Popover>,
    pub immediate: Option<&'a Popover>,
}

pub(crate) fn present<'a>(
    state: &mut NativePopovers,
    c: &Chrome,
    popover: Option<&'a Popover>,
    surface: Surface,
    window: &mut Window,
    cx: &mut App,
) -> Presentation<'a> {
    let was_native = state
        .shown
        .as_ref()
        .is_some_and(|shown| Some(&shown.popover) == popover);
    let native = popover.filter(|kind| {
        c.host.native_popovers() && fits(kind, c, window, cx) && c.host.prepare_native_popovers()
    });
    let wait_for_owner =
        matches!(native, Some(Popover::Downloads)) && !was_native && !window.is_window_active();
    let wanted = match native.filter(|_| !wait_for_owner) {
        Some(Popover::SiteControls) => surface.tab.map(|tab| {
            crate::site::render::native_site_wanted(
                c,
                surface.site,
                tab,
                surface.page,
                surface.sidebar_toggle,
            )
        }),
        Some(Popover::Downloads) => {
            if !was_native {
                crate::pages::downloads::recheck_files();
            }
            Some(crate::popovers::native_downloads_wanted(c))
        }
        _ => None,
    };
    sync(state, c, wanted, window, cx);
    let native = state.is_open() || wait_for_owner;
    Presentation {
        gpui: popover.filter(|_| !native),
        immediate: popover.filter(|_| native || was_native),
    }
}

impl BrowserWindowView {
    pub(crate) fn native_popover_closed(
        &mut self,
        generation: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = crate::sidebar::motion_clock::now();
        if self.native_popovers.closed_by_user(generation, now) {
            self.dispatch(
                Action::SetPopover {
                    window: self.window_id.clone(),
                    popover: None,
                },
                window,
                cx,
            );
        }
    }
}

pub fn sync(
    state: &mut NativePopovers,
    c: &Chrome,
    wanted: Option<Wanted>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(wanted) = wanted else {
        if state.shown.take().is_some() {
            c.host.close_popover();
        }
        return;
    };
    let tab = c
        .active
        .filter(|_| wanted.popover == Popover::SiteControls)
        .map(|tab| tab.id.clone());
    if let Some(shown) = state.shown.as_mut()
        && shown.popover == wanted.popover
        && (shown.tab == tab || c.ui.toolbar_popover.is_none())
    {
        shown.tab = tab;
        *shown.presses.borrow_mut() = wanted.presses;
        *shown.menus.borrow_mut() = wanted.menus;
        if shown.json != wanted.json {
            shown.json.clone_from(&wanted.json);
            c.host.update_popover(wanted.json);
        }
        return;
    }
    if state.shown.take().is_some() {
        c.host.close_popover();
    }
    let Some(mut events) = c.host.show_popover(wanted.json.clone()) else {
        return;
    };
    ardia_telemetry::counts::count(match wanted.popover {
        Popover::Downloads => "native_downloads_popover_shown",
        _ => "native_site_controls_popover_shown",
    });
    state.generation += 1;
    let generation = state.generation;
    let presses = Rc::new(RefCell::new(wanted.presses));
    let menus = Rc::new(RefCell::new(wanted.menus));
    state.shown = Some(Shown {
        popover: wanted.popover,
        tab,
        generation,
        json: wanted.json,
        presses: Rc::clone(&presses),
        menus: Rc::clone(&menus),
    });
    let emit = c.emit.clone();
    window
        .spawn(cx, async move |cx| {
            while let Some(event) = events.next().await {
                let msgs = match &event {
                    PopoverEvent::Press(id) => presses.borrow().get(id).cloned(),
                    PopoverEvent::PressAt(id, bounds) => {
                        let [x, y, width, height] =
                            bounds.map(|value| crate::scale::points(gpui::px(value)));
                        let anchor = Rect::new(x, y, width, height);
                        presses.borrow().get(id).map(|msgs| {
                            msgs.iter()
                                .cloned()
                                .map(|msg| msg.at_extension_anchor(anchor))
                                .collect()
                        })
                    }
                    PopoverEvent::Menu(id) => menus.borrow().get(id).cloned(),
                    PopoverEvent::Closed => None,
                };
                let closed = event == PopoverEvent::Closed;
                let _ = cx.update(|window, cx| {
                    if closed {
                        emit.send(Msg::NativePopoverClosed(generation), window, cx);
                    }
                    for msg in msgs.into_iter().flatten() {
                        emit.send(msg, window, cx);
                    }
                });
                if closed {
                    break;
                }
            }
        })
        .detach();
}

#[cfg(test)]
mod tests {
    use super::PopoverEvent;

    #[test]
    fn events_parse_from_the_native_side() {
        assert_eq!(
            PopoverEvent::parse("press:site-share"),
            Some(PopoverEvent::Press("site-share".to_owned()))
        );
        assert_eq!(
            PopoverEvent::parse("menu:download:42"),
            Some(PopoverEvent::Menu("download:42".to_owned()))
        );
        assert_eq!(PopoverEvent::parse("closed"), Some(PopoverEvent::Closed));
        assert_eq!(
            PopoverEvent::parse("press-at:[10,20,30,40]:site-extension:alpha"),
            Some(PopoverEvent::PressAt(
                "site-extension:alpha".to_owned(),
                [10.0, 20.0, 30.0, 40.0],
            )),
        );
        for invalid in [
            "press-at:[10,20,0,40]:site-extension:alpha",
            "press-at:[10,20,30]:site-extension:alpha",
            "press-at:[10,20,30,1e1000]:site-extension:alpha",
        ] {
            assert_eq!(PopoverEvent::parse(invalid), None);
        }
        assert_eq!(PopoverEvent::parse("other:x"), None);
        assert_eq!(PopoverEvent::parse(""), None);
    }
}

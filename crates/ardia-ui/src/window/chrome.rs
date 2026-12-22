use std::sync::Arc;

use crate::scale::px;
use ardia_state::tabs::Tab;
use ardia_state::windows::BrowserWindow;
use ardia_state::windows::Popover;
use ardia_state::{BrowserState, TabId};
use gpui::{
    Context, Entity, FontWeight, Hsla, IntoElement, ParentElement, Pixels, Point, Render,
    SharedString, Styled, Window, div, prelude::*,
};

use crate::host::UiHost;
use crate::look::{Look, Palette};
use crate::msg::{Emit, MenuTarget, RenameTarget};
use crate::primitives::a11y::Accessible;
use crate::primitives::favicon::{Favicon, FaviconInker, render_favicon, resolve_favicon};
use crate::primitives::text_input::TextInput;
use crate::sidebar::model::Sections;
use crate::window::layout::ChromeLayout;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChromeUi {
    pub live_feed: Option<Arc<crate::sidebar::live_folders::LiveFeed>>,
    pub menu: Option<(MenuTarget, Point<Pixels>)>,
    pub rename: Option<RenameTarget>,
    pub url_hover: bool,
    pub toolbar_url_hover: Option<TabId>,
    pub toolbar_popover: Option<(
        TabId,
        Popover,
        crate::window::hover_hold::ToolbarPopoverAnchor,
    )>,
    pub url_buttons_hover: bool,
    pub zoom_bubble: bool,
    pub overlay_closed_epoch: u64,
    pub edge: bool,
    pub peek_hover: bool,
    pub sidebar_drag: Option<f32>,
    pub toast_hold: crate::popovers::toast::ToastHold,
    pub new_tab_bar_unasked: bool,
    pub scale_bits: u32,
    pub snapshot_epoch: (u64, u64),
    pub a11y_active: bool,
    pub middle_tab: Option<TabId>,
    pub address_press: crate::sidebar::header::PressToDrag,
    pub native_page: Option<crate::window::layout::Rect>,
    pub keep_on_top: crate::little_ardia::KeepOnTopButton,
}

impl ChromeUi {
    pub fn with_scale(mut self, window: &Window) -> Self {
        self.scale_bits = window.scale_factor().to_bits();
        self
    }

    pub fn same_beside_a_moving_card(&self, other: &Self) -> bool {
        let Self {
            live_feed,
            menu,
            rename,
            url_hover,
            toolbar_url_hover,
            toolbar_popover,
            url_buttons_hover,
            zoom_bubble,
            overlay_closed_epoch,
            edge,
            peek_hover,
            sidebar_drag,
            toast_hold,
            new_tab_bar_unasked,
            scale_bits,
            snapshot_epoch,
            a11y_active,
            middle_tab,
            address_press,
            native_page: _,
            keep_on_top,
        } = self;
        *live_feed == other.live_feed
            && *menu == other.menu
            && *rename == other.rename
            && *url_hover == other.url_hover
            && *toolbar_url_hover == other.toolbar_url_hover
            && *toolbar_popover == other.toolbar_popover
            && *url_buttons_hover == other.url_buttons_hover
            && *zoom_bubble == other.zoom_bubble
            && *overlay_closed_epoch == other.overlay_closed_epoch
            && *edge == other.edge
            && *peek_hover == other.peek_hover
            && *sidebar_drag == other.sidebar_drag
            && *toast_hold == other.toast_hold
            && *new_tab_bar_unasked == other.new_tab_bar_unasked
            && *scale_bits == other.scale_bits
            && *snapshot_epoch == other.snapshot_epoch
            && *a11y_active == other.a11y_active
            && *middle_tab == other.middle_tab
            && *address_press == other.address_press
            && *keep_on_top == other.keep_on_top
    }

    pub fn note_window(&mut self, window: &Window) {
        self.scale_bits = window.scale_factor().to_bits();
        self.snapshot_epoch = window.view_cache_epoch();
        self.a11y_active = window.is_a11y_active();
    }

    pub fn drawn_in(&self, window: &Window) -> bool {
        self.scale_bits == window.scale_factor().to_bits()
            && self.snapshot_epoch == window.view_cache_epoch()
            && self.a11y_active == window.is_a11y_active()
    }
}

#[derive(Clone, Default)]
pub(crate) struct RenderMemo {
    pip: std::cell::OnceCell<crate::host::PipTabs>,
    pub(crate) drops: std::cell::OnceCell<crate::sidebar::drag::DropContext>,
}

pub struct Chrome<'a> {
    pub(crate) drag_source: std::cell::OnceCell<std::rc::Rc<crate::window::panes::DragSource>>,
    pub(crate) memo: RenderMemo,
    pub state: &'a Arc<BrowserState>,
    pub window: &'a Arc<BrowserWindow>,
    pub look: &'a Look,
    pub p: &'a Palette,
    pub layout: &'a ChromeLayout,
    pub emit: &'a Emit,
    pub host: &'a Arc<dyn UiHost>,
    pub ui: &'a ChromeUi,
    pub active: Option<&'a Arc<Tab>>,
    pub rename_input: &'a Entity<TextInput>,
    pub sections: &'a std::rc::Rc<Sections>,
    pub toast_focus: Option<&'a [gpui::FocusHandle; 2]>,
}

impl<'a> Chrome<'a> {
    pub(crate) fn media_pip_open(&self, tab: &ardia_state::TabId) -> bool {
        self.memo
            .pip
            .get_or_init(|| self.host.media_pip_tabs())
            .contains(tab)
    }

    pub fn ink(&self) -> Chrome<'a> {
        let look = self.look.ink();
        Chrome {
            drag_source: self.drag_source.clone(),
            memo: self.memo.clone(),
            look,
            p: &look.p,
            ..*self
        }
    }

    pub fn surface(&self) -> Chrome<'a> {
        let look = self.look.surface();
        Chrome {
            drag_source: Default::default(),
            memo: self.memo.clone(),
            look,
            p: &look.p,
            ..*self
        }
    }

    pub fn is_active(&self, tab: &TabId) -> bool {
        self.active.is_some_and(|active| &active.id == tab)
    }

    pub fn shows_extension_new_tab_page(&self, tab: Option<&Tab>) -> bool {
        tab.is_some_and(|tab| {
            crate::content::toolbar::shows_extension_new_tab_page(
                Some(tab),
                self.host
                    .extension_new_tab_page(&self.window.id, &tab.id)
                    .as_deref(),
            )
        })
    }

    pub fn is_selected(&self, tab: &TabId) -> bool {
        self.window.chrome.selection.contains(tab)
    }

    pub fn renaming_tab(&self, tab: &TabId) -> bool {
        matches!(&self.ui.rename, Some(RenameTarget::Tab(id)) if id == tab)
    }

    pub fn favicon(&self, tab: &Tab) -> Favicon {
        let favicon = crate::primitives::favicon::tab_favicon_of(tab);
        let resolved =
            crate::primitives::favicon::resolve_listed_favicon(tab, favicon, self.host.as_ref());
        self.classic_dark(resolved)
    }

    pub fn tile_favicon(&self, tab: &Tab) -> Favicon {
        let Some(face) = crate::primitives::favicon::pinned_tile_face(tab) else {
            return self.favicon(tab);
        };
        if face.icon.is_none() {
            return face.favicon;
        }
        let resolved = crate::primitives::favicon::resolve_tab_favicon(
            face.favicon,
            &face.page,
            true,
            self.host.as_ref(),
            &tab.profile_id,
        );
        self.classic_dark(resolved)
    }

    fn classic_dark(&self, resolved: Favicon) -> Favicon {
        if !self.look.glass
            && self.p.dark
            && let Favicon::Template {
                inker: FaviconInker::DarkClassic(image),
                ..
            } = resolved
        {
            return Favicon::Image(image);
        }
        resolved
    }

    pub fn resolve_favicon(&self, favicon: Favicon, profile: &ardia_state::ProfileId) -> Favicon {
        resolve_favicon(favicon, self.host.as_ref(), profile)
    }

    pub fn resolve_page_favicon(
        &self,
        favicon: Favicon,
        page: &str,
        profile: &ardia_state::ProfileId,
    ) -> Favicon {
        crate::primitives::favicon::resolve_page_favicon(favicon, page, self.host.as_ref(), profile)
    }

    pub fn points(&self, value: f32) -> f32 {
        self.look.points(value)
    }
}

pub fn display_title(tab: &Tab) -> String {
    let title = tab.display_title();
    if title == "New Tab"
        && (tab.own_title().is_empty()
            || (tab.custom_title.is_none() && ardia_state::tabs::is_new_tab_url(&tab.url)))
    {
        return crate::i18n::tr(&title).to_owned();
    }
    title
}

pub fn tab_title(tab: &Tab) -> SharedString {
    SharedString::from(display_title(tab))
}

#[derive(Clone, Debug, PartialEq)]
pub struct TabDrag {
    pub tab: TabId,
    pub title: SharedString,
    pub favicon: Favicon,
    pub p: Palette,
    pub fill: Hsla,
    pub whole: Option<WholeSplit>,
    pub container: Option<crate::sidebar::row_look::ContainerMark>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WholeSplit {
    pub key: TabId,
    pub held: std::rc::Rc<std::cell::Cell<bool>>,
}

impl TabDrag {
    pub fn dragged(&self) -> &TabId {
        match &self.whole {
            Some(whole) if whole.held.get() => &whole.key,
            _ => &self.tab,
        }
    }
}

pub struct TabDragGhost {
    drag: TabDrag,
}

impl TabDragGhost {
    pub fn new(drag: TabDrag) -> Self {
        TabDragGhost { drag }
    }
}

const TAB_DRAG_GHOST_BORDER: f32 = 0.5;

impl Render for TabDragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = &self.drag.p;
        let corner = ardia_theme::tokens::radius::chrome();
        crate::primitives::tokens::typography::TextRole::BodyEmphasis
            .apply(div())
            .relative()
            .w(px(200.))
            .h(px(ardia_theme::layout::sidebar::ROW_HEIGHT))
            .px(px(ardia_theme::layout::sidebar::ROW_CONTENT_LEFT))
            .rounded(px(corner))
            .bg(self.drag.fill)
            .border(px(TAB_DRAG_GHOST_BORDER))
            .border_color(p.tab_selected_border)
            .flex()
            .items_center()
            .gap(px(ardia_theme::layout::sidebar::DIA_ROW_TITLE_GAP))
            .text_color(p.text)
            .when_some(self.drag.container, |d, mark| {
                d.child(crate::sidebar::row_look::container_wash_inside_border(
                    mark,
                    corner,
                    TAB_DRAG_GHOST_BORDER,
                ))
            })
            .child(render_favicon(
                &self.drag.favicon,
                ardia_theme::layout::sidebar::ROW_FAVICON,
                p,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(self.drag.title.clone()),
            )
    }
}

pub struct TabHoverCard {
    title: SharedString,
    away: Option<crate::sidebar::away_title::AwayTitle>,
    address: String,
    pinned_line: Option<String>,
    full_url: bool,
    sleeping: bool,
    favicon: Favicon,
    icon_side: f32,
    p: Palette,
}

pub struct CardPage<'a> {
    pub url: &'a str,
    pub title: SharedString,
    pub home_url: Option<&'a str>,
    pub sleeping: bool,
}

fn pinned_line(url: &str) -> String {
    format!("Pinned: {}", ardia_state::omnibox::url::display_url(url))
}

impl TabHoverCard {
    pub fn new(tab: &Tab, favicon: Favicon, icon_side: f32, full_url: bool, p: &Palette) -> Self {
        TabHoverCard {
            title: tab_title(tab),
            away: crate::sidebar::away_title::away_title(tab),
            address: crate::sidebar::hover_card::card_address(&tab.url, full_url),
            pinned_line: crate::sidebar::hover_card::away_from_pin(tab)
                .then_some(tab.pinned_url.as_deref())
                .flatten()
                .map(pinned_line),
            full_url,
            sleeping: tab.page.is_asleep(),
            favicon,
            icon_side,
            p: *p,
        }
    }

    pub fn of_page(
        page: CardPage<'_>,
        favicon: Favicon,
        icon_side: f32,
        full_url: bool,
        p: &Palette,
    ) -> Self {
        let home = page
            .home_url
            .filter(|home| crate::sidebar::away_title::away_from_url(page.url, home));
        TabHoverCard {
            away: home.map(|_| crate::sidebar::away_title::AwayTitle {
                pinned: None,
                page: page.title.to_string(),
                renamed: false,
            }),
            address: crate::sidebar::hover_card::card_address(page.url, full_url),
            pinned_line: home.map(pinned_line),
            title: page.title,
            full_url,
            sleeping: page.sleeping,
            favicon,
            icon_side,
            p: *p,
        }
    }
}

impl TabHoverCard {
    pub fn body(&self) -> gpui::Div {
        self.body_with(render_favicon(&self.favicon, self.icon_side, &self.p))
    }

    pub fn body_with(&self, favicon: gpui::AnyElement) -> gpui::Div {
        use crate::sidebar::hover_card::{HEADER, PAD, WIDTH};
        use crate::sidebar::row_look::SPACE_XS;
        let p = &self.p;
        let title_size = crate::primitives::tokens::type_size::body();
        let address = if p.glass {
            p.text
                .opacity(crate::primitives::tokens::opacity::NEAR_OPAQUE)
        } else {
            p.text_secondary
        };
        let detail = if p.glass {
            p.text.opacity(crate::primitives::tokens::opacity::STRONG)
        } else {
            p.text_tertiary
        };
        let full_url = self.full_url;
        div()
            .w(px(WIDTH))
            .p(px(PAD))
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(HEADER))
                    .flex()
                    .items_center()
                    .gap(px(crate::sidebar::tab_row::TITLE_GAP))
                    .child(favicon)
                    .child(match &self.away {
                        Some(away) => crate::sidebar::away_title::away_label(
                            away,
                            crate::sidebar::away_title::AwayLabel {
                                color: p.text,
                                size: title_size,
                                weight: FontWeight::MEDIUM,
                                height: crate::primitives::tokens::line_height::body(),
                                dim_title: false,
                                max_width: WIDTH - 2.0 * PAD - self.icon_side,
                            },
                        ),
                        None => crate::primitives::fade_label::fade_label(
                            self.title.clone(),
                            p.text,
                            title_size,
                        )
                        .weight(FontWeight::MEDIUM)
                        .line_height(crate::primitives::tokens::line_height::body())
                        .into_any_element(),
                    }),
            )
            .when(!self.address.is_empty(), |this| {
                this.child(
                    crate::primitives::tokens::typography::TextRole::Caption
                        .apply(div())
                        .mt(px(SPACE_XS))
                        .text_color(address)
                        .when(full_url, |d| d.line_clamp(2))
                        .when(!full_url, |d| d.truncate())
                        .child(self.address.clone()),
                )
            })
            .when_some(self.pinned_line.clone(), |this, line| {
                this.child(
                    div()
                        .mt(px(crate::sidebar::row_look::SPACE_XXS))
                        .text_size(px(crate::primitives::tokens::type_size::caption()))
                        .text_color(detail)
                        .truncate()
                        .child(line),
                )
            })
            .when(self.sleeping, |this| {
                this.child(
                    div()
                        .id("discarded")
                        .a11y(
                            crate::primitives::a11y::Role::Group,
                            "Web content has been discarded",
                        )
                        .debug_selector(|| "hover-card-reload-row".into())
                        .mt(px(SPACE_XS))
                        .flex()
                        .items_center()
                        .gap(px(SPACE_XS))
                        .child(
                            div()
                                .size(px(14.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(crate::primitives::icons::icon(
                                    crate::primitives::icons::Icon::MoonZzz,
                                    10.,
                                    detail,
                                )),
                        )
                        .child(
                            div()
                                .debug_selector(|| "hover-card-reload".into())
                                .flex_1()
                                .min_w_0()
                                .text_size(px(crate::primitives::tokens::type_size::caption()))
                                .text_color(detail)
                                .truncate()
                                .child(crate::i18n::t("This tab needs to reload")),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::{ProfileId, WindowId};

    fn palette() -> Palette {
        let state = BrowserState::from_session(
            ardia_state::persistence::session::SessionData::fresh(
                ardia_state::persistence::session::LoadOptions::default(),
            ),
            0,
        );
        Look::new(&state, "missing", gpui::WindowAppearance::Light).p
    }

    fn read(
        card: &TabHoverCard,
    ) -> (
        String,
        Option<crate::sidebar::away_title::AwayTitle>,
        String,
        Option<String>,
        bool,
    ) {
        (
            card.title.to_string(),
            card.away.clone(),
            card.address.clone(),
            card.pinned_line.clone(),
            card.sleeping,
        )
    }

    #[test]
    fn a_card_from_plain_page_data_reads_like_the_card_for_the_same_tab() {
        let p = palette();
        for (url, home, asleep) in [
            ("https://a.test/y", Some("https://a.test/x"), false),
            ("https://a.test/x/#top", Some("https://a.test/x"), true),
            ("https://a.test/y", None, false),
        ] {
            let mut tab = Tab::new(
                TabId::new("t"),
                WindowId::new("w"),
                ProfileId::default_profile(),
                url,
                0,
            );
            tab.title = "Page".into();
            tab.pinned_url = home.map(str::to_owned);
            if asleep {
                tab.page.kind = ardia_state::model::PageKind::Asleep;
            }
            for full_url in [false, true] {
                let stock = TabHoverCard::new(&tab, Favicon::NewTab, 16.0, full_url, &p);
                let plain = TabHoverCard::of_page(
                    CardPage {
                        url,
                        title: tab_title(&tab),
                        home_url: home,
                        sleeping: tab.page.is_asleep(),
                    },
                    Favicon::NewTab,
                    16.0,
                    full_url,
                    &p,
                );
                assert_eq!(read(&plain), read(&stock), "{url} from {home:?}");
            }
        }
    }

    struct SleepingCard(Palette);

    impl gpui::Render for SleepingCard {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            TabHoverCard::of_page(
                CardPage {
                    url: "https://chatgpt.com/",
                    title: "ChatGPT".into(),
                    home_url: None,
                    sleeping: true,
                },
                Favicon::NewTab,
                16.0,
                false,
                &self.0,
            )
            .body()
        }
    }

    #[gpui::test]
    fn the_reload_line_fills_its_row_on_one_line(cx: &mut gpui::TestAppContext) {
        crate::scale::for_each_test_scale(|scale| {
            let p = palette();
            let (_, v) = cx.add_window_view(|_, _| SleepingCard(p));
            v.run_until_parked();
            let row = v.debug_bounds("hover-card-reload-row").expect("reload row");
            let line = v.debug_bounds("hover-card-reload").expect("reload line");
            assert_eq!(
                line.right(),
                row.right(),
                "the line ends with its row at {scale}"
            );
            assert!(
                line.size.height < px(2.0 * crate::primitives::tokens::type_size::caption()),
                "the line stays one line high at {scale}: {:?}",
                line.size
            );
        });
    }
}

#[cfg(test)]
mod moving_card_tests {
    use super::*;
    use crate::window::layout::Rect;

    fn cloned_without_page(ui: &ChromeUi) -> ChromeUi {
        ChromeUi {
            native_page: None,
            ..ui.clone()
        }
    }

    fn by_clone(a: &ChromeUi, b: &ChromeUi) -> bool {
        cloned_without_page(a) == cloned_without_page(b)
    }

    fn one_field_apart() -> Vec<(&'static str, ChromeUi)> {
        let base = ChromeUi::default;
        let mut held = crate::popovers::toast::ToastHold::default();
        held.hovered = Some(1);
        let feed = Arc::new(crate::sidebar::live_folders::LiveFeed {
            source: std::sync::Weak::new(),
            folders: Vec::new(),
        });
        vec![
            ("base", base()),
            (
                "live_feed",
                ChromeUi {
                    live_feed: Some(feed),
                    ..base()
                },
            ),
            (
                "menu",
                ChromeUi {
                    menu: Some((MenuTarget::App, gpui::point(gpui::px(1.), gpui::px(2.)))),
                    ..base()
                },
            ),
            (
                "rename",
                ChromeUi {
                    rename: Some(RenameTarget::Tab(TabId::new("renamed"))),
                    ..base()
                },
            ),
            (
                "url_hover",
                ChromeUi {
                    url_hover: true,
                    ..base()
                },
            ),
            (
                "url_buttons_hover",
                ChromeUi {
                    url_buttons_hover: true,
                    ..base()
                },
            ),
            (
                "zoom_bubble",
                ChromeUi {
                    zoom_bubble: true,
                    ..base()
                },
            ),
            (
                "overlay_closed_epoch",
                ChromeUi {
                    overlay_closed_epoch: 1,
                    ..base()
                },
            ),
            (
                "edge",
                ChromeUi {
                    edge: true,
                    ..base()
                },
            ),
            (
                "peek_hover",
                ChromeUi {
                    peek_hover: true,
                    ..base()
                },
            ),
            (
                "sidebar_drag",
                ChromeUi {
                    sidebar_drag: Some(12.0),
                    ..base()
                },
            ),
            (
                "sidebar_drag_nan",
                ChromeUi {
                    sidebar_drag: Some(f32::NAN),
                    ..base()
                },
            ),
            (
                "toast_hold",
                ChromeUi {
                    toast_hold: held,
                    ..base()
                },
            ),
            (
                "new_tab_bar_unasked",
                ChromeUi {
                    new_tab_bar_unasked: true,
                    ..base()
                },
            ),
            (
                "scale_bits",
                ChromeUi {
                    scale_bits: 2.0f32.to_bits(),
                    ..base()
                },
            ),
            (
                "snapshot_epoch",
                ChromeUi {
                    snapshot_epoch: (1, 0),
                    ..base()
                },
            ),
            (
                "snapshot_atlas",
                ChromeUi {
                    snapshot_epoch: (0, 1),
                    ..base()
                },
            ),
            (
                "a11y_active",
                ChromeUi {
                    a11y_active: true,
                    ..base()
                },
            ),
            (
                "middle_tab",
                ChromeUi {
                    middle_tab: Some(TabId::new("middle")),
                    ..base()
                },
            ),
            ("address_press", base()),
            (
                "native_page",
                ChromeUi {
                    native_page: Some(Rect {
                        x: 1.0,
                        y: 2.0,
                        w: 3.0,
                        h: 4.0,
                    }),
                    ..base()
                },
            ),
            (
                "keep_on_top",
                ChromeUi {
                    keep_on_top: crate::little_ardia::KeepOnTopButton::Pinned,
                    ..base()
                },
            ),
        ]
    }

    #[test]
    fn beside_a_moving_card_matches_the_clone_and_compare_for_every_pair() {
        let mut uis = one_field_apart();
        let press = uis[0].1.address_press.clone();
        for (name, ui) in uis.iter_mut() {
            if *name != "address_press" {
                ui.address_press = press.clone();
            }
        }
        let with_page: Vec<(String, ChromeUi)> = uis
            .iter()
            .flat_map(|(name, ui)| {
                let paged = ChromeUi {
                    native_page: Some(Rect {
                        x: 9.0,
                        y: 9.0,
                        w: 9.0,
                        h: 9.0,
                    }),
                    ..ui.clone()
                };
                [
                    (name.to_string(), ui.clone()),
                    (format!("{name}+page"), paged),
                ]
            })
            .collect();
        for (left, a) in &with_page {
            for (right, b) in &with_page {
                assert_eq!(
                    a.same_beside_a_moving_card(b),
                    by_clone(a, b),
                    "{left} beside {right}"
                );
            }
        }
        let base = &uis[0].1;
        for (name, ui) in &uis[1..] {
            assert_eq!(
                base.same_beside_a_moving_card(ui),
                *name == "native_page",
                "{name} alone decides whether a moving card keeps the pane"
            );
        }
    }
}

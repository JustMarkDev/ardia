use super::*;
use crate::little_ardia::small_chrome::{SMALL_BAR_BUTTON, SmallButton, small_button};
use crate::msg::{Emit, MenuTarget, Msg};
use crate::popovers::{context_menu, panel};
use crate::primitives::text_input::TextInput;
use crate::site::menus::SiteMenu;
use crate::site::model::{
    SecurityLevel, SecurityView, SettingValue, SiteBlocker, SiteSetting, SiteSettings,
};
use crate::site::{SiteAnswer, SiteMsg, SitePanel, SiteUi, controls, parts};
use crate::window::chrome::ChromeUi;
use ardia_state::tabs::Tab;
use ardia_state::windows::{BrowserWindow, WindowKind};
use gpui::{Entity, Pixels, Point};
use std::sync::Arc;

struct Preview {
    state: Arc<ardia_state::BrowserState>,
    window: Arc<BrowserWindow>,
    input: Entity<TextInput>,
    host: Arc<crate::MockUiHost>,
}

struct PreviewMenu {
    target: SiteMenu,
    at: Point<Pixels>,
    scope: gpui::FocusHandle,
    restore: Option<gpui::FocusHandle>,
}

#[derive(Default)]
pub(super) struct SiteState {
    preview: Option<Box<Preview>>,
    actions: [bool; 4],
    ui: SiteUi,
    menu: Option<PreviewMenu>,
    allow_ads: bool,
    camera: SettingValue,
    permission: bool,
    remember: bool,
}

impl SiteState {
    fn panel(&self) -> SitePanel {
        SitePanel {
            settings: Some(SiteSettings {
                entries: vec![(
                    "camera".into(),
                    SiteSetting {
                        value: self.camera,
                        is_default: false,
                    },
                )],
            }),
            security: Some(SecurityView {
                level: SecurityLevel::Secure,
                protocol: Some("TLS 1.3".into()),
                certificate: None,
            }),
            blocker: Some(SiteBlocker {
                enabled: true,
                allowed: self.allow_ads,
            }),
            ..Default::default()
        }
    }
}

impl Gallery {
    fn site_action(&mut self, msg: Msg, window: &mut Window, cx: &mut Context<Self>) {
        let action = match msg {
            Msg::CloseOverlays | Msg::Count(_) => return,
            Msg::Site(SiteMsg::Answer(_, SiteAnswer::SetBlocking(on))) => {
                self.site.allow_ads = !on;
                "Block ads and trackers"
            }
            Msg::Site(SiteMsg::ToggleAdaptiveDarkMode(_)) => {
                if let Some(preview) = self.site.preview.as_mut() {
                    Arc::make_mut(&mut Arc::make_mut(&mut preview.state).settings)
                        .adaptive_dark_mode ^= true;
                }
                "Adaptive dark mode"
            }
            Msg::Menu(Some((MenuTarget::Site(menu), at))) => {
                self.site.menu = Some(PreviewMenu {
                    target: menu,
                    at,
                    scope: cx.focus_handle(),
                    restore: window.focused(cx),
                });
                cx.notify();
                return;
            }
            Msg::Menu(None) => {
                if let Some(menu) = self.site.menu.take()
                    && let Some(back) = menu.restore
                    && context_menu::gives_focus_back(
                        &menu.scope,
                        window.focused(cx).as_ref(),
                        window,
                    )
                {
                    window.focus(&back, cx);
                }
                cx.notify();
                return;
            }
            Msg::Site(SiteMsg::Answer(_, SiteAnswer::SetPermission { kind, value }))
                if kind == "camera" =>
            {
                self.site.camera = value;
                "Camera permission"
            }
            Msg::Share(_) => "Share",
            Msg::Cast(_) => "Cast",
            Msg::Find(_) => "Find on page",
            Msg::Command(key) if key.as_ref() == "copyUrl" => "Copy clean link",
            Msg::Command(key) if key.as_ref() == "manageExtensions" => "Manage extensions",
            Msg::Command(key) if key.as_ref() == "addExtension" => "Add extension",
            Msg::Command(key) if key.as_ref() == "gallery" => "Little Ardia navigation",
            Msg::Menu(_) => "Site menu",
            Msg::SettingsTo(_) | Msg::SettingsAt(_) => "Site settings",
            _ => "Site action",
        };
        self.last = Some(action);
        cx.notify();
    }

    pub(super) fn site(
        &mut self,
        look: &Look,
        cx: &mut Context<Self>,
        overlay: &mut Option<gpui::AnyElement>,
    ) -> Div {
        let status = self.action_status(&look.p);
        let data = self.site.panel();
        self.site.preview.get_or_insert_with(|| {
            let window =
                BrowserWindow::new("gallery".into(), WindowKind::Main, "default".into(), 0);
            let mut tab = Tab::new(
                "gallery-site".into(),
                window.id.clone(),
                "default".into(),
                "https://ardia.dev",
                0,
            );
            tab.title = "Ardia".into();
            let mut state = ardia_state::BrowserState::default();
            Arc::make_mut(&mut state.tabs).insert(tab.id.clone(), Arc::new(tab));
            Box::new(Preview {
                state: Arc::new(state),
                window: Arc::new(window),
                input: cx.new(|cx| TextInput::new("", cx)),
                host: crate::MockUiHost::fresh(),
            })
        });
        let Some(preview) = self.site.preview.as_deref() else {
            return stack();
        };
        let emit = Emit::new(cx.weak_entity(), Self::site_action);
        let Some(tab) = preview.state.tab("gallery-site") else {
            return stack();
        };
        let host: Arc<dyn crate::UiHost> = preview.host.clone();
        let p = &look.p;
        let chrome = Chrome {
            state: &preview.state,
            window: &preview.window,
            look,
            p,
            layout: &self.layout,
            emit: &emit,
            host: &host,
            ui: &ChromeUi::default(),
            active: None,
            rename_input: &preview.input,
            sections: &Default::default(),
            toast_focus: None,
            drag_source: Default::default(),
        };
        let c = &chrome;
        if self.section == Section::Toolbar {
            let nav = row().justify_center().children(
                [
                    ("Back", Icon::ChevronLeft, false),
                    ("Forward", Icon::ChevronRight, true),
                    ("Reload", Icon::Reload, false),
                    ("Open in Ardia", Icon::ArrowRight, false),
                ]
                .map(|(title, glyph, disabled)| {
                    small_button(
                        c,
                        SmallButton {
                            id: title.into(),
                            glyph,
                            tooltip: title.into(),
                            disabled,
                            msg: Msg::command("gallery"),
                        },
                    )
                }),
            );
            return stack()
                .gap(px(space::XXL))
                .debug_selector(|| "gallery-toolbar".into())
                .child(self.toolbar_example(look, cx))
                .child(group(
                    p,
                    "Little Ardia",
                    format!("{} pt", SMALL_BAR_BUTTON),
                    nav,
                ))
                .child(status);
        }
        let panel = controls::site_controls_panel(c, &self.site.ui, tab, &data, 420.);
        *overlay = self.site.menu.as_ref().and_then(|open| {
            let menu = &open.target;
            preview.host.set_site_panel(tab.id.clone(), data);
            let entries = crate::site::menus::site_menu(c, menu)?;
            let menu = context_menu::entries_menu_with(
                c,
                format!("gallery-site-{menu:?}"),
                entries,
                open.at,
                true,
            );
            Some(
                div()
                    .absolute()
                    .inset_0()
                    .track_focus(&open.scope)
                    .on_action(
                        cx.listener(|this, _: &crate::keybindings::Dismiss, window, cx| {
                            this.site_action(Msg::Menu(None), window, cx);
                        }),
                    )
                    .child(div().absolute().inset_0().occlude().on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.site_action(Msg::Menu(None), window, cx);
                        }),
                    ))
                    .child(menu)
                    .into_any_element(),
            )
        });
        let overview = stack()
            .debug_selector(|| "gallery-site".into())
            .gap(px(space::XXL))
            .child(titled(
                p,
                "Site controls",
                "ardia.dev  ·  Changes stay in this example",
                self.preview_stage(
                    "gallery-site-backdrop",
                    p,
                    row().justify_center().child(panel),
                ),
            ))
            .child(
                row().justify_between().child(status).child(
                    PushButton::new(
                        "site-breakdown",
                        if self.expanded.site {
                            "Hide individual controls"
                        } else {
                            "Show individual controls"
                        },
                        p,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.expanded.site ^= true;
                        cx.notify();
                    })),
                ),
            );
        if !self.expanded.site {
            return overview;
        }
        let click = |name| parts::click(Self::activate(cx, name));
        let actions = parts::tile_row(
            [
                ("site-copy-demo", "doc.on.doc", "Copy link"),
                ("site-pin-demo", "pin", "Pin tab"),
                ("site-mark-demo", "bookmark", "Bookmark page"),
                ("site-star-demo", "gearshape", "Site settings"),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (id, glyph, title))| {
                parts::action_tile(
                    c,
                    id,
                    glyph,
                    title,
                    self.site.actions[i],
                    parts::click(cx.listener(move |this, _, _, cx| {
                        this.site.actions[i] ^= true;
                        cx.notify();
                    })),
                )
            })
            .collect(),
        );
        let extensions = parts::tile_row(
            [("Extension", "globe", false), ("Dimmed", "gearshape", true)]
                .into_iter()
                .map(|(title, symbol, dimmed)| {
                    parts::extension_tile(
                        c,
                        parts::ExtensionCell {
                            id: title.into(),
                            name: title.into(),
                            icon: Some(crate::ntp::mark_image()),
                            symbol,
                            dimmed,
                            menu: None,
                        },
                        click(title),
                    )
                })
                .collect(),
        );
        let chips = row().justify_around().children(
            [
                ("Standard", "globe", false, false),
                ("Open", "bookmark", true, false),
                ("Quiet", "pin", false, true),
            ]
            .map(|(title, icon, open, quiet)| {
                parts::chip_button(
                    c,
                    parts::Chip {
                        id: title,
                        icon,
                        title: title.into(),
                        color: None,
                        open,
                        quiet,
                        tooltip: None,
                    },
                    Some(click(title)),
                )
            }),
        );
        let settings = stack()
            .flex_1()
            .min_w(px(parts::SITE_PANEL_WIDTH))
            .child(parts::setting_row(
                c,
                "site-camera-demo",
                "globe",
                "Site access",
                if self.site.permission { "Allow" } else { "Ask" },
                self.site.permission,
                Some(parts::click(cx.listener(|this, _, _, cx| {
                    this.site.permission ^= true;
                    cx.notify();
                }))),
            ))
            .child(parts::setting_row(
                c,
                "site-setting-demo",
                "lock",
                "Managed",
                "Block",
                false,
                None,
            ))
            .child(parts::check_row(
                c,
                "site-check-demo",
                self.site.remember,
                "Remember this choice",
                std::rc::Rc::new(cx.processor(|this, on, _, cx| {
                    this.site.remember = on;
                    cx.notify();
                })),
            ));
        let rows = stack()
            .flex_1()
            .min_w(px(parts::SITE_PANEL_WIDTH))
            .child(
                parts::PanelRow::new("site-info-demo", "Page details")
                    .icon("globe")
                    .detail(Some("ardia.dev"))
                    .on_click(click("Page details"))
                    .render(c),
            )
            .child(
                parts::PanelRow::new("site-selected-demo", "Selected row")
                    .icon("bookmark")
                    .selected(true)
                    .on_click(click("Selected row"))
                    .render(c),
            )
            .child(
                parts::PanelRow::new("site-clear-demo", "Clear data")
                    .icon("trash")
                    .destructive(true)
                    .on_click(click("Clear data"))
                    .render(c),
            );
        let panel_buttons = row()
            .justify_around()
            .child(panel::pill(
                "demo-panel-back",
                "Back",
                p,
                Self::activate(cx, "Back"),
            ))
            .child(panel::primary_pill(
                "demo-panel-done",
                "Done",
                p,
                Self::activate(cx, "Done"),
            ))
            .child(panel::value_button(
                "demo-value",
                "Default",
                Icon::ChevronDown,
                p,
                Self::activate(cx, "Default"),
            ))
            .child(panel::icon_tile(Icon::Globe, p.accent, p.on_accent));
        overview
            .child(group(
                p,
                "Action and extension tiles",
                format!(
                    "Actions  {} pt    Extensions  {} pt",
                    parts::ACTION_HEIGHT,
                    parts::EXTENSION_HEIGHT
                ),
                row()
                    .justify_around()
                    .child(div().w(px(parts::SITE_PANEL_WIDTH)).child(actions))
                    .child(div().w(px(parts::SITE_PANEL_WIDTH)).child(extensions)),
            ))
            .child(group(p, "Footer chips", "Standard, open and quiet", chips))
            .child(group(
                p,
                "Site rows",
                "Permission, managed, selected and destructive",
                row().child(settings).child(rows),
            ))
            .child(row().items_start().child(button_group(
                p,
                "Popover controls",
                format!("{} pt", panel::PILL_HEIGHT),
                panel_buttons,
            )))
    }
}

use std::sync::Arc;

use ardia_state::omnibox::url::clean_url;
use ardia_state::tabs::Tab;
use ardia_state::windows::Popover;
use ardia_state::{Action, BrowserState, TabId};
use gpui::{Bounds, Context, Pixels, Point, Window};

use super::BrowserWindowView;
use crate::msg::MenuTarget;
use crate::popovers::menu_items::link_text;
use crate::sidebar::motion_clock;
use crate::window::chrome::Chrome;
use crate::window::hover_hold::{self, ToolbarPopoverAnchor};
use crate::window::layout::Rect;

impl BrowserWindowView {
    pub(super) fn reconcile_toolbar_popover(
        &mut self,
        next: &mut Arc<BrowserState>,
        revision: &mut u64,
    ) {
        let Some((tab, popover, _)) = &self.ui.toolbar_popover else {
            return;
        };
        let browser = next.window(self.window_id.as_str());
        if browser.and_then(|browser| browser.chrome.popover.as_ref()) != Some(popover) {
            self.ui.toolbar_popover = None;
        } else if browser.and_then(|browser| browser.active_tab()) != Some(tab) {
            self.ui.toolbar_popover = None;
            self.host.dispatch(Action::SetPopover {
                window: self.window_id.clone(),
                popover: None,
            });
            (*revision, *next) = self.host.store().current();
        }
    }

    pub(super) fn copy_tab_url_by_id(
        &mut self,
        tab: &TabId,
        markdown: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self
            .state
            .tab(tab.as_str())
            .filter(|tab| tab.window_id == self.window_id)
            .cloned()
        {
            self.copy_tab_url(&tab, markdown, window, cx);
        }
    }

    pub(crate) fn copy_tab_url(
        &mut self,
        tab: &Tab,
        markdown: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(text) = (!tab.url.is_empty())
            .then(|| link_text(&[tab], markdown))
            .flatten()
        else {
            return;
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        ardia_telemetry::counts::count("url_copies");
        if self.host.awaits_first_page(&tab.id) {
            ardia_telemetry::counts::count("url_copies_while_pending");
        }
        if !markdown {
            if clean_url(&tab.url) != tab.url {
                ardia_telemetry::counts::count("url_copies_cleaned");
            }
            let message = crate::popovers::menu_items::copied_link_message(&tab.url);
            if !self
                .host
                .toast_copied_url(tab.id.clone(), message.to_owned())
            {
                let toast = crate::popovers::toast::copied(message, motion_clock::now_ms());
                self.push_toast(toast, window, cx);
            }
        }
    }

    pub(super) fn toggle_toolbar_popover(
        &mut self,
        tab: TabId,
        popover: Popover,
        anchor: ToolbarPopoverAnchor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.focus_toolbar_tab(&tab, window, cx) {
            self.toggle_popover_at(popover, Some((tab, anchor)), window, cx);
        }
    }

    pub(super) fn set_toolbar_url_hover(
        &mut self,
        tab: TabId,
        hovered: bool,
        cx: &mut Context<Self>,
    ) {
        let owner = &mut self.ui.toolbar_url_hover;
        if hovered && owner.as_ref() != Some(&tab) {
            *owner = Some(tab);
            cx.notify();
        } else if !hovered && owner.as_ref() == Some(&tab) {
            *owner = None;
            cx.notify();
        }
    }

    pub(super) fn prepare_toolbar_menu(
        &mut self,
        menu: &mut Option<(MenuTarget, Point<Pixels>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((target, _)) = menu else {
            return true;
        };
        match target {
            MenuTarget::PaneToolbar(pane) => {
                if pane.window != self.window_id
                    || !pane.current(self.host.as_ref())
                    || !self.focus_toolbar_tab(&pane.tab, window, cx)
                {
                    return false;
                }
                pane.active = true;
                pane.current(self.host.as_ref())
            }
            MenuTarget::SplitPane(tab) | MenuTarget::ToolbarExtensions(tab, _) => {
                self.focus_toolbar_tab(tab, window, cx)
            }
            _ => true,
        }
    }

    pub(super) fn focus_toolbar_tab(
        &mut self,
        tab: &TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.active_tab().is_some_and(|active| &active.id == tab) {
            return true;
        }
        if !self.shown_split_panes().contains(tab) {
            return false;
        }
        self.dispatch(Action::ActivateTab { tab: tab.clone() }, window, cx);
        self.active_tab().is_some_and(|active| &active.id == tab)
    }

    pub(super) fn toggle_popover_at(
        &mut self,
        popover: Popover,
        source: Option<(TabId, ToolbarPopoverAnchor)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.native_popovers.just_dismissed(
            &popover,
            source.as_ref().map(|(tab, _)| tab),
            crate::sidebar::motion_clock::now(),
        ) {
            return;
        }
        let current = self
            .state
            .window(self.window_id.as_str())
            .and_then(|w| w.chrome.popover.clone());
        let promotes_bubble = popover == Popover::Zoom
            && self.site.zoom_bubble()
            && current.as_ref() == Some(&popover);
        if promotes_bubble {
            ardia_telemetry::counts::count("zoom_bubbles_kept_open");
        }
        self.site_popover_toggled(&popover, promotes_bubble);
        let next = (promotes_bubble || current.as_ref() != Some(&popover)).then_some(popover);
        self.ui.toolbar_popover = next
            .as_ref()
            .zip(source)
            .filter(|(_, (tab, _))| !promotes_bubble || self.state.split_of(tab.as_str()).is_some())
            .map(|(popover, (tab, anchor))| (tab, popover.clone(), anchor));
        self.ui.menu = None;
        self.dispatch(
            Action::SetPopover {
                window: self.window_id.clone(),
                popover: next,
            },
            window,
            cx,
        );
    }

    pub(super) fn restore_address_hover_after_overlay(
        &mut self,
        sidebar_address_visible: bool,
        toolbar_address_visible: bool,
        active: Option<&Arc<ardia_state::tabs::Tab>>,
        pos: Point<Pixels>,
    ) {
        if sidebar_address_visible {
            self.ui.url_hover = hover_hold::pointer_in_sidebar_field(self.window_id.as_str(), pos);
            self.ui.url_buttons_hover =
                hover_hold::pointer_in_sidebar_field_actions(self.window_id.as_str(), pos);
        } else if toolbar_address_visible {
            self.ui.url_hover = active.is_some_and(|tab| {
                self.state.split_of(tab.id.as_str()).is_none()
                    && hover_hold::toolbar_field_bounds(self.window_id.as_str(), &tab.id)
                        .is_some_and(|bounds| bounds.contains(&pos))
            });
        }
    }

    pub(super) fn sync_toolbar_field_hover(
        &mut self,
        toolbar_address_visible: bool,
        shown_tabs: &[TabId],
        window: &Window,
        cx: &Context<Self>,
    ) {
        if toolbar_address_visible && !self.pointer_exited && !cx.has_active_drag() {
            let pos = window.mouse_position();
            self.ui.toolbar_url_hover = shown_tabs
                .iter()
                .find(|tab| {
                    hover_hold::toolbar_field_bounds(self.window_id.as_str(), tab)
                        .is_some_and(|bounds| bounds.contains(&pos))
                })
                .cloned();
        }
    }

    pub(super) fn split_toolbar_control_openings(
        &self,
        active: Option<&Arc<ardia_state::tabs::Tab>>,
        catcher_closes_popover: bool,
        page_full: bool,
        popover: Option<&Popover>,
    ) -> Vec<Bounds<Pixels>> {
        active
            .filter(|tab| {
                catcher_closes_popover
                    && !page_full
                    && self.state.split_of(tab.id.as_str()).is_some()
                    && popover == Some(&Popover::SiteControls)
            })
            .map_or_else(Vec::new, |tab| {
                hover_hold::other_toolbar_popover_bounds(self.window_id.as_str(), &tab.id)
            })
    }
}

pub(super) struct SiteLayerContext<'a> {
    pub(super) view: &'a BrowserWindowView,
    pub(super) chrome: &'a Chrome<'a>,
    pub(super) state: &'a BrowserState,
    pub(super) page: Rect,
    pub(super) sidebar_toggle: bool,
}

impl SiteLayerContext<'_> {
    pub(super) fn layer(
        &self,
        popover: &Popover,
        owner: &TabId,
        exit: f32,
        anchor: Option<Rect>,
        open: bool,
    ) -> Option<gpui::AnyElement> {
        self.state.tab(owner.as_str()).and_then(|tab| {
            crate::site::render::popover_layer(
                self.chrome,
                &self.view.site,
                self.page,
                tab,
                popover,
                self.sidebar_toggle,
                crate::site::render::PopoverMotion {
                    exit,
                    zoom_shift: self
                        .view
                        .overlay_stage
                        .shift(&crate::window::overlay_stage::StageKey::Zoom),
                    toolbar_anchor: anchor,
                    open,
                },
            )
        })
    }
}

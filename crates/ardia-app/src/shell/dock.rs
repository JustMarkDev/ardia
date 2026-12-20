use super::{AppCoordinator, Shell, ShellBackend, ShellEffect};

impl AppCoordinator {
    pub fn reopen(&self, cx: &mut gpui::App) {
        crate::link_activation::reopened();
        let browser_shown = self.browser_window_shown(cx, Shell::shown_on_this_space);
        ardia_profile::expect::dock_clicked(browser_shown);
        self.dock_clicked(browser_shown, || {
            Shell::shown_windows().iter().any(floats_over_the_app)
        });
    }

    pub fn dock_clicked(&self, browser_shown: bool, past_floating: impl FnOnce() -> bool) {
        if !browser_shown {
            self.reopen_from_dock(past_floating());
        }
    }

    pub(super) fn browser_window_shown(
        &self,
        cx: &mut gpui::App,
        shown: impl Fn(&mut gpui::Window) -> bool,
    ) -> bool {
        self.browser_window_handles().into_iter().any(|handle| {
            handle
                .update(cx, |_, window, _| shown(window))
                .unwrap_or(false)
        })
    }

    fn browser_window_handles(&self) -> Vec<gpui::AnyWindowHandle> {
        let state = self.store().snapshot();
        self.bridge
            .lock()
            .gpui
            .iter()
            .filter(|(window, _)| {
                state
                    .window(window.as_str())
                    .is_some_and(|w| w.kind.has_tabs())
            })
            .map(|(_, handle)| *handle)
            .collect()
    }

    pub fn reopen_from_dock(&self, past_floating: bool) {
        ardia_telemetry::counts::count("dock_reopens");
        if past_floating {
            ardia_telemetry::counts::count("dock_reopens_past_floating");
        }
        let state = self.store().snapshot();
        let shown = state
            .focus_order
            .iter()
            .find(|w| state.window(w.as_str()).is_some_and(|w| w.kind.has_tabs()))
            .cloned();
        match shown {
            Some(window) => self.effect(ShellEffect::FocusWindow { window }),
            None => {
                self.open_last_window_or_new(crate::last_window::LastWindowSource::Dock);
                self.mark_dirty();
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShownWindow {
    pub visible: bool,
    pub miniaturized: bool,
    pub on_active_space: bool,
    pub panel: bool,
    pub ours: bool,
    pub child: bool,
    pub level: isize,
}

pub const FLOATING_WINDOW_LEVEL: isize = 3;

pub fn floats_over_the_app(window: &ShownWindow) -> bool {
    window.visible
        && !window.miniaturized
        && window.on_active_space
        && !window.panel
        && !window.ours
        && !window.child
        && window.level >= FLOATING_WINDOW_LEVEL
}

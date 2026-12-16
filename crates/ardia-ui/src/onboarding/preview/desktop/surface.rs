use super::*;
use crate::primitives::tokens::space;

const WINDOW_RADIUS: f32 = 12.;
const WINDOW_BORDER: f32 = 1.;
const WINDOW_W: f32 = WIDTH * 0.63;
const WINDOW_H: f32 = HEIGHT * 0.48;
const TERMINAL_LEFT: f32 = WIDTH * 0.30;
const TERMINAL_TOP: f32 = HEIGHT * 0.31;

impl Frame {
    fn browser_transform(self) -> (f32, f32, f32) {
        let x = -WIDTH * 0.09 * self.terminal;
        let y = -10. * self.progress + 20. * (1. - self.open) - HEIGHT * 0.048 * self.terminal;
        let scale = (1. - 0.29 * self.progress) * (1. - 0.12 * self.terminal);
        (x, y, scale)
    }
}

impl DockLayout {
    fn terminal_origin(&self) -> (f32, f32) {
        let icon = self.app(DOCK_APPS.len() - 1);
        let left = (WIDTH - self.width) * 0.5 + self.edge(0.0);
        (
            left + icon.x + icon.side * 0.5,
            HEIGHT - 21.0 - icon.side * 0.5,
        )
    }
}

impl OnboardingWindowView {
    fn terminal_window(&self, frame: Frame) -> Div {
        let (x, y) = DockLayout::new(frame).terminal_origin();
        let t = frame.terminal;
        let center_x = x + (TERMINAL_LEFT + WINDOW_W * 0.5 - x) * t;
        let center_y = y + (TERMINAL_TOP + WINDOW_H * 0.5 - y) * t;
        let bar = div()
            .relative()
            .h(px(36.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_t(px(WINDOW_RADIUS - WINDOW_BORDER))
            .bg(hsla(art::TERMINAL_BAR))
            .child(
                at(13., 12., 54., 12.).flex().gap(px(7.)).children(
                    [0xff5f57, 0xffbd2e, 0x28c840]
                        .map(|color| div().size(px(12.)).rounded_full().bg(gpui::rgb(color))),
                ),
            )
            .child(
                text("Terminal — zsh", 14., FontWeight::SEMIBOLD)
                    .text_color(hsla(art::TERMINAL_TITLE)),
            );
        let lines = self.terminal_commands();
        let last = lines.len().saturating_sub(1);
        let shell = div()
            .p(px(18.))
            .font_family(crate::look::mono_font())
            .text_size(px(crate::primitives::tokens::type_size::large()))
            .line_height(px(crate::primitives::tokens::line_height::CODE_LARGE))
            .children(lines.into_iter().enumerate().map(|(index, line)| {
                div()
                    .flex()
                    .items_center()
                    .text_color(hsla(if line.starts_with('$') {
                        art::TERMINAL_COMMAND
                    } else {
                        art::TERMINAL_OUTPUT
                    }))
                    .child(line)
                    .when(index == last, |el| {
                        el.child(
                            div()
                                .ml(px(space::XXS))
                                .w(px(9.))
                                .h(px(19.))
                                .bg(hsla(art::TERMINAL_CURSOR)),
                        )
                    })
            }));
        at(
            center_x - WINDOW_W * 0.5,
            center_y - WINDOW_H * 0.5,
            WINDOW_W,
            WINDOW_H,
        )
        .scale(0.08 + 0.92 * t)
        .opacity_group()
        .opacity((t * 4.0).min(1.0))
        .rounded(px(WINDOW_RADIUS))
        .overflow_hidden()
        .bg(hsla(art::TERMINAL_BASE))
        .border(px(WINDOW_BORDER))
        .border_color(highlight(56. / 255.))
        .shadow(vec![shadow(shade(103. / 255.), 10., 30.)])
        .child(bar)
        .child(shell)
    }

    pub(in crate::onboarding::preview) fn desktop_preview(
        &self,
        browser: AnyElement,
        width: f32,
        frame: Frame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = frame.progress;
        let scale = width / WIDTH;
        let desktop_scale = scale * (0.9 + 0.1 * t);
        let (browser_x, browser_y, browser_scale) = frame.browser_transform();
        let ink = self.ink();
        let app = if frame.terminal > 0.0 {
            "Terminal"
        } else if frame.open < 0.5 {
            "Finder"
        } else {
            "Ardia"
        };
        let layer = || {
            div()
                .absolute()
                .inset_0()
                .opacity_group()
                .opacity(t)
                .text_color(crate::onboarding::parts::highlight(1.))
        };
        let menu = at(16., 0., WIDTH - 32., 30.)
            .flex()
            .items_center()
            .gap(px(18.))
            .child(text("", 16., FontWeight::MEDIUM))
            .child(text(app, 13., FontWeight::BOLD))
            .children(
                ["File", "Edit", "View", "Window"].map(|name| text(name, 12., FontWeight::MEDIUM)),
            )
            .child(div().flex_1())
            .child(text("9:00 AM", 12., FontWeight::MEDIUM));
        div()
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(width / MOCK_ASPECT))
            .child(
                at(
                    (width - WIDTH) * 0.5,
                    (width / MOCK_ASPECT - HEIGHT) * 0.5,
                    WIDTH,
                    HEIGHT,
                )
                .scale(desktop_scale)
                .child(layer().child(img(wallpaper()).size_full()).child(menu)),
            )
            .child(
                at(
                    browser_x * scale,
                    browser_y * scale,
                    width,
                    width / MOCK_ASPECT,
                )
                .flex()
                .items_center()
                .justify_center()
                .scale(browser_scale)
                .opacity_group()
                .opacity(frame.open)
                .child(browser),
            )
            .child(
                at(
                    (width - WIDTH) * 0.5,
                    (width / MOCK_ASPECT - HEIGHT) * 0.5,
                    WIDTH,
                    HEIGHT,
                )
                .scale(desktop_scale)
                .child(
                    layer()
                        .child(self.preview_dock(frame, desktop_scale, window, cx))
                        .when(frame.terminal > 0.0, |el| {
                            el.child(self.terminal_window(frame))
                        })
                        .when(frame.terminal < 1.0, |el| {
                            el.child(
                                at(4., HEIGHT + 13., WIDTH - 8., 22.)
                                    .opacity(1.0 - frame.terminal)
                                    .text_color(ink.subtitle)
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(text(frame.caption(), 14., FontWeight::NORMAL))
                                    .child(if self.demo_interactive(frame) {
                                        self.demo_focus(
                                            crate::primitives::controls::inline_action(
                                                "onboarding-replay-login",
                                                "Replay sign-in",
                                                ink.subtitle,
                                                self.demo_press(Action::Login, cx),
                                            )
                                            .debug_selector(|| "onboarding-replay-login".into())
                                            .rounded(px(radius::badge())),
                                            radius::badge(),
                                            window,
                                            cx,
                                        )
                                        .child(text("↻  Replay sign-in", 14., FontWeight::MEDIUM))
                                        .into_any_element()
                                    } else {
                                        div()
                                            .id("onboarding-replay-login")
                                            .debug_selector(|| "onboarding-replay-login".into())
                                            .child(text(
                                                "↻  Replay sign-in",
                                                14.,
                                                FontWeight::MEDIUM,
                                            ))
                                            .into_any_element()
                                    }),
                            )
                        }),
                ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_overlaps_the_browser_but_clears_its_right_and_bottom_edges() {
        let mut desktop = Desktop::default();
        let now = Instant::now();
        let choices = Choices {
            links: Destination::Ardia,
            dock: true,
            login: false,
        };
        let start = desktop.update(true, choices, now, true);
        let (x, y, scale) = start.browser_transform();
        assert_eq!((x, y), (0., -10.));
        assert!((scale - 0.71).abs() < f32::EPSILON);
        let (x, y, scale) = Frame {
            terminal: 1.,
            ..start
        }
        .browser_transform();
        let right = WIDTH / 2. + x + WIDTH * scale / 2.;
        let bottom = HEIGHT / 2. + y + HEIGHT * scale / 2.;
        assert!(TERMINAL_LEFT < right && right + ICON < TERMINAL_LEFT + WINDOW_W);
        assert!(TERMINAL_TOP < bottom && bottom + 16. < TERMINAL_TOP + WINDOW_H);
        const {
            assert!(TERMINAL_TOP + WINDOW_H + 24. < HEIGHT - 79.);
            assert!(TERMINAL_LEFT + WINDOW_W + ICON < WIDTH);
        }
        assert!(WIDTH / 2. + x - WIDTH * scale / 2. > ICON);
        assert!(HEIGHT / 2. + y - HEIGHT * scale / 2. > 30.);
    }
}

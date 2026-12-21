mod desktop;

use crate::primitives::tokens::typography::TextRole;
use std::time::{Duration, Instant};

use crate::sidebar::motion_clock;
use crate::window::motion::{Curve, Motion};
use ardia_theme::motion::duration;

use ardia_theme::tokens::{radius, space};
use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement, Styled, Window, div, img,
    prelude::*,
};

use super::OnboardingWindowView;
use super::flow::QuestionId;
use super::parts::{self, MOCK_ASPECT, PANE_MARGIN, PANE_PAD};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::tokens::{DISABLED_OPACITY, shadows};
use crate::scale::px;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay {
    SetupBrings,
    SetupApplied,
    Default,
    Plugins,
}

impl Overlay {
    pub fn of(question: Option<QuestionId>) -> Option<Overlay> {
        Self::of_on(ardia_state::platform::Platform::current(), question)
    }

    pub fn of_on(
        platform: ardia_state::platform::Platform,
        question: Option<QuestionId>,
    ) -> Option<Overlay> {
        let native_desktop = ardia_state::platform::PlatformProfile::for_os(platform)
            .capabilities
            .native_onboarding_desktop();
        Some(match question? {
            QuestionId::Default if !native_desktop => Overlay::Default,
            QuestionId::Plugins if !native_desktop => Overlay::Plugins,
            _ => return None,
        })
    }
}

pub const LAYER_RISE: f32 = 0.98;
pub const PREVIEW_SWAP: Duration = duration::LONG;

#[derive(Clone, Debug)]
pub struct Stage {
    mock_shown: Motion,
    source: Motion,
    pub(super) landing: super::intro_window::LandingTarget,
    desktop: desktop::Desktop,
    new_tab: Motion,
    pins: Option<super::mock::Pins>,
    pin_motion: super::mock::PinMotion,
    layers: Vec<(Overlay, bool, Motion)>,
    placed: bool,
    dock_icons_requested: bool,
}

impl Default for Stage {
    fn default() -> Self {
        Stage {
            mock_shown: Motion::rest(1.0),
            source: Motion::rest(0.),
            landing: Default::default(),
            desktop: desktop::Desktop::default(),
            new_tab: Motion::rest(0.0),
            pins: None,
            pin_motion: Default::default(),
            layers: Vec::new(),
            placed: false,
            dock_icons_requested: false,
        }
    }
}

impl Stage {
    fn aim(
        &mut self,
        overlay: Option<Overlay>,
        question: Option<QuestionId>,
        still: bool,
        now: Instant,
    ) -> bool {
        let first = !self.placed;
        self.placed = true;
        let new_tab = question == Some(QuestionId::Outro)
            || (question == Some(QuestionId::Plugins) && overlay.is_none());
        for (motion, active) in [
            (&mut self.source, question == Some(QuestionId::Source)),
            (&mut self.new_tab, new_tab),
        ] {
            let target = if active { 1.0 } else { 0.0 };
            if first || still || self.mock_shown.value(now) == 0.0 {
                motion.snap(target);
            } else if overlay.is_none() && motion.target() != target {
                motion.go(target, PREVIEW_SWAP, Curve::EaseInOutQuad, now);
            }
        }
        let mock = if overlay.is_some() { 0.0 } else { 1.0 };
        if first || still {
            self.mock_shown.snap(mock);
            self.layers.clear();
            if let Some(key) = overlay {
                self.layers.push((key, true, Motion::rest(1.)));
            }
            return false;
        }
        if (self.mock_shown.target() - mock).abs() > f32::EPSILON {
            self.mock_shown.go(mock, PREVIEW_SWAP, Curve::EaseOut, now);
        }
        for (key, live, motion) in &mut self.layers {
            let should = Some(*key) == overlay;
            if *live != should {
                *live = should;
                motion.go(
                    if should { 1.0 } else { 0.0 },
                    PREVIEW_SWAP,
                    Curve::EaseOut,
                    now,
                );
            }
        }
        if let Some(key) = overlay
            && !self.layers.iter().any(|(k, _, _)| *k == key)
        {
            let mut motion = Motion::rest(0.);
            motion.go(1.0, PREVIEW_SWAP, Curve::EaseOut, now);
            self.layers.push((key, true, motion));
        }
        self.layers
            .retain(|(_, live, motion)| *live || motion.running(now) || motion.value(now) > 0.0);
        self.source.running(now)
            || self.new_tab.running(now)
            || self.mock_shown.running(now)
            || self.layers.iter().any(|(_, _, m)| m.running(now))
    }
}

impl OnboardingWindowView {
    pub(crate) fn mock_inputs_settings_in(
        &self,
        fcx: &super::flow::Context,
    ) -> ardia_state::settings::Settings {
        let mut settings = (*self.state.settings).clone();
        let _ = settings.set("tabLayout", &self.flow.resolve("tabLayout", fcx));
        for step in super::flow::Step::ALL {
            for question in super::flow::all_questions(step) {
                for key in question.keys {
                    let value = self.flow.resolve(key, fcx);
                    if !value.is_null() || *key == "cleanUpInactiveTabsAfterMinutes" {
                        let _ = settings.set(key, &value);
                    }
                }
            }
        }
        if self.flow.step == super::flow::Step::Source {
            let preset = self.flow.source_values();
            for key in ["tabLayout", "addressBar"] {
                if let Some(value) = preset.get(key) {
                    let _ = settings.set(key, value);
                }
            }
        }
        settings
    }

    fn overlay_body(&mut self, overlay: Overlay) -> AnyElement {
        match overlay {
            Overlay::SetupBrings | Overlay::SetupApplied => self
                .setup_code_preview()
                .unwrap_or_else(|| div().into_any_element()),
            Overlay::Default => self.system_preview(),
            Overlay::Plugins => self.terminal_preview(),
        }
    }

    pub(crate) fn preview_stage(
        &mut self,
        flow_cx: &super::flow::Context,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = motion_clock::now();
        let ink = self.ink();
        let current = self.flow.current(flow_cx);
        let overlay = match (current, &self.setup_code) {
            (Some(QuestionId::Source), Some(super::setup_screen::SetupCode::Entering { .. })) => {
                Some(Overlay::SetupBrings)
            }
            (Some(QuestionId::Source), Some(super::setup_screen::SetupCode::Applied(_))) => {
                Some(Overlay::SetupApplied)
            }
            _ => Overlay::of_on(crate::platform::current(cx), current),
        };
        let special = matches!(
            current,
            Some(QuestionId::Source | QuestionId::Style | QuestionId::Pins)
        );
        let still =
            !self.stage.placed || cx.reduce_motion() || self.stage.mock_shown.value(now) == 0.;
        let mut running = self.stage.aim(overlay, current, cx.reduce_motion(), now);
        let terminal = current == Some(QuestionId::Plugins) && overlay.is_none();
        let home = (current == Some(QuestionId::Default) || terminal) && overlay.is_none();
        let desktop = self.desktop_state(home, terminal, now, window, cx);
        running |= desktop.running;
        let mock_opacity = self.stage.mock_shown.value(now);
        let mock_layer = (mock_opacity > 0.0 || self.stage.mock_shown.running(now)).then(|| {
            let mut viewport = super::mock::PreviewFrame::in_window(window);
            let width = viewport.total_width();
            let source = self.stage.source.value(now);
            if source > 0. {
                viewport.show_source(
                    self.source_preview(
                        current == Some(QuestionId::Source) && overlay.is_none(),
                        window,
                        cx,
                    ),
                    source,
                    self.stage.landing.clone(),
                );
            }
            let ending = current == Some(QuestionId::Outro);
            let covered = overlay.is_some() || special || home || ending;
            let settings = self.mock_inputs_settings_in(flow_cx);
            let group = format!("{}.{}", self.flow.step.key(), self.flow.sub);
            let want = self.selected_preview.filter(|_| !covered);
            let (shown, scene, waiting) = self.director.update(
                want,
                &settings,
                &group,
                parts::SECTION_SCROLL_SETTLE_MS,
                now,
            );
            running |= waiting;
            let id = self.profile();
            let profile = self.state.profile(id.as_str());
            let draft = crate::theme_editor::LiveTheme::draft(id.as_str(), cx);
            let accent = draft.map_or_else(
                || {
                    profile.map_or(ardia_theme::ProfileColor::Plum.spec().swatch, |p| {
                        ardia_theme::profile_accent(p.look())
                    })
                },
                |theme| theme.accent(),
            );
            let inputs = super::mock::MockInputs {
                settings: &shown,
                accent,
                custom: draft
                    .cloned()
                    .or_else(|| profile.and_then(|p| p.theme.clone())),
                system_dark: crate::look::system_dark(window.appearance()),
            };
            let host = self.host.clone();
            viewport.new_tab = self.stage.new_tab.value(now);
            viewport.dim = desktop.terminal * 0.14;
            if crate::platform::capabilities(cx).native_onboarding_desktop()
                && !self.stage.dock_icons_requested
                && !matches!(current, None | Some(QuestionId::Source | QuestionId::Outro))
            {
                self.warm_desktop_icons();
                self.stage.dock_icons_requested = true;
            }
            let keep_pins = home || ending || viewport.new_tab > 0.0;
            if current == Some(QuestionId::Pins) || keep_pins && self.stage.pins.is_none() {
                let selected = self.chosen_pins();
                self.stage.pins = Some(super::mock::Pins::new(&selected, shown.balanced_top_apps));
            }
            let pins = if keep_pins {
                self.stage.pins.filter(|pins| !pins.is_empty())
            } else {
                if current != Some(QuestionId::Pins) && overlay.is_none() {
                    self.stage.pins = None;
                }
                self.stage.pins
            };
            let (frame, moving) = self.stage.pin_motion.update(
                pins,
                shown.tab_layout == ardia_state::model::TabLayout::Top,
                still,
                now,
            );
            viewport.pins = frame;
            running |= moving;
            let (mock, mock_running) =
                self.mock
                    .render(host.as_ref(), &inputs, scene, viewport, now);
            running |= mock_running;
            let mock = if desktop.progress > 0.0 {
                self.desktop_preview(mock, width, desktop, window, cx)
            } else {
                mock
            };
            super::mock::fading_layer(mock_opacity)
                .flex()
                .items_center()
                .justify_center()
                .child(mock)
        });
        #[expect(
            clippy::needless_collect,
            reason = "the collect ends the borrow of self before the &mut self and cx calls below"
        )]
        let layers: Vec<(Overlay, bool, f32)> = self
            .stage
            .layers
            .iter()
            .map(|(k, live, m)| (*k, *live, m.value(now)))
            .collect();
        let overlays: Vec<AnyElement> = layers
            .into_iter()
            .map(|(key, live, t)| {
                let body = self.overlay_body(key);
                let scale = LAYER_RISE + (1.0 - LAYER_RISE) * t;
                super::mock::fading_layer(t)
                    .p(px(PANE_PAD))
                    .scale(scale)
                    .when(!live, |this| this.occlude())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(body)
                    .into_any_element()
            })
            .collect();
        if running {
            window.request_animation_frame();
        }
        div()
            .id("onboarding-stage")
            .debug_selector(|| "onboarding-stage".into())
            .relative()
            .flex_1()
            .m(px(PANE_MARGIN))
            .ml_0()
            .rounded(px(radius::sheet()))
            .bg(ink.stage)
            .border(px(parts::PANEL_BORDER))
            .border_color(ink.tile_border)
            .shadow(shadows(
                &ardia_theme::tokens::onboarding::PREVIEW_PANE_SHADOW,
                ink.dark,
            ))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(ardia_theme::tokens::concentric(
                        radius::sheet(),
                        parts::PANEL_BORDER,
                    )))
                    .overflow_hidden()
                    .children(mock_layer)
                    .children(overlays),
            )
            .into_any_element()
    }

    fn system_preview(&self) -> AnyElement {
        let ink = self.ink();
        let extras = &self.flow.extras;
        let system = self.system();
        let set_default = extras.set_default.unwrap_or(true);
        let trial = !self.flow.redo && extras.trial.unwrap_or(false);
        let default_on = system.is_default || set_default;
        let dock = system.in_dock || (extras.dock.unwrap_or(true) && system.dock_available);
        let login = extras.login.unwrap_or(system.login_enabled);
        let chip = |on: bool, glyph: Icon, label: &'static str| {
            parts::panel(&ink)
                .h(px(34.))
                .pl(px(space::L))
                .pr(px(space::ML))
                .rounded_full()
                .bg(ink.tile)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(space::M))
                .opacity(if on { 1.0 } else { DISABLED_OPACITY })
                .child(icon(glyph, 13., ink.title))
                .child(
                    TextRole::SupportingEmphasis
                        .apply(div())
                        .text_color(ink.title)
                        .child(label),
                )
                .child(parts::check_ring(on, true, &ink))
        };
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(space::XXXL))
            .child(img(super::source::app_icon()).size(px(132.)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(space::M))
                    .child(chip(
                        default_on || (!default_on && trial),
                        Icon::Globe,
                        "Default browser",
                    ))
                    .child(chip(dock, Icon::Window, "In your Dock"))
                    .child(chip(login, Icon::Plug, "Opens at login")),
            )
            .into_any_element()
    }
}

pub fn terminal_lines(command: Option<&str>, version: Option<&str>) -> Vec<String> {
    match command {
        Some(command) => vec![
            format!("$ {command} --version"),
            match version {
                Some(version) => format!("{command} {version}"),
                None => command.to_owned(),
            },
            format!("$ {command} tabs"),
        ],
        None => vec!["$ ardia tabs".to_owned()],
    }
}

impl OnboardingWindowView {
    fn terminal_commands(&self) -> Vec<String> {
        let plugins = self.official_plugins();
        let subject = self
            .plugins_step
            .current
            .as_ref()
            .and_then(|name| plugins.iter().find(|p| &p.name == name))
            .or_else(|| plugins.first());
        let linked = subject
            .map(|p| self.host.linked_programs(p.name.clone()))
            .unwrap_or_default();
        terminal_lines(
            linked.first().map(|l| l.program.as_str()),
            subject
                .and_then(|p| p.version.as_deref())
                .or_else(|| linked.first().and_then(|l| l.version.as_deref())),
        )
    }

    fn terminal_preview(&self) -> AnyElement {
        let ink = self.ink();
        let lines = self.terminal_commands();
        parts::panel(&ink)
            .w(px(320.))
            .bg(ink.card)
            .border_color(ink.row_border)
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(space::S))
                    .px(px(space::L))
                    .py(px(space::ML))
                    .border_b(px(1.))
                    .border_color(ink.row_border)
                    .children(
                        (0..3).map(|_| div().size(px(9.)).rounded_full().bg(ink.progress_track)),
                    ),
            )
            .child(
                div()
                    .p(px(space::L))
                    .gap(px(space::S))
                    .min_h(px(96.))
                    .flex()
                    .flex_col()
                    .children(lines.into_iter().map(|line| {
                        div()
                            .font_family(crate::look::mono_font())
                            .text_size(px(crate::primitives::tokens::type_size::small()))
                            .text_color(if line.starts_with('$') {
                                ink.title
                            } else {
                                ink.subtitle
                            })
                            .child(line)
                    })),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod frame_tests {
    use super::*;

    #[test]
    fn the_import_page_changes_inside_the_same_opaque_frame() {
        let start = Instant::now();
        let mut stage = Stage::default();
        let source = Some(QuestionId::Source);
        stage.aim(Overlay::of(source), source, false, start);
        assert_eq!(stage.source.value(start), 1.);
        for next in [Some(QuestionId::Color), Some(QuestionId::Style)] {
            stage.aim(Overlay::of(next), next, false, start);
            let turn = start + PREVIEW_SWAP / 2;
            assert_eq!(stage.source.value(turn), 0.5);
            stage.aim(Overlay::of(source), source, false, turn);
            assert_eq!(stage.source.value(turn), 0.5);
            assert_eq!(stage.mock_shown.value(turn), 1.);
            assert!(stage.layers.is_empty());
            stage.aim(None, source, true, turn);
        }
    }

    #[test]
    fn terminal_prepares_the_same_new_tab_that_expands_on_welcome() {
        let start = Instant::now();
        let mut stage = Stage::default();
        let home = Some(QuestionId::Default);
        let terminal = Some(QuestionId::Plugins);
        let welcome = Some(QuestionId::Outro);
        stage.aim(None, home, false, start);
        stage.aim(None, terminal, false, start);
        let turn = start + PREVIEW_SWAP / 2;
        assert_eq!(stage.new_tab.value(turn), 0.5);
        stage.aim(None, welcome, false, turn);
        assert_eq!(stage.new_tab.value(turn), 0.5);
        let end = start + PREVIEW_SWAP;
        assert_eq!(stage.new_tab.value(end), 1.0);
        assert!(!stage.aim(None, terminal, false, end));
        assert_eq!(stage.new_tab.value(end + PREVIEW_SWAP), 1.0);
        stage.aim(None, home, false, end);
        assert_eq!(stage.new_tab.value(end + PREVIEW_SWAP), 0.0);
        assert!(!stage.aim(None, terminal, true, end + PREVIEW_SWAP));
        assert_eq!(stage.new_tab.value(end + PREVIEW_SWAP), 1.0);
        assert!(stage.layers.is_empty());
    }

    #[test]
    fn welcome_opens_in_the_same_window_when_skipping_extras() {
        let start = Instant::now();
        let mut stage = Stage::default();
        let home = Some(QuestionId::Default);
        let welcome = Some(QuestionId::Outro);
        stage.aim(None, home, false, start);
        stage.aim(Overlay::of(welcome), welcome, false, start);
        let turn = start + PREVIEW_SWAP / 2;
        assert!(stage.layers.is_empty());
        assert_eq!(stage.mock_shown.value(turn), 1.0);
        assert_eq!(stage.new_tab.value(turn), 0.5);
        stage.aim(None, home, false, turn);
        assert_eq!(stage.new_tab.value(turn), 0.5);
        assert_eq!(stage.new_tab.value(turn + PREVIEW_SWAP), 0.0);
        assert!(!stage.aim(Overlay::of(welcome), welcome, true, turn + PREVIEW_SWAP));
        assert_eq!(stage.new_tab.value(turn + PREVIEW_SWAP), 1.0);
    }

    #[test]
    fn color_style_and_the_next_section_share_an_opaque_frame() {
        let start = Instant::now();
        let mut stage = Stage::default();
        for (i, id) in [
            QuestionId::Color,
            QuestionId::Style,
            QuestionId::Address,
            QuestionId::Style,
            QuestionId::Color,
            QuestionId::Style,
            QuestionId::Cmdl,
        ]
        .into_iter()
        .enumerate()
        {
            let now = start + PREVIEW_SWAP * i as u32;
            stage.aim(Overlay::of(Some(id)), Some(id), false, now);
            assert!(stage.layers.is_empty());
            for t in [now, now + PREVIEW_SWAP / 2, now + PREVIEW_SWAP] {
                assert_eq!(stage.mock_shown.value(t), 1.0);
            }
        }
    }

    #[test]
    fn reduced_motion_settles_setup_code_layers_even_mid_transition() {
        let mut stage = Stage::default();
        let now = Instant::now();
        let source = Some(QuestionId::Source);
        stage.aim(None, source, false, now);
        stage.aim(Some(Overlay::SetupBrings), source, false, now);
        let turn = now + PREVIEW_SWAP / 2;
        for overlay in [Overlay::SetupBrings, Overlay::SetupApplied] {
            assert!(!stage.aim(Some(overlay), source, true, turn));
            assert_eq!(stage.layers.len(), 1);
            assert_eq!(stage.layers[0].0, overlay);
            assert_eq!(stage.layers[0].2.value(turn), 1.);
            assert_eq!(stage.mock_shown.value(turn), 0.);
        }
        assert!(!stage.aim(None, source, true, turn));
        assert!(stage.layers.is_empty());
        assert_eq!(stage.mock_shown.value(turn), 1.);
    }

    #[test]
    fn reversing_keeps_the_source_opacity_and_reduced_motion_settles_immediately() {
        let mut stage = Stage::default();
        let start = Instant::now();
        stage.aim(None, Some(QuestionId::Color), false, start);
        stage.aim(None, Some(QuestionId::Source), false, start);
        let turn = start + PREVIEW_SWAP / 3;
        let current = stage.source.value(turn);
        assert!(current > 0.0 && current < 1.0);
        stage.aim(None, Some(QuestionId::Color), false, turn);
        assert_eq!(stage.source.value(turn), current);
        assert!(!stage.aim(None, Some(QuestionId::Source), true, turn));
        assert_eq!(stage.source.value(turn), 1.0);
    }
}

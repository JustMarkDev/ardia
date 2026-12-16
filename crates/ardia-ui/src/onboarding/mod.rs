use crate::primitives::controls::flow_buttons;
pub mod copy;
mod entry;
pub mod flow;
pub mod intro_window;
pub mod mock;
pub mod overlay_motion;
pub mod parts;
mod pins;
pub mod plugins_step;
pub mod preview;
mod screens;
pub mod section_pager;
pub mod setup_code;
mod setup_screen;
mod slots;
pub mod source;
pub mod tour;
mod window_layout;

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use ardia_state::actions::ProfilePatch;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, BrowserState, Interest, ProfileId, Topics, WindowId};
use ardia_theme::layout::lights;
use ardia_theme::motion::{duration, ease};
use ardia_theme::{ProfileColor, ProfileTheme};
use gpui::{
    AnyElement, App, ClickEvent, Context, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, Render, ScrollEvent, SharedString, Styled, Window,
    div, img, prelude::*,
};
use serde_json::{Map, Value};

use crate::host::{OnboardingSystem, OnboardingSystemChoice, UiHost, UtilityWindowKind};
use crate::keybindings::{Dismiss, RunCommand, RunReservedCommand};
use crate::look::{Look, ui_font};
use crate::ntp::mark_image;
use crate::primitives::a11y::Accessible;
use crate::primitives::theme_bridge::traffic_light_origin;
use crate::primitives::tokens::{space, spacing};
use crate::scale::px;
use crate::store_link::StoreLink;
use crate::window::backdrop::BackdropDriver;

use crate::swipe_pager::Phase;
use flow::{Context as FlowContext, Effect, Flow, QuestionId, Source};
use parts::{
    BAR_HEIGHT, COLUMN, COLUMN_PAD, Click, Ink, PEEK_OPACITY, PREVIEW_BELOW, SECTION_GAP, TITLE_BAR,
};
use section_pager::{SectionPager, Stops, Turn};

pub use entry::OnboardingRecord;
pub use flow::Step;

pub const ONBOARDING_SIZE: [f32; 2] = [1360.0, 860.0];

pub const SECTION_EDGE: f32 = 32.0;

pub const LEAVE: std::time::Duration = duration::LONG;

pub mod intro {
    pub const ICON: f32 = 96.0;
    pub const INSET: f32 = 28.0;
    pub const ICON_FROM: f32 = 0.6;
    pub const LETTER_RISE: f32 = 14.0;
    pub const TAGLINE_RISE: f32 = 6.0;
    pub const EXIT_SCALE_RISE: f32 = 0.08;
    pub const EXIT_HOLD: f32 = 0.6;
    pub const WORDMARK: &str = "Ardia";
    pub const TAGLINE: &str = "Your new home on the internet";
    pub const LETTER: f32 = 0.52;
    pub const TAGLINE_IN: f32 = 0.6;
    pub const EXIT: f32 = 0.65;
    pub const ICON_AT: f32 = 0.25;
    pub const LETTERS_AT: f32 = 1.15;
    pub const LETTER_STEP: f32 = 0.055;
    pub const SKIP_MS: f32 = ardia_theme::motion::duration::ms(ardia_theme::motion::duration::SLOW);

    pub fn tagline_at() -> f32 {
        LETTERS_AT + (WORDMARK.len() as f32 - 1.0) * LETTER_STEP + LETTER + 0.15
    }

    pub fn exit_at() -> f32 {
        tagline_at() + TAGLINE_IN + 1.1
    }

    pub fn end() -> f32 {
        exit_at() + EXIT
    }
}

pub(crate) struct LookBaseline {
    profile: ProfileId,
    color: ProfileColor,
    theme: Option<Arc<ProfileTheme>>,
}

pub struct OnboardingWindowView {
    pub(crate) host: Arc<dyn UiHost>,
    pub(crate) state: Arc<BrowserState>,
    pub(crate) look: Look,
    pub(crate) flow: Flow,
    pub(crate) target: Option<WindowId>,
    layout_window: Option<WindowId>,
    pub(crate) pin_error: Option<&'static str>,
    pub(crate) pinned_keys: HashMap<(ProfileId, &'static str), pins::TrackedPinEntry>,
    pub(crate) system: OnboardingSystem,
    pub(crate) tiles: Vec<source::SourceTile>,
    pub(crate) source_motion: source::SourceMotion,
    pub(crate) selected_preview: Option<mock::PreviewId>,
    pub(crate) mock: mock::MockWindow,
    pub(crate) director: mock::SceneDirector,
    pub(crate) stage: preview::Stage,
    pub(crate) setup_code: Option<setup_screen::SetupCode>,
    pub(crate) leaving: Option<(Instant, bool)>,
    pub(crate) overlay: overlay_motion::OverlayMotion,
    pub(crate) ring_themes: Vec<(u64, ardia_theme::IconTheme)>,
    pub(crate) editor_shown: Option<Instant>,
    pub(crate) theme_stop: usize,
    pub(crate) wants_frame: bool,
    pub(crate) intro_music_started: bool,
    pub(crate) intro_muted: bool,
    pub(crate) importing: Option<Source>,
    pub(crate) import_after: Option<u64>,
    pub(crate) import_kept: std::cell::RefCell<Option<crate::host_data::ImportProgress>>,
    _import_window: gpui::Subscription,
    pub(crate) intro_started: Instant,
    pub(crate) intro_skipped: Option<Instant>,
    pub(crate) look_baseline: Option<LookBaseline>,
    pub(crate) official_plugins: Option<Vec<crate::host::OfficialPlugin>>,
    pub(crate) plugins_step: plugins_step::PluginsStep,
    pager: SectionPager,
    before_height: Rc<std::cell::Cell<f32>>,
    active_height: Rc<std::cell::Cell<f32>>,
    after_height: Rc<std::cell::Cell<f32>>,
    arriving: Option<i32>,
    placed_section: Option<usize>,
    focus: FocusHandle,
    backdrop: BackdropDriver,
    _focus_lost: gpui::Subscription,
    _appearance: gpui::Subscription,
    _hot_reload: gpui::Subscription,
    app_appearance: Option<ardia_state::settings::Appearance>,
    _store: StoreLink,
    _plugins: crate::host_data::HostLink,
}

impl Focusable for OnboardingWindowView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl OnboardingWindowView {
    pub fn new(host: Arc<dyn UiHost>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::open(host, false, window, cx)
    }

    pub(crate) fn open(
        host: Arc<dyn UiHost>,
        picker: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = crate::store_link::utility_snapshot(host.store());
        crate::scale::sync(&state, cx);
        crate::look::note_window_glass(window);
        let look = Look::new(&state, "", window.appearance());
        let store = StoreLink::new(
            host.store(),
            Interest::Topics(
                Topics::SETTINGS | Topics::PROFILES | Topics::WINDOWS | Topics::HISTORY,
            ),
            window,
            cx,
            Self::sync,
        );
        let plugins_link = crate::host_data::HostLink::new(
            host.host_signal(),
            crate::host_data::HostTopics::PLUGINS
                | crate::host_data::HostTopics::FILE_ICONS
                | crate::host_data::HostTopics::IMPORT,
            window,
            cx,
            Self::on_host_change,
        );
        if crate::platform::capabilities(cx).async_import_refresh() {
            host.import_command(crate::host::ImportCommand::RefreshBrowsers);
        }
        let target = state.main_window_for(None).cloned();
        let record = host.onboarding_record();
        let skip_intro = picker || cx.reduce_motion();
        let flow = entry::flow(record.as_ref(), skip_intro);
        if flow.redo {
            ardia_telemetry::counts::count("onboarding_redo_opened");
        }
        cx.set_global(crate::import::FirstSetupOpen(!flow.redo));
        cx.on_release(|_: &mut OnboardingWindowView, cx| {
            cx.set_global(crate::import::FirstSetupOpen(false));
        })
        .detach();
        let system = host.onboarding_system();
        let official_plugins = host.official_plugins();
        let mut view = OnboardingWindowView {
            host,
            state,
            look,
            flow,
            target,
            layout_window: None,
            pin_error: None,
            pinned_keys: HashMap::new(),
            system,
            tiles: Vec::new(),
            source_motion: source::SourceMotion::default(),
            selected_preview: None,
            mock: mock::MockWindow::new(),
            director: mock::SceneDirector::new(None),
            stage: preview::Stage::default(),
            setup_code: None,
            leaving: None,
            overlay: if skip_intro {
                overlay_motion::OverlayMotion::settled()
            } else {
                overlay_motion::OverlayMotion::new(crate::sidebar::motion_clock::now())
            },
            ring_themes: Vec::new(),
            editor_shown: None,
            theme_stop: 0,
            wants_frame: false,
            intro_music_started: false,
            intro_muted: false,
            importing: None,
            import_after: None,
            import_kept: std::cell::RefCell::new(None),
            _import_window: cx
                .observe_global::<crate::import::ImportWindowOpen>(Self::on_import_window),
            intro_started: crate::sidebar::motion_clock::now(),
            intro_skipped: None,
            look_baseline: None,
            official_plugins,
            plugins_step: plugins_step::PluginsStep::default(),
            pager: SectionPager::default(),
            before_height: Rc::new(std::cell::Cell::new(0.0)),
            active_height: Rc::new(std::cell::Cell::new(0.0)),
            after_height: Rc::new(std::cell::Cell::new(0.0)),
            arriving: None,
            placed_section: None,
            focus: cx.focus_handle(),
            backdrop: BackdropDriver::default(),
            _focus_lost: cx.on_focus_lost(window, |_, window, cx| {
                if let Some(target) = window.focus_lost_restore_target(cx) {
                    window.focus(&target, cx);
                }
            }),
            _appearance: cx.observe_window_appearance(window, |this, window, cx| {
                this.sync(Topics::SETTINGS, window, cx)
            }),
            _hot_reload: cx.observe_global_in::<gpui::HotReloadGeneration>(
                window,
                |this, window, cx| {
                    crate::look::clear_dev_caches();
                    this.look.forget();
                    this.sync(Topics::SETTINGS, window, cx)
                },
            ),
            app_appearance: None,
            _store: store,
            _plugins: plugins_link,
        };
        view.sync_app_appearance(cx);
        view.refresh_tiles();
        if view.flow.step != Step::Intro {
            let flow_cx = view.context();
            view.flow.settle(&flow_cx);
        }
        if !view.flow.redo && record.is_none() {
            view.save_progress();
        }
        let now = crate::sidebar::motion_clock::now();
        view.backdrop.aim(
            view.look.backdrop(crate::window::looks_active(window)),
            false,
            now,
        );
        view.backdrop.apply(window, now);
        window.focus(&view.focus, cx);
        view
    }

    fn sync_app_appearance(&mut self, cx: &mut App) {
        let setting = self.state.settings.appearance;
        if self.app_appearance != Some(setting) {
            self.app_appearance = Some(setting);
            cx.set_window_appearance(crate::look::app_appearance(setting));
        }
    }

    pub fn step(&self) -> Step {
        self.flow.step
    }

    pub fn flow(&self) -> &Flow {
        &self.flow
    }

    pub fn current(&self) -> Option<QuestionId> {
        self.flow.current(&self.context())
    }

    pub(crate) fn context(&self) -> FlowContext {
        let mut cx = FlowContext::of(&self.state, self.target.as_ref().map(WindowId::as_str));
        cx.glass = crate::look::liquid_glass_available();
        cx.plugins_offered = plugins_step::shown(self.official_plugins.as_deref());
        cx
    }

    pub(crate) fn focus_handle_of(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub(crate) fn ink(&self) -> Ink {
        Ink::of(&self.look)
    }

    pub(crate) fn profile(&self) -> ProfileId {
        self.target
            .as_ref()
            .and_then(|id| self.state.window(id.as_str()))
            .map(|w| w.profile_id.clone())
            .unwrap_or_else(|| self.state.last_active_profile())
    }

    fn sync(&mut self, topics: Topics, window: &mut Window, cx: &mut Context<Self>) {
        if topics == Topics::HISTORY {
            if self.flow.step == Step::Pins && self.flow.extras.pins.is_none() {
                cx.notify();
            }
            return;
        }
        self.refresh_state();
        crate::scale::sync(&self.state, cx);
        self.sync_app_appearance(cx);
        if self.look.refresh(&self.state, "", window.appearance()) {
            self.backdrop.aim(
                self.look.backdrop(crate::window::looks_active(window)),
                true,
                crate::sidebar::motion_clock::now(),
            );
        }
        cx.notify();
    }

    pub(crate) fn refresh_state(&mut self) {
        self.state = crate::store_link::utility_snapshot(self.host.store());
        if self.target.as_ref().is_none_or(|id| {
            !self
                .state
                .windows
                .get(id)
                .is_some_and(|w| w.kind == ardia_state::windows::WindowKind::Main)
        }) {
            self.target = self.state.main_window_for(None).cloned();
        }
    }

    pub(crate) fn apply(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Settings { values, from_sync } => {
                    self.host.dispatch(Action::UpdateSettings {
                        patch: SettingsPatch(values.into_iter().collect()),
                        from_sync,
                    })
                }
                Effect::WindowLayout(layout) => self.apply_window_layout(layout),
            }
        }
        self.refresh_state();
    }

    fn revert_color(&mut self, touched: bool) {
        if !touched {
            return;
        }
        if let Some(baseline) = self.look_baseline.take() {
            self.host.dispatch(Action::UpdateProfile {
                profile: baseline.profile,
                patch: ProfilePatch {
                    color: Some(baseline.color),
                    theme: Some(baseline.theme),
                    ..ProfilePatch::default()
                },
            });
            self.refresh_state();
        }
    }

    fn save_progress(&self) {
        if self.flow.redo {
            return;
        }
        self.host.save_onboarding(OnboardingRecord {
            completed: false,
            mode: self.flow.mode,
            step: Some(self.flow.step.key().to_owned()),
            source: self.flow.source.map(|s| s.key().to_owned()),
            preset: Some(self.flow.preset.key().to_owned()),
        });
    }

    fn moved_from(&mut self, before: usize, cx: &FlowContext) {
        let after = self.flow.section_index(cx);
        if after != before {
            self.entered_section();
        }
    }

    fn entered_section(&mut self) {
        let cx = self.context();
        let live: &[&str] = match self.flow.step {
            Step::Layout => &["tabLayout", "addressBar", "commandBarPlacement"],
            Step::Look => &["appearance", "extendWebsiteColor", "interfaceStyle"],
            _ => &[],
        };
        if live.is_empty() || self.flow.sub != 0 {
            return;
        }
        let values = flow::pick(&self.flow, live, &cx);
        let effects = self.flow.live(values, &cx);
        self.apply(effects);
    }

    pub(crate) fn after_step(
        &mut self,
        before: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let flow_cx = self.context();
        if self.flow.finished {
            self.finish(window, cx);
            return;
        }
        self.moved_from(before, &flow_cx);
        if self.flow.step != Step::Source {
            self.setup_code = None;
        }
        if self.flow.step != Step::Pins {
            self.pin_error = None;
        }
        self.save_progress();
        cx.notify();
    }

    pub(crate) fn change(&mut self, patch: Map<String, Value>, live: bool, cx: &mut Context<Self>) {
        if live {
            let flow_cx = self.context();
            let effects = self.flow.live(patch, &flow_cx);
            self.apply(effects);
        } else {
            self.flow.change(patch);
        }
        cx.notify();
    }

    pub(crate) fn preview_color(&mut self, color: ProfileColor, cx: &mut Context<Self>) {
        let profile = self.profile();
        if self.look_baseline.is_none()
            && let Some(current) = self.state.profile(profile.as_str())
        {
            self.look_baseline = Some(LookBaseline {
                profile: profile.clone(),
                color: current.color.preset(),
                theme: current.theme.clone(),
            });
            self.flow.note_color(current.color.preset().key());
        }
        self.host.dispatch(Action::UpdateProfile {
            profile,
            patch: ProfilePatch {
                color: Some(color),
                theme: Some(None),
                ..ProfilePatch::default()
            },
        });
        self.refresh_state();
        cx.notify();
    }

    pub(crate) fn preview_theme(&mut self, theme: Option<ProfileTheme>, cx: &mut Context<Self>) {
        let profile = self.profile();
        if self.look_baseline.is_none()
            && let Some(current) = self.state.profile(profile.as_str())
        {
            self.look_baseline = Some(LookBaseline {
                profile: profile.clone(),
                color: current.color.preset(),
                theme: current.theme.clone(),
            });
            self.flow.note_color(current.color.preset().key());
        }
        self.host.dispatch(Action::UpdateProfile {
            profile,
            patch: ProfilePatch {
                theme: Some(theme.map(Arc::new)),
                ..ProfilePatch::default()
            },
        });
        self.refresh_state();
        cx.notify();
    }

    pub(crate) fn theme_editor_card(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let subject = self.profile();
        let profile = self.state.profile(subject.as_str())?;
        let original =
            crate::theme_editor::preset_starting_theme(profile.color.preset().spec().swatch);
        let editing = profile
            .theme
            .as_deref()
            .cloned()
            .unwrap_or_else(|| original.clone());
        let started = *self
            .editor_shown
            .get_or_insert_with(crate::sidebar::motion_clock::now);
        let t = ease::out_cubic(
            (crate::sidebar::motion_clock::since(started).as_secs_f32()
                / duration::BASE.as_secs_f32())
            .min(1.0),
        );
        let weak = cx.weak_entity();
        let start = original.clone();
        let expected = std::cell::RefCell::new(profile.theme.as_deref().cloned());
        let on_change: crate::theme_editor::Change = Rc::new(move |next, _settle, _window, cx| {
            let kept = (!crate::theme_editor::is_untouched(&next, &start)).then_some(next);
            let _ = weak.update(cx, |this, cx| {
                let current_stored = this
                    .host
                    .store()
                    .snapshot()
                    .profile(this.profile().as_str())
                    .and_then(|p| p.theme.clone());
                let write = {
                    let mut expected = expected.borrow_mut();
                    crate::theme_editor::should_write_theme(
                        &mut expected,
                        current_stored.as_deref(),
                        kept.as_ref(),
                    )
                };
                if !write {
                    return;
                }
                this.preview_theme(kept, cx);
            });
        });
        let weak = cx.weak_entity();
        let on_select: crate::theme_editor::Pick = Rc::new(move |index, _window, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.theme_stop = index;
                cx.notify();
            });
        });
        let weak = cx.weak_entity();
        let on_reset: Option<crate::theme_editor::Action> = profile.theme.is_some().then(|| {
            Rc::new(move |_: &mut Window, cx: &mut App| {
                let _ = weak.update(cx, |this, cx| this.preview_theme(None, cx));
            }) as crate::theme_editor::Action
        });
        let weak = cx.weak_entity();
        let on_texture: crate::theme_editor::TexturePick = Rc::new(move |texture, _, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.refresh_state();
                if this.profile() != subject {
                    return;
                }
                let Some(live) = this.state.profile(subject.as_str()) else {
                    return;
                };
                let preset;
                let current = match live.theme.as_deref() {
                    Some(theme) => theme,
                    None => {
                        preset = crate::theme_editor::preset_starting_theme(
                            live.color.preset().spec().swatch,
                        );
                        &preset
                    }
                };
                let next = crate::theme_editor::with_texture(current, texture);
                this.preview_theme(Some(next), cx);
            });
        });
        if t < 1.0 {
            self.wants_frame = true;
        }
        let ink = self.ink();
        let editor = crate::theme_editor::ThemeEditor {
            id: "onboarding-theme".into(),
            subject: SharedString::from(self.profile().as_str().to_owned()),
            theme: editing,
            start: Some(original),
            selected: self.theme_stop,
            stacked: true,
            p: self.look.p,
            on_change,
            on_select,
            on_reset,
            host: self.host.clone(),
            on_texture,
            native_form: false,
        }
        .render();
        Some(
            parts::card_face(
                parts::panel(&ink)
                    .id("onboarding-theme-card")
                    .p(px(ardia_theme::tokens::space::XL)),
                parts::CardState::Editor,
                &ink,
            )
            .opacity(t)
            .mt(px((1.0 - t) * 4.0))
            .child(editor)
            .into_any_element(),
        )
    }

    pub(crate) fn confirm(
        &mut self,
        question: QuestionId,
        patch: Map<String, Value>,
        picked: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let flow_cx = self.context();
        let before = self.flow.section_index(&flow_cx);
        if question == QuestionId::Color {
            self.look_baseline = None;
        }
        if question != QuestionId::Outro {
            ardia_telemetry::counts::count("onboarding_steps_completed");
        }
        let effects = self.flow.confirm(question, patch, picked, &flow_cx);
        self.apply(effects);
        self.after_step(before, window, cx);
    }

    pub(crate) fn skip(&mut self, whole_step: bool, window: &mut Window, cx: &mut Context<Self>) {
        ardia_telemetry::counts::count("onboarding_steps_skipped");
        let flow_cx = self.context();
        let before = self.flow.section_index(&flow_cx);
        if self.flow.step == Step::Source {
            let redo_source = if self.flow.redo {
                self.flow.redo_source
            } else {
                None
            };
            self.flow.choose_source(redo_source);
        }
        let (effects, color) = self.flow.skip(whole_step, &flow_cx);
        self.apply(effects);
        self.revert_color(color.is_some());
        self.after_step(before, window, cx);
    }

    pub(crate) fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let flow_cx = self.context();
        let before = self.flow.section_index(&flow_cx);
        self.flow.back(&flow_cx);
        self.after_step(before, window, cx);
    }

    pub(crate) fn go_to_section(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let flow_cx = self.context();
        let before = self.flow.section_index(&flow_cx);
        if index == before + 1 {
            if self.flow.step == Step::Source {
                self.key_forward(window, cx);
            } else {
                self.forward(window, cx);
            }
            if self.flow.section_index(&self.context()) != before {
                ardia_telemetry::counts::count("onboarding_click_moves");
            }
            return;
        }
        if let Some((step, sub, _)) = self.flow.sections(&flow_cx).get(index).copied()
            && index < before
        {
            ardia_telemetry::counts::count("onboarding_click_moves");
            self.flow.go_to(step, sub);
            self.after_step(before, window, cx);
        }
    }

    pub(crate) fn skip_intro(&mut self, cx: &mut Context<Self>) {
        if self.flow.step == Step::Intro && self.intro_skipped.is_none() {
            self.intro_skipped = Some(crate::sidebar::motion_clock::now());
            self.host
                .intro_music(crate::host::IntroMusicCommand::Stop { fade: 0.35 });
            cx.notify();
        }
    }

    pub(crate) fn end_intro(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let flow_cx = self.context();
        let before = self.flow.section_index(&flow_cx);
        self.flow.next(&flow_cx);
        if self.flow.section_index(&flow_cx) == before {
            self.entered_section();
        }
        self.after_step(before, window, cx);
    }

    pub(crate) fn finish_with_tour(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_as(true, window, cx);
    }

    pub(crate) fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_as(false, window, cx);
    }

    fn finish_as(&mut self, tour: bool, _: &mut Window, cx: &mut Context<Self>) {
        if self.leaving.is_some() {
            return;
        }
        let (effects, color) = self.flow.revert_all();
        self.apply(effects);
        self.revert_color(color.is_some());
        if self.flow.redo {
            ardia_telemetry::counts::count("onboarding_redo_completed");
        }
        let record = if self.flow.redo {
            OnboardingRecord {
                completed: true,
                mode: self.flow.mode,
                step: None,
                source: self.flow.source.map(|s| s.key().to_owned()),
                preset: Some(self.flow.source.unwrap_or(Source::Dia).key().to_owned()),
            }
        } else {
            let extras = self.host.ntp_extras();
            let choice = extras.telemetry;
            if !extras.existing_user && !choice.decided && !choice.ask_done && !choice.sharing {
                self.host
                    .set_sharing(true, ardia_telemetry::SharingSource::Onboarding, None);
            }
            OnboardingRecord {
                completed: true,
                mode: self.flow.mode,
                step: Some(self.flow.step.key().to_owned()),
                source: self.flow.source.map(|s| s.key().to_owned()),
                preset: Some(self.flow.preset.key().to_owned()),
            }
        };
        self.host.save_onboarding(record);
        let now = crate::sidebar::motion_clock::now();
        self.leaving = Some((now, tour && !self.flow.redo));
        self.overlay.leave(now);
        cx.notify();
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tour = self.leaving.is_some_and(|(_, tour)| tour);
        if tour && let Some(target) = self.target.clone() {
            let keys = crate::keybindings::hint(&self.state, "toggleSidebar");
            tour::start(target, keys, cx);
        } else if self.flow.redo {
            crate::settings::request_pane(crate::settings::rows::Pane::General, cx);
            self.host.open_utility_window(UtilityWindowKind::Settings);
        }
        window.remove_window();
    }

    fn overlay_frame(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> overlay_motion::OverlayFrame {
        let now = crate::sidebar::motion_clock::now();
        self.overlay.show_card(self.flow.step != Step::Intro, now);
        if self.leaving.is_some() && self.overlay.left(now) {
            self.dismiss(window, cx);
        }
        let frame = self.overlay.frame(now);
        if frame.moving {
            window.request_animation_frame();
        }
        frame
    }

    pub(crate) fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.flow.redo {
            return;
        }
        ardia_telemetry::counts::count("onboarding_redo_cancelled");
        let (effects, color) = self.flow.revert_all();
        self.apply(effects);
        self.revert_color(color.is_some());
        crate::settings::request_pane(crate::settings::rows::Pane::General, cx);
        self.host.open_utility_window(UtilityWindowKind::Settings);
        window.remove_window();
    }

    fn refresh_tiles(&mut self) {
        let detected: Vec<String> = self
            .host
            .import_browsers()
            .unwrap_or_default()
            .into_iter()
            .map(|browser| browser.id)
            .collect();
        let before = std::mem::replace(
            &mut self.tiles,
            source::source_tiles(|path| std::path::Path::new(path).exists(), &detected),
        );
        let reconciled = source::reconciled_source(self.flow.source, &before, &self.tiles);
        if reconciled != self.flow.source {
            self.flow.follow_tile(reconciled);
        }
    }

    fn on_host_change(
        &mut self,
        topics: crate::host_data::HostTopics,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if topics.contains(crate::host_data::HostTopics::PLUGINS) {
            self.official_plugins = self.host.official_plugins();
        }
        let refresh = crate::platform::capabilities(cx).async_import_refresh();
        if refresh && topics.contains(crate::host_data::HostTopics::IMPORT) {
            self.refresh_tiles();
        }
        cx.notify();
    }

    pub(crate) fn open_import(&mut self, source: Source, cx: &mut Context<Self>) {
        ardia_telemetry::counts::count("onboarding_imports");
        match source {
            Source::Helium => ardia_telemetry::counts::count("onboarding_helium_imports"),
            Source::Chromium | Source::Vivaldi | Source::Opera => {
                ardia_telemetry::counts::count("onboarding_listed_only_imports")
            }
            _ => {}
        }
        self.importing = Some(source);
        self.import_after = self.host.import_progress().map(|p| p.run);
        self.import_kept.replace(None);
        let tile = self.tiles.iter().find(|t| t.source == source);
        let id = tile.and_then(|t| t.import_id).unwrap_or(source.key());
        let name = tile
            .filter(|t| t.found)
            .map_or(source.name(), |t| t.name.as_str());
        crate::import::request_source(id, name, cx);
        self.host.open_utility_window(UtilityWindowKind::Import);
        cx.notify();
    }

    pub(crate) fn this_import(&self) -> Option<crate::host_data::ImportProgress> {
        self.importing?;
        if let Some(kept) = self.import_kept.borrow().clone() {
            return Some(kept);
        }
        let progress = self
            .host
            .import_progress()
            .filter(|p| self.import_after.is_none_or(|after| p.run > after))?;
        if progress.succeeded() && crate::import::failures(&progress).is_empty() {
            self.import_kept.replace(Some(progress.clone()));
        }
        Some(progress)
    }

    fn on_import_window(&mut self, cx: &mut Context<Self>) {
        let open = cx
            .try_global::<crate::import::ImportWindowOpen>()
            .is_some_and(|o| o.0);
        if open || self.importing.is_none() {
            return;
        }
        if !self
            .this_import()
            .is_some_and(|p| p.succeeded() && crate::import::failures(&p).is_empty())
        {
            self.importing = None;
            cx.notify();
        }
    }

    pub(crate) fn apply_system(&mut self) -> Vec<String> {
        let extras = &self.flow.extras;
        let set_default = extras.set_default.unwrap_or(true);
        let trial = !self.flow.redo && extras.trial.unwrap_or(false);
        let dock = extras.dock.unwrap_or(true);
        let wants_default = !self.system.is_default && (set_default || trial);
        self.host.apply_onboarding_system(OnboardingSystemChoice {
            set_default: wants_default,
            trial: wants_default && !set_default,
            login: extras.login,
            dock: dock && self.system.dock_available && !self.system.in_dock,
        });
        if !wants_default {
            Vec::new()
        } else if set_default {
            vec!["Ardia is your default browser".to_owned()]
        } else {
            vec!["A week as your default browser".to_owned()]
        }
    }

    pub(crate) fn listen(
        &self,
        cx: &mut Context<Self>,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Click {
        Box::new(cx.listener(move |this, _: &ClickEvent, window, cx| run(this, window, cx)))
    }

    pub(crate) fn choose(
        &self,
        cx: &mut Context<Self>,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> parts::Pick {
        let view = cx.entity().downgrade();
        let run = std::rc::Rc::new(run);
        std::rc::Rc::new(move |window, cx| {
            let run = run.clone();
            let _ = view.update(cx, |this, cx| run(this, window, cx));
        })
    }

    fn on_run_command(&mut self, action: &RunCommand, window: &mut Window, cx: &mut Context<Self>) {
        self.command(action.id.as_ref(), window, cx);
    }

    fn on_reserved(
        &mut self,
        action: &RunReservedCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.command(action.id.as_ref(), window, cx);
    }

    fn command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match id {
            "onboarding:next" => self.forward(window, cx),
            "onboarding:back" => self.back(window, cx),
            "onboarding:skip" => self.skip(false, window, cx),
            "onboarding:done" => self.finish(window, cx),
            "std:closeWindow:" | "closeTab" => window.remove_window(),
            _ => {}
        }
    }

    fn on_dismiss(&mut self, _: &Dismiss, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_preview(window, cx);
    }

    fn on_wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.flow.step == Step::Intro {
            return;
        }
        let now = crate::sidebar::motion_clock::now();
        let stops = self.stops(window);
        let (dx, dy) = match event.delta {
            gpui::ScrollDelta::Pixels(delta) => {
                (crate::scale::points(delta.x), crate::scale::points(delta.y))
            }
            gpui::ScrollDelta::Lines(lines) => {
                (lines.x * section_pager::LINE, lines.y * section_pager::LINE)
            }
        };
        if event.momentum_phase != gpui::ScrollPhase::None
            && event.gesture_phase == gpui::ScrollPhase::None
        {
            let ended = matches!(
                event.momentum_phase,
                gpui::ScrollPhase::Ended | gpui::ScrollPhase::Cancelled
            );
            self.pager.momentum(dy, ended, stops, now);
            cx.notify();
            return;
        }
        let phase = match event.gesture_phase {
            gpui::ScrollPhase::MayBegin => Some(Phase::Prepare),
            gpui::ScrollPhase::Began => Some(Phase::Started),
            gpui::ScrollPhase::Changed | gpui::ScrollPhase::Stationary => Some(Phase::Moved),
            gpui::ScrollPhase::Ended => Some(Phase::Ended),
            gpui::ScrollPhase::Cancelled => Some(Phase::Cancelled),
            gpui::ScrollPhase::None => match (event.delta, event.touch_phase) {
                (gpui::ScrollDelta::Pixels(_), gpui::TouchPhase::Started) => Some(Phase::Started),
                (gpui::ScrollDelta::Pixels(_), gpui::TouchPhase::Ended) => Some(Phase::Ended),
                (gpui::ScrollDelta::Pixels(_), gpui::TouchPhase::Moved) if self.pager.engaged() => {
                    Some(Phase::Moved)
                }
                _ => None,
            },
        };
        let turn = match phase {
            Some(phase) => self
                .pager
                .gesture(phase, dx, dy, stops, now, event.timestamp)
                .map(|turn| (turn, "onboarding_swipe_moves")),
            None if dx.abs() > dy.abs() => None,
            None => self
                .pager
                .wheel(-dy, stops, now)
                .map(|turn| (turn, "onboarding_wheel_moves")),
        };
        if let Some((turn, field)) = turn {
            let before = self.flow.section_index(&self.context());
            self.counted_move(field, turn == Turn::Forward, window, cx);
            if self.flow.section_index(&self.context()) == before {
                ardia_telemetry::counts::count("onboarding_swipe_refused");
                self.pager.refused(stops, now);
            }
        }
        cx.notify();
    }

    fn counted_move(
        &mut self,
        field: &'static str,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.flow.section_index(&self.context());
        if forward {
            self.key_forward(window, cx);
        } else {
            self.back(window, cx);
        }
        if self.flow.section_index(&self.context()) != before {
            ardia_telemetry::counts::count(field);
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if keystroke.modifiers.platform || keystroke.modifiers.control || keystroke.modifiers.alt {
            return;
        }
        let native_desktop = crate::platform::capabilities(cx).native_onboarding_desktop();
        match keystroke.key.as_str() {
            "tab" if self.current() == Some(QuestionId::Default) && native_desktop => {
                if keystroke.modifiers.shift {
                    window.focus_prev_in(&self.focus, cx);
                } else {
                    window.focus_next_in(&self.focus, cx);
                }
            }
            "escape" => self.dismiss_preview(window, cx),
            "down" | "pagedown" if self.flow.step != Step::Intro => {
                self.counted_move("onboarding_key_moves", true, window, cx)
            }
            "up" | "pageup" if self.flow.step != Step::Intro => {
                self.counted_move("onboarding_key_moves", false, window, cx)
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    pub(crate) fn intro_done(&self, now: Instant) -> bool {
        match self.intro_skipped {
            Some(at) => now.duration_since(at).as_secs_f32() * 1000.0 >= intro::SKIP_MS,
            None => now.duration_since(self.intro_started).as_secs_f32() >= intro::end(),
        }
    }

    fn intro(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let now = crate::sidebar::motion_clock::now();
        let elapsed = now.duration_since(self.intro_started).as_secs_f32();
        let skip_fade = self
            .intro_skipped
            .map(|at| now.duration_since(at).as_secs_f32() * 1000.0 / intro::SKIP_MS);
        let exit = match skip_fade {
            Some(fade) => ease::out_cubic(fade.min(1.0)),
            None => ease::in_out_quad(((elapsed - intro::exit_at()) / intro::EXIT).clamp(0.0, 1.0)),
        };
        window.request_animation_frame();
        let ink = self.ink();
        let fade =
            |start: f32, length: f32| ease::out_cubic(((elapsed - start) / length).clamp(0.0, 1.0));
        let icon_t = fade(intro::ICON_AT, 0.45);
        let tagline_t = fade(intro::tagline_at(), intro::TAGLINE_IN);
        let opacity = if skip_fade.is_some() {
            1.0 - exit
        } else {
            let hold = intro::EXIT_HOLD;
            if exit <= hold {
                1.0
            } else {
                1.0 - (exit - hold) / (1.0 - hold)
            }
        };
        let scale = 1.0 + intro::EXIT_SCALE_RISE * exit;
        let icon_side = intro::ICON * (intro::ICON_FROM + (1.0 - intro::ICON_FROM) * icon_t);
        let wordmark_size = px(crate::primitives::tokens::type_size::wordmark());
        let tagline_size = px(crate::primitives::tokens::type_size::large());
        if !self.intro_music_started {
            self.intro_music_started = true;
            self.intro_muted = self.host.intro_music_muted();
            self.host.intro_music(crate::host::IntroMusicCommand::Play {
                muted: self.intro_muted,
            });
        }
        let muted = self.intro_muted;
        let mute = self.listen(cx, move |this, _, cx| {
            this.intro_muted = !muted;
            this.host
                .intro_music(crate::host::IntroMusicCommand::SetMuted(!muted));
            this.host
                .intro_music(crate::host::IntroMusicCommand::SaveMuted(!muted));
            cx.notify();
        });
        let mute_label = if muted {
            "Unmute intro music"
        } else {
            "Mute intro music"
        };
        let mute_button = flow_buttons::circle_button(
            "onboarding-intro-mute",
            mute_label,
            &ink.actions,
            Some(mute),
        )
        .tooltip(crate::primitives::controls::tooltip(
            mute_label.into(),
            &self.look.p,
        ))
        .child(crate::icon_picker::symbols::symbol(
            self.host.as_ref(),
            if muted {
                "speaker.slash.fill"
            } else {
                "speaker.wave.3.fill"
            },
            13.,
            20.,
            crate::icon_picker::symbols::SymbolWeight::Medium,
            ink.actions.no_thanks_text,
        ));
        let skip = self.listen(cx, |this, _, cx| this.skip_intro(cx));
        div()
            .id("onboarding-intro")
            .debug_selector(|| "onboarding-intro".into())
            .absolute()
            .inset_0()
            .bg(if ink.dark {
                crate::onboarding::parts::shade(1.)
            } else {
                crate::onboarding::parts::highlight(1.)
            })
            .opacity(opacity)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(spacing(space::XL)))
                    .scale(scale)
                    .child(
                        div()
                            .size(px(intro::ICON))
                            .flex()
                            .items_center()
                            .justify_center()
                            .opacity((icon_t / 0.4).min(1.0))
                            .child(img(mark_image()).size(px(icon_side))),
                    )
                    .child(
                        div()
                            .id("onboarding-wordmark")
                            .a11y(crate::primitives::a11y::Role::Group, intro::WORDMARK)
                            .flex()
                            .flex_row()
                            .children(intro::WORDMARK.chars().enumerate().map(|(i, ch)| {
                                let t = fade(
                                    intro::LETTERS_AT + i as f32 * intro::LETTER_STEP,
                                    intro::LETTER,
                                );
                                div()
                                    .mt(px(intro::LETTER_RISE * (1.0 - t)))
                                    .opacity(t)
                                    .text_size(wordmark_size)
                                    .font_weight(FontWeight::EXTRA_LIGHT)
                                    .text_color(ink.title)
                                    .child(SharedString::from(ch.to_string()))
                            })),
                    )
                    .child(
                        div()
                            .mt(px(intro::TAGLINE_RISE * (1.0 - tagline_t)))
                            .opacity(tagline_t)
                            .text_size(tagline_size)
                            .font_weight(FontWeight::LIGHT)
                            .text_color(ink.subtitle)
                            .child(intro::TAGLINE),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(px(intro::INSET))
                    .bottom(px(intro::INSET))
                    .child(mute_button),
            )
            .child(
                div()
                    .absolute()
                    .right(px(intro::INSET))
                    .bottom(px(intro::INSET))
                    .child(flow_buttons::secondary_button(
                        "onboarding-intro-skip",
                        "Skip",
                        false,
                        &ink.actions,
                        skip,
                    )),
            )
            .into_any_element()
    }

    fn viewport_height(window: &Window) -> f32 {
        (f32::from(window.viewport_size().height) / crate::scale::current()
            - TITLE_BAR
            - BAR_HEIGHT)
            .max(1.0)
    }

    fn stops(&self, window: &Window) -> Stops {
        self.stops_in(&self.context(), window)
    }

    fn stops_in(&self, flow_cx: &FlowContext, window: &Window) -> Stops {
        let count = self.flow.sections(flow_cx).len();
        let active = self.flow.section_index(flow_cx);
        let measured = |cell: &Rc<std::cell::Cell<f32>>| Some(cell.get()).filter(|h| *h > 0.0);
        Stops::of(
            Self::viewport_height(window),
            SECTION_EDGE,
            SECTION_GAP,
            self.active_height.get(),
            (active > 0)
                .then(|| measured(&self.before_height))
                .flatten(),
            (active + 1 < count && self.can_key_forward_in(flow_cx))
                .then(|| measured(&self.after_height))
                .flatten(),
        )
    }

    fn reanchor(&mut self, active: usize, viewport: f32, now: Instant) {
        let placed = self.placed_section.replace(active);
        if self.pager.engaged() {
            let at = self.pager.position(now);
            self.pager.place(at);
        }
        let before = self.before_height.get();
        let here = self.active_height.get();
        let after = self.after_height.get();
        let entry = |height: f32| section_pager::fit(height, viewport, SECTION_EDGE);
        match placed {
            Some(from) if active == from + 1 && here > 0.0 && after > 0.0 => {
                self.pager.shift(-(here + SECTION_GAP));
                self.before_height.set(here);
                self.active_height.set(after);
                self.after_height.set(0.0);
                self.pager.retarget(entry(after).lo, now);
            }
            Some(from) if active + 1 == from && here > 0.0 && before > 0.0 => {
                self.pager.shift(before + SECTION_GAP);
                self.after_height.set(here);
                self.active_height.set(before);
                self.before_height.set(0.0);
                self.pager.retarget(entry(before).hi, now);
            }
            placed => {
                self.before_height.set(0.0);
                self.active_height.set(0.0);
                self.after_height.set(0.0);
                self.arriving = Some(match placed {
                    Some(from) if active < from => -1,
                    Some(_) => 1,
                    None => 0,
                });
            }
        }
    }

    fn section_stack(
        &mut self,
        flow_cx: &FlowContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = crate::sidebar::motion_clock::now();
        let sections = self.flow.sections(flow_cx);
        let active = self.flow.section_index(flow_cx);
        let viewport = Self::viewport_height(window);
        self.pager.hold_still(cx.reduce_motion());
        if self.placed_section != Some(active) {
            self.reanchor(active, viewport, now);
        }
        let stops = self.stops_in(flow_cx, window);
        if self.active_height.get() > 0.0 {
            match self.arriving.take() {
                Some(0) => self.pager.place(stops.lo),
                Some(direction) => {
                    let entry = if direction > 0 { stops.lo } else { stops.hi };
                    self.pager
                        .place(entry - direction as f32 * SECTION_GAP * 2.0);
                    self.pager.retarget(entry, now);
                }
                None => self.pager.keep_in(stops, now),
            }
        }
        let y = self.pager.position(now);
        if self.pager.running() {
            window.request_animation_frame();
        }
        let (progress, toward) = stops.progress(y);
        let lift = (1.0 - PEEK_OPACITY) * progress;
        let lit = |direction: i32| PEEK_OPACITY + if toward == direction { lift } else { 0.0 };
        let active_top = -y;
        let probe = |cell: Rc<std::cell::Cell<f32>>| {
            gpui::canvas(
                move |bounds, window, _| {
                    let height = f32::from(bounds.size.height) / crate::scale::current();
                    if cell.replace(height) != height {
                        window.request_animation_frame();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0()
        };
        let peek = |this: &mut Self,
                    index: usize,
                    label: &'static str,
                    opacity: f32,
                    cell: Rc<std::cell::Cell<f32>>,
                    cx: &mut Context<Self>|
         -> Option<AnyElement> {
            let (_, _, id) = *sections.get(index)?;
            let body = this.section(id, flow_cx, cx);
            let reachable =
                index < active || (index == active + 1 && this.can_key_forward_in(flow_cx));
            let go = this.listen(cx, move |this, window, cx| {
                this.go_to_section(index, window, cx)
            });
            Some(
                div()
                    .id(SharedString::from(format!("onboarding-peek-{index}")))
                    .relative()
                    .flex_none()
                    .opacity(opacity)
                    .debug_selector(move || label.into())
                    .child(probe(cell))
                    .child(body)
                    .child(
                        div()
                            .id(SharedString::from(format!("onboarding-peek-cover-{index}")))
                            .absolute()
                            .inset_0()
                            .block_mouse_except_scroll()
                            .when(reachable, |this| this.cursor_pointer().on_click(go)),
                    )
                    .into_any_element(),
            )
        };
        let before = active.checked_sub(1).and_then(|index| {
            let cell = self.before_height.clone();
            peek(self, index, "onboarding-peek-before", lit(-1), cell, cx)
        });
        let after = {
            let cell = self.after_height.clone();
            peek(self, active + 1, "onboarding-peek-after", lit(1), cell, cx)
        };
        let current = sections
            .get(active)
            .copied()
            .map(|(_, _, id)| self.section(id, flow_cx, cx));
        let active_opacity = 1.0 - lift;
        div()
            .id("onboarding-sections")
            .debug_selector(|| "onboarding-sections".into())
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .children(before.map(|before| {
                div()
                    .absolute()
                    .left(px(COLUMN_PAD))
                    .right(px(COLUMN_PAD))
                    .bottom(px(viewport - (active_top - SECTION_GAP)))
                    .child(before)
            }))
            .child(
                div()
                    .absolute()
                    .left(px(COLUMN_PAD))
                    .right(px(COLUMN_PAD))
                    .top(px(active_top))
                    .flex()
                    .flex_col()
                    .gap(px(SECTION_GAP))
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .opacity(active_opacity)
                            .debug_selector(|| "onboarding-active".into())
                            .child(probe(self.active_height.clone()))
                            .children(current),
                    )
                    .children(after),
            )
            .into_any_element()
    }
}

impl Render for OnboardingWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::chrome_slots::sync_thread(cx);
        crate::sidebar::motion_clock::note_still(cx.reduce_motion());
        crate::profiled::profiled_root(
            ardia_profile::FrameSlot::Onboarding,
            self.render_root(window, cx),
        )
    }
}

impl OnboardingWindowView {
    fn render_root(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        self.backdrop
            .place_lights(traffic_light_origin(lights::SETTINGS_CENTER), window);
        self.backdrop.fit(&self.look, window);
        let now = crate::sidebar::motion_clock::now();
        if self.backdrop.apply(window, now) {
            window.request_animation_frame();
        }
        let ink = self.ink();
        let overlay = self.overlay_frame(window, cx);
        let fade = (overlay.presence < 1.0).then_some(overlay.presence);
        let width = f32::from(window.viewport_size().width) / crate::scale::current();
        let show_preview = width >= PREVIEW_BELOW;
        let root = div()
            .when_some(fade, |this, fade| this.opacity(fade))
            .id("onboarding-window")
            .children(self.backdrop.fallback(window))
            .key_context("ArdiaWindow OnboardingWindow")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .font_family(ui_font())
            .text_color(ink.title)
            .on_action(cx.listener(Self::on_run_command))
            .on_action(cx.listener(Self::on_reserved))
            .on_action(cx.listener(Self::on_dismiss))
            .on_key_down(cx.listener(Self::on_key))
            .on_scroll(cx.listener(Self::on_wheel));
        if self.flow.step == Step::Intro && self.intro_done(now) {
            self.end_intro(window, cx);
        }
        if self.flow.step == Step::Intro {
            let intro = self.intro(window, cx);
            return root
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(TITLE_BAR))
                        .on_mouse_down(MouseButton::Left, |_, window, _| {
                            crate::sidebar::header::move_window_natively(window)
                        }),
                )
                .child(intro);
        }
        let flow_cx = self.context();
        self.selected_preview = None;
        let header = self.header(cx);
        let stack = slots::questions(self.flow.step, self.section_stack(&flow_cx, window, cx));
        if std::mem::take(&mut self.wants_frame) {
            window.request_animation_frame();
        }
        let actions = self.actions(&flow_cx, cx);
        let preview = show_preview.then(|| self.preview_stage(&flow_cx, window, cx));
        let card = div()
            .id("onboarding-card")
            .debug_selector(|| "onboarding-card".into())
            .absolute()
            .left_0()
            .right_0()
            .top(px(overlay.card_rise))
            .h_full()
            .when(overlay.card_opacity < 1.0, |this| {
                this.opacity(overlay.card_opacity)
            })
            .when((overlay.card_scale - 1.0).abs() > 1e-5, |this| {
                this.scale(overlay.card_scale)
            })
            .flex()
            .flex_row()
            .when(!show_preview, |this| this.justify_center())
            .child(
                div()
                    .w(px(COLUMN.min(width)))
                    .flex_none()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(stack)
                    .child(
                        div()
                            .h(px(BAR_HEIGHT))
                            .flex_none()
                            .px(px(COLUMN_PAD))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(ardia_theme::tokens::space::ML))
                            .debug_selector(|| "onboarding-actions".into())
                            .children(actions),
                    ),
            )
            .children(preview);
        root.child(card)
    }
}

#[cfg(test)]
mod tests;

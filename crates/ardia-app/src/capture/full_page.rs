use std::collections::HashMap;
use std::time::Duration;

use ardia_engine::CapturedImage;
use ardia_state::windows::ToastKind;
use ardia_state::{Action, TabId, WindowId};
use base64::Engine as _;
use serde_json::{Value, json};

use super::{PAGES, PageCapture as _};
use crate::coordinator::AppCoordinator;

pub const CAPTURING: &str = "Capturing the full page…";
pub const OF_PAGES: &str = "captures_of_pages";
const METRICS_DEADLINE: Duration = Duration::from_secs(2);
const PICTURE_DEADLINE: Duration = Duration::from_secs(20);
const MOST_PIXELS: f64 = 16_384.0;
const FEWEST_PER_CSS: f64 = 0.25;
const MOST_PER_CSS: f64 = 16.0;

pub struct Run {
    pub attempt: u64,
    pub window: WindowId,
    pub consent: crate::counted::Token,
    pub source: Option<super::save::CaptureSource>,
}

#[derive(Default)]
pub struct FullPages {
    runs: HashMap<TabId, Run>,
    progress: HashMap<WindowId, Progress>,
    last: u64,
}

#[derive(Default)]
struct Progress {
    pending: usize,
    sticky: Vec<u64>,
}

pub struct Finished {
    pub still_coming: usize,
    pub dismiss: Vec<u64>,
}

impl FullPages {
    pub fn begin(
        &mut self,
        tab: &TabId,
        window: &WindowId,
        consent: crate::counted::Token,
        source: Option<super::save::CaptureSource>,
    ) -> Option<(u64, bool)> {
        if self.runs.contains_key(tab) {
            return None;
        }
        self.last += 1;
        self.runs.insert(
            tab.clone(),
            Run {
                attempt: self.last,
                window: window.clone(),
                consent,
                source,
            },
        );
        let progress = self.progress.entry(window.clone()).or_default();
        progress.pending += 1;
        Some((self.last, progress.sticky.is_empty()))
    }

    pub fn is_running(&self, tab: &TabId) -> bool {
        self.runs.contains_key(tab)
    }

    pub fn is_current(&self, tab: &TabId, attempt: u64) -> bool {
        self.runs.get(tab).is_some_and(|run| run.attempt == attempt)
    }

    pub fn note_sticky(&mut self, window: &WindowId, toast: u64) {
        self.progress
            .entry(window.clone())
            .or_default()
            .sticky
            .push(toast);
    }

    pub fn finish(&mut self, tab: &TabId, attempt: u64) -> Option<(Run, Finished)> {
        self.end(tab, attempt)
    }

    fn end(&mut self, tab: &TabId, attempt: u64) -> Option<(Run, Finished)> {
        if !self.is_current(tab, attempt) {
            return None;
        }
        let run = self.runs.remove(tab)?;
        let window = run.window.clone();
        let progress = self.progress.entry(window.clone()).or_default();
        progress.pending = progress.pending.saturating_sub(1);
        let still_coming = progress.pending;
        let dismiss = if still_coming == 0 {
            std::mem::take(&mut progress.sticky)
        } else {
            Vec::new()
        };
        if still_coming == 0 {
            self.progress.remove(&window);
        }
        Some((
            run,
            Finished {
                still_coming,
                dismiss,
            },
        ))
    }

    pub fn drop_tab(&mut self, tab: &TabId) -> Option<(Run, Finished)> {
        let attempt = self.runs.get(tab)?.attempt;
        self.end(tab, attempt)
    }
}

pub fn still_coming_note(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some("capturing 1 more page…".to_owned()),
        more => Some(format!("capturing {more} more pages…")),
    }
}

pub fn screenshot_params(metrics: &Value) -> Option<(Value, (f64, f64))> {
    let css_width = metrics.pointer("/cssContentSize/width")?.as_f64()?;
    let css_height = metrics.pointer("/cssContentSize/height")?.as_f64()?;
    let device_width = metrics.pointer("/contentSize/width")?.as_f64()?;
    let per_css = device_width / css_width;
    if !(css_width >= 1.0 && css_height >= 1.0 && css_height.is_finite())
        || !(FEWEST_PER_CSS..=MOST_PER_CSS).contains(&per_css)
    {
        return None;
    }
    let (height, scale) = if css_height > MOST_PIXELS {
        (MOST_PIXELS, 1.0 / per_css)
    } else {
        (css_height, (MOST_PIXELS / (css_height * per_css)).min(1.0))
    };
    let params = json!({
        "format": "png",
        "captureBeyondViewport": true,
        "fromSurface": true,
        "clip": { "x": 0, "y": 0, "width": css_width, "height": height, "scale": scale },
    });
    Some((params, (css_width, height)))
}

impl AppCoordinator {
    pub(crate) fn capture_full_page_in(&self, tab: &TabId) {
        let state = self.store.snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        if !super::captures_page(&listed.url) {
            return;
        }
        let window = listed.window_id.clone();
        let (Some(engine), Some(engine_tab)) = (self.engine(), self.engine_tab(tab)) else {
            return;
        };
        let consent = crate::counted::token();
        let source = Some(super::save::CaptureSource {
            profile: listed.profile_id.clone(),
            url: listed.url.clone(),
        });
        let Some((attempt, first)) =
            self.bridge
                .lock()
                .capture
                .pages
                .begin(tab, &window, consent.clone(), source)
        else {
            return;
        };
        if self.bridge.lock().capture.tab_of(&window).as_ref() == Some(tab) {
            self.end_capture_in(&window);
        }
        ardia_telemetry::counts::add_for(consent.as_ref(), super::STARTED, 1);
        if !PAGES.begin_copy(engine.as_ref(), engine_tab, attempt) {
            self.full_page_done(tab, attempt, consent, None);
            return;
        }
        if first {
            let toast = self.capture_sticky_toast(
                &window,
                CAPTURING.to_owned(),
                super::COPIED_SYMBOL,
                None,
            );
            self.bridge.lock().capture.pages.note_sticky(&window, toast);
        }
        let metrics = engine.devtools_call(
            engine_tab,
            "Page.getLayoutMetrics",
            Some(json!({})),
            METRICS_DEADLINE,
        );
        let me = self.weak();
        let tab = tab.clone();
        self.spawn(async move {
            let params = metrics.await.ok().as_ref().and_then(screenshot_params);
            let still_running = me
                .upgrade()
                .is_some_and(|me| me.bridge.lock().capture.pages.is_current(&tab, attempt));
            if !still_running {
                return;
            }
            let shot = match params {
                Some((params, points)) => {
                    let cover = engine.cover_page(engine_tab, false).await.ok().flatten();
                    if !PAGES.copy_is_live(engine.as_ref(), attempt)
                        || !me.upgrade().is_some_and(|me| {
                            me.bridge.lock().capture.pages.is_current(&tab, attempt)
                        })
                    {
                        if let Some(cover) = cover {
                            let _ = engine.uncover_page(engine_tab, cover, true);
                        }
                        engine.cancel_capture_copy(attempt);
                        return;
                    }
                    let reply = engine
                        .devtools_call(
                            engine_tab,
                            "Page.captureScreenshot",
                            Some(params),
                            PICTURE_DEADLINE,
                        )
                        .await;
                    if let Some(cover) = cover {
                        let _ = engine.uncover_page(engine_tab, cover, true);
                    }
                    reply
                        .ok()
                        .and_then(|reply| {
                            reply.get("data").and_then(Value::as_str).map(str::to_owned)
                        })
                        .map(|data| (data, points))
                }
                None => None,
            };
            let Some(me) = me.upgrade() else {
                return;
            };
            let Some((data, points)) = shot else {
                me.full_page_done(&tab, attempt, consent, None);
                return;
            };
            let weak = me.weak();
            let counted = consent.clone();
            let decoding = tab.clone();
            let started =
                crate::counted::thread_under("ardia-capture-page", consent.clone(), move || {
                    let png = base64::engine::general_purpose::STANDARD
                        .decode(data.as_bytes())
                        .ok();
                    if let Some(me) = weak.upgrade() {
                        me.post_under(counted.clone(), move |me| {
                            me.full_page_decoded(&decoding, attempt, counted, png, points)
                        });
                    }
                });
            if started.is_err() {
                me.full_page_done(&tab, attempt, consent, None);
            }
        });
    }

    fn full_page_decoded(
        &self,
        tab: &TabId,
        attempt: u64,
        consent: crate::counted::Token,
        png: Option<Vec<u8>>,
        points: (f64, f64),
    ) {
        if !self.bridge.lock().capture.pages.is_current(tab, attempt) {
            return;
        }
        let (Some(_), Some(png)) = (self.engine(), png) else {
            self.full_page_done(tab, attempt, consent, None);
            return;
        };
        let reply = PAGES.copy_image(self, png, points, attempt);
        let me = self.weak();
        let tab = tab.clone();
        self.spawn(async move {
            let copied = reply.await.ok();
            if let Some(me) = me.upgrade() {
                me.full_page_done(&tab, attempt, consent, copied);
            }
        });
    }

    fn full_page_done(
        &self,
        tab: &TabId,
        attempt: u64,
        consent: crate::counted::Token,
        copied: Option<CapturedImage>,
    ) {
        if let Some(engine) = self.engine() {
            engine.cancel_capture_copy(attempt);
        }
        let Some((run, finished)) = self.bridge.lock().capture.pages.finish(tab, attempt) else {
            return;
        };
        let window = run.window;
        for toast in finished.dismiss {
            let _ = self.dispatch_quietly(Action::DismissToast {
                window: window.clone(),
                id: toast,
            });
        }
        let note = still_coming_note(finished.still_coming);
        let (message, symbol, save, field) = match copied {
            Some(image) => {
                let size = format!("{} × {}", image.width, image.height);
                let detail = note
                    .as_ref()
                    .map_or(size.clone(), |note| format!("{size} · {note}"));
                let save = self.keep_capture(&window, run.source, image.png);
                let copied = super::copied_message(PAGES.reaches_system_clipboard(self));
                (
                    format!("{copied}\n{detail}"),
                    super::COPIED_SYMBOL,
                    save,
                    OF_PAGES,
                )
            }
            None => {
                let message = match &note {
                    Some(note) => format!("{}\n{}", super::NOT_CAPTURED, capitalized(note)),
                    None => super::NOT_CAPTURED.to_owned(),
                };
                (message, super::FAILED_SYMBOL, None, super::FAILED)
            }
        };
        ardia_telemetry::counts::add_for(consent.as_ref(), field, 1);
        if finished.still_coming > 0 {
            let toast = self.capture_sticky_toast(&window, message, symbol, save);
            self.bridge.lock().capture.pages.note_sticky(&window, toast);
        } else {
            self.capture_toast(&window, message, symbol, save);
        }
    }

    pub(crate) fn drop_full_page(&self, tab: &TabId) {
        let Some((run, finished)) = self.bridge.lock().capture.pages.drop_tab(tab) else {
            return;
        };
        if let Some(engine) = self.engine() {
            engine.cancel_capture_copy(run.attempt);
        }
        ardia_telemetry::counts::add_for(run.consent.as_ref(), super::CANCELLED, 1);
        for toast in finished.dismiss {
            let _ = self.dispatch_quietly(Action::DismissToast {
                window: run.window.clone(),
                id: toast,
            });
        }
    }

    pub(crate) fn capture_sticky_toast(
        &self,
        window: &WindowId,
        message: String,
        symbol: &str,
        action: Option<String>,
    ) -> u64 {
        let now = ardia_state::store::now_ms();
        let mut toast =
            ardia_ui::popovers::toast::toast(message, ToastKind::Info, action.as_deref(), now);
        toast.icon = Some(symbol.to_owned());
        toast.expires_at = None;
        let id = toast.id;
        let _ = self.dispatch_quietly(Action::PushToast {
            window: window.clone(),
            toast,
        });
        id
    }
}

fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: &str) -> TabId {
        TabId::new(id)
    }

    fn window() -> WindowId {
        WindowId::new("w1")
    }

    #[test]
    fn one_run_per_tab_and_only_the_first_in_a_window_shows_progress() {
        let mut pages = FullPages::default();
        let source = super::super::save::CaptureSource {
            profile: ardia_state::ProfileId::new("source-profile"),
            url: "https://source.example/page".to_owned(),
        };
        let (first, shows) = pages
            .begin(&tab("a"), &window(), None, Some(source))
            .unwrap();
        assert!(shows);
        pages.note_sticky(&window(), 10);
        assert!(pages.begin(&tab("a"), &window(), None, None).is_none());
        let (_, shows) = pages.begin(&tab("b"), &window(), None, None).unwrap();
        assert!(!shows);
        let (run, finished) = pages.finish(&tab("a"), first).unwrap();
        let source = run
            .source
            .expect("the original source is kept through completion");
        assert_eq!(source.profile.as_str(), "source-profile");
        assert_eq!(source.url, "https://source.example/page");
        assert_eq!(finished.still_coming, 1);
        assert!(finished.dismiss.is_empty());
    }

    #[test]
    fn the_last_result_in_a_window_dismisses_every_sticky_toast() {
        let mut pages = FullPages::default();
        let (a, _) = pages.begin(&tab("a"), &window(), None, None).unwrap();
        pages.note_sticky(&window(), 10);
        let (b, _) = pages.begin(&tab("b"), &window(), None, None).unwrap();
        pages.finish(&tab("a"), a).unwrap();
        pages.note_sticky(&window(), 11);
        let (_, finished) = pages.finish(&tab("b"), b).unwrap();
        assert_eq!(finished.still_coming, 0);
        assert_eq!(finished.dismiss, vec![10, 11]);
    }

    #[test]
    fn a_dropped_run_never_finishes_again() {
        let mut pages = FullPages::default();
        let (a, _) = pages.begin(&tab("a"), &window(), None, None).unwrap();
        assert_eq!(
            pages.drop_tab(&tab("a")).map(|(run, _)| run.attempt),
            Some(a)
        );
        assert!(pages.finish(&tab("a"), a).is_none());
        assert!(!pages.is_running(&tab("a")));
    }

    #[test]
    fn a_tall_page_is_scaled_down_to_fit_but_keeps_its_size_in_points() {
        let metrics = json!({ "cssContentSize": { "width": 900.0, "height": 3000.0 }, "contentSize": { "width": 1800.0, "height": 6000.0 } });
        let (params, points) = screenshot_params(&metrics).unwrap();
        assert_eq!(params["clip"]["scale"], 1.0);
        assert_eq!(params["clip"]["height"], 3000.0);
        assert_eq!(points, (900.0, 3000.0));
        let tall = json!({ "cssContentSize": { "width": 900.0, "height": 9430.0 }, "contentSize": { "width": 1800.0 } });
        let (params, points) = screenshot_params(&tall).unwrap();
        let scale = params["clip"]["scale"].as_f64().unwrap();
        assert!((scale - 16_384.0 / (9430.0 * 2.0)).abs() < 1e-9);
        assert_eq!(points, (900.0, 9430.0));
        let huge = json!({ "cssContentSize": { "width": 900.0, "height": 40_000.0 }, "contentSize": { "width": 1800.0 } });
        let (params, points) = screenshot_params(&huge).unwrap();
        assert_eq!(params["clip"]["scale"], 0.5);
        assert_eq!(params["clip"]["height"], 16_384.0);
        assert_eq!(points, (900.0, 16_384.0));
        for broken in [
            json!({ "cssContentSize": { "width": 0.0, "height": 10.0 }, "contentSize": { "width": 10.0 } }),
            json!({ "cssContentSize": { "width": 900.0, "height": 3000.0 } }),
            json!({ "cssContentSize": { "width": 900.0, "height": 3000.0 }, "contentSize": { "width": 90_000.0 } }),
        ] {
            assert!(screenshot_params(&broken).is_none());
        }
    }

    #[test]
    fn the_note_counts_the_pages_still_coming() {
        assert_eq!(still_coming_note(0), None);
        assert_eq!(still_coming_note(1).unwrap(), "capturing 1 more page…");
        assert_eq!(still_coming_note(2).unwrap(), "capturing 2 more pages…");
        assert_eq!(
            capitalized("capturing 1 more page…"),
            "Capturing 1 more page…"
        );
    }
}

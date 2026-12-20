mod full_page;
mod lookup;
mod save;
mod sessions;
mod visible_page;

use crate::platform::capture::PAGES;

use std::sync::Arc;
use std::time::Duration;

use ardia_engine::{BrowserEngine, CaptureFrame, CapturedImage, Reply};
use ardia_state::windows::ToastKind;
use ardia_state::{Action, TabId, WindowId};
use ardia_ui::host_data::HostTopics;
use ardia_ui::window::capture::{CaptureRect, CaptureShown};
use gpui::RenderImage;

pub use save::{SAVE_FAILED, SAVED_TITLE, capture_file_name};
pub use sessions::{Captures, pixel_area};

use crate::coordinator::AppCoordinator;

pub const STARTED: &str = "captures_started";
pub const OF_AREAS: &str = "captures_of_areas";
pub const OF_BLOCKS: &str = "captures_of_blocks";
pub const CANCELLED: &str = "captures_cancelled";
pub const FAILED: &str = "captures_failed";
pub const SAVED: &str = "captures_saved";
pub const COPIED: &str = "Capture copied";
pub const KEPT: &str = "Captured, not copied";
pub const NOT_CAPTURED: &str = "Couldn't capture the page";
pub const COPIED_SYMBOL: &str = "camera.viewfinder";
pub const FAILED_SYMBOL: &str = "exclamationmark.triangle";
const SETTLED_SCROLL: Duration = Duration::from_millis(150);

pub(crate) trait PageCapture: Sync {
    fn takes_frames(&self) -> bool;
    fn begin_copy(
        &self,
        engine: &dyn BrowserEngine,
        tab: ardia_engine::EngineTabId,
        job: u64,
    ) -> bool;
    fn copy_is_live(&self, engine: &dyn BrowserEngine, job: u64) -> bool;
    fn copy_image(
        &self,
        app: &AppCoordinator,
        png: Vec<u8>,
        points: (f64, f64),
        job: u64,
    ) -> Reply<CapturedImage>;
    fn reaches_system_clipboard(&self, app: &AppCoordinator) -> bool;
    fn forward_current_scroll(&self, app: &AppCoordinator, tab: &TabId);
}

pub fn desktop_copy_reaches_clipboard(hidden: bool, native_wayland_host: bool) -> bool {
    !hidden && !native_wayland_host
}

pub fn captures_page(url: &str) -> bool {
    !url.is_empty() && !ardia_ui::pages::is_internal(url)
}

pub fn captures_frames(url: &str) -> bool {
    PAGES.takes_frames() && captures_page(url)
}

pub fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    if png.get(..8)? != SIGNATURE || png.get(12..16)? != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(png.get(16..20)?.try_into().ok()?);
    let height = u32::from_be_bytes(png.get(20..24)?.try_into().ok()?);
    (width > 0 && height > 0).then_some((width, height))
}

pub fn copy_png_here(
    app: &AppCoordinator,
    png: Vec<u8>,
    reaches_clipboard: bool,
) -> Reply<CapturedImage> {
    let Some((width, height)) = png_size(&png) else {
        return Reply::err(ardia_engine::EngineError::bad_argument(
            "the captured page isn't a PNG",
        ));
    };
    if reaches_clipboard {
        app.effect(crate::coordinator::ShellEffect::CopyImage(png.clone()));
    } else {
        log::info!("the capture stays in this instance: its copy can't reach the system clipboard");
    }
    Reply::ok(CapturedImage { width, height, png })
}

pub(crate) fn copied_message(reaches_clipboard: bool) -> &'static str {
    if reaches_clipboard { COPIED } else { KEPT }
}

fn picture_of(frame: CaptureFrame) -> Option<sessions::Taken> {
    let pixels = (frame.width, frame.height);
    let points = (frame.points_width as f32, frame.points_height as f32);
    let buffer = image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra)?;
    let picture = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
    Some((picture, pixels, points, frame.frame))
}

impl AppCoordinator {
    pub(crate) fn hidden_instance(&self) -> bool {
        self.config.background || crate::screen_capture::background()
    }

    pub(crate) fn capture_shown_in(&self, window: &WindowId) -> Option<CaptureShown> {
        self.bridge.lock().capture.shown(window)
    }

    pub(crate) fn start_capture_in(&self, window: &WindowId, tab: &TabId) -> bool {
        let state = self.store.snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return false;
        };
        if !captures_frames(&listed.url)
            || self.engine_tab(tab).is_none()
            || self.bridge.lock().capture.pages.is_running(tab)
        {
            return false;
        }
        let consent = crate::counted::token();
        if !self
            .bridge
            .lock()
            .capture
            .begin(window, tab, consent.clone())
        {
            return false;
        }
        ardia_telemetry::counts::add_for(consent.as_ref(), STARTED, 1);
        self.take_capture_frame(window);
        self.signal.emit(HostTopics::PAGE | HostTopics::PICTURES);
        true
    }

    pub(crate) fn refresh_capture_in(&self, window: &WindowId) {
        self.take_capture_frame(window);
    }

    fn take_capture_frame(&self, window: &WindowId) {
        let Some((tab, attempt)) = self.bridge.lock().capture.ask_frame(window) else {
            return;
        };
        let (Some(engine), Some(engine_tab)) = (self.engine(), self.engine_tab(&tab)) else {
            self.capture_frame_arrived(window.clone(), attempt, None);
            return;
        };
        let reply = engine.capture_frame(engine_tab);
        let me = self.weak();
        let window = window.clone();
        self.spawn(async move {
            let frame = reply.await.ok().flatten();
            if let Some(me) = me.upgrade() {
                me.capture_frame_arrived(window, attempt, frame);
            }
        });
    }

    fn capture_frame_arrived(&self, window: WindowId, attempt: u64, frame: Option<CaptureFrame>) {
        let kept = frame.as_ref().map(|frame| frame.frame);
        let taken = frame.and_then(picture_of);
        let unreadable = kept.filter(|_| taken.is_none());
        let mut outcome = self
            .bridge
            .lock()
            .capture
            .frame_arrived(&window, attempt, taken);
        outcome.released.extend(unreadable);
        if let Some(engine) = self.engine() {
            for frame in &outcome.released {
                engine.release_capture(*frame);
            }
        }
        if let Some(consent) = outcome.failed {
            ardia_telemetry::counts::add_for(consent.as_ref(), FAILED, 1);
            self.capture_toast(&window, NOT_CAPTURED.to_owned(), FAILED_SYMBOL, None);
        }
        if outcome.again {
            self.take_capture_frame(&window);
        }
        self.signal.emit(HostTopics::PAGE | HostTopics::PICTURES);
    }

    pub(crate) fn end_capture_in(&self, window: &WindowId) {
        let Some(ended) = self.bridge.lock().capture.end(window) else {
            return;
        };
        ardia_telemetry::counts::add_for(ended.consent.as_ref(), CANCELLED, 1);
        if let (Some(engine), Some(frame)) = (self.engine(), ended.frame) {
            engine.release_capture(frame);
        }
        self.signal.emit(HostTopics::PAGE | HostTopics::PICTURES);
    }

    pub(crate) fn copy_shown_capture_in(
        &self,
        window: &WindowId,
        shown: u64,
        rect: CaptureRect,
        copied_field: &'static str,
    ) -> bool {
        let Some(ended) = self.bridge.lock().capture.end_showing(window, shown) else {
            return false;
        };
        self.signal.emit(HostTopics::PAGE | HostTopics::PICTURES);
        let area = ended.area(rect);
        let source = self.capture_source(&ended.tab);
        self.copy_capture_frame(
            window,
            source,
            ended.consent,
            ended.frame,
            area,
            copied_field,
        );
        true
    }

    fn copy_capture_frame(
        &self,
        window: &WindowId,
        source: Option<save::CaptureSource>,
        consent: crate::counted::Token,
        frame: Option<u64>,
        area: Option<ardia_engine::CaptureArea>,
        copied_field: &'static str,
    ) {
        let (Some(engine), Some(frame), Some(area)) = (self.engine(), frame, area) else {
            if let (Some(engine), Some(frame)) = (self.engine(), frame) {
                engine.release_capture(frame);
            }
            ardia_telemetry::counts::add_for(consent.as_ref(), FAILED, 1);
            self.capture_toast(window, NOT_CAPTURED.to_owned(), FAILED_SYMBOL, None);
            return;
        };
        let reply = engine.copy_capture(frame, area);
        let me = self.weak();
        let window = window.clone();
        self.spawn(async move {
            let copied = reply.await;
            let Some(me) = me.upgrade() else {
                return;
            };
            if let Some(engine) = me.engine() {
                engine.release_capture(frame);
            }
            match copied {
                Ok(image) => {
                    ardia_telemetry::counts::add_for(consent.as_ref(), copied_field, 1);
                    let save = me.keep_capture(&window, source, image.png);
                    me.capture_toast(
                        &window,
                        format!("{COPIED}\n{} × {}", image.width, image.height),
                        COPIED_SYMBOL,
                        save,
                    );
                }
                Err(problem) => {
                    log::debug!("the capture wasn't copied: {problem}");
                    ardia_telemetry::counts::add_for(consent.as_ref(), FAILED, 1);
                    me.capture_toast(&window, NOT_CAPTURED.to_owned(), FAILED_SYMBOL, None);
                }
            }
        });
    }

    pub(crate) fn capture_scrolled_in(&self, window: &WindowId) {
        let Some(tab) = self.bridge.lock().capture.tab_of(window) else {
            return;
        };
        PAGES.forward_current_scroll(self, &tab);
        let settle = self.bridge.lock().capture.note_scroll(window);
        self.take_capture_frame(window);
        let window = window.clone();
        self.later_under(
            "ardia-capture-settle",
            crate::counted::token(),
            SETTLED_SCROLL,
            move |me| {
                if me.bridge.lock().capture.is_latest_scroll(&window, settle) {
                    me.take_capture_frame(&window);
                }
            },
        );
    }

    pub(crate) fn capture_document_committed(&self, tab: &TabId) {
        self.end_captures_of_tab(tab);
    }

    pub(crate) fn end_captures_of_tab(&self, tab: &TabId) {
        self.drop_full_page(tab);
        let windows = self.bridge.lock().capture.windows_of(tab);
        for window in windows {
            self.end_capture_in(&window);
        }
    }

    pub(crate) fn capture_toast(
        &self,
        window: &WindowId,
        message: String,
        symbol: &str,
        action: Option<String>,
    ) {
        let now = ardia_state::store::now_ms();
        let mut toast =
            ardia_ui::popovers::toast::toast(message, ToastKind::Info, action.as_deref(), now);
        toast.icon = Some(symbol.to_owned());
        let _ = self.dispatch_quietly(Action::PushToast {
            window: window.clone(),
            toast,
        });
    }
}

#[cfg(test)]
mod tests {
    use ardia_state::WindowId;

    fn png_of(width: u32, height: u32) -> Vec<u8> {
        let mut png = Vec::new();
        image::ImageEncoder::write_image(
            image::codecs::png::PngEncoder::new(&mut png),
            &vec![0u8; (width * height * 4) as usize],
            width,
            height,
            image::ExtendedColorType::Rgba8,
        )
        .expect("encoded");
        png
    }

    #[test]
    fn a_hidden_instance_keeps_its_page_capture_off_the_system_clipboard() {
        use crate::coordinator::ShellEffect;
        let world = World::new(1);
        let _ = world.app.take_effects();
        let png = png_of(4, 3);
        let kept = super::copy_png_here(&world.app, png.clone(), false)
            .block()
            .expect("kept in the instance");
        assert_eq!((kept.width, kept.height), (4, 3));
        assert!(
            !world
                .app
                .take_effects()
                .iter()
                .any(|effect| matches!(effect, ShellEffect::CopyImage(_))),
            "a hidden instance never writes the system clipboard"
        );
        let copied = super::copy_png_here(&world.app, png.clone(), true)
            .block()
            .expect("copied");
        assert_eq!((copied.width, copied.height), (4, 3));
        assert_eq!(
            world.app.take_effects(),
            vec![ShellEffect::CopyImage(png)],
            "a visible instance copies the capture"
        );
        assert!(
            super::copy_png_here(&world.app, b"GIF89a".to_vec(), false)
                .block()
                .is_err()
        );
        assert!(world.app.take_effects().is_empty());
    }

    #[test]
    fn a_desktop_copy_reaches_the_clipboard_only_from_a_visible_instance_off_hosted_wayland() {
        assert!(super::desktop_copy_reaches_clipboard(false, false));
        assert!(!super::desktop_copy_reaches_clipboard(true, false));
        assert!(!super::desktop_copy_reaches_clipboard(false, true));
        assert!(!super::desktop_copy_reaches_clipboard(true, true));
        assert_eq!(super::copied_message(true), super::COPIED);
        assert_eq!(super::copied_message(false), super::KEPT);
    }

    #[test]
    fn png_sizes_come_from_the_header_and_anything_else_is_refused() {
        let mut png = Vec::new();
        image::ImageEncoder::write_image(
            image::codecs::png::PngEncoder::new(&mut png),
            &[0u8; 3 * 2 * 4],
            3,
            2,
            image::ExtendedColorType::Rgba8,
        )
        .expect("encoded");
        assert_eq!(super::png_size(&png), Some((3, 2)));
        assert_eq!(super::png_size(&png[..20]), None);
        assert_eq!(super::png_size(b"GIF89a"), None);
        let mut zero = png.clone();
        zero[16..20].copy_from_slice(&0u32.to_be_bytes());
        assert_eq!(super::png_size(&zero), None);
        let mut renamed = png;
        renamed[12..16].copy_from_slice(b"IDAT");
        assert_eq!(super::png_size(&renamed), None);
    }

    #[test]
    fn every_page_capture_needs_a_web_page_and_frames_need_the_adapter() {
        for url in ["", "ardia://history", "ardia://newtab"] {
            assert!(!super::captures_page(url));
            assert!(!super::captures_frames(url));
        }
        let web = "https://example.com/";
        assert!(super::captures_page(web));
        assert_eq!(
            super::captures_frames(web),
            super::PageCapture::takes_frames(&super::PAGES)
        );
    }

    use crate::tab_lifecycle::tests::World;

    #[test]
    fn a_closed_window_or_an_unbound_tab_ends_its_capture() {
        let world = World::new(1);
        let window = world.app.store().snapshot().window_order[0].clone();
        let other = WindowId::new("capture-other");
        let hidden = world.hidden[0].clone();
        assert!(
            world
                .app
                .bridge
                .lock()
                .capture
                .begin(&window, &world.front, None)
        );
        assert!(world.app.bridge.lock().capture.begin(&other, &hidden, None));
        world.app.unbind_tab(&hidden);
        assert!(world.app.capture_shown_in(&other).is_none());
        assert!(world.app.capture_shown_in(&window).is_some());
        world.app.forget_closed_window(&window);
        assert!(world.app.capture_shown_in(&window).is_none());
        let began = world
            .app
            .bridge
            .lock()
            .capture
            .pages
            .begin(&hidden, &window, None, None);
        assert!(began.is_some());
        world.app.unbind_tab(&hidden);
        assert!(!world.app.bridge.lock().capture.pages.is_running(&hidden));
    }
}

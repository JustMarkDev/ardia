use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use ardia_ui::media::share::{DisplaySource, SourceKind};
use block2::RcBlock;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_app_kit::NSScreen;
use objc2_core_graphics::{CGDataProvider, CGImage};
use objc2_foundation::{MainThreadMarker, NSArray, NSError, NSNumber, NSString};
use objc2_screen_capture_kit::{
    SCContentFilter, SCScreenshotManager, SCShareableContent, SCStreamConfiguration, SCWindow,
};
use parking_lot::Mutex;

#[path = "previews.rs"]
mod previews;

use crate::screen_capture::{
    Flatness, MAX_CAPTURE_SOURCES, Notify, SCREEN_RECORDING_SETTINGS, SOURCES_REFRESH, background,
    flatness, screen_title, source_number,
};
use previews::{Cache as PreviewCache, FlatPreviews, Refresh, rgba_png};

unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

pub fn screen_recording_allowed() -> bool {
    !background() && unsafe { CGPreflightScreenCaptureAccess() }
}

pub fn request_screen_recording() -> bool {
    if screen_recording_allowed() {
        return true;
    }
    if background() {
        log::info!("background mode: Screen Recording request not shown");
        return false;
    }
    if unsafe { CGRequestScreenCaptureAccess() } {
        return true;
    }
    let _ = std::process::Command::new("/usr/bin/open")
        .arg(SCREEN_RECORDING_SETTINGS)
        .spawn();
    false
}

fn screens() -> Vec<DisplaySource> {
    let Some(mtm) = MainThreadMarker::new() else {
        return Vec::new();
    };
    let key = NSString::from_str("NSScreenNumber");
    NSScreen::screens(mtm)
        .iter()
        .enumerate()
        .filter_map(|(index, screen)| {
            let number = screen
                .deviceDescription()
                .objectForKey(&key)
                .and_then(|value| value.downcast::<NSNumber>().ok())?
                .unsignedIntValue();
            let frame = screen.frame();
            Some(DisplaySource {
                id: format!("screen:{number}:0"),
                kind: SourceKind::Screen,
                name: screen_title(&screen.localizedName().to_string(), index),
                app: String::new(),
                pid: None,
                width: frame.size.width,
                height: frame.size.height,
            })
        })
        .collect()
}

fn window_source(window: &SCWindow) -> Option<DisplaySource> {
    unsafe {
        if window.windowLayer() != 0 || !window.isOnScreen() {
            return None;
        }
        let frame = window.frame();
        if frame.size.width < 50.0 || frame.size.height < 50.0 {
            return None;
        }
        let owner = window.owningApplication();
        let app = owner
            .as_ref()
            .map(|a| a.applicationName().to_string())
            .unwrap_or_default();
        let title = window.title().map(|t| t.to_string()).unwrap_or_default();
        Some(DisplaySource {
            id: format!("window:{}:0", window.windowID()),
            kind: SourceKind::Window,
            name: if title.is_empty() { app.clone() } else { title },
            app,
            pid: owner.map(|a| a.processID()),
            width: frame.size.width,
            height: frame.size.height,
        })
    }
}

fn with_content(done: impl Fn(Option<&SCShareableContent>) + 'static) {
    let carried = crate::counted::carried();
    let block = RcBlock::new(
        move |content: *mut SCShareableContent, _error: *mut NSError| {
            let _counting = carried.enter();
            done(unsafe { content.as_ref() });
        },
    );
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            true, true, &block,
        );
    }
}

fn refresh_windows(notify: Notify) {
    with_content(move |content| {
        let windows: Vec<DisplaySource> = content
            .map(|c| {
                unsafe { c.windows() }
                    .iter()
                    .filter_map(|w| window_source(&w))
                    .collect()
            })
            .unwrap_or_default();
        with_cache(|cache| {
            cache.windows = windows;
            cache.windows_at = Some(Instant::now());
            cache.windows_loading = false;
        });
        notify();
    });
}

fn filter_for(source: &str, content: &SCShareableContent) -> Option<Retained<SCContentFilter>> {
    let (kind, number) = source_number(source)?;
    unsafe {
        match kind {
            SourceKind::Window => content
                .windows()
                .iter()
                .find(|w| w.windowID() == number)
                .map(|w| {
                    SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), &w)
                }),
            SourceKind::Screen => content
                .displays()
                .iter()
                .find(|d| d.displayID() == number)
                .map(|d| {
                    SCContentFilter::initWithDisplay_excludingWindows(
                        SCContentFilter::alloc(),
                        &d,
                        &NSArray::new(),
                    )
                }),
            SourceKind::Tab => None,
        }
    }
}

fn encode(image: &CGImage) -> Option<(Arc<gpui::Image>, Flatness)> {
    let width = CGImage::width(Some(image));
    let height = CGImage::height(Some(image));
    let row = CGImage::bytes_per_row(Some(image));
    let provider = CGImage::data_provider(Some(image))?;
    let data = CGDataProvider::data(Some(&provider))?.to_vec();
    let png = rgba_png(width, height, row, &data)?;
    let flat = flatness(width, height, row, &data).unwrap_or_default();
    Some((
        Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png)),
        flat,
    ))
}

fn capture(ids: Vec<String>, width: f64, Refresh { generation, batch }: Refresh, notify: Notify) {
    with_content(move |content| {
        let Some(content) = content else {
            with_cache(|cache| {
                cache.previews.finish(generation);
            });
            if let Some(batch) = &batch {
                batch.failed();
            }
            return;
        };
        let pending = Arc::new(std::sync::atomic::AtomicUsize::new(ids.len()));
        let missing = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let flat = Arc::new(Mutex::new(FlatPreviews::default()));
        let finish = {
            let pending = Arc::clone(&pending);
            let notify = Arc::clone(&notify);
            let batch = batch.clone();
            move |got: Option<Flatness>| {
                match got {
                    Some(flatness) => flat.lock().note(flatness),
                    None => {
                        missing.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                    }
                }
                if pending.fetch_sub(1, std::sync::atomic::Ordering::AcqRel) == 1 {
                    let current = with_cache(|cache| cache.previews.finish(generation));
                    if current {
                        if let Some(batch) = &batch {
                            batch.found(
                                missing.load(std::sync::atomic::Ordering::Acquire),
                                *flat.lock(),
                            );
                        }
                        notify();
                    }
                }
            }
        };
        for id in &ids {
            let Some(filter) = filter_for(id, content) else {
                finish(None);
                continue;
            };
            let config = unsafe { SCStreamConfiguration::new() };
            let rect = unsafe { filter.contentRect() };
            let height = if rect.size.width > 0.0 {
                (width * rect.size.height / rect.size.width)
                    .round()
                    .max(1.0)
            } else {
                width
            };
            unsafe {
                config.setWidth(width as usize);
                config.setHeight(height as usize);
                config.setShowsCursor(false);
            }
            let id = id.clone();
            let finish = finish.clone();
            let carried = crate::counted::carried();
            let block = RcBlock::new(move |image: *mut CGImage, _error: *mut NSError| {
                let _counting = carried.enter();
                let found = unsafe { image.as_ref() }.and_then(encode);
                let got = found.as_ref().map(|(_, flatness)| *flatness);
                if let Some((found, _)) = found {
                    with_cache(|cache| {
                        cache
                            .previews
                            .store(generation, id.clone(), found, Instant::now());
                    });
                }
                finish(got);
            });
            unsafe {
                SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(
                    &filter,
                    &config,
                    Some(&block),
                );
            }
        }
    });
}

#[derive(Default)]
struct CaptureCache {
    windows: Vec<DisplaySource>,
    windows_at: Option<Instant>,
    windows_loading: bool,
    previews: PreviewCache,
}

static CACHE: Mutex<Option<CaptureCache>> = Mutex::new(None);

fn with_cache<R>(f: impl FnOnce(&mut CaptureCache) -> R) -> R {
    let mut guard = CACHE.lock();
    f(guard.get_or_insert_with(CaptureCache::default))
}

pub fn sources_with(notify: Notify) -> Vec<DisplaySource> {
    let mut out = screens();
    if background() {
        return out;
    }
    let stale = with_cache(|cache| {
        let stale = !cache.windows_loading
            && cache
                .windows_at
                .is_none_or(|at| at.elapsed() >= SOURCES_REFRESH);
        if stale {
            cache.windows_loading = true;
        }
        out.extend(cache.windows.iter().cloned());
        stale
    });
    if stale && screen_recording_allowed() {
        refresh_windows(notify);
    } else if stale {
        with_cache(|cache| cache.windows_loading = false);
    }
    out
}

pub fn clear_thumbs() {
    with_cache(|cache| cache.previews.clear());
}

pub fn thumbnails(
    ids: &[String],
    width: f64,
    picker: &str,
    notify: Notify,
) -> HashMap<String, Arc<gpui::Image>> {
    if background() || ids.is_empty() || width < 1.0 {
        return HashMap::new();
    }
    let active_ids = &ids[..ids.len().min(MAX_CAPTURE_SOURCES)];
    let (found, refresh) = with_cache(|cache| cache.previews.prepare(active_ids, picker));
    if let Some(refresh) = refresh {
        capture(active_ids.to_vec(), width, refresh, notify);
    }
    found
}

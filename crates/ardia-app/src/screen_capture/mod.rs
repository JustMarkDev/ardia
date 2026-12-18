use std::sync::Arc;
use std::time::Duration;

use ardia_ui::media::share::SourceKind;

#[cfg_attr(target_os = "macos", path = "macos.rs")]
mod platform;
#[cfg(any(test, target_os = "macos"))]
mod previews;

pub use platform::{
    clear_thumbs, request_screen_recording, screen_recording_allowed, sources_with, thumbnails,
};

pub const SOURCES_REFRESH: Duration = Duration::from_millis(2500);
pub const PREVIEW_REFRESH: Duration = Duration::from_millis(5000);
pub const MAX_CACHED_THUMBS: usize = 64;
pub const MAX_CAPTURE_SOURCES: usize = 256;
pub const THUMB_TTL: Duration = Duration::from_secs(60);
pub const SCREEN_RECORDING_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture";

pub type Notify = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Flatness {
    #[default]
    Detailed,
    Flat,
    Black,
}

const FLATNESS_SIDE: usize = 16;
const FLAT_SPREAD: u32 = 6;
const BLACK_MEAN: u64 = 8;

pub fn flatness(
    width: usize,
    height: usize,
    bytes_per_row: usize,
    pixels: &[u8],
) -> Option<Flatness> {
    if width == 0 || height == 0 || bytes_per_row < width * 4 {
        return None;
    }
    let mut low = [u32::MAX; 3];
    let mut high = [0u32; 3];
    let mut sum = 0u64;
    for cell_y in 0..FLATNESS_SIDE {
        let (top, bottom) = span(cell_y, height);
        for cell_x in 0..FLATNESS_SIDE {
            let (left, right) = span(cell_x, width);
            let mut total = [0u64; 3];
            let mut count = 0u64;
            for y in top..bottom {
                let row = pixels.get(y * bytes_per_row..y * bytes_per_row + width * 4)?;
                for px in row[left * 4..right * 4].as_chunks::<4>().0 {
                    for (c, slot) in total.iter_mut().enumerate() {
                        *slot += u64::from(px[c]);
                    }
                    count += 1;
                }
            }
            for c in 0..3 {
                let value = (total[c] / count.max(1)) as u32;
                low[c] = low[c].min(value);
                high[c] = high[c].max(value);
                sum += u64::from(value);
            }
        }
    }
    if (0..3).any(|c| high[c] - low[c] > FLAT_SPREAD) {
        return Some(Flatness::Detailed);
    }
    let mean = sum / (FLATNESS_SIDE * FLATNESS_SIDE * 3) as u64;
    Some(if mean < BLACK_MEAN {
        Flatness::Black
    } else {
        Flatness::Flat
    })
}

fn span(cell: usize, length: usize) -> (usize, usize) {
    let start = cell * length / FLATNESS_SIDE;
    let end = ((cell + 1) * length / FLATNESS_SIDE)
        .max(start + 1)
        .min(length);
    (start.min(length - 1), end)
}

pub fn background() -> bool {
    std::env::var("ARDIA_BACKGROUND").is_ok_and(|v| v == "1")
}

pub fn may_capture(source: &str) -> bool {
    if !background() || !(source.starts_with("screen:") || source.starts_with("window:")) {
        return true;
    }
    log::info!(
        "background mode: {} capture refused, it would ask macOS for Screen Recording",
        source.split(':').next().unwrap_or_default()
    );
    false
}

pub fn source_number(source: &str) -> Option<(SourceKind, u32)> {
    let mut parts = source.split(':');
    let kind = match parts.next()? {
        "screen" => SourceKind::Screen,
        "window" => SourceKind::Window,
        _ => return None,
    };
    let number = parts.next()?.parse().ok()?;
    Some((kind, number))
}

pub fn screen_title(name: &str, index: usize) -> String {
    let name = name.trim();
    let generic = name
        .strip_prefix("Screen ")
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()));
    if name.is_empty() || generic {
        format!("Display {}", index + 1)
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::{Flatness, SourceKind, flatness, screen_title, source_number};

    #[test]
    fn source_ids_parse_and_screens_get_friendly_names() {
        assert_eq!(source_number("screen:69:0"), Some((SourceKind::Screen, 69)));
        assert_eq!(
            source_number("window:1234:0"),
            Some((SourceKind::Window, 1234))
        );
        assert_eq!(source_number("web-contents-media-stream://1:2"), None);
        assert_eq!(screen_title("Screen 2", 1), "Display 2");
        assert_eq!(screen_title("", 0), "Display 1");
        assert_eq!(
            screen_title("Built-in Retina Display", 0),
            "Built-in Retina Display"
        );
    }

    fn solid(width: usize, height: usize, bgra: [u8; 4]) -> Vec<u8> {
        bgra.repeat(width * height)
    }

    #[test]
    fn one_color_previews_are_flat_and_dark_ones_black() {
        assert_eq!(
            flatness(40, 30, 160, &solid(40, 30, [250, 250, 250, 255])),
            Some(Flatness::Flat)
        );
        assert_eq!(
            flatness(40, 30, 160, &solid(40, 30, [0, 0, 0, 255])),
            Some(Flatness::Black)
        );
        assert_eq!(
            flatness(40, 30, 160, &solid(40, 30, [9, 9, 9, 255])),
            Some(Flatness::Flat),
            "a mean of 8 or more is a dark flat color, not black"
        );
        let mut noisy = solid(40, 30, [3, 3, 3, 255]);
        for px in noisy.as_chunks_mut::<4>().0.iter_mut().step_by(7) {
            px[0] = 5;
        }
        assert_eq!(
            flatness(40, 30, 160, &noisy),
            Some(Flatness::Black),
            "a spread of 6 or less still counts as one color"
        );
        let mut page = solid(64, 64, [255, 255, 255, 255]);
        for row in 20..40 {
            for px in page[row * 256..row * 256 + 128].as_chunks_mut::<4>().0 {
                *px = [20, 20, 20, 255];
            }
        }
        assert_eq!(flatness(64, 64, 256, &page), Some(Flatness::Detailed));
    }

    #[test]
    fn flatness_reads_rows_past_their_padding_and_refuses_short_frames() {
        let mut padded = Vec::new();
        for _ in 0..20 {
            padded.extend(solid(20, 1, [0, 0, 0, 255]));
            padded.extend([255u8; 16]);
        }
        assert_eq!(flatness(20, 20, 96, &padded), Some(Flatness::Black));
        assert_eq!(
            flatness(3, 2, 12, &solid(3, 2, [0, 0, 0, 255])),
            Some(Flatness::Black)
        );
        assert_eq!(flatness(20, 20, 80, &[0; 40]), None);
        assert_eq!(flatness(0, 20, 80, &[]), None);
        assert_eq!(flatness(20, 20, 40, &[0; 800]), None);
    }
}

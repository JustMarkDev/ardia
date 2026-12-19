use std::time::Duration;

pub const FPS: f64 = 15.0;
pub const MAX_PIXEL_WIDTH: f64 = 1440.0;
pub const THUMBNAIL_MAX: u32 = 480;
pub const THUMBNAIL_AT_SECONDS: f64 = 1.0;
pub const PILL_TOP_INSET: f64 = 10.0;
pub const MIN_FRAME_GAP: Duration = Duration::from_millis(4);
pub const PILL_SIZE: [f64; 2] = [236.0, 48.0];
pub const PAGE_VIEW_CLASSES: [&str; 2] = ["RenderWidgetHostViewCocoa", "WebContentsViewCocoa"];

pub fn frame_interval() -> Duration {
    Duration::from_secs_f64(1.0 / FPS)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutputSize {
    pub width: usize,
    pub height: usize,
    pub scale_x: f64,
    pub scale_y: f64,
}

pub fn output_size(
    points: [f64; 2],
    backing_scale: f64,
    max_pixel_width: f64,
) -> Option<OutputSize> {
    let [w, h] = points;
    if !(w >= 2.0 && h >= 2.0) {
        return None;
    }
    let scale = backing_scale.min((max_pixel_width / w).max(1.0)).max(0.5);
    let width = ((w * scale) as usize) & !1;
    let height = ((h * scale) as usize) & !1;
    (width >= 2 && height >= 2).then(|| OutputSize {
        width,
        height,
        scale_x: width as f64 / w,
        scale_y: height as f64 / h,
    })
}

pub fn average_bit_rate(size: OutputSize, fps: f64) -> i64 {
    ((size.width * size.height) as f64 * fps * 0.06) as i64
}

pub fn key_frame_interval(fps: f64) -> i64 {
    (fps * 5.0) as i64
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

pub fn thumbnail_png(
    bgra: &[u8],
    width: usize,
    height: usize,
    bytes_per_row: usize,
) -> Option<Vec<u8>> {
    use image::ImageEncoder;
    let mut rgba = image::RgbaImage::new(width as u32, height as u32);
    for (y, row) in rgba.rows_mut().enumerate() {
        let line = bgra.get(y * bytes_per_row..y * bytes_per_row + width * 4)?;
        for (px, src) in row.zip(line.as_chunks::<4>().0) {
            *px = image::Rgba([src[2], src[1], src[0], 255]);
        }
    }
    let longest = width.max(height) as u32;
    let small = if longest > THUMBNAIL_MAX {
        let ratio = f64::from(THUMBNAIL_MAX) / f64::from(longest);
        image::imageops::thumbnail(
            &rgba,
            ((width as f64 * ratio).round() as u32).max(1),
            ((height as f64 * ratio).round() as u32).max(1),
        )
    } else {
        rgba
    };
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(
            small.as_raw(),
            small.width(),
            small.height(),
            image::ExtendedColorType::Rgba8,
        )
        .ok()?;
    Some(out)
}

pub const MINIMUM_ALPHA: f64 = 0.01;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayKind {
    PictureInPicture,
    Chrome,
    App,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayFill {
    Black,
    Picture,
    Layers,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayCandidate {
    pub number: isize,
    pub frame: PointRect,
    pub kind: OverlayKind,
    pub owned: bool,
    pub alpha: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OverlayPlacement {
    pub candidate: OverlayCandidate,
    pub rect: PointRect,
    pub clip: Vec<PointRect>,
}

impl PointRect {
    pub fn is_empty(&self) -> bool {
        !(self.w > 0.0 && self.h > 0.0)
    }

    pub fn offset(&self, dx: f64, dy: f64) -> PointRect {
        PointRect {
            x: self.x + dx,
            y: self.y + dy,
            ..*self
        }
    }

    pub fn intersection(&self, other: &PointRect) -> Option<PointRect> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = (self.x + self.w).min(other.x + other.w);
        let y1 = (self.y + self.h).min(other.y + other.h);
        (x1 > x0 && y1 > y0).then_some(PointRect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        })
    }
}

pub fn place_overlay(
    frame: PointRect,
    main: PointRect,
    screens: &[PointRect],
) -> Option<(PointRect, Vec<PointRect>)> {
    let canvas = PointRect {
        x: 0.0,
        y: 0.0,
        w: main.w,
        h: main.h,
    };
    let rect = frame.offset(-main.x, -main.y);
    let clip: Vec<PointRect> = screens
        .iter()
        .filter_map(|screen| {
            screen
                .offset(-main.x, -main.y)
                .intersection(&rect)?
                .intersection(&canvas)
        })
        .collect();
    (!clip.is_empty()).then_some((rect, clip))
}

pub fn select_overlays(
    front_to_back: &[isize],
    main: isize,
    main_frame: PointRect,
    screens: &[PointRect],
    candidates: &[OverlayCandidate],
    excluded: &[isize],
) -> Vec<OverlayPlacement> {
    let depth_of = |n: isize| front_to_back.iter().position(|x| *x == n);
    let Some(main_depth) = depth_of(main) else {
        return Vec::new();
    };
    let mut kept: Vec<(usize, OverlayCandidate)> = candidates
        .iter()
        .filter(|c| {
            c.owned
                && c.number != main
                && !excluded.contains(&c.number)
                && c.alpha > MINIMUM_ALPHA
                && !c.frame.is_empty()
        })
        .filter_map(|c| {
            depth_of(c.number)
                .filter(|d| *d < main_depth)
                .map(|d| (d, *c))
        })
        .collect();
    kept.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    kept.into_iter()
        .filter_map(|(_, candidate)| {
            place_overlay(candidate.frame, main_frame, screens).map(|(rect, clip)| {
                OverlayPlacement {
                    candidate,
                    rect,
                    clip,
                }
            })
        })
        .collect()
}

pub fn overlay_fill(kind: OverlayKind, include_pages: bool, picture_fresh: bool) -> OverlayFill {
    if !include_pages {
        return OverlayFill::Black;
    }
    match kind {
        OverlayKind::PictureInPicture | OverlayKind::Chrome if picture_fresh => {
            OverlayFill::Picture
        }
        OverlayKind::PictureInPicture | OverlayKind::Chrome => OverlayFill::Black,
        OverlayKind::App => OverlayFill::Layers,
    }
}

pub use crate::platform::recorder::*;

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> PointRect {
        PointRect { x, y, w, h }
    }

    fn candidate(number: isize, frame: PointRect, kind: OverlayKind) -> OverlayCandidate {
        OverlayCandidate {
            number,
            frame,
            kind,
            owned: true,
            alpha: 1.0,
        }
    }

    #[test]
    fn overlays_follow_the_old_layout() {
        let main = rect(100.0, 100.0, 800.0, 600.0);
        let screens = [rect(0.0, 0.0, 1000.0, 800.0)];
        let pip = candidate(
            7,
            rect(700.0, 150.0, 300.0, 200.0),
            OverlayKind::PictureInPicture,
        );
        let menu = candidate(8, rect(200.0, 200.0, 100.0, 100.0), OverlayKind::Chrome);
        let behind = candidate(9, rect(200.0, 200.0, 100.0, 100.0), OverlayKind::App);
        let faded = OverlayCandidate {
            alpha: 0.0,
            ..candidate(10, rect(200.0, 200.0, 10.0, 10.0), OverlayKind::App)
        };
        let stranger = OverlayCandidate {
            owned: false,
            ..candidate(11, rect(200.0, 200.0, 10.0, 10.0), OverlayKind::App)
        };
        let order = [8, 11, 10, 7, 1, 9];
        let placed = select_overlays(
            &order,
            1,
            main,
            &screens,
            &[pip, menu, behind, faded, stranger],
            &[],
        );
        let numbers: Vec<isize> = placed.iter().map(|p| p.candidate.number).collect();
        assert_eq!(numbers, vec![7, 8]);
        assert_eq!(placed[0].rect, rect(600.0, 50.0, 300.0, 200.0));
        assert_eq!(placed[0].clip, vec![rect(600.0, 50.0, 200.0, 200.0)]);
        assert!(select_overlays(&order, 1, main, &screens, &[menu], &[8]).is_empty());
        assert!(place_overlay(rect(5000.0, 0.0, 10.0, 10.0), main, &screens).is_none());
    }

    #[test]
    fn overlay_fills_hide_pages_unless_asked() {
        use OverlayFill::*;
        use OverlayKind::*;
        assert_eq!(overlay_fill(PictureInPicture, false, true), Black);
        assert_eq!(overlay_fill(Chrome, false, true), Black);
        assert_eq!(overlay_fill(App, false, true), Black);
        assert_eq!(overlay_fill(PictureInPicture, true, true), Picture);
        assert_eq!(overlay_fill(PictureInPicture, true, false), Black);
        assert_eq!(overlay_fill(App, true, false), Layers);
    }

    #[test]
    fn output_size_is_even_and_capped() {
        let size = output_size([1001.0, 701.0], 2.0, MAX_PIXEL_WIDTH).expect("size");
        assert_eq!(size.width % 2, 0);
        assert_eq!(size.height % 2, 0);
        assert!(size.width <= 1440);
        assert_eq!(size.width, 1440);
        let small = output_size([400.0, 300.0], 2.0, MAX_PIXEL_WIDTH).expect("size");
        assert_eq!((small.width, small.height), (800, 600));
        assert!(output_size([1.0, 300.0], 2.0, MAX_PIXEL_WIDTH).is_none());
        assert_eq!(
            average_bit_rate(small, FPS),
            (800.0 * 600.0 * 15.0 * 0.06) as i64
        );
        assert_eq!(key_frame_interval(FPS), 75);
    }

    #[test]
    fn thumbnails_shrink_to_the_old_size() {
        let (w, h) = (960usize, 600usize);
        let bgra = vec![128u8; w * h * 4];
        let png = thumbnail_png(&bgra, w, h, w * 4).expect("png");
        let decoded = image::load_from_memory(&png).expect("decode");
        assert_eq!((decoded.width(), decoded.height()), (480, 300));
    }
}

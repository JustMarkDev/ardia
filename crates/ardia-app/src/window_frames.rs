use std::time::Duration;

use ardia_state::WindowId;
use ardia_state::model::Frame;
use ardia_state::windows::WindowKind;
use ardia_ui::UtilityWindowKind;

#[cfg(target_os = "macos")]
#[path = "window_frames/macos/mod.rs"]
mod platform;
#[cfg(not(target_os = "macos"))]
#[path = "window_frames/fallback.rs"]
mod platform;

pub use crate::acted_full_screen::Rect;
pub use platform::*;

pub const FRAME_REPORT_DELAY: Duration = Duration::from_millis(250);
pub const AUX_FRAME_SAVE_DELAY: Duration = Duration::from_millis(300);
pub const LAST_FRAME_KEY: &str = "ArdiaLastWindowFrame";
pub const LITTLE_ARDIA_MAX_SHARE: f64 = 0.8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameChange {
    Moved,
    Resized,
    EndedLiveResize,
}

pub fn report_delay(change: FrameChange, in_live_resize: bool) -> Option<Duration> {
    if in_live_resize {
        return None;
    }
    Some(match change {
        FrameChange::EndedLiveResize => Duration::ZERO,
        FrameChange::Moved | FrameChange::Resized => FRAME_REPORT_DELAY,
    })
}

pub fn reportable(full_screen: bool, has_parent: bool) -> bool {
    !full_screen && !has_parent
}

pub fn fitted(placed: Option<[f64; 2]>, size: [f64; 2]) -> bool {
    placed == Some(size)
}

pub fn records_last_frame(kind: WindowKind) -> bool {
    kind != WindowKind::LittleArdia
}

pub fn aux_frame_key(kind: UtilityWindowKind) -> Option<&'static str> {
    match kind {
        UtilityWindowKind::Settings => Some("NSWindow Frame ArdiaSettings"),
        UtilityWindowKind::Import => Some("NSWindow Frame ArdiaImport"),
        UtilityWindowKind::PluginInspector => Some("NSWindow Frame ArdiaPluginInspector"),
        UtilityWindowKind::Onboarding | UtilityWindowKind::Intro => None,
    }
}

pub fn aux_keeps_saved_size(kind: UtilityWindowKind) -> bool {
    kind == UtilityWindowKind::Settings
}

pub fn aux_sizes(kind: UtilityWindowKind) -> Option<([f32; 2], [f32; 2])> {
    match kind {
        UtilityWindowKind::Settings => Some((
            ardia_ui::settings::SETTINGS_SIZE,
            ardia_ui::settings::SETTINGS_MIN_SIZE,
        )),
        UtilityWindowKind::Import => {
            Some((ardia_ui::import::IMPORT_SIZE, ardia_ui::import::IMPORT_SIZE))
        }
        UtilityWindowKind::PluginInspector => Some((
            ardia_ui::plugins::inspector::SIZE,
            ardia_ui::plugins::inspector::MIN_SIZE,
        )),
        UtilityWindowKind::Onboarding | UtilityWindowKind::Intro => None,
    }
}

pub fn interface_size(design: [f32; 2], scale: f32, visible: Option<[f64; 2]>) -> [f64; 2] {
    let scaled = [
        (f64::from(design[0]) * f64::from(scale)).round(),
        (f64::from(design[1]) * f64::from(scale)).round(),
    ];
    match visible {
        Some([w, h]) => [scaled[0].min(w), scaled[1].min(h)],
        None => scaled,
    }
}

pub fn utility_placement(
    kind: UtilityWindowKind,
    saved: Option<[f64; 4]>,
    scale: f32,
    visible: Option<[f64; 2]>,
    primary_top: f64,
) -> Option<ardia_ui::UtilityPlacement> {
    let (design, _) = aux_sizes(kind)?;
    let content = interface_size(design, scale, visible);
    let size = match saved {
        Some([_, _, w, h]) if aux_keeps_saved_size(kind) && w > 0.0 && h > 0.0 => [w, h],
        _ => content,
    };
    let origin = saved.map(|[x, y, _, h]| [x as f32, (primary_top - (y + h)) as f32]);
    Some(ardia_ui::UtilityPlacement {
        origin,
        size: [size[0] as f32, size[1] as f32],
    })
}

pub fn saved_frame(text: &str) -> Option<[f64; 4]> {
    let mut numbers = text.split_whitespace().map(str::parse::<f64>);
    let mut next = || numbers.next()?.ok().filter(|n| n.is_finite());
    let frame = [next()?, next()?, next()?, next()?];
    (frame[2] > 0.0 && frame[3] > 0.0).then_some(frame)
}

pub fn rescaled_content(
    content: [f64; 2],
    was: f32,
    now: f32,
    visible: Option<[f64; 2]>,
) -> [f64; 2] {
    let ratio = f64::from(now) / f64::from(was);
    let scaled = [(content[0] * ratio).round(), (content[1] * ratio).round()];
    match visible {
        Some([w, h]) => [scaled[0].min(w), scaled[1].min(h)],
        None => scaled,
    }
}

fn fit_side(wanted: f64, minimum: f64, visible: f64) -> f64 {
    let largest = (visible * LITTLE_ARDIA_MAX_SHARE)
        .round()
        .max(minimum)
        .min(visible);
    wanted.max(minimum).min(largest).round().min(visible)
}

fn fit_origin(start: f64, extent: f64, side: f64) -> f64 {
    (start + (extent - side) / 2.0)
        .round()
        .clamp(start, start.max(start + extent - side))
}

pub fn little_frame(visible: Rect, wanted: [f64; 2], minimum: [f64; 2]) -> Rect {
    let w = fit_side(wanted[0], minimum[0], visible.w);
    let h = fit_side(wanted[1], minimum[1], visible.h);
    Rect {
        x: fit_origin(visible.x, visible.w, w),
        y: fit_origin(visible.y, visible.h, h),
        w,
        h,
    }
}

pub fn frame_of(rect: Rect) -> Frame {
    Frame::new(rect.x, rect.y, rect.w, rect.h)
}

pub struct Placement<'a> {
    pub kind: WindowKind,
    pub frame: Option<Frame>,
    pub display: Option<&'a str>,
    pub little_size: [f64; 2],
    pub pointer: Option<[f64; 2]>,
}

pub type FrameSink = std::rc::Rc<dyn Fn(WindowId, Frame, bool)>;

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn moves_and_resizes_wait_a_quarter_second_and_a_finished_live_resize_reports_at_once() {
        assert_eq!(
            report_delay(FrameChange::Moved, false),
            Some(Duration::from_millis(250))
        );
        assert_eq!(
            report_delay(FrameChange::Resized, false),
            Some(Duration::from_millis(250))
        );
        assert_eq!(
            report_delay(FrameChange::EndedLiveResize, false),
            Some(Duration::ZERO)
        );
        assert_eq!(report_delay(FrameChange::Moved, true), None);
        assert_eq!(report_delay(FrameChange::Resized, true), None);
        assert_eq!(AUX_FRAME_SAVE_DELAY, Duration::from_millis(300));
    }

    #[test]
    fn full_screen_and_child_windows_never_record_a_frame() {
        assert!(reportable(false, false));
        assert!(!reportable(true, false));
        assert!(!reportable(false, true));
    }

    #[test]
    fn only_a_size_the_app_placed_counts_as_fitted() {
        assert!(fitted(Some([900.0, 640.0]), [900.0, 640.0]));
        assert!(!fitted(Some([900.0, 640.0]), [901.0, 640.0]));
        assert!(!fitted(None, [900.0, 640.0]));
    }

    #[test]
    fn main_and_incognito_windows_remember_the_last_frame_little_ardia_doesnt() {
        assert!(records_last_frame(WindowKind::Main));
        assert!(records_last_frame(WindowKind::Incognito));
        assert!(!records_last_frame(WindowKind::LittleArdia));
    }

    #[test]
    fn settings_and_import_keep_their_frames_under_the_old_apps_names() {
        assert_eq!(
            aux_frame_key(UtilityWindowKind::Settings),
            Some("NSWindow Frame ArdiaSettings")
        );
        assert_eq!(
            aux_frame_key(UtilityWindowKind::Import),
            Some("NSWindow Frame ArdiaImport")
        );
        assert_eq!(aux_frame_key(UtilityWindowKind::Onboarding), None);
        assert_eq!(aux_frame_key(UtilityWindowKind::Intro), None);
        assert!(aux_keeps_saved_size(UtilityWindowKind::Settings));
        assert!(!aux_keeps_saved_size(UtilityWindowKind::Import));
        assert_eq!(ardia_ui::settings::SETTINGS_SIZE, [900.0, 660.0]);
        assert_eq!(ardia_ui::settings::SETTINGS_MIN_SIZE, [720.0, 480.0]);
        assert_eq!(ardia_ui::import::IMPORT_SIZE, [640.0, 600.0]);
    }

    #[test]
    fn little_ardia_opens_centred_in_the_visible_screen_at_its_saved_size() {
        let visible = rect(0.0, 33.0, 1512.0, 916.0);
        let placed = little_frame(visible, [900.0, 640.0], [420.0, 300.0]);
        assert_eq!(placed, rect(306.0, 171.0, 900.0, 640.0));
    }

    #[test]
    fn little_ardia_never_takes_more_than_four_fifths_of_the_screen() {
        let visible = rect(0.0, 0.0, 1000.0, 700.0);
        let placed = little_frame(visible, [2000.0, 2000.0], [420.0, 300.0]);
        assert_eq!(placed, rect(100.0, 70.0, 800.0, 560.0));
    }

    #[test]
    fn utility_windows_follow_interface_size_like_the_old_window_host() {
        assert_eq!(
            interface_size(ardia_ui::settings::SETTINGS_SIZE, 1.0, None),
            [900.0, 660.0]
        );
        assert_eq!(
            interface_size(ardia_ui::settings::SETTINGS_MIN_SIZE, 1.25, None),
            [900.0, 600.0]
        );
        assert_eq!(
            interface_size(
                ardia_ui::settings::SETTINGS_SIZE,
                1.5,
                Some([1200.0, 900.0])
            ),
            [1200.0, 900.0]
        );
        assert_eq!(
            rescaled_content([820.0, 640.0], 1.0, 1.25, None),
            [1025.0, 800.0]
        );
        assert_eq!(
            aux_sizes(UtilityWindowKind::Import),
            Some((ardia_ui::import::IMPORT_SIZE, ardia_ui::import::IMPORT_SIZE))
        );
        assert_eq!(aux_sizes(UtilityWindowKind::Onboarding), None);
    }

    #[test]
    fn little_ardia_keeps_its_minimum_and_stays_inside_a_tiny_screen() {
        let visible = rect(1512.0, 0.0, 400.0, 280.0);
        let placed = little_frame(visible, [100.0, 100.0], [420.0, 300.0]);
        assert_eq!(placed, rect(1512.0, 0.0, 400.0, 280.0));
    }
}

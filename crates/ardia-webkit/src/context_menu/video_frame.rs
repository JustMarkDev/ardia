use super::png_of_data_url;

pub fn finish_video_frame_capture(
    data_url: Option<&str>,
    on_frame: impl FnOnce(Vec<u8>),
    on_unavailable: impl FnOnce(),
) -> bool {
    if let Some(bytes) = data_url.and_then(png_of_data_url) {
        on_frame(bytes);
        true
    } else {
        ardia_telemetry::counts::count("webkit_video_frame_save_failures");
        log::info!("[webkit] video frame unavailable for save");
        on_unavailable();
        false
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveFrameOutcome {
    Canceled,
    Saved,
    Failed,
}

pub fn finish_video_frame_save<T, E>(
    confirmed_target: Option<T>,
    write: impl FnOnce(&T) -> Result<(), E>,
    on_saved: impl FnOnce(&T),
    on_failed: impl FnOnce(E),
) -> SaveFrameOutcome {
    let Some(target) = confirmed_target else {
        return SaveFrameOutcome::Canceled;
    };
    match write(&target) {
        Ok(()) => {
            ardia_telemetry::counts::count("webkit_video_frames_saved");
            on_saved(&target);
            SaveFrameOutcome::Saved
        }
        Err(error) => {
            ardia_telemetry::counts::count("webkit_video_frame_save_failures");
            log::info!("[webkit] video frame not saved");
            on_failed(error);
            SaveFrameOutcome::Failed
        }
    }
}

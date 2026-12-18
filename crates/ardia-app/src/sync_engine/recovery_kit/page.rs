use ardia_state::platform_copy::Platform;

use super::{INTRO, MOVING_TEXT, MOVING_TITLE};

pub fn intro_on(platform: Platform) -> &'static str {
    if platform.is_mac() {
        INTRO
    } else {
        "If you don’t have access to the computer on which you first turned on sync, you can still get your synced data on another computer:"
    }
}

pub fn moving_title_on(platform: Platform) -> &'static str {
    if platform.is_mac() {
        MOVING_TITLE
    } else {
        "Moving to a new computer?"
    }
}

pub fn moving_text_on(platform: Platform) -> &'static str {
    if platform.is_mac() {
        MOVING_TEXT
    } else {
        "Scan this code with your phone’s camera to copy the words, then paste them into Ardia on the new computer."
    }
}

pub fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    (png.len() >= 24 && &png[1..4] == b"PNG").then(|| {
        (
            u32::from_be_bytes([png[16], png[17], png[18], png[19]]),
            u32::from_be_bytes([png[20], png[21], png[22], png[23]]),
        )
    })
}

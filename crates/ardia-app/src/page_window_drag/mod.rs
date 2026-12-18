#[cfg_attr(target_os = "macos", path = "macos.rs")]
mod platform;

pub(crate) use platform::{install, press_now};

const HIT_TEST: &str = include_str!("../../assets/page-header-drag.js");

pub(crate) fn hit_test_code(x: f64, y: f64, any_site: bool) -> String {
    HIT_TEST
        .replace("__X__", &format!("{x:.8}"))
        .replace("__Y__", &format!("{y:.8}"))
        .replace("__ANY_SITE__", if any_site { "true" } else { "false" })
}

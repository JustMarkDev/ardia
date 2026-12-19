use crate::native_ui::{Opening, Trashed};

#[cfg(any(test, unix))]
#[path = "freedesktop.rs"]
pub(crate) mod freedesktop;
#[path = "helpers.rs"]
mod helpers;
#[path = "links.rs"]
mod links;
#[cfg(windows)]
#[path = "recycle.rs"]
pub(crate) mod recycle;

#[cfg_attr(unix, path = "unix.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod os;

pub(crate) use os::{move_to_trash, open_file, reveal};

pub fn open_link(link: &str, background: bool) {
    if !background
        && !links::external_link(link)
            .is_some_and(|url| os::open(std::path::Path::new(url.as_str())))
    {
        log::info!("the desktop couldn't open an external link");
    }
}

#[cfg(test)]
#[path = "desktop_tests.rs"]
mod tests;

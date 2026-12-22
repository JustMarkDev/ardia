use std::ffi::{CStr, CString};

use anyhow::{Context as _, anyhow};
use calloop::channel::{Channel, Sender, channel};
use collections::HashMap;
use gpui::CursorStyle;
use strum::IntoEnumIterator as _;
use x11rb::{
    connection::Connection, cursor, protocol::xproto, resource_manager,
    wrapper::ConnectionExt as _, xcb_ffi::XCBConnection,
};

use crate::linux::{DEFAULT_CURSOR_ICON_NAME, cursor_style_to_icon_names, log_cursor_icon_warning};

pub(crate) type Icons = HashMap<CursorStyle, Option<xproto::Cursor>>;

pub(crate) struct Loaded {
    pub(crate) icons: Icons,
    pub(crate) owner: XCBConnection,
}

pub(crate) enum PointerIcons {
    Loading,
    Loaded { _owner: XCBConnection },
    Synchronous(Option<cursor::Handle>),
}

pub(crate) fn load(display: CString) -> Channel<anyhow::Result<Loaded>> {
    let (done, loaded) = channel();
    let refused: Sender<anyhow::Result<Loaded>> = done.clone();
    let spawned = std::thread::Builder::new()
        .name("pointer-icons".into())
        .spawn(move || {
            let _ = done.send(read(&display));
        });
    if let Err(problem) = spawned {
        let _ = refused.send(Err(problem.into()));
    }
    loaded
}

fn read(display: &CStr) -> anyhow::Result<Loaded> {
    let (owner, screen) = XCBConnection::connect(Some(display))?;
    let handle = open_theme(&owner, screen)?;
    let icons = CursorStyle::iter()
        .map(|style| (style, icon_for(&handle, &owner, style)))
        .collect();
    owner.sync()?;
    Ok(Loaded { icons, owner })
}

pub(crate) fn open_theme(
    connection: &impl Connection,
    screen: usize,
) -> anyhow::Result<cursor::Handle> {
    let settings = resource_manager::new_from_default(connection)
        .context("Failed to read the pointer theme settings")?;
    cursor::Handle::new(connection, screen, &settings)
        .context("Failed to initialize cursor theme handler")?
        .reply()
        .context("Failed to initialize cursor theme handler")
}

pub(crate) fn icon_for(
    handle: &cursor::Handle,
    connection: &impl Connection,
    style: CursorStyle,
) -> Option<xproto::Cursor> {
    let names = cursor_style_to_icon_names(style);
    let mut errors = String::new();
    for name in names {
        match handle.load_cursor(connection, name) {
            Ok(icon) if icon != x11rb::NONE => return Some(icon),
            Ok(_) => {}
            Err(problem) => {
                errors.push_str(&problem.to_string());
                errors.push('\n');
            }
        }
    }
    let missing = if errors.is_empty() {
        anyhow!("did not find cursor icons {names:?}")
    } else {
        anyhow!("errors while loading cursor icons {names:?}:\n{errors}")
    };
    match handle.load_cursor(connection, DEFAULT_CURSOR_ICON_NAME) {
        Ok(default) => {
            log_cursor_icon_warning(missing.context(format!(
                "X11: error loading cursor icon, falling back on default icon '{DEFAULT_CURSOR_ICON_NAME}'"
            )));
            Some(default)
        }
        Err(problem) => {
            log_cursor_icon_warning(missing.context(problem).context(format!(
                "X11: error loading default cursor fallback '{DEFAULT_CURSOR_ICON_NAME}'"
            )));
            None
        }
    }
}

use std::{rc::Rc, time::Duration};

use anyhow::Context as _;
use uuid::Uuid;
use x11rb::{
    connection::Connection as _,
    protocol::{randr::ConnectionExt as _, xproto},
    xcb_ffi::XCBConnection,
};

use gpui::{Bounds, DisplayId, Pixels, PlatformDisplay, Size, px};

use crate::linux::x11::client::mode_refresh_rate;

#[derive(Debug)]
pub(crate) struct X11Display {
    x_screen_index: usize,
    bounds: Bounds<Pixels>,
    uuid: Uuid,
    xcb: Rc<XCBConnection>,
    root: xproto::Window,
}

impl X11Display {
    pub(crate) fn new(
        xcb: &Rc<XCBConnection>,
        scale_factor: f32,
        x_screen_index: usize,
    ) -> anyhow::Result<Self> {
        let screen = xcb
            .setup()
            .roots
            .get(x_screen_index)
            .with_context(|| format!("No screen found with index {x_screen_index}"))?;
        Ok(Self {
            x_screen_index,
            bounds: Bounds {
                origin: Default::default(),
                size: Size {
                    width: px(screen.width_in_pixels as f32 / scale_factor),
                    height: px(screen.height_in_pixels as f32 / scale_factor),
                },
            },
            uuid: Uuid::from_bytes([0; 16]),
            xcb: Rc::clone(xcb),
            root: screen.root,
        })
    }
}

impl PlatformDisplay for X11Display {
    fn refresh_interval(&self) -> Option<Duration> {
        let resources = self
            .xcb
            .randr_get_screen_resources_current(self.root)
            .ok()?
            .reply()
            .ok()?;
        resources
            .crtcs
            .iter()
            .filter_map(|crtc| {
                let crtc_info = self
                    .xcb
                    .randr_get_crtc_info(*crtc, x11rb::CURRENT_TIME)
                    .ok()?
                    .reply()
                    .ok()?;
                if crtc_info.mode == 0 || crtc_info.width == 0 || crtc_info.height == 0 {
                    return None;
                }
                let mode = resources.modes.iter().find(|m| m.id == crtc_info.mode)?;
                Some(mode_refresh_rate(mode))
            })
            .min()
    }

    fn id(&self) -> DisplayId {
        DisplayId::new(self.x_screen_index as u64)
    }

    fn uuid(&self) -> anyhow::Result<Uuid> {
        Ok(self.uuid)
    }

    fn bounds(&self) -> Bounds<Pixels> {
        self.bounds
    }
}

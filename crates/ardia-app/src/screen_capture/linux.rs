use ardia_ui::media::share::{DisplaySource, SourceKind};
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{
    AtomEnum, ConnectionExt as _, ImageFormat, ImageOrder, MapState, Window,
};
use x11rb::rust_connection::RustConnection;

use crate::screen_capture::{
    DisplaySources, Listed, Shots, Thumb, scaled_thumb, screen_title, source_number,
};

const LEAST_WINDOW_SIDE: u16 = 50;
const MOST_IMAGE_SIDE: u16 = 8192;

pub(crate) static SOURCES: X11Sources = X11Sources;

pub(crate) struct X11Sources;

impl DisplaySources for X11Sources {
    fn permission(&self) -> bool {
        let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
        let wayland = set("WAYLAND_DISPLAY")
            || std::env::var("XDG_SESSION_TYPE").is_ok_and(|kind| kind == "wayland");
        set("DISPLAY") && !wayland
    }

    fn ask_permission(&self) -> bool {
        self.permission()
    }

    fn screens(&self) -> Vec<DisplaySource> {
        Vec::new()
    }

    fn listing(&self, listed: Listed) {
        let started = crate::counted::thread_under(
            "ardia-display-sources",
            crate::counted::token(),
            move || {
                let found = Display::open()
                    .map(|display| {
                        let mut found = display.screens();
                        found.extend(display.windows());
                        found
                    })
                    .unwrap_or_default();
                listed.deliver(found);
            },
        );
        if let Err(problem) = started {
            log::warn!("display sources weren't listed: {problem}");
        }
    }

    fn thumbnails(&self, ids: Vec<String>, width: f64, shots: Shots) {
        let failed = shots.clone();
        let started = crate::counted::thread_under(
            "ardia-display-previews",
            crate::counted::token(),
            move || {
                let Some(display) = Display::open() else {
                    shots.fail();
                    return;
                };
                for id in &ids {
                    shots.arrive(id, display.thumbnail(id, width));
                }
            },
        );
        if let Err(problem) = started {
            log::warn!("display previews weren't taken: {problem}");
            failed.fail();
        }
    }
}

struct Monitor {
    number: u32,
    name: String,
    x: i16,
    y: i16,
    width: u16,
    height: u16,
}

struct Display {
    conn: RustConnection,
    root: Window,
}

impl Display {
    fn open() -> Option<Self> {
        let (conn, screen) = match x11rb::connect(None) {
            Ok(connected) => connected,
            Err(problem) => {
                log::debug!("no X display to list sources from: {problem}");
                return None;
            }
        };
        let root = conn.setup().roots.get(screen)?.root;
        Some(Self { conn, root })
    }

    fn atom(&self, name: &str) -> Option<u32> {
        let atom = self
            .conn
            .intern_atom(true, name.as_bytes())
            .ok()?
            .reply()
            .ok()?
            .atom;
        (atom != 0).then_some(atom)
    }

    fn text(&self, window: Window, property: u32) -> Option<String> {
        let reply = self
            .conn
            .get_property(false, window, property, AtomEnum::ANY, 0, 1024)
            .ok()?
            .reply()
            .ok()?;
        let text = String::from_utf8_lossy(&reply.value)
            .trim_end_matches('\0')
            .to_owned();
        (!text.is_empty()).then_some(text)
    }

    fn monitors(&self) -> Vec<Monitor> {
        let listed = self
            .conn
            .randr_get_monitors(self.root, true)
            .ok()
            .and_then(|cookie| cookie.reply().ok());
        if let Some(listed) = listed.filter(|listed| !listed.monitors.is_empty()) {
            return listed
                .monitors
                .into_iter()
                .map(|monitor| Monitor {
                    number: monitor.name,
                    name: self
                        .conn
                        .get_atom_name(monitor.name)
                        .ok()
                        .and_then(|cookie| cookie.reply().ok())
                        .map(|reply| String::from_utf8_lossy(&reply.name).into_owned())
                        .unwrap_or_default(),
                    x: monitor.x,
                    y: monitor.y,
                    width: monitor.width,
                    height: monitor.height,
                })
                .collect();
        }
        let Some(root) = self
            .conn
            .setup()
            .roots
            .iter()
            .find(|screen| screen.root == self.root)
        else {
            return Vec::new();
        };
        vec![Monitor {
            number: 0,
            name: String::new(),
            x: 0,
            y: 0,
            width: root.width_in_pixels,
            height: root.height_in_pixels,
        }]
    }

    fn screens(&self) -> Vec<DisplaySource> {
        self.monitors()
            .into_iter()
            .enumerate()
            .map(|(index, monitor)| DisplaySource {
                id: format!("screen:{}:0", monitor.number),
                kind: SourceKind::Screen,
                name: screen_title(&monitor.name, index),
                app: String::new(),
                pid: None,
                width: f64::from(monitor.width),
                height: f64::from(monitor.height),
            })
            .collect()
    }

    fn windows(&self) -> Vec<DisplaySource> {
        let Some(clients) = self.atom("_NET_CLIENT_LIST") else {
            return Vec::new();
        };
        let listed = self
            .conn
            .get_property(false, self.root, clients, AtomEnum::WINDOW, 0, 4096)
            .ok()
            .and_then(|cookie| cookie.reply().ok());
        let Some(windows) = listed
            .as_ref()
            .and_then(|reply| reply.value32())
            .map(|ids| ids.collect::<Vec<_>>())
        else {
            return Vec::new();
        };
        let net_name = self.atom("_NET_WM_NAME");
        let net_pid = self.atom("_NET_WM_PID");
        windows
            .into_iter()
            .filter_map(|window| self.window_source(window, net_name, net_pid))
            .collect()
    }

    fn window_source(
        &self,
        window: Window,
        net_name: Option<u32>,
        net_pid: Option<u32>,
    ) -> Option<DisplaySource> {
        let attributes = self.conn.get_window_attributes(window).ok()?.reply().ok()?;
        if attributes.map_state != MapState::VIEWABLE {
            return None;
        }
        let geometry = self.conn.get_geometry(window).ok()?.reply().ok()?;
        if geometry.width < LEAST_WINDOW_SIDE || geometry.height < LEAST_WINDOW_SIDE {
            return None;
        }
        let title = net_name
            .and_then(|atom| self.text(window, atom))
            .or_else(|| self.text(window, AtomEnum::WM_NAME.into()))
            .unwrap_or_default();
        let app = self
            .text(window, AtomEnum::WM_CLASS.into())
            .and_then(|class| class.split('\0').nth(1).map(str::to_owned))
            .unwrap_or_default();
        if title.is_empty() && app.is_empty() {
            return None;
        }
        let pid = net_pid.and_then(|atom| {
            self.conn
                .get_property(false, window, atom, AtomEnum::CARDINAL, 0, 1)
                .ok()?
                .reply()
                .ok()?
                .value32()?
                .next()
                .and_then(|pid| i32::try_from(pid).ok())
        });
        Some(DisplaySource {
            id: format!("window:{window}:0"),
            kind: SourceKind::Window,
            name: if title.is_empty() { app.clone() } else { title },
            app,
            pid,
            width: f64::from(geometry.width),
            height: f64::from(geometry.height),
        })
    }

    fn image(&self, drawable: u32, x: i16, y: i16, width: u16, height: u16) -> Option<Image> {
        let setup = self.conn.setup();
        if setup.image_byte_order != ImageOrder::LSB_FIRST {
            return None;
        }
        let width = width.min(MOST_IMAGE_SIDE);
        let height = height.min(MOST_IMAGE_SIDE);
        let reply = self
            .conn
            .get_image(ImageFormat::Z_PIXMAP, drawable, x, y, width, height, !0)
            .ok()?
            .reply()
            .ok()?;
        let format = setup
            .pixmap_formats
            .iter()
            .find(|format| format.depth == reply.depth)?;
        if format.bits_per_pixel != 32 {
            return None;
        }
        let pad = usize::from(format.scanline_pad.max(8));
        let bits = usize::from(width) * 32;
        let row = bits.div_ceil(pad) * pad / 8;
        Some(Image {
            width: usize::from(width),
            height: usize::from(height),
            row,
            bgra: reply.data,
        })
    }

    fn thumbnail(&self, id: &str, width: f64) -> Option<Thumb> {
        let image = match source_number(id)? {
            (SourceKind::Screen, number) => {
                let monitor = self
                    .monitors()
                    .into_iter()
                    .find(|monitor| monitor.number == number)?;
                self.image(
                    self.root,
                    monitor.x,
                    monitor.y,
                    monitor.width,
                    monitor.height,
                )?
            }
            (SourceKind::Window, window) => {
                let geometry = self.conn.get_geometry(window).ok()?.reply().ok()?;
                self.image(window, 0, 0, geometry.width, geometry.height)?
            }
            (SourceKind::Tab, _) => return None,
        };
        scaled_thumb(image.width, image.height, image.row, &image.bgra, width)
    }
}

struct Image {
    width: usize,
    height: usize,
    row: usize,
    bgra: Vec<u8>,
}

use crate::primitives::controls::flow_buttons;
use crate::primitives::tokens::typography::TextRole;
mod picker;
mod transfer;

pub use picker::list_height;
use picker::{mark_frame, pick_position};

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use ardia_theme::tokens::{radius, space};
use gpui::{
    AnyElement, Context, Image, ImageFormat, IntoElement, ParentElement, SharedString, Styled, div,
    img, prelude::*,
};

use super::OnboardingWindowView;
use super::flow::Source;
use super::parts::{self, BUTTON_HEIGHT, Ink};
use crate::icon_picker::symbols::{SymbolWeight, symbol};
use crate::scale::px;
use crate::sidebar::motion_clock;
use crate::window::motion::{Curve, Motion};
use ardia_theme::motion::duration;

pub const LAYOUT_SHIFT: Duration = duration::SLOWER;
pub const SWAP_IN: Duration = duration::SLOWER;
pub const SWAP_OUT: Duration = duration::BASE;
pub const IMPORT_FLOW_PERIOD_MS: f32 = 2400.0;

pub const FLOW_ICON: f32 = 88.0;
pub const FLOW_PATH: f32 = 196.0;
pub const FLOW_GLYPH: f32 = 28.0;
pub const FLOW_GLYPH_SYMBOL: f32 = 12.0;
pub const FLOW_DOTS: usize = 9;
pub const FLOW_DOT: f32 = 3.0;
pub const FLOW_TEXT_WIDTH: f32 = 300.0;
pub const FLOW_ARROW: f32 = 22.0;
pub const ROW_WIDTH: f32 = FLOW_ICON * 2.0 + FLOW_PATH + space::L * 2.0;
pub const CENTER_X: f32 = (ROW_WIDTH - FLOW_ICON) / 2.0;
pub const CAPTION_TOP: f32 = FLOW_ICON + space::HUGE;
pub const GLYPHS: [&str; 4] = ["bookmark", "clock", "key", "square.on.square"];
pub const FADE_AT: f32 = 0.18;
pub const SOURCE_TILE_HEIGHT: f32 = 68.0;
pub const SOURCE_TILE_ICON: f32 = 30.0;
pub const PICK_MARK: f32 = FLOW_ICON * 0.64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Tag,
    Idle,
    Busy,
}

impl Shape {
    pub const fn guess(self) -> f32 {
        match self {
            Shape::Tag => 20.0,
            Shape::Idle => 83.0,
            Shape::Busy => 43.0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Candidate {
    source: Source,
    name: &'static str,
    app: &'static str,
    import_id: Option<&'static str>,
    only_when_found: bool,
    listed_only: bool,
}

const fn app(source: Source, name: &'static str, app: &'static str) -> Candidate {
    Candidate {
        source,
        name,
        app,
        import_id: None,
        only_when_found: false,
        listed_only: false,
    }
}

const fn variant(
    source: Source,
    name: &'static str,
    path: &'static str,
    import_id: &'static str,
) -> Candidate {
    Candidate {
        import_id: Some(import_id),
        ..app(source, name, path)
    }
}

const fn found_only(source: Source, name: &'static str, path: &'static str) -> Candidate {
    Candidate {
        only_when_found: true,
        ..app(source, name, path)
    }
}

const fn listed(source: Source, name: &'static str) -> Candidate {
    Candidate {
        only_when_found: true,
        listed_only: true,
        ..app(source, name, "")
    }
}

const GROUPS: &[&[Candidate]] = &[
    &[app(Source::Arc, "Arc", "/Applications/Arc.app")],
    &[app(Source::Dia, "Dia", "/Applications/Dia.app")],
    &[app(
        Source::Chrome,
        "Chrome",
        "/Applications/Google Chrome.app",
    )],
    &[
        app(
            Source::Safari,
            "Safari",
            "/System/Volumes/Preboot/Cryptexes/App/System/Applications/Safari.app",
        ),
        app(Source::Safari, "Safari", "/Applications/Safari.app"),
    ],
    &[app(Source::Firefox, "Firefox", "/Applications/Firefox.app")],
    &[
        app(Source::Zen, "Zen", "/Applications/Zen.app"),
        app(Source::Zen, "Zen", "/Applications/Zen Browser.app"),
        app(
            Source::Zen,
            "Zen Twilight",
            "/Applications/Zen Twilight.app",
        ),
    ],
    &[
        app(Source::Brave, "Brave", "/Applications/Brave Browser.app"),
        variant(
            Source::Brave,
            "Brave Beta",
            "/Applications/Brave Browser Beta.app",
            "braveBeta",
        ),
        variant(
            Source::Brave,
            "Brave Nightly",
            "/Applications/Brave Browser Nightly.app",
            "braveNightly",
        ),
        app(Source::Edge, "Edge", "/Applications/Microsoft Edge.app"),
        variant(
            Source::Edge,
            "Edge Beta",
            "/Applications/Microsoft Edge Beta.app",
            "edgeBeta",
        ),
    ],
    &[found_only(
        Source::Helium,
        "Helium",
        "/Applications/Helium.app",
    )],
    &[found_only(
        Source::Aside,
        "Aside",
        "/Applications/Aside.app",
    )],
    &[listed(Source::Chromium, "Chromium")],
    &[listed(Source::Vivaldi, "Vivaldi")],
    &[listed(Source::Opera, "Opera")],
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceTile {
    pub source: Source,
    pub name: String,
    pub found: bool,
    pub app: Option<&'static str>,
    pub import_id: Option<&'static str>,
}

#[cfg(test)]
pub(crate) fn found_by_app() -> Vec<(Source, &'static str, &'static str)> {
    GROUPS
        .iter()
        .flat_map(|group| group.iter())
        .filter(|c| !c.app.is_empty() && !macos_only(c.source))
        .map(|c| (c.source, c.name, c.import_id.unwrap_or(c.source.key())))
        .collect()
}

pub fn found_tiles(tiles: &[SourceTile]) -> Vec<SourceTile> {
    tiles.iter().filter(|t| t.found).cloned().collect()
}

pub fn macos_only(source: Source) -> bool {
    matches!(source, Source::Safari)
}

pub fn source_tiles(exists: impl Fn(&str) -> bool, detected: &[String]) -> Vec<SourceTile> {
    source_tiles_on(
        ardia_state::platform::PlatformProfile::current()
            .capabilities
            .safari_import_tile(),
        exists,
        detected,
    )
}

pub fn found_label() -> &'static str {
    found_label_on(crate::platform_copy::PLATFORM)
}

pub fn found_label_on(platform: crate::platform_copy::Platform) -> &'static str {
    crate::platform_copy::found_on_this_computer(platform)
}

pub fn source_tiles_on(
    macos: bool,
    exists: impl Fn(&str) -> bool,
    detected: &[String],
) -> Vec<SourceTile> {
    let detected_id = |c: &Candidate| {
        let id = c.import_id.unwrap_or(c.source.key());
        detected.iter().any(|found| found == id)
    };
    GROUPS
        .iter()
        .filter(|group| !group[0].listed_only)
        .filter(|group| macos || !macos_only(group[0].source))
        .filter_map(|group| {
            let installed = group
                .iter()
                .find(|c| !c.app.is_empty() && exists(c.app))
                .map(|c| (c, Some(c.app)));
            let with_data = || {
                group
                    .iter()
                    .find(|c| !macos && detected_id(c))
                    .map(|c| (c, None))
            };
            if let Some((found, app)) = installed.or_else(with_data) {
                return Some(SourceTile {
                    source: found.source,
                    name: found.name.to_owned(),
                    found: true,
                    app,
                    import_id: found.import_id,
                });
            }
            if group.iter().all(|c| c.only_when_found) {
                return None;
            }
            let mut names: Vec<&str> = Vec::new();
            for c in group.iter().filter(|c| c.import_id.is_none()) {
                if !names.contains(&c.name) {
                    names.push(c.name);
                }
            }
            let families: Vec<&str> = names
                .iter()
                .copied()
                .filter(|name| {
                    !names
                        .iter()
                        .any(|other| other != name && name.starts_with(&format!("{other} ")))
                })
                .collect();
            Some(SourceTile {
                source: group[0].source,
                name: families.join(" or "),
                found: false,
                app: None,
                import_id: None,
            })
        })
        .collect()
}

pub fn reconciled_source(
    picked: Option<Source>,
    before: &[SourceTile],
    tiles: &[SourceTile],
) -> Option<Source> {
    let picked = picked?;
    let has_tile = |list: &[SourceTile]| list.iter().any(|tile| tile.source == picked);
    if has_tile(tiles) || !has_tile(before) {
        return Some(picked);
    }
    GROUPS
        .iter()
        .find(|group| group.iter().any(|c| c.source == picked))
        .and_then(|group| {
            tiles
                .iter()
                .find(|tile| group.iter().any(|c| c.source == tile.source))
        })
        .map_or(Some(picked), |tile| Some(tile.source))
}

macro_rules! bundled {
    ($($source:ident => $file:literal),+ $(,)?) => {
        fn bundled_bytes(source: Source) -> Option<&'static [u8]> {
            match source {
                $(Source::$source => Some(include_bytes!(concat!("../../assets/onboarding/browsers/", $file))),)+
                _ => None,
            }
        }
    };
}

bundled! {
    Arc => "arc.png",
    Dia => "dia.png",
    Chrome => "chrome.png",
    Safari => "safari.png",
    Firefox => "firefox.png",
    Zen => "zen.png",
    Brave => "brave.png",
    Edge => "edge.png",
    Helium => "helium.png",
    Aside => "aside.png",
}

pub(crate) fn bundled_browser_icon(id: &str) -> Option<Arc<Image>> {
    let source = match id {
        "safari-export" => Source::Safari,
        "chromeBeta" | "chromeDev" | "chromeCanary" => Source::Chrome,
        "edgeBeta" | "edgeDev" | "edgeCanary" => Source::Edge,
        "braveBeta" | "braveNightly" | "braveDev" | "braveOrigin" | "braveOriginBeta"
        | "braveOriginNightly" => Source::Brave,
        _ => Source::from_key(id)?,
    };
    bundled_image(source)
}

fn bundled_image(source: Source) -> Option<Arc<Image>> {
    static CACHE: OnceLock<Vec<(Source, Arc<Image>)>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            Source::ALL
                .iter()
                .filter_map(|s| {
                    bundled_bytes(*s).map(|b| {
                        (
                            *s,
                            Arc::new(Image::from_bytes(ImageFormat::Png, b.to_vec())),
                        )
                    })
                })
                .collect()
        })
        .iter()
        .find(|(s, _)| *s == source)
        .map(|(_, image)| Arc::clone(image))
}

pub fn app_icon() -> Arc<Image> {
    static ICON: OnceLock<Arc<Image>> = OnceLock::new();
    Arc::clone(ICON.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../../assets/onboarding/app-icon.png").to_vec(),
        ))
    }))
}

pub fn own_bundle() -> Option<&'static str> {
    static BUNDLE: OnceLock<Option<String>> = OnceLock::new();
    BUNDLE
        .get_or_init(|| {
            let exe = std::env::current_exe().ok()?;
            let bundle = exe
                .ancestors()
                .find(|dir| dir.extension().is_some_and(|ext| ext == "app"))?;
            Some(bundle.to_str()?.to_owned())
        })
        .as_deref()
}

pub fn system_app_icon(host: &dyn crate::host::UiHost, points: f32) -> Arc<Image> {
    own_bundle()
        .and_then(|path| host.file_icon(path, points))
        .unwrap_or_else(app_icon)
}

pub fn glide(motion: &mut Motion, to: f32, now: Instant) {
    if (motion.target() - to).abs() > f32::EPSILON {
        motion.go(to, LAYOUT_SHIFT, Curve::EaseOut, now);
    }
}

#[derive(Clone, Debug)]
pub struct SwapLayer<T> {
    pub key: String,
    pub item: T,
    pub live: bool,
    pub opacity: Motion,
}

#[derive(Clone, Debug)]
pub struct Swap<T> {
    pub key: Option<String>,
    pub layers: Vec<SwapLayer<T>>,
}

impl<T: Clone> Default for Swap<T> {
    fn default() -> Self {
        Swap {
            key: None,
            layers: Vec::new(),
        }
    }
}

impl<T: Clone> Swap<T> {
    pub fn show(&mut self, item: Option<(String, T)>, now: Instant) {
        self.show_with_exit(item, now, Curve::EaseOut);
    }

    fn show_with_exit(&mut self, item: Option<(String, T)>, now: Instant, exit: Curve) {
        let key = item.as_ref().map(|(k, _)| k.clone());
        if key == self.key {
            if let Some((_, item)) = item
                && let Some(live) = self.layers.iter_mut().find(|l| l.live)
            {
                live.item = item;
            }
            return;
        }
        let first = self.key.is_none() && self.layers.is_empty();
        self.key = key;
        for layer in &mut self.layers {
            if layer.live {
                layer.live = false;
                layer.opacity.go(0.0, SWAP_OUT, exit, now);
            }
        }
        let Some((key, item)) = item else {
            return;
        };
        if let Some(same) = self.layers.iter_mut().find(|l| l.key == key) {
            same.item = item;
            same.live = true;
            same.opacity.go(1.0, SWAP_IN, Curve::EaseOut, now);
            return;
        }
        if self.layers.len() >= 2 {
            let quietest = self
                .layers
                .iter()
                .enumerate()
                .min_by(|a, b| a.1.opacity.value(now).total_cmp(&b.1.opacity.value(now)))
                .map_or(0, |(i, _)| i);
            self.layers.remove(quietest);
        }
        let mut opacity = Motion::rest(if first { 1.0 } else { 0.0 });
        if !first {
            opacity.go(1.0, SWAP_IN, Curve::EaseOut, now);
        }
        self.layers.push(SwapLayer {
            key,
            item,
            live: true,
            opacity,
        });
    }

    pub fn settle(&mut self, now: Instant) -> bool {
        self.layers
            .retain(|l| l.live || l.opacity.running(now) || l.opacity.value(now) > 0.0);
        self.layers.iter().any(|l| l.opacity.running(now))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Caption {
    Tag(String),
    Import {
        busy: bool,
        name: String,
        done: bool,
        from: String,
    },
}

impl Caption {
    fn key(&self) -> String {
        match self {
            Caption::Tag(label) => format!("tag:{label}"),
            Caption::Import { .. } => "import".into(),
        }
    }

    fn shape(&self) -> Shape {
        match self {
            Caption::Tag(_) => Shape::Tag,
            Caption::Import { busy: true, .. } => Shape::Busy,
            Caption::Import { .. } => Shape::Idle,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SourceMotion {
    row_y: Motion,
    ardia_x: Motion,
    list_opacity: Motion,
    path_opacity: Motion,
    flow_fade: Motion,
    flow_started: Option<Instant>,
    marks: Swap<Source>,
    mark_origin: Option<(f32, f32)>,
    captions: Swap<Caption>,
    titles: Swap<(String, bool)>,
    texts: Swap<String>,
    buttons: Swap<String>,
    placed: bool,
}

impl Default for SourceMotion {
    fn default() -> Self {
        SourceMotion {
            row_y: Motion::rest(0.0),
            ardia_x: Motion::rest(CENTER_X),
            list_opacity: Motion::rest(0.0),
            path_opacity: Motion::rest(0.0),
            flow_fade: Motion::rest(0.0),
            flow_started: None,
            marks: Swap::default(),
            mark_origin: None,
            captions: Swap::default(),
            titles: Swap::default(),
            texts: Swap::default(),
            buttons: Swap::default(),
            placed: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SourceLayout {
    pub stage: f32,
    pub top: f32,
    pub ardia_y: f32,
    pub rest_caption_top: f32,
}

pub fn source_layout(
    listed: usize,
    tile: bool,
    caption: Option<Shape>,
    list_shown: bool,
) -> SourceLayout {
    let list_block = list_height(listed) + space::HUGE;
    let chosen = |shape: Shape| CAPTION_TOP + shape.guess();
    let stage = (if listed > 0 {
        list_block + FLOW_ICON
    } else {
        0.0
    })
    .max(chosen(Shape::Idle))
    .max(chosen(Shape::Busy))
    .max(chosen(Shape::Tag));
    let pick_height = (if list_shown { list_block } else { 0.0 })
        + FLOW_ICON
        + if caption.is_some() {
            space::HUGE + Shape::Tag.guess()
        } else {
            0.0
        };
    let top = (stage
        - match caption {
            Some(shape) if tile => chosen(shape),
            _ => pick_height,
        })
        / 2.0;
    let ardia_y = if tile {
        top
    } else {
        top + if list_shown { list_block } else { 0.0 }
    };
    SourceLayout {
        stage,
        top,
        ardia_y,
        rest_caption_top: (stage - chosen(Shape::Idle)) / 2.0 + CAPTION_TOP,
    }
}

pub fn flow_point(t: f32, phase: f32) -> (f32, f32, f32) {
    let u = (t + phase).rem_euclid(1.0);
    let x = (FLOW_PATH - FLOW_GLYPH) * u;
    let lift = -space::S * (1.0 - (2.0 * u - 1.0).abs());
    let opacity = if u < FADE_AT {
        u / FADE_AT
    } else if u > 1.0 - FADE_AT {
        (1.0 - u) / FADE_AT
    } else {
        1.0
    };
    (x, lift, opacity)
}

impl OnboardingWindowView {
    pub(crate) fn browser_mark(
        &self,
        source: Option<&SourceTile>,
        side: f32,
        ink: &Ink,
    ) -> AnyElement {
        let image = source.and_then(|tile| {
            tile.app
                .and_then(|path| self.host.file_icon(path, FLOW_ICON))
                .or_else(|| bundled_image(tile.source))
        });
        match image {
            Some(image) => img(image).size(px(side)).flex_none().into_any_element(),
            None => div()
                .flex_none()
                .size(px(side))
                .rounded(px(radius::SHEET))
                .bg(ink.icon_container)
                .flex()
                .items_center()
                .justify_center()
                .child(symbol(
                    self.host.as_ref(),
                    "globe",
                    side / 3.0,
                    side / 2.0,
                    SymbolWeight::Regular,
                    ink.subtitle,
                ))
                .into_any_element(),
        }
    }

    pub(crate) fn tile_image(&self, tile: &SourceTile) -> Option<Arc<Image>> {
        bundled_image(tile.source)
            .or_else(|| tile.app.and_then(|path| self.host.file_icon(path, 64.)))
    }

    pub(crate) fn ring_of(&mut self, image: Option<Arc<Image>>) -> Option<parts::TileRing> {
        let image = image?;
        let key = image.id();
        let theme = match self.ring_themes.iter().find(|(k, _)| *k == key) {
            Some((_, theme)) => *theme,
            None => {
                let theme = self.host.icon_theme_of(image.bytes());
                if self.ring_themes.len() > 64 {
                    self.ring_themes.remove(0);
                }
                self.ring_themes.push((key, theme));
                theme
            }
        };
        if theme == ardia_theme::IconTheme::Default {
            return None;
        }
        let style = if self.look.glass {
            ardia_theme::SelectionStyle::Glass
        } else {
            ardia_theme::SelectionStyle::Classic
        };
        let look = crate::sidebar::pinned_grid::tile_look(&ardia_theme::dock_selection(
            theme,
            &self.look.theme.roles,
            style,
        ));
        let fill = match theme {
            ardia_theme::IconTheme::Blur { mean, .. } => look.fill.blend(
                crate::primitives::theme_bridge::hsla(mean)
                    .opacity(ardia_theme::tokens::opacity::TINT_BLEND),
            ),
            _ => look.fill,
        };
        Some(parts::TileRing {
            ring: look.ring.map(|(color, width)| match theme {
                ardia_theme::IconTheme::Blur { mean, .. } => (
                    crate::primitives::theme_bridge::hsla(mean)
                        .opacity(ardia_theme::tokens::opacity::NEAR_OPAQUE),
                    width,
                ),
                _ => (color, width),
            }),
            inner: look.inner,
            fill,
        })
    }

    pub(crate) fn source_tile_content(&self, tile: Option<&SourceTile>, ink: &Ink) -> AnyElement {
        let image = tile.and_then(|tile| {
            tile.app
                .and_then(|path| self.host.file_icon(path, 64.))
                .or_else(|| bundled_image(tile.source))
        });
        match image {
            Some(image) => img(image)
                .size(px(SOURCE_TILE_ICON))
                .flex_none()
                .into_any_element(),
            None => parts::icon_box(26., ink)
                .m(px(space::XXS))
                .child(symbol(
                    self.host.as_ref(),
                    if tile.is_some() { "globe" } else { "sparkles" },
                    13.,
                    16.,
                    SymbolWeight::Regular,
                    ink.subtitle,
                ))
                .into_any_element(),
        }
    }

    pub(crate) fn source_preview(
        &mut self,
        interactive: bool,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, f32) {
        let now = motion_clock::now();
        let ink = self.ink();
        let source = self.flow.source;
        let tile = source
            .filter(|s| *s != Source::Fresh)
            .and_then(|s| self.tiles.iter().find(|t| t.source == s).cloned());
        let fresh = source == Some(Source::Fresh);
        let found = found_tiles(&self.tiles);
        let can_import = tile.as_ref().is_some_and(|t| t.found);
        let progress = self.this_import();
        let finished = progress.as_ref().is_some_and(|p| p.finished);
        let failed = progress.as_ref().is_some_and(|p| {
            p.finished && (p.error.is_some() || !crate::import::failures(p).is_empty())
        });
        let succeeded = finished && !failed;
        let running = tile
            .as_ref()
            .is_some_and(|t| can_import && self.importing == Some(t.source) && !failed);
        let done = running && succeeded;
        let list_shown = tile.is_none() && !fresh && !found.is_empty();
        let preset = tile
            .as_ref()
            .map(|t| t.source)
            .or(source)
            .unwrap_or(Source::Dia);
        let tag = format!("Starts out {}-style", preset.name());
        let caption = match (&tile, fresh) {
            (Some(t), _) if can_import => Some(Caption::Import {
                busy: running,
                name: t.name.clone(),
                done,
                from: progress
                    .as_ref()
                    .filter(|_| done)
                    .map_or_else(|| t.name.clone(), |p| p.source.clone()),
            }),
            (Some(_), _) | (None, true) => Some(Caption::Tag(tag)),
            _ => None,
        };
        let layout = source_layout(
            found.len(),
            tile.is_some(),
            caption.as_ref().map(Caption::shape),
            list_shown,
        );
        let motion = &mut self.source_motion;
        let flowing = tile.is_some() && can_import && !done;
        let ardia_target = if tile.is_some() {
            ROW_WIDTH - FLOW_ICON
        } else {
            CENTER_X
        };
        for (value, target) in [
            (&mut motion.row_y, layout.ardia_y),
            (&mut motion.ardia_x, ardia_target),
            (&mut motion.list_opacity, if list_shown { 1.0 } else { 0.0 }),
            (
                &mut motion.path_opacity,
                if tile.is_some() { 1.0 } else { 0.0 },
            ),
        ] {
            if !motion.placed || cx.reduce_motion() {
                value.snap(target);
            } else {
                glide(value, target, now);
            }
        }
        motion.placed = true;
        glide(&mut motion.flow_fade, if flowing { 1.0 } else { 0.0 }, now);
        if flowing && motion.flow_started.is_none() {
            motion.flow_started = Some(now);
        }
        if !flowing && !motion.flow_fade.running(now) && motion.flow_fade.value(now) <= 0.0 {
            motion.flow_started = None;
        }
        let selected = tile.as_ref().map(|t| t.source);
        let origin = selected.and_then(|source| {
            found
                .iter()
                .position(|t| t.source == source)
                .map(|i| pick_position(i, found.len()))
        });
        motion.update_mark(selected, origin, now);
        motion
            .captions
            .show(caption.clone().map(|c| (c.key(), c)), now);
        if let Some(Caption::Import {
            busy,
            name,
            done,
            from,
        }) = &caption
        {
            let title = if *done {
                format!("Imported from {from}")
            } else if *busy {
                format!("Importing from {name}…")
            } else {
                format!("Bring your stuff from {name}")
            };
            motion
                .titles
                .show(Some((title.clone(), (title, *done))), now);
            let text = if *busy {
                "It runs in its own window. Carry on here."
            } else {
                "Bookmarks, history, passwords and tabs."
            };
            motion.texts.show(Some((text.into(), text.into())), now);
            motion
                .buttons
                .show((!busy).then(|| (name.clone(), name.clone())), now);
        }
        let mut moving = motion.marks.settle(now)
            | motion.captions.settle(now)
            | motion.titles.settle(now)
            | motion.texts.settle(now)
            | motion.buttons.settle(now);
        for m in [
            &motion.row_y,
            &motion.ardia_x,
            &motion.list_opacity,
            &motion.path_opacity,
            &motion.flow_fade,
        ] {
            moving |= m.running(now);
        }
        let flow_started = motion.flow_started;
        if moving {
            window.request_animation_frame();
        }
        let row_y = motion.row_y.value(now);
        let ardia_x = motion.ardia_x.value(now);
        let list_opacity = motion.list_opacity.value(now);
        let path_opacity = motion.path_opacity.value(now);
        let flow_fade = motion.flow_fade.value(now);
        let destination_y = if tile.is_some() && path_opacity < 1.0 {
            layout.ardia_y
        } else {
            row_y
        };
        let caption_top = destination_y + CAPTION_TOP;
        let reveal = if tile.is_some() && !can_import {
            path_opacity.powi(4)
        } else {
            (1.0 - 3.0 * list_opacity).max(0.0)
        };
        let marks: Vec<(Source, f32)> = motion
            .marks
            .layers
            .iter()
            .map(|l| (l.item, l.opacity.value(now)))
            .collect();
        #[expect(
            clippy::needless_collect,
            reason = "the collect ends the borrow of self before the &mut self and cx calls below"
        )]
        let captions: Vec<(Caption, f32, bool)> = motion
            .captions
            .layers
            .iter()
            .map(|l| (l.item.clone(), l.opacity.value(now), l.live))
            .collect();
        let titles: Vec<((String, bool), f32)> = motion
            .titles
            .layers
            .iter()
            .map(|l| (l.item.clone(), l.opacity.value(now)))
            .collect();
        let texts: Vec<(String, f32)> = motion
            .texts
            .layers
            .iter()
            .map(|l| (l.item.clone(), l.opacity.value(now)))
            .collect();
        let buttons: Vec<(String, f32, bool)> = motion
            .buttons
            .layers
            .iter()
            .map(|l| (l.item.clone(), l.opacity.value(now), l.live))
            .collect();
        let mark_origin = motion.mark_origin;
        let pick_list = (list_opacity > 0.0).then(|| {
            div()
                .absolute()
                .inset_0()
                .opacity(list_opacity * list_opacity)
                .children(found.iter().enumerate().map(|(index, t)| {
                    let (x, y) = pick_position(index, found.len());
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(PICK_MARK))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(space::S))
                        .child(if marks.iter().any(|(source, _)| *source == t.source) {
                            div().size(px(PICK_MARK)).into_any_element()
                        } else {
                            self.browser_mark(Some(t), PICK_MARK, &ink)
                        })
                        .child(
                            TextRole::Caption
                                .apply(div())
                                .whitespace_nowrap()
                                .text_color(ink.subtitle)
                                .child(SharedString::from(t.name.clone())),
                        )
                }))
                .child(
                    div()
                        .absolute()
                        .left(px((ROW_WIDTH - FLOW_ARROW) / 2.0))
                        .top(px(list_height(found.len()) - FLOW_ARROW))
                        .child(symbol(
                            self.host.as_ref(),
                            "arrow.down",
                            16.,
                            FLOW_ARROW,
                            SymbolWeight::Medium,
                            ink.steps,
                        )),
                )
        });
        let marks_el = marks.iter().map(|(source, opacity)| {
            let tile = self.tiles.iter().find(|t| t.source == *source);
            let (x, y, side, visibility) = mark_frame(
                mark_origin,
                list_opacity,
                path_opacity,
                destination_y,
                *opacity,
            );
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .opacity(visibility)
                .child(self.browser_mark(tile, side, &ink))
                .into_any_element()
        });
        let glyph_flow = transfer::path(
            transfer::Flow {
                host: Arc::clone(&self.host),
                ink,
                opacity: path_opacity * reveal,
                started: flow_started,
                fade: flow_fade,
            },
            destination_y,
        );
        let ardia = div()
            .absolute()
            .left(px(ardia_x))
            .top(px(row_y))
            .child(img(system_app_icon(self.host.as_ref(), FLOW_ICON)).size(px(FLOW_ICON)));
        let captions_el: Vec<AnyElement> = captions
            .into_iter()
            .map(|(caption, opacity, live)| {
                let body = match &caption {
                    Caption::Tag(label) => parts::tag(label.clone(), &ink),
                    Caption::Import { .. } => {
                        let titles = titles.iter().map(|((title, done), o)| {
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .opacity(*o)
                                .flex()
                                .flex_row()
                                .justify_center()
                                .items_center()
                                .gap(px(space::S))
                                .child(
                                    TextRole::BodyEmphasis
                                        .apply(div())
                                        .text_color(ink.title)
                                        .child(SharedString::from(title.clone())),
                                )
                                .when(*done, |this| {
                                    this.child(parts::check_ring(true, true, &ink))
                                })
                                .into_any_element()
                        });
                        let texts = texts.iter().map(|(text, o)| {
                            TextRole::Supporting
                                .apply(div())
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .opacity(*o)
                                .text_center()
                                .text_color(ink.row_subtitle)
                                .child(SharedString::from(text.clone()))
                                .into_any_element()
                        });
                        let has_button = buttons.iter().any(|(_, _, live)| *live);
                        let buttons_el = buttons.iter().map(|(name, opacity, button_live)| {
                            let title = SharedString::from(format!("Import from {name}"));
                            let button = if live
                                && *button_live
                                && interactive
                                && let Some(source) = selected
                            {
                                flow_buttons::secondary_button(
                                    "onboarding-import",
                                    title,
                                    true,
                                    &ink.actions,
                                    self.listen(cx, move |this, _, cx| {
                                        this.open_import(source, cx)
                                    }),
                                )
                            } else {
                                flow_buttons::secondary_button_face(title, true, &ink.actions)
                                    .into_any_element()
                            };
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .opacity(*opacity)
                                .flex()
                                .justify_center()
                                .child(button)
                                .into_any_element()
                        });
                        div()
                            .w(px(FLOW_TEXT_WIDTH))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(space::L))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .gap(px(space::XS))
                                    .child(div().relative().w_full().h(px(16.)).children(titles))
                                    .child(div().relative().w_full().h(px(15.)).children(texts)),
                            )
                            .child(
                                div()
                                    .relative()
                                    .w_full()
                                    .h(px(if has_button { BUTTON_HEIGHT } else { 0.0 }))
                                    .children(buttons_el),
                            )
                            .into_any_element()
                    }
                };
                div()
                    .absolute()
                    .top(px(caption_top))
                    .left_0()
                    .right_0()
                    .opacity(opacity * reveal)
                    .flex()
                    .justify_center()
                    .when(!live, |this| this.occlude())
                    .child(body)
                    .into_any_element()
            })
            .collect();
        (
            div()
                .id("onboarding-source-preview")
                .debug_selector(|| "onboarding-source-preview".into())
                .relative()
                .w(px(ROW_WIDTH))
                .h(px(layout.stage))
                .children(pick_list)
                .child(glyph_flow)
                .children(marks_el)
                .child(ardia)
                .children(captions_el)
                .into_any_element(),
            layout.stage,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn the_import_flow_runs_alone_and_holds_through_gestures(cx: &mut gpui::TestAppContext) {
        let host: Arc<dyn crate::host::UiHost> = crate::mock::MockUiHost::fresh();
        let started = std::cell::OnceCell::new();
        crate::tests::ambient_frames::an_isolated_loop_moves_alone_and_holds_through_gestures(
            cx,
            "transfer.rs",
            move |_, _| {
                transfer::path(
                    transfer::Flow {
                        host: Arc::clone(&host),
                        ink: Ink::of(&crate::tests::ambient_frames::look()),
                        opacity: 1.0,
                        started: Some(*started.get_or_init(motion_clock::now)),
                        fade: 1.0,
                    },
                    0.0,
                )
                .into_any_element()
            },
        );
    }

    #[test]
    fn import_icons_use_the_matching_browser_when_no_app_is_installed() {
        for (id, source) in [
            ("chrome", Source::Chrome),
            ("chromeCanary", Source::Chrome),
            ("edgeDev", Source::Edge),
            ("braveBeta", Source::Brave),
            ("firefox", Source::Firefox),
            ("safari", Source::Safari),
        ] {
            assert!(Arc::ptr_eq(
                &bundled_browser_icon(id).unwrap(),
                &bundled_image(source).unwrap()
            ));
        }
        assert!(bundled_browser_icon("chromium").is_none());
        assert!(bundled_browser_icon("unknown").is_none());
    }

    #[test]
    fn safari_is_offered_only_on_macos() {
        let names = |macos| -> Vec<String> {
            source_tiles_on(macos, |_| false, &[])
                .into_iter()
                .map(|t| t.name)
                .collect()
        };
        assert!(names(true).contains(&"Safari".to_owned()));
        assert_eq!(
            names(false),
            ["Arc", "Dia", "Chrome", "Firefox", "Zen", "Brave or Edge"]
        );
        assert_eq!(
            source_tiles(|_| false, &[])
                .iter()
                .any(|t| t.source == Source::Safari),
            ardia_state::platform::PlatformProfile::current()
                .capabilities
                .safari_import_tile()
        );
        let safari = |path: &str| path.contains("Safari.app");
        assert!(
            !source_tiles_on(false, safari, &[])
                .iter()
                .any(|t| t.source == Source::Safari)
        );
        assert!(
            source_tiles_on(true, safari, &[])
                .iter()
                .any(|t| t.source == Source::Safari && t.found)
        );
    }

    #[test]
    fn tiles_group_brave_and_edge_and_hide_found_only_browsers() {
        let none = source_tiles_on(true, |_| false, &[]);
        let names: Vec<&str> = none.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Arc",
                "Dia",
                "Chrome",
                "Safari",
                "Firefox",
                "Zen",
                "Brave or Edge"
            ]
        );
        let found = source_tiles(
            |path| {
                path == "/Applications/Microsoft Edge Beta.app"
                    || path == "/Applications/Helium.app"
                    || path == "/Applications/Aside.app"
            },
            &[],
        );
        let edge = found
            .iter()
            .find(|t| t.source == Source::Edge)
            .expect("edge");
        assert_eq!(
            (edge.name.as_str(), edge.import_id, edge.found),
            ("Edge Beta", Some("edgeBeta"), true)
        );
        assert!(found.iter().any(|t| t.source == Source::Helium && t.found));
        assert!(found.iter().any(|t| t.source == Source::Aside && t.found));
        assert!(!found.iter().any(|t| t.source == Source::Brave));
    }

    #[test]
    fn every_found_browser_reaches_the_preview_list_past_six() {
        let tiles = source_tiles_on(true, |path| !path.is_empty(), &[]);
        let found = found_tiles(&tiles);
        let names: Vec<&str> = found.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Arc", "Dia", "Chrome", "Safari", "Firefox", "Zen", "Brave", "Helium", "Aside"
            ]
        );
        assert_eq!(
            source_layout(found.len(), false, None, true).stage,
            list_height(found.len()) + space::HUGE + FLOW_ICON
        );
    }

    #[test]
    fn off_macos_browsers_with_data_on_disk_are_found() {
        let detected: Vec<String> = ["arc", "edgeBeta", "firefox", "chromeDev"]
            .map(str::to_owned)
            .to_vec();
        let tiles = source_tiles_on(false, |_| false, &detected);
        let found: Vec<(&str, Option<&str>, Option<&str>)> = tiles
            .iter()
            .filter(|t| t.found)
            .map(|t| (t.name.as_str(), t.import_id, t.app))
            .collect();
        assert_eq!(
            found,
            [
                ("Arc", None, None),
                ("Firefox", None, None),
                ("Edge Beta", Some("edgeBeta"), None)
            ]
        );
        assert!(
            source_tiles_on(true, |_| false, &detected)
                .iter()
                .all(|t| !t.found)
        );
        assert!(
            source_tiles_on(false, |_| false, &[])
                .iter()
                .all(|t| !t.found)
        );
    }

    #[test]
    fn a_pick_follows_its_tile_when_discovery_renames_it() {
        let before = source_tiles_on(false, |_| false, &[]);
        assert!(before.iter().any(|t| t.source == Source::Brave));
        let after = source_tiles_on(false, |_| false, &["edgeBeta".to_owned()]);
        assert!(!after.iter().any(|t| t.source == Source::Brave));
        assert_eq!(
            reconciled_source(Some(Source::Brave), &before, &after),
            Some(Source::Edge)
        );
        for kept in [Source::Arc, Source::Chrome, Source::Fresh] {
            assert_eq!(reconciled_source(Some(kept), &before, &after), Some(kept));
        }
        assert_eq!(reconciled_source(None, &before, &after), None);
        assert_eq!(
            reconciled_source(Some(Source::Edge), &after, &before),
            Some(Source::Brave)
        );
    }

    #[test]
    fn a_saved_choice_without_a_tile_is_never_changed() {
        let tiles = source_tiles_on(false, |_| false, &[]);
        assert!(!tiles.iter().any(|t| t.source == Source::Edge));
        assert_eq!(
            reconciled_source(Some(Source::Edge), &[], &tiles),
            Some(Source::Edge)
        );
        assert_eq!(
            reconciled_source(Some(Source::Edge), &tiles, &tiles),
            Some(Source::Edge)
        );
    }

    #[test]
    fn the_source_stage_matches_the_old_geometry() {
        assert_eq!(ROW_WIDTH, 396.0);
        assert_eq!(CENTER_X, 154.0);
        assert_eq!(list_height(1), 130.32);
        let picking = source_layout(1, false, None, true);
        assert_eq!(picking.stage, list_height(1) + space::HUGE + FLOW_ICON);
        assert_eq!(picking.top, 0.0);
        let chosen = source_layout(1, true, Some(Shape::Idle), false);
        assert_eq!(chosen.ardia_y, (chosen.stage - (CAPTION_TOP + 83.0)) / 2.0);
    }

    #[test]
    fn glyphs_fade_at_the_ends_of_the_path_and_lift_in_the_middle() {
        let (x, lift, opacity) = flow_point(0.0, 0.5);
        assert_eq!(x, (FLOW_PATH - FLOW_GLYPH) * 0.5);
        assert_eq!(lift, -space::S);
        assert_eq!(opacity, 1.0);
        assert_eq!(flow_point(0.0, 0.0).2, 0.0);
        assert!((flow_point(0.09, 0.0).2 - 0.5).abs() < 1e-5);
    }

    #[test]
    fn the_previous_icon_stays_visible_until_the_next_is_nearly_opaque() {
        let start = Instant::now();
        let mut swap = Swap::default();
        swap.show(Some(("arc".into(), Source::Arc)), start);
        swap.show_with_exit(Some(("dia".into(), Source::Dia)), start, Curve::EaseInQuad);
        for step in 0..=30 {
            let now = start + Duration::from_millis(step * 10);
            let outgoing = swap.layers[0].opacity.value(now);
            let incoming = swap.layers[1].opacity.value(now);
            assert!(incoming + (1.0 - incoming) * outgoing >= 0.85);
        }
    }

    #[test]
    fn swaps_cross_fade_and_reuse_a_layer_on_return() {
        let start = Instant::now();
        let mut swap: Swap<u8> = Swap::default();
        swap.show(Some(("a".into(), 1)), start);
        assert_eq!(swap.layers[0].opacity.value(start), 1.0);
        swap.show(Some(("b".into(), 2)), start);
        assert_eq!(swap.layers.len(), 2);
        assert!(swap.settle(start + Duration::from_millis(10)));
        swap.show(Some(("a".into(), 1)), start + Duration::from_millis(20));
        assert_eq!(swap.layers.len(), 2);
        assert!(!swap.settle(start + Duration::from_secs(1)));
        assert_eq!(swap.layers.len(), 1);
    }
}

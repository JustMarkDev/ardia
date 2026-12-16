use std::time::Duration;

use ardia_state::Action;
use ardia_state::model::{TabPin, TileFolder};
use ardia_state::settings::FolderStyle;
use ardia_theme::RgbaColor;
use gpui::{
    AnyWindowHandle, Bounds, Context, IntoElement, ParentElement, Pixels, Render, Styled,
    TestAppContext, Window, div, point, px,
};

use super::support::{Browser, InWindow, OpenWindow};
use crate::sidebar::group_list::{FolderPalette, folder_art, folder_palette};
use crate::sidebar::{folders, motion_clock};

const FRAME: Duration = Duration::from_micros(16_667);
const WALL_CLOCK_STALL: Duration = Duration::from_millis(120);

fn palette() -> FolderPalette {
    let tint = RgbaColor::rgb8(80, 140, 220);
    folder_palette(Some(tint), false, tint, FolderStyle::Neutral, &[])
}

struct Folder {
    open: bool,
    palette: FolderPalette,
}

impl Render for Folder {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size(px(64.))
            .child(folder_art("stepped-folder", self.open, 48., self.palette))
    }
}

fn drawn<T>(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    read: impl FnOnce(&gpui::Scene, f32) -> T,
) -> T {
    cx.run_until_parked();
    cx.in_window(window, |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        read(window.rendered_scene(), window.scale_factor())
    })
}

fn folder_paths(cx: &mut TestAppContext, window: AnyWindowHandle) -> String {
    drawn(cx, window, |scene, _| format!("{:?}", scene.paths))
}

#[gpui::test]
fn a_folder_icon_morph_moves_only_when_the_motion_clock_does(cx: &mut TestAppContext) {
    motion_clock::step_by_hand();
    let view = cx.add_window(|_, _| Folder {
        open: false,
        palette: palette(),
    });
    let window: AnyWindowHandle = view.into();
    let closed = folder_paths(cx, window);
    view.with_view(cx, |folder, _, cx| {
        folder.open = true;
        cx.notify();
    });
    let started = folder_paths(cx, window);
    motion_clock::advance(FRAME * 3);
    let midway = folder_paths(cx, window);
    std::thread::sleep(WALL_CLOCK_STALL);
    let after_a_stall = folder_paths(cx, window);
    motion_clock::advance(Duration::from_millis(
        crate::sidebar::group_list::folder_art::FOLDER_OPEN_MS,
    ));
    let opened = folder_paths(cx, window);
    motion_clock::run_freely();
    assert_eq!(started, closed, "the morph starts from the closed folder");
    assert_ne!(midway, closed, "three stepped frames move the morph");
    assert_eq!(
        after_a_stall, midway,
        "a {WALL_CLOCK_STALL:?} wall-clock stall with the motion clock held leaves the morph where it was"
    );
    assert_ne!(opened, midway, "stepping past the morph finishes it");
}

fn panel_look(cx: &mut TestAppContext, browser: &Browser) -> Option<String> {
    browser.redraw(cx);
    let panel = browser.bounds(cx, "folder-panel")?;
    Some(drawn(cx, browser.handle.into(), |scene, scale| {
        let near = scaled(panel, scale);
        let quads = scene
            .quads
            .iter()
            .filter(|quad| quad.bounds.intersects(&near))
            .map(|quad| format!("{:?} {:?}", quad.bounds, quad.background));
        let glyphs = scene
            .monochrome_sprites
            .iter()
            .filter(|sprite| sprite.bounds.intersects(&near))
            .map(|sprite| format!("{:?} {:?}", sprite.bounds, sprite.color));
        quads.chain(glyphs).collect::<Vec<_>>().join("\n")
    }))
}

fn scaled(bounds: Bounds<Pixels>, scale: f32) -> Bounds<gpui::ScaledPixels> {
    Bounds::from_corners(
        point(
            gpui::ScaledPixels(f32::from(bounds.left()) * scale),
            gpui::ScaledPixels(f32::from(bounds.top()) * scale),
        ),
        point(
            gpui::ScaledPixels(f32::from(bounds.right()) * scale),
            gpui::ScaledPixels(f32::from(bounds.bottom()) * scale),
        ),
    )
}

#[gpui::test]
fn a_pinned_folder_panel_opens_only_as_fast_as_the_motion_clock(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let active = browser.active();
    let tabs = (0..3)
        .map(|i| browser.new_tab(cx, &format!("https://stepped{i}.test/")))
        .collect();
    browser.act(
        cx,
        Action::PinTabs {
            tabs,
            pin: Some(TabPin::Tile {
                folder: Some(TileFolder {
                    id: "stepped-folder".into(),
                    name: "Stepped".into(),
                    renamed_at: None,
                }),
            }),
        },
    );
    browser.activate_tab(cx, &active);
    browser.redraw(cx);
    motion_clock::step_by_hand();
    folders::toggle_folder_panel(
        browser.window.clone(),
        "stepped-folder".into(),
        Some(active),
    );
    motion_clock::advance(FRAME * 2);
    let early = panel_look(cx, &browser);
    std::thread::sleep(WALL_CLOCK_STALL);
    let after_a_stall = panel_look(cx, &browser);
    motion_clock::advance(Duration::from_secs(2));
    let settled = panel_look(cx, &browser);
    motion_clock::run_freely();
    let early = early.expect("two stepped frames in, the panel is on screen and fading in");
    assert_eq!(
        after_a_stall.as_deref(),
        Some(early.as_str()),
        "a {WALL_CLOCK_STALL:?} wall-clock stall with the motion clock held leaves the panel's fade and scale where they were"
    );
    let settled = settled.expect("the panel stays open");
    assert_ne!(settled, early, "stepping past the slide finishes it");
}

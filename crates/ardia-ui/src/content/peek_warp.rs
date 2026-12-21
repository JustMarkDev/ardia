use crate::content::peek_motion::{PeekFrame, StageGeometry};
use crate::content::peek_overlay::{SCRIM_DARK, SCRIM_LIGHT};
use crate::primitives::theme_bridge::hsla;
use crate::scale::px;
use crate::window::layout::Rect;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PageSurface {
    pub native: bool,
    pub internal: bool,
    pub retiring: bool,
}

impl PageSurface {
    pub fn warps(self, platform_warps: bool) -> bool {
        platform_warps && self.native && !self.internal && !self.retiring
    }
}

pub fn draws_internal_page(
    state: &ardia_state::BrowserState,
    peek: Option<&std::sync::Arc<ardia_state::tabs::Tab>>,
    source: Option<&ardia_state::TabId>,
) -> bool {
    let panes = source
        .and_then(|id| state.split_of(id.as_str()))
        .map(|split| split.tab_ids())
        .unwrap_or_default();
    peek.into_iter()
        .chain(source.and_then(|id| state.tab(id.as_str())))
        .chain(panes.iter().filter_map(|id| state.tab(id.as_str())))
        .any(|tab| crate::pages::InternalPage::of(&tab.url).is_some())
}

pub fn gpui_scrim_height(frame: &PeekFrame, g: &StageGeometry, area_height: f32) -> f32 {
    if frame.mesh.is_some() {
        g.tab.y.clamp(0.0, area_height)
    } else {
        area_height
    }
}

pub fn scrim_band(
    scrim: gpui::Stateful<gpui::Div>,
    frame: &PeekFrame,
    g: &StageGeometry,
    area_height: f32,
    radius: f32,
) -> gpui::Stateful<gpui::Div> {
    use gpui::Styled;
    let scrim = scrim
        .h(px(gpui_scrim_height(frame, g, area_height)))
        .rounded_t(px(radius));
    if frame.mesh.is_some() {
        scrim
    } else {
        scrim.rounded_b(px(radius))
    }
}

pub fn side_controls_alpha(frame: &PeekFrame) -> f32 {
    frame.scrim_alpha.min(frame.chrome_alpha).clamp(0.0, 1.0)
}

pub fn page_opacity(frame: &PeekFrame) -> f32 {
    if frame.mesh.is_some() {
        1.0
    } else {
        frame.card_alpha.clamp(0.0, 1.0)
    }
}

pub fn input_shield(
    frame: &PeekFrame,
    on_pinch: Option<&crate::content::peek_overlay::PeekPinch>,
) -> Option<gpui::Stateful<gpui::Div>> {
    use gpui::{InteractiveElement, Styled};
    frame.mesh.map(|_| {
        let shield = gpui::div()
            .id("peek-warp-shield")
            .absolute()
            .inset_0()
            .occlude();
        match on_pinch.cloned() {
            Some(listener) => shield.on_pinch(move |event, window, cx| listener(event, window, cx)),
            None => shield,
        }
    })
}

pub fn warp_stage(area: Rect, page_top: f32) -> Rect {
    let top = page_top.clamp(0.0, area.h);
    Rect::new(area.x, area.y + top, area.w, area.h - top)
}

fn bounds(r: Rect) -> gpui::Bounds<gpui::Pixels> {
    gpui::Bounds::new(gpui::point(px(r.x), px(r.y)), gpui::size(px(r.w), px(r.h)))
}

fn meshed(
    mesh: &crate::content::peek_genie::GenieMesh,
    area: Rect,
    over: Rect,
) -> Vec<gpui::Point<gpui::Pixels>> {
    mesh.page_mesh(over)
        .into_iter()
        .map(|[x, y]| gpui::point(px(area.x + x), px(area.y + y)))
        .collect()
}

pub fn peek_warp(
    frame: &PeekFrame,
    area: Rect,
    page_top: f32,
    dark: bool,
    shot: Option<&crate::content::peek_card::ChromeShot>,
) -> Option<gpui::NativeViewWarp> {
    let mesh = frame.mesh?;
    let stage = warp_stage(area, page_top);
    let scrim = if dark { SCRIM_DARK } else { SCRIM_LIGHT };
    let underlay = shot.and_then(|shot| {
        let image = shot.image.clone()?;
        let over = Rect::new(
            shot.bounds.x - area.x,
            shot.bounds.y - area.y,
            shot.bounds.w,
            shot.bounds.h,
        );
        Some(gpui::NativeViewUnderlay {
            image,
            bounds: bounds(shot.bounds),
            to: meshed(&mesh, area, over),
        })
    });
    Some(gpui::NativeViewWarp {
        stage: bounds(stage),
        backdrop: hsla(ardia_theme::tokens::SHADE)
            .opacity(scrim * frame.scrim_alpha.clamp(0.0, 1.0)),
        opacity: frame.card_alpha.clamp(0.0, 1.0),
        rows: crate::content::peek_genie::PAGE_MESH_ROWS,
        columns: crate::content::peek_genie::PAGE_MESH_COLUMNS,
        to: meshed(&mesh, area, frame.shown_page),
        underlay,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::peek_motion::{stage_geometry, stage_input};
    use ardia_state::settings::PeekButtons;

    #[test]
    fn a_warping_frame_hands_the_page_its_mesh_in_window_points() {
        use crate::content::peek_genie::{PAGE_MESH_COLUMNS, PAGE_MESH_ROWS, rest_grid};
        let area = Rect::new(240.0, 52.0, 1200.0, 800.0);
        let card = Rect::new(66.0, 44.0, 1068.0, 712.0);
        let page = Rect::new(72.0, 82.0, 1056.0, 668.0);
        let frame = PeekFrame {
            mesh: Some(rest_grid(card)),
            shown_page: page,
            scrim_alpha: 0.5,
            card_alpha: 0.75,
            ..PeekFrame::default()
        };
        let warp = peek_warp(&frame, area, 40.0, true, None).expect("a mesh frame warps");
        assert!(warp.is_valid());
        assert_eq!(
            (warp.rows, warp.columns),
            (PAGE_MESH_ROWS, PAGE_MESH_COLUMNS)
        );
        let at = |v: f32| v * crate::scale::current();
        assert!((f32::from(warp.to[0].x) - at(area.x + page.x)).abs() < 1e-2);
        assert!((f32::from(warp.to[0].y) - at(area.y + page.y)).abs() < 1e-2);
        assert!(warp.underlay.is_none());
        assert!((f32::from(warp.stage.origin.y) - at(area.y + 40.0)).abs() < 1e-2);
        assert!((f32::from(warp.stage.size.height) - at(area.h - 40.0)).abs() < 1e-2);
        assert!((warp.backdrop.a - SCRIM_DARK * 0.5).abs() < 1e-4);
        assert_eq!(warp.opacity, 0.75);
        assert!(peek_warp(&PeekFrame::default(), area, 40.0, true, None).is_none());
        let g = stage_geometry(stage_input(
            area,
            Rect::new(area.x, area.y + 40.0, area.w, area.h - 40.0),
            9.0,
            10.0,
            PeekButtons::Top,
            None,
        ));
        assert_eq!(gpui_scrim_height(&frame, &g, area.h), 40.0);
        assert_eq!(gpui_scrim_height(&PeekFrame::default(), &g, area.h), area.h);
        assert_eq!(page_opacity(&frame), 1.0);
        assert!(input_shield(&frame, None).is_some());
        assert!(input_shield(&PeekFrame::default(), None).is_none());
    }

    #[test]
    fn a_chrome_shot_rides_the_same_mesh_as_the_page_around_it() {
        use crate::content::peek_card::{ChromeShot, SNAPSHOT_MARGIN, snapshot_crop};
        use crate::content::peek_genie::{GenieMesh, rest_grid};
        let area = Rect::new(240.0, 52.0, 1200.0, 800.0);
        let card = Rect::new(66.0, 44.0, 1068.0, 712.0);
        let page = Rect::new(72.0, 82.0, 1056.0, 668.0);
        let crop = snapshot_crop(area, card);
        assert_eq!(crop.x, area.x + card.x - SNAPSHOT_MARGIN);
        let shot = ChromeShot {
            key: 1,
            tab: "t".into(),
            image: Some(std::sync::Arc::new(image::RgbaImage::new(4, 4))),
            bounds: crop,
        };
        let at = |v: f32| v * crate::scale::current();
        let near = |p: gpui::Point<gpui::Pixels>, x: f32, y: f32| {
            (f32::from(p.x) - at(x)).abs() < 1e-2 && (f32::from(p.y) - at(y)).abs() < 1e-2
        };
        let flat = PeekFrame {
            mesh: Some(rest_grid(card)),
            shown_page: page,
            ..PeekFrame::default()
        };
        let warp = peek_warp(&flat, area, 40.0, false, Some(&shot)).expect("warps");
        assert!(warp.is_valid());
        let underlay = warp.underlay.as_ref().expect("the shot rides along");
        assert_eq!(underlay.to.len(), warp.to.len());
        assert!(near(underlay.to[0], crop.x, crop.y));
        assert!(near(
            *underlay.to.last().unwrap(),
            crop.right(),
            crop.bottom()
        ));
        let mut half: GenieMesh = rest_grid(card);
        for p in half.points.iter_mut() {
            p[0] = card.x + (p[0] - card.x) * 0.5;
        }
        let squeezed = PeekFrame {
            mesh: Some(half),
            shown_page: page,
            ..PeekFrame::default()
        };
        let warp = peek_warp(&squeezed, area, 40.0, false, Some(&shot)).expect("warps");
        let underlay = warp.underlay.expect("rides");
        let page_left = f32::from(warp.to[0].x);
        let sheet_left = f32::from(underlay.to[0].x);
        assert!(
            (page_left - at(area.x + card.x + (page.x - card.x) * 0.5)).abs() < 1e-2,
            "the page squeezes about the card"
        );
        assert!(
            (sheet_left - at(area.x + card.x - SNAPSHOT_MARGIN * 0.5)).abs() < 1e-2,
            "the chrome squeezes about the same card"
        );
        let without = ChromeShot {
            image: None,
            ..shot
        };
        assert!(
            peek_warp(&flat, area, 40.0, false, Some(&without))
                .expect("warps")
                .underlay
                .is_none()
        );
    }

    #[test]
    fn the_page_takes_no_input_on_any_frame_of_a_warp_open_or_close() {
        use crate::content::peek_motion::{PeekMotion, PeekPhase, StageInput, Warp};
        let mut m = PeekMotion::default();
        m.warp = Warp::able(true);
        m.begin(0.0, true);
        m.set_geometry(
            stage_geometry(StageInput {
                width: 1200.0,
                height: 800.0,
                page_top: 40.0,
                inset: 9.0,
                radius: 10.0,
                buttons: PeekButtons::Top,
                from: Some([150.0, 120.0]),
                at_tab_size: false,
            }),
            0.0,
        );
        m.mark_ready(0.0);
        let (mut warped, mut rested, mut closed) = (0, 0, false);
        for step in 1..=240 {
            let t = f64::from(step) / 120.0;
            if step == 120 {
                assert!(m.close(t));
            }
            m.advance(t);
            let frame = m.frame(t);
            if m.warping() {
                warped += 1;
                assert!(
                    input_shield(&frame, None).is_some(),
                    "unshielded warp frame at {t}"
                );
            } else if m.phase() == PeekPhase::Open {
                rested += 1;
                assert!(
                    input_shield(&frame, None).is_none(),
                    "shielded resting frame at {t}"
                );
            }
            closed |= m.phase() == PeekPhase::Finished;
        }
        assert!(warped > 40 && rested > 20 && closed);
    }

    #[test]
    fn only_a_native_page_with_no_retiring_swap_warps() {
        for bits in 0..16u8 {
            let surface = PageSurface {
                native: bits & 1 != 0,
                internal: bits & 2 != 0,
                retiring: bits & 4 != 0,
            };
            let platform = bits & 8 != 0;
            let expected = bits == 1 | 8;
            assert_eq!(
                surface.warps(platform),
                expected,
                "{surface:?} platform {platform}"
            );
        }
    }

    #[test]
    fn a_peek_whose_page_is_mid_engine_switch_keeps_the_zoom() {
        use crate::content::peek_motion::{PeekEntrance, PeekMotion, Warp};
        let retiring = PageSurface {
            native: true,
            internal: false,
            retiring: true,
        };
        let mut m = PeekMotion::default();
        m.warp = Warp::able(retiring.warps(true));
        m.begin(0.0, true);
        m.set_geometry(
            stage_geometry(stage_input(
                Rect::new(0.0, 0.0, 1200.0, 800.0),
                Rect::new(0.0, 40.0, 1200.0, 760.0),
                9.0,
                10.0,
                PeekButtons::Top,
                Some([150.0, 120.0]),
            )),
            0.0,
        );
        m.mark_ready(0.0);
        assert_eq!(m.entrance(), PeekEntrance::Affine);
        assert!(m.frame(0.05).mesh.is_none());
        assert!(m.close(1.0));
        assert!(!m.warping());
        assert!(m.frame(1.05).mesh.is_none());
    }

    #[test]
    fn side_buttons_reveal_with_the_bar_but_stay_unpressable_while_the_page_warps() {
        use crate::content::peek_motion::{PeekMotion, PeekPhase, StageInput, Warp};
        use crate::content::peek_overlay::LEAST_SHOWN_OPACITY;
        for buttons in [PeekButtons::Left, PeekButtons::Right] {
            let mut m = PeekMotion::default();
            m.warp = Warp::able(true);
            m.begin(0.0, true);
            m.set_geometry(
                stage_geometry(StageInput {
                    width: 1200.0,
                    height: 800.0,
                    page_top: 40.0,
                    inset: 9.0,
                    radius: 10.0,
                    buttons,
                    from: Some([150.0, 120.0]),
                    at_tab_size: false,
                }),
                0.0,
            );
            m.mark_ready(0.0);
            let (mut warped, mut shown, mut revealed) = (0, 0, false);
            for step in 1..=240 {
                let t = f64::from(step) / 120.0;
                if step == 120 {
                    assert!(m.close(t));
                }
                m.advance(t);
                let frame = m.frame(t);
                let alpha = side_controls_alpha(&frame);
                if m.warping() {
                    warped += 1;
                    revealed |= alpha >= LEAST_SHOWN_OPACITY;
                    assert!(
                        input_shield(&frame, None).is_some(),
                        "{buttons:?} side buttons pressable mid-warp at {t}"
                    );
                    assert!(
                        alpha <= frame.chrome_alpha + 1e-6,
                        "{buttons:?} side buttons lead the bar at {t}"
                    );
                } else if m.phase() == PeekPhase::Open && alpha >= 1.0 {
                    shown += 1;
                }
            }
            assert!(
                warped > 40 && shown > 20 && revealed,
                "{buttons:?} {warped} {shown} {revealed}"
            );
        }
    }

    #[test]
    fn an_internal_page_in_any_split_pane_beside_the_source_keeps_the_zoom() {
        use ardia_state::ids::IdGen;
        use ardia_state::persistence::session::{LoadOptions, SessionData};
        use ardia_state::windows::WindowKind;
        use ardia_state::{Action, BrowserState, NewTab};
        let ids = IdGen::with_launch("peek");
        let mut state = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 0);
        let mut now = 1_000;
        let mut act = |state: &mut BrowserState, action: Action| {
            now += 1_000;
            state.apply(action, now, &ids).expect("acts")
        };
        let window = act(
            &mut state,
            Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://a.example".into()),
                frame: None,
            },
        )
        .window
        .expect("a window");
        let mut open = |state: &mut BrowserState, url: &str| {
            act(
                state,
                Action::NewTab {
                    window: window.clone(),
                    tab: NewTab {
                        url: Some(url.into()),
                        ..NewTab::default()
                    },
                },
            )
            .tab
            .expect("a tab")
        };
        let source = open(&mut state, "https://b.example");
        let sibling = open(&mut state, "ardia://history");
        let peek = open(&mut state, "https://c.example");
        let peek_tab = state.tab(peek.as_str()).cloned();
        assert!(!draws_internal_page(
            &state,
            peek_tab.as_ref(),
            Some(&source)
        ));
        now += 1_000;
        state
            .apply(
                Action::SplitTabs {
                    tabs: vec![source.clone(), sibling],
                    orientation: ardia_state::model::Orientation::Horizontal,
                },
                now,
                &ids,
            )
            .expect("splits");
        assert!(
            draws_internal_page(&state, peek_tab.as_ref(), Some(&source)),
            "an internal pane beside the source would sit undimmed over the warp"
        );
    }
}

use crate::{
    AnyView, AppContext as _, Bounds, Context, Entity, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Pixels, Render, Styled as _, TestAppContext,
    VisualTestContext, Window, div, point, px, rgb, size,
};
use std::{cell::Cell, rc::Rc};

struct Tile {
    draws: Rc<Cell<usize>>,
    clicks: Rc<Cell<usize>>,
    color: u32,
}

impl Render for Tile {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.draws.set(self.draws.get() + 1);
        let clicks = self.clicks.clone();
        div().w(px(210.)).h(px(50.)).overflow_hidden().child(
            div()
                .id("tile")
                .absolute()
                .w(px(300.))
                .h(px(50.))
                .bg(rgb(self.color))
                .child(
                    crate::canvas(
                        |_, _, _| (),
                        |bounds, _, window, _| {
                            let bounds = window.cover_bounds(bounds);
                            let mask = window.cover_bounds(window.content_mask().bounds);
                            window
                                .next_frame
                                .scene
                                .insert_liquid_glass(crate::LiquidGlassRegion {
                                    id: 17,
                                    order: 0,
                                    bounds,
                                    content_mask: mask,
                                    corner_radius: crate::ScaledPixels(3.),
                                    tint: None,
                                    style: Default::default(),
                                    group_id: None,
                                    alpha: 1.,
                                    triangle: None,
                                });
                        },
                    )
                    .size_full(),
                )
                .on_mouse_down(MouseButton::Left, move |_, _, _| {
                    clicks.set(clicks.get() + 1)
                }),
        )
    }
}

struct Reveal {
    width: Pixels,
    tile: Entity<Tile>,
}

impl Render for Reveal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let clip = Bounds::new(point(px(10.), px(10.)), size(self.width, px(50.)));
        div().size_full().child(
            div()
                .absolute()
                .top(px(10.))
                .left(px(10.))
                .w(px(300.))
                .h(px(50.))
                .child(AnyView::from(self.tile.clone()).stationary_clip(clip, false)),
        )
    }
}

#[gpui::test]
fn a_stationary_clip_reveals_original_geometry_and_retargets_input(cx: &mut TestAppContext) {
    let draws = Rc::new(Cell::new(0));
    let clicks = Rc::new(Cell::new(0));
    let tile = cx.new(|_| Tile {
        draws: draws.clone(),
        clicks: clicks.clone(),
        color: 0x3377aa,
    });
    let window = cx.open_window(size(px(420.), px(240.)), |_, _| Reveal {
        width: px(37.),
        tile: tile.clone(),
    });
    let update = |cx: &mut TestAppContext, width: f32| {
        cx.update_window(window.into(), |root, window, cx| {
            root.downcast::<Reveal>().unwrap().update(cx, |view, cx| {
                view.width = px(width);
                cx.notify();
            });
            window.draw(cx).clear(cx);
            let frame = &window.rendered_frame;
            let color = crate::Background::from(rgb(tile.read(cx).color));
            let quad = frame
                .scene
                .quads
                .iter()
                .find(|quad| quad.background == color);
            if width == 0. {
                assert!(frame.scene.liquid_glass_regions.is_empty());
                assert!(quad.is_none_or(|quad| quad.content_mask.bounds.is_empty()));
            } else {
                let expected =
                    Bounds::new(point(px(10.), px(10.)), size(px(width.min(210.)), px(50.)));
                let regions = &frame.scene.liquid_glass_regions;
                assert_eq!(regions.len(), 1);
                assert_eq!(regions[0].visible_bounds(), window.cover_bounds(expected));
                assert!(!frame.scene.native_views.is_empty());
                assert_eq!(
                    quad.unwrap().content_mask.bounds,
                    window.cover_bounds(expected)
                );
            }
        })
        .unwrap();
    };
    update(cx, 37.);
    let first = draws.get();
    for width in [300., 37., 1., 0., 210., 37.25, 300.] {
        update(cx, width);
    }
    assert_eq!(first, draws.get());
    let mut input = VisualTestContext::from_window(window.into(), cx);
    let click = |input: &mut VisualTestContext, x| {
        input.simulate_click(point(px(x), px(30.)), Default::default());
    };
    click(&mut input, 240.);
    assert_eq!(clicks.get(), 0);
    click(&mut input, 180.);
    assert_eq!(clicks.get(), 1);
    update(cx, 37.);
    click(&mut input, 180.);
    assert_eq!(clicks.get(), 1);
    update(cx, 300.);
    click(&mut input, 180.);
    assert_eq!(clicks.get(), 2);
    tile.update(cx, |tile, cx| {
        tile.color = 0x553377;
        cx.notify();
    });
    update(cx, 210.);
}

struct Popover {
    clicks: Rc<Cell<usize>>,
}

impl Render for Popover {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let clicks = self.clicks.clone();
        div().w(px(210.)).h(px(50.)).child(crate::deferred(
            div()
                .id("popover")
                .absolute()
                .w(px(300.))
                .h(px(50.))
                .bg(rgb(0x118844))
                .on_mouse_down(MouseButton::Left, move |_, _, _| {
                    clicks.set(clicks.get() + 1)
                }),
        ))
    }
}

struct PopoverReveal {
    popover: Entity<Popover>,
}

impl Render for PopoverReveal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let clip = Bounds::new(point(px(10.), px(10.)), size(px(37.), px(50.)));
        div().size_full().child(
            div()
                .absolute()
                .top(px(10.))
                .left(px(10.))
                .w(px(300.))
                .h(px(50.))
                .child(AnyView::from(self.popover.clone()).stationary_clip(clip, false)),
        )
    }
}

#[gpui::test]
fn deferred_content_without_its_own_mask_stays_inside_the_stationary_clip(cx: &mut TestAppContext) {
    let clicks = Rc::new(Cell::new(0));
    let popover = cx.new(|_| Popover {
        clicks: clicks.clone(),
    });
    let window = cx.open_window(size(px(420.), px(240.)), |_, _| PopoverReveal {
        popover: popover.clone(),
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
        let clip = Bounds::new(point(px(10.), px(10.)), size(px(37.), px(50.)));
        let color = crate::Background::from(rgb(0x118844));
        let quad = window
            .rendered_frame
            .scene
            .quads
            .iter()
            .find(|quad| quad.background == color)
            .expect("the deferred popover is painted");
        assert_eq!(quad.content_mask.bounds, window.cover_bounds(clip));
    })
    .unwrap();
    let mut input = VisualTestContext::from_window(window.into(), cx);
    input.simulate_click(point(px(180.), px(30.)), Default::default());
    assert_eq!(
        clicks.get(),
        0,
        "the popover outside the clip takes no input"
    );
    input.simulate_click(point(px(30.), px(30.)), Default::default());
    assert_eq!(clicks.get(), 1);
}

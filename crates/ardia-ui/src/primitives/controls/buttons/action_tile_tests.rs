use std::cell::RefCell;
use std::rc::Rc;

use ardia_theme::{ProfileColor, RgbaColor, Theme, ThemeFamily};
use gpui::accesskit::Role;
use gpui::{Context, FocusHandle, Keystroke, Modifiers, Render, TestAppContext, VisualTestContext};

use super::*;

type Presses = Rc<RefCell<Vec<&'static str>>>;

fn palette(dark: bool) -> Palette {
    let state = ardia_state::BrowserState::from_session(
        ardia_state::persistence::session::SessionData::fresh(
            ardia_state::persistence::session::LoadOptions::default(),
        ),
        0,
    );
    let appearance = if dark {
        gpui::WindowAppearance::Dark
    } else {
        gpui::WindowAppearance::Light
    };
    crate::look::Look::new(&state, "missing", appearance).p
}

fn rgba(color: Hsla) -> RgbaColor {
    let color = gpui::Rgba::from(color);
    RgbaColor::new(color.r, color.g, color.b, color.a)
}

#[test]
fn tiles_wash_with_the_prompt_fill_roles_in_every_state() {
    for dark in [false, true] {
        let p = palette(dark);
        let rest = action_tile_look(&p, ActionTileState::default(), None);
        assert_eq!(
            (rest.rest, rest.hover, rest.pressed),
            (p.prompt_fill, p.prompt_fill_hover, p.prompt_fill_pressed)
        );
        assert_eq!(
            (rest.glyph, rest.label, rest.outline),
            (p.icon, p.text, None)
        );
        let open = action_tile_look(
            &p,
            ActionTileState {
                open: true,
                ..ActionTileState::default()
            },
            None,
        );
        assert_eq!(
            open.rest, p.prompt_fill_pressed,
            "an open tile rests pressed"
        );
        let selected = action_tile_look(
            &p,
            ActionTileState {
                selected: Some(true),
                outlined: true,
                ..ActionTileState::default()
            },
            None,
        );
        assert_eq!(selected.glyph, p.accent);
        assert_eq!(selected.label, p.text);
        assert_eq!(selected.outline, Some(p.group_border));
        let unselected = action_tile_look(
            &p,
            ActionTileState {
                selected: Some(false),
                ..ActionTileState::default()
            },
            None,
        );
        assert_eq!(unselected.glyph, p.icon);
        let inked = action_tile_look(&p, ActionTileState::default(), Some(p.destructive));
        assert_eq!((inked.glyph, inked.label), (p.destructive, p.destructive));
    }
}

#[test]
fn tile_sizes_match_the_site_popover_and_hover_card() {
    assert_eq!(ActionTileSize::Action.height(), 34.0);
    assert_eq!(ActionTileSize::Compact.height(), 32.0);
    assert_eq!(ActionTileSize::Stacked.height(), 44.0);
    assert_eq!(ActionTileSize::Action.corner(), radius::control());
    assert_eq!(ActionTileSize::Stacked.corner(), radius::pinned());
}

#[test]
fn tile_ink_reads_on_its_wash_over_the_popover_in_every_preset() {
    for dark in [false, true] {
        for color in ProfileColor::ALL {
            let theme = Theme::preset(ThemeFamily::Preset(color), dark);
            let p = Palette::new(&theme, &theme.treatment(), theme.roles.text_primary);
            let look = action_tile_look(&p, ActionTileState::default(), None);
            for fill in [look.rest, look.hover, look.pressed] {
                let under = rgba(fill).over(rgba(p.panel).opaque());
                let text = rgba(look.label).over(under).contrast_ratio(under);
                let glyph = rgba(look.glyph).over(under).contrast_ratio(under);
                assert!(text >= 4.5, "{color:?} dark={dark}: label {text}");
                assert!(glyph >= 3.0, "{color:?} dark={dark}: glyph {glyph}");
            }
        }
    }
}

struct Probe {
    p: Palette,
    root: FocusHandle,
    presses: Presses,
}

fn logs(
    presses: &Presses,
    name: &'static str,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<> {
    let presses = presses.clone();
    move |_, _, _| presses.borrow_mut().push(name)
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = &self.p;
        div()
            .track_focus(&self.root)
            .size_full()
            .flex()
            .gap(px(space::XL))
            .p(px(space::XL))
            .child(
                div().w(px(60.)).child(
                    ActionTile::new("action", "Copy link", p)
                        .icon(Icon::Plus)
                        .outlined()
                        .selected(true)
                        .selector("probe-action")
                        .on_click(logs(&self.presses, "action")),
                ),
            )
            .child(
                ActionTile::new("chip", "Secure", p)
                    .inline()
                    .size(ActionTileSize::Compact)
                    .open(true)
                    .icon(Icon::Lock)
                    .selector("probe-chip")
                    .on_click(logs(&self.presses, "chip")),
            )
            .child(
                div().w(px(60.)).child(
                    ActionTile::new("inert", "Inert", p)
                        .size(ActionTileSize::Compact)
                        .icon(Icon::Globe)
                        .selector("probe-inert"),
                ),
            )
            .child(
                div().w(px(60.)).child(
                    ActionTile::new("stacked", "Pin", p)
                        .stacked()
                        .icon(Icon::Pin)
                        .accessible_name("Pin tab")
                        .selector("probe-stacked")
                        .on_click(logs(&self.presses, "stacked"))
                        .on_context_menu(logs(&self.presses, "menu")),
                ),
            )
    }
}

fn open(cx: &mut TestAppContext) -> (VisualTestContext, Presses) {
    let presses = Presses::default();
    let shared = presses.clone();
    let p = palette(false);
    let window = cx.add_window(move |_, cx| Probe {
        p,
        root: cx.focus_handle(),
        presses: shared,
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    visual.update(|window, cx| {
        let root = window
            .root::<Probe>()
            .flatten()
            .map(|probe| probe.read(cx).root.clone());
        if let Some(root) = root {
            window.focus(&root, cx);
        }
    });
    visual.run_until_parked();
    (visual, presses)
}

fn press(visual: &mut VisualTestContext, key: &'static str) {
    let keystroke = Keystroke::parse(key).expect("a key");
    visual.simulate_event(gpui::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    visual.simulate_event(gpui::KeyUpEvent { keystroke });
    visual.run_until_parked();
}

#[gpui::test]
fn tiles_draw_at_their_size_and_tab_reaches_only_the_pressable_ones(cx: &mut TestAppContext) {
    let (mut visual, presses) = open(cx);
    let height = |visual: &mut VisualTestContext, name: &'static str| {
        f32::from(visual.debug_bounds(name).expect(name).size.height)
    };
    assert_eq!(height(&mut visual, "probe-action"), 34.0);
    assert_eq!(height(&mut visual, "probe-chip"), 32.0);
    assert_eq!(height(&mut visual, "probe-inert"), 32.0);
    assert_eq!(height(&mut visual, "probe-stacked"), 44.0);
    assert_eq!(
        f32::from(
            visual
                .debug_bounds("probe-action")
                .expect("action")
                .size
                .width
        ),
        60.0,
        "icon tiles fill their slot"
    );
    for (step, name) in ["action", "chip", "stacked", "action"]
        .into_iter()
        .enumerate()
    {
        visual.update(|window, cx| window.focus_next(cx));
        visual.run_until_parked();
        assert!(visual.debug_bounds("focus-ring").is_some(), "{name} rings");
        press(&mut visual, if step % 2 == 0 { "enter" } else { "space" });
        assert_eq!(presses.borrow().last().copied(), Some(name));
    }
    assert!(!presses.borrow().contains(&"inert"));
}

#[gpui::test]
fn right_clicking_a_tile_opens_its_menu_without_pressing_it(cx: &mut TestAppContext) {
    let (mut visual, presses) = open(cx);
    let at = visual
        .debug_bounds("probe-stacked")
        .expect("the stacked tile")
        .center();
    visual.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    visual.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(presses.borrow().as_slice(), ["menu"]);
    visual.simulate_click(at, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(presses.borrow().as_slice(), ["menu", "stacked"]);
    assert!(visual.debug_bounds("focus-ring").is_none());
}

#[gpui::test]
fn tiles_are_named_buttons_that_report_selection_and_open_menus(cx: &mut TestAppContext) {
    let (mut visual, _) = open(cx);
    visual.update(|window, _| window.activate_a11y_for_tests());
    visual.run_until_parked();
    visual.update(|window, cx| {
        window.refresh();
        cx.refresh_windows();
    });
    visual.run_until_parked();
    let tree = visual
        .update(|window, _| window.a11y_tree_for_tests())
        .expect("an accessibility tree");
    let node = |label: &str| {
        tree.nodes
            .iter()
            .find(|(_, data)| data.label() == Some(label))
            .map(|(_, data)| data.clone())
            .unwrap_or_else(|| panic!("{label} is in the tree"))
    };
    let action = node("Copy link");
    assert_eq!(action.role(), Role::Button);
    assert_eq!(action.is_selected(), Some(true));
    let chip = node("Secure");
    assert_eq!(chip.role(), Role::Button);
    assert_eq!(chip.is_expanded(), Some(true));
    assert_eq!(chip.is_selected(), None);
    assert_eq!(node("Pin tab").role(), Role::Button);
    assert_eq!(node("Inert").role(), Role::Button);
}

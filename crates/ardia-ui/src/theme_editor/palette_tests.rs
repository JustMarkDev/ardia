use super::*;
use crate::theme_editor::gesture::Part;
use crate::theme_editor::{is_untouched, preset_starting_theme, same_look, should_write_theme};

#[derive(Clone, Copy, Debug)]
enum Op {
    Add {
        independent: bool,
    },
    Remove {
        independent: bool,
        selected: usize,
    },
    Key {
        part: Part,
        key: &'static str,
        fine: bool,
        independent: bool,
    },
    Drag {
        index: usize,
        to: Position,
        independent: bool,
    },
    Frame,
}

#[derive(Clone, Copy, PartialEq)]
enum Reads {
    Live,
    Rendered,
}

fn intent(op: Op, before: &ProfileTheme) -> Option<ThemeLook> {
    let look = &before.look;
    match op {
        Op::Add { independent } => added(look, independent).map(|(look, _)| look),
        Op::Remove {
            independent,
            selected,
        } => removed(look, independent, selected).map(|(look, _)| look),
        Op::Key {
            part,
            key,
            fine,
            independent,
        } => stepped(before, part, key, fine, independent).map(|theme| theme.look),
        Op::Drag {
            index,
            to,
            independent,
        } => {
            (index < look.stops.len()).then(|| linked(look, index, inside_circle(to), independent))
        }
        Op::Frame => None,
    }
}

#[derive(Clone)]
struct Editor {
    reads: Reads,
    original: ProfileTheme,
    store: Option<ProfileTheme>,
    rendered: ProfileTheme,
    expected: Option<ProfileTheme>,
}

impl Editor {
    fn new(reads: Reads, original: ProfileTheme, store: Option<ProfileTheme>) -> Self {
        let rendered = store.clone().unwrap_or_else(|| original.clone());
        Self {
            reads,
            original,
            expected: store.clone(),
            store,
            rendered,
        }
    }

    fn live(&self) -> ProfileTheme {
        self.store.clone().unwrap_or_else(|| self.original.clone())
    }

    fn change(&mut self, next: ProfileTheme) {
        let kept = (!is_untouched(&next, &self.original)).then_some(next);
        if should_write_theme(&mut self.expected, self.store.as_ref(), kept.as_ref()) {
            self.store = kept;
        }
    }

    fn apply(&mut self, op: Op) -> Option<ProfileTheme> {
        if let Op::Frame = op {
            self.rendered = self.live();
            self.expected = self.store.clone();
            return None;
        }
        let read = match self.reads {
            Reads::Live => self.live(),
            Reads::Rendered => self.rendered.clone(),
        };
        let look = intent(op, &read)?;
        let wanted = ProfileTheme {
            look: intent(op, &self.live())?,
            ..self.live()
        };
        self.change(ProfileTheme { look, ..read });
        Some(wanted)
    }
}

fn broken(editor: &Editor) -> Option<String> {
    let look = editor.live().look;
    if !(1..=MAX_THEME_STOPS).contains(&look.stops.len()) {
        return Some(format!("{} colors", look.stops.len()));
    }
    for (index, stop) in look.stops.iter().enumerate() {
        if (stop.x - 0.5).hypot(stop.y - 0.5) > 0.5 + 1e-9 {
            return Some(format!(
                "color {index} left the pad at ({}, {})",
                stop.x, stop.y
            ));
        }
        let channels = [stop.color.r, stop.color.g, stop.color.b, stop.color.a];
        if channels
            .iter()
            .any(|c| !c.is_finite() || !(0.0..=1.0).contains(c))
        {
            return Some(format!("color {index} has channels {channels:?}"));
        }
    }
    for (name, value) in [
        ("intensity", look.intensity),
        ("grain", look.grain),
        ("blur", look.translucency),
    ] {
        if !(0.0..=1.0).contains(&value) {
            return Some(format!("{name} is {value}"));
        }
    }
    if !(0.0..360.0).contains(&look.angle()) {
        return Some(format!("direction is {}", look.angle()));
    }
    if editor.expected != editor.store {
        return Some("the write guard drifted from the stored theme".into());
    }
    None
}

fn explore(editor: &Editor, ops: &[Op], depth: usize, trail: &mut Vec<Op>) -> Option<String> {
    if depth == 0 {
        return None;
    }
    for &op in ops {
        let mut next = editor.clone();
        trail.push(op);
        let wanted = next.apply(op);
        let lost = wanted.filter(|wanted| !same_look(&next.live().look, &wanted.look));
        let problem = lost
            .map(|_| "an edit was lost".to_owned())
            .or_else(|| broken(&next))
            .or_else(|| explore(&next, ops, depth - 1, trail));
        if let Some(problem) = problem {
            return Some(format!("{problem} after {trail:?}"));
        }
        trail.pop();
    }
    None
}

fn key(part: Part, key: &'static str) -> Op {
    Op::Key {
        part,
        key,
        fine: false,
        independent: false,
    }
}

fn every_input() -> Vec<Op> {
    vec![
        Op::Add { independent: false },
        Op::Add { independent: true },
        Op::Remove {
            independent: false,
            selected: 0,
        },
        Op::Remove {
            independent: true,
            selected: 0,
        },
        Op::Remove {
            independent: true,
            selected: 2,
        },
        key(Part::Intensity, "right"),
        Op::Key {
            part: Part::Intensity,
            key: "left",
            fine: true,
            independent: false,
        },
        key(Part::Intensity, "home"),
        key(Part::Grain, "right"),
        key(Part::Blur, "left"),
        key(Part::Direction, "right"),
        key(Part::Lightness(1), "right"),
        key(Part::Color(0), "right"),
        key(Part::Color(1), "up"),
        key(Part::Color(1), "end"),
        Op::Key {
            part: Part::Color(2),
            key: "left",
            fine: false,
            independent: true,
        },
        Op::Drag {
            index: 0,
            to: (0.95, 0.5),
            independent: false,
        },
        Op::Drag {
            index: 1,
            to: (0.1, 0.2),
            independent: false,
        },
        Op::Drag {
            index: 2,
            to: (0.5, 1.2),
            independent: true,
        },
        Op::Frame,
    ]
}

fn palette_inputs() -> Vec<Op> {
    vec![
        Op::Add { independent: false },
        Op::Add { independent: true },
        Op::Remove {
            independent: false,
            selected: 0,
        },
        Op::Remove {
            independent: true,
            selected: 0,
        },
        Op::Drag {
            index: 1,
            to: (0.1, 0.2),
            independent: false,
        },
        key(Part::Color(0), "right"),
        Op::Frame,
    ]
}

fn starts() -> Vec<(ProfileTheme, Option<ProfileTheme>)> {
    let blue = preset_starting_theme(ProfileColor::Blue.spec().swatch);
    let mut custom = preset_starting_theme(ProfileColor::Pink.spec().swatch);
    custom.look = add_color(&custom.look, false);
    custom.look.intensity = 1.;
    custom.look.grain = 0.35;
    let plain = preset_starting_theme(ProfileColor::Pink.spec().swatch);
    vec![(blue, None), (plain, Some(custom))]
}

#[test]
fn no_interleaving_of_pad_inputs_and_frames_loses_an_edit() {
    for (original, store) in starts() {
        let editor = Editor::new(Reads::Live, original, store);
        let wide = explore(&editor, &every_input(), 4, &mut Vec::new());
        assert_eq!(wide, None);
        let deep = explore(&editor, &palette_inputs(), 6, &mut Vec::new());
        assert_eq!(deep, None);
    }
}

#[test]
fn reading_the_rendered_theme_would_lose_edits_between_frames() {
    for (original, store) in starts() {
        let editor = Editor::new(Reads::Rendered, original, store);
        let found = explore(&editor, &palette_inputs(), 2, &mut Vec::new());
        assert!(
            found
                .as_deref()
                .is_some_and(|found| found.starts_with("an edit was lost")),
            "the search must catch edits computed from a stale render: {found:?}"
        );
    }
}

#[test]
fn a_synced_theme_blocks_stale_edits_until_the_next_frame() {
    let original = preset_starting_theme(ProfileColor::Blue.spec().swatch);
    let mut editor = Editor::new(Reads::Live, original.clone(), None);
    let mut synced = original;
    synced.look.grain = 0.4;
    editor.store = Some(synced.clone());
    editor.apply(key(Part::Intensity, "right"));
    assert_eq!(
        editor.store.as_ref(),
        Some(&synced),
        "an edit from before the sync never overwrites it"
    );
    editor.apply(Op::Frame);
    let wanted = editor
        .apply(key(Part::Intensity, "right"))
        .expect("a step edits the look");
    assert!(same_look(&editor.live().look, &wanted.look));
    assert_eq!(editor.live().look.grain, 0.4, "the synced grain is kept");
}

#[test]
fn remove_and_add_report_the_color_to_focus_next() {
    let one = preset_starting_theme(ProfileColor::Blue.spec().swatch).look;
    assert!(removed(&one, false, 0).is_none());
    let (two, added_at) = added(&one, false).expect("room for a second color");
    assert_eq!(added_at, 1);
    let (three, added_at) = added(&two, true).expect("room for a third color");
    assert_eq!(added_at, 2);
    assert!(added(&three, false).is_none());
    let (after, focus) = removed(&three, true, 1).expect("a color to remove");
    assert_eq!((after.stops.len(), focus), (2, 0));
    assert_eq!(after.stops[1], three.stops[2]);
    let (after, focus) = removed(&three, false, 0).expect("a color to remove");
    assert_eq!((after.stops.len(), focus), (2, 1));
    assert_eq!(after.stops[..], three.stops[..2]);
    let (after, focus) = removed(&three, true, 9).expect("a color to remove");
    assert_eq!((after.stops.len(), focus), (2, 1));
}

#[test]
fn keyboard_steps_skip_colors_that_are_gone() {
    let one = preset_starting_theme(ProfileColor::Blue.spec().swatch);
    assert!(stepped(&one, Part::Color(2), "right", false, false).is_none());
    assert!(stepped(&one, Part::Lightness(1), "right", false, false).is_none());
    let lighter = stepped(&one, Part::Lightness(0), "right", false, false).expect("a step");
    assert_eq!(lighter.look.stops.len(), 1);
}

#[test]
fn turning_a_stored_corner_color_keeps_it_on_the_pad_and_matching_its_hue() {
    let mut cornered = preset_starting_theme(ProfileColor::Blue.spec().swatch);
    let stop = &mut cornered.look.stops[0];
    let lightness = stop_lightness(stop);
    (stop.x, stop.y) = (1., 1.);
    for key in ["right", "left", "end"] {
        let turned = stepped(&cornered, Part::Color(0), key, false, false).expect("a step");
        let stop = turned.look.stops[0];
        assert!(
            (stop.x - 0.5).hypot(stop.y - 0.5) <= 0.5 + 1e-9,
            "{key}: the color stays on the pad at ({}, {})",
            stop.x,
            stop.y
        );
        assert_eq!(
            stop.color,
            ThemeColor {
                a: stop.color.a,
                ..pad_color(stop.x, stop.y, lightness)
            },
            "{key}: the stored position and color describe the same hue"
        );
    }
}

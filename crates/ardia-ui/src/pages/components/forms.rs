use super::*;
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::controls::{
    Checkbox, PopUp, RadioLook, ReadOnlyFace, ReadOnlyText, Segmented, Select, Slider, Toggle,
    ToggleLook, field_metrics, pop_up_metrics, radio, read_only_field, search_field_box,
    text_field, text_field_box,
};
use crate::primitives::text_input::{InputStyle, TextInput, multiline_text_field};
use gpui::Entity;

#[derive(Default)]
struct Fields {
    search: Option<Entity<TextInput>>,
    text: Option<Entity<TextInput>>,
    invalid: Option<Entity<TextInput>>,
    secure: Option<Entity<TextInput>>,
    notes: Option<Entity<TextInput>>,
}

pub(super) struct FormState {
    toggles: [[bool; 2]; 3],
    checks: [bool; 2],
    choices: [usize; 2],
    segments: [usize; 3],
    selections: [usize; 2],
    levels: [f32; 2],
    fields: Fields,
}

impl Default for FormState {
    fn default() -> Self {
        Self {
            toggles: [[false, true]; 3],
            checks: [true, false],
            choices: [0, 1],
            segments: [0, 1, 1],
            selections: [0, 1],
            levels: [0.35, 0.6],
            fields: Fields::default(),
        }
    }
}

impl Gallery {
    pub(super) fn forms(&mut self, p: &Palette, cx: &mut Context<Self>) -> Div {
        stack()
            .debug_selector(|| "gallery-forms".into())
            .gap(px(space::XXL))
            .child(self.switches(p, cx))
            .child(self.checkboxes(p, cx))
            .child(self.radios(p, cx))
            .child(self.segments(p, cx))
            .child(reveals(p))
    }

    pub(super) fn inputs(&mut self, p: &Palette, cx: &mut Context<Self>) -> Div {
        stack()
            .debug_selector(|| "gallery-inputs".into())
            .gap(px(space::XXL))
            .child(self.stepper_examples(p, cx))
            .child(self.sliders(p, cx))
            .child(self.form.fields.examples(p, cx))
    }

    fn switches(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let native = cfg!(target_os = "macos") && p.glass;
        let switches = [
            ("Standard", ToggleLook::Form),
            ("Compact", ToggleLook::NativeForm),
            ("Panel", ToggleLook::Panel),
        ];
        let examples = switches
            .into_iter()
            .enumerate()
            .filter(|(_, (_, look))| !native || *look != ToggleLook::Panel)
            .map(|(index, (label, look))| {
                let metrics = look.metrics();
                let dimensions = (metrics.width, metrics.height);
                #[cfg(target_os = "macos")]
                let dimensions = if p.glass {
                    look.glass_switch().dimensions()
                } else {
                    dimensions
                };
                let pair = |disabled: bool| {
                    row().gap(px(space::XL)).children((0..2).map(|side| {
                        let active = if disabled {
                            side == 1
                        } else {
                            self.form.toggles[index][side]
                        };
                        Toggle::new(
                            (
                                "gallery-toggle",
                                index * 4 + usize::from(disabled) * 2 + side,
                            ),
                            active,
                            p,
                        )
                        .look(look)
                        .disabled(disabled)
                        .label(format!("{label} switch {}", side + 1))
                        .on_toggle(cx.processor(move |this, on, _, cx| {
                            this.form.toggles[index][side] = on;
                            cx.notify();
                        }))
                    }))
                };
                row()
                    .justify_between()
                    .child(div().min_w(px(pop_up_metrics::MIN_WIDTH)).child(label))
                    .child(pair(false))
                    .child(pair(true))
                    .child(caption(
                        p,
                        format!("{} × {} pt", dimensions.0, dimensions.1),
                    ))
            });
        group(
            p,
            "Switches",
            "Enabled and disabled pairs",
            stack().gap(px(space::XL)).children(examples),
        )
    }

    fn checkboxes(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let [bookmarks, history] = self.form.checks;
        let boxes = row()
            .gap(px(space::XL))
            .children(
                ["Bookmarks", "History"]
                    .into_iter()
                    .enumerate()
                    .map(|(i, label)| {
                        Checkbox::new(("gallery-check", i), self.form.checks[i], label, p)
                            .on_toggle(cx.processor(move |this, value, _, cx| {
                                this.form.checks[i] = value;
                                cx.notify();
                            }))
                    }),
            )
            .child(
                Checkbox::new("gallery-check-all", bookmarks && history, "All items", p)
                    .mixed(bookmarks != history)
                    .on_toggle(cx.processor(|this, on, _, cx| {
                        this.form.checks.fill(on);
                        cx.notify();
                    }))
                    .with_detail(caption(p, "Bookmarks and history")),
            )
            .child(Checkbox::new("gallery-check-off", false, "Off", p).disabled(true))
            .child(Checkbox::new("gallery-check-on", true, "On", p).disabled(true))
            .child(
                Checkbox::new("gallery-check-mixed", false, "Mixed", p)
                    .mixed(true)
                    .disabled(true),
            );
        group(p, "Checkboxes", "Multiple selection and mixed state", boxes)
    }

    fn radios(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let looks = [
            ("Standard", RadioLook::Form),
            ("Compact", RadioLook::Compact),
        ];
        let examples = looks.into_iter().enumerate().map(|(i, (name, look))| {
            let pair = row()
                .id(("gallery-radio-pair", i))
                .a11y(Role::RadioGroup, name)
                .children((0..2).map(|side| {
                    let on = self.form.choices[i] == side;
                    PushButton::choice(
                        ("gallery-radio", i * 2 + side),
                        format!("{name} option {}", side + 1),
                        on,
                    )
                    .child(radio(on, look, p))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.form.choices[i] = side;
                        cx.notify();
                    }))
                }));
            sample(name, pair, p)
        });
        group(
            p,
            "Radio buttons",
            "Choose one in each pair",
            row().justify_around().children(examples),
        )
    }

    fn segments(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let segment = |i: usize| {
            Segmented::new(("gallery-segment", i), self.form.segments[i], p).on_select(
                cx.processor(move |this, value, _, cx| {
                    this.form.segments[i] = value;
                    cx.notify();
                }),
            )
        };
        let content = row()
            .justify_around()
            .child(sample(
                "Text",
                segment(0).option("Left", None).option("Right", None),
                p,
            ))
            .child(sample(
                "Icons",
                segment(1)
                    .option("Sidebar left", Some(Icon::SidebarLeft))
                    .option("Grid", Some(Icon::Grid))
                    .option("Sidebar right", Some(Icon::SidebarRight)),
                p,
            ))
            .child(sample(
                "Disabled",
                Segmented::new("gallery-segment-disabled", 0, p)
                    .option("Day", None)
                    .option("Week", None)
                    .disabled(true),
                p,
            ));
        let fill = segment(2)
            .option("Recent", None)
            .option("Favorites", None)
            .option("All", None)
            .fill(true);
        group(
            p,
            "Segmented controls",
            "Fitted and full width",
            stack().gap(px(space::XL)).child(content).child(fill),
        )
    }

    pub(super) fn popups(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let choices = ["Automatic", "Always", "Never"];
        let buttons = row()
            .justify_around()
            .children(
                ["Standard", "Inline"]
                    .into_iter()
                    .enumerate()
                    .map(|(i, label)| {
                        let button =
                            PopUp::new(("gallery-popup", i), choices[self.form.selections[i]], p)
                                .label(label)
                                .native(i == 1)
                                .widest_of(choices.into_iter().map(SharedString::from).collect());
                        let notes = [
                            "Follow the system setting",
                            "Use it on every site",
                            "Keep it turned off",
                        ];
                        let options = choices
                            .into_iter()
                            .zip(notes)
                            .map(|(name, note)| (name.into(), (i == 1).then(|| note.into())))
                            .collect();
                        let button = Select::new(
                            button,
                            options,
                            self.form.selections[i],
                            cx.processor(move |this, index, _, cx| {
                                this.form.selections[i] = index;
                                cx.notify();
                            }),
                        );
                        sample(label, button, p)
                    }),
            )
            .child(sample(
                "Disabled",
                PopUp::new("gallery-popup-disabled", "Never", p)
                    .label("Disabled standard")
                    .disabled(true),
                p,
            ))
            .child(sample(
                "Disabled inline",
                PopUp::new("gallery-popup-disabled-native", "Never", p)
                    .label("Disabled inline")
                    .native(true)
                    .disabled(true),
                p,
            ));
        group(
            p,
            "Pop-up menus",
            "Arrow keys to navigate · Return to select · Esc to close",
            buttons,
        )
    }

    fn sliders(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let examples = ["Continuous", "10 steps"]
            .into_iter()
            .enumerate()
            .map(|(i, label)| {
                let fraction = self.form.levels[i];
                let value = format!("{:.0}%", fraction * 100.);
                let slider = Slider::new(format!("gallery-slider-{i}"), fraction, p)
                    .keyboard(label, value.clone())
                    .on_change(cx.processor(move |this, next, _, cx| {
                        this.form.levels[i] = next;
                        cx.notify();
                    }));
                let slider = if i == 0 { slider } else { slider.steps(10) };
                row()
                    .child(div().min_w(px(pop_up_metrics::MIN_WIDTH)).child(label))
                    .child(crate::primitives::controls::slider_well(label).child(slider))
                    .child(div().flex_1())
                    .child(
                        div()
                            .w(px(space::HUGE + space::L))
                            .text_right()
                            .child(value),
                    )
            });
        group(
            p,
            "Slider",
            "Drag or use arrow keys",
            stack().gap(px(space::XL)).children(examples),
        )
    }
}

enum FieldMode {
    Plain,
    Secure,
    Multiline,
}

fn reveals(p: &Palette) -> Div {
    use crate::primitives::list::{Row as ListItem, group as card_group, row_metrics};
    use crate::primitives::reveal_highlight::{RevealFit, reveal_highlight};
    let card = card_group(
        p,
        [
            ListItem::new("gallery-reveal-row", p)
                .title("Revealed row")
                .description("Tints inside its own card")
                .reveal(1.0)
                .into_any_element(),
            ListItem::new("gallery-reveal-plain", p)
                .title("Plain row")
                .into_any_element(),
        ],
    );
    let field = reveal_highlight(
        stack().child(caption(p, "Revealed field")).child(
            div()
                .h(px(row_metrics::MIN_HEIGHT))
                .rounded(px(radius::card()))
                .bg(p.group_fill),
        ),
        RevealFit::Around {
            corner: radius::card(),
        },
        1.0,
        p,
    );
    group(
        p,
        "Reveal highlight",
        "Search results light the setting they open",
        stack()
            .debug_selector(|| "gallery-reveal".into())
            .gap(px(space::XXL))
            .child(card)
            .child(field),
    )
}

impl Fields {
    fn examples(&mut self, p: &Palette, cx: &mut Context<Gallery>) -> Div {
        let mut input = |field: &mut Option<Entity<TextInput>>,
                         label: &'static str,
                         placeholder: &'static str,
                         text: &'static str,
                         mode: FieldMode| {
            let entity = field.get_or_insert_with(|| {
                cx.new(|cx| {
                    let input = TextInput::new(placeholder, cx).labelled(label);
                    let mut input = match mode {
                        FieldMode::Plain => input,
                        FieldMode::Multiline => input.multiline(),
                        FieldMode::Secure => {
                            let mut input = input;
                            input.set_secure(true, cx);
                            input
                        }
                    };
                    if !text.is_empty() {
                        input.reset_text(text, cx);
                    }
                    input
                })
            });
            entity.update(cx, |input, cx| input.set_style(InputStyle::palette(p), cx));
            entity.clone()
        };
        let search = input(
            &mut self.search,
            "Search",
            "Search bookmarks",
            "",
            FieldMode::Plain,
        );
        let text = input(
            &mut self.text,
            "Name",
            "Enter a name",
            "Reading list",
            FieldMode::Plain,
        );
        let invalid = input(
            &mut self.invalid,
            "Invalid URL",
            "Enter a URL",
            "example",
            FieldMode::Plain,
        );
        let secure = input(
            &mut self.secure,
            "Masked input",
            "Sample text",
            "Preview",
            FieldMode::Secure,
        );
        let notes = input(
            &mut self.notes,
            "Notes",
            "Enter notes",
            "Save a page here.\nAdd a second line.",
            FieldMode::Multiline,
        );
        let cell = |label: &'static str, control: gpui::AnyElement| {
            stack()
                .flex_1()
                .min_w(px(pop_up_metrics::MIN_WIDTH + space::HUGE * 2.))
                .max_w_full()
                .child(caption(p, label))
                .child(control)
        };
        let search_box = search_field_box(&search, p);
        let fields = row()
            .child(cell("Text", text_field(&text, p, false).into_any_element()))
            .child(cell(
                "Invalid",
                text_field(&invalid, p, true).into_any_element(),
            ))
            .child(cell(
                "Masked",
                text_field_box(&secure, p, false)
                    .child(secure)
                    .into_any_element(),
            ));
        let extras = row()
            .child(cell("Search", search_box.into_any_element()))
            .child(cell(
                "Read only",
                read_only_field(
                    "gallery-read-only",
                    "Edit Address",
                    "ardia.dev/docs",
                    ReadOnlyFace::Boxed,
                    ReadOnlyText::Body,
                    p,
                )
                .into_any_element(),
            ))
            .child(cell(
                "Read only, bare mono",
                read_only_field(
                    "gallery-read-only-bare",
                    "Edit Address",
                    "https://ardia.dev/docs/cli",
                    ReadOnlyFace::Bare {
                        ink: p.text_secondary,
                    },
                    ReadOnlyText::Mono,
                    p,
                )
                .into_any_element(),
            ));
        group(
            p,
            "Text inputs",
            format!(
                "Single line  {} pt    Multiline  {} pt",
                field_metrics::TEXT_HEIGHT,
                field_metrics::MULTILINE_HEIGHT
            ),
            stack()
                .gap(px(space::XL))
                .child(fields)
                .child(extras)
                .child(
                    stack()
                        .child(caption(p, "Multiline"))
                        .child(multiline_text_field(&notes, p, false)),
                ),
        )
    }
}

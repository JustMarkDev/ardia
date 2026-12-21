use super::*;

pub(crate) fn profile_presets(
    prefix: &'static str,
    chosen: Option<ProfileColor>,
    profile: Option<ardia_state::ProfileId>,
    emit: &crate::msg::Emit,
) -> Presets {
    let emit = emit.clone();
    Presets {
        prefix,
        chosen,
        choose: Rc::new(move |color, window, cx| {
            if let Some(profile) = profile.clone() {
                emit.send(
                    crate::msg::Msg::Store(ardia_state::Action::UpdateProfile {
                        profile,
                        patch: ardia_state::ProfilePatch {
                            color: Some(color),
                            theme: Some(None),
                            ..Default::default()
                        },
                    }),
                    window,
                    cx,
                );
            }
        }),
    }
}

fn preset(
    id: String,
    color: ardia_theme::ProfileColor,
    selected: bool,
    edited: Option<gpui::Hsla>,
    p: &Palette,
    click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let edited = edited.filter(|_| selected);
    let label = preset_label(color, edited.is_some());
    let fill = edited.unwrap_or_else(|| hsla(color.spec().swatch));
    let click = Rc::new(click);
    let mouse = click.clone();
    let ring = p.form_accent;
    PushButton::solid_swatch(
        id.clone().into(),
        label.clone(),
        fill,
        selected,
        ardia_theme::tokens::swatch::SIZE,
    )
    .scale(if selected { 1.1 } else { 0.87 })
    .debug_selector(move || id)
    .tooltip(tooltip(label.into(), p))
    .focusable()
    .tab_index(0)
    .focus_visible(move |style| style.bg(ring.opacity(opacity::TINT_HOVER)))
    .on_click(move |e, w, c| mouse(e, w, c))
    .on_key_down(move |e, window, cx| {
        if matches!(e.keystroke.key.as_str(), "space" | "enter") {
            cx.stop_propagation();
            click(&gpui::ClickEvent::default(), window, cx);
        }
    })
    .into_any_element()
}

pub fn preset_label(color: ardia_theme::ProfileColor, edited: bool) -> String {
    let name = crate::i18n::t(color.spec().name);
    if edited {
        crate::i18n::tf("{color}, edited", &[("color", name)])
    } else {
        name.to_owned()
    }
}

impl ThemeEditor {
    pub(super) fn swatches(&self) -> AnyElement {
        use ProfileColor::*;
        let colors = [
            Neutral, Pink, Red, Orange, Yellow, Green, Blue, Purple, Plum,
        ];
        let chosen = self.presets.chosen;
        let edited = (self.start.as_ref() != Some(&self.theme)).then(|| hsla(self.theme.accent()));
        let arrow = |key: &'static str, glyph: Icon, title: &'static str, offset: usize| {
            let choose = self.presets.choose.clone();
            let host = self.host.clone();
            let subject = self.subject.clone();
            IconButton::new(
                SharedString::from(format!("{}-{key}", self.id)),
                glyph,
                &self.p,
            )
            .size(icon_button::M)
            .label(title)
            .tooltip(title, &self.p)
            .on_click(move |_, window, cx| {
                let state = host.store().snapshot();
                let Some(profile) = state.profile(subject.as_ref()) else {
                    return;
                };
                let current = colors
                    .iter()
                    .position(|&color| color == profile.color.preset())
                    .unwrap_or_default();
                choose(colors[(current + offset) % colors.len()], window, cx);
            })
        };
        div()
            .flex()
            .items_center()
            .gap(px(space::XS))
            .child(arrow(
                "previous",
                Icon::ChevronLeft,
                "Previous color",
                colors.len() - 1,
            ))
            .child(
                div()
                    .id(SharedString::from(format!("{}-colors", self.id)))
                    .a11y(Role::RadioGroup, "Theme color")
                    .flex_1()
                    .flex()
                    .justify_between()
                    .children(colors.into_iter().map(|color| {
                        let choose = self.presets.choose.clone();
                        preset(
                            format!("{}{}", self.presets.prefix, color.key()),
                            color,
                            chosen == Some(color),
                            edited,
                            &self.p,
                            move |_, window, cx| choose(color, window, cx),
                        )
                    })),
            )
            .child(arrow("next", Icon::ChevronRight, "Next color", 1))
            .into_any_element()
    }
}

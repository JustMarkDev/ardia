use super::*;

pub(super) fn shortcut_label(id: &str, title: &SharedString) -> SharedString {
    if menu_path_id(id) != id {
        return title.clone();
    }
    let translated = crate::i18n::tr(title);
    if translated != title.as_ref() {
        return translated.to_owned().into();
    }
    let mut label = String::with_capacity(title.len());
    let mut previous = "";
    for word in title.split_whitespace() {
        if !label.is_empty() {
            label.push(' ');
        }
        let proper = matches!(
            word,
            "Little" | "Ardia" | "Apple" | "Markdown" | "Top" | "Finder"
        ) || matches!((previous, word), ("Top", "Apps") | ("Apple", "Events"));
        if previous.is_empty() || proper || word.chars().skip(1).any(|c| c.is_ascii_uppercase()) {
            label.push_str(word);
        } else {
            label.extend(word.chars().map(|c| c.to_ascii_lowercase()));
        }
        previous = word;
    }
    label.into()
}

pub(super) fn shortcut_row(view: &SettingsWindowView, entry: &ShortcutEntry) -> AnyElement {
    let p = view.look.p;
    let id: &str = &entry.id;
    let detail = if view.recording.as_deref() == Some(id) {
        Some(
            crate::i18n::t(
                "Press a key combination or a middle or side mouse button. Esc cancels.",
            )
            .to_owned(),
        )
    } else if entry.conflicts.is_empty() {
        let also = (!entry.also.is_empty())
            .then(|| crate::i18n::tf("Also {keys}", &[("keys", &entry.also.join(", "))]));
        let submenu = shortcut_names::shown_submenu(&entry.submenu);
        match (entry.submenu.is_empty(), also) {
            (true, also) => also,
            (false, None) => Some(submenu),
            (false, Some(also)) => Some(format!("{submenu} \u{b7} {also}")),
        }
    } else {
        Some(crate::i18n::tf(
            "Also used by {names}",
            &[("names", &conflict_names(&entry.conflicts))],
        ))
    };
    let warn = !entry.conflicts.is_empty() && view.recording.as_deref() != Some(id);
    FormRow::new(SharedString::from(format!("shortcut-row:{id}")), &p)
        .comfortable()
        .title_element(
            crate::primitives::tokens::typography::TextRole::Body
                .apply(div())
                .text_color(p.panel_text.label)
                .truncate()
                .child(shortcut_label(id, &entry.title)),
        )
        .when_some(detail, |this, text| {
            this.description_element(
                row_description(text, &p).when(warn, |note| note.text_color(p.destructive)),
            )
        })
        .when(entry.changed, |this| {
            this.child(
                IconButton::new(
                    SharedString::from(format!("shortcut-reset:{id}")),
                    Icon::Undo,
                    &p,
                )
                .size(ardia_theme::tokens::icon_button::S)
                .tooltip("Reset to Default", &p)
                .on_click(
                    view.emit
                        .click(Msg::Store(Action::ResetShortcut { id: id.to_owned() })),
                ),
            )
        })
        .children(shortcut_key_fields(view, entry, "shortcut"))
        .into_any_element()
}

pub(super) fn shortcut_key_fields(
    view: &SettingsWindowView,
    entry: &ShortcutEntry,
    prefix: &'static str,
) -> Vec<AnyElement> {
    let p = view.look.p;
    let id: &str = &entry.id;
    let recording = view.recording.as_deref() == Some(id);
    let hovered = view.hovered_shortcut.as_deref() == Some(id);
    let mut fields = vec![
        div()
            .id(SharedString::from(format!("{prefix}:{id}")))
            .a11y_button(format!(
                "{}, {}",
                crate::i18n::tr(&entry.title),
                if recording {
                    crate::i18n::t("Type Shortcut").to_owned()
                } else if entry.shown.is_empty() {
                    crate::i18n::t("No shortcut").to_owned()
                } else {
                    crate::i18n::tf("Shortcut {keys}", &[("keys", &entry.shown)])
                }
            ))
            .debug_selector(move || format!("{prefix}:{id}"))
            .min_w(px(110.))
            .flex()
            .flex_col()
            .items_stretch()
            .cursor_pointer()
            .on_click(view.emit.click(Msg::Recording(Some(entry.id.clone()))))
            .on_hover({
                let emit = view.emit.clone();
                let id = entry.id.clone();
                move |hovered, window, cx| {
                    emit.send(
                        Msg::Command(SharedString::from(format!(
                            "settings:hoverShortcut:{}:{id}",
                            if *hovered { "in" } else { "out" }
                        ))),
                        window,
                        cx,
                    )
                }
            })
            .child({
                let empty = !recording && entry.shown.is_empty();
                let text = if recording {
                    crate::i18n::text("Type Shortcut")
                } else if empty {
                    SharedString::new_static("—")
                } else {
                    SharedString::from(entry.shown.clone())
                };
                crate::primitives::controls::KeyCap::new(text, &p)
                    .empty(empty)
                    .editing(recording)
                    .hovered(hovered)
            })
            .when(!recording && !entry.shown.is_empty() && hovered, |this| {
                this.relative().child(clear_button(
                    view,
                    SharedString::from(format!("{prefix}-clear:{id}")),
                    "Remove Shortcut",
                    Msg::Command(SharedString::from(format!("settings:clearShortcut:{id}"))),
                ))
            })
            .into_any_element(),
    ];
    if let Some(title) = entry.mouse.clone() {
        let hover_key = SharedString::from(format!("{prefix}-mouse:{id}"));
        fields.push(
            div()
                .id(SharedString::from(format!("{prefix}-mouse:{id}")))
                .debug_selector(move || format!("{prefix}-mouse:{id}"))
                .relative()
                .min_w(px(110.))
                .flex()
                .flex_col()
                .items_stretch()
                .group(hover_key.clone())
                .child(crate::primitives::controls::KeyCap::new(title, &p))
                .child(
                    clear_button(
                        view,
                        SharedString::from(format!("{prefix}-mouse-clear:{id}")),
                        "Remove Mouse Shortcut",
                        Msg::Command(SharedString::from(format!(
                            "settings:clearMouseShortcut:{id}"
                        ))),
                    )
                    .opacity(0.)
                    .group_hover(hover_key, |style| style.opacity(1.)),
                )
                .into_any_element(),
        );
    }
    fields
}

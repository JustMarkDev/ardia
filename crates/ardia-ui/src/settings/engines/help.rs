use super::*;

pub fn mode_explanation(mode: EngineMode, settings: &Settings) -> String {
    let opens = engine_mode_footer(
        mode,
        false,
        settings.page_engine,
        settings.protected_video_in_webkit,
    );
    if mode == EngineMode::Automatic {
        format!(
            "{opens} {}",
            crate::i18n::t("Rules you add for a site come first.")
        )
    } else {
        opens
    }
}

pub fn about_engines_description(mode: EngineMode) -> &'static str {
    if mode == EngineMode::Automatic {
        "How Automatic picks an engine, and what WebKit pages can't do."
    } else {
        crate::i18n::t("What WebKit pages can't do.")
    }
}

pub fn sign_ins_description(carried: bool) -> &'static str {
    if carried {
        crate::i18n::t(
            "Each engine keeps its own cookies. Bring sign-ins along is on, so a page takes its cookies with it when it switches.",
        )
    } else {
        crate::i18n::t(
            "Each engine keeps its own cookies. Bring sign-ins along is off, so you may need to sign in again after a page switches.",
        )
    }
}

pub fn differ_sheet(view: &SettingsWindowView) -> AnyElement {
    use crate::primitives::sheets::{Dialog, dialog_actions, dialog_title};
    use crate::primitives::tokens::SheetSize;
    let p = view.look.p;
    let rows = vec![
        Row::new("engines-differ-sign-ins", &p)
            .title("Separate sign-ins")
            .description(sign_ins_description(
                view.state.settings.engine_switch_carries_site_data,
            ))
            .into_any_element(),
        passkey_row(
            view,
            "engines-differ-passkeys",
            "Passkeys",
            PASSKEYS_WAITING,
        ),
        tagged(
            "engines-differ-about",
            Row::new("engines-differ-about", &p)
                .title(ABOUT_ENGINES_TITLE)
                .description(about_engines_description(shown_mode(view)))
                .on_click(view.emit.click(msg("limitsPane"))),
        ),
    ];
    Dialog::sheet("engines-differ-sheet", SheetSize::L, &p)
        .on_dismiss(view.emit.dismiss(close_msg()))
        .child(dialog_title(
            "How engines differ",
            Some(SharedString::new_static(
                "Every page opens in Chromium or WebKit. Here's what changes between them.",
            )),
            None,
            &p,
        ))
        .child(div().mt(px(space::M)).child(group(&p, rows)))
        .child(dialog_actions(
            None,
            None,
            [done_button(view, "engines-differ-done")],
            &p,
        ))
        .into_any_element()
}

pub fn blocking_off(view: &SettingsWindowView) -> bool {
    view.host
        .content_blocker()
        .is_some_and(|blocker| !blocker.enabled)
}

pub fn limits_sheet(view: &SettingsWindowView) -> AnyElement {
    use crate::primitives::sheets::{Dialog, dialog_actions, dialog_title};
    use crate::primitives::tokens::SheetSize;
    let p = view.look.p;
    let groups = shown_limits(
        view.host.webkit_passkey_access().entitled,
        blocking_off(view),
    );
    let sections = groups.into_iter().map(|(title, limits)| {
        div()
            .debug_selector(move || format!("webkit-limits:{title}"))
            .child(
                div()
                    .mb(px(space::S))
                    .text_size(px(type_size::small()))
                    .line_height(px(line_height::small()))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_secondary)
                    .child(crate::i18n::t(title)),
            )
            .children(limits.into_iter().map(|limit| {
                let label = crate::i18n::t(limit.label);
                let detail = crate::i18n::t(limit.detail);
                div()
                    .id(SharedString::from(format!("webkit-limit:{}", limit.label)))
                    .a11y(
                        crate::primitives::a11y::Role::Group,
                        format!("{label}. {detail}."),
                    )
                    .flex()
                    .flex_row()
                    .py(px(space::XS))
                    .child(
                        div()
                            .flex_none()
                            .w(px(LIMIT_LABEL_WIDTH))
                            .text_size(px(type_size::body()))
                            .line_height(px(line_height::body()))
                            .text_color(p.text)
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(type_size::body()))
                            .line_height(px(line_height::body()))
                            .text_color(p.text_secondary)
                            .child(detail),
                    )
            }))
    });
    Dialog::sheet("webkit-limits-sheet", SheetSize::L, &p)
        .on_dismiss(view.emit.dismiss(close_msg()))
        .child(dialog_title(ABOUT_ENGINES_TITLE, None, None, &p))
        .child(
            div()
                .id("webkit-limits-list")
                .mt(px(space::L))
                .flex_shrink(1.)
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(space::XXL))
                .pb(px(space::XS))
                .child(
                    div()
                        .text_size(px(type_size::body()))
                        .line_height(px(line_height::PROSE_BODY))
                        .text_color(p.text)
                        .child(mode_explanation(shown_mode(view), &view.state.settings)),
                )
                .children(sections),
        )
        .child(dialog_actions(
            None,
            None,
            [done_button(view, "webkit-limits-done")],
            &p,
        ))
        .into_any_element()
}

use super::*;

pub(super) fn rows(
    view: &SettingsWindowView,
    name: &str,
    detail: &PluginDetail,
    top: &mut Vec<AnyElement>,
) {
    let p = view.look.p;
    let entry = view
        .host
        .plugin_programs()
        .into_iter()
        .find(|e| e.plugin == name);
    let line = entry
        .as_ref()
        .map(programs_text)
        .unwrap_or_else(|| detail.programs.join(", "));
    let mut programs = row("plugin-programs", &p)
        .title(if detail.programs.len() == 1 {
            "Its command"
        } else {
            "Its commands"
        })
        .description(line);
    if entry.as_ref().is_some_and(PluginPrograms::can_relink) {
        programs = programs.child(
            PushButton::new("plugin-programs-again", "Try Again", &p).on_click(view.emit.click(
                Msg::Command(SharedString::from(format!(
                    "settings:relinkPrograms:{name}"
                ))),
            )),
        );
    }
    top.push(tagged("plugin-programs".into(), programs));
    if detail.official
        && name == CONTROL_PLUGIN
        && entry.as_ref().is_some_and(PluginPrograms::links_ardia)
    {
        let prompt = crate::i18n::t(
            "Use Ardia to read the title of example.com in a temporary tab, then close it.",
        );
        let copied = view
            .extras
            .copied
            .as_ref()
            .is_some_and(|(text, at)| text == prompt && motion_clock::since(*at) < COPIED_FOR);
        top.push(tagged(
            "plugin-agent-task".into(),
            row("plugin-agent-task", &p)
                .title(crate::i18n::t("Try in a new agent session"))
                .description(prompt)
                .child(
                    PushButton::new(
                        "plugin-agent-copy",
                        crate::i18n::t(if copied { "Copied" } else { "Copy Prompt" }),
                        &p,
                    )
                    .on_click(view.emit.click(cmd(format!("copy:{prompt}")))),
                ),
        ));
    }
}

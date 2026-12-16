use super::*;

pub fn origin_text(detail: &PluginDetail) -> Option<String> {
    if detail.ignores_user_folder {
        return Some(format!(
            "Official (the folder of the same name in {} is ignored)",
            detail.plugins_folder
        ));
    }
    detail.official.then(|| "Official".to_owned())
}

pub fn status_of(detail: &PluginDetail, describe: bool) -> String {
    let stopped = !detail.loads || (!detail.active && !detail.unsaved);
    if stopped && !detail.problems.is_empty() {
        return detail
            .problems
            .iter()
            .take(2)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("; ");
    }
    state_of(detail, describe)
}

pub fn page_status(detail: &PluginDetail) -> String {
    let state = state_of(detail, false);
    if state.is_empty() && detail.enabled && !detail.active && !detail.problems.is_empty() {
        crate::i18n::t("Not running. See Problems below.").to_owned()
    } else {
        state
    }
}

fn state_of(detail: &PluginDetail, describe: bool) -> String {
    if !detail.loads {
        return crate::i18n::t("This plugin can't load").to_owned();
    }
    if detail.unsaved && !detail.active {
        return UNSAVED.to_owned();
    }
    if detail.needs_review {
        return "Its plugin.json changed. Review it to turn it back on.".to_owned();
    }
    let running = if detail.active {
        detail.status.clone()
    } else {
        None
    };
    [describe.then(|| detail.description.clone()), running]
        .into_iter()
        .flatten()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

pub fn plugin_row_line(detail: &PluginDetail) -> String {
    joined(
        [
            origin_text(detail),
            detail.full_control.then(|| FULL_CONTROL_SUMMARY.to_owned()),
            Some(status_of(detail, true)),
        ]
        .into_iter()
        .flatten(),
    )
}

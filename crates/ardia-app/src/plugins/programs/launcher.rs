use std::path::PathBuf;

use super::{
    Bin, CURRENT, Cause, LinkedOne, Places, Program, Refusal, Seen, commit_link, os, pointer,
    refusal,
};

pub(super) const BROWSER: &str = ".browser-launcher";

pub(super) fn target(program: &Program, plugin: &str, places: &Places) -> PathBuf {
    places
        .plugin_store(plugin)
        .join(CURRENT)
        .join(&program.path)
}

pub(super) fn commit(
    bin: &Bin,
    program: &Program,
    plugin: &str,
    places: &Places,
    seen: &Seen,
) -> Result<LinkedOne, Refusal> {
    let link = |path: &std::path::Path| {
        commit_link(
            bin,
            &program.name,
            &places.bin_dir,
            &os::path_bytes(path),
            seen,
        )
    };
    if places.confined.is_none()
        && plugin == "cli"
        && let Some(launcher) = os::browser_launcher(&places.shadowable, &program.name)
    {
        let store = places.plugin_store(plugin);
        let path = store.join(BROWSER);
        let changed = std::fs::read_link(&path).ok().as_ref() != Some(&launcher);
        if changed
            && !launcher
                .to_str()
                .is_some_and(|value| pointer::swap(&store, BROWSER, value))
        {
            return Err(refusal(
                format!("{} couldn't be linked", path.display()),
                Cause::Io,
            ));
        }
        let done = link(&path)?;
        if changed || matches!(done, LinkedOne::Written(_)) {
            ardia_telemetry::counts::count("plugin_programs_left_to_ardia_launcher");
        }
        return Ok(done);
    }
    link(&target(program, plugin, places))
}

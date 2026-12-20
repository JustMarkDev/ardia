pub use ardia_state::control_scope::*;

#[cfg(test)]
mod tests {
    const KNOWN_PROCESS_WIDE: &[&str] = &[
        "app_icons/mod.rs PATHS",
        "bookmark_engine.rs READ",
        "control_events/regressions.rs NEXT",
        "control_ops/logpoints.rs NEXT_ID",
        "control_ops/logpoints.rs RETAINED_MAP_BYTES",
        "control_peer/linux.rs RUNNER_SCANS",
        "control_peer/macos.rs NULL_RELEASES",
        "control_scope.rs NEXT_SCOPE",
        "control_signals.rs APP_ACTIVE",
        "control_signals.rs ASLEEP",
        "control_workspace.rs LAST_USAGE_READ",
        "import.rs FOLDER_SAVES",
        "library_actions.rs DOWNLOAD_FLOWS",
        "link_sources.rs SENDERS",
        "meadow/mod.rs EVENTS",
        "os_secrets/secret_service.rs RETIRED_SERVICES",
        "plugins/official/tree.rs TREE_HASHES",
        "plugins/official.rs VERIFIED_STAMPS",
        "telemetry_events.rs TOOLBAR_SHOWN",
        "webkit/autofill.rs BOOK",
        "webkit/logins.rs BOOK",
        "webkit/media.rs BOOK",
        "webkit/notification_hub/macos.rs PENDING",
        "webkit/notifications.rs BOOK",
        "webkit/page_safety.rs HISTORY_HOOKS",
        "webkit/retiring.rs RETIRED",
        "webkit/site_answers.rs BOOK",
        "webkit/site_data.rs BOOK",
        "webkit/site_settings.rs BOOK",
    ];

    fn sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }

    fn process_wide_collections(root: &std::path::Path) -> Vec<String> {
        let webkit = root.join("../../ardia-webkit/src");
        let state = root.join("../../ardia-state/src");
        let mut files = vec![state.join("control_scope.rs")];
        sources(root, &mut files);
        sources(&webkit, &mut files);
        let mut found = Vec::new();
        for file in files {
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            let relative = if let Ok(path) = file.strip_prefix(&webkit) {
                std::path::Path::new("webkit").join(path)
            } else if let Ok(path) = file.strip_prefix(&state) {
                path.to_owned()
            } else {
                file.strip_prefix(root).unwrap().to_owned()
            };
            let relative = relative.to_string_lossy().replace('\\', "/");
            let control_file = relative.starts_with("control_")
                || relative == "ipc.rs"
                || relative.starts_with("ipc/");
            for line in text.lines() {
                let Some(rest) = ["pub(crate) static ", "pub static ", "static "]
                    .iter()
                    .find_map(|lead| line.strip_prefix(lead))
                else {
                    continue;
                };
                let Some((name, ty)) = rest.split_once(':') else {
                    continue;
                };
                let collection = [
                    "HashMap<",
                    "BTreeMap<",
                    "HashSet<",
                    "VecDeque<",
                    "Vec<",
                    "Book>",
                ]
                .iter()
                .any(|kind| ty.contains(kind));
                let immutable_lazy = ty.contains("LazyLock<")
                    && !ty.contains("Mutex<")
                    && !ty.contains("RwLock<")
                    && !ty.contains("RefCell<")
                    && !ty.contains("Cell<")
                    && !ty.contains("Atomic");
                let control_atomic = control_file && ty.contains("Atomic");
                if ((collection && !immutable_lazy) || control_atomic) && !ty.contains("PerScope<")
                {
                    found.push(format!("{relative} {}", name.trim()));
                }
            }
        }
        found.sort();
        found
    }

    #[test]
    fn process_wide_state_is_per_scope_or_belongs_to_the_coordinator() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let found = process_wide_collections(&root);
        let added: Vec<&String> = found
            .iter()
            .filter(|f| !KNOWN_PROCESS_WIDE.contains(&f.as_str()))
            .collect();
        assert!(
            added.is_empty(),
            "process-wide state is shared by every test in the binary, so parallel tests see each other's entries: {added:?}. Keep per-coordinator state in coordinator::Bridge and control state in control_scope::PerScope"
        );
        let gone: Vec<&&str> = KNOWN_PROCESS_WIDE
            .iter()
            .filter(|known| !found.iter().any(|f| f == *known))
            .collect();
        assert!(
            gone.is_empty(),
            "these are no longer process-wide, so take them off KNOWN_PROCESS_WIDE: {gone:?}"
        );
    }

    #[test]
    fn every_integration_test_that_serves_the_socket_enters_its_own_scope() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
        let mut files = Vec::new();
        sources(&root, &mut files);
        let mut unscoped: Vec<String> = files
            .iter()
            .filter(|file| {
                std::fs::read_to_string(file).is_ok_and(|text| {
                    text.contains("ControlServer::start")
                        && !text.contains("ControlScope::isolated()")
                })
            })
            .map(|file| file.display().to_string())
            .collect();
        unscoped.sort();
        assert!(
            unscoped.is_empty(),
            "a test that starts a ControlServer in the process-wide scope shares its sessions, event queues and teardown with every other such test in the binary: {unscoped:?}. Enter ControlScope::isolated() before building the coordinator and keep the guard until the server drops"
        );
    }

    #[test]
    fn every_test_that_answers_a_hook_question_holds_the_coordinator_clock() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        sources(&root, &mut files);
        let dispatcher = root.join("ipc.rs");
        let mut unheld: Vec<String> = files
            .iter()
            .filter(|file| **file != dispatcher)
            .filter(|file| {
                std::fs::read_to_string(file).is_ok_and(|text| {
                    text.contains("control_decide::answer(") && !text.contains("set_clock(")
                })
            })
            .map(|file| file.strip_prefix(&root).unwrap().display().to_string())
            .collect();
        unheld.sort();
        assert!(
            unheld.is_empty(),
            "these tests answer hook questions on the real clock, so a runner stall past the 250 ms decide deadline settles the question before the answer lands: {unheld:?}. Hold the coordinator clock with AppCoordinator::set_clock before the question is asked"
        );
    }
}

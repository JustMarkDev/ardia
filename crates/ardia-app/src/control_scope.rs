pub use ardia_state::control_scope::*;

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use regex::Regex;

    const KNOWN_PROCESS_WIDE: &[&str] = &[
        "app_icon_choice/desktop.rs PREPARED",
        "app_icon_choice/macos.rs APPEARANCE_CHANGES",
        "app_icon_choice/macos.rs DOCK_DRAWS",
        "app_icon_choice/macos.rs ICON_STYLE_CHANGES",
        "app_icon_choice/macos.rs LAUNCH_ICON",
        "app_icon_choice/macos.rs WATCHING",
        "app_icon_choice/mod.rs CURRENT_STATE",
        "app_icon_choice/mod.rs PREVIEWS",
        "app_icon_choice/mod.rs PREVIEWS_WARMING",
        "app_icon_choice/mod.rs REGISTERS_WITH_LAUNCH_SERVICES",
        "app_icon_choice/mod.rs SCRATCH_INSTANCE",
        "app_icon_theme.rs ACTIVE_THEME",
        "app_icon_theme.rs DOCK_ICON_RESTORED",
        "app_icons/mod.rs PATHS",
        "app_icons/mod.rs PIDS",
        "automation_rules.rs SLOTS",
        "automations.rs CONNECTING",
        "bookmark_engine.rs READ",
        "boot.rs LINUX_WAYLAND_LAUNCH",
        "boot.rs RESTORED_BACKUP_DAYS",
        "boot.rs WINDOWS_REALIGNED_TO_AUTO_HIDE_TABS",
        "boot/macos.rs SCHEDULED",
        "child_cpu/macos.rs KNOWN",
        "child_cpu/macos.rs KNOWN_GPU",
        "config_problems.rs NEXT_ID",
        "control_events/regressions.rs NEXT",
        "control_ops/air_traffic.rs COUNTER",
        "control_ops/logpoints.rs NEXT_ID",
        "control_ops/logpoints.rs RETAINED_MAP_BYTES",
        "control_peer/linux.rs RUNNER_SCANS",
        "control_peer/macos.rs NULL_RELEASES",
        "control_peer/tests/linux.rs SCANS",
        "control_scope.rs NEXT_SCOPE",
        "control_signals.rs APP_ACTIVE",
        "control_signals.rs ASLEEP",
        "control_workspace.rs LAST_USAGE_READ",
        "coordinator/quit.rs QUIT_ATTEMPTS",
        "extensions.rs BOOKS",
        "extensions.rs EXTENSIONS_KNOWN",
        "extensions.rs EXTENSIONS_LOAD_REPORTED",
        "extensions/staging/mod.rs STAGED_THIS_RUN",
        "handoff.rs NEXT",
        "hosted_input.rs CLAIMED_WINDOW_CYCLE",
        "import.rs FOLDER_SAVES",
        "ipc/unix/connection.rs CONNECTIONS",
        "ipc/unix/folder.rs STAGED",
        "ipc_pipe.rs CONNECTIONS",
        "ipc_wire.rs REQUESTS",
        "launch_journey.rs OVER",
        "launch_journey.rs WATCHING",
        "library_actions.rs DOWNLOAD_FLOWS",
        "link_activation/mac/stage_manager.rs STATE",
        "link_activation/mac/stage_manager.rs WATCHING",
        "link_sources.rs SENDERS",
        "links.rs NEXT_LAUNCH",
        "little_handoff.rs DEPARTURES",
        "little_handoff/macos.rs BACKGROUND",
        "meadow/mod.rs EVENTS",
        "middle_click_autoscroll.rs WARNED_UNKEPT",
        "mouse_gestures.rs ENABLED",
        "mouse_shortcuts/mod.rs HELD",
        "mouse_shortcuts/mod.rs PRESSES",
        "native_messaging/macos.rs RESYNC_QUEUED",
        "new_tab_links_routes.rs NEXT",
        "notifications_freedesktop.rs NEXT_ACTION",
        "notifications_freedesktop.rs NEXT_PORTAL_ID",
        "notifications_freedesktop.rs NEXT_WITHDRAWAL",
        "ntp_extras.rs NEXT_SUGGEST",
        "os_secrets/secret_service.rs RETIRED_SERVICES",
        "password_app_pairing.rs NEXT",
        "password_saving_tests.rs BENCHES",
        "plugins/official.rs VERIFIED_STAMPS",
        "plugins/official/tree.rs TREE_HASHES",
        "plugins/v3/event_journal.rs TMP_SEQ",
        "plugins/v3/host/mod.rs RUNTIMES",
        "plugins/v3/host/storage.rs TEMP_SEQ",
        "plugins/v3/pillars_shared.rs GENERATIONS",
        "power_up/macos.rs RENDERERS_MADE",
        "power_up/metal.rs EXITING",
        "race_lab/mod.rs REPLAYS",
        "race_lab/off_main.rs FAILS_LEFT",
        "race_lab/off_main.rs FAIL_TRIES",
        "race_lab/off_main.rs LATE_OPEN",
        "race_lab/off_main.rs LATE_STARTED",
        "race_lab/off_main.rs MOVED",
        "race_lab/off_main.rs QUEUE_DRAWN",
        "race_lab/off_main.rs QUEUE_MOST",
        "race_lab/off_main.rs QUEUE_NOW",
        "race_lab/off_main.rs QUEUE_OPEN",
        "scroll_bars/mod.rs THIN",
        "scroll_zoom.rs ENABLED",
        "scroll_zoom.rs USER_ZOOMS",
        "scroll_zoom/macos.rs TRACKPADS",
        "shutdown_watchdog.rs STATE",
        "sync_engine/actions/platform/linux_reauth.rs NEXT_CANCELLATION",
        "synthetic_input/macos/native_view.rs COMPLETED",
        "system_permissions/mod.rs TOLD_ABOUT_LOCATION",
        "system_permissions/mod.rs TOLD_ABOUT_NOTIFICATIONS",
        "system_probe/linux_login.rs LINUX_AUTOSTART_TEMP_SEQ",
        "system_probe/mod.rs SCRATCH_INSTANCE",
        "system_probe/tests.rs COLD_PROBES",
        "system_probe/tests.rs FIRST_PROBES",
        "system_probe/tests.rs PREWARM_PROBING",
        "system_probe/tests.rs RACE_PROBING",
        "system_probe/tests.rs RACE_VALUE",
        "system_probe/tests.rs REPROBE_RACE_ENTERED",
        "system_probe/tests.rs REPROBE_RACE_VALUE",
        "system_probe/tests.rs REPROBE_VALUE",
        "system_probe/tests.rs STALE_VALUE",
        "system_probe/tests.rs WARM_PROBES",
        "system_setup/background.rs PROBING",
        "system_state/linux/psi.rs PSI_LEVEL",
        "telemetry_events.rs LAUNCH_SENT",
        "telemetry_events.rs STARTED_AT",
        "telemetry_events.rs TOOLBAR_SHOWN",
        "theme_preset_counts.rs EDITED",
        "theme_preset_counts.rs RESET",
        "updater/mod.rs RETRIES_STOPPED",
        "webkit/autofill.rs BOOK",
        "webkit/downloads/macos.rs TICK_QUEUED",
        "webkit/logins.rs BOOK",
        "webkit/media.rs BOOK",
        "webkit/notification_hub/macos.rs PENDING",
        "webkit/notification_hub/macos.rs REGISTERED",
        "webkit/notifications.rs BOOK",
        "webkit/page/mod.rs DEFAULT_ZOOM",
        "webkit/page/mod.rs FRAUD_WARNINGS",
        "webkit/page/mod.rs NEXT_GENERATION",
        "webkit/page_events.rs MAP",
        "webkit/page_safety.rs HISTORY_HOOKS",
        "webkit/page_safety.rs JOBS",
        "webkit/passkeys.rs REQUESTING",
        "webkit/retiring.rs NEXT_OWNER",
        "webkit/retiring.rs RETIRED",
        "webkit/site_answers.rs BOOK",
        "webkit/site_data.rs BOOK",
        "webkit/site_data.rs BOOK",
        "webkit/site_gate.rs WATCHING",
        "webkit/site_settings.rs BOOK",
        "webkit/telemetry.rs ALLOWED",
        "window_occlusion.rs FOCUSES",
        "window_roles.rs HOOKED",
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

    fn type_definitions(
        files: &[(std::path::PathBuf, String)],
    ) -> Vec<HashMap<&str, Option<&str>>> {
        let alias =
            Regex::new(r"(?m)^\s*(?:pub(?:\([^)]+\))? )?type (\w+)(?:<[^=]*>)?\s*=\s*([^;]+);")
                .unwrap();
        let tuple = Regex::new(r"(?m)^\s*(?:pub(?:\([^)]+\))? )?struct (\w+)(\(.*\));").unwrap();
        let named = Regex::new(r"(?m)^\s*(?:pub(?:\([^)]+\))? )?(?:struct|enum|union|trait) (\w+)")
            .unwrap();
        files
            .iter()
            .map(|(_, text)| {
                let mut local = HashMap::new();
                for captures in named.captures_iter(text) {
                    let (_, [name]) = captures.extract();
                    local.insert(name, None);
                }
                for captures in alias.captures_iter(text).chain(tuple.captures_iter(text)) {
                    let (_, [name, body]) = captures.extract();
                    local.insert(name, Some(body));
                }
                local
            })
            .collect()
    }

    fn process_wide_collections(root: &std::path::Path) -> Vec<String> {
        let webkit = root.join("../../ardia-webkit/src");
        let state = root.join("../../ardia-state/src");
        let mut files = vec![state.join("control_scope.rs")];
        sources(root, &mut files);
        sources(&webkit, &mut files);
        files.sort();
        let files: Vec<_> = files
            .into_iter()
            .filter_map(|path| std::fs::read_to_string(&path).ok().map(|text| (path, text)))
            .collect();
        let definitions = type_definitions(&files);
        let shared: HashMap<_, _> = definitions
            .iter()
            .flatten()
            .filter_map(|(&name, &body)| body.map(|body| (name, body)))
            .collect();
        let declaration = Regex::new(r"^(?:pub(?:\([^)]+\))? )?static ([^:]+):(.*)$").unwrap();
        let mut found = Vec::new();
        for ((file, text), local) in files.iter().zip(definitions) {
            let relative = if let Ok(path) = file.strip_prefix(&webkit) {
                std::path::Path::new("webkit").join(path)
            } else if let Ok(path) = file.strip_prefix(&state) {
                path.to_owned()
            } else {
                file.strip_prefix(root).unwrap().to_owned()
            };
            let relative = relative.to_string_lossy().replace('\\', "/");
            let mut thread_local_depth: usize = 0;
            let mut lines = text.lines().map(str::trim_start);
            while let Some(line) = lines.next() {
                if thread_local_depth > 0
                    || line.starts_with("thread_local!")
                    || line.starts_with("std::thread_local!")
                {
                    thread_local_depth += line.matches('{').count();
                    thread_local_depth =
                        thread_local_depth.saturating_sub(line.matches('}').count());
                    continue;
                }
                let Some(captures) = declaration.captures(line) else {
                    continue;
                };
                let (_, [name, first]) = captures.extract();
                let mut declared = first.to_owned();
                while !declared.contains(['=', ';']) {
                    let Some(next) = lines.next() else {
                        break;
                    };
                    declared.push(' ');
                    declared.push_str(next);
                }
                if let Some(end) = declared.find(['=', ';']) {
                    declared.truncate(end);
                }
                let mut ty = declared.clone();
                for word in declared.split(|c: char| !c.is_alphanumeric() && c != '_') {
                    if let Some(body) = local
                        .get(word)
                        .copied()
                        .unwrap_or_else(|| shared.get(word).copied())
                    {
                        ty.push(' ');
                        ty.push_str(body);
                    }
                }
                let collection = [
                    "HashMap<",
                    "BTreeMap<",
                    "HashSet<",
                    "BTreeSet<",
                    "VecDeque<",
                    "Vec<",
                    "Book>",
                ]
                .iter()
                .any(|kind| ty.contains(kind));
                let atomic = ty.contains("Atomic");
                let immutable_lazy = (ty.contains("LazyLock<") || ty.contains("OnceLock<"))
                    && !ty.contains("Mutex<")
                    && !ty.contains("RwLock<")
                    && !ty.contains("RefCell<")
                    && !ty.contains("Cell<")
                    && !atomic;
                if ((collection && !immutable_lazy) || atomic) && !ty.contains("PerScope<") {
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
        let mut gone = KNOWN_PROCESS_WIDE.to_vec();
        let mut added = Vec::new();
        for entry in &found {
            if let Some(index) = gone.iter().position(|known| *known == entry) {
                gone.remove(index);
            } else {
                added.push(entry);
            }
        }
        assert!(
            added.is_empty(),
            "process-wide state is shared by every test in the binary, so parallel tests see each other's entries: {added:?}. Keep per-coordinator state in coordinator::Bridge and control state in control_scope::PerScope"
        );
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

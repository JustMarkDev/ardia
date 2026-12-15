use super::*;

pub const SIDECHAT: &str =
    include_str!("../../../../../extras/plugins/opencode-sidechat/plugin.json");

#[test]
fn the_reference_plugin_manifest_parses() {
    let manifest = parse(SIDECHAT).expect("the OpenCode Side Chat manifest is valid");
    assert_eq!(manifest.id, "opencode-sidechat");
    assert_eq!(manifest.docks.len(), 1);
    assert_eq!(manifest.docks[0].edge, DockEdge::Right);
    assert!(manifest.capabilities.process.is_some());
    assert!(manifest.capabilities.has(Capability::Tabs));
    assert!(!manifest.capabilities.has(Capability::WindowRoot));
    assert!(declares_v3(SIDECHAT));
}

#[test]
fn a_v2_manifest_is_not_v3() {
    assert!(!declares_v3(r#"{"manifest":2,"name":"notes"}"#));
    assert!(!declares_v3("not json"));
    assert!(parse(r#"{"manifest":2,"id":"x","name":"X","main":"a.ts"}"#).is_err());
}

#[test]
fn bad_fields_are_each_reported() {
    let problems = parse(
        r#"{"manifest":3,"id":"Bad Id","name":"","main":"../x.ts",
            "capabilities":{"warp":true,"process":3,"webview":["javascript:alert(1)"]},
            "contributes":{"docks":[{"id":"has space","title":"T","edge":"middle","view":"a.txt"}],
                           "slots":[{"slot":"window.root","mode":"replace","view":"root.tsx"}],
                           "shortcuts":[{"command":"go","keys":"j"}]}}"#,
    )
    .unwrap_err()
    .join("\n");
    for expected in [
        "id must be",
        "name must be",
        "main must be",
        "capabilities.warp",
        "capabilities.process",
        "capabilities.webview",
        "docks[0].id",
        "docks[0].edge",
        "docks[0].view",
        "shortcuts[0].keys",
        "window.root slot needs capabilities.windowRoot",
        "wrap and replace slots need capabilities.uiOverrides",
        "need capabilities.chrome",
    ] {
        assert!(problems.contains(expected), "{expected} in {problems}");
    }
}

#[test]
fn the_capability_hash_changes_when_access_grows() {
    let base =
        parse(r#"{"manifest":3,"id":"a","name":"A","main":"m.ts","capabilities":{"tabs":true}}"#)
            .unwrap();
    let more = parse(
        r#"{"manifest":3,"id":"a","name":"A","main":"m.ts","capabilities":{"tabs":true,"process":["git"]}}"#,
    )
    .unwrap();
    assert_ne!(base.capability_hash(), more.capability_hash());
    let reparsed =
        parse(r#"{"manifest":3,"id":"a","name":"A","main":"m.ts","capabilities":{"tabs":true}}"#)
            .unwrap();
    assert_eq!(base.capability_hash(), reparsed.capability_hash());
    assert_eq!(base.capability_hash().len(), 64);
}

#[test]
fn a_new_name_or_description_needs_a_fresh_review() {
    let shaped = |name: &str, description: &str| {
        parse(&format!(
            r#"{{"manifest":3,"id":"a","name":"{name}","description":"{description}","main":"m.ts","capabilities":{{"tabs":true}}}}"#
        ))
        .unwrap()
    };
    let approved = shaped("Notes", "Keeps notes");
    let renamed = shaped("Your Bank", "Keeps notes");
    let redescribed = shaped("Notes", "Official Ardia helper");
    assert_ne!(approved.capability_hash(), renamed.capability_hash());
    assert_ne!(approved.capability_hash(), redescribed.capability_hash());
    assert_ne!(
        shaped("ab", "c").capability_hash(),
        shaped("a", "bc").capability_hash(),
        "text moving between name and description still changes the hash"
    );
    let mut book = super::super::grants::GrantBook::in_memory();
    assert_eq!(
        book.set(
            &approved,
            ardia_ui::plugins::disclosure::AccessToggle::Enabled,
            true
        ),
        Ok(true)
    );
    for updated in [&renamed, &redescribed] {
        assert!(!super::super::grants::needs_review(updated, book.get("a")));
        assert!(super::super::grants::effective(updated, book.get("a").unwrap()).enabled);
    }
}

#[test]
fn shortcut_rebinds_and_contributes_changes_need_a_fresh_review() {
    let base = parse(
        r#"{"manifest":3,"id":"a","name":"A","main":"m.ts",
            "capabilities":{"shortcuts":true,"chrome":true},
            "contributes":{
                "docks":[{"id":"chat","title":"Chat","edge":"right","view":"p.tsx"}],
                "shortcuts":[{"command":"a.open","keys":"Cmd+Shift+P"}],
                "commands":[{"id":"a.open","title":"Open"}]
            }}"#,
    )
    .unwrap();
    let rebound = parse(
        r#"{"manifest":3,"id":"a","name":"A","main":"m.ts",
            "capabilities":{"shortcuts":true,"chrome":true},
            "contributes":{
                "docks":[{"id":"chat","title":"Chat","edge":"right","view":"p.tsx"}],
                "shortcuts":[{"command":"a.open","keys":"Cmd+Shift+L"}],
                "commands":[{"id":"a.open","title":"Open"}]
            }}"#,
    )
    .unwrap();
    let scoped = parse(
        r#"{"manifest":3,"id":"a","name":"A","main":"m.ts",
            "capabilities":{"shortcuts":true,"chrome":true},
            "contributes":{
                "docks":[{"id":"chat","title":"Chat","edge":"right","view":"p.tsx"}],
                "shortcuts":[{"command":"a.open","keys":"Cmd+Shift+P","when":"omnibox"}],
                "commands":[{"id":"a.open","title":"Open"}]
            }}"#,
    )
    .unwrap();
    let renamed_dock = parse(
        r#"{"manifest":3,"id":"a","name":"A","main":"m.ts",
            "capabilities":{"shortcuts":true,"chrome":true},
            "contributes":{
                "docks":[{"id":"chat","title":"Settings","edge":"right","view":"p.tsx"}],
                "shortcuts":[{"command":"a.open","keys":"Cmd+Shift+P"}],
                "commands":[{"id":"a.open","title":"Open"}]
            }}"#,
    )
    .unwrap();
    let renamed_command = parse(
        r#"{"manifest":3,"id":"a","name":"A","main":"m.ts",
            "capabilities":{"shortcuts":true,"chrome":true},
            "contributes":{
                "docks":[{"id":"chat","title":"Chat","edge":"right","view":"p.tsx"}],
                "shortcuts":[{"command":"a.open","keys":"Cmd+Shift+P"}],
                "commands":[{"id":"a.open","title":"Sign In"}]
            }}"#,
    )
    .unwrap();
    for changed in [&rebound, &scoped, &renamed_dock, &renamed_command] {
        assert_ne!(base.capability_hash(), changed.capability_hash());
    }
}

#[test]
fn entry_paths_stay_inside_the_plugin() {
    for good in ["main.ts", "src/panel.tsx", "dist/index.js"] {
        assert!(valid_entry(good), "{good}");
    }
    for bad in [
        "",
        "/abs.ts",
        "../up.ts",
        "a/../b.ts",
        "x.txt",
        "~/x.ts",
        "a\\b.ts",
        "c:x.ts",
    ] {
        assert!(!valid_entry(bad), "{bad}");
    }
}

#[test]
fn api_version_defaults_to_current_and_rejects_unsupported_versions() {
    let defaulted = parse(r#"{"manifest":3,"id":"a","name":"A","main":"m.ts"}"#).unwrap();
    assert_eq!(defaulted.api_version, HOST_API_VERSION);
    let explicit =
        parse(r#"{"manifest":3,"apiVersion":1,"id":"a","name":"A","main":"m.ts"}"#).unwrap();
    assert_eq!(explicit.api_version, HOST_API_VERSION);
    let unsupported =
        parse(r#"{"manifest":3,"apiVersion":2,"id":"a","name":"A","main":"m.ts"}"#).unwrap_err();
    assert!(
        unsupported
            .iter()
            .any(|problem| problem.contains("apiVersion")),
        "{unsupported:?}"
    );
}

#[test]
fn a_slot_entry_must_name_its_slot_and_appends_by_default() {
    let manifest = parse(
        r#"{"manifest":3,"id":"footer-note","name":"Footer Note","capabilities":{"chrome":true},
            "contributes":{"slots":[{"slot":"sidebar.footer","view":"src/footer.tsx"}]}}"#,
    )
    .expect("a sidebar.footer slot is valid");
    assert_eq!(manifest.slots.len(), 1);
    assert_eq!(manifest.slots[0].slot, SlotId::SidebarFooter);
    assert_eq!(manifest.slots[0].mode, Composition::Append);
    let problems = parse(
        r#"{"manifest":3,"id":"footer-note","name":"Footer Note","capabilities":{"chrome":true},
            "contributes":{"slots":[{"view":"src/footer.tsx"}]}}"#,
    )
    .unwrap_err()
    .join("\n");
    assert!(
        problems.contains("contributes.slots[0].slot must name a chrome slot like sidebar.footer"),
        "{problems}"
    );
}

#[test]
fn keyed_slots_validate_the_surface_and_participate_in_approval() {
    let source = r#"{"manifest":3,"id":"group-note","name":"Group Note","capabilities":{"chrome":true},"contributes":{"slots":[{"slot":"sidebar.groupRow","key":"group-a","view":"src/group.tsx"}]}}"#;
    let manifest = parse(source).expect("group id");
    assert_eq!(manifest.slots[0].key.as_deref(), Some("group-a"));
    assert_ne!(
        manifest.capability_hash(),
        parse(&source.replace("group-a", "group-b"))
            .unwrap()
            .capability_hash()
    );
    assert!(
        parse(&source.replace("sidebar.groupRow", "window.root"))
            .unwrap_err()
            .join(" ")
            .contains(".key requires")
    );
    assert!(parse(&source.replace("group-a", "")).is_err());
    assert!(parse(&source.replace("group-a", &"x".repeat(257))).is_err());
}

#[test]
fn internal_pages_require_a_specific_owned_replacement() {
    let source = r#"{"manifest":3,"id":"reader","name":"Reader","capabilities":{"chrome":true,"uiOverrides":true},"contributes":{"slots":[{"slot":"page.root","mode":"replace","key":"reader/home","view":"page.tsx"}]}}"#;
    parse(source).unwrap();
    for other in ["another/home", "reader/..", "reader/home/path", ""] {
        assert!(parse(&source.replace("reader/home", other)).is_err());
    }
    assert!(parse(&source.replace("replace", "wrap")).is_err());
}

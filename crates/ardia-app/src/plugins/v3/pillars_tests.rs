use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::bridge_shim::{self, BridgeConfig};
use super::contributions::SCRIPTS_NAME;
use super::extensions::{self, Wanted};
use super::fake_engine::{FakeEngine, fake_id};
use super::scripts::{ScriptSet, parse_script, parse_style};
use super::staging::{self, Journal, Owned};
use super::style_shim;
use super::themes::{PluginThemes, Themes, parse_override, site_matches, web_host};
use super::url_match::compile;

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn plugin_with_extension(root: &Path) {
    write(
        &root.join("ext/manifest.json"),
        r#"{"manifest_version":3,"name":"X","version":"1","background":{"service_worker":"bg.js"},"content_scripts":[{"matches":["https://example.com/*"],"js":["c.js"]},{"matches":["https://example.com/*"],"js":["m.js"],"world":"MAIN"}]}"#,
    );
    write(&root.join("ext/bg.js"), "1");
    write(&root.join("ext/c.js"), "2");
    write(&root.join("ext/m.js"), "3");
}

#[test]
fn staging_refuses_links_and_traversal_and_copies_a_tidy_tree() {
    let plugin = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    plugin_with_extension(plugin.path());
    write(&plugin.path().join("ext/.hidden"), "skip");
    let target = staging::staged_dir(data.path(), "p", "companion").unwrap();
    staging::stage(plugin.path(), "ext", &target).expect("a plain folder stages");
    assert!(target.join("manifest.json").is_file());
    assert!(!target.join(".hidden").exists());
    assert!(staging::stage(plugin.path(), "../ext", &target).is_err());
    assert!(staging::stage(plugin.path(), "/etc", &target).is_err());
    assert!(staging::staged_dir(data.path(), "Bad Id", "x").is_none());
    assert!(staging::staged_dir(data.path(), "p", "../x").is_none());
    #[cfg(unix)]
    {
        let outside = tempfile::tempdir().unwrap();
        write(&outside.path().join("secret.txt"), "nope");
        std::os::unix::fs::symlink(outside.path(), plugin.path().join("linked")).unwrap();
        assert!(staging::stage(plugin.path(), "linked", &target).is_err());
        std::os::unix::fs::symlink(
            outside.path().join("secret.txt"),
            plugin.path().join("ext/leak.txt"),
        )
        .unwrap();
        assert!(staging::stage(plugin.path(), "ext", &target).is_err());
        assert!(
            target.join("manifest.json").is_file(),
            "a refused restage keeps the last good copy"
        );
    }
}

fn wanted(data: &Path, plugin: &Path, id: &str, name: &str) -> Wanted {
    let target = staging::staged_dir(data, id, name).unwrap();
    staging::stage(plugin, "ext", &target).unwrap();
    Wanted {
        name: name.to_owned(),
        digest: staging::digest(&target),
        path: target,
        crx: false,
    }
}

#[test]
fn the_journal_installs_in_every_profile_and_removes_only_what_the_plugin_owns() {
    let plugin = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    plugin_with_extension(plugin.path());
    let engine = FakeEngine::with_profiles(&["Default", "Profile 1"]);
    let users = fake_id("the user's own extension");
    engine.installed.lock().insert(
        "Default".into(),
        vec![(users.clone(), "/Users/me/ext".into())],
    );
    let journal = Mutex::new(Journal::load(data.path()));
    let want = vec![wanted(data.path(), plugin.path(), "p", "companion")];
    let synced = extensions::sync(
        engine.as_ref(),
        &journal,
        data.path(),
        "p",
        &want,
        &BTreeSet::new(),
    );
    assert!(synced.problems.is_empty(), "{:?}", synced.problems);
    assert_eq!(synced.installed.len(), 2);
    assert_eq!(engine.total(), 3);
    assert_eq!(
        Journal::load(data.path()).of("p").len(),
        2,
        "the journal persists"
    );

    let again = extensions::sync(
        engine.as_ref(),
        &journal,
        data.path(),
        "p",
        &want,
        &BTreeSet::new(),
    );
    assert!(
        again.installed.is_empty() && again.reloaded.is_empty(),
        "an unchanged copy isn't touched"
    );

    engine.profiles.lock().push("Profile 2".into());
    let grown = extensions::sync(
        engine.as_ref(),
        &journal,
        data.path(),
        "p",
        &want,
        &BTreeSet::new(),
    );
    assert_eq!(
        grown.installed.len(),
        1,
        "a new profile gets the extension too"
    );

    write(&plugin.path().join("ext/bg.js"), "changed");
    let changed = vec![wanted(data.path(), plugin.path(), "p", "companion")];
    let reloaded = extensions::sync(
        engine.as_ref(),
        &journal,
        data.path(),
        "p",
        &changed,
        &BTreeSet::new(),
    );
    assert_eq!(
        reloaded.reloaded.len(),
        3,
        "a changed copy reloads everywhere"
    );

    let removed = extensions::remove_all(engine.as_ref(), &journal, data.path(), "p");
    assert!(removed.problems.is_empty(), "{:?}", removed.problems);
    assert_eq!(
        engine.ids("Default"),
        vec![users],
        "the user's extension stays"
    );
    assert_eq!(engine.total(), 1);
    assert!(journal.lock().of("p").is_empty());
    assert!(!staging::plugin_dir(data.path(), "p").unwrap().exists());
    assert_eq!(
        engine
            .calls
            .lock()
            .iter()
            .filter(|(_, service)| service == extensions::UNINSTALL)
            .count(),
        3
    );
}

#[test]
fn orphans_are_uninstalled_at_startup_but_unloaded_profiles_keep_their_records() {
    let data = tempfile::tempdir().unwrap();
    let engine = FakeEngine::with_profiles(&["Default"]);
    let orphan = fake_id("orphan");
    let staged = staging::staged_dir(data.path(), "old", "companion").unwrap();
    engine.installed.lock().insert(
        "Default".into(),
        vec![(orphan.clone(), staged.display().to_string())],
    );
    let journal = Mutex::new(Journal::load(data.path()));
    for (profile, id) in [("Default", orphan), ("Gone", fake_id("gone"))] {
        journal
            .lock()
            .record(Owned {
                plugin: "old".into(),
                name: "companion".into(),
                profile: profile.into(),
                id,
                digest: String::new(),
                crx: false,
            })
            .unwrap();
    }
    std::fs::create_dir_all(staging::plugin_dir(data.path(), "stray").unwrap()).unwrap();
    let done =
        extensions::reconcile_orphans(engine.as_ref(), &journal, data.path(), &BTreeSet::new());
    assert_eq!(engine.total(), 0, "the orphan is uninstalled");
    assert_eq!(done.problems.len(), 1, "the unloaded profile is reported");
    assert_eq!(journal.lock().of("old").len(), 1, "and kept for later");
    assert!(!staging::plugin_dir(data.path(), "stray").unwrap().exists());
    let empty = FakeEngine::with_profiles(&[]);
    let skipped =
        extensions::reconcile_orphans(empty.as_ref(), &journal, data.path(), &BTreeSet::new());
    assert_eq!(
        skipped.problems,
        vec!["no profile is loaded yet".to_owned()]
    );
    assert_eq!(journal.lock().of("old").len(), 1);
}

fn config() -> BridgeConfig {
    BridgeConfig {
        port: 4242,
        token: "a".repeat(64),
        plugin_id: "p".into(),
    }
}

#[test]
fn the_synthesized_extension_covers_worlds_timing_frames_and_live_style_updates() {
    let declared = vec!["https://example.com/*".to_owned()];
    let mut set = ScriptSet::default();
    let script = parse_script(
        &json!({ "id": "main", "matches": ["https://example.com/*"], "code": "window.x = 1", "runAt": "document_start", "world": "MAIN", "allFrames": true }),
        Some(declared.as_slice()),
        "fallback".into(),
    )
    .unwrap();
    set.put_script(script).unwrap();
    let style = parse_style(
        &json!({ "matches": ["https://example.com/*"], "css": "body{color:red}" }),
        Some(declared.as_slice()),
        "look".into(),
    )
    .unwrap();
    set.put_style(style).unwrap();
    let files: BTreeMap<String, String> = set
        .synthesize("p", "Sink", Some(&config()))
        .into_iter()
        .collect();
    assert!(
        files
            .keys()
            .all(|path| { path.split('/').all(|part| !part.starts_with('_')) })
    );
    let manifest: Value = serde_json::from_str(&files["manifest.json"]).unwrap();
    let entries = manifest["content_scripts"].as_array().unwrap();
    assert_eq!(
        entries[0]["js"],
        json!([style_shim::STYLE_FILE, "css/look.js"])
    );
    assert!(
        entries[0].get("css").is_none(),
        "no static css is left behind"
    );
    assert_eq!(
        entries[0]["run_at"], "document_start",
        "styles land before first paint"
    );
    assert_eq!(entries[1]["world"], "MAIN");
    assert_eq!(entries[1]["all_frames"], true);
    assert_eq!(
        entries[1]["js"],
        json!(["js/main/0.js"]),
        "a main-world script gets no bridge"
    );
    assert_eq!(entries.len(), 2, "and no relay");
    assert_eq!(
        manifest["background"]["service_worker"],
        bridge_shim::WORKER_FILE
    );
    assert!(files[bridge_shim::WORKER_FILE].contains("/ardia_bridge/background.js"));
    assert!(files[bridge_shim::WORKER_FILE].contains("/ardia_bridge/styles.js"));
    assert_eq!(
        manifest["permissions"],
        json!(["scripting", "webNavigation"])
    );
    assert_eq!(
        manifest["host_permissions"],
        json!(["https://example.com/*"])
    );
    let secret = "a".repeat(64);
    assert!(files[bridge_shim::BACKGROUND_FILE].contains(&secret));
    for page_side in [
        bridge_shim::CONTENT_FILE,
        style_shim::STYLE_FILE,
        "css/look.js",
        "js/main/0.js",
    ] {
        assert!(
            !files[page_side].contains(&secret),
            "{page_side} never holds the bridge secret"
        );
    }
    set.update_style("look", "body{color:blue}".into()).unwrap();
    let files: BTreeMap<String, String> = set.synthesize("p", "Sink", None).into_iter().collect();
    assert!(files["css/look.js"].contains("body{color:blue}"));
    assert!(!files.contains_key(bridge_shim::BACKGROUND_FILE));
    assert_eq!(
        serde_json::from_str::<Value>(&files["manifest.json"]).unwrap()["background"]["service_worker"],
        style_shim::STYLE_WORKER_FILE
    );
    assert!(set.update_style("missing", String::new()).is_err());
    assert!(set.remove_style("look") && !set.remove_style("look"));
    let webkit = set.webkit("plugin:p", Some("p"));
    assert_eq!(webkit.len(), 1, "a main-world script gets no WebKit bridge");
    assert!(webkit[0].main_world && webkit[0].at_start && webkit[0].all_frames);
}

#[test]
fn runtime_scripts_stay_on_web_sites_the_plugin_listed() {
    let declared = vec!["https://example.com/*".to_owned()];
    for scheme in [
        "file:///*",
        "chrome://settings/*",
        "chrome-untrusted://x/*",
        "devtools://d/*",
        "ardia://settings/*",
        "<all_urls>",
    ] {
        let spec = json!({ "matches": [scheme], "code": "1" });
        assert!(parse_script(&spec, None, "x".into()).is_err(), "{scheme}");
        assert!(
            parse_style(
                &json!({ "matches": [scheme], "css": "" }),
                Some(&[][..]),
                "x".into()
            )
            .is_err(),
            "{scheme}"
        );
    }
    let elsewhere = json!({ "matches": ["https://bank.example/*"], "code": "1" });
    assert!(parse_script(&elsewhere, Some(declared.as_slice()), "x".into()).is_err());
    assert!(
        parse_script(&elsewhere, Some(&[][..]), "x".into()).is_ok(),
        "an open-ended grant takes any web site"
    );
    assert!(
        parse_script(&elsewhere, None, "x".into()).is_err(),
        "no grant takes nothing"
    );
    assert_eq!(
        compile("https://*.example.com/a/*").unwrap()["path"],
        json!(["/a/", ""])
    );
    assert_eq!(compile("*://*/*").unwrap()["anyHost"], true);
    assert!(compile("file:///*").is_none());
}

#[test]
fn bundled_extensions_get_the_bridge_without_exposing_its_secret() {
    let dir = tempfile::tempdir().unwrap();
    plugin_with_extension(dir.path());
    let ext = dir.path().join("ext");
    bridge_shim::inject(&ext, &config(), "companion").unwrap();
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(ext.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(
        manifest["background"]["service_worker"],
        bridge_shim::WORKER_BESIDE
    );
    let worker = std::fs::read_to_string(ext.join(bridge_shim::WORKER_BESIDE)).unwrap();
    assert!(worker.contains("/ardia_bridge/background.js") && worker.contains("/bg.js"));
    let scripts = manifest["content_scripts"].as_array().unwrap();
    assert_eq!(scripts[0]["js"][0], bridge_shim::CONTENT_FILE);
    assert_eq!(scripts[1]["js"], json!(["m.js"]));
    assert_eq!(scripts.len(), 2);
    assert!(
        !std::fs::read_to_string(ext.join(bridge_shim::CONTENT_FILE))
            .unwrap()
            .contains(&"a".repeat(64))
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(ext.join(bridge_shim::BACKGROUND_FILE))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "the secret file is private");
    }
    let mut exposing = serde_json::from_str::<serde_json::Map<String, Value>>(
        r#"{"manifest_version":3,"web_accessible_resources":[{"resources":["*"],"matches":["<all_urls>"]}]}"#,
    )
    .unwrap();
    assert!(bridge_shim::patch_manifest(&mut exposing, "p", "companion").is_err());
    let mut v2 =
        serde_json::from_str::<serde_json::Map<String, Value>>(r#"{"manifest_version":2}"#)
            .unwrap();
    assert!(bridge_shim::patch_manifest(&mut v2, "p", "companion").is_err());
    assert!(bridge_shim::glob_matches(
        "ardia_bridge/*",
        "ardia_bridge/background.js"
    ));
    assert!(!bridge_shim::glob_matches(
        "images/*",
        "ardia_bridge/background.js"
    ));
}

#[test]
fn themes_apply_live_follow_the_site_and_revert_completely() {
    let applied: Arc<Mutex<Vec<bool>>> = Arc::default();
    let seen = Arc::clone(&applied);
    let themes = Themes::new(Arc::new(
        move |overlay: Option<ardia_theme::plugin_overlay::Overlay>| {
            seen.lock().push(overlay.is_some())
        },
    ));
    let accent = parse_override(&json!({ "tokens": { "accent": "#ff6b35", "radius": 10 }, "glass": { "intensity": 0.5, "tint": "#ff000020" } })).unwrap();
    assert!(accent.roles.dark.iter().any(|(name, _)| name == "mark"));
    assert!(
        accent
            .roles
            .light
            .iter()
            .any(|(name, _)| name == "popoverFill")
    );
    assert!(
        accent
            .radii
            .dark
            .iter()
            .any(|(name, radius)| name == "control" && *radius <= 12.0)
    );
    let github =
        parse_override(&json!({ "mode": "dark", "tokens": { "surface": "#0d1117" } })).unwrap();
    assert!(github.roles.light.is_empty());
    for bad in [
        json!({ "tokens": { "accent": "red" } }),
        json!({ "tokens": { "nope": "#fff" } }),
        json!({ "glass": { "intensity": 3 } }),
        json!({ "mode": "dusk" }),
        json!({ "extra": 1 }),
    ] {
        assert!(parse_override(&bad).is_err(), "{bad}");
    }
    assert!(themes.set_base("p", None, "sink", Some(accent.clone())));
    assert!(
        themes
            .set_site("p", None, "github.com", "github", Some(github.clone()))
            .is_ok()
    );
    assert!(
        themes
            .set_site("p", None, "not a site", "x", Some(github.clone()))
            .is_err()
    );
    assert_eq!(themes.applied().unwrap().roles, accent.roles);
    assert!(themes.set_host(Some("github.com".into())));
    let mut layered = ardia_theme::plugin_overlay::Overlay::default();
    layered.layer(&accent.for_mode(true));
    layered.layer(&github.for_mode(true));
    assert_eq!(themes.applied().unwrap().roles, layered.roles);
    assert!(themes.set_host(Some("docs.github.com".into())));
    assert_eq!(themes.applied().unwrap().roles, accent.roles);
    assert!(themes.set_base("q", None, "other", Some(github)));
    assert!(themes.clear("p"));
    assert!(themes.clear("q"));
    assert!(themes.applied().is_none(), "every override is gone");
    assert_eq!(applied.lock().last(), Some(&false));
    assert!(
        site_matches("*.example.com", "a.example.com")
            && site_matches("*.example.com", "example.com")
    );
    assert!(
        site_matches("github.com", "www.github.com")
            && !site_matches("github.com", "evilgithub.com")
    );
    assert_eq!(web_host("https://GitHub.com/x"), Some("github.com".into()));
    assert_eq!(web_host("file:///etc"), None);
    let none = PluginThemes::from_contributions(&[]);
    assert!(none.is_empty());
}

#[test]
fn the_journal_drops_invalid_records_and_writes_atomically() {
    let data = tempfile::tempdir().unwrap();
    let file = staging::root(data.path()).join(staging::JOURNAL_FILE);
    write(
        &file,
        &json!({ "version": 1, "owned": [
        { "plugin": "ok", "name": "companion", "profile": "Default", "id": fake_id("a") },
        { "plugin": "Bad Id", "name": "x", "profile": "Default", "id": fake_id("b") },
        { "plugin": "ok", "name": "x", "profile": "Default", "id": "not-an-id" },
        { "plugin": "ok", "name": SCRIPTS_NAME, "profile": "Default", "id": fake_id("c") },
    ] })
        .to_string(),
    );
    let journal = Journal::load(data.path());
    assert_eq!(journal.all().len(), 2);
    journal.save().unwrap();
    assert!(!file.with_file_name("journal.json.staging").exists());
}

#[test]
fn a_radius_only_applies_in_the_mode_its_theme_names() {
    let applied: Arc<Mutex<Vec<Option<ardia_theme::plugin_overlay::Overlay>>>> = Arc::default();
    let seen = Arc::clone(&applied);
    let themes = Themes::new(Arc::new(move |overlay| seen.lock().push(overlay)));
    let dark_only = parse_override(&json!({ "mode": "dark", "tokens": { "radius": 3 } })).unwrap();
    assert!(dark_only.radii.light.is_empty() && !dark_only.radii.dark.is_empty());
    assert!(themes.set_base("p", None, "dark", Some(dark_only)));
    assert!(
        themes
            .applied()
            .unwrap()
            .radii
            .iter()
            .any(|(_, radius)| *radius == 3.0)
    );
    assert!(themes.set_dark(false));
    assert!(themes.applied().is_none(), "nothing leaks into light mode");
    assert!(!themes.set_dark(false));
    let any = parse_override(&json!({ "tokens": { "radius": 5 } })).unwrap();
    assert!(themes.set_base("q", None, "any", Some(any)));
    assert!(
        themes
            .applied()
            .unwrap()
            .radii
            .iter()
            .all(|(_, radius)| *radius <= 5.0)
    );
    themes.set_dark(true);
    assert!(!themes.set_dark(true), "the same mode changes nothing");
    assert!(
        themes
            .applied()
            .unwrap()
            .radii
            .iter()
            .any(|(_, radius)| *radius == 5.0)
    );
}

#[test]
fn a_stopped_generation_never_puts_its_theme_back() {
    use super::themes::{PluginThemes, Themes, parse_override};
    let themes = Themes::new(Arc::new(|_| {}));
    let look =
        parse_override(&json!({ "mode": "dark", "tokens": { "surface": "#0d1117" } })).unwrap();
    themes.open("p", 1);
    assert!(themes.set_base("p", Some(1), "look", Some(look.clone())));
    assert!(themes.clear("p"), "disabling clears the theme");
    assert!(!themes.set_base("p", Some(1), "look", Some(look.clone())));
    assert_eq!(
        themes.set_site("p", Some(1), "github.com", "gh", Some(look.clone())),
        Ok(false)
    );
    assert!(!themes.replace("p", Some(1), PluginThemes::default()));
    assert!(
        themes.applied().is_none(),
        "the stopped plugin's call lands late"
    );

    themes.open("p", 2);
    assert!(!themes.set_base("p", Some(1), "look", Some(look.clone())));
    assert!(
        themes.applied().is_none(),
        "a reloaded plugin's old generation is shut out"
    );
    assert!(themes.set_base("p", Some(2), "look", Some(look)));
    assert!(themes.applied().is_some());
}

#[test]
fn style_only_themes_follow_the_mode_and_validate_at_the_plugin_boundary() {
    let spec = json!({
        "mode":"dark", "metrics":{"rowGap":5}, "type":{"sizes":{"body":14}},
        "motion":{"responseScale":0.8}, "spacingScale":1.1
    });
    let mut declaration = spec.clone();
    declaration["id"] = json!("density");
    declaration["name"] = json!("Density");
    let text = json!({
        "manifest":3, "id":"density", "name":"Density", "version":"1.0.0",
        "capabilities":{"theme":true,"uiOverrides":true},
        "contributes":{"themes":[declaration]}
    })
    .to_string();
    let manifest = super::manifest::parse(&text).unwrap();
    let overrides = PluginThemes::from_contributions(&manifest.contributions.themes);
    let themes = Themes::new(Arc::new(|_| {}));
    assert!(themes.replace("density", None, overrides));
    assert_eq!(
        themes.applied(),
        Some(parse_override(&spec).unwrap().for_mode(true))
    );
    assert!(themes.set_dark(false));
    assert!(themes.applied().is_none());
    assert!(themes.set_dark(true));
    assert!(themes.clear("density"));
    assert!(themes.applied().is_none());
    for invalid in [
        json!({"spacingScale":0}),
        json!({"motion":{"responseScale":0}}),
        json!({"motion":{"dampingScale":10}}),
        json!({"motion":{"unknown":1}}),
        json!({"metrics":{"rowHeight":300}}),
        json!({"layout":{"hide":["unknown"]}}),
    ] {
        assert!(parse_override(&invalid).is_err(), "{invalid}");
    }
}

#[test]
fn literal_site_themes_beat_wildcards_in_either_order() {
    let exact = parse_override(&json!({"spacingScale":1.1})).unwrap();
    let wildcard = parse_override(&json!({"spacingScale":0.8})).unwrap();
    let mut themes = PluginThemes::default();
    themes
        .sites
        .push(("example.org".into(), "site".into(), exact.clone()));
    themes
        .sites
        .push(("*.example.org".into(), "all".into(), wildcard.clone()));
    for _ in 0..2 {
        assert_eq!(themes.for_host(Some("example.org"), true), vec![&exact]);
        assert_eq!(
            themes.for_host(Some("docs.example.org"), true),
            vec![&wildcard]
        );
        themes.sites.reverse();
    }
}

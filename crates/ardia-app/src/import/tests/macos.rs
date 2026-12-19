use crate::import::detect_browsers_with;
use ardia_ui::host_data::ImportSidebar;

#[test]
fn discovery_lists_every_browser_the_old_importer_did() {
    let home = crate::import_readers::fixture("home");
    let found = detect_browsers_with(&home, &|bundles| {
        bundles.contains(&"company.thebrowser.dia")
    });
    let ids: Vec<&str> = found.iter().map(|b| b.id.as_str()).collect();
    for id in [
        "chrome",
        "arc",
        "dia",
        "brave",
        "braveBeta",
        "helium",
        "aside",
        "opera",
    ] {
        assert!(ids.contains(&id), "{id} in {ids:?}");
    }
    for id in ["firefox", "zen"] {
        assert!(ids.contains(&id), "{id} in {ids:?}");
    }
    let beta = found.iter().find(|b| b.id == "braveBeta").unwrap();
    assert_eq!(beta.name, "Brave Beta");
    assert_eq!(beta.keychain_service.as_deref(), Some("Brave Safe Storage"));
    assert_eq!(
        beta.profiles
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>(),
        vec!["Default", "Profile 1"]
    );
    assert!(!beta.profiles[0].tabs_need_key);
    assert!(beta.profiles[1].tabs_need_key);
    assert!(beta.profiles[0].kinds.contains(&"tabs".to_owned()));
    let dia = found.iter().find(|b| b.id == "dia").unwrap();
    assert!(dia.asks_app_for_tabs);
    assert!(
        dia.profiles
            .iter()
            .all(|p| p.kinds.contains(&"pinnedTabs".to_owned()))
    );
    assert!(
        !found
            .iter()
            .find(|b| b.id == "chrome")
            .unwrap()
            .asks_app_for_tabs
    );
    let arc = found.iter().find(|b| b.id == "arc").unwrap();
    assert_eq!(arc.sidebar, ImportSidebar::Arc);
    {
        assert!(arc.profiles.iter().any(|p| !p.spaces.is_empty()));
        let zen = found.iter().find(|b| b.id == "zen").unwrap();
        assert!(!zen.needs_keychain);
        assert_eq!(
            zen.profiles
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>(),
            vec![
                "Default (release)",
                "Legacy",
                "Recovered",
                "Plain",
                "Containers",
                "Places"
            ]
        );
        assert_eq!(
            zen.profiles[0]
                .spaces
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Work", "Space 2"]
        );
    }
    let opera = found.iter().find(|b| b.id == "opera").unwrap();
    assert_eq!(opera.profiles[0].id, ".");
}

#[test]
fn dia_profiles_with_a_sidebar_file_need_the_key_and_arc_offers_its_extras() {
    let home = crate::import_readers::fixture("home");
    let found = detect_browsers_with(&home, &|_| false);
    let dia = found.iter().find(|b| b.id == "dia").unwrap();
    let default = dia.profiles.iter().find(|p| p.id == "Default").unwrap();
    assert!(default.dia_sidebar && default.tabs_need_key);
    assert!(default.kinds.contains(&"favorites".to_owned()));
    let second = dia.profiles.iter().find(|p| p.id == "Profile 2").unwrap();
    assert!(!second.dia_sidebar);
    let arc = found.iter().find(|b| b.id == "arc").unwrap();
    let personal = arc.profiles.iter().find(|p| p.id == "Default").unwrap();
    assert!(personal.kinds.contains(&"linkRules".to_owned()));
    assert!(personal.kinds.contains(&"archive".to_owned()));
}

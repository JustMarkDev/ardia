use crate::plugins::legacy_install::{
    Adoption,
    tests::{install_cli, link_old_launcher, old_home},
};
use crate::plugins::programs::{CURRENT, link_target, tests::scratch};
use std::os::unix::fs::symlink;
use std::path::PathBuf;

#[test]
fn the_old_install_is_taken_over_and_left_to_ardias_own_launcher_in_a_system_folder() {
    use crate::plugins::programs::tests::launcher_fixtures::runtime;
    let _started = crate::telemetry::test_client::start(true);
    let mut s = scratch();
    s.places.confined = None;
    let launch = runtime(&s.root.join("usr"));
    std::fs::create_dir_all(s.root.join("system")).unwrap();
    symlink(&launch, s.root.join("system/ardia")).unwrap();
    let entry = old_home(&s.root, &["0.2.50"], Some("0.2.50"));
    link_old_launcher(&s, &entry);
    let linked = install_cli(&s, &entry);
    assert!(linked.refused.is_empty(), "{:?}", linked.refused);
    assert_eq!(linked.linked, vec!["ardia".to_owned()]);
    assert_eq!(linked.adoption, Adoption::Adopted);
    assert_eq!(
        link_target(&entry.folder().join("current")).map(PathBuf::from),
        Some(s.places.plugin_store("cli").join(CURRENT))
    );
    assert!(!entry.folder().join("0.2.50").exists());
    assert_eq!(
        std::fs::canonicalize(s.places.bin_dir.join("ardia")).unwrap(),
        launch
    );
    assert!(
        std::fs::read_to_string(entry.launcher())
            .unwrap()
            .contains("ardia 0.7.0"),
        "the launcher reaches the plugin's ardia through the old install's current link"
    );
}

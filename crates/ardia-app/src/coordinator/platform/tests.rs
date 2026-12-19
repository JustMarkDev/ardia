use crate::coordinator::{CoordinatorConfig, ShellEffect, tests::unstarted_app_with};

#[test]
fn booting_applies_the_app_icon_only_when_a_saved_pick_changes_it() {
    fn boot_applies_app_icon(saved: Option<&str>) -> bool {
        let _scope = crate::control_scope::ControlScope::isolated();
        let dir = tempfile::tempdir().expect("dir");
        if let Some(icon) = saved {
            std::fs::write(
                dir.path().join("app-icon.json"),
                serde_json::json!({ "icon": icon }).to_string(),
            )
            .expect("saved icon");
        }
        let (app, _mock) = unstarted_app_with(
            "app-icon-boot",
            CoordinatorConfig {
                data_dir: Some(dir.path().to_path_buf()),
                ..CoordinatorConfig::default()
            },
        );
        app.start();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        assert!(crate::app_icon_choice::loaded_by(deadline));
        app.take_effects().iter().any(|effect| {
            matches!(
                effect,
                ShellEffect::Platform(crate::shell::PlatformEffect::ApplyAppIcon)
            )
        })
    }

    assert!(!boot_applies_app_icon(None));
    assert!(!boot_applies_app_icon(Some("default")));
    assert!(!boot_applies_app_icon(Some("not-an-icon")));
    assert!(boot_applies_app_icon(Some("plum-flat")));
}

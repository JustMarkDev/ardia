use ardia_ui::{OnboardingSystem, OnboardingSystemChoice};

#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod platform;

pub use platform::*;

#[cfg(any(target_os = "linux", windows))]
pub mod background;

pub const PROBE_URL: &str = "https://example.com";
pub const DOCK_DOMAIN: &str = "com.apple.dock";
pub const DOCK_KEY: &str = "persistent-apps";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Applied {
    pub became_default: bool,
    pub login: Option<bool>,
    pub added_to_dock: bool,
}

pub trait SystemCalls {
    fn is_default_browser(&self) -> bool;
    fn set_default_browser(&self) -> bool;
    fn in_dock(&self) -> Option<bool>;
    fn add_to_dock(&self) -> bool;
    fn login_status(&self) -> LoginStatus;
    fn set_login(&self, enabled: bool) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginStatus {
    Enabled,
    RequiresApproval,
    NotFound,
    NotRegistered,
}

pub fn probe(calls: &dyn SystemCalls) -> OnboardingSystem {
    let dock = calls.in_dock();
    OnboardingSystem {
        is_default: calls.is_default_browser(),
        in_dock: dock.unwrap_or(false),
        dock_available: dock.is_some(),
        login_enabled: calls.login_status() == LoginStatus::Enabled,
    }
}

pub fn apply(
    calls: &dyn SystemCalls,
    choice: OnboardingSystemChoice,
    before: OnboardingSystem,
    allowed: bool,
) -> Applied {
    if !allowed {
        log::info!(
            "onboarding: a background or scratch instance leaves the default browser, Dock and login items alone"
        );
        return Applied::default();
    }
    let mut applied = Applied::default();
    if choice.set_default && !before.is_default {
        applied.became_default = calls.set_default_browser();
    }
    if let Some(on) = choice.login
        && on != before.login_enabled
        && calls.set_login(on)
    {
        applied.login = Some(on);
    }
    if choice.dock && before.dock_available && !before.in_dock {
        applied.added_to_dock = calls.add_to_dock();
    }
    applied
}

pub fn desktop_id(flatpak_id: Option<&str>) -> String {
    format!("{}.desktop", ardia_ui::window::main_app_id(flatpak_id))
}

pub const XDG_SETTINGS_DESKTOPS: [&str; 12] = [
    "Cinnamon",
    "X-Cinnamon",
    "ENLIGHTENMENT",
    "KDE",
    "DEEPIN",
    "Deepin",
    "deepin",
    "LXDE",
    "LXQt",
    "MATE",
    "XFCE",
    "X-Generic",
];
pub const LINK_ROUTERS: [(&str, &str); 1] =
    [("omarchy-browser.desktop", "omarchy-cmd-default-browser")];

pub fn xdg_settings_has_no_backend_for(current_desktop: &str) -> bool {
    !current_desktop.is_empty()
        && !current_desktop
            .split(':')
            .any(|name| name.starts_with("GNOME") || XDG_SETTINGS_DESKTOPS.contains(&name))
}

pub fn links_open_in(
    own_id: &str,
    handlers: &[Option<Vec<u8>>],
    router_destination: impl Fn(&str) -> Option<Vec<u8>>,
) -> bool {
    let names = |output: &[u8]| String::from_utf8_lossy(output).trim() == own_id;
    let mut router = None;
    for handler in handlers {
        let Some(handler) = handler else {
            return false;
        };
        if names(handler) {
            continue;
        }
        let handler = String::from_utf8_lossy(handler);
        let Some(found) = LINK_ROUTERS
            .iter()
            .find(|(entry, _)| *entry == handler.trim())
        else {
            return false;
        };
        if router.is_some_and(|known| known != found) {
            return false;
        }
        router = Some(found);
    }
    router.is_none_or(|(_, resolver)| router_destination(resolver).is_some_and(|out| names(&out)))
}

pub fn says_yes(output: &[u8]) -> bool {
    String::from_utf8_lossy(output).trim() == "yes"
}

pub const WINDOWS_PROG_ID: &str = "ArdiaHTM";
pub const WINDOWS_DEFAULT_APPS: &str = "ms-settings:defaultapps?registeredAppUser=Ardia";

pub fn is_windows_default(http: Option<&str>, https: Option<&str>) -> bool {
    [http, https]
        .iter()
        .all(|choice| choice.is_some_and(|id| id.eq_ignore_ascii_case(WINDOWS_PROG_ID)))
}

fn login_status_from_probe() -> LoginStatus {
    match crate::system_probe::login_item() {
        crate::system_probe::LoginItem::Enabled => LoginStatus::Enabled,
        crate::system_probe::LoginItem::RequiresApproval => LoginStatus::RequiresApproval,
        crate::system_probe::LoginItem::NotFound => LoginStatus::NotFound,
        crate::system_probe::LoginItem::NotRegistered => LoginStatus::NotRegistered,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[derive(Default)]
    struct Fake {
        default: bool,
        dock: Option<bool>,
        login: bool,
        calls: RefCell<Vec<&'static str>>,
    }

    impl SystemCalls for Fake {
        fn is_default_browser(&self) -> bool {
            self.default
        }
        fn set_default_browser(&self) -> bool {
            self.calls.borrow_mut().push("default");
            true
        }
        fn in_dock(&self) -> Option<bool> {
            self.dock
        }
        fn add_to_dock(&self) -> bool {
            self.calls.borrow_mut().push("dock");
            true
        }
        fn login_status(&self) -> LoginStatus {
            if self.login {
                LoginStatus::Enabled
            } else {
                LoginStatus::NotRegistered
            }
        }
        fn set_login(&self, enabled: bool) -> bool {
            self.calls
                .borrow_mut()
                .push(if enabled { "login on" } else { "login off" });
            true
        }
    }

    #[test]
    fn linux_and_windows_name_the_ardia_their_installers_register() {
        assert_eq!(desktop_id(None), "ardia.desktop");
        assert_eq!(desktop_id(Some("")), "ardia.desktop");
        assert_eq!(
            desktop_id(Some("dev.ardia.Ardia")),
            "dev.ardia.Ardia.desktop"
        );
        assert_eq!(desktop_id(Some("a b;rm")), "ardia.desktop");
        assert_eq!(desktop_id(Some("../x")), "ardia.desktop");
        assert!(says_yes(b"yes\n"));
        assert!(!says_yes(b"no\n"));
        assert!(!says_yes(b"yes please"));
        assert!(is_windows_default(Some("ArdiaHTM"), Some("ardiahtm")));
        assert!(!is_windows_default(Some("ArdiaHTM"), Some("ChromeHTML")));
        assert!(!is_windows_default(None, Some("ArdiaHTM")));
    }

    #[test]
    fn xdg_settings_gets_no_desktop_hint_only_where_it_has_no_backend() {
        for known in [
            "GNOME",
            "GNOME-Classic:GNOME",
            "ubuntu:GNOME",
            "Budgie:GNOME",
            "KDE",
            "XFCE",
            "X-Cinnamon",
            "MATE",
            "LXQt",
            "Deepin",
            "",
        ] {
            assert!(!xdg_settings_has_no_backend_for(known), "{known}");
        }
        for generic in ["Hyprland", "sway", "niri", "x-generic", "COSMIC", "kde"] {
            assert!(xdg_settings_has_no_backend_for(generic), "{generic}");
        }
        assert!(!xdg_settings_has_no_backend_for("X-Generic"));
    }

    #[test]
    fn only_ardia_or_a_router_that_resolves_to_ardia_counts_as_opening_links_in_ardia() {
        let ardia = || Some(b"ardia.desktop\n".to_vec());
        let router = || Some(b"omarchy-browser.desktop\n".to_vec());
        let firefox = || Some(b"firefox.desktop\n".to_vec());
        let never = |_: &str| -> Option<Vec<u8>> { panic!("the router was asked") };
        assert!(links_open_in("ardia.desktop", &[ardia(), ardia()], never));
        assert!(!links_open_in(
            "ardia.desktop",
            &[ardia(), firefox()],
            never
        ));
        assert!(!links_open_in("ardia.desktop", &[None, ardia()], never));
        assert!(!links_open_in(
            "dev.ardia.Ardia.desktop",
            &[ardia(), ardia()],
            never
        ));
        let asked = std::cell::Cell::new(0);
        let asked = &asked;
        let resolves_to = |answer: Option<Vec<u8>>| {
            move |resolver: &str| {
                assert_eq!(resolver, "omarchy-cmd-default-browser");
                asked.set(asked.get() + 1);
                answer.clone()
            }
        };
        assert!(links_open_in(
            "ardia.desktop",
            &[router(), ardia()],
            resolves_to(ardia())
        ));
        assert!(!links_open_in(
            "ardia.desktop",
            &[router(), router()],
            resolves_to(firefox())
        ));
        assert!(!links_open_in(
            "ardia.desktop",
            &[router(), ardia()],
            resolves_to(None)
        ));
        assert_eq!(asked.get(), 3);
    }

    #[test]
    fn the_probe_reads_default_dock_and_login() {
        let fake = Fake {
            default: true,
            dock: Some(false),
            login: true,
            ..Fake::default()
        };
        assert_eq!(
            probe(&fake),
            OnboardingSystem {
                is_default: true,
                in_dock: false,
                dock_available: true,
                login_enabled: true
            }
        );
        let unknown = Fake::default();
        assert!(!probe(&unknown).dock_available);
    }

    #[test]
    fn apply_only_changes_what_was_asked_and_what_is_missing() {
        let fake = Fake {
            dock: Some(false),
            ..Fake::default()
        };
        let before = probe(&fake);
        let choice = OnboardingSystemChoice {
            set_default: true,
            trial: false,
            login: Some(true),
            dock: true,
        };
        let applied = apply(&fake, choice, before, true);
        assert_eq!(
            applied,
            Applied {
                became_default: true,
                login: Some(true),
                added_to_dock: true
            }
        );
        assert_eq!(*fake.calls.borrow(), vec!["default", "login on", "dock"]);
        let already = Fake {
            default: true,
            dock: Some(true),
            login: true,
            ..Fake::default()
        };
        let applied = apply(&already, choice, probe(&already), true);
        assert_eq!(applied, Applied::default());
        assert!(already.calls.borrow().is_empty());
    }

    #[test]
    fn untouched_onboarding_login_choice_never_disables_an_existing_login_item() {
        let fake = Fake {
            login: true,
            ..Fake::default()
        };
        let before = probe(&fake);
        let untouched = OnboardingSystemChoice {
            set_default: false,
            trial: false,
            login: None,
            dock: false,
        };
        assert_eq!(apply(&fake, untouched, before, true), Applied::default());
        assert!(fake.calls.borrow().is_empty());

        let turn_off = OnboardingSystemChoice {
            login: Some(false),
            ..untouched
        };
        assert_eq!(
            apply(&fake, turn_off, before, true),
            Applied {
                login: Some(false),
                ..Applied::default()
            }
        );
        assert_eq!(*fake.calls.borrow(), vec!["login off"]);
    }

    #[test]
    fn background_and_scratch_instances_never_touch_the_system() {
        let fake = Fake {
            dock: Some(false),
            ..Fake::default()
        };
        let choice = OnboardingSystemChoice {
            set_default: true,
            trial: true,
            login: Some(true),
            dock: true,
        };
        assert_eq!(
            apply(&fake, choice, probe(&fake), false),
            Applied::default()
        );
        assert!(fake.calls.borrow().is_empty());
    }
}

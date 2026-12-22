use ardia_state::ProfileId;
use gpui::App;

use crate::settings::rows::Pane;
use crate::settings::subpages::Detail;

pub const EXTENSIONS_ROW: &str = "profiles.extensions";
pub const ADDRESS_BAR_ACTION_ROW: &str = "appearance.addressBarAction";
pub const UPDATES_ROW: &str = "general.autoUpdate";
pub const VERSION_ROW: &str = "general.version";
pub const WHATS_SENT_ROW: &str = "general.crashDetails";
pub const CONTENT_BLOCKING_ROW: &str = "general.blockAds";
pub const ENGINE_MODE_ROW: &str = "general.engineMode";
pub const BUNDLED_CONTENT_BLOCKER_ID: &str = "blockjmkbacgjkknlgpkjjiijinjdanf";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsDestination {
    pub pane: Pane,
    pub profile: Option<ProfileId>,
    pub detail: Option<Detail>,
    pub reveal: Option<&'static str>,
}

impl gpui::Global for SettingsDestination {}

fn settings_profile(profile: ProfileId) -> ProfileId {
    if profile.is_incognito() {
        profile.incognito_original()
    } else {
        profile
    }
}

impl SettingsDestination {
    pub fn pane(pane: Pane) -> Self {
        SettingsDestination {
            pane,
            profile: None,
            detail: None,
            reveal: None,
        }
    }

    pub fn profile(profile: ProfileId) -> Self {
        SettingsDestination {
            profile: Some(settings_profile(profile)),
            ..Self::pane(Pane::Profiles)
        }
    }

    fn profiles_with(profile: Option<ProfileId>) -> Self {
        match profile {
            Some(profile) => Self::profile(profile),
            None => Self::pane(Pane::Profiles),
        }
    }

    pub fn address_bar_action() -> Self {
        SettingsDestination {
            reveal: Some(ADDRESS_BAR_ACTION_ROW),
            ..Self::pane(Pane::Appearance)
        }
    }

    pub fn about() -> Self {
        SettingsDestination {
            reveal: Some(VERSION_ROW),
            ..Self::pane(Pane::General)
        }
    }

    pub fn updates() -> Self {
        SettingsDestination {
            reveal: Some(UPDATES_ROW),
            ..Self::pane(Pane::General)
        }
    }

    pub fn whats_sent() -> Self {
        SettingsDestination {
            reveal: Some(WHATS_SENT_ROW),
            ..Self::pane(Pane::General)
        }
    }

    pub fn content_blocking() -> Self {
        SettingsDestination {
            reveal: Some(CONTENT_BLOCKING_ROW),
            ..Self::pane(Pane::General)
        }
    }

    pub fn engine_mode() -> Self {
        SettingsDestination {
            reveal: Some(ENGINE_MODE_ROW),
            ..Self::pane(Pane::General)
        }
    }

    pub fn site(profile: ProfileId, origin: impl Into<String>) -> Self {
        SettingsDestination {
            detail: Some(Detail::Site(origin.into())),
            ..Self::profile(profile)
        }
    }

    pub fn sites(profile: ProfileId) -> Self {
        SettingsDestination {
            detail: Some(Detail::Sites),
            ..Self::profile(profile)
        }
    }

    pub fn extensions(profile: ProfileId) -> Self {
        SettingsDestination {
            reveal: Some(EXTENSIONS_ROW),
            ..Self::profile(profile)
        }
    }

    pub fn extension(profile: ProfileId, extension: impl Into<String>) -> Self {
        SettingsDestination {
            detail: Some(Detail::Extension(extension.into())),
            ..Self::profile(profile)
        }
    }

    pub fn passwords(profile: ProfileId) -> Self {
        SettingsDestination {
            detail: Some(Detail::Passwords),
            ..Self::profile(profile)
        }
    }

    pub fn addresses(profile: ProfileId) -> Self {
        SettingsDestination {
            detail: Some(Detail::Addresses),
            ..Self::profile(profile)
        }
    }

    pub fn cards(profile: ProfileId) -> Self {
        SettingsDestination {
            detail: Some(Detail::Cards),
            ..Self::profile(profile)
        }
    }

    pub fn other_engines(profile: ProfileId) -> Self {
        SettingsDestination {
            detail: Some(Detail::OtherEngines),
            pane: Pane::General,
            ..Self::profile(profile)
        }
    }

    pub fn site_search(profile: ProfileId) -> Self {
        SettingsDestination {
            detail: Some(Detail::SiteSearch),
            pane: Pane::General,
            ..Self::profile(profile)
        }
    }

    pub fn filter_lists() -> Self {
        SettingsDestination {
            detail: Some(Detail::FilterLists),
            ..Self::pane(Pane::General)
        }
    }

    pub fn extension_options(extension_id: &str) -> Option<Self> {
        (extension_id == BUNDLED_CONTENT_BLOCKER_ID).then(Self::filter_lists)
    }

    pub fn plugin(name: &str) -> Self {
        SettingsDestination {
            detail: Some(Detail::Plugin(name.to_owned())),
            ..Self::pane(Pane::Plugins)
        }
    }

    pub fn from_section(section: &str, profile: Option<ProfileId>) -> Option<Self> {
        let lower = section.to_lowercase();
        if let Some(page) = super::navigation::Preferences::ALL
            .into_iter()
            .find(|page| page.key().eq_ignore_ascii_case(section))
        {
            return Some(Self {
                detail: Some(Detail::Preferences(page)),
                ..Self::pane(page.pane())
            });
        }
        Some(match lower.as_str() {
            "captions" if ardia_state::platform::Platform::current().is_mac() => {
                SettingsDestination {
                    reveal: Some("tabs.pipCaptions"),
                    ..Self::pane(Pane::Tabs)
                }
            }
            "passwords" => SettingsDestination {
                detail: Some(Detail::Passwords),
                ..Self::profiles_with(profile)
            },
            "addresses" => SettingsDestination {
                detail: Some(Detail::Addresses),
                ..Self::profiles_with(profile)
            },
            "payments" | "cards" => SettingsDestination {
                detail: Some(Detail::Cards),
                ..Self::profiles_with(profile)
            },
            "extensions" => SettingsDestination {
                reveal: Some(EXTENSIONS_ROW),
                ..Self::profiles_with(profile)
            },
            "sites" | "sitesettings" => SettingsDestination {
                detail: Some(Detail::Sites),
                ..Self::profiles_with(profile)
            },
            "searchengines" | "otherengines" => SettingsDestination {
                detail: Some(Detail::OtherEngines),
                pane: Pane::General,
                ..Self::profiles_with(profile)
            },
            "sitesearch" => SettingsDestination {
                detail: Some(Detail::SiteSearch),
                pane: Pane::General,
                ..Self::profiles_with(profile)
            },
            "filterlists" => Self::filter_lists(),
            "crashdetails" => SettingsDestination {
                detail: Some(Detail::CrashDetails),
                ..Self::pane(Pane::General)
            },
            "privacy" => SettingsDestination {
                reveal: Some("general.shareDiagnostics"),
                ..Self::pane(Pane::General)
            },
            "engines" => SettingsDestination {
                detail: Some(Detail::Preferences(
                    super::navigation::Preferences::WebEngine,
                )),
                ..Self::pane(Pane::Advanced)
            },
            _ => match Pane::from_section(&lower)? {
                Pane::Profiles => Self::profiles_with(profile),
                pane => Self::pane(pane),
            },
        })
    }

    pub fn from_command(
        command: ardia_state::commands::Command,
        arg: Option<&str>,
        profile: Option<ProfileId>,
    ) -> Option<Option<Self>> {
        use ardia_state::commands::Command;
        Some(match command {
            Command::OpenSettings => match arg {
                Some(section) => Some(Self::from_section(section, profile)?),
                None => None,
            },
            Command::ManagePlugins => Some(Self::pane(Pane::Plugins)),
            Command::KeyboardShortcuts => Some(Self::pane(Pane::Shortcuts)),
            Command::ManageExtensions => Some(SettingsDestination {
                reveal: Some(EXTENSIONS_ROW),
                ..Self::profiles_with(profile)
            }),
            Command::Autofill => Some(match arg {
                Some("passwords") => SettingsDestination {
                    detail: Some(Detail::Passwords),
                    ..Self::profiles_with(profile)
                },
                Some("contact") => SettingsDestination {
                    detail: Some(Detail::Addresses),
                    ..Self::profiles_with(profile)
                },
                Some("creditCard") => SettingsDestination {
                    detail: Some(Detail::Cards),
                    ..Self::profiles_with(profile)
                },
                _ => Self::profiles_with(profile),
            }),
            _ => return None,
        })
    }

    pub fn from_app_url(url: &str, profile: Option<ProfileId>) -> Option<Option<Self>> {
        match ardia_state::omnibox::url::app_url_route(url)? {
            ardia_state::omnibox::url::AppRoute::Settings(None) => Some(None),
            ardia_state::omnibox::url::AppRoute::Settings(Some(section)) => {
                Self::from_section(&section, profile).map(Some)
            }
            _ => None,
        }
    }

    pub fn count_name(&self) -> &'static str {
        match (&self.detail, self.reveal) {
            (Some(Detail::Site(_)), _) => "settings_opens_to_site",
            (Some(Detail::Sites), _) => "settings_opens_to_sites",
            (Some(Detail::Extension(_)), _) => "settings_opens_to_extension",
            (Some(Detail::Passwords), _) => "settings_opens_to_passwords",
            (Some(Detail::Addresses), _) => "settings_opens_to_addresses",
            (Some(Detail::Cards), _) => "settings_opens_to_cards",
            (Some(Detail::OtherEngines), _) => "settings_opens_to_search_engines",
            (Some(Detail::SiteSearch), _) => "settings_opens_to_site_search",
            (Some(Detail::Plugin(_)), _) => "settings_opens_to_plugin",
            (_, Some(EXTENSIONS_ROW)) => "settings_opens_to_extensions",
            (_, Some(ADDRESS_BAR_ACTION_ROW)) => "settings_opens_to_address_bar_action",
            (_, Some(UPDATES_ROW)) => "settings_opens_to_updates",
            (_, Some(WHATS_SENT_ROW)) => "settings_opens_to_whats_sent",
            (_, Some(CONTENT_BLOCKING_ROW)) => "settings_opens_to_content_blocking",
            (_, Some(ENGINE_MODE_ROW)) => "settings_opens_to_engine_mode",
            (None, _) if self.profile.is_some() => "settings_opens_to_profile",
            _ => match self.pane {
                Pane::General => "settings_opens_to_general",
                Pane::Profiles => "settings_opens_to_profiles",
                Pane::Tabs => "settings_opens_to_tabs",
                Pane::Appearance => "settings_opens_to_appearance",
                Pane::Automations => "settings_opens_to_automations",
                Pane::Plugins => "settings_opens_to_plugins",
                Pane::Shortcuts => "settings_opens_to_shortcuts",
                Pane::Advanced => "settings_opens_to_advanced",
            },
        }
    }
}

pub fn request(destination: SettingsDestination, cx: &mut App) {
    ardia_telemetry::counts::count(destination.count_name());
    cx.set_global(destination);
}

pub(crate) fn take_requested(cx: &mut App) -> Option<SettingsDestination> {
    let destination = cx.try_global::<SettingsDestination>().cloned()?;
    cx.remove_global::<SettingsDestination>();
    Some(destination)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_destination_carries_the_profile_and_origin() {
        let destination = SettingsDestination::site(ProfileId::new("work"), "https://example.com");
        assert_eq!(destination.pane, Pane::Profiles);
        assert_eq!(destination.profile, Some(ProfileId::new("work")));
        assert_eq!(
            destination.detail,
            Some(Detail::Site("https://example.com".into()))
        );
        assert_eq!(destination.count_name(), "settings_opens_to_site");
    }

    #[test]
    fn a_private_window_profile_opens_its_original_profile() {
        let private =
            ProfileId::incognito(&ardia_state::WindowId::new("w1"), &ProfileId::new("work"));
        assert_eq!(
            SettingsDestination::passwords(private).profile,
            Some(ProfileId::new("work"))
        );
    }

    #[test]
    fn sections_map_to_their_panes_subpages_and_reveals() {
        let work = Some(ProfileId::new("work"));
        assert_eq!(
            SettingsDestination::from_section("passwords", work.clone()),
            Some(SettingsDestination::passwords(ProfileId::new("work")))
        );
        assert_eq!(
            SettingsDestination::from_section("addresses", work.clone()),
            Some(SettingsDestination::addresses(ProfileId::new("work")))
        );
        assert_eq!(
            SettingsDestination::from_section("payments", work.clone()),
            Some(SettingsDestination::cards(ProfileId::new("work")))
        );
        assert_eq!(
            SettingsDestination::from_section("extensions", work.clone()),
            Some(SettingsDestination::extensions(ProfileId::new("work")))
        );
        assert_eq!(
            SettingsDestination::from_section("searchengines", work.clone()),
            Some(SettingsDestination::other_engines(ProfileId::new("work")))
        );
        assert_eq!(
            SettingsDestination::from_section("sites", work.clone()),
            Some(SettingsDestination::sites(ProfileId::new("work")))
        );
        assert_eq!(
            SettingsDestination::from_section("engines", work),
            SettingsDestination::from_section("webEngine", None)
        );
        assert_eq!(
            SettingsDestination::from_section("airtraffic", None),
            Some(SettingsDestination::pane(Pane::Automations))
        );
        assert_eq!(SettingsDestination::from_section("nowhere", None), None);
    }

    #[test]
    fn the_bundled_content_blocker_options_open_ardia_filter_lists() {
        assert_eq!(
            SettingsDestination::extension_options(BUNDLED_CONTENT_BLOCKER_ID),
            Some(SettingsDestination::filter_lists())
        );
        assert_eq!(
            SettingsDestination::from_section("filterlists", None),
            SettingsDestination::extension_options(BUNDLED_CONTENT_BLOCKER_ID)
        );
        assert_eq!(
            SettingsDestination::extension_options("cjpalhdlnbpafiamejdnhcphjbkeiagm"),
            None
        );
    }

    #[test]
    fn every_revealing_destination_scrolls_to_a_row_on_its_own_pane() {
        let settings = ardia_state::settings::Settings::default();
        let system = crate::settings::rows::System {
            webkit: true,
            updater: true,
            ..Default::default()
        };
        let profile = ProfileId::new("p");
        let revealing = [
            SettingsDestination::address_bar_action(),
            SettingsDestination::updates(),
            SettingsDestination::whats_sent(),
            SettingsDestination::content_blocking(),
            SettingsDestination::engine_mode(),
            SettingsDestination::extensions(profile.clone()),
            SettingsDestination::from_section("privacy", None).expect("privacy"),
            SettingsDestination::from_section("extensions", Some(profile)).expect("extensions"),
        ];
        for destination in revealing {
            let id = destination.reveal.expect("names a row");
            let row = crate::settings::rows::find(id)
                .unwrap_or_else(|| panic!("{id} is not a settings row"));
            assert_eq!(row.pane, destination.pane, "{id}");
            assert!(
                crate::settings::panes::block_index(&settings, &system, row.pane, id).is_some(),
                "{id} would leave {:?} at the top instead of scrolling to it",
                destination.pane
            );
        }
    }

    #[test]
    fn every_destination_counts_under_its_own_name() {
        let profile = ProfileId::new("p");
        let mut names: Vec<&str> = Pane::ALL
            .into_iter()
            .map(|pane| SettingsDestination::pane(pane).count_name())
            .chain([
                SettingsDestination::profile(profile.clone()).count_name(),
                SettingsDestination::site(profile.clone(), "https://a.test").count_name(),
                SettingsDestination::sites(profile.clone()).count_name(),
                SettingsDestination::extensions(profile.clone()).count_name(),
                SettingsDestination::extension(profile.clone(), "x").count_name(),
                SettingsDestination::passwords(profile.clone()).count_name(),
                SettingsDestination::addresses(profile.clone()).count_name(),
                SettingsDestination::cards(profile.clone()).count_name(),
                SettingsDestination::other_engines(profile).count_name(),
                SettingsDestination::plugin("p").count_name(),
                SettingsDestination::address_bar_action().count_name(),
                SettingsDestination::updates().count_name(),
                SettingsDestination::whats_sent().count_name(),
                SettingsDestination::content_blocking().count_name(),
                SettingsDestination::engine_mode().count_name(),
            ])
            .collect();
        let all = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), all);
    }
}

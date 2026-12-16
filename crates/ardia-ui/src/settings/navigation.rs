use super::rows::{Pane, Row};

impl Pane {
    pub const fn tint(self) -> ardia_theme::ProfileColor {
        use ardia_theme::ProfileColor;
        match self {
            Pane::General | Pane::Advanced => ProfileColor::Neutral,
            Pane::Profiles => ProfileColor::Blue,
            Pane::Tabs => ProfileColor::Orange,
            Pane::Appearance => ProfileColor::Purple,
            Pane::Automations => ProfileColor::Plum,
            Pane::Plugins => ProfileColor::Green,
            Pane::Shortcuts => ProfileColor::Pink,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Preferences {
    Search,
    Media,
    Links,
    SwitchingTabs,
    Clicks,
    Toolbar,
    WebEngine,
}

impl Preferences {
    pub const ALL: [Self; 7] = [
        Self::Search,
        Self::Media,
        Self::Links,
        Self::SwitchingTabs,
        Self::Clicks,
        Self::Toolbar,
        Self::WebEngine,
    ];

    pub fn pane(self) -> Pane {
        match self {
            Self::Search => Pane::General,
            Self::Media | Self::Links | Self::SwitchingTabs => Pane::Tabs,
            Self::Clicks => Pane::Shortcuts,
            Self::Toolbar => Pane::Appearance,
            Self::WebEngine => Pane::Advanced,
        }
    }

    pub fn for_row(row: &Row) -> Option<Self> {
        Self::ALL.into_iter().find(|page| {
            page.pane() == row.pane
                && (page.title() == row.section
                    || (*page == Self::WebEngine
                        && matches!(row.section, "Switching engines" | "WebKit pages")))
        })
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Search => "search",
            Self::Media => "media",
            Self::Links => "links",
            Self::SwitchingTabs => "switchingTabs",
            Self::Clicks => "clicks",
            Self::Toolbar => "toolbar",
            Self::WebEngine => "webEngine",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Search => "Search",
            Self::Media => "Media",
            Self::Links => "Links",
            Self::SwitchingTabs => "Switching tabs",
            Self::Clicks => "Clicks",
            Self::Toolbar => "Toolbar",
            Self::WebEngine => "Web engine",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Detail {
    Preferences(Preferences),
    Passwords,
    Addresses,
    Cards,
    Sites,
    Site(String),
    SiteSearch,
    OtherEngines,
    Extension(String),
    FilterLists,
    CrashDetails,
    Plugin(String),
}

impl Detail {
    pub fn title(&self) -> Option<&'static str> {
        Some(match self {
            Self::Preferences(page) => page.title(),
            Self::SiteSearch => "Site search",
            Self::OtherEngines => "Other search engines",
            Self::FilterLists => "Filters and exceptions",
            Self::CrashDetails => "What's sent",
            Self::Passwords => "Saved passwords",
            Self::Addresses => "Saved addresses",
            Self::Cards => "Saved cards",
            Self::Sites => "Site settings",
            Self::Site(_) | Self::Extension(_) | Self::Plugin(_) => return None,
        })
    }

    pub fn key(&self) -> String {
        match self {
            Detail::Preferences(page) => page.key().into(),
            Detail::Passwords => "passwords".into(),
            Detail::Addresses => "addresses".into(),
            Detail::Cards => "cards".into(),
            Detail::Sites => "sites".into(),
            Detail::Site(origin) => format!("site:{origin}"),
            Detail::SiteSearch => "siteSearch".into(),
            Detail::OtherEngines => "otherEngines".into(),
            Detail::Extension(id) => format!("extension:{id}"),
            Detail::FilterLists => "filterLists".into(),
            Detail::CrashDetails => "crashDetails".into(),
            Detail::Plugin(name) => format!("plugin:{name}"),
        }
    }

    pub fn parse(key: &str) -> Option<Detail> {
        if let Some(page) = Preferences::ALL.into_iter().find(|page| page.key() == key) {
            return Some(Detail::Preferences(page));
        }
        Some(match key {
            "passwords" => Detail::Passwords,
            "addresses" => Detail::Addresses,
            "cards" => Detail::Cards,
            "sites" => Detail::Sites,
            "siteSearch" => Detail::SiteSearch,
            "otherEngines" => Detail::OtherEngines,
            "filterLists" => Detail::FilterLists,
            "crashDetails" => Detail::CrashDetails,
            other => {
                if let Some(origin) = other.strip_prefix("site:").filter(|o| !o.is_empty()) {
                    Detail::Site(origin.to_owned())
                } else if let Some(name) = other.strip_prefix("plugin:").filter(|n| !n.is_empty()) {
                    Detail::Plugin(name.to_owned())
                } else {
                    let id = other.strip_prefix("extension:").filter(|i| !i.is_empty())?;
                    Detail::Extension(id.to_owned())
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::SettingsDestination;

    #[test]
    fn moved_rows_resolve_to_their_new_page_and_stay_searchable() {
        let settings = ardia_state::settings::Settings {
            minimalism_mode: true,
            ..Default::default()
        };
        for (legacy, page) in [
            ("profiles.siteSearch", Preferences::Search),
            ("profiles.searchEngine", Preferences::Search),
            ("tabs.hideToolbarWhileScrolling", Preferences::Toolbar),
            ("advanced.showFullUrl", Preferences::Toolbar),
        ] {
            let row = crate::settings::rows::find(legacy).unwrap();
            assert_eq!(Preferences::for_row(row), Some(page));
            let system = super::super::rows::System::default();
            assert!(row.searchable_in(&settings, &system));
            assert_eq!(
                row.shown_in(&settings, &system),
                page == Preferences::Search
            );
        }
    }

    #[test]
    fn nested_settings_links_open_their_parent_pane_and_detail() {
        for page in Preferences::ALL {
            let destination = SettingsDestination::from_section(page.key(), None).expect("page");
            assert_eq!(destination.pane, page.pane());
            assert_eq!(destination.detail, Some(Detail::Preferences(page)));
            assert_eq!(Detail::parse(page.key()), destination.detail);
        }
    }
}

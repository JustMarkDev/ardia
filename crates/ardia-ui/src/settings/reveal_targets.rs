use ardia_state::BrowserState;
use ardia_state::model::TabLayout;
use ardia_state::settings::{NewTabCommandBar, NewTabOpens, Settings};

use super::rows::{self, Row, System, When};

pub fn stand_in<'a>(id: &'a str, state: &BrowserState) -> &'a str {
    match id {
        "automations.linkFallbackGroup" if !super::automations::fallback_group_shown(state) => {
            "automations.linkFallback"
        }
        _ => id,
    }
}

pub fn target(id: &str, settings: &Settings, system: &System) -> Option<&'static Row> {
    let row = rows::find(id)?;
    if row.shown_in(settings, system) {
        return Some(row);
    }
    enabler(row.when, settings, system)
        .and_then(rows::find)
        .filter(|enabler| enabler.shown_in(settings, system))
        .or(Some(row))
}

pub fn enabler(when: When, settings: &Settings, system: &System) -> Option<&'static str> {
    let minimalism = settings.minimalism_mode;
    let top = system
        .top_tabs
        .unwrap_or(settings.tab_layout == TabLayout::Top);
    Some(match when {
        When::Glass => "appearance.interfaceStyle",
        When::Outlines => "appearance.elementOutlines",
        When::Sidebar => "tabs.layout",
        When::SidebarAddress if top => "tabs.layout",
        When::ToolbarAddress if !minimalism => "appearance.addressBar",
        When::CentredCommandBar if !minimalism => "appearance.commandBarPlacement",
        When::Framed if !minimalism => "appearance.pageFrame",
        When::NewTabPage if settings.new_tab_opens != NewTabOpens::Page => "tabs.newTabOpens",
        When::NewTabCommandBar if settings.new_tab_opens() != NewTabOpens::CommandBar => {
            "appearance.newTabOpens"
        }
        When::CompactNewTabCommandBar if settings.new_tab_opens() != NewTabOpens::CommandBar => {
            "appearance.newTabOpens"
        }
        When::CompactNewTabCommandBar
            if settings.new_tab_command_bar != NewTabCommandBar::Compact =>
        {
            "appearance.newTabCommandBar"
        }
        When::Minimalism
        | When::StandardLayout
        | When::SidebarAddress
        | When::ToolbarAddress
        | When::CentredCommandBar
        | When::Framed
        | When::NewTabPage => "appearance.minimalismMode",
        When::NeverCleansUp => "tabs.cleanUp",
        When::SharedDownloads | When::SeparateDownloads => "general.separateDownloadFolders",
        When::KeptSites | When::MemorySaver => "advanced.memorySaver",
        When::Calendar => "automations.calendarAccess",
        When::TabHoverMenu => "tabs.showTabHoverMenu",
        When::RecentTabs => "tabs.ctrlTab",
        When::SyncOn => "general.sync",
        When::AutomaticEngine | When::WebKitInUse => "general.engineMode",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_hint_names_a_setting_that_exists() {
        let settings = Settings::default();
        let system = System::default();
        for row in rows::ROWS.iter().filter(|row| !row.needs.is_empty()) {
            let enabler = enabler(row.when, &settings, &system)
                .unwrap_or_else(|| panic!("{} has a hint but nothing turns it on", row.id));
            assert!(rows::find(enabler).is_some(), "{}: {enabler}", row.id);
            assert_ne!(enabler, row.id);
        }
    }

    #[test]
    fn a_hidden_row_reveals_the_first_setting_still_in_its_way() {
        let system = System::default();
        let mut settings = Settings {
            minimalism_mode: true,
            ..Settings::default()
        };
        assert_eq!(
            enabler(When::Framed, &settings, &system),
            Some("appearance.minimalismMode")
        );
        settings.minimalism_mode = false;
        assert_eq!(
            enabler(When::Framed, &settings, &system),
            Some("appearance.pageFrame")
        );
        assert_eq!(
            target("general.syncFolder", &settings, &system).map(|row| row.id),
            Some("general.sync")
        );
    }
}

use crate::omnibox::url::fixup_url;
use crate::settings::{NewTabOpens, Settings};
use crate::tabs::Tab;
use crate::{Action, PageUpdate, TabId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewTabHome {
    WaitingForExtension,
    Opening,
    Committed,
}

impl NewTabHome {
    pub fn opening(tab: TabId) -> Action {
        Action::UpdatePage {
            tab,
            update: PageUpdate {
                new_tab_home: Some(Some(NewTabHome::Opening)),
                ..Default::default()
            },
        }
    }
}

impl crate::state::BrowserState {
    pub(crate) fn can_mark_new_tab_home(&self, id: &TabId) -> bool {
        !self.in_pinned_container(id.as_str()) && self.split_of(id.as_str()).is_none()
    }

    pub fn pointer_close_closes_window(&self, tabs: &[TabId]) -> bool {
        !self.last_tab_keeps_window
            && !tabs.is_empty()
            && tabs.iter().all(|id| {
                self.tab(id.as_str())
                    .is_some_and(|tab| self.is_untouched_new_tab(tab))
            })
    }
}

impl Tab {
    pub(crate) fn update_new_tab_home(&mut self, update: &PageUpdate) {
        let address = update.url.as_deref().unwrap_or(&self.url);
        if let Some(home) = update.new_tab_home {
            if home != Some(NewTabHome::Committed) || !address.is_empty() {
                self.live.new_tab_home = home;
            }
            return;
        }
        let history_changed = update
            .can_go_back
            .is_some_and(|v| v != self.live.can_go_back)
            || update
                .can_go_forward
                .is_some_and(|v| v != self.live.can_go_forward);
        match self.live.new_tab_home {
            Some(NewTabHome::WaitingForExtension)
                if update
                    .url
                    .as_deref()
                    .is_some_and(|url| !crate::tabs::is_new_tab_url(url)) =>
            {
                self.live.new_tab_home = None;
            }
            Some(NewTabHome::Opening | NewTabHome::Committed) if history_changed => {
                self.live.new_tab_home = None;
            }
            Some(NewTabHome::Opening)
                if update.loading == Some(false)
                    && !address.is_empty()
                    && (update.url.is_some() || self.live.navigation.is_none()) =>
            {
                self.live.new_tab_home = Some(NewTabHome::Committed);
            }
            _ => {}
        }
    }
}

pub fn home_address(typed: &str) -> Option<String> {
    let url = fixup_url(typed.trim())?;
    let lower = url.to_ascii_lowercase();
    let web = ["http://", "https://"].iter().any(|scheme| {
        lower
            .strip_prefix(scheme)
            .and_then(|rest| rest.chars().next())
            .is_some_and(|first| !"/?#".contains(first))
    });
    let page = lower
        .strip_prefix("ardia://")
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .is_some_and(|page| !page.is_empty());
    (web || url == "about:blank" || extension_page(&url) || page).then_some(url)
}

fn extension_page(url: &str) -> bool {
    url.strip_prefix("chrome-extension://").is_some_and(|rest| {
        let id_len = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        id_len == 32 && rest[..id_len].bytes().all(|b| (b'a'..=b'p').contains(&b))
    })
}

pub fn home_url(settings: &Settings) -> Option<String> {
    if settings.new_tab_opens() != NewTabOpens::Page {
        return None;
    }
    home_address(&settings.new_tab_url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{SettingsMeta, SettingsPatch};

    fn with(patch: SettingsPatch) -> Settings {
        let mut settings = Settings::default();
        settings.apply(&mut SettingsMeta::default(), &patch, false, false);
        settings
    }

    #[test]
    fn a_saved_address_opens_only_while_new_tabs_open_a_page() {
        assert_eq!(home_url(&Settings::default()), None);
        let set = with(SettingsPatch::new().set("newTabUrl", "example.com"));
        assert_eq!(home_url(&set).as_deref(), Some("https://example.com"));
        let bar = with(
            SettingsPatch::new()
                .set("newTabUrl", "example.com")
                .set("newTabOpens", "commandBar"),
        );
        assert_eq!(home_url(&bar), None);
        let minimal = with(
            SettingsPatch::new()
                .set("newTabUrl", "example.com")
                .set("minimalismMode", true),
        );
        assert_eq!(home_url(&minimal), None);
    }

    #[test]
    fn an_extensions_page_is_a_home_and_a_malformed_id_is_refused() {
        let cadran = "chrome-extension://aeblfdkhhhdcdjpifhhbdiojplfjncoa/app/app.html";
        assert_eq!(home_address(cadran).as_deref(), Some(cadran));
        assert_eq!(
            home_address(&cadran.replace("chrome-extension", "CHROME-EXTENSION")).as_deref(),
            Some(cadran)
        );
        assert_eq!(
            home_address("chrome-extension://aeblfdkhhhdcdjpifhhbdiojplfjncoa").as_deref(),
            Some("chrome-extension://aeblfdkhhhdcdjpifhhbdiojplfjncoa")
        );
        let zs = format!("chrome-extension://{}/app.html", "z".repeat(32));
        let long = "chrome-extension://aeblfdkhhhdcdjpifhhbdiojplfjncoax/app.html";
        for bad in [
            "chrome-extension://short/app.html",
            zs.as_str(),
            long,
            "chrome-extension://",
        ] {
            assert_eq!(home_address(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_web_pages_blank_and_ardia_pages_are_homes() {
        assert_eq!(home_address("about:blank").as_deref(), Some("about:blank"));
        assert!(home_address("javascript:alert(1)").is_none());
        assert!(home_address("").is_none());
    }
}

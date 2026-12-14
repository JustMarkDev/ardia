pub use ardia_browsing_core::adaptive_dark::{
    MAX_HOST_BYTES, MAX_SITES, SITES_KEY, SiteChoice, ToggleSiteError, covers_url,
    darkened_background, site_of, valid_site,
};
use ardia_theme::RgbaColor;
use indexmap::IndexMap;

use crate::model::PageEngine;
use crate::settings::SettingsPatch;
use crate::state::BrowserState;
use crate::tabs::Tab;

pub fn site_choice(state: &BrowserState, url: &str) -> SiteChoice {
    ardia_browsing_core::adaptive_dark::site_choice_for(url, |site| {
        state.settings.adaptive_dark_mode_sites.get(site).copied()
    })
}

pub fn chosen_for(state: &BrowserState, url: &str) -> bool {
    ardia_browsing_core::adaptive_dark::chosen_for(url, state.settings.adaptive_dark_mode, |site| {
        state.settings.adaptive_dark_mode_sites.get(site).copied()
    })
}

pub fn adapts(state: &BrowserState, url: &str, app_dark: bool) -> bool {
    ardia_browsing_core::adaptive_dark::adapts(
        url,
        app_dark,
        state.settings.adaptive_dark_mode,
        |site| state.settings.adaptive_dark_mode_sites.get(site).copied(),
    )
}

pub fn darkens_tab(state: &BrowserState, tab: &Tab, app_dark: bool) -> bool {
    adapts(state, &tab.url, app_dark)
        && crate::engines::page_engine_of(state, tab) == PageEngine::Chromium
}

pub fn page_tint(state: &BrowserState, tab: &Tab, app_dark: bool) -> Option<RgbaColor> {
    let color = tab.live.theme_color?;
    Some(if darkens_tab(state, tab, app_dark) {
        darkened_background(color)
    } else {
        color
    })
}

pub fn sites_with(
    sites: &IndexMap<String, bool>,
    site: &str,
    on: bool,
    everywhere: bool,
) -> IndexMap<String, bool> {
    let mut next = sites.clone();
    if on == everywhere {
        next.shift_remove(site);
    } else {
        next.insert(site.to_owned(), on);
    }
    next
}

pub fn toggle_site_patch(
    state: &BrowserState,
    url: &str,
) -> Result<(SettingsPatch, bool), ToggleSiteError> {
    let site = site_of(url).ok_or(ToggleSiteError::InvalidSite)?;
    let on = !chosen_for(state, url);
    let settings = &state.settings;
    if on != settings.adaptive_dark_mode
        && !settings.adaptive_dark_mode_sites.contains_key(&site)
        && settings.adaptive_dark_mode_sites.len() >= MAX_SITES
    {
        return Err(ToggleSiteError::LimitReached);
    }
    let sites = sites_with(
        &settings.adaptive_dark_mode_sites,
        &site,
        on,
        settings.adaptive_dark_mode,
    );
    Ok((SettingsPatch::new().set(SITES_KEY, sites), on))
}

pub(crate) fn normalize_sites(sites: IndexMap<String, bool>) -> IndexMap<String, bool> {
    let mut normalized = IndexMap::new();
    for (site, on) in sites {
        let Some(site) = ardia_browsing_core::adaptive_dark::normalize_site(&site) else {
            continue;
        };
        if normalized.len() < MAX_SITES || normalized.contains_key(&site) {
            normalized.insert(site, on);
        }
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{Settings, SettingsMeta};

    fn state_with(everywhere: bool, sites: &[(&str, bool)]) -> BrowserState {
        BrowserState {
            settings: Settings {
                adaptive_dark_mode: everywhere,
                adaptive_dark_mode_sites: sites
                    .iter()
                    .map(|(s, on)| ((*s).to_owned(), *on))
                    .collect(),
                ..Settings::default()
            }
            .into(),
            ..BrowserState::default()
        }
    }

    fn page(url: &str, tint: Option<RgbaColor>, engine: Option<PageEngine>) -> Tab {
        let mut tab = Tab::new(
            crate::TabId::new("t1"),
            crate::WindowId::new("w1"),
            crate::ProfileId::new("p1"),
            url,
            0,
        );
        tab.live.theme_color = tint;
        tab.engine = engine;
        tab
    }

    fn hex(color: RgbaColor) -> String {
        color.to_hex_rgb().to_ascii_lowercase()
    }

    #[test]
    fn a_light_page_tint_darkens_like_the_page_when_adaptive_dark_mode_adapts_it() {
        let on = state_with(true, &[]);
        let white = page("https://light.example/", Some(RgbaColor::WHITE), None);
        let shown = page_tint(&on, &white, true).expect("a tint");
        assert_eq!(hex(shown), "#121212");
        assert!(!shown.is_light());
        let meta = page(
            "https://light.example/",
            Some(RgbaColor::hex(0xF1F3F4)),
            None,
        );
        assert!(!page_tint(&on, &meta, true).expect("a tint").is_light());
        let brand = page(
            "https://light.example/",
            Some(RgbaColor::hex(0xE8F0FE)),
            None,
        );
        let darkened = page_tint(&on, &brand, true).expect("a tint");
        assert!(!darkened.is_light());
        assert!(darkened.b > darkened.r, "the hue survives the darkening");
    }

    #[test]
    fn the_page_tint_is_the_sites_own_when_adaptive_dark_mode_leaves_the_page_alone() {
        let white = page("https://light.example/", Some(RgbaColor::WHITE), None);
        let off = state_with(false, &[]);
        assert_eq!(page_tint(&off, &white, true), Some(RgbaColor::WHITE));
        let on = state_with(true, &[]);
        assert_eq!(page_tint(&on, &white, false), Some(RgbaColor::WHITE));
        let site_off = state_with(true, &[("light.example", false)]);
        assert_eq!(page_tint(&site_off, &white, true), Some(RgbaColor::WHITE));
        let webkit = page(
            "https://light.example/",
            Some(RgbaColor::WHITE),
            Some(PageEngine::Webkit),
        );
        assert_eq!(page_tint(&on, &webkit, true), Some(RgbaColor::WHITE));
        let internal = page("ardia://settings", Some(RgbaColor::WHITE), None);
        assert_eq!(page_tint(&on, &internal, true), Some(RgbaColor::WHITE));
        assert_eq!(
            page_tint(&on, &page("https://light.example/", None, None), true),
            None
        );
    }

    #[test]
    fn a_natively_dark_page_keeps_its_tint_under_adaptive_dark_mode() {
        let on = state_with(true, &[]);
        for dark in [0x0D1117, 0x1E5A3C, 0x202124, 0xCC0000] {
            let tint = RgbaColor::hex(dark);
            let tab = page("https://dark.example/", Some(tint), None);
            assert_eq!(page_tint(&on, &tab, true), Some(tint), "{dark:06x}");
        }
    }

    #[test]
    fn darkening_paints_exactly_what_blink_paints() {
        for (page, painted) in BLINK_PAINTED {
            assert_eq!(
                hex(darkened_background(RgbaColor::hex(page))),
                format!("#{painted:06x}"),
                "#{page:06x}"
            );
        }
        let translucent = darkened_background(RgbaColor::rgba8(255, 255, 255, 0.75));
        assert_eq!(translucent.a, 0.75);
    }

    const BLINK_PAINTED: [(u32, u32); 40] = [
        (0xFFFFFF, 0x121212),
        (0xFAFAFA, 0x1F1F1F),
        (0xF8F9FA, 0x1F2021),
        (0xF1F3F4, 0x232425),
        (0xEBEBEB, 0x2A2A2A),
        (0xE0E0E0, 0x323232),
        (0xDCDCDC, 0x353535),
        (0xD4D4D4, 0x3B3B3B),
        (0xCECECE, 0x404040),
        (0xCDCDCD, 0xCDCDCD),
        (0xD1CDCD, 0x434040),
        (0xCFCDCD, 0xCFCDCD),
        (0xE8F0FE, 0x212732),
        (0xFEF7E0, 0x25210F),
        (0xFCE8E6, 0x332524),
        (0xE6F4EA, 0x1E2821),
        (0xF5F5DC, 0x242512),
        (0xFFE4C4, 0x39280F),
        (0xFFD0D0, 0x4F2B2D),
        (0xE0FFE0, 0x0E2610),
        (0xFFEB3B, 0x382C00),
        (0xFFFF00, 0x2D2400),
        (0x00FFFF, 0x00FFFF),
        (0xA0C4FF, 0xA0C4FF),
        (0x808080, 0x808080),
        (0x1A73E8, 0x1A73E8),
        (0xF0F0F0, 0x262626),
        (0xF1F1F1, 0x252525),
        (0xF2F2F2, 0x252525),
        (0xF3F3F3, 0x242424),
        (0xF4F4F4, 0x232323),
        (0xF5F5F5, 0x222222),
        (0xF6F6F6, 0x222222),
        (0xF7F7F7, 0x212121),
        (0xF8F8F8, 0x202020),
        (0xF9F9F9, 0x121212),
        (0xFBFBFB, 0x121212),
        (0xFCFCFC, 0x121212),
        (0xFDFDFD, 0x1D1D1D),
        (0xFEFEFE, 0x121212),
    ];

    #[test]
    fn a_site_is_its_exact_lowercase_host() {
        assert_eq!(
            site_of("https://Docs.Example.com/a?b#c").as_deref(),
            Some("docs.example.com")
        );
        assert_eq!(
            site_of("http://user:pw@example.com:8080/").as_deref(),
            Some("example.com")
        );
        assert_eq!(site_of("http://[::1]:3000/").as_deref(), Some("[::1]"));
        assert_eq!(site_of("file:///tmp/a.html"), None);
        assert_eq!(site_of("ardia://settings"), None);
        assert_eq!(site_of("https://"), None);
        assert_eq!(site_of(&format!("https://{}.com/", "a".repeat(260))), None);
    }

    #[test]
    fn the_default_is_off_and_dark_mode_is_required() {
        let state = state_with(false, &[]);
        assert!(!state.settings.adaptive_dark_mode);
        assert!(!adapts(&state, "https://example.com/", true));
        let on = state_with(true, &[]);
        assert!(adapts(&on, "https://example.com/", true));
        assert!(adapts(&on, "file:///tmp/page.html", true));
        assert!(!adapts(&on, "https://example.com/", false));
        assert!(!adapts(&on, "ardia://settings", true));
        assert!(!adapts(&on, "chrome-extension://abc/popup.html", true));
    }

    #[test]
    fn a_site_choice_beats_the_default_both_ways() {
        let state = state_with(true, &[("off.example", false), ("on.example", true)]);
        assert_eq!(site_choice(&state, "https://off.example/"), SiteChoice::Off);
        assert!(!adapts(&state, "https://off.example/x", true));
        let off = state_with(false, &[("on.example", true)]);
        assert!(adapts(&off, "https://on.example/", true));
        assert!(!adapts(&off, "https://other.example/", true));
    }

    #[test]
    fn toggling_a_site_back_to_the_default_forgets_it() {
        let state = state_with(true, &[]);
        let (patch, on) = toggle_site_patch(&state, "https://news.example/").unwrap();
        assert!(!on);
        assert_eq!(
            patch.get(SITES_KEY),
            Some(&serde_json::json!({"news.example": false}))
        );
        let chosen = state_with(true, &[("news.example", false)]);
        let (patch, on) = toggle_site_patch(&chosen, "https://news.example/").unwrap();
        assert!(on);
        assert_eq!(patch.get(SITES_KEY), Some(&serde_json::json!({})));
        assert_eq!(
            toggle_site_patch(&state, "ardia://settings"),
            Err(ToggleSiteError::InvalidSite)
        );
    }

    #[test]
    fn the_site_list_is_capped_for_new_sites_only() {
        let sites: Vec<(String, bool)> = (0..MAX_SITES)
            .map(|i| (format!("s{i}.example"), true))
            .collect();
        let refs: Vec<(&str, bool)> = sites.iter().map(|(s, on)| (s.as_str(), *on)).collect();
        let full = state_with(false, &refs);
        assert_eq!(
            toggle_site_patch(&full, "https://new.example/"),
            Err(ToggleSiteError::LimitReached)
        );
        assert!(toggle_site_patch(&full, "https://s1.example/").is_ok());
    }

    #[test]
    fn saved_and_synced_site_lists_are_normalized_before_use() {
        let mut sites = IndexMap::from([
            ("bad host/".to_owned(), true),
            ("UPPER.EXAMPLE".to_owned(), false),
            ("upper.example".to_owned(), true),
        ]);
        sites.extend((1..MAX_SITES).map(|i| (format!("s{i}.example"), true)));
        sites.insert("overflow.example".to_owned(), false);
        let raw = serde_json::json!({ (SITES_KEY): sites });
        let loaded = Settings::from_value(Some(&raw));
        let mut patched = Settings::default();
        let patch = SettingsPatch::new().set(SITES_KEY, &raw[SITES_KEY]);
        assert!(
            patched
                .apply(&mut SettingsMeta::default(), &patch, true, false)
                .rejected
                .is_empty()
        );
        let sites = &loaded.adaptive_dark_mode_sites;
        assert_eq!(sites, &patched.adaptive_dark_mode_sites);
        assert_eq!(sites.len(), MAX_SITES);
        assert!(!sites.contains_key("bad host/"));
        assert_eq!(sites.get("upper.example"), Some(&true));
        assert!(!sites.contains_key("UPPER.EXAMPLE"));
        assert!(!sites.contains_key("overflow.example"));
    }
}

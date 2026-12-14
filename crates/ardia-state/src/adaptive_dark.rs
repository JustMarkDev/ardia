use ardia_theme::RgbaColor;
use indexmap::IndexMap;

use crate::model::PageEngine;
use crate::settings::SettingsPatch;
use crate::state::BrowserState;
use crate::tabs::Tab;

pub const MAX_SITES: usize = 4096;
pub const MAX_HOST_BYTES: usize = 253;
pub const SITES_KEY: &str = "adaptiveDarkModeSites";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiteChoice {
    Default,
    On,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToggleSiteError {
    InvalidSite,
    LimitReached,
}

pub fn site_of(url: &str) -> Option<String> {
    let lower = url.trim().to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let host = if host.starts_with('[') {
        format!("{}]", host.split(']').next()?)
    } else {
        host.split(':').next()?.to_owned()
    };
    valid_site(&host).then_some(host)
}

pub fn valid_site(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= MAX_HOST_BYTES
        && host.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':' | b'[' | b']')
        })
}

pub fn covers_url(url: &str) -> bool {
    ardia_browsing_core::url::is_web_url(url)
}

pub fn site_choice(state: &BrowserState, url: &str) -> SiteChoice {
    let Some(site) = site_of(url) else {
        return SiteChoice::Default;
    };
    match state.settings.adaptive_dark_mode_sites.get(&site) {
        Some(true) => SiteChoice::On,
        Some(false) => SiteChoice::Off,
        None => SiteChoice::Default,
    }
}

pub fn chosen_for(state: &BrowserState, url: &str) -> bool {
    match site_choice(state, url) {
        SiteChoice::On => true,
        SiteChoice::Off => false,
        SiteChoice::Default => state.settings.adaptive_dark_mode,
    }
}

pub fn adapts(state: &BrowserState, url: &str, app_dark: bool) -> bool {
    app_dark && covers_url(url) && chosen_for(state, url)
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

const BACKGROUND_BRIGHTNESS_THRESHOLD: u32 = 205;
const NEAR_BLACK_GRAY: f32 = 32.0 / 255.0;
const SURFACE_GRAY: f32 = 18.0 / 255.0;
const LAB_SIGMA: f32 = 6.0 / 29.0;
const LAB_SIGMA2: f32 = 36.0 / 841.0;
const LAB_SIGMA3: f32 = 216.0 / 24389.0;
const LAB_OFFSET: f32 = 4.0 / 29.0;
const D50: [f32; 3] = [0.964212, 1.0, 0.825188];
const D65: [f32; 3] = [0.950_428_55, 1.0, 1.088_900_4];
const BRADFORD: Matrix = [
    [0.8951, 0.2664, -0.1614],
    [-0.7502, 1.7135, 0.0367],
    [0.0389, 0.0685, 1.0296],
];
const SRGB_TO_XYZ_D65: Matrix = [
    [0.412_386_42, 0.357_591_5, 0.180_450_56],
    [0.212_636_77, 0.715_183, 0.072_180_22],
    [0.019_330_615, 0.119_197_12, 0.950_372_93],
];

type Matrix = [[f32; 3]; 3];

pub fn darkened_background(color: RgbaColor) -> RgbaColor {
    let rgb = [color.r, color.g, color.b].map(|c| c.clamp(0.0, 1.0));
    let [r8, g8, b8] = rgb.map(|c| (c * 255.0).round() as u32);
    if (r8 * 299 + g8 * 587 + b8 * 114) / 1000 <= BACKGROUND_BRIGHTNESS_THRESHOLD {
        return color;
    }
    let to_xyz = srgb_to_xyz_d50();
    let mut lab = xyz_to_lab(mul(&to_xyz, rgb.map(to_linear)));
    lab[0] = (110.0 - lab[0]).min(100.0);
    let [r, g, b] = mul(&invert(&to_xyz), lab_to_xyz(lab)).map(from_linear);
    let even = |x: f32, y: f32| (x - y).abs() < f32::EPSILON;
    if even(r, g) && even(r, b) && r < NEAR_BLACK_GRAY && r > SURFACE_GRAY {
        RgbaColor::new(SURFACE_GRAY, SURFACE_GRAY, SURFACE_GRAY, color.a)
    } else {
        RgbaColor::new(r, g, b, color.a)
    }
}

fn to_linear(u: f32) -> f32 {
    if u < 0.04045 {
        u / 12.92
    } else {
        ((u + 0.055) / 1.055).powf(2.4)
    }
    .clamp(0.0, 1.0)
}

fn from_linear(u: f32) -> f32 {
    if u < 0.003_130_8 {
        12.92 * u
    } else {
        1.055 * u.powf(1.0 / 2.4) - 0.055
    }
    .clamp(0.0, 1.0)
}

fn srgb_to_xyz_d50() -> Matrix {
    let src = mul(&BRADFORD, D65);
    let dst = mul(&BRADFORD, D50);
    let scale = [
        [dst[0] / src[0], 0.0, 0.0],
        [0.0, dst[1] / src[1], 0.0],
        [0.0, 0.0, dst[2] / src[2]],
    ];
    compose(
        &compose(&invert(&BRADFORD), &compose(&scale, &BRADFORD)),
        &SRGB_TO_XYZ_D65,
    )
}

fn xyz_to_lab(xyz: [f32; 3]) -> [f32; 3] {
    let f = |x: f32| {
        if x > LAB_SIGMA3 {
            x.cbrt()
        } else {
            x / (3.0 * LAB_SIGMA2) + LAB_OFFSET
        }
    };
    let [fx, fy, fz] = [f(xyz[0] / D50[0]), f(xyz[1] / D50[1]), f(xyz[2] / D50[2])];
    [
        (116.0 * fy - 16.0).clamp(0.0, 100.0),
        (500.0 * (fx - fy)).clamp(-128.0, 128.0),
        (200.0 * (fy - fz)).clamp(-128.0, 128.0),
    ]
}

fn lab_to_xyz(lab: [f32; 3]) -> [f32; 3] {
    let inv = |x: f32| {
        if x > LAB_SIGMA {
            x * x * x
        } else {
            3.0 * LAB_SIGMA2 * (x - LAB_OFFSET)
        }
    };
    let l = (lab[0].clamp(0.0, 100.0) + 16.0) / 116.0;
    let a = lab[1].clamp(-128.0, 128.0);
    let b = lab[2].clamp(-128.0, 128.0);
    [
        inv(l + a * 0.002) * D50[0],
        inv(l) * D50[1],
        inv(l - b * 0.005) * D50[2],
    ]
}

fn mul(m: &Matrix, v: [f32; 3]) -> [f32; 3] {
    m.map(|row| row[0] * v[0] + (row[1] * v[1] + row[2] * v[2]))
}

fn compose(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|i| {
        std::array::from_fn(|j| a[i][0] * b[0][j] + (a[i][1] * b[1][j] + a[i][2] * b[2][j]))
    })
}

fn invert(m: &Matrix) -> Matrix {
    let at = |r: usize, c: usize| f64::from(m[r][c]);
    let cofactor = |r: usize, c: usize| {
        let (r0, r1) = ((r + 1) % 3, (r + 2) % 3);
        let (c0, c1) = ((c + 1) % 3, (c + 2) % 3);
        at(r0, c0) * at(r1, c1) - at(r0, c1) * at(r1, c0)
    };
    let det = (0..3).map(|c| at(0, c) * cofactor(0, c)).sum::<f64>();
    std::array::from_fn(|i| std::array::from_fn(|j| (cofactor(j, i) / det) as f32))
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
    for (mut site, on) in sites {
        if !valid_site(&site) {
            continue;
        }
        site.make_ascii_lowercase();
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

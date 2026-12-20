use ardia_theme::RgbaColor;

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

#[must_use]
pub fn site_of(url: &str) -> Option<String> {
    let lower = url.trim().to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = rest.get(..end)?;
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let host = if host.starts_with('[') {
        format!("{}]", host.split(']').next()?)
    } else {
        host.split(':').next()?.to_owned()
    };
    valid_site(&host).then_some(host)
}

#[must_use]
pub fn valid_site(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= MAX_HOST_BYTES
        && host.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':' | b'[' | b']')
        })
}

#[must_use]
pub fn normalize_site(site: &str) -> Option<String> {
    valid_site(site).then(|| site.to_ascii_lowercase())
}

#[must_use]
pub fn covers_url(url: &str) -> bool {
    crate::url::is_web_url(url)
}

#[must_use]
pub fn site_choice_for(url: &str, lookup: impl FnOnce(&str) -> Option<bool>) -> SiteChoice {
    let Some(site) = site_of(url) else {
        return SiteChoice::Default;
    };
    match lookup(&site) {
        Some(true) => SiteChoice::On,
        Some(false) => SiteChoice::Off,
        None => SiteChoice::Default,
    }
}

#[must_use]
pub fn chosen_for(url: &str, everywhere: bool, lookup: impl FnOnce(&str) -> Option<bool>) -> bool {
    match site_choice_for(url, lookup) {
        SiteChoice::On => true,
        SiteChoice::Off => false,
        SiteChoice::Default => everywhere,
    }
}

#[must_use]
pub fn adapts(
    url: &str,
    app_dark: bool,
    everywhere: bool,
    lookup: impl FnOnce(&str) -> Option<bool>,
) -> bool {
    app_dark && covers_url(url) && chosen_for(url, everywhere, lookup)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteToggle {
    pub site: String,
    pub on: bool,
    pub kept: Option<bool>,
}

pub fn toggle_site(
    url: &str,
    everywhere: bool,
    stored_sites: usize,
    lookup: impl FnOnce(&str) -> Option<bool>,
) -> Result<SiteToggle, ToggleSiteError> {
    let site = site_of(url).ok_or(ToggleSiteError::InvalidSite)?;
    let stored = lookup(&site);
    let on = !stored.unwrap_or(everywhere);
    let kept = (on != everywhere).then_some(on);
    if kept.is_some() && stored.is_none() && stored_sites >= MAX_SITES {
        return Err(ToggleSiteError::LimitReached);
    }
    Ok(SiteToggle { site, on, kept })
}

const BACKGROUND_BRIGHTNESS_THRESHOLD: u32 = 205;
const NEAR_BLACK_GRAY: f32 = 32.0 / 255.0;
const SURFACE_GRAY: f32 = 18.0 / 255.0;
const LAB_SIGMA: f32 = 6.0 / 29.0;
const LAB_SIGMA2: f32 = 36.0 / 841.0;
const LAB_SIGMA3: f32 = 216.0 / 24389.0;
const LAB_OFFSET: f32 = 4.0 / 29.0;
const D50: [f32; 3] = [0.964_212, 1.0, 0.825_188];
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

#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn darkened_background(color: RgbaColor) -> RgbaColor {
    let rgb = [color.r, color.g, color.b].map(|c| c.clamp(0.0, 1.0));
    let [r8, g8, b8] = rgb.map(|c| (c * 255.0).round() as u32);
    if (r8 * 299 + g8 * 587 + b8 * 114) / 1000 <= BACKGROUND_BRIGHTNESS_THRESHOLD {
        return color;
    }
    let to_xyz = srgb_to_xyz_d50();
    let [lum, lab_a, lab_b] = xyz_to_lab(mul(&to_xyz, rgb.map(to_linear)));
    let darkened_lab = [(110.0 - lum).min(100.0), lab_a, lab_b];
    let [red, green, blue] = mul(&invert(&to_xyz), lab_to_xyz(darkened_lab)).map(from_linear);
    let even = |x: f32, y: f32| (x - y).abs() < f32::EPSILON;
    if even(red, green) && even(red, blue) && red < NEAR_BLACK_GRAY && red > SURFACE_GRAY {
        RgbaColor::new(SURFACE_GRAY, SURFACE_GRAY, SURFACE_GRAY, color.a)
    } else {
        RgbaColor::new(red, green, blue, color.a)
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
    let [s0, s1, s2] = mul(&BRADFORD, D65);
    let [d0, d1, d2] = mul(&BRADFORD, D50);
    let scale = [
        [d0 / s0, 0.0, 0.0],
        [0.0, d1 / s1, 0.0],
        [0.0, 0.0, d2 / s2],
    ];
    compose(
        &compose(&invert(&BRADFORD), &compose(&scale, &BRADFORD)),
        &SRGB_TO_XYZ_D65,
    )
}

fn xyz_to_lab([x, y, z]: [f32; 3]) -> [f32; 3] {
    let f = |v: f32| {
        if v > LAB_SIGMA3 {
            v.cbrt()
        } else {
            v / (3.0 * LAB_SIGMA2) + LAB_OFFSET
        }
    };
    let [white_x, white_y, white_z] = D50;
    let [fx, fy, fz] = [f(x / white_x), f(y / white_y), f(z / white_z)];
    [
        (116.0 * fy - 16.0).clamp(0.0, 100.0),
        (500.0 * (fx - fy)).clamp(-128.0, 128.0),
        (200.0 * (fy - fz)).clamp(-128.0, 128.0),
    ]
}

fn lab_to_xyz([l_raw, a_raw, b_raw]: [f32; 3]) -> [f32; 3] {
    let inv = |v: f32| {
        if v > LAB_SIGMA {
            v * v * v
        } else {
            3.0 * LAB_SIGMA2 * (v - LAB_OFFSET)
        }
    };
    let [white_x, white_y, white_z] = D50;
    let l = (l_raw.clamp(0.0, 100.0) + 16.0) / 116.0;
    let a = a_raw.clamp(-128.0, 128.0);
    let b = b_raw.clamp(-128.0, 128.0);
    [
        inv(l + a * 0.002) * white_x,
        inv(l) * white_y,
        inv(l - b * 0.005) * white_z,
    ]
}

fn mul(m: &Matrix, [v0, v1, v2]: [f32; 3]) -> [f32; 3] {
    m.map(|[r0, r1, r2]| r0 * v0 + (r1 * v1 + r2 * v2))
}

fn compose(a: &Matrix, b: &Matrix) -> Matrix {
    let [[b00, b01, b02], [b10, b11, b12], [b20, b21, b22]] = *b;
    a.map(|[a0, a1, a2]| {
        [
            a0 * b00 + (a1 * b10 + a2 * b20),
            a0 * b01 + (a1 * b11 + a2 * b21),
            a0 * b02 + (a1 * b12 + a2 * b22),
        ]
    })
}

#[allow(clippy::cast_possible_truncation)]
fn invert(m: &Matrix) -> Matrix {
    let [[m00, m01, m02], [m10, m11, m12], [m20, m21, m22]] = m.map(|row| row.map(f64::from));
    let c00 = m11 * m22 - m12 * m21;
    let c01 = m12 * m20 - m10 * m22;
    let c02 = m10 * m21 - m11 * m20;
    let c10 = m21 * m02 - m22 * m01;
    let c11 = m22 * m00 - m20 * m02;
    let c12 = m20 * m01 - m21 * m00;
    let c20 = m01 * m12 - m02 * m11;
    let c21 = m02 * m10 - m00 * m12;
    let c22 = m00 * m11 - m01 * m10;
    let det = m00 * c00 + m01 * c01 + m02 * c02;
    [
        [(c00 / det) as f32, (c10 / det) as f32, (c20 / det) as f32],
        [(c01 / det) as f32, (c11 / det) as f32, (c21 / det) as f32],
        [(c02 / det) as f32, (c12 / det) as f32, (c22 / det) as f32],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_extraction_and_normalization_match_host_rules() {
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
        assert_eq!(
            normalize_site("UPPER.EXAMPLE").as_deref(),
            Some("upper.example")
        );
        assert_eq!(normalize_site("bad host/"), None);
    }

    #[test]
    fn site_choices_and_darkening_apply_policy_cleanly() {
        assert!(adapts("https://example.com/", true, true, |_| None));
        assert!(!adapts("https://example.com/", false, true, |_| None));
        assert!(!adapts("https://example.com/", true, true, |_| Some(false)));
        assert!(adapts("https://example.com/", true, false, |_| Some(true)));
        assert_eq!(
            darkened_background(RgbaColor::WHITE).to_hex_rgb(),
            "#121212"
        );
        let dark = RgbaColor::hex(0x000D_1117);
        assert_eq!(darkened_background(dark), dark);
    }

    #[test]
    fn toggling_a_site_stores_only_what_differs_from_everywhere() {
        let url = "https://Docs.Example.com/a";
        let flipped = toggle_site(url, true, 0, |_| None);
        assert_eq!(
            flipped,
            Ok(SiteToggle {
                site: "docs.example.com".into(),
                on: false,
                kept: Some(false),
            })
        );
        let back = toggle_site(url, true, 1, |_| Some(false));
        assert_eq!(back.map(|t| (t.on, t.kept)), Ok((true, None)));
        assert_eq!(
            toggle_site(url, false, MAX_SITES, |_| None),
            Err(ToggleSiteError::LimitReached)
        );
        assert_eq!(
            toggle_site(url, false, MAX_SITES, |_| Some(true)).map(|t| t.kept),
            Ok(None)
        );
        assert_eq!(
            toggle_site("ardia://settings", true, 0, |_| None),
            Err(ToggleSiteError::InvalidSite)
        );
    }
}

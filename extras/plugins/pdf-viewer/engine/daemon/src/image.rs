use std::io::Write;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Theme {
    Paper,
    Sepia,
    Dark,
    Invert,
}

const DARK_SURFACE: [f32; 3] = [26.0, 27.0, 30.0];
const DARK_INK: [f32; 3] = [230.0, 232.0, 236.0];

impl Theme {
    pub fn parse(s: Option<&str>) -> Result<Theme, String> {
        match s.unwrap_or("paper") {
            "paper" | "light" => Ok(Theme::Paper),
            "sepia" => Ok(Theme::Sepia),
            "dark" => Ok(Theme::Dark),
            "invert" => Ok(Theme::Invert),
            other => Err(format!(
                "unknown theme `{other}` (paper, light, sepia, dark or invert)"
            )),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Theme::Paper => "paper",
            Theme::Sepia => "sepia",
            Theme::Dark => "dark",
            Theme::Invert => "invert",
        }
    }

    pub fn apply(self, rgba: &mut [u8]) {
        match self {
            Theme::Paper => {}
            Theme::Sepia => {
                let lut = sepia_luts();
                for px in rgba.as_chunks_mut::<4>().0 {
                    px[0] = lut[0][px[0] as usize];
                    px[1] = lut[1][px[1] as usize];
                    px[2] = lut[2][px[2] as usize];
                }
            }
            Theme::Invert => {
                for px in rgba.as_chunks_mut::<4>().0 {
                    px[0] = 255 - px[0];
                    px[1] = 255 - px[1];
                    px[2] = 255 - px[2];
                }
            }
            Theme::Dark => {
                let grey = dark_grey_lut();
                for px in rgba.as_chunks_mut::<4>().0 {
                    if px[0] == px[1] && px[1] == px[2] {
                        let out = grey[px[0] as usize];
                        px[..3].copy_from_slice(&out);
                    } else {
                        let out = dark_pixel([px[0], px[1], px[2]]);
                        px[..3].copy_from_slice(&out);
                    }
                }
            }
        }
    }

    pub fn apply_one(self, rgba: [u8; 4]) -> [u8; 4] {
        let mut px = rgba;
        self.apply(&mut px);
        px
    }
}

fn sepia_luts() -> [[u8; 256]; 3] {
    let factors = [0.97f32, 0.94, 0.88];
    let mut out = [[0u8; 256]; 3];
    for (c, f) in factors.iter().enumerate() {
        for (v, slot) in out[c].iter_mut().enumerate() {
            *slot = (v as f32 * f).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

fn dark_grey_lut() -> [[u8; 3]; 256] {
    let mut out = [[0u8; 3]; 256];
    for (v, slot) in out.iter_mut().enumerate() {
        *slot = dark_map([1.0 - v as f32 / 255.0; 3]);
    }
    out
}

fn dark_map(inverted: [f32; 3]) -> [u8; 3] {
    let mut out = [0u8; 3];
    for c in 0..3 {
        out[c] = (DARK_SURFACE[c] + (DARK_INK[c] - DARK_SURFACE[c]) * inverted[c])
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    out
}

fn dark_pixel(rgb: [u8; 3]) -> [u8; 3] {
    let [r, g, b] = rgb.map(|v| v as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    let s = if d == 0.0 {
        0.0
    } else {
        d / (1.0 - (2.0 * l - 1.0).abs())
    };
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    dark_map(hsl_to_rgb(h, s, 1.0 - l))
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [f32; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r + m, g + m, b + m]
}

pub fn solid(rgba: &[u8]) -> Option<[u8; 4]> {
    let first: [u8; 4] = rgba.get(..4)?.try_into().ok()?;
    rgba.as_chunks::<4>()
        .0
        .iter()
        .all(|p| *p == first)
        .then_some(first)
}

pub fn hex(c: [u8; 4]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

pub fn encode_bmp(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let row = (width as usize * 3).div_ceil(4) * 4;
    let image = row * height as usize;
    let mut out = Vec::with_capacity(54 + image);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((54 + image) as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(-(height as i32)).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(image as u32).to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    let pad = row - width as usize * 3;
    for line in rgba.chunks_exact(width as usize * 4).take(height as usize) {
        for px in line.as_chunks::<4>().0 {
            out.extend_from_slice(&[px[2], px[1], px[0]]);
        }
        out.extend(std::iter::repeat_n(0u8, pad));
    }
    out
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    let written = f.write_all(bytes);
    drop(f);
    if let Err(e) = written.and_then(|_| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

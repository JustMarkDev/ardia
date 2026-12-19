use ardia_state::platform_copy::PLATFORM;
use qrcodegen::{QrCode, QrCodeEcc};

use crate::sync_engine::recovery_kit::{
    STEPS, WARNING, hidden_words, intro_on, moving_text_on, moving_title_on,
};

const PAGE_W: f64 = 612.0;
const PAGE_H: f64 = 792.0;
const MARGIN: f64 = 60.0;
const QR_SIDE: f64 = 112.0;
const QUIET: usize = 4;

enum Mark<'a> {
    Text(f64, f64, f64, &'static str, f64, &'a [u8]),
    Box(f64, f64),
    Code(f64),
}

fn win_ansi(text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| match c {
            '›' => b'>',
            '‹' => b'<',
            '‘' | '’' => b'\'',
            '“' | '”' => b'"',
            '–' | '—' => b'-',
            '•' => b'*',
            ' '..='~' | '\u{a0}'..='\u{ff}' => c as u8,
            _ => b'?',
        })
        .collect()
}

fn wrap(text: &str, size: f64, width: f64) -> Vec<Vec<u8>> {
    let max_chars = ((width / (size * 0.52)).floor() as usize).max(1);
    let mut lines: Vec<Vec<u8>> = Vec::new();
    for word in win_ansi(text).split(|&b| b == b' ') {
        match lines.last_mut() {
            Some(line) if line.len() + 1 + word.len() <= max_chars => {
                line.push(b' ');
                line.extend_from_slice(word);
            }
            _ if word.is_empty() => {}
            _ => lines.push(word.to_vec()),
        }
    }
    lines
}

fn qr_of(words: &[String]) -> Option<QrCode> {
    QrCode::encode_binary(words.join(" ").as_bytes(), QrCodeEcc::Medium).ok()
}

fn quiet_dark(code: &QrCode, x: usize, y: usize) -> bool {
    let size = code.size() as usize;
    (QUIET..size + QUIET).contains(&x)
        && (QUIET..size + QUIET).contains(&y)
        && code.get_module((x - QUIET) as i32, (y - QUIET) as i32)
}

pub fn created_date(at_ms: i64) -> String {
    jiff::Timestamp::from_millisecond(at_ms)
        .map(|at| {
            at.to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime("%B %-d, %Y")
                .to_string()
        })
        .unwrap_or_default()
}

fn png_of(image: &image::GrayImage) -> Option<Vec<u8>> {
    let mut png = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|problem| log::warn!("recovery kit image failed: {problem}"))
        .ok()?;
    Some(png.into_inner())
}

pub fn qr_png(words: &[String], scale: f64) -> Option<Vec<u8>> {
    let code = qr_of(words)?;
    let scale = scale.round().max(1.0) as u32;
    let side = (code.size() as usize + QUIET * 2) as u32 * scale;
    let image = image::GrayImage::from_fn(side, side, |x, y| {
        let dark = quiet_dark(&code, (x / scale) as usize, (y / scale) as usize);
        image::Luma([if dark { 0 } else { 255 }])
    });
    png_of(&image)
}

fn emit_block(
    y: &mut f64,
    emit: &mut impl FnMut(Mark<'_>),
    text: &str,
    style: (&'static str, f64, f64),
    bounds: (f64, f64),
    gap: f64,
) {
    let (font, size, grey) = style;
    for line in wrap(text, size, bounds.1) {
        emit(Mark::Text(bounds.0, *y, size, font, grey, &line));
        *y += (size * 1.2).ceil();
    }
    *y += gap;
}

fn visit_layout(words: &[String], date: &str, device: &str, mut emit: impl FnMut(Mark<'_>)) {
    let width = PAGE_W - MARGIN * 2.0;
    let full = (MARGIN, width);
    let mut y = 64.0;
    emit_block(
        &mut y,
        &mut emit,
        "Ardia Recovery Kit",
        ("F1", 26.0, 0.1),
        full,
        4.0,
    );
    emit_block(
        &mut y,
        &mut emit,
        &format!("Created {date} on {device}"),
        ("F2", 12.0, 0.4),
        full,
        26.0,
    );
    emit_block(
        &mut y,
        &mut emit,
        intro_on(PLATFORM),
        ("F2", 13.0, 0.1),
        full,
        10.0,
    );
    for (i, step) in STEPS.iter().enumerate() {
        emit_block(
            &mut y,
            &mut emit,
            &format!("{}.  {step}", i + 1),
            ("F2", 13.0, 0.1),
            (MARGIN + 8.0, width - 8.0),
            4.0,
        );
    }
    let (box_top, box_h) = (y + 18.0, 6.0 * 26.0 + 30.0);
    emit(Mark::Box(box_top, box_h));
    let col_w = (width - 36.0) / 4.0;
    for (i, word) in words.iter().enumerate() {
        let x = MARGIN + 18.0 + (i / 6) as f64 * col_w;
        let row = box_top + 15.0 + (i % 6) as f64 * 26.0;
        emit(Mark::Text(
            x,
            row + 3.0,
            10.0,
            "F2",
            0.4,
            (i + 1).to_string().as_bytes(),
        ));
        emit(Mark::Text(x + 20.0, row, 14.0, "F3", 0.1, &win_ansi(word)));
    }
    let code_top = box_top + box_h + 22.0;
    emit(Mark::Code(code_top));
    y = code_top + 18.0;
    let beside = (MARGIN + QR_SIDE + 18.0, width - QR_SIDE - 18.0);
    emit_block(
        &mut y,
        &mut emit,
        moving_title_on(PLATFORM),
        ("F1", 12.0, 0.1),
        beside,
        4.0,
    );
    emit_block(
        &mut y,
        &mut emit,
        moving_text_on(PLATFORM),
        ("F2", 12.0, 0.4),
        beside,
        8.0,
    );
    y = y.max(code_top + QR_SIDE) + 26.0;
    emit_block(&mut y, &mut emit, WARNING, ("F2", 11.0, 0.4), full, 8.0);
}

pub fn pdf(words: &[String], date: &str, device: &str) -> Vec<u8> {
    let Some(code) = qr_of(words) else {
        return Vec::new();
    };
    let side = code.size() as usize + QUIET * 2;
    let mut qr_bits = Vec::new();
    for y in 0..side {
        let row: Vec<bool> = (0..side).map(|x| !quiet_dark(&code, x, y)).collect();
        qr_bits.extend(row.chunks(8).map(|chunk| {
            chunk
                .iter()
                .enumerate()
                .fold(0u8, |acc, (i, &light)| acc | (u8::from(light) << (7 - i)))
        }));
    }
    let mut content = Vec::new();
    visit_layout(words, date, device, |mark| match mark {
        Mark::Text(x, top, size, font, grey, text) => {
            let y = PAGE_H - top - size * 0.95;
            content.extend(format!("BT {grey} g /{font} {size} Tf {x:.2} {y:.2} Td (").bytes());
            for &b in text {
                if matches!(b, b'(' | b')' | b'\\') {
                    content.push(b'\\');
                }
                content.push(b);
            }
            content.extend(b") Tj ET\n");
        }
        Mark::Box(top, h) => {
            let (w, y) = (PAGE_W - MARGIN * 2.0, PAGE_H - top - h);
            content.extend(
                format!("q 0.96 g 0.82 G 1 w {MARGIN:.2} {y:.2} {w:.2} {h:.2} re B Q\n").bytes(),
            );
        }
        Mark::Code(top) => {
            let y = PAGE_H - top - QR_SIDE;
            content.extend(
                format!("q {QR_SIDE} 0 0 {QR_SIDE} {MARGIN:.2} {y:.2} cm /Code Do Q\n").bytes(),
            );
        }
    });
    let font = |n: &str| {
        format!("<< /Type /Font /Subtype /Type1 /BaseFont /{n} /Encoding /WinAnsiEncoding >>")
            .into_bytes()
    };
    let stream = |dict: String, data: &[u8]| {
        [
            format!("<< {dict}/Length {} >>\nstream\n", data.len()).as_bytes(),
            data,
            b"\nendstream",
        ]
        .concat()
    };
    let objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W} {PAGE_H}] /Resources << /Font << /F1 4 0 R /F2 5 0 R /F3 6 0 R >> /XObject << /Code 8 0 R >> >> /Contents 7 0 R >>").into_bytes(),
        font("Helvetica-Bold"),
        font("Helvetica"),
        font("Courier-Bold"),
        stream(String::new(), &content),
        stream(
            format!("/Type /XObject /Subtype /Image /Width {side} /Height {side} /ColorSpace /DeviceGray /BitsPerComponent 1 /Interpolate false "),
            &qr_bits,
        ),
    ];
    let mut out = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = Vec::with_capacity(objects.len());
    for (i, obj) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).bytes());
        out.extend(obj);
        out.extend(b"\nendobj\n");
    }
    let (xref, count) = (out.len(), objects.len() + 1);
    out.extend(format!("xref\n0 {count}\n0000000000 65535 f \n").bytes());
    for off in offsets {
        out.extend(format!("{off:010} 00000 n \n").bytes());
    }
    out.extend(
        format!("trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").bytes(),
    );
    out
}

pub fn preview_png(width: f64, scale: f64, date: &str, device: &str) -> Option<Vec<u8>> {
    let (pw, ph) = (
        (width * scale) as u32,
        (width * PAGE_H / PAGE_W * scale) as u32,
    );
    if pw == 0 || ph == 0 {
        return None;
    }
    let k = f64::from(pw) / PAGE_W;
    let mut image = image::GrayImage::from_pixel(pw, ph, image::Luma([255]));
    let mut fill = |x: f64, top: f64, w: f64, h: f64, level: f64| {
        let (x0, y0) = ((x * k) as u32, (top * k) as u32);
        let (x1, y1) = (
            ((x + w) * k).ceil() as u32,
            ((top + h) * k).ceil().max(top * k + 1.0) as u32,
        );
        for py in y0..y1.min(ph) {
            for px in x0..x1.min(pw) {
                image.put_pixel(px, py, image::Luma([(level * 255.0) as u8]));
            }
        }
    };
    visit_layout(&hidden_words(), date, device, |mark| match mark {
        Mark::Text(x, top, size, _, grey, text) => {
            fill(
                x,
                top + size * 0.25,
                text.len() as f64 * size * 0.52,
                size * 0.6,
                0.55 + grey * 0.6,
            );
        }
        Mark::Box(top, h) => {
            let w = PAGE_W - MARGIN * 2.0;
            fill(MARGIN, top, w, h, 0.82);
            fill(MARGIN + 1.0, top + 1.0, w - 2.0, h - 2.0, 0.96);
        }
        Mark::Code(top) => {
            fill(MARGIN, top, QR_SIDE, QR_SIDE, 0.82);
            fill(
                MARGIN + 6.0,
                top + 6.0,
                QR_SIDE - 12.0,
                QR_SIDE - 12.0,
                0.92,
            );
            for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)] {
                let (cx, cy) = (
                    MARGIN + 6.0 + dx * (QR_SIDE - 40.0),
                    top + 6.0 + dy * (QR_SIDE - 40.0),
                );
                fill(cx, cy, 28.0, 28.0, 0.6);
                fill(cx + 4.0, cy + 4.0, 20.0, 20.0, 0.92);
                fill(cx + 8.0, cy + 8.0, 12.0, 12.0, 0.6);
            }
        }
    });
    png_of(&image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync_engine::recovery_kit::png_size;

    #[test]
    fn the_portable_pdf_is_a_well_formed_letter_page() {
        let words: Vec<String> = (1..=24).map(|i| format!("word{i}")).collect();
        let pdf = pdf(&words, "November 26, 2026", "Ann’s (Work) PC\\");
        let has = |needle: &str| pdf.windows(needle.len()).any(|w| w == needle.as_bytes());
        assert!(pdf.starts_with(b"%PDF-1.4\n") && pdf.ends_with(b"%%EOF\n"));
        assert!(has("/MediaBox [0 0 612 792]") && has("/Subtype /Image /Width 61 /Height 61"));
        assert!(has(
            "(Created November 26, 2026 on Ann's \\(Work\\) PC\\\\) Tj"
        ));
        assert!(has("(1.  Open Ardia > Settings > General > Sync,"));
        assert!(words.iter().all(|w| has(&format!("({w}) Tj"))));
        let tail = String::from_utf8_lossy(&pdf[pdf.len() - 64..]);
        let xref: usize = tail
            .split("startxref\n")
            .nth(1)
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let table = std::str::from_utf8(&pdf[xref..]).unwrap();
        assert!(table.starts_with("xref\n0 9\n"));
        for (i, entry) in table.lines().skip(3).take(8).enumerate() {
            let offset: usize = entry[..10].parse().unwrap();
            assert!(pdf[offset..].starts_with(format!("{} 0 obj\n", i + 1).as_bytes()));
        }
        assert!(created_date(i64::MAX).is_empty() && created_date(i64::MIN).is_empty());
        assert!(matches!(
            created_date(1_795_694_400_000).as_str(),
            "November 25, 2026" | "November 26, 2026" | "November 27, 2026"
        ));
        let png = qr_png(&words, 8.0).expect("qr");
        assert_eq!(png_size(&png), Some((61 * 8, 61 * 8)));
        let code = image::load_from_memory(&png).unwrap().to_luma8();
        assert_eq!(
            (
                code.get_pixel(0, 0).0,
                code.get_pixel(31, 31).0,
                code.get_pixel(32, 32).0,
                code.get_pixel(88, 32).0
            ),
            ([255], [255], [0], [255])
        );
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../packages/sync/tests/fixtures/windows-interop");
        let manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("mac.json")).unwrap()).unwrap();
        let fixture_words: Vec<String> = manifest["words"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w.as_str().unwrap().to_owned())
            .collect();
        let mac_qr = image::load_from_memory(&qr_png(&fixture_words, 1.0).unwrap())
            .unwrap()
            .to_luma8();
        let expected = std::fs::read_to_string(dir.join("qr.txt"))
            .unwrap()
            .replace("\r\n", "\n");
        let rendered: String = (3..mac_qr.height() - 3)
            .map(|y| {
                (3..mac_qr.width() - 3)
                    .map(|x| {
                        if mac_qr.get_pixel(x, y).0[0] == 0 {
                            '1'
                        } else {
                            '0'
                        }
                    })
                    .collect::<String>()
                    + "\n"
            })
            .collect();
        assert_eq!(rendered, expected);
    }
}

use super::{folder_end, path_start};

fn url_text<const N: usize>(bytes: &[u8; N]) -> &str {
    for byte in bytes {
        kani::assume(matches!(byte, b'a' | b'/' | b'?'));
    }
    std::str::from_utf8(bytes).unwrap_or_default()
}

#[kani::proof]
#[kani::unwind(5)]
fn folder_cut_stays_inside_the_path() {
    let display_bytes: [u8; 4] = kani::any();
    let path_bytes: [u8; 3] = kani::any();
    let display = url_text(&display_bytes);
    let path = url_text(&path_bytes);
    if let Some(cut) = folder_end(display, path, "") {
        let start = path_start(display).unwrap();
        assert!(start <= cut && cut < display.len());
        assert_eq!(display.as_bytes()[cut], b'/');
        assert!(!display.as_bytes()[..=cut].contains(&b'?'));
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn path_start_is_a_slash_before_any_query() {
    let bytes: [u8; 3] = kani::any();
    let display = url_text(&bytes);
    match path_start(display) {
        Some(at) => {
            assert_eq!(display.as_bytes()[at], b'/');
            assert!(
                !display.as_bytes()[..at]
                    .iter()
                    .any(|b| matches!(b, b'/' | b'?'))
            );
        }
        None => assert!(!display.split('?').next().unwrap().contains('/')),
    }
}

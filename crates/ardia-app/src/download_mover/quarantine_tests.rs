use crate::download_mover::{
    MoveResult,
    tests::{Fixture, exists},
};

#[test]
fn moving_a_download_preserves_its_quarantine_attribute() {
    fn quarantine(path: &str, set: bool) -> bool {
        let c = std::ffi::CString::new(path).unwrap();
        let (k, v) = (c"com.apple.quarantine".as_ptr(), b"0083;00000000;Ardia;");
        unsafe {
            if set {
                libc::setxattr(c.as_ptr(), k, v.as_ptr().cast(), v.len(), 0, 0) == 0
            } else {
                libc::getxattr(c.as_ptr(), k, std::ptr::null_mut(), 0, 0, 0) > 0
            }
        }
    }

    let (f, m) = Fixture::start();
    let path = f.finished(&m, "report.pdf", "first");
    assert!(quarantine(&path, true));
    let moved = f.at("Downloads/Sorted/2026/report.pdf");
    let MoveResult::Moved { path: landed, .. } = m.move_download(&path, "~/Downloads/Sorted/2026")
    else {
        panic!("expected moved download");
    };
    assert_eq!(landed, moved);
    assert!(!exists(&path));
    assert!(quarantine(&landed, false));
}

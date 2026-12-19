//! `Pdf::repairs`: what reading a damaged file needed, and nothing for a sound one.

use crate::object::{ObjectIdentifier, Stream};
use crate::{Pdf, Repair};

/// A two-page file; `length` is the content stream's `/Length`, `count` the tree's `/Count`.
fn file(length: usize, count: usize, good_startxref: bool) -> Vec<u8> {
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!("<< /Type /Pages /Kids [3 0 R 4 0 R] /Count {count} >>"),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 5 0 R >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>".to_string(),
        format!("<< /Length {length} >>\nstream\n0 0 m 10 10 l S\nendstream"),
    ];
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f\r\n", objs.len() + 1).as_bytes());
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n\r\n").as_bytes());
    }
    let start = if good_startxref { xref } else { xref / 2 };
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

fn content(pdf: &Pdf) -> Option<Stream<'_>> {
    pdf.xref().get::<Stream<'_>>(ObjectIdentifier::new(5, 0))
}

#[test]
fn a_sound_file_needs_none() {
    let pdf = Pdf::new(file(15, 2, true)).unwrap();
    assert!(content(&pdf).is_some());
    assert_eq!(pdf.pages().len(), 2);
    assert_eq!(pdf.repairs(), vec![]);
}

#[test]
fn a_broken_xref_is_rebuilt() {
    let pdf = Pdf::new(file(15, 2, false)).unwrap();
    assert_eq!(pdf.pages().len(), 2);
    assert!(matches!(pdf.repairs().as_slice(), [Repair::XrefRebuilt { objects }] if *objects >= 5), "{:?}", pdf.repairs());
}

#[test]
fn a_wrong_stream_length_is_noted_once_read() {
    let pdf = Pdf::new(file(9, 2, true)).unwrap();
    assert_eq!(pdf.repairs(), vec![], "nothing is read at open");
    assert_eq!(content(&pdf).unwrap().raw_data().as_ref(), b"0 0 m 10 10 l S");
    let _ = content(&pdf);
    assert_eq!(pdf.repairs(), vec![Repair::StreamLength { count: 1 }]);
}

#[test]
fn a_lost_end_is_noted() {
    // The file's end is gone; an earlier section (with its own startxref) remains.
    let mut data = file(15, 2, true);
    data.extend_from_slice(b"% the next update was here, and its trailer\n");
    data.extend(std::iter::repeat_n(b'%', 2048));
    data.push(b'\n');
    let pdf = Pdf::new(data).unwrap();
    assert_eq!(pdf.pages().len(), 2);
    assert_eq!(pdf.repairs(), vec![Repair::Truncated]);
}

#[test]
fn a_page_tree_with_wrong_counts_is_walked() {
    let pdf = Pdf::new(file(15, 5, true)).unwrap();
    assert_eq!(pdf.pages().len(), 2);
    assert_eq!(pdf.repairs(), vec![Repair::PageTree { searched: false }]);
}

/// One page, encrypted (RC4, no password needed to open it).
const ENCRYPTED: &[u8] = b"%PDF-1.7\n%\xc3\xa2\xc3\xa3\xc3\x8f\xc3\x93\n1 0 obj\n<</Pages 2 0 R/Type/Catalog>>\nendobj\n2 0 obj\n<</Count 1/Kids[3 0 R]/Type/Pages>>\nendobj\n3 0 obj\n<</MediaBox[0 0 200 200]/Parent 2 0 R/Type/Page>>\nendobj\n4 0 obj\n<</Filter/Standard/P -4/O<77B8FB098022D3AB34237EA5643C08710EA5123FC5F88BF993A68CCA5F12B40F>/U<DFFC8B03B014C66ABF1A8DBEC4A1D87E00000000000000000000000000000000>/Length 128/V 2/R 3>>\nendobj\nxref\n0 5\n0000000000 65535 f\r\n0000000019 00000 n\r\n0000000064 00000 n\r\n0000000115 00000 n\r\n0000000180 00000 n\r\ntrailer\n<</Root 1 0 R/Encrypt 4 0 R/ID[<896E97EE51DE64A210CE39BE73848DB1> <6D84CC4B802603D6F12D40B996066E6E>]/Size 5>>\nstartxref\n376\n%%EOF\n";

#[test]
fn encryption_is_known_also_when_repaired() {
    assert!(!Pdf::new(file(15, 2, true)).unwrap().is_encrypted());
    let pdf = Pdf::new(ENCRYPTED.to_vec()).unwrap();
    assert!(pdf.is_encrypted());
    assert_eq!(pdf.repairs(), vec![]);
    // startxref pointing at the start of the file: the table is rebuilt by scanning.
    let at = ENCRYPTED.windows(9).rposition(|w| w == b"startxref").unwrap();
    let mut broken = ENCRYPTED[..at].to_vec();
    broken.extend_from_slice(b"startxref\n9\n%%EOF\n");
    let pdf = Pdf::new(broken).unwrap();
    assert!(matches!(pdf.repairs().as_slice(), [Repair::XrefRebuilt { .. }]));
    assert!(pdf.is_encrypted());
    assert_eq!(pdf.pages().len(), 1);
}

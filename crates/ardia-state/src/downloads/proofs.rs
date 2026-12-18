use super::*;

fn active(id: &str, received: f64, total: f64) -> Download {
    Download {
        id: DownloadId::new(id),
        url: String::new(),
        filename: String::new(),
        path: String::new(),
        state: DownloadState::Downloading,
        failure_reason: None,
        paused: false,
        dangerous: None,
        received,
        total,
        speed: 0.0,
        mime_type: String::new(),
        profile: None,
        off_the_record: None,
        staging: None,
        start_time: None,
        file: None,
        extra: Fields::new(),
    }
}

#[kani::proof]
#[kani::stub(std::hash::RandomState::new, crate::proofs::hash_seed)]
#[kani::unwind(3)]
fn individual_progress() {
    let received: f64 = kani::any();
    let total: f64 = kani::any();
    let row = std::mem::ManuallyDrop::new(active("a", received, total));
    let progress = row.progress();
    assert_eq!(progress.is_some(), total.is_finite() && total > 0.0);
    if let Some(p) = progress {
        assert!(p.is_finite() && (0.0..=1.0).contains(&p));
    }
}

#[kani::proof]
#[kani::stub(std::hash::RandomState::new, crate::proofs::hash_seed)]
#[kani::unwind(4)]
fn aggregate_progress() {
    let bytes: u8 = kani::any();
    let known: u8 = kani::any();
    kani::assume(known > 0);
    let list = std::mem::ManuallyDrop::new(DownloadList {
        items: vec![
            Arc::new(active("a", f64::from(bytes), 0.0)),
            Arc::new(active("b", f64::from(known), f64::from(known))),
        ],
        ..DownloadList::default()
    });
    assert_eq!(list.active_progress(), Some(1.0));
}

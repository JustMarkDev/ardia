use std::fmt;
use std::sync::Arc;

#[derive(Clone, Default)]
pub struct Written {
    last: Option<Arc<[u8]>>,
}

impl Written {
    pub fn holds(&self, bytes: &[u8]) -> bool {
        self.last.as_deref() == Some(bytes)
    }

    pub fn wrote(&mut self, bytes: &[u8]) {
        if !self.holds(bytes) {
            self.last = Some(Arc::from(bytes));
        }
    }

    pub fn forget(&mut self) {
        self.last = None;
    }
}

impl fmt::Debug for Written {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Written")
            .field("bytes", &self.last.as_ref().map(|bytes| bytes.len()))
            .finish()
    }
}

#[cfg(kani)]
mod proofs {
    use super::Written;

    #[kani::proof]
    #[kani::unwind(4)]
    fn a_skipped_write_only_repeats_what_the_disk_already_holds() {
        let mut written = Written::default();
        let mut disk: Option<[u8; 2]> = kani::any();
        for _ in 0..3 {
            let bytes: [u8; 2] = kani::any();
            let must_write: bool = kani::any();
            if !must_write && written.holds(&bytes) {
                assert_eq!(disk, Some(bytes));
                continue;
            }
            if kani::any() {
                disk = Some(bytes);
                written.wrote(&bytes);
            } else {
                written.forget();
                if kani::any() {
                    disk = kani::any();
                }
            }
        }
    }
}

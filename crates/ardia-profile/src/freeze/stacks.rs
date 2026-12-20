use std::sync::PoisonError;

use super::watch::RawStack;
use super::{IMAGES, Images, MAX_FRAMES};

#[path = "watch/walk.rs"]
pub(super) mod walk;

pub(super) fn set_images(images: Images) {
    *IMAGES.lock().unwrap_or_else(PoisonError::into_inner) = images;
}

impl RawStack {
    pub(super) fn push(&mut self, address: u64) -> bool {
        match self.addresses.get_mut(self.len) {
            Some(slot) => {
                *slot = address;
                self.len += 1;
                true
            }
            None => false,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }
}

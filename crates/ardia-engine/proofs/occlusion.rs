#[derive(Default)]
struct Frame {
    generation: u8,
    destroyed: bool,
    layer: Option<usize>,
    references: [u8; 2],
}

impl Frame {
    fn remove_layer(&mut self) {
        if let Some(image) = self.layer.take() {
            self.references[image] -= 1;
        }
    }

    fn capture(&mut self, image: usize) -> u8 {
        self.generation += 1;
        self.remove_layer();
        self.references[image] += 1;
        self.generation
    }

    fn cancel(&mut self, destroy: bool) {
        if destroy {
            self.destroyed = true;
            self.remove_layer();
        } else {
            self.generation += 1;
        }
    }

    fn complete(&mut self, image: usize, generation: u8, success: bool, attached: bool) -> bool {
        self.references[image] += u8::from(success);
        self.references[image] -= 1;
        if !success {
            return false;
        }
        let publish = !self.destroyed && generation == self.generation && attached;
        if publish {
            self.remove_layer();
            self.layer = Some(image);
            self.references[image] += 1;
        }
        self.references[image] -= 1;
        publish
    }
}

fn check_order(first: usize, cancel_at: usize, destroy: bool, success: [bool; 2], attached: bool) {
    let mut frame = Frame::default();
    let generations = [frame.capture(0), frame.capture(1)];
    for step in 0..2 {
        if step == cancel_at {
            frame.cancel(destroy);
        }
        let image = first ^ step;
        let before = frame.layer;
        let wrote = frame.complete(image, generations[image], success[image], attached);
        assert_eq!(
            wrote,
            image == 1 && step < cancel_at && success[1] && attached
        );
        assert_eq!(frame.layer, if wrote { Some(1) } else { before });
        assert_eq!(frame.references[image], u8::from(wrote));
    }
    frame.cancel(true);
    assert_eq!(frame.references, [0, 0]);
    assert_eq!(frame.layer, None);
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(3)]
fn occlusion_preview_lifecycle() {
    let first = kani::any();
    let cancel_at = kani::any();
    kani::assume(first < 2 && cancel_at <= 2);
    check_order(first, cancel_at, kani::any(), kani::any(), kani::any());
}

#[test]
fn all_completion_orders_release_their_images() {
    for first in 0..2 {
        for cancel_at in 0..=2 {
            for flags in 0..16 {
                let success = [flags & 1 != 0, flags & 2 != 0];
                check_order(first, cancel_at, flags & 4 != 0, success, flags & 8 != 0);
            }
        }
    }
}

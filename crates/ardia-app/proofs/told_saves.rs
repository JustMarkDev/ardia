#![cfg(kani)]

mod told_saves {
    include!("../src/password_app_pairing/told_saves.rs");
}

use told_saves::{Model, STEPS};

#[kani::proof]
#[kani::unwind(8)]
fn told_saves_never_overwrite_newer_and_settle() {
    let mut model = Model::default();
    for _ in 0..6 {
        let pick: usize = kani::any();
        kani::assume(pick < STEPS.len());
        model.apply(STEPS[pick]);
    }
    model.settle();
}

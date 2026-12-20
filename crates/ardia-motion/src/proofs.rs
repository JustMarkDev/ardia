use super::*;

fn arbitrary_solution(_: &Spring, _: u64) -> Sample {
    Sample {
        value: kani::any(),
        velocity: kani::any(),
    }
}

fn finite() -> f64 {
    let x: f64 = kani::any();
    kani::assume(x.is_finite());
    x
}

fn preset() -> SpringParams {
    if kani::any() {
        SnappyPreset
    } else {
        SoftSpringPreset
    }
}

fn flight(params: SpringParams) -> Spring {
    let started = VsyncNs(kani::any());
    let last = VsyncNs(kani::any());
    kani::assume(started <= last);
    let spring = Spring {
        params,
        target: finite(),
        start: Sample {
            value: finite(),
            velocity: finite(),
        },
        started,
        current: Sample {
            value: finite(),
            velocity: finite(),
        },
        last,
    };
    kani::assume(last.0 - started.0 < params.settle_ns() || spring.is_settled());
    spring
}

#[kani::proof]
#[kani::stub(Spring::solve, arbitrary_solution)]
fn every_snappy_step_stays_between_current_and_target() {
    let mut spring = flight(SnappyPreset);
    let before = spring.current.value;
    let target = spring.target;
    let after = spring.sample(VsyncNs(kani::any())).value;
    assert!((before <= after && after <= target) || (target <= after && after <= before));
}

#[kani::proof]
#[kani::stub(Spring::solve, arbitrary_solution)]
fn samples_are_finite_and_settle_by_the_deadline() {
    let mut spring = flight(preset());
    let now = VsyncNs(kani::any());
    let sample = spring.sample(now);
    assert!(sample.finite());
    assert!(spring.last >= now && spring.last >= spring.started);
    if now.0.saturating_sub(spring.started.0) >= spring.params.settle_ns() {
        assert!(spring.is_settled());
    }
}

#[kani::proof]
#[kani::stub(Spring::solve, arbitrary_solution)]
fn reversing_preserves_the_sample() {
    let mut spring = flight(preset());
    let now = VsyncNs(kani::any());
    let current = spring.sample(now);
    let target = finite();
    let changed = target != spring.target;
    assert!(spring.retarget(target, now) == Some(current));
    assert!(spring.sample(now) == current);
    assert!(spring.target == target);
    if changed {
        assert!(spring.start == current && spring.started == spring.last);
    }
}

#[kani::proof]
#[kani::stub(Spring::solve, arbitrary_solution)]
#[kani::unwind(4)]
fn rapid_retargets_keep_finite_state_and_settle_after_the_last_change() {
    let params = preset();
    let Some(mut spring) = Spring::new(params, finite(), finite(), VsyncNs(0)) else {
        unreachable!()
    };
    for _ in 0..3 {
        let now = VsyncNs(kani::any());
        let target = finite();
        let handoff = spring.retarget(target, now);
        assert!(spring.current.finite());
        assert!(handoff == Some(spring.sample(now)));
        assert!(spring.started <= spring.last && spring.last >= now);
    }
    if let Some(deadline) = spring.started.0.checked_add(params.settle_ns()) {
        assert!(spring.sample(VsyncNs(deadline)) == Sample::rest(spring.target));
    }
}

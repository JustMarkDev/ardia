use super::*;

const START: u64 = 1 << 60;

fn at(elapsed: u64) -> VsyncNs {
    VsyncNs(START + elapsed)
}

fn flight(params: SpringParams) -> Spring {
    Spring::new(params, 0.0, 1.0, at(0)).unwrap()
}

#[test]
fn matches_critical_and_underdamped_reference_points() {
    let mut critical = flight(SnappyPreset);
    let sample = critical.sample(at(90_000_000));
    let pi = std::f64::consts::PI;
    let expected = 1.0 - (1.0 + pi) * (-pi).exp();
    assert!((sample.value - expected).abs() < 1e-14);
    assert!((sample.velocity - pi * (-pi).exp() * TAU / 0.18).abs() < 1e-13);

    let mut soft = flight(SoftSpringPreset);
    let ratio = 0.85_f64;
    let peak = pi / (TAU / 0.4 * (1.0 - ratio * ratio).sqrt());
    let sample = soft.sample(at((peak * 1e9).round() as u64));
    assert!((sample.value - (1.0 + (-ratio * TAU / 0.4 * peak).exp())).abs() < 1e-14);
    assert!(sample.velocity.abs() < 1e-7);
}

#[test]
fn frame_partitions_and_redundant_targets_do_not_change_samples() {
    for params in [SnappyPreset, SoftSpringPreset] {
        for cadence in [
            &[16_666_667][..],
            &[8_333_333],
            &[4_166_667],
            &[1, 11_890_323, 39_001_123],
        ] {
            let mut stepped = flight(params);
            let mut direct = stepped;
            let mut clock = 0;
            let mut ticks = cadence.iter().cycle();
            for (end, target) in [(63_406_948, 3.0), (89_072_839, -1.0), (319_015_280, -1.0)] {
                for dt in ticks.by_ref() {
                    if clock + dt >= end {
                        break;
                    }
                    clock += dt;
                    stepped.sample(at(clock));
                    stepped.retarget(stepped.target, at(clock)).unwrap();
                }
                assert_eq!(
                    stepped.retarget(target, at(end)),
                    direct.retarget(target, at(end))
                );
                clock = end;
            }
            assert_eq!(
                stepped.sample(at(540_000_000)),
                direct.sample(at(540_000_000))
            );
        }
    }
}

#[test]
fn handoff_samples_the_old_flight_at_the_interrupt_even_between_frames() {
    for params in [SnappyPreset, SoftSpringPreset] {
        let mut spring = flight(params);
        let mut reference = spring;
        let expected = reference.sample(at(50_000_000));
        assert!(expected.velocity > 0.0);
        for target in [-1.0, 2.0, -2.0] {
            assert_eq!(spring.retarget(target, at(50_000_000)), Some(expected));
            assert_eq!(spring.sample(at(49_999_999)), expected);
            assert_eq!(spring.sample(at(50_000_000)), expected);
        }
        let next = spring.sample(at(50_001_000));
        if params == SoftSpringPreset {
            assert!((next.velocity - expected.velocity).abs() < 0.002);
            assert!(next.value > expected.value);
        } else {
            assert!(next.velocity < 0.0 && next.value < expected.value);
        }
    }
}

#[test]
fn snappy_carries_inward_velocity_and_stops_at_a_close_target() {
    let mut spring = flight(SnappyPreset);
    let old = spring.retarget(2.0, at(40_000_000)).unwrap();
    let next = spring.sample(at(40_000_001));
    assert!((old.velocity - next.velocity).abs() < 1e-5);
    let close = next.value + 0.00001;
    spring.retarget(close, at(40_000_001)).unwrap();
    assert_eq!(spring.sample(at(41_000_001)), Sample::rest(close));
    assert!(spring.is_settled());
}

fn walk(spring: Spring, depth: u8) {
    if depth == 0 {
        let mut finished = spring;
        assert_eq!(
            finished.sample(VsyncNs(u64::MAX)),
            Sample::rest(spring.target)
        );
        return;
    }
    for dt in [
        0,
        1,
        4_166_667,
        8_333_333,
        16_666_667,
        35_189_077,
        2_000_000_000,
    ] {
        let now = VsyncNs(spring.last.0 + dt);
        let mut advanced = spring;
        let sample = advanced.sample(now);
        assert!(sample.finite());
        if spring.params == SnappyPreset {
            let before = spring.current.value;
            assert!(
                (before.min(spring.target)..=before.max(spring.target)).contains(&sample.value)
            );
        }
        for target in [-1.0, 0.0, 1.0, spring.target] {
            let mut branch = spring;
            assert_eq!(branch.retarget(target, now), Some(sample));
            assert_eq!(branch.sample(now), sample);
            walk(branch, depth - 1);
        }
    }
}

#[test]
fn exhaustive_four_step_retargets_and_jitter() {
    for params in [SnappyPreset, SoftSpringPreset] {
        walk(flight(params), 4);
    }
}

#[test]
fn invalid_inputs_cannot_poison_or_advance_a_flight() {
    for bad in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        assert!(Spring::new(SnappyPreset, bad, 0.0, at(0)).is_none());
        assert!(Spring::new(SnappyPreset, 0.0, bad, at(0)).is_none());
        let mut spring = flight(SnappyPreset);
        assert_eq!(spring.retarget(bad, at(123)), None);
        assert_eq!(spring.sample(at(0)), Sample::rest(0.0));
    }
    for params in [SnappyPreset, SoftSpringPreset] {
        let mut extreme = Spring::new(params, f64::MAX, -f64::MAX, VsyncNs(0)).unwrap();
        assert!(extreme.sample(VsyncNs(1)).finite());
        assert_eq!(extreme.sample(VsyncNs(u64::MAX)), Sample::rest(-f64::MAX));
    }
}

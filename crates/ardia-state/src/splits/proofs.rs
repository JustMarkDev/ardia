use super::*;

#[kani::proof]
#[kani::unwind(4)]
fn invalid_resize() {
    let sizes: [f64; MAX_SPLIT_PANES] = kani::any();
    kani::assume(sizes.iter().any(|s| !s.is_finite() || *s <= 0.0));
    assert!(shares_of_one(&sizes).is_none());
}

#[kani::proof]
#[kani::unwind(4)]
fn pair_shares() {
    let sizes: [f64; 2] = kani::any();
    if let Some(shares) = shares_of_one(&sizes) {
        assert!(shares.len() == 2);
        assert!(shares.iter().all(|s| s.is_finite() && *s > EPSILON));
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn normalized_pair() {
    let sizes: [f64; 2] = kani::any();
    kani::assume(sizes[0] > EPSILON && sizes[1] > EPSILON);
    kani::assume((sizes[0] + sizes[1] - 1.0).abs() <= f64::EPSILON);
    let shares = shares_of_one(&sizes).unwrap();
    assert_eq!(shares[0], sizes[0]);
    assert_eq!(shares[1], sizes[1]);
    assert!((shares[0] + shares[1] - 1.0).abs() <= EPSILON);
}

#[kani::proof]
#[kani::unwind(4)]
fn extreme_shares() {
    let edge = || match kani::any::<u8>() % 4 {
        0 => f64::from_bits(1),
        1 => f64::MIN_POSITIVE,
        2 => 1.0,
        _ => f64::MAX,
    };
    let sizes = [edge(), edge()];
    let shares = shares_of_one(&sizes);
    if sizes[0] == sizes[1] {
        let shares = shares.unwrap();
        assert!(shares[0] == 0.5 && shares[1] == 0.5);
    } else {
        assert!(shares.is_none());
    }
}

#[kani::proof]
#[kani::unwind(3)]
fn slot_resize() {
    let a = TabId::new("a");
    let b = TabId::new("b");
    let stack = kani::any();
    let slot = if stack {
        SplitSlot::Stack {
            size: kani::any(),
            stack: [a, b],
            stack_sizes: [0.25, 0.75],
        }
    } else {
        SplitSlot::Pane {
            size: kani::any(),
            tab_id: a,
        }
    };
    let size: f64 = kani::any();
    kani::assume(size > EPSILON && size <= 1.0);
    let resized = slot.with_size(size);
    assert!(resized.size() == size);
    assert!(resized.holds("a") && resized.holds("b") == stack);
    if let SplitSlot::Stack { stack_sizes, .. } = resized {
        assert!(stack_sizes == [0.25, 0.75]);
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn three_shares() {
    let size = || if kani::any() { 1.0 } else { 2.0 };
    let shares = shares_of_one(&[size(), size(), size()]).unwrap();
    assert!(shares.len() == MAX_SPLIT_PANES);
    assert!(shares.iter().all(|v| v.is_finite() && *v > EPSILON));
    assert!((shares.iter().sum::<f64>() - 1.0).abs() <= EPSILON);
}

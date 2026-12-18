use super::*;

#[kani::proof]
#[kani::unwind(33)]
fn listed_points_rejected_in_either_position() {
    let i: usize = kani::any();
    kani::assume(i < SMALL_ORDER_Y.len());
    let mut point = SMALL_ORDER_Y[i];
    point[31] |= kani::any::<u8>() & 0x80;
    let mut signature = [2; 64];
    assert!(!has_small_order_key_or_r(&[2; 32], &signature));
    assert!(has_small_order_key_or_r(&point, &signature));
    signature[..32].copy_from_slice(&point);
    assert!(has_small_order_key_or_r(&[2; 32], &signature));
}

#[kani::proof]
#[kani::unwind(33)]
fn sign_bits_and_scalar_do_not_affect_screening() {
    let mut key = kani::any();
    let mut signature = kani::any();
    let before = has_small_order_key_or_r(&key, &signature);
    key[31] ^= 0x80;
    signature[31] ^= 0x80;
    signature[32..].copy_from_slice(&kani::any::<[u8; 32]>());
    assert_eq!(before, has_small_order_key_or_r(&key, &signature));
}

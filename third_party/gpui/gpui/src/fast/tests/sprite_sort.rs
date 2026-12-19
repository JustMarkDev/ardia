use super::{Permutation, sort_sprites};

#[test]
fn counted_sprite_sort_matches_packed_keys() {
    let key = |&k: &u64| {
        (
            (k >> 56) as u32,
            (k >> 40) as u16 as u32,
            ((k >> 16) & 0xff_ffff) as u32,
        )
    };
    for (texture_step, tile_base) in [(0, 65536), (1, 0), (1, 17)] {
        let mut keys: Vec<u64> = (0..65536)
            .map(|i| {
                let tile = (i * 17) % 1024;
                let texture = 7 + texture_step * tile;
                ((248 + i % 8) << 56) | (texture << 40) | ((tile_base + tile) << 16) | i
            })
            .collect();
        let mut expected = keys.clone();
        let mut permutation = Permutation::default();
        sort_sprites(&mut keys, &mut permutation, &mut Vec::new(), key);
        assert_eq!(permutation.counts.len(), 8192);
        assert_eq!(permutation.keys, expected);
        expected.sort_unstable();
        assert_eq!(keys, expected);
    }
    let mut keys: Vec<u64> = (0..1024).collect();
    keys[0] = 1 << 40;
    assert!(super::pack_sprite_keys(&keys, &mut Vec::new(), &key).is_none());
    keys[0] = 8192 << 16;
    assert!(super::pack_sprite_keys(&keys, &mut Vec::new(), &key).is_none());
}

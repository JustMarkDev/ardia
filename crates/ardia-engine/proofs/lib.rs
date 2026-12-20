#![cfg(kani)]

mod occlusion;

mod table {
    pub use std::{borrow, hash, iter, ops};

    pub mod collections {
        use std::borrow::Borrow;
        pub use std::collections::VecDeque;

        #[derive(Clone, Debug)]
        pub struct HashMap<K, V>([Option<(K, V)>; 2]);

        impl<K, V> Default for HashMap<K, V> {
            fn default() -> Self {
                Self([None, None])
            }
        }

        impl<K: Eq, V> HashMap<K, V> {
            fn slot<Q: Eq + ?Sized>(&self, key: &Q) -> Option<usize>
            where
                K: Borrow<Q>,
            {
                if self.0[0].as_ref().is_some_and(|(k, _)| k.borrow() == key) {
                    Some(0)
                } else if self.0[1].as_ref().is_some_and(|(k, _)| k.borrow() == key) {
                    Some(1)
                } else {
                    None
                }
            }

            pub fn len(&self) -> usize {
                usize::from(self.0[0].is_some()) + usize::from(self.0[1].is_some())
            }

            pub fn get<Q: Eq + ?Sized>(&self, key: &Q) -> Option<&V>
            where
                K: Borrow<Q>,
            {
                Some(&self.0[self.slot(key)?].as_ref()?.1)
            }

            pub fn get_mut<Q: Eq + ?Sized>(&mut self, key: &Q) -> Option<&mut V>
            where
                K: Borrow<Q>,
            {
                let slot = self.slot(key)?;
                Some(&mut self.0[slot].as_mut()?.1)
            }

            pub fn insert(&mut self, key: K, value: V) {
                assert!(self.slot(&key).is_none());
                let slot = usize::from(self.0[0].is_some());
                assert!(self.0[slot].replace((key, value)).is_none());
            }

            pub fn remove<Q: Eq + ?Sized>(&mut self, key: &Q) -> Option<V>
            where
                K: Borrow<Q>,
            {
                let slot = self.slot(key)?;
                Some(self.0[slot].take()?.1)
            }
        }
    }
}

mod recent {
    use crate::table as std;
    include!("../src/recent.rs");

    #[kani::proof]
    #[kani::unwind(4)]
    fn bounded_order() {
        let mut cache = Recent::<u8, u8, 2>::default();
        let len: u8 = kani::any();
        kani::assume(len <= 2);
        if len >= 1 {
            cache.insert(0, 0);
        }
        if len == 2 {
            cache.insert(1, 1);
        }
        let key: u8 = kani::any();
        if kani::any() {
            let victim = cache.insert(key, 2);
            assert_eq!(victim, (len == 2 && key > 1).then_some((0, 0)));
            assert_eq!(cache.get(&key), Some(&2));
            assert_eq!(cache.newest, Some(key));
            if let Some((old, _)) = victim {
                assert!(cache.get(&old).is_none());
            }
        } else {
            assert_eq!(cache.remove(&key), (key < len).then_some(key));
            assert!(cache.get(&key).is_none());
            assert_eq!(cache.len(), usize::from(len) - usize::from(key < len));
        }
        assert!(cache.len() <= 2);
        let mut node = cache.oldest;
        let mut prev = None;
        for _ in 0..cache.len() {
            let current = node.unwrap();
            let entry = cache.entries.get(&current).unwrap();
            assert_eq!(entry.older, prev);
            prev = node;
            node = entry.newer;
        }
        assert!(node.is_none());
        assert_eq!(prev, cache.newest);
    }

    #[kani::proof]
    #[kani::unwind(4)]
    fn owner_close() {
        let mut cache = Recent::<u8, [u8; 3], 2>::default();
        let a: [u8; 3] = kani::any();
        let b: [u8; 3] = kani::any();
        cache.insert(0, a);
        cache.insert(1, b);
        let kind: usize = kani::any();
        kani::assume(kind < 3);
        let closed: u8 = kani::any();
        cache.retain(|_, owner| owner[kind] != closed);
        for i in 0..3 {
            assert_eq!(
                cache.get(&0).map(|item| item[i]),
                (a[kind] != closed).then_some(a[i])
            );
            assert_eq!(
                cache.get(&1).map(|item| item[i]),
                (b[kind] != closed).then_some(b[i])
            );
        }
        assert_eq!(
            cache.len(),
            usize::from(a[kind] != closed) + usize::from(b[kind] != closed)
        );
    }

    #[kani::proof]
    #[kani::unwind(3)]
    fn bounded_ring() {
        let mut ring = Ring::<u8, 2>(VecDeque::from([1u8, 2]));
        let capacity = ring.capacity();
        let new = kani::any();
        ring.push(new);
        assert_eq!(ring.len(), 2);
        assert_eq!(ring.capacity(), capacity);
        assert_eq!(ring.front(), Some(&2));
        assert_eq!(ring.back(), Some(&new));
    }
}

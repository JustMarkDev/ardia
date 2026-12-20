pub(crate) const TLS_ASCII_TABLE_SLOTS: usize = 16;

fn move_to_end<T>(items: &mut [Option<T>], at: usize) {
    let Some(last) = items.len().checked_sub(1) else {
        return;
    };
    let moving = items[at].take();
    for index in at..last {
        items[index] = items[index + 1].take();
    }
    items[last] = moving;
}

pub(crate) struct MruSlots<K, V, const N: usize> {
    slots: [Option<(K, V)>; N],
    len: usize,
}

impl<K: Copy + PartialEq, V, const N: usize> MruSlots<K, V, N> {
    pub(crate) const fn new() -> Self {
        const { assert!(N > 0) };
        Self {
            slots: [const { None }; N],
            len: 0,
        }
    }

    #[cfg(any(test, kani))]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    fn position(&self, key: K) -> Option<usize> {
        self.slots[..self.len]
            .iter()
            .rposition(|slot| slot.as_ref().is_some_and(|(held, _)| *held == key))
    }

    fn promote(&mut self, at: usize) -> Option<&V> {
        move_to_end(&mut self.slots[..self.len], at);
        self.slots[self.len - 1].as_ref().map(|(_, value)| value)
    }

    pub(crate) fn hit(&mut self, key: K) -> Option<&V> {
        let at = self.position(key)?;
        self.promote(at)
    }

    pub(crate) fn insert(&mut self, key: K, value: V) -> bool {
        if let Some(at) = self.position(key) {
            self.slots[at] = Some((key, value));
            self.promote(at);
            return false;
        }
        let evicted = self.len == N;
        if evicted {
            move_to_end(&mut self.slots, 0);
            self.slots[N - 1] = Some((key, value));
        } else {
            self.slots[self.len] = Some((key, value));
            self.len += 1;
        }
        evicted
    }

    #[cfg(any(test, kani))]
    pub(crate) fn keys(&self) -> impl Iterator<Item = K> + '_ {
        self.slots[..self.len]
            .iter()
            .filter_map(|slot| slot.as_ref().map(|(key, _)| *key))
    }

    #[cfg(any(test, kani))]
    fn matches_model(&self, model: &[u8; N], model_len: usize) -> bool
    where
        K: Into<u8>,
    {
        if self.len != model_len || self.len > N {
            return false;
        }
        let mut index = 0;
        while index < N {
            let in_order = match &self.slots[index] {
                Some((key, _)) => index < self.len && (*key).into() == model[index],
                None => index >= self.len,
            };
            if !in_order {
                return false;
            }
            index += 1;
        }
        true
    }
}

#[cfg(any(test, kani))]
pub(crate) fn check<const N: usize, const STEPS: usize>(steps: [(bool, u8); STEPS]) {
    let mut slots = MruSlots::<u8, u8, N>::new();
    let mut model = [0u8; N];
    let mut model_len = 0;
    let mut step = 0;
    while step < STEPS {
        let (insert, raw) = steps[step];
        let key = raw % (N as u8 + 2);
        let mut present = false;
        let mut index = 0;
        while index < model_len {
            present |= model[index] == key;
            index += 1;
        }
        if insert {
            let value = key ^ (step as u8);
            assert!(slots.insert(key, value) == (!present && model_len == N));
            assert!(slots.hit(key) == Some(&value));
        } else {
            assert!(slots.hit(key).is_some() == present);
        }
        let drop_oldest = insert && !present && model_len == N;
        let mut next = [0u8; N];
        let mut next_len = 0;
        let mut index = 0;
        while index < model_len {
            if model[index] != key && !(drop_oldest && index == 0) {
                next[next_len] = model[index];
                next_len += 1;
            }
            index += 1;
        }
        if insert || present {
            next[next_len] = key;
            next_len += 1;
        }
        model = next;
        model_len = next_len;
        assert!(slots.matches_model(&model, model_len));
        step += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_four_step_trace_of_a_three_slot_cache_matches_the_model() {
        const CHOICES: u32 = 2 * 5;
        for trace in 0..CHOICES.pow(4) {
            let mut code = trace;
            let steps = [(); 4].map(|()| {
                let choice = code % CHOICES;
                code /= CHOICES;
                (choice % 2 == 1, (choice / 2) as u8)
            });
            check::<3, 4>(steps);
        }
    }

    #[test]
    fn every_six_step_trace_of_a_one_and_two_slot_cache_matches_the_model() {
        for trace in 0..8u32.pow(6) {
            let mut code = trace;
            let steps = [(); 6].map(|()| {
                let choice = code % 8;
                code /= 8;
                (choice % 2 == 1, (choice / 2) as u8)
            });
            check::<1, 6>(steps);
            check::<2, 6>(steps);
        }
    }

    #[test]
    fn eight_ui_font_styles_round_robin_without_a_single_eviction() {
        let mut slots = MruSlots::<u8, u8, TLS_ASCII_TABLE_SLOTS>::new();
        let (mut hits, mut misses, mut evictions) = (0, 0, 0);
        for _ in 0..100 {
            for style in 0..8u8 {
                if slots.hit(style).is_some() {
                    hits += 1;
                } else {
                    misses += 1;
                    evictions += usize::from(slots.insert(style, style));
                }
            }
        }
        assert_eq!((misses, evictions), (8, 0));
        assert_eq!(hits, 792);
        assert!(slots.len() <= TLS_ASCII_TABLE_SLOTS);
    }

    #[test]
    fn a_hit_keeps_the_oldest_style_alive_past_the_next_eviction() {
        let mut slots = MruSlots::<u8, u8, TLS_ASCII_TABLE_SLOTS>::new();
        for style in 0..TLS_ASCII_TABLE_SLOTS as u8 {
            slots.insert(style, style);
        }
        assert_eq!(slots.hit(0), Some(&0));
        assert!(slots.insert(200, 200));
        assert_eq!(slots.hit(0), Some(&0));
        assert_eq!(slots.hit(1), None);
        assert_eq!(slots.len(), TLS_ASCII_TABLE_SLOTS);
    }

    #[test]
    fn the_thread_cache_holds_every_simultaneous_ui_font_style() {
        assert!(TLS_ASCII_TABLE_SLOTS >= 16);
    }
}

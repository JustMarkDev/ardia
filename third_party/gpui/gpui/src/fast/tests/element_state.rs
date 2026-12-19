use crate::{Point, TestAppContext, canvas, px, size};

#[crate::test]
fn borrowed_and_owned_element_state_share_a_slot(cx: &mut TestAppContext) {
    struct Counter(usize);

    cx.add_empty_window()
        .draw(Point::default(), size(px(10.), px(10.)), |_, _| {
            canvas(
                |_, window, _| {
                    window.with_global_id("counter".into(), |id, window| {
                        window.with_element_state_mut(id, |slot, _| {
                            assert!(slot.is_none());
                            *slot = Some(Counter(1));
                        });
                    });
                },
                |_, _, window, _| {
                    window.with_global_id("counter".into(), |id, window| {
                        window.with_element_state::<Counter, _>(id, |state, _| {
                            ((), Counter(state.unwrap().0 + 1))
                        });
                        let count = window.with_element_state_mut::<Counter, _>(id, |slot, _| {
                            let state = slot.as_mut().unwrap();
                            state.0 += 1;
                            state.0
                        });
                        assert_eq!(count, 3);
                    });
                },
            )
        });
}

#[crate::test]
fn optional_state_is_default_initialized_only_for_identified_elements(cx: &mut TestAppContext) {
    cx.add_empty_window()
        .draw(Point::default(), size(px(10.), px(10.)), |_, _| {
            canvas(
                |_, window, _| {
                    window.with_optional_state_mut::<usize, _>(None, |state, _| {
                        assert!(state.is_none());
                    });
                    window.with_global_id("counter".into(), |id, window| {
                        window.with_optional_state_mut::<usize, _>(Some(id), |state, _| {
                            let state = state.unwrap();
                            assert_eq!(*state, 0);
                            *state = 7;
                        });
                        window.with_optional_element_state::<usize, _>(Some(id), |state, _| {
                            assert_eq!(state, Some(Some(7)));
                            ((), Some(8))
                        });
                        window.with_element_state_mut::<usize, _>(id, |slot, _| {
                            assert_eq!(*slot, Some(8));
                        });
                    });
                },
                |_, _, _, _| {},
            )
        });
}

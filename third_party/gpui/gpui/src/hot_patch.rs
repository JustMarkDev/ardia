use crate::Global;

#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct HotReloadGeneration(pub u64);

impl Global for HotReloadGeneration {}

#[cfg(gpui_hot_reload)]
#[inline]
fn patched_address(address: usize) -> Option<usize> {
    let table = unsafe { subsecond::get_jump_table() }?;
    table
        .map
        .get(&(address as u64))
        .map(|patched| *patched as usize)
}

macro_rules! define_call_hot_fn {
    ($($name:ident($($arg:ident: $ty:ident),*);)*) => {
        $(
            #[allow(missing_docs)]
            #[cfg(not(gpui_hot_reload))]
            #[inline(always)]
            pub fn $name<$($ty,)* R>(f: fn($($ty),*) -> R, $($arg: $ty),*) -> R {
                f($($arg),*)
            }

            #[allow(missing_docs)]
            #[cfg(gpui_hot_reload)]
            #[inline]
            pub fn $name<$($ty,)* R>(f: fn($($ty),*) -> R, $($arg: $ty),*) -> R {
                match patched_address(f as usize) {
                    Some(address) => {
                        let patched = unsafe {
                            std::mem::transmute::<*const (), fn($($ty),*) -> R>(
                                address as *const (),
                            )
                        };
                        patched($($arg),*)
                    }
                    None => f($($arg),*),
                }
            }
        )*
    };
}

define_call_hot_fn! {
    call_hot_fn0();
    call_hot_fn1(a: A);
    call_hot_fn2(a: A, b: B);
    call_hot_fn3(a: A, b: B, c: C);
    call_hot_fn4(a: A, b: B, c: C, d: D);
    call_hot_fn5(a: A, b: B, c: C, d: D, e: E);
}

#[allow(missing_docs)]
#[macro_export]
macro_rules! hot_call {
    ($f:expr $(,)?) => {
        $crate::call_hot_fn0($f)
    };
    ($f:expr, $a:expr $(,)?) => {
        $crate::call_hot_fn1($f, $a)
    };
    ($f:expr, $a:expr, $b:expr $(,)?) => {
        $crate::call_hot_fn2($f, $a, $b)
    };
    ($f:expr, $a:expr, $b:expr, $c:expr $(,)?) => {
        $crate::call_hot_fn3($f, $a, $b, $c)
    };
    ($f:expr, $a:expr, $b:expr, $c:expr, $d:expr $(,)?) => {
        $crate::call_hot_fn4($f, $a, $b, $c, $d)
    };
    ($f:expr, $a:expr, $b:expr, $c:expr, $d:expr, $e:expr $(,)?) => {
        $crate::call_hot_fn5($f, $a, $b, $c, $d, $e)
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AnyView, App, Context, Entity, GlobalElementId, IntoElement, Render, StyleRefinement,
        TestAppContext, Window, div, prelude::*,
    };
    use std::{cell::Cell, rc::Rc};

    fn add(a: u32, b: u32) -> u32 {
        a + b
    }

    fn bump(value: &mut u32) {
        *value += 1;
    }

    fn sum4(a: &u32, b: &mut u32, c: u32, d: u32) -> u32 {
        *b += 1;
        a + *b + c + d
    }

    fn five(a: u8, b: u8, c: u8, d: u8, e: u8) -> u8 {
        a + b + c + d + e
    }

    #[test]
    fn hot_calls_pass_arguments_through_and_reborrow_references() {
        let mut counter = 0;
        let reference = &mut counter;
        call_hot_fn1(bump, reference);
        crate::hot_call!(bump, reference);
        assert_eq!(*reference, 2);
        assert_eq!(call_hot_fn0(|| 9), 9);
        assert_eq!(crate::hot_call!(add, 2, 3), 5);
        assert_eq!(call_hot_fn3(|a: u8, b: u8, c: u8| a * b * c, 2, 3, 4), 24);
        let mut second = 1;
        assert_eq!(call_hot_fn4(sum4, &1, &mut second, 3, 4), 10);
        assert_eq!(second, 2);
        assert_eq!(crate::hot_call!(five, 1, 2, 3, 4, 5), 15);
    }

    struct Empty;

    impl Render for Empty {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    #[crate::test]
    fn window_hot_reload_drops_every_cache_that_could_serve_stale_elements(
        cx: &mut TestAppContext,
    ) {
        let window = cx.add_window(|_, _| Empty);
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            crate::fast::layers::paint::layer_mut(window, &GlobalElementId::new(&[]));
            window
                .retained_state
                .dirty_subtrees
                .insert(GlobalElementId::new(&[]));
            window.invalidator.set_dirty(false);
            window.refreshing = false;
            assert!(!window.fast_layers.layers.is_empty());

            window.hot_reload();

            assert!(window.fast_layers.layers.is_empty());
            assert!(window.retained_state.dirty_subtrees.is_empty());
            assert!(window.refreshing);
            assert!(window.invalidator.is_dirty());
        })
        .unwrap();
    }

    struct Child {
        count: usize,
        renders: Rc<Cell<usize>>,
    }

    impl Render for Child {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.renders.set(self.renders.get() + 1);
            div()
        }
    }

    struct Root {
        child: Entity<Child>,
        erased: bool,
    }

    impl Render for Root {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            if self.erased {
                div().child(AnyView::from(self.child.clone()).cached(StyleRefinement::default()))
            } else {
                div().child(self.child.clone().cached(StyleRefinement::default()))
            }
        }
    }

    #[crate::test]
    fn hot_reload_windows_bumps_the_generation_and_redraws_cached_views(cx: &mut TestAppContext) {
        let notified = Rc::new(Cell::new(0));
        let _observer = cx.update(|cx| {
            let notified = notified.clone();
            cx.observe_global::<HotReloadGeneration>(move |_| notified.set(notified.get() + 1))
        });
        let mut windows = Vec::new();
        let mut children = Vec::new();
        for erased in [false, true] {
            let renders = Rc::new(Cell::new(0));
            let child = cx.new(|_| Child {
                count: 7,
                renders: renders.clone(),
            });
            let window = cx.add_window(|_, _| Root {
                child: child.clone(),
                erased,
            });
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            assert!(renders.get() > 0);
            windows.push(window);
            children.push((child, renders));
        }

        for expected in 1..=2u64 {
            let before: Vec<usize> = children.iter().map(|(_, r)| r.get()).collect();
            let generation = cx.update(|cx| cx.hot_reload_windows());
            assert_eq!(generation, expected);
            assert_eq!(
                cx.update(|cx| *cx.global::<HotReloadGeneration>()),
                HotReloadGeneration(expected)
            );
            for window in &windows {
                cx.update_window((*window).into(), |_, window, cx| window.draw(cx).clear(cx))
                    .unwrap();
            }
            for ((child, renders), before) in children.iter().zip(before) {
                assert!(renders.get() > before);
                assert_eq!(child.read_with(cx, |child, _| child.count), 7);
            }
        }
        assert_eq!(notified.get(), 2);
    }

    #[crate::test]
    fn hot_reload_windows_reaches_a_window_that_is_being_updated(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| Empty);
        cx.update_window(window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
            crate::fast::layers::paint::layer_mut(window, &GlobalElementId::new(&[]));
            window.refreshing = false;
            let generation = cx.hot_reload_windows();
            assert_eq!(generation, 1);
            assert!(!window.fast_layers.layers.is_empty());
        })
        .unwrap();
        cx.update_window(window.into(), |_, window, _: &mut App| {
            assert!(window.fast_layers.layers.is_empty());
        })
        .unwrap();
    }
}

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use ardia_state::docks::{DockEdge, Docks};
use gpui::{AnyElement, App, AppContext, IntoElement, TestAppContext, Window, div};

use super::*;
use crate::keybindings::plugins::{
    PluginBinding, PluginKeymapRegistry, dispatch_live, set_command_sink,
};

struct Blank;

impl gpui::Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
    }
}

fn empty(_: &SlotContext<'_>, inner: Option<AnyElement>) -> AnyElement {
    inner.unwrap_or_else(|| div().into_any_element())
}

fn panel(id: &'static str, cx: &mut App) -> DockPanel {
    DockPanel {
        id: id.into(),
        title: id.into(),
        owner: "plugin:p".into(),
        view: cx.new(|_| Blank).into(),
    }
}

#[gpui::test]
fn safe_mode_latches_all_slots_so_late_registrations_stay_hidden_until_exit(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        let early = register(
            Contribution::new(
                "plugin:p",
                SlotId::ContentOverlay,
                Composition::Append,
                empty,
            ),
            cx,
        );
        assert!(contributed(SlotId::ContentOverlay));
        let observed = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&observed);
        observe_safe_mode(
            Rc::new(move |on, _: &mut App| {
                seen.borrow_mut().push(on);
            }),
            cx,
        );
        assert!(enter_safe_mode(cx));
        assert!(latched() && is_latched(cx));
        assert!(!enter_safe_mode(cx), "a second request is a no-op");
        assert!(
            SlotId::ALL.iter().all(|slot| is_muted(*slot, cx)),
            "all slots and the four docks latch"
        );
        assert!(!contributed(SlotId::ContentOverlay));

        let late_slot = register(
            Contribution::new("plugin:p", SlotId::WindowRoot, Composition::Replace, empty),
            cx,
        );
        let late_panel = register_dock_panel(DockEdge::Right, panel("late", cx), cx);
        assert!(
            !replaced(SlotId::WindowRoot),
            "a timer can't take the window back"
        );
        assert!(!active(SlotId::DockRight));
        assert!(shown_dock_panels(&Docks::default()).is_empty());
        assert!(!recoverable());

        assert!(exit_safe_mode(cx));
        assert!(!latched());
        assert!(replaced(SlotId::WindowRoot));
        assert!(contributed(SlotId::ContentOverlay));
        assert_eq!(shown_dock_panels(&Docks::default()).len(), 1);
        assert!(!exit_safe_mode(cx));
        assert_eq!(*observed.borrow(), vec![true, false]);
        for handle in [early, late_slot, late_panel] {
            assert!(handle.dispose(cx));
        }
    });
}

#[gpui::test]
fn escape_recovery_latches_only_when_a_plugin_had_chrome(cx: &mut TestAppContext) {
    cx.update(|cx| {
        assert!(
            !recover(cx),
            "three stray escapes with no plugin chrome do nothing"
        );
        assert!(!latched());
        let handle = register(
            Contribution::new(
                "plugin:p",
                SlotId::SidebarFooter,
                Composition::Append,
                empty,
            ),
            cx,
        );
        assert!(recover(cx));
        assert!(latched());
        assert!(set_muted(SlotId::SidebarFooter, false, cx));
        assert!(
            contributed(SlotId::SidebarFooter),
            "one slot can be let back in by hand"
        );
        assert!(!contributed(SlotId::ToolbarRoot));
        assert!(recover(cx), "recovery mutes it again");
        assert!(!contributed(SlotId::SidebarFooter));
        assert!(exit_safe_mode(cx));
        assert!(handle.dispose(cx));
    });
}

#[gpui::test]
fn plugin_shortcuts_never_fire_while_safe_mode_is_latched(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let fired = Rc::new(RefCell::new(0usize));
        let counter = Rc::clone(&fired);
        set_command_sink(
            Some(Rc::new(move |_: &str, _: &str, _: &mut App| {
                *counter.borrow_mut() += 1;
                true
            })),
            cx,
        );
        let binding = PluginBinding::new("plugin:p", "p.go", "cmd-alt-g").unwrap();
        let stroke = binding.keys[0].clone();
        let _keys = cx
            .default_global::<PluginKeymapRegistry>()
            .register(binding)
            .unwrap();
        let handle = register(
            Contribution::new(
                "plugin:p",
                SlotId::SidebarFooter,
                Composition::Append,
                empty,
            ),
            cx,
        );
        assert!(dispatch_live(stroke.clone(), Instant::now(), cx));
        assert_eq!(*fired.borrow(), 1);
        assert!(enter_safe_mode(cx));
        assert!(!dispatch_live(stroke.clone(), Instant::now(), cx));
        assert_eq!(*fired.borrow(), 1, "the key passes through to the page");
        assert!(exit_safe_mode(cx));
        assert!(dispatch_live(stroke, Instant::now(), cx));
        assert_eq!(*fired.borrow(), 2);
        assert!(handle.dispose(cx));
    });
}

#[gpui::test]
fn one_contribution_mutes_and_highlights_without_touching_its_neighbours(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let first = register(
            Contribution::new("plugin:a", SlotId::WindowRoot, Composition::Replace, empty),
            cx,
        );
        let second = register(
            Contribution::new("plugin:b", SlotId::WindowRoot, Composition::Replace, empty),
            cx,
        );
        let dock = register_dock_panel(DockEdge::Left, panel("files", cx), cx);
        let first_id = first.id();
        assert_eq!(conflicts(cx)[0].winner.id, first_id);
        assert!(set_contribution_muted(first.id(), true, cx));
        assert!(!set_contribution_muted(first.id(), true, cx));
        assert!(contribution_muted(first.id(), cx));
        assert!(
            replaced(SlotId::WindowRoot),
            "the other replacement takes over"
        );
        assert!(conflicts(cx).is_empty());
        let infos = contributions(SlotId::WindowRoot, cx);
        assert!(infos[0].silenced && !infos[1].silenced);
        assert!(set_contribution_muted(second.id(), true, cx));
        assert!(!replaced(SlotId::WindowRoot) && !active(SlotId::WindowRoot));

        assert!(set_contribution_muted(dock.id(), true, cx));
        assert!(shown_dock_panels(&Docks::default()).is_empty());
        assert!(dock_panels(cx)[0].silenced);
        assert!(set_contribution_muted(dock.id(), false, cx));
        assert_eq!(shown_dock_panels(&Docks::default()).len(), 1);
        assert!(
            !set_contribution_muted(999_999, true, cx),
            "unknown ids are refused"
        );

        let before = revision(SlotId::WindowRoot);
        assert!(set_highlight(Some(second.id()), cx));
        assert_eq!(highlighted(), Some(second.id()));
        assert!(
            revision(SlotId::WindowRoot) > before,
            "the outlined slot redraws"
        );
        assert!(!set_highlight(Some(second.id()), cx));
        assert!(second.dispose(cx));
        assert_eq!(highlighted(), None, "disposing clears its outline");
        assert!(first.dispose(cx));
        assert!(!contribution_muted(first_id, cx));
        assert!(dock.dispose(cx));
    });
}

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{App, TestAppContext};

use super::*;
use crate::keybindings::plugins::{
    LIVE_CONTEXTS, PluginBinding, PluginKeymapRegistry, dispatch_live, fire_pending,
    set_command_sink,
};

#[gpui::test]
fn an_armed_chord_timer_never_fires_once_safe_mode_latches(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let fired = Rc::new(RefCell::new(Vec::<String>::new()));
        let log = Rc::clone(&fired);
        set_command_sink(
            Some(Rc::new(move |_: &str, command: &str, _: &mut App| {
                log.borrow_mut().push(command.to_owned());
                true
            })),
            cx,
        );
        let short = PluginBinding::new("plugin:p", "p.short", "cmd-alt-g").unwrap();
        let long = PluginBinding::new("plugin:p", "p.long", "cmd-alt-g x").unwrap();
        let stroke = short.keys[0].clone();
        let registry = cx.default_global::<PluginKeymapRegistry>();
        let _short = registry.register(short).unwrap();
        let _long = registry.register(long).unwrap();
        let later = Instant::now() + Duration::from_secs(30);

        assert!(dispatch_live(stroke.clone(), Instant::now(), cx));
        assert!(!cx.global::<PluginKeymapRegistry>().pending().is_empty());
        assert!(
            fire_pending(None, later, None, cx),
            "the timer runs normally"
        );
        assert_eq!(*fired.borrow(), vec!["p.short".to_owned()]);

        assert!(dispatch_live(stroke.clone(), Instant::now(), cx));
        assert!(enter_safe_mode(cx));
        assert!(
            cx.global::<PluginKeymapRegistry>().pending().is_empty(),
            "latching cancels the armed prefix"
        );
        assert!(!fire_pending(None, later, None, cx));

        cx.global_mut::<PluginKeymapRegistry>()
            .feed(stroke, LIVE_CONTEXTS, Instant::now());
        assert!(!cx.global::<PluginKeymapRegistry>().pending().is_empty());
        assert!(
            !fire_pending(None, later, None, cx),
            "the timer checks the latch itself"
        );
        assert!(cx.global::<PluginKeymapRegistry>().pending().is_empty());
        assert_eq!(fired.borrow().len(), 1);
        assert!(exit_safe_mode(cx));
    });
}

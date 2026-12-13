use crate::msg::Msg;
use crate::sidebar::hover_card;
use crate::window::chrome::Chrome;
use ardia_state::shortcuts::Platform;
use ardia_state::tabs::Tab;
use gpui::{App, ClickEvent, Modifiers, MouseDownEvent, Window};

pub(crate) fn pop_out_press(event: &MouseDownEvent) -> bool {
    pop_out_modifiers(Platform::current(), event.modifiers)
}

fn pop_out_modifiers(platform: Platform, modifiers: Modifiers) -> bool {
    modifiers.number_of_modifiers() == 1
        && crate::keybindings::primary_modifier_on(platform, &modifiers)
}

pub(crate) fn pop_out_on_click(
    c: &Chrome,
    tab: &Tab,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let emit = c.emit.clone();
    let id = tab.id.clone();
    move |event, window, cx| {
        if let ClickEvent::Mouse(click) = event
            && pop_out_press(&click.down)
        {
            emit.send(Msg::PopOutTopApp(id.clone()), window, cx);
        }
    }
}

pub(crate) fn refresh_shown(tab: &Tab, shown: bool) -> Option<Msg> {
    if hover_card::away_from_pin(tab) {
        Some(Msg::Store(ardia_state::Action::ReturnToPinnedUrl {
            tab: tab.id.clone(),
        }))
    } else if shown && !tab.live.loading && !tab.url.is_empty() {
        Some(Msg::Reload {
            tab: tab.id.clone(),
            hard: false,
        })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_app_popout_requires_only_the_platform_shortcut_key() {
        for platform in [Platform::Mac, Platform::Windows, Platform::Linux] {
            let accepts = |modifiers| pop_out_modifiers(platform, modifiers);
            assert_eq!(accepts(Modifiers::command()), platform == Platform::Mac);
            assert_eq!(accepts(Modifiers::control()), platform != Platform::Mac);
            assert!(!accepts(Modifiers::command_shift()));
            assert!(!accepts(Modifiers::control_shift()));
            assert!(!accepts(Modifiers::none()));
        }
    }
}

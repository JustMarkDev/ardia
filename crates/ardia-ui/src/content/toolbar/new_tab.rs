use super::{
    FIELD_MIN_WIDTH, ToolbarPlan, TrailingItems, is_new_tab_page, items_fitting, minimum_slots,
    shows_incognito_badge, trailing_items, trailing_layout,
};
use crate::sidebar::EmptyFieldButtons;
use crate::window::chrome::Chrome;
use ardia_state::tabs::Tab;
use ardia_theme::layout::toolbar;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NewTabTrail {
    pub menus: EmptyFieldButtons,
    pub incognito_cue: bool,
}

impl NewTabTrail {
    pub fn shown(self) -> bool {
        self.menus != EmptyFieldButtons::default()
    }

    pub(super) fn fitted(
        self,
        later: f32,
        plan: impl Fn(NewTabTrail) -> ToolbarPlan,
    ) -> ToolbarPlan {
        let without_bookmarks = NewTabTrail {
            menus: EmptyFieldButtons {
                bookmarks: false,
                ..self.menus
            },
            ..self
        };
        let floor = if self.incognito_cue {
            FIELD_MIN_WIDTH
        } else if later > 0.0 {
            FIELD_MIN_WIDTH / 2.0
        } else {
            f32::NEG_INFINITY
        };
        for trail in [self, without_bookmarks] {
            if !trail.shown() {
                continue;
            }
            let planned = plan(trail);
            let unfolded = later <= 0.0 || planned.navigation_left.is_none();
            if unfolded && planned.field_width - later >= floor {
                return planned;
            }
        }
        plan(NewTabTrail::default())
    }

    pub(super) fn press_counter(self) -> Option<&'static str> {
        self.shown()
            .then_some("empty_tab_toolbar_extension_presses")
    }

    pub(super) fn reserved_field(self, minimum: f32) -> (f32, usize) {
        if self.shown() && !self.incognito_cue {
            (0.0, 0)
        } else {
            (minimum, 1)
        }
    }

    pub(super) fn items(
        self,
        row: &toolbar::ToolbarRow,
        room: f32,
        card_radius: f32,
        (casting, actions, guaranteed): (bool, usize, usize),
    ) -> Option<TrailingItems> {
        if !self.shown() {
            return None;
        }
        let floor = if self.incognito_cue {
            FIELD_MIN_WIDTH
        } else {
            0.0
        };
        let edge = trailing_layout(row, 1, card_radius).field_right - row.extension_button;
        let free = items_fitting(row, room - edge - floor);
        let needed = usize::from(casting)
            + actions
            + usize::from(self.menus.extensions)
            + usize::from(self.menus.bookmarks);
        let fit = needed.min(free).max(guaranteed);
        Some(new_tab_items(casting, actions, fit, self.menus))
    }
}

fn new_tab_items(
    casting: bool,
    actions: usize,
    slots: usize,
    menus: EmptyFieldButtons,
) -> TrailingItems {
    if !menus.extensions || slots <= minimum_slots(casting, actions) {
        let items = trailing_items(casting, actions, slots);
        let bookmarks = menus.bookmarks && slots > items.count();
        return TrailingItems { bookmarks, ..items };
    }
    let shown = actions.min(slots - usize::from(casting) - 1);
    TrailingItems {
        bookmarks: menus.bookmarks && slots > usize::from(casting) + shown + 1,
        cast: casting,
        actions: shown,
        overflow: true,
    }
}

pub(super) fn update_room(c: &Chrome, leading: bool) -> f32 {
    let tabs_shown = c.layout.sidebar.is_some() || c.layout.strip.is_some();
    let update_hidden = tabs_shown && c.state.sidebar_shown(c.window.id.as_str());
    if update_hidden || !leading {
        return 0.0;
    }
    crate::sidebar::update_button::slot(c, crate::sidebar::update_button::Fit::Icon)
}

pub(super) fn new_tab_trail(
    c: &Chrome,
    tab: Option<&Tab>,
    in_split: bool,
    owns_incognito: bool,
) -> NewTabTrail {
    if in_split || tab.is_none() || !is_new_tab_page(tab) || c.shows_extension_new_tab_page(tab) {
        return NewTabTrail::default();
    }
    NewTabTrail {
        menus: crate::sidebar::empty_field_buttons(
            ardia_state::shortcuts::Platform::current(),
            c.state.settings.show_bookmarks,
        ),
        incognito_cue: shows_incognito_badge(c, owns_incognito),
    }
}

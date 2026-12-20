use super::{ChromeLayout, LayoutInput};
use ardia_state::model::EffectiveLayout;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AddressChrome {
    #[default]
    Field,
    FieldHidden,
    Bare,
}

impl AddressChrome {
    pub fn of(minimalism: bool, field_hidden: bool) -> Self {
        if minimalism {
            AddressChrome::Bare
        } else if field_hidden {
            AddressChrome::FieldHidden
        } else {
            AddressChrome::Field
        }
    }

    pub fn field_hidden(self) -> bool {
        self != AddressChrome::Field
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarPlace {
    AbovePage,
    InSidebar,
    Nowhere,
}

impl ToolbarPlace {
    pub(super) fn of(input: &LayoutInput) -> Self {
        if !input.has_sidebar {
            ToolbarPlace::AbovePage
        } else if input.address == AddressChrome::Bare {
            ToolbarPlace::Nowhere
        } else if input.layout != EffectiveLayout::ArcSidebar {
            ToolbarPlace::AbovePage
        } else if input.address.field_hidden() {
            ToolbarPlace::Nowhere
        } else {
            ToolbarPlace::InSidebar
        }
    }

    pub(super) fn row_height(self, row: f32) -> f32 {
        if self == ToolbarPlace::AbovePage {
            row
        } else {
            0.0
        }
    }
}

impl ChromeLayout {
    pub fn sidebar_shows_address(&self) -> bool {
        self.layout == EffectiveLayout::ArcSidebar
    }

    pub fn toolbarless(&self) -> bool {
        self.toolbar_place != ToolbarPlace::AbovePage
    }
}

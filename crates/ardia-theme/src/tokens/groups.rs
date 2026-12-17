use super::*;

#[path = "agent.rs"]
pub mod agent;
#[path = "card_brand.rs"]
pub mod card_brand;
#[path = "group_palette.rs"]
pub mod group_palette;
#[path = "illustration.rs"]
pub mod illustration;
#[path = "onboarding.rs"]
pub mod onboarding;
#[path = "opacity.rs"]
pub mod opacity;
#[path = "postcard.rs"]
pub mod postcard;
#[path = "push_button.rs"]
pub mod push_button;
#[path = "sidebar_roles.rs"]
pub mod sidebar_roles;
#[path = "switcher.rs"]
pub mod switcher;

pub use sidebar_roles::{SidebarRoles, sidebar_roles};
pub use switcher::{SwitcherRoles, switcher_roles};

#[cfg(test)]
#[path = "role_groups_tests.rs"]
mod role_groups_tests;

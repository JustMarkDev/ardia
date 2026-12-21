use super::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProfilePatch {
    pub name: Option<String>,
    pub color: Option<ProfileColor>,
    pub icon: Option<Option<String>>,
    pub theme: Option<Option<Arc<ProfileTheme>>>,
    pub pinned_collapsed: Option<bool>,
    pub share_top_apps: Option<bool>,
    pub sync_tabs: Option<bool>,
    pub password_manager: Option<Option<String>>,
}

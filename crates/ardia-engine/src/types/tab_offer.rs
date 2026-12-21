use serde::{Deserialize, Serialize};

use crate::types::{EngineProfileId, EngineTabId, EngineWindowId, Rect};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TabOffer {
    pub id: String,
    pub url: String,
    pub foreground: bool,
    pub profile: String,
    pub profile_id: Option<EngineProfileId>,
    pub opener: Option<EngineTabId>,
    pub window: Option<EngineWindowId>,
    pub wants_window: bool,
    pub popup: Option<Rect>,
    pub from_click: bool,
    pub target_window: Option<EngineWindowId>,
    pub before: Option<EngineTabId>,
}

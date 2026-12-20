use super::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabSnapshot {
    #[serde(deserialize_with = "url_from_disk")]
    pub url: String,
    #[serde(
        default,
        skip_serializing_if = "crate::duplicate_tabs::OpeningLink::is_current",
        deserialize_with = "json::lenient"
    )]
    pub opening_link: crate::duplicate_tabs::OpeningLink,
    #[serde(default, deserialize_with = "json::lenient")]
    pub title: String,
    #[serde(default, deserialize_with = "json::lenient")]
    pub favicon: Option<String>,
    #[serde(default, deserialize_with = "pin_from_disk")]
    pub pin: Option<TabPin>,
    #[serde(default, deserialize_with = "json::lenient")]
    pub muted: bool,
    #[serde(
        default = "one",
        deserialize_with = "zoom",
        serialize_with = "json::serialize_f64"
    )]
    pub zoom: f64,
    #[serde(default, deserialize_with = "json::lenient")]
    pub custom_title: Option<String>,
    #[serde(default, deserialize_with = "json::lenient")]
    pub custom_icon: Option<String>,
    #[serde(default, deserialize_with = "pinned_url_from_disk")]
    pub pinned_url: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "pins::skip_pinned_favicon",
        deserialize_with = "pins::pinned_favicon_from_disk"
    )]
    pub pinned_favicon: Option<Arc<PinnedFavicon>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient_option"
    )]
    pub engine: Option<PageEngine>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub tile_letters: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub reopen_at_pinned_url: Option<bool>,
    pub profile_id: ProfileId,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient_option"
    )]
    pub container_id: Option<ContainerId>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::option_millis"
    )]
    pub last_active_at: Option<Millis>,
    #[serde(flatten)]
    pub extra: Fields,
}

impl TabSnapshot {
    pub fn copy_link_from(&mut self, tab: &Tab) {
        tab.saved_url().clone_into(&mut self.url);
        self.opening_link = tab.opening_link;
    }

    pub fn row_is_valid(row: &Value) -> bool {
        row.as_object()
            .is_some_and(|f| json::string(f.get("url")) && json::string(f.get("profileId")))
    }
}

impl Tab {
    pub fn history_key(&self) -> TabId {
        self.page
            .pending_restore()
            .map_or_else(|| self.id.clone(), TabId::new)
    }

    pub fn snapshot(&self) -> TabSnapshot {
        TabSnapshot {
            url: self.saved_url().to_owned(),
            opening_link: self.opening_link,
            title: self.title.clone(),
            favicon: self.favicon.clone(),
            pin: self.pin.clone(),
            muted: self.muted,
            zoom: self.zoom,
            custom_title: self.custom_title.clone(),
            custom_icon: self.custom_icon.clone(),
            pinned_url: self.pinned_url.clone(),
            pinned_favicon: self.pinned_favicon.clone(),
            engine: self.engine,
            tile_letters: self.tile_letters.clone(),
            reopen_at_pinned_url: self.reopen_at_pinned_url,
            profile_id: self.profile_id.clone(),
            container_id: self.container_id.clone(),
            last_active_at: Some(self.last_active_at),
            extra: Fields::new(),
        }
    }

    pub fn apply_snapshot(&mut self, snapshot: TabSnapshot, now: Millis) {
        self.url = snapshot.url;
        self.opening_link = snapshot.opening_link;
        self.live.opening_started_at = None;
        self.title = snapshot.title;
        self.favicon = snapshot.favicon;
        self.pin = snapshot.pin;
        self.muted = snapshot.muted;
        self.zoom = snapshot.zoom;
        self.custom_title = snapshot.custom_title;
        self.custom_icon = snapshot.custom_icon;
        self.pinned_url = snapshot.pinned_url;
        self.pinned_favicon = snapshot.pinned_favicon;
        self.engine = snapshot.engine;
        self.tile_letters = snapshot.tile_letters;
        self.reopen_at_pinned_url = snapshot.reopen_at_pinned_url;
        self.profile_id = snapshot.profile_id;
        self.container_id = snapshot.container_id;
        if let Some(last) = snapshot.last_active_at {
            self.last_active_at = last;
            self.restored_at = Some(now);
        }
        self.extra = snapshot.extra;
    }
}

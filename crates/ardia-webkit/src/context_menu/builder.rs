use super::*;

struct Builder<'a> {
    target: &'a Target,
    native: Vec<String>,
    menu: Vec<Entry>,
}

fn open(title: &str, url: &Option<String>, place: OpenMode, page: Option<&str>) -> Entry {
    let url = url.clone().unwrap_or_default();
    Entry::Item {
        title: title.into(),
        enabled: opens_from_page(&url, page),
        act: Act::Command(MenuCommand::Open { url, place }),
        checked: None,
    }
}

fn copy_address(title: &str, url: &Option<String>) -> Entry {
    item(title, Act::CopyAddress(url.clone().unwrap_or_default()))
}

impl Builder<'_> {
    fn take(&mut self, id: &'static str, title: Option<&'static str>) -> Option<Entry> {
        let at = self.native.iter().position(|n| n == id)?;
        self.native.remove(at);
        Some(Entry::Native {
            id,
            title,
            enabled: None,
        })
    }

    fn add(&mut self, entry: Option<Entry>) {
        if let Some(entry) = entry {
            self.menu.push(entry);
        }
    }

    fn push(&mut self, entry: Entry) {
        self.menu.push(entry);
    }

    fn separate(&mut self) {
        if self
            .menu
            .last()
            .is_some_and(|last| *last != Entry::Separator)
        {
            self.menu.push(Entry::Separator);
        }
    }

    fn share(&mut self, kind: ShareKind) {
        let shares = self.target.shares();
        if !shares.contains(&kind) {
            return;
        }
        let title = if shares.len() == 1 {
            "Share…"
        } else {
            kind.title()
        };
        let share = self.target.share_value(kind);
        self.push(item(title, Act::Command(MenuCommand::Share(share))));
    }

    fn link_items(&mut self) {
        let page = self.target.opener_page();
        let page = page.as_deref();
        let link = &self.target.link;
        self.push(open(
            "Open Link in New Tab",
            link,
            OpenMode::Background,
            page,
        ));
        self.push(open("Open Link in Split View", link, OpenMode::Split, page));
        self.push(Entry::Submenu {
            title: "Open Link in",
            children: vec![
                open("New Window", link, OpenMode::Window, page),
                open("Incognito Window", link, OpenMode::Incognito, page),
            ],
        });
        self.separate();
        let save = self.take("DownloadLinkedFile", Some("Save Link As…"));
        self.add(save);
        self.push(copy_address("Copy Link Address", link));
        self.share(ShareKind::Link);
    }

    fn image_items(&mut self) {
        let page = self.target.opener_page();
        let page = page.as_deref();
        let image = &self.target.image;
        self.push(open(
            "Open Image in New Tab",
            image,
            OpenMode::Background,
            page,
        ));
        let save = self.take("DownloadImage", Some("Save Image As…"));
        self.add(save);
        let copy = self.take("CopyImage", Some("Copy Image"));
        self.add(copy);
        self.push(copy_address("Copy Image Address", image));
        self.share(ShareKind::Image);
    }

    fn media_items(&mut self, kind: MediaKind) {
        let page = self.target.opener_page();
        let page = page.as_deref();
        let media = &self.target.media;
        let video = kind == MediaKind::Video;
        let noun = if video { "Video" } else { "Audio" };
        self.push(Entry::Item {
            title: "Loop".into(),
            act: Act::Page(PageAction::ToggleLoop),
            enabled: true,
            checked: Some(self.target.media_loops == Some(true)),
        });
        self.push(Entry::Item {
            title: "Show All Controls".into(),
            act: Act::Page(PageAction::ToggleControls),
            enabled: true,
            checked: Some(self.target.media_shows_controls == Some(true)),
        });
        self.separate();
        self.push(open(
            &format!("Open {noun} in New Tab"),
            media,
            OpenMode::Background,
            page,
        ));
        if video {
            self.push(item(
                "Save Video Frame As…",
                Act::Page(PageAction::SaveVideoFrame),
            ));
        }
        let save = self.take(
            "DownloadMedia",
            Some(if video {
                "Save Video As…"
            } else {
                "Save Audio As…"
            }),
        );
        self.add(save);
        if video {
            self.push(item(
                "Copy Video Frame",
                Act::Page(PageAction::CopyVideoFrame),
            ));
        }
        self.push(copy_address(&format!("Copy {noun} Address"), media));
        if video {
            let pip = self.take("TogglePictureInPicture", Some("Picture in Picture"));
            self.add(pip);
        }
        self.share(if video {
            ShareKind::Video
        } else {
            ShareKind::Audio
        });
    }

    fn selection_items(&mut self) {
        if self.target.link.is_none() {
            let look = self.take("LookUp", None);
            self.add(look);
            let translate = self.take("Translate", None);
            self.add(translate);
            self.separate();
        }
        let copy = self.take("Copy", Some("Copy"));
        self.add(copy);
        let highlight = self
            .take("CopyLinkWithHighlight", Some("Copy Link to Highlight"))
            .unwrap_or_else(|| Entry::Item {
                title: "Copy Link to Highlight".into(),
                act: Act::Nothing,
                enabled: false,
                checked: None,
            });
        self.push(highlight);
        let engine = if self.target.search_engine.is_empty() {
            "the Web".to_owned()
        } else {
            self.target.search_engine.clone()
        };
        let title = format!(
            "Search {engine} for \u{201c}{}\u{201d}",
            selection_label(&self.target.selection)
        );
        self.push(item(
            title,
            Act::Search {
                text: self.target.selection.clone(),
                engine: self.target.search_engine_id.clone(),
            },
        ));
        self.push(item("Print…", Act::Page(PageAction::Print)));
        self.share(ShareKind::Text);
    }

    fn editable_items(&mut self) {
        let look = self.take("LookUp", None);
        self.add(look);
        let translate = self.take("Translate", None);
        self.add(translate);
        self.separate();
        self.push(responder(
            "Emoji & Symbols",
            c"orderFrontCharacterPalette:",
            true,
        ));
        self.separate();
        self.push(responder("Undo", c"undo:", self.target.can_undo));
        self.push(responder("Redo", c"redo:", self.target.can_redo));
        self.separate();
        let selected = !self.target.selection.is_empty()
            || self
                .target
                .native_enabled
                .iter()
                .any(|id| id == "Cut" || id == "Copy");
        let pasteable = self.target.pasteable;
        self.push(responder("Cut", c"cut:", selected));
        self.push(responder("Copy", c"copy:", selected));
        let paste = match self.take("Paste", Some("Paste")) {
            Some(Entry::Native { id, title, .. }) => Entry::Native {
                id,
                title,
                enabled: Some(pasteable),
            },
            _ => responder("Paste", c"paste:", pasteable),
        };
        self.push(paste);
        self.push(responder(
            "Paste and Match Style",
            c"pasteAsPlainText:",
            pasteable,
        ));
        self.push(responder("Select All", c"selectAll:", true));
        self.separate();
        self.push(item("Print…", Act::Page(PageAction::Print)));
        self.separate();
        self.push(Entry::Submenu {
            title: "Writing Direction",
            children: vec![
                responder("Default", c"makeBaseWritingDirectionNatural:", true),
                responder(
                    "Left to Right",
                    c"makeBaseWritingDirectionLeftToRight:",
                    true,
                ),
                responder(
                    "Right to Left",
                    c"makeBaseWritingDirectionRightToLeft:",
                    true,
                ),
            ],
        });
    }

    fn page_items(&mut self) {
        self.push(Entry::Item {
            title: "Back".into(),
            act: Act::Command(MenuCommand::Back),
            enabled: self.target.can_go_back,
            checked: None,
        });
        self.push(Entry::Item {
            title: "Forward".into(),
            act: Act::Command(MenuCommand::Forward),
            enabled: self.target.can_go_forward,
            checked: None,
        });
        self.push(item("Reload", Act::Command(MenuCommand::Reload)));
        self.separate();
        self.push(Entry::Item {
            title: "Save As…".into(),
            act: Act::Command(MenuCommand::SavePage),
            enabled: self
                .target
                .page
                .as_deref()
                .is_some_and(crate::page_file::saves_page),
            checked: None,
        });
        self.push(item("Print…", Act::Page(PageAction::Print)));
        self.share(ShareKind::Page);
    }
}

pub fn build(target: &Target) -> Vec<Entry> {
    let mut b = Builder {
        target,
        native: target.native.clone(),
        menu: Vec::new(),
    };
    if target.editable {
        b.editable_items();
    } else {
        if target.link.is_some() {
            b.link_items();
        }
        if target.image.is_some() {
            b.separate();
            b.image_items();
        }
        if let Some(kind) = target.media_kind {
            b.separate();
            b.media_items(kind);
        }
        if !target.selection.is_empty() {
            b.separate();
            b.selection_items();
        }
        if target.is_plain_page() {
            b.page_items();
        }
    }
    b.separate();
    if !target.editable && target.is_plain_page() {
        b.push(Entry::Item {
            title: "View Page Source".into(),
            act: Act::Command(MenuCommand::ViewSource),
            enabled: target.page.as_deref().is_some_and(is_web_page_url),
            checked: None,
        });
    }
    let inspect = b
        .take("InspectElement", Some("Inspect"))
        .unwrap_or_else(|| item("Inspect", Act::Command(MenuCommand::Inspect)));
    b.push(inspect);
    if !target.selection.is_empty()
        && let Some(speech) = b.take("SpeechMenu", Some("Speech"))
    {
        b.separate();
        b.push(speech);
    }
    while b.menu.last() == Some(&Entry::Separator) {
        b.menu.pop();
    }
    b.menu
}

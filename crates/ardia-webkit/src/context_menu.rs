use std::path::PathBuf;

use parking_lot::Mutex;
use serde_json::{Value, json};

mod builder;
#[cfg(target_os = "macos")]
pub(crate) mod mac;
#[cfg(any(test, feature = "test-hooks", target_os = "macos"))]
mod video_frame;

pub use builder::build;
#[cfg(any(test, feature = "test-hooks", target_os = "macos"))]
pub use video_frame::{SaveFrameOutcome, finish_video_frame_capture, finish_video_frame_save};

pub const LABEL_LIMIT: usize = 50;
const LABEL_MIN_WORD_CUT: usize = 25;

pub fn selection_label(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = collapsed.chars().collect();
    if chars.len() <= LABEL_LIMIT {
        return collapsed;
    }
    let head: String = chars[..LABEL_LIMIT].iter().collect();
    let end = head
        .rfind(' ')
        .map(|at| head[..at].chars().count())
        .filter(|&at| at > LABEL_MIN_WORD_CUT)
        .unwrap_or(LABEL_LIMIT);
    let cut: String = chars[..end].iter().collect();
    format!("{cut}…")
}

pub fn is_web_page_url(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("http:") || lower.starts_with("https:") || lower.starts_with("file:")
}

const LONGEST_NAME: usize = 80;

pub fn file_stem(source: Option<&str>) -> Option<String> {
    source
        .and_then(|source| url::Url::parse(source).ok())
        .and_then(|url| {
            url.path_segments()
                .and_then(|mut segments| segments.next_back().map(str::to_owned))
        })
        .map(|last| {
            let decoded = percent_decoded(&last);
            let stem = match decoded.rfind('.') {
                Some(dot) if dot > 0 => decoded[..dot].to_owned(),
                _ => decoded,
            };
            stem.chars()
                .map(|c| {
                    if c == ':' || c == '/' || c == '\\' || c.is_control() {
                        '-'
                    } else {
                        c
                    }
                })
                .collect::<String>()
                .trim()
                .trim_start_matches('.')
                .chars()
                .take(LONGEST_NAME)
                .collect::<String>()
        })
        .filter(|stem| !stem.is_empty())
}

fn percent_decoded(text: &str) -> String {
    let escaped = text.replace('+', "%2B").replace('&', "%26");
    url::form_urlencoded::parse(format!("x={escaped}").as_bytes())
        .next()
        .map(|(_, value)| value.into_owned())
        .unwrap_or_else(|| text.to_owned())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMode {
    Current,
    Background,
    Foreground,
    Window,
    Incognito,
    Split,
}

pub const TEST_KEY: &str = "contextMenu";
pub const TEST_FILE: &str = "context-menu.json";

static TEST_DUMP: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn set_test_file(file: Option<PathBuf>) {
    *TEST_DUMP.lock() = file;
}

pub fn test_file() -> Option<PathBuf> {
    TEST_DUMP.lock().clone()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Video,
    Audio,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareKind {
    Text,
    Link,
    Image,
    Video,
    Audio,
    Page,
}

impl ShareKind {
    fn key(self) -> &'static str {
        match self {
            ShareKind::Text => "text",
            ShareKind::Link => "link",
            ShareKind::Image => "image",
            ShareKind::Video => "video",
            ShareKind::Audio => "audio",
            ShareKind::Page => "page",
        }
    }

    fn title(self) -> &'static str {
        match self {
            ShareKind::Text => "Share Text…",
            ShareKind::Link => "Share Link…",
            ShareKind::Image => "Share Image…",
            ShareKind::Video => "Share Video…",
            ShareKind::Audio => "Share Audio…",
            ShareKind::Page => "Share Page…",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoFrameFailure {
    Unavailable,
    WriteFailed,
}

pub const VIDEO_FRAME_UNAVAILABLE: &str =
    "Couldn't save video frame\nNo frame could be captured from this video.";
pub const VIDEO_FRAME_WRITE_FAILED: &str =
    "Couldn't save video frame\nThe file couldn't be written.";

impl VideoFrameFailure {
    pub fn message(self) -> &'static str {
        match self {
            VideoFrameFailure::Unavailable => VIDEO_FRAME_UNAVAILABLE,
            VideoFrameFailure::WriteFailed => VIDEO_FRAME_WRITE_FAILED,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MenuCommand {
    Open {
        url: String,
        place: OpenMode,
    },
    Share(Value),
    Search {
        text: String,
        engine: String,
        mode: OpenMode,
    },
    Back,
    Forward,
    Reload,
    SavePage,
    ViewSource,
    Inspect,
    VideoFrameSaveFailed(VideoFrameFailure),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageAction {
    ToggleLoop,
    ToggleControls,
    CopyVideoFrame,
    SaveVideoFrame,
    Print,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Command(MenuCommand),
    Page(PageAction),
    Search { text: String, engine: String },
    CopyAddress(String),
    Nothing,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Item {
        title: String,
        act: Act,
        enabled: bool,
        checked: Option<bool>,
    },
    Native {
        id: &'static str,
        title: Option<&'static str>,
        enabled: Option<bool>,
    },
    Responder {
        title: &'static str,
        selector: &'static std::ffi::CStr,
        enabled: bool,
    },
    Submenu {
        title: &'static str,
        children: Vec<Entry>,
    },
    Separator,
}

impl Entry {
    pub fn title(&self) -> &str {
        match self {
            Entry::Item { title, .. } => title,
            Entry::Native { id, title, .. } => title.unwrap_or(id),
            Entry::Responder { title, .. } | Entry::Submenu { title, .. } => title,
            Entry::Separator => "",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Target {
    pub link: Option<String>,
    pub link_text: String,
    pub image: Option<String>,
    pub media: Option<String>,
    pub media_kind: Option<MediaKind>,
    pub media_loops: Option<bool>,
    pub media_shows_controls: Option<bool>,
    pub editable: bool,
    pub selection: String,
    pub page: Option<String>,
    pub page_title: String,
    pub point: (f64, f64),
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub pasteable: bool,
    pub search_engine: String,
    pub search_engine_id: String,
    pub native: Vec<String>,
    pub native_enabled: Vec<String>,
    pub link_frame: Option<String>,
}

fn is_web(url: Option<&str>) -> bool {
    url.and_then(|u| u.split_once(':'))
        .is_some_and(|(scheme, _)| matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https"))
}

fn collapsed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn opens_from_page(url: &str, page: Option<&str>) -> bool {
    let scheme_of = |u: &str| u.split_once(':').map(|(s, _)| s.to_ascii_lowercase());
    match scheme_of(url).as_deref() {
        Some("http" | "https") => true,
        Some("about") => url.eq_ignore_ascii_case("about:blank"),
        Some(scheme @ ("file" | "ardia")) => page.and_then(scheme_of).as_deref() == Some(scheme),
        _ => false,
    }
}

impl Target {
    fn opener_page(&self) -> Option<String> {
        self.link_frame.clone().or_else(|| self.page.clone())
    }

    fn is_plain_page(&self) -> bool {
        self.link.is_none()
            && self.image.is_none()
            && self.media_kind.is_none()
            && self.selection.is_empty()
    }

    pub fn wants_selection(&self) -> bool {
        self.editable || self.native.iter().any(|id| id == "Copy" || id == "LookUp")
    }

    pub fn shares(&self) -> Vec<ShareKind> {
        if self.editable {
            return Vec::new();
        }
        let mut found = Vec::new();
        let link = is_web(self.link.as_deref());
        let selected_link = link && collapsed(&self.selection) == collapsed(&self.link_text);
        if !self.selection.is_empty() && !selected_link {
            found.push(ShareKind::Text);
        }
        if link {
            found.push(ShareKind::Link);
        }
        if is_web(self.image.as_deref()) {
            found.push(ShareKind::Image);
        }
        let media = is_web(self.media.as_deref());
        match self.media_kind {
            Some(MediaKind::Video) if media => found.push(ShareKind::Video),
            Some(MediaKind::Audio) if media => found.push(ShareKind::Audio),
            _ => {}
        }
        if found.is_empty() && self.is_plain_page_target() && is_web(self.page.as_deref()) {
            found.push(ShareKind::Page);
        }
        found
    }

    fn is_plain_page_target(&self) -> bool {
        self.link.is_none() && self.image.is_none() && self.media_kind.is_none()
    }

    fn share_value(&self, kind: ShareKind) -> Value {
        let mut share = json!({ "kind": kind.key(), "point": [self.point.0, self.point.1] });
        let url = |u: &Option<String>| json!(u.clone().unwrap_or_default());
        match kind {
            ShareKind::Text => share["text"] = json!(self.selection),
            ShareKind::Link => {
                share["url"] = url(&self.link);
                share["title"] = json!(self.link_text);
            }
            ShareKind::Image => share["url"] = url(&self.image),
            ShareKind::Video | ShareKind::Audio => share["url"] = url(&self.media),
            ShareKind::Page => {
                share["url"] = url(&self.page);
                share["title"] = json!(self.page_title);
            }
        }
        share
    }
}

fn item(title: impl Into<String>, act: Act) -> Entry {
    Entry::Item {
        title: title.into(),
        act,
        enabled: true,
        checked: None,
    }
}

fn responder(title: &'static str, selector: &'static std::ffi::CStr, enabled: bool) -> Entry {
    Entry::Responder {
        title,
        selector,
        enabled,
    }
}

pub fn titles(entries: &[Entry]) -> String {
    entries
        .iter()
        .filter(|e| **e != Entry::Separator)
        .map(Entry::title)
        .collect::<Vec<_>>()
        .join(" | ")
}

pub const SELECTION_SCRIPT: &str = "(() => { const a = document.activeElement; if (a && (a.localName === 'input' || a.localName === 'textarea')) { try { return a.value.substring(a.selectionStart, a.selectionEnd); } catch (e) { return ''; } } return String(getSelection()); })()";

pub const FIND_MEDIA: &str = "const at = document.elementFromPoint(x, y)?.closest(\"video, audio\"); const all = Array.from(document.querySelectorAll(\"video, audio\")); const named = (m) => !!src && (m.currentSrc === src || m.src === src); const m = (at && (!src || named(at)) ? at : null) || all.find(named) || (!src && all.length === 1 ? all[0] : null); if (!m) return null; ";

pub const MEDIA_FLAGS: &str = "return [m.loop, m.controls];";
pub const TOGGLE_LOOP: &str = "m.loop = !m.loop; return m.loop;";
pub const TOGGLE_CONTROLS: &str = "m.controls = !m.controls; return m.controls;";
pub const FRAME_CAPTURE: &str = "if (!m.videoWidth || !m.videoHeight) return null; const c = document.createElement('canvas'); c.width = m.videoWidth; c.height = m.videoHeight; const g = c.getContext('2d'); if (!g) return null; try { g.drawImage(m, 0, 0); return c.toDataURL('image/png'); } catch (e) { return null; }";

pub fn media_script(point: (f64, f64), src: &str, body: &str) -> String {
    let coordinate = |v: f64| if v.is_finite() { v } else { 0.0 };
    format!(
        "const x = {}, y = {}, src = {}; {FIND_MEDIA}{body}",
        coordinate(point.0),
        coordinate(point.1),
        Value::String(src.to_owned())
    )
}

pub fn frame_file_name(media: &str) -> String {
    let stem = file_stem(Some(media)).unwrap_or_else(|| "Video Frame".to_owned());
    format!("{stem}.png")
}

pub fn png_of_data_url(url: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let data = url.strip_prefix("data:image/png;base64,")?;
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()
        .filter(|bytes| !bytes.is_empty())
}

pub fn pick_label(pick: &str) -> Option<&str> {
    let label = pick.trim().split('\t').next()?.trim();
    (!label.is_empty()).then_some(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles_of(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(Entry::title).collect()
    }

    fn page() -> Target {
        Target {
            page: Some("https://example.com/a".into()),
            page_title: "Example".into(),
            search_engine: "Google".into(),
            native: vec![
                "DownloadLinkedFile".into(),
                "DownloadImage".into(),
                "CopyImage".into(),
                "InspectElement".into(),
            ],
            ..Target::default()
        }
    }

    #[test]
    fn a_link_gets_ardias_items_and_keeps_webkits_save_and_inspect() {
        let target = Target {
            link: Some("https://example.com/next".into()),
            link_text: "Next".into(),
            ..page()
        };
        let menu = build(&target);
        assert_eq!(
            titles_of(&menu),
            [
                "Open Link in New Tab",
                "Open Link in Split View",
                "Open Link in",
                "",
                "Save Link As…",
                "Copy Link Address",
                "Share…",
                "",
                "Inspect",
            ]
        );
        let Entry::Submenu { children, .. } = &menu[2] else {
            panic!("Open Link in is a submenu");
        };
        assert_eq!(titles_of(children), ["New Window", "Incognito Window"]);
        assert_eq!(
            menu[1],
            item(
                "Open Link in Split View",
                Act::Command(MenuCommand::Open {
                    url: "https://example.com/next".into(),
                    place: OpenMode::Split
                })
            )
        );
        let Entry::Item {
            act: Act::Command(MenuCommand::Share(share)),
            ..
        } = &menu[6]
        else {
            panic!("the share item shares the link");
        };
        assert_eq!(share["kind"], "link");
        assert_eq!(share["url"], "https://example.com/next");
        assert_eq!(share["title"], "Next");
    }

    #[test]
    fn a_linked_image_lists_both_and_names_each_share() {
        let target = Target {
            link: Some("https://example.com/next".into()),
            image: Some("https://example.com/a.png".into()),
            ..page()
        };
        let menu = titles_of(&build(&target)).join(" | ");
        assert_eq!(
            menu,
            "Open Link in New Tab | Open Link in Split View | Open Link in |  | Save Link As… | Copy Link Address | Share Link… |  | Open Image in New Tab | Save Image As… | Copy Image | Copy Image Address | Share Image… |  | Inspect"
        );
    }

    #[test]
    fn a_video_gets_the_media_items() {
        let target = Target {
            media: Some("https://example.com/v.mp4".into()),
            media_kind: Some(MediaKind::Video),
            media_loops: Some(true),
            native: vec![
                "DownloadMedia".into(),
                "TogglePictureInPicture".into(),
                "InspectElement".into(),
            ],
            ..page()
        };
        let menu = build(&target);
        assert_eq!(
            titles(&menu),
            "Loop | Show All Controls | Open Video in New Tab | Save Video Frame As… | Save Video As… | Copy Video Frame | Copy Video Address | Picture in Picture | Share… | Inspect"
        );
        assert!(matches!(
            menu[0],
            Entry::Item {
                checked: Some(true),
                ..
            }
        ));
        assert!(matches!(
            menu[1],
            Entry::Item {
                checked: Some(false),
                ..
            }
        ));
    }

    #[test]
    fn a_selection_offers_copy_search_and_the_highlight_link() {
        let target = Target {
            selection: "rust   ownership".into(),
            native: vec![
                "LookUp".into(),
                "Translate".into(),
                "Copy".into(),
                "CopyLinkWithHighlight".into(),
                "InspectElement".into(),
                "SpeechMenu".into(),
            ],
            ..page()
        };
        assert_eq!(
            titles(&build(&target)),
            "LookUp | Translate | Copy | Copy Link to Highlight | Search Google for \u{201c}rust ownership\u{201d} | Print… | Share… | Inspect | Speech"
        );
        let without = Target {
            native: Vec::new(),
            ..target
        };
        let menu = build(&without);
        assert!(menu.contains(&Entry::Item {
            title: "Copy Link to Highlight".into(),
            act: Act::Nothing,
            enabled: false,
            checked: None,
        }));
    }

    #[test]
    fn a_field_gets_the_editing_items() {
        let target = Target {
            editable: true,
            selection: "abc".into(),
            pasteable: true,
            can_undo: true,
            native: vec!["Paste".into()],
            ..page()
        };
        let menu = build(&target);
        assert_eq!(
            titles(&menu),
            "Emoji & Symbols | Undo | Redo | Cut | Copy | Paste | Paste and Match Style | Select All | Print… | Writing Direction | Inspect"
        );
        assert!(menu.contains(&responder("Redo", c"redo:", false)));
        assert!(menu.contains(&Entry::Native {
            id: "Paste",
            title: Some("Paste"),
            enabled: Some(true)
        }));
    }

    #[test]
    fn an_empty_spot_gets_navigation_print_and_share_page() {
        let target = Target {
            can_go_back: true,
            ..page()
        };
        let menu = build(&target);
        assert_eq!(
            titles(&menu),
            "Back | Forward | Reload | Save As… | Print… | Share… | View Page Source | Inspect"
        );
        assert!(matches!(&menu[1], Entry::Item { enabled: false, .. }));
        let local = Target {
            page: Some("file:///tmp/a.html".into()),
            ..page()
        };
        assert_eq!(
            titles(&build(&local)),
            "Back | Forward | Reload | Save As… | Print… | View Page Source | Inspect"
        );
        let uninspectable = Target {
            native: Vec::new(),
            ..page()
        };
        assert_eq!(
            build(&uninspectable).last(),
            Some(&item("Inspect", Act::Command(MenuCommand::Inspect)))
        );
    }

    #[test]
    fn only_page_safe_addresses_open_from_the_menu() {
        assert!(opens_from_page("https://a.com", None));
        assert!(opens_from_page("about:blank", None));
        assert!(!opens_from_page("about:config", None));
        assert!(!opens_from_page(
            "javascript:alert(1)",
            Some("https://a.com")
        ));
        assert!(!opens_from_page(
            "file:///etc/passwd",
            Some("https://a.com")
        ));
        assert!(opens_from_page(
            "file:///tmp/b.html",
            Some("file:///tmp/a.html")
        ));
    }

    #[test]
    fn a_field_whose_selection_the_page_cannot_read_keeps_cut_and_copy() {
        let target = Target {
            editable: true,
            selection: String::new(),
            native: vec!["Cut".into(), "Copy".into(), "Paste".into()],
            native_enabled: vec!["Cut".into(), "Copy".into(), "Paste".into()],
            ..page()
        };
        let menu = build(&target);
        assert!(menu.contains(&responder("Cut", c"cut:", true)));
        assert!(menu.contains(&responder("Copy", c"copy:", true)));
        let caret_only = Target {
            native_enabled: vec!["Paste".into()],
            ..target.clone()
        };
        let menu = build(&caret_only);
        assert!(
            menu.contains(&responder("Cut", c"cut:", false)),
            "WebKit's disabled Copy at a collapsed caret leaves Cut disabled"
        );
        assert!(menu.contains(&responder("Copy", c"copy:", false)));
        let nothing = Target {
            native: vec!["Paste".into()],
            native_enabled: vec!["Paste".into()],
            ..target
        };
        let menu = build(&nothing);
        assert!(menu.contains(&responder("Cut", c"cut:", false)));
        assert!(menu.contains(&responder("Copy", c"copy:", false)));
    }

    #[test]
    fn only_web_images_offer_share() {
        for image in [
            "data:image/png;base64,AAAA",
            "blob:https://a.com/1",
            "file:///tmp/a.png",
        ] {
            let target = Target {
                image: Some(image.into()),
                ..page()
            };
            assert!(target.shares().is_empty(), "{image}");
            assert!(!titles(&build(&target)).contains("Share"), "{image}");
        }
        let web = Target {
            image: Some("https://a.com/a.png".into()),
            ..page()
        };
        assert_eq!(web.shares(), vec![ShareKind::Image]);
    }

    #[test]
    fn links_the_menu_cannot_open_get_disabled_open_items() {
        let target = Target {
            link: Some("mailto:someone@example.com".into()),
            ..page()
        };
        let menu = build(&target);
        let enabled = |title: &str| {
            fn find<'a>(entries: &'a [Entry], title: &str) -> Option<&'a Entry> {
                entries.iter().find_map(|e| match e {
                    Entry::Submenu { children, .. } => find(children, title),
                    e if e.title() == title => Some(e),
                    _ => None,
                })
            }
            match find(&menu, title) {
                Some(Entry::Item { enabled, .. }) => *enabled,
                other => panic!("{title}: {other:?}"),
            }
        };
        for title in [
            "Open Link in New Tab",
            "Open Link in Split View",
            "New Window",
            "Incognito Window",
        ] {
            assert!(!enabled(title), "{title} can't open a mailto: link");
        }
        assert!(enabled("Copy Link Address"));
    }

    #[test]
    fn a_known_media_source_never_falls_back_to_another_video() {
        assert!(FIND_MEDIA.contains("(!src && all.length === 1 ? all[0] : null)"));
        let script = media_script((1.0, 2.0), "https://a.com/v.mp4", TOGGLE_LOOP);
        assert!(script.starts_with("const x = 1, y = 2, src = \"https://a.com/v.mp4\";"));
    }

    #[test]
    fn a_file_link_from_a_remote_frame_cannot_open_from_a_local_page() {
        let local = Target {
            page: Some("file:///tmp/top.html".into()),
            link: Some("file:///etc/hosts".into()),
            ..page()
        };
        let enabled = |target: &Target| {
            build(target).iter().any(|e| {
                matches!(e, Entry::Item { title, enabled: true, .. } if title == "Open Link in New Tab")
            })
        };
        assert!(enabled(&local), "a local page may open its own file links");
        let framed = Target {
            link_frame: Some("https://remote.example/frame.html".into()),
            ..local
        };
        assert!(
            !enabled(&framed),
            "a link inside a remote frame is judged by that frame, not the top page"
        );
    }
}

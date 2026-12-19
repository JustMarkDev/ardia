use std::sync::Arc;

use ardia_engine::ArmedPanel;
use ardia_state::TabId;
use parking_lot::Mutex;

pub const CUSTOM_FILES: &str = "Custom Files";
pub const ALL_FILES: &str = "All Files";
pub const FORMAT_LABEL: &str = "Format:";

const GROUPS: &[(&str, &str)] = &[
    ("image/*", "public.image"),
    ("audio/*", "public.audio"),
    ("video/*", "public.movie"),
    ("text/*", "public.text"),
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UploadAsk {
    pub multiple: bool,
    pub directories: bool,
    pub origin: String,
    pub documents: Option<i32>,
}

pub fn frame_origin(protocol: &str, host: &str, port: isize) -> String {
    let scheme = protocol.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https") {
        return String::new();
    }
    let host = host.trim();
    if host.is_empty() {
        return String::new();
    }
    let bracketed = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    let raw = if port > 0 && port <= u16::MAX as isize {
        format!("{scheme}://{bracketed}:{port}/")
    } else {
        format!("{scheme}://{bracketed}/")
    };
    crate::site_settings::origin_of(&raw).unwrap_or_default()
}

pub type Answerer = Arc<dyn Fn(&TabId, &UploadAsk) -> ArmedPanel + Send + Sync>;

static ANSWERER: Mutex<Option<Answerer>> = Mutex::new(None);

pub fn install(answerer: Answerer) {
    *ANSWERER.lock() = Some(answerer);
}

pub fn armed(tab: &TabId, ask: &UploadAsk) -> ArmedPanel {
    let answerer = ANSWERER.lock().clone();
    answerer.map_or(ArmedPanel::NotArmed, |answer| answer(tab, ask))
}

pub const MAX_ACCEPTED: usize = 64;
pub const MAX_ACCEPTED_RAW: usize = MAX_ACCEPTED * 4;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Accepted {
    Identifier(&'static str),
    Mime(String),
    Extension(String),
}

pub fn accepted(mimes: &[String], extensions: &[String]) -> Vec<Accepted> {
    let by_mime = mimes.iter().filter_map(|mime| {
        let mime = mime.trim().to_ascii_lowercase();
        if mime.is_empty() {
            return None;
        }
        Some(
            GROUPS
                .iter()
                .find(|(group, _)| *group == mime)
                .map_or(Accepted::Mime(mime), |(_, id)| Accepted::Identifier(id)),
        )
    });
    let by_extension = extensions.iter().filter_map(|ext| {
        let ext = ext.trim();
        let ext = ext.strip_prefix('.').unwrap_or(ext);
        (!ext.is_empty()).then(|| Accepted::Extension(ext.to_owned()))
    });
    let mut seen = std::collections::HashSet::new();
    by_mime
        .chain(by_extension)
        .filter(|item| seen.insert(item.clone()))
        .take(MAX_ACCEPTED)
        .collect()
}

pub fn picks(paths: Vec<String>, multiple: bool) -> Option<Vec<String>> {
    let mut paths: Vec<String> = paths.into_iter().filter(|p| !p.is_empty()).collect();
    if !multiple {
        paths.truncate(1);
    }
    (!paths.is_empty()).then_some(paths)
}

#[cfg(target_os = "macos")]
pub(crate) mod mac {
    use std::cell::RefCell;

    use objc2::rc::{Allocated, Retained, Weak};
    use objc2::runtime::{AnyClass, AnyObject, Bool, NSObject, NSObjectProtocol, Sel};
    use objc2::{AllocAnyThread, ClassType, DefinedClass, class, define_class, msg_send, sel};
    use objc2_foundation::{NSArray, NSEdgeInsets, NSRect, NSSize, NSString, NSURL};
    use objc2_uniform_type_identifiers::UTType;

    use super::{
        ALL_FILES, Accepted, CUSTOM_FILES, FORMAT_LABEL, MAX_ACCEPTED_RAW, UploadAsk, accepted,
        frame_origin,
    };

    pub struct ChooserIvars {
        panel: Weak<AnyObject>,
        types: Retained<NSArray<UTType>>,
        directories: bool,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "ArdiaGpuiWebKitUploadTypes"]
        #[ivars = ChooserIvars]
        pub struct TypeChooser;

        unsafe impl NSObjectProtocol for TypeChooser {}

        impl TypeChooser {
            #[unsafe(method(choose:))]
            fn choose(&self, popup: &AnyObject) {
                let Some(panel) = self.ivars().panel.load() else {
                    return;
                };
                let index: isize = unsafe { msg_send![popup, indexOfSelectedItem] };
                let all = NSArray::<UTType>::new();
                let chosen = if index == 0 { &*self.ivars().types } else { &*all };
                unsafe {
                    let _: () = msg_send![&*panel, setAllowedContentTypes: chosen];
                }
                choose_kinds(&panel, self.ivars().directories);
            }
        }
    );

    impl TypeChooser {
        fn make(
            panel: &AnyObject,
            types: Retained<NSArray<UTType>>,
            directories: bool,
        ) -> Retained<Self> {
            let this = Self::alloc().set_ivars(ChooserIvars {
                panel: Weak::new(panel),
                types,
                directories,
            });
            unsafe { msg_send![super(this), init] }
        }
    }

    static CHOOSER_KEY: u8 = 0;

    fn keep_with(popup: &AnyObject, chooser: &TypeChooser) {
        unsafe {
            objc2::ffi::objc_setAssociatedObject(
                (popup as *const AnyObject).cast_mut(),
                std::ptr::addr_of!(CHOOSER_KEY).cast(),
                (chooser as *const TypeChooser)
                    .cast::<AnyObject>()
                    .cast_mut(),
                objc2::ffi::OBJC_ASSOCIATION_RETAIN_NONATOMIC,
            );
        }
    }

    fn choose_kinds(panel: &AnyObject, directories: bool) {
        unsafe {
            let _: () = msg_send![panel, setCanChooseFiles: Bool::YES];
            let _: () = msg_send![panel, setCanChooseDirectories: Bool::new(directories)];
        }
    }

    pub(super) fn read_strings(found: &AnyObject) -> Vec<String> {
        let is_list: Bool =
            unsafe { msg_send![found, isKindOfClass: NSArray::<AnyObject>::class()] };
        if !is_list.as_bool() {
            return Vec::new();
        }
        let count: usize = unsafe { msg_send![found, count] };
        let limit = count.min(MAX_ACCEPTED_RAW);
        let mut out = Vec::with_capacity(limit);
        for index in 0..limit {
            let item: Option<Retained<AnyObject>> =
                unsafe { msg_send![found, objectAtIndex: index] };
            let Some(item) = item else {
                continue;
            };
            let Ok(item) = item.downcast::<NSString>() else {
                continue;
            };
            let copy: Retained<NSString> =
                unsafe { msg_send![class!(NSString), stringWithString: &*item] };
            out.push(copy.to_string());
        }
        out
    }

    fn strings(parameters: &AnyObject, selector: Sel) -> Vec<String> {
        let responds: Bool = unsafe { msg_send![parameters, respondsToSelector: selector] };
        if !responds.as_bool() {
            return Vec::new();
        }
        let found: Option<Retained<AnyObject>> =
            unsafe { msg_send![parameters, performSelector: selector] };
        let Some(found) = found else {
            return Vec::new();
        };
        read_strings(&found)
    }

    pub fn ask_of(parameters: &AnyObject, frame: &AnyObject) -> UploadAsk {
        unsafe {
            let multiple: Bool = msg_send![parameters, allowsMultipleSelection];
            let directories: Bool = msg_send![parameters, allowsDirectories];
            let security: Option<Retained<AnyObject>> = msg_send![frame, securityOrigin];
            let origin = security
                .map(|origin| {
                    let protocol: Option<Retained<NSString>> = msg_send![&*origin, protocol];
                    let host: Option<Retained<NSString>> = msg_send![&*origin, host];
                    let port: isize = msg_send![&*origin, port];
                    frame_origin(
                        &protocol.map(|s| s.to_string()).unwrap_or_default(),
                        &host.map(|s| s.to_string()).unwrap_or_default(),
                        port,
                    )
                })
                .unwrap_or_default();
            UploadAsk {
                multiple: multiple.as_bool(),
                directories: directories.as_bool(),
                origin,
                documents: None,
            }
        }
    }

    fn content_types(parameters: &AnyObject) -> Vec<Retained<UTType>> {
        let wanted = accepted(
            &strings(parameters, sel!(_acceptedMIMETypes)),
            &strings(parameters, sel!(_acceptedFileExtensions)),
        );
        let mut seen: Vec<String> = Vec::new();
        let mut out = Vec::new();
        for item in wanted {
            let kind = match &item {
                Accepted::Identifier(id) => UTType::typeWithIdentifier(&NSString::from_str(id)),
                Accepted::Mime(mime) => UTType::typeWithMIMEType(&NSString::from_str(mime)),
                Accepted::Extension(ext) => {
                    UTType::typeWithFilenameExtension(&NSString::from_str(ext))
                }
            };
            let Some(kind) = kind else {
                continue;
            };
            let identifier = kind.identifier().to_string();
            if seen.contains(&identifier) {
                continue;
            }
            seen.push(identifier);
            out.push(kind);
        }
        out
    }

    fn offer_types(panel: &AnyObject, types: Vec<Retained<UTType>>, directories: bool) -> bool {
        if types.is_empty() {
            return false;
        }
        let list = NSArray::from_retained_slice(&types);
        unsafe {
            let _: () = msg_send![panel, setAllowedContentTypes: &*list];
            let popup: Allocated<AnyObject> = msg_send![class!(NSPopUpButton), alloc];
            let popup: Retained<AnyObject> =
                msg_send![popup, initWithFrame: NSRect::ZERO, pullsDown: Bool::NO];
            let _: () = msg_send![&*popup, addItemWithTitle: &*NSString::from_str(CUSTOM_FILES)];
            let _: () = msg_send![&*popup, addItemWithTitle: &*NSString::from_str(ALL_FILES)];
            let chooser = TypeChooser::make(panel, list, directories);
            let _: () = msg_send![&*popup, setTarget: &*chooser];
            let _: () = msg_send![&*popup, setAction: sel!(choose:)];
            let _: () = msg_send![&*popup, sizeToFit];
            keep_with(&popup, &chooser);
            let label: Retained<AnyObject> = msg_send![
                class!(NSTextField),
                labelWithString: &*NSString::from_str(FORMAT_LABEL)
            ];
            let views = NSArray::from_retained_slice(&[label, popup]);
            let row: Retained<AnyObject> =
                msg_send![class!(NSStackView), stackViewWithViews: &*views];
            let insets = NSEdgeInsets {
                top: 8.0,
                left: 12.0,
                bottom: 8.0,
                right: 12.0,
            };
            let _: () = msg_send![&*row, setEdgeInsets: insets];
            let size: NSSize = msg_send![&*row, fittingSize];
            let _: () = msg_send![&*row, setFrameSize: size];
            let _: () = msg_send![panel, setAccessoryView: &*row];
            let _: () = msg_send![panel, setAccessoryViewDisclosed: Bool::YES];
        }
        true
    }

    pub fn file_urls(paths: &[String]) -> Retained<NSArray<NSURL>> {
        let urls: Vec<Retained<NSURL>> = paths
            .iter()
            .map(|path| NSURL::fileURLWithPath(&NSString::from_str(path)))
            .collect();
        NSArray::from_retained_slice(&urls)
    }

    pub type Picked = Box<dyn FnOnce(Option<Vec<String>>)>;

    pub fn show(
        window: &AnyObject,
        ask: &UploadAsk,
        parameters: &AnyObject,
        done: Picked,
    ) -> Option<Retained<AnyObject>> {
        let class = AnyClass::get(c"NSOpenPanel")?;
        unsafe {
            let panel: Option<Retained<AnyObject>> = msg_send![class, openPanel];
            let panel = panel?;
            let _: () = msg_send![&*panel, setAllowsMultipleSelection: Bool::new(ask.multiple)];
            if offer_types(&panel, content_types(parameters), ask.directories) {
                crate::telemetry::note_webkit_count("uploadFiltered");
            }
            choose_kinds(&panel, ask.directories);
            let shown = panel.clone();
            let done = RefCell::new(Some(done));
            let carried = crate::counted::carried();
            let block = block2::RcBlock::new(move |response: isize| {
                let _counting = carried.enter();
                let Some(done) = done.borrow_mut().take() else {
                    return;
                };
                let paths = (response == 1).then(|| {
                    let urls: Retained<NSArray<NSURL>> = msg_send![&*shown, URLs];
                    urls.iter()
                        .filter_map(|url| url.path().map(|p| p.to_string()))
                        .collect::<Vec<_>>()
                });
                done(paths);
            });
            let _: () =
                msg_send![&*panel, beginSheetModalForWindow: window, completionHandler: &*block];
            Some(panel)
        }
    }

    pub fn dismiss(panel: &AnyObject) {
        unsafe {
            let _: () = msg_send![panel, cancel: None::<&AnyObject>];
        }
    }

    #[test]
    fn raw_accept_strings_are_bounded_before_copying() {
        use objc2::runtime::AnyObject;
        use objc2_foundation::{NSArray, NSString};

        let sample = NSString::from_str(".txt");
        let items: Vec<&NSString> = vec![&*sample; 10_000];
        let array = NSArray::from_slice(&items);
        let raw: &AnyObject = &array;
        assert_eq!(read_strings(raw).len(), MAX_ACCEPTED_RAW);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owned(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn accept_types_follow_the_old_app_groups_mimes_and_extensions() {
        assert_eq!(
            accepted(
                &owned(&["IMAGE/*", "application/pdf", " ", "video/*", "image/*"]),
                &owned(&[".PNG", "txt", ".", ""]),
            ),
            vec![
                Accepted::Identifier("public.image"),
                Accepted::Mime("application/pdf".into()),
                Accepted::Identifier("public.movie"),
                Accepted::Extension("PNG".into()),
                Accepted::Extension("txt".into()),
            ]
        );
        assert!(accepted(&[], &[]).is_empty());
        let many: Vec<String> = (0..100_000).map(|n| format!(".x{n}")).collect();
        assert_eq!(accepted(&[], &many).len(), MAX_ACCEPTED);
    }

    #[test]
    fn picks_keep_one_file_unless_the_field_takes_many() {
        let two = owned(&["/a", "", "/b"]);
        assert_eq!(picks(two.clone(), false), Some(owned(&["/a"])));
        assert_eq!(picks(two, true), Some(owned(&["/a", "/b"])));
        assert_eq!(picks(owned(&[""]), true), None);
        assert_eq!(picks(Vec::new(), false), None);
    }

    #[test]
    fn frame_origin_matches_web_origin_rules() {
        assert_eq!(
            frame_origin("HTTPS", "Example.COM", 443),
            "https://example.com"
        );
        assert_eq!(
            frame_origin("http", "example.com", 8080),
            "http://example.com:8080"
        );
        assert_eq!(frame_origin("http", "example.com", 0), "http://example.com");
        assert_eq!(frame_origin("http", "::1", 8080), "http://[::1]:8080");
        assert_eq!(frame_origin("file", "", 0), "");
        assert_eq!(frame_origin("https", "", 0), "");
    }
}

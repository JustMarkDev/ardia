use std::ffi::CStr;
use std::path::PathBuf;
use std::ptr;

use objc2::{AnyThread, Message, class, msg_send, rc::Retained, runtime::AnyObject};
#[expect(
    deprecated,
    reason = "Preserve the existing file-copy pasteboard format"
)]
use objc2_app_kit::NSFilenamesPboardType;
use objc2_app_kit::{
    NSPasteboard, NSPasteboardNameFind, NSPasteboardTypeFileURL, NSPasteboardTypeHTML,
    NSPasteboardTypePNG, NSPasteboardTypeRTF, NSPasteboardTypeRTFD, NSPasteboardTypeString,
    NSPasteboardTypeTIFF,
};
use objc2_foundation::{NSArray, NSAttributedString, NSData, NSString, NSURL};
use smallvec::SmallVec;
use strum::IntoEnumIterator as _;
#[cfg(test)]
use uuid::Uuid;

use gpui::{
    ClipboardEntry, ClipboardItem, ClipboardString, ExternalPaths, Image, ImageFormat, hash,
};

pub struct Pasteboard {
    inner: Retained<NSPasteboard>,
    text_hash_type: Retained<NSString>,
    metadata_type: Retained<NSString>,
}

impl Pasteboard {
    pub fn general() -> Option<Self> {
        let pasteboard: Option<Retained<NSPasteboard>> =
            unsafe { msg_send![class!(NSPasteboard), generalPasteboard] };
        pasteboard.map(Self::new)
    }

    pub fn find() -> Option<Self> {
        let pasteboard: Option<Retained<NSPasteboard>> =
            unsafe { msg_send![class!(NSPasteboard), pasteboardWithName: NSPasteboardNameFind] };
        pasteboard.map(Self::new)
    }

    pub fn with_name(name: &str) -> Self {
        Self::new(NSPasteboard::pasteboardWithName(&NSString::from_str(name)))
    }

    #[cfg(test)]
    pub fn unique() -> Self {
        let name = NSString::from_str(&format!("zed-test-pasteboard-{}", Uuid::new_v4()));
        Self::new(NSPasteboard::pasteboardWithName(&name))
    }

    fn new(inner: Retained<NSPasteboard>) -> Self {
        // These constructors return autoreleased objects, but a Pasteboard can
        // outlive the autorelease pool in which it was created.
        Self {
            inner,
            text_hash_type: NSString::from_str("zed-text-hash"),
            metadata_type: NSString::from_str("zed-metadata"),
        }
    }

    pub fn read(&self) -> Option<ClipboardItem> {
        unsafe {
            let first_item_file_url = self
                .first_item_file_url()
                .map(|url| NSURL::URLWithString(&url).filter(|url| url.isFileURL()));

            // Check for file paths first
            #[expect(
                deprecated,
                reason = "Preserve the existing file-copy pasteboard format"
            )]
            let filenames = match first_item_file_url {
                Some(None) => None,
                _ => self.inner.propertyListForType(NSFilenamesPboardType),
            };
            if let Some(filenames) = filenames
                .as_ref()
                .and_then(|filenames| filenames.downcast_ref::<NSArray>())
            {
                let mut paths = SmallVec::new();
                for file in filenames {
                    if let Some(file) = file.downcast_ref::<NSString>() {
                        let path = file.UTF8String();
                        if path.is_null() {
                            continue;
                        }
                        let path = CStr::from_ptr(path).to_string_lossy().into_owned();
                        paths.push(PathBuf::from(path));
                    }
                }
                if !paths.is_empty() {
                    let mut entries = vec![ClipboardEntry::ExternalPaths(ExternalPaths(paths))];

                    // Also include the string representation so text editors can
                    // paste the path as text.
                    if let Some(string_item) = self.read_string_from_pasteboard().or_else(|| {
                        let url = first_item_file_url.flatten()?.absoluteString()?;
                        Some(ClipboardEntry::String(ClipboardString::new(
                            url.to_string(),
                        )))
                    }) {
                        entries.push(string_item);
                    }

                    return Some(ClipboardItem { entries });
                }
            }

            // Next, check for a plain string.
            if let Some(string_entry) = self.read_string_from_pasteboard() {
                return Some(ClipboardItem {
                    entries: vec![string_entry],
                });
            }

            if let Some(string_entry) = self.read_plain_text_from_rich_text() {
                let mut entries = vec![string_entry];
                entries.extend(
                    ImageFormat::iter()
                        .find_map(|format| self.read_image(format))
                        .into_iter()
                        .flat_map(|item| item.entries),
                );
                return Some(ClipboardItem { entries });
            }

            // Finally, try the various supported image types.
            for format in ImageFormat::iter() {
                if let Some(item) = self.read_image(format) {
                    return Some(item);
                }
            }
        }

        None
    }

    fn read_image(&self, format: ImageFormat) -> Option<ClipboardItem> {
        let ut_type = UTType::from(format);

        let types = self.inner.types()?;
        if types.containsObject(ut_type.inner()) {
            self.data_for_type(ut_type.inner()).map(|bytes| {
                let id = hash(&bytes);

                ClipboardItem {
                    entries: vec![ClipboardEntry::Image(Image { format, bytes, id })],
                }
            })
        } else {
            None
        }
    }

    fn read_string_from_pasteboard(&self) -> Option<ClipboardEntry> {
        let pasteboard_types = self.inner.types()?;
        let string_type = NSString::from_str("public.utf8-plain-text");

        if !pasteboard_types.containsObject(&string_type) {
            return None;
        }

        let text_bytes = self.data_for_type(&string_type)?;

        let text = String::from_utf8_lossy(&text_bytes).to_string();
        let metadata = self
            .data_for_type(&self.text_hash_type)
            .and_then(|hash_bytes| {
                let hash_bytes = hash_bytes.as_slice().try_into().ok()?;
                let hash = u64::from_be_bytes(hash_bytes);
                let metadata = self.data_for_type(&self.metadata_type)?;

                if hash == ClipboardString::text_hash(&text) {
                    String::from_utf8(metadata).ok()
                } else {
                    None
                }
            });

        Some(ClipboardEntry::String(ClipboardString { text, metadata }))
    }

    /// The file URL flavor of the first pasteboard item, which AppKit also bridges to
    /// `NSFilenamesPboardType`, turning any non-file URL in it into the path `/`.
    fn first_item_file_url(&self) -> Option<Retained<NSString>> {
        unsafe {
            let items: Option<Retained<NSArray>> = msg_send![&*self.inner, pasteboardItems];
            let item: Option<Retained<AnyObject>> = msg_send![&*items?, firstObject];
            msg_send![&*item?, stringForType: NSPasteboardTypeFileURL]
        }
    }

    /// Converts RTFD, RTF or HTML on the pasteboard to plain text, in that order of preference,
    /// moving on to the next flavor whenever one holds no visible text.
    fn read_plain_text_from_rich_text(&self) -> Option<ClipboardEntry> {
        let types = self.inner.types()?;
        [RichText::Rtfd, RichText::Rtf, RichText::Html]
            .into_iter()
            .find_map(|kind| {
                let pasteboard_type = kind.pasteboard_type();
                if !types.containsObject(pasteboard_type) {
                    return None;
                }
                let data = self.inner.dataForType(pasteboard_type)?;
                let text: String = kind
                    .plain_text(&data)?
                    .chars()
                    .filter(|character| *character != ATTACHMENT_CHARACTER)
                    .collect();
                if text.trim().is_empty() {
                    return None;
                }
                Some(ClipboardEntry::String(ClipboardString::new(text)))
            })
    }

    fn data_for_type(&self, kind: &NSString) -> Option<Vec<u8>> {
        self.inner.dataForType(kind).map(|data| data.to_vec())
    }

    pub fn write(&self, item: ClipboardItem) {
        if let [ClipboardEntry::Image(image)] = item.entries.as_slice() {
            self.write_image(image);
            return;
        }

        let mut filenames = Vec::new();
        let mut text: Option<ClipboardString> = None;
        for entry in item.entries {
            match entry {
                ClipboardEntry::ExternalPaths(paths) => {
                    for path in paths.paths() {
                        let Some(path) = path.to_str().filter(|path| !path.contains('\0')) else {
                            return;
                        };
                        filenames.push(NSString::from_str(path));
                    }
                }
                ClipboardEntry::String(string) => {
                    if let Some(combined) = &mut text {
                        combined.text.push_str(&string.text);
                        if combined.metadata.is_none() {
                            combined.metadata = string.metadata;
                        }
                    } else {
                        text = Some(string);
                    }
                }
                ClipboardEntry::Image(_) => {}
            }
        }

        self.inner.clearContents();
        if !filenames.is_empty() {
            self.write_files(&filenames);
        }
        if let Some(text) = text {
            self.write_plaintext(&text);
        }
    }

    fn write_files(&self, filenames: &[Retained<NSString>]) {
        let paths_array = NSArray::from_retained_slice(filenames);
        #[expect(
            deprecated,
            reason = "Preserve the existing file-copy pasteboard format"
        )]
        unsafe {
            self.inner
                .setPropertyList_forType(&paths_array, NSFilenamesPboardType);
        }
    }

    fn write_plaintext(&self, string: &ClipboardString) {
        unsafe {
            let text_bytes = NSData::with_bytes(string.text.as_bytes());
            self.inner
                .setData_forType(Some(&text_bytes), NSPasteboardTypeString);

            if let Some(metadata) = string.metadata.as_ref() {
                let hash_bytes = ClipboardString::text_hash(&string.text).to_be_bytes();
                let hash_bytes = NSData::with_bytes(&hash_bytes);
                self.inner
                    .setData_forType(Some(&hash_bytes), &self.text_hash_type);

                let metadata_bytes = NSData::with_bytes(metadata.as_bytes());
                self.inner
                    .setData_forType(Some(&metadata_bytes), &self.metadata_type);
            }
        }
    }

    fn write_image(&self, image: &Image) {
        self.inner.clearContents();

        let bytes = NSData::with_bytes(&image.bytes);

        self.inner
            .setData_forType(Some(&bytes), UTType::from(image.format).inner());
    }
}

const ATTACHMENT_CHARACTER: char = '\u{fffc}';

#[derive(Clone, Copy, PartialEq)]
enum RichText {
    Rtfd,
    Rtf,
    Html,
}

impl RichText {
    fn pasteboard_type(self) -> &'static NSString {
        unsafe {
            match self {
                Self::Rtfd => NSPasteboardTypeRTFD,
                Self::Rtf => NSPasteboardTypeRTF,
                Self::Html => NSPasteboardTypeHTML,
            }
        }
    }

    fn plain_text(self, data: &NSData) -> Option<String> {
        let no_attributes = ptr::null_mut::<*mut AnyObject>();
        let attributed: Option<Retained<NSAttributedString>> = unsafe {
            match self {
                Self::Rtfd => msg_send![
                    NSAttributedString::alloc(),
                    initWithRTFD: data,
                    documentAttributes: no_attributes
                ],
                Self::Rtf => msg_send![
                    NSAttributedString::alloc(),
                    initWithRTF: data,
                    documentAttributes: no_attributes
                ],
                Self::Html => return plain_text_of_html(data),
            }
        };
        Some(attributed?.string().to_string())
    }
}

const NS_XML_DOCUMENT_TIDY_HTML: usize = 1 << 9;
const NS_XML_NODE_LOAD_EXTERNAL_ENTITIES_NEVER: usize = 1 << 19;
const NS_UTF8_STRING_ENCODING: usize = 4;
const NS_WINDOWS_CP1252_STRING_ENCODING: usize = 12;

/// Extracts the visible text of HTML with Foundation's XML parser in tidy-HTML mode, without
/// WebKit: external entities are never loaded, nothing is fetched, and `head`, `script`, `style`,
/// `noscript` and `template` are dropped. Safe on any thread.
fn plain_text_of_html(data: &NSData) -> Option<String> {
    let html = decode_html(data);
    unsafe {
        let document: Option<Retained<AnyObject>> = msg_send![
            msg_send![class!(NSXMLDocument), alloc],
            initWithXMLString: &*html,
            options: NS_XML_DOCUMENT_TIDY_HTML | NS_XML_NODE_LOAD_EXTERNAL_ENTITIES_NEVER,
            error: ptr::null_mut::<*mut AnyObject>()
        ];
        let document = document?;
        let root: Option<Retained<AnyObject>> = msg_send![&*document, rootElement];
        let root = root?;
        let nodes_for_xpath = |xpath: &str| -> Vec<Retained<AnyObject>> {
            let nodes: Option<Retained<NSArray>> = msg_send![
                &*document,
                nodesForXPath: &*NSString::from_str(xpath),
                error: ptr::null_mut::<*mut AnyObject>()
            ];
            nodes.map(|nodes| nodes.to_vec()).unwrap_or_default()
        };
        for hidden in nodes_for_xpath("//head|//script|//style|//noscript|//template") {
            let _: () = msg_send![&*hidden, detach];
        }
        for block in nodes_for_xpath(
            "//br|//p|//div|//li|//tr|//td|//th|//h1|//h2|//h3|//h4|//h5|//h6|//pre|//blockquote",
        ) {
            let line_break: Retained<AnyObject> = msg_send![
                class!(NSXMLNode),
                textWithStringValue: &*NSString::from_str("\n")
            ];
            let _: () = msg_send![&*block, addChild: &*line_break];
        }
        let text: Option<Retained<NSString>> = msg_send![&*root, stringValue];
        Some(text?.to_string())
    }
}

fn decode_html(data: &NSData) -> Retained<NSString> {
    let bytes = data.to_vec();
    let decode = |encoding: usize| -> Option<Retained<NSString>> {
        unsafe { msg_send![NSString::alloc(), initWithData: data, encoding: encoding] }
    };
    declared_html_encoding(&bytes)
        .and_then(decode)
        .or_else(|| {
            std::str::from_utf8(&bytes)
                .is_ok()
                .then(|| decode(NS_UTF8_STRING_ENCODING))
                .flatten()
        })
        .or_else(|| decode(NS_WINDOWS_CP1252_STRING_ENCODING))
        .unwrap_or_default()
}

fn declared_html_encoding(bytes: &[u8]) -> Option<usize> {
    let head = bytes[..bytes.len().min(65536)].to_ascii_lowercase();
    let mut rest = head.as_slice();
    while let Some(start) = find(rest, b"<meta") {
        rest = &rest[start + b"<meta".len()..];
        let tag = &rest[..find(rest, b">").unwrap_or(rest.len())];
        let Some(charset) = find(tag, b"charset") else {
            continue;
        };
        let value = tag[charset + b"charset".len()..].trim_ascii_start();
        let Some(value) = value.strip_prefix(b"=") else {
            continue;
        };
        let value = value.trim_ascii_start();
        let value = value
            .strip_prefix(b"\"")
            .or_else(|| value.strip_prefix(b"'"))
            .unwrap_or(value)
            .trim_ascii_start();
        let name_len = value
            .iter()
            .take_while(|byte| byte.is_ascii_alphanumeric() || b"_.:-".contains(byte))
            .count();
        if name_len == 0 {
            continue;
        }
        let name = std::str::from_utf8(&value[..name_len]).ok()?;
        return iana_to_ns_string_encoding(name);
    }
    None
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn iana_to_ns_string_encoding(name: &str) -> Option<usize> {
    use core_foundation::{base::TCFType as _, string::CFString};
    use core_foundation_sys::string::{
        CFStringConvertEncodingToNSStringEncoding, CFStringConvertIANACharSetNameToEncoding,
        kCFStringEncodingInvalidId,
    };
    let name = CFString::new(name);
    let encoding = unsafe { CFStringConvertIANACharSetNameToEncoding(name.as_concrete_TypeRef()) };
    if encoding == kCFStringEncodingInvalidId {
        return None;
    }
    Some(unsafe { CFStringConvertEncodingToNSStringEncoding(encoding) } as usize)
}

impl From<ImageFormat> for UTType {
    fn from(value: ImageFormat) -> Self {
        match value {
            ImageFormat::Png => Self::png(),
            ImageFormat::Jpeg => Self::jpeg(),
            ImageFormat::Tiff => Self::tiff(),
            ImageFormat::Webp => Self::webp(),
            ImageFormat::Gif => Self::gif(),
            ImageFormat::Bmp => Self::bmp(),
            ImageFormat::Svg => Self::svg(),
            ImageFormat::Ico => Self::ico(),
            ImageFormat::Pnm => Self::pnm(),
        }
    }
}

// See https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/
pub struct UTType(Retained<NSString>);

impl UTType {
    pub fn png() -> Self {
        // https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/png
        Self(unsafe { NSPasteboardTypePNG }.retain()) // This is a rare case where there's a built-in NSPasteboardType
    }

    pub fn jpeg() -> Self {
        // https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/jpeg
        Self(NSString::from_str("public.jpeg"))
    }

    pub fn gif() -> Self {
        // https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/gif
        Self(NSString::from_str("com.compuserve.gif"))
    }

    pub fn webp() -> Self {
        // https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/webp
        Self(NSString::from_str("org.webmproject.webp"))
    }

    pub fn bmp() -> Self {
        // https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/bmp
        Self(NSString::from_str("com.microsoft.bmp"))
    }

    pub fn svg() -> Self {
        // https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/svg
        Self(NSString::from_str("public.svg-image"))
    }

    pub fn ico() -> Self {
        // https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/ico
        Self(NSString::from_str("com.microsoft.ico"))
    }

    pub fn tiff() -> Self {
        // https://developer.apple.com/documentation/uniformtypeidentifiers/uttype-swift.struct/tiff
        Self(unsafe { NSPasteboardTypeTIFF }.retain()) // This is a rare case where there's a built-in NSPasteboardType
    }

    pub fn pnm() -> Self {
        //https://en.wikipedia.org/w/index.php?title=Netpbm&oldid=1336679433 under Uniform Type Identifier
        Self(NSString::from_str("public.pbm"))
    }

    fn inner(&self) -> &NSString {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use gpui::{ClipboardEntry, ClipboardItem, ClipboardString, ImageFormat};
    use objc2::{MainThreadMarker, rc::autoreleasepool};
    use objc2_foundation::{NSDictionary, NSRange};

    use super::*;

    #[test]
    fn test_string() {
        let pasteboard = Pasteboard::unique();
        assert_eq!(pasteboard.read(), None);

        let item = ClipboardItem::new_string("1".to_string());
        pasteboard.write(item.clone());
        assert_eq!(pasteboard.read(), Some(item));

        let item = ClipboardItem {
            entries: vec![ClipboardEntry::String(
                ClipboardString::new("2".to_string()).with_json_metadata(vec![3, 4]),
            )],
        };
        pasteboard.write(item.clone());
        assert_eq!(pasteboard.read(), Some(item));

        let text_from_other_app = "text from other app";
        unsafe {
            let bytes = NSData::with_bytes(text_from_other_app.as_bytes());
            pasteboard
                .inner
                .setData_forType(Some(&bytes), NSPasteboardTypeString);
        }
        assert_eq!(
            pasteboard.read(),
            Some(ClipboardItem::new_string(text_from_other_app.to_string()))
        );

        for text in ["", "héllo\0世界🦀"] {
            let item = ClipboardItem::new_string(text.to_string());
            pasteboard.write(item.clone());
            assert_eq!(pasteboard.read(), Some(item));
        }
    }

    #[test]
    fn test_custom_types_survive_creation_autorelease_pool() {
        let pasteboard = autoreleasepool(|_| Pasteboard::unique());

        assert_eq!(pasteboard.text_hash_type.to_string(), "zed-text-hash");
        assert_eq!(pasteboard.metadata_type.to_string(), "zed-metadata");

        let item = ClipboardItem {
            entries: vec![ClipboardEntry::String(
                ClipboardString::new("retained pasteboard".to_string())
                    .with_json_metadata(vec![1, 2]),
            )],
        };
        autoreleasepool(|_| pasteboard.write(item.clone()));
        assert_eq!(autoreleasepool(|_| pasteboard.read()), Some(item));
    }

    #[test]
    fn test_read_external_path() {
        let pasteboard = Pasteboard::unique();

        unsafe {
            simulate_external_file_copy(&pasteboard, &["/test.txt"]);
        }

        let item = pasteboard.read().expect("should read clipboard item");

        // Test both ExternalPaths and String entries exist
        assert_eq!(item.entries.len(), 2);

        // Test first entry is ExternalPaths
        match &item.entries[0] {
            ClipboardEntry::ExternalPaths(ep) => {
                assert_eq!(ep.paths(), &[PathBuf::from("/test.txt")]);
            }
            other => panic!("expected ExternalPaths, got {:?}", other),
        }

        // Test second entry is String
        match &item.entries[1] {
            ClipboardEntry::String(s) => {
                assert_eq!(s.text(), "/test.txt");
            }
            other => panic!("expected String, got {:?}", other),
        }
    }

    #[test]
    fn test_read_external_paths_with_spaces() {
        let pasteboard = Pasteboard::unique();
        let paths = ["/some file with spaces.txt"];

        unsafe {
            simulate_external_file_copy(&pasteboard, &paths);
        }

        let item = pasteboard.read().expect("should read clipboard item");

        match &item.entries[0] {
            ClipboardEntry::ExternalPaths(ep) => {
                assert_eq!(ep.paths(), &[PathBuf::from("/some file with spaces.txt")]);
            }
            other => panic!("expected ExternalPaths, got {:?}", other),
        }
    }

    #[test]
    fn test_read_multiple_external_paths() {
        let pasteboard = Pasteboard::unique();
        let paths = ["/file.txt", "/image.png"];

        unsafe {
            simulate_external_file_copy(&pasteboard, &paths);
        }

        let item = pasteboard.read().expect("should read clipboard item");
        assert_eq!(item.entries.len(), 2);

        // Test both ExternalPaths and String entries exist
        match &item.entries[0] {
            ClipboardEntry::ExternalPaths(ep) => {
                assert_eq!(
                    ep.paths(),
                    &[PathBuf::from("/file.txt"), PathBuf::from("/image.png"),]
                );
            }
            other => panic!("expected ExternalPaths, got {:?}", other),
        }

        match &item.entries[1] {
            ClipboardEntry::String(s) => {
                assert_eq!(s.text(), "/file.txt\n/image.png");
                assert_eq!(s.metadata, None);
            }
            other => panic!("expected String, got {:?}", other),
        }

        pasteboard.inner.clearContents();
        pasteboard.write(item.clone());
        assert_eq!(pasteboard.read(), Some(item));
    }

    #[test]
    fn test_write_external_paths() {
        let pasteboard = Pasteboard::unique();
        let paths = [
            PathBuf::from("/file.txt"),
            PathBuf::from("/some file with spaces.txt"),
            PathBuf::from("/dir/image.png"),
        ];

        let item = ClipboardItem {
            entries: vec![ClipboardEntry::ExternalPaths(ExternalPaths(
                paths.iter().cloned().collect(),
            ))],
        };
        pasteboard.write(item);

        let item = pasteboard.read().expect("should read clipboard item");
        let [ClipboardEntry::ExternalPaths(files), ..] = item.entries.as_slice() else {
            panic!("expected files, got {item:?}");
        };
        assert_eq!(files.paths(), &paths);
    }

    #[test]
    fn test_invalid_path_preserves_clipboard() {
        use std::os::unix::ffi::OsStrExt;

        let pasteboard = Pasteboard::unique();
        let original = ClipboardItem::new_string("previous contents".into());
        pasteboard.write(original.clone());
        let invalid = PathBuf::from(std::ffi::OsStr::from_bytes(b"/file-\xff"));
        pasteboard.write(ClipboardItem {
            entries: vec![ClipboardEntry::ExternalPaths(ExternalPaths(
                [PathBuf::from("/valid"), invalid].into_iter().collect(),
            ))],
        });
        assert_eq!(pasteboard.read(), Some(original));
    }

    fn write_only(pasteboard: &Pasteboard, kind: &str, bytes: &[u8]) {
        let kind = NSString::from_str(kind);
        unsafe {
            pasteboard
                .inner
                .declareTypes_owner(&NSArray::from_slice(&[&*kind]), None)
        };
        pasteboard
            .inner
            .setData_forType(Some(&NSData::with_bytes(bytes)), &kind);
    }

    const RTF: &[u8] = br"{\rtf1\ansi{\fonttbl\f0 Helvetica;}\f0 Hello \b rich\b0  w\u246?rld}";

    #[test]
    fn test_read_rtf_only_as_plain_text() {
        let pasteboard = Pasteboard::unique();
        write_only(&pasteboard, "public.rtf", RTF);
        assert_eq!(
            pasteboard.read(),
            Some(ClipboardItem::new_string(
                "Hello rich w\u{f6}rld".to_string()
            ))
        );
    }

    #[test]
    fn test_read_flat_rtfd_only_as_plain_text() {
        let rtfd = unsafe {
            let rich: Option<Retained<NSAttributedString>> = msg_send![
                NSAttributedString::alloc(),
                initWithRTF: &*NSData::with_bytes(RTF),
                documentAttributes: ptr::null_mut::<*mut AnyObject>()
            ];
            let rich = rich.expect("valid RTF");
            let length = rich.length();
            let data: Option<Retained<NSData>> = msg_send![
                &*rich,
                RTFDFromRange: NSRange::new(0, length),
                documentAttributes: &*NSDictionary::<NSString, AnyObject>::new()
            ];
            data.expect("flat RTFD").to_vec()
        };
        let pasteboard = Pasteboard::unique();
        write_only(&pasteboard, "com.apple.flat-rtfd", &rtfd);
        assert_eq!(
            pasteboard.read(),
            Some(ClipboardItem::new_string(
                "Hello rich w\u{f6}rld".to_string()
            ))
        );
    }

    #[test]
    fn test_plain_text_wins_over_rich_text() {
        let pasteboard = Pasteboard::unique();
        write_only(&pasteboard, "public.rtf", RTF);
        unsafe {
            pasteboard
                .inner
                .addTypes_owner(&NSArray::from_slice(&[NSPasteboardTypeString]), None);
            pasteboard
                .inner
                .setData_forType(Some(&NSData::with_bytes(b"plain")), NSPasteboardTypeString);
        }
        assert_eq!(
            pasteboard.read(),
            Some(ClipboardItem::new_string("plain".to_string()))
        );
    }

    fn write_all(pasteboard: &Pasteboard, flavors: &[(&str, &[u8])]) {
        let kinds = flavors
            .iter()
            .map(|(kind, _)| NSString::from_str(kind))
            .collect::<Vec<_>>();
        unsafe {
            pasteboard
                .inner
                .declareTypes_owner(&NSArray::from_retained_slice(&kinds), None)
        };
        for (kind, (_, bytes)) in kinds.iter().zip(flavors) {
            pasteboard
                .inner
                .setData_forType(Some(&NSData::with_bytes(bytes)), kind);
        }
    }

    fn attachment_only_rtfd() -> Vec<u8> {
        unsafe {
            let attachment: Retained<AnyObject> = msg_send![
                msg_send![class!(NSTextAttachment), alloc],
                initWithData: &*NSData::with_bytes(b"attached"),
                ofType: &*NSString::from_str("public.data")
            ];
            let rich: Retained<NSAttributedString> = msg_send![
                class!(NSAttributedString),
                attributedStringWithAttachment: &*attachment
            ];
            assert_eq!(rich.string().to_string(), ATTACHMENT_CHARACTER.to_string());
            let data: Option<Retained<NSData>> = msg_send![
                &*rich,
                RTFDFromRange: NSRange::new(0, rich.length()),
                documentAttributes: &*NSDictionary::<NSString, AnyObject>::new()
            ];
            data.expect("flat RTFD").to_vec()
        }
    }

    fn read_html_without_loading(html: impl Fn(&str, &str) -> String) -> Option<ClipboardItem> {
        use std::io::Write as _;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let secret_path =
            std::env::temp_dir().join(format!("gpui-pasteboard-entity-{}", Uuid::new_v4()));
        std::fs::File::create(&secret_path)
            .unwrap()
            .write_all(b"LOCAL-ENTITY-SECRET")
            .unwrap();
        let pasteboard = Pasteboard::unique();
        let secret_url = format!("file://{}", secret_path.display());
        write_only(
            &pasteboard,
            "public.html",
            html(&origin, &secret_url).as_bytes(),
        );
        let item = pasteboard.read();
        std::fs::remove_file(&secret_path).ok();
        assert_eq!(
            listener.accept().map(|_| ()).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock,
            "reading HTML made a network request"
        );
        item
    }

    #[test]
    fn test_html_only_reads_visible_text_without_loading_anything() {
        assert!(MainThreadMarker::new().is_none());
        let item = read_html_without_loading(|origin, secret| {
            format!(
                r#"<!DOCTYPE html [
<!ENTITY remote SYSTEM "{origin}/entity">
<!ENTITY local SYSTEM "{secret}">
]>
<html><head><title>Hidden title</title><style>p {{ color: red }}</style>
<link rel="stylesheet" href="{origin}/style.css"></head>
<body><p>Hello <b>html</b>&remote;&local;</p><script>document.write("scripted")</script>
<img src="{origin}/image.png"><noscript>no script</noscript><div>second line</div></body></html>"#
            )
        });
        assert_eq!(
            item,
            Some(ClipboardItem::new_string(
                "Hello html&remote;&local;\n\nsecond line\n\n".to_string()
            ))
        );
    }

    #[test]
    fn test_well_formed_xhtml_never_loads_external_entities() {
        let item = read_html_without_loading(|origin, secret| {
            format!(
                r#"<?xml version="1.0"?>
<!DOCTYPE html [
<!ENTITY remote SYSTEM "{origin}/entity">
<!ENTITY local SYSTEM "{secret}">
]>
<html><head><script src="{origin}/script.js"></script></head>
<body><p>Hello &remote;&local;xhtml</p><img src="{origin}/image.png"/></body></html>"#
            )
        });
        assert_eq!(
            item,
            Some(ClipboardItem::new_string("Hello xhtml\n".to_string()))
        );
    }

    #[test]
    fn test_html_charset_from_meta() {
        let mut html = b"<html><head><meta charset=\"windows-1252\"></head><body><p>caf".to_vec();
        html.extend([0xe9]);
        html.extend(b"</p></body></html>");
        let pasteboard = Pasteboard::unique();
        write_only(&pasteboard, "public.html", &html);
        assert_eq!(
            pasteboard.read(),
            Some(ClipboardItem::new_string("caf\u{e9}\n\n".to_string()))
        );
    }

    #[test]
    fn test_attachment_only_rtfd_falls_through_to_rtf() {
        let pasteboard = Pasteboard::unique();
        write_all(
            &pasteboard,
            &[
                ("com.apple.flat-rtfd", &attachment_only_rtfd()),
                ("public.rtf", RTF),
            ],
        );
        assert_eq!(
            pasteboard.read(),
            Some(ClipboardItem::new_string(
                "Hello rich w\u{f6}rld".to_string()
            ))
        );
    }

    #[test]
    fn test_attachment_only_rtfd_falls_through_to_html() {
        let pasteboard = Pasteboard::unique();
        write_all(
            &pasteboard,
            &[
                ("com.apple.flat-rtfd", &attachment_only_rtfd()),
                ("public.html", b"<p>Hello <b>html</b></p>"),
            ],
        );
        assert_eq!(
            pasteboard.read(),
            Some(ClipboardItem::new_string("Hello html\n\n".to_string()))
        );
    }

    #[test]
    fn test_first_item_file_url_without_plain_text_pastes_the_url() {
        let pasteboard = Pasteboard::unique();
        write_all(
            &pasteboard,
            &[
                ("public.file-url", b"file:///tmp/some%20file.txt"),
                ("public.html", b"<p>Hello <b>html</b></p>"),
            ],
        );
        assert_eq!(
            pasteboard.read(),
            Some(ClipboardItem {
                entries: vec![
                    ClipboardEntry::ExternalPaths(ExternalPaths(
                        [PathBuf::from("/tmp/some file.txt")].into_iter().collect()
                    )),
                    ClipboardEntry::String(ClipboardString::new(
                        "file:///tmp/some%20file.txt".to_string()
                    )),
                ]
            })
        );
    }

    #[test]
    fn test_non_file_url_in_file_url_flavor_is_ignored() {
        let pasteboard = Pasteboard::unique();
        write_all(
            &pasteboard,
            &[
                ("public.file-url", b"https://example.com/"),
                ("public.rtf", RTF),
            ],
        );
        assert_eq!(
            pasteboard.read(),
            Some(ClipboardItem::new_string(
                "Hello rich w\u{f6}rld".to_string()
            ))
        );
    }

    #[test]
    fn test_read_image() {
        let pasteboard = Pasteboard::unique();

        // Smallest valid PNG: 1x1 transparent pixel
        let png_bytes: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x62, 0x00, 0x00, 0x00, 0x02, 0x00, 0x01, 0xE5, 0x27, 0xDE, 0xFC, 0x00, 0x00,
            0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];

        unsafe {
            let ns_png_type = NSPasteboardTypePNG;
            let types_array = NSArray::from_slice(&[ns_png_type]);
            pasteboard.inner.declareTypes_owner(&types_array, None);

            let data = NSData::with_bytes(png_bytes);
            pasteboard.inner.setData_forType(Some(&data), ns_png_type);
        }

        let item = pasteboard.read().expect("should read PNG image");

        // Test Image entry exists
        assert_eq!(item.entries.len(), 1);
        match &item.entries[0] {
            ClipboardEntry::Image(img) => {
                assert_eq!(img.format, ImageFormat::Png);
                assert_eq!(img.bytes, png_bytes);
            }
            other => panic!("expected Image, got {:?}", other),
        }
    }

    unsafe fn simulate_external_file_copy(pasteboard: &Pasteboard, paths: &[&str]) {
        unsafe {
            let ns_paths = paths
                .iter()
                .map(|path| NSString::from_str(path))
                .collect::<Vec<_>>();
            let ns_array = NSArray::from_retained_slice(&ns_paths);

            #[expect(
                deprecated,
                reason = "Preserve the existing file-copy pasteboard format"
            )]
            let types_array = NSArray::from_slice(&[NSFilenamesPboardType, NSPasteboardTypeString]);
            pasteboard.inner.declareTypes_owner(&types_array, None);

            #[expect(
                deprecated,
                reason = "Preserve the existing file-copy pasteboard format"
            )]
            pasteboard
                .inner
                .setPropertyList_forType(&ns_array, NSFilenamesPboardType);

            let joined = paths.join("\n");
            let bytes = NSData::with_bytes(joined.as_bytes());
            pasteboard
                .inner
                .setData_forType(Some(&bytes), NSPasteboardTypeString);
        }
    }
}

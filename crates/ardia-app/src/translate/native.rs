use std::sync::Arc;

use futures::future::LocalBoxFuture;

pub type Answer<T> = LocalBoxFuture<'static, Result<T, String>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LanguageStatus {
    Installed,
    Supported,
    Unsupported,
}

impl LanguageStatus {
    pub fn parse(text: &str) -> LanguageStatus {
        match text {
            "installed" => LanguageStatus::Installed,
            "supported" => LanguageStatus::Supported,
            _ => LanguageStatus::Unsupported,
        }
    }
}

pub type Blocks = Vec<Option<Vec<String>>>;

pub trait Translator: Send + Sync {
    fn available(&self) -> bool;
    fn user_languages(&self) -> Vec<String>;
    fn language_name(&self, language: &str) -> String;
    fn detect(&self, text: &str) -> Option<String>;
    fn status(&self, source: &str, target: &str) -> Answer<LanguageStatus>;
    fn supported_languages(&self) -> Answer<Vec<String>>;
    fn prepare(&self, source: &str, target: &str) -> Answer<()>;
    fn translate_blocks(
        &self,
        source: &str,
        target: &str,
        blocks: Vec<Vec<String>>,
        owner: &str,
    ) -> Answer<Blocks>;
    fn open(&self, owner: &str) -> Answer<()>;
    fn cancel(&self, owner: &str);
}

pub struct NoTranslator;

impl Translator for NoTranslator {
    fn available(&self) -> bool {
        false
    }

    fn user_languages(&self) -> Vec<String> {
        Vec::new()
    }

    fn language_name(&self, language: &str) -> String {
        language.to_owned()
    }

    fn detect(&self, _text: &str) -> Option<String> {
        None
    }

    fn status(&self, _source: &str, _target: &str) -> Answer<LanguageStatus> {
        Box::pin(async { Ok(LanguageStatus::Unsupported) })
    }

    fn supported_languages(&self) -> Answer<Vec<String>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn prepare(&self, _source: &str, _target: &str) -> Answer<()> {
        Box::pin(async { Err("needs macOS 26".to_owned()) })
    }

    fn translate_blocks(
        &self,
        _source: &str,
        _target: &str,
        blocks: Vec<Vec<String>>,
        _owner: &str,
    ) -> Answer<Blocks> {
        Box::pin(async move { Ok(blocks.iter().map(|_| None).collect()) })
    }

    fn open(&self, _owner: &str) -> Answer<()> {
        Box::pin(async { Ok(()) })
    }

    fn cancel(&self, _owner: &str) {}
}

pub fn system_translator() -> Arc<dyn Translator> {
    #[cfg(translate_shim)]
    {
        if has_system_translation() {
            load_in_background();
        }
        Arc::new(swift::SwiftTranslator)
    }
    #[cfg(not(translate_shim))]
    {
        Arc::new(NoTranslator)
    }
}

#[cfg(any(translate_shim, test))]
const TRANSLATION_MACOS: u32 = 26;

#[cfg(any(translate_shim, test))]
fn major_at_least(version: Option<&str>, major: u32) -> bool {
    version
        .and_then(|version| version.split('.').next())
        .and_then(|first| first.trim().parse::<u32>().ok())
        .is_some_and(|found| found >= major)
}

#[cfg(translate_shim)]
fn has_system_translation() -> bool {
    static FOUND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| {
        major_at_least(crate::telemetry::os_version().as_deref(), TRANSLATION_MACOS)
    })
}

#[cfg(translate_shim)]
fn load_in_background() {
    let carried = crate::counted::carried();
    let _ = std::thread::Builder::new()
        .name("ardia-translate-load".into())
        .spawn(move || {
            let _counting = carried.enter();
            swift::library();
        });
}

#[cfg(translate_shim)]
mod swift {
    use std::ffi::{CStr, CString, c_char, c_void};
    use std::sync::OnceLock;

    use futures::channel::oneshot;
    use serde_json::{Value, json};

    use super::{Answer, Blocks, LanguageStatus, Translator};

    type Reply = extern "C" fn(*mut c_void, *const c_char);

    pub(super) struct Library {
        free: unsafe extern "C" fn(*mut c_char),
        available: unsafe extern "C" fn() -> bool,
        user_languages: unsafe extern "C" fn() -> *mut c_char,
        language_name: unsafe extern "C" fn(*const c_char) -> *mut c_char,
        detect: unsafe extern "C" fn(*const c_char) -> *mut c_char,
        call: unsafe extern "C" fn(*const c_char, *const c_char, *mut c_void, Reply),
    }

    const BUNDLED: &CStr = c"@executable_path/../Frameworks/libardia_translate.dylib";

    fn candidates() -> Vec<CString> {
        #[cfg(debug_assertions)]
        if let Ok(built) = CString::new(env!("ARDIA_TRANSLATE_DYLIB")) {
            return vec![built, BUNDLED.to_owned()];
        }
        vec![BUNDLED.to_owned()]
    }

    #[cfg(all(test, target_os = "macos", debug_assertions))]
    #[test]
    fn debug_translation_prefers_the_rebuilt_library_before_the_bundle() {
        let rebuilt = CString::new(env!("ARDIA_TRANSLATE_DYLIB")).unwrap();
        assert_eq!(candidates(), [rebuilt, BUNDLED.to_owned()]);
    }

    unsafe fn resolve<F: Copy>(handle: *mut c_void, name: &CStr) -> Option<F> {
        assert_eq!(size_of::<F>(), size_of::<*mut c_void>());
        let found = unsafe { libc::dlsym(handle, name.as_ptr()) };
        (!found.is_null()).then(|| unsafe { std::mem::transmute_copy::<*mut c_void, F>(&found) })
    }

    fn open() -> Option<Library> {
        let flags = libc::RTLD_NOW | libc::RTLD_LOCAL;
        let handle = candidates()
            .iter()
            .map(|path| unsafe { libc::dlopen(path.as_ptr(), flags) })
            .find(|handle| !handle.is_null())?;
        unsafe {
            Some(Library {
                free: resolve(handle, c"ardia_translate_free")?,
                available: resolve(handle, c"ardia_translate_available")?,
                user_languages: resolve(handle, c"ardia_translate_user_languages")?,
                language_name: resolve(handle, c"ardia_translate_language_name")?,
                detect: resolve(handle, c"ardia_translate_detect")?,
                call: resolve(handle, c"ardia_translate_call")?,
            })
        }
    }

    pub(super) fn library() -> Option<&'static Library> {
        static LIBRARY: OnceLock<Option<Library>> = OnceLock::new();
        LIBRARY.get_or_init(open).as_ref()
    }

    fn take(library: &Library, text: *mut c_char) -> Option<String> {
        if text.is_null() {
            return None;
        }
        let owned = unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned();
        unsafe { (library.free)(text) };
        Some(owned)
    }

    fn c_text(text: &str) -> CString {
        CString::new(text.replace('\0', " ")).unwrap_or_default()
    }

    extern "C" fn answered(context: *mut c_void, text: *const c_char) {
        if context.is_null() {
            return;
        }
        let sender = unsafe { Box::from_raw(context.cast::<oneshot::Sender<String>>()) };
        let answer = if text.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(text) }
                .to_string_lossy()
                .into_owned()
        };
        let _ = sender.send(answer);
    }

    const MISSING: &str = "the translation library isn't installed";

    fn call(
        op: &str,
        args: Value,
    ) -> futures::future::LocalBoxFuture<'static, Result<Value, String>> {
        let Some(library) = library() else {
            return Box::pin(async { Err(MISSING.to_owned()) });
        };
        let (sender, receiver) = oneshot::channel::<String>();
        let context = Box::into_raw(Box::new(sender)).cast::<c_void>();
        let (op, args) = (c_text(op), c_text(&args.to_string()));
        unsafe { (library.call)(op.as_ptr(), args.as_ptr(), context, answered) };
        Box::pin(async move {
            let text = receiver
                .await
                .map_err(|_| "the translation model went away".to_owned())?;
            let value: Value =
                serde_json::from_str(&text).map_err(|problem| problem.to_string())?;
            let value = value.get("v").cloned().unwrap_or(Value::Null);
            match value.get("error").and_then(Value::as_str) {
                Some(error) => Err(error.to_owned()),
                None => Ok(value),
            }
        })
    }

    pub struct SwiftTranslator;

    impl Translator for SwiftTranslator {
        fn available(&self) -> bool {
            super::has_system_translation()
                && library().is_some_and(|library| unsafe { (library.available)() })
        }

        fn user_languages(&self) -> Vec<String> {
            library()
                .and_then(|library| take(library, unsafe { (library.user_languages)() }))
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .and_then(|value| value.get("v").cloned())
                .and_then(|value| serde_json::from_value(value).ok())
                .unwrap_or_default()
        }

        fn language_name(&self, language: &str) -> String {
            let id = c_text(language);
            library()
                .and_then(|library| take(library, unsafe { (library.language_name)(id.as_ptr()) }))
                .unwrap_or_else(|| language.to_owned())
        }

        fn detect(&self, text: &str) -> Option<String> {
            let text = c_text(text);
            library().and_then(|library| take(library, unsafe { (library.detect)(text.as_ptr()) }))
        }

        fn status(&self, source: &str, target: &str) -> Answer<LanguageStatus> {
            let reply = call("status", json!({ "source": source, "target": target }));
            Box::pin(async move {
                let value = reply.await?;
                Ok(LanguageStatus::parse(value.as_str().unwrap_or_default()))
            })
        }

        fn supported_languages(&self) -> Answer<Vec<String>> {
            let reply = call("supportedLanguages", json!({}));
            Box::pin(async move { Ok(serde_json::from_value(reply.await?).unwrap_or_default()) })
        }

        fn prepare(&self, source: &str, target: &str) -> Answer<()> {
            let reply = call("prepare", json!({ "source": source, "target": target }));
            Box::pin(async move { reply.await.map(|_| ()) })
        }

        fn translate_blocks(
            &self,
            source: &str,
            target: &str,
            blocks: Vec<Vec<String>>,
            owner: &str,
        ) -> Answer<Blocks> {
            let count = blocks.len();
            let reply = call(
                "translateBlocks",
                json!({ "source": source, "target": target, "owner": owner, "blocks": blocks }),
            );
            Box::pin(async move {
                let value = reply.await?;
                let mut answers: Blocks = serde_json::from_value(value).unwrap_or_default();
                answers.resize(count, None);
                Ok(answers)
            })
        }

        fn open(&self, owner: &str) -> Answer<()> {
            let reply = call("open", json!({ "owner": owner }));
            Box::pin(async move { reply.await.map(|_| ()) })
        }

        fn cancel(&self, owner: &str) {
            drop(call("cancel", json!({ "owner": owner })));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_macos_26_or_later_loads_the_translation_library() {
        assert!(major_at_least(Some("26.0"), TRANSLATION_MACOS));
        assert!(major_at_least(Some("27.1.2"), TRANSLATION_MACOS));
        assert!(!major_at_least(Some("15.6"), TRANSLATION_MACOS));
        assert!(!major_at_least(Some("16.0"), TRANSLATION_MACOS));
        assert!(!major_at_least(Some(""), TRANSLATION_MACOS));
        assert!(!major_at_least(None, TRANSLATION_MACOS));
    }

    #[cfg(all(target_os = "macos", translate_shim))]
    #[test]
    fn the_translation_library_loads_on_first_use_and_names_a_language() {
        assert!(swift::library().is_some(), "libardia_translate.dylib loads");
        assert_eq!(system_translator().language_name("fr"), "French");
    }
}

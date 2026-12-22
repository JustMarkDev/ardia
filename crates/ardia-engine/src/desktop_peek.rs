use super::*;

const LINK_KEYS: &str = "set the link peek keys";
const OTHER_SITES: &str = "peek links to other sites";

impl<T: DesktopTransport> DesktopEngine<T> {
    pub(super) fn send_link_keys(&self, peek: &str, split: &str) -> EngineResult<()> {
        self.peek_config(LINK_KEYS, || json!({ "peek": peek, "split": split }))
    }

    pub(super) fn send_pages_peeking_other_sites(&self, pages: &[EngineTabId]) -> EngineResult<()> {
        self.peek_config(OTHER_SITES, || {
            let state = self.shared.state.lock();
            let keys: Vec<&str> = pages
                .iter()
                .filter_map(|page| state.tab(*page).ok())
                .map(|entry| entry.key.as_str())
                .collect();
            json!({ "otherSitePages": keys })
        })
    }

    fn peek_config(&self, what: &'static str, config: impl FnOnce() -> Value) -> EngineResult<()> {
        if self.backend() != EngineBackend::Windows {
            self.shared.note_unsupported_op();
            return Err(EngineError::Unsupported(what));
        }
        self.require_host(what)?;
        self.sync("peek.config", config(), 0).map(|_| ())
    }
}

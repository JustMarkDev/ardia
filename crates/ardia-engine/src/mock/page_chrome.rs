use super::MockBrowserEngine;
use crate::error::EngineResult;
use crate::types::EngineTabId;

impl MockBrowserEngine {
    pub fn set_page_chrome(
        &self,
        tab: EngineTabId,
        has_dev_tools: bool,
        fullscreen: Option<bool>,
    ) -> EngineResult<()> {
        let mut state = self.state.lock();
        let entry = state.tab(tab)?;
        entry.info.has_dev_tools = has_dev_tools;
        entry.info.fullscreen = fullscreen;
        Ok(())
    }
}

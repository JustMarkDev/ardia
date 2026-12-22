use super::MockUiHost;

impl MockUiHost {
    pub fn set_plugin_details(&self, details: Vec<crate::host::PluginDetail>) {
        self.recorded.lock().plugin_details = details;
    }

    pub fn set_plugin_programs(&self, programs: Vec<crate::plugins::model::PluginPrograms>) {
        self.recorded.lock().plugin_programs = programs;
    }

    pub fn set_access_disclosures(
        &self,
        disclosures: Vec<crate::plugins::disclosure::AccessDisclosure>,
    ) {
        self.recorded.lock().access_disclosures = disclosures;
    }

    pub fn set_official_plugins(
        &self,
        plugins: Option<Vec<crate::host::OfficialPlugin>>,
        failure: Option<String>,
    ) {
        {
            let mut recorded = self.recorded.lock();
            recorded.official_plugins = plugins;
            recorded.official_failure = failure;
        }
        self.signal.emit(crate::host_data::HostTopics::PLUGINS);
    }

    pub fn official_plugins_calls(&self) -> usize {
        self.recorded.lock().official_plugins_calls
    }

    pub fn reset_official_plugins_calls(&self) {
        self.recorded.lock().official_plugins_calls = 0;
    }
}

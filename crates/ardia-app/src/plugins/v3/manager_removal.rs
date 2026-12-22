use super::Manager;

impl Manager {
    pub(super) fn plugin_secrets(&self) -> Option<crate::plugins::secrets::PluginSecrets> {
        #[cfg(test)]
        {
            Some(if self.config.isolated {
                crate::plugins::secrets::PluginSecrets::isolated(self.config.data_dir.clone())
            } else {
                crate::plugins::secrets::PluginSecrets::keychain()
            })
        }
        #[cfg(not(test))]
        {
            (!self.config.isolated).then(crate::plugins::secrets::PluginSecrets::keychain)
        }
    }
}

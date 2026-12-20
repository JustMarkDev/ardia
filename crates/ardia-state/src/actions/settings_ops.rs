use super::*;

impl Tx<'_> {
    pub(super) fn update_settings(&mut self, patch: &SettingsPatch, from_sync: bool) {
        self.write_settings(patch, from_sync, false);
    }

    pub(super) fn apply_synced_settings(
        &mut self,
        patch: &SettingsPatch,
        choice_revisions: &[(String, u64)],
    ) -> Result<(), ActionError> {
        if choice_revisions
            .iter()
            .any(|(key, revision)| self.s.settings_meta.choice_revision(key) != *revision)
        {
            return Err(ActionError::Invalid(
                "a local settings choice changed during sync",
            ));
        }
        self.update_settings(patch, true);
        Ok(())
    }
}

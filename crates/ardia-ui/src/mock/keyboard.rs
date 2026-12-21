#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum KeyboardHolder {
    #[default]
    Ardia,
    Page,
}

#[cfg(test)]
impl super::MockUiHost {
    pub(crate) fn page_has_keyboard(&self) -> bool {
        self.recorded.lock().keyboard == KeyboardHolder::Page
    }

    pub(crate) fn give_keyboard_to(&self, holder: KeyboardHolder) {
        self.recorded.lock().keyboard = holder;
    }
}

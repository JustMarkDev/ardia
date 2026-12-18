use super::{CommandItem, MenuItem, command};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ProfileEntry {
    pub id: String,
    pub title: String,
    pub current: bool,
    pub swatch: u32,
}

impl ProfileEntry {
    pub(crate) fn command(&self, id: &str) -> CommandItem {
        let mut item = command(&self.title, id).arg(&self.id);
        item.swatch = Some(self.swatch);
        item
    }
}

pub(super) fn entries(list: &[ProfileEntry], id: &str) -> Vec<MenuItem> {
    list.iter()
        .map(|entry| entry.command(id).checked(entry.current).item())
        .collect()
}

pub const MOD_COMMAND: u32 = 0x0100;
pub const MOD_SHIFT: u32 = 0x0200;
pub const MOD_OPTION: u32 = 0x0800;
pub const MOD_CONTROL: u32 = 0x1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    pub key_code: u32,
    pub modifiers: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HotKeys {
    pub little: Option<Chord>,
    pub search: Option<Chord>,
}

impl HotKeys {
    pub fn of(little: Option<Chord>, search: Option<Chord>) -> Self {
        HotKeys {
            little: little.filter(|chord| Some(*chord) != search),
            search,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotKeyRole {
    Little,
    Search,
}

impl HotKeyRole {
    pub const ALL: [HotKeyRole; 2] = [HotKeyRole::Little, HotKeyRole::Search];

    pub const fn id(self) -> u32 {
        match self {
            HotKeyRole::Little => 1,
            HotKeyRole::Search => 2,
        }
    }

    pub fn from_id(id: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.id() == id)
    }

    pub const fn index(self) -> usize {
        match self {
            HotKeyRole::Little => 0,
            HotKeyRole::Search => 1,
        }
    }

    pub fn chord(self, keys: HotKeys) -> Option<Chord> {
        match self {
            HotKeyRole::Little => keys.little,
            HotKeyRole::Search => keys.search,
        }
    }
}

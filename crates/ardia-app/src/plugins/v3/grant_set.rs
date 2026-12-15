use std::fmt;

use ardia_ui::plugins::disclosure::AccessToggle;
use serde::de::{self, IgnoredAny, MapAccess, Visitor};
use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::grants::Grants;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Activation {
    #[default]
    Disabled,
    Enabled,
    PendingControl,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Grant {
    PrivateWindows = 0,
    Subprocesses = 1,
    ArdiaData = 2,
    Engine = 3,
    UiOverrides = 4,
    WindowRoot = 5,
    TabViewport = 6,
    WebViewOrigins = 7,
    Extensions = 8,
    Scripts = 9,
}

const GRANT_TABLE: [(Grant, &str, AccessToggle); 10] = [
    (
        Grant::PrivateWindows,
        "privateWindows",
        AccessToggle::PrivateWindows,
    ),
    (
        Grant::Subprocesses,
        "subprocesses",
        AccessToggle::Subprocesses,
    ),
    (Grant::ArdiaData, "ardiaData", AccessToggle::ArdiaData),
    (Grant::Engine, "engine", AccessToggle::Engine),
    (Grant::UiOverrides, "uiOverrides", AccessToggle::UiOverrides),
    (Grant::WindowRoot, "windowRoot", AccessToggle::WindowRoot),
    (Grant::TabViewport, "tabViewport", AccessToggle::TabViewport),
    (
        Grant::WebViewOrigins,
        "webviewOrigins",
        AccessToggle::WebViewOrigins,
    ),
    (Grant::Extensions, "extensions", AccessToggle::Extensions),
    (Grant::Scripts, "scripts", AccessToggle::Scripts),
];

impl Grant {
    pub const ALL: [Grant; 10] = [
        Grant::PrivateWindows,
        Grant::Subprocesses,
        Grant::ArdiaData,
        Grant::Engine,
        Grant::UiOverrides,
        Grant::WindowRoot,
        Grant::TabViewport,
        Grant::WebViewOrigins,
        Grant::Extensions,
        Grant::Scripts,
    ];

    pub const fn key(self) -> &'static str {
        GRANT_TABLE[self as usize].1
    }

    pub fn from_key(key: &str) -> Option<Self> {
        GRANT_TABLE
            .iter()
            .find(|(_, name, _)| *name == key)
            .map(|(grant, _, _)| *grant)
    }

    pub fn from_toggle(toggle: AccessToggle) -> Option<Self> {
        GRANT_TABLE
            .iter()
            .find(|(_, _, candidate)| *candidate == toggle)
            .map(|(grant, _, _)| *grant)
    }

    const fn bit(self) -> u16 {
        1u16 << (self as u8)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct GrantSet(u16);

impl GrantSet {
    pub const fn empty() -> Self {
        Self(0)
    }

    pub const fn all() -> Self {
        Self((1u16 << Grant::ALL.len()) - 1)
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn len(self) -> usize {
        self.0.count_ones() as usize
    }

    pub const fn contains(self, grant: Grant) -> bool {
        (self.0 & grant.bit()) != 0
    }

    pub const fn insert(&mut self, grant: Grant) -> bool {
        let bit = grant.bit();
        let added = (self.0 & bit) == 0;
        self.0 |= bit;
        added
    }

    pub const fn remove(&mut self, grant: Grant) -> bool {
        let bit = grant.bit();
        let removed = (self.0 & bit) != 0;
        self.0 &= !bit;
        removed
    }

    pub const fn set(&mut self, grant: Grant, on: bool) {
        if on {
            self.0 |= grant.bit();
        } else {
            self.0 &= !grant.bit();
        }
    }

    pub fn iter(self) -> impl Iterator<Item = Grant> {
        Grant::ALL
            .into_iter()
            .filter(move |&grant| self.contains(grant))
    }
}

impl FromIterator<Grant> for GrantSet {
    fn from_iter<T: IntoIterator<Item = Grant>>(iter: T) -> Self {
        let mut set = Self::empty();
        for grant in iter {
            set.insert(grant);
        }
        set
    }
}

impl Serialize for Grants {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let len = 2 + usize::from(self.is_pending_control()) + Grant::ALL.len();
        let mut state = serializer.serialize_struct("Grants", len)?;
        state.serialize_field("approved", &self.approved)?;
        state.serialize_field("enabled", &self.is_enabled())?;
        if self.is_pending_control() {
            state.serialize_field("pendingControl", &true)?;
        }
        for grant in Grant::ALL {
            state.serialize_field(grant.key(), &self.has(grant))?;
        }
        state.end()
    }
}

impl<'de> Deserialize<'de> for Grants {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct GrantsVisitor;

        impl<'de> Visitor<'de> for GrantsVisitor {
            type Value = Grants;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a plugin grants object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                const APPROVED_BIT: u16 = 1 << 0;
                const ENABLED_BIT: u16 = 1 << 1;
                const PENDING_CONTROL_BIT: u16 = 1 << 2;
                let mut seen: u16 = 0;
                let mut approved = String::new();
                let mut enabled = false;
                let mut pending_control = false;
                let mut access = GrantSet::empty();

                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "approved" => {
                            if (seen & APPROVED_BIT) != 0 {
                                return Err(de::Error::duplicate_field("approved"));
                            }
                            seen |= APPROVED_BIT;
                            approved = map.next_value()?;
                        }
                        "enabled" => {
                            if (seen & ENABLED_BIT) != 0 {
                                return Err(de::Error::duplicate_field("enabled"));
                            }
                            seen |= ENABLED_BIT;
                            enabled = map.next_value()?;
                        }
                        "pendingControl" => {
                            if (seen & PENDING_CONTROL_BIT) != 0 {
                                return Err(de::Error::duplicate_field("pendingControl"));
                            }
                            seen |= PENDING_CONTROL_BIT;
                            pending_control = map.next_value()?;
                        }
                        other => {
                            if let Some(grant) = Grant::from_key(other) {
                                let bit = 1u16 << (3 + grant as u8);
                                if (seen & bit) != 0 {
                                    return Err(de::Error::duplicate_field(grant.key()));
                                }
                                seen |= bit;
                                access.set(grant, map.next_value()?);
                            } else {
                                let _: IgnoredAny = map.next_value()?;
                            }
                        }
                    }
                }

                let scripts_bit = 1u16 << (3 + Grant::Scripts as u8);
                if (seen & scripts_bit) == 0 {
                    access.insert(Grant::Scripts);
                }

                let activation = match (enabled, pending_control) {
                    (true, true) => Activation::PendingControl,
                    (true, false) => Activation::Enabled,
                    (false, _) => Activation::Disabled,
                };

                Ok(Grants {
                    approved,
                    activation,
                    access,
                })
            }
        }

        deserializer.deserialize_map(GrantsVisitor)
    }
}

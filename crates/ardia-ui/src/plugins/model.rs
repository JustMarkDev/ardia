#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProgramsStatus {
    Linking,
    Linked {
        linked: Vec<String>,
        refused: Vec<(String, String)>,
        bin_dir: String,
    },
    Failed {
        reason: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginPrograms {
    pub plugin: String,
    pub title: String,
    pub programs: Vec<String>,
    pub status: ProgramsStatus,
}

impl PluginPrograms {
    pub fn links_ardia(&self) -> bool {
        self.plugin == "cli"
            && matches!(&self.status, ProgramsStatus::Linked { linked, .. } if linked.iter().any(|program| program == "ardia"))
    }

    pub fn can_relink(&self) -> bool {
        match &self.status {
            ProgramsStatus::Failed { .. } => true,
            ProgramsStatus::Linked { refused, .. } => !refused.is_empty(),
            ProgramsStatus::Linking => false,
        }
    }

    pub fn line(&self) -> String {
        match &self.status {
            ProgramsStatus::Linked {
                linked, refused, ..
            } => {
                if !refused.is_empty() {
                    refused
                        .iter()
                        .map(|(name, reason)| format!("{name}: {reason}"))
                        .collect::<Vec<_>>()
                        .join("; ")
                } else if linked.is_empty() {
                    "Nothing on your PATH.".to_owned()
                } else {
                    format!("On your PATH: {}", linked.join(", "))
                }
            }
            ProgramsStatus::Failed { reason } => format!("Not on your PATH: {reason}"),
            ProgramsStatus::Linking => "Putting it on your PATH\u{2026}".to_owned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovalIdentity {
    pub official: bool,
    pub folder_id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginRemoval {
    pub removed: bool,
    pub reason: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Artifact {
    Absent,
    Corrupt,
    Valid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskView {
    pub database: Artifact,
    pub legacy: Artifact,
    pub backup: Artifact,
    pub quarantined: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacySource {
    Primary,
    Backup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    OpenDatabase,
    Migrate {
        from: LegacySource,
        quarantine: bool,
    },
    Fresh,
    Unrecoverable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MigrationStep {
    ReadLegacy,
    WriteBackup,
    VerifyBackup,
    CreateDatabase,
    ImportRows,
    VerifyDatabase,
    Checkpoint,
    Publish,
}

impl MigrationStep {
    pub const ALL: [MigrationStep; 8] = [
        MigrationStep::ReadLegacy,
        MigrationStep::WriteBackup,
        MigrationStep::VerifyBackup,
        MigrationStep::CreateDatabase,
        MigrationStep::ImportRows,
        MigrationStep::VerifyDatabase,
        MigrationStep::Checkpoint,
        MigrationStep::Publish,
    ];

    pub fn name(self) -> &'static str {
        match self {
            MigrationStep::ReadLegacy => "read_legacy",
            MigrationStep::WriteBackup => "write_backup",
            MigrationStep::VerifyBackup => "verify_backup",
            MigrationStep::CreateDatabase => "create_database",
            MigrationStep::ImportRows => "import_rows",
            MigrationStep::VerifyDatabase => "verify_database",
            MigrationStep::Checkpoint => "checkpoint",
            MigrationStep::Publish => "publish",
        }
    }
}

pub fn plan(view: DiskView) -> Plan {
    let quarantine = match view.database {
        Artifact::Valid => return Plan::OpenDatabase,
        Artifact::Corrupt => true,
        Artifact::Absent => false,
    };
    match (view.legacy, view.backup) {
        (Artifact::Valid, _) => Plan::Migrate {
            from: LegacySource::Primary,
            quarantine,
        },
        (_, Artifact::Valid) => Plan::Migrate {
            from: LegacySource::Backup,
            quarantine,
        },
        (Artifact::Absent, Artifact::Absent) if !quarantine && !view.quarantined => Plan::Fresh,
        _ => Plan::Unrecoverable,
    }
}

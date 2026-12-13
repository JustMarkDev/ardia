pub use ardia_state::sync_api::*;
use ardia_state::{ProfileId, TabId};
use gpui::Image;
use std::sync::Arc;

#[derive(Clone)]
pub struct PhraseText(pub String);

impl std::fmt::Debug for PhraseText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PhraseText(..)")
    }
}

#[derive(Clone, Debug)]
pub enum SyncAction {
    TurnOn {
        folder: String,
    },
    EnterPhrase {
        folder: String,
        phrase: PhraseText,
    },
    Stop {
        delete_data: bool,
    },
    SyncNow,
    ChooseFolder,
    ChooseGoogleDrive {
        cleanup: bool,
    },
    ChooseRelay {
        url: Option<String>,
    },
    SetFolder(String),
    FolderInfo(Option<String>),
    AddRemoteProfile(String),
    RemoveRemoteProfile(String),
    RemoveDevice(String),
    RecoveryWords,
    RecoveryQrCode,
    RecoveryKitPreview {
        width: f32,
    },
    SaveRecoveryKit {
        text: bool,
    },
    CopyRecoveryKit,
    ShareRecoveryKit,
    CopyRecoveryPhrase,
    RevealFolder(String),
    OpenCloudSettings,
    SendTab {
        tab: TabId,
        device: String,
    },
    OpenRemoteTab {
        window: ardia_state::WindowId,
        profile: ProfileId,
        device: String,
        url: String,
    },
    AddSharedFolder {
        window: ardia_state::WindowId,
    },
    ShareFolder {
        window: ardia_state::WindowId,
        group: ardia_state::GroupId,
    },
    RevealSharedFolder {
        group: ardia_state::GroupId,
    },
    StopSyncingFolder {
        group: ardia_state::GroupId,
    },
    RecreateFolder,
    OpenPairing(std::sync::Weak<()>),
    PollPairing(String),
    ConfirmPairing(String),
    JoinWithPairingCode {
        relay_url: String,
        code: PhraseText,
        session: std::sync::Weak<()>,
    },
    CompletePairingJoin {
        slot_id: String,
        session: std::sync::Weak<()>,
    },
}

#[derive(Clone, Debug)]
pub enum SyncAnswer {
    Done,
    Failed(String),
    Phrase(Result<(), PhraseProblem>),
    Path(Option<String>),
    Words(Option<Vec<String>>),
    Image(Option<Arc<Image>>),
    Folder(Option<FolderInfo>),
    Flag(bool),
    Recreated(FolderRecreateResult),
    PairingOpened(PairingSlotView),
    PairingState(PairingPollView),
}

pub type SyncReply = futures::channel::oneshot::Receiver<SyncAnswer>;

pub fn answered(answer: SyncAnswer) -> SyncReply {
    let (sender, reply) = futures::channel::oneshot::channel();
    let _ = sender.send(answer);
    reply
}

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub mod client;
pub mod engine;
pub mod epoch;
pub mod frame;
pub mod host;
pub mod message;
pub mod process;
pub mod supervisor;
pub mod surface;
mod wire;

#[cfg(kani)]
mod proofs;

pub use client::{BackpressureError, CommandSeq, EngineClient, PollSummary};
pub use epoch::{EngineEpoch, EpochFence, Stamped};
pub use frame::{FrameError, FrameReader, MAX_PAYLOAD_LEN};
pub use host::{EngineHost, HostConfig, IoThreads};
pub use message::{Command, EncodeError, EngineEvent, EngineMessage, LossReason, ShellMessage};
pub use process::{EngineLaunch, EngineProcess};
pub use supervisor::{
    KillReason, Supervisor, SupervisorAction, SupervisorConfig, SupervisorInput, SupervisorState,
};
pub use surface::{SurfaceFrame, SurfaceHandle, SurfaceSlot};
pub use wire::DecodeError;

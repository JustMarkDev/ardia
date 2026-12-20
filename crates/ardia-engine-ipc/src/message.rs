use crate::epoch::{EngineEpoch, Stamped};
use crate::frame::{FrameError, MAX_PAYLOAD_LEN, encode_frame};
use crate::surface::{SurfaceFrame, SurfaceHandle};
use crate::wire::{Cursor, DecodeError, Out};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Navigate {
        tab: u64,
        url: String,
    },
    Resize {
        tab: u64,
        width: u32,
        height: u32,
        scale_bits: u32,
    },
    Close {
        tab: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellMessage {
    Heartbeat { nonce: u64 },
    Command { seq: u64, command: Command },
    Shutdown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineMessage {
    Ready,
    HeartbeatAck {
        nonce: u64,
    },
    CommandAck {
        seq: u64,
    },
    NavigationCommitted {
        tab: u64,
        url: String,
    },
    Surface {
        tab: u64,
        frame_seq: u64,
        handle: SurfaceHandle,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LossReason {
    Hung,
    Crashed,
    StartupTimeout,
    SpawnFailed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineEvent {
    Started { replacing: Option<LossReason> },
    Ready,
    Lost { reason: LossReason },
    Overflowed { dropped: u64 },
    CommandAck { seq: u64 },
    NavigationCommitted { tab: u64, url: String },
    Surface(SurfaceFrame),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodeError {
    TooLarge,
}

impl std::fmt::Display for EncodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "engine ipc message is over the {MAX_PAYLOAD_LEN} byte frame cap"
        )
    }
}

impl std::error::Error for EncodeError {}

impl From<FrameError> for EncodeError {
    fn from(_: FrameError) -> Self {
        EncodeError::TooLarge
    }
}

impl From<DecodeError> for EncodeError {
    fn from(_: DecodeError) -> Self {
        EncodeError::TooLarge
    }
}

const SHELL_HEARTBEAT: u8 = 1;
const SHELL_COMMAND: u8 = 2;
const SHELL_SHUTDOWN: u8 = 3;

const COMMAND_NAVIGATE: u8 = 1;
const COMMAND_RESIZE: u8 = 2;
const COMMAND_CLOSE: u8 = 3;

const ENGINE_READY: u8 = 1;
const ENGINE_HEARTBEAT_ACK: u8 = 2;
const ENGINE_COMMAND_ACK: u8 = 3;
const ENGINE_NAVIGATION_COMMITTED: u8 = 4;
const ENGINE_SURFACE: u8 = 5;

fn framed(kind: u8, out: &Out) -> Result<Vec<u8>, EncodeError> {
    let mut bytes = Vec::new();
    encode_frame(kind, &out.bytes, &mut bytes)?;
    Ok(bytes)
}

const COMMAND_HEADER_LEN: usize = 8 + 1;

impl Command {
    pub fn encoded_len(&self) -> usize {
        COMMAND_HEADER_LEN
            + match self {
                Command::Navigate { url, .. } => 8 + 4 + url.len(),
                Command::Resize { .. } => 8 + 4 + 4 + 4,
                Command::Close { .. } => 8,
            }
    }

    pub fn fits_in_a_frame(&self) -> bool {
        self.encoded_len() <= MAX_PAYLOAD_LEN
    }
}

impl ShellMessage {
    pub fn to_frame(&self) -> Result<Vec<u8>, EncodeError> {
        let mut out = Out::new();
        let kind = match self {
            ShellMessage::Heartbeat { nonce } => {
                out.u64(*nonce);
                SHELL_HEARTBEAT
            }
            ShellMessage::Command { seq, command } => {
                out.u64(*seq);
                match command {
                    Command::Navigate { tab, url } => {
                        out.u8(COMMAND_NAVIGATE).u64(*tab).text(url)?;
                    }
                    Command::Resize {
                        tab,
                        width,
                        height,
                        scale_bits,
                    } => {
                        out.u8(COMMAND_RESIZE)
                            .u64(*tab)
                            .u32(*width)
                            .u32(*height)
                            .u32(*scale_bits);
                    }
                    Command::Close { tab } => {
                        out.u8(COMMAND_CLOSE).u64(*tab);
                    }
                }
                SHELL_COMMAND
            }
            ShellMessage::Shutdown => SHELL_SHUTDOWN,
        };
        framed(kind, &out)
    }

    pub fn decode(kind: u8, payload: &[u8]) -> Result<Self, DecodeError> {
        let mut cursor = Cursor::new(payload);
        let message = match kind {
            SHELL_HEARTBEAT => ShellMessage::Heartbeat {
                nonce: cursor.u64()?,
            },
            SHELL_COMMAND => {
                let seq = cursor.u64()?;
                let command = match cursor.u8()? {
                    COMMAND_NAVIGATE => Command::Navigate {
                        tab: cursor.u64()?,
                        url: cursor.text()?,
                    },
                    COMMAND_RESIZE => Command::Resize {
                        tab: cursor.u64()?,
                        width: cursor.u32()?,
                        height: cursor.u32()?,
                        scale_bits: cursor.u32()?,
                    },
                    COMMAND_CLOSE => Command::Close { tab: cursor.u64()? },
                    other => return Err(DecodeError::UnknownKind(other)),
                };
                ShellMessage::Command { seq, command }
            }
            SHELL_SHUTDOWN => ShellMessage::Shutdown,
            other => return Err(DecodeError::UnknownKind(other)),
        };
        cursor.finish()?;
        Ok(message)
    }
}

impl EngineMessage {
    pub fn to_frame(&self, epoch: EngineEpoch) -> Result<Vec<u8>, EncodeError> {
        let mut out = Out::new();
        out.u64(epoch.get());
        let kind = match self {
            EngineMessage::Ready => ENGINE_READY,
            EngineMessage::HeartbeatAck { nonce } => {
                out.u64(*nonce);
                ENGINE_HEARTBEAT_ACK
            }
            EngineMessage::CommandAck { seq } => {
                out.u64(*seq);
                ENGINE_COMMAND_ACK
            }
            EngineMessage::NavigationCommitted { tab, url } => {
                out.u64(*tab).text(url)?;
                ENGINE_NAVIGATION_COMMITTED
            }
            EngineMessage::Surface {
                tab,
                frame_seq,
                handle,
            } => {
                out.u64(*tab).u64(*frame_seq);
                handle.encode(&mut out);
                ENGINE_SURFACE
            }
        };
        framed(kind, &out)
    }

    pub fn decode(kind: u8, payload: &[u8]) -> Result<Stamped<Self>, DecodeError> {
        let mut cursor = Cursor::new(payload);
        let epoch = EngineEpoch(cursor.u64()?);
        let value = match kind {
            ENGINE_READY => EngineMessage::Ready,
            ENGINE_HEARTBEAT_ACK => EngineMessage::HeartbeatAck {
                nonce: cursor.u64()?,
            },
            ENGINE_COMMAND_ACK => EngineMessage::CommandAck { seq: cursor.u64()? },
            ENGINE_NAVIGATION_COMMITTED => EngineMessage::NavigationCommitted {
                tab: cursor.u64()?,
                url: cursor.text()?,
            },
            ENGINE_SURFACE => EngineMessage::Surface {
                tab: cursor.u64()?,
                frame_seq: cursor.u64()?,
                handle: SurfaceHandle::decode(&mut cursor)?,
            },
            other => return Err(DecodeError::UnknownKind(other)),
        };
        cursor.finish()?;
        Ok(Stamped { epoch, value })
    }

    pub fn into_event(self, epoch: EngineEpoch) -> Option<EngineEvent> {
        match self {
            EngineMessage::Ready => Some(EngineEvent::Ready),
            EngineMessage::HeartbeatAck { .. } => None,
            EngineMessage::CommandAck { seq } => Some(EngineEvent::CommandAck { seq }),
            EngineMessage::NavigationCommitted { tab, url } => {
                Some(EngineEvent::NavigationCommitted { tab, url })
            }
            EngineMessage::Surface {
                tab,
                frame_seq,
                handle,
            } => Some(EngineEvent::Surface(SurfaceFrame {
                epoch,
                tab,
                frame_seq,
                handle,
            })),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::decode_frame;

    fn unframe(bytes: &[u8]) -> (u8, Vec<u8>) {
        match decode_frame(bytes) {
            Ok(Some((frame, used))) if used == bytes.len() => (frame.kind, frame.payload.to_vec()),
            other => unreachable!("not one whole frame: {other:?}"),
        }
    }

    #[test]
    fn shell_messages_round_trip() {
        let messages = [
            ShellMessage::Heartbeat { nonce: 42 },
            ShellMessage::Command {
                seq: 7,
                command: Command::Navigate {
                    tab: 3,
                    url: "https://ardia.dev/".into(),
                },
            },
            ShellMessage::Command {
                seq: 8,
                command: Command::Resize {
                    tab: 3,
                    width: 1280,
                    height: 800,
                    scale_bits: 2.0f32.to_bits(),
                },
            },
            ShellMessage::Command {
                seq: 9,
                command: Command::Close { tab: 3 },
            },
            ShellMessage::Shutdown,
        ];
        for message in messages {
            let bytes = message.to_frame();
            assert!(bytes.is_ok());
            let (kind, payload) = unframe(&bytes.unwrap_or_default());
            assert_eq!(ShellMessage::decode(kind, &payload), Ok(message));
        }
    }

    #[test]
    fn engine_messages_round_trip_with_their_epoch() {
        let messages = [
            EngineMessage::Ready,
            EngineMessage::HeartbeatAck { nonce: 1 },
            EngineMessage::CommandAck { seq: 2 },
            EngineMessage::NavigationCommitted {
                tab: 4,
                url: "about:blank".into(),
            },
            EngineMessage::Surface {
                tab: 4,
                frame_seq: 9,
                handle: SurfaceHandle::MacOsCaContext {
                    context_id: 1,
                    width: 2,
                    height: 3,
                    scale_bits: 4,
                },
            },
        ];
        for message in messages {
            let (kind, payload) = unframe(&message.to_frame(EngineEpoch(5)).unwrap_or_default());
            assert_eq!(
                EngineMessage::decode(kind, &payload),
                Ok(Stamped {
                    epoch: EngineEpoch(5),
                    value: message
                })
            );
        }
    }

    #[test]
    fn fits_in_a_frame_agrees_with_encoding_at_the_cap() {
        let overhead = Command::Navigate {
            tab: 1,
            url: String::new(),
        }
        .encoded_len();
        for len in [
            0,
            MAX_PAYLOAD_LEN - overhead - 1,
            MAX_PAYLOAD_LEN - overhead,
            MAX_PAYLOAD_LEN - overhead + 1,
        ] {
            let command = Command::Navigate {
                tab: 1,
                url: "a".repeat(len),
            };
            let encoded = ShellMessage::Command {
                seq: 1,
                command: command.clone(),
            }
            .to_frame();
            assert_eq!(
                command.fits_in_a_frame(),
                encoded.is_ok(),
                "url of {len} bytes"
            );
            if let Ok(frame) = encoded {
                assert_eq!(
                    frame.len(),
                    crate::frame::HEADER_LEN + command.encoded_len()
                );
            }
        }
        for command in [
            Command::Resize {
                tab: 1,
                width: 2,
                height: 3,
                scale_bits: 4,
            },
            Command::Close { tab: 1 },
        ] {
            let encoded = ShellMessage::Command {
                seq: 1,
                command: command.clone(),
            }
            .to_frame();
            assert_eq!(
                encoded.map(|frame| frame.len()),
                Ok(crate::frame::HEADER_LEN + command.encoded_len())
            );
        }
    }

    #[test]
    fn malformed_payloads_are_refused_without_panicking() {
        assert_eq!(
            EngineMessage::decode(ENGINE_READY, &[1, 2, 3]),
            Err(DecodeError::Truncated)
        );
        assert_eq!(
            EngineMessage::decode(99, &[0; 8]),
            Err(DecodeError::UnknownKind(99))
        );
        assert_eq!(
            EngineMessage::decode(ENGINE_READY, &[0; 9]),
            Err(DecodeError::TrailingBytes)
        );
        let mut lying_len = vec![0; 16];
        lying_len.extend_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(
            EngineMessage::decode(ENGINE_NAVIGATION_COMMITTED, &lying_len),
            Err(DecodeError::Truncated)
        );
        let mut bad_text = vec![0; 16];
        bad_text.extend_from_slice(&2u32.to_le_bytes());
        bad_text.extend_from_slice(&[0xff, 0xfe]);
        assert_eq!(
            EngineMessage::decode(ENGINE_NAVIGATION_COMMITTED, &bad_text),
            Err(DecodeError::BadUtf8)
        );
        let huge = ShellMessage::Command {
            seq: 1,
            command: Command::Navigate {
                tab: 1,
                url: "a".repeat(MAX_PAYLOAD_LEN),
            },
        };
        assert_eq!(huge.to_frame(), Err(EncodeError::TooLarge));
    }
}

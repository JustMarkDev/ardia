use std::io::{self, Read, Write};

use ardia_platform::OsKind;

use crate::epoch::EngineEpoch;
use crate::frame::{FrameReader, ReadError};
use crate::message::{Command, EngineMessage, ShellMessage};
use crate::process::{EPOCH_ENV, EngineChannel, engine_side_channel};
use crate::surface::SurfaceHandle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServeEnd {
    ShutdownRequested,
    ShellClosed,
}

pub struct EngineEndpoint<W: Write> {
    epoch: EngineEpoch,
    writer: W,
    next_frame_seq: u64,
}

impl<W: Write> EngineEndpoint<W> {
    pub fn new(epoch: EngineEpoch, writer: W) -> Self {
        Self {
            epoch,
            writer,
            next_frame_seq: 1,
        }
    }

    pub fn send(&mut self, message: &EngineMessage) -> io::Result<()> {
        let bytes = message
            .to_frame(self.epoch)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
        self.writer.write_all(&bytes)?;
        self.writer.flush()
    }

    fn surface_for(&mut self, tab: u64, width: u32, height: u32, scale_bits: u32) -> EngineMessage {
        let frame_seq = self.next_frame_seq;
        self.next_frame_seq = self.next_frame_seq.saturating_add(1);
        let context_id = u32::try_from(tab & u64::from(u32::MAX)).unwrap_or(0);
        let handle = match OsKind::current() {
            OsKind::Windows => SurfaceHandle::WindowsDxgiHandle {
                shared_handle: tab,
                adapter_luid: 0,
                width,
                height,
                scale_bits,
            },
            OsKind::Linux => SurfaceHandle::LinuxDmaBuf {
                fourcc: u32::from_le_bytes(*b"AR24"),
                modifier: 0,
                width,
                height,
                stride: width.saturating_mul(4),
                offset: 0,
                scale_bits,
            },
            OsKind::Mac => SurfaceHandle::MacOsCaContext {
                context_id,
                width,
                height,
                scale_bits,
            },
        };
        EngineMessage::Surface {
            tab,
            frame_seq,
            handle,
        }
    }
}

#[derive(Debug)]
pub enum ReferenceEngineError {
    MissingEpoch,
    Channel(io::Error),
    Serve(ReadError),
}

impl std::fmt::Display for ReferenceEngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReferenceEngineError::MissingEpoch => {
                write!(f, "{EPOCH_ENV} must name the epoch the shell assigned")
            }
            ReferenceEngineError::Channel(error) => {
                write!(f, "opening the shell channel failed: {error}")
            }
            ReferenceEngineError::Serve(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ReferenceEngineError {}

pub fn assigned_epoch() -> Option<EngineEpoch> {
    std::env::var(EPOCH_ENV)
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|&value| value > 0)
        .map(EngineEpoch)
}

pub fn run_reference_engine() -> Result<ServeEnd, ReferenceEngineError> {
    let epoch = assigned_epoch().ok_or(ReferenceEngineError::MissingEpoch)?;
    let EngineChannel { reader, writer } =
        engine_side_channel().map_err(ReferenceEngineError::Channel)?;
    serve_reference_engine(epoch, reader, io::BufWriter::new(writer))
        .map_err(ReferenceEngineError::Serve)
}

pub fn serve_reference_engine<R: Read, W: Write>(
    epoch: EngineEpoch,
    reader: R,
    writer: W,
) -> Result<ServeEnd, ReadError> {
    let mut frames = FrameReader::new(reader);
    let mut endpoint = EngineEndpoint::new(epoch, writer);
    endpoint
        .send(&EngineMessage::Ready)
        .map_err(ReadError::Io)?;
    while let Some((kind, payload)) = frames.next_frame()? {
        let message = match ShellMessage::decode(kind, &payload) {
            Ok(message) => message,
            Err(error) => {
                log::warn!("engine ipc: dropping a malformed shell frame: {error}");
                continue;
            }
        };
        let replies = match message {
            ShellMessage::Heartbeat { nonce } => vec![EngineMessage::HeartbeatAck { nonce }],
            ShellMessage::Shutdown => return Ok(ServeEnd::ShutdownRequested),
            ShellMessage::Command { seq, command } => match command {
                Command::Navigate { tab, url } => vec![
                    EngineMessage::CommandAck { seq },
                    EngineMessage::NavigationCommitted { tab, url },
                ],
                Command::Resize {
                    tab,
                    width,
                    height,
                    scale_bits,
                } => vec![
                    EngineMessage::CommandAck { seq },
                    endpoint.surface_for(tab, width, height, scale_bits),
                ],
                Command::Close { .. } => vec![EngineMessage::CommandAck { seq }],
            },
        };
        for reply in &replies {
            endpoint.send(reply).map_err(ReadError::Io)?;
        }
    }
    Ok(ServeEnd::ShellClosed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::FrameReader;

    #[test]
    fn the_reference_engine_answers_heartbeats_and_commands_under_its_epoch() {
        let mut input = Vec::new();
        for message in [
            ShellMessage::Heartbeat { nonce: 9 },
            ShellMessage::Command {
                seq: 1,
                command: Command::Resize {
                    tab: 2,
                    width: 100,
                    height: 50,
                    scale_bits: 2.0f32.to_bits(),
                },
            },
            ShellMessage::Shutdown,
        ] {
            input.extend(message.to_frame().unwrap_or_default());
        }
        let mut output = Vec::new();
        let end = serve_reference_engine(EngineEpoch(4), input.as_slice(), &mut output);
        assert!(matches!(end, Ok(ServeEnd::ShutdownRequested)));
        let mut frames = FrameReader::new(output.as_slice());
        let mut replies = Vec::new();
        while let Ok(Some((kind, payload))) = frames.next_frame() {
            let decoded = EngineMessage::decode(kind, &payload);
            assert!(matches!(decoded, Ok(ref stamped) if stamped.epoch == EngineEpoch(4)));
            replies.extend(decoded.ok().map(|stamped| stamped.value));
        }
        assert_eq!(replies.len(), 4);
        assert_eq!(replies[0], EngineMessage::Ready);
        assert_eq!(replies[1], EngineMessage::HeartbeatAck { nonce: 9 });
        assert_eq!(replies[2], EngineMessage::CommandAck { seq: 1 });
        assert!(
            matches!(replies[3], EngineMessage::Surface { tab: 2, frame_seq: 1, handle } if handle.size() == (100, 50))
        );
    }
}

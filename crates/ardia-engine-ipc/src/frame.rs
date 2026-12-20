use std::io::{self, Read};

pub const MAGIC: [u8; 2] = *b"AE";
pub const VERSION: u8 = 1;
pub const HEADER_LEN: usize = 8;
pub const MAX_PAYLOAD_LEN: usize = 64 * 1024;
pub const MAX_FRAME_LEN: usize = HEADER_LEN + MAX_PAYLOAD_LEN;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    BadMagic,
    UnsupportedVersion(u8),
    Oversized(u32),
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FrameError::BadMagic => write!(f, "engine ipc frame has a bad magic"),
            FrameError::UnsupportedVersion(version) => {
                write!(f, "engine ipc frame version {version} is not supported")
            }
            FrameError::Oversized(len) => write!(
                f,
                "engine ipc frame payload of {len} bytes is over the {MAX_PAYLOAD_LEN} byte cap"
            ),
        }
    }
}

impl std::error::Error for FrameError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameRef<'a> {
    pub kind: u8,
    pub payload: &'a [u8],
}

pub fn decode_frame(buffer: &[u8]) -> Result<Option<(FrameRef<'_>, usize)>, FrameError> {
    let Some(header) = buffer.get(..HEADER_LEN) else {
        return Ok(None);
    };
    if header[0..2] != MAGIC {
        return Err(FrameError::BadMagic);
    }
    if header[2] != VERSION {
        return Err(FrameError::UnsupportedVersion(header[2]));
    }
    let kind = header[3];
    let declared = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
    let len = declared as usize;
    if len > MAX_PAYLOAD_LEN {
        return Err(FrameError::Oversized(declared));
    }
    let end = HEADER_LEN + len;
    match buffer.get(HEADER_LEN..end) {
        Some(payload) => Ok(Some((FrameRef { kind, payload }, end))),
        None => Ok(None),
    }
}

pub fn encode_frame(kind: u8, payload: &[u8], out: &mut Vec<u8>) -> Result<(), FrameError> {
    let len = u32::try_from(payload.len()).map_err(|_| FrameError::Oversized(u32::MAX))?;
    if payload.len() > MAX_PAYLOAD_LEN {
        return Err(FrameError::Oversized(len));
    }
    out.reserve(HEADER_LEN + payload.len());
    out.extend_from_slice(&MAGIC);
    out.push(VERSION);
    out.push(kind);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(payload);
    Ok(())
}

pub struct FrameReader<R> {
    source: R,
    buffer: Box<[u8]>,
    start: usize,
    end: usize,
}

#[derive(Debug)]
pub enum ReadError {
    Io(io::Error),
    Frame(FrameError),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::Io(error) => write!(f, "engine ipc read failed: {error}"),
            ReadError::Frame(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ReadError {}

impl<R: Read> FrameReader<R> {
    pub fn new(source: R) -> Self {
        Self {
            source,
            buffer: vec![0; MAX_FRAME_LEN].into_boxed_slice(),
            start: 0,
            end: 0,
        }
    }

    pub fn next_frame(&mut self) -> Result<Option<(u8, Vec<u8>)>, ReadError> {
        loop {
            if let Some((frame, used)) =
                decode_frame(&self.buffer[self.start..self.end]).map_err(ReadError::Frame)?
            {
                let owned = (frame.kind, frame.payload.to_vec());
                self.start += used;
                if self.start == self.end {
                    self.start = 0;
                    self.end = 0;
                }
                return Ok(Some(owned));
            }
            if self.start > 0 {
                self.buffer.copy_within(self.start..self.end, 0);
                self.end -= self.start;
                self.start = 0;
            }
            let read = match self.source.read(&mut self.buffer[self.end..]) {
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(ReadError::Io(error)),
            };
            if read == 0 {
                return if self.end == 0 {
                    Ok(None)
                } else {
                    Err(ReadError::Io(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "engine ipc stream ended inside a frame",
                    )))
                };
            }
            self.end += read;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn framed(kind: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        assert!(encode_frame(kind, payload, &mut out).is_ok());
        out
    }

    #[test]
    fn a_frame_round_trips_and_reports_its_length() {
        let bytes = framed(7, b"hello");
        let decoded = decode_frame(&bytes);
        assert_eq!(
            decoded,
            Ok(Some((
                FrameRef {
                    kind: 7,
                    payload: b"hello"
                },
                bytes.len()
            )))
        );
    }

    #[test]
    fn every_truncation_asks_for_more_bytes() {
        let bytes = framed(1, &[9; 32]);
        for cut in 0..bytes.len() {
            assert_eq!(decode_frame(&bytes[..cut]), Ok(None), "cut at {cut}");
        }
    }

    #[test]
    fn an_oversized_or_foreign_header_is_refused_before_reading_the_payload() {
        let mut oversized = framed(1, &[]);
        oversized[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(
            decode_frame(&oversized),
            Err(FrameError::Oversized(u32::MAX))
        );
        let mut foreign = framed(1, &[]);
        foreign[0] = b'X';
        assert_eq!(decode_frame(&foreign), Err(FrameError::BadMagic));
        let mut future = framed(1, &[]);
        future[2] = 9;
        assert_eq!(
            decode_frame(&future),
            Err(FrameError::UnsupportedVersion(9))
        );
        assert!(encode_frame(1, &vec![0; MAX_PAYLOAD_LEN + 1], &mut Vec::new()).is_err());
    }

    struct Trickle {
        bytes: Vec<u8>,
        at: usize,
    }

    impl Read for Trickle {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let Some(&byte) = self.bytes.get(self.at) else {
                return Ok(0);
            };
            let Some(slot) = buf.first_mut() else {
                return Ok(0);
            };
            *slot = byte;
            self.at += 1;
            Ok(1)
        }
    }

    #[test]
    fn the_reader_reassembles_frames_split_across_reads() {
        let mut bytes = framed(1, b"one");
        bytes.extend(framed(2, &vec![5; MAX_PAYLOAD_LEN]));
        bytes.extend(framed(3, b""));
        let mut reader = FrameReader::new(Trickle { bytes, at: 0 });
        assert_eq!(
            reader.next_frame().ok().flatten(),
            Some((1, b"one".to_vec()))
        );
        assert_eq!(
            reader
                .next_frame()
                .ok()
                .flatten()
                .map(|(kind, payload)| (kind, payload.len())),
            Some((2, MAX_PAYLOAD_LEN))
        );
        assert_eq!(reader.next_frame().ok().flatten(), Some((3, Vec::new())));
        assert!(matches!(reader.next_frame(), Ok(None)));
    }

    #[test]
    fn a_stream_cut_inside_a_frame_is_an_error() {
        let bytes = framed(1, b"abcdef");
        let mut reader = FrameReader::new(Trickle {
            bytes: bytes[..bytes.len() - 1].to_vec(),
            at: 0,
        });
        assert!(matches!(reader.next_frame(), Err(ReadError::Io(_))));
    }
}

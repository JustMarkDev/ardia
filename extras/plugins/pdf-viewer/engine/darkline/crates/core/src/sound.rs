//! ISO 32000 sound objects as samples and as a WAV file.
//!
//! A `/Sound` stream (ISO 32000-1 §13.3 Table 294, ISO 32000-2 Table 305) is not a container:
//! the stream's dictionary says how its bytes are samples. This turns them into signed 16-bit
//! little-endian PCM, which every player takes, and into 44-byte-header RIFF/WAVE bytes for
//! export. Pure Rust and no crates: one canonical decoder shared by the core, the ops, the CLI
//! and the C interface, so an exported file and a played one are the same samples.
//!
//! The spec's 16-bit `Raw` samples are **unsigned** (0..=65535), unlike every other unsigned
//! 16-bit format; `Signed` is two's complement. G.711 μ-law and A-law are expanded through
//! their ITU-T tables. Nothing is clamped: a parameter outside its range is refused, never
//! quietly turned into a playable (but wrong) file.

use crate::error::{Error, ErrorKind, Result};
use std::io::Write;

/// A decoded sound's bytes: 64 MiB of 16-bit samples (33.5 million, over three minutes of
/// 48 kHz stereo), well inside the 256 MiB a media stream may reach. A larger one is refused
/// before it's allocated.
pub const MAX_SOUND_BYTES: usize = 64 << 20;

/// How the stream's bytes are encoded (`/E`), ISO 32000-1 Table 294.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
pub enum SoundEncoding {
    /// `/Raw`: unsigned bytes (8-bit) or unsigned big-endian words (16-bit).
    #[default]
    Raw,
    /// `/Signed`: two's complement bytes or big-endian words.
    Signed,
    /// `/muLaw`: ITU-T G.711 μ-law, 8 bits.
    MuLaw,
    /// `/ALaw`: ITU-T G.711 A-law, 8 bits.
    ALaw,
}

impl SoundEncoding {
    /// The name the stream's `/E` uses.
    pub fn name(self) -> &'static str {
        match self {
            Self::Raw => "Raw",
            Self::Signed => "Signed",
            Self::MuLaw => "muLaw",
            Self::ALaw => "ALaw",
        }
    }

    /// From a `/E` name. Names are case-sensitive in the spec; writers' case is tolerated.
    pub fn from_name(name: &[u8]) -> Option<Self> {
        match name {
            b"Raw" | b"raw" => Some(Self::Raw),
            b"Signed" | b"signed" => Some(Self::Signed),
            b"muLaw" | b"Mulaw" | b"mulaw" => Some(Self::MuLaw),
            b"ALaw" | b"alaw" => Some(Self::ALaw),
            _ => None,
        }
    }
}

/// What a sound stream's dictionary says about its samples: `/R` (rate), `/C` (channels),
/// `/B` (bits per sample) and `/E` (encoding), with the spec's defaults (`/C 1`, `/B 8`,
/// `/E /Raw`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SoundParams {
    pub rate: u32,
    pub channels: u8,
    pub bits: u8,
    pub encoding: SoundEncoding,
}

impl SoundParams {
    /// Bytes in one sample frame (one sample per channel).
    pub fn frame_bytes(self) -> usize {
        self.channels as usize * (self.bits as usize / 8)
    }
}

/// Decoded samples: signed 16-bit, interleaved by channel, at `rate`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedSound {
    pub rate: u32,
    pub channels: u8,
    pub samples: Vec<i16>,
    /// Samples added (zero) to complete a trailing partial frame; 0 when the bytes ended on a
    /// frame boundary. Also the count a player should treat as padding.
    pub padded_samples: usize,
}

impl DecodedSound {
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels.max(1) as usize
    }
    /// Play time in seconds.
    pub fn seconds(&self) -> f64 {
        if self.rate == 0 { 0.0 } else { self.frames() as f64 / self.rate as f64 }
    }
}

/// ITU-T G.711 μ-law expansion, from 8 bits to a signed 16-bit sample.
const fn mulaw_sample(code: u8) -> i16 {
    // Invert, so the sign is the top bit and the exponent/mantissa count up as the code does.
    let u = !code;
    let sign = u & 0x80;
    let exponent = ((u >> 4) & 0x07) as i32;
    let mantissa = (u & 0x0F) as i32;
    // Bias 0x84 (132): the zero crossing sits at 0x84, and 0x00 / 0x80 are full scale.
    let magnitude = (((mantissa << 3) + 0x84) << exponent) - 0x84;
    if sign != 0 { -(magnitude as i16) } else { magnitude as i16 }
}

/// ITU-T G.711 A-law expansion, from 8 bits to a signed 16-bit sample.
const fn alaw_sample(code: u8) -> i16 {
    // A-law stores the even bits inverted; xor 0x55 restores them.
    let a = code ^ 0x55;
    let sign = a & 0x80;
    let exponent = ((a >> 4) & 0x07) as i32;
    let mantissa = (a & 0x0F) as i32;
    // Exponent 0 is the linear segment (steps of 16); others are logarithmic with a 0x108
    // offset, matching ITU-T G.711 Table 1a.
    let magnitude = if exponent == 0 { (mantissa << 4) + 8 } else { ((mantissa << 4) + 0x108) << (exponent - 1) };
    if sign != 0 { magnitude as i16 } else { -(magnitude as i16) }
}

/// The 256 expansions, worked out at compile time: decoding is a table lookup, not arithmetic
/// per sample.
const fn mulaw_table() -> [i16; 256] {
    let mut t = [0i16; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = mulaw_sample(i as u8);
        i += 1;
    }
    t
}

const fn alaw_table() -> [i16; 256] {
    let mut t = [0i16; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = alaw_sample(i as u8);
        i += 1;
    }
    t
}

/// ITU-T G.711 μ-law, indexed by the encoded byte.
pub static MULAW: [i16; 256] = mulaw_table();
/// ITU-T G.711 A-law, indexed by the encoded byte.
pub static ALAW: [i16; 256] = alaw_table();

fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Unsupported, message)
}

/// Check a sound's parameters before any sample is read or allocated (ISO 32000-1 §13.3).
pub fn validate(params: SoundParams) -> Result<()> {
    if !(8_000..=192_000).contains(&params.rate) {
        return Err(invalid(format!("sound rate {} Hz is outside 8000..=192000", params.rate)));
    }
    if !(1..=8).contains(&params.channels) {
        return Err(invalid(format!("sound has {} channels; 1 to 8 are supported", params.channels)));
    }
    if !matches!(params.bits, 8 | 16) {
        return Err(invalid(format!("sound is {} bits per sample; 8 or 16 are supported", params.bits)));
    }
    if matches!(params.encoding, SoundEncoding::MuLaw | SoundEncoding::ALaw) && params.bits != 8 {
        return Err(invalid(format!("{} sound is 8 bits, not {}", params.encoding.name(), params.bits)));
    }
    Ok(())
}

/// Decode a sound stream's bytes as `params` says. A trailing partial frame is zero-padded (and
/// counted in `padded_samples`); a 16-bit stream's trailing odd byte is half a sample and is
/// dropped, never made up. Nothing else is guessed or clamped.
pub fn decode_sound(params: SoundParams, raw: &[u8]) -> Result<DecodedSound> {
    validate(params)?;
    let frame = params.frame_bytes();
    let complete_frames = raw.len() / frame;
    if complete_frames == 0 {
        return Err(invalid(if raw.is_empty() { "sound stream is empty".to_string() } else { format!("sound stream has {} bytes, not one {} byte frame", raw.len(), frame) }));
    }
    // The trailing partial frame counts as a whole one (its complete samples are decoded, the
    // rest zero-padded), so the cap and the allocation cover it: rounding down here would let a
    // stream of just under twice the cap through. A 16-bit stream's trailing odd byte is not a
    // sample, so it never adds a frame: only the channels a partial frame is missing get padding.
    let complete_samples = if params.bits == 16 { raw.len() / 2 } else { raw.len() };
    let total_frames = complete_samples.div_ceil(params.channels as usize);
    let samples_len = total_frames.checked_mul(params.channels as usize).ok_or_else(|| invalid("sound sample count overflows"))?;
    // 16-bit output, checked before the allocation.
    let bytes = samples_len.checked_mul(2).ok_or_else(|| invalid("sound sample bytes overflow"))?;
    if bytes > MAX_SOUND_BYTES {
        return Err(invalid(format!("sound decodes to {bytes} bytes; at most {MAX_SOUND_BYTES} are supported")));
    }
    let mut samples = Vec::with_capacity(samples_len);
    match (params.encoding, params.bits) {
        (SoundEncoding::Raw, 8) => samples.extend(raw.iter().map(|&b| ((b as i16) - 128) << 8)),
        (SoundEncoding::Signed, 8) => samples.extend(raw.iter().map(|&b| (b as i8 as i16) << 8)),
        (SoundEncoding::Raw, 16) => {
            samples.extend(raw.as_chunks::<2>().0.iter().map(|c| (u16::from_be_bytes([c[0], c[1]]) ^ 0x8000) as i16));
        }
        (SoundEncoding::Signed, 16) => samples.extend(raw.as_chunks::<2>().0.iter().map(|c| i16::from_be_bytes([c[0], c[1]]))),
        (SoundEncoding::MuLaw, 8) => samples.extend(raw.iter().map(|&b| MULAW[b as usize])),
        (SoundEncoding::ALaw, 8) => samples.extend(raw.iter().map(|&b| ALAW[b as usize])),
        _ => unreachable!("validate checked the encoding and bit depth together"),
    }
    // Zero-fill just the channels the last frame is missing, so it plays a frame long.
    let padded_samples = samples_len - samples.len();
    samples.extend(std::iter::repeat_n(0, padded_samples));
    Ok(DecodedSound { rate: params.rate, channels: params.channels, samples, padded_samples })
}

/// The 44-byte RIFF/WAVE header and the samples, as one file's bytes.
pub fn wav_bytes(sound: &DecodedSound) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    write_wav(sound, &mut out)?;
    Ok(out)
}

/// Write a 44-byte-header RIFF/WAVE file of signed 16-bit little-endian PCM to `w`, returning
/// the number of bytes written.
pub fn write_wav(sound: &DecodedSound, w: &mut dyn Write) -> Result<u64> {
    if sound.channels == 0 {
        return Err(invalid("WAV needs at least one channel"));
    }
    let data_len = sound.samples.len().checked_mul(2).ok_or_else(|| invalid("WAV data length overflows"))?;
    let riff_len = data_len.checked_add(36).ok_or_else(|| invalid("WAV length overflows"))?;
    let u32_of = |n: usize, what: &str| u32::try_from(n).map_err(|_| invalid(format!("WAV {what} doesn't fit in 32 bits")));
    let channels = sound.channels as u16;
    let block_align = sound.channels as usize * 2;
    let byte_rate = (sound.rate as usize).checked_mul(block_align).ok_or_else(|| invalid("WAV byte rate overflows"))?;
    let mut h = [0u8; 44];
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&u32_of(riff_len, "length")?.to_le_bytes());
    h[8..12].copy_from_slice(b"WAVE");
    h[12..16].copy_from_slice(b"fmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes()); // WAVE_FORMAT_PCM
    h[22..24].copy_from_slice(&channels.to_le_bytes());
    h[24..28].copy_from_slice(&sound.rate.to_le_bytes());
    h[28..32].copy_from_slice(&u32_of(byte_rate, "byte rate")?.to_le_bytes());
    h[32..34].copy_from_slice(&(block_align as u16).to_le_bytes());
    h[34..36].copy_from_slice(&16u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&u32_of(data_len, "data length")?.to_le_bytes());
    w.write_all(&h).map_err(|e| Error::new(ErrorKind::Io, e.to_string()))?;
    // An 8 KiB stack buffer, not a copy of the samples: a 64 MiB sound would otherwise need a
    // second 64 MiB allocation just to be written out.
    let mut buf = [0u8; 8 << 10];
    let mut n = 0;
    for s in &sound.samples {
        buf[n..n + 2].copy_from_slice(&s.to_le_bytes());
        n += 2;
        if n == buf.len() {
            w.write_all(&buf).map_err(|e| Error::new(ErrorKind::Io, e.to_string()))?;
            n = 0;
        }
    }
    if n > 0 {
        w.write_all(&buf[..n]).map_err(|e| Error::new(ErrorKind::Io, e.to_string()))?;
    }
    Ok((44 + data_len) as u64)
}

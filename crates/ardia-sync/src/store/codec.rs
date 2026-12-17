use ardia_state::sync::SyncDoc;
use ardia_state::sync_engine::IndexMap;
use ardia_state::sync_engine::sync_core::{MAGIC, NONCE_BYTES, PADDING, SyncKeys, TAG_BYTES};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::model::{Entry, Listed, SetupId, Sgen};

pub const FORMAT: u64 = 1;
pub const CURRENT: &str = "CURRENT";
pub const LOCK: &str = "LOCK";
pub const SNAPSHOT: &str = "snapshot.nns";

pub fn gen_dir(generation: u64) -> String {
    format!("g{generation}")
}

pub fn frame_name(n: u64) -> String {
    format!("f{n:06}.nns")
}

pub fn parse_gen_dir(name: &str) -> Option<u64> {
    name.strip_prefix('g')?.parse().ok()
}

pub fn hash_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Serialize, Deserialize)]
struct Current {
    v: u64,
    #[serde(rename = "gen")]
    generation: u64,
}

pub const MAX_CURRENT_BYTES: u64 = 1024;

pub fn encode_current(generation: u64) -> Vec<u8> {
    serde_json::to_vec(&Current {
        v: FORMAT,
        generation,
    })
    .unwrap_or_default()
}

pub fn decode_current(bytes: &[u8]) -> Option<u64> {
    let current: Current = serde_json::from_slice(bytes).ok()?;
    (current.v <= FORMAT).then_some(current.generation)
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    h: String,
    s: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SnapshotHeader {
    pub v: u64,
    pub kind: String,
    #[serde(rename = "gen")]
    pub generation: u64,
    pub setup: Option<SetupId>,
    pub device: Option<String>,
    pub doc: Value,
    #[serde(default)]
    pub effects: Vec<Listed>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct FrameHeader {
    pub v: u64,
    pub kind: String,
    #[serde(rename = "gen")]
    pub generation: u64,
    pub n: u64,
    pub prev: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Listed>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub acks: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct StoredScope {
    pub sgen: Sgen,
    pub state: Value,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct SnapshotBody {
    pub clock: Option<String>,
    pub scopes: IndexMap<String, StoredScope>,
}

pub struct SnapshotBodyRef<'a> {
    pub clock: Option<&'a str>,
    pub scopes: &'a super::model::Scopes,
    pub sgens: &'a std::collections::BTreeMap<String, Sgen>,
}

struct StoredScopesRef<'a>(&'a SnapshotBodyRef<'a>);

#[derive(Serialize)]
struct StoredScopeRef<'a> {
    sgen: &'a Sgen,
    state: &'a ardia_state::sync_engine::scope::ScopeState,
}

impl Serialize for SnapshotBodyRef<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut body = serializer.serialize_struct("SnapshotBody", 2)?;
        body.serialize_field("clock", &self.clock)?;
        body.serialize_field("scopes", &StoredScopesRef(self))?;
        body.end()
    }
}

impl Serialize for StoredScopesRef<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let body = self.0;
        serializer.collect_map(body.scopes.iter().filter_map(|(name, state)| {
            Some((
                name,
                StoredScopeRef {
                    sgen: body.sgens.get(name)?,
                    state,
                },
            ))
        }))
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct FrameBody {
    pub clock: Option<String>,
    pub entries: Vec<Entry>,
}

pub fn doc_value(doc: &SyncDoc) -> Value {
    doc.to_value()
}

pub fn doc_of(value: &Value) -> SyncDoc {
    SyncDoc::from_value(value)
}

fn file_id(generation: u64, n: u64, header: &str) -> String {
    format!(
        "sync-store/{generation}/{n}/{}",
        hash_hex(header.as_bytes())
    )
}

fn open(keys: &SyncKeys, id: &str, sealed: &str) -> Option<Vec<u8>> {
    let data = base64::engine::general_purpose::STANDARD
        .decode(sealed)
        .ok()?;
    keys.open_local(&data, id).ok().map(|plain| plain.to_vec())
}

pub struct Encoded {
    pub bytes: Vec<u8>,
}

#[derive(Default)]
struct Measure {
    bytes: u64,
    escaped: u64,
}

impl std::io::Write for Measure {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.bytes += buf.len() as u64;
        self.escaped += buf.iter().filter(|b| matches!(b, b'"' | b'\\')).count() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn measured<T: Serialize>(value: &T) -> Option<Measure> {
    let mut measure = Measure::default();
    serde_json::to_writer(&mut measure, value).ok()?;
    Some(measure)
}

const SEALED_LENGTH_PREFIX: u64 = 4;
const ENVELOPE_FIELDS: u64 = r#"{"h":,"s":}"#.len() as u64;
const NO_BODY: u64 = "null".len() as u64;

pub fn sealed_len(payload: u64) -> u64 {
    let padding = PADDING as u64;
    let framed = SEALED_LENGTH_PREFIX.saturating_add(payload);
    let padded = framed.saturating_add((padding - framed % padding) % padding);
    (MAGIC.len() as u64 + NONCE_BYTES as u64)
        .saturating_add(padded)
        .saturating_add(TAG_BYTES as u64)
}

fn base64_len(bytes: u64) -> u64 {
    bytes.div_ceil(3).saturating_mul(4)
}

pub fn encoded_len<H: Serialize, B: Serialize>(header: &H, body: Option<&B>) -> Option<u64> {
    let header = measured(header)?;
    let quoted_header = header
        .bytes
        .saturating_add(header.escaped)
        .saturating_add(2);
    let sealed = match body {
        Some(body) => base64_len(sealed_len(measured(body)?.bytes)).saturating_add(2),
        None => NO_BODY,
    };
    Some(
        ENVELOPE_FIELDS
            .saturating_add(quoted_header)
            .saturating_add(sealed),
    )
}

#[cfg(test)]
thread_local! {
    pub static ENCODES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub fn encode<H: Serialize, B: Serialize>(
    header: &H,
    generation: u64,
    n: u64,
    body: Option<(&B, &SyncKeys)>,
) -> Option<Encoded> {
    #[cfg(test)]
    ENCODES.with(|count| count.set(count.get() + 1));
    let h = serde_json::to_string(header).ok()?;
    let sealed = match body {
        Some((body, keys)) => {
            let payload = serde_json::to_vec(body).ok()?;
            Some(
                keys.seal_local(&payload, &file_id(generation, n, &h))
                    .ok()?,
            )
        }
        None => None,
    };
    let bytes = envelope_bytes(&h, sealed.as_deref())?;
    Some(Encoded { bytes })
}

fn sized_buffer(len: u64) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    out.try_reserve_exact(usize::try_from(len).ok()?).ok()?;
    Some(out)
}

fn quoted_json_len(text: &str) -> u64 {
    let mut len = text.len() as u64 + 2;
    for byte in text.bytes() {
        match byte {
            b'"' | b'\\' | 0x08 | 0x0c | b'\n' | b'\r' | b'\t' => len += 1,
            0x00..=0x1f => len += 5,
            _ => {}
        }
    }
    len
}

fn envelope_bytes(h: &str, sealed: Option<&[u8]>) -> Option<Vec<u8>> {
    let quoted_h = quoted_json_len(h);
    let s_len = match sealed {
        Some(sealed) => base64_len(u64::try_from(sealed.len()).ok()?).checked_add(2)?,
        None => NO_BODY,
    };
    let mut out = sized_buffer(ENVELOPE_FIELDS.checked_add(quoted_h)?.checked_add(s_len)?)?;
    out.extend_from_slice(br#"{"h":"#);
    serde_json::to_writer(&mut out, h).ok()?;
    out.extend_from_slice(br#","s":"#);
    match sealed {
        Some(sealed) => {
            out.push(b'"');
            let start = out.len();
            let encoded = usize::try_from(base64_len(u64::try_from(sealed.len()).ok()?)).ok()?;
            out.resize(start.checked_add(encoded)?, 0);
            let written = base64::engine::general_purpose::STANDARD
                .encode_slice(sealed, &mut out[start..])
                .ok()?;
            out.truncate(start + written);
            out.push(b'"');
        }
        None => out.extend_from_slice(b"null"),
    }
    out.push(b'}');
    Some(out)
}

pub struct Decoded<H> {
    pub header: H,
    pub header_text: String,
    pub sealed: Option<String>,
}

pub fn decode<H: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Option<Decoded<H>> {
    let envelope: Envelope = serde_json::from_slice(bytes).ok()?;
    let header: H = serde_json::from_str(&envelope.h).ok()?;
    Some(Decoded {
        header,
        header_text: envelope.h,
        sealed: envelope.s,
    })
}

pub enum Body<B> {
    Absent,
    Open(B),
    Unreadable,
}

pub fn open_body<B: for<'de> Deserialize<'de>>(
    keys: &SyncKeys,
    generation: u64,
    n: u64,
    header_text: &str,
    sealed: Option<&str>,
) -> Body<B> {
    let Some(sealed) = sealed else {
        return Body::Absent;
    };
    match open(keys, &file_id(generation, n, header_text), sealed)
        .and_then(|plain| serde_json::from_slice::<B>(&plain).ok())
    {
        Some(body) => Body::Open(body),
        None => Body::Unreadable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(seed: u8) -> SyncKeys {
        SyncKeys::new(&[seed; 32])
    }

    #[test]
    fn a_file_is_built_at_its_exact_size_and_reads_as_the_envelope_it_always_was() {
        let header = FrameHeader {
            v: FORMAT,
            kind: "frame".into(),
            generation: 9,
            n: 4,
            prev: "a \"quoted\" \\ prev".into(),
            doc: None,
            effects: Vec::new(),
            acks: Vec::new(),
        };
        let body = FrameBody {
            clock: Some("c".repeat(100_003)),
            entries: Vec::new(),
        };
        let k = keys(3);
        for sealing in [Some((&body, &k)), None] {
            let file = encode(&header, 9, 4, sealing).unwrap();
            assert!(file.bytes.capacity() < file.bytes.len() + 64);
            assert_eq!(
                Some(file.bytes.len() as u64),
                encoded_len(&header, sealing.map(|(body, _)| body))
            );
            let read: Decoded<FrameHeader> = decode(&file.bytes).unwrap();
            let rebuilt = serde_json::to_vec(&Envelope {
                h: read.header_text.clone(),
                s: read.sealed.clone(),
            })
            .unwrap();
            assert_eq!(rebuilt, file.bytes);
            assert_eq!(read.sealed.is_some(), sealing.is_some());
            if sealing.is_some() {
                assert!(matches!(
                    open_body::<FrameBody>(&k, 9, 4, &read.header_text, read.sealed.as_deref()),
                    Body::Open(b) if b.clock == body.clock
                ));
            }
        }
    }

    #[test]
    fn a_body_opens_only_under_its_own_header_position_and_key() {
        let header = FrameHeader {
            v: FORMAT,
            kind: "frame".into(),
            generation: 3,
            n: 2,
            prev: "p".into(),
            doc: None,
            effects: Vec::new(),
            acks: Vec::new(),
        };
        let body = FrameBody {
            clock: Some("c".into()),
            entries: vec![Entry::Drop {
                scope: "app".into(),
            }],
        };
        let k = keys(1);
        let file = encode(&header, 3, 2, Some((&body, &k))).unwrap();
        let read: Decoded<FrameHeader> = decode(&file.bytes).unwrap();
        let sealed = read.sealed.as_deref();
        assert!(matches!(
            open_body::<FrameBody>(&k, 3, 2, &read.header_text, sealed),
            Body::Open(b) if b.clock.as_deref() == Some("c")
        ));
        assert!(matches!(
            open_body::<FrameBody>(&k, 3, 3, &read.header_text, sealed),
            Body::Unreadable
        ));
        let other = read.header_text.replace("\"prev\":\"p\"", "\"prev\":\"q\"");
        assert!(matches!(
            open_body::<FrameBody>(&k, 3, 2, &other, sealed),
            Body::Unreadable
        ));
        assert!(matches!(
            open_body::<FrameBody>(&keys(2), 3, 2, &read.header_text, sealed),
            Body::Unreadable
        ));
    }

    #[test]
    fn the_measured_size_matches_every_real_encoding_without_building_it() {
        let k = keys(4);
        let texts = [
            String::new(),
            "plain".to_owned(),
            "quote \" and backslash \\ and \u{1} control".to_owned(),
            "ünïcödé 🎉 \u{2028} line".to_owned(),
            "\"\\".repeat(700),
            "x".repeat(1019),
            "y".repeat(1020),
            "z".repeat(1021),
            "w".repeat(5000),
        ];
        let mut checked = 0;
        for (i, text) in texts.iter().enumerate() {
            let header = FrameHeader {
                v: FORMAT,
                kind: "frame".into(),
                generation: 2,
                n: i as u64 + 1,
                prev: text.clone(),
                doc: Some(serde_json::json!({ "folder": text, "n": i })),
                effects: Vec::new(),
                acks: vec![text.clone()],
            };
            for pad in 0..4 {
                let body = FrameBody {
                    clock: Some(format!("{text}{}", "c".repeat(pad))),
                    entries: Vec::new(),
                };
                let sealed = encode(&header, 2, i as u64 + 1, Some((&body, &k))).unwrap();
                assert_eq!(
                    encoded_len(&header, Some(&body)),
                    Some(sealed.bytes.len() as u64),
                    "{i}/{pad}"
                );
                checked += 1;
            }
            let bare = encode::<_, FrameBody>(&header, 2, i as u64 + 1, None).unwrap();
            assert_eq!(
                encoded_len::<_, FrameBody>(&header, None),
                Some(bare.bytes.len() as u64),
                "{i}"
            );
        }
        assert_eq!(checked, texts.len() * 4);
        for payload in [0, 1, 1019, 1020, 1021, 2044, 2045, 1 << 20] {
            let sealed = k.seal_local(&vec![7u8; payload as usize], "id").unwrap();
            assert_eq!(sealed_len(payload), sealed.len() as u64, "{payload}");
        }
    }

    #[test]
    fn current_names_a_generation_and_refuses_a_newer_format() {
        assert_eq!(decode_current(&encode_current(7)), Some(7));
        assert_eq!(decode_current(br#"{"v":2,"gen":7}"#), None);
        assert_eq!(decode_current(b"{\"v\":1,"), None);
        assert_eq!(frame_name(12), "f000012.nns");
        assert_eq!(parse_gen_dir("g12"), Some(12));
        assert_eq!(parse_gen_dir("legacy-1"), None);
    }
}

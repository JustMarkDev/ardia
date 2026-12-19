//! Embedded files: the document's attachment list and file attachment annotations.

use super::{Inspector, date, name, text};
use hayro_interpret::hayro_syntax::object::{Array, Dict, Object, Stream};
use reader_core::{Error, ErrorKind, Result};
use serde::Serialize;
use std::collections::HashSet;

/// The largest attachment extracted (decoding is also bounded by the engine's limit per stream).
pub const MAX_ATTACHMENT: usize = 256 << 20;

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct Attachment {
    /// Position in this list, from 1 (what `attachments --extract` takes).
    pub index: usize,
    /// The key in the document's attachment list (absent for annotation attachments).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub filename: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    /// Size in bytes, decoded: from the file's parameters, or the stored size of a stream that
    /// isn't compressed. Absent otherwise: listing never decodes an attachment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
    /// `/AFRelationship` (`Source`, `Data`, `Alternative`, `Supplement`...), for PDF/A-3 and ZUGFeRD.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relationship: Option<String>,
    /// The page of a file attachment annotation (1-based); absent for document attachments.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
}

impl Inspector {
    fn file_specs(&self) -> Vec<(Option<String>, Option<usize>, Dict<'_>)> {
        let mut out = Vec::new();
        let mut ids = HashSet::new();
        if let Some(tree) = self.catalog().and_then(|c| c.get::<Dict<'_>>(b"Names")).and_then(|n| n.get::<Dict<'_>>(b"EmbeddedFiles")) {
            let mut seen = HashSet::new();
            self.name_tree(&tree, 0, &mut seen, &mut |k, v| {
                if let Object::Dict(d) = v {
                    if let Some(id) = d.obj_id() {
                        ids.insert(id);
                    }
                    out.push((Some(crate::util::decode_text(&k)), None, d));
                }
            });
        }
        for (i, p) in self.pdf.pages().iter().enumerate() {
            let Some(annots) = p.raw().get::<Array<'_>>(b"Annots") else { continue };
            for a in annots.iter::<Dict<'_>>() {
                if name(&a, b"Subtype").as_deref() != Some("FileAttachment") {
                    continue;
                }
                // The document's list may name the same file specification: by reference, as one
                // written inline (with its annotation's object number) is no other's.
                if let Some(fs) = a.get::<Dict<'_>>(b"FS")
                    && super::annots::reference(&a, b"FS").is_none_or(|id| ids.insert(id))
                {
                    out.push((None, Some(i + 1), fs));
                }
            }
        }
        out
    }

    fn embedded_stream<'a>(fs: &Dict<'a>) -> Option<Stream<'a>> {
        let ef = fs.get::<Dict<'_>>(b"EF")?;
        ef.get::<Stream<'_>>(b"UF").or_else(|| ef.get::<Stream<'_>>(b"F"))
    }

    /// Embedded files: the document's list first, then file attachment annotations by page.
    pub fn attachments(&self) -> Vec<Attachment> {
        self.file_specs()
            .into_iter()
            .enumerate()
            .map(|(i, (key, page, fs))| {
                let stream = Self::embedded_stream(&fs);
                let params = stream.as_ref().and_then(|s| s.dict().get::<Dict<'_>>(b"Params"));
                let size = params.as_ref().and_then(|p| p.get::<i64>(b"Size")).map(|s| s.max(0) as u64);
                let filename = text(&fs, b"UF").or_else(|| text(&fs, b"F")).or_else(|| key.clone()).unwrap_or_else(|| format!("attachment-{}", i + 1));
                Attachment {
                    index: i + 1,
                    key,
                    description: text(&fs, b"Desc"),
                    mime: stream.as_ref().and_then(|s| name(s.dict(), b"Subtype")).map(|m| m.replace("#2F", "/")),
                    size: size.or_else(|| stream.as_ref().filter(|s| !s.dict().contains_key(b"Filter")).map(|s| s.raw_data().len() as u64)),
                    created: params.as_ref().and_then(|p| date(p, b"CreationDate")),
                    modified: params.as_ref().and_then(|p| date(p, b"ModDate")),
                    relationship: name(&fs, b"AFRelationship"),
                    page,
                    filename,
                }
            })
            .collect()
    }

    /// The decoded bytes of attachment `index` (1-based, as listed by [`Inspector::attachments`]),
    /// refused past [`MAX_ATTACHMENT`].
    pub fn attachment_bytes(&self, index: usize) -> Result<Vec<u8>> {
        let specs = self.file_specs();
        let n = specs.len();
        let (_, _, fs) = specs.into_iter().nth(index.wrapping_sub(1)).ok_or_else(|| Error::new(ErrorKind::InvalidArgument, format!("attachment {index} doesn't exist (the document has {n})")))?;
        let s = Self::embedded_stream(&fs).ok_or_else(|| Error::new(ErrorKind::Unsupported, format!("attachment {index} refers to an external file; nothing is embedded")))?;
        let too_big = || Error::new(ErrorKind::Unsupported, format!("attachment {index} is over {} MiB, the most extracted", MAX_ATTACHMENT >> 20));
        let declared = s.dict().get::<Dict<'_>>(b"Params").and_then(|p| p.get::<i64>(b"Size"));
        if declared.is_some_and(|n| n > MAX_ATTACHMENT as i64) {
            return Err(too_big());
        }
        let d = s.decoded().map_err(|e| Error::new(ErrorKind::InvalidPdf, format!("attachment {index} doesn't decode: {e:?}")))?;
        if d.len() > MAX_ATTACHMENT {
            return Err(too_big());
        }
        Ok(d.into_owned())
    }
}

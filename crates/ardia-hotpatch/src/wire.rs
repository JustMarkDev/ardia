use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(crate) enum AppMessage {
    Hello {
        pid: u32,
        anchor_addr: u64,
        #[serde(default)]
        image_uuid: Option<String>,
    },
    Ack {
        ok: bool,
        apply_ms: f64,
        generation: u64,
        #[serde(default)]
        error: Option<String>,
    },
}

#[derive(Debug, Default, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename = "patch")]
pub(crate) struct PatchMessage {
    pub(crate) lib: String,
    pub(crate) aslr_reference: u64,
    pub(crate) new_base_address: u64,
    pub(crate) map: Vec<(u64, u64)>,
    pub(crate) got_fixups: Vec<(u64, u64)>,
    pub(crate) tlv_syncs: Vec<(u64, u64)>,
}

impl PatchMessage {
    pub(crate) fn to_line(&self) -> String {
        let mut line = serde_json::to_string(self).unwrap_or_default();
        line.push('\n');
        line
    }
}

pub(crate) fn parse_line(line: &str) -> Result<AppMessage, String> {
    serde_json::from_str(line.trim())
        .map_err(|error| format!("unreadable message from Ardia: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_and_ack_parse_from_the_app() {
        assert_eq!(
            parse_line(r#"{"kind":"hello","pid":42,"anchor_addr":4295000064}"#),
            Ok(AppMessage::Hello {
                pid: 42,
                anchor_addr: 4_295_000_064,
                image_uuid: None
            })
        );
        assert_eq!(
            parse_line(r#"{"kind":"hello","pid":42,"anchor_addr":1,"image_uuid":"00ff"}"#),
            Ok(AppMessage::Hello {
                pid: 42,
                anchor_addr: 1,
                image_uuid: Some("00ff".into())
            })
        );
        assert_eq!(
            parse_line(r#"{"kind":"ack","ok":true,"apply_ms":1.5,"generation":3}"#),
            Ok(AppMessage::Ack {
                ok: true,
                apply_ms: 1.5,
                generation: 3,
                error: None
            })
        );
        assert_eq!(
            parse_line(
                r#"{"kind":"ack","ok":false,"apply_ms":0.0,"generation":3,"error":"dlopen failed"}"#
            ),
            Ok(AppMessage::Ack {
                ok: false,
                apply_ms: 0.0,
                generation: 3,
                error: Some("dlopen failed".into())
            })
        );
        assert!(parse_line(r#"{"kind":"bye"}"#).is_err());
    }

    #[test]
    fn patch_line_matches_the_wire_contract() {
        let message = PatchMessage {
            lib: "/tmp/ardia-hot/7/patch_1.bundle".into(),
            aslr_reference: 16,
            new_base_address: 32,
            map: vec![(1, 2)],
            got_fixups: vec![(3, 4)],
            tlv_syncs: vec![(5, 6)],
        };
        assert_eq!(
            message.to_line(),
            "{\"kind\":\"patch\",\"lib\":\"/tmp/ardia-hot/7/patch_1.bundle\",\"aslr_reference\":16,\"new_base_address\":32,\"map\":[[1,2]],\"got_fixups\":[[3,4]],\"tlv_syncs\":[[5,6]]}\n"
        );
    }
}

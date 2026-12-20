#[path = "../linux.rs"]
pub mod linux;

pub(crate) const XDG_ACTIVATION: bool = true;

#[cfg(test)]
mod tests {
    use crate::{EngineEvent, LinkActivation};
    use serde_json::json;

    #[test]
    fn external_links_accept_only_bounded_activation_tokens_and_honor_no_focus() {
        for (token, focus, expected) in [
            (json!("xdg"), true, LinkActivation::Token("xdg".into())),
            (json!("xdg"), false, LinkActivation::Background),
            (json!("bad\n"), true, LinkActivation::Normal),
            (json!("a".repeat(1025)), true, LinkActivation::Normal),
            (json!(42), true, LinkActivation::Normal),
        ] {
            let message = json!({"event":"openUrls","urls":["https://a/"],"activationToken":token,"focus":focus});
            let event = crate::bridge_event::decode_bridge_event(&message.to_string());
            assert!(
                matches!(event, Some(EngineEvent::OpenUrls { activation, .. }) if activation == expected)
            );
            let window_message = json!({"event":"openWindow","private":true,"urls":["https://a/"],"activationToken":token,"focus":focus});
            let window = crate::bridge_event::decode_bridge_event(&window_message.to_string());
            assert!(
                matches!(window, Some(EngineEvent::WindowRequested { activation, .. }) if activation == expected)
            );
        }
    }
}

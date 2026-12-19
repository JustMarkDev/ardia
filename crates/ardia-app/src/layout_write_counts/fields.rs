pub(crate) fn burst_field(writer: &str) -> Option<&'static str> {
    match writer {
        "traffic" => Some("layout_write_bursts_traffic"),
        "glass" => Some("layout_write_bursts_glass"),
        "effect" => Some("layout_write_bursts_effect"),
        "page" => Some("layout_write_bursts_page"),
        "appearance" => Some("layout_write_bursts_appearance"),
        "appearance_changes" => Some("layout_write_bursts_appearance_changes"),
        "callbacks" => Some("layout_write_bursts_callbacks"),
        _ => None,
    }
}

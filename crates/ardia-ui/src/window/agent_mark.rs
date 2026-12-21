use std::sync::{Arc, LazyLock};

use gpui::{
    AnyElement, Hsla, Image, ImageFormat, IntoElement, ObjectFit, Styled, StyledImage, img, svg,
};

use crate::scale::px;

const SIDE: f32 = 18.0;

static CLAUDE: LazyLock<Arc<Image>> =
    LazyLock::new(|| colored(include_bytes!("../../assets/agent-marks/claude.svg")));
static GEMINI: LazyLock<Arc<Image>> =
    LazyLock::new(|| colored(include_bytes!("../../assets/agent-marks/gemini.svg")));

fn colored(source: &[u8]) -> Arc<Image> {
    Arc::new(Image::from_bytes(ImageFormat::Svg, source.to_vec()))
}

fn full_color(mark: &LazyLock<Arc<Image>>) -> AnyElement {
    img(Arc::clone(mark))
        .size(px(SIDE))
        .flex_none()
        .object_fit(ObjectFit::Contain)
        .into_any_element()
}

pub(super) fn agent_mark(agent: &str, tint: Hsla) -> Option<AnyElement> {
    let key = agent.trim().to_ascii_lowercase();
    let tinted: &'static [u8] = match key.as_str() {
        "claude code" | "claude-code" | "claude" => return Some(full_color(&CLAUDE)),
        "gemini cli" | "gemini-cli" | "gemini" => return Some(full_color(&GEMINI)),
        "codex" => include_bytes!("../../assets/agent-marks/openai.svg"),
        "cursor agent" | "cursor-agent" | "cursor" => {
            include_bytes!("../../assets/agent-marks/cursor.svg")
        }
        "opencode" | "open-code" => include_bytes!("../../assets/agent-marks/opencode.svg"),
        "copilot cli" | "copilot-cli" | "copilot" => {
            include_bytes!("../../assets/agent-marks/copilot.svg")
        }
        _ => return None,
    };
    Some(
        svg()
            .data(tinted)
            .size(px(SIDE))
            .flex_none()
            .text_color(tint)
            .into_any_element(),
    )
}

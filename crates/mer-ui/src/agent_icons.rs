//! Official agent logo badges and subtle brand border tints.

use std::sync::{Arc, OnceLock};

use gpui::{
    AnyElement, Hsla, Image, ImageFormat, IntoElement, ObjectFit, Pixels, Styled, StyledImage, img,
    rgb, svg,
};

const ANTIGRAVITY_PNG: &[u8] = include_bytes!("../assets/agents/antigravity.png");
const CLAUDE_PNG: &[u8] = include_bytes!("../assets/agents/claude.png");
const CODEX_PNG: &[u8] = include_bytes!("../assets/agents/codex.png");
const GEMINI_PNG: &[u8] = include_bytes!("../assets/agents/gemini.png");
const OPENCODE_DARK_PNG: &[u8] = include_bytes!("../assets/agents/opencode-dark.png");
const OPENCODE_LIGHT_PNG: &[u8] = include_bytes!("../assets/agents/opencode-light.png");

const CUSTOM_AGENT_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d="M12 2L14.4 9.6L22 12L14.4 14.4L12 22L9.6 14.4L2 12L9.6 9.6Z"/></svg>"#;

static ANTIGRAVITY_IMG: OnceLock<Arc<Image>> = OnceLock::new();
static CLAUDE_IMG: OnceLock<Arc<Image>> = OnceLock::new();
static CODEX_IMG: OnceLock<Arc<Image>> = OnceLock::new();
static GEMINI_IMG: OnceLock<Arc<Image>> = OnceLock::new();
static OPENCODE_DARK_IMG: OnceLock<Arc<Image>> = OnceLock::new();
static OPENCODE_LIGHT_IMG: OnceLock<Arc<Image>> = OnceLock::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentIconKind {
    Antigravity,
    Claude,
    Codex,
    Gemini,
    OpenCode,
    Custom,
}

impl AgentIconKind {
    #[must_use]
    pub(crate) fn from_agent(name: &str) -> Self {
        if name.eq_ignore_ascii_case("antigravity") {
            Self::Antigravity
        } else if name.eq_ignore_ascii_case("claude") {
            Self::Claude
        } else if name.eq_ignore_ascii_case("codex") {
            Self::Codex
        } else if name.eq_ignore_ascii_case("gemini") {
            Self::Gemini
        } else if name.eq_ignore_ascii_case("opencode") {
            Self::OpenCode
        } else {
            Self::Custom
        }
    }
}

fn cached_png(slot: &OnceLock<Arc<Image>>, bytes: &[u8]) -> Arc<Image> {
    Arc::clone(slot.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()))))
}

/// Renders the official logo for a built-in agent, or a monochrome fallback spark for custom rules.
pub(crate) fn render_logo(
    name: &str,
    size: Pixels,
    dark: bool,
    fallback_color: Hsla,
) -> AnyElement {
    let image = match AgentIconKind::from_agent(name) {
        AgentIconKind::Antigravity => cached_png(&ANTIGRAVITY_IMG, ANTIGRAVITY_PNG),
        AgentIconKind::Claude => cached_png(&CLAUDE_IMG, CLAUDE_PNG),
        AgentIconKind::Codex => cached_png(&CODEX_IMG, CODEX_PNG),
        AgentIconKind::Gemini => cached_png(&GEMINI_IMG, GEMINI_PNG),
        AgentIconKind::OpenCode if dark => cached_png(&OPENCODE_DARK_IMG, OPENCODE_DARK_PNG),
        AgentIconKind::OpenCode => cached_png(&OPENCODE_LIGHT_IMG, OPENCODE_LIGHT_PNG),
        AgentIconKind::Custom => {
            return svg()
                .data(CUSTOM_AGENT_SVG)
                .size(size)
                .flex_none()
                .text_color(fallback_color)
                .into_any_element();
        }
    };
    img(image).size(size).flex_none().object_fit(ObjectFit::Contain).into_any_element()
}

/// Subtle brand tint for the avatar squircle border.
#[must_use]
pub(crate) fn border_tint(name: &str, dark: bool) -> Option<Hsla> {
    let hex = match AgentIconKind::from_agent(name) {
        AgentIconKind::Antigravity | AgentIconKind::Gemini => {
            if dark {
                0x42_85_f4
            } else {
                0x1a_73_e8
            }
        }
        AgentIconKind::Claude => 0xd9_77_57,
        AgentIconKind::Codex => {
            if dark {
                0x7a_9d_ff
            } else {
                0x39_41_ff
            }
        }
        AgentIconKind::OpenCode | AgentIconKind::Custom => return None,
    };
    Some(rgb(hex).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_agent_names_case_insensitively() {
        assert_eq!(AgentIconKind::from_agent("antigravity"), AgentIconKind::Antigravity);
        assert_eq!(AgentIconKind::from_agent("Antigravity"), AgentIconKind::Antigravity);
        assert_eq!(AgentIconKind::from_agent("CLAUDE"), AgentIconKind::Claude);
        assert_eq!(AgentIconKind::from_agent("codex"), AgentIconKind::Codex);
        assert_eq!(AgentIconKind::from_agent("Gemini"), AgentIconKind::Gemini);
        assert_eq!(AgentIconKind::from_agent("opencode"), AgentIconKind::OpenCode);
        assert_eq!(AgentIconKind::from_agent("aider"), AgentIconKind::Custom);
    }

    #[test]
    fn embedded_assets_are_valid_pngs() {
        const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
        for bytes in [
            ANTIGRAVITY_PNG,
            CLAUDE_PNG,
            CODEX_PNG,
            GEMINI_PNG,
            OPENCODE_DARK_PNG,
            OPENCODE_LIGHT_PNG,
        ] {
            assert!(bytes.starts_with(PNG_MAGIC));
        }
    }
}

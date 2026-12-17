//! Color palette and resolution of terminal colors to GPUI colors.

use std::sync::Arc;

use gpui::{BoxShadow, Hsla, Rgba, hsla, px, rgb};
use mer_core::Accent;
use mer_git::TokenKind;
use mer_term::alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};

/// Colors of the application chrome (sidebar, tab bar, overlays).
#[derive(Debug, Clone)]
pub struct Chrome {
    pub sidebar: Hsla,
    pub bar: Hsla,
    pub surface: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub text_dim: Hsla,
    pub accent: Hsla,
}

#[derive(Debug, Clone)]
pub struct Palette {
    pub foreground: Hsla,
    pub background: Hsla,
    pub cursor: Hsla,
    pub ansi: [Hsla; 16],
    pub chrome: Chrome,
    /// The 256 indexed colors, resolved once: painting looks them up cell by cell.
    indexed: Arc<[Hsla; 256]>,
}

fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

impl Palette {
    pub fn from_theme(theme: &mer_config::Theme) -> Self {
        let color = |c: mer_config::Rgb| {
            hex((u32::from(c.r) << 16) | (u32::from(c.g) << 8) | u32::from(c.b))
        };
        let ansi = theme.ansi.map(color);
        Self {
            foreground: color(theme.foreground),
            background: color(theme.background),
            cursor: color(theme.cursor),
            indexed: Arc::new(indexed_table(&ansi)),
            ansi,
            chrome: Chrome {
                sidebar: color(theme.chrome.sidebar),
                bar: color(theme.chrome.bar),
                surface: color(theme.chrome.surface),
                border: color(theme.chrome.border),
                text: color(theme.chrome.text),
                text_dim: color(theme.chrome.text_dim),
                accent: color(theme.chrome.accent),
            },
        }
    }

    /// A dark theme (its terminal background is dark).
    pub fn is_dark(&self) -> bool {
        self.background.l < 0.5
    }

    /// Background of a row or button under the mouse, on the sidebar or the tab bar.
    pub fn hover(&self) -> Hsla {
        with_alpha(self.chrome.surface, 0.6)
    }

    /// A fine line for cards and overlays: softer than the theme's border.
    pub fn hairline(&self) -> Hsla {
        with_alpha(self.chrome.border, 0.7)
    }

    /// Crisp opaque border for the floating terminal and sidebar cards and top-bar pills.
    pub fn card_border(&self) -> Hsla {
        if self.is_dark() {
            Hsla { l: (self.chrome.border.l + 0.04).min(0.45), a: 1.0, ..self.chrome.border }
        } else {
            Hsla { a: 1.0, ..self.chrome.border }
        }
    }

    /// Deep outer window frame behind the floating terminal and sidebar cards.
    pub fn frame(&self) -> Hsla {
        let l = if self.is_dark() {
            (self.chrome.sidebar.l * 0.72).max(0.02)
        } else {
            (self.chrome.sidebar.l - 0.04).max(0.0)
        };
        Hsla { l, ..self.chrome.sidebar }
    }

    /// Maps a lexical syntax token to the active theme's ANSI palette.
    pub fn token_color(&self, kind: TokenKind) -> Hsla {
        match kind {
            TokenKind::Plain => self.foreground,
            TokenKind::Keyword => self.ansi[5], // magenta / purple
            TokenKind::Type => self.ansi[6],    // cyan
            TokenKind::String => self.ansi[2],  // green
            TokenKind::Number => self.ansi[3],  // yellow / orange
            TokenKind::Comment => self.chrome.text_dim,
            TokenKind::Macro | TokenKind::Property => self.ansi[4], // blue
        }
    }

    pub fn resolve(&self, color: Color) -> Hsla {
        match color {
            Color::Spec(rgb) => from_rgb(rgb),
            Color::Indexed(index) => self.indexed(index),
            Color::Named(name) => self.named(name),
        }
    }

    /// Resolves a color index used by `OSC 4/10/11` queries.
    pub fn resolve_index(&self, index: usize) -> Hsla {
        match index {
            0..=255 => self.indexed(u8::try_from(index).unwrap_or(0)),
            257 => self.background,
            258 => self.cursor,
            _ => self.foreground, // 256 and the bright/dim foreground variants
        }
    }

    fn named(&self, name: NamedColor) -> Hsla {
        match name {
            NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::DimForeground => {
                self.foreground
            }
            NamedColor::Background => self.background,
            NamedColor::Cursor => self.cursor,
            other => {
                let index = other as usize;
                if index < 16 {
                    self.ansi[index]
                } else if (259..=266).contains(&index) {
                    let mut dim = self.ansi[index - 259];
                    dim.l *= 0.66;
                    dim
                } else {
                    self.foreground
                }
            }
        }
    }

    fn indexed(&self, index: u8) -> Hsla {
        self.indexed[usize::from(index)]
    }
}

/// The 16 theme colors, the 6x6x6 color cube and the 24 grays.
fn indexed_table(ansi: &[Hsla; 16]) -> [Hsla; 256] {
    let mut table = [Hsla::default(); 256];
    for (index, slot) in (0..=255_u8).zip(table.iter_mut()) {
        *slot = match index {
            0..=15 => ansi[usize::from(index)],
            16..=231 => {
                let n = index - 16;
                let level = |c: u8| if c == 0 { 0 } else { 55 + 40 * c };
                from_rgb(Rgb { r: level(n / 36), g: level((n / 6) % 6), b: level(n % 6) })
            }
            232..=255 => {
                let gray = 8 + 10 * (index - 232);
                from_rgb(Rgb { r: gray, g: gray, b: gray })
            }
        };
    }
    table
}

/// Resolves a color like [`Palette::resolve`], remembering the last truecolor conversion:
/// neighbouring cells usually share it.
pub fn resolve_cached(palette: &Palette, color: Color, last: &mut Option<(Rgb, Hsla)>) -> Hsla {
    match color {
        Color::Spec(rgb) => match *last {
            Some((seen, hsla)) if seen == rgb => hsla,
            _ => {
                let hsla = from_rgb(rgb);
                *last = Some((rgb, hsla));
                hsla
            }
        },
        other => palette.resolve(other),
    }
}

/// Vivid tone of a user-chosen color. Saturated and light enough to read on the dark chrome.
pub fn accent_color(accent: Accent) -> Hsla {
    let hue = match accent {
        Accent::Red => 0.0,
        Accent::Orange => 24.0,
        Accent::Amber => 43.0,
        Accent::Lime => 86.0,
        Accent::Green => 138.0,
        Accent::Teal => 170.0,
        Accent::Cyan => 192.0,
        Accent::Blue => 216.0,
        Accent::Violet => 266.0,
        Accent::Pink => 322.0,
    };
    hsla(hue / 360.0, 0.82, 0.60, 1.0)
}

/// Shadow of a menu, dialog or settings panel. Nothing else in the interface has one: the
/// shadow is painted only while such an overlay is open.
pub fn overlay_shadow(dark: bool) -> Vec<BoxShadow> {
    let (wide, close) = if dark { (0.45, 0.30) } else { (0.15, 0.08) };
    vec![
        BoxShadow::new(px(0.0), px(8.0), hsla(0.0, 0.0, 0.0, wide))
            .blur_radius(px(24.0))
            .spread_radius(px(-4.0)),
        BoxShadow::new(px(0.0), px(2.0), hsla(0.0, 0.0, 0.0, close)).blur_radius(px(6.0)),
    ]
}

/// A lighter shadow for tooltips.
pub fn tooltip_shadow(dark: bool) -> Vec<BoxShadow> {
    let alpha = if dark { 0.30 } else { 0.10 };
    vec![BoxShadow::new(px(0.0), px(2.0), hsla(0.0, 0.0, 0.0, alpha)).blur_radius(px(6.0))]
}

/// The same color at a given opacity, for tinted backgrounds.
pub fn with_alpha(color: Hsla, alpha: f32) -> Hsla {
    Hsla { a: alpha, ..color }
}

pub fn from_rgb(color: Rgb) -> Hsla {
    hex((u32::from(color.r) << 16) | (u32::from(color.g) << 8) | u32::from(color.b))
}

/// Converts back for `OSC` color replies.
pub fn to_rgb(color: Hsla) -> Rgb {
    let rgba = Rgba::from(color);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgb { r: channel(rgba.r), g: channel(rgba.g), b: channel(rgba.b) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_steps_out_from_sidebar_in_dark_and_light_themes() {
        let themes = mer_config::builtin_themes();
        let mocha = Palette::from_theme(mer_config::find_theme(&themes, "mocha"));
        assert!(mocha.frame().l < mocha.chrome.sidebar.l);
        assert!((0.07..=0.10).contains(&mocha.frame().l));
        assert!((mocha.card_border().a - 1.0).abs() < f32::EPSILON);
        assert!(mocha.card_border().l > mocha.frame().l);

        let latte = Palette::from_theme(mer_config::find_theme(&themes, "latte"));
        assert!(latte.frame().l < latte.chrome.sidebar.l);
        assert_ne!(latte.frame(), latte.background);
        assert!((latte.card_border().a - 1.0).abs() < f32::EPSILON);
        assert_ne!(latte.card_border(), latte.frame());
    }
}

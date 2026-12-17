//! Official Material Icon Theme SVGs (~22 KB total, MIT license —
//! `material-extensions/vscode-material-icon-theme`) rendered in full color via GPUI's native
//! `ImageFormat::Svg`, plus monochrome UI chrome icons (chevrons and toolbar glyphs).
//!
//! Each icon is cached once in a `OnceLock<Arc<Image>>`, so rendering rows allocates nothing.

use std::sync::{Arc, OnceLock};

use gpui::{
    AnyElement, Hsla, Image, ImageFormat, IntoElement, ObjectFit, Pixels, Styled, StyledImage, img,
    svg,
};
use mer_git::Language;

use crate::theme::{Palette, with_alpha};

// --- Monochrome UI chrome icons (tinted by active theme) ---

const CHEVRON_RIGHT_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor"><path d="M6.22 3.22a.75.75 0 0 1 1.06 0l4.25 4.25a.75.75 0 0 1 0 1.06l-4.25 4.25a.75.75 0 0 1-1.06-1.06L9.94 8 6.22 4.28a.75.75 0 0 1 0-1.06Z"/></svg>"#;
const CHEVRON_DOWN_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor"><path d="M12.78 6.22a.75.75 0 0 1 0 1.06l-4.25 4.25a.75.75 0 0 1-1.06 0L3.22 7.28a.75.75 0 0 1 1.06-1.06L8 9.94l3.72-3.72a.75.75 0 0 1 1.06 0Z"/></svg>"#;
const FOLDER_CLOSED_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor"><path d="M1.75 2.5A1.75 1.75 0 0 0 0 4.25v8.5C0 13.716.784 14.5 1.75 14.5h12.5A1.75 1.75 0 0 0 16 12.75v-6.5A1.75 1.75 0 0 0 14.25 4.5H8.06a.25.25 0 0 1-.177-.073L6.604 3.146A2.25 2.25 0 0 0 5.013 2.5H1.75Z"/></svg>"#;
const FOLDER_OPEN_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor"><path d="M1.75 2.5A1.75 1.75 0 0 0 0 4.25v8.5c0 .966.784 1.75 1.75 1.75h11.6a1.75 1.75 0 0 0 1.69-1.29l1.15-4.25A1.5 1.5 0 0 0 14.74 7H3.4a1.5 1.5 0 0 0-1.45 1.11L1.25 10.7V4.25a.25.25 0 0 1 .25-.25h3.51c.2 0 .39.08.53.22l1.28 1.28c.33.33.77.5 1.24.5h5.19a.75.75 0 0 0 0-1.5H8.06a.25.25 0 0 1-.18-.07L6.6 3.15A2.25 2.25 0 0 0 5.01 2.5H1.75Z"/></svg>"#;
const SEARCH_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor"><path fill-rule="evenodd" d="M6.75 2a4.75 4.75 0 1 0 2.99 8.45l3.4 3.4a.75.75 0 1 0 1.06-1.06l-3.4-3.4A4.75 4.75 0 0 0 6.75 2ZM3.5 6.75a3.25 3.25 0 1 1 6.5 0 3.25 3.25 0 0 1-6.5 0Z"/></svg>"#;
const COLLAPSE_ALL_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor"><path d="M3.72 3.22a.75.75 0 0 1 1.06 0L8 6.44l3.22-3.22a.75.75 0 1 1 1.06 1.06L8.53 8.03a.75.75 0 0 1-1.06 0L3.72 4.28a.75.75 0 0 1 0-1.06Zm0 9.56a.75.75 0 0 0 1.06 0L8 9.56l3.22 3.22a.75.75 0 1 0 1.06-1.06L8.53 7.97a.75.75 0 0 0-1.06 0l-3.75 3.75a.75.75 0 0 0 0 1.06Z"/></svg>"#;
const EYE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor"><path fill-rule="evenodd" d="M8 3C4.4 3 1.56 5.38.66 7.64a1 1 0 0 0 0 .72C1.56 10.62 4.4 13 8 13s6.44-2.38 7.34-4.64a1 1 0 0 0 0-.72C14.44 5.38 11.6 3 8 3Zm0 7.75a2.75 2.75 0 1 0 0-5.5 2.75 2.75 0 0 0 0 5.5Zm0-1.5a1.25 1.25 0 1 1 0-2.5 1.25 1.25 0 0 1 0 2.5Z"/></svg>"#;
const EYE_OFF_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor"><path d="M2.28 1.22a.75.75 0 0 0-1.06 1.06l1.74 1.74A8.9 8.9 0 0 0 .66 7.64a1 1 0 0 0 0 .72C1.56 10.62 4.4 13 8 13c1.38 0 2.66-.35 3.78-.93l1.94 1.94a.75.75 0 1 0 1.06-1.06L2.28 1.22ZM8 10.75a2.75 2.75 0 0 1-2.6-3.64l1.17 1.17a1.25 1.25 0 0 0 1.15 1.15l1.17 1.17c-.28.1-.58.15-.89.15Zm6.09-.62c.56-.58 1-1.2 1.25-1.77a1 1 0 0 0 0-.72C14.44 5.38 11.6 3 8 3c-.86 0-1.69.14-2.46.38l1.24 1.24A2.75 2.75 0 0 1 10.75 8c0 .31-.05.61-.15.89l3.49 1.24Z"/></svg>"#;

// --- Official Material Icon Theme SVGs (cached in OnceLock) ---

macro_rules! material_icon {
    ($fn_name:ident, $file:literal) => {
        fn $fn_name() -> Arc<Image> {
            static BYTES: &[u8] = include_bytes!(concat!("../assets/file-icons/", $file));
            static SLOT: OnceLock<Arc<Image>> = OnceLock::new();
            Arc::clone(
                SLOT.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Svg, BYTES.to_vec()))),
            )
        }
    };
}

// Role folders
material_icon!(folder_src, "folder-src.svg");
material_icon!(folder_docs, "folder-docs.svg");
material_icon!(folder_images, "folder-images.svg");
material_icon!(folder_target, "folder-target.svg");
material_icon!(folder_node, "folder-node.svg");
material_icon!(folder_github, "folder-github.svg");
material_icon!(folder_config, "folder-config.svg");
material_icon!(folder_test, "folder-test.svg");
material_icon!(folder_core, "folder-core.svg");

// File types
material_icon!(icon_rust, "rust.svg");
material_icon!(icon_ts, "typescript.svg");
material_icon!(icon_tsx, "react_ts.svg");
material_icon!(icon_js, "javascript.svg");
material_icon!(icon_jsx, "react.svg");
material_icon!(icon_python, "python.svg");
material_icon!(icon_go, "go.svg");
material_icon!(icon_json, "json.svg");
material_icon!(icon_toml, "toml.svg");
material_icon!(icon_yaml, "yaml.svg");
material_icon!(icon_markdown, "markdown.svg");
material_icon!(icon_readme, "readme.svg");
material_icon!(icon_changelog, "changelog.svg");
material_icon!(icon_shell, "console.svg");
material_icon!(icon_html, "html.svg");
material_icon!(icon_css, "css.svg");
material_icon!(icon_sass, "sass.svg");
material_icon!(icon_sql, "database.svg");
material_icon!(icon_git, "git.svg");
material_icon!(icon_docker, "docker.svg");
material_icon!(icon_lock, "lock.svg");
material_icon!(icon_image, "image.svg");
material_icon!(icon_svg, "svg.svg");
material_icon!(icon_license, "certificate.svg");
material_icon!(icon_c, "c.svg");
material_icon!(icon_cpp, "cpp.svg");
material_icon!(icon_java, "java.svg");
material_icon!(icon_settings, "settings.svg");
material_icon!(icon_document, "document.svg");

fn render_material(image: Arc<Image>, size: Pixels) -> AnyElement {
    img(image).size(size).flex_none().object_fit(ObjectFit::Contain).into_any_element()
}

/// Renders a crisp chevron (`▸` / `▾`) for directory expand/collapse.
pub(crate) fn render_chevron(expanded: bool, size: Pixels, color: Hsla) -> AnyElement {
    let data = if expanded { CHEVRON_DOWN_SVG } else { CHEVRON_RIGHT_SVG };
    svg().data(data).size(size).flex_none().text_color(color).into_any_element()
}

/// Renders the magnifying glass toolbar icon.
pub(crate) fn render_search(size: Pixels, color: Hsla) -> AnyElement {
    svg().data(SEARCH_SVG).size(size).flex_none().text_color(color).into_any_element()
}

/// Renders the collapse-all-folders toolbar icon.
pub(crate) fn render_collapse_all(size: Pixels, color: Hsla) -> AnyElement {
    svg().data(COLLAPSE_ALL_SVG).size(size).flex_none().text_color(color).into_any_element()
}

/// Renders the eye / eye-off dotfiles toggle icon.
pub(crate) fn render_eye(visible: bool, size: Pixels, color: Hsla) -> AnyElement {
    let data = if visible { EYE_SVG } else { EYE_OFF_SVG };
    svg().data(data).size(size).flex_none().text_color(color).into_any_element()
}

/// Renders a Material role folder icon for recognized folders (`src`, `docs`, `assets`, `target`,
/// `.github`, etc.) or a clean theme-tinted closed/open folder for generic directories.
pub(crate) fn render_folder(
    name: &str,
    expanded: bool,
    size: Pixels,
    palette: &Palette,
) -> AnyElement {
    let lower = name.to_ascii_lowercase();
    let role_icon = match lower.as_str() {
        "src" | "crates" | "packages" => Some(folder_src()),
        "docs" | "doc" => Some(folder_docs()),
        "assets" | "images" | "img" | "icons" | "media" => Some(folder_images()),
        "target" | "dist" | "build" | "out" | ".next" => Some(folder_target()),
        "node_modules" => Some(folder_node()),
        ".github" => Some(folder_github()),
        "config" | ".config" | "xtask" => Some(folder_config()),
        "test" | "tests" | "__tests__" | "spec" => Some(folder_test()),
        "core" | "vendor" => Some(folder_core()),
        _ => None,
    };
    if let Some(image) = role_icon {
        return render_material(image, size);
    }

    let data = if expanded { FOLDER_OPEN_SVG } else { FOLDER_CLOSED_SVG };
    let color = if is_muted_folder(name) {
        with_alpha(palette.chrome.text_dim, 0.65)
    } else {
        with_alpha(palette.ansi[4], 0.82)
    };
    svg().data(data).size(size).flex_none().text_color(color).into_any_element()
}

/// Build / dependency folders that are visually de-emphasized in the tree.
pub(crate) fn is_muted_folder(name: &str) -> bool {
    matches!(name, "target" | "node_modules" | "dist" | "build" | ".next" | "vendor")
}

/// Lockfiles or generated files that are visually de-emphasized in the tree.
pub(crate) fn is_muted_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.rsplit_once('.').is_some_and(|(_, ext)| ext == "lock")
        || matches!(lower.as_str(), "package-lock.json" | "pnpm-lock.yaml" | "yarn.lock")
}

/// Renders a full-color Material Icon Theme file icon (`O(1)`, cached `Arc<Image>`).
pub(crate) fn render_file(path: &str, size: Pixels, _palette: &Palette) -> AnyElement {
    let name = path.rsplit('/').next().unwrap_or(path);
    let lower = name.to_ascii_lowercase();
    let ext = lower.rsplit_once('.').map(|(_, ext)| ext);

    let image = if is_muted_file(name) {
        icon_lock()
    } else if lower == "readme.md" || lower == "readme" {
        icon_readme()
    } else if lower == "changelog.md" || lower == "changelog" {
        icon_changelog()
    } else if lower == "license" || lower.starts_with("license.") || lower.starts_with("license-") {
        icon_license()
    } else if lower == "dockerfile"
        || lower.starts_with("dockerfile.")
        || lower == "docker-compose.yml"
        || lower == "docker-compose.yaml"
        || lower == "compose.yml"
        || lower == "compose.yaml"
    {
        icon_docker()
    } else if matches!(lower.as_str(), ".gitignore" | ".gitattributes" | ".gitmodules" | ".gitkeep")
    {
        icon_git()
    } else if lower == ".env"
        || lower.starts_with(".env.")
        || matches!(lower.as_str(), ".editorconfig" | ".prettierrc" | ".eslintrc")
    {
        icon_settings()
    } else {
        match ext {
            Some("svg") => icon_svg(),
            Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "ico" | "bmp" | "avif") => icon_image(),
            Some("tsx") => icon_tsx(),
            Some("jsx") => icon_jsx(),
            Some("scss" | "sass") => icon_sass(),
            Some("c" | "h") => icon_c(),
            Some("cpp" | "cc" | "cxx" | "hpp" | "hh") => icon_cpp(),
            Some("java") => icon_java(),
            _ => match Language::from_path(path) {
                Language::Rust => icon_rust(),
                Language::TypeScript => icon_ts(),
                Language::JavaScript => icon_js(),
                Language::Python => icon_python(),
                Language::Go => icon_go(),
                Language::Toml => icon_toml(),
                Language::Yaml => icon_yaml(),
                Language::Json => icon_json(),
                Language::Html => icon_html(),
                Language::Css => icon_css(),
                Language::Markdown => icon_markdown(),
                Language::Shell => icon_shell(),
                Language::Sql => icon_sql(),
                Language::CStyle => icon_c(),
                Language::Plain => icon_document(),
            },
        }
    };

    render_material(image, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_material_icons_are_valid_svgs() {
        for image in [
            folder_src(),
            folder_docs(),
            folder_images(),
            folder_target(),
            icon_rust(),
            icon_ts(),
            icon_js(),
            icon_python(),
            icon_go(),
            icon_toml(),
            icon_json(),
            icon_markdown(),
            icon_lock(),
            icon_image(),
            icon_svg(),
            icon_document(),
        ] {
            let text = std::str::from_utf8(image.bytes()).expect("valid utf8 svg");
            assert!(text.trim_start().starts_with("<svg"));
            assert!(text.contains("width=\"32\""));
        }
    }
}

//! Wayland client-side window frame, resize border, and window controls.
//!
//! Keeps `mer`'s outer shadow, rounded corners, and `min`/`max`/`close` buttons native to the
//! active palette instead of letting KDE draw a separate titlebar above the workspace.

use gpui::{
    AnyElement, Bounds, BoxShadow, ClickEvent, Context, Corners, CursorStyle, Decorations,
    HitboxBehavior, Hsla, InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels,
    Point, ResizeEdge, Size, StatefulInteractiveElement, Styled, Tiling, Window, WindowButton,
    WindowButtonLayout, WindowControlArea, canvas, div, hsla, point, prelude::FluentBuilder as _,
    px, size, svg,
};
use mer_core::Accent;

use super::WorkspaceView;
use crate::theme::{accent_color, with_alpha};
use crate::tooltip;

/// Shadow margin around an untiled CSD window, matching GPUI's `window_shadow` pattern.
pub(super) const CSD_SHADOW_SIZE: f32 = 10.0;
const CSD_ROUNDING: f32 = 12.0;
const CSD_BORDER: f32 = 1.0;

const MINIMIZE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor"><rect x="3" y="7.4" width="10" height="1.2" rx="0.6"/></svg>"#;
const MAXIMIZE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor"><path fill-rule="evenodd" d="M4.2 3h7.6C12.46 3 13 3.54 13 4.2v7.6c0 .66-.54 1.2-1.2 1.2H4.2C3.54 13 3 12.46 3 11.8V4.2C3 3.54 3.54 3 4.2 3Zm0 1.2v7.6h7.6V4.2H4.2Z"/></svg>"#;
const RESTORE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor"><path fill-rule="evenodd" d="M5.7 3h6.1c.66 0 1.2.54 1.2 1.2v6.1h-1.2V4.2H5.7V3Zm-1.5 2.4h6.1c.66 0 1.2.54 1.2 1.2v6.1c0 .66-.54 1.2-1.2 1.2H4.2c-.66 0-1.2-.54-1.2-1.2V6.6c0-.66.54-1.2 1.2-1.2Zm0 1.2v6.1h6.1V6.6H4.2Z"/></svg>"#;
const CLOSE_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor"><path d="M4.22 3.37a.6.6 0 0 0-.85.85L7.15 8l-3.78 3.78a.6.6 0 1 0 .85.85L8 8.85l3.78 3.78a.6.6 0 1 0 .85-.85L8.85 8l3.78-3.78a.6.6 0 1 0-.85-.85L8 7.15 4.22 3.37Z"/></svg>"#;

/// Horizontal `(left, right)` inset taken by the client-side shadow around the window shell.
pub(super) fn inset_x(decorations: Decorations) -> (f32, f32) {
    match decorations {
        Decorations::Server => (0.0, 0.0),
        Decorations::Client { tiling } => (
            if tiling.left { 0.0 } else { CSD_SHADOW_SIZE },
            if tiling.right { 0.0 } else { CSD_SHADOW_SIZE },
        ),
    }
}

/// Which outer edge or corner `pos` hits inside the CSD resize margin, ignoring tiled edges.
pub(super) fn resize_edge(
    pos: Point<Pixels>,
    inset: Pixels,
    window_size: Size<Pixels>,
    tiling: Tiling,
) -> Option<ResizeEdge> {
    let bounds = Bounds::new(Point::default(), window_size).inset(inset * 1.5);
    if bounds.contains(&pos) {
        return None;
    }

    let corner_size = size(inset * 1.5, inset * 1.5);
    let top_left = Bounds::new(point(px(0.0), px(0.0)), corner_size);
    if !tiling.top && !tiling.left && top_left.contains(&pos) {
        return Some(ResizeEdge::TopLeft);
    }
    let top_right = Bounds::new(point(window_size.width - corner_size.width, px(0.0)), corner_size);
    if !tiling.top && !tiling.right && top_right.contains(&pos) {
        return Some(ResizeEdge::TopRight);
    }
    let bottom_left =
        Bounds::new(point(px(0.0), window_size.height - corner_size.height), corner_size);
    if !tiling.bottom && !tiling.left && bottom_left.contains(&pos) {
        return Some(ResizeEdge::BottomLeft);
    }
    let bottom_right = Bounds::new(
        point(window_size.width - corner_size.width, window_size.height - corner_size.height),
        corner_size,
    );
    if !tiling.bottom && !tiling.right && bottom_right.contains(&pos) {
        return Some(ResizeEdge::BottomRight);
    }

    if !tiling.top && pos.y < inset {
        Some(ResizeEdge::Top)
    } else if !tiling.bottom && pos.y > window_size.height - inset {
        Some(ResizeEdge::Bottom)
    } else if !tiling.left && pos.x < inset {
        Some(ResizeEdge::Left)
    } else if !tiling.right && pos.x > window_size.width - inset {
        Some(ResizeEdge::Right)
    } else {
        None
    }
}

/// Wraps `content` in the client-side rounded shell, resize hitboxes, and outer shadow.
#[allow(clippy::too_many_lines)] // GPUI window backdrop + shell builder
pub(super) fn wrap_window_frame(
    content: AnyElement,
    border_color: Hsla,
    dark: bool,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> AnyElement {
    let decorations = window.window_decorations();
    let is_resizable = window.is_resizable();
    let shadow_inset = px(CSD_SHADOW_SIZE);
    let border_size = px(CSD_BORDER);

    let tiling = match decorations {
        Decorations::Server => Tiling::default(),
        Decorations::Client { tiling } => tiling,
    };
    let corner = |untiled: bool| if untiled { px(CSD_ROUNDING) } else { px(0.0) };
    let corner_radii = Corners {
        top_left: corner(!tiling.top && !tiling.left),
        top_right: corner(!tiling.top && !tiling.right),
        bottom_left: corner(!tiling.bottom && !tiling.left),
        bottom_right: corner(!tiling.bottom && !tiling.right),
    };

    match decorations {
        Decorations::Client { .. } => {
            window.set_client_inset(shadow_inset);
            window.set_client_corner_radii(corner_radii);
        }
        Decorations::Server => {
            window.set_client_inset(px(0.0));
            window.set_client_corner_radii(Corners::default());
        }
    }

    let shadow_alpha = if dark { 0.45 } else { 0.18 };
    let shell = div()
        .cursor(CursorStyle::Arrow)
        .size_full()
        .overflow_hidden()
        .map(|el| match decorations {
            Decorations::Server => el,
            Decorations::Client { tiling } => el
                .rounded_tl(corner_radii.top_left)
                .rounded_tr(corner_radii.top_right)
                .rounded_bl(corner_radii.bottom_left)
                .rounded_br(corner_radii.bottom_right)
                .border_color(border_color)
                .when(!tiling.top, |el| el.border_t(border_size))
                .when(!tiling.bottom, |el| el.border_b(border_size))
                .when(!tiling.left, |el| el.border_l(border_size))
                .when(!tiling.right, |el| el.border_r(border_size))
                .when(!tiling.is_tiled(), |el| {
                    el.shadow(vec![
                        BoxShadow::new(px(0.0), px(0.0), hsla(0.0, 0.0, 0.0, shadow_alpha))
                            .blur_radius(px(CSD_SHADOW_SIZE * 0.6)),
                    ])
                }),
        })
        .on_mouse_move(cx.listener(|this, _event, _window, cx| {
            if this.csd_resize_edge.take().is_some() {
                cx.notify();
            }
            cx.stop_propagation();
        }))
        .child(content);

    div()
        .id("window-backdrop")
        .size_full()
        .bg(gpui::transparent_black())
        .map(|el| match decorations {
            Decorations::Server => el,
            Decorations::Client { tiling } => el
                .when(!tiling.top, |el| el.pt(shadow_inset))
                .when(!tiling.bottom, |el| el.pb(shadow_inset))
                .when(!tiling.left, |el| el.pl(shadow_inset))
                .when(!tiling.right, |el| el.pr(shadow_inset))
                .when(is_resizable, |el| {
                    el.on_mouse_move(cx.listener(
                        move |this, event: &gpui::MouseMoveEvent, window, cx| {
                            let size = window.window_bounds().get_bounds().size;
                            let edge = resize_edge(event.position, shadow_inset, size, tiling);
                            if edge != this.csd_resize_edge {
                                this.csd_resize_edge = edge;
                                cx.notify();
                            }
                        },
                    ))
                    .on_mouse_down(
                        MouseButton::Left,
                        move |event, window, _cx| {
                            let size = window.window_bounds().get_bounds().size;
                            if let Some(edge) =
                                resize_edge(event.position, shadow_inset, size, tiling)
                            {
                                window.start_window_resize(edge);
                            }
                        },
                    )
                }),
        })
        .child(shell)
        .map(|el| match decorations {
            Decorations::Client { tiling } if is_resizable => el.child(
                canvas(
                    |_bounds, window, _cx| {
                        window.insert_hitbox(
                            Bounds::new(
                                point(px(0.0), px(0.0)),
                                window.window_bounds().get_bounds().size,
                            ),
                            HitboxBehavior::Normal,
                        )
                    },
                    move |_bounds, hitbox, window, _cx| {
                        let mouse = window.mouse_position();
                        let size = window.window_bounds().get_bounds().size;
                        let Some(edge) = resize_edge(mouse, shadow_inset, size, tiling) else {
                            return;
                        };
                        let cursor = match edge {
                            ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
                            ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
                            ResizeEdge::TopLeft | ResizeEdge::BottomRight => {
                                CursorStyle::ResizeUpLeftDownRight
                            }
                            ResizeEdge::TopRight | ResizeEdge::BottomLeft => {
                                CursorStyle::ResizeUpRightDownLeft
                            }
                        };
                        window.set_cursor_style(cursor, &hitbox);
                    },
                )
                .size_full()
                .absolute(),
            ),
            _ => el,
        })
        .into_any_element()
}

/// Cross-platform fallback button layout (Minimize, Maximize, Close on the right).
fn default_button_layout() -> WindowButtonLayout {
    WindowButtonLayout {
        left: [None, None, None],
        right: [
            Some(WindowButton::Minimize),
            Some(WindowButton::Maximize),
            Some(WindowButton::Close),
        ],
    }
}

/// Returns `(left_controls, right_controls)` following the desktop's button layout.
pub(super) fn render_window_controls(
    view: &WorkspaceView,
    window: &Window,
    cx: &mut Context<WorkspaceView>,
) -> (Vec<AnyElement>, Vec<AnyElement>) {
    // On Windows, `TitlebarOptions::appears_transparent` hides the native title bar while
    // `window_decorations()` reports `Decorations::Server`, so we still render the buttons.
    if matches!(window.window_decorations(), Decorations::Server) && !cfg!(target_os = "windows") {
        return (Vec::new(), Vec::new());
    }
    let layout = cx.button_layout().unwrap_or_else(default_button_layout);
    let maximized = window.is_maximized();
    let mut render_side = |buttons: &[Option<WindowButton>]| {
        buttons
            .iter()
            .flatten()
            .map(|button| render_control_button(view, *button, maximized, cx))
            .collect::<Vec<_>>()
    };
    (render_side(&layout.left), render_side(&layout.right))
}

fn render_control_button(
    view: &WorkspaceView,
    button: WindowButton,
    maximized: bool,
    cx: &mut Context<WorkspaceView>,
) -> AnyElement {
    let palette = &view.palette;
    let text = palette.chrome.text;
    let hover = palette.hover();
    let danger = accent_color(Accent::Red);
    let icon_color = with_alpha(text, 0.72);
    let hover_icon = if button == WindowButton::Close { danger } else { text };
    let (id, title, icon) = match button {
        WindowButton::Minimize => ("win-minimize", "Minimize", MINIMIZE_SVG),
        WindowButton::Maximize if maximized => ("win-maximize", "Restore", RESTORE_SVG),
        WindowButton::Maximize => ("win-maximize", "Maximize", MAXIMIZE_SVG),
        WindowButton::Close => ("win-close", "Close", CLOSE_SVG),
    };
    let control_area = match button {
        WindowButton::Minimize => WindowControlArea::Min,
        WindowButton::Maximize => WindowControlArea::Max,
        WindowButton::Close => WindowControlArea::Close,
    };
    div()
        .id(id)
        .group(id)
        .window_control_area(control_area)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(view.ui_px(28.0))
        .rounded_lg()
        .cursor_pointer()
        .hover(move |el| {
            if button == WindowButton::Close {
                el.bg(with_alpha(danger, 0.18))
            } else {
                el.bg(hover)
            }
        })
        .tooltip(tooltip::tip(palette, title, Vec::<String>::new()))
        .tooltip_show_delay(tooltip::SHOW_DELAY)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |_this, _: &ClickEvent, window, _cx| match button {
            WindowButton::Minimize => window.minimize_window(),
            WindowButton::Maximize => window.zoom_window(),
            WindowButton::Close => window.remove_window(),
        }))
        .child(
            svg()
                .data(icon)
                .size(view.ui_px(13.0))
                .flex_none()
                .text_color(icon_color)
                .group_hover(id, move |el| el.text_color(hover_icon)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_edge_detects_all_eight_borders_and_ignores_interior() {
        let win = size(px(1000.0), px(700.0));
        let inset = px(10.0);
        let untiled = Tiling::default();

        assert_eq!(resize_edge(point(px(500.0), px(350.0)), inset, win, untiled), None);
        assert_eq!(
            resize_edge(point(px(3.0), px(3.0)), inset, win, untiled),
            Some(ResizeEdge::TopLeft)
        );
        assert_eq!(
            resize_edge(point(px(997.0), px(3.0)), inset, win, untiled),
            Some(ResizeEdge::TopRight)
        );
        assert_eq!(
            resize_edge(point(px(3.0), px(697.0)), inset, win, untiled),
            Some(ResizeEdge::BottomLeft)
        );
        assert_eq!(
            resize_edge(point(px(997.0), px(697.0)), inset, win, untiled),
            Some(ResizeEdge::BottomRight)
        );
        assert_eq!(
            resize_edge(point(px(500.0), px(4.0)), inset, win, untiled),
            Some(ResizeEdge::Top)
        );
        assert_eq!(
            resize_edge(point(px(500.0), px(696.0)), inset, win, untiled),
            Some(ResizeEdge::Bottom)
        );
        assert_eq!(
            resize_edge(point(px(4.0), px(350.0)), inset, win, untiled),
            Some(ResizeEdge::Left)
        );
        assert_eq!(
            resize_edge(point(px(996.0), px(350.0)), inset, win, untiled),
            Some(ResizeEdge::Right)
        );
    }

    #[test]
    fn resize_edge_ignores_tiled_edges() {
        let win = size(px(1000.0), px(700.0));
        let inset = px(10.0);
        let tiled = Tiling { top: true, left: true, bottom: false, right: false };

        assert_eq!(resize_edge(point(px(500.0), px(4.0)), inset, win, tiled), None);
        assert_eq!(resize_edge(point(px(4.0), px(350.0)), inset, win, tiled), None);
        assert_eq!(resize_edge(point(px(3.0), px(3.0)), inset, win, tiled), None);
        assert_eq!(
            resize_edge(point(px(996.0), px(350.0)), inset, win, tiled),
            Some(ResizeEdge::Right)
        );
    }
}

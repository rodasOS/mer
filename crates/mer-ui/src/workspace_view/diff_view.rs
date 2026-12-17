//! Virtualized Diff & File Preview card with Unified / Side-by-Side modes, intra-line word
//! emphasis, per-hunk stage/unstage/discard, responsive degradation, and `Palette::ansi` syntax
//! highlighting.

use std::ops::Range;

use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, Hsla, InteractiveElement, IntoElement,
    KeyDownEvent, ObjectFit, ParentElement, ScrollEvent, ScrollStrategy, SharedString,
    StatefulInteractiveElement, Styled, StyledImage, div, img, prelude::FluentBuilder as _, px,
    uniform_list,
};
use mer_git::{
    DiffScope, FileDiff, FilePreview, Language, LineKind, SideBySideCell, SideBySideRow,
    UnifiedRow, highlight_line,
};

use super::WorkspaceView;
use super::inspector::{DiffMode, DiffViewState, ImagePreviewState};
use crate::file_icons;
use crate::settings::{AppSettings, Zoom};
use crate::theme::{Palette, with_alpha};
use crate::tooltip;

/// Minimum width (in unscaled pixels) for the diff card to show Side-by-Side columns.
const SIDE_BY_SIDE_MIN_WIDTH: f32 = 680.0;
/// Minimum width (in unscaled pixels) of the main area to show Terminal + Diff side-by-side.
const SPLIT_MAIN_MIN_WIDTH: f32 = 860.0;

fn is_in_ranges(offset: usize, ranges: &[Range<usize>]) -> bool {
    ranges.iter().any(|r| offset >= r.start && offset < r.end)
}

/// Renders one line of code combining lexical syntax colors (`Palette::token_color`) with
/// optional intra-line changed-word background emphasis.
fn render_code_line(
    palette: &Palette,
    lang: Language,
    text: &str,
    emphasis: &[Range<usize>],
    emphasis_bg: Option<Hsla>,
) -> AnyElement {
    if text.is_empty() {
        return div().child(" ").into_any_element();
    }
    let spans = highlight_line(lang, text);
    let mut row = div().flex().flex_row().whitespace_nowrap();
    for span in spans {
        let fg = palette.token_color(span.kind);
        if emphasis.is_empty() || emphasis_bg.is_none() {
            row = row.child(div().text_color(fg).child(text[span.range].to_owned()));
            continue;
        }
        let em_bg = emphasis_bg.unwrap();
        // Split this syntax span at any intra-line emphasis boundaries.
        let mut boundaries = vec![span.range.start, span.range.end];
        for em in emphasis {
            if em.start > span.range.start && em.start < span.range.end {
                boundaries.push(em.start);
            }
            if em.end > span.range.start && em.end < span.range.end {
                boundaries.push(em.end);
            }
        }
        boundaries.sort_unstable();
        boundaries.dedup();
        for pair in boundaries.windows(2) {
            let sub = pair[0]..pair[1];
            if sub.is_empty() {
                continue;
            }
            let highlighted = is_in_ranges(sub.start, emphasis);
            row = row.child(
                div()
                    .text_color(fg)
                    .when(highlighted, |seg| seg.bg(em_bg).rounded_sm())
                    .child(text[sub].to_owned()),
            );
        }
    }
    row.into_any_element()
}

fn line_colors(
    palette: &Palette,
    kind: LineKind,
) -> (Option<Hsla>, Option<Hsla>, &'static str, Hsla) {
    match kind {
        LineKind::Context => (None, None, " ", palette.chrome.text_dim),
        LineKind::Added => (
            Some(with_alpha(palette.ansi[2], 0.14)),
            Some(with_alpha(palette.ansi[2], 0.32)),
            "+",
            palette.ansi[2],
        ),
        LineKind::Removed => (
            Some(with_alpha(palette.ansi[1], 0.14)),
            Some(with_alpha(palette.ansi[1], 0.32)),
            "-",
            palette.ansi[1],
        ),
    }
}

fn format_line_no(n: Option<u32>) -> String {
    n.map_or_else(String::new, |v| v.to_string())
}

impl WorkspaceView {
    /// Available width (in scaled pixels) for the main workspace area (excluding sidebar if shown).
    fn main_area_width(&self) -> f32 {
        let sidebar = if self.sidebar_collapsed { 0.0 } else { self.sidebar_width * self.ui_scale };
        (self.window_width - sidebar).max(0.0)
    }

    /// Whether the diff card should take over the entire main area (either because the user
    /// clicked Expand or because the window is too narrow for Terminal + Diff side-by-side).
    pub(super) fn diff_is_expanded(&self) -> bool {
        let Some(open) = self.inspector.diff.as_ref() else {
            return false;
        };
        open.expanded || self.main_area_width() < SPLIT_MAIN_MIN_WIDTH * self.ui_scale
    }

    fn effective_diff_mode(&self, open: &DiffViewState) -> DiffMode {
        if open.scope.is_none() {
            return DiffMode::Unified;
        }
        let main_w = self.main_area_width();
        let diff_w = if self.diff_is_expanded() { main_w } else { main_w * 0.54 };
        if diff_w < SIDE_BY_SIDE_MIN_WIDTH * self.ui_scale { DiffMode::Unified } else { open.mode }
    }

    /// Code font size and derived row/gutter metrics for diffs and file previews,
    /// combining `ui_scale` with session `AppSettings::zoom`.
    fn diff_code_metrics(
        &self,
        cx: &Context<Self>,
    ) -> (f32, gpui::Pixels, gpui::Pixels, gpui::Pixels, gpui::Pixels) {
        let zoom = cx.global::<AppSettings>().zoom;
        let text_sz_f = (12.0 * self.ui_scale + zoom).clamp(8.0, 36.0);
        let row_h = px((text_sz_f * 1.68).round().max(16.0));
        let line_no_w = px((text_sz_f * 3.3).round());
        let gutter_w = px((text_sz_f * 1.2).round());
        (text_sz_f, px(text_sz_f), row_h, line_no_w, gutter_w)
    }

    /// Maximum horizontal pan offset (in pixels) for the currently open diff or file preview.
    fn max_diff_scroll_x(&self, open: &DiffViewState, cx: &Context<Self>) -> f32 {
        let max_chars = if let Some(diff) = open.diff.as_ref() {
            diff.hunks
                .iter()
                .flat_map(|h| h.lines.iter())
                .map(|l| l.text.chars().count())
                .max()
                .unwrap_or(0)
        } else if let Some(FilePreview::Text { lines, .. }) = open.preview.as_ref() {
            lines.iter().map(|l| l.chars().count()).max().unwrap_or(0)
        } else {
            0
        };
        if max_chars == 0 {
            return 0.0;
        }
        let (text_sz_f, _, _, line_no_w, gutter_w) = self.diff_code_metrics(cx);
        #[allow(clippy::cast_precision_loss)]
        let content_w = (max_chars as f32) * (text_sz_f * 0.64) + 32.0;
        let main_w = self.main_area_width();
        let card_w = if self.diff_is_expanded() { main_w } else { main_w * 0.54 };
        let mode = self.effective_diff_mode(open);
        let viewport_w = match (open.scope.is_some(), mode) {
            (true, DiffMode::SideBySide) => {
                (card_w * 0.5 - f32::from(line_no_w) - f32::from(gutter_w)).max(80.0)
            }
            (true, DiffMode::Unified) => {
                (card_w - 2.0 * f32::from(line_no_w) - f32::from(gutter_w)).max(120.0)
            }
            (false, _) => (card_w - f32::from(line_no_w) * 1.15).max(120.0),
        };
        (content_w - viewport_w).max(0.0)
    }

    fn pan_diff_x(&mut self, delta_px: f32, cx: &mut Context<Self>) {
        let Some(max_x) = self.inspector.diff.as_ref().map(|open| self.max_diff_scroll_x(open, cx))
        else {
            return;
        };
        if let Some(open) = self.inspector.diff.as_mut() {
            let next = (open.scroll_x + delta_px).clamp(0.0, max_x);
            if (next - open.scroll_x).abs() > 0.01 {
                open.scroll_x = next;
                cx.notify();
            }
        }
    }

    fn on_diff_scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let (_, _, row_h, _, _) = self.diff_code_metrics(cx);
        let delta = event.delta.pixel_delta(row_h);
        if event.modifiers.control {
            let dy = f32::from(delta.y);
            if dy > 0.0 {
                self.zoom(Zoom::In, cx);
                cx.stop_propagation();
            } else if dy < 0.0 {
                self.zoom(Zoom::Out, cx);
                cx.stop_propagation();
            }
            return;
        }
        let dx = if event.modifiers.shift { f32::from(delta.y) } else { f32::from(delta.x) };
        if dx.abs() > 0.01 {
            self.pan_diff_x(-dx, cx);
            cx.stop_propagation();
        }
    }

    fn on_diff_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        if mods.control || mods.alt || mods.platform {
            return;
        }
        match key {
            "escape" => {
                self.close_diff(cx);
                cx.stop_propagation();
            }
            "u" => {
                if let Some(open) = self.inspector.diff.as_mut()
                    && open.scope.is_some()
                {
                    open.mode = match open.mode {
                        DiffMode::Unified => DiffMode::SideBySide,
                        DiffMode::SideBySide => DiffMode::Unified,
                    };
                    open.scroll_x = 0.0;
                    cx.notify();
                }
                cx.stop_propagation();
            }
            "e" => {
                self.toggle_diff_expand(cx);
                cx.stop_propagation();
            }
            "]" => {
                self.jump_hunk(true);
                cx.stop_propagation();
            }
            "[" => {
                self.jump_hunk(false);
                cx.stop_propagation();
            }
            "left" | "h" => {
                self.pan_diff_x(-64.0, cx);
                cx.stop_propagation();
            }
            "right" | "l" => {
                self.pan_diff_x(64.0, cx);
                cx.stop_propagation();
            }
            "home" | "0" => {
                if let Some(open) = self.inspector.diff.as_mut()
                    && open.scroll_x > 0.0
                {
                    open.scroll_x = 0.0;
                    cx.notify();
                }
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn jump_hunk(&self, forward: bool) {
        let Some(open) = self.inspector.diff.as_ref() else { return };
        let Some(diff) = open.diff.as_ref() else { return };
        let mode = self.effective_diff_mode(open);
        let hunk_rows: Vec<usize> = match mode {
            DiffMode::Unified => diff
                .to_unified_rows()
                .iter()
                .enumerate()
                .filter_map(|(i, r)| matches!(r, UnifiedRow::HunkHeader { .. }).then_some(i))
                .collect(),
            DiffMode::SideBySide => diff
                .to_side_by_side_rows()
                .iter()
                .enumerate()
                .filter_map(|(i, r)| matches!(r, SideBySideRow::HunkHeader { .. }).then_some(i))
                .collect(),
        };
        if hunk_rows.is_empty() {
            return;
        }
        let target = if forward { *hunk_rows.last().unwrap_or(&0) } else { hunk_rows[0] };
        open.scroll.scroll_to_item(target, ScrollStrategy::Top);
    }

    /// Renders the docked Diff or File Preview card, or `None` when closed.
    #[allow(clippy::too_many_lines)] // GPUI card layout + header + virtualized list
    pub(super) fn render_diff_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.inspector.diff.as_ref()?;
        let palette = &self.palette;
        let chrome = &palette.chrome;
        let (text, dim, hover, card_border) =
            (chrome.text, chrome.text_dim, palette.hover(), palette.card_border());
        let code_font: SharedString =
            cx.global::<AppSettings>().config.appearance.font_family.clone().into();
        let expanded = self.diff_is_expanded();
        let mode = self.effective_diff_mode(open);
        let lang = Language::from_path(&open.path);

        let scope_badge = open.scope.map(|scope| {
            let color = match scope {
                DiffScope::Staged => palette.ansi[2],
                DiffScope::Worktree => palette.ansi[3],
                DiffScope::Untracked => palette.ansi[6],
            };
            div()
                .flex_none()
                .px(self.ui_px(6.0))
                .py(px(1.0))
                .rounded_full()
                .bg(with_alpha(color, 0.16))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .child(scope.label())
        });

        let stats = open.diff.as_ref().map(|d| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .flex_none()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .child(div().text_color(palette.ansi[2]).child(format!("+{}", d.additions)))
                .child(div().text_color(palette.ansi[1]).child(format!("-{}", d.deletions)))
        });

        let mode_toggle = open.scope.map(|_| {
            let active_bg = with_alpha(chrome.surface, 0.9);
            let pill = |id: &'static str, label: &'static str, target: DiffMode| {
                let is_on = mode == target;
                div()
                    .id(id)
                    .px(self.ui_px(7.0))
                    .py(px(2.0))
                    .rounded_md()
                    .text_xs()
                    .text_color(if is_on { text } else { dim })
                    .when(is_on, |el| el.bg(active_bg))
                    .cursor_pointer()
                    .hover(move |el| el.bg(hover).text_color(text))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        if let Some(d) = this.inspector.diff.as_mut() {
                            d.mode = target;
                            cx.notify();
                        }
                    }))
                    .child(label)
            };
            div()
                .flex()
                .flex_row()
                .flex_none()
                .p(px(2.0))
                .rounded_lg()
                .border_1()
                .border_color(card_border)
                .bg(palette.frame())
                .child(pill("diff-mode-unified", "Unified", DiffMode::Unified))
                .child(pill("diff-mode-split", "Side-by-Side", DiffMode::SideBySide))
        });

        let back_btn = expanded.then(|| {
            div()
                .id("diff-back-terminal")
                .flex_none()
                .px(self.ui_px(8.0))
                .py(px(3.0))
                .rounded_lg()
                .border_1()
                .border_color(card_border)
                .bg(palette.frame())
                .text_xs()
                .text_color(text)
                .cursor_pointer()
                .hover(move |b| b.bg(hover))
                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                    if let Some(d) = this.inspector.diff.as_mut() {
                        if d.expanded {
                            d.expanded = false;
                            cx.notify();
                        } else {
                            this.close_diff(cx);
                        }
                    }
                }))
                .child("← Terminal")
        });

        let expand_btn = div()
            .id("diff-expand-toggle")
            .flex_none()
            .px(self.ui_px(7.0))
            .py(px(3.0))
            .rounded_lg()
            .text_xs()
            .text_color(dim)
            .cursor_pointer()
            .hover(move |b| b.bg(hover).text_color(text))
            .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                this.toggle_diff_expand(cx);
            }))
            .child(if open.expanded { "⤡" } else { "⤢" });

        let close_btn = div()
            .id("diff-close")
            .flex_none()
            .px(self.ui_px(7.0))
            .py(px(3.0))
            .rounded_lg()
            .text_xs()
            .text_color(dim)
            .cursor_pointer()
            .hover(move |b| b.bg(hover).text_color(text))
            .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                this.close_diff(cx);
            }))
            .child("×");

        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_2()
            .px(self.ui_px(12.0))
            .py(self.ui_px(8.0))
            .border_b_1()
            .border_color(card_border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .overflow_hidden()
                    .children(back_btn)
                    .child(file_icons::render_file(&open.path, self.ui_px(14.0), palette))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(text)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(open.path.clone()),
                    )
                    .children(scope_badge)
                    .children(stats),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .flex_none()
                    .children(mode_toggle)
                    .child(expand_btn)
                    .child(close_btn),
            );

        let note_banner = open.note.as_ref().map(|note| {
            div()
                .px(self.ui_px(12.0))
                .py(self.ui_px(6.0))
                .bg(with_alpha(palette.ansi[1], 0.14))
                .text_xs()
                .text_color(palette.ansi[1])
                .child(note.clone())
        });

        let body = if open.scope.is_some() {
            match open.diff.as_ref() {
                None => div()
                    .flex_1()
                    .p_4()
                    .text_xs()
                    .text_color(dim)
                    .child("Loading diff…")
                    .into_any_element(),
                Some(diff) if diff.binary => div()
                    .flex_1()
                    .p_4()
                    .text_xs()
                    .text_color(dim)
                    .child("Binary file — diff preview unavailable.")
                    .into_any_element(),
                Some(diff) if diff.hunks.is_empty() => div()
                    .flex_1()
                    .p_4()
                    .text_xs()
                    .text_color(dim)
                    .child("No differences to show.")
                    .into_any_element(),
                Some(diff) => self.render_diff_body(diff, open, mode, lang, code_font, cx),
            }
        } else if let Some(image) = open.image.as_ref() {
            self.render_image_preview_body(image, &open.path, cx)
        } else {
            match open.preview.as_ref() {
                None => div()
                    .flex_1()
                    .p_4()
                    .text_xs()
                    .text_color(dim)
                    .child("Loading file…")
                    .into_any_element(),
                Some(FilePreview::Binary { size }) => div()
                    .flex_1()
                    .p_4()
                    .text_xs()
                    .text_color(dim)
                    .child(format!("Binary file ({} KB) — preview unavailable.", size / 1024))
                    .into_any_element(),
                Some(FilePreview::Error(err)) => div()
                    .flex_1()
                    .p_4()
                    .text_xs()
                    .text_color(palette.ansi[1])
                    .child(err.clone())
                    .into_any_element(),
                Some(FilePreview::Text { lines, truncated }) => {
                    self.render_preview_body(lines, *truncated, open, lang, code_font, cx)
                }
            }
        };

        Some(
            div()
                .id("diff-card")
                .track_focus(&self.inspector.diff_focus)
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .rounded_xl()
                .border_1()
                .border_color(card_border)
                .bg(palette.background)
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
                    this.on_diff_key(event, cx);
                }))
                .on_scroll(cx.listener(|this, event: &ScrollEvent, _window, cx| {
                    this.on_diff_scroll(event, cx);
                }))
                .child(header)
                .children(note_banner)
                .child(body)
                .into_any_element(),
        )
    }

    #[allow(clippy::too_many_lines)] // virtualized Unified and Side-by-Side row builders
    fn render_diff_body(
        &self,
        diff: &FileDiff,
        open: &DiffViewState,
        mode: DiffMode,
        lang: Language,
        code_font: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.palette.clone();
        let chrome = palette.chrome.clone();
        let (text, dim, hover, card_border) =
            (chrome.text, chrome.text_dim, palette.hover(), palette.card_border());
        let scope = diff.scope;
        let can_hunk_ops = !diff.raw_header.is_empty() && scope != DiffScope::Untracked;
        let truncated_banner = diff.truncated.then(|| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(self.ui_px(12.0))
                .py(self.ui_px(6.0))
                .border_b_1()
                .border_color(card_border)
                .bg(with_alpha(palette.ansi[3], 0.12))
                .text_xs()
                .text_color(palette.ansi[3])
                .child("Large diff truncated for speed.")
                .child(
                    div()
                        .id("diff-load-full")
                        .px_2()
                        .py(px(2.0))
                        .rounded_md()
                        .border_1()
                        .border_color(with_alpha(palette.ansi[3], 0.5))
                        .cursor_pointer()
                        .hover(move |b| b.bg(hover))
                        .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                            this.load_full_diff(cx);
                        }))
                        .child("Load full diff"),
                )
        });

        let (_, text_sz, row_h, line_no_w, gutter_w) = self.diff_code_metrics(cx);
        let pad_x = self.ui_px(10.0);
        let max_scroll_x = self.max_diff_scroll_x(open, cx);
        let scroll_x = open.scroll_x.clamp(0.0, max_scroll_x);
        let h_bar = self.render_h_scroll_bar(scroll_x, max_scroll_x, cx);

        let list_el = match mode {
            DiffMode::Unified => {
                let rows = diff.to_unified_rows();
                let count = rows.len();
                uniform_list(
                    "diff-unified-list",
                    count,
                    cx.processor(move |_this, range: Range<usize>, _window, cx| {
                        let mut out = Vec::with_capacity(range.len());
                        for idx in range {
                            let row = &rows[idx];
                            match row {
                                UnifiedRow::HunkHeader { hunk_index, header } => {
                                    out.push(render_hunk_header_row(
                                        *hunk_index,
                                        header,
                                        scope,
                                        can_hunk_ops,
                                        &palette,
                                        row_h,
                                        pad_x,
                                        cx,
                                    ));
                                }
                                UnifiedRow::Line {
                                    kind,
                                    old_line,
                                    new_line,
                                    text: line_text,
                                    emphasis,
                                } => {
                                    let (bg, em_bg, prefix, prefix_fg) =
                                        line_colors(&palette, *kind);
                                    out.push(
                                        div()
                                            .h(row_h)
                                            .w_full()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .font_family(code_font.clone())
                                            .text_size(text_sz)
                                            .when_some(bg, Styled::bg)
                                            .child(
                                                div()
                                                    .w(line_no_w)
                                                    .flex_none()
                                                    .pr_1()
                                                    .text_right()
                                                    .text_color(dim)
                                                    .child(format_line_no(*old_line)),
                                            )
                                            .child(
                                                div()
                                                    .w(line_no_w)
                                                    .flex_none()
                                                    .pr_2()
                                                    .text_right()
                                                    .text_color(dim)
                                                    .child(format_line_no(*new_line)),
                                            )
                                            .child(
                                                div()
                                                    .w(gutter_w)
                                                    .flex_none()
                                                    .text_color(prefix_fg)
                                                    .child(prefix),
                                            )
                                            .child(
                                                div().flex_1().min_w_0().overflow_hidden().child(
                                                    div().ml(px(-scroll_x)).child(
                                                        render_code_line(
                                                            &palette, lang, line_text, emphasis,
                                                            em_bg,
                                                        ),
                                                    ),
                                                ),
                                            )
                                            .into_any_element(),
                                    );
                                }
                            }
                        }
                        out
                    }),
                )
                .flex_1()
                .min_h_0()
                .track_scroll(&open.scroll)
                .into_any_element()
            }
            DiffMode::SideBySide => {
                let rows = diff.to_side_by_side_rows();
                let count = rows.len();
                uniform_list(
                    "diff-sbs-list",
                    count,
                    cx.processor(move |_this, range: Range<usize>, _window, cx| {
                        let mut out = Vec::with_capacity(range.len());
                        for idx in range {
                            match &rows[idx] {
                                SideBySideRow::HunkHeader { hunk_index, header } => {
                                    out.push(render_hunk_header_row(
                                        *hunk_index,
                                        header,
                                        scope,
                                        can_hunk_ops,
                                        &palette,
                                        row_h,
                                        pad_x,
                                        cx,
                                    ));
                                }
                                SideBySideRow::Pair { old, new } => {
                                    let render_half =
                                        |cell: Option<&SideBySideCell>, border_r: bool| {
                                            let Some(cell) = cell else {
                                                return div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .h_full()
                                                    .when(border_r, |el| {
                                                        el.border_r_1().border_color(card_border)
                                                    })
                                                    .bg(with_alpha(palette.frame(), 0.4));
                                            };
                                            let (bg, em_bg, prefix, prefix_fg) =
                                                line_colors(&palette, cell.kind);
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .h_full()
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .overflow_hidden()
                                                .when(border_r, |el| {
                                                    el.border_r_1().border_color(card_border)
                                                })
                                                .when_some(bg, Styled::bg)
                                                .child(
                                                    div()
                                                        .w(line_no_w)
                                                        .flex_none()
                                                        .pr_2()
                                                        .text_right()
                                                        .text_color(dim)
                                                        .child(format_line_no(cell.line_no)),
                                                )
                                                .child(
                                                    div()
                                                        .w(gutter_w)
                                                        .flex_none()
                                                        .text_color(prefix_fg)
                                                        .child(prefix),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .overflow_hidden()
                                                        .child(div().ml(px(-scroll_x)).child(
                                                            render_code_line(
                                                                &palette,
                                                                lang,
                                                                &cell.text,
                                                                &cell.emphasis,
                                                                em_bg,
                                                            ),
                                                        )),
                                                )
                                        };
                                    out.push(
                                        div()
                                            .h(row_h)
                                            .w_full()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .font_family(code_font.clone())
                                            .text_size(text_sz)
                                            .text_color(text)
                                            .child(render_half(old.as_ref(), true))
                                            .child(render_half(new.as_ref(), false))
                                            .into_any_element(),
                                    );
                                }
                            }
                        }
                        out
                    }),
                )
                .flex_1()
                .min_h_0()
                .track_scroll(&open.scroll)
                .into_any_element()
            }
        };

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children(truncated_banner)
            .child(list_el)
            .children(h_bar)
            .into_any_element()
    }

    fn render_preview_body(
        &self,
        lines: &[String],
        truncated: bool,
        open: &DiffViewState,
        lang: Language,
        code_font: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.palette.clone();
        let dim = palette.chrome.text_dim;
        let card_border = palette.card_border();
        let (_, text_sz, row_h, base_line_no_w, _) = self.diff_code_metrics(cx);
        let line_no_w = px((f32::from(base_line_no_w) * 1.15).round());
        let max_scroll_x = self.max_diff_scroll_x(open, cx);
        let scroll_x = open.scroll_x.clamp(0.0, max_scroll_x);
        let h_bar = self.render_h_scroll_bar(scroll_x, max_scroll_x, cx);
        let owned_lines = lines.to_vec();
        let count = owned_lines.len();

        let banner = truncated.then(|| {
            div()
                .px(self.ui_px(12.0))
                .py(self.ui_px(5.0))
                .border_b_1()
                .border_color(card_border)
                .bg(with_alpha(palette.ansi[3], 0.12))
                .text_xs()
                .text_color(palette.ansi[3])
                .child("Read-only preview truncated at 512 KiB.")
        });

        let highlight_line_no = open.highlight_line;
        let highlight_bg = with_alpha(palette.ansi[3], 0.16);
        let list = uniform_list(
            "file-preview-list",
            count,
            cx.processor(move |_this, range: Range<usize>, _window, _cx| {
                let mut out = Vec::with_capacity(range.len());
                for idx in range {
                    let line_text = &owned_lines[idx];
                    #[allow(clippy::cast_possible_truncation)]
                    let line_no = (idx + 1) as u32;
                    let is_target = highlight_line_no == Some(line_no);
                    out.push(
                        div()
                            .h(row_h)
                            .w_full()
                            .when(is_target, |r| r.bg(highlight_bg))
                            .flex()
                            .flex_row()
                            .items_center()
                            .font_family(code_font.clone())
                            .text_size(text_sz)
                            .child(
                                div()
                                    .w(line_no_w)
                                    .flex_none()
                                    .pr_2()
                                    .text_right()
                                    .text_color(if is_target { palette.ansi[3] } else { dim })
                                    .child(line_no.to_string()),
                            )
                            .child(div().flex_1().min_w_0().overflow_hidden().child(
                                div().ml(px(-scroll_x)).child(render_code_line(
                                    &palette,
                                    lang,
                                    line_text,
                                    &[],
                                    None,
                                )),
                            ))
                            .into_any_element(),
                    );
                }
                out
            }),
        )
        .flex_1()
        .min_h_0()
        .track_scroll(&open.scroll);

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children(banner)
            .child(list)
            .children(h_bar)
            .into_any_element()
    }

    /// Subtle horizontal scroll footer shown whenever code lines overflow horizontally.
    fn render_h_scroll_bar(
        &self,
        scroll_x: f32,
        max_scroll_x: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if max_scroll_x <= 0.5 && scroll_x <= 0.5 {
            return None;
        }
        let palette = &self.palette;
        let chrome = &palette.chrome;
        let (text, dim, hover, card_border) =
            (chrome.text, chrome.text_dim, palette.hover(), palette.card_border());
        let ratio =
            if max_scroll_x > 0.0 { (scroll_x / max_scroll_x).clamp(0.0, 1.0) } else { 0.0 };
        let track_w = 140.0 * self.ui_scale;
        let thumb_w = 34.0 * self.ui_scale;
        let thumb_left = ratio * (track_w - thumb_w);

        let nav_btn = |id: &'static str, glyph: &'static str, tip: &'static str| {
            div()
                .id(id)
                .px(self.ui_px(6.0))
                .py(px(1.0))
                .rounded_md()
                .text_xs()
                .text_color(dim)
                .cursor_pointer()
                .hover(move |b| b.bg(hover).text_color(text))
                .tooltip(tooltip::tip(palette, tip, []))
                .child(glyph)
        };

        Some(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .px(self.ui_px(10.0))
                .py(self.ui_px(4.0))
                .border_t_1()
                .border_color(card_border)
                .bg(palette.frame())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(
                            nav_btn("diff-pan-left", "←", "Scroll left (← / Shift+Scroll)")
                                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                                    this.pan_diff_x(-120.0, cx);
                                })),
                        )
                        .child(
                            div()
                                .w(px(track_w))
                                .h(self.ui_px(6.0))
                                .rounded_full()
                                .bg(with_alpha(chrome.surface, 0.7))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .ml(px(thumb_left))
                                        .w(px(thumb_w))
                                        .h_full()
                                        .rounded_full()
                                        .bg(with_alpha(chrome.accent, 0.75)),
                                ),
                        )
                        .child(
                            nav_btn("diff-pan-right", "→", "Scroll right (→ / Shift+Scroll)")
                                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                                    this.pan_diff_x(120.0, cx);
                                })),
                        )
                        .when(scroll_x > 0.5, |row| {
                            row.child(
                                nav_btn(
                                    "diff-pan-reset",
                                    "Reset",
                                    "Reset horizontal scroll (Home)",
                                )
                                .on_click(cx.listener(
                                    |this, _: &ClickEvent, _window, cx| {
                                        if let Some(open) = this.inspector.diff.as_mut() {
                                            open.scroll_x = 0.0;
                                            cx.notify();
                                        }
                                    },
                                )),
                            )
                        }),
                )
                .child(
                    div()
                        .text_size(self.ui_px(10.5))
                        .text_color(dim)
                        .child("Shift+Scroll · ←/→ · Ctrl+Scroll zoom"),
                )
                .into_any_element(),
        )
    }

    #[allow(clippy::too_many_lines)] // inline image preview, zoomable container, and zoom footer
    fn render_image_preview_body(
        &self,
        image: &ImagePreviewState,
        rel_path: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = &self.palette;
        let chrome = &palette.chrome;
        let (text, dim, hover, card_border) =
            (chrome.text, chrome.text_dim, palette.hover(), palette.card_border());
        let size_label = format_byte_size(image.byte_len);
        let rel_for_open = rel_path.to_owned();

        let zoomed = (image.zoom - 1.0).abs() > 0.01;
        let content = if image.too_large {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .p_4()
                .child(div().text_xs().text_color(dim).child(format!(
                    "Image is too large for inline preview ({} · {size_label}).",
                    image.format_label
                )))
                .into_any_element()
        } else if zoomed {
            let scaled_w = px((640.0 * self.ui_scale * image.zoom).round());
            div()
                .id("image-preview-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .p(self.ui_px(16.0))
                .overflow_scroll()
                .child(
                    div().flex().items_center().justify_center().child(
                        img(image.abs_path.clone())
                            .w(scaled_w)
                            .object_fit(ObjectFit::Contain)
                            .rounded_lg(),
                    ),
                )
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .p(self.ui_px(16.0))
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .child(
                    img(image.abs_path.clone())
                        .max_w_full()
                        .max_h_full()
                        .object_fit(ObjectFit::Contain)
                        .rounded_lg(),
                )
                .into_any_element()
        };

        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let zoom_pct = (image.zoom * 100.0).round() as u32;
        let zoom_btn = |id: &'static str, label: String, change: Zoom| {
            div()
                .id(id)
                .px(self.ui_px(6.0))
                .py(px(2.0))
                .rounded_md()
                .border_1()
                .border_color(card_border)
                .bg(palette.frame())
                .text_xs()
                .text_color(text)
                .cursor_pointer()
                .hover(move |b| b.bg(hover))
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    this.zoom(change, cx);
                    cx.stop_propagation();
                }))
                .child(label)
        };

        let footer = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .px(self.ui_px(12.0))
            .py(self.ui_px(6.0))
            .border_t_1()
            .border_color(card_border)
            .child(
                div()
                    .text_xs()
                    .text_color(dim)
                    .child(format!("{} · {size_label}", image.format_label)),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(zoom_btn("image-zoom-out", "−".to_owned(), Zoom::Out))
                    .child(zoom_btn("image-zoom-reset", format!("{zoom_pct}%"), Zoom::Reset))
                    .child(zoom_btn("image-zoom-in", "+".to_owned(), Zoom::In))
                    .child(
                        div()
                            .id("image-open-external")
                            .ml(self.ui_px(4.0))
                            .px(self.ui_px(8.0))
                            .py(px(2.0))
                            .rounded_md()
                            .border_1()
                            .border_color(card_border)
                            .bg(palette.frame())
                            .text_xs()
                            .text_color(text)
                            .cursor_pointer()
                            .hover(move |b| b.bg(hover))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                this.open_in_default_app(&rel_for_open);
                                cx.stop_propagation();
                            }))
                            .child("Open in app"),
                    ),
            );

        div().flex_1().min_h_0().flex().flex_col().child(content).child(footer).into_any_element()
    }
}

fn format_byte_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        #[allow(clippy::cast_precision_loss)]
        let mb = bytes as f64 / (1024.0 * 1024.0);
        format!("{mb:.1} MB")
    } else if bytes >= 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{bytes} B")
    }
}

#[allow(clippy::too_many_arguments)]
fn render_hunk_header_row(
    hunk_index: usize,
    header: &str,
    scope: DiffScope,
    can_hunk_ops: bool,
    palette: &Palette,
    row_h: gpui::Pixels,
    pad_x: gpui::Pixels,
    cx: &mut Context<WorkspaceView>,
) -> AnyElement {
    let chrome = &palette.chrome;
    let (text, dim, hover, card_border) =
        (chrome.text, chrome.text_dim, palette.hover(), palette.card_border());
    let primary_label = if scope == DiffScope::Staged { "Unstage Hunk" } else { "Stage Hunk" };

    let mut actions = div().flex().flex_row().items_center().gap_1().flex_none();
    if can_hunk_ops {
        actions = actions.child(
            div()
                .id(("hunk-stage", hunk_index))
                .px_2()
                .py(px(1.0))
                .rounded_md()
                .border_1()
                .border_color(card_border)
                .bg(palette.frame())
                .text_xs()
                .text_color(text)
                .cursor_pointer()
                .hover(move |b| b.bg(hover))
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    this.stage_hunk_action(hunk_index, cx);
                }))
                .child(primary_label),
        );
        if scope == DiffScope::Worktree {
            actions = actions.child(
                div()
                    .id(("hunk-discard", hunk_index))
                    .px_2()
                    .py(px(1.0))
                    .rounded_md()
                    .border_1()
                    .border_color(card_border)
                    .bg(palette.frame())
                    .text_xs()
                    .text_color(dim)
                    .cursor_pointer()
                    .hover(move |b| b.bg(hover).text_color(text))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        this.request_discard_hunk(hunk_index, cx);
                    }))
                    .child("Discard"),
            );
        }
    }

    div()
        .h(row_h)
        .w_full()
        .px(pad_x)
        .bg(with_alpha(chrome.surface, 0.55))
        .border_y_1()
        .border_color(card_border)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .text_color(dim)
                .overflow_hidden()
                .whitespace_nowrap()
                .child(header.to_owned()),
        )
        .child(actions)
        .into_any_element()
}

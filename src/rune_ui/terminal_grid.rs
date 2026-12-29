//! Rune's native terminal grid. All positions are viewport cells, including empty rows.

use std::rc::Rc;

use rune::{el, grid, Color, El, GridRow, Pixels, Span, TextStyle};
use rune_kit::Kit;
use unicode_segmentation::UnicodeSegmentation;

use super::{TERMINAL_CELL_HEIGHT as H, TERMINAL_CELL_WIDTH as W};
use crate::config::ConfigStore;
use crate::terminal::{
    compile_output_rules, BuiltScreen, OutputHighlightPreset, Rgba, TermBuffer, TermMatch, TermSpan,
};

pub(super) fn new_buffer(store: &ConfigStore, rows: u16, cols: u16) -> TermBuffer {
    let mut buffer = TermBuffer::new(rows, cols);
    // The workbench terminal surface is dark. Resolve default and inverse colours
    // here, while the terminal still distinguishes defaults from explicit ANSI.
    buffer.is_dark = true;
    buffer.output_highlight = OutputHighlightPreset::from_settings(
        store.output_highlight_enabled(),
        store.output_highlight_preset(),
    );
    buffer.custom_highlight_rules = compile_output_rules(store.output_highlight_rules());
    buffer.highlight_commands = store.output_highlight_enabled();
    // render() applies rules before colour resolution and skips the alternate
    // screen. Prompt detection runs before resolving ANSI colours as well.
    buffer
}

fn ink(c: Rgba) -> Color {
    Color::srgba_u8(c.r, c.g, c.b, c.a)
}

#[derive(Default)]
struct Row<'a> {
    // Only ASCII goes into the shaped line, so byte offsets equal columns.
    line: String,
    styles: Vec<Span>,
    pinned: Vec<&'a TermSpan>,
    fills: Vec<(u16, u16, Color)>,
}

impl Row<'_> {
    fn build(self, normal: TextStyle, bold: TextStyle) -> Rc<GridRow> {
        let mut row = GridRow::new(self.line, self.styles, normal).byte_order(true);
        for (start, end, color) in self.fills {
            row = row.fill(start, end, color);
        }
        let mut points = Vec::new();
        for span in self.pinned {
            let style = if span.bold { bold } else { normal };
            let mut col = span.col;
            let end = col + span.cells;
            // Mirror render_term_span's cell budget, including the final cluster.
            let mut following = span.text.graphemes(true).count() as i32;
            for cluster in span.text.graphemes(true) {
                if col >= end {
                    break;
                }
                following -= 1;
                let cells = if following == 0 {
                    end - col
                } else if cluster.is_ascii() {
                    1
                } else {
                    points.clear();
                    points.extend(cluster.chars().map(u32::from));
                    // Unicode segmentation and the VT width table can split
                    // a grapheme differently. Account for every code point.
                    let mut rest = points.as_slice();
                    let mut width = 0;
                    while !rest.is_empty() {
                        let (used, cells) = rio_vt::grapheme_lut::cluster_width(rest);
                        width += i32::from(cells);
                        rest = &rest[used.max(1)..];
                    }
                    width.clamp(1, 2).min((end - col - following).max(1))
                };
                if cluster != " " {
                    row = row.cell(col as u16, cells as u16, cluster, style, ink(span.fg));
                }
                col += cells;
            }
        }
        Rc::new(row)
    }
}

pub(super) fn terminal_grid(
    screen: &BuiltScreen,
    kit: &Kit,
    matches: &[TermMatch],
    viewport_rows: i32,
) -> El {
    let mut normal = TextStyle::new(12., 400.).family(rune::Family::Named(
        "Consolas, Menlo, DejaVu Sans Mono, monospace",
    ));
    normal.line_height = H;
    normal.tracking = 0.0;
    let bold = TextStyle {
        weight: 700.0,
        ..normal
    };
    // Rune positions fills and pinned cells exactly, but shapes the regular
    // line with the font's own advance. Compensate once for the whole line.
    normal.tracking = W - rune::text::advance("0", normal);

    let mut rows = Vec::<Row>::new();
    rows.resize_with(screen.rows_used.max(1) as usize, Row::default);
    let mut cols = 1;
    let mut overlays = Vec::new();
    let mut ensure = |row: i32, end: i32| {
        cols = cols.max(end);
        if row >= rows.len() as i32 {
            rows.resize_with(row as usize + 1, Row::default);
        }
    };
    for span in &screen.spans {
        ensure(span.row, span.col + span.cells);
    }
    for rect in matches.iter().chain(&screen.selection) {
        ensure(rect.row, rect.col + rect.len);
    }
    let cursor = screen.cursor_row >= 0 && screen.cursor_col >= 0;
    if cursor {
        ensure(screen.cursor_row, screen.cursor_col + 1);
    }

    for span in &screen.spans {
        if span.row < 0 || span.col < 0 || span.cells <= 0 {
            continue;
        }
        let row = &mut rows[span.row as usize];
        let end = span.col + span.cells;
        if span.bg.a != 0 {
            row.fills.push((span.col as u16, end as u16, ink(span.bg)));
        }
        let start = span.col as usize;
        if start > row.line.len() {
            row.line
                .extend(std::iter::repeat_n(' ', start - row.line.len()));
        }
        if let Some(image) = &span.emoji_image {
            let side = (span.cells as f32 * W).min(H);
            let pixels = Pixels::from_rgba(image.width, image.height, image.rgba.as_ref().clone());
            overlays.push(
                el().absolute(
                    span.col as f32 * W + (span.cells as f32 * W - side) / 2.0,
                    span.row as f32 * H + (H - side) / 2.0,
                )
                .size(side, side)
                .pixels(&pixels),
            );
        } else if !span.bold && span.text.is_ascii() && span.text.len() == span.cells as usize {
            row.line.push_str(&span.text);
            row.styles
                .push(Span::new(start, end as usize).color(ink(span.fg)));
            continue;
        } else {
            row.pinned.push(span);
        }
        row.line
            .extend(std::iter::repeat_n(' ', span.cells as usize));
    }

    // Fill order is significant. Keep text legible over both overlays.
    for (rects, color) in [
        (matches, Color::srgba(0xffb93866)),
        (screen.selection.as_slice(), Color::srgba(0x4389ec85)),
    ] {
        for rect in rects {
            if rect.row >= 0 && rect.col >= 0 && rect.len > 0 {
                rows[rect.row as usize].fills.push((
                    rect.col as u16,
                    (rect.col + rect.len) as u16,
                    color,
                ));
            }
        }
    }
    let lines = rows
        .into_iter()
        .map(|row| row.build(normal, bold))
        .collect();
    let mut surface = grid(cols as u16, W, H, lines)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full();
    if cursor {
        surface = surface.grid_caret(screen.cursor_col as u16, screen.cursor_row as u16);
        overlays.push(
            el().absolute(screen.cursor_col as f32 * W, screen.cursor_row as f32 * H)
                .size(W, H)
                .border(1.0, Color::srgb(0xe84b52)),
        );
    }
    let stripes = (0..viewport_rows.max(1))
        .filter(|r| r % 2 == 1 && !screen.is_alt)
        .map(|r| {
            el().absolute(0., r as f32 * H)
                .w_full()
                .h(H)
                .fill(Color::srgb(0x181b23))
                .a11y_hidden()
        });
    el().key("terminal-grid")
        .w_full()
        .h_full()
        .clip_soft(0.0)
        .fill(kit.c.bg_deep)
        .children(stripes)
        .child(surface)
        .children(overlays)
}

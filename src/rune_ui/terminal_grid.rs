//! Rune's native terminal grid. All positions are viewport cells, including empty rows.

use std::rc::Rc;

use rune::{el, grid, text, Color, El, Family, GridRow, Pixels, TextStyle};
use rune_kit::Kit;
use unicode_segmentation::UnicodeSegmentation;

use super::theme::{accent, ink as foreground};
use crate::config::ConfigStore;
use crate::terminal::{
    compile_output_rules, text_cell_width, BuiltScreen, OutputHighlightPreset, Rgba, TermBuffer,
    TermMatch, TermSpan,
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

/// Built-in monospace stack used when the config names no font family.
pub(super) const DEFAULT_FAMILY: &str = "Consolas, Menlo, DejaVu Sans Mono, monospace";

/// Resolve the configured terminal font family (a single name or a CSS family
/// list) to the rune font slot the grid shapes with.
pub(super) fn family(configured: &str) -> Family {
    let name = configured.trim();
    if name.is_empty() {
        return Family::Named(DEFAULT_FAMILY);
    }
    Family::try_intern(name).unwrap_or(Family::Named(DEFAULT_FAMILY))
}

/// All geometry is in logical points. Round once at the current monitor's
/// scale, then share the pitch between the VT, the painter and pointer input.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Metrics {
    pub width: f32,
    pub height: f32,
    font_size: f32,
    family: Family,
}

impl Metrics {
    pub fn new(scale: f32, size: f32, line_spacing: f32, family: Family) -> Self {
        let scale = if scale.is_finite() && scale > 0. {
            scale
        } else {
            1.
        };
        let font_size = size.clamp(8., 32.);
        let snap = |n: f32| (n * scale).round().max(1.) / scale;
        Self {
            width: snap(font_size * 0.6),
            height: snap((font_size + 2.) * line_spacing.clamp(0.8, 1.5)).max(snap(font_size)),
            font_size,
            family,
        }
    }

    pub fn configured_size(store: &ConfigStore) -> u8 {
        if store.cache.font_size == 0 {
            12
        } else {
            store.font_size().clamp(8, 32) as u8
        }
    }

    pub fn viewport(self, width: f32, height: f32) -> (u16, u16) {
        // Layout may quantize the last 1/64 point. A rounding error at a
        // column boundary must not create or remove a complete terminal cell.
        let count = |extent: f32, pitch: f32| ((extent.max(0.) + 0.008) / pitch).floor() as u16;
        (
            count(width, self.width).clamp(2, 1024),
            count(height, self.height).clamp(1, 512),
        )
    }

    pub fn point(self, x: f32, y: f32, (cols, rows): (u16, u16)) -> (u16, u16) {
        let index = |offset: f32, pitch: f32, total: u16| {
            ((offset.max(0.) / pitch).floor() as u16).min(total.saturating_sub(1))
        };
        (index(x, self.width, cols), index(y, self.height, rows))
    }

    fn style(self) -> TextStyle {
        TextStyle::new(self.font_size, 400.)
            .family(self.family)
            .lh(self.height)
    }
}

type Fill = (u16, u16, Color);

#[derive(Default)]
struct Row<'a> {
    spans: Vec<&'a TermSpan>,
    fills: Vec<Fill>,
}

struct CachedRow {
    spans: Vec<TermSpan>,
    fills: Vec<Fill>,
    grid: Rc<GridRow>,
}

/// Cache the last painted page only. Reusing GridRow also reuses Rune's
/// shaping and atlas data on a blinking cursor or a monitor-only refresh.
#[derive(Default)]
pub(super) struct GridCache {
    metrics: Option<Metrics>,
    rows: Vec<Option<CachedRow>>,
}

impl Row<'_> {
    fn build(self, cache: &mut Option<CachedRow>, normal: TextStyle) -> Rc<GridRow> {
        if let Some(existing) = cache.as_ref() {
            if existing.fills == self.fills && existing.spans.iter().eq(self.spans.iter().copied())
            {
                return Rc::clone(&existing.grid);
            }
        }
        let end = self
            .spans
            .iter()
            .map(|s| s.col + s.cells)
            .max()
            .unwrap_or(0)
            .max(0) as usize;
        // Never flow terminal text using the proportional UI font. Every
        // non-space grapheme starts at its VT column, including bold ASCII,
        // combining marks and fallback glyphs. A font substitution cannot
        // change any subsequent caret, selection, search or background cell.
        let mut grid = GridRow::new(" ".repeat(end), vec![], normal).byte_order(true);
        for &(start, end, c) in &self.fills {
            grid = grid.fill(start, end, c);
        }
        for span in &self.spans {
            if span.emoji_image.is_some() {
                continue;
            }
            let style = if span.bold {
                TextStyle {
                    weight: 700.,
                    ..normal
                }
            } else {
                normal
            };
            let fg = ink(span.fg);
            let mut col = span.col;
            let end = col + span.cells;
            if span.text.is_ascii() && span.text.len() == span.cells as usize {
                for (offset, b) in span.text.as_bytes().iter().enumerate() {
                    if *b != b' ' {
                        grid = grid.cell(
                            (col as usize + offset) as u16,
                            1,
                            &span.text[offset..offset + 1],
                            style,
                            fg,
                        );
                    }
                }
                continue;
            }
            let mut following = span.text.graphemes(true).count() as i32;
            for cluster in span.text.graphemes(true) {
                if col >= end {
                    break;
                }
                following -= 1;
                let cells = if following == 0 {
                    end - col
                } else {
                    text_cell_width(cluster)
                        .clamp(1, 2)
                        .min((end - col - following).max(1))
                };
                if cluster != " " {
                    grid = grid.cell(col as u16, cells as u16, cluster, style, fg);
                }
                col += cells;
            }
        }
        let grid = Rc::new(grid);
        *cache = Some(CachedRow {
            spans: self.spans.into_iter().cloned().collect(),
            fills: self.fills,
            grid: Rc::clone(&grid),
        });
        grid
    }
}

pub(super) struct Viewport<'a> {
    pub metrics: Metrics,
    pub size: (u16, u16),
    pub focused: bool,
    pub preedit: &'a str,
    pub cache: &'a mut GridCache,
}

pub(super) fn terminal_grid(
    screen: &BuiltScreen,
    kit: &Kit,
    matches: &[TermMatch],
    view: Viewport<'_>,
) -> El {
    let Viewport {
        metrics,
        size: (cols, visible),
        focused,
        preedit,
        cache,
    } = view;
    let (w, h) = (metrics.width, metrics.height);
    let normal = metrics.style();
    let mut rows = Vec::new();
    rows.resize_with(usize::from(visible), Row::default);
    let mut overlays = Vec::new();
    let in_view = |row: i32, col: i32| {
        (0..i32::from(visible)).contains(&row) && (0..i32::from(cols)).contains(&col)
    };
    for span in &screen.spans {
        if !in_view(span.row, span.col) || span.cells <= 0 {
            continue;
        }
        let row = &mut rows[span.row as usize];
        if span.bg.a != 0 {
            row.fills.push((
                span.col as u16,
                (span.col + span.cells).min(i32::from(cols)) as u16,
                ink(span.bg),
            ));
        }
        if let Some(image) = &span.emoji_image {
            let side = (span.cells as f32 * w).min(h);
            let pixels = Pixels::from_rgba(image.width, image.height, image.rgba.as_ref().clone());
            overlays.push(
                el().absolute(
                    span.col as f32 * w + (span.cells as f32 * w - side) / 2.,
                    span.row as f32 * h + (h - side) / 2.,
                )
                .size(side, side)
                .pixels(&pixels),
            );
        }
        row.spans.push(span);
    }

    for (rects, color) in [
        (matches, Color::srgba(0xffb93866)),
        (screen.selection.as_slice(), Color::srgba(0x4389ec85)),
    ] {
        for rect in rects {
            if in_view(rect.row, rect.col) && rect.len > 0 {
                rows[rect.row as usize].fills.push((
                    rect.col as u16,
                    (rect.col + rect.len).min(i32::from(cols)) as u16,
                    color,
                ));
            }
        }
    }
    if cache.metrics != Some(metrics) {
        cache.rows.clear();
        cache.metrics = Some(metrics);
    }
    cache.rows.resize_with(rows.len(), || None);
    let lines = rows
        .into_iter()
        .zip(&mut cache.rows)
        .map(|(row, slot)| row.build(slot, normal))
        .collect();
    let mut surface = grid(cols, w, h, lines)
        .key("terminal-cells")
        .absolute(0., 0.)
        .w_full()
        .h_full();
    if in_view(screen.cursor_row, screen.cursor_col) {
        let (col, row) = (screen.cursor_col as u16, screen.cursor_row as u16);
        let (x, y) = (f32::from(col) * w, f32::from(row) * h);
        surface = surface.grid_caret(col, row);
        let mut caret = el()
            .key("terminal-caret")
            .absolute(x, y)
            .size(w, h)
            .a11y_hidden();
        if focused {
            // The IME anchor is the caret rectangle, not the entire viewport.
            caret = caret.ime_cursor();
        }
        overlays.push(caret.border(1., Color::srgb(0xe84b52)));
        if focused && !preedit.is_empty() {
            let max_w = f32::from(cols) * w;
            let overlay_w = (w * (text_cell_width(preedit).max(1) as f32 + 1.)).min(max_w);
            overlays.push(
                el().key("ime-preview")
                    .absolute(x.min(max_w - overlay_w), y)
                    .size(overlay_w, h)
                    .fill(Color::srgb(0x203832))
                    .border_sides([0., 0., 1., 0.], accent())
                    .clip_soft(0.)
                    .child(text(preedit).font(normal).color(foreground()).single_line()),
            );
        }
    }
    let stripes = (0..visible)
        .filter(|i| i % 2 == 1 && !screen.is_alt)
        .map(|i| {
            el().absolute(0., f32::from(i) * h)
                .w_full()
                .h(h)
                .fill(Color::srgb(0x181b23))
                .a11y_hidden()
        });
    el().key("terminal-grid")
        .w_full()
        .h_full()
        .clip_soft(0.)
        .fill(kit.c.bg_deep)
        .children(stripes)
        .child(surface)
        .children(overlays)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_family_reads_the_configured_name_with_a_monospace_default() {
        assert_eq!(family(""), Family::Named(DEFAULT_FAMILY));
        assert_eq!(family("   "), Family::Named(DEFAULT_FAMILY));
        assert_eq!(
            family("JetBrainsMono Nerd Font Mono"),
            Family::Named("JetBrainsMono Nerd Font Mono")
        );
    }

    #[test]
    fn metrics_cache_key_separates_font_families() {
        let a = Metrics::new(2., 13., 1., family(""));
        let b = Metrics::new(2., 13., 1., family("Menlo"));
        let same = Metrics::new(2., 13., 1., family(""));
        assert_eq!(a, same);
        assert_ne!(a, b);
    }
}

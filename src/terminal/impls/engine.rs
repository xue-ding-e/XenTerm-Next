use ghostty_vt::screen::{CellWide, Screen};
use ghostty_vt::style::{PaletteIndex, StyleColor};
use ghostty_vt::terminal::{Mode, Options, Point, PointCoordinate, ScrollViewport, Terminal};
use ghostty_vt::Error as GhosttyError;

use crate::terminal::{HistSpan, Line as RenderLine};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum TerminalColor {
    #[default]
    Default,
    Idx(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum MouseProtocolEncoding {
    #[default]
    Default,
    Utf8,
    Sgr,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum MouseProtocolMode {
    #[default]
    None,
    Press,
    PressRelease,
    ButtonMotion,
    AnyMotion,
}

#[derive(Clone, Debug)]
pub(crate) struct TerminalCell {
    pub(crate) text: String,
    pub(crate) fg: TerminalColor,
    pub(crate) bg: TerminalColor,
    pub(crate) bold: bool,
    pub(crate) inverse: bool,
    pub(crate) is_wide: bool,
    pub(crate) is_wide_continuation: bool,
}

impl TerminalCell {
    pub(crate) fn contents(&self) -> String {
        self.text.clone()
    }
    pub(crate) fn fgcolor(&self) -> TerminalColor {
        self.fg
    }
    pub(crate) fn bgcolor(&self) -> TerminalColor {
        self.bg
    }
    pub(crate) fn bold(&self) -> bool {
        self.bold
    }
    pub(crate) fn inverse(&self) -> bool {
        self.inverse
    }
    pub(crate) fn is_wide(&self) -> bool {
        self.is_wide
    }
    pub(crate) fn is_wide_continuation(&self) -> bool {
        self.is_wide_continuation
    }
}

/// Which coordinate space a row lookup addresses.
///
/// libghostty-vt resolves points in four spaces; only two are needed here:
/// the live screen rows the cursor can move in, and the scrollback history
/// above them (oldest first).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowSpace {
    Active,
    History,
}

pub(crate) struct TerminalRow<'a> {
    engine: &'a TerminalEngine,
    space: RowSpace,
    y: u32,
}
impl TerminalRow<'_> {
    pub(crate) fn cell(&self, column: u16) -> Option<TerminalCell> {
        self.engine.cell_at(self.space, self.y, column)
    }

    pub(crate) fn wrapped(&self) -> bool {
        self.engine.row_wrapped_at(self.space, self.y)
    }
}

pub(crate) struct TerminalEngine {
    /// libghostty-vt terminal core. Its C handles are `!Send` on the binding
    /// side; see the `unsafe impl Send` below for why moving one across
    /// threads is sound here.
    terminal: Terminal,
    normal_history_len: usize,
    normal_lines_evicted: u64,
    /// Running count of scrollback rows libghostty has pruned. libghostty
    /// prunes whole pages at once, so this is derived by watching the total
    /// row count shrink between updates (see `refresh_normal_history`).
    lines_evicted_total: u64,
    /// `scrollback rows + screen rows` as of the last observation; a drop
    /// means rows left the top of the scrollback.
    last_total_rows: usize,
}

// SAFETY: libghostty-vt is documented as not thread-safe, not as thread-bound:
// it keeps no thread-local state and spawns no threads. Every access in
// XenTerm happens through `TermBuffer`, which owns the engine inside a
// `Mutex`; moving the engine to another thread only happens with that lock
// held, so no two threads ever touch the terminal concurrently.
unsafe impl Send for TerminalEngine {}

impl TerminalEngine {
    pub(crate) fn new(rows: u16, cols: u16, scrollback: usize) -> Self {
        let rows = rows.max(1);
        let cols = cols.max(1);
        let mut terminal = Terminal::new(Options {
            cols,
            rows,
            // No byte cap: XenTerm's contract is a line budget (MAX_HISTORY),
            // the same cap the previous engine enforced. libghostty's byte
            // limit is a separate, page-granular one that would otherwise
            // prune long before 100k rows.
            max_scrollback: usize::MAX,
        })
        .expect("ghostty-vt: create terminal");
        terminal
            .set_scrollback_max_lines(Some(scrollback))
            .expect("ghostty-vt: set scrollback line limit");
        Self {
            terminal,
            normal_history_len: 0,
            normal_lines_evicted: 0,
            lines_evicted_total: 0,
            last_total_rows: 0,
        }
    }

    pub(crate) fn process(&mut self, bytes: &[u8]) {
        self.refresh_normal_history();
        self.terminal.vt_write(bytes);
        // XenTerm answers terminal queries itself (see `TerminalQuery` in
        // term_buffer.rs), so libghostty's queued replies (DA, cursor position
        // reports, clipboard writes, …) are drained and dropped. Draining also
        // keeps the event queue bounded on a long-lived session.
        self.terminal.events().for_each(drop);
        self.refresh_normal_history();
    }

    fn refresh_normal_history(&mut self) {
        if self.alternate_screen() {
            return;
        }
        let scrollback = self.terminal.scrollback_rows().unwrap_or(0);
        let rows = self.terminal.rows().unwrap_or(0) as usize;
        let total = scrollback + rows;
        // A shrinking total (outside resize, which resets the baseline) means
        // libghostty pruned scrollback pages off the top of the history.
        if total < self.last_total_rows {
            self.lines_evicted_total += (self.last_total_rows - total) as u64;
        }
        self.last_total_rows = total;
        self.normal_history_len = scrollback;
        self.normal_lines_evicted = self.lines_evicted_total;
    }

    /// Re-baseline the eviction accounting after an operation that changes the
    /// row count on purpose (resize, clear), so it is not counted as a prune.
    fn reset_history_counters(&mut self) {
        if self.alternate_screen() {
            return;
        }
        let scrollback = self.terminal.scrollback_rows().unwrap_or(0);
        let rows = self.terminal.rows().unwrap_or(0) as usize;
        self.last_total_rows = scrollback + rows;
        self.normal_history_len = scrollback;
        self.normal_lines_evicted = self.lines_evicted_total;
    }

    pub(crate) fn set_size(&mut self, rows: u16, cols: u16) {
        self.resize(rows, cols);
    }

    pub(crate) fn resize(&mut self, rows: u16, cols: u16) {
        let rows = rows.max(1);
        let cols = cols.max(1);
        let _ = self.terminal.resize(cols, rows, 0, 0);
        self.reset_history_counters();
        self.refresh_normal_history();
    }

    pub(crate) fn screen(&self) -> &Self {
        self
    }

    pub(crate) fn size(&self) -> (u16, u16) {
        (
            self.terminal.rows().unwrap_or(0),
            self.terminal.cols().unwrap_or(0),
        )
    }

    pub(crate) fn cursor_position(&self) -> (u16, u16) {
        (
            self.terminal.cursor_y().unwrap_or(0),
            self.terminal.cursor_x().unwrap_or(0),
        )
    }

    pub(crate) fn alternate_screen(&self) -> bool {
        matches!(self.terminal.active_screen(), Ok(Screen::Alternate))
    }

    fn mode(&self, mode: Mode) -> bool {
        self.terminal.mode(mode).unwrap_or(false)
    }

    pub(crate) fn application_cursor(&self) -> bool {
        self.mode(Mode::DECCKM)
    }

    pub(crate) fn application_keypad(&self) -> bool {
        self.mode(Mode::KEYPAD_KEYS)
    }

    pub(crate) fn bracketed_paste(&self) -> bool {
        self.mode(Mode::BRACKETED_PASTE)
    }

    pub(crate) fn cursor_hidden(&self) -> bool {
        !self.mode(Mode::CURSOR_VISIBLE)
    }

    pub(crate) fn mouse_protocol_encoding(&self) -> MouseProtocolEncoding {
        if self.mode(Mode::SGR_MOUSE) {
            MouseProtocolEncoding::Sgr
        } else if self.mode(Mode::UTF8_MOUSE) {
            MouseProtocolEncoding::Utf8
        } else {
            MouseProtocolEncoding::Default
        }
    }
    pub(crate) fn mouse_protocol_mode(&self) -> MouseProtocolMode {
        if self.mode(Mode::ANY_MOUSE) {
            MouseProtocolMode::AnyMotion
        } else if self.mode(Mode::BUTTON_MOUSE) {
            MouseProtocolMode::ButtonMotion
        } else if self.mode(Mode::NORMAL_MOUSE) {
            MouseProtocolMode::PressRelease
        } else if self.mode(Mode::X10_MOUSE) {
            MouseProtocolMode::Press
        } else {
            MouseProtocolMode::None
        }
    }

    pub(crate) fn cell(&self, row: u16, column: u16) -> Option<TerminalCell> {
        if row >= self.size().0 {
            return None;
        }
        self.cell_at(RowSpace::Active, u32::from(row), column)
    }

    pub(crate) fn row_wrapped(&self, row: u16) -> bool {
        self.row(row).is_some_and(|row| row.wrapped())
    }

    pub(crate) fn build_live_row(&self, row: u16) -> Option<RenderLine> {
        let (rows, columns) = self.size();
        (row < rows).then(|| self.build_line(RowSpace::Active, u32::from(row), columns as usize))
    }
    pub(crate) fn row(&self, row: u16) -> Option<TerminalRow<'_>> {
        (row < self.size().0).then_some(TerminalRow {
            engine: self,
            space: RowSpace::Active,
            y: u32::from(row),
        })
    }

    pub(crate) fn history_len(&self) -> usize {
        if self.alternate_screen() {
            self.normal_history_len
        } else {
            self.terminal.scrollback_rows().unwrap_or(0)
        }
    }

    pub(crate) fn history_row(&self, index: usize) -> Option<TerminalRow<'_>> {
        if self.alternate_screen() {
            return None;
        }
        let len = self.history_len();
        (index < len).then_some(TerminalRow {
            engine: self,
            space: RowSpace::History,
            y: u32::try_from(index).ok()?,
        })
    }

    pub(crate) fn clear_history(&mut self) {
        // libghostty has no "clear scrollback only" call; dropping the byte
        // limit to zero erases retained history without touching the screen.
        // Restore the unlimited setting immediately afterwards.
        let _ = self.terminal.set_scrollback_max_bytes(Some(0));
        let _ = self.terminal.set_scrollback_max_bytes(None);
        self.reset_history_counters();
        self.refresh_normal_history();
    }

    fn point(space: RowSpace, y: u32, column: u16) -> Point {
        let coordinate = PointCoordinate { x: column, y };
        match space {
            RowSpace::Active => Point::Active(coordinate),
            RowSpace::History => Point::History(coordinate),
        }
    }

    fn cell_at(&self, space: RowSpace, y: u32, column: u16) -> Option<TerminalCell> {
        let grid_ref = self.terminal.grid_ref(Self::point(space, y, column)).ok()?;
        let cell = grid_ref.cell().ok()?;
        let wide = cell.wide().ok()?;
        let is_wide = matches!(wide, CellWide::Wide);
        let is_wide_continuation = matches!(wide, CellWide::SpacerTail | CellWide::SpacerHead);
        let text = if is_wide_continuation {
            String::new()
        } else {
            cell_text(&grid_ref)
        };
        let style = grid_ref.style().unwrap_or_default();
        Some(TerminalCell {
            text,
            fg: color(style.fg_color),
            bg: color(style.bg_color),
            bold: style.bold,
            inverse: style.inverse,
            is_wide,
            is_wide_continuation,
        })
    }

    fn row_wrapped_at(&self, space: RowSpace, y: u32) -> bool {
        // A row reference is resolved through any column of that row; the row
        // itself is what carries the soft-wrap flag.
        self.terminal
            .grid_ref(Self::point(space, y, 0))
            .ok()
            .and_then(|g| g.row().ok())
            .and_then(|r| r.is_wrapped().ok())
            .unwrap_or(false)
    }

    fn cell_is_empty(&self, space: RowSpace, y: u32, column: u16) -> bool {
        match self.terminal.grid_ref(Self::point(space, y, column)) {
            Ok(grid_ref) => {
                let wide = grid_ref
                    .cell()
                    .ok()
                    .and_then(|cell| cell.wide().ok());
                matches!(wide, Some(CellWide::Narrow)) && graphemes(&grid_ref).is_empty()
            }
            Err(_) => true,
        }
    }

    fn build_line(&self, space: RowSpace, y: u32, columns: usize) -> RenderLine {
        let mut plain = String::with_capacity(columns);
        let mut runs = Vec::new();
        let mut column = 0usize;
        while column < columns {
            let Some(cell) = self.cell_at(space, y, column as u16) else {
                break;
            };
            let width = if cell.is_wide { 2 } else { 1 };
            if cell.is_wide_continuation {
                column += 1;
                continue;
            }
            plain.push_str(&cell.text);
            let starts_at = column;
            let mut text = cell.text.clone();
            column += width;
            while column < columns {
                let Some(next) = self.cell_at(space, y, column as u16) else {
                    break;
                };
                if next.is_wide
                    || next.is_wide_continuation
                    || next.fg != cell.fg
                    || next.bg != cell.bg
                    || next.bold != cell.bold
                    || next.inverse != cell.inverse
                {
                    break;
                }
                plain.push_str(&next.text);
                text.push_str(&next.text);
                column += 1;
            }
            let invisible_blank = text.chars().all(|ch| ch == ' ')
                && cell.bg == TerminalColor::Default
                && !cell.inverse;
            if !invisible_blank {
                runs.push(HistSpan {
                    text,
                    fg: cell.fg,
                    bg: cell.bg,
                    bold: cell.bold,
                    inverse: cell.inverse,
                    col: starts_at as i32,
                    cells: (column - starts_at) as i32,
                });
            }
        }
        let wrapped = self.row_wrapped_at(space, y);
        (plain, runs, wrapped)
    }
}

fn graphemes(grid_ref: &ghostty_vt::screen::GridRef<'_>) -> Vec<char> {
    let mut buf: Vec<char> = vec![' '; 8];
    loop {
        match grid_ref.graphemes(&mut buf) {
            Ok(len) => return buf[..len].to_vec(),
            Err(GhosttyError::OutOfSpace { required }) if required > buf.len() => {
                buf.resize(required, ' ');
            }
            Err(_) => return Vec::new(),
        }
    }
}

fn cell_text(grid_ref: &ghostty_vt::screen::GridRef<'_>) -> String {
    // An untouched cell carries no graphemes; XenTerm models it as a space so
    // plain-text extraction keeps its column alignment, matching the previous
    // engine.
    let chars = graphemes(grid_ref);
    if chars.is_empty() {
        " ".to_string()
    } else {
        chars.into_iter().collect()
    }
}

fn color(value: StyleColor) -> TerminalColor {
    match value {
        StyleColor::None => TerminalColor::Default,
        StyleColor::Palette(PaletteIndex(index)) => TerminalColor::Idx(index),
        StyleColor::Rgb(rgb) => TerminalColor::Rgb(rgb.r, rgb.g, rgb.b),
    }
}

impl TerminalEngine {
    pub(crate) fn display_offset(&self) -> usize {
        let Ok(scrollbar) = self.terminal.scrollbar() else {
            return 0;
        };
        let max = scrollbar.total.saturating_sub(scrollbar.len);
        max.saturating_sub(scrollbar.offset) as usize
    }

    pub(crate) fn set_display_offset(&mut self, offset: usize) {
        // Offset 0 is the live bottom. Ghostty's `Row` target is an absolute
        // position: pinning it to today's bottom row would leave the viewport
        // behind as new output lengthens the scrollback. `Bottom` keeps the
        // viewport active, so it follows output the way the caller expects.
        if offset == 0 {
            self.terminal.scroll_viewport(ScrollViewport::Bottom);
            return;
        }
        let Ok(scrollbar) = self.terminal.scrollbar() else {
            return;
        };
        let max = scrollbar.total.saturating_sub(scrollbar.len);
        let target = max.saturating_sub(offset as u64).min(max);
        self.terminal
            .scroll_viewport(ScrollViewport::Row(target as usize));
    }
    pub(crate) fn lines_evicted(&self) -> u64 {
        if self.alternate_screen() {
            self.normal_lines_evicted
        } else {
            self.lines_evicted_total
        }
    }

    /// Read native cells in the same oldest-first coordinates as selection.
    #[cfg(feature = "desktop")]
    pub(crate) fn row_at_abs(&self, index: usize) -> Option<TerminalRow<'_>> {
        let history = if self.alternate_screen() {
            0
        } else {
            self.history_len()
        };
        if index >= history + self.size().0 as usize {
            return None;
        }
        let (space, y) = if index < history {
            (RowSpace::History, index as u32)
        } else {
            (RowSpace::Active, (index - history) as u32)
        };
        Some(TerminalRow {
            engine: self,
            space,
            y,
        })
    }

    /// Oldest-first across native history and the visible grid.
    pub(crate) fn line_at_abs(&self, index: usize) -> Option<RenderLine> {
        let history = if self.alternate_screen() {
            0
        } else {
            self.history_len()
        };
        let (rows, columns) = self.size();
        if index >= history + rows as usize {
            return None;
        }
        if index < history {
            Some(self.build_line(RowSpace::History, index as u32, columns as usize))
        } else {
            Some(self.build_line(
                RowSpace::Active,
                (index - history) as u32,
                columns as usize,
            ))
        }
    }
}

impl TerminalEngine {
    /// Plain visible text, preserving printed spaces and joining wrapped rows.
    pub(crate) fn contents(&self) -> String {
        let (rows, cols) = self.size();
        let mut output = String::new();
        let mut wrapping = false;
        for row in 0..rows {
            // Preserve explicitly printed trailing spaces (shell prompts),
            // while omitting untouched cells at the end of the row.
            let used = (0..cols)
                .rev()
                .find(|&column| !self.cell_is_empty(RowSpace::Active, u32::from(row), column))
                .map_or(0, |last| last as usize + 1);
            let mut line = String::new();
            for column in 0..used as u16 {
                if let Some(cell) = self.cell(row, column) {
                    line.push_str(&cell.text);
                }
            }
            if wrapping && line.is_empty() {
                output.push('\n');
            } else {
                output.push_str(&line);
            }
            wrapping = self.row_wrapped(row);
            if !wrapping {
                output.push('\n');
            }
        }
        while output.ends_with('\n') {
            output.pop();
        }
        output
    }
}

impl TerminalEngine {
    /// Insert plain fixture rows into libghostty's native scrollback.
    ///
    /// Tests only: rebuilds the terminal by replaying bytes — history lines
    /// first (through a one-row screen so every line scrolls straight into the
    /// scrollback ring), then the live screen text that was there before.
    /// Soft-wrapped fixture rows are replayed without a line break so the
    /// grid marks them wrapped, exactly as they were given.
    pub(crate) fn seed_history(&mut self, lines: &[RenderLine]) {
        assert!(!self.alternate_screen());
        if lines.is_empty() {
            return;
        }
        for (_, spans, _) in lines {
            assert!(spans.is_empty(), "seed_history accepts plain test rows");
        }
        let (rows, cols) = self.size();
        let (cursor_row, cursor_col) = self.cursor_position();
        let live: Vec<String> = (0..rows)
            .map(|row| {
                let mut text = String::new();
                for column in 0..cols {
                    if let Some(cell) = self.cell(row, column) {
                        text.push_str(&cell.text);
                    }
                }
                text.trim_end().to_string()
            })
            .collect();

        // Replay into a one-row terminal: as lines scroll off that single row
        // they land in scrollback in the order written.
        let mut terminal = Terminal::new(Options {
            cols,
            rows: 1,
            max_scrollback: usize::MAX,
        })
        .expect("ghostty-vt: create terminal");
        terminal
            .set_scrollback_max_lines(Some(crate::terminal::MAX_HISTORY))
            .expect("ghostty-vt: set scrollback line limit");
        // Growing the screen back must not pull history rows back into the
        // viewport — the live rows below are replayed separately.
        terminal
            .set_resize_pull_scrollback(false)
            .expect("ghostty-vt: disable resize pull-scrollback");
        for (text, _, wrapped) in lines {
            terminal.vt_write(text.as_bytes());
            if !*wrapped {
                terminal.vt_write(b"\r\n");
            }
        }
        if lines.last().is_some_and(|(_, _, wrapped)| *wrapped) {
            terminal.vt_write(b"\r\n");
        }
        terminal.events().for_each(drop);
        let _ = terminal.resize(cols, rows, 0, 0);
        terminal.vt_write(b"\x1b[H");
        let mut first = true;
        for line in &live {
            if !first {
                terminal.vt_write(b"\r\n");
            }
            first = false;
            terminal.vt_write(line.as_bytes());
        }
        terminal.vt_write(format!("\x1b[{};{}H", cursor_row + 1, cursor_col + 1).as_bytes());
        terminal.events().for_each(drop);
        self.terminal = terminal;
        self.lines_evicted_total = 0;
        self.last_total_rows = 0;
        self.reset_history_counters();
        self.refresh_normal_history();
    }
}

impl TerminalEngine {
    /// Read text without allocating per-cell strings or reconstructing styles.
    /// Find and clipboard extraction need text, not display runs.
    pub(crate) fn text_line_at_abs(&self, index: usize) -> Option<(String, bool)> {
        let history = if self.alternate_screen() {
            0
        } else {
            self.history_len()
        };
        let (rows, columns) = self.size();
        if index >= history + rows as usize {
            return None;
        }
        let (space, y) = if index < history {
            (RowSpace::History, index as u32)
        } else {
            (RowSpace::Active, (index - history) as u32)
        };
        let mut text = String::with_capacity(columns as usize);
        for column in 0..columns {
            if let Some(cell) = self.cell_at(space, y, column) {
                if cell.is_wide_continuation {
                    continue;
                }
                text.push_str(&cell.text);
            }
        }
        Some((text, self.row_wrapped_at(space, y)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_column_terminal_keeps_its_geometry() {
        let mut engine = TerminalEngine::new(2, 1, 8);
        engine.process(b"A");
        assert_eq!(engine.size(), (2, 1));
        assert_eq!(engine.cell(0, 0).unwrap().contents(), "A");
        engine.resize(3, 1);
        assert_eq!(engine.size(), (3, 1));
    }

    #[test]
    fn wide_and_combining_text_uses_native_cell_layout() {
        let mut engine = TerminalEngine::new(2, 8, 8);
        engine.process("中e\u{301}".as_bytes());
        let wide = engine.cell(0, 0).unwrap();
        assert_eq!(wide.contents(), "中");
        assert!(wide.is_wide());
        assert!(engine.cell(0, 1).unwrap().is_wide_continuation());
        assert_eq!(engine.cell(0, 2).unwrap().contents(), "e\u{301}");
    }
    #[test]
    fn emoji_cluster_stays_in_one_wide_cell() {
        let mut engine = TerminalEngine::new(2, 8, 8);
        engine.process("👩\u{200d}💻".as_bytes());
        assert_eq!(engine.cell(0, 0).unwrap().contents(), "👩\u{200d}💻");
        assert!(engine.cell(0, 0).unwrap().is_wide());
        assert!(engine.cell(0, 1).unwrap().is_wide_continuation());
    }

    #[test]
    fn unicode_fixture_enters_native_history_without_changing_live_rows() {
        let mut engine = TerminalEngine::new(2, 8, 8);
        engine.process(b"live");
        engine.seed_history(&[("中e\u{301}".into(), Vec::new(), false)]);
        assert_eq!(engine.history_len(), 1);
        assert_eq!(
            engine.history_row(0).unwrap().cell(0).unwrap().contents(),
            "中"
        );
        assert_eq!(engine.cell(0, 0).unwrap().contents(), "l");
    }
}

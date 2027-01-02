use std::ops::Range;

use ratatui::buffer::Buffer as Screen;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;
use yoke_core::{Buffer, Rope};
use yoke_syntax::Highlights;

use crate::preview::has_room;
use crate::{Extent, Theme};

/// Stands before what the user writes to a model. It is only drawn.
const MARK: &str = "> ";

/// Beyond this, a line is scrolled by characters without measuring it all.
const LONG_LINE: usize = 10_000;

/// Wrapped lines start a new row at least this often, in characters. Rows can
/// then be found without measuring a long line from its start.
const SEGMENT: usize = 4_096;

/// Which part of the text is on screen.
pub struct View {
    /// The line at the top, and where in it the first row starts.
    top: usize,
    top_offset: usize,
    /// Characters skipped at the start of every line, without soft wrap.
    left: usize,
    text: Rect,
    /// The area with the line numbers.
    area: Rect,
    pub wrap: bool,
    pub tab: usize,
    numbers: bool,
    /// Whether a mark stands before the text.
    mark: bool,
    /// Whether the last column is for the scroll bar.
    bar: bool,
}

/// One row of text on screen, in characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Row {
    line: usize,
    start: usize,
    end: usize,
}

impl Default for View {
    fn default() -> Self {
        Self {
            top: 0,
            top_offset: 0,
            left: 0,
            text: Rect::ZERO,
            area: Rect::ZERO,
            wrap: false,
            tab: 4,
            numbers: true,
            mark: false,
            bar: true,
        }
    }
}

impl View {
    /// A view of a single line, without its number.
    pub fn single_line() -> Self {
        Self {
            numbers: false,
            bar: false,
            ..Self::default()
        }
    }

    /// A view without line numbers, but with the mark of the user's text.
    pub fn message() -> Self {
        Self {
            numbers: false,
            mark: true,
            ..Self::default()
        }
    }

    /// How many rows all the text needs, counted up to a limit.
    pub fn rows_needed(&mut self, buffer: &Buffer, width: u16, limit: usize) -> usize {
        self.text.width = self.text_width(buffer, width);
        let first = Some(self.row_at(buffer, 0));
        let rows = std::iter::successors(first, |&row| self.next(buffer, row));
        rows.take(limit).count()
    }

    /// How many columns are left of the text.
    fn gutter(&self, buffer: &Buffer, width: u16) -> u16 {
        let bar = u16::from(self.bar);
        if self.numbers {
            let digits = buffer.rope().len_lines().to_string().len() as u16;
            (digits + 2).min(width)
        } else if self.mark && has_room(width.saturating_sub(bar).into(), MARK.len()) {
            MARK.len() as u16
        } else {
            0
        }
    }

    fn text_width(&self, buffer: &Buffer, width: u16) -> u16 {
        let gutter = self.gutter(buffer, width);
        (width - gutter).saturating_sub(self.bar.into())
    }

    pub fn height(&self) -> usize {
        self.text.height.max(1).into()
    }

    fn width(&self) -> usize {
        usize::from(self.text.width).max(1)
    }

    pub fn area(&self) -> Rect {
        self.area
    }

    pub fn contains(&self, x: u16, y: u16) -> bool {
        self.area.contains((x, y).into())
    }

    /// Lays the screen out, then scrolls so that the cursor is visible.
    pub fn follow(&mut self, buffer: &Buffer, area: Rect, follow: bool) {
        self.area = area;
        self.text = Rect {
            x: area.x + self.gutter(buffer, area.width),
            width: self.text_width(buffer, area.width),
            ..area
        };
        let first = self.top_row(buffer);
        let mut top = first;
        if follow {
            let head = buffer.primary().head;
            let row = self.row_at(buffer, head);
            if row.start < top.start {
                top = row;
            } else if !self.rows(buffer, top).any(|r| r.start == row.start) {
                top = self.back(buffer, row, self.height() - 1);
            }
            if !self.wrap {
                self.follow_sideways(buffer, row.start, head);
            }
        }
        if self.wrap {
            self.left = 0;
        }
        // Kept as it is if nothing scrolled. Going back to the start of a row
        // at every change of the width would add up.
        if top.start != first.start || top.line != self.top {
            self.set_top(buffer, top);
        }
    }

    fn set_top(&mut self, buffer: &Buffer, top: Row) {
        self.top = top.line;
        self.top_offset = top.start - buffer.rope().line_to_char(top.line);
    }

    fn follow_sideways(&mut self, buffer: &Buffer, start: usize, head: usize) {
        let column = head - start;
        if column < self.left {
            self.left = column;
        }
        // A character is at most two columns wide, except a tab.
        let width = self.width();
        while self.left < column {
            let from = self.left.max(column.saturating_sub(width));
            let text = buffer.rope().slice(start + from..head).to_string();
            if from == self.left && self.columns(&text) < width {
                break;
            }
            self.left = (from + (column - from).div_ceil(4)).min(column);
        }
    }

    pub fn top_line(&self) -> usize {
        self.top
    }

    pub fn scroll(&mut self, buffer: &Buffer, rows: isize) {
        let mut top = self.top_row(buffer);
        if rows < 0 {
            top = self.back(buffer, top, rows.unsigned_abs());
        } else {
            for _ in 0..rows {
                top = self.next(buffer, top).unwrap_or(top);
            }
        }
        self.set_top(buffer, top);
    }

    // ---- scroll bar ----

    /// How many lines are above, on and below the screen. Wrapped lines count
    /// in part, as finding all their rows would mean measuring the whole text.
    fn extent(&self, buffer: &Buffer) -> Extent {
        let rope = buffer.rope();
        let first = self.top_row(buffer);
        let last = self.rows(buffer, first).last().unwrap_or(first);
        let lines = |line: usize, pos: usize| {
            let start = rope.line_to_char(line);
            let length = (buffer.line_end(line) - start).max(1);
            line as f64 + (pos - start) as f64 / length as f64
        };
        let above = lines(first.line, first.start);
        let end = if last.end == buffer.line_end(last.line) {
            (last.line + 1) as f64
        } else {
            lines(last.line, last.end)
        };
        Extent {
            above,
            on: end - above,
            below: rope.len_lines() as f64 - end,
        }
    }

    /// The last column, or nothing without one.
    pub fn scroll_bar(&self) -> Rect {
        let width = self.area.width.min(1);
        Rect {
            x: self.area.right() - width,
            width,
            ..self.area
        }
    }

    /// The handle of the scroll bar, or none if all the text is visible.
    pub fn handle(&self, buffer: &Buffer) -> Option<Rect> {
        self.extent(buffer).handle(self.scroll_bar())
    }

    /// Scrolls so that the handle starts at a row of the screen.
    pub fn move_handle(&mut self, buffer: &Buffer, y: u16) {
        let Some(above) = self.extent(buffer).above_at(self.scroll_bar(), y) else {
            return;
        };
        let line = (above as usize).min(buffer.rope().len_lines() - 1);
        let start = buffer.rope().line_to_char(line);
        let length = (buffer.line_end(line) - start) as f64;
        let top = self.row_at(buffer, start + (above.fract() * length) as usize);
        self.set_top(buffer, top);
    }

    // ---- rows ----

    fn top_row(&self, buffer: &Buffer) -> Row {
        let line = self.top.min(buffer.rope().len_lines() - 1);
        let start = buffer.rope().line_to_char(line) + self.top_offset;
        self.row_at(buffer, start.min(buffer.line_end(line)))
    }

    /// The rows on screen when `top` is the first.
    fn rows<'a>(&'a self, buffer: &'a Buffer, top: Row) -> impl Iterator<Item = Row> + 'a {
        std::iter::successors(Some(top), |&row| self.next(buffer, row)).take(self.height())
    }

    fn row_at(&self, buffer: &Buffer, pos: usize) -> Row {
        let rope = buffer.rope();
        let line = rope.char_to_line(pos);
        let start = rope.line_to_char(line);
        let end = buffer.line_end(line);
        if !self.wrap {
            return Row { line, start, end };
        }
        let mut row = self.row_from(buffer, line, segment(buffer, start, pos));
        while row.end <= pos && row.end < end {
            row = self.row_from(buffer, line, row.end);
        }
        row
    }

    /// The wrapped row that starts at `start`.
    fn row_from(&self, buffer: &Buffer, line: usize, start: usize) -> Row {
        let rope = buffer.rope();
        let line_start = rope.line_to_char(line);
        let line_end = buffer.line_end(line);
        // Leave a column for a cursor at the end of a line.
        let width = self.width().saturating_sub(1).max(1);
        let most = start.saturating_add(enough(width));
        let mut next = line_start + ((start - line_start) / SEGMENT + 1) * SEGMENT;
        if next <= most {
            next = buffer.boundary(next);
            if next == start {
                // The segment started late, to keep a character whole.
                next += SEGMENT;
            }
        }
        let limit = next.min(line_end);
        let read = most.min(limit);
        let text = rope.slice(start..read).to_string();
        let (mut column, mut at, mut space) = (0, start, None);
        for g in text.graphemes(true) {
            column += self.shown(g, column).width();
            if column > width && at > start {
                let end = space.unwrap_or(at);
                return Row { line, start, end };
            }
            at += g.chars().count();
            if g.chars().all(char::is_whitespace) {
                space = Some(at);
            }
        }
        if at < limit {
            // Do not end the row inside a character.
            at = buffer.boundary(at);
        }
        Row {
            line,
            start,
            end: at,
        }
    }

    fn next(&self, buffer: &Buffer, row: Row) -> Option<Row> {
        if row.end < buffer.line_end(row.line) {
            return Some(self.row_from(buffer, row.line, row.end));
        }
        let line = row.line + 1;
        (line < buffer.rope().len_lines())
            .then(|| self.row_at(buffer, buffer.rope().line_to_char(line)))
    }

    /// The row some way before another, or the first row.
    fn back(&self, buffer: &Buffer, mut row: Row, mut count: usize) -> Row {
        let rope = buffer.rope();
        if !self.wrap {
            let line = row.line.saturating_sub(count);
            return self.row_at(buffer, rope.line_to_char(line));
        }
        while count > 0 {
            let line_start = rope.line_to_char(row.line);
            if row.start == line_start {
                if row.line == 0 {
                    break;
                }
                row = self.row_at(buffer, buffer.line_end(row.line - 1));
                count -= 1;
                continue;
            }
            // Find the rows before this one in the same segment, all at once.
            let mut before = Vec::new();
            let mut at = self.row_at(buffer, segment(buffer, line_start, row.start - 1));
            while at.start < row.start {
                before.push(at);
                at = self.row_from(buffer, at.line, at.end);
            }
            let steps = count.min(before.len());
            row = before[before.len() - steps];
            count -= steps;
        }
        row
    }

    // ---- moving up and down ----

    /// The column that a cursor should keep as it moves up or down.
    pub fn column(&self, buffer: &Buffer, pos: usize) -> usize {
        let row = self.row_at(buffer, pos);
        if pos - row.start > LONG_LINE {
            return pos - row.start;
        }
        self.columns(&buffer.rope().slice(row.start..pos).to_string())
    }

    /// The column of a position, counted from the start of its line.
    pub fn line_column(&self, rope: &Rope, pos: usize) -> usize {
        let start = rope.line_to_char(rope.char_to_line(pos));
        if pos - start > LONG_LINE {
            return pos - start;
        }
        self.columns(&rope.slice(start..pos).to_string())
    }

    /// Where a cursor goes when it moves by some rows, keeping its column.
    pub fn vertical(&self, buffer: &Buffer, pos: usize, rows: isize, column: usize) -> usize {
        let from = self.row_at(buffer, pos);
        let to = if rows < 0 {
            self.back(buffer, from, rows.unsigned_abs())
        } else if self.wrap {
            (0..rows).fold(from, |row, _| self.next(buffer, row).unwrap_or(row))
        } else {
            let last = buffer.rope().len_lines() - 1;
            let line = from.line.saturating_add_signed(rows).min(last);
            self.row_at(buffer, buffer.rope().line_to_char(line))
        };
        if to == from {
            return pos;
        }
        if column > LONG_LINE {
            return buffer.boundary(to.start + column).min(to.end);
        }
        self.at_column(buffer, to, to.start, column)
    }

    /// The position in a row at some column, counted from `start`.
    fn at_column(&self, buffer: &Buffer, row: Row, start: usize, target: usize) -> usize {
        let limit = start.saturating_add(enough(target)).min(row.end);
        let text = buffer.rope().slice(start..limit).to_string();
        // The end of a wrapped row belongs to the next one.
        let wrapped = row.end < buffer.line_end(row.line);
        let (mut column, mut position) = (0, start);
        for g in text.graphemes(true) {
            column += self.shown(g, column).width();
            let next = position + g.chars().count();
            if column > target || wrapped && next >= row.end {
                break;
            }
            position = next;
        }
        position
    }

    /// The text position under a place on the screen.
    pub fn position(&self, buffer: &Buffer, x: u16, y: u16) -> usize {
        let down = usize::from(y.saturating_sub(self.text.y));
        let top = self.top_row(buffer);
        let row = self.rows(buffer, top).take(down + 1).last().unwrap_or(top);
        let start = (row.start + self.left).min(row.end);
        let column = usize::from(x.saturating_sub(self.text.x));
        self.at_column(buffer, row, start, column)
    }

    /// The bytes on screen, which are all that need colours.
    pub fn visible_bytes(&self, buffer: &Buffer) -> Range<usize> {
        let rope = buffer.rope();
        let first = self.top_row(buffer);
        let last = self.rows(buffer, first).last().unwrap_or(first);
        if self.wrap {
            return rope.char_to_byte(first.start)..rope.char_to_byte(last.end);
        }
        if first == last || first.end - first.start > LONG_LINE {
            let start = (first.start + self.left).min(rope.len_chars());
            let end = (start + 2 * self.width()).min(rope.len_chars());
            let end = if first == last {
                end
            } else {
                end.max(last.start)
            };
            return rope.char_to_byte(start)..rope.char_to_byte(end);
        }
        rope.char_to_byte(first.start)..rope.line_to_byte(last.line + 1)
    }

    // ---- drawing ----

    /// Draws the text, and returns where the cursor goes if it is on screen.
    /// `found` holds the byte ranges of search matches, in order.
    pub fn draw(
        &self,
        screen: &mut Screen,
        buffer: &Buffer,
        colours: &Highlights,
        found: &[Range<usize>],
        theme: &Theme,
    ) -> Option<(u16, u16)> {
        let rope = buffer.rope();
        screen.set_style(self.area, theme.text);
        let current = rope.char_to_line(buffer.primary().head);
        let gutter = usize::from(self.text.x - self.area.x);
        let mut cursor = None;
        let rows = self.rows(buffer, self.top_row(buffer));
        for (row, y) in rows.zip(self.text.y..self.text.bottom()) {
            if self.numbers && row.line == current {
                let area = Rect {
                    y,
                    height: 1,
                    ..self.text
                };
                screen.set_style(area, theme.current_line);
            }
            if self.numbers && row.start == rope.line_to_char(row.line) {
                let number = format!("{:>w$} ", row.line + 1, w = gutter.saturating_sub(1));
                let style = if row.line == current {
                    theme.current_number
                } else {
                    theme.dim
                };
                screen.set_stringn(self.area.x, y, number, gutter, style);
            }
            if self.mark && row.start == 0 {
                screen.set_stringn(self.area.x, y, MARK, gutter, theme.dim);
            }
            if let Some(at) = self.draw_row(screen, buffer, colours, found, theme, row, y) {
                cursor = Some(at);
            }
        }
        cursor
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_row(
        &self,
        screen: &mut Screen,
        buffer: &Buffer,
        colours: &Highlights,
        found: &[Range<usize>],
        theme: &Theme,
        row: Row,
        y: u16,
    ) -> Option<(u16, u16)> {
        let rope = buffer.rope();
        let width = usize::from(self.text.width);
        let start = (row.start + self.left).min(row.end);
        let limit = start.saturating_add(enough(width)).min(row.end);
        let text = rope.slice(start..limit).to_string();
        let first_byte = rope.char_to_byte(start);
        let mut styles = vec![Style::new(); text.len()];
        for (span, kind) in &colours.spans {
            let from = span.start.saturating_sub(first_byte).min(text.len());
            let to = span.end.saturating_sub(first_byte).min(text.len());
            if from < to {
                styles[from..to].fill(theme.kind(*kind));
            }
        }
        let from = found.partition_point(|m| m.end <= first_byte);
        let last_byte = first_byte + text.len();
        for m in found[from..].iter().take_while(|m| m.start < last_byte) {
            let here = m.start.max(first_byte) - first_byte..m.end.min(last_byte) - first_byte;
            for style in &mut styles[here] {
                *style = style.patch(theme.found);
            }
        }
        // Selections are in order, so most can be passed over quickly.
        let all = buffer.selections();
        let from = all.partition_point(|s| s.range().end < start);
        let here = all[from..].iter().take_while(|s| s.range().start <= limit);
        for s in here.clone() {
            let range = s.range();
            let from = range.start.clamp(start, limit);
            let to = range.end.clamp(start, limit);
            for style in &mut styles
                [rope.char_to_byte(from) - first_byte..rope.char_to_byte(to) - first_byte]
            {
                *style = style.patch(theme.selection);
            }
        }

        let (mut column, mut position) = (0, start);
        let mut stops = Vec::new();
        for (byte, g) in text.grapheme_indices(true) {
            if column >= width {
                break;
            }
            stops.push((position, column));
            let symbol = self.shown(g, column);
            let x = self.text.x + column as u16;
            screen.set_stringn(x, y, &symbol, width - column, styles[byte]);
            column += symbol.width();
            position += g.chars().count();
        }
        // A wrapped row's end is the start of the next.
        if position == buffer.line_end(row.line) && column < width {
            stops.push((position, column));
            // Show that a selection includes the end of the line.
            let covers = |s: &yoke_core::Selection| s.range().contains(&position);
            let at = (self.text.x + column as u16, y);
            if here.clone().any(covers)
                && let Some(cell) = screen.cell_mut(at)
            {
                cell.set_style(theme.selection);
            }
        }
        // Mark cursors last, so that text does not cover them.
        let mut cursor = None;
        for s in here {
            let Ok(stop) = stops.binary_search_by_key(&s.head, |stop| stop.0) else {
                continue;
            };
            let at = (self.text.x + stops[stop].1 as u16, y);
            if *s == buffer.primary() {
                cursor = Some(at);
            } else if let Some(cell) = screen.cell_mut(at) {
                cell.modifier.toggle(Modifier::REVERSED);
            }
        }
        cursor
    }

    /// How one character appears at a column.
    fn shown(&self, grapheme: &str, column: usize) -> String {
        shown_at(grapheme, column, self.tab)
    }

    fn columns(&self, text: &str) -> usize {
        text.graphemes(true)
            .fold(0, |c, g| c + self.shown(g, c).width())
    }
}

/// How many characters to read to fill some columns. More than fits, as
/// combining marks take no columns.
fn enough(columns: usize) -> usize {
    columns.saturating_mul(4).saturating_add(8)
}

/// The start of the segment of a line that holds a position.
fn segment(buffer: &Buffer, line_start: usize, pos: usize) -> usize {
    let start = |number: usize| match number {
        0 => line_start,
        n => buffer.boundary(line_start + n * SEGMENT),
    };
    let number = (pos - line_start) / SEGMENT;
    let found = start(number);
    // It starts late if that keeps a character whole.
    if found > pos {
        start(number - 1)
    } else {
        found
    }
}

/// How one character appears at a column, where a tab fills to the next stop.
pub(crate) fn shown_at(grapheme: &str, column: usize, tab: usize) -> String {
    if grapheme == "\t" {
        return " ".repeat(tab - column % tab);
    }
    shown(grapheme)
}

/// How one character appears. Never contains a control character.
pub(crate) fn shown(grapheme: &str) -> String {
    // The last two are line ends, but no control characters.
    let is_control = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    if grapheme.width() > 0 && !grapheme.contains(is_control) {
        return grapheme.to_owned();
    }
    grapheme
        .chars()
        .map(|c| match c {
            '\0'..='\x1f' => char::from_u32(0x2400 + c as u32).unwrap_or('·'),
            '\x7f' => '␡',
            // Other controls, and marks with nothing to attach to.
            _ => '·',
        })
        .collect()
}

/// Text from outside, such as a file name, made safe to show.
pub fn printable(text: &str) -> String {
    text.graphemes(true).map(shown).collect()
}

/// Text from outside, made safe to paste elsewhere: only tabs and line ends
/// stay, and other control characters look as they do on the screen.
pub fn copyable(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut safe = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\t' | '\n' => safe.push(c),
            // These change the direction of text, which can make a command
            // look like another one.
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => safe.push('·'),
            c if c.is_control() => safe += &shown(c.encode_utf8(&mut [0; 4])),
            c => safe.push(c),
        }
    }
    safe
}

#[cfg(test)]
mod tests;

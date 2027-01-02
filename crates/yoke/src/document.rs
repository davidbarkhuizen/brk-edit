use std::ops::Range;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use yoke_core::{Buffer, Format, Indent, Rope, Selection};
use yoke_syntax::{Highlights, Language, Request};
use yoke_tui::{View, printable};
use yoke_workspace::{Contents, Details, Fingerprint, Loaded};

use crate::app::{Dialog, Page, Preview};
use crate::disk::Id;

/// Unsaved text is copied this long after the last edit...
const AFTER_EDIT: Duration = Duration::from_secs(1);
/// ...or this long after the first one that is not in a copy.
const AT_LEAST: Duration = Duration::from_secs(8);

/// An open file, or text that has no file yet.
pub struct Document {
    pub id: Id,
    pub path: Option<PathBuf>,
    /// Tells apart documents without a file.
    pub number: usize,
    pub buffer: Buffer,
    pub view: View,
    /// Whether the view should move to show the cursor.
    pub follow: bool,

    /// The contents that the file has, if known.
    pub saved: Option<u64>,
    pub print: Fingerprint,
    /// The file was deleted.
    pub gone: bool,
    /// The file and the buffer have both changed.
    pub conflict: bool,
    /// Bytes that are not text were replaced, so saving would lose them.
    pub lossy: bool,
    /// The contents now being saved.
    pub saving: Option<u64>,
    /// Where the file was, if it was renamed before the save was answered.
    pub moved_from: Option<PathBuf>,
    pub save_again: bool,
    pub check_due: Option<Instant>,

    pub bom: bool,
    pub crlf: bool,
    pub indent: Indent,

    pub preview: Option<Preview>,
    /// This is a dialog, and the text is the message being written.
    pub dialog: Option<Box<Dialog>>,
    pub colours: Highlights,
    pub painter: Option<Sender<Request>>,
    /// The version and bytes that colours were last requested for.
    asked: Option<(u64, Range<usize>)>,

    /// The buffer version last looked at by `notice_edits`.
    noticed: u64,
    first_edit: Option<Instant>,
    last_edit: Option<Instant>,
    /// The contents in the recovery copy.
    pub kept: Option<u64>,

    /// The columns that cursors keep as they move up and down.
    columns: Option<(Vec<Selection>, Vec<usize>)>,
}

impl Document {
    pub fn new(id: Id, text: Rope, indent: Indent) -> Self {
        let buffer = Buffer::new(text);
        Self {
            id,
            path: None,
            number: 1,
            saved: Some(buffer.contents()),
            buffer,
            view: View::default(),
            follow: true,
            print: Fingerprint::Absent,
            gone: false,
            conflict: false,
            lossy: false,
            saving: None,
            moved_from: None,
            save_again: false,
            check_due: None,
            bom: false,
            crlf: false,
            indent,
            preview: None,
            dialog: None,
            colours: Highlights::default(),
            painter: None,
            asked: None,
            noticed: 0,
            first_edit: None,
            last_edit: None,
            kept: None,
            columns: None,
        }
    }

    /// Takes over what is known of a file, but not its text.
    pub fn describe(&mut self, loaded: &Loaded, format: Format) {
        self.print = loaded.print;
        self.bom = loaded.bom;
        self.lossy = loaded.lossy;
        self.lay_out(format);
    }

    pub fn lay_out(&mut self, format: Format) {
        self.crlf = format.crlf;
        self.indent = format.indent.unwrap_or(self.indent);
    }

    pub fn modified(&self) -> bool {
        if let Some(dialog) = &self.dialog {
            // What was pasted may be nowhere else.
            return !self.is_empty() || dialog.has_pasted();
        }
        self.gone || self.saved != Some(self.buffer.contents())
    }

    pub fn is_empty(&self) -> bool {
        self.buffer.rope().len_chars() == 0
    }

    /// Whether there is more in it than on disk, or on its way there.
    pub fn is_held(&self) -> bool {
        self.modified() || self.saving.is_some() || self.conflict
    }

    /// Whether the user has changed nothing since it was saved, also if the
    /// file is gone.
    pub fn is_as_saved(&self) -> bool {
        self.saving.is_none() && self.saved == Some(self.buffer.contents())
    }

    /// Whether opening a file may take this document's place.
    pub fn is_unused(&self) -> bool {
        let empty = self.buffer.rope().len_chars() == 0;
        self.path.is_none() && self.dialog.is_none() && self.buffer.version() == 0 && empty
    }

    /// Safe to show. May be the same as another document's.
    pub fn name(&self) -> String {
        if let Some(dialog) = &self.dialog {
            let mark = if dialog.is_waiting() { "? " } else { "" };
            return format!("{mark}{}", dialog.title());
        }
        match &self.path {
            Some(path) => {
                let name = path.file_name().unwrap_or(path.as_os_str());
                printable(&name.to_string_lossy())
            }
            None if self.number == 1 => "untitled".into(),
            None => format!("untitled {}", self.number),
        }
    }

    /// The page of the preview or the dialog.
    pub fn page(&mut self) -> Option<&mut Page> {
        match &mut self.dialog {
            Some(dialog) => Some(&mut dialog.page),
            None => self.preview.as_mut().map(|preview| &mut preview.page),
        }
    }

    pub fn line_ending(&self) -> &'static str {
        if self.crlf { "\r\n" } else { "\n" }
    }

    pub fn details(&self) -> Details {
        Details {
            path: self.path.clone(),
            contents: Contents::Text,
            bom: self.bom,
            print: self.print,
        }
    }

    // ---- editing ----

    pub fn new_line(&mut self) {
        let ending = self.line_ending();
        self.buffer.insert_each(|rope, selection| {
            let start = selection.range().start;
            let line = rope.line_to_char(rope.char_to_line(start));
            let blank = rope.slice(line..start).chars();
            let indent: String = blank.take_while(|c| matches!(c, ' ' | '\t')).collect();
            format!("{ending}{indent}")
        });
    }

    /// Indents whole lines if several are selected. Otherwise fills up to the
    /// next stop at each cursor.
    pub fn indent(&mut self) {
        let rope = self.buffer.rope();
        let several = |s: &Selection| {
            let range = s.range();
            rope.char_to_line(range.start) != rope.char_to_line(range.end)
        };
        let unit = match self.indent {
            Indent::Tabs => "\t".to_owned(),
            Indent::Spaces(width) => " ".repeat(width),
        };
        if self.buffer.selections().iter().any(several) {
            self.buffer.indent(&unit);
            return;
        }
        let (indent, view) = (self.indent, &self.view);
        self.buffer.insert_each(|rope, selection| {
            let Indent::Spaces(width) = indent else {
                return "\t".to_owned();
            };
            let column = view.line_column(rope, selection.range().start);
            " ".repeat(width - column % width)
        });
    }

    pub fn outdent(&mut self) {
        let width = match self.indent {
            Indent::Tabs => self.view.tab,
            Indent::Spaces(width) => width,
        };
        self.buffer.outdent(width);
    }

    // ---- moving ----

    /// Moves every cursor up or down by rows on screen.
    pub fn move_rows(&mut self, rows: isize, extend: bool) {
        let selections = self.buffer.selections();
        let columns = match self.columns.take() {
            Some((at, columns)) if at == selections => columns,
            _ => selections
                .iter()
                .map(|s| self.view.column(&self.buffer, s.head))
                .collect(),
        };
        let heads: Vec<usize> = selections
            .iter()
            .zip(&columns)
            .map(|(s, &column)| self.view.vertical(&self.buffer, s.head, rows, column))
            .collect();
        self.buffer.move_heads(&heads, extend);
        // Cursors that met have been joined.
        if self.buffer.selections().len() == columns.len() {
            self.columns = Some((self.buffer.selections().to_vec(), columns));
        }
    }

    /// Adds a cursor in the row above the first, or below the last.
    pub fn add_cursor(&mut self, below: bool) {
        let all = self.buffer.selections();
        let from = if below { all[all.len() - 1] } else { all[0] };
        // The others may be on lines too short to reach the column.
        let columns = all.iter().map(|s| self.view.column(&self.buffer, s.head));
        let column = columns.max().unwrap_or(0);
        let rows = if below { 1 } else { -1 };
        let to = self.view.vertical(&self.buffer, from.head, rows, column);
        if to != from.head {
            self.buffer.add_selection(Selection::at(to));
        }
    }

    // ---- colours ----

    /// Requests colours for what is on screen, if that has changed.
    /// Returns false if the highlighter has failed.
    pub fn ask_for_colours(&mut self) -> bool {
        let edits = self.buffer.take_edits();
        for edit in &edits {
            self.colours.adjust(edit);
        }
        let Some(painter) = &self.painter else {
            return true;
        };
        let wanted = (self.buffer.version(), self.view.visible_bytes(&self.buffer));
        if self.asked.as_ref() == Some(&wanted) {
            return true;
        }
        let request = Request {
            version: wanted.0,
            rope: self.buffer.rope().clone(),
            edits,
            range: wanted.1.clone(),
        };
        let working = painter.send(request).is_ok();
        if !working {
            self.painter = None;
        }
        self.asked = Some(wanted);
        working
    }

    pub fn language(&self) -> Option<Language> {
        Language::from_path(self.path.as_ref()?)
    }

    pub fn set_painter(&mut self, painter: Option<Sender<Request>>) {
        self.painter = painter;
        self.asked = None;
        self.colours = Highlights::default();
        // A new highlighter starts from the current text.
        self.buffer.take_edits();
    }

    // ---- recovery ----

    pub fn notice_edits(&mut self, now: Instant) {
        if self.noticed != self.buffer.version() {
            self.noticed = self.buffer.version();
            self.keep_soon(now);
        }
    }

    pub fn keep_soon(&mut self, now: Instant) {
        self.first_edit.get_or_insert(now);
        self.last_edit = Some(now);
    }

    /// When the recovery copy must be brought up to date.
    pub fn keep_due(&self) -> Option<Instant> {
        Some((self.last_edit? + AFTER_EDIT).min(self.first_edit? + AT_LEAST))
    }

    /// The copy names the wrong file, or describes an older one.
    pub fn copy_is_outdated(&mut self) {
        self.kept = self.kept.map(|_| u64::MAX);
    }

    /// The text is now all there is, so it needs a copy.
    pub fn file_deleted(&mut self, now: Instant) {
        self.print = Fingerprint::Absent;
        self.gone = true;
        self.keep_soon(now);
    }

    /// The buffer is another one, whose versions begin again.
    pub fn replaced(&mut self) {
        self.noticed = u64::MAX;
        self.copy_is_outdated();
    }

    pub fn copy_is_current(&mut self) {
        self.first_edit = None;
        self.last_edit = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yoke_core::Motion;
    use yoke_tui::ratatui::layout::Rect;

    fn document(text: &str) -> Document {
        let mut document = Document::new(1, Rope::from_str(text), Indent::Spaces(4));
        let area = Rect::new(0, 0, 40, 10);
        document.view.follow(&document.buffer, area, true);
        document
    }

    fn text(document: &Document) -> String {
        document.buffer.rope().to_string()
    }

    #[test]
    fn new_lines_keep_the_indentation_and_line_ending() {
        let mut d = document("  \ta\r\n");
        d.crlf = true;
        d.buffer
            .set_selections(vec![Selection::at(1), Selection::at(4)]);
        d.new_line();
        assert_eq!(text(&d), " \r\n  \ta\r\n  \t\r\n");
    }

    #[test]
    fn tab_fills_to_the_next_stop_or_indents_lines() {
        let mut d = document("ab\ncd\n");
        d.buffer
            .set_selections(vec![Selection::at(1), Selection::at(3)]);
        d.indent();
        assert_eq!(text(&d), "a   b\n    cd\n");
        d.buffer.select_all();
        d.indent();
        assert_eq!(text(&d), "    a   b\n        cd\n");
        d.outdent();
        d.outdent();
        assert_eq!(text(&d), "a   b\ncd\n");
        d.indent = Indent::Tabs;
        d.buffer.set_selections(vec![Selection::at(0)]);
        d.indent();
        assert_eq!(text(&d), "\ta   b\ncd\n");
    }

    #[test]
    fn tab_stops_are_counted_in_columns() {
        for (before, spaces) in [("日", 2), ("日本", 4), ("e\u{301}", 3), ("\ta", 3)] {
            let mut d = document(before);
            d.buffer.move_all(Motion::FileEnd, false);
            d.indent();
            assert_eq!(text(&d), before.to_owned() + &" ".repeat(spaces));
        }
    }

    #[test]
    fn moving_past_a_short_line_keeps_the_column() {
        let mut d = document("long line\nab\nlong line\n");
        d.buffer.set_selections(vec![Selection::at(7)]);
        d.move_rows(1, false);
        assert_eq!(d.buffer.primary().head, 12);
        d.move_rows(1, false);
        assert_eq!(d.buffer.primary().head, 20);
        d.buffer.move_all(Motion::Left, false);
        d.move_rows(-2, false);
        assert_eq!(d.buffer.primary().head, 6);
    }

    #[test]
    fn cursors_added_past_a_short_line_keep_the_column() {
        let mut d = document("long line\nab\nlong line\n");
        d.buffer.set_selections(vec![Selection::at(7)]);
        for _ in 0..3 {
            d.add_cursor(true);
        }
        let heads: Vec<_> = d.buffer.selections().iter().map(|s| s.head).collect();
        assert_eq!(heads, [7, 12, 20, 23]);
        d.buffer.single_cursor();
        d.add_cursor(false);
        assert_eq!(d.buffer.primary().head, 13);
    }

    #[test]
    fn copies_are_due_soon_even_while_typing() {
        let mut d = document("");
        let start = Instant::now();
        assert_eq!(d.keep_due(), None);
        for second in 0..20 {
            d.buffer.insert("a");
            d.notice_edits(start + Duration::from_millis(second * 500));
        }
        assert_eq!(d.keep_due(), Some(start + AT_LEAST));
        d.copy_is_current();
        assert_eq!(d.keep_due(), None);
        d.buffer.insert("a");
        d.notice_edits(start);
        assert_eq!(d.keep_due(), Some(start + AFTER_EDIT));
    }
}

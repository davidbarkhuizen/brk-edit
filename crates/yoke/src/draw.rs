use std::ops::Range;
use std::path::Path;

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
use yoke_tui::ratatui::Frame;
use yoke_tui::ratatui::buffer::Buffer as Screen;
use yoke_tui::ratatui::layout::Rect;
use yoke_tui::ratatui::style::Style;
use yoke_tui::ratatui::widgets::{Block, Clear, Widget};
use yoke_tui::{Theme, folded, printable};

use yoke_tui::ratatui::style::Modifier;
use yoke_workspace::LineMatch;
use yoke_workspace::tree::Kind;

use crate::app::{
    AttachedRow, Dialog, Edges, Focus, Page, ROWS, Results, Row, Side, Tree, below, tree_moves,
};
use crate::document::Document;
use crate::prompt::{FindBar, Menu, Prompt};

/// Rows of a list above the bottom line.
const LIST: u16 = 12;

/// Everything the screen shows.
pub struct Scene<'a> {
    pub documents: &'a mut [Document],
    pub current: usize,
    pub prompt: Option<&'a mut Prompt>,
    pub notice: &'a str,
    /// One is open in the tree, even if that is hidden.
    pub workspace: Option<&'a Path>,
    /// Comes first in the status bar while there is no notice, or is empty.
    pub request: &'a str,
    pub theme: &'a Theme,
    /// Matches to mark, by byte range.
    pub found: &'a [Range<usize>],
    pub summary: &'a str,
    pub focus: Focus,
    pub tree: Option<&'a mut Tree>,
    pub results: Option<&'a mut Results>,
    pub edges: &'a Edges,
}

/// Where things are, for the mouse.
#[derive(Default)]
pub struct Places {
    pub tab_row: u16,
    pub tabs: Vec<(Range<u16>, usize)>,
    pub tree: Rect,
    /// The last column of the tree, if that can be moved.
    pub tree_edge: Option<Rect>,
    /// The columns of the window.
    pub window: u16,
    /// The text and its preview together.
    pub text: Rect,
    pub preview: Option<Rect>,
    /// What divides them, if both are there.
    pub edge: Option<Rect>,
    /// The mark that says there are more messages below.
    pub more: Option<Rect>,
    /// The crosses that remove an attachment, and the numbers of those.
    pub crosses: Vec<(Rect, u64)>,
    /// The handle of the scroll bar.
    pub handle: Option<Rect>,
    pub results: Rect,
    pub menu: Option<MenuPlace>,
}

pub struct MenuPlace {
    /// All of it, with its border.
    pub area: Rect,
    pub items: Rect,
}

pub fn draw(frame: &mut Frame, scene: Scene) -> Places {
    let area = frame.area();
    let theme = scene.theme;
    let line = |y| Rect {
        y,
        height: 1.min(area.height),
        ..area
    };
    let bottom = line(area.bottom().saturating_sub(1));
    // A second line for the bar must not hide text.
    let two_lines = matches!(
        scene.prompt,
        Some(Prompt::Find(FindBar {
            replacement: Some(_),
            ..
        }))
    );
    let mut text = Rect {
        y: area.y + 1.min(area.height),
        height: area.height.saturating_sub(if two_lines { 3 } else { 2 }),
        ..area
    };
    let screen = frame.buffer_mut();
    let mut places = Places {
        tab_row: area.y,
        window: area.width,
        tabs: draw_tabs(screen, line(area.y), scene.documents, scene.current, theme),
        ..Places::default()
    };
    if let Some(tree) = scene.tree {
        let width = scene.edges.tree_width(area.width);
        places.tree = Rect { width, ..text };
        // In a very narrow window, the tree has no columns.
        places.tree_edge = tree_moves(area.width).then(|| Rect {
            x: places.tree.right() - 1,
            width: 1,
            ..places.tree
        });
        text.x += width;
        text.width -= width;
        draw_tree(screen, places.tree, tree, scene.focus == Focus::Tree, theme);
        if let Some(edge) = places.tree_edge
            && scene.edges.stands_out(Side::Tree)
        {
            for y in edge.top()..edge.bottom() {
                screen.set_string(edge.x, y, "┃", theme.text);
            }
        }
    }
    if let Some(results) = scene.results {
        let height = text.height * 2 / 5;
        text.height -= height;
        let title = Rect {
            y: text.bottom(),
            height: height.min(1),
            ..text
        };
        places.results = Rect {
            y: title.bottom(),
            height: height.saturating_sub(1),
            ..text
        };
        let focused = scene.focus == Focus::Results;
        if height > 0 {
            fill(screen, title, &results.title(), theme.bar);
            draw_results(screen, places.results, results, focused, theme);
        }
    }

    let document = &mut scene.documents[scene.current];
    places.text = text;
    let focused = scene.focus == Focus::Preview;
    let mut between = Rect::default();
    let mut has_rows = false;
    let (source, beside) = if let Some(dialog) = &document.dialog {
        let limit = Dialog::most_rows(text);
        let rows = (document.view).rows_needed(&document.buffer, text.width, limit);
        let attached = dialog.attached_rows();
        let [header, messages, line, below, message] = Dialog::places(text, rows, attached.len());
        places.crosses = draw_attached(screen, below, &attached, theme);
        has_rows = !below.is_empty();
        if !header.is_empty() {
            let mut rest = header;
            if let Some(text) = dialog.mark() {
                let mark = Rect {
                    width: header.width.min(text.len() as u16),
                    ..header
                };
                fill(screen, mark, &text, theme.warning);
                rest.x += mark.width;
                rest.width -= mark.width;
            }
            let shown = dialog.header(scene.workspace);
            if shown.width() > usize::from(rest.width) && rest.width > 0 {
                // An amount that is cut off would look like a smaller one.
                rest.width -= 1;
                let end = Rect {
                    x: rest.right(),
                    width: 1,
                    ..rest
                };
                fill(screen, end, "…", theme.bar);
            }
            fill(screen, rest, &shown, theme.bar);
        }
        between = line;
        (Some(message), Some(messages))
    } else if document.preview.is_some() {
        scene.edges.split(text, focused)
    } else {
        (Some(text), None)
    };
    let text = source.unwrap_or(text);
    let (area_before, line_before) = (document.view.area(), document.view.top_line());
    document
        .view
        .follow(&document.buffer, text, document.follow);
    let mut cursor = None;
    // Styles of a covered text would show through.
    if source.is_some() {
        cursor = document.view.draw(
            screen,
            &document.buffer,
            &document.colours,
            scene.found,
            theme,
        );
        places.handle = document.view.handle(&document.buffer);
        draw_handle(screen, places.handle, theme);
    }
    if scene.focus != Focus::Editor {
        cursor = None;
    }
    let mut link = None;
    if let Some(preview) = &mut document.preview {
        let line = document.view.top_line();
        if text != area_before {
            preview.source_moved(line_before, line);
        }
        if !focused || preview.is_new() {
            preview.follow(line);
        }
        if let Some(mut area) = beside {
            if source.is_some() {
                let stands_out = scene.edges.stands_out(Side::Preview);
                let line = if stands_out { "┃ " } else { "│ " };
                let bright = focused || stands_out;
                let style = if bright { theme.text } else { theme.dim };
                for y in area.top()..area.bottom() {
                    screen.set_string(area.x, y, line, style);
                }
                places.edge = Some(Rect { width: 2, ..area });
                area.x += 2;
                area.width -= 2;
            }
            places.preview = Some(area);
            preview.page.place(area);
            draw_bar(screen, &preview.page, theme);
            link = draw_page(screen, &preview.page, focused, theme);
        }
    }
    if let (Some(dialog), Some(area)) = (&mut document.dialog, beside) {
        places.preview = Some(area);
        dialog.page.place(area);
        dialog.follow();
        if !between.is_empty() {
            let style = if focused { theme.text } else { theme.dim };
            let says = match has_rows {
                true => "─ attached ".into(),
                false => dialog.attached_line(),
            };
            places.more = draw_line(screen, between, dialog, &says, style, theme);
        }
        draw_bar(screen, &dialog.page, theme);
        link = draw_page(screen, &dialog.page, focused, theme);
        if let Some(selection) = dialog.page.selection() {
            let (sheet, top) = (&dialog.page.sheet, dialog.page.top);
            sheet.draw_selection(screen, dialog.page.area, top, selection, theme);
        }
        cursor = cursor.or(dialog.page.cursor().filter(|_| focused));
    }
    let above = Rect {
        y: area.y + 1.min(area.height),
        height: area.height.saturating_sub(2),
        ..area
    };
    match scene.prompt {
        None | Some(Prompt::Menu(_)) => {
            let text = match link {
                Some(link) if scene.notice.is_empty() => match folded(&link) {
                    Some(_) => " Enter shows or hides what belongs to this row".into(),
                    None => format!(" link: {link}"),
                },
                _ => status(document, scene.notice),
            };
            // In front, as a narrow window cuts off the end.
            let text = if scene.notice.is_empty() {
                scene.request.to_owned() + &text
            } else {
                text
            };
            fill(screen, bottom, &text, theme.bar);
            if let Some(Prompt::Menu(menu)) = scene.prompt {
                places.menu = Some(draw_menu(screen, above, menu, theme));
                cursor = None;
            }
        }
        Some(Prompt::Find(bar)) => {
            cursor = draw_find(
                screen,
                above,
                bottom,
                bar,
                scene.summary,
                scene.notice,
                theme,
            );
        }
        Some(prompt) => cursor = draw_prompt(screen, above, bottom, prompt, scene.notice, theme),
    }
    if let Some(at) = cursor {
        frame.set_cursor_position(at);
    }
    places
}

/// The line between the messages and the box, or the rows above it. Returns the
/// place of the mark that says there is more below, if it is there.
fn draw_line(
    screen: &mut Screen,
    line: Rect,
    dialog: &Dialog,
    says: &str,
    style: Style,
    theme: &Theme,
) -> Option<Rect> {
    const MORE: &str = " ↓ more below ";
    screen.set_string(line.x, line.y, "─".repeat(line.width.into()), style);
    let width = if dialog.page.is_at_end() {
        0
    } else {
        line.width.min(MORE.width() as u16)
    };
    let more = Rect {
        x: line.right() - width,
        width,
        ..line
    };
    let rest = (line.width - width).into();
    screen.set_stringn(line.x, line.y, says, rest, style);
    screen.set_stringn(more.x, more.y, MORE, width.into(), theme.text);
    (width > 0).then_some(more)
}

/// What goes with the next message. Returns the places of the crosses.
fn draw_attached(
    screen: &mut Screen,
    area: Rect,
    rows: &[AttachedRow],
    theme: &Theme,
) -> Vec<(Rect, u64)> {
    /// A name keeps this much if there is no room for all.
    const NAME: usize = 8;
    let mut crosses = Vec::new();
    if area.is_empty() {
        return crosses;
    }
    // The last ones are shown, as Backspace removes the last one.
    let hidden = rows.len().saturating_sub(ROWS);
    let mut y = area.y;
    if hidden > 0 {
        let text = format!(" and {hidden} more");
        fill(screen, line_at(area, y), &text, theme.text);
        y += 1;
    }
    let shown = &rows[hidden..];
    let widest = |width: fn(&AttachedRow) -> usize| shown.iter().map(width).max().unwrap_or(0);
    // Without a blank at the start, two between the texts, and the cross with
    // a blank before it.
    let room = usize::from(area.width).saturating_sub(5);
    let names = room.saturating_sub(widest(|row| row.says.width()));
    let names = names.max(NAME).min(widest(|row| row.name.width()));
    for (row, y) in shown.iter().zip(y..area.bottom()) {
        let name = shortened(&row.name, names);
        let gap = " ".repeat(names - name.width() + 2);
        let room = room.saturating_sub(names);
        let says = format!("{}{}", row.says, row.more);
        let mut says = shortened(&says, room);
        if let Some(place) = &row.place {
            says += &place.within(room.saturating_sub(says.width()));
        }
        let line = line_at(area, y);
        fill(screen, line, "", theme.text);
        let text = Rect {
            width: line.width.saturating_sub(2),
            ..line
        };
        fill(screen, text, &format!(" {name}{gap}{says}"), theme.text);
        let cross = Rect {
            x: line.right() - 1,
            width: 1,
            ..line
        };
        fill(screen, cross, "×", theme.text);
        crosses.push((cross, row.number));
    }
    crosses
}

/// The beginning of a text, if there is no room for all of it.
fn shortened(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.into();
    }
    let mut short = String::new();
    for c in text.chars() {
        if short.width() + c.width().unwrap_or(0) >= width {
            break;
        }
        short.push(c);
    }
    short + if width > 0 { "…" } else { "" }
}

fn draw_bar(screen: &mut Screen, page: &Page, theme: &Theme) {
    let Some(bar) = page.bar else { return };
    screen.set_style(bar, theme.text);
    draw_handle(screen, page.handle(), theme);
}

/// The line makes the handle of a scroll bar visible without colours too.
fn draw_handle(screen: &mut Screen, handle: Option<Rect>, theme: &Theme) {
    let handle = handle.unwrap_or_default();
    for y in handle.top()..handle.bottom() {
        screen.set_string(handle.x, y, "│", theme.bar);
    }
}

/// Returns the address of the chosen link.
fn draw_page(screen: &mut Screen, page: &Page, focused: bool, theme: &Theme) -> Option<String> {
    let chosen = page.link.filter(|_| focused);
    page.sheet.draw(screen, page.area, page.top, chosen, theme);
    page.address().filter(|_| focused).map(printable)
}

/// Draws a box with its corner just below the click, or as near as it fits.
fn draw_menu(screen: &mut Screen, within: Rect, menu: &mut Menu, theme: &Theme) -> MenuPlace {
    let names = menu.items.iter().map(|item| item.name.width());
    let names = names.max().unwrap_or(0);
    let keys = menu.items.iter().map(|item| item.keys.width());
    // With a gap before them, if there are any.
    let keys = keys.max().filter(|width| *width > 0).map_or(0, |w| w + 2);
    // The mark, a space at the end, and the border.
    let width = ((names + keys + 4) as u16).min(within.width);
    let height = (menu.items.len() as u16 + 2).min(within.height);
    let (x, y) = menu.at;
    // The clicked row stays in sight.
    let below = y.saturating_add(1 + height) <= within.bottom();
    let y = if below {
        y + 1
    } else {
        y.saturating_sub(height)
    };
    let area = Rect {
        x: x.min(within.right() - width).max(within.x),
        y: y.min(within.bottom() - height).max(within.y),
        width,
        height,
    };
    // Half of a wide character would push the border aside.
    if area.x > within.x {
        for y in area.top()..area.bottom() {
            let cell = &mut screen[(area.x - 1, y)];
            if cell.symbol().width() > 1 {
                cell.set_symbol(" ");
            }
        }
    }
    Clear.render(area, screen);
    let block = Block::bordered().style(theme.text);
    let items = block.inner(area);
    block.render(area, screen);
    let rows = usize::from(items.height).max(1);
    keep_visible(&mut menu.top, menu.chosen, rows);
    let shown = menu.items.iter().enumerate().skip(menu.top);
    for ((index, item), y) in shown.zip(items.top()..items.bottom()) {
        let (style, mark) = row_style(index == menu.chosen, true, theme);
        let row = line_at(items, y);
        let name = format!("{mark}{:names$}{:>keys$}", item.name, item.keys);
        fill(screen, row, &name, style);
    }
    MenuPlace { area, items }
}

fn draw_find(
    screen: &mut Screen,
    above: Rect,
    bottom: Rect,
    bar: &mut FindBar,
    summary: &str,
    notice: &str,
    theme: &Theme,
) -> Option<(u16, u16)> {
    let first = if bar.replacement.is_some() && above.height > 0 {
        line_at(above, above.bottom() - 1)
    } else {
        bottom
    };
    let mut message = printable(summary);
    if !notice.is_empty() {
        message += "  ";
        message += notice;
    }
    let (left, right) = split_for(&message, first);
    let mut cursor = bar.pattern.draw(screen, left, theme);
    fill(screen, right, &format!(" {message}"), theme.bar);
    if let Some(field) = &mut bar.replacement {
        let second = field.draw(screen, bottom, theme);
        if bar.second {
            cursor = second;
        }
    }
    cursor
}

/// The style and mark of a row in a list.
fn row_style(chosen: bool, focused: bool, theme: &Theme) -> (Style, char) {
    match (chosen, focused) {
        (true, true) => (theme.text.patch(theme.chosen), '>'),
        (true, false) => (theme.text, '>'),
        _ => (theme.text, ' '),
    }
}

/// Scrolls so that the chosen row is visible.
fn keep_visible(top: &mut usize, chosen: usize, height: usize) {
    *top = (*top).clamp((chosen + 1).saturating_sub(height), chosen);
}

fn draw_tree(screen: &mut Screen, area: Rect, tree: &mut Tree, focused: bool, theme: &Theme) {
    tree.height = usize::from(area.height).max(1);
    let target = if let Some(drag) = &tree.drag {
        // Dragging scrolls by itself.
        tree.top = tree.top.min(tree.rows.len().saturating_sub(1));
        drag.target.as_ref()
    } else {
        keep_visible(&mut tree.top, tree.chosen, tree.height);
        None
    };
    let inside = Rect {
        width: area.width.saturating_sub(1),
        ..area
    };
    blank(screen, area, theme.text);
    if area.width > 0 {
        for y in area.top()..area.bottom() {
            screen.set_string(area.right() - 1, y, "│", theme.dim);
        }
    }
    let rows = tree.rows.iter().enumerate().skip(tree.top);
    for ((index, row), y) in rows.zip(area.top()..area.bottom()) {
        let (style, mark) = if target == Some(&row.path) {
            (theme.text.patch(theme.chosen), '+')
        } else {
            row_style(index == tree.chosen, focused, theme)
        };
        let sign = match row.kind {
            Kind::Folder if row.expanded => "▾ ",
            Kind::Folder => "▸ ",
            _ => "  ",
        };
        let link = if row.link { " →" } else { "" };
        let indent = "  ".repeat(row.depth);
        let line = format!("{mark}{indent}{sign}{}{link}", row.name);
        fill(screen, line_at(inside, y), &line, style);
    }
}

fn draw_results(
    screen: &mut Screen,
    area: Rect,
    results: &mut Results,
    focused: bool,
    theme: &Theme,
) {
    results.height = usize::from(area.height).max(1);
    keep_visible(&mut results.top, results.chosen, results.height);
    for (row, y) in (results.top..).zip(area.top()..area.bottom()) {
        let line = line_at(area, y);
        let (style, mark) = row_style(row == results.chosen, focused, theme);
        if let Some(outcome) = &results.outcome {
            let text = outcome
                .get(row)
                .map_or(String::new(), |o| format!("{mark}{o}"));
            fill(
                screen,
                line,
                &text,
                if text.is_empty() { theme.text } else { style },
            );
            continue;
        }
        let replacing = results.template.is_some();
        let tick = |on: bool| match (replacing, on) {
            (false, _) => "",
            (true, true) => "[x] ",
            (true, false) => "[ ] ",
        };
        match results.row(row) {
            Some(Row::File(index)) => {
                let file = &results.files[index];
                let path = below(&results.folder, &file.found.path);
                let count = file.found.matches.len();
                let tick = tick(file.excluded.len() < count);
                let style = style.add_modifier(Modifier::BOLD);
                fill(
                    screen,
                    line,
                    &format!("{mark}{tick}{path} ({count})"),
                    style,
                );
            }
            Some(Row::Match(index, number)) => {
                let file = &results.files[index];
                let found = &file.found.matches[number];
                fill(screen, line, "", style);
                let tick = tick(!file.excluded.contains(&number));
                let start = format!("{mark}  {tick}{}: ", found.line + 1);
                draw_match(screen, line, &start, found, style, theme);
            }
            None => fill(screen, line, "", theme.text),
        }
    }
}

/// Shows a match in its line, with what would replace it.
fn draw_match(
    screen: &mut Screen,
    area: Rect,
    start: &str,
    found: &LineMatch,
    style: Style,
    theme: &Theme,
) {
    let (before, rest) = found.excerpt.split_at(found.shown.start);
    let (old, after) = rest.split_at(found.shown.len());
    let (old, after) = (printable(old), printable(after));
    // The change is marked with signs, not only by colour.
    let old = match &found.replacement {
        Some(new) => format!("{{{old} → {}}}", printable(new)),
        None => old,
    };
    let mut x = area.x;
    for (text, style) in [
        (start, style),
        (&printable(before), style),
        (&old, style.patch(theme.found)),
        (&after, style),
    ] {
        let left = usize::from(area.right() - x);
        (x, _) = screen.set_stringn(x, area.y, text, left, style);
    }
}

fn status(document: &Document, notice: &str) -> String {
    let rope = document.buffer.rope();
    let head = document.buffer.primary().head;
    let line = rope.char_to_line(head);
    let column = head - rope.line_to_char(line);
    let mut status = format!(
        " {}{}  {}:{}",
        document.name(),
        if document.modified() { " *" } else { "" },
        line + 1,
        column + 1
    );
    let cursors = document.buffer.selections().len();
    if cursors > 1 {
        status += &format!("  {cursors} cursors");
    }
    for (applies, text) in [
        (document.lossy, "read-only: not valid UTF-8"),
        (document.gone, "deleted on disk"),
        (document.conflict, "changed on disk"),
        (document.colours.long_line, "long line: no colours"),
    ] {
        if applies {
            status += &format!("  [{text}]");
        }
    }
    if !notice.is_empty() {
        status += &format!("  {notice}");
    }
    status
}

/// One row of an area.
fn line_at(area: Rect, y: u16) -> Rect {
    Rect {
        y,
        height: 1,
        ..area
    }
}

fn blank(screen: &mut Screen, area: Rect, style: Style) {
    for y in area.top()..area.bottom() {
        fill(screen, line_at(area, y), "", style);
    }
}

fn fill(screen: &mut Screen, area: Rect, text: &str, style: Style) {
    let width = usize::from(area.width);
    screen.set_style(area, style);
    let blank = " ".repeat(width);
    screen.set_stringn(area.x, area.y, blank, width, style);
    screen.set_stringn(area.x, area.y, text, width, style);
}

/// Comes before the tabs.
const MARKER: &str = concat!("yoke ", env!("CARGO_PKG_VERSION"), " ");

fn draw_tabs(
    screen: &mut Screen,
    area: Rect,
    documents: &[Document],
    current: usize,
    theme: &Theme,
) -> Vec<(Range<u16>, usize)> {
    fill(screen, area, "", theme.bar);
    let names: Vec<String> = documents.iter().map(Document::name).collect();
    let labels: Vec<String> = documents
        .iter()
        .zip(&names)
        .map(|(document, name)| {
            let mark = if document.modified() { "*" } else { "" };
            let shared = names.iter().filter(|n| *n == name).count() > 1;
            let folder = document.path.as_ref().and_then(|p| p.parent()?.file_name());
            match folder {
                Some(folder) if shared => {
                    let folder = printable(&folder.to_string_lossy());
                    format!(" {folder}/{name}{mark} ")
                }
                _ => format!(" {name}{mark} "),
            }
        })
        .collect();
    // The current tab matters more, if there is no room for both.
    let marker = MARKER.width();
    let area = if usize::from(area.width) >= marker + labels[current].width() {
        fill(screen, area, MARKER, theme.bar);
        Rect {
            x: area.x + marker as u16,
            width: area.width - marker as u16,
            ..area
        }
    } else {
        area
    };
    // Leave out tabs on the left until the current one fits.
    let width = usize::from(area.width);
    let mut first = 0;
    while first < current
        && labels[first..=current]
            .iter()
            .map(|l| l.width())
            .sum::<usize>()
            > width
    {
        first += 1;
    }
    let mut places = Vec::new();
    let mut x = area.x;
    for (index, label) in labels.iter().enumerate().skip(first) {
        let left = usize::from(area.right() - x);
        if left == 0 {
            break;
        }
        let style = if index == current {
            // Undo the bar's colours first.
            Style::reset().patch(theme.current_tab)
        } else {
            theme.bar
        };
        let (end, _) = screen.set_stringn(x, area.y, label, left, style);
        places.push((x..end, index));
        x = end;
    }
    places
}

/// Leaves room for a message at the right end of a row, but not more than half.
fn split_for(message: &str, row: Rect) -> (Rect, Rect) {
    let width = (message.width() as u16 + 2).min(row.width / 2);
    let left = Rect {
        width: row.width - width,
        ..row
    };
    let right = Rect {
        x: left.right(),
        width,
        ..row
    };
    (left, right)
}

/// If not all rows fit, the last one says how many are missing.
fn draw_rows(screen: &mut Screen, area: Rect, rows: &[String], what: &str, style: Style) {
    let more = rows.len().saturating_sub(area.height.into());
    for (row, y) in rows.iter().zip(area.top()..area.bottom()) {
        let row = if more > 0 && y + 1 == area.bottom() {
            format!(" and {} more{what}", more + 1)
        } else {
            format!(" {}", printable(row))
        };
        fill(screen, line_at(area, y), &row, style);
    }
}

/// Cuts a text into rows, anywhere.
fn cut(text: &str, width: usize) -> Vec<String> {
    let mut rows = vec![String::new()];
    let mut used = 0;
    for c in text.chars() {
        let wide = c.width().unwrap_or(0);
        if used + wide > width && used > 0 {
            rows.push(String::new());
            used = 0;
        }
        used += wide;
        if let Some(row) = rows.last_mut() {
            row.push(c);
        }
    }
    rows
}

fn draw_prompt(
    screen: &mut Screen,
    text: Rect,
    bottom: Rect,
    prompt: &mut Prompt,
    notice: &str,
    theme: &Theme,
) -> Option<(u16, u16)> {
    let above = |rows: usize, most: u16| {
        let height = text.height.min(most).min(rows as u16);
        Rect {
            y: text.bottom() - height,
            height,
            ..text
        }
    };
    let field = match prompt {
        Prompt::Choice { .. } => {
            let looks = prompt.is_about_tools();
            let Prompt::Choice { question, options } = prompt else {
                return None;
            };
            let escape = if looks { "Look first" } else { "Cancel" };
            let options: Vec<_> = options
                .iter()
                .map(|(key, label, _)| format!("[{key}] {label}"))
                .collect();
            let options = format!("{}  [Esc] {escape}", options.join("  "));
            // Use more rows if they do not fit in one.
            let together = format!(" {question}  {options}");
            if together.width() > usize::from(bottom.width) && text.height > 0 {
                let rows = cut(question, usize::from(text.width).saturating_sub(1));
                // All of it has to be seen, if there is room.
                let area = above(rows.len(), u16::MAX);
                draw_rows(screen, area, &rows, " rows", theme.bar);
                fill(screen, bottom, &format!(" {options}"), theme.bar);
            } else {
                fill(screen, bottom, &together, theme.bar);
            }
            return None;
        }
        Prompt::Line(field) | Prompt::Name(_, field) => field,
        Prompt::Menu(_) => return None,
        Prompt::Find(bar) => &mut bar.pattern,
        Prompt::Open(path)
        | Prompt::SaveAs(_, path)
        | Prompt::ExportTo(_, path)
        | Prompt::Attach(_, path)
        | Prompt::Move(_, path) => {
            let area = above(path.names.len(), LIST);
            draw_rows(screen, area, &path.names, "", theme.bar);
            &mut path.field
        }
        Prompt::List(list) => {
            let items = list.matching();
            let chosen = list.chosen();
            let area = above(items.len().max(1), LIST);
            blank(screen, area, theme.bar);
            if items.is_empty() {
                fill(screen, area, " nothing matches", theme.bar);
            }
            let skip = (chosen + 1).saturating_sub(area.height.into());
            let rows = items.iter().enumerate().skip(skip);
            for ((index, item), y) in rows.zip(area.top()..area.bottom()) {
                let style = if index == chosen {
                    Style::reset().patch(theme.chosen)
                } else {
                    theme.bar
                };
                // The mark shows the choice without colours.
                let mark = if index == chosen { '>' } else { ' ' };
                let row = line_at(area, y);
                fill(screen, row, &format!("{mark}{}", item.title), style);
                let width = item.note.width() as u16 + 1;
                if width > 1 && width + item.title.width() as u16 + 3 < area.width {
                    screen.set_string(area.right() - width, y, &item.note, style);
                }
            }
            &mut list.field
        }
    };
    let cursor = field.draw(screen, bottom, theme);
    if !notice.is_empty() {
        // Messages go at the end, where they cover the least.
        let (_, right) = split_for(notice, bottom);
        fill(screen, right, &format!(" {notice}"), theme.bar);
    }
    cursor
}

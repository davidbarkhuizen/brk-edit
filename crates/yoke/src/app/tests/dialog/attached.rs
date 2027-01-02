//! What goes with a message, and pasting into its box.

use super::*;
use yoke_tui::Taken;

const LEFT: MouseEventKind = MouseEventKind::Down(MouseButton::Left);
const RIGHT: MouseEventKind = MouseEventKind::Down(MouseButton::Right);

/// How long a slow clipboard may take in all.
const GIVEN_UP: Duration = Duration::from_secs(15);

fn lines(count: usize) -> String {
    "line\n".repeat(count)
}

impl Run {
    /// The rows above the box, in a window that has room for them.
    fn attached(&mut self) -> Vec<String> {
        let screen = self.screen_of(24);
        let line = screen
            .iter()
            .position(|row| row.starts_with("─ attached ─"));
        let Some(line) = line else { return Vec::new() };
        let rows = screen[line + 1..].iter();
        let rows = rows.take_while(|row| !row.starts_with('>'));
        rows.map(|row| row.trim().to_owned()).collect()
    }

    /// As if `Ctrl+V` had asked a desktop that is slow.
    fn asks_desktop(&mut self) -> u64 {
        self.app.last_id += 1;
        let (number, id) = (self.app.last_id, self.app.document().id);
        let until = Instant::now() + PASTE_WAIT;
        self.app.wait = Some(Wait::Take(number, id, until));
        number
    }

    fn takes(&mut self, number: u64, taken: Taken) {
        let reply = ClipboardReply::Taken(number, taken);
        self.app.handle(Message::Clipboard(reply));
    }

    fn takes_text(&mut self, number: u64, text: &str) {
        self.takes(number, Taken::Text(text.into()));
    }

    /// Without drawing, which would be in a low window.
    fn clicks(&mut self, kind: MouseEventKind, column: u16, row: u16) {
        self.event(mouse_event(kind, column, row));
    }

    fn later(&mut self, by: Duration) {
        self.app.tick(Instant::now() + by);
    }

    fn pastes(&mut self, text: &str) {
        self.event(Event::Paste(text.into()));
    }

    fn sent(&self, index: usize) -> Vec<String> {
        let dialog = self.app.documents[index].dialog.as_ref().unwrap();
        let rows = dialog.attached_rows().into_iter();
        rows.map(|row| format!("{} {}", row.name, row.says))
            .collect()
    }

    /// Runs a command from the palette, by its title.
    fn palette(&mut self, command: Command) {
        self.app.run_command(Command::Palette);
        self.typed(command.title());
        self.press("enter");
    }
}

#[test]
fn long_text_becomes_an_attachment() {
    let (mut run, asked) = dialog();
    run.typed("a");
    run.pastes(&lines(20).replace('\n', "\r"));
    assert_eq!(run.text(), format!("a{}", lines(20)));
    assert!(run.attached().is_empty());
    run.press("ctrl+z");
    assert_eq!(run.text(), "a");
    run.pastes(&lines(21).replace('\n', "\r"));
    run.pastes(&"é".repeat(2_001));
    assert_eq!(run.text(), "a");
    let rows = run.attached();
    assert!(
        rows[0].starts_with("pasted text    text, 21 lines, 1 KB → as text  "),
        "{rows:?}"
    );
    assert!(
        rows[1].starts_with("pasted text 2  text, 1 line, 5 KB → as text  "),
        "{rows:?}"
    );
    assert!(rows.iter().all(|row| row.ends_with(" ×")), "{rows:?}");
    // The first free number is used again.
    run.app.documents[0].buffer.select_all();
    run.press("delete");
    run.press("backspace");
    run.press("backspace");
    run.pastes(&lines(30));
    assert!(run.sent(0)[0].starts_with("pasted text text, 30 lines"));
    run.send("why?");
    let body = next(&asked).body;
    assert!(body.contains(r#""pasted text:\n```\nline\n"#), "{body}");
    assert!(body.contains(r#"```\n\nwhy?""#), "{body}");
}

#[test]
fn only_the_box_of_a_dialog_attaches() {
    let (mut run, _asked) = dialog();
    let long = lines(21);
    run.press("ctrl+g");
    run.pastes(&long);
    let Some(Prompt::Line(field)) = &run.app.prompt else {
        panic!("no prompt")
    };
    assert_eq!(field.text(), "line");
    run.press("esc");
    assert!(run.sent(0).is_empty());
    run.app.open(run.path("a.txt"), false);
    run.until("open", |app| app.documents.len() == 2);
    run.pastes(&long);
    assert_eq!(run.text(), format!("{long}text\n"));
    // Also for what yoke itself has copied.
    run.press("ctrl+a");
    run.press("ctrl+c");
    run.press("ctrl+v");
    assert_eq!(run.text(), format!("{long}text\n"));
    assert!(run.sent(0).is_empty());
    run.press("alt+left");
    run.press("ctrl+v");
    assert_eq!(run.text(), "");
    assert_eq!(run.sent(0).len(), 1);
}

#[test]
fn an_attachment_is_removed_by_mouse_key_and_palette() {
    let (mut run, _asked) = dialog();
    run.palette(Command::RemoveAttachment);
    assert_eq!(run.app.notice, "nothing is attached");
    for count in 21..26 {
        run.pastes(&lines(count));
    }
    run.typed("text");
    let rows = run.attached();
    assert_eq!(rows[0], "and 1 more");
    assert_eq!(rows.len(), 5);
    assert!(rows[1].starts_with("pasted text 2 "), "{rows:?}");
    // A click on the cross reaches nothing else, not even as a drag.
    let &(cross, _) = &run.app.places.crosses[1];
    let selections = run.app.document().buffer.selections().to_vec();
    run.clicks(LEFT, cross.x, cross.y);
    run.clicks(MouseEventKind::Drag(MouseButton::Left), 4, cross.y + 4);
    run.clicks(MouseEventKind::Up(MouseButton::Left), 4, cross.y + 4);
    assert_eq!(run.app.document().buffer.selections(), selections);
    // Until it is drawn again, another click there finds nothing to remove.
    run.clicks(LEFT, cross.x, cross.y);
    let names = |run: &Run| -> Vec<String> {
        let rows = front(&run.app).attached_rows().into_iter();
        rows.map(|row| row.name).collect()
    };
    let left = ["pasted text", "pasted text 2", "pasted text 4"];
    assert_eq!(names(&run)[..3], left);
    // Beside the cross, nothing is removed.
    run.attached();
    let &(cross, _) = &run.app.places.crosses[0];
    run.clicks(LEFT, cross.x - 2, cross.y);
    assert_eq!(names(&run).len(), 4);
    // Backspace takes the last one, if the cursor is at the start.
    run.press("backspace");
    assert_eq!((run.text(), names(&run).len()), ("tex".into(), 4));
    run.press("ctrl+home");
    run.press("backspace");
    assert_eq!(names(&run), left);
    run.palette(Command::RemoveAttachment);
    let newest = ["pasted text 4", "pasted text 2", "pasted text"];
    assert_eq!(run.listed(), newest);
    run.press("down");
    run.press("enter");
    assert_eq!(names(&run), ["pasted text", "pasted text 4"]);
    run.app.remove_row(run.app.last_id);
    run.press("backspace");
    // A single one is removed without a question.
    run.palette(Command::RemoveAttachment);
    assert!(run.app.prompt.is_none() && names(&run).is_empty());
    assert_eq!(run.text(), "tex");
}

#[test]
fn a_low_window_has_one_line_for_what_is_attached() {
    let (mut run, _asked) = dialog();
    run.pastes(&lines(21));
    // Two rows are not of the dialog.
    let screen = run.screen_of(13);
    assert!(screen[8].starts_with("─ attached: pasted text (1 KB) ──"));
    assert!(run.app.places.crosses.is_empty());
    let screen = run.screen_of(14);
    assert!(screen[8].starts_with("─ attached ────"), "{screen:#?}");
    assert!(screen[9].starts_with(" pasted text  text, 21 lines"));
    assert!(screen[10].starts_with('>'), "{screen:#?}");
}

#[test]
fn names_are_cut_first_and_safe_to_show() {
    let name = format!("\u{1b}[2J\u{202e}{}.txt", "語".repeat(30));
    let mut run = start(&[(&name, "x\n")], &[&name]);
    run.app.run_command(Command::Attach);
    for width in [80, 60, 40, 20, 6, 1] {
        let mut terminal = Terminal::new(TestBackend::new(width, 24)).unwrap();
        terminal.draw(|frame| run.app.draw(frame)).unwrap();
        let screen = rows(terminal.backend().buffer());
        let line = screen.iter().position(|row| row.starts_with(" ␛[2J·"));
        if width >= 60 {
            let row = &screen[line.unwrap()];
            assert!(row.contains('…'), "{row}");
            assert!(row.ends_with("  text, 1 line, 1 KB → as text ×"), "{row}");
        } else if width == 40 {
            let row = &screen[line.unwrap()];
            assert!(row.ends_with("text, 1 line, 1 KB → as te… ×"), "{row}");
        }
        let &(cross, _) = &run.app.places.crosses[0];
        assert_eq!(
            terminal.backend().buffer()[(cross.x, cross.y)].symbol(),
            "×"
        );
        assert_eq!(cross.x, width - 1);
    }
}

#[test]
fn what_was_pasted_can_go_into_the_box_after_all() {
    let (mut run, _asked) = dialog();
    run.palette(Command::PutAttachment);
    assert_eq!(run.app.notice, "nothing is attached");
    run.app.open(run.path("a.txt"), false);
    run.until("open", |app| app.documents.len() == 2);
    run.app.run_command(Command::Attach);
    run.palette(Command::PutAttachment);
    assert_eq!(run.app.notice, "nothing that was pasted is attached");
    // One, beside a file.
    let text = format!("é\t{}  end ", lines(21));
    run.typed("ab");
    run.press("left");
    run.pastes(&text);
    run.palette(Command::PutAttachment);
    assert_eq!(run.text(), format!("a{text}b"));
    assert_eq!(run.sent(0).len(), 1);
    run.press("ctrl+z");
    assert_eq!(run.text(), "ab");
    assert_eq!(run.sent(0).len(), 1);
    // One of several.
    run.pastes(&lines(21));
    run.pastes(&lines(22));
    run.palette(Command::PutAttachment);
    assert_eq!(run.listed(), ["pasted text 2", "pasted text"]);
    run.press("down");
    run.press("enter");
    assert_eq!(run.text(), format!("a{}b", lines(21)));
    assert!(run.sent(0)[1].starts_with("pasted text 2 "));
}

#[test]
fn the_menu_of_the_box_always_has_paste() {
    let (mut run, _asked) = dialog();
    let menu = |run: &mut Run| {
        run.screen_of(24);
        let row = run.app.document().view.area().y;
        run.clicks(RIGHT, 5, row);
        // It does not wait for the clipboard.
        assert!(run.app.wait.is_none());
        run.screen_of(24);
        run.menu()
    };
    assert_eq!(menu(&mut run), ["Paste"]);
    run.pick("Paste");
    assert_eq!(run.app.notice, "nothing to paste here");
    let (remove, put) = ("Remove Attachment…", "Put Attachment in Message Box");
    run.pastes(&lines(21));
    assert_eq!(menu(&mut run), ["Paste", remove, put]);
    run.pick(put);
    assert_eq!(run.text(), lines(21));
    assert_eq!(menu(&mut run), ["Paste", "Select All"]);
    run.press("esc");
    run.pastes(&lines(21));
    menu(&mut run);
    run.pick(remove);
    assert!(run.sent(0).is_empty());
}

#[test]
fn a_clipboard_in_time_pastes_at_the_cursor() {
    let (mut run, _asked) = dialog();
    run.typed("ad");
    run.press("left");
    let number = run.asks_desktop();
    run.typed("c");
    run.later(Duration::ZERO);
    assert_eq!(run.text(), "ad");
    run.takes_text(number, "b");
    assert_eq!(run.text(), "abcd");
    // Long text is attached, and the keys go on.
    let number = run.asks_desktop();
    run.typed("x");
    run.takes_text(number, &lines(21).replace('\n', "\r\n"));
    assert_eq!(run.text(), "abcxd");
    run.palette(Command::PutAttachment);
    assert_eq!(run.text(), format!("abcx{}d", lines(21)));
}

#[test]
fn what_yoke_copied_keeps_its_pieces() {
    let (mut run, _asked) = dialog();
    run.pastes("one\ntwo");
    run.press("alt+up");
    run.press("ctrl+c");
    assert_eq!(run.app.clipboard.paste(None).len(), 2);
    let number = run.asks_desktop();
    run.takes_text(number, "one\r\ntwo");
    assert_eq!(run.text(), "oneone\n\ntwotwo");
}

#[test]
fn a_slow_clipboard_gets_a_row() {
    let (mut run, asked) = dialog();
    // Nothing else would wake yoke up.
    run.until("rest", |app| app.deadline().is_none());
    let number = run.asks_desktop();
    assert!(run.app.deadline().unwrap() <= Instant::now() + PASTE_WAIT);
    run.typed("a");
    run.later(PASTE_WAIT);
    // What was held is typed, and the editor can be used.
    assert!(run.app.wait.is_none());
    assert_eq!(run.text(), "a");
    let rows = run.attached();
    assert!(rows[0].starts_with("clipboard  → reading …"), "{rows:?}");
    assert!(run.screen()[7].starts_with("─ attached: clipboard (reading …) ─"));
    run.press("enter");
    assert_eq!(run.app.notice, "still reading clipboard");
    assert_eq!(run.text(), "a");
    // Even short text does not go to the cursor now.
    run.takes_text(number, "late");
    assert_eq!(run.text(), "a");
    assert_eq!(run.sent(0), ["pasted text text, 1 line, 1 KB → as text"]);
    // It is not given up any more.
    run.later(GIVEN_UP);
    run.press("enter");
    assert!(next(&asked).body.contains("late"));
}

#[test]
fn a_silent_clipboard_is_given_up() {
    let (mut run, _asked) = dialog();
    let number = run.asks_desktop();
    run.later(PASTE_WAIT);
    run.app.open(run.path("a.txt"), false);
    run.until("open", |app| app.documents.len() == 2);
    // Also if another tab is in front.
    let due = run.app.deadline().unwrap();
    assert!(due <= Instant::now() + GIVEN_UP);
    run.later(GIVEN_UP - Duration::from_secs(1));
    assert_eq!(run.sent(0), ["clipboard → reading …"]);
    run.later(GIVEN_UP);
    assert!(run.sent(0).is_empty());
    assert_eq!(run.app.notice, "the clipboard does not answer");
    run.takes_text(number, "late");
    assert!(run.sent(0).is_empty());
    assert_eq!(run.text(), "text\n");
}

#[test]
fn late_text_finds_its_own_dialog() {
    let (mut run, _asked) = dialog();
    let number = run.asks_desktop();
    run.later(PASTE_WAIT);
    run.press("alt+y");
    run.typed("b");
    run.takes_text(number, "late");
    assert_eq!(run.text(), "b");
    assert!(run.sent(1).is_empty());
    assert!(run.sent(0)[0].starts_with("pasted text "));
}

#[test]
fn two_slow_pastes_both_arrive() {
    let (mut run, _asked) = dialog();
    let first = run.asks_desktop();
    run.later(PASTE_WAIT);
    let second = run.asks_desktop();
    run.typed("x");
    run.takes_text(first, "one\ntwo");
    // The second still has its first moment.
    assert_eq!(run.text(), "");
    run.later(PASTE_WAIT);
    assert_eq!(run.text(), "x");
    run.takes_text(second, "three");
    let rows = run.sent(0);
    assert!(rows[0].starts_with("pasted text text, 2 lines"), "{rows:?}");
    assert!(rows[1].starts_with("pasted text 2 text, 1 line,"));
}

#[test]
fn a_late_answer_without_its_row_is_dropped() {
    let (mut run, _asked) = dialog();
    let number = run.asks_desktop();
    run.later(PASTE_WAIT);
    run.press("backspace");
    run.takes_text(number, "late");
    assert_eq!((run.text(), run.sent(0).len()), (String::new(), 0));
    // `Enter` comes after the row, and so keeps the message.
    let number = run.asks_desktop();
    run.send("x");
    run.later(PASTE_WAIT);
    assert_eq!((run.text(), run.sent(0).len()), ("x".into(), 1));
    run.takes(number, Taken::Nothing);
    assert_eq!((run.text(), run.sent(0).len()), ("x".into(), 0));
    assert_eq!(run.app.notice, "nothing to paste here");
    run.press("backspace");
    // The dialog is closed while input is held: the keys must work again.
    for answers in [true, false] {
        run.press("alt+y");
        let number = run.asks_desktop();
        run.typed("x");
        let id = run.app.document().id;
        run.app.close_document(id);
        if answers {
            run.takes_text(number, "gone");
        }
        run.later(PASTE_WAIT);
        assert!(run.app.wait.is_none() && run.app.held.is_empty());
        assert_eq!(run.text(), "x");
        run.press("backspace");
        run.takes_text(number, "gone");
        assert!(run.sent(0).is_empty());
    }
    // It is closed once it has a row.
    run.press("alt+y");
    let number = run.asks_desktop();
    run.later(PASTE_WAIT);
    run.press("ctrl+w");
    run.takes_text(number, "gone");
    assert_eq!((run.text(), run.sent(0).len()), (String::new(), 0));
}

#[test]
fn a_question_that_comes_up_does_not_get_the_text() {
    let (mut run, _asked) = dialog();
    let question = |run: &mut Run| {
        let options = vec![('y', "Yes", Action::ClearDialogs)];
        run.app.ask("Sure?".into(), options);
    };
    let number = run.asks_desktop();
    question(&mut run);
    run.takes_text(number, "short");
    assert!(run.app.wait.is_none() && asks(&run.app));
    assert_eq!(run.text(), "");
    assert_eq!(run.sent(0).len(), 1);
    run.press("esc");
    // The same for a paste that tmux is asked about.
    let id = run.app.document().id;
    for answer in [true, false] {
        let until = Instant::now() + PASTE_WAIT;
        run.app.clipboard_asked = 1;
        run.app.wait = Some(Wait::Original(until, "a\r\rb".into(), Some(id)));
        question(&mut run);
        if answer {
            let reply = ClipboardReply::Original(Some("a\r\nb".into()));
            run.app.handle(Message::Clipboard(reply));
        } else {
            run.later(PASTE_WAIT);
        }
        assert!(run.app.wait.is_none());
        run.press("esc");
    }
    let rows = run.sent(0);
    assert!(
        rows[1].starts_with("pasted text 2 text, 2 lines"),
        "{rows:?}"
    );
    assert!(
        rows[2].starts_with("pasted text 3 text, 3 lines"),
        "{rows:?}"
    );
    assert_eq!(run.text(), "");
}

#[test]
fn text_for_a_tab_that_is_not_in_front_gets_a_row() {
    let (mut run, _asked) = dialog();
    let number = run.asks_desktop();
    run.app.add_untitled(Rope::new());
    run.takes_text(number, "short");
    assert_eq!(run.text(), "");
    assert_eq!(run.sent(0).len(), 1);
}

#[test]
fn a_paste_that_tmux_knows_better_can_be_long() {
    let (mut run, _asked) = dialog();
    let id = run.app.document().id;
    for (count, arrived, original) in [
        // tmux makes two line ends of one.
        (15, "x\r\r", Some("x\r\n")),
        (15, "x\r\r", None),
        (2, "x\r\r", Some("x\r\n")),
    ] {
        run.app.clipboard_asked = 1;
        let until = Instant::now() + PASTE_WAIT;
        run.app.wait = Some(Wait::Original(until, arrived.repeat(count), Some(id)));
        run.typed("y");
        let original = original.map(|text| text.repeat(count));
        let reply = ClipboardReply::Original(original);
        run.app.handle(Message::Clipboard(reply));
    }
    assert_eq!(run.text(), format!("{}yyx\nx\ny", "x\n".repeat(15)));
    assert_eq!(run.sent(0).len(), 1);
    assert!(run.sent(0)[0].contains("30 lines"));
}

#[test]
fn nothing_older_is_pasted() {
    let (mut run, _asked) = dialog();
    let over_ssh = "over SSH, only text and files of this machine";
    for late in [false, true] {
        for (copied, taken, notice) in [
            (false, Taken::Nothing, "nothing to paste here"),
            (false, Taken::Unreachable { remote: true }, over_ssh),
            (
                false,
                Taken::Unreachable { remote: false },
                "nothing to paste here",
            ),
            (true, Taken::Nothing, "nothing to paste here"),
            (true, Taken::Failed, "the clipboard does not answer"),
            (true, Taken::Unreachable { remote: true }, ""),
            (true, Taken::Unreachable { remote: false }, ""),
        ] {
            let what = format!("{late} {copied} {taken:?}");
            run.app.clipboard = Clipboard::internal();
            if copied {
                run.app.clipboard.copy(vec!["old".into()], LineEnds::Linux);
            }
            run.app.notice.clear();
            let number = run.asks_desktop();
            if late {
                run.later(PASTE_WAIT);
            }
            run.takes(number, taken);
            assert_eq!(run.app.notice, notice, "{what}");
            assert!(run.app.wait.is_none(), "{what}");
            // Without a desktop, there is nothing newer.
            let pastes = notice.is_empty();
            assert_eq!(run.text() == "old", pastes && !late, "{what}");
            assert_eq!(run.sent(0).len(), usize::from(pastes && late), "{what}");
            run.press("ctrl+a");
            run.press("delete");
            run.press("backspace");
        }
    }
}

#[test]
fn every_way_in_has_the_same_limits() {
    let (mut run, _asked) = dialog();
    let (most, over) = ("x".repeat(256_000), "x".repeat(256_001));
    let too_large = "not attached: the pasted text is over 256 KB";
    run.pastes(&over);
    assert_eq!(run.app.notice, too_large);
    for late in [false, true] {
        run.app.notice.clear();
        let number = run.asks_desktop();
        if late {
            run.later(PASTE_WAIT);
        }
        run.takes_text(number, &over);
        assert_eq!(run.app.notice, too_large);
    }
    // Nothing goes into the box either.
    assert_eq!((run.text(), run.sent(0).len()), (String::new(), 0));
    run.pastes(&most);
    assert_eq!(run.sent(0).len(), 1);
    // All of the message counts.
    run.app.open(run.path("a.txt"), false);
    run.until("open", |app| app.documents.len() == 2);
    run.app.run_command(Command::Attach);
    let together = "is over 256 KB with what is attached already";
    assert_eq!(run.app.notice, format!("not attached: a.txt {together}"));
    // It is still the file that is in front.
    assert!(run.app.document().dialog.is_none());
    run.press("alt+left");
    run.pastes(&lines(21));
    assert!(run.app.notice.ends_with(together), "{}", run.app.notice);

    run.press("backspace");
    for _ in 0..9 {
        run.app.run_command(Command::Attach);
    }
    run.app.notice.clear();
    // The row of a slow clipboard counts, and nothing else gets its place.
    let number = run.asks_desktop();
    run.later(PASTE_WAIT);
    let full = "not attached: 10 are the most for a message";
    run.app.run_command(Command::Attach);
    assert_eq!(run.app.notice, full);
    run.app.notice.clear();
    run.pastes(&lines(21));
    assert_eq!(run.app.notice, full);
    run.takes_text(number, "late");
    assert_eq!(run.sent(0).len(), 10);
    run.app.notice.clear();
    // The keys work again, even if there is no room for its row.
    run.asks_desktop();
    run.typed("x");
    run.later(PASTE_WAIT);
    assert_eq!(run.app.notice, full);
    assert_eq!(run.text(), "x");
    assert_eq!(run.sent(0).len(), 10);
}

#[test]
fn a_row_says_how_much_of_the_context_it_takes() {
    let (mut run, asked) = dialog_with("num-ctx = 1000");
    run.pastes(&format!("{}x", "x\n".repeat(150)));
    // 301 characters are about 100 tokens.
    assert!(run.sent(0)[0].ends_with("→ as text, about 10%"));
    run.pastes(&"x".repeat(2_703));
    // It fits alone, but not with the other.
    assert!(run.sent(0)[1].ends_with("→ as text, more than fits"));
    run.press("backspace");
    run.pastes(&"x".repeat(2_690));
    assert!(run.sent(0)[1].ends_with("→ as text, about 89%"));
    run.press("backspace");
    run.press("backspace");
    run.send("one");
    next(&asked).end();
    run.header("7 of 1k");
    // What is used already counts too.
    run.pastes(&"x".repeat(2_979));
    assert!(run.sent(0)[0].ends_with("about 99%"), "{:?}", run.sent(0));
    run.press("backspace");
    run.pastes(&"x".repeat(2_982));
    assert!(run.sent(0)[0].ends_with("more than fits"));
}

#[test]
fn a_refused_question_brings_its_attachments_back() {
    let (mut run, asked) = dialog();
    run.pastes(&lines(21));
    run.send("one");
    let first = next(&asked);
    assert!(run.sent(0).is_empty());
    first.fails();
    run.ended();
    assert_eq!(run.text(), "one");
    assert!(run.sent(0)[0].starts_with("pasted text text, 21 lines"));
    // It can still go into the box.
    run.palette(Command::PutAttachment);
    assert_eq!(run.text(), format!("one{}", lines(21)));
    run.press("ctrl+z");

    // Not if something new is attached, but the question does.
    run.pastes(&lines(22));
    run.press("enter");
    let second = next(&asked);
    run.pastes(&lines(23));
    second.fails();
    run.ended();
    assert_eq!(run.text(), "one");
    assert_eq!(run.sent(0).len(), 1);
    assert!(run.sent(0)[0].contains("23 lines"));
    // Nor if something new is written.
    run.press("enter");
    let third = next(&asked);
    run.typed("new");
    third.fails();
    run.ended();
    assert_eq!((run.text(), run.sent(0).len()), ("new".into(), 0));
}

#[test]
fn the_messages_show_the_text_that_was_sent() {
    let (mut run, asked) = dialog();
    run.pastes(&format!("the beginning\n{}", lines(20)));
    run.exchange(&asked, "one", "two");
    let screen = run.shows("▸ attached: pasted text (1 KB)");
    assert!(!screen.concat().contains("the beginning"));
    run.app.focus = Focus::Preview;
    while !run.screen().concat().contains("▸ attached") {
        run.press("pageup");
    }
    run.click_on("▸ attached: pasted text");
    run.shows("the beginning");
}

#[test]
fn what_was_pasted_is_not_closed_without_asking() {
    let (mut run, _asked) = dialog();
    let question = "The message was not sent.";
    // Neither a file nor what is still being read counts.
    run.app.open(run.path("a.txt"), false);
    run.until("open", |app| app.documents.len() == 2);
    run.app.run_command(Command::Attach);
    run.asks_desktop();
    run.later(PASTE_WAIT);
    assert_eq!(run.sent(0).len(), 2);
    assert!(!run.app.document().modified());

    run.pastes(&lines(21));
    run.press("ctrl+w");
    assert_eq!(run.question(), question);
    run.press("esc");
    assert_eq!((run.app.documents.len(), run.sent(0).len()), (2, 3));
    // There is no text for a recovery copy.
    run.app.keep(0);
    assert_eq!(run.app.documents[0].kept, None);

    // Each such dialog is asked about once, and then yoke quits.
    run.press("alt+y");
    run.pastes(&lines(21));
    run.press("ctrl+q");
    assert_eq!(run.question(), question);
    run.typed("d");
    assert_eq!(run.question(), question);
    assert!(!run.app.quit);
    run.typed("d");
    assert!(run.app.quit);

    // The same for closing one tab.
    run.app.quit = false;
    run.press("ctrl+w");
    run.typed("d");
    assert_eq!(run.app.documents.len(), 2);
}

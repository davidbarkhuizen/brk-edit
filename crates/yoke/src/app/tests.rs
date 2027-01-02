mod dialog;

use super::*;
use crate::prompt::Naming;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use yoke_syntax::Kind;
use yoke_test::WAIT;
use yoke_tui::ratatui::Terminal;
use yoke_tui::ratatui::backend::TestBackend;
use yoke_tui::ratatui::style::Color;
use yoke_workspace::Details;

struct Run {
    app: App,
    messages: Receiver<Message>,
    place: PathBuf,
    /// Kept until the end of the test.
    folder: Option<tempfile::TempDir>,
}

/// How many recovery copies there are. Their names have a dot.
fn copies(state: &Path) -> usize {
    let entries = fs::read_dir(state).unwrap();
    let names = entries.map(|e| e.unwrap().file_name());
    let names = names.filter(|n| n.to_string_lossy().contains('.'));
    names.count()
}

fn start(files: &[(&str, &str)], open: &[&str]) -> Run {
    start_in(yoke_test::folder(files), open)
}

fn start_in(folder: tempfile::TempDir, open: &[&str]) -> Run {
    let mut run = start_at(folder.path(), open);
    run.folder = Some(folder);
    run
}

/// As at a real start, but without creating the settings file.
fn start_at(folder: &Path, open: &[&str]) -> Run {
    let folder = folder.canonicalize().unwrap();
    let path = |name: &str| folder.join(name);
    let (sender, messages) = channel();
    let setup = Setup {
        paths: open.iter().map(|name| path(name)).collect(),
        files: Files {
            folder: Some(path("config")),
            llm: Some(path("config/llm.toml")),
            settings: Some(path("config/settings.toml")),
            keys: Some(path("config/keys.toml")),
            themes: Some(path("config/themes")),
            servers: Some(path("tool-servers")),
        },
        settings_text: config::read(&path("config/settings.toml")),
        keys_text: Ok(None),
        store: Store::at(&path("state")),
        // The tests are in one.
        temporary: vec![path("temporary")],
    };
    let mut app = App::new(setup, Clipboard::internal(), sender);
    // The screens in these tests are small on purpose.
    app.enlarge = Enlarge::Asked;
    let mut run = Run {
        app,
        messages,
        place: folder,
        folder: None,
    };
    run.until("start", |app| app.wait.is_none());
    run
}

impl Run {
    /// Handles messages until something is so.
    #[track_caller]
    fn until(&mut self, what: &str, done: impl Fn(&App) -> bool) {
        if !done(&self.app) {
            self.wait(what, |run| {
                run.app.tick(Instant::now());
                done(&run.app).then_some(())
            });
        }
    }

    /// Handles messages until there is something to find.
    #[track_caller]
    fn wait<T>(&mut self, what: &str, mut find: impl FnMut(&mut Self) -> Option<T>) -> T {
        let end = Instant::now() + WAIT;
        loop {
            if let Some(found) = find(self) {
                return found;
            }
            if Instant::now() >= end {
                let screen = self.screen();
                panic!("no {what}: notice {:?}, {screen:#?}", self.app.notice);
            }
            if let Ok(message) = self.messages.recv_timeout(Duration::from_millis(5)) {
                self.app.handle(message);
            }
        }
    }

    fn event(&mut self, event: Event) {
        self.app.handle(Message::Input(Input::Event(event)));
    }

    fn press(&mut self, key: &str) {
        self.event(Event::Key(Key::parse(key).unwrap().event()));
    }

    fn typed(&mut self, text: &str) {
        for c in text.chars() {
            self.event(Event::Key(KeyEvent::new(
                KeyCode::Char(c),
                KeyModifiers::NONE,
            )));
        }
    }

    /// A question opens by itself, and is closed again.
    fn interrupt(&mut self) {
        self.app.prompt = Some(Prompt::Choice {
            question: String::new(),
            options: Vec::new(),
        });
        self.app.handle(Message::Input(Input::Resized));
        self.app.prompt = None;
    }

    /// Answers a question that appears by itself.
    fn answer(&mut self, key: &str) {
        self.app.asked_at = None;
        self.typed(key);
    }

    fn text(&mut self) -> String {
        self.app.document().buffer.rope().to_string()
    }

    fn path(&self, name: &str) -> PathBuf {
        self.place.join(name)
    }

    fn file(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap()
    }

    fn copies(&self) -> usize {
        copies(&self.path("state"))
    }

    fn screen(&mut self) -> Vec<String> {
        self.screen_of(12)
    }

    fn screen_of(&mut self, height: u16) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(70, height)).unwrap();
        terminal.draw(|frame| self.app.draw(frame)).unwrap();
        rows(terminal.backend().buffer())
    }

    #[track_caller]
    fn save(&mut self) {
        self.press("ctrl+s");
        self.until("save", |app| app.notice.starts_with("saved"));
    }

    fn question(&self) -> &str {
        match &self.app.prompt {
            Some(Prompt::Choice { question, .. }) => question,
            _ => "",
        }
    }
}

/// What comes before the tabs.
const MARKER: &str = concat!("yoke ", env!("CARGO_PKG_VERSION"), " ");

/// What is on a screen, without the blanks at the end of each row.
fn rows(screen: &yoke_tui::ratatui::buffer::Buffer) -> Vec<String> {
    let area = screen.area;
    let row = |y| (0..area.width).map(move |x| screen[(x, y)].symbol());
    let row = |y| row(y).collect::<String>().trim_end().to_owned();
    (0..area.height).map(row).collect()
}

fn mouse_event(kind: MouseEventKind, column: u16, row: u16) -> Event {
    Event::Mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    })
}

fn asks(app: &App) -> bool {
    matches!(app.prompt, Some(Prompt::Choice { .. }))
}

#[test]
fn opens_edits_and_saves() {
    let mut run = start(
        &[("a.txt", "one\n"), ("b.txt", "two\n")],
        &["a.txt", "b.txt"],
    );
    run.until("both", |app| app.documents.len() == 2);
    assert_eq!(run.text(), "two\n");
    run.typed("x");
    let screen = run.screen();
    let tabs = format!("{MARKER} a.txt  b.txt*");
    assert!(screen[0].starts_with(&tabs), "{screen:?}");
    assert_eq!(screen[1], " 1 xtwo");
    assert!(screen[11].starts_with(" b.txt *  1:2"), "{screen:?}");
    run.save();
    assert_eq!(
        (run.file("a.txt"), run.file("b.txt")),
        ("one\n".into(), "xtwo\n".into())
    );
    assert!(!run.app.document().modified());
    // Undoing past the save makes it modified; redoing makes it saved again.
    run.press("ctrl+z");
    assert!(run.app.document().modified());
    run.press("ctrl+y");
    assert!(!run.app.document().modified());
    run.press("alt+left");
    assert_eq!(run.text(), "one\n");
    run.press("ctrl+q");
    assert!(run.app.quit);
}

#[test]
fn a_new_file_is_created_on_save() {
    let mut run = start(&[], &["new.txt"]);
    assert_eq!(run.app.notice, "new file");
    run.typed("hi");
    run.save();
    assert_eq!(run.file("new.txt"), "hi");
}

#[test]
fn an_untitled_buffer_asks_where_and_confirms_replacing() {
    let mut run = start(&[("old.txt", "old"), ("open.txt", "open")], &["open.txt"]);
    run.press("ctrl+n");
    run.typed("mine");
    // Another tab's file is refused.
    for name in ["open.txt", "old.txt"] {
        run.press("ctrl+s");
        let path = run.path(name).display().to_string();
        let Some(Prompt::SaveAs(_, field)) = &mut run.app.prompt else {
            panic!("did not ask");
        };
        field.field.set(&path);
        run.press("enter");
        if name == "open.txt" {
            run.until("refusal", |app| app.notice.contains("open in another tab"));
        }
    }
    run.until("question", asks);
    assert!(run.question().contains("already exists"));
    assert_eq!(run.file("old.txt"), "old");
    // An answer that arrives at once was meant as text.
    run.typed("o");
    assert!(asks(&run.app));
    run.answer("o");
    run.until("save", |app| app.notice.starts_with("saved"));
    assert_eq!(
        (run.file("old.txt"), run.file("open.txt")),
        ("mine".into(), "open".into())
    );
    assert_eq!(run.app.document().name(), "old.txt");
}

#[test]
fn paths_complete_with_tab() {
    let mut run = start(&[("abc-1.txt", "one"), ("abc-2.txt", "two")], &[]);
    run.press("ctrl+o");
    let start = run.path("ab").display().to_string();
    let Some(Prompt::Open(path)) = &mut run.app.prompt else {
        panic!("did not ask");
    };
    path.field.set(&start);
    run.event(Event::Key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)));
    run.until(
        "completion",
        |app| matches!(&app.prompt, Some(Prompt::Open(p)) if p.names.len() == 2),
    );
    let screen = run.screen();
    assert_eq!((&*screen[9], &*screen[10]), (" abc-1.txt", " abc-2.txt"));
    run.typed("2.txt");
    run.press("enter");
    run.until("open", |app| app.documents[0].path.is_some());
    assert_eq!(run.text(), "two");
}

#[test]
fn closing_and_quitting_ask_about_each_modified_buffer() {
    let mut run = start(&[("a", "a"), ("b", "b"), ("c", "c")], &["a", "b", "c"]);
    run.until("all", |app| app.documents.len() == 3);
    for _ in 0..2 {
        run.typed("x");
        run.press("alt+left");
    }
    run.press("ctrl+q");
    assert!(run.question().starts_with("b has"), "{}", run.question());
    run.press("esc");
    assert!(!run.app.quit);
    // Discard one, then change your mind: nothing is lost.
    run.press("ctrl+q");
    run.typed("d");
    assert!(run.question().starts_with("c has"));
    run.press("esc");
    assert_eq!(run.app.documents.iter().filter(|d| d.modified()).count(), 2);
    run.press("ctrl+q");
    run.typed("a");
    run.until("quit", |app| app.quit);
    assert_eq!((run.file("b"), run.file("c")), ("xb".into(), "xc".into()));

    run.app.quit = false;
    run.typed("y");
    run.press("ctrl+w");
    run.typed("d");
    assert_eq!(run.app.documents.len(), 2);
    run.press("ctrl+w");
    run.press("ctrl+w");
    // Closing the last tab leaves an empty one.
    assert_eq!(run.app.documents.len(), 1);
    assert_eq!(run.app.document().name(), "untitled");
}

#[test]
fn changes_by_other_programs_are_noticed() {
    let mut run = start(&[("a", "one\n")], &["a"]);
    fs::write(run.path("a"), "two\n").unwrap();
    run.until("reload", |app| app.notice.contains("reloaded"));
    assert_eq!(run.text(), "two\n");
    assert!(!run.app.document().modified());
    run.press("ctrl+z");
    assert_eq!(run.text(), "one\n");

    // Now both have changed.
    fs::write(run.path("a"), "three\n").unwrap();
    run.until("conflict", |app| app.documents[0].conflict);
    assert_eq!(run.text(), "one\n");
    run.press("ctrl+s");
    run.until("question", asks);
    assert_eq!(run.file("a"), "three\n");
    run.answer("o");
    run.until("save", |app| app.notice.starts_with("saved"));
    assert_eq!(run.file("a"), "one\n");

    // Reloading instead can be undone.
    run.typed("mine ");
    fs::write(run.path("a"), "four\n").unwrap();
    run.press("ctrl+s");
    run.until("question", asks);
    run.answer("r");
    run.until("reload", |app| app.notice.contains("reloaded"));
    assert_eq!(run.text(), "four\n");
    run.press("ctrl+z");
    assert_eq!(run.text(), "mine one\n");
}

#[test]
fn a_folder_that_returns_is_watched_again() {
    let folder = tempfile::tempdir().unwrap();
    let gen_folder = folder.path().join("gen");
    let write = |text: &str| {
        fs::create_dir_all(&gen_folder).unwrap();
        fs::write(gen_folder.join("b"), text).unwrap();
    };
    fs::write(folder.path().join("a"), "a").unwrap();
    write("one");
    let mut run = start_at(folder.path(), &["a", "gen/b"]);
    run.until("both", |app| app.documents.len() == 2);
    fs::remove_dir_all(&gen_folder).unwrap();
    run.until("deletion", |app| app.documents[1].gone);
    write("second");
    run.press("alt+left");
    run.press("alt+right");
    run.until("reload", |app| app.notice.contains("reloaded"));
    run.app.notice.clear();
    write("the third");
    run.until("second reload", |app| app.notice.contains("reloaded"));
    assert_eq!(run.text(), "the third");
}

#[test]
fn a_deleted_file_keeps_its_buffer() {
    let mut run = start(&[("a", "text")], &["a"]);
    fs::remove_file(run.path("a")).unwrap();
    run.until("notice", |app| app.documents[0].gone);
    assert!(run.app.document().modified());
    assert_eq!(run.text(), "text");
    run.save();
    assert_eq!(run.file("a"), "text");
    assert!(!run.app.document().modified());
}

#[test]
fn a_failed_save_keeps_the_buffer_modified() {
    let mut run = start(&[("a", "text")], &["a"]);
    if fs::metadata("/proc/self").is_ok_and(|m| std::os::unix::fs::MetadataExt::uid(&m) == 0) {
        return;
    }
    fs::set_permissions(run.path("a"), fs::Permissions::from_mode(0o444)).unwrap();
    run.typed("x");
    run.press("ctrl+q");
    run.typed("s");
    run.until("failure", |app| app.notice.starts_with("NOT saved"));
    assert!(run.app.document().modified() && !run.app.quit);
    assert_eq!(run.file("a"), "text");
}

#[test]
fn bytes_that_are_not_text_are_protected() {
    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("a"), b"a\xffb\n").unwrap();
    fs::write(folder.path().join("b"), b"a\0b").unwrap();
    let mut run = start_in(folder, &["a"]);
    run.typed("x");
    run.event(Event::Paste("y".into()));
    run.press("ctrl+x");
    assert_eq!(run.text(), "a\u{fffd}b\n");
    run.press("ctrl+s");
    run.press("alt+s");
    assert!(run.app.prompt.is_none() && run.app.notice.starts_with("not saved"));
    run.app.run_command(Command::EditAnyway);
    run.typed("e");
    run.typed("x");
    run.save();
    assert_eq!(run.file("a"), "xa\u{fffd}b\n");

    let binary = run.path("b");
    run.app.open(binary, false);
    run.until("question", asks);
    run.answer("o");
    run.until("open", |app| app.documents.len() == 2);
    assert_eq!(run.text(), "a\0b");
}

#[test]
fn line_endings_are_kept_and_matched() {
    let mut run = start(&[("a", "one\r\ntwo\nthree\r\n")], &["a"]);
    run.press("enter");
    run.event(Event::Paste("p\rq\nr\r\n".into()));
    run.save();
    let expected = "\r\np\r\nq\r\nr\r\none\r\ntwo\nthree\r\n";
    assert_eq!(fs::read(run.path("a")).unwrap(), expected.as_bytes());
}

#[test]
fn a_lone_carriage_return_survives_cut_and_paste() {
    let mut run = start(&[("a", "a\rb\r\nc\r\n")], &["a"]);
    for key in ["ctrl+a", "ctrl+x", "ctrl+v"] {
        run.press(key);
    }
    run.until("pasted", |app| app.wait.is_none());
    run.press("end");
    run.typed("d");
    run.save();
    assert_eq!(run.file("a"), "a\rb\r\nc\r\nd");
}

#[test]
fn configuration_files_have_templates_however_they_are_named() {
    let templates = [
        ("settings.toml", Settings::default().file()),
        ("keys.toml", config::keys_template()),
        ("llm.toml", llm::TEMPLATE.to_owned()),
        ("themes/mine.toml", themes::template()),
    ];
    // Goes up from this folder to the root, as tests cannot change folder.
    let here = env::current_dir().unwrap();
    let up = "../".repeat(here.components().count() - 1);
    for (name, template) in templates {
        let mut run = start(&[], &[]);
        fs::create_dir_all(run.path("config/themes")).unwrap();
        std::os::unix::fs::symlink(run.path("config"), run.path("link")).unwrap();
        for folder in ["config", "link"] {
            let path = run.path(folder).join(name);
            let path = Path::new(&up).join(path.strip_prefix("/").unwrap());
            run.app.open(path, false);
            run.until("open", |app| app.wait.is_none());
            assert_eq!(run.text(), template, "{folder}/{name}");
            run.press("ctrl+w");
        }
    }
}

#[test]
fn unsaved_text_is_copied_and_the_copy_removed() {
    let mut run = start(&[("a", "text")], &["a"]);
    run.typed("x");
    let begun = Instant::now();
    run.until("copy", |app| app.documents[0].kept.is_some());
    assert!(begun.elapsed() < Duration::from_secs(2));
    run.app.finish_keeping();
    assert_eq!(run.copies(), 1);
    run.save();
    run.app.finish_keeping();
    assert_eq!(run.copies(), 0);
    // Undoing back to the saved text needs no copy.
    run.typed("y");
    run.app.keep_all();
    assert_eq!(run.copies(), 1);
    run.press("ctrl+z");
    run.app.keep_all();
    assert_eq!(run.copies(), 0);
}

#[test]
fn being_stopped_keeps_copies_but_quitting_does_not() {
    for stop in [true, false] {
        let mut run = start(&[("a", "text")], &["a"]);
        run.typed("x");
        if stop {
            run.app.handle(Message::Input(Input::Stop));
        } else {
            run.app.keep_all();
            run.press("ctrl+q");
            run.typed("d");
        }
        assert!(run.app.quit);
        let state = run.path("state");
        run.app.close();
        assert_eq!(copies(&state), usize::from(stop));
    }
}

/// Leaves a copy as if another editor had died.
fn abandon(run: &Run, path: Option<&str>, text: &str) {
    let store = Store::at(&run.path("state")).unwrap();
    let details = Details {
        path: path.map(|p| run.path(p)),
        contents: Contents::Text,
        bom: false,
        print: Fingerprint::Absent,
    };
    let file = store
        .keep_text("9", &details, &Rope::from_str(text))
        .unwrap();
    let name = file.file_name().unwrap().to_str().unwrap();
    // A process number that is never used.
    let mut parts: Vec<_> = name.split('_').collect();
    parts[1] = "4194305";
    fs::rename(&file, run.path("state").join(parts.join("_"))).unwrap();
}

#[test]
fn abandoned_copies_are_offered_when_their_file_opens() {
    let run = start(&[("a", "text")], &[]);
    abandon(&run, Some("a"), "better text");
    let mut run = start_in(run.folder.unwrap(), &["a"]);
    run.until("question", asks);
    assert_eq!(run.text(), "text");
    run.answer("r");
    run.until("restore", |app| app.notice.contains("restored"));
    assert_eq!(run.text(), "better text");
    assert!(run.app.notice.contains("has changed since"));
    assert!(run.app.document().modified());
    assert_eq!(run.file("a"), "text");
    // It is still there until the text is saved.
    run.app.finish_keeping();
    assert_eq!(run.copies(), 1);
    run.save();
    run.app.finish_keeping();
    assert_eq!((run.copies(), &*run.file("a")), (0, "better text"));
}

#[test]
fn a_copy_can_be_restored_after_its_file_is_open() {
    let run = start(&[("a", "text"), ("b", "other")], &[]);
    abandon(&run, Some("a"), "better text");
    let mut run = start_in(run.folder.unwrap(), &["a", "b"]);
    run.until("question", asks);
    run.app.asked_at = None;
    run.press("esc");
    run.until("both", |app| app.documents.len() == 2);
    assert_eq!(run.text(), "other");
    run.app.run_command(Command::Recover);
    run.press("enter");
    run.until("restore", |app| app.notice.contains("restored"));
    assert_eq!(run.text(), "better text");
    run.press("ctrl+z");
    assert_eq!(run.text(), "text");
}

#[test]
fn untitled_copies_are_opened_from_the_list() {
    let run = start(&[], &[]);
    abandon(&run, None, "never saved");
    let mut run = start_in(run.folder.unwrap(), &[]);
    run.until("announcement", |app| app.notice.contains("1 recovery copy"));
    run.app.run_command(Command::Recover);
    run.press("enter");
    run.until("restore", |app| app.notice.contains("restored"));
    assert_eq!(run.text(), "never saved");
    assert!(run.app.document().modified());
    // Another editor that starts now is not offered it.
    let store = Store::at(&run.path("state")).unwrap();
    assert!(store.abandoned().is_empty());
}

impl Run {
    /// Quits, and starts again in the same folder.
    fn again(mut self, open: &[&str]) -> Run {
        let folder = self.folder.take().unwrap();
        self.app.close();
        start_in(folder, open)
    }

    /// What the next start would open.
    fn last(&self) -> Option<PathBuf> {
        let (done, finished) = channel();
        self.app.send(Job::Finish(done));
        finished.recv_timeout(WAIT).unwrap();
        let store = Store::at(&self.path("state")).unwrap();
        store.last_location()
    }

    #[track_caller]
    fn open(&mut self, name: &str) {
        self.app.open(self.path(name), false);
        self.until("open", |app| app.wait.is_none());
    }
}

#[test]
fn the_last_file_opens_again_without_a_path() {
    let run = start(&[("a", "one"), ("b", "two"), ("c", "three")], &["a", "b"]);
    let mut run = run.again(&[]);
    assert_eq!((run.text().as_str(), run.app.documents.len()), ("two", 1));
    // Only what is given opens, and is then the last one.
    let mut run = run.again(&["c"]);
    assert_eq!((run.text().as_str(), run.app.documents.len()), ("three", 1));
    assert_eq!(run.last(), Some(run.path("c")));
    // One that is open already counts, too.
    let mut run = run.again(&["a", "b"]);
    run.open("a");
    assert_eq!(run.last(), Some(run.path("a")));
}

#[test]
fn the_workspace_opens_again_whatever_was_opened_in_it() {
    let mut run = workspace(&[("a", "one")]);
    fs::write(run.path("outside"), "two").unwrap();
    run.open("workspace/a");
    run.open("outside");
    let run = run.again(&[]);
    assert_eq!(run.app.root(), Some(run.path("workspace")));
    assert!(run.app.notice.starts_with("opened "));
    assert_eq!(run.app.focus, Focus::Tree);
    // Also if files are given before and after it.
    let run = run.again(&["outside"]);
    assert_eq!(run.last(), Some(run.path("outside")));
    let mut run = run.again(&["outside", "workspace", "workspace/a"]);
    run.until("all", |app| app.documents.len() == 2);
    assert_eq!(run.last(), Some(run.path("workspace")));
}

#[test]
fn a_new_file_is_the_last_one_once_it_is_saved() {
    let mut run = start(&[("a", "one")], &["a"]);
    run.open("new");
    assert_eq!(run.last(), Some(run.path("a")));
    run.typed("x");
    run.save();
    assert_eq!(run.last(), Some(run.path("new")));
    // Saving a file again does not count, as another yoke may have opened one.
    run.open("a");
    run.app.run_command(Command::PreviousTab);
    run.typed("y");
    run.save();
    assert_eq!(run.last(), Some(run.path("a")));
    run.press("alt+s");
    run.press("ctrl+a");
    let other = run.path("other").display().to_string();
    run.typed(&other);
    run.press("enter");
    run.until("saved", |app| app.notice.contains("other"));
    assert_eq!(run.last(), Some(run.path("other")));
}

#[test]
fn passing_files_and_settings_are_not_the_last_location() {
    let mut run = start(&[("a", "one")], &["a"]);
    for folder in [".git", "temporary/folder", "config"] {
        fs::create_dir_all(run.path(folder)).unwrap();
    }
    for name in [".git/COMMIT_EDITMSG", "temporary/b", "config/settings.toml"] {
        fs::write(run.path(name), "").unwrap();
        run.open(name);
        assert!(run.app.index_of(&run.path(name)).is_some());
        assert_eq!(run.last(), Some(run.path("a")), "{name}");
    }
    // A folder is one that the user has chosen.
    run.open("temporary/folder");
    assert_eq!(run.last(), Some(run.path("temporary/folder")));
}

#[test]
fn a_last_location_that_is_gone_is_not_created_again() {
    for folder in [false, true] {
        let run = start(&[], &[]);
        let gone = run.path("gone");
        if folder {
            fs::create_dir(&gone).unwrap();
        } else {
            fs::write(&gone, "x").unwrap();
        }
        let run = run.again(&["gone"]);
        assert_eq!(run.last(), Some(gone.clone()));
        if folder {
            fs::remove_dir(&gone).unwrap();
        } else {
            fs::remove_file(&gone).unwrap();
        }
        let mut run = run.again(&[]);
        assert!(run.app.notice.ends_with("gone: it is not there any more"));
        assert!(run.app.document().is_unused() && run.app.tree.is_none());
        // It may be on a disk that comes back.
        assert_eq!(run.last(), Some(gone));
    }
}

#[test]
fn the_last_location_does_not_hide_that_there_are_copies() {
    let run = workspace(&[("a", "one")]);
    abandon(&run, None, "never saved");
    let run = run.again(&[]);
    assert!(run.app.tree.is_some());
    assert!(run.app.notice.contains("1 recovery copy"));
    fs::remove_dir_all(run.path("workspace")).unwrap();
    let mut run = run.again(&[]);
    assert!(run.app.tree.is_none());
    assert!(run.app.notice.contains("1 recovery copy"));
    // Later, the user has seen it.
    fs::create_dir(run.path("workspace")).unwrap();
    run.press("right");
    run.open("workspace");
    assert!(run.app.notice.starts_with("opened "));
}

#[test]
fn settings_and_keys_apply_when_saved() {
    let mut run = start(&[], &[]);
    run.app.run_command(Command::Settings);
    run.until("open", |app| app.documents[0].path.is_some());
    assert!(run.text().contains("theme = \"terminal\""));
    assert!(!run.app.document().modified());
    run.press("ctrl+a");
    run.event(Event::Paste("theme = 'dark'\nsoft-wrap = true\n".into()));
    run.save();
    assert_eq!(run.app.notice, "saved and applied");
    assert!(run.app.settings.soft_wrap && run.app.settings.theme == "dark");
    run.typed("!");
    run.press("ctrl+s");
    run.until("error", |app| app.notice.contains("not applied"));
    assert_eq!(run.app.settings.theme, "dark");

    run.app.run_command(Command::Keys);
    run.until("open", |app| app.documents.len() == 2);
    run.press("ctrl+a");
    run.event(Event::Paste("new = 'f5'\n".into()));
    run.save();
    run.press("f5");
    assert_eq!(run.app.documents.len(), 3);
}

#[test]
fn copy_and_paste_with_several_cursors() {
    let mut run = start(&[("a", "ab\ncd\n")], &["a"]);
    run.press("alt+down");
    run.press("shift+right");
    run.press("ctrl+x");
    run.press("end");
    run.press("ctrl+v");
    assert_eq!(run.text(), "ba\ndc\n");
    run.press("esc");
    assert_eq!(run.app.document().buffer.selections().len(), 1);

    let mut run = start(&[("a", "ab\r\ncd\r\n")], &["a"]);
    run.press("alt+down");
    run.press("ctrl+shift+right");
    run.press("ctrl+c");
    run.press("esc");
    run.press("ctrl+end");
    run.press("ctrl+v");
    assert_eq!(run.text(), "ab\r\ncd\r\nab\r\ncd");
}

#[test]
fn pasting_nothing_keeps_the_selection() {
    let mut run = start(&[("a.txt", "precious")], &["a.txt"]);
    run.press("ctrl+a");
    run.press("ctrl+v");
    assert_eq!(run.text(), "precious");
    assert_eq!(run.app.notice, "nothing to paste");
}

#[test]
fn copying_nothing_keeps_the_clipboard() {
    let mut run = start(&[("a", "one\n")], &["a"]);
    for key in ["ctrl+a", "ctrl+c", "ctrl+end", "ctrl+c", "ctrl+x", "ctrl+v"] {
        run.press(key);
    }
    assert_eq!(run.text(), "one\none\n");
    for key in ["ctrl+c", "ctrl+x"] {
        run.press("ctrl+end");
        assert_eq!(run.app.notice, "");
        run.press(key);
        assert_eq!(run.app.notice, "nothing to copy");
        assert_eq!(run.app.clipboard.paste(None), ["one\n"]);
    }
    // The same in a prompt.
    run.press("ctrl+g");
    run.press("ctrl+c");
    assert_eq!(run.app.notice, "nothing to copy");
    assert_eq!(run.app.clipboard.paste(None), ["one\n"]);
}

#[test]
fn a_paste_that_tmux_knows_better_waits_for_it() {
    let mut run = start(&[("a.txt", "1\r\n2\r\n"), ("b.txt", "")], &["a.txt"]);
    let ask = |run: &mut Run, arrived: &str| {
        run.app.clipboard_asked += 1;
        run.app.wait = Some(Wait::Original(
            Instant::now() + PASTE_WAIT,
            arrived.into(),
            None,
        ));
    };
    let answer = |run: &mut Run, original: Option<&str>| {
        let reply = ClipboardReply::Original(original.map(str::to_owned));
        run.app.handle(Message::Clipboard(reply));
    };
    run.press("alt+down");
    ask(&mut run, "a\r\r");
    // Typing and another paste come after it.
    run.typed("x");
    run.event(Event::Paste("y\rz".into()));
    assert_eq!(run.text(), "1\r\n2\r\n");
    answer(&mut run, Some("a\r\n"));
    let pasted = "a\r\nxy\r\nz1\r\na\r\nxy\r\nz2\r\n";
    assert_eq!(run.text(), pasted);
    for _ in 0..3 {
        run.press("ctrl+z");
    }
    assert_eq!(run.text(), "1\r\n2\r\n");
    run.press("esc");
    run.press("ctrl+home");

    // One that it does not know goes in as it arrived.
    ask(&mut run, "a\r\r");
    answer(&mut run, None);
    assert_eq!(run.text(), "a\r\n\r\n1\r\n2\r\n");
    run.press("ctrl+z");
    assert_eq!(run.text(), "1\r\n2\r\n");

    // So does one without an answer in time, and the late answer is ignored.
    ask(&mut run, "b\r\r");
    assert!(run.app.deadline().is_some());
    run.app.tick(Instant::now() + PASTE_WAIT);
    assert_eq!(run.text(), "b\r\n\r\n1\r\n2\r\n");
    ask(&mut run, "c\r\r");
    answer(&mut run, Some("b\r\n"));
    assert_eq!(run.text(), "b\r\n\r\n1\r\n2\r\n");
    answer(&mut run, Some("c\r\n"));
    assert_eq!(run.text(), "b\r\n\r\nc\r\n1\r\n2\r\n");
}

#[test]
fn a_line_pasted_into_a_prompt_loses_its_ending() {
    let mut run = start(&[("a.txt", "a needle")], &["a.txt"]);
    for ending in ["\r", "\n", "\r\n"] {
        run.press("ctrl+f");
        run.press("ctrl+a");
        run.event(Event::Paste(format!("needle{ending}more")));
        assert_eq!(run.app.find.pattern, "needle");
        run.press("esc");
    }
}

#[test]
fn a_huge_column_goes_to_the_end_of_the_line() {
    let mut run = start(&[("a.txt", "one\ntwo\n")], &["a.txt"]);
    run.press("ctrl+g");
    run.typed(&format!("2:{}\r", usize::MAX).replace('\r', ""));
    run.press("enter");
    assert_eq!(run.app.document().buffer.primary().head, 7);
}

#[test]
fn the_palette_runs_commands() {
    let mut run = start(&[("a", "one\ntwo\nthree")], &["a"]);
    run.press("ctrl+p");
    run.typed("go to");
    let screen = run.screen();
    assert!(screen[10].starts_with(">Go to Line"), "{screen:?}");
    assert!(screen[10].ends_with("Ctrl+G"));
    run.press("enter");
    run.typed("3:2");
    run.press("enter");
    assert_eq!(run.app.document().buffer.primary().head, 9);
}

#[test]
fn the_mouse_places_the_cursor_selects_scrolls_and_changes_tabs() {
    let text = "line\n".repeat(50);
    let mut run = start(&[("a", &text), ("b", "b")], &["a", "b"]);
    run.until("both", |app| app.documents.len() == 2);
    run.screen();
    let mouse = mouse_event;
    let left = MouseButton::Left;
    // The marker before the tabs is not one of them.
    run.event(mouse(MouseEventKind::Down(left), 1, 0));
    assert_eq!(run.app.current, 1);
    run.event(mouse(
        MouseEventKind::Down(left),
        MARKER.len() as u16 + 1,
        0,
    ));
    assert_eq!(run.app.document().name(), "a");
    run.screen();
    run.event(mouse(MouseEventKind::ScrollDown, 5, 5));
    assert_eq!(run.screen()[1], "  4 line");
    run.event(mouse(MouseEventKind::Down(left), 6, 1));
    run.event(mouse(MouseEventKind::Drag(left), 5, 2));
    let selection = run.app.document().buffer.primary();
    assert_eq!((selection.anchor, selection.head), (17, 21));
}

#[test]
fn the_scroll_bar_shows_the_place_and_can_be_dragged() {
    let left = MouseButton::Left;
    let handle = |run: &mut Run| {
        run.screen();
        run.app.places.handle.map(|h| (h.x, h.y, h.height))
    };
    // Ten rows of text are on screen, from row 1.
    let mut run = start(&[("a", &"line\n".repeat(39))], &["a"]);
    assert_eq!(handle(&mut run), Some((69, 1, 3)));
    // Its line does not need colours.
    let lines = |run: &mut Run| {
        let screen = run.screen();
        let has = |y: &usize| screen[*y].ends_with('│');
        (1..11).filter(has).collect::<Vec<_>>()
    };
    assert_eq!(lines(&mut run), [1, 2, 3]);
    // The handle can be held at any row, and the mouse may leave the bar.
    run.mouse(MouseEventKind::Down(left), 69, 2);
    assert_eq!(run.app.document().view.top_line(), 0);
    run.mouse(MouseEventKind::Drag(left), 30, 11);
    assert_eq!(run.app.document().view.top_line(), 30);
    assert_eq!(handle(&mut run), Some((69, 8, 3)));
    assert_eq!(lines(&mut run), [8, 9, 10]);
    run.mouse(MouseEventKind::Up(left), 30, 11);
    run.mouse(MouseEventKind::Drag(left), 69, 1);
    assert_eq!(run.app.document().view.top_line(), 30);
    // Elsewhere on the bar, the handle comes to the mouse.
    run.mouse(MouseEventKind::Down(left), 69, 1);
    assert_eq!(run.app.document().view.top_line(), 0);
    let buffer = &run.app.document().buffer;
    assert_eq!(buffer.selections(), [Selection::at(0)]);

    // Also inside a single wrapped line.
    let mut run = start(&[("a", &"word ".repeat(1000))], &["a"]);
    run.mouse(MouseEventKind::Down(left), 69, 1);
    run.mouse(MouseEventKind::Drag(left), 69, 10);
    assert_eq!(handle(&mut run), Some((69, 10, 1)));
    assert!(without_bar(&run.screen()[10]).ends_with("word"));

    let mut run = start(&[("a", "all of it\n")], &["a"]);
    assert_eq!(handle(&mut run), None);

    // A preview in place of the text hides it.
    let mut run = start(&[("a.md", &"line\n\n".repeat(20))], &["a.md"]);
    assert!(handle(&mut run).is_some());
    run.press("alt+p");
    assert_eq!(handle(&mut run), None);
}

#[test]
fn pressing_the_handle_of_the_text_scrolls_nothing() {
    let mut run = start(&[("a", &"line\n".repeat(1000))], &["a"]);
    run.screen();
    for _ in 0..17 {
        run.mouse(MouseEventKind::ScrollDown, 5, 5);
    }
    let top = run.app.document().view.top_line();
    run.screen();
    let handle = run.app.places.handle.unwrap();
    run.mouse(LEFT, 69, handle.y);
    run.mouse(DRAG, 60, handle.y);
    assert_eq!((top, run.app.document().view.top_line()), (51, 51));
    // A key ends it.
    run.press("down");
    run.screen();
    let top = run.app.document().view.top_line();
    run.mouse(DRAG, 69, 10);
    assert_eq!(run.app.document().view.top_line(), top);
}

#[test]
fn hostile_names_are_shown_safely() {
    let mut run = start(&[], &["a\x1b]0;x\x07"]);
    assert!(
        run.screen()[0].starts_with(&format!("{MARKER} a␛]0;x␇")),
        "{:?}",
        run.screen()[0]
    );
}

#[test]
fn tiny_screens_do_not_fail() {
    let mut run = start(&[("a", "some text\n")], &["a"]);
    for key in ["ctrl+p", "ctrl+o", "ctrl+g"] {
        run.press(key);
        for (width, height) in [(0, 0), (1, 1), (3, 2), (5, 3), (200, 4)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|frame| run.app.draw(frame)).unwrap();
        }
        run.press("esc");
    }
    run.app.run_command(Command::ToggleWrap);
    let mut terminal = Terminal::new(TestBackend::new(1, 1)).unwrap();
    terminal.draw(|frame| run.app.draw(frame)).unwrap();
}

// ---- finding and replacing ----

impl Run {
    fn marks(&mut self) -> usize {
        self.screen();
        self.app.marked().len()
    }

    /// Waits for the search that typing started.
    #[track_caller]
    fn summary(&mut self, wanted: &str) {
        self.until(wanted, |app| app.find_summary().contains(wanted));
    }

    fn selected(&mut self) -> String {
        let buffer = &self.app.document().buffer;
        buffer.rope().slice(buffer.primary().range()).to_string()
    }

    fn head(&mut self) -> usize {
        self.app.document().buffer.primary().head
    }
}

#[test]
fn finds_while_typing_and_steps_through() {
    let mut run = start(&[("a", "Foo foo\nfood é foo\n")], &["a"]);
    run.press("ctrl+f");
    run.typed("foo");
    run.summary("1 of 4");
    assert_eq!((run.selected().as_str(), run.marks()), ("Foo", 4));
    run.press("alt+c");
    run.summary("1 of 3");
    assert_eq!(run.head(), 7);
    run.press("alt+w");
    run.summary("1 of 2");
    run.press("f3");
    run.summary("2 of 2");
    assert_eq!(run.head(), 18);
    run.press("enter");
    run.summary("1 of 2");
    assert!(run.app.notice.contains("other end"));
    run.press("f2");
    run.summary("2 of 2");
    // After closing the bar, the same search goes on.
    run.press("esc");
    assert_eq!(run.marks(), 0);
    run.press("f3");
    assert_eq!(run.head(), 7);
    run.typed("X ");
    run.press("f3");
    run.until("next", |app| app.documents[0].buffer.primary().head == 17);
}

#[test]
fn a_search_does_not_move_the_cursor_of_another_tab() {
    let mut run = start(&[("a", "a foo\n"), ("b", "b foo\n")], &["a", "b"]);
    run.until("both", |app| app.documents.len() == 2);
    run.press("ctrl+f");
    run.typed("foo");
    run.summary("1 of 1");
    run.press("esc");
    run.typed("x");
    run.press("f3");
    run.press("alt+left");
    run.until("search", |app| !app.find_summary().contains("searching"));
    assert_eq!((run.text().as_str(), run.head()), ("a foo\n", 0));
}

#[test]
fn typing_after_select_next_waits_for_the_match() {
    let mut run = start(&[("a", "foo bar foo\nfoo\n")], &["a"]);
    // As fast as this, all but the first key arrive during a search.
    for _ in 0..4 {
        run.press("ctrl+d");
    }
    assert!(matches!(run.app.wait, Some(Wait::NextMatch)));
    assert_eq!(run.app.document().buffer.selections().len(), 1);
    run.typed("z");
    run.until("matches", |app| app.wait.is_none());
    assert_eq!(run.text(), "z bar z\nz\n");
    run.press("ctrl+z");
    assert_eq!(run.text(), "foo bar foo\nfoo\n");
    assert_eq!(run.app.document().buffer.selections().len(), 3);

    // Escape goes back to one cursor, also while searching.
    run.press("esc");
    run.press("ctrl+d");
    run.press("esc");
    run.until("escape", |app| app.wait.is_none());
    assert_eq!(run.app.document().buffer.selections().len(), 1);
}

#[test]
fn patterns_are_checked_and_shown() {
    let mut run = start(&[("a", "a1 b22\n")], &["a"]);
    run.press("ctrl+f");
    run.press("alt+x");
    run.typed("[a-z](\\d+");
    let summary = run.app.find_summary();
    assert!(
        summary.contains("[regex]") && summary.contains("unclosed group"),
        "{summary}"
    );
    let screen = run.screen();
    assert!(screen[11].starts_with(" Find: [a-z](\\d+"), "{screen:?}");
    run.typed(")");
    run.summary("1 of 2");
    run.typed("zzz");
    run.summary("0 found");
}

#[test]
fn replaces_one_or_all_with_groups() {
    let mut run = start(&[("a", "a1 b2\r\nc3 c3\r\n")], &["a"]);
    run.press("ctrl+r");
    run.press("alt+x");
    run.typed("(\\w)(\\d)$");
    run.summary("1 of 2");
    run.event(Event::Key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)));
    run.typed("$2-${1}");
    run.press("enter");
    run.until("one", |app| {
        app.documents[0].buffer.rope() == "a1 2-b\r\nc3 c3\r\n"
    });
    run.summary("1 of 1");
    run.press("esc");
    run.press("ctrl+z");
    assert_eq!(run.text(), "a1 b2\r\nc3 c3\r\n");

    run.press("ctrl+r");
    run.press("alt+a");
    run.until("all", |app| app.notice == "replaced 2 matches");
    assert_eq!(run.text(), "a1 2-b\r\nc3 3-c\r\n");
    run.press("esc");
    run.press("ctrl+z");
    assert_eq!(run.text(), "a1 b2\r\nc3 c3\r\n");
}

#[test]
fn a_great_many_replacements_are_one_quick_step() {
    let text = "one é two\n".repeat(30_000);
    let mut run = start(&[("a", &text)], &["a"]);
    run.press("ctrl+r");
    run.typed("é");
    run.event(Event::Key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)));
    run.typed("ee");
    run.press("alt+a");
    run.until("all", |app| app.notice == "replaced 30000 matches");
    assert!(run.text() == "one ee two\n".repeat(30_000));
    run.press("esc");
    run.press("ctrl+z");
    assert!(run.text() == text);
}

#[test]
fn a_read_only_buffer_is_searched_but_not_replaced() {
    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("a"), b"word \xff").unwrap();
    let mut run = start_in(folder, &["a"]);
    run.press("ctrl+r");
    run.typed("word");
    run.summary("1 of 1");
    run.press("alt+a");
    run.event(Event::Key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)));
    run.press("enter");
    assert_eq!(run.text(), "word \u{fffd}");
}

// ---- workspaces ----

fn workspace(files: &[(&str, &str)]) -> Run {
    let folder = tempfile::tempdir().unwrap();
    yoke_test::fill(&folder.path().join("workspace"), files);
    let mut run = start_in(folder, &["workspace"]);
    run.until("tree", |app| {
        app.tree.as_ref().is_some_and(|t| !t.rows.is_empty())
    });
    run
}

impl Run {
    fn tree(&self) -> Vec<String> {
        let rows = self.app.tree.as_ref().unwrap().rows.iter();
        rows.map(|r| format!("{}{}", "  ".repeat(r.depth), r.name))
            .collect()
    }

    #[track_caller]
    fn tree_shows(&mut self, wanted: &[&str]) {
        self.wait(&format!("tree with {wanted:?}"), |run| {
            run.app.tick(Instant::now());
            (run.tree() == wanted).then_some(())
        });
    }

    /// The place of an item in the tree by its name.
    #[track_caller]
    fn row(&self, name: &str) -> usize {
        let rows = &self.app.tree.as_ref().unwrap().rows;
        rows.iter().position(|row| row.name == name).unwrap()
    }

    #[track_caller]
    fn choose(&mut self, name: &str) {
        let row = self.row(name);
        self.app.tree.as_mut().unwrap().chosen = row;
    }

    #[track_caller]
    fn searched(&mut self) {
        self.until("search", |app| {
            app.results.as_ref().is_some_and(|r| r.finished)
        });
    }
}

#[test]
fn the_tree_opens_folders_and_files() {
    let mut run = workspace(&[("b.txt", "b"), ("sub/a.txt", "a"), ("sub/deep/x", "x")]);
    run.tree_shows(&["sub", "b.txt"]);
    run.press("enter");
    run.tree_shows(&["sub", "  deep", "  a.txt", "b.txt"]);
    let screen = run.screen();
    assert!(screen[1].starts_with(">▾ sub"), "{screen:?}");
    assert!(screen[2].starts_with("   ▸ deep"), "{screen:?}");
    run.press("down");
    run.press("down");
    run.press("enter");
    run.until("open", |app| app.documents[0].path.is_some());
    assert_eq!((run.text().as_str(), run.app.focus), ("a", Focus::Editor));
    // Changes made elsewhere appear by themselves.
    fs::write(run.path("workspace/sub/new"), "").unwrap();
    fs::remove_dir_all(run.path("workspace/sub/deep")).unwrap();
    run.tree_shows(&["sub", "  a.txt", "  new", "b.txt"]);
    run.press("f9");
    run.press("left");
    run.press("left");
    run.tree_shows(&["sub", "b.txt"]);
    run.press("esc");
    assert_eq!(run.app.focus, Focus::Editor);
    run.press("f6");
    assert_eq!(run.app.focus, Focus::Editor);
    assert!(!run.screen()[1].contains("sub"));
}

#[test]
fn keys_in_the_tree_do_not_change_the_text() {
    let mut run = workspace(&[("a.txt", "text")]);
    run.press("enter");
    run.until("open", |app| app.documents[0].path.is_some());
    run.press("f9");
    run.typed("xyz");
    run.event(Event::Paste("pasted".into()));
    for key in ["ctrl+v", "ctrl+x", "backspace", "ctrl+z", "shift+tab"] {
        run.press(key);
    }
    assert_eq!(run.text(), "text");
    // Other commands still work.
    run.press("ctrl+n");
    assert_eq!((run.app.documents.len(), run.app.focus), (2, Focus::Editor));
}

#[test]
fn files_and_folders_are_created_and_renamed_with_their_tabs() {
    let mut run = workspace(&[("a.txt", "a"), ("sub/b.txt", "b")]);
    run.app.run_command(Command::TreeNewFile);
    run.typed("a.txt");
    run.press("enter");
    // The chosen row is the folder, so that is where it goes.
    run.until("open", |app| app.documents[0].path.is_some());
    let created = Some(run.path("workspace/sub/a.txt"));
    assert_eq!(run.app.document().path, created);
    run.typed("unsaved");

    run.app.tree.as_mut().unwrap().chosen = 0;
    run.app.run_command(Command::TreeRename);
    let Some(Prompt::Name(_, field)) = &mut run.app.prompt else {
        panic!("did not ask");
    };
    assert_eq!(field.text(), "sub");
    field.set("moved");
    run.press("enter");
    let moved = run.path("workspace/moved/a.txt");
    run.until("rename", |app| {
        app.documents[0].path.as_ref() == Some(&moved)
    });
    assert_eq!(run.text(), "unsaved");
    run.save();
    assert_eq!(run.file("workspace/moved/a.txt"), "unsaved");
    assert!(!run.path("workspace/sub").exists());

    // Nothing is replaced.
    run.until("list", |app| {
        app.tree.as_ref().unwrap().rows[0].name == "moved"
    });
    run.app.tree.as_mut().unwrap().chosen = 0;
    run.app.run_command(Command::TreeRename);
    let Some(Prompt::Name(_, field)) = &mut run.app.prompt else {
        panic!("did not ask");
    };
    field.set("a.txt");
    run.press("enter");
    run.until("refusal", |app| app.notice.contains("exists"));
    assert_eq!(run.file("workspace/a.txt"), "a");
}

/// A workspace with `link` leading to `real`, and `real/sub/a.txt` opened through it.
fn opened_through_a_link() -> Run {
    let mut run = workspace(&[("real/sub/a.txt", "a")]);
    std::os::unix::fs::symlink("real", run.path("workspace/link")).unwrap();
    run.tree_shows(&["link", "real"]);
    run.app.tree.as_mut().unwrap().chosen = 0;
    run.press("enter");
    run.tree_shows(&["link", "  sub", "real"]);
    run.press("down");
    run.press("enter");
    run.tree_shows(&["link", "  sub", "    a.txt", "real"]);
    run.press("down");
    run.press("enter");
    run.until("open", |app| app.documents[0].path.is_some());
    let real = run.path("workspace/real/sub/a.txt");
    assert_eq!(run.app.document().path, Some(real));
    run
}

#[test]
fn tabs_follow_renames_inside_a_linked_folder() {
    let mut run = opened_through_a_link();
    run.typed("unsaved ");
    // First the file, then the folder that holds it.
    for (row, name, now) in [
        (2, "b.txt", "workspace/real/sub/b.txt"),
        (1, "moved", "workspace/real/moved/b.txt"),
    ] {
        run.app.tree.as_mut().unwrap().chosen = row;
        run.app.run_command(Command::TreeRename);
        let Some(Prompt::Name(_, field)) = &mut run.app.prompt else {
            panic!("did not ask");
        };
        field.set(name);
        run.press("enter");
        let now = run.path(now);
        run.until("follow", |app| app.documents[0].path.as_ref() == Some(&now));
    }
    run.tree_shows(&["link", "  moved", "    b.txt", "real"]);
    run.save();
    assert_eq!(run.file("workspace/real/moved/b.txt"), "unsaved a");
    assert!(!run.path("workspace/real/sub").exists());

    // Renaming the link itself moves nothing that it leads to.
    run.app.tree.as_mut().unwrap().chosen = 0;
    run.app.run_command(Command::TreeRename);
    let Some(Prompt::Name(_, field)) = &mut run.app.prompt else {
        panic!("did not ask");
    };
    field.set("other");
    run.press("enter");
    run.tree_shows(&["other", "  moved", "    b.txt", "real"]);
    let still = run.path("workspace/real/moved/b.txt");
    assert_eq!(run.app.document().path, Some(still));
}

#[test]
fn a_file_in_a_linked_folder_is_not_renamed_or_deleted_while_it_is_saved() {
    let mut run = opened_through_a_link();
    run.app.documents[0].saving = Some(0);
    run.app.tree.as_mut().unwrap().chosen = 2;
    run.app.run_command(Command::TreeDelete);
    assert!(run.app.prompt.is_none());
    assert!(run.app.notice.starts_with("still saving"));
    run.app.notice.clear();
    let shown = run.path("workspace/link/sub/a.txt");
    run.app.accept_name(Naming::Rename(shown), "b.txt");
    assert!(run.app.notice.starts_with("still saving"));
}

#[test]
fn saving_just_after_a_rename_or_move_uses_the_new_path() {
    for (from, to) in [
        ("workspace/a.txt", "b.txt"),
        ("workspace/a.txt", "sub/a.txt"),
    ] {
        let mut run = workspace(&[("a.txt", "old"), ("sub/c.txt", "")]);
        let (from, to) = (run.path(from), run.path("workspace").join(to));
        run.app.open(from.clone(), false);
        run.until("open", |app| app.documents[0].path.is_some());
        run.typed("new ");
        // The save is asked for before the rename has been answered.
        let job = disk::TreeJob::Rename(from.clone(), to.clone());
        run.app.send(Job::Tree(job));
        run.save();
        assert!(!from.exists());
        assert_eq!(fs::read_to_string(&to).unwrap(), "new old");
        assert_eq!(run.app.document().path.as_ref(), Some(&to));
        assert!(!run.app.document().modified());
    }
}

#[test]
fn checking_or_reloading_just_after_a_rename_uses_the_new_path() {
    for reload in [false, true] {
        let mut run = workspace(&[("a.txt", "old")]);
        let (from, to) = (run.path("workspace/a.txt"), run.path("workspace/b.txt"));
        run.app.open(from.clone(), false);
        run.until("open", |app| app.documents[0].path.is_some());
        run.app
            .send(Job::Tree(disk::TreeJob::Rename(from, to.clone())));
        if reload {
            run.app.reload(0);
            run.until("reload", |app| app.notice.contains("reloaded"));
        } else {
            run.app.check(0);
            run.until("rename", |app| app.documents[0].path.as_ref() == Some(&to));
            // The first check's answer, then that of the one it leads to.
            fs::write(&to, "new").unwrap();
            run.until("check", |app| app.notice.contains("reloaded"));
            assert_eq!(run.text(), "new");
        }
        assert!(!run.app.document().gone && !run.app.document().modified());
    }
}

#[test]
fn a_file_is_not_renamed_to_the_path_of_another_tab() {
    let mut run = workspace(&[("a.txt", "a"), ("sub/c.txt", "")]);
    for name in ["workspace/b.txt", "workspace/sub/a.txt"] {
        run.app.open(run.path(name), false);
        run.until("open", |app| app.wait.is_none());
    }
    let from = run.path("workspace/a.txt");
    run.app.accept_name(Naming::Rename(from.clone()), "b.txt");
    assert!(run.app.notice.contains("open in another tab"));
    run.app.notice.clear();
    let sub = run.path("workspace/sub");
    run.app.move_into(&from, &sub);
    assert!(run.app.notice.contains("open in another tab"));
    // Something that is there is reported as before.
    run.app.accept_name(Naming::Rename(from.clone()), "sub");
    run.until("refused", |app| app.notice.contains("already exists"));
    assert!(from.exists());
}

#[test]
fn deleting_in_a_linked_folder_marks_the_tab() {
    let mut run = opened_through_a_link();
    let path = run.path("workspace/link/sub/a.txt");
    fs::remove_file(&path).unwrap();
    // Without waiting for the change to be noticed on disk.
    run.app.tree_changed(disk::TreeJob::Delete(path), Ok(()));
    assert!(run.app.document().gone);
}

#[test]
fn deleting_forever_asks_again_and_keeps_open_text() {
    let mut run = workspace(&[("a.txt", "a")]);
    run.press("enter");
    run.until("open", |app| app.documents[0].path.is_some());
    let path = run.path("workspace/a.txt");
    let refused = io::Error::other("no trash here");
    run.app
        .tree_changed(disk::TreeJob::Trash(path.clone()), Err(refused));
    assert!(run.question().contains("forever"));
    assert!(path.exists());
    run.answer("f");
    run.until("deleted", |app| app.documents[0].gone);
    assert!(!path.exists());
    assert_eq!(run.text(), "a");
    assert!(run.app.document().modified());
}

const REPOSITORY: &str = ", with its Git repository and history,";
const CHECKOUT: &str = ", a checkout of a Git repository,";
const UNKNOWN: &str = ", which cannot be checked for a Git repository,";

/// A workspace with every kind of `.git`, each in a closed folder.
fn repositories() -> Run {
    let folder = tempfile::tempdir().unwrap();
    let workspace = folder.path().join("workspace");
    let files = [
        ("above/app/.git/HEAD", ""),
        ("app/.git/HEAD", ""),
        ("broken/a", ""),
        ("file", ""),
        ("linked/a", ""),
        ("module/.git", "gitdir: ../app/.git"),
        ("plain/a", ""),
    ];
    yoke_test::fill(&workspace, &files);
    for (to, link) in [
        ("nowhere", "broken/.git"),
        ("../app/.git", "linked/.git"),
        ("app", "link"),
    ] {
        std::os::unix::fs::symlink(to, workspace.join(link)).unwrap();
    }
    let mut run = start_in(folder, &["workspace"]);
    run.tree_shows(&[
        "above", "app", "broken", "link", "linked", "module", "plain", "file",
    ]);
    run
}

#[test]
fn deleting_says_that_a_folder_is_a_repository() {
    let mut run = repositories();
    // Hidden and then shown, it is the same.
    deleting_says_what_is_lost(&mut run);
    run.toggle_git();
    assert!(run.app.settings.show_git);
    deleting_says_what_is_lost(&mut run);
}

#[track_caller]
fn deleting_says_what_is_lost(run: &mut Run) {
    for (name, what, phrase) in [
        ("app", "the folder ", REPOSITORY),
        ("module", "the folder ", CHECKOUT),
        ("linked", "the folder ", CHECKOUT),
        ("broken", "the folder ", CHECKOUT),
        ("link", "the folder ", ""),
        ("plain", "the folder ", ""),
        // It does not look further down.
        ("above", "the folder ", ""),
        ("file", "", ""),
    ] {
        let path = run.path("workspace").join(name);
        run.choose(name);
        run.press("delete");
        let question = format!("Move {what}{}{phrase} to the trash?", shown(&path));
        assert_eq!(run.question(), question);
        run.press("esc");
        assert!(path.exists());
    }
}

#[test]
fn deleting_forever_says_it_too() {
    let mut run = repositories();
    for (name, phrase) in [
        ("module", CHECKOUT),
        ("plain", ""),
        ("file", ""),
        ("app", REPOSITORY),
    ] {
        let path = run.path("workspace").join(name);
        let refused = io::Error::other("no trash here");
        run.app
            .tree_changed(disk::TreeJob::Trash(path.clone()), Err(refused));
        let path = shown(&path);
        assert_eq!(
            run.question(),
            format!("The trash cannot be used: no trash here. Delete {path}{phrase} forever?")
        );
    }
    assert!(run.path("workspace/app/.git/HEAD").exists());
    run.answer("f");
    run.notices("deleted");
    assert!(!run.path("workspace/app").exists());
    assert!(run.path("workspace/module").exists());
}

#[test]
fn a_folder_that_may_not_be_entered_says_so() {
    if fs::metadata("/proc/self").is_ok_and(|m| std::os::unix::fs::MetadataExt::uid(&m) == 0) {
        return;
    }
    let mut run = workspace(&[("closed/a", ""), ("sub/b", "")]);
    let closed = run.path("workspace/closed");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o600)).unwrap();
    run.press("delete");
    let delete = run.question().to_owned();
    run.press("esc");
    run.drag(1, 5, 2);
    run.mouse(UP, 5, 2);
    let drag = run.question().to_owned();
    run.press("esc");
    run.move_to(0, "sub");
    let command = run.question().to_owned();
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        delete,
        format!("Move the folder {}{UNKNOWN} to the trash?", shown(&closed))
    );
    assert_eq!(drag, format!("Move closed{UNKNOWN} to sub?"));
    assert_eq!(command, drag);
}

#[test]
fn searches_the_workspace_and_opens_results() {
    let mut run = workspace(&[("a.txt", "one\n\tneedle\n"), ("b.txt", "needle needle")]);
    run.press("alt+f");
    run.typed("needle");
    run.press("enter");
    run.searched();
    assert_eq!(run.app.results.as_ref().unwrap().matches(), 3);
    let screen = run.screen().join("\n");
    assert!(
        screen.contains("\"needle\": 3 matches in 2 files"),
        "{screen}"
    );
    // Results arrive in any order.
    let files = &run.app.results.as_ref().unwrap().files;
    let first = files[0].found.path.ends_with("a.txt");
    run.app.results.as_mut().unwrap().chosen = if first { 1 } else { 4 };
    run.press("enter");
    run.until("open", |app| app.documents[0].path.is_some());
    assert_eq!((run.selected().as_str(), run.head()), ("needle", 11));
    assert_eq!(run.app.focus, Focus::Editor);
    run.press("f9");
    run.press("f9");
    assert_eq!(run.app.focus, Focus::Results);
    run.press("ctrl+w");
    assert!(run.app.results.is_none());
    assert_eq!(run.app.documents.len(), 1);
}

#[test]
fn replaces_in_open_buffers_and_files() {
    let files = [
        ("a.txt", "one two"),
        ("b.txt", "two one one"),
        ("c.txt", "one"),
    ];
    let mut run = workspace(&files);
    run.press("enter");
    run.until("open", |app| app.documents[0].path.is_some());
    run.typed("one ");
    run.app.run_command(Command::ReplaceInWorkspace);
    run.typed("(o)ne");
    run.press("alt+x");
    run.event(Event::Key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)));
    run.typed("${1}1");
    run.press("enter");
    run.searched();
    let results = run.app.results.as_ref().unwrap();
    // The unsaved text was searched.
    assert_eq!(results.matches(), 5);
    let place = |name: &str| {
        results
            .files
            .iter()
            .position(|f| f.found.path.ends_with(name))
    };
    let (b, c) = (place("b.txt").unwrap(), place("c.txt").unwrap());
    let row = |wanted: Row| (0..).find(|&n| results.row(n) == Some(wanted)).unwrap();
    let (skip_match, skip_file) = (row(Row::Match(b, 1)), row(Row::File(c)));
    for row in [skip_match, skip_file] {
        run.app.results.as_mut().unwrap().chosen = row;
        run.typed(" ");
    }
    let screen = run.screen().join("\n");
    assert!(
        screen.contains("{one → o1}") && screen.contains("[ ] c.txt"),
        "{screen}"
    );
    run.press("alt+a");
    assert!(
        run.question().starts_with("Replace 3 matches in 2 files?"),
        "{}",
        run.question()
    );
    assert_eq!(run.file("workspace/b.txt"), "two one one");
    run.typed("r");
    run.until("report", |app| {
        app.results.as_ref().unwrap().outcome.is_some()
    });
    assert_eq!(run.text(), "o1 o1 two");
    assert_eq!(run.file("workspace/a.txt"), "one two");
    assert_eq!(run.file("workspace/b.txt"), "two o1 one");
    assert_eq!(run.file("workspace/c.txt"), "one");
    let lines = run.app.results.as_ref().unwrap().outcome.clone().unwrap();
    assert!(
        lines[0].starts_with("3 matches replaced in 2 files"),
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l == "changed: a.txt: 2, not saved yet"),
        "{lines:?}"
    );
    run.press("esc");
    run.press("ctrl+z");
    assert_eq!(run.text(), "one one two");
}

#[test]
fn text_that_changed_after_the_search_is_not_replaced() {
    let mut run = workspace(&[("a.txt", "one"), ("b.txt", "one")]);
    run.press("enter");
    run.until("open", |app| app.documents[0].path.is_some());
    run.app.run_command(Command::ReplaceInWorkspace);
    run.typed("one");
    run.press("enter");
    run.searched();
    run.press("esc");
    run.typed("x");
    fs::write(run.path("workspace/b.txt"), "one more").unwrap();
    run.press("f9");
    run.press("f9");
    run.press("alt+a");
    run.typed("r");
    run.until("report", |app| {
        app.results.as_ref().unwrap().outcome.is_some()
    });
    assert_eq!(
        (run.text().as_str(), &*run.file("workspace/b.txt")),
        ("xone", "one more")
    );
    let lines = run.app.results.as_ref().unwrap().outcome.clone().unwrap();
    assert!(lines[0].contains("2 skipped, 0 failed"), "{lines:?}");
}

// ---- the Markdown preview ----

impl Run {
    /// What is on a screen of some width, once the preview is up to date.
    #[track_caller]
    fn wide(&mut self, width: u16) -> Vec<String> {
        self.wait("preview", |run| {
            let mut terminal = Terminal::new(TestBackend::new(width, 12)).unwrap();
            terminal.draw(|frame| run.app.draw(frame)).unwrap();
            run.app.ask_for_preview();
            let document = &run.app.documents[run.app.current];
            let version = document.buffer.version();
            let current = document.preview.as_ref().is_none_or(|p| {
                let page = &p.page;
                let shown = (page.sheet.version, page.sheet.width);
                page.area.width == 0 || shown == (version, page.area.width)
            });
            current.then(|| {
                terminal.draw(|frame| run.app.draw(frame)).unwrap();
                rows(terminal.backend().buffer())
            })
        })
    }
}

#[test]
fn a_preview_beside_the_source_follows_edits() {
    let mut run = start(&[("a.md", "# Title\n\n- item\n")], &["a.md"]);
    run.wide(100);
    run.press("alt+p");
    let screen = run.wide(100);
    assert!(
        screen[1].contains("# Title") && screen[1].ends_with("│ Title"),
        "{screen:?}"
    );
    assert!(screen[3].contains("- item") && screen[3].ends_with("│ • item"));
    assert_eq!(run.app.focus, Focus::Editor);
    run.typed("New ");
    assert!(run.wide(100)[1].ends_with("│ New # Title"));
    run.press("alt+p");
    assert!(run.wide(100)[1].ends_with("New # Title"));
    assert!(run.app.documents[0].preview.is_none());
}

#[test]
fn a_preview_in_a_narrow_window_replaces_the_source() {
    let mut run = start(&[("a.md", "# Title\n\nfind me\n")], &["a.md"]);
    run.wide(60);
    run.press("alt+p");
    assert_eq!(run.wide(60)[1], "Title");
    // Keys do not change text that is out of sight.
    run.typed("xyz");
    run.press("backspace");
    assert_eq!(run.text(), "# Title\n\nfind me\n");
    run.press("esc");
    assert!(run.wide(60)[1].contains("# Title"));
    run.press("alt+p");
    assert_eq!(run.wide(60)[1], "Title");
    // Finding brings the source back.
    run.press("ctrl+f");
    assert_eq!(run.app.focus, Focus::Editor);
    run.press("esc");
    run.press("f9");
    assert_eq!(run.wide(60)[1], "Title");
    run.press("alt+p");
    assert!(run.wide(60)[1].contains("# Title"));
    assert_eq!(run.app.focus, Focus::Editor);
}

#[test]
fn a_preview_scrolls_with_the_source_and_by_itself() {
    let text: String = (0..60).map(|n| format!("para {n}\n\n")).collect();
    let mut run = start(&[("a.md", &text)], &["a.md"]);
    run.wide(100);
    run.press("alt+p");
    run.wide(100);
    run.press("ctrl+end");
    let screen = run.wide(100);
    assert!(
        screen
            .iter()
            .any(|row| without_bar(row).ends_with("│ para 59")),
        "{screen:?}"
    );
    run.press("f9");
    run.press("home");
    assert!(without_bar(&run.wide(100)[1]).ends_with("│ para 0"));
    run.press("pagedown");
    run.press("down");
    let screen = run.wide(100);
    assert!(without_bar(&screen[1]).ends_with("│ para 5"), "{screen:?}");
}

impl Run {
    /// Uses the mouse on a screen that is wide enough for a preview.
    fn mouse_of(&mut self, width: u16, kind: MouseEventKind, column: u16, row: u16) {
        self.wide(width);
        self.event(mouse_event(kind, column, row));
    }

    /// The columns of the text.
    fn edge(&mut self, width: u16) -> Option<u16> {
        self.wide(width);
        let places = &self.app.places;
        places.edge.map(|edge| edge.x - places.text.x)
    }
}

/// A text of some paragraphs with its preview.
/// Beside its text, with 30 paragraphs that begin with `start0` and so on.
fn long_preview(words: usize) -> Run {
    let words = "word ".repeat(words);
    let text: String = (0..30).map(|n| format!("start{n} {words}\n\n")).collect();
    let mut run = start(&[("a.md", &text)], &["a.md"]);
    run.wide(100);
    run.press("alt+p");
    run.wide(100);
    run
}

fn with_preview(paragraphs: usize) -> Run {
    let text: String = (0..paragraphs).map(|n| format!("para {n}\n\n")).collect();
    let mut run = start(&[("a.md", &text), ("b.md", "b")], &["a.md"]);
    run.wide(100);
    run.press("alt+p");
    run.wide(100);
    run
}

#[test]
fn the_edge_of_a_preview_can_be_dragged() {
    let mut run = with_preview(60);
    for width in [80, 81, 99, 100, 161] {
        assert_eq!(run.edge(width), Some(width / 2));
    }
    // By either of its columns, and as far as both sides keep some room.
    for (from, to, left) in [(50, 60, 60), (61, 41, 40), (40, 3, 20), (21, 99, 80)] {
        run.mouse_of(100, LEFT, from, 3);
        assert!(run.wide(100)[1].contains('┃'));
        run.mouse_of(100, DRAG, to, 30);
        assert_eq!(run.edge(100), Some(left));
        run.mouse_of(100, UP, to, 30);
        run.mouse_of(100, DRAG, 50, 3);
        assert_eq!(run.edge(100), Some(left));
        assert!(!run.wide(100)[1].contains('┃'));
    }
    assert_eq!(run.app.focus, Focus::Editor);
    assert_eq!(run.app.document().buffer.primary(), Selection::at(0));
    // It keeps its share.
    assert_eq!((run.edge(200), run.edge(70)), (Some(160), None));
    run.wide(100);
    run.press("alt+p");
    assert_eq!(run.edge(100), None);
    run.press("alt+p");
    assert_eq!(run.edge(100), Some(80));
    let other = run.path("b.md");
    run.app.open(other, false);
    run.until("open", |app| app.documents.len() == 2);
    run.press("alt+p");
    assert_eq!(run.edge(100), Some(80));
}

#[test]
fn dragging_the_edge_ends_without_a_release_too() {
    const MOVED: MouseEventKind = MouseEventKind::Moved;
    for end in ["moved", "key", "prompt", "narrow"] {
        let mut run = with_preview(60);
        run.mouse_of(100, LEFT, 50, 3);
        run.mouse_of(100, DRAG, 60, 3);
        match end {
            "moved" => run.mouse_of(100, MOVED, 70, 3),
            "key" => run.press("down"),
            "prompt" => {
                run.press("ctrl+g");
                run.press("esc");
            }
            _ => run.mouse_of(70, DRAG, 30, 3),
        }
        run.mouse_of(100, DRAG, 30, 3);
        assert_eq!(run.edge(100), Some(60), "{end}");
        assert_eq!(run.app.document().buffer.selections().len(), 1);
    }
    // The mouse shows where it is, and the wheel does not let go.
    let mut run = with_preview(60);
    run.mouse_of(100, MOVED, 51, 3);
    assert!(run.wide(100)[1].contains('┃'));
    run.mouse_of(100, MOVED, 52, 3);
    assert!(!run.wide(100)[1].contains('┃'));
    run.mouse_of(100, LEFT, 51, 3);
    run.mouse_of(100, MouseEventKind::ScrollDown, 51, 3);
    run.mouse_of(100, DRAG, 41, 3);
    assert_eq!(run.edge(100), Some(40));
}

#[test]
fn the_edge_leaves_its_neighbours_alone() {
    let mut run = with_preview(60);
    // The scroll bar is just beside it.
    run.mouse_of(100, LEFT, 49, 9);
    assert!(run.app.document().view.top_line() > 60);
    // Its release was missed.
    run.mouse_of(100, LEFT, 50, 3);
    let top = run.app.document().view.top_line();
    run.mouse_of(100, DRAG, 55, 1);
    assert_eq!(run.app.document().view.top_line(), top);
    assert_eq!(run.edge(100), Some(55));
    run.mouse_of(100, UP, 55, 1);
    // A selection goes on across it.
    run.press("ctrl+home");
    run.mouse_of(100, LEFT, 5, 1);
    run.mouse_of(100, DRAG, 55, 3);
    assert_eq!(run.edge(100), Some(55));
    assert_eq!(run.app.document().buffer.primary().range(), 0..14);
    // A click in the first column of the preview is not for the edge.
    run.mouse_of(100, UP, 55, 3);
    run.mouse_of(100, LEFT, 57, 3);
    assert_eq!(run.app.focus, Focus::Preview);
}

#[test]
fn a_long_line_stays_when_its_width_changes() {
    let words: String = (0..800).map(|n| format!("w{n} ")).collect();
    let mut run = start(&[("a.md", &words)], &["a.md"]);
    run.wide(100);
    run.press("alt+p");
    for _ in 0..15 {
        run.mouse_of(100, MouseEventKind::ScrollDown, 5, 5);
    }
    let before = run.wide(100);
    for _ in 0..5 {
        for command in [
            Command::EdgeRight,
            Command::EdgeRight,
            Command::EdgeLeft,
            Command::EdgeLeft,
        ] {
            run.app.run_command(command);
            run.wide(100);
        }
        // Another width of the window does the same.
        run.wide(73);
        run.wide(100);
    }
    let first = |screen: &[String]| screen[1][..40].to_owned();
    assert_eq!(first(&run.wide(100)), first(&before));
    assert!(first(&before).contains('w') && !first(&before).contains(" w0 "));
}

#[test]
fn commands_move_the_edge_of_a_preview() {
    let mut run = with_preview(60);
    run.app.run_command(Command::EdgeRight);
    assert_eq!(run.edge(100), Some(54));
    run.press("f9");
    run.app.run_command(Command::EdgeLeft);
    run.app.run_command(Command::EdgeLeft);
    assert_eq!(run.edge(100), Some(46));
    for _ in 0..20 {
        run.app.run_command(Command::EdgeLeft);
    }
    assert_eq!(run.edge(100), Some(20));
    run.app.run_command(Command::EdgeMiddle);
    assert_eq!(run.edge(101), Some(50));
    run.wide(70);
    run.app.run_command(Command::EdgeRight);
    assert_eq!(run.app.notice, "the preview is not beside the text");
    assert_eq!(run.edge(100), Some(50));
}

#[test]
fn a_preview_in_use_keeps_its_place_when_it_gets_wider() {
    let mut run = long_preview(100);
    run.press("f9");
    while !run.wide(100)[1].contains("│ start20") {
        run.press("down");
    }
    for _ in 0..7 {
        run.app.run_command(Command::EdgeLeft);
        assert!(run.wide(100)[1].contains("│ start20"));
    }
    // Also in the middle of a long paragraph.
    let before = run.app.document().page().unwrap().top;
    run.press("down");
    run.press("down");
    for command in [Command::EdgeRight, Command::EdgeLeft].repeat(20) {
        run.app.run_command(command);
        run.wide(100);
    }
    let after = run.app.document().page().unwrap().top;
    assert!((before + 1..=before + 3).contains(&after));
}

/// A row without the handle of the scroll bar at its end.
fn without_bar(row: &str) -> &str {
    row.trim_end_matches('│').trim_end()
}

impl Run {
    /// The column, start and height of the preview's handle, from a drawing
    /// of some width.
    fn bar_of(&mut self, width: u16) -> Option<(u16, u16, u16)> {
        self.wide(width);
        self.handle()
    }

    /// The same as it was drawn last.
    fn handle(&mut self) -> Option<(u16, u16, u16)> {
        let handle = self.app.document().page()?.handle()?;
        Some((handle.x, handle.y, handle.height))
    }

    fn top_of_page(&mut self) -> usize {
        self.app.document().page().unwrap().top
    }
}

/// 39 rows of a preview.
fn twenty() -> Run {
    with_preview(20)
}

#[test]
fn a_preview_has_a_scroll_bar() {
    let mut run = twenty();
    assert_eq!(run.bar_of(100), Some((99, 1, 3)));
    let screen = run.wide(100);
    // The handle of the text, the edge, and the handle of the preview.
    let ends: Vec<_> = (1..11).map(|y| screen[y].matches('│').count()).collect();
    assert_eq!(ends, [3, 3, 2, 1, 1, 1, 1, 1, 1, 1]);
    // Its middle comes to a click.
    run.mouse_of(100, LEFT, 99, 6);
    assert_eq!((run.top_of_page(), run.bar_of(100)), (17, Some((99, 5, 3))));
    // In place of the text too.
    run.press("f9");
    assert_eq!(run.bar_of(60), Some((59, 5, 3)));
    run.mouse_of(60, LEFT, 59, 10);
    assert_eq!((run.top_of_page(), run.bar_of(60)), (29, Some((59, 8, 3))));

    // A short page has no handle, but the same width.
    let mut run = start(&[("a.md", "short\n")], &["a.md"]);
    run.wide(100);
    run.press("alt+p");
    assert_eq!(run.bar_of(100), None);
    assert!(run.wide(100)[1].ends_with("│ short"));
    assert_eq!(run.app.document().page().unwrap().area.width, 47);
    run.press("f9");
    for width in 0..4 {
        run.wide(width);
    }
}

#[test]
fn the_scroll_bar_of_a_preview_can_be_dragged() {
    let mut run = twenty();
    run.press("f9");
    for _ in 0..7 {
        run.press("down");
    }
    run.press("esc");
    let (x, y, _) = run.bar_of(100).unwrap();
    // Taking the handle scrolls nothing.
    run.mouse_of(100, LEFT, x, y + 1);
    run.mouse_of(100, DRAG, 5, y + 1);
    assert_eq!(run.top_of_page(), 7);
    for (to, top) in [(11, 29), (0, 0), (6, 17)] {
        run.mouse_of(100, DRAG, 5, to);
        assert_eq!(run.top_of_page(), top);
    }
    run.mouse_of(100, UP, 5, 6);
    run.mouse_of(100, DRAG, x, 1);
    assert_eq!(run.top_of_page(), 17);
    let document = run.app.document();
    assert_eq!(document.view.top_line(), 0);
    assert_eq!(document.buffer.selections(), [Selection::at(0)]);
    assert_eq!(run.app.focus, Focus::Editor);
    // The page follows again when the text scrolls, but not while typing.
    run.typed("x");
    run.wide(100);
    assert_eq!(run.top_of_page(), 17);
    run.mouse_of(100, MouseEventKind::ScrollDown, 5, 5);
    run.wide(100);
    assert!(run.top_of_page() < 5);
}

#[test]
fn dragging_the_bar_of_a_preview_ends_without_a_release_too() {
    for end in ["moved", "key", "prompt", "closed", "tab", "narrow", "wheel"] {
        let mut run = twenty();
        run.mouse_of(100, LEFT, 99, 1);
        run.mouse_of(100, DRAG, 99, 5);
        let top = run.top_of_page();
        assert_eq!(top, 17);
        match end {
            "moved" => run.mouse_of(100, MouseEventKind::Moved, 99, 6),
            "key" => run.press("right"),
            "prompt" => {
                run.press("ctrl+g");
                run.press("esc");
            }
            "closed" => {
                run.press("alt+p");
                run.wide(100);
                run.mouse_of(100, DRAG, 99, 9);
                assert_eq!(run.app.document().view.top_line(), 0);
                continue;
            }
            "tab" => {
                let other = run.path("b.md");
                run.app.open(other, false);
                run.until("open", |app| app.documents.len() == 2);
                run.mouse_of(100, DRAG, 99, 9);
                run.app.show(0);
            }
            "narrow" => run.mouse_of(70, DRAG, 69, 9),
            _ => {
                run.mouse_of(100, MouseEventKind::ScrollUp, 99, 5);
                assert_eq!(run.top_of_page(), top - 3);
                run.mouse_of(100, DRAG, 99, 8);
                assert_eq!(run.top_of_page(), 29);
                continue;
            }
        }
        run.mouse_of(100, DRAG, 99, 9);
        assert_eq!(run.top_of_page(), top, "{end}");
    }
}

#[test]
fn the_bars_the_edge_and_a_selection_stay_apart() {
    let mut run = twenty();
    // None of these is released.
    run.mouse_of(100, LEFT, 99, 1);
    run.mouse_of(100, DRAG, 99, 5);
    run.mouse_of(100, LEFT, 49, 1);
    run.mouse_of(100, DRAG, 49, 2);
    let text = run.app.document().view.top_line();
    assert!(text > 0);
    run.wide(100);
    run.mouse_of(100, LEFT, 50, 1);
    let page = run.top_of_page();
    run.mouse_of(100, DRAG, 60, 9);
    assert_eq!(run.edge(100), Some(60));
    assert_eq!(run.app.document().view.top_line(), text);
    run.mouse_of(100, LEFT, 99, 10);
    assert_ne!(run.top_of_page(), page);
    run.mouse_of(100, DRAG, 50, 10);
    assert_eq!(run.edge(100), Some(60));
    // A selection goes on over the bar.
    let page = run.top_of_page();
    run.mouse_of(100, LEFT, 5, 1);
    run.mouse_of(100, DRAG, 99, 3);
    assert!(!run.app.document().buffer.primary().range().is_empty());
    assert_eq!(run.top_of_page(), page);
}

#[test]
fn a_new_layout_does_not_let_go_of_the_bar() {
    let mut run = twenty();
    run.mouse_of(100, LEFT, 99, 2);
    run.mouse_of(120, DRAG, 119, 4);
    assert_eq!(run.bar_of(120), Some((119, 3, 3)));
    run.app.documents[0].buffer.insert(&"more\n\n".repeat(100));
    run.wide(100);
    run.mouse_of(100, DRAG, 99, 11);
    let page = run.app.document().page().unwrap();
    assert!(page.is_at_end() && page.sheet.height() > 200);
}

#[test]
fn a_scrolled_preview_keeps_its_place_when_its_width_changes() {
    // By the bar, by the wheel, and by keys before going back to the text.
    for way in ["bar", "wheel", "keys"] {
        let mut run = twenty();
        match way {
            "bar" => run.mouse_of(100, LEFT, 99, 6),
            "wheel" => run.mouse_of(100, MouseEventKind::ScrollDown, 80, 6),
            _ => {
                run.press("f9");
                run.press("pagedown");
            }
        }
        let top = run.top_of_page();
        assert!(top > 0);
        run.app.run_command(Command::EdgeRight);
        run.wide(100);
        run.press("esc");
        run.wide(100);
        assert_eq!(run.top_of_page(), top, "{way}");
    }
    // One that was not scrolled still follows.
    let mut run = long_preview(60);
    for _ in 0..20 {
        run.mouse_of(100, MouseEventKind::ScrollDown, 5, 5);
    }
    for _ in 0..5 {
        run.app.run_command(Command::EdgeLeft);
        run.wide(100);
        let line = run.app.document().view.top_line();
        let page = run.app.document().page().unwrap();
        assert_eq!(page.top, page.sheet.row_of(line));
    }
}

#[test]
fn a_preview_follows_what_is_typed_at_the_end() {
    let mut run = start(&[("a.md", "one\n\ntwo\n\nthree\n\nfour ")], &["a.md"]);
    run.wide(100);
    run.press("alt+p");
    run.wide(100);
    run.press("ctrl+end");
    for n in 0..60 {
        run.typed(&format!("word{n} "));
        run.wide(100);
    }
    let screen = run.wide(100);
    assert!(run.app.document().view.top_line() > 0);
    let shown = |row: &String| row.split("│ ").nth(1).is_some_and(|r| r.contains("word59"));
    assert!(screen.iter().any(shown), "{screen:?}");
    let page = run.app.document().page().unwrap();
    assert!(!page.scrolled);
}

#[test]
fn a_preview_follows_again_after_its_page_was_shorter() {
    let mut run = twenty();
    run.press("ctrl+end");
    run.wide(100);
    let top = run.top_of_page();
    assert!(top > 20);
    // Hides all that comes after it, and then shows it again.
    let buffer = &mut run.app.documents[0].buffer;
    let head = buffer.primary().head;
    buffer.set_selections(vec![Selection::at(0)]);
    buffer.insert("<!--");
    buffer.set_selections(vec![Selection::at(head + 4)]);
    run.wide(100);
    assert!(run.top_of_page() < 5);
    let buffer = &mut run.app.documents[0].buffer;
    buffer.set_selections(vec![Selection { anchor: 0, head: 4 }]);
    buffer.insert("");
    buffer.set_selections(vec![Selection::at(head)]);
    run.wide(100);
    assert_eq!(run.top_of_page(), top);
}

#[test]
fn a_narrow_preview_opens_at_the_place_of_the_text() {
    let mut run = start(
        &[(
            "a.md",
            &(0..60).map(|n| format!("para {n}\n\n")).collect::<String>(),
        )],
        &["a.md"],
    );
    for _ in 0..10 {
        run.mouse_of(70, MouseEventKind::ScrollDown, 5, 5);
    }
    assert_eq!(run.app.document().view.top_line(), 30);
    run.press("alt+p");
    assert!(run.wide(70)[1].starts_with("para 15"));
    // And keeps the place that it was scrolled to, from the first time on.
    for _ in 0..2 {
        run.press("up");
        run.press("up");
        let top = run.top_of_page();
        run.press("esc");
        run.wide(70);
        run.press("f9");
        run.wide(70);
        assert_eq!(run.top_of_page(), top);
    }
}

#[test]
fn a_scrolled_preview_keeps_its_place_when_the_edge_scrolls_the_text() {
    let mut run = long_preview(15);
    for _ in 0..9 {
        run.press("down");
    }
    run.wide(100);
    let line = run.app.document().view.top_line();
    run.mouse_of(100, LEFT, 99, 6);
    let place = |run: &mut Run| {
        run.wide(100);
        let page = run.app.document().page().unwrap();
        (10..20)
            .rev()
            .find(|n| page.sheet.row_of(n * 2) <= page.top)
            .unwrap()
    };
    let before = place(&mut run);
    for _ in 0..7 {
        run.app.run_command(Command::EdgeLeft);
        assert_eq!(place(&mut run), before);
    }
    // The text did scroll, to keep the cursor in sight.
    assert_ne!(run.app.document().view.top_line(), line);
    // When the user scrolls it, the preview follows.
    run.mouse_of(100, MouseEventKind::ScrollDown, 5, 5);
    run.mouse_of(100, MouseEventKind::ScrollDown, 5, 5);
    run.wide(100);
    let line = run.app.document().view.top_line();
    let page = run.app.document().page().unwrap();
    assert_eq!(page.top, page.sheet.row_of(line));
}

#[test]
fn a_click_after_changing_tabs_does_not_need_a_drawing() {
    let mut run = twenty();
    let other = run.path("b.md");
    run.app.open(other, false);
    run.until("open", |app| app.documents.len() == 2);
    run.press("alt+p");
    run.wide(100);
    for _ in 0..5 {
        run.app.run_command(Command::EdgeLeft);
    }
    run.wide(100);
    run.app.show(0);
    run.event(mouse_event(LEFT, 40, 3));
    assert_eq!(run.app.focus, Focus::Preview);
}

#[test]
fn nothing_of_the_text_shows_through_a_preview_in_its_place() {
    for theme in yoke_tui::THEMES {
        let mut run = start(&[("a.md", "some *text* here\n\nmore\n")], &["a.md"]);
        run.app.theme = theme.1;
        run.press("ctrl+a");
        run.wide(60);
        run.press("alt+p");
        run.wide(60);
        let mut draw = || {
            let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
            terminal.draw(|frame| run.app.draw(frame)).unwrap();
            let cells = terminal.backend().buffer().clone();
            run.press("esc");
            run.press("esc");
            run.press("right");
            run.press("f9");
            cells
        };
        // With all of the text selected, and then with nothing.
        let (selected, plain) = (draw(), draw());
        for y in 1..11 {
            for x in 0..60 {
                assert_eq!(selected[(x, y)], plain[(x, y)], "{x} {y}");
            }
        }
    }
}

#[test]
fn a_prompt_that_opens_by_itself_ends_what_the_mouse_holds() {
    for (x, y) in [(50, 3), (99, 1)] {
        let mut run = with_preview(60);
        run.mouse_of(100, LEFT, x, y);
        run.interrupt();
        run.mouse_of(100, DRAG, 60, 9);
        assert_eq!((run.edge(100), run.top_of_page()), (Some(50), 0));
    }
}

#[test]
fn a_held_bar_belongs_to_one_document() {
    let mut run = twenty();
    let other = run.path("b.md");
    run.app.open(other, false);
    run.until("open", |app| app.documents.len() == 2);
    run.app.document().buffer.insert(&"more\n\n".repeat(50));
    run.press("ctrl+home");
    run.press("alt+p");
    run.wide(100);
    run.app.show(0);
    run.mouse_of(100, LEFT, 99, 1);
    run.app.show(1);
    run.mouse_of(100, DRAG, 99, 9);
    assert_eq!(run.top_of_page(), 0);
}

#[test]
fn a_handle_that_got_smaller_stays_under_the_mouse() {
    let mut run = twenty();
    run.mouse_of(100, LEFT, 99, 3);
    run.app.documents[0].buffer.insert(&"more\n\n".repeat(200));
    run.mouse_of(100, DRAG, 99, 6);
    assert_eq!(run.bar_of(100), Some((99, 6, 1)));
}

#[test]
fn taking_the_edge_ends_the_other_holds() {
    let mut run = twenty();
    run.mouse_of(100, LEFT, 99, 1);
    run.app.selecting = true;
    run.mouse_of(100, LEFT, 50, 3);
    assert!(!run.app.selecting);
    run.mouse_of(100, UP, 50, 3);
    run.mouse_of(100, DRAG, 99, 9);
    assert_eq!(run.top_of_page(), 0);
}

#[test]
fn a_scrolled_preview_keeps_its_place_when_its_rows_wrap_anew() {
    let words = "word ".repeat(30);
    let text: String = (0..30).map(|n| format!("start{n} {words}\n\n")).collect();
    let mut run = start(&[("a.md", &text)], &["a.md"]);
    run.wide(100);
    run.press("alt+p");
    run.mouse_of(100, LEFT, 99, 6);
    let first = |run: &mut Run| {
        run.wide(100);
        let page = run.app.document().page().unwrap();
        let line = (0..60).rev().find(|n| page.sheet.row_of(*n) <= page.top);
        (page.top, line)
    };
    let (row, line) = first(&mut run);
    for _ in 0..5 {
        run.app.run_command(Command::EdgeRight);
    }
    let after = first(&mut run);
    assert!(after.0 > row + 10, "{row} {after:?}");
    assert_eq!(after.1, line);
}

#[test]
fn the_handle_of_a_preview_has_the_colour_of_bars() {
    let mut run = twenty();
    run.app.theme = Theme::DARK;
    run.wide(100);
    let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();
    terminal.draw(|frame| run.app.draw(frame)).unwrap();
    let screen = terminal.backend().buffer();
    assert_eq!(Some(screen[(99, 1)].bg), Theme::DARK.bar.bg);
    assert_eq!(Some(screen[(99, 9)].bg), Theme::DARK.text.bg);
}

#[test]
fn links_open_files_beside_the_document() {
    let mut run = start(
        &[
            ("a.md", "x [one](b%20c.md#part) [two](ftp://d)\n"),
            ("b c.md", "other"),
        ],
        &["a.md"],
    );
    run.wide(100);
    run.press("alt+p");
    run.wide(100);
    run.press("f9");
    run.press("tab");
    run.press("tab");
    assert_eq!(run.wide(100)[11], " link: ftp://d");
    run.press("enter");
    assert_eq!(run.app.notice, "cannot open ftp://d");
    run.press("shift+tab");
    assert_eq!(run.wide(100)[11], " link: b%20c.md#part");
    run.press("enter");
    run.until("open", |app| app.documents.len() == 2);
    assert_eq!(
        (run.text().as_str(), run.app.focus),
        ("other", Focus::Editor)
    );
    // The new document has no preview of its own.
    assert!(!run.wide(100)[1].contains('│'));

    // A click does the same.
    run.press("alt+left");
    run.app.show(0);
    let screen = run.wide(100);
    let place = screen[1].split("│ ").next().unwrap().chars().count() as u16;
    run.event(mouse_event(
        MouseEventKind::Down(MouseButton::Left),
        place + 2 + 2,
        1,
    ));
    run.until("shown", |app| app.current == 1);
}

#[test]
fn a_large_text_has_no_preview() {
    let mut run = start(&[("a.md", &"text ".repeat(2_100_000))], &["a.md"]);
    run.press("alt+p");
    assert!(run.app.notice.contains("over 10 MB"));
    assert!(run.app.documents[0].preview.is_none());
}

// ---- replacing in a workspace while other things happen ----

impl Run {
    /// Searches the workspace for "one", to replace it with "two".
    #[track_caller]
    fn ready_to_replace(&mut self) {
        self.app.run_command(Command::ReplaceInWorkspace);
        self.typed("one");
        self.event(Event::Key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)));
        self.typed("two");
        self.press("enter");
        self.searched();
    }

    #[track_caller]
    fn outcome(&mut self) -> Vec<String> {
        self.until("report", |app| {
            let results = app.results.as_ref();
            results.is_some_and(|r| r.outcome.is_some())
        });
        self.app.results.as_ref().unwrap().outcome.clone().unwrap()
    }
}

#[test]
fn a_file_opened_after_the_search_is_replaced_in_its_tab() {
    let mut run = workspace(&[("a.txt", "one")]);
    run.ready_to_replace();
    run.press("enter");
    run.until("open", |app| app.documents[0].path.is_some());
    run.app.replace_in_workspace();
    let lines = run.outcome();
    assert!(lines[1].ends_with("not saved yet"), "{lines:?}");
    assert_eq!(
        (run.text().as_str(), &*run.file("workspace/a.txt")),
        ("two", "one")
    );
}

#[test]
fn a_file_opened_and_edited_after_the_search_is_skipped() {
    let mut run = workspace(&[("a.txt", "one")]);
    run.ready_to_replace();
    run.press("enter");
    run.until("open", |app| app.documents[0].path.is_some());
    run.typed("x");
    let text = run.text();
    run.app.replace_in_workspace();
    let lines = run.outcome();
    assert!(lines[1].contains("changed since the search"), "{lines:?}");
    assert_eq!((run.text(), &*run.file("workspace/a.txt")), (text, "one"));
}

#[test]
fn quitting_waits_until_every_file_is_replaced() {
    let names: Vec<_> = (0..50).map(|n| format!("{n}.txt")).collect();
    let files: Vec<_> = names.iter().map(|name| (&**name, "one")).collect();
    let mut run = workspace(&files);
    run.ready_to_replace();
    run.app.replace_in_workspace();
    // The report must not be lost either.
    run.press("ctrl+w");
    run.press("alt+f");
    run.press("enter");
    assert_eq!(run.app.notice, "still replacing");
    run.press("esc");
    run.press("ctrl+q");
    assert!(!run.app.quit);
    run.until("quit", |app| app.quit);
    for name in &names {
        assert_eq!(run.file(&format!("workspace/{name}")), "two");
    }
}

#[test]
fn a_search_can_be_stopped_or_replaced_by_another() {
    let mut run = workspace(&[("a.txt", "one two")]);
    run.press("alt+f");
    run.typed("one");
    run.press("enter");
    run.app.run_command(Command::StopSearch);
    assert!(run.app.results.as_ref().unwrap().finished);
    let old = run.app.results.as_ref().unwrap().number;
    run.press("alt+f");
    run.typed("two");
    run.press("enter");
    run.searched();
    let results = run.app.results.as_ref().unwrap();
    assert_eq!((results.matches(), &*results.pattern), (1, "two"));
    assert!(results.number != old);
}

// ---- the rest ----

#[test]
fn empty_matches_do_not_hold_up_a_search() {
    let mut run = start(&[("a", "ab\ncd\n")], &["a"]);
    run.press("ctrl+f");
    run.press("alt+x");
    run.typed("^");
    run.until("search", |app| !app.find_summary().contains("searching"));
    let mut seen = HashSet::new();
    for _ in 0..4 {
        run.press("f3");
        seen.insert(run.head());
    }
    // Either all are visited, or none are matches.
    assert!(
        seen.len() >= 2 || run.app.find_summary().contains("0 found"),
        "{seen:?}"
    );
}

#[test]
fn save_all_saves_every_modified_buffer() {
    let mut run = start(&[("a", "a"), ("b", "b")], &["a", "b"]);
    for _ in 0..2 {
        run.typed("x");
        run.press("alt+left");
    }
    run.app.run_command(Command::SaveAll);
    run.until("save", |app| app.documents.iter().all(|d| !d.modified()));
    assert_eq!((run.file("a"), run.file("b")), ("xa".into(), "xb".into()));
}

#[test]
fn long_lines_wrap_or_scroll_sideways() {
    let mut run = start(&[("a", &("word ".repeat(30) + "\nnext\n"))], &["a"]);
    let wrapped = run.screen();
    run.app.run_command(Command::ToggleWrap);
    let single = run.screen();
    let next = |screen: &[String]| screen.iter().position(|row| row.contains("next"));
    let (one, other) = (next(&wrapped).unwrap(), next(&single).unwrap());
    assert_eq!((one.min(other), one.max(other) > 2), (2, true));
    run.app.settings.soft_wrap = false;
    run.press("end");
    let screen = run.screen();
    assert!(
        !screen[1].contains("1 word word word word word word word word word word word word word")
    );
}

#[test]
fn the_mouse_uses_the_tree_and_the_results() {
    let mut run = workspace(&[("sub/a.txt", "one\none")]);
    run.mouse(LEFT, 3, 1);
    // Nothing happens until the button is released.
    run.app.refresh_tree();
    assert_eq!(run.tree(), ["sub"]);
    run.mouse(UP, 3, 1);
    run.tree_shows(&["sub", "  a.txt"]);
    run.mouse(LEFT, 5, 2);
    assert!(run.app.wait.is_none());
    run.mouse(UP, 5, 2);
    run.until("open", |app| app.documents[0].path.is_some());
    run.press("alt+f");
    run.typed("one");
    run.press("enter");
    run.searched();
    let screen = run.screen();
    let row = screen
        .iter()
        .position(|row| row.contains("2: one"))
        .unwrap();
    run.mouse(LEFT, 40, row as u16);
    run.until("arrive", |app| app.focus == Focus::Editor);
    assert_eq!((run.selected().as_str(), run.head()), ("one", 7));
}

#[test]
fn each_theme_colours_the_screen() {
    let mut run = start(&[("a.rs", "fn x() {}\n")], &["a.rs"]);
    let mut seen = HashSet::new();
    for name in ["terminal", "light", "dark"] {
        run.app.theme = Theme::named(name).unwrap();
        let mut terminal = Terminal::new(TestBackend::new(40, 5)).unwrap();
        terminal.draw(|frame| run.app.draw(frame)).unwrap();
        seen.insert(format!(
            "{:?}",
            terminal.backend().buffer()[(10, 2)].style()
        ));
    }
    assert_eq!(seen.len(), 3);
}

#[test]
fn the_find_bar_changes_between_file_and_workspace() {
    let mut run = workspace(&[("a.txt", "one")]);
    let bar = |run: &Run| match &run.app.prompt {
        Some(Prompt::Find(bar)) => (bar.in_workspace, bar.replacement.is_some()),
        _ => panic!("no find bar"),
    };
    run.press("ctrl+f");
    run.typed("one");
    for (key, expected) in [
        ("alt+f", (true, false)),
        ("alt+r", (true, true)),
        ("ctrl+r", (false, true)),
        ("ctrl+f", (false, false)),
    ] {
        run.press(key);
        assert_eq!(bar(&run), expected, "{key}");
        assert_eq!(run.app.find.pattern, "one");
    }
}

// ---- the tree's context menu ----

const RIGHT: MouseEventKind = MouseEventKind::Down(MouseButton::Right);
const LEFT: MouseEventKind = MouseEventKind::Down(MouseButton::Left);
const DRAG: MouseEventKind = MouseEventKind::Drag(MouseButton::Left);
const UP: MouseEventKind = MouseEventKind::Up(MouseButton::Left);

impl Run {
    /// Draws, so that places are up to date, and then uses the mouse.
    fn mouse(&mut self, kind: MouseEventKind, column: u16, row: u16) {
        self.screen();
        self.event(mouse_event(kind, column, row));
    }

    fn menu(&self) -> Vec<&'static str> {
        match &self.app.prompt {
            Some(Prompt::Menu(menu)) => menu.items.iter().map(|item| item.name).collect(),
            _ => Vec::new(),
        }
    }

    /// Clicks an item of the open menu.
    #[track_caller]
    fn pick(&mut self, item: &str) {
        let index = self.menu().iter().position(|name| *name == item).unwrap();
        self.screen();
        let place = self.app.places.menu.as_ref().unwrap().items;
        self.mouse(LEFT, place.x + 1, place.y + index as u16);
    }

    fn label(&self) -> String {
        match &self.app.prompt {
            Some(Prompt::Name(_, field)) => field.label.clone(),
            _ => String::new(),
        }
    }
}

#[test]
fn a_right_click_opens_a_menu_for_what_was_clicked() {
    let mut run = workspace(&[("a.txt", "a"), ("sub/b.txt", "b")]);
    run.app.focus = Focus::Editor;
    run.mouse(RIGHT, 5, 1);
    assert_eq!(
        run.menu(),
        [
            "New File",
            "New Folder",
            "Copy File Path",
            "Copy Relative File Path",
            "Rename",
            "Move",
            "Delete"
        ]
    );
    assert_eq!(run.app.focus, Focus::Tree);
    let screen = run.screen();
    assert!(screen[1].starts_with(">▸ sub"), "{screen:?}");
    assert!(
        screen[3].contains("│>New File                │"),
        "{screen:?}"
    );
    assert!(
        screen[4].contains("│ New Folder              │"),
        "{screen:?}"
    );
    // The folder was not opened.
    assert_eq!(run.tree(), ["sub", "a.txt"]);
    run.pick("New Folder");
    let sub = shown(&run.path("workspace/sub"));
    assert_eq!(run.label(), format!("New folder in {sub}"));
    run.typed("new");
    run.press("enter");
    let new = run.path("workspace/sub/new");
    run.until("create", |_| new.is_dir());

    // Beside a file, and in the workspace folder below the list.
    let root = shown(&run.path("workspace"));
    for row in [2, 8] {
        run.mouse(RIGHT, 5, row);
        run.pick("New File");
        assert_eq!(run.label(), format!("New file in {root}"));
        run.press("esc");
    }
    run.mouse(RIGHT, 5, 8);
    assert_eq!(run.menu(), ["New File", "New Folder"]);
    assert_eq!(run.app.tree.as_ref().unwrap().chosen, 1);
    run.press("esc");

    run.mouse(RIGHT, 5, 2);
    run.pick("Rename");
    assert_eq!(run.label(), "Rename to");
    run.press("esc");
    // By keyboard, past the end.
    run.mouse(RIGHT, 5, 2);
    run.typed("x");
    for key in ["down", "up"]
        .into_iter()
        .chain(["down"; 7])
        .chain(["enter"])
    {
        run.press(key);
    }
    let file = shown(&run.path("workspace/a.txt"));
    assert_eq!(run.question(), format!("Move {file} to the trash?"));
}

#[test]
fn a_click_outside_the_menu_only_closes_it() {
    let mut run = workspace(&[("a.txt", "a"), ("sub/b.txt", "b")]);
    for (kind, column, row) in [(LEFT, 3, 1), (LEFT, 50, 5), (LEFT, 12, 0), (RIGHT, 50, 11)] {
        run.mouse(RIGHT, 5, 2);
        run.mouse(kind, column, row);
        assert!(run.app.prompt.is_none());
        assert_eq!(run.app.focus, Focus::Tree);
        assert_eq!(run.tree(), ["sub", "a.txt"]);
        assert!(run.app.wait.is_none());
    }
    // Its border and the wheel do nothing.
    run.mouse(RIGHT, 5, 2);
    run.mouse(LEFT, 5, 3);
    run.mouse(RIGHT, 6, 4);
    run.mouse(MouseEventKind::ScrollDown, 3, 1);
    run.mouse(MouseEventKind::Up(MouseButton::Right), 3, 1);
    run.event(Event::Paste("pasted".into()));
    assert_eq!(run.menu().len(), 7);
    // Another right-click in the pane moves it.
    run.mouse(RIGHT, 2, 1);
    let Some(Prompt::Menu(menu)) = &run.app.prompt else {
        panic!("closed");
    };
    assert_eq!(menu.at, (2, 1));
    run.press("esc");
    assert!(run.app.prompt.is_none());
}

#[test]
fn the_menu_fits_wherever_the_click_was() {
    let mut run = workspace(&[("a.txt", "a")]);
    run.mouse(RIGHT, 5, 1);
    for (width, height) in [(80, 24), (9, 5), (3, 2), (1, 1), (0, 0)] {
        for at in [(0, 0), (79, 0), (0, 23), (79, 23), (26, 12)] {
            let Some(Prompt::Menu(menu)) = &mut run.app.prompt else {
                panic!("closed");
            };
            menu.at = at;
            menu.chosen = 6;
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|frame| run.app.draw(frame)).unwrap();
            let place = run.app.places.menu.as_ref().unwrap();
            assert!(place.area.right() <= width && place.area.bottom() <= height);
            if height == 24 {
                assert_eq!((place.area.width, place.area.height), (27, 9));
                assert!(place.area.y > 0 && place.area.bottom() < height);
            }
            if height >= 5 {
                let screen = terminal.backend().buffer();
                let last = (place.items.x, place.items.bottom() - 1);
                assert_eq!(screen[last].symbol(), ">", "the choice is hidden");
            }
        }
    }
}

#[test]
fn paths_are_copied_from_the_tree() {
    let mut run = workspace(&[("sub/b c.txt", "b")]);
    run.mouse(LEFT, 5, 1);
    run.mouse(UP, 5, 1);
    run.tree_shows(&["sub", "  b c.txt"]);
    let full = |run: &Run, name: &str| {
        let path = run.path("workspace").join(name);
        path.to_str().unwrap().to_owned()
    };
    for (row, name) in [(1, "sub"), (2, "sub/b c.txt")] {
        run.mouse(RIGHT, 5, row);
        run.pick("Copy File Path");
        assert_eq!(run.app.clipboard.paste(None), [full(&run, name)]);
        run.mouse(RIGHT, 5, row);
        run.pick("Copy Relative File Path");
        assert_eq!(run.app.clipboard.paste(None), [name]);
    }
    // From the palette, for what is chosen.
    run.app.run_command(Command::TreeCopyPath);
    assert_eq!(run.app.clipboard.paste(None), [full(&run, "sub/b c.txt")]);
    run.app.run_command(Command::TreeCopyRelativePath);
    assert_eq!(run.app.clipboard.paste(None), ["sub/b c.txt"]);

    // Another name would be worse than none.
    let bad = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"\xff.txt");
    fs::write(run.path("workspace").join(bad), "").unwrap();
    run.tree_shows(&["sub", "  b c.txt", "\u{fffd}.txt"]);
    run.mouse(RIGHT, 5, 3);
    run.pick("Copy File Path");
    assert!(run.app.notice.contains("not valid UTF-8"));
    assert_eq!(run.app.clipboard.paste(None), ["sub/b c.txt"]);
}

#[test]
fn a_menu_never_acts_on_another_file() {
    let mut run = workspace(&[("a.txt", "a"), ("b.txt", "b"), ("c.txt", "c")]);
    run.mouse(RIGHT, 5, 2);
    // Another file takes its row.
    fs::remove_file(run.path("workspace/b.txt")).unwrap();
    run.tree_shows(&["a.txt", "c.txt"]);
    run.pick("Delete");
    assert!(run.app.prompt.is_none());
    assert!(run.app.notice.contains("b.txt is no longer there"));

    // Its own row moves.
    run.mouse(RIGHT, 5, 2);
    fs::write(run.path("workspace/b.txt"), "").unwrap();
    run.tree_shows(&["a.txt", "b.txt", "c.txt"]);
    run.pick("Delete");
    assert!(run.question().contains("c.txt"), "{}", run.question());
}

// ---- moving in the tree ----

impl Run {
    /// Presses on one row of the tree, and drags to another place.
    fn drag(&mut self, from: u16, column: u16, row: u16) {
        self.mouse(LEFT, 5, from);
        self.mouse(DRAG, column, row);
    }

    fn status(&mut self) -> String {
        self.screen()[11].clone()
    }

    /// Runs the Move command on a row, and types a folder.
    #[track_caller]
    fn move_to(&mut self, row: usize, folder: &str) {
        self.app.tree.as_mut().unwrap().chosen = row;
        self.app.run_command(Command::TreeMove);
        let Some(Prompt::Move(_, path)) = &mut self.app.prompt else {
            panic!("did not ask");
        };
        path.field.set(folder);
        self.press("enter");
    }

    fn chosen(&self) -> &str {
        let tree = self.app.tree.as_ref().unwrap();
        &tree.rows[tree.chosen].name
    }

    fn drags(&self) -> bool {
        self.app.tree.as_ref().unwrap().drag.is_some()
    }

    #[track_caller]
    fn notices(&mut self, wanted: &str) {
        self.until(wanted, |app| app.notice.contains(wanted));
    }
}

impl Run {
    /// The columns of the tree in a window of some width.
    fn tree_width(&mut self, window: u16) -> u16 {
        self.wide(window);
        self.app.places.tree.width
    }
}

#[test]
fn the_edge_of_the_tree_can_be_dragged() {
    let mut run = workspace(&[("a.txt", "a"), ("sub/b.txt", "b")]);
    run.press("esc");
    for window in 0..=96 {
        assert_eq!(run.tree_width(window), window / 3);
    }
    assert_eq!(run.tree_width(120), 32);
    for (from, to, width) in [(31, 49, 50), (49, 0, 10), (9, 119, 100), (99, 39, 40)] {
        run.mouse_of(120, LEFT, from, 1);
        assert!(run.wide(120)[1].contains('┃'));
        run.mouse_of(120, DRAG, to, 30);
        assert_eq!(run.tree_width(120), width);
        run.mouse_of(120, UP, to, 30);
        run.mouse_of(120, DRAG, 25, 2);
        assert_eq!(run.tree_width(120), width);
        assert!(!run.wide(120)[1].contains('┃'));
    }
    // It only moved the edge.
    assert_eq!((run.app.focus, run.chosen()), (Focus::Editor, "sub"));
    assert_eq!(run.tree(), ["sub", "a.txt"]);
    assert!(!run.drags() && run.app.to_open.is_empty());
    // Pointing at it shows that it can be moved.
    run.mouse_of(120, MouseEventKind::Moved, 39, 5);
    assert!(run.wide(120)[5].contains('┃'));
    run.mouse_of(120, MouseEventKind::Moved, 40, 5);
    assert!(!run.wide(120)[5].contains('┃'));
}

#[test]
fn the_tree_keeps_its_width() {
    let mut run = workspace(&[("a.txt", "a"), ("sub/b.txt", "b")]);
    run.mouse_of(120, LEFT, 31, 3);
    run.mouse_of(120, DRAG, 59, 3);
    run.mouse_of(120, UP, 59, 3);
    let widths = [70, 29, 30, 120].map(|window| run.tree_width(window));
    assert_eq!(widths, [50, 9, 10, 60]);
    run.press("f6");
    assert_eq!(run.tree_width(120), 0);
    run.press("f6");
    assert_eq!(run.tree_width(120), 60);
    let file = run.path("workspace/a.txt");
    run.app.open(file, false);
    run.until("open", |app| app.documents[0].path.is_some());
    assert_eq!(run.tree_width(120), 60);
    run.app.open(run.path("workspace/sub"), false);
    run.until("sub", |app| {
        app.tree.as_ref().is_some_and(|t| t.root.ends_with("sub"))
    });
    assert_eq!(run.tree_width(120), 60);
}

#[test]
fn dragging_the_edge_of_the_tree_ends_without_a_release_too() {
    for end in ["moved", "key", "prompt", "narrow", "wheel"] {
        let mut run = workspace(&[("a.txt", "a"), ("sub/b.txt", "b")]);
        run.press("esc");
        run.mouse_of(120, LEFT, 31, 3);
        run.mouse_of(120, DRAG, 39, 3);
        match end {
            "moved" => run.mouse_of(120, MouseEventKind::Moved, 60, 3),
            "key" => run.press("right"),
            "prompt" => {
                run.interrupt();
            }
            "narrow" => run.mouse_of(29, DRAG, 15, 3),
            _ => run.mouse_of(120, MouseEventKind::ScrollDown, 39, 3),
        }
        run.mouse_of(120, DRAG, 49, 3);
        let width = if end == "wheel" { 50 } else { 40 };
        assert_eq!(run.tree_width(120), width, "{end}");
    }
}

#[test]
fn the_edge_of_the_tree_leaves_its_neighbours_alone() {
    let text = "some words\n".repeat(20);
    let mut run = workspace(&[("a.txt", &text), ("sub/b.txt", "b")]);
    // A file can be dragged over it, and dropped on it.
    run.mouse_of(120, LEFT, 5, 2);
    run.mouse_of(120, DRAG, 31, 1);
    assert!(run.drags() && !run.wide(120)[1].contains('┃'));
    run.mouse_of(120, UP, 31, 1);
    assert_eq!(run.question(), "Move a.txt to sub?");
    run.press("esc");
    // If the end of that was missed, the next press can take the edge.
    run.mouse_of(120, LEFT, 5, 2);
    run.mouse_of(120, DRAG, 6, 1);
    run.mouse_of(120, LEFT, 31, 1);
    run.mouse_of(120, DRAG, 39, 1);
    run.mouse_of(120, UP, 39, 1);
    assert_eq!(run.tree_width(120), 40);
    assert!(run.app.prompt.is_none() && !run.drags());
    // The menu is still for the row beside it.
    run.mouse_of(120, RIGHT, 39, 2);
    assert!(run.menu().contains(&"Rename"));
    run.press("esc");
    // A selection goes on across it, and the text begins just after it.
    run.app.open(run.path("workspace/a.txt"), false);
    run.until("open", |app| app.documents[0].path.is_some());
    run.mouse_of(120, LEFT, 50, 3);
    run.mouse_of(120, DRAG, 39, 1);
    run.mouse_of(120, UP, 39, 1);
    assert_eq!(run.tree_width(120), 40);
    assert!(!run.app.document().buffer.primary().range().is_empty());
    run.mouse_of(120, LEFT, 40, 4);
    assert_eq!(run.app.document().buffer.primary(), Selection::at(33));
}

#[test]
fn the_mouse_holds_one_edge() {
    let mut run = workspace(&[("a.md", "text"), ("sub/b.txt", "b")]);
    run.app.open(run.path("workspace/a.md"), false);
    run.until("open", |app| app.documents[0].path.is_some());
    run.wide(132);
    run.press("alt+p");
    assert_eq!((run.tree_width(132), run.edge(132)), (32, Some(50)));
    // Neither is released.
    run.mouse_of(132, LEFT, 31, 3);
    run.mouse_of(132, LEFT, 82, 3);
    run.mouse_of(132, DRAG, 92, 3);
    assert_eq!((run.tree_width(132), run.edge(132)), (32, Some(60)));
    run.mouse_of(132, LEFT, 31, 3);
    run.mouse_of(132, DRAG, 21, 3);
    // The preview keeps its share.
    assert_eq!((run.tree_width(132), run.edge(132)), (22, Some(66)));
}

#[test]
fn a_wider_tree_can_hide_the_preview_and_bring_it_back() {
    let mut run = workspace(&[("a.md", "# Title"), ("sub/b.txt", "b")]);
    run.app.open(run.path("workspace/a.md"), false);
    run.until("open", |app| app.documents[0].path.is_some());
    run.wide(120);
    run.press("alt+p");
    run.mouse_of(120, LEFT, 31, 3);
    for focus in [Focus::Editor, Focus::Preview] {
        run.app.focus = focus;
        run.mouse_of(120, DRAG, 39, 3);
        assert_eq!(run.edge(120), Some(40));
        run.mouse_of(120, DRAG, 40, 3);
        assert_eq!(run.edge(120), None);
        let source = run.wide(120)[1].contains("# Title");
        assert_eq!(source, focus == Focus::Editor);
        run.mouse_of(120, DRAG, 39, 3);
        assert_eq!((run.edge(120), run.app.focus), (Some(40), focus));
    }
    // A narrow tree makes room for it in a window of 100.
    assert_eq!(run.edge(100), None);
    run.mouse_of(100, DRAG, 19, 3);
    assert_eq!(run.edge(100), Some(40));
}

#[test]
fn search_results_and_dialogs_fit_beside_a_wide_tree() {
    let mut run = workspace(&[("a.txt", "word"), ("sub/b.txt", "word")]);
    run.press("alt+f");
    run.typed("word");
    run.press("enter");
    run.searched();
    run.mouse_of(120, LEFT, 31, 3);
    run.mouse_of(120, DRAG, 99, 3);
    run.mouse_of(120, UP, 99, 3);
    let results = run.app.places.results;
    assert_eq!((run.tree_width(120), results.width > 0), (100, true));
    assert_eq!(run.app.places.results.x, 100);
    run.app.run_command(Command::CloseResults);
    run.press("alt+y");
    run.app.run_command(Command::NarrowTree);
    assert_eq!(run.tree_width(120), 96);
    assert_eq!(run.app.places.preview.unwrap().x, 96);
}

#[test]
fn commands_move_the_edge_of_the_tree() {
    let mut run = start(&[], &[]);
    run.app.run_command(Command::WidenTree);
    assert_eq!(run.app.notice, "no workspace: open a folder with Open File");
    let mut run = workspace(&[("a.txt", "a")]);
    assert_eq!(run.tree_width(120), 32);
    run.app.run_command(Command::WidenTree);
    assert_eq!(run.tree_width(120), 36);
    run.press("esc");
    run.app.run_command(Command::NarrowTree);
    run.app.run_command(Command::NarrowTree);
    assert_eq!(run.tree_width(120), 28);
    for (command, width) in [(Command::NarrowTree, 10), (Command::WidenTree, 100)] {
        for _ in 0..30 {
            run.app.run_command(command);
        }
        assert_eq!(run.tree_width(120), width);
    }
    run.app.run_command(Command::UsualTree);
    assert_eq!(run.tree_width(120), 32);
    run.press("f6");
    run.wide(120);
    run.app.run_command(Command::WidenTree);
    assert_eq!(run.app.notice, "the workspace tree is hidden");
    // There may be no drawing between two commands.
    run.press("f6");
    run.app.run_command(Command::WidenTree);
    assert_eq!(run.app.notice, "");
    assert_eq!(run.tree_width(120), 36);
    run.wide(29);
    run.app.run_command(Command::WidenTree);
    assert!(run.app.notice.contains("too narrow"));
}

#[test]
fn a_file_is_dragged_to_a_folder_with_its_tab() {
    let mut run = workspace(&[("a.txt", "a"), ("sub/b.txt", "b")]);
    run.mouse(LEFT, 5, 2);
    run.mouse(UP, 5, 2);
    run.until("open", |app| app.documents[0].path.is_some());
    run.typed("unsaved ");
    run.drag(2, 5, 1);
    let screen = run.screen();
    assert!(screen[1].starts_with("+▸ sub"), "{screen:?}");
    assert!(screen[2].starts_with(">  a.txt"), "{screen:?}");
    assert!(screen[11].ends_with("move a.txt to sub"), "{screen:?}");
    run.mouse(UP, 5, 1);
    assert_eq!(run.question(), "Move a.txt to sub?");
    assert!(run.path("workspace/a.txt").exists());
    run.typed("m");
    run.notices("moved a.txt to sub");
    let now = run.path("workspace/sub/a.txt");
    assert_eq!(run.app.document().path, Some(now));
    // The folder stays closed, and is chosen instead.
    run.tree_shows(&["sub"]);
    assert_eq!(run.chosen(), "sub");
    run.save();
    assert_eq!(run.file("workspace/sub/a.txt"), "unsaved a");
    assert!(!run.path("workspace/a.txt").exists());

    // Opening the folder later must not change the choice.
    run.app.focus = Focus::Tree;
    run.press("enter");
    run.tree_shows(&["sub", "  a.txt", "  b.txt"]);
    assert_eq!(run.chosen(), "sub");
    // To the workspace folder, by way of the empty space.
    run.drag(3, 5, 8);
    assert!(run.status().ends_with("move b.txt to the workspace folder"));
    run.mouse(UP, 5, 8);
    assert_eq!(run.question(), "Move sub/b.txt to the workspace folder?");
    run.typed("m");
    run.tree_shows(&["sub", "  a.txt", "b.txt"]);
    assert_eq!(run.chosen(), "b.txt");
    // Onto a file means the folder that holds it.
    run.drag(3, 5, 2);
    run.mouse(UP, 5, 2);
    assert_eq!(run.question(), "Move b.txt to sub?");
    run.press("esc");
    assert_eq!(run.file("workspace/b.txt"), "b");
}

#[test]
fn a_folder_is_moved_with_the_tabs_inside_it() {
    let mut run = workspace(&[("one/deep/a.txt", "a"), ("two/b.txt", "b")]);
    run.press("enter");
    run.tree_shows(&["one", "  deep", "two"]);
    run.app
        .open(run.place.join("workspace/one/deep/a.txt"), false);
    run.until("open", |app| app.documents[0].path.is_some());
    run.typed("unsaved ");
    run.drag(2, 5, 3);
    run.mouse(UP, 5, 3);
    assert_eq!(run.question(), "Move one/deep to two?");
    run.typed("m");
    run.notices("moved deep to two");
    run.tree_shows(&["one", "two"]);
    run.save();
    assert_eq!(run.file("workspace/two/deep/a.txt"), "unsaved a");
    assert!(!run.path("workspace/one/deep").exists());
}

#[test]
fn drops_that_cannot_be_done_say_why() {
    let mut run = workspace(&[("a.txt", "a"), ("sub/deep/b.txt", "b")]);
    std::os::unix::fs::symlink("..", run.path("workspace/sub/up")).unwrap();
    run.press("enter");
    run.tree_shows(&["sub", "  deep", "  up", "a.txt"]);
    for (from, to, why) in [
        (4, 8, "a.txt is already in the workspace folder"),
        (2, 1, "deep is already in sub"),
        (1, 2, "a folder cannot be moved into itself"),
        (4, 3, "this link leads back to a folder above it"),
    ] {
        run.drag(from, 5, to);
        assert!(run.status().ends_with(why), "{:?}", run.status());
        assert!(!run.screen().iter().any(|row| row.starts_with('+')));
        run.mouse(UP, 5, to);
        assert!(run.app.prompt.is_none());
        assert_eq!(run.app.notice, why);
    }
    run.app.documents[0].path = Some(run.path("workspace/a.txt"));
    run.app.documents[0].saving = Some(0);
    run.drag(4, 5, 1);
    run.mouse(UP, 5, 1);
    assert!(run.app.notice.starts_with("still saving"));
    run.app.documents[0].saving = None;

    // The folder goes before its listing is brought up to date.
    run.drag(4, 5, 2);
    fs::remove_dir_all(run.path("workspace/sub/deep")).unwrap();
    run.mouse(UP, 5, 2);
    assert!(run.app.notice.ends_with("is no longer there"));
    assert_eq!(run.file("workspace/a.txt"), "a");
}

#[test]
fn a_drag_that_is_cancelled_does_nothing() {
    let mut run = workspace(&[("a.txt", "a"), ("sub/b.txt", "b")]);
    // Back to where it began, or outside the list.
    for (column, row) in [(5, 2), (50, 2), (5, 0), (5, 11)] {
        run.drag(2, 5, 1);
        run.mouse(DRAG, column, row);
        assert!(run.status().ends_with("release here to cancel the move"));
        run.mouse(UP, column, row);
        assert!(run.app.prompt.is_none() && run.app.wait.is_none());
        assert!(!run.drags());
        assert_eq!(run.app.notice, "not moved");
    }
    // tmux does not report a release over another pane.
    run.drag(2, 5, 1);
    run.mouse(MouseEventKind::Moved, 5, 1);
    assert!(!run.drags());
    run.mouse(UP, 5, 1);
    assert!(run.app.prompt.is_none());
    // A new press begins again.
    run.drag(2, 5, 1);
    run.mouse(LEFT, 5, 2);
    run.mouse(UP, 5, 1);
    assert_eq!(run.question(), "Move a.txt to sub?");
    run.press("esc");
    run.drag(2, 5, 1);
    run.mouse(RIGHT, 5, 1);
    assert!(!run.drags() && !run.menu().is_empty());
    run.press("esc");
    // A key does nothing else.
    for key in ["esc", "delete", "ctrl+n"] {
        run.drag(2, 5, 1);
        run.press(key);
        assert!(!run.drags() && run.app.prompt.is_none(), "{key}");
        assert_eq!((run.app.documents.len(), run.app.focus), (1, Focus::Tree));
    }
    // A question that appears, or the item going.
    run.drag(2, 5, 1);
    run.app.ask("Really?".into(), Vec::new());
    run.app.handle(Message::Input(Input::Resized));
    assert!(!run.drags());
    run.press("esc");
    run.drag(2, 5, 1);
    fs::remove_file(run.path("workspace/a.txt")).unwrap();
    run.tree_shows(&["sub"]);
    assert!(!run.drags());
    assert_eq!(run.tree(), ["sub"]);
}

#[test]
fn selecting_text_and_dragging_in_the_tree_stay_apart() {
    let mut run = workspace(&[("a.txt", "some text"), ("sub/b.txt", "b")]);
    run.mouse(LEFT, 5, 2);
    run.mouse(UP, 5, 2);
    run.until("open", |app| app.documents[0].path.is_some());
    // A drag that begins in the text selects, also over the tree.
    run.mouse(LEFT, 32, 1);
    run.mouse(DRAG, 5, 1);
    assert!(!run.drags());
    run.mouse(UP, 5, 1);
    assert!(run.app.prompt.is_none());
    let selected = run.selected();
    assert!(!selected.is_empty());
    // One that begins in the tree does not.
    run.drag(2, 40, 1);
    run.mouse(UP, 40, 1);
    assert_eq!(run.selected(), selected);
}

#[test]
fn a_drag_scrolls_a_long_list() {
    let names: Vec<String> = (10..40).map(|n| format!("{n}.txt")).collect();
    let mut files: Vec<_> = names.iter().map(|name| (name.as_str(), "")).collect();
    files.push(("sub/x", ""));
    let mut run = workspace(&files);
    // Rows 1 to 10 show the tree.
    run.drag(3, 5, 10);
    let top = |app: &App| app.tree.as_ref().unwrap().top;
    assert_eq!(top(&run.app), 0);
    assert!(run.app.deadline().is_some());
    run.until("scroll", |app| top(app) == 3);
    run.screen();
    // Drawing does not scroll back, and the choice is the same.
    assert_eq!((top(&run.app), run.chosen()), (3, "11.txt"));
    run.mouse(DRAG, 5, 5);
    assert!(run.app.tree.as_ref().unwrap().scroll_due().is_none());
    // The wheel scrolls too, as far as the end.
    for _ in 0..20 {
        run.mouse(MouseEventKind::ScrollDown, 5, 5);
    }
    assert_eq!((top(&run.app), run.chosen()), (21, "11.txt"));
    run.mouse(DRAG, 5, 10);
    assert!(run.app.tree.as_ref().unwrap().scroll_due().is_none());
    for _ in 0..6 {
        run.mouse(MouseEventKind::ScrollUp, 5, 5);
    }
    run.mouse(DRAG, 5, 1);
    run.until("scroll back", |app| top(app) == 0);
    run.mouse(UP, 5, 1);
    assert_eq!(run.question(), "Move 11.txt to sub?");
}

#[test]
fn the_move_command_asks_for_a_folder() {
    let mut run = workspace(&[("a.txt", "a"), ("sub/a.txt", "b"), ("sub/deep/x", "")]);
    fs::write(run.path("workspace/sub/dull"), "").unwrap();
    run.app.tree.as_mut().unwrap().chosen = 1;
    run.app.run_command(Command::TreeMove);
    let Some(Prompt::Move(_, path)) = &run.app.prompt else {
        panic!("did not ask");
    };
    assert_eq!(path.field.label, "Move a.txt to folder");
    assert_eq!(path.field.text(), shown_folder(&run.path("workspace")));
    // Only folders complete it.
    run.typed("sub/d");
    run.press("tab");
    run.until("complete", |app| {
        let Some(Prompt::Move(_, path)) = &app.prompt else {
            return false;
        };
        path.field.text().ends_with("/sub/deep/")
    });
    run.press("enter");
    run.notices("moved a.txt to sub/deep");
    assert_eq!(run.file("workspace/sub/deep/a.txt"), "a");
    run.tree_shows(&["sub"]);
    assert_eq!(run.chosen(), "sub");

    run.press("enter");
    run.tree_shows(&["sub", "  deep", "  a.txt", "  dull"]);
    // A name that is taken, with a path that starts at the workspace folder.
    run.move_to(2, "sub/deep");
    run.notices("sub/deep/a.txt already exists");
    assert_eq!(run.file("workspace/sub/a.txt"), "b");
    assert_eq!(run.file("workspace/sub/deep/a.txt"), "a");
    for (folder, why) in [
        ("nowhere", "there is no folder"),
        ("sub/dull", "there is no folder"),
        ("..", "is not in the workspace"),
        ("", "type a folder"),
        ("sub", "a.txt is already in sub"),
    ] {
        run.app.notice.clear();
        run.move_to(2, folder);
        assert!(run.app.notice.contains(why), "{}", run.app.notice);
    }
    run.move_to(0, "sub/deep");
    assert!(run.app.notice.contains("into itself"));
    // The new row is chosen, as its folder is open.
    run.move_to(3, "sub/deep/../..");
    run.tree_shows(&["sub", "  deep", "  a.txt", "dull"]);
    assert_eq!(run.chosen(), "dull");
}

#[test]
fn moving_works_through_links() {
    let mut run = opened_through_a_link();
    run.typed("unsaved ");
    fs::create_dir(run.path("workspace/real/other")).unwrap();
    run.tree_shows(&["link", "  other", "  sub", "    a.txt", "real"]);
    // The same folder by its other name.
    run.move_to(3, "real/sub");
    assert!(run.app.notice.contains("is already in"));
    run.move_to(2, "real/sub");
    assert!(run.app.notice.contains("into itself"));
    run.move_to(3, "link/other");
    let now = run.path("workspace/real/other/a.txt");
    run.until("follow", |app| app.documents[0].path.as_ref() == Some(&now));
    run.save();
    assert_eq!(run.file("workspace/real/other/a.txt"), "unsaved a");

    // A drop on a link that leaves the workspace says where it goes.
    fs::create_dir(run.path("outside")).unwrap();
    std::os::unix::fs::symlink("../outside", run.path("workspace/out")).unwrap();
    fs::write(run.path("workspace/b.txt"), "b").unwrap();
    run.tree_shows(&["link", "  other", "  sub", "out", "real", "b.txt"]);
    run.drag(6, 5, 4);
    run.mouse(UP, 5, 4);
    let outside = shown(&run.path("outside"));
    assert_eq!(run.question(), format!("Move b.txt to {outside}?"));
    run.typed("m");
    run.notices("moved b.txt to");
    assert_eq!(run.file("outside/b.txt"), "b");
    // The command stays inside.
    run.move_to(0, "out");
    assert!(run.app.notice.contains("is not in the workspace"));
    // A link moves by itself.
    run.move_to(3, "real");
    run.notices("moved out to real");
    let link = fs::symlink_metadata(run.path("workspace/real/out")).unwrap();
    assert!(link.is_symlink() && run.path("outside/b.txt").exists());
}

#[test]
fn dragging_a_repository_says_so() {
    let mut run = workspace(&[("app/.git/HEAD", ""), ("module/.git", ""), ("sub/a", "")]);
    run.drag(2, 5, 3);
    run.mouse(UP, 5, 3);
    assert_eq!(run.question(), format!("Move module{CHECKOUT} to sub?"));
    run.press("esc");
    run.drag(1, 5, 3);
    run.mouse(UP, 5, 3);
    assert_eq!(run.question(), format!("Move app{REPOSITORY} to sub?"));
    run.press("esc");
    assert!(run.app.prompt.is_none() && run.app.wait.is_none());
    assert!(run.path("workspace/app/.git/HEAD").exists());
    run.drag(1, 5, 3);
    run.mouse(UP, 5, 3);
    run.typed("m");
    run.notices("moved app to sub");
    assert!(run.path("workspace/sub/app/.git/HEAD").exists());
}

#[test]
fn the_move_command_asks_about_a_repository() {
    let mut run = workspace(&[
        ("app/.git/HEAD", ""),
        ("app/a.txt", "a"),
        ("app/deep/b", ""),
        ("module/.git", ""),
        ("other/c", ""),
        ("plain/d", ""),
        ("sub/e", ""),
    ]);
    run.app.open(run.place.join("workspace/app/a.txt"), false);
    run.until("open", |app| app.documents[0].path.is_some());
    run.typed("unsaved ");

    // What cannot be done is said at once.
    for (folder, why) in [
        (".", "app is already in the workspace folder"),
        ("app/deep", "a folder cannot be moved into itself"),
    ] {
        run.move_to(0, folder);
        assert!(run.app.prompt.is_none());
        assert_eq!(run.app.notice, why);
    }
    run.app.documents[0].saving = Some(0);
    run.move_to(0, "sub");
    assert!(run.app.prompt.is_none());
    assert!(run.app.notice.starts_with("still saving"));
    run.app.documents[0].saving = None;
    run.app.open(run.place.join("workspace/sub/app"), false);
    run.until("new file", |app| app.documents.len() == 2);
    run.move_to(0, "sub");
    assert!(run.app.prompt.is_none());
    assert!(run.app.notice.ends_with("already open in another tab"));
    run.press("ctrl+w");
    assert_eq!(run.app.documents.len(), 1);

    // The folder goes while the question is open.
    run.move_to(1, "other");
    assert_eq!(run.question(), format!("Move module{CHECKOUT} to other?"));
    fs::remove_dir_all(run.path("workspace/other")).unwrap();
    run.typed("m");
    assert!(run.app.notice.ends_with("other is no longer there"));
    run.tree_shows(&["app", "module", "plain", "sub"]);

    run.move_to(0, "sub");
    assert_eq!(run.question(), format!("Move app{REPOSITORY} to sub?"));
    run.press("esc");
    assert!(run.app.prompt.is_none() && run.app.wait.is_none());
    assert!(run.path("workspace/app/.git/HEAD").exists());
    run.move_to(0, "sub");
    run.typed("m");
    run.notices("moved app to sub");
    let now = run.path("workspace/sub/app/a.txt");
    assert_eq!(run.app.document().path, Some(now));
    assert_eq!(run.text(), "unsaved a");
    run.tree_shows(&["module", "plain", "sub"]);

    // Any other folder moves without a question.
    run.move_to(1, "sub");
    assert!(run.app.prompt.is_none());
    run.notices("moved plain to sub");
    assert!(run.path("workspace/sub/plain/d").exists());
}

// ---- `.git` in the tree ----

/// A workspace with a settings file.
fn workspace_with(settings: &str, files: &[(&str, &str)]) -> Run {
    let folder = tempfile::tempdir().unwrap();
    yoke_test::fill(&folder.path().join("workspace"), files);
    yoke_test::fill(folder.path(), &[(SETTINGS, settings)]);
    start_in(folder, &["workspace"])
}

const HINT: &str = ".git is hidden: to see it, use Workspace Tree: Show or Hide .git";

impl Run {
    fn toggle_git(&mut self) {
        self.app.run_command(Command::ToggleGit);
    }

    /// Changes the settings as another yoke would.
    fn show_git(&mut self, show: bool) {
        fs::write(self.path(SETTINGS), format!("show-git = {show}\n")).unwrap();
        self.read_settings();
        assert_eq!(self.app.settings.show_git, show);
    }

    /// Opens a folder in the tree, and waits for what is in it.
    #[track_caller]
    fn unfold(&mut self, row: usize) {
        self.app.tree.as_mut().unwrap().chosen = row;
        self.app.activate_tree_row();
        self.until("folder", |app| {
            let rows = &app.tree.as_ref().unwrap().rows;
            let inside = rows.get(row + 1).is_some_and(|r| r.depth > rows[row].depth);
            rows[row].expanded && inside
        });
    }

    /// The folders that are open, and so watched.
    fn folders(&self) -> Vec<String> {
        let tree = self.app.tree.as_ref().unwrap();
        let folders = tree.folders();
        let mut folders: Vec<_> = folders.iter().map(|f| below(&tree.root, f)).collect();
        folders.sort();
        folders
    }
}

#[test]
fn the_tree_leaves_out_git() {
    let folder = tempfile::tempdir().unwrap();
    let workspace = folder.path().join("workspace");
    let files = [
        (".GIT", ""),
        (".git/HEAD", ""),
        (".github/a", ""),
        (".gitignore", ""),
        ("bare.git/HEAD", ""),
        ("sub/.git/HEAD", ""),
        ("sub/broken/a", ""),
        ("sub/file/.git", ""),
        ("sub/link/a", ""),
    ];
    yoke_test::fill(&workspace, &files);
    for (to, link) in [("nowhere", "sub/broken/.git"), ("../.git", "sub/link/.git")] {
        std::os::unix::fs::symlink(to, workspace.join(link)).unwrap();
    }
    let mut run = start_in(folder, &["workspace"]);
    run.tree_shows(&[".github", "bare.git", "sub", ".GIT", ".gitignore"]);
    assert_eq!(run.chosen(), ".github");
    run.unfold(2);
    for row in [5, 3] {
        run.unfold(row);
    }
    // This one has nothing else.
    run.choose("file");
    run.press("enter");
    let all = [
        ".github",
        "bare.git",
        "sub",
        "  broken",
        "    a",
        "  file",
        "  link",
        "    a",
        ".GIT",
        ".gitignore",
    ];
    run.tree_shows(&all);
    run.until("list", |app| app.wait.is_none());
    // A listing that is made again has it too.
    fs::write(run.path("workspace/sub/file/b"), "").unwrap();
    run.app.run_command(Command::RefreshTree);
    let mut all = all.to_vec();
    all.insert(6, "    b");
    run.tree_shows(&all);

    // A file or a link at the top.
    for link in [None, Some("a.txt"), Some("nowhere")] {
        let folder = yoke_test::folder(&[("workspace/a.txt", "")]);
        let git = folder.path().join("workspace/.git");
        match link {
            None => fs::write(git, "").unwrap(),
            Some(to) => std::os::unix::fs::symlink(to, git).unwrap(),
        }
        let mut run = start_in(folder, &["workspace"]);
        run.tree_shows(&["a.txt"]);
        run.toggle_git();
        run.tree_shows(&[".git", "a.txt"]);
    }
}

#[test]
fn git_as_the_workspace_shows_its_contents() {
    for (place, shows) in [
        ("workspace/.git", &["hooks", "HEAD"][..]),
        ("workspace/.git/hooks", &["a"][..]),
    ] {
        let folder = yoke_test::folder(&[
            ("workspace/.git/HEAD", ""),
            ("workspace/.git/hooks/a", ""),
            ("workspace/.git/hooks/.git", ""),
        ]);
        let mut run = start_in(folder, &[place]);
        run.tree_shows(shows);
        // Nothing here counts as hidden, except another `.git`.
        let root = run.path(place);
        run.app.accept_name(Naming::Folder(root.clone()), "new");
        run.until("new folder", |app| {
            let tree = app.tree.as_ref().unwrap();
            tree.rows.get(tree.chosen).is_some_and(|r| r.name == "new")
        });
        assert_ne!(run.app.notice, HINT);
        fs::write(root.join("new/b"), "").unwrap();
        let row = run.row("new");
        run.unfold(row);
        run.toggle_git();
        run.toggle_git();
        assert_eq!(run.folders(), ["", "new"]);
        assert_eq!(run.chosen(), "new");
    }
}

#[test]
fn a_workspace_with_only_git_looks_empty() {
    let mut run = workspace_with("", &[(".git/HEAD", "")]);
    run.toggle_git();
    run.tree_shows(&[".git"]);
    run.toggle_git();
    assert!(run.tree().is_empty());
    // Nothing is chosen, and keys and the mouse do nothing.
    run.mouse(LEFT, 5, 1);
    run.press("enter");
    run.press("delete");
    assert!(run.app.prompt.is_none());
}

#[test]
fn showing_git_is_kept_in_the_settings() {
    let text = |rest: &str| format!("# mine\ntheme = 'dark' # why\n{rest}");
    let mut run = workspace_with(&text(""), &[(".git/HEAD", ""), ("a.txt", "")]);
    run.tree_shows(&["a.txt"]);
    run.toggle_git();
    assert_eq!(run.tree(), [".git", "a.txt"]);
    run.written();
    assert_eq!(run.app.notice, ".git is now shown in the workspace tree");
    assert_eq!(run.file(SETTINGS), text("show-git = true\n"));
    let mut run = run.again(&["workspace"]);
    run.tree_shows(&[".git", "a.txt"]);
    // While the tree is not there to be seen.
    run.press("f6");
    run.toggle_git();
    run.written();
    assert_eq!(run.app.notice, ".git is now hidden in the workspace tree");
    assert_eq!(run.file(SETTINGS), text("show-git = false\n"));
    assert!(!run.app.tree.as_ref().unwrap().visible);
    run.press("f6");
    assert_eq!(run.tree(), ["a.txt"]);

    // Without a workspace, it counts for the next one.
    let mut run = with_settings("");
    fs::create_dir_all(run.path("workspace/.git")).unwrap();
    run.toggle_git();
    run.written();
    assert_eq!(run.app.notice, ".git is now shown in the workspace tree");
    assert_eq!(run.file(SETTINGS), "show-git = true\n");
    run.app.open(run.path("workspace"), false);
    run.until("workspace", |app| app.tree.is_some());
    run.tree_shows(&[".git"]);

    // It stays in use if it cannot be written.
    let mut run = workspace_with("colour = 1\n", &[(".git/HEAD", ""), ("a.txt", "")]);
    run.tree_shows(&["a.txt"]);
    run.toggle_git();
    run.written();
    assert!(run.app.notice.contains("but not kept: there is no setting"));
    assert_eq!(run.tree(), [".git", "a.txt"]);
}

#[test]
fn the_tree_follows_the_settings_file() {
    let folder = yoke_test::folder(&[
        (SETTINGS, "theme = 'mine'\n"),
        ("config/themes/mine.toml", ""),
        ("workspace/.git/HEAD", ""),
        ("workspace/a.txt", ""),
    ]);
    let mut one = start_at(folder.path(), &["workspace"]);
    let mut two = start_at(folder.path(), &["workspace"]);
    for run in [&mut one, &mut two] {
        run.tree_shows(&["a.txt"]);
        run.until("theme", |app| app.theme_asked.is_none());
        run.app.notice.clear();
    }
    one.toggle_git();
    two.tree_shows(&[".git", "a.txt"]);
    assert_eq!(two.app.notice, "settings applied from the file");
    one.written();

    // Saved in a tab, where the theme still has to be read.
    let path = two.path(SETTINGS);
    two.app.open(path, false);
    two.until("open", |app| app.documents[0].path.is_some());
    for (show, tree) in [(false, &["a.txt"][..]), (true, &[".git", "a.txt"][..])] {
        two.press("ctrl+a");
        two.event(Event::Paste(format!("theme = 'mine'\nshow-git = {show}\n")));
        two.app.notice.clear();
        two.press("ctrl+s");
        // The last message, which comes once the theme has been read.
        two.notices("saved and applied");
        assert_eq!(two.app.settings.show_git, show);
        assert_eq!(two.tree(), tree);
        one.tree_shows(tree);
    }
}

#[test]
fn hiding_git_closes_it_and_moves_the_cursor() {
    let files = [
        (".git/hooks/x", ""),
        (".git/HEAD", ""),
        ("app/c", ""),
        ("sub/.git/refs/y", ""),
        ("sub/b.txt", ""),
        ("a.txt", ""),
    ];
    let mut run = workspace_with("show-git = true\n", &files);
    run.tree_shows(&[".git", "app", "sub", "a.txt"]);
    run.unfold(2);
    for (row, name) in [
        (0, "app"),
        (1, "app"),
        (2, "app"),
        (3, "app"),
        (4, "app"),
        (5, "sub"),
        (6, "sub"),
        (7, "sub"),
        (8, "sub"),
        (9, "b.txt"),
        (10, "a.txt"),
    ] {
        run.unfold(3);
        run.unfold(4);
        run.unfold(0);
        run.unfold(1);
        run.tree_shows(&[
            ".git", "  hooks", "    x", "  HEAD", "app", "sub", "  .git", "    refs", "      y",
            "  b.txt", "a.txt",
        ]);
        run.app.tree.as_mut().unwrap().chosen = row;
        run.toggle_git();
        assert_eq!(run.tree(), ["app", "sub", "  b.txt", "a.txt"]);
        assert_eq!(run.chosen(), name, "{row}");
        assert_eq!(run.folders(), ["", "sub"]);
        // It is closed when it is shown again.
        run.toggle_git();
        let shown = [".git", "app", "sub", "  .git", "  b.txt", "a.txt"];
        assert_eq!(run.tree(), shown);
        assert_eq!(run.chosen(), name, "{row}");
        assert_eq!(run.folders(), ["", "sub"]);
    }

    // What changes in it is no longer reported.
    run.unfold(0);
    run.toggle_git();
    let (done, finished) = channel();
    run.app.send(Job::Finish(done));
    finished.recv_timeout(WAIT).unwrap();
    while run.messages.try_recv().is_ok() {}
    fs::write(run.path("workspace/.git/new"), "").unwrap();
    fs::write(run.path("workspace/sub/new"), "").unwrap();
    let sub = run.path("workspace/sub");
    let mut changed = HashSet::new();
    while !changed.contains(&sub) {
        if let Message::Done(Done::FoldersChanged(folders)) =
            run.messages.recv_timeout(WAIT).unwrap()
        {
            changed.extend(folders);
        }
    }
    assert_eq!(changed, HashSet::from([sub]));
}

#[test]
fn a_new_git_that_gets_hidden_does_not_move_the_cursor_later() {
    let mut run = workspace_with("show-git = true\n", &[("a.txt", ""), ("b.txt", "")]);
    run.tree_shows(&["a.txt", "b.txt"]);
    run.choose("b.txt");
    let git = run.path("workspace/.git");
    fs::create_dir(&git).unwrap();
    // It is hidden before it is listed.
    run.app
        .tree_changed(disk::TreeJob::CreateFolder(git), Ok(()));
    run.toggle_git();
    run.toggle_git();
    run.tree_shows(&[".git", "a.txt", "b.txt"]);
    assert_eq!(run.chosen(), "b.txt");
}

#[test]
fn a_long_git_that_is_hidden_leaves_the_rows_in_sight() {
    let names: Vec<String> = (10..60).map(|n| format!(".git/{n}")).collect();
    let mut files: Vec<_> = names.iter().map(|name| (name.as_str(), "")).collect();
    files.extend([("sub/x", ""), ("a.txt", ""), ("b.txt", ""), ("c.txt", "")]);
    let top = |run: &Run| run.app.tree.as_ref().unwrap().top;
    // In it, and below it.
    for (row, name) in [(50, "sub"), (54, "c.txt")] {
        let mut run = workspace_with("show-git = true\n", &files);
        run.tree_shows(&[".git", "sub", "a.txt", "b.txt", "c.txt"]);
        run.unfold(0);
        run.app.tree.as_mut().unwrap().chosen = row;
        run.screen();
        assert!(top(&run) > 40);
        run.toggle_git();
        // The mouse comes before the next drawing.
        run.event(mouse_event(MouseEventKind::Down(MouseButton::Right), 5, 2));
        assert_eq!(run.chosen(), "a.txt");
        run.press("esc");
        run.choose(name);
        let screen = run.screen();
        for (row, item) in ["▸ sub", "  a.txt", "  b.txt", "  c.txt"]
            .iter()
            .enumerate()
        {
            let mark = if item.ends_with(name) { '>' } else { ' ' };
            let wanted = format!("{mark}{item}");
            assert!(screen[row + 1].starts_with(&wanted), "{screen:?}");
        }
    }
    // While something is dragged.
    let mut run = workspace_with("show-git = true\n", &files);
    run.tree_shows(&[".git", "sub", "a.txt", "b.txt", "c.txt"]);
    run.unfold(0);
    run.app.tree.as_mut().unwrap().chosen = 54;
    run.drag(10, 5, 1);
    assert!(top(&run) > 40);
    run.show_git(false);
    let screen = run.screen();
    assert!(screen[1].starts_with("+▸ sub"), "{screen:?}");
    assert!(screen[4].starts_with(">  c.txt"), "{screen:?}");
    assert!(screen[11].ends_with("move c.txt to sub"), "{screen:?}");
}

#[test]
fn a_tab_of_a_file_in_git_stays() {
    let files = [(".git/config", "old\n"), ("a.txt", "")];
    let mut run = workspace_with("show-git = true\n", &files);
    run.tree_shows(&[".git", "a.txt"]);
    run.unfold(0);
    run.press("down");
    run.press("enter");
    run.until("open", |app| app.documents[0].path.is_some());
    run.typed("unsaved ");
    run.toggle_git();
    assert_eq!(run.tree(), ["a.txt"]);
    assert_eq!(run.text(), "unsaved old\n");
    run.save();
    assert_eq!(run.file("workspace/.git/config"), "unsaved old\n");
    fs::write(run.path("workspace/.git/config"), "new\n").unwrap();
    run.notices("reloaded");
    assert_eq!(run.text(), "new\n");
}

#[test]
fn a_drag_follows_when_git_is_hidden() {
    let files = [(".git/HEAD", ""), ("sub/b", ""), ("a.txt", "")];
    let mut run = workspace_with("show-git = true\n", &files);
    run.tree_shows(&[".git", "sub", "a.txt"]);
    run.drag(1, 5, 2);
    assert!(run.drags());
    run.show_git(false);
    assert!(!run.drags());
    run.show_git(true);
    run.drag(3, 5, 1);
    assert!(run.status().ends_with("move a.txt to .git"));
    run.show_git(false);
    assert!(run.status().ends_with("move a.txt to sub"));
    run.mouse(UP, 5, 1);
    assert_eq!(run.question(), "Move a.txt to sub?");
}

#[test]
fn git_can_be_made_while_it_is_hidden() {
    let files = [("app/x", ""), ("one/y", ""), ("two/z", ""), ("a.txt", "a")];
    let mut run = workspace(&files);
    let root = run.path("workspace");
    let at = |name: &str| root.join(name);
    // An open folder gets the name.
    run.unfold(0);
    run.choose("app");
    run.app.accept_name(Naming::Rename(at("app")), ".git");
    run.tree_shows(&["one", "two", "a.txt"]);
    assert_eq!(run.app.notice, HINT);
    assert_eq!((run.chosen(), run.folders()), ("one", vec![String::new()]));
    assert!(at(".git/x").exists());

    // Nothing is replaced, and it says what is not seen.
    let exists = format!(
        "{}: File exists (os error 17), but is hidden",
        shown(&at(".git"))
    );
    for (naming, message) in [
        (Naming::File(root.clone()), exists.as_str()),
        (Naming::Folder(root.clone()), exists.as_str()),
        (
            Naming::Rename(at("one")),
            ".git already exists, but is hidden",
        ),
    ] {
        run.app.notice.clear();
        run.app.accept_name(naming, ".git");
        run.until("refusal", |app| !app.notice.is_empty());
        assert_eq!(run.app.notice, message);
    }
    // Other names are as before.
    run.app.accept_name(Naming::Rename(at("one")), "two");
    run.notices("two already exists");
    assert_eq!(run.app.notice, "two already exists");

    // In a closed folder and in an open one.
    run.unfold(0);
    run.choose("a.txt");
    run.app.notice.clear();
    run.app.accept_name(Naming::Folder(at("two")), ".git");
    run.notices(HINT);
    assert!(at("two/.git").is_dir());
    run.app.notice.clear();
    run.app.accept_name(Naming::File(at("one")), ".git");
    run.until("open", |app| app.documents[0].path.is_some());
    assert_eq!(run.app.document().path, Some(at("one/.git")));
    assert_eq!(run.app.notice, HINT);

    // Showing it later does not move the cursor.
    run.toggle_git();
    run.tree_shows(&[".git", "one", "  .git", "  y", "two", "a.txt"]);
    run.app.run_command(Command::RefreshTree);
    fs::write(at("b.txt"), "").unwrap();
    run.tree_shows(&[".git", "one", "  .git", "  y", "two", "a.txt", "b.txt"]);
    assert_eq!(run.chosen(), "a.txt");
}

#[test]
fn moving_into_a_hidden_git_chooses_what_holds_it() {
    let files = [
        (".git/hooks/x", ""),
        ("first/z", ""),
        ("one/two/.git/hooks/y", ""),
        ("a.txt", ""),
        ("b.txt", ""),
        ("c.txt", ""),
    ];
    let mut run = workspace(&files);
    run.tree_shows(&["first", "one", "a.txt", "b.txt", "c.txt"]);
    run.move_to(2, ".git/hooks");
    run.notices("moved a.txt to .git/hooks");
    run.tree_shows(&["first", "one", "b.txt", "c.txt"]);
    assert_eq!(run.chosen(), "first");
    run.unfold(1);
    run.tree_shows(&["first", "one", "  two", "b.txt", "c.txt"]);
    run.move_to(3, "one/two/.git/hooks");
    run.notices("moved b.txt to one/two/.git/hooks");
    run.tree_shows(&["first", "one", "  two", "c.txt"]);
    assert_eq!(run.chosen(), "two");
    // What holds it cannot be seen either.
    run.choose("one");
    run.app.activate_tree_row();
    run.tree_shows(&["first", "one", "c.txt"]);
    run.move_to(2, "one/two/.git/hooks");
    run.notices("moved c.txt to one/two/.git/hooks");
    run.tree_shows(&["first", "one"]);
    assert_eq!(run.chosen(), "one");
}

#[test]
fn a_menu_for_git_says_that_it_is_hidden() {
    let files = [(".git/HEAD", ""), ("a.txt", "")];
    let mut run = workspace_with("show-git = true\n", &files);
    run.tree_shows(&[".git", "a.txt"]);
    run.mouse(RIGHT, 5, 1);
    run.show_git(false);
    run.pick("Delete");
    assert!(run.app.prompt.is_none());
    assert_eq!(run.app.notice, HINT);
}

#[test]
fn search_leaves_out_git_even_if_it_is_shown() {
    let files = [(".git/config", "needle"), ("a.txt", "needle")];
    let mut run = workspace_with("show-git = true\n", &files);
    run.tree_shows(&[".git", "a.txt"]);
    run.press("alt+f");
    run.typed("needle");
    run.press("enter");
    run.searched();
    assert_eq!(run.app.results.as_ref().unwrap().matches(), 1);
}

// ---- the settings file ----

const SETTINGS: &str = "config/settings.toml";

fn with_settings(text: &str) -> Run {
    let folder = tempfile::tempdir().unwrap();
    fs::create_dir(folder.path().join("config")).unwrap();
    fs::write(folder.path().join(SETTINGS), text).unwrap();
    start_in(folder, &[])
}

impl Run {
    fn toggle_wrap(&mut self) {
        self.app.run_command(Command::ToggleWrap);
    }

    #[track_caller]
    fn written(&mut self) {
        self.until("written", |app| app.settings_changing == 0);
    }

    /// Reads the settings file as if its folder were not watched.
    #[track_caller]
    fn read_settings(&mut self) {
        self.app.settings_due = None;
        let read = config::read(&self.path(SETTINGS));
        self.app.settings_read(read);
    }
}

#[test]
fn lines_wrap_unless_the_settings_say_otherwise() {
    assert!(start(&[], &[]).app.settings.soft_wrap);
    assert!(with_settings("tab-width = 2").app.settings.soft_wrap);
    assert!(!with_settings("soft-wrap = false").app.settings.soft_wrap);
}

#[test]
fn the_settings_file_is_created_once() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("new/settings.toml");
    config::create_settings(&file);
    let text = fs::read_to_string(&file).unwrap();
    assert_eq!(config::parse_settings(&text), Ok(Settings::default()));
    for text in ["", "not valid"] {
        fs::write(&file, text).unwrap();
        config::create_settings(&file);
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
    }
    // The disk that the link points to may only be missing for now.
    let (link, target) = (folder.path().join("link"), folder.path().join("target"));
    std::os::unix::fs::symlink(&target, &link).unwrap();
    config::create_settings(&link);
    assert!(!target.exists());
}

#[test]
fn a_settings_file_that_cannot_be_read_gives_a_message() {
    let folder = tempfile::tempdir().unwrap();
    fs::create_dir(folder.path().join("config")).unwrap();
    fs::write(folder.path().join(SETTINGS), b"theme = 'dark' # \xff").unwrap();
    let run = start_in(folder, &[]);
    assert_eq!(run.app.notice, "default settings used: not valid UTF-8");
}

#[test]
fn a_command_changes_one_setting_in_the_file() {
    let mut run = with_settings("theme = 'dark' # mine\nsoft-wrap = true # why\n");
    let mode = fs::Permissions::from_mode(0o600);
    fs::set_permissions(run.path(SETTINGS), mode).unwrap();
    run.app.run_command(Command::Settings);
    run.until("open", |app| app.documents[0].path.is_some());
    run.toggle_wrap();
    run.written();
    let text = "theme = 'dark' # mine\nsoft-wrap = false # why\n";
    assert_eq!(run.file(SETTINGS), text);
    let mode = fs::metadata(run.path(SETTINGS)).unwrap().permissions();
    assert_eq!(mode.mode() & 0o777, 0o600);
    // The tab follows, and leaves the message alone.
    run.until("reload", |app| app.documents[0].buffer.rope() == text);
    assert_eq!(run.app.notice, "soft wrap off");
    assert!(!run.app.document().modified());
}

#[test]
fn a_command_changes_the_line_ends_of_copies() {
    let mut run = with_settings("theme = 'dark'\n");
    assert_eq!(run.app.settings.copy_line_ends, LineEnds::Linux);
    for (ends, name, value) in [
        (LineEnds::Windows, "Windows", "windows"),
        (LineEnds::Linux, "Linux", "linux"),
    ] {
        run.app.run_command(Command::ToggleLineEnds);
        run.written();
        assert_eq!(run.app.settings.copy_line_ends, ends);
        assert_eq!(run.app.notice, format!("copies now have {name} line ends"));
        let text = format!("theme = 'dark'\ncopy-line-ends = \"{value}\"\n");
        assert_eq!(run.file(SETTINGS), text);
    }
    // A change in the file applies too.
    fs::write(run.path(SETTINGS), "copy-line-ends = 'windows'\n").unwrap();
    run.read_settings();
    assert_eq!(run.app.settings.copy_line_ends, LineEnds::Windows);
}

#[test]
fn a_setting_that_cannot_be_kept_says_why() {
    let mut run = with_settings("soft-wrap = true\ncolour = 1\n");
    run.toggle_wrap();
    run.written();
    assert!(run.app.notice.contains("but not kept: there is no setting"));
    assert_eq!(run.file(SETTINGS), "soft-wrap = true\ncolour = 1\n");

    let mut run = with_settings("soft-wrap = true\n");
    run.app.run_command(Command::Settings);
    run.until("open", |app| app.documents[0].path.is_some());
    run.typed("#");
    run.toggle_wrap();
    assert!(run.app.notice.contains("has unsaved changes"));
    assert!(!run.app.settings.soft_wrap && run.app.settings_changing == 0);
    // It stays in use until that setting changes in the file.
    fs::write(
        run.path(SETTINGS),
        "# new\nsoft-wrap = true\ntab-width = 2\n",
    )
    .unwrap();
    run.read_settings();
    assert!(!run.app.settings.soft_wrap && run.app.settings.tab_width == 2);
}

#[test]
fn a_deleted_settings_file_returns_with_the_settings_in_use() {
    let mut run = with_settings("theme = 'dark'\ntab-width = 8\n");
    fs::remove_file(run.path(SETTINGS)).unwrap();
    run.read_settings();
    run.toggle_wrap();
    run.written();
    let settings = config::parse_settings(&run.file(SETTINGS)).unwrap();
    assert_eq!(settings, run.app.settings);
    assert_eq!((settings.theme.as_str(), settings.tab_width), ("dark", 8));
    assert!(!settings.soft_wrap);
}

#[test]
fn a_read_from_before_a_change_does_not_undo_it() {
    let mut run = with_settings("soft-wrap = true\ntab-width = 4\n");
    fs::write(run.path(SETTINGS), "soft-wrap = true\ntab-width = 2\n").unwrap();
    let early = config::read(&run.path(SETTINGS));
    run.toggle_wrap();
    run.app.settings_read(early);
    assert!(!run.app.settings.soft_wrap);
    run.written();
    assert!(!run.app.settings.soft_wrap && run.app.settings.tab_width == 2);
}

#[test]
fn a_changed_settings_file_reaches_every_editor() {
    let folder = tempfile::tempdir().unwrap();
    fs::create_dir(folder.path().join("config")).unwrap();
    fs::write(folder.path().join(SETTINGS), "").unwrap();
    let mut one = start_at(folder.path(), &[]);
    let mut two = start_at(folder.path(), &[]);
    one.toggle_wrap();
    two.until("wrap", |app| !app.settings.soft_wrap);
    assert_eq!(two.app.notice, "settings applied from the file");
    assert_eq!(one.app.notice, "soft wrap off");

    // Both at once: each keeps the other's change.
    two.app.notice = "NOT saved".into();
    fs::write(one.path(SETTINGS), "soft-wrap = false\ntheme = 'dark'\n").unwrap();
    one.toggle_wrap();
    one.written();
    two.until("both", |app| {
        app.settings.soft_wrap && app.settings.theme == "dark"
    });
    assert_eq!(
        (one.app.settings.clone(), &*two.app.notice),
        (two.app.settings.clone(), "NOT saved")
    );

    fs::write(one.path(SETTINGS), "theme = 1").unwrap();
    two.until("error", |app| {
        app.notice.starts_with("settings file not applied: theme")
    });
    assert_eq!(two.app.settings.theme, "dark");
}

/// The colour of comments in the theme in use.
fn comments(app: &App) -> Option<Color> {
    app.theme.kind(Kind::Comment).fg
}

#[test]
fn a_theme_of_ones_own_is_made_repaired_and_followed() {
    let mut run = with_settings("theme = 'mine'\ntab-width = 2\n");
    // It has no file yet, but the other settings apply.
    assert!(run.app.notice.starts_with("theme \"mine\" not applied"));
    assert_eq!(
        (run.app.theme, run.app.settings.tab_width),
        (Theme::TERMINAL, 2)
    );
    let file = "config/themes/mine.toml";
    run.app.open(run.path(file), false);
    run.until("open", |app| app.documents[0].path.is_some());
    assert_eq!(run.text(), themes::template());
    run.save();
    assert_eq!(
        (run.app.notice.as_str(), run.app.theme),
        ("saved and applied", Theme::DARK)
    );

    run.press("ctrl+a");
    run.event(Event::Paste("[code]\ncomment = 'red'\n".into()));
    run.save();
    assert_eq!(comments(&run.app), Some(Color::Red));
    run.typed("x");
    run.press("ctrl+s");
    run.until("error", |app| {
        app.notice.contains("saved, but not applied: line 3")
    });
    assert_eq!(comments(&run.app), Some(Color::Red));

    // Another program repairs it.
    run.app.notice.clear();
    fs::write(run.path(file), "[code]\ncomment = 'blue'\n").unwrap();
    run.until("repaired", |app| comments(app) == Some(Color::Blue));
    fs::write(run.path(file), "nonsense").unwrap();
    run.until("broken", |app| {
        app.notice.starts_with("theme \"mine\" not applied")
    });
    assert_eq!(comments(&run.app), Some(Color::Blue));
    // One that was missing is noticed too.
    fs::write(run.path(SETTINGS), "theme = 'new'\n").unwrap();
    run.until("missing", |app| {
        app.notice.starts_with("theme \"new\" not applied")
    });
    fs::write(run.path("config/themes/new.toml"), "base = 'light'").unwrap();
    run.until("new", |app| app.theme == Theme::LIGHT);
}

#[test]
fn saving_settings_or_an_unused_theme_says_what_happened() {
    let mut run = start(&[], &[]);
    fs::create_dir_all(run.path("config/themes")).unwrap();
    fs::write(run.path("config/themes/mine.toml"), "base = 'light'").unwrap();
    run.app.run_command(Command::Settings);
    run.until("open", |app| app.documents[0].path.is_some());
    for (name, message) in [
        ("mine", "saved and applied"),
        ("none", "saved, but theme \"none\" not applied"),
    ] {
        run.press("ctrl+a");
        run.event(Event::Paste(format!("theme = '{name}'\n")));
        run.press("ctrl+s");
        run.until(name, |app| app.notice.starts_with(message));
        assert_eq!(run.app.theme, Theme::LIGHT);
    }
    for (name, message) in [
        ("other", "saved, but this theme is not valid"),
        ("dark", "saved, but not used"),
    ] {
        run.app
            .open(run.path(&format!("config/themes/{name}.toml")), false);
        run.until("open", |app| app.wait.is_none());
        run.press("ctrl+a");
        run.typed("x");
        run.press("ctrl+s");
        run.until(name, |app| app.notice.starts_with(message));
    }
}

#[test]
fn change_theme_applies_and_keeps_a_valid_theme() {
    let mut run = with_settings("theme = 'light' # why\n");
    fs::create_dir(run.path("config/themes")).unwrap();
    for (name, text) in [
        ("mine", "[code]\ncomment = 'red'"),
        ("bad", "x"),
        ("dark", ""),
    ] {
        fs::write(run.path(&format!("config/themes/{name}.toml")), text).unwrap();
    }
    run.app.run_command(Command::ChangeTheme);
    run.until("list", |app| app.prompt.is_some());
    let Some(Prompt::List(list)) = &run.app.prompt else {
        panic!("no list");
    };
    let names: Vec<_> = list
        .matching()
        .iter()
        .map(|i| (i.title.as_str(), i.note.as_str()))
        .collect();
    let expected = [
        ("terminal", ""),
        ("dark", ""),
        ("light", "in the settings"),
        ("bad", ""),
        ("mine", ""),
    ];
    assert_eq!(names, expected);
    run.press("esc");
    // What is typed before the list is there goes into the list.
    run.app.run_command(Command::ChangeTheme);
    run.typed("mi");
    run.until("list", |app| app.prompt.is_some());
    run.press("enter");
    run.until("mine", |app| app.notice == "theme: mine");
    run.written();
    assert_eq!(run.file(SETTINGS), "theme = \"mine\" # why\n");
    assert_eq!(comments(&run.app), Some(Color::Red));
    assert_eq!(run.text(), "");

    // Neither an invalid one nor Escape changes anything.
    run.app.run_command(Command::ChangeTheme);
    run.typed("bad");
    run.press("enter");
    run.until("bad", |app| {
        app.notice.starts_with("theme \"bad\" not applied")
    });
    run.app.run_command(Command::ChangeTheme);
    run.press("esc");
    run.typed("a");
    run.until("nothing", |app| app.wait.is_none() && app.prompt.is_none());
    assert_eq!(
        (run.text().as_str(), run.app.settings.theme.as_str()),
        ("a", "mine")
    );
    assert_eq!(run.file(SETTINGS), "theme = \"mine\" # why\n");

    run.app.run_command(Command::ChangeTheme);
    run.typed("dark");
    run.press("enter");
    run.until("dark", |app| app.theme == Theme::DARK);
    run.written();
    assert_eq!(run.file(SETTINGS), "theme = \"dark\" # why\n");
}

#[test]
fn a_theme_that_is_found_late_is_dropped() {
    let mut run = start(&[], &[]);
    fs::create_dir_all(run.path("config/themes")).unwrap();
    fs::write(run.path("config/themes/mine.toml"), "base = 'light'").unwrap();
    run.app.settings.theme = "mine".into();
    run.app.use_theme(settings::Why::Followed);
    run.app.settings.theme = "dark".into();
    run.app.use_theme(settings::Why::Followed);
    let (done, finished) = channel();
    run.app.send(Job::Finish(done));
    finished.recv().unwrap();
    while let Ok(message) = run.messages.try_recv() {
        run.app.handle(message);
    }
    assert_eq!(
        (run.app.theme, run.app.theme_file.clone()),
        (Theme::DARK, None)
    );
}

#[test]
fn quitting_does_not_wait_for_ever_for_a_setting() {
    let mut run = with_settings("");
    // A disk thread that never answers.
    let (stuck, _jobs) = channel();
    run.app.disk = stuck;
    run.toggle_wrap();
    run.press("ctrl+q");
    assert!(run.app.quit);
    let start = Instant::now();
    run.app.close();
    assert!(start.elapsed() < LAST_SETTING * 2);
}

// ---- the text's context menu ----

impl Run {
    /// Right-clicks on a character of the first line.
    fn right_click(&mut self, character: u16) {
        self.screen();
        let left = self.app.places.text.x + 3;
        self.mouse(RIGHT, left + character, 1);
        self.screen();
    }

    /// As if the desktop's clipboard had been asked.
    fn ask_as_menu(&mut self) {
        self.app.prompt = None;
        self.app.clipboard_asked = 1;
        self.app.wait = Some(Wait::Menu(Instant::now() + PASTE_WAIT, (5, 1)));
    }

    fn desktop(&mut self, text: Option<&str>) {
        let text = text.map(str::to_owned);
        let reply = ClipboardReply::Desktop(text);
        self.app.handle(Message::Clipboard(reply));
    }
}

#[test]
fn a_right_click_in_the_text_offers_what_applies() {
    let mut run = start(&[("a.txt", "one two\n")], &["a.txt"]);
    run.right_click(5);
    assert_eq!((run.menu(), run.head()), (vec!["Select All"], 5));
    run.pick("Select All");
    // Inside the selection, it stays.
    run.right_click(1);
    assert_eq!(run.menu(), ["Cut", "Copy", "Select All"]);
    let screen = run.screen().join("\n");
    assert!(screen.contains(">Cut         Ctrl+X │"), "{screen}");
    run.pick("Copy");
    assert_eq!(run.selected(), "one two\n");
    run.right_click(1);
    assert_eq!(run.menu(), ["Cut", "Copy", "Paste", "Select All"]);
    run.pick("Cut");
    assert_eq!(run.text(), "");
    run.right_click(0);
    assert_eq!(run.menu(), ["Paste"]);
    run.press("enter");
    assert_eq!(run.text(), "one two\n");
    // Outside the selection, it moves the cursor, and so where Paste goes.
    run.press("ctrl+a");
    run.press("left");
    run.press("shift+right");
    run.right_click(4);
    assert_eq!(run.menu(), ["Paste", "Select All"]);
    run.pick("Paste");
    assert_eq!(run.text(), "one one two\ntwo\n");
}

#[test]
fn the_text_menu_leaves_out_what_is_not_allowed() {
    let mut run = start(&[("a.txt", "")], &["a.txt"]);
    run.right_click(0);
    assert!(run.app.prompt.is_none());
    assert_eq!(run.app.notice, "nothing to do here");

    let mut run = start(&[("a.txt", "one")], &["a.txt"]);
    run.press("ctrl+a");
    run.press("ctrl+c");
    run.app.document().lossy = true;
    run.right_click(1);
    assert_eq!(run.menu(), ["Copy", "Select All"]);
    // Neither the tabs nor the status bar have a menu.
    run.press("esc");
    for row in [0, 11] {
        run.mouse(RIGHT, 3, row);
        assert!(run.app.prompt.is_none() && run.app.wait.is_none());
    }
}

#[test]
fn the_text_menu_waits_a_moment_for_the_clipboard() {
    let mut run = start(&[("a.txt", "one")], &["a.txt"]);
    for (text, expected) in [
        (Some("x"), vec!["Paste", "Select All"]),
        (Some(""), vec!["Select All"]),
        (None, vec!["Select All"]),
    ] {
        run.ask_as_menu();
        // Keys wait for the menu, and go there.
        run.press("down");
        assert!(run.app.prompt.is_none());
        run.desktop(text);
        assert_eq!(run.menu(), expected);
        let Some(Prompt::Menu(menu)) = &run.app.prompt else {
            unreachable!()
        };
        assert_eq!(menu.chosen, expected.len() - 1);
    }
    // Without an answer in time, Paste is there, and says if it was wrong.
    run.ask_as_menu();
    assert!(run.app.deadline().is_some());
    run.app.tick(Instant::now() + PASTE_WAIT);
    assert_eq!(run.menu(), ["Paste", "Select All"]);
    // The late answer is not taken for the answer to a later question.
    run.app.prompt = None;
    run.app.clipboard_asked = 2;
    run.app.wait = Some(Wait::Paste(Instant::now() + PASTE_WAIT));
    run.desktop(Some("old"));
    assert_eq!(run.text(), "one");
    run.desktop(Some("new "));
    assert_eq!(run.text(), "new one");
}

#[test]
fn a_right_click_elsewhere_changes_to_the_other_menu() {
    let mut run = workspace(&[("a.txt", "one")]);
    run.screen();
    run.mouse(RIGHT, 5, 1);
    assert!(run.menu().contains(&"Rename"));
    run.app.document().buffer.insert("text");
    run.screen();
    run.mouse(RIGHT, 60, 1);
    run.screen();
    assert_eq!(
        (run.menu(), run.app.focus),
        (vec!["Select All"], Focus::Editor)
    );
    run.mouse(RIGHT, 5, 1);
    assert!(run.menu().contains(&"Rename"));
    run.mouse(LEFT, 60, 9);
    assert!(run.app.prompt.is_none());
}

// ---- small windows ----

#[test]
fn the_marker_makes_way_for_the_current_tab() {
    let mut run = start(&[("a.txt", "")], &["a.txt"]);
    let mut tabs = |width| {
        let mut terminal = Terminal::new(TestBackend::new(width, 5)).unwrap();
        terminal.draw(|frame| run.app.draw(frame)).unwrap();
        let screen = terminal.backend().buffer();
        (0..width)
            .map(|x| screen[(x, 0)].symbol())
            .collect::<String>()
    };
    // As wide as both, and one column less.
    let both = format!("{MARKER} a.txt ");
    let width = both.len();
    assert_eq!(tabs(width as u16), both);
    let alone = format!("{:1$}", " a.txt", width - 1);
    assert_eq!(tabs(width as u16 - 1), alone);
}

#[test]
fn a_window_that_is_too_small_is_mentioned_once() {
    let mut run = start(&[("a.txt", "a")], &["a.txt"]);
    let bar = |run: &mut Run, width, height| {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| run.app.draw(frame)).unwrap();
        let screen = terminal.backend().buffer();
        let row = (0..width).map(|x| screen[(x, height - 1)].symbol());
        row.collect::<String>()
    };
    let message = "window too small: enlarge to 80x24";
    assert!(!bar(&mut run, 80, 24).contains(message));
    for (width, height) in [(79, 24), (80, 23), (40, 5)] {
        // Enlarging it takes the message away.
        assert!(bar(&mut run, width, height).contains(message));
        assert!(!bar(&mut run, 80, 24).contains(message));
    }
    // A notice comes first, and does not use the message up.
    run.app.notice = "something else".into();
    let text = bar(&mut run, 80, 10);
    assert!(text.contains("something else") && !text.contains(message));
    run.press("right");
    // The usual status is still there, after it.
    let text = bar(&mut run, 80, 10);
    assert!(text.contains(message) && text.contains("a.txt"), "{text}");
    // The next key works as always, and the message does not come back until
    // the window has been large enough.
    run.typed("b");
    assert_eq!(run.text(), "ab");
    assert!(!bar(&mut run, 70, 10).contains(message));
    assert!(!bar(&mut run, 80, 24).contains(message));
    assert!(bar(&mut run, 70, 10).contains(message));
}

// ---- rules that are kept in one place ----

#[test]
fn a_file_that_goes_before_it_is_reloaded_leaves_a_copy() {
    let mut run = start(&[("a.txt", "a")], &["a.txt"]);
    let path = run.path("a.txt");
    fs::remove_file(&path).unwrap();
    let loaded = yoke_workspace::load(&path).unwrap();
    let format = Format::of(&loaded.text);
    let document = run.app.document();
    let (id, contents) = (document.id, document.buffer.contents());
    assert!(document.keep_due().is_none());
    run.app.reloaded(id, &path, contents, Ok((loaded, format)));
    assert!(run.app.document().gone);
    assert!(run.app.document().keep_due().is_some());
    run.until("copy", |app| app.documents[0].kept.is_some());
}

#[test]
fn commands_in_the_tree_say_what_is_missing() {
    let commands = [
        Command::TreeRename,
        Command::TreeMove,
        Command::TreeDelete,
        Command::TreeCopyPath,
        Command::TreeCopyRelativePath,
    ];
    let mut run = start(&[], &[]);
    for command in commands {
        run.app.notice.clear();
        run.app.run_command(command);
        assert_eq!(run.app.notice, "no workspace: open a folder with Open File");
    }
    let folder = tempfile::tempdir().unwrap();
    fs::create_dir(folder.path().join("empty")).unwrap();
    let mut run = start_in(folder, &["empty"]);
    for command in commands {
        run.app.notice.clear();
        run.app.run_command(command);
        assert_eq!(run.app.notice, "nothing is chosen in the workspace tree");
    }
    // This needs only the workspace.
    run.app.run_command(Command::TreeNewFile);
    assert!(matches!(run.app.prompt, Some(Prompt::Name(..))));
}

#[test]
fn text_that_is_not_utf8_is_never_replaced_and_says_so() {
    let mut run = workspace(&[("a.txt", "")]);
    let path = run.path("workspace/a.txt");
    fs::write(&path, b"word \xff").unwrap();
    run.app.open(path, false);
    run.until("open", |app| app.documents[0].lossy);
    let (id, version) = (run.app.document().id, run.app.document().buffer.version());
    assert_eq!(run.app.replaceable(id, version), Err("not valid UTF-8"));
    // Whatever else is wrong, the reason is the same.
    assert_eq!(run.app.replaceable(id, version + 1), Err("not valid UTF-8"));
    run.app.documents[0].lossy = false;
    assert_eq!(run.app.replaceable(id, version), Ok(0));
    let changed = run.app.replaceable(id, version + 1);
    assert_eq!(changed, Err("changed since the search"));
}

#[test]
fn a_preview_one_row_high_still_moves_by_a_page() {
    let mut run = start(&[("a.md", "a\n\nb\n\nc\n")], &["a.md"]);
    run.press("alt+p");
    run.screen();
    run.app.ask_for_preview();
    run.until("preview", |app| {
        app.documents[0]
            .preview
            .as_ref()
            .unwrap()
            .page
            .sheet
            .height()
            > 0
    });
    run.app
        .document()
        .preview
        .as_mut()
        .unwrap()
        .page
        .area
        .height = 1;
    run.app.preview_key(Command::Move(Movement::PageDown));
    assert_eq!(run.app.document().preview.as_ref().unwrap().page.top, 1);
}

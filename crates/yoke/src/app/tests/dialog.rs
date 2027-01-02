//! Dialogs with a server inside the test.

mod attached;
mod export;
mod messages;
mod steps;

use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::thread;

use super::*;
use crate::app::dialog::Update;
use yoke_test::{Request, closed};

/// One question to the server.
struct Asked {
    /// What the model was told before the dialog.
    system: String,
    /// All the rest.
    body: String,
    stream: TcpStream,
}

impl Asked {
    fn send(&mut self, line: &str) {
        writeln!(self.stream, "{line}").unwrap();
    }

    fn reply(&mut self, text: &str) {
        self.send(&format!("{{\"message\":{{\"content\":\"{text}\"}}}}"));
    }

    fn end(mut self) {
        let last = "\"done_reason\":\"stop\",\"prompt_eval_count\":5,\"eval_count\":2";
        self.send(&format!("{{\"done\":true,{last}}}"));
    }

    /// Ends in a way that waiting does not heal.
    fn fails(mut self) {
        self.send(r#"{"done":true,"done_reason":"content_filter"}"#);
    }

    /// Waits until the editor closes the connection.
    fn closed(self) {
        closed(self.stream);
    }
}

/// Starts an Ollama with the model `small`, and a workspace whose settings use it.
fn dialog() -> (Run, Receiver<Asked>) {
    dialog_with("")
}

/// The same with more settings for Ollama, and with the tools for files only.
fn dialog_with(more: &str) -> (Run, Receiver<Asked>) {
    dialog_set(&format!("{more}\n[toolboxes]\ntime = 'off'\n"))
}

/// The same with all settings after the model.
fn dialog_set(more: &str) -> (Run, Receiver<Asked>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (send, asked) = channel();
    thread::spawn(move || {
        let mut loaded = false;
        for stream in listener.incoming() {
            serve(stream.unwrap(), &send, &mut loaded);
        }
    });
    let folder = tempfile::tempdir().unwrap();
    fs::create_dir(folder.path().join("config")).unwrap();
    let settings = format!(
        "server = \"ollama\"\n[ollama]\naddress = \"http://{address}\"\nmodel = \"small\"\n{more}"
    );
    fs::write(folder.path().join("config/llm.toml"), settings).unwrap();
    fs::write(folder.path().join("a.txt"), "text\n").unwrap();
    let mut run = start_in(folder, &[]);
    run.press("alt+y");
    run.header("think: default");
    run.until("details", |app| {
        let dialog = app.documents[0].dialog.as_ref().unwrap();
        !dialog
            .header(app.tree.as_ref().map(|tree| tree.root.as_path()))
            .contains("remote")
    });
    (run, asked)
}

/// The first question loads a model, and only then has `late` a size.
fn serve(mut stream: TcpStream, asked: &Sender<Asked>, loaded: &mut bool) {
    let request = Request::read(&stream);
    let first = request.line();
    write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n").unwrap();
    if first.starts_with("GET /api/tags") {
        let models = r#"{"models":[{"name":"small:latest"},{"name":"big","remote_model":"b"}]}"#;
        write!(stream, "{models}").unwrap();
    } else if first.starts_with("POST /api/show") {
        let details = match request.json()["model"].as_str() {
            Some("big") => {
                r#"{"thinking":{"values":["low","high"]},"serving_context_length":8,"capabilities":[]}"#
            }
            Some("sees") => r#"{"capabilities":["tools","vision"]}"#,
            _ => r#"{"thinking":{"values":[false,true]}}"#,
        };
        write!(stream, "{details}").unwrap();
    } else if first.starts_with("POST /api/chat") {
        let mut body = request.json();
        let messages = body["messages"].as_array_mut().unwrap();
        let first = messages.remove(0);
        assert_eq!(first["role"], "system");
        let asks = Asked {
            system: first["content"].as_str().unwrap().to_owned(),
            body: body.to_string(),
            stream,
        };
        *loaded = true;
        asked.send(asks).unwrap();
    } else if first.starts_with("GET /api/ps") && *loaded {
        let models = r#"{"models":[{"name":"late:latest","context_length":100}]}"#;
        write!(stream, "{models}").unwrap();
    } else {
        write!(stream, "{{\"models\":[]}}").unwrap();
    }
}

impl Run {
    /// Waits until the lines of all dialogs are in their files.
    fn finish_files(&self) {
        let (send, done) = channel();
        self.app.keep_dialogs(crate::dialogs::Job::Finish(send));
        done.recv_timeout(WAIT).unwrap();
    }

    /// Waits until the row above the messages contains something.
    #[track_caller]
    fn header(&mut self, text: &str) {
        self.until(text, |app| {
            let dialog = app.documents[app.current].dialog.as_ref();
            dialog.is_some_and(|dialog| {
                dialog
                    .header(app.tree.as_ref().map(|tree| tree.root.as_path()))
                    .contains(text)
            })
        });
    }

    /// Waits until the screen contains something, and returns its rows.
    #[track_caller]
    fn shows(&mut self, text: &str) -> Vec<String> {
        self.wait(text, |run| {
            let screen = run.screen();
            if screen.iter().any(|row| row.contains(text)) {
                return Some(screen);
            }
            run.app.ask_for_dialog();
            None
        })
    }
}

fn front(app: &App) -> &Dialog {
    app.documents[app.current].dialog.as_ref().unwrap()
}

impl Run {
    fn send(&mut self, question: &str) {
        self.typed(question);
        self.press("enter");
    }

    /// Waits until no reply is arriving any more.
    #[track_caller]
    fn ended(&mut self) {
        self.until("end of the reply", |app| !front(app).is_replying());
    }

    /// Opens the folder of the test. It leaves the dialog as much room as before.
    fn open_workspace(&mut self) {
        self.app.open(self.place.clone(), false);
        self.until("workspace", |app| app.tree.is_some());
        self.app.toggle_tree();
        self.app.focus = Focus::Editor;
    }

    /// How many rows the messages have.
    fn height(&mut self) -> usize {
        self.app.document().page().unwrap().sheet.height()
    }

    /// Waits until the messages have more rows, or fewer.
    #[track_caller]
    fn gets_higher(&mut self, before: usize) {
        self.wait("other height", |run| {
            if run.height() != before {
                return Some(());
            }
            run.screen();
            run.app.ask_for_dialog();
            None
        });
    }
}

fn next(asked: &Receiver<Asked>) -> Asked {
    asked.recv_timeout(WAIT).unwrap()
}

#[test]
fn a_dialog_goes_on() {
    let (mut run, asked) = dialog();
    // It took the place of the unused text.
    assert_eq!(run.app.documents.len(), 1);
    run.press("enter");
    run.typed("one");
    run.press("alt+enter");
    run.typed("two");
    assert_eq!(run.text(), "one\ntwo");
    run.press("enter");
    assert_eq!(run.text(), "");
    assert!(!run.app.document().modified() && !run.app.document().is_unused());
    run.press("ctrl+z");
    assert_eq!(run.text(), "");
    let mut first = next(&asked);
    assert!(
        first
            .body
            .contains(r#"[{"content":"one\ntwo","role":"user"}]"#)
    );
    run.header("waiting 0:0");
    assert!(run.app.deadline().is_some());
    first.send(r#"{"message":{"thinking":"let me see"}}"#);
    run.shows("let me see");
    first.reply("# Head");
    first.reply("ing\\n\\nmore");
    let screen = run.shows("more");
    assert!(screen[0].ends_with(" dialog: one two"), "{screen:#?}");
    assert!(screen[1].contains("  replying 0:0"));
    assert!(screen[1].starts_with(" Ollama at 127.0.0.1:"));
    assert!(!screen[1].contains("remote") && !screen[1].contains("not kept"));
    let expected = ["▸ thinking: 10 characters", "Heading", "", "more"];
    let rows: Vec<_> = screen[3..7].iter().map(|row| without_bar(row)).collect();
    assert_eq!(rows, expected, "{screen:#?}");
    // A second question would cost twice.
    run.send("next");
    assert!(run.app.notice.contains("still arriving"));
    assert_eq!(run.text(), "next");
    first.end();
    run.header("7 tokens");
    run.press("enter");
    let second = next(&asked);
    let reply = r##"{"content":"# Heading\n\nmore","role":"assistant","thinking":"let me see"}"##;
    assert!(second.body.contains(reply), "{}", second.body);
    second.end();
    run.header("7 tokens");
}

#[test]
fn a_stopped_question_comes_back_and_is_not_sent_again() {
    let (mut run, asked) = dialog();
    run.send("one");
    let mut first = next(&asked);
    first.reply("part");
    run.shows("part");
    // First it stops the reply, then it does what it does elsewhere.
    run.press("f9");
    assert_eq!(run.app.focus, Focus::Preview);
    run.press("esc");
    assert_eq!(run.app.focus, Focus::Preview);
    first.closed();
    run.shows("[stopped: not part of what is sent next]");
    assert_eq!(run.text(), "one");
    run.press("esc");
    assert_eq!(run.app.focus, Focus::Editor);
    run.typed("!");
    run.press("enter");
    let second = next(&asked);
    assert!(second.body.contains("[{\"content\":\"one!\""));
    assert!(!second.body.contains("part"));
    // What is being written is not replaced.
    run.typed("other");
    second.fails();
    run.shows("content_filter: not part");
    assert_eq!(run.text(), "other");
    // Closing stops it too, and asks only about the new message.
    run.press("enter");
    let third = next(&asked);
    run.press("ctrl+w");
    third.closed();
    assert!(run.app.documents[0].dialog.is_none());
}

#[test]
fn a_dialog_is_not_a_file() {
    let (mut run, _asked) = dialog();
    run.typed("words");
    for key in ["ctrl+s", "alt+s", "ctrl+f", "ctrl+r", "f3", "alt+p"] {
        run.press(key);
        assert!(run.app.notice.contains("nothing in an LLM dialog"), "{key}");
        assert!(run.app.prompt.is_none(), "{key}");
    }
    run.app.run_command(Command::SaveAll);
    assert!(run.app.prompt.is_none() && run.app.flow.is_none());
    // It is kept in case of a crash, and not once it is discarded.
    run.app.keep_all();
    assert_eq!(run.copies(), 1);
    run.app.open(run.path("a.txt"), false);
    run.until("open", |app| app.documents.len() == 2);
    run.typed("x");
    run.press("ctrl+q");
    assert_eq!(run.question(), "The message was not sent.");
    run.press("esc");
    assert!(!run.app.quit && run.app.documents.len() == 2);
    run.press("ctrl+q");
    run.answer("d");
    assert_eq!(run.question(), "a.txt has unsaved changes.");
    run.answer("a");
    run.until("quit", |app| app.quit);
    assert_eq!(run.file("a.txt"), "xtext\n");
    // The commands of a dialog say so elsewhere.
    run.app.quit = false;
    for command in [Command::SendMessage, Command::AddLine, Command::StopReply] {
        run.app.run_command(command);
        assert_eq!(run.app.notice, "only in an LLM dialog");
    }
    assert_eq!(run.text(), "xtext\n");
}

#[test]
fn new_text_after_sending_is_kept_too() {
    let (mut run, asked) = dialog();
    run.typed("a");
    run.app.keep_all();
    assert_eq!(run.app.document().kept, Some(1));
    run.press("enter");
    next(&asked).end();
    run.header("7 tokens");
    // The counting of changes begins again, which must not look like no change.
    run.typed("b");
    assert!(run.app.document().keep_due().is_some());
    assert_ne!(run.app.document().kept, Some(1));
    run.app.keep_all();
    assert_eq!(run.app.document().kept, Some(1));
}

#[test]
fn the_end_stays_in_sight_unless_the_user_scrolls_up() {
    let (mut run, asked) = dialog();
    run.send("go");
    let mut reply = next(&asked);
    for i in 0..20 {
        reply.reply(&format!("row {i}\\n\\n"));
    }
    let screen = run.shows("row 19");
    assert_eq!(without_bar(&screen[6]), "row 19", "{screen:#?}");
    run.press("f9");
    run.press("up");
    reply.reply("row 20\\n\\n");
    let before = run.height();
    run.gets_higher(before);
    let screen = run.screen();
    assert!(!screen.concat().contains("row 20"), "{screen:#?}");
    run.press("ctrl+end");
    run.shows("row 20");
    reply.reply("row 21");
    run.shows("row 21");
}

#[test]
fn mistakes_in_the_settings_can_be_corrected() {
    let mut run = start(&[], &[]);
    fs::create_dir_all(run.path("config")).unwrap();
    fs::write(run.path("config/llm.toml"), "server = 'x'").unwrap();
    run.press("alt+y");
    run.header("llm.toml: server must be");
    run.typed("a");
    let text = "server = 'ollama'\n[ollama]\naddress = 'http://127.0.0.1:1'\nmodel = 'm'";
    fs::write(run.path("config/llm.toml"), text).unwrap();
    run.press("enter");
    assert!(run.app.notice.contains("reading llm.toml again"));
    // The server did not say where the model runs.
    run.header("(remote?)  m  think: default");
    assert_eq!(run.text(), "a");
    run.press("enter");
    run.shows("cannot reach Ollama at http://127.0.0.1:1");
    run.press("esc");
    assert_eq!(run.text(), "a");
}

#[test]
fn typing_in_the_messages_goes_to_the_box() {
    let (mut run, _asked) = dialog();
    run.screen();
    let click = |run: &mut Run| {
        run.event(mouse_event(LEFT, 5, 4));
        assert_eq!(run.app.focus, Focus::Preview);
    };
    click(&mut run);
    run.typed("a b");
    click(&mut run);
    run.event(Event::Paste(" c".into()));
    click(&mut run);
    run.press("backspace");
    assert_eq!(run.text(), "a b ");
    assert_eq!(run.app.focus, Focus::Editor);
    // Keys that mean something in the messages keep their meaning.
    click(&mut run);
    for key in ["up", "tab", "enter"] {
        run.press(key);
    }
    assert_eq!(
        (run.text().as_str(), run.app.focus),
        ("a b ", Focus::Preview)
    );
}

impl Run {
    /// Runs a command that waits for the files of dialogs.
    fn files(&mut self, command: Command) {
        self.app.run_command(command);
        self.until("files", |app| app.wait.is_none());
    }

    fn listed(&self) -> Vec<String> {
        match &self.app.prompt {
            Some(Prompt::List(list)) => {
                let items = list.matching();
                items.iter().map(|item| item.title.clone()).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Asks, and lets the server answer.
    fn exchange(&mut self, asked: &Receiver<Asked>, question: &str, reply: &str) {
        self.typed(question);
        self.press("enter");
        let mut asked = next(asked);
        asked.reply(reply);
        asked.end();
        self.header("7 tokens");
    }
}

#[test]
fn a_dialog_is_kept_and_goes_on_where_it_was() {
    let (mut run, asked) = dialog();
    run.files(Command::OpenDialog);
    assert_eq!(run.app.notice, "there are no dialogs yet");
    run.exchange(&asked, "one", "first");
    // Closing in the middle keeps what has arrived.
    run.send("two");
    let mut second = next(&asked);
    second.reply("part");
    run.shows("part");
    // While it is open, choosing it only shows its tab.
    run.press("ctrl+n");
    run.files(Command::OpenDialog);
    assert_eq!(run.listed(), ["one"]);
    run.press("enter");
    run.until("shown", |app| app.wait.is_none());
    assert_eq!((run.app.current, run.app.documents.len()), (0, 2));
    run.press("ctrl+w");
    second.closed();
    assert!(run.app.documents.iter().all(|d| d.dialog.is_none()));

    // It stays with its own model, whatever new dialogs start with.
    let settings = run.path("config/llm.toml");
    let text = run.file("config/llm.toml").replace("small", "other");
    let text = text.replace("server = \"ollama\"", "server = \"deepseek\"");
    fs::write(settings, text).unwrap();
    run.files(Command::OpenDialog);
    run.press("enter");
    run.until("open", |app| {
        app.wait.is_none() && app.documents[app.current].dialog.is_some()
    });
    run.header("7 tokens  small  think: default");
    let screen = run.shows("[stopped: not part of what is sent next]");
    assert!(screen[0].contains("dialog: one"), "{screen:#?}");
    assert!(!run.app.document().modified());
    run.send("three");
    let third = next(&asked);
    assert!(third.body.contains("\"small\"") && third.body.contains("first"));
    assert!(third.body.contains("three") && !third.body.contains("part"));
}

#[test]
fn dialogs_are_cleared_after_asking() {
    let (mut run, asked) = dialog();
    run.files(Command::ClearDialogs);
    assert!(run.app.notice.contains("no dialogs to delete"));
    run.exchange(&asked, "one", "reply");
    run.press("alt+y");
    run.header("small");
    run.exchange(&asked, "two", "reply");
    run.press("ctrl+w");
    run.files(Command::ClearDialogs);
    let question = "Delete 1 dialog (1 KB) of all workspaces, for good?";
    assert_eq!(run.question(), question);
    run.press("esc");
    let count = |run: &Run| fs::read_dir(run.path("state/dialogs")).unwrap().count();
    assert_eq!(count(&run), 2);
    run.files(Command::ClearDialogs);
    run.typed("d");
    run.until("cleared", |app| app.notice.contains("deleted"));
    assert_eq!(
        run.app.notice,
        "1 dialog deleted, 1 left: open, or could not be deleted"
    );
    assert_eq!(count(&run), 1);
}

#[test]
fn quitting_waits_until_the_reply_is_kept() {
    let (mut run, asked) = dialog();
    run.send("one");
    let mut reply = next(&asked);
    reply.reply("part");
    run.shows("part");
    run.press("ctrl+q");
    assert!(run.app.quit);
    let state = run.path("state/dialogs");
    let folder = run.folder.take();
    run.app.close();
    let file = fs::read_dir(state).unwrap().next().unwrap().unwrap();
    let text = fs::read_to_string(file.path()).unwrap();
    assert_eq!(text.lines().count(), 3, "{text}");
    assert!(text.contains("part") && text.contains("\"end\":\"stopped\""));
    drop(folder);
}

#[test]
fn a_dialog_that_cannot_be_kept_says_so() {
    let (mut run, asked) = dialog();
    fs::write(run.path("state/dialogs"), "").unwrap();
    run.send("one");
    run.header("[not kept]");
    assert!(run.app.notice.contains("not being kept"));
    next(&asked).end();
    run.header("7 tokens");
}

#[test]
fn the_model_and_its_thinking_can_be_changed() {
    let (mut run, asked) = dialog();
    run.app.run_command(Command::ChangeThinking);
    assert_eq!(run.listed(), ["default", "off", "on"]);
    run.typed("on");
    run.press("enter");
    run.header("small  think: on");
    run.exchange(&asked, "one", "first");
    run.files(Command::ChangeModel);
    assert_eq!(run.listed(), ["small:latest", "big"]);
    run.typed("big");
    run.press("enter");
    // It does not know that level, and runs elsewhere.
    run.header("(remote)  7 of 8 (nearly full)  big  think: default");
    run.app.run_command(Command::ChangeThinking);
    assert_eq!(run.listed(), ["default", "low", "high"]);
    run.typed("high");
    run.press("enter");
    run.send("two");
    let second = next(&asked);
    assert!(second.body.contains("\"big\"") && second.body.contains("\"think\":\"high\""));
    assert!(second.body.contains("first"));
    second.end();
    run.until("full", |app| app.notice.contains("nearly full"));
}

#[test]
fn the_share_of_the_context_is_after_the_server() {
    let (mut run, asked) = dialog_with("num-ctx = 100");
    // Nothing is known before the first reply has ended.
    assert!(!run.screen()[1].contains('%'));
    run.send("one");
    let first = next(&asked);
    run.header("  waiting 0:0");
    assert!(!run.screen()[1].contains('%'));
    first.end();
    run.header(" 7%  7 of 100  small");
    // It stays while the next one arrives.
    run.send("two");
    let mut second = next(&asked);
    second.reply("part");
    run.header(" 7%  replying 0:0");
    let row = run.screen().swap_remove(1);
    assert!(row.starts_with(" Ollama at 127.0.0.1:"), "{row}");
    run.press("f9");
    run.press("esc");
    second.closed();
    run.header(" 7%  7 of 100  small");
}

impl Run {
    /// The newest answer about the credit arrives. That of the server in the
    /// test is then late.
    fn credit(&mut self, left: Option<&str>) {
        let document = self.app.document();
        let id = document.id;
        let dialog = document.dialog.as_mut().unwrap();
        dialog.balances += 1;
        let update = Update::Balance(dialog.balances, left.map(str::to_owned));
        self.app.dialog_update(id, update);
    }
}

#[test]
fn the_credit_is_before_the_model() {
    let (mut run, asked) = dialog_with("num-ctx = 100");
    run.credit(Some("$4.20 left"));
    run.header("  $4.20 left  small  think: default");
    run.send("one");
    let mut first = next(&asked);
    first.reply("part");
    run.header("  replying 0:0");
    let header = front(&run.app).header(None);
    assert!(
        header.ends_with("  $4.20 left  small  think: default"),
        "{header}"
    );
    first.end();
    run.ended();
    // It stays until there is a new one.
    let header = front(&run.app).header(None);
    assert!(header.contains("  7 of 100  $4.20 left  small"), "{header}");

    // No answer takes it away, and says nothing.
    run.app.notice.clear();
    let before = run.screen().split_off(2);
    run.credit(None);
    assert!(!front(&run.app).header(None).contains("left"));
    assert!(run.app.notice.is_empty());
    assert_eq!(run.screen().split_off(2), before);
}

#[test]
fn a_late_answer_about_the_credit_does_not_count() {
    let (mut run, _asked) = dialog();
    run.credit(Some("$4.20 left"));
    let id = run.app.document().id;
    let late = |run: &mut Run, number| {
        let update = Update::Balance(number, Some("$9.99 left".into()));
        run.app.dialog_update(id, update);
    };
    let number = front(&run.app).balances;
    late(&mut run, number - 1);
    assert_eq!(front(&run.app).balance.as_deref(), Some("$4.20 left"));

    // The amount of the server before goes at once, and does not come back.
    run.app.use_server(yoke_llm::Kind::Ollama);
    assert_eq!(front(&run.app).balance, None);
    late(&mut run, number);
    assert_eq!(front(&run.app).balance, None);
    run.header("small  think: default");

    run.app.run_command(Command::CloseTab);
    assert!(run.app.index(id).is_none());
    late(&mut run, number + 2);
    assert!(run.app.notice.is_empty());
}

#[test]
fn a_header_that_does_not_fit_says_so() {
    let (mut run, _asked) = dialog();
    run.credit(Some("$120.00 left"));
    let header = front(&run.app).header(None);
    let mut row = |width| {
        let mut terminal = Terminal::new(TestBackend::new(width, 12)).unwrap();
        terminal.draw(|frame| run.app.draw(frame)).unwrap();
        rows(terminal.backend().buffer()).swap_remove(1)
    };
    let width = header.len() as u16;
    assert_eq!(row(width).trim_end(), header);
    let end = header.find(".00").unwrap();
    assert_eq!(row(end as u16), format!("{}…", &header[..end - 1]));
}

#[test]
fn without_a_count_there_is_no_percentage() {
    let (mut run, asked) = dialog_with("num-ctx = 100");
    run.send("one");
    next(&asked).end();
    run.header(" 7%  7 of 100");
    run.send("two");
    // An older number would be too low.
    next(&asked).send(r#"{"done":true,"done_reason":"stop"}"#);
    run.until("no share", |app| {
        let header = app.documents[0].dialog.as_ref().unwrap().header(None);
        !header.contains('%') && !header.contains("7 of") && !header.contains("waiting")
    });
}

#[test]
fn a_size_that_is_known_late_counts_from_then_on() {
    let (mut run, asked) = dialog();
    let text = run.file("config/llm.toml");
    let text = text.replace("model = \"small\"", "model = \"late\"");
    fs::write(run.path("config/llm.toml"), text).unwrap();
    run.press("alt+y");
    run.header("late  think: default");
    run.send("one");
    next(&asked).end();
    run.header(" 7%");
    run.header("  7 of 100  late");
}

#[test]
fn the_users_text_has_a_mark() {
    let (mut run, _asked) = dialog();
    let rows = |run: &mut Run| -> Vec<String> {
        let screen = run.screen();
        screen.iter().map(|row| without_bar(row).into()).collect()
    };
    let screen = rows(&mut run);
    assert_eq!(screen.iter().filter(|row| *row == ">").count(), 1);
    run.typed("one");
    run.press("alt+enter");
    run.press("alt+enter");
    run.typed("日本");
    let screen = rows(&mut run);
    let first = screen.iter().position(|row| row == "> one").unwrap();
    assert_eq!(screen[first + 1], "", "{screen:#?}");
    assert!(screen[first + 2].starts_with("  日"), "{screen:#?}");
}

#[test]
fn without_a_model_sending_asks_for_one() {
    let (mut run, asked) = dialog();
    let path = run.path("config/llm.toml");
    let text = run.file("config/llm.toml");
    fs::write(&path, text.replace("model = \"small\"\n", "")).unwrap();
    run.press("alt+y");
    run.header("no model: use Change LLM Model");
    run.send("one");
    run.until("models", |app| app.prompt.is_some());
    run.press("enter");
    run.header("small:latest  think: default");
    assert_eq!(run.text(), "one");
    run.press("enter");
    assert!(next(&asked).body.contains("small:latest"));
}

#[test]
fn the_server_can_be_changed() {
    let (mut run, _asked) = dialog();
    run.app.run_command(Command::ChangeServer);
    assert_eq!(run.listed(), ["DeepSeek", "Ollama"]);
    run.press("enter");
    // Without a key, nothing is sent there.
    run.header("there is no DeepSeek key");
    run.app.run_command(Command::ChangeModel);
    assert!(!run.app.notice.is_empty() && run.app.wait.is_none());
    run.app.run_command(Command::ChangeServer);
    run.typed("oll");
    run.press("enter");
    run.header("small  think: default");
}

#[test]
fn the_settings_begin_as_a_template_and_apply_when_saved() {
    let mut run = start(&[], &[]);
    run.app.run_command(Command::LlmSettings);
    run.until("open", |app| app.documents[0].path.is_some());
    assert_eq!(run.text(), llm::TEMPLATE);
    run.press("alt+y");
    run.header("there is no DeepSeek key");
    run.press("alt+left");
    let id = run.app.document().id;
    run.app.documents[run.app.current].buffer.select_all();
    run.event(Event::Paste("server = 'other'".into()));
    run.press("ctrl+s");
    run.until("refused", |app| app.notice.contains("not applied: server"));
    assert_eq!(run.app.document().id, id);
    run.app.documents[run.app.current].buffer.select_all();
    let text = "server = 'ollama'\n[ollama]\naddress = 'http://127.0.0.1:1'\nmodel = 'm'";
    run.event(Event::Paste(text.into()));
    run.press("ctrl+s");
    run.until("applied", |app| app.notice == "saved and applied");
    // The dialog that had not begun uses them.
    run.press("alt+right");
    run.header("Ollama at 127.0.0.1:1 (remote?)  m");
}

#[test]
fn files_and_selections_are_attached() {
    let (mut run, asked) = dialog();
    run.app.open(run.path("a.txt"), false);
    run.until("open", |app| app.documents.len() == 2);
    run.app.run_command(Command::SelectAll);
    // From the file to the dialog, and with what is not saved.
    run.typed("one\ntwo\nthree\n");
    run.press("ctrl+home");
    run.press("shift+down");
    run.press("shift+down");
    run.app.run_command(Command::Attach);
    assert!(run.app.document().dialog.is_some());
    // From the dialog, which takes the file that was in front.
    run.app.documents[1]
        .buffer
        .set_selections(vec![Selection::at(0)]);
    run.app.run_command(Command::Attach);
    let rule = |run: &mut Run| run.screen()[7].clone();
    let expected = "─ attached: a.txt, lines 1-2 (text, 1 KB); a.txt (text, 1 KB) ───";
    assert!(rule(&mut run).starts_with(expected), "{}", rule(&mut run));
    run.press("enter");
    assert!(run.app.notice.contains("write a message"));
    run.typed("a");
    run.press("backspace");
    assert!(rule(&mut run).contains("; a.txt"));
    run.press("backspace");
    assert!(!rule(&mut run).contains("; a.txt"));
    run.send("why?");
    let first = next(&asked);
    let sent = r#""a.txt, lines 1-2:\n```\none\ntwo\n```\n\nwhy?""#;
    assert!(first.body.contains(sent), "{}", first.body);
    let screen = run.shows("▸ attached: a.txt, lines 1-2 (text, 1 KB)");
    assert!(screen[7].starts_with("────"), "{screen:#?}");
    // It comes back with its question.
    run.press("esc");
    run.shows("[stopped");
    assert_eq!(run.text(), "why?");
    assert!(rule(&mut run).contains("attached: a.txt, lines 1-2"));
    run.press("enter");
    let mut second = next(&asked);
    assert!(second.body.contains(sent));
    second.reply("**be**cause");
    second.end();
    run.header("7 tokens");
    // Later questions still have it.
    run.exchange(&asked, "and?", "x");

    let name = "0".repeat(300_000);
    run.app.documents[1].buffer.select_all();
    run.app.documents[1].buffer.insert(&name);
    run.app.run_command(Command::Attach);
    assert_eq!(run.app.notice, "not attached: a.txt is over 256 KB");
}

#[test]
fn a_reply_can_be_copied_or_opened() {
    let (mut run, asked) = dialog();
    run.app.run_command(Command::CopyReply);
    assert_eq!(run.app.notice, "there is no reply yet");
    run.exchange(&asked, "one", "**be**cause");
    run.app.run_command(Command::CopyReply);
    run.press("ctrl+v");
    run.until("paste", |app| app.wait.is_none());
    assert_eq!(run.text(), "**be**cause");
    run.app.run_command(Command::OpenReply);
    assert!(run.app.document().dialog.is_none());
    assert_eq!(run.text(), "**be**cause");
    // Attaching without a dialog begins one.
    let mut run = start(&[("a.txt", "x")], &["a.txt"]);
    run.app.run_command(Command::Attach);
    assert!(run.app.document().dialog.is_some());
    assert!(run.screen()[7].contains("attached: a.txt (text, 1 KB)"));
}

#[test]
fn past_thinking_can_be_shown() {
    let (mut run, asked) = dialog();
    run.send("one");
    let mut first = next(&asked);
    let thinking: Vec<_> = (0..20).map(|i| format!("step {i}.")).collect();
    let thinking = thinking.join("\\n");
    first.send(&format!(r#"{{"message":{{"thinking":"{thinking}"}}}}"#));
    first.reply("[done](fold:9)");
    first.end();
    run.header("7 tokens");
    let screen = run.shows("done");
    let row = screen.iter().position(|row| row.contains("▸ thinking"));
    let row = row.unwrap() as u16;
    let click = MouseEventKind::Down(MouseButton::Left);
    run.mouse(click, 3, row);
    run.mouse(MouseEventKind::Up(MouseButton::Left), 3, row);
    // What was clicked stays in place, though the end was in sight.
    let screen = run.shows("step 0.");
    assert!(
        screen[usize::from(row)].starts_with("▾ thinking"),
        "{screen:#?}"
    );
    assert!(!screen.iter().any(|row| row.contains("done")));
    let status = screen.last().unwrap();
    assert!(status.contains("Enter shows or hides"), "{status}");
    // The same by keyboard: the row is still the chosen link.
    run.press("enter");
    let folded = run.shows("▸ thinking");
    assert!(folded.iter().any(|row| row.contains("done")), "{folded:#?}");
    run.press("tab");
    run.press("shift+tab");
    run.press("enter");
    run.shows("step 0.");
    // It is sent, shown or not, and new messages are followed again.
    run.send("two");
    let mut second = next(&asked);
    assert!(second.body.contains("step 19."));
    second.reply("last");
    run.shows("last");
    second.end();
    run.header("7 tokens");
}

impl Asked {
    /// Thinks the steps with these numbers, one in a row.
    fn thinks(&mut self, steps: Range<usize>) {
        let steps: String = steps.map(|i| format!("step {i}.\\n")).collect();
        self.send(&format!(r#"{{"message":{{"thinking":"{steps}"}}}}"#));
    }
}

impl Run {
    /// Clicks on the row that contains this, and returns its place.
    #[track_caller]
    fn click_on(&mut self, text: &str) -> usize {
        let screen = self.shows(text);
        let row = screen.iter().position(|row| row.contains(text)).unwrap();
        let column = screen[row].split(text).next().unwrap().chars().count() as u16;
        self.mouse(MouseEventKind::Down(MouseButton::Left), column, row as u16);
        self.mouse(MouseEventKind::Up(MouseButton::Left), column, row as u16);
        row
    }

    /// Does something that makes the messages higher, and returns the screen.
    #[track_caller]
    fn grows(&mut self, grow: impl FnOnce()) -> Vec<String> {
        let before = self.height();
        grow();
        self.gets_higher(before);
        self.screen()
    }

    /// Opens a piece of thinking that grows, with the end in sight.
    #[track_caller]
    fn opens(&mut self, reply: &mut Asked) -> usize {
        reply.thinks(0..2);
        self.shows("step 1.");
        let row = self.click_on("▸ thinking");
        self.shows("▾ thinking");
        row
    }
}

const MORE: &str = "↓ more below";

#[test]
fn opened_thinking_stays_open_and_in_place() {
    let (mut run, asked) = dialog();
    run.send("go");
    let mut reply = next(&asked);
    let row = run.opens(&mut reply);
    let stays = |screen: &[String]| {
        assert!(screen[row].starts_with("▾ thinking"), "{screen:#?}");
        assert!(screen[row + 1].starts_with("step 0."), "{screen:#?}");
    };
    stays(&run.grows(|| reply.thinks(2..30)));
    stays(&run.grows(|| reply.reply("one\\n\\ntwo")));
    run.mouse(MouseEventKind::Moved, 3, 3);
    stays(&run.grows(|| reply.reply("\\n\\nthree")));
    reply.end();
    run.header("7 tokens");
    stays(&run.screen());

    // Both stay open, in another width and after another tab.
    run.send("more");
    let mut second = next(&asked);
    run.opens(&mut second);
    let open = |run: &Run| {
        let sheet = &front(&run.app).page.sheet;
        let text = sheet.text(sheet.place(0, 0), sheet.end());
        text.matches("▾ thinking").count()
    };
    assert_eq!(open(&run), 2);
    run.app.open(run.path("a.txt"), false);
    run.until("open", |app| app.documents.len() == 2);
    run.screen();
    run.app.show(0);
    let mut terminal = Terminal::new(TestBackend::new(50, 12)).unwrap();
    terminal.draw(|frame| run.app.draw(frame)).unwrap();
    run.app.ask_for_dialog();
    run.until("width", |app| front(app).page.sheet.width == 49);
    assert_eq!(open(&run), 2);
}

#[test]
fn thinking_that_is_not_opened_passes_by() {
    let (mut run, asked) = dialog();
    run.send("go");
    let mut reply = next(&asked);
    reply.thinks(0..3);
    let screen = run.shows("step 2.");
    assert!(screen.iter().any(|row| row.contains("▸ thinking")));
    reply.thinks(3..30);
    let screen = run.shows("step 29.");
    assert!(!screen.concat().contains(MORE), "{screen:#?}");
    reply.reply("done");
    let screen = run.shows("done");
    assert!(screen.concat().contains("▸ thinking"), "{screen:#?}");
    assert!(!screen.concat().contains("step"), "{screen:#?}");
}

#[test]
fn thinking_stays_open_where_the_user_scrolls_up() {
    let (mut run, asked) = dialog();
    run.send("go");
    let mut reply = next(&asked);
    reply.thinks(0..30);
    run.shows("step 29.");
    run.mouse(MouseEventKind::ScrollUp, 3, 3);
    let screen = run.screen();
    assert!(screen[2].starts_with("step 22."), "{screen:#?}");
    let screen = run.grows(|| reply.reply("done"));
    assert!(screen[2].starts_with("step 22."), "{screen:#?}");
}

#[test]
fn only_the_user_follows_again_after_opening() {
    let (mut run, asked) = dialog();
    run.send("go");
    let mut reply = next(&asked);
    run.opens(&mut reply);
    let mut last = 2;
    let ways = ["wheel", "end", "ctrl+end", "bar", "mark", "close"];
    for way in ways {
        run.grows(|| reply.thinks(last..last + 20));
        last += 20;
        let before = front(&run.app).page.top;
        match way {
            "wheel" => {
                for _ in 0..40 {
                    run.mouse(MouseEventKind::ScrollDown, 3, 3);
                }
            }
            "bar" => {
                let handle = front(&run.app).page.handle().unwrap();
                run.mouse(MouseEventKind::Down(MouseButton::Left), 69, handle.y);
                run.mouse(MouseEventKind::Drag(MouseButton::Left), 69, 11);
                run.mouse(MouseEventKind::Up(MouseButton::Left), 69, 11);
            }
            "mark" => {
                run.click_on(MORE);
            }
            // Its text is above the end, so it is all in sight then.
            "close" => {
                run.app.focus = Focus::Preview;
                while !run.screen().concat().contains("▾ thinking") {
                    run.press("pageup");
                }
                run.click_on("▾ thinking");
            }
            key => {
                run.app.focus = Focus::Preview;
                run.press(key);
            }
        }
        if way != "close" {
            let screen = run.screen();
            assert!(front(&run.app).page.top > before, "{way}");
            assert!(!screen.concat().contains(MORE), "{way}: {screen:#?}");
        }
        let next = format!("step {last}.");
        if way == "wheel" {
            let screen = run.grows(|| reply.thinks(last..last + 1));
            assert!(!screen.concat().contains(&next), "{screen:#?}");
            assert!(screen[7].contains(MORE), "{screen:#?}");
        } else {
            reply.thinks(last..last + 1);
            run.shows(&next);
        }
        last += 1;
        // It is held again for the next way.
        run.mouse(MouseEventKind::ScrollUp, 3, 3);
    }
}

#[test]
fn a_mark_says_that_there_is_more_below() {
    let (mut run, asked) = dialog();
    run.exchange(&asked, "go", "one\\n\\ntwo\\n\\nthree\\n\\nfour");
    run.shows("four");
    run.app.open(run.path("a.txt"), false);
    run.until("open", |app| app.documents.len() == 2);
    run.app.run_command(Command::Attach);
    assert!(!run.screen().concat().contains(MORE));
    run.mouse(MouseEventKind::ScrollUp, 3, 3);
    let line = run.screen()[7].clone();
    assert!(
        line.starts_with("─ attached: a.txt (text, 1 KB) ─"),
        "{line}"
    );
    assert!(line.trim_end().ends_with(MORE), "{line}");
    let mut terminal = Terminal::new(TestBackend::new(24, 12)).unwrap();
    terminal.draw(|frame| run.app.draw(frame)).unwrap();
    let line = rows(terminal.backend().buffer())[7].clone();
    assert!(line.starts_with("─ attach"), "{line}");
    assert!(line.trim_end().ends_with(MORE), "{line}");
    run.screen();
    run.click_on(MORE);
    assert!(!run.screen().concat().contains(MORE));
}

#[test]
fn steps_are_shown_folded_and_sent_again() {
    let (mut run, asked) = dialog();
    run.open_workspace();
    let question = |tools: &str| {
        format!(
            r#"{{"from":"user","server":"ollama","model":"small","system":"be kind","text":"one","tools":"{tools}"}}"#
        )
    };
    let call = |id: &str, path: &str, rest: &str| {
        format!(
            r#"{{"id":"{id}","name":"read_file","arguments":"{{\"path\":\"{path}\"}}",{rest}}}"#
        )
    };
    let good = call(
        "x",
        "a\u{9b}.txt",
        r#""result":"1: some\n2: text\n","failed":false"#,
    );
    let bad = r#""result":"error: there is no file b","failed":true,"why":"outside the workspace""#;
    let bad = call("y", "b", bad);
    let step = format!(
        r#"{{"from":"step","thinking":"where?","text":"I'll *look*","calls":[{good},{bad}],"tokens_read":2000,"tokens_written":10}}"#
    );
    let reply = r#"{"from":"model","thinking":"aha","text":"done","end":"whole","tokens_read":3000,"tokens_written":20}"#;
    let write = |run: &Run, tools: &str| {
        let folder = run.path("state/dialogs");
        fs::create_dir_all(&folder).unwrap();
        let lines = [
            r#"{"yoke_dialog":4,"workspace":"/p"}"#,
            &question(tools),
            &step,
            reply,
        ];
        let file = folder.join(format!("{tools}.jsonl"));
        fs::write(&file, lines.join("\n") + "\n").unwrap();
        file
    };
    let file = write(&run, "on");
    run.app.open_dialog(file);
    run.until("opened", |app| app.wait.is_none());
    run.shows("done");
    let screen = run.screen_of(30);
    let rows = [
        "You",
        "one",
        "",
        "small",
        "▸ thinking: 6 characters",
        "I'll look",
        "▸ read_file a·.txt (1 KB)",
        "▸ read_file b: outside the workspace",
        "▸ thinking: 3 characters",
        "done",
        "2 requests, 5k tokens read, 30 written",
    ];
    assert_eq!(screen[2..2 + rows.len()], rows, "{screen:#?}");
    // Each row shows what belongs to it.
    let height = |app: &App| {
        let dialog = app.documents[app.current].dialog.as_ref().unwrap();
        dialog.page.sheet.height()
    };
    let click = |run: &mut Run| {
        for kind in [MouseEventKind::Down, MouseEventKind::Up] {
            run.event(mouse_event(kind(MouseButton::Left), 3, 8));
        }
    };
    click(&mut run);
    run.app.ask_for_dialog();
    run.until("unfolded", |app| height(app) == rows.len() + 2);
    let screen = run.screen_of(30);
    assert!(screen[8].starts_with("▾ read_file a"), "{screen:#?}");
    assert_eq!(screen[9..11], ["1: some", "2: text"]);
    assert!(!screen.iter().any(|row| row.contains("where?")));
    click(&mut run);
    run.app.ask_for_dialog();
    run.until("folded", |app| height(app) == rows.len());

    // The user agrees again, as this may be another workspace.
    run.header("small");
    run.send("two");
    let second = next(&asked).body;
    let body: serde_json::Value = serde_json::from_str(&second).unwrap();
    assert_eq!(body["tools"].as_array().unwrap().len(), 3);
    let roles = |body: &serde_json::Value| -> Vec<String> {
        let messages = body["messages"].as_array().unwrap().iter();
        messages
            .map(|m| m["role"].as_str().unwrap().into())
            .collect()
    };
    let expected = ["user", "assistant", "tool", "tool", "assistant", "user"];
    assert_eq!(roles(&body), expected);
    assert_eq!(body["messages"][1]["thinking"], "where?");
    assert_eq!(body["messages"][2]["content"], "1: some\n2: text\n");
    assert!(!second.contains("outside the workspace"));
    run.finish_files();
    let kept = run.file("state/dialogs/on.jsonl");
    assert!(kept.lines().last().unwrap().contains(r#""tools":"ask""#));

    // Without tools, the steps stay here.
    let file = write(&run, "off");
    run.app.open_dialog(file);
    run.until("opened", |app| app.wait.is_none());
    run.shows("done");
    run.header("small");
    run.send("two");
    let body = serde_json::from_str(&next(&asked).body).unwrap();
    assert_eq!(roles(&body), ["user", "assistant", "user"]);
    assert_eq!(body.get("tools"), None);
}

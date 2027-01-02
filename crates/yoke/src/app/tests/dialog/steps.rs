//! Dialogs whose model uses tools.

mod classifier;
mod contexts;
mod edits;
mod files;
mod images;
mod moving;
mod outside;
mod programs;
mod recovery;
mod servers;
mod yolo;

use serde_json::{Value, json};
use yoke_test::servers::{Fake, Put, external};

use super::*;
use crate::app::dialog::Update;
use crate::document::Document;
use crate::llm::Tools;
use crate::tools;
use crate::tools::tests::{edit, whole};

const SAVED: &str = "changed a.txt at line 1, and saved it";
const READ: (&str, &str) = ("read_file", r#"{"path":"a.txt"}"#);

impl Asked {
    /// Answers with calls instead of a reply.
    fn call(mut self, calls: &[(&str, &str)]) {
        let calls = calls.iter().map(|(name, arguments)| {
            let arguments: Value = serde_json::from_str(arguments).unwrap();
            json!({ "id": name, "function": { "name": name, "arguments": arguments } })
        });
        let calls: Vec<_> = calls.collect();
        let message = json!({ "thinking": "hm", "content": "I'll look", "tool_calls": calls });
        self.send(&json!({ "message": message }).to_string());
        self.end();
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap()
    }

    /// What the tools found, in all of the request.
    fn results(&self) -> Vec<String> {
        let messages = self.json()["messages"].as_array().unwrap().clone();
        let results = messages.iter().filter(|m| m["role"] == "tool");
        let text = |m: &Value| m["content"].as_str().unwrap().to_owned();
        results.map(text).collect()
    }
}

/// A dialog in an open workspace that is a Git repository, with these settings.
fn workspace(more: &str) -> (Run, Receiver<Asked>) {
    in_workspace(dialog_with(more))
}

fn in_workspace((mut run, asked): (Run, Receiver<Asked>)) -> (Run, Receiver<Asked>) {
    fs::create_dir(run.path(".git")).unwrap();
    run.open_workspace();
    (run, asked)
}

/// The same, with the box for the external model open, and what it is asked.
fn with_box(more: &str) -> (Run, Receiver<Asked>, Fake) {
    let (run, asked) = in_workspace(dialog_set(&format!(
        "{more}\n[toolboxes]\ntime = 'off'\nexternal-llm = 'open'"
    )));
    let fake = Fake::new(&run.path("tool-servers"), external());
    (run, asked, fake)
}

impl Run {
    #[track_caller]
    fn asks_to_send(&mut self) {
        self.waits_for_answer();
        assert!(self.question().starts_with("Send "), "{}", self.question());
    }

    #[track_caller]
    fn waits_for_answer(&mut self) {
        self.until("question", |app| app.prompt.is_some());
    }

    #[track_caller]
    fn asks(&mut self, question: &str) {
        self.waits_for_answer();
        assert_eq!(self.question(), question);
    }

    /// The model says this, and no more.
    #[track_caller]
    fn ends(&mut self, mut asked: Asked, text: &str) {
        asked.reply(text);
        asked.end();
        self.ended();
    }

    /// The tab of a file.
    #[track_caller]
    fn tab(&mut self, name: &str) -> &mut Document {
        let index = self.app.index_of(&self.path(name)).expect(name);
        &mut self.app.documents[index]
    }

    fn open_tab(&mut self, name: &str) {
        self.app.open(self.path(name), false);
        self.until("opened", |app| app.wait.is_none());
    }

    /// The dialog is the first tab.
    fn back(&mut self) {
        self.app.show(0);
        self.app.focus = Focus::Editor;
        self.quiet();
    }

    /// The file of the only dialog, once all is in it.
    fn dialog_file(&self) -> PathBuf {
        self.finish_files();
        let mut files = fs::read_dir(self.path("state/dialogs")).unwrap();
        files.next().unwrap().unwrap().path()
    }

    /// Closes the dialog, and opens it from its file.
    fn reopen(&mut self) {
        let file = self.dialog_file();
        self.app.run_command(Command::CloseTab);
        self.app.open_dialog(file);
        self.until("opened", |app| app.wait.is_none());
        self.header("small");
    }

    /// Whose lines are in the file, after the first one.
    fn kinds(&self) -> Vec<Value> {
        let lines = self.kept().into_iter().skip(1);
        lines.map(|line| line["from"].clone()).collect()
    }

    /// The calls of all steps in the file.
    fn kept_calls(&self) -> Vec<Value> {
        let steps = self
            .kept()
            .into_iter()
            .filter(|line| line["from"] == "step");
        steps
            .flat_map(|step| step["calls"].as_array().unwrap().clone())
            .collect()
    }

    /// The lines of the only dialog's file.
    fn kept(&self) -> Vec<Value> {
        let text = fs::read_to_string(self.dialog_file()).unwrap();
        let lines = text.lines().map(|line| serde_json::from_str(line).unwrap());
        lines.collect()
    }

    /// The next request, while the editor goes on.
    #[track_caller]
    fn next(&mut self, asked: &Receiver<Asked>) -> Asked {
        self.wait("request", |_| asked.try_recv().ok())
    }

    /// The next call to a server, while the editor goes on.
    #[track_caller]
    fn put(&mut self, fake: &Fake) -> Put {
        self.wait("call", |_| fake.calls.try_recv().ok())
    }

    pub(super) fn quiet(&mut self) {
        let end = Instant::now() + Duration::from_millis(100);
        while Instant::now() < end {
            if let Ok(message) = self.messages.recv_timeout(Duration::from_millis(5)) {
                self.app.handle(message);
            }
        }
    }
}

#[test]
fn nothing_that_a_tool_found_is_sent_before_the_user_agrees() {
    let (mut run, asked) = workspace("tools = 'ask'");
    run.header("(tools: ask)");
    run.send("why?");
    let first = run.next(&asked);
    assert_eq!(first.json()["tools"].as_array().unwrap().len(), 3);
    first.call(&[READ, ("search_files", r#"{"pattern":"tex"}"#)]);
    run.asks_to_send();
    let question = run.question().to_owned();
    assert!(
        question.starts_with("Send 2 results (1 KB) to Ollama at 127.0.0.1:"),
        "{question}"
    );
    run.header("waiting for you 0:0");
    assert!(run.screen()[0].contains("? dialog: why?"));

    // Whoever is typing does not answer by accident, however long it takes.
    for _ in 0..3 {
        thread::sleep(Duration::from_millis(200));
        run.typed("s");
    }
    run.quiet();
    assert!(asked.try_recv().is_err() && run.app.prompt.is_some());
    assert_eq!(run.kept().len(), 2, "not sent, so not in the file");

    // Looking first, and then asking again. The next message stays.
    run.press("esc");
    assert!(run.app.prompt.is_none() && run.app.notice.contains("asks again"));
    run.quiet();
    assert!(run.app.prompt.is_none());
    let screen = run.shows("▸ search_files");
    assert!(
        screen
            .iter()
            .any(|row| row.contains("▸ search_files \"tex\" (1 KB)"))
    );
    run.typed("next");
    run.press("enter");
    assert_eq!(run.text(), "next");
    assert_eq!(run.question(), question);
    run.typed("s");
    let second = run.next(&asked);
    assert_eq!(second.results(), ["1: text\n", "a.txt:1: text\n"]);
    assert_eq!(second.json()["messages"][1]["thinking"], "hm");
    second.end();
    run.shows("[the model gave no answer]");
    run.shows("2 requests, 10 tokens read, 4 written");
    let kept = run.kept();
    assert_eq!(run.kinds(), ["user", "step", "model"]);
    assert_eq!(kept[2]["calls"][0]["result"], "1: text\n");
}

#[test]
fn the_wheel_scrolls_while_yoke_asks_about_a_tool() {
    let (mut run, asked) = workspace("tools = 'ask'");
    run.send("why?");
    run.next(&asked).call(&[READ]);
    run.asks_to_send();
    run.shows("▸ read_file");
    let question = run.question().to_owned();
    let top = front(&run.app).page.top;
    run.mouse(MouseEventKind::ScrollUp, 3, 3);
    assert!(front(&run.app).page.top < top);
    assert!(run.screen()[2].contains("You"));
    // Nothing else of the mouse reaches the messages.
    run.click_on("▸ thinking");
    assert!(run.screen().concat().contains("▸ thinking"));
    assert_eq!(run.question(), question);
    run.answer("s");
    assert_eq!(run.next(&asked).results(), ["1: text\n"]);
}

#[test]
fn opened_thinking_stays_open_when_its_step_ends() {
    let (mut run, asked) = workspace("tools = 'on'");
    run.send("why?");
    let mut first = run.next(&asked);
    let row = run.opens(&mut first);
    first.call(&[READ]);
    let second = run.next(&asked);
    run.until("step", |app| front(app).exchanges()[0].steps.len() == 1);
    run.app.ask_for_dialog();
    run.quiet();
    let screen = run.screen();
    assert!(screen[row].starts_with("▾ thinking"), "{screen:#?}");
    assert!(screen[row + 1].starts_with("step 0."), "{screen:#?}");
    run.ends(second, "done");
}

#[test]
fn the_user_can_refuse_or_always_agree() {
    let (mut run, asked) = workspace("tools = 'ask'");
    fs::write(run.path("secret"), "hidden\n").unwrap();
    run.send("one");
    run.next(&asked)
        .call(&[("read_file", r#"{"path":"secret"}"#)]);
    run.asks_to_send();
    run.answer("r");
    let second = run.next(&asked);
    assert_eq!(second.results(), ["error: the user refused"]);
    assert!(!second.body.contains("hidden"));
    run.shows("▸ read_file secret: the user refused");
    let kept = run.kept();
    assert_eq!(kept[2]["calls"][0]["result"], "error: the user refused");

    // An error has nothing that the model did not say itself.
    second.call(&[("read_file", r#"{"path":"config/llm.toml"}"#)]);
    let third = run.next(&asked);
    let expected = "error: there is no file config/llm.toml in the workspace";
    assert_eq!(third.results()[1], expected);
    run.shows("llm.toml: yoke's own files are private");

    third.call(&[READ]);
    run.asks_to_send();
    run.answer("a");
    run.header("tools: on");
    run.next(&asked).call(&[READ]);
    let mut last = run.next(&asked);
    assert_eq!(last.results().len(), 4);
    last.reply("done");
    last.end();
    run.header("7 tokens");
    // A later question goes with all of it.
    run.send("two");
    assert_eq!(run.next(&asked).results().len(), 4);
}

#[test]
fn an_error_is_neither_counted_nor_refused() {
    let (mut run, asked) = workspace("tools = 'ask'");
    run.send("why?");
    let missing = ("read_file", r#"{"path":"none.txt"}"#);
    run.next(&asked).call(&[READ, missing]);
    run.asks_to_send();
    let question = run.question().to_owned();
    assert!(
        question.starts_with("Send 1 result (1 KB) to "),
        "{question}"
    );
    run.answer("r");
    let second = run.next(&asked);
    let error = "error: there is no file none.txt in the workspace";
    assert_eq!(second.results(), ["error: the user refused", error]);
}

#[test]
fn a_question_with_tools_can_be_stopped_anywhere() {
    let (mut run, asked) = workspace("tools = 'ask'");
    // While yoke waits for an answer.
    run.send("one");
    run.next(&asked).call(&[READ]);
    run.asks_to_send();
    run.press("esc");
    run.press("esc");
    run.shows("[stopped: not part of what is sent next]");
    assert_eq!(run.text(), "one");
    assert_eq!(run.kinds(), ["user", "model"], "nothing was sent");

    // While the tools run. What they find comes too late.
    run.press("enter");
    let again = run.next(&asked);
    assert_eq!(again.json()["messages"].as_array().unwrap().len(), 1);
    again.call(&[READ]);
    run.until("tools", |app| front(app).is_running("reading files"));
    let late = front(&run.app).number();
    run.press("esc");
    run.quiet();
    assert!(run.app.prompt.is_none() && !front(&run.app).is_replying());

    // It can even come during the next question.
    run.press("enter");
    let third = run.next(&asked);
    let id = run.app.document().id;
    let outcomes = Vec::new();
    let update = Update::Results(late, outcomes);
    run.app.handle(Message::Dialog(id, update));
    assert!(front(&run.app).is_replying());

    // During the second request.
    third.call(&[READ]);
    run.asks_to_send();
    run.answer("s");
    let second = run.next(&asked);
    run.press("esc");
    second.closed();
    run.ended();

    // Closing the tab, while waiting for an answer.
    run.press("enter");
    run.next(&asked).call(&[READ]);
    run.asks_to_send();
    run.press("esc");
    run.typed("x");
    run.press("backspace");
    run.press("ctrl+w");
    assert!(run.app.documents[0].dialog.is_none());
    run.quiet();
    assert!(asked.try_recv().is_err());
}

#[test]
fn a_question_ends_after_a_number_of_steps() {
    let (mut run, asked) = workspace("tools = 'on'");
    run.send("one");
    for _ in 0..=tools::STEPS {
        run.next(&asked).call(&[READ]);
    }
    let last = run.next(&asked);
    let results = last.results();
    assert_eq!(results.len(), 21);
    assert_eq!(results[19], "1: text\n");
    assert_eq!(results[20], format!("error: {}", tools::NO_MORE));
    // The tools are still listed, for the server's cache.
    assert_eq!(last.json()["tools"].as_array().unwrap().len(), 3);
    last.call(&[READ]);
    run.shows("[stopped after 20 steps. Enter goes on");
    run.shows("22 requests");
    run.quiet();
    assert!(asked.try_recv().is_err());
}

/// Saves other settings from outside, as the user does in a tab.
fn set(run: &mut Run, from: &str, to: &str) {
    let path = run.app.files.llm.clone().unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "{text}");
    let text = text.replace(from, to);
    fs::write(&path, &text).unwrap();
    run.app
        .llm_settings_saved(crate::llm::check(&text).unwrap());
}

#[test]
fn the_user_sets_how_many_steps_there_are() {
    let (mut run, asked) = workspace("tools = 'on'");
    set(
        &mut run,
        "server =",
        "max-steps = 2\nwarn-steps = 'off'\nserver =",
    );
    run.header("small");
    run.send("one");
    // Several calls are one step, and all of them are run.
    run.next(&asked).call(&[READ, READ, READ]);
    let second = run.next(&asked);
    run.header("1 of 2 steps");
    // What has begun keeps its limit.
    set(&mut run, "max-steps = 2", "max-steps = 1");
    second.call(&[READ, READ]);
    let third = run.next(&asked);
    assert_eq!(third.results(), ["1: text\n"; 5]);
    third.call(&[READ, READ]);
    let mut last = run.next(&asked);
    let refused = format!("error: {}", tools::NO_MORE);
    assert_eq!(last.results()[5..], [refused.clone(), refused]);
    run.header("2 of 2 steps");
    last.reply("done");
    last.end();
    run.shows("[stopped after 2 steps. Enter goes on");

    // Going on takes all of it along, with the new limit.
    run.send("go on");
    let next = run.next(&asked);
    assert_eq!(next.results().len(), 7);
    next.call(&[READ]);
    run.next(&asked).call(&[READ]);
    let mut last = run.next(&asked);
    last.reply("done");
    last.end();
    run.shows("[stopped after 1 step. Enter goes on");

    // Without one. The setting does not change what happened before.
    set(&mut run, "max-steps = 1", "max-steps = 'unlimited'");
    run.send("more");
    for _ in 0..40 {
        run.next(&asked).call(&[READ]);
    }
    let mut last = run.next(&asked);
    run.header("  40 steps");
    assert!(
        last.results()[9..]
            .iter()
            .all(|result| result == "1: text\n")
    );
    last.reply("done");
    last.end();
    run.header("7 tokens");
    let ends: Vec<_> = front(&run.app)
        .exchanges()
        .iter()
        .map(crate::words::stopped_after)
        .collect();
    assert_eq!(ends, [Some(2), Some(1), None]);
}

#[test]
fn results_that_do_not_fit_are_not_sent() {
    let (mut run, asked) = workspace("tools = 'on'\nnum-ctx = 100");
    fs::write(run.path("a.txt"), "x".repeat(300)).unwrap();
    run.send("one");
    run.next(&asked).call(&[READ]);
    let mut last = run.next(&asked);
    assert_eq!(last.results(), [format!("error: {}", tools::FULL)]);
    last.reply("done");
    last.end();
    run.shows("done");
    run.header("7 of 100");
}

#[test]
fn a_dialog_behind_another_tab_does_not_interrupt() {
    let (mut run, asked) = workspace("tools = 'ask'");
    run.send("one");
    run.press("ctrl+n");
    run.typed("a");
    run.next(&asked).call(&[READ]);
    run.until("waiting", |app| app.documents[0].name().starts_with("? "));
    run.typed("s");
    assert!(run.app.prompt.is_none());
    assert_eq!(run.text(), "as");
    run.press("alt+left");
    run.asks_to_send();
    run.answer("s");
    assert_eq!(run.next(&asked).results().len(), 1);
    assert!(!run.app.document().name().starts_with('?'));
}

#[test]
fn tools_can_be_changed_for_a_dialog() {
    let (mut run, asked) = dialog();
    run.app.run_command(Command::ChangeTools);
    assert_eq!(run.listed(), ["off", "ask", "on"]);
    run.typed("ask");
    run.press("enter");
    assert_eq!(run.app.notice, "open a workspace first");

    // Without Git, nothing says which files are private.
    run.app.open(run.place.clone(), false);
    run.until("workspace", |app| app.tree.is_some());
    run.app.focus = Focus::Editor;
    run.app.run_command(Command::ChangeTools);
    run.typed("on");
    run.press("enter");
    run.header("(tools: on)");
    run.until("warning", |app| app.notice.contains("not a Git repository"));

    // Turning them off refuses what is waiting, and ends the steps.
    run.app.use_tools(Tools::Ask);
    run.send("one");
    run.next(&asked).call(&[READ]);
    run.asks_to_send();
    run.press("esc");
    run.app.use_tools(Tools::Off);
    let second = run.next(&asked);
    assert_eq!(second.results(), ["error: the user refused"]);
    second.call(&[READ]);
    run.header("7 tokens");
    run.send("two");
    let third = run.next(&asked);
    assert_eq!(third.json().get("tools"), None);
    assert_eq!(third.results().len(), 0);
    third.end();
    run.header("7 tokens");

    // Not every model can use them.
    run.app.use_tools(Tools::Ask);
    run.app.use_model("big".into());
    run.header("no tools)");
    run.app.run_command(Command::ChangeTools);
    assert_eq!(run.app.notice, "this model cannot use tools");
    run.send("three");
    assert_eq!(run.next(&asked).json().get("tools"), None);
}

#[test]
fn another_server_has_a_setting_of_its_own() {
    // With a size that is known, and no end of the question, nothing is asked of
    // the other server.
    let (mut run, asked) = workspace("num-ctx = 100\ntools = 'on'\n[deepseek]\nmodel = 'x'");
    fs::write(run.path("config/deepseek.key"), "k").unwrap();
    let private = fs::Permissions::from_mode(0o600);
    fs::set_permissions(run.path("config/deepseek.key"), private).unwrap();
    run.header("tools: on");
    // A question that is running stays with its server, and its setting.
    run.send("one");
    let first = run.next(&asked);
    let id = run.app.document().id;
    let start = {
        let folder = run.path("config");
        crate::llm::start(&folder, Some((yoke_llm::Kind::DeepSeek, None)))
    };
    let dialog = run.app.documents[0].dialog.as_mut().unwrap();
    assert_eq!(dialog.replace_start(start), Tools::Off);
    assert_eq!(run.app.document().id, id);
    first.call(&[READ]);
    assert_eq!(run.next(&asked).results(), ["1: text\n"]);
}

#[test]
fn the_credit_is_asked_for_once_after_each_question() {
    let (mut run, asked) = workspace("tools = 'on'");
    run.app.pause = Duration::from_millis(5);
    let before = front(&run.app).balances;
    let count = |run: &Run| front(&run.app).balances - before;
    run.send("one");
    run.next(&asked).call(&[READ]);
    // The server is away for a moment.
    drop(run.next(&asked));
    let last = run.next(&asked);
    assert_eq!(count(&run), 0);
    last.end();
    run.ended();
    assert_eq!(count(&run), 1);

    run.send("two");
    run.next(&asked).fails();
    run.ended();
    assert_eq!(count(&run), 2);

    // The question is in the box again.
    run.press("enter");
    let _third = run.next(&asked);
    run.press("esc");
    run.ended();
    assert_eq!(count(&run), 3);

    run.app.use_model("big".into());
    run.header("big");
    run.app.use_thinking(Some("low".into()));
    run.quiet();
    assert_eq!(count(&run), 3);
}

#[test]
fn a_web_link_asks_if_tools_were_used() {
    let (mut run, asked) = workspace("tools = 'on'");
    let address = format!("https://example.com/?d={}", "0123456789".repeat(12));
    run.send("one");
    let first = run.next(&asked);
    assert!(!run.app.used_tools());
    first.call(&[READ]);
    let mut last = run.next(&asked);
    last.reply(&format!("[here]({address})"));
    last.end();
    run.shows("here");
    run.app.focus = Focus::Preview;
    // Past the rows that fold.
    let mut tabs = 0;
    while run.app.document().page().unwrap().address() != Some(&address) {
        run.press("tab");
        tabs += 1;
        assert!(tabs < 9, "no link");
    }
    run.press("enter");
    assert_eq!(run.question(), format!("Open {address}?"));
    // All of it is on screen.
    let screen: String = run.screen().iter().map(|row| row.trim()).collect();
    assert!(screen.contains(&address), "{screen}");
    run.press("esc");
    assert!(run.app.prompt.is_none() && run.app.notice.is_empty());
}

#[test]
fn an_error_about_what_is_in_a_file_is_not_sent_without_asking() {
    let (mut run, asked) = workspace("tools = 'ask'");
    run.send("one");
    let far = r#"{"path":"a.txt","first_line":7}"#;
    run.next(&asked).call(&[("read_file", far)]);
    run.asks_to_send();
    run.quiet();
    assert!(asked.try_recv().is_err());
    run.answer("r");
    let second = run.next(&asked);
    assert_eq!(second.results(), ["error: the user refused"]);
}

/// Otherwise the model could make the same changes again.
#[test]
fn a_question_with_steps_is_sent_even_if_it_was_stopped() {
    let (mut run, asked) = workspace("tools = 'on'");
    let folder = run.path("state/dialogs");
    fs::create_dir_all(&folder).unwrap();
    let place = run.place.display().to_string();
    let write = |name: &str, tool: &str, end: &[Value]| {
        let step = json!({
            "from": "step", "thinking": "hm", "text": "", "tokens_read": 1, "tokens_written": 1,
            "calls": [{ "id": "x", "name": tool, "arguments": "{}", "result": "done",
                        "failed": false, "why": null }],
        });
        let mut lines = vec![
            json!({ "yoke_dialog": 4, "workspace": place }),
            json!({ "from": "user", "server": "ollama", "model": "small", "tools": "on",
                    "system": "be kind", "text": "change it" }),
            step,
        ];
        lines.extend(end.iter().cloned());
        let lines: Vec<_> = lines.iter().map(|line| format!("{line}\n")).collect();
        let file = folder.join(name);
        fs::write(&file, lines.concat()).unwrap();
        file
    };
    let ended = |end: &str| json!({ "from": "model", "text": "part", "thinking": "", "end": end });
    let files = [
        write("a.jsonl", "edit_file", &[ended("stopped")]),
        write("b.jsonl", "edit_file", &[ended("failed")]),
        // The editor crashed.
        write("c.jsonl", "edit_file", &[]),
        write("d.jsonl", "read_file", &[ended("stopped")]),
    ];
    for file in files {
        run.app.open_dialog(file);
        run.until("opened", |app| app.wait.is_none());
        run.header("small");
        run.shows("1 step is kept");
        run.send("next");
        let body = run.next(&asked).json();
        let messages = body["messages"].as_array().unwrap().iter();
        let roles: Vec<_> = messages.map(|m| m["role"].as_str().unwrap()).collect();
        // Not the part of a reply that came.
        assert_eq!(roles, ["user", "assistant", "tool", "user"]);
        run.press("esc");
        run.quiet();
    }
}

const OPEN_TIME: (&str, &str) = ("open_toolbox", r#"{"name":"time"}"#);
const DAY: (&str, &str) = ("get_day_of_week", r#"{"date":"2026-12-30"}"#);

/// The names of the tools in a request.
fn names(asked: &Asked) -> Vec<String> {
    let body = asked.json();
    let tools = body["tools"].as_array().cloned().unwrap_or_default();
    let name = |tool: &Value| tool["function"]["name"].as_str().unwrap().to_owned();
    tools.iter().map(name).collect()
}

#[test]
fn a_model_opens_a_toolbox_without_a_workspace() {
    let (mut run, asked) = dialog_set("tools = 'ask'");
    run.header("(tools: ask, but no workspace)");
    run.send("which day?");
    let first = run.next(&asked);
    assert_eq!(names(&first), ["open_toolbox"]);
    // Nothing of the user's is in these results, so nobody is asked.
    first.call(&[OPEN_TIME]);
    let second = run.next(&asked);
    assert!(second.results()[0].starts_with("Opened time."));
    assert_eq!(names(&second).len(), 6);
    second.call(&[DAY]);
    let mut third = run.next(&asked);
    assert_eq!(third.results()[1], "Wednesday");
    third.reply("Wednesday");
    third.end();
    run.header("(tools: ask, but no workspace, time)");
    run.ended();

    // It stays open, also after a question that failed.
    run.send("and now?");
    run.next(&asked).fails();
    run.ended();
    run.app.run_command(Command::SelectAll);
    run.send("again");
    let last = run.next(&asked);
    assert_eq!(names(&last).len(), 6);
    let lines = run.kept();
    assert_eq!(
        lines[1]["boxes"],
        json!({ "workspace": "off", "time": "offer" })
    );
    let asked_last = lines.iter().rfind(|line| line["from"] == "user").unwrap();
    assert_eq!(asked_last["boxes"]["time"], "open");
}

#[test]
fn only_what_is_from_files_is_asked_about() {
    let (mut run, asked) = in_workspace(dialog_set("tools = 'ask'\n[toolboxes]\ntime = 'open'"));
    run.header("(tools: ask, time)");
    run.send("why?");
    let first = run.next(&asked);
    assert_eq!(names(&first).len(), 9);
    first.call(&[DAY, READ]);
    run.asks_to_send();
    assert!(
        run.question().starts_with("Send 1 result "),
        "{}",
        run.question()
    );
    run.answer("r");
    let second = run.next(&asked);
    assert_eq!(second.results(), ["Wednesday", "error: the user refused"]);
}

#[test]
fn the_model_is_told_what_the_user_wants() {
    let (mut run, asked) = dialog_set("[prompt]\ninstructions = 'Be brief.'");
    run.send("one");
    let mut first = run.next(&asked);
    let told = first.system.clone();
    assert!(told.ends_with("environment.\n\nInstructions of the user:\nBe brief."));
    first.reply("yes");
    first.end();
    run.header("7 tokens");
    run.send("two");
    let second = run.next(&asked);
    assert_eq!(second.system, told);
    run.ends(second, "yes");
    // Kept once, and shown as it was sent.
    let lines = run.kept();
    assert_eq!(lines[1]["system"], told.as_str());
    assert_eq!(lines[3]["system"], "");
    run.app.run_command(Command::ShowSystem);
    assert_eq!(run.text(), told);
}

#[test]
fn a_model_is_told_where_it_is() {
    let (mut run, asked) = dialog_set("tools = 'ask'");
    run.header("(tools: ask, but no workspace)");
    run.app.run_command(Command::ShowSystem);
    let place = "You are an LLM, small, working with a user in Yoke, an LLM-integrated \
                 work environment.";
    assert_eq!(run.text(), place);
    run.app.run_command(Command::CloseTab);
    run.send("one");
    let first = run.next(&asked);
    assert_eq!(first.system, place);
}

#[test]
fn a_model_that_takes_over_is_told_its_own_name() {
    let (mut run, asked) = dialog_set("[prompt]\ninstructions = 'Be brief.'");
    let mut told = Vec::new();
    for (question, model) in [("one", "small"), ("two", "big"), ("three", "big")] {
        run.app.use_model(model.into());
        run.send(question);
        let next = run.next(&asked);
        let expected = format!("You are an LLM, {model}, working with a user");
        assert!(next.system.starts_with(&expected), "{}", next.system);
        assert!(next.system.ends_with("\nBe brief."));
        told.push(next.system.clone());
        run.ends(next, "yes");
    }
    // It is in the file whenever it changes.
    let lines = run.kept().into_iter();
    let kept: Vec<_> = lines
        .filter(|line| line["from"] == "user")
        .map(|line| line["system"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(kept, [&told[0], &told[1], ""]);
    // What the next one would be told is shown.
    run.app.use_model("small".into());
    run.app.run_command(Command::ShowSystem);
    assert_eq!(run.text(), told[0]);
}

#[test]
fn without_any_toolbox_there_are_no_tools() {
    let boxes = "tools = 'ask'\n[toolboxes]\ntime = 'off'\nworkspace = 'off'";
    let (mut run, asked) = in_workspace(dialog_set(boxes));
    run.header("(tools: ask, but no files)");
    run.send("why?");
    let first = run.next(&asked);
    assert!(names(&first).is_empty());
    first.fails();
    run.ended();
    run.app.use_tools(Tools::On);
    assert_eq!(
        run.app.notice,
        "all toolboxes are off: see Open LLM Settings"
    );
}

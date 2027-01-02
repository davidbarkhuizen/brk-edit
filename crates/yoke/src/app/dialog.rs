//! A tab for a dialog with a language model. The document's own text is the
//! message being written.

mod attached;
mod edits;
mod export;
mod programs;
mod steps;

use std::collections::BTreeSet;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

use yoke_core::{Buffer, Motion, Rope};
use yoke_llm::{Again, Ending, Event, Message, Usage};
use yoke_llm::{Call, Details, Image, Kind, Model, Server, balance, models};
use yoke_tui::ratatui::layout::Rect;
use yoke_tui::{DialogRequest, Part, Sheet, Show, Theme, View, printable, start_dialog};

use self::attached::Pending;
pub use self::attached::{AttachedRow, ROWS};
use self::edits::{Files, is_open};
use self::steps::Running;
use super::preview::Page;
use super::{App, Focus, Message as AppMessage, Wait, age, shown};
use crate::approval::{About, Approval, Verdict};
use crate::attach::{Found, Stays};
use crate::dialogs::{self, Content, Done, End, Entry, Exchange, Job, Step, now};
use crate::disk::Id;
use crate::document::Document;
use crate::llm::{self, Common, Start, Tools, Want, Wanted};
use crate::notes;
use crate::prompt::{Action, Item, List, Prompt};
use crate::system;
use crate::tools::servers::{self, Agreed, Contexts, Kept, Where};
use crate::tools::{self, Outcome, Seen, Servers, marked};
use crate::tries::Tries;
use crate::words::{
    self, count, first_words, label, like_a_key, row, share, size, stopped_after, thought, tokens,
    told, total,
};

/// The most characters of the first message in the title.
const TITLE: usize = 30;

/// The same in the list of dialogs.
const LISTED: usize = 50;

/// Marks a row whose inside is shown.
const OPEN: char = '▾';

/// The fewest rows of the message box.
const BOX: u16 = 3;

/// The fewest rows of a dialog in which what is attached has rows of its own.
const ROOM_FOR_ROWS: u16 = 12;

/// Something for a dialog from another thread.
pub enum Update {
    /// These four answer the question with this number.
    Ready(u64, Box<Result<Start, String>>),
    Details(u64, Details),
    /// Why the server did not describe the model.
    NoDetails(u64, String),
    Models(u64, Result<Vec<Model>, String>),
    /// How much credit is left, from the request for it with this number.
    Balance(u64, Option<String>),
    /// These are for the request or the tools with this number.
    Reply(u64, Event),
    Results(u64, Vec<Outcome>),
    /// Files for changes that the user has agreed to.
    Loaded(u64, Files),
    /// What a third party answered to the call with this place in the step.
    Answered(u64, usize, Box<Outcome>),
    /// Changes that were worked out again.
    WorkedOut(u64, Vec<Outcome>),
    /// What a classifier says about the last step.
    Decided(u64, Verdict),
    /// Where the programs of the last reply would run.
    Places(u64, BTreeSet<Where>),
    /// The user lets programs run there.
    Agreed(BTreeSet<Where>),
    /// What tool servers have.
    Servers(u64, servers::Found),
    /// The pause is over.
    Again(u64),
    /// The server with the key that is there now.
    Server(u64, Option<Server>),
    Notice(&'static str),
    Sheet(Sheet),
    /// Which files a paste with this number is, or why it stays text.
    Looked(u64, Result<Vec<PathBuf>, Stays>),
    /// One of the files with this number is being read now.
    Reads(u64),
    /// Of these files, the one of the row with the second number is with a tool
    /// server now, on this machine if it is another one.
    Converts(u64, u64, Option<String>),
    /// The file of the row with this number, or why there is none.
    Read(u64, Box<Result<Found, String>>),
}

/// What a part of a reply leads to.
enum Next {
    /// More of the reply.
    Arrives,
    /// The model wants to use tools.
    Tools,
    Ended,
    /// The server is away for this reason, and is asked again after a pause.
    Waits(String, Duration),
}

pub struct Dialog {
    title: String,
    /// None while it is being read.
    start: Option<Result<Start, String>>,
    /// What the settings are to be read for. None for a new dialog.
    want: Option<Want>,
    /// None if they are not known.
    details: Option<Details>,
    /// Why not, if the server was asked.
    no_details: Option<String>,
    /// How much credit is left, safe to show. None if it is not known.
    pub(super) balance: Option<String>,
    /// Counts the requests for it, as answers can be late.
    pub(super) balances: u64,
    /// Counts the questions about servers and models, as answers can be late.
    question: u64,
    /// The model was changed, and may not have the same levels of thinking.
    new_model: bool,
    /// The server refused the key, so it is read again for the next request.
    wrong_key: bool,
    exchanges: Vec<Exchange>,
    /// Goes with the next message.
    attached: Vec<Pending>,
    /// Its messages could not be written to a file.
    not_kept: bool,
    /// The most that all images may have together, in bytes of base64. The same
    /// for all dialogs.
    most_images: usize,
    running: Option<Running>,
    /// The same for all dialogs.
    approval: Approval,
    /// Long results of tool servers.
    kept: Kept,
    /// What tool servers keep for it.
    contexts: Contexts,
    /// Where the user lets the model run programs.
    agreed: Agreed,
    /// Counts the requests and the runs of tools, as their ends can be late.
    runs: u64,
    /// Raised by every change to what is shown.
    version: u64,
    worker: Sender<DialogRequest>,
    /// The version, width, tab width and colours last asked for.
    asked: Option<(u64, u16, usize, Theme)>,
    pub page: Page,
    /// Keeps the end in sight while a reply grows.
    at_end: bool,
    /// The rows that the user has opened, or closed if they begin open. They
    /// are counted from the top, and new ones only come at the end.
    unfolded: BTreeSet<usize>,
    /// The version that changed that, until its rows are here. The end may be
    /// in sight then.
    folding: Option<u64>,
}

impl Dialog {
    /// The name of the tab, safe to show.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// One row above the messages, safe to show. `workspace` is the open one.
    pub fn header(&self, workspace: Option<&Path>) -> String {
        let start = match &self.start {
            None => return " reading llm.toml".into(),
            Some(Err(error)) => return format!(" {}", printable(error)),
            Some(Ok(start)) => start,
        };
        let remote = match self.remote() {
            Some(true) => "remote",
            Some(false) => "",
            None => "remote?",
        };
        // Together they say what may leave the machine.
        let tools = self.tools_shown(workspace);
        let marks = [remote, &tools].into_iter().filter(|mark| !mark.is_empty());
        let marks = marks.collect::<Vec<_>>().join(", ");
        let marks = if marks.is_empty() {
            marks
        } else {
            format!(" ({marks})")
        };
        // What matters most comes first, as a narrow window cuts off the end.
        let kept = if self.not_kept { "  [not kept]" } else { "" };
        let server = start.server.short();
        let used = self.usage().zip(self.context());
        let used = used.and_then(|(usage, size)| share(tools::used(usage), size));
        let used = used.map_or(String::new(), |used| format!(" {used}"));
        let mut header = format!(" {server}{used}{marks}{kept}");
        if let Some(running) = &self.running {
            let seconds = match running.pause() {
                // It ends at 0:00.
                Some(rest) => rest.as_secs_f64().ceil() as u64,
                None => running.since.elapsed().as_secs(),
            };
            let (minutes, seconds) = (seconds / 60, seconds % 60);
            header += &format!("  {} {minutes}:{seconds:02}", running.what);
            // The clock begins again with each request, so only this says how
            // long a question has been going on.
            let last = self.exchanges.last();
            let done = last.map_or(0, |e| stopped_after(e).unwrap_or(e.steps.len()));
            if done > 0 {
                header += &match running.round.limit.most {
                    Some(most) => format!("  {done} of {}", count(most, "step", "steps")),
                    None => format!("  {}", count(done, "step", "steps")),
                };
            }
        } else if let Some(usage) = self.usage() {
            header += &match self.context() {
                Some(size) => format!("  {} of {}", tokens(tools::used(usage)), tokens(size)),
                None => format!("  {} tokens", tokens(tools::used(usage))),
            };
            if self.is_nearly_full() {
                header += " (nearly full)";
            }
        }
        if let Some(balance) = &self.balance {
            header += &format!("  {balance}");
        }
        if start.model.is_empty() {
            return header + "  no model: use Change LLM Model";
        }
        let think = printable(start.think.as_deref().unwrap_or("default"));
        header + &format!("  {}  think: {think}", printable(&start.model))
    }

    /// None if it is not known.
    fn remote(&self) -> Option<bool> {
        if let Some(Ok(start)) = &self.start
            && start.server.is_remote()
        {
            return Some(true);
        }
        self.details.as_ref()?.remote
    }

    fn context(&self) -> Option<u64> {
        self.details.as_ref()?.context
    }

    fn is_nearly_full(&self) -> bool {
        let sizes = self.usage().zip(self.context());
        sizes.is_some_and(|(usage, size)| tools::used(usage) >= tools::room(size))
    }

    /// When the time in the header changes.
    pub fn due(&self) -> Option<Instant> {
        let running = self.running.as_ref()?;
        let to_next = match running.pause() {
            Some(rest) => Duration::from_nanos((rest.subsec_nanos() + 1).into()),
            None => {
                Duration::from_secs(1)
                    - Duration::from_nanos(running.since.elapsed().subsec_nanos().into())
            }
        };
        Some(Instant::now() + to_next)
    }

    /// The header, the messages, the line below them, the rows of what is
    /// attached and the message box. The messages make room for those rows.
    pub fn places(area: Rect, needed: usize, attached: usize) -> [Rect; 5] {
        let most = (area.height / 3).max(BOX);
        let text = (needed as u16).clamp(BOX, most).min(area.height);
        let above = area.height - text;
        let header = above.min(1);
        let line = (above - header).min(1);
        let rows = match area.height {
            0..ROOM_FOR_ROWS => 0,
            // One more says how many are not shown.
            _ => attached.min(ROWS + 1) as u16,
        };
        let mut y = area.y;
        [header, above - header - line - rows, line, rows, text].map(|height| {
            let place = Rect { y, height, ..area };
            y += height;
            place
        })
    }

    pub fn most_rows(area: Rect) -> usize {
        (area.height / 3).max(BOX).into()
    }

    /// Moves to the end if the end was in sight.
    pub fn follow(&mut self) {
        // What is being selected stays where it is.
        let selects = self.page.selection().is_some();
        if self.at_end && !selects {
            self.page.top = usize::MAX;
        }
        self.page.keep_inside();
        if self.folding.is_some_and(|v| v <= self.page.sheet.version) {
            self.folding = None;
            if self.page.is_at_end() {
                self.scrolled();
            }
        }
    }

    /// Shows or hides what belongs to a row.
    pub fn fold(&mut self, number: usize) {
        if !self.unfolded.remove(&number) {
            self.unfolded.insert(number);
        }
        self.version += 1;
        self.folding = Some(self.version);
        if self.rows().get(number) == Some(&true) {
            self.page.held = Some(number);
        } else if self.page.held == Some(number) {
            self.page.held = None;
        }
        self.scrolled();
    }

    /// Whether each of the rows that fold is open.
    fn rows(&self) -> Vec<bool> {
        let parts = self.parts().into_iter();
        let rows = parts.filter(|p| matches!(p.show, Show::Fold(_) | Show::ThinkingFold(_)));
        rows.map(|part| part.text.starts_with(OPEN)).collect()
    }

    /// The rows at the end are gone. Others will get their numbers.
    fn forget_rows(&mut self) {
        let rows = self.rows().len();
        self.unfolded.retain(|row| *row < rows);
        self.page.held = self.page.held.filter(|row| *row < rows);
    }

    /// Whether the model is thinking, as far as is known.
    fn is_thinking(&self) -> bool {
        let last = self.exchanges.last();
        last.is_some_and(|e| e.end.is_none() && e.reply.is_empty() && !e.thinking.is_empty())
    }

    /// The user may have scrolled, opened a row or gone to the end.
    pub fn scrolled(&mut self) {
        let follows = self.page.is_at_end() && self.page.held.is_none();
        if follows == self.at_end {
            return;
        }
        self.at_end = follows;
        if !self.is_thinking() {
            return;
        }
        // The text of this row is only there if it is open or passes by.
        self.version += 1;
        if !follows {
            let row = self.rows().len() - 1;
            self.unfolded.insert(row);
            self.page.held.get_or_insert(row);
        }
    }

    /// What is sent: what has a reply or steps that count, and then the new
    /// question. Earlier steps go with it if the model may use tools.
    fn messages(&self) -> Vec<Message> {
        let Some((question, before)) = self.exchanges.split_last() else {
            return Vec::new();
        };
        let tools = question.tools != Tools::Off;
        // All of them or none, as it was decided for this question.
        let images = question.takes_images == Some(true);
        let user = |exchange: &Exchange| Message::User {
            text: exchange.sent_with_note(tools, images),
            images: match images {
                true => exchange.images().map(sent_image).collect(),
                false => Vec::new(),
            },
        };
        let mut messages = Vec::new();
        for exchange in before {
            if !exchange.counts(tools) {
                continue;
            }
            messages.push(user(exchange));
            if tools {
                let steps = exchange.steps.iter().filter(|step| step.sent);
                messages.extend(steps.flat_map(step_messages));
            }
            if !exchange.is_replied() {
                continue;
            }
            messages.push(Message::Model {
                text: exchange.reply.clone(),
                thinking: exchange.thinking.clone(),
                calls: Vec::new(),
            });
        }
        messages.push(user(question));
        messages.extend(question.steps.iter().flat_map(step_messages));
        messages
    }

    /// The system prompt that was sent last, and the model that got it.
    fn system_sent(&self) -> Option<(&str, &str)> {
        let mut told = self.exchanges.iter().rev().filter(|e| !e.system.is_empty());
        told.next().map(|e| (e.system.as_str(), e.model.as_str()))
    }

    /// The system prompt for the next question. It stays as it was, except for
    /// the name of the model.
    fn system(&self, start: &Start, workspace: Option<&Path>) -> String {
        match self.system_sent() {
            Some((sent, model)) => system::renamed(sent, model, &start.model),
            None => system::prompt(&start.model, &start.instructions.text(workspace)),
        }
    }

    fn parts(&self) -> Vec<Part> {
        let dim = |text: &str| vec![part(Show::Dim, text)];
        let mut parts = Vec::new();
        let mut rows = 0;
        // `opened` rows are open until the user folds them.
        // What is inside is worked out only for them, as there can be many.
        type Inside<'a> = &'a dyn Fn() -> Vec<Part>;
        type Row = fn(usize) -> Show;
        let mut fold = |parts: &mut Vec<Part>, show: Row, row: String, opened, inside: Inside| {
            let open = self.unfolded.contains(&rows) != opened;
            let mark = if open { OPEN } else { '▸' };
            parts.push(part(show(rows), &format!("{mark} {row}")));
            if open {
                parts.extend(inside());
            }
            rows += 1;
            open
        };

        let newest = self.exchanges.len().saturating_sub(1);
        for (i, exchange) in self.exchanges.iter().enumerate() {
            parts.push(part(Show::Name, "You"));
            if let Some(note) = &exchange.note {
                fold(&mut parts, Show::Fold, told(note), false, &|| dim(note));
            }
            parts.push(part(Show::Plain, &exchange.question));
            for (attachment, number) in exchange.numbered(exchange.takes_images == Some(true)) {
                let row = format!("attached: {}", label(attachment));
                let sent = || attachment.sent(number);
                let inside = || match &attachment.content {
                    Content::Text(text) => dim(text),
                    Content::Image(image) => dim(&format!("{}\n{}", words::image(image), sent())),
                    Content::Nothing => dim(&sent()),
                };
                fold(&mut parts, Show::Fold, row, false, &inside);
            }
            if exchange.takes_images == Some(false) {
                let mut before = self.exchanges[..i].iter().rev();
                if before.find_map(|e| e.takes_images) == Some(true) {
                    parts.extend(dim(LEFT_OUT));
                }
            }
            parts.push(part(Show::Name, &exchange.model));
            for step in &exchange.steps {
                if !step.thinking.is_empty() {
                    let row = thought(&step.thinking);
                    let inside = || vec![part(Show::Thinking, &step.thinking)];
                    fold(&mut parts, Show::ThinkingFold, row, false, &inside);
                }
                parts.push(part(Show::Markdown, &step.text));
                for (i, (call, outcome)) in step.calls.iter().enumerate() {
                    let opened = is_open(outcome, step.sent);
                    let inside = || {
                        let mut inside = change(call, outcome, opened);
                        inside.extend(asked(call, outcome));
                        // Before it is made, that is not true yet.
                        if !opened {
                            inside.extend(dim(&notes::below(&outcome.result, step.note_at(i))));
                        }
                        inside
                    };
                    fold(&mut parts, Show::Fold, row(call, outcome), opened, &inside);
                }
            }
            let arriving = exchange.end.is_none();
            if !exchange.thinking.is_empty() {
                let row = thought(&exchange.thinking);
                let inside = || vec![part(Show::Thinking, &exchange.thinking)];
                let open = fold(&mut parts, Show::ThinkingFold, row, false, &inside);
                // It passes by while it grows, unless the user reads.
                if !open && i == newest && self.is_thinking() && self.at_end {
                    parts.extend(inside());
                }
            }
            parts.push(part(Show::Markdown, &exchange.reply));
            if arriving && self.is_at(About::Programs) {
                for call in self.calls_that_run() {
                    let name = printable(&call.name);
                    parts.push(part(
                        Show::Dim,
                        &format!("[wants to run a program: {name}]"),
                    ));
                    let arguments = tools::asked_outside(&call);
                    parts.extend(arguments.map(|text| part(Show::Plain, &text)));
                }
            }
            let limited = stopped_after(exchange).is_some();
            let end = match (&exchange.end, words::end(exchange)) {
                (None, _) => match self.running.as_ref().and_then(|r| r.waits_because()) {
                    Some((why, tries)) => {
                        let tries = count(tries, "try", "tries");
                        let why = printable(why);
                        let kept = match exchange.completed() {
                            0 => tries,
                            done => format!("{tries}, {}", words::kept(done)),
                        };
                        format!("[{why}. {kept}. Enter in the empty box tries now, Esc stops]")
                    }
                    None => continue,
                },
                (_, None) => String::new(),
                (Some(End::Whole), Some(end)) if limited && i == newest => {
                    format!("[{end}. Enter goes on, or write what to do next]")
                }
                (Some(End::Whole | End::CutOff), Some(end)) => format!("[{end}]"),
                (Some(End::Stopped | End::Failed(_)), Some(why)) => {
                    self.ended(exchange, &why, i == newest)
                }
            };
            if !end.is_empty() {
                parts.push(part(Show::Dim, &end));
            }
            if !exchange.steps.is_empty() {
                // The header only has the last one.
                parts.push(part(Show::Dim, &total(exchange)));
            }
        }
        parts
    }

    /// What the end of a question without a reply means for what is sent next.
    fn ended(&self, exchange: &Exchange, why: &str, newest: bool) -> String {
        if !exchange.is_held() {
            return format!("[{why}: not part of what is sent next]");
        }
        let then = if !self.wants_tools() {
            ", but not sent while tools are off"
        } else if newest {
            ". Enter goes on, or write what to do instead"
        } else {
            ""
        };
        format!("[{why}. {}{then}]", words::kept(exchange.completed()))
    }

    /// Whether the next question can have tools, as far as is known.
    fn wants_tools(&self) -> bool {
        self.is_able() && self.wanted() != Tools::Off
    }

    /// Whether the model can go on without a new message from the user.
    fn can_go_on(&self) -> bool {
        let last = self.exchanges.last();
        last.is_some_and(|e| e.is_held() || (e.is_replied() && stopped_after(e).is_some()))
    }

    /// What yoke has to say before the next question.
    fn note(&self) -> Option<String> {
        let mut before = self.exchanges.iter().rev();
        before.find(|e| e.counts(true)).and_then(notes::after)
    }

    pub fn exchanges(&self) -> &[Exchange] {
        &self.exchanges
    }

    pub fn is_empty(&self) -> bool {
        self.exchanges.is_empty()
    }

    /// Takes in an event. `pause` is the first one before asking again.
    fn reply(&mut self, event: Event, pause: Duration) -> Next {
        self.version += 1;
        let (Some(exchange), Some(running)) = (self.exchanges.last_mut(), &mut self.running) else {
            return Next::Arrives;
        };
        let doing = match event {
            Event::Waiting(phase) => llm::phase_text(phase),
            Event::Thinking(text) => {
                exchange.thinking += &text;
                "thinking"
            }
            Event::Text(text) => {
                exchange.reply += &text;
                "replying"
            }
            Event::Call(call) => {
                running.calls.push(call);
                return Next::Arrives;
            }
            Event::Done(usage, ending) => {
                running.tries = Tries::default();
                let offered = exchange.tools != Tools::Off;
                if ending == Ending::Calls && offered && !running.round.last {
                    running.round.usage = usage;
                    return Next::Tools;
                }
                exchange.usage = Some(usage);
                self.end(match ending {
                    Ending::Calls if !offered => End::Failed("the model asked for a tool".into()),
                    Ending::Whole | Ending::Calls => End::Whole,
                    Ending::CutOff => End::CutOff,
                });
                return Next::Ended;
            }
            Event::Stopped => {
                self.end(End::Stopped);
                return Next::Ended;
            }
            Event::Failed(failure) => {
                if running.stopping {
                    self.end(End::Stopped);
                    return Next::Ended;
                }
                match running.tries.after(&failure, pause) {
                    Ok(pause) => return Next::Waits(failure.why, pause),
                    Err(mut why) => {
                        self.wrong_key = failure.again == Again::WithAnotherKey;
                        // It may have closed the connection without a word.
                        if exchange.takes_images == Some(true)
                            && matches!(failure.again, Again::Later(_))
                            && exchange.reply.is_empty()
                            && exchange.thinking.is_empty()
                        {
                            why += TOO_LARGE;
                        }
                        self.end(End::Failed(why));
                        return Next::Ended;
                    }
                }
            }
        };
        running.is_now(doing);
        Next::Arrives
    }

    fn end(&mut self, end: End) {
        self.running = None;
        if let Some(exchange) = self.exchanges.last_mut() {
            exchange.end = Some(end);
        }
    }

    /// What the last request that was answered has used. None if the server did
    /// not say, as an older number would be too low.
    fn usage(&self) -> Option<Usage> {
        let last = |e: &Exchange| {
            let usage = e.usage.or(e.steps.last().map(|step| step.usage));
            // Every request has something to read.
            let known = usage.filter(|usage| usage.read > 0);
            (usage.is_some() || e.is_replied()).then_some(known)
        };
        self.exchanges.iter().rev().find_map(last)?
    }
}

fn sent_image(image: &dialogs::Image) -> Image {
    Image {
        mime: image.format.mime(),
        base64: Arc::clone(&image.base64),
    }
}

fn step_messages(step: &Step) -> impl Iterator<Item = Message> {
    let calls = step.calls.iter().map(|(call, _)| call.clone());
    let model = Message::Model {
        text: step.text.clone(),
        thinking: step.thinking.clone(),
        calls: calls.collect(),
    };
    let results = step.calls.iter().enumerate();
    let results = results.map(|(i, (call, outcome))| outcome.message(call, step.note_at(i)));
    [model].into_iter().chain(results)
}

fn part(show: Show, text: &str) -> Part {
    Part {
        show,
        text: text.into(),
    }
}

/// What a model changes or wanted to change, safe to show. Empty for anything
/// else.
fn change(call: &Call, outcome: &Outcome, waits: bool) -> Vec<Part> {
    if let Some(change) = &outcome.change {
        let mut place = vec![if waits && change.seen == Seen::New {
            // There is nothing to open yet.
            part(Show::Plain, &format!("{} (new)", change.name))
        } else {
            match change.kind {
                // It is there no more.
                tools::Kind::Delete if !waits => part(Show::Plain, &change.name),
                tools::Kind::Move if !waits => {
                    part(Show::File, &format!("{}:1", change.destination()))
                }
                _ => part(Show::File, &format!("{}:{}", change.name, change.line)),
            }
        }];
        match change.kind {
            tools::Kind::Move if waits => {
                place.push(part(Show::Plain, &format!("to {}", change.destination())));
            }
            tools::Kind::Move => place.push(part(Show::Dim, &format!("from {}", change.name))),
            _ => {}
        }
        if let Some(folder) = &change.folder {
            place.push(part(Show::Dim, &format!("with the new folder {folder}")));
        }
        let lines = change.shown.iter().map(|line| {
            let show = match line.as_bytes().first() {
                Some(b'-') => Show::Removed,
                Some(b'+') => Show::Added,
                _ => Show::Plain,
            };
            part(show, line)
        });
        return place.into_iter().chain(lines).collect();
    }
    let asked = Some(call).filter(|call| tools::is_edit(call));
    let (old, new) = asked.and_then(tools::asked).unwrap_or_default();
    let line = |show, mark| move |line: &String| part(show, &marked(mark, line));
    let old = old.iter().map(line(Show::Removed, '-'));
    old.chain(new.iter().map(line(Show::Added, '+'))).collect()
}

/// What a model asks or asked a third party or a tool server. Empty for
/// anything else.
fn asked(call: &Call, outcome: &Outcome) -> Vec<Part> {
    let asks = outcome.asks.as_ref().map(|asks| asks.text.clone());
    let question = asks.or_else(|| tools::asked_outside(call));
    let Some(question) = question else {
        return Vec::new();
    };
    let look = like_a_key(&question).map(|look| part(Show::Dim, &look));
    [part(Show::Plain, &question)]
        .into_iter()
        .chain(look)
        .collect()
}

/// For a dialog that goes on. What servers kept for it is gone, and the model
/// has to hear that.
fn contexts_after(exchanges: &[Exchange]) -> Contexts {
    let contexts = Contexts::default();
    for exchange in exchanges {
        let calls = exchange.steps.iter().flat_map(|step| &step.calls);
        let used = calls.filter_map(|(call, _)| exchange.served.tool(&call.name));
        for server in used.filter_map(|tool| tool.keeps().map(str::to_owned)) {
            contexts.lose(&server);
        }
    }
    contexts
}

fn title(question: &str) -> String {
    format!("dialog: {}", first_words(question, TITLE))
}

fn dialogs(number: usize) -> String {
    count(number, "dialog", "dialogs")
}

impl App {
    pub(super) fn new_dialog(&mut self) {
        self.last_id += 1;
        self.add_dialog(self.last_id, Vec::new());
    }

    fn add_dialog(&mut self, id: Id, exchanges: Vec<Exchange>) {
        let mut document = Document::new(id, Rope::new(), self.settings.indent);
        // The numbers are for texts without a title.
        document.number = 0;
        document.view = View::message();
        let sender = self.sender.clone();
        let worker = start_dialog(move |sheet| {
            let _ = sender.send(AppMessage::Dialog(id, Update::Sheet(sheet)));
        });
        let contexts = contexts_after(&exchanges);
        document.dialog = Some(Box::new(Dialog {
            title: exchanges
                .first()
                .map_or("dialog".into(), |first| title(&first.question)),
            start: None,
            // One held on the user's own server must not go on elsewhere by itself.
            want: exchanges.last().map(|e| {
                // What yolo mode allowed says nothing about what the user set.
                let set = exchanges.iter().rev().find(|e| !e.yolo);
                let wanted = Wanted {
                    model: e.model.clone(),
                    think: e.think.clone(),
                    // The user agreed to more in another session, and perhaps
                    // for another workspace.
                    tools: set.map(|e| match e.tools {
                        Tools::On => Tools::Ask,
                        tools => tools,
                    }),
                    edits: set.map(|e| e.edits),
                };
                (e.kind, Some(wanted))
            }),
            details: None,
            no_details: None,
            balance: None,
            balances: 0,
            question: 0,
            new_model: false,
            wrong_key: false,
            exchanges,
            attached: Vec::new(),
            not_kept: self.dialogs.is_none(),
            most_images: self.most_images,
            running: None,
            approval: self.approval,
            kept: Kept::default(),
            contexts,
            agreed: Agreed::default(),
            runs: 0,
            version: 0,
            worker,
            asked: None,
            page: Page::default(),
            at_end: true,
            unfolded: BTreeSet::new(),
            folding: None,
        }));
        self.add(document);
        self.focus = Focus::Editor;
        self.read_llm_settings(id);
    }

    /// Reading files and asking the server can both be slow.
    fn read_llm_settings(&mut self, id: Id) {
        let folder = self.files.folder.clone();
        let Some((want, number)) = self.new_question(id, |dialog| {
            dialog.start = None;
            dialog.details = None;
            dialog.no_details = None;
            dialog.balance = None;
            dialog.balances += 1;
            dialog.want.clone()
        }) else {
            return;
        };
        self.in_background(id, move |send| {
            let start = folder.ok_or("there is no home folder for llm.toml".to_owned());
            let start = start.and_then(|folder| llm::start(&folder, want));
            send(Update::Ready(number, Box::new(start.clone())));
            let start = start.ok().filter(|start| !start.model.is_empty());
            if let Some(start) = start {
                send(described(&start, number));
            }
        });
    }

    /// Makes the answers to earlier questions count no more.
    fn new_question<T>(&mut self, id: Id, set: impl FnOnce(&mut Dialog) -> T) -> Option<(T, u64)> {
        let dialog = self.dialog(id)?;
        dialog.question += 1;
        Some((set(dialog), dialog.question))
    }

    /// Does something slow for a dialog on another thread, which sends updates.
    fn in_background(&self, id: Id, work: impl FnOnce(&dyn Fn(Update)) + Send + 'static) {
        let sender = self.sender.clone();
        thread::spawn(move || {
            work(&|update| {
                let _ = sender.send(AppMessage::Dialog(id, update));
            });
        });
    }

    // ---- the server and the model ----

    /// What the dialog in front starts with, or says why there is nothing.
    fn llm_start(&mut self) -> Option<Start> {
        let start = self.document().dialog.as_ref().map(|d| d.start.clone());
        match start {
            Some(Some(Ok(start))) => return Some(start),
            Some(Some(Err(why))) => self.notice = printable(&why),
            Some(None) => self.notice = "still reading llm.toml".into(),
            None => self.notice = ONLY_IN_DIALOG.into(),
        }
        None
    }

    /// The dialog in front. If there is none, says so.
    pub(super) fn need_dialog(&mut self) -> Option<&mut Dialog> {
        if self.document().dialog.is_none() {
            self.notice = ONLY_IN_DIALOG.into();
        }
        self.document().dialog.as_deref_mut()
    }

    /// The same for one that has messages.
    pub(super) fn need_messages(&mut self) -> Option<&mut Dialog> {
        if self.need_dialog()?.is_empty() {
            self.notice = "there is nothing in this dialog yet".into();
            return None;
        }
        self.need_dialog()
    }

    pub(super) fn change_server(&mut self) {
        let Some(dialog) = self.need_dialog() else {
            return;
        };
        let begun = !dialog.exchanges.is_empty();
        let item = |name: &str, kind, note: &str| Item {
            title: name.into(),
            note: note.into(),
            action: Action::LlmServer(kind),
        };
        let note = if begun {
            "remote: all of this dialog goes there with the next message"
        } else {
            "remote"
        };
        let items = vec![
            item("DeepSeek", Kind::DeepSeek, note),
            item("Ollama", Kind::Ollama, "at the address in llm.toml"),
        ];
        self.prompt = Some(Prompt::List(List::new("Server", items)));
    }

    pub(super) fn use_server(&mut self, kind: Kind) {
        let id = self.document().id;
        if let Some(dialog) = &mut self.document().dialog {
            dialog.want = Some((kind, None));
            self.read_llm_settings(id);
        }
    }

    pub(super) fn change_model(&mut self) {
        let Some(start) = self.llm_start() else {
            return;
        };
        let id = self.document().id;
        let number = self.document().dialog.as_ref().map_or(0, |d| d.question);
        self.wait = Some(Wait::Models);
        self.in_background(id, move |send| {
            send(Update::Models(number, models(&start.server)));
        });
    }

    fn list_models(&mut self, models: Vec<Model>) {
        let Some(start) = self.llm_start() else {
            return;
        };
        if models.is_empty() {
            self.notice = "the server has no models".into();
            return;
        }
        let item = |model: Model| Item {
            title: printable(&model.name),
            note: match (model.name == start.model, model.remote) {
                (true, true) => "in use, remote",
                (true, false) => "in use",
                (false, true) => "remote",
                (false, false) => "",
            }
            .into(),
            action: Action::LlmModel(model.name),
        };
        let items = models.into_iter().map(item).collect();
        self.prompt = Some(Prompt::List(List::new("Model", items)));
    }

    pub(super) fn use_model(&mut self, model: String) {
        let id = self.document().id;
        let asked = self.new_question(id, |dialog| {
            let Some(Ok(start)) = &mut dialog.start else {
                return None;
            };
            start.model = model;
            dialog.details = None;
            dialog.no_details = None;
            dialog.new_model = true;
            Some(start.clone())
        });
        if let Some((Some(start), number)) = asked {
            self.in_background(id, move |send| send(described(&start, number)));
        }
    }

    pub(super) fn change_thinking(&mut self) {
        let Some(start) = self.llm_start() else {
            return;
        };
        let dialog = self.document().dialog.as_ref();
        let Some(details) = dialog.and_then(|dialog| dialog.details.clone()) else {
            self.notice = "the server has not described this model".into();
            return;
        };
        if details.think.is_empty() {
            self.notice = "this model has no choice of thinking".into();
            return;
        }
        let levels = details.think.into_iter().map(Some);
        let item = |level: Option<String>| Item {
            title: level.as_deref().map_or("default".into(), printable),
            note: if level == start.think { "in use" } else { "" }.into(),
            action: Action::LlmThinking(level),
        };
        let items = [None].into_iter().chain(levels).map(item).collect();
        self.prompt = Some(Prompt::List(List::new("Thinking", items)));
    }

    pub(super) fn use_thinking(&mut self, think: Option<String>) {
        if let Some(dialog) = &mut self.document().dialog
            && let Some(Ok(start)) = &mut dialog.start
        {
            start.think = think;
        }
    }

    /// Dialogs that have not begun, or cannot go on, use the new settings.
    pub(super) fn llm_settings_saved(&mut self, common: Common) {
        self.common_is_set(common);
        let waiting = self.documents.iter().filter(|document| {
            let dialog = document.dialog.as_ref();
            dialog.is_some_and(|d| d.exchanges.is_empty() || matches!(d.start, Some(Err(_))))
        });
        let ids: Vec<_> = waiting.map(|document| document.id).collect();
        for id in ids {
            self.read_llm_settings(id);
        }
    }

    pub(super) fn dialog_update(&mut self, id: Id, update: Update) {
        let pause = self.pause;
        let Some(index) = self.index(id) else { return };
        let document = &mut self.documents[index];
        let Some(dialog) = &mut document.dialog else {
            return;
        };
        match update {
            Update::Ready(number, _)
            | Update::Details(number, _)
            | Update::NoDetails(number, _)
            | Update::Models(number, _)
                if number != dialog.question => {}
            Update::Balance(number, _) if number != dialog.balances => {}
            Update::Balance(_, balance) => dialog.balance = balance,
            Update::Ready(_, start) => {
                let common = (*start).as_ref().ok().map(|start| start.common);
                dialog.start = Some(*start);
                // What is said about steps depends on it.
                dialog.version += 1;
                if let Some(common) = common {
                    self.common_is_set(common);
                    self.ask_for_balance(id);
                }
            }
            Update::Details(_, details) => {
                if let Some(Ok(start)) = &mut dialog.start
                    && dialog.new_model
                    && let Some(think) = &start.think
                    && !details.think.contains(think)
                {
                    start.think = None;
                }
                dialog.new_model = false;
                if let Some(running) = &mut dialog.running {
                    running.now_known(&details, &dialog.start);
                }
                dialog.details = Some(details);
                dialog.no_details = None;
                dialog.version += 1;
            }
            Update::NoDetails(_, why) => {
                // What is known already still holds.
                if dialog.details.is_none() {
                    dialog.no_details = Some(why);
                }
            }
            Update::Models(_, models) => {
                if index == self.current && matches!(self.wait, Some(Wait::Models)) {
                    self.wait = None;
                    match models {
                        Ok(models) => self.list_models(models),
                        Err(why) => self.notice = printable(&why),
                    }
                }
            }
            Update::Sheet(sheet) => {
                dialog.page.show(sheet, true);
                dialog.follow();
            }
            Update::Looked(number, files) => self.looked(number, files),
            Update::Reads(files) => dialog.reads(files),
            Update::Converts(files, number, machine) => dialog.converts(files, number, machine),
            Update::Read(number, found) => self.file_read(number, *found),
            Update::Notice(notice) => {
                if index == self.current {
                    self.notice = notice.into();
                }
            }
            Update::Reply(number, _)
            | Update::Results(number, _)
            | Update::Loaded(number, _)
            | Update::Answered(number, ..)
            | Update::WorkedOut(number, _)
            | Update::Again(number)
            | Update::Server(number, _)
            | Update::Decided(number, _)
            | Update::Places(number, _)
            | Update::Servers(number, _)
                if dialog.is_late(number) => {}
            Update::Reply(_, event) => {
                let whole = matches!(event, Event::Done(..));
                let next = dialog.reply(event, pause);
                if whole && dialog.context().is_none() {
                    self.ask_for_details(id);
                }
                match next {
                    Next::Arrives => {}
                    Next::Tools => self.run_tools(id),
                    Next::Ended => self.exchange_ended(id),
                    Next::Waits(why, pause) => self.wait_for_server(id, why, pause),
                }
            }
            Update::Again(_) => self.ask_again(id),
            Update::Server(_, server) => {
                dialog.use_server(server);
                self.find_servers(id);
            }
            Update::Results(_, outcomes) => self.tools_ran(id, outcomes),
            Update::Answered(_, place, outcome) => self.answered(id, place, *outcome),
            Update::Loaded(_, files) => self.make_changes(id, files),
            Update::WorkedOut(_, outcomes) => self.worked_out_again(id, outcomes),
            Update::Decided(_, verdict) => self.decided(id, verdict),
            Update::Places(_, places) => self.places_found(id, places),
            Update::Agreed(places) => self.agreed_to_programs(id, places),
            Update::Servers(_, found) => self.servers_found(id, found),
        }
    }

    fn exchange_ended(&mut self, id: Id) {
        let Some(index) = self.index(id) else { return };
        let document = &mut self.documents[index];
        let Some(dialog) = &mut document.dialog else {
            return;
        };
        let full = dialog.is_nearly_full();
        let Some(last) = dialog.exchanges.last() else {
            return;
        };
        let line = last.reply_line();
        let done = last.is_replied() || last.is_held();
        if !done && document.buffer.rope().len_chars() == 0 {
            // To change it, or to try again.
            let question = last.question.clone();
            if dialog.attached.is_empty() {
                let again = last.attached.iter().cloned().map(|attachment| {
                    self.last_id += 1;
                    Pending::again(self.last_id, attachment)
                });
                dialog.attached = again.collect();
            }
            document.start_again(&question);
        }
        self.add_to_file(id, line);
        if full && index == self.current {
            self.notice = "the context is nearly full: a new dialog may be needed".into();
        }
        self.ask_for_balance(id);
    }

    pub(super) fn send_message(&mut self) {
        let limit = self.limit;
        let workspace = self.root();
        let document = self.document();
        let id = document.id;
        let Some(dialog) = &mut document.dialog else {
            self.notice = ONLY_IN_DIALOG.into();
            return;
        };
        if dialog.is_waiting() {
            // The message stays until the reply is here.
            self.ask_about_tools(true);
            return;
        }
        let mut question = document.buffer.rope().to_string();
        let goes_on = question.trim().is_empty();
        if dialog.is_paused() {
            if goes_on {
                self.ask_again(id);
            } else {
                self.notice = "still waiting for the server: Esc stops it".into();
            }
            return;
        }
        if let Some(name) = dialog.is_reading() {
            self.notice = format!("still reading {name}");
            return;
        }
        if goes_on && !dialog.attached.is_empty() {
            self.notice = "write a message to go with what is attached".into();
            return;
        }
        if goes_on && !dialog.can_go_on() {
            return;
        }
        if dialog.running.is_some() {
            self.notice = STILL_ARRIVING.into();
            return;
        }
        let start = match &dialog.start {
            Some(Ok(start)) if start.model.is_empty() => {
                self.change_model();
                return;
            }
            Some(Ok(start)) => start.clone(),
            None => {
                self.notice = "not sent: still reading llm.toml".into();
                return;
            }
            Some(Err(_)) => {
                // The user may have corrected it.
                self.notice = "not sent: reading llm.toml again".into();
                self.read_llm_settings(id);
                return;
            }
        };
        let boxes = dialog.boxes(workspace.as_deref());
        let tools = dialog.tools(&boxes);
        let running = Running::new(start.clone(), dialog.context(), dialog.approval, limit);
        if goes_on {
            if tools == Tools::Off {
                self.notice = "turn on tools to go on: the work so far is made of them".into();
                return;
            }
            if dialog.is_same_round(&start, &boxes) {
                dialog.resume(running);
                document.start_again("");
                self.focus = Focus::Editor;
                self.begin(id);
                return;
            }
            question = notes::GO_ON.into();
        }
        let takes_images = match dialog.has_images().then(|| dialog.takes_images()) {
            Some(None) => {
                self.ask_about_images(id);
                return;
            }
            known => known.flatten(),
        };
        let same = dialog.exchanges.last().map(|e| &e.model) == Some(&start.model);
        let system = if same {
            String::new()
        } else {
            dialog.system(&start, workspace.as_deref())
        };
        let begins = !dialog.exchanges.iter().any(|e| e.tools != Tools::Off);
        if dialog.exchanges.is_empty() {
            dialog.title = title(&question);
        }
        let attached = std::mem::take(&mut dialog.attached).into_iter();
        let exchange = Exchange {
            question,
            asked: Some(now()),
            attached: attached.filter_map(Pending::attachment).collect(),
            kind: start.server.kind(),
            model: start.model.clone(),
            think: start.think.clone(),
            tools,
            edits: start.edits || dialog.is_yolo(),
            yolo: dialog.is_yolo(),
            takes_images,
            note: dialog.note().filter(|_| tools != Tools::Off),
            boxes,
            served: dialog.served(),
            system,
            steps: Vec::new(),
            thinking: String::new(),
            reply: String::new(),
            usage: None,
            end: None,
        };
        dialog.running = Some(running);
        let line = exchange.question_lines();
        dialog.exchanges.push(exchange);
        dialog.version += 1;
        // Also if the user had scrolled up.
        dialog.page.go_to_end();
        dialog.at_end = true;
        document.start_again("");
        self.focus = Focus::Editor;
        self.add_to_file(id, line);
        if begins && tools != Tools::Off {
            self.warn_without_git(id);
        }
        self.begin(id);
    }

    /// The question is ready. If the key was wrong, the user may have changed
    /// it meanwhile.
    fn begin(&mut self, id: Id) {
        let wrong = self.dialog(id).filter(|dialog| dialog.wrong_key);
        let kind = wrong.and_then(|dialog| Some(dialog.exchanges.last()?.kind));
        let folder = self.files.folder.clone();
        let (Some(kind), Some(folder)) = (kind, folder) else {
            self.find_servers(id);
            return;
        };
        let Some(number) = self.does(id, "reading the key") else {
            return;
        };
        self.in_background(id, move |send| {
            let start = llm::start(&folder, Some((kind, None)));
            send(Update::Server(number, start.ok().map(|start| start.server)));
        });
    }

    /// The server did not answer when the dialog was opened, or it only knows
    /// the size of the context now that the model is loaded. Without that size,
    /// nothing keeps the context from overflowing.
    fn ask_for_details(&mut self, id: Id) {
        let Some(dialog) = self.dialog(id) else {
            return;
        };
        let number = dialog.question;
        let known = dialog.running.as_mut();
        if known.is_some_and(|running| std::mem::replace(&mut running.asked_details, true)) {
            return;
        }
        let Some(Ok(start)) = dialog.start.clone() else {
            return;
        };
        self.in_background(id, move |send| send(described(&start, number)));
    }

    /// Says why a message with images is not sent yet. If the server did not
    /// describe the model, asks it again.
    fn ask_about_images(&mut self, id: Id) {
        let folder = self.files.folder.clone();
        let Some(dialog) = self.dialog(id) else {
            return;
        };
        let Some(Ok(mut start)) = dialog.start.clone() else {
            return;
        };
        let Some(why) = dialog.no_details.take() else {
            let model = printable(&start.model);
            self.notice = format!("not sent: still asking whether {model} takes images");
            return;
        };
        // The user may have changed the key meanwhile.
        dialog.wrong_key = true;
        let number = dialog.question;
        self.notice = format!("not sent: {}. Asking again", printable(&why));
        self.in_background(id, move |send| {
            let want = Some((start.server.kind(), None));
            if let Some(Ok(now)) = folder.map(|folder| llm::start(&folder, want)) {
                start.server = now.server;
            }
            send(described(&start, number));
        });
    }

    /// The last amount stays until the answer is here.
    fn ask_for_balance(&mut self, id: Id) {
        let Some(dialog) = self.dialog(id) else {
            return;
        };
        let Some(Ok(start)) = &dialog.start else {
            return;
        };
        let server = start.server.clone();
        dialog.balances += 1;
        let number = dialog.balances;
        self.in_background(id, move |send| {
            send(Update::Balance(number, balance(&server)));
        });
    }

    // ---- replies ----

    /// What the model is told before the dialog, or will be told.
    pub(super) fn system_prompt(&mut self) -> Option<String> {
        let start = self.llm_start()?;
        let workspace = self.root();
        let dialog = self.document().dialog.as_ref()?;
        Some(dialog.system(&start, workspace.as_deref()))
    }

    /// The last reply in the dialog in front, or says why there is none.
    pub(super) fn last_reply(&mut self) -> Option<String> {
        let dialog = self.need_dialog()?;
        let mut replies = dialog.exchanges.iter().rev().map(|e| &e.reply);
        let reply = replies.find(|reply| !reply.is_empty()).cloned();
        if reply.is_none() {
            self.notice = "there is no reply yet".into();
        }
        reply
    }

    // ---- files ----

    /// Returns false if there will be no answer.
    pub(super) fn keep_dialogs(&self, job: Job) -> bool {
        let dialogs = self.dialogs.as_ref();
        dialogs.is_some_and(|dialogs| dialogs.send(job).is_ok())
    }

    fn add_to_file(&self, id: Id, line: String) {
        let workspace = self.workspace_folder();
        self.keep_dialogs(Job::Add {
            id,
            workspace,
            line,
        });
    }

    /// The folder in the workspace tree, or else the one yoke started in.
    pub(super) fn workspace_folder(&self) -> PathBuf {
        let root = self.root();
        root.or_else(|| env::current_dir().ok()).unwrap_or_default()
    }

    /// Its tab is about to close. What has arrived of a reply is kept.
    pub(super) fn end_dialog(&mut self, index: usize) {
        let document = &mut self.documents[index];
        let id = document.id;
        let Some(dialog) = &mut document.dialog else {
            return;
        };
        // Before a call is stopped, as that also ends it.
        let servers = Servers {
            folder: self.files.servers.clone(),
            contexts: dialog.contexts.clone(),
            ..Servers::default()
        };
        self.ending.retain(|end| !end.is_finished());
        self.ending.extend(servers.end());
        if dialog.running.is_some() {
            let step = dialog.close_step();
            dialog.end(End::Stopped);
            let line = dialog.exchanges.last().map(Exchange::reply_line);
            for line in step.into_iter().chain(line) {
                self.add_to_file(id, line);
            }
        }
        self.keep_dialogs(Job::Close(id));
    }

    /// Asks for something that the user waits for.
    pub(super) fn ask_dialogs(&mut self, job: Job) {
        if self.keep_dialogs(job) {
            self.wait = Some(Wait::Dialogs);
        } else {
            self.notice = "there is no folder for dialogs".into();
        }
    }

    pub(super) fn open_dialog(&mut self, file: PathBuf) {
        self.last_id += 1;
        let id = self.last_id;
        self.ask_dialogs(Job::Open { id, file });
    }

    pub(super) fn dialogs_done(&mut self, done: Done) {
        let waited = matches!(self.wait, Some(Wait::Dialogs));
        if waited {
            self.wait = None;
        }
        match done {
            Done::NotKept(id, error) => {
                if waited {
                    self.wait = Some(Wait::Dialogs);
                }
                self.notice = format!("this dialog is not being kept: {error}");
                if let Some(dialog) = self.dialog(id) {
                    dialog.not_kept = true;
                }
            }
            // The user stopped waiting.
            Done::Opened(id, _) if !waited => {
                self.keep_dialogs(Job::Close(id));
            }
            Done::Opened(id, exchanges) => self.add_dialog(id, exchanges),
            Done::Cleared { deleted, left } => {
                self.notice = format!("{} deleted", dialogs(deleted));
                if left > 0 {
                    self.notice += &format!(", {left} left: open, or could not be deleted");
                }
            }
            _ if !waited => {}
            Done::AlreadyOpen(id) => {
                if let Some(index) = self.index(id) {
                    self.show(index);
                    self.focus = Focus::Editor;
                }
            }
            Done::NotOpened(why) => self.notice = why,
            Done::Listed(entries) => self.list_dialogs(entries),
            Done::Counted { files: 0, .. } => {
                self.notice = "there are no dialogs to delete, except open ones".into();
            }
            Done::Counted { files, bytes } => {
                let size = size(bytes);
                let which = "of all workspaces, for good";
                self.prompt = Some(Prompt::Choice {
                    question: format!("Delete {} ({size}) {which}?", dialogs(files)),
                    options: vec![('d', "Delete", Action::ClearDialogs)],
                });
            }
        }
    }

    fn list_dialogs(&mut self, mut entries: Vec<Entry>) {
        if entries.is_empty() {
            self.notice = "there are no dialogs yet".into();
            return;
        }
        let workspace = self.workspace_folder();
        // Otherwise they stay in order.
        entries.sort_by_key(|entry| entry.workspace != workspace);
        let item = |entry: Entry| Item {
            title: first_words(&entry.question, LISTED),
            note: if entry.workspace == workspace {
                age(entry.used)
            } else {
                format!("{}, {}", shown(&entry.workspace), age(entry.used))
            },
            action: Action::OpenDialog(entry.file),
        };
        let items = entries.into_iter().map(item).collect();
        self.prompt = Some(Prompt::List(List::new("Open dialog", items)));
    }

    /// Whether tools were used in the dialog in front.
    pub(super) fn used_tools(&mut self) -> bool {
        let dialog = self.document().dialog.as_ref();
        dialog.is_some_and(|dialog| dialog.exchanges.iter().any(|e| !e.steps.is_empty()))
    }

    pub(super) fn is_replying(&mut self) -> bool {
        let dialog = self.document().dialog.as_ref();
        dialog.is_some_and(|dialog| dialog.running.is_some())
    }

    /// Goes from the messages of a dialog to its box, which is in sight, so
    /// that nothing typed is lost. Returns false anywhere else.
    pub(super) fn leave_messages(&mut self) -> bool {
        let leaves = self.focus == Focus::Preview && self.document().dialog.is_some();
        if leaves {
            self.focus = Focus::Editor;
            self.document().follow = true;
        }
        leaves
    }

    pub(super) fn add_line(&mut self) {
        if self.need_dialog().is_some() {
            self.document().follow = true;
            self.document().new_line();
        }
    }

    /// Asks for the messages that belong on screen, unless they are there.
    pub fn ask_for_dialog(&mut self) {
        let (tab, theme) = (self.settings.tab_width, self.theme);
        let Some(dialog) = &mut self.document().dialog else {
            return;
        };
        let width = dialog.page.area.width;
        let wanted = (dialog.version, width, tab, theme);
        if width == 0 || dialog.asked == Some(wanted) {
            return;
        }
        dialog.asked = Some(wanted);
        let request = DialogRequest {
            version: dialog.version,
            width,
            tab,
            theme,
            parts: dialog.parts(),
        };
        if dialog.worker.send(request).is_err() {
            self.notice = "the messages cannot be shown any more".into();
        }
    }
}

/// Asks the server about the model. Waits for its answer.
fn described(start: &Start, number: u64) -> Update {
    match start.details() {
        Ok(details) => Update::Details(number, details),
        Err(why) => Update::NoDetails(number, why),
    }
}

/// Below a question to a model without images, after one that takes them.
const LEFT_OUT: &str = "[this model takes no images, so those of this dialog are not sent]";
/// Follows why a request with images was given up.
const TOO_LARGE: &str = " (the images may be too large: see image-mb in llm.toml)";
const ONLY_IN_DIALOG: &str = "only in an LLM dialog";
const STILL_ARRIVING: &str = "a reply is still arriving: wait for it, or stop it";

impl Document {
    /// Replaces the message. Undo does not bring back what was sent.
    fn start_again(&mut self, text: &str) {
        self.buffer = Buffer::new(Rope::from_str(text));
        self.buffer.move_all(Motion::FileEnd, false);
        self.view = View::message();
        self.follow = true;
        self.replaced();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_words_make_the_title() {
        for (text, expected) in [
            ("Why?", "dialog: Why?"),
            ("a\n\n  b", "dialog: a b"),
            (
                "Why does this function lock up twice a day?",
                "dialog: Why does this function lock up…",
            ),
            (
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "dialog: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa…",
            ),
            ("a\u{1b}[2J", "dialog: a␛[2J"),
        ] {
            assert_eq!(title(text), expected);
        }
    }

    #[test]
    fn a_small_area_keeps_the_message_box() {
        let heights = |height, needed, attached| {
            let area = Rect::new(2, 5, 40, height);
            let places = Dialog::places(area, needed, attached);
            let mut y = area.y;
            for place in places {
                assert_eq!(place.y, y);
                y += place.height;
            }
            assert_eq!(y, area.bottom());
            places.map(|place| place.height)
        };
        assert_eq!(heights(30, 1, 0), [1, 25, 1, 0, 3]);
        assert_eq!(heights(30, 5, 0), [1, 23, 1, 0, 5]);
        assert_eq!(heights(30, 90, 0), [1, 18, 1, 0, 10]);
        assert_eq!(heights(4, 9, 0), [1, 0, 0, 0, 3]);
        assert_eq!(heights(2, 9, 0), [0, 0, 0, 0, 2]);
        assert_eq!(heights(0, 1, 0), [0, 0, 0, 0, 0]);
        // What is attached never takes rows from the box.
        assert_eq!(heights(30, 90, 1), [1, 17, 1, 1, 10]);
        assert_eq!(heights(30, 90, 4), [1, 14, 1, 4, 10]);
        assert_eq!(heights(30, 90, 10), [1, 13, 1, 5, 10]);
        assert_eq!(heights(12, 90, 10), [1, 1, 1, 5, 4]);
        assert_eq!(heights(11, 90, 10), [1, 6, 1, 0, 3]);
    }
}

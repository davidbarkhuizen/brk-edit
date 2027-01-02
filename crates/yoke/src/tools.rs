//! What a language model can do: list, read and search the files of a workspace,
//! propose changes, ask for the time, and use the tools of tool servers.
//! Nothing here changes anything, or knows about servers and the interface.
//!
//! A model is not trusted, and neither is a file that it has read. So nothing
//! here reaches a file that workspace search would leave out.

mod boxes;
mod edit;
mod known;
mod local;
pub mod servers;
mod text;
mod time;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use crate::approval::{By, Decision, Verdict};
use crate::notes;
use crate::words::{self, count};
use serde_json::{Map, Value, json};
use yoke_core::{Query, Rope, explain, with_line_ends};
use yoke_llm::{Call, Message, Tool, Usage};
use yoke_workspace::{
    FileMatches, LoadError, OpenText, Rules, Search, SearchEvent, files, glance, is_writable, load,
    place,
};

pub use self::boxes::{Allowed, Boxes, State, Toolbox, is_opening};
pub use self::edit::{Change, Kind, Seen, item, marked, together};
pub use self::known::Known;
pub use self::local::Asking;
pub use self::servers::{Served, Servers};
pub use self::text::long_words;

/// How often a model may use tools for one question, unless the user has set
/// something else.
pub const STEPS: usize = 20;
/// So many steps before the limit, a model is told, unless the user has set it.
pub const WARN: usize = 5;

/// The names of tools that are treated differently.
const EDIT: &str = "edit_file";
const CREATE: &str = "create_file";
const REPLACE: &str = "replace_file";
const DELETE: &str = "delete_file";
const MOVE: &str = "move_file";
const APPEND: &str = "append_file_contents";
const NO_WORKSPACE: &str = "there is no workspace open";
const LIST: &str = "list_files";
const READ: &str = "read_file";
const SEARCH: &str = "search_files";

/// The most characters of one result. The model is told this.
const LONGEST: usize = 16_000;

/// Beyond this many files, a list has only what is directly in the folder.
const FILES: usize = 300;

/// The most characters of a text that a model writes into a file. When this is
/// checked, the model has written all of it already, so it is not a small one.
const WRITTEN: usize = 64_000;

/// The most lines that a search returns. The model is told this.
const LINES: usize = 100;

/// The most files or lines that a search names in one note.
const NAMED: usize = 10;

/// Also in the files of dialogs, where it tells how a question ended: see
/// `stopped_after`. If it changes, the old text still has to be known.
pub const NO_MORE: &str = "no more tools for this question: answer with what you have";
/// What a classifier refused. It does not say who that was, or why.
pub const NOT_ALLOWED: &str = "not allowed";
pub const NOT_MADE: &str = "not made, as another change in this step failed";
/// What `read_file` says about odd files.
const EMPTY: &str = "[the file is empty]\n";
/// How a note begins about a line that is too long. It is also in the files of
/// older dialogs.
const CUT_OFF: &str = "[this line is cut off";
/// How a result begins that is an error. It is also in the files of dialogs.
const ERROR: &str = "error: ";

pub const FULL: &str = "not sent: the context is nearly full. Answer with what you have";

fn tool(name: &'static str, description: &str, properties: Value, required: &[&str]) -> Tool {
    Tool {
        name: name.into(),
        description: description.to_owned(),
        parameters: json!({ "type": "object", "properties": properties, "required": required }),
    }
}

/// The tools for the files of a workspace.
fn workspace_tools(edits: bool) -> Vec<Tool> {
    let text = |what: &str| json!({ "type": "string", "description": what });
    let number = |what: &str| json!({ "type": "integer", "description": what });
    let flag = |what: &str| json!({ "type": "boolean", "description": what });
    let path = "Relative to the workspace folder, such as src/main.rs";
    let mut tools = vec![
        tool(
            LIST,
            "List the files in the user's workspace, or in one of its folders and all folders \
             below it, each with its size, and marked if it is binary. If there are many, lists only what is directly in the folder. Files \
             that Git ignores are left out here and in the other tools, so they may exist.",
            json!({
                "path": text(
                    "A folder, relative to the workspace folder. Default: the whole workspace",
                ),
            }),
            &[],
        ),
        tool(
            READ,
            &format!(
                "Read lines of a text file in the user's workspace, with line numbers. Returns at \
                 most {LONGEST} characters, and says how to get the rest."
            ),
            json!({
                "path": text(path),
                "first_line": number("Counting from 1. Default: 1"),
                "line_count": number("Default: as many as fit"),
                "first_character": number(
                    "Where to begin in first_line, to read on in a very long line. Counting from \
                     1. Default: 1",
                ),
            }),
            &["path"],
        ),
        tool(
            SEARCH,
            &format!(
                "Find lines in the files of the user's workspace. Returns at most {LINES} lines, \
                 and says how many there are, each as path:line: text. Of a long line, returns \
                 only the part around the match, and says so. Binary files, such as PDFs, are not \
                 searched."
            ),
            json!({
                "pattern": text(
                    "What to find, within one line. Taken literally, also | and *, unless regex \
                     is true",
                ),
                "regex": flag("The pattern is a regular expression. Default: false"),
                "match_case": flag("Default: false"),
                "path": text(
                    "A folder, or a single file, relative to the workspace folder. Default: the \
                     whole workspace",
                ),
            }),
            &["pattern"],
        ),
    ];
    if edits {
        tools.push(tool(
            EDIT,
            "Change a text file in the user's workspace, by replacing one piece of it. The user \
             sees the change and may refuse it. Read the file first. For several changes, also in \
             several files, call this several times in one reply: each builds on the one before, \
             and either all are made or none.",
            json!({
                "path": text(path),
                "old_text": text(
                    "The text to replace, copied exactly from the file with its indentation, but \
                     without the line numbers. It must be in the file exactly once: add lines \
                     around it if it is not",
                ),
                "new_text": text(&format!(
                    "What to put in its place, at most {WRITTEN} characters. Empty to delete old_text"
                )),
            }),
            &["path", "old_text", "new_text"],
        ));
        tools.push(tool(
            CREATE,
            &format!(
                "Create a text file in the user's workspace. The user sees it and may refuse it. \
                 Folders that are missing are created with it. To change a file that exists, use \
                 {EDIT} or {REPLACE}."
            ),
            json!({
                "path": text(path),
                "text": text(&format!(
                    "The whole text of the file, at most {WRITTEN} characters. May be empty"
                )),
            }),
            &["path", "text"],
        ));
        tools.push(tool(
            REPLACE,
            &format!(
                "Replace the whole text of a file in the user's workspace. Read all of it \
                 first, in several calls if it is long. The user sees the difference and may refuse it. For a small change, use \
                 {EDIT}. For a new file, use {CREATE}."
            ),
            json!({
                "path": text(path),
                "text": text(&format!(
                    "The whole new text of the file, at most {WRITTEN} characters"
                )),
            }),
            &["path", "text"],
        ));
        tools.push(tool(
            DELETE,
            "Move a text file in the user's workspace to the trash, if the user wants it gone. \
             The user sees it and may refuse it.",
            json!({ "path": text(path) }),
            &["path"],
        ));
        tools.push(tool(
            MOVE,
            "Move or rename a file in the user's workspace. Folders that are missing are created, \
             and no file is ever replaced. The user may refuse it.",
            json!({
                "from": text(path),
                "to": text("The whole new path, with the name of the file"),
            }),
            &["from", "to"],
        ));
        tools.push(tool(
            APPEND,
            &format!(
                "Add all of a text file in the user's workspace to the end of another, which is \
                 created if it is not there: this copies a file. The first one stays as it \
                 is, and need not be read before. To merge files, also call {DELETE} for it in the \
                 same reply. The user sees the change and may refuse it."
            ),
            json!({
                "from": text("The file whose text is added, relative to the workspace folder"),
                "to": text("The file that gets longer, or the whole path of a new one"),
            }),
            &["from", "to"],
        ));
    }
    tools
}

/// Whether it changes files in any way.
pub fn is_edit(call: &Call) -> bool {
    [EDIT, CREATE, REPLACE, DELETE, MOVE, APPEND].contains(&call.name.as_str())
}

pub fn is_creating(call: &Call) -> bool {
    call.name == CREATE
}

pub fn is_search(call: &Call) -> bool {
    call.name == SEARCH
}

/// Whether what comes of a call to a tool of yoke's own has nothing of the
/// user's in it.
pub fn is_harmless(call: &Call) -> bool {
    is_opening(call) || time::has(&call.name)
}

/// How many steps a question may have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limit {
    /// None for no limit.
    pub most: Option<usize>,
    /// The model is told when so many are left. None for never.
    pub warn: Option<usize>,
}

impl Default for Limit {
    fn default() -> Self {
        Self {
            most: Some(STEPS),
            warn: Some(WARN),
        }
    }
}

impl Limit {
    /// Whether a model may use tools again, after this many steps.
    pub fn may_go_on(self, steps: usize) -> bool {
        self.most.is_none_or(|most| steps < most)
    }

    /// How many steps are left after this many, if the model is to know that.
    pub fn left(self, steps: usize) -> Option<usize> {
        let left = self.most?.checked_sub(steps)?;
        (left > 0 && left <= self.warn?).then_some(left)
    }
}

/// Something for a third party.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asks {
    /// Exactly what would be sent.
    pub text: String,
    /// Who gets it.
    pub to: String,
    /// The tool of a server that sends it.
    pub tool: String,
}

impl Asks {
    /// What the user has to say yes or no to, before the text.
    pub fn heading(&self) -> String {
        format!("Let {} send this to {}?", self.tool, self.to)
    }

    /// The same with the text, all of which is there.
    pub fn question(&self) -> String {
        format!("{} {}", self.heading(), self.text)
    }

    /// What yoke does then, for the header.
    pub fn doing(&self) -> String {
        format!("using {}", self.tool)
    }
}

/// What a call sends or sent to a third party, or the arguments for a tool of a
/// server.
pub fn asked_outside(call: &Call) -> Option<String> {
    let own = boxes::every().iter().any(|tool| tool.name == call.name);
    if own { None } else { servers::asked(call) }
}

/// What came of a call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// What was called, for the user. It comes from the model, so it is not
    /// safe to show as it is.
    pub label: String,
    /// What the model gets.
    pub result: String,
    pub failed: bool,
    /// What the user should know, but the model should not.
    pub why: Option<String>,
    /// The error says something about what is in a file, which the model did
    /// not know.
    pub tells: bool,
    /// What the model wants to change. The result says that it was done.
    pub change: Option<Change>,
    /// What the model wants to send to a third party. The user has not agreed
    /// to it yet, and the result says that it was not sent.
    pub asks: Option<Asks>,
    /// There is nothing of the user's in the result, so the model gets it
    /// without a question.
    pub harmless: bool,
    /// Who has allowed it. None if nobody had to, or did.
    pub by: Option<By>,
    /// What a classifier said about it.
    pub verdict: Option<Box<Verdict>>,
}

impl Outcome {
    /// One that was kept in a file. The others are made from it.
    pub fn again(call: &Call, result: String, failed: bool, why: Option<String>) -> Self {
        Self {
            label: label(call),
            result,
            failed,
            why,
            tells: false,
            change: None,
            asks: None,
            harmless: is_harmless(call),
            by: None,
            verdict: None,
        }
    }

    /// What the model gets if a call works.
    fn good(call: &Call, result: String) -> Self {
        Self::again(call, result, false, None)
    }

    /// For a call that is not run, or whose result is not sent.
    pub fn refused(call: &Call, why: &str) -> Self {
        Self::again(call, format!("{ERROR}{why}"), true, None)
    }

    /// While the answer of a third party is on its way, and if it never came.
    pub fn on_its_way(call: &Call) -> Self {
        Self::refused(call, "sent, but there is no answer")
    }

    /// What went wrong, as the model gets it.
    pub fn error(&self) -> Option<&str> {
        let error = self.result.strip_prefix(ERROR);
        error.filter(|_| self.failed)
    }

    /// The model was told with it that it has to answer now.
    pub fn is_last(&self) -> bool {
        matches!(self.error(), Some(NO_MORE | FULL))
    }

    /// It has text from outside, which could imitate yoke.
    pub fn is_by_stranger(&self) -> bool {
        self.result.contains(servers::STRANGER) || self.result.starts_with(servers::OLD_ANSWER)
    }

    /// What the model gets for its call, perhaps with a note from yoke.
    pub fn message(&self, call: &Call, note: Option<&str>) -> Message {
        Message::Result {
            id: call.id.clone(),
            name: call.name.clone(),
            text: notes::below(&self.result, note),
        }
    }

    /// Nothing comes of it any more. If a classifier has refused it, the user
    /// sees that, and the model only that it is not allowed.
    pub fn refuse(&mut self, call: &Call, why: &str) {
        let verdict = self.verdict.take();
        let refused = verdict.as_deref().filter(|v| v.answer == Decision::Refuse);
        *self = match refused {
            Some(Verdict { from, reason, .. }) => Self {
                why: Some(format!("refused by the {from}, {reason}")),
                ..Self::refused(call, NOT_ALLOWED)
            },
            None => Self::refused(call, why),
        };
        self.verdict = verdict;
    }

    /// The question was stopped. What was not made or sent must not look as if
    /// it was.
    pub fn stop(&mut self, call: &Call) {
        if self.change.is_some() {
            self.refuse(call, "stopped before it was made");
        } else if self.asks.is_some() {
            self.refuse(call, "stopped before it was sent");
        }
    }

    /// Whether it says something about the user's files, which the model gets
    /// only if that is allowed. Most errors have nothing in them that the model
    /// did not say itself.
    pub fn is_found(&self) -> bool {
        self.change.is_none() && (!self.failed || self.tells) && !self.harmless
    }
}

/// Sends what was agreed to, and says so in the outcome of the call. Nothing is
/// sent if the call is not what was agreed to, and then the outcome says that.
pub fn send(
    call: &Call,
    outcome: &mut Outcome,
    asks: &Asks,
    served: &Served,
    servers: &Servers,
    report: impl FnOnce(Outcome) + Send + 'static,
) -> Option<Asking> {
    let tool = served.tool(&call.name);
    let asking = tool.and_then(|tool| servers.send(&tool, call, asks, report));
    if asking.is_some() {
        let verdict = outcome.verdict.take();
        *outcome = Outcome::on_its_way(call);
        outcome.verdict = verdict;
    } else {
        outcome.refuse(call, "not sent");
    }
    asking
}

/// For results that are not sent. What was said about a toolbox stays, as the
/// box is open, and there is nothing of the user's in it.
pub fn refuse_found(calls: &[Call], outcomes: Vec<Outcome>, why: &str) -> Vec<Outcome> {
    let refused = |(call, outcome)| {
        if is_opening(call) {
            outcome
        } else {
            Outcome::refused(call, why)
        }
    };
    calls.iter().zip(outcomes).map(refused).collect()
}

/// For calls that are not run, or whose results are not sent.
pub fn refuse_all(calls: &[Call], why: &str) -> Vec<Outcome> {
    let refused = |call| Outcome::refused(call, why);
    calls.iter().map(refused).collect()
}

pub fn used(usage: Usage) -> u64 {
    usage.read + usage.written
}

/// How many tokens to use of a context of this size. A server refuses what does
/// not fit.
pub fn room(size: u64) -> u64 {
    size / 5 * 4
}

/// Whether some results leave room in the context. Three characters are taken
/// for one token, which is on the safe side.
pub fn fits(context: Option<u64>, usage: Usage, outcomes: &[Outcome]) -> bool {
    let new: usize = outcomes.iter().map(|o| o.result.chars().count()).sum();
    let used = used(usage) + new as u64 / 3;
    context.is_none_or(|size| used <= room(size))
}

/// A workspace as it is when a step begins.
pub struct Workspace {
    root: PathBuf,
    /// Refused even inside the workspace.
    private: Vec<PathBuf>,
    /// By their real paths.
    open: HashMap<PathBuf, OpenText>,
    /// Files with unsaved text from an earlier session.
    unsaved: Vec<PathBuf>,
    /// The model may propose changes.
    edits: bool,
    /// Tabs whose file is not there, if the model could see it if it was. In
    /// order.
    tabs: Vec<PathBuf>,
    known: Known,
    /// Files whose tab has text that is not on disk, or not yet.
    held: HashSet<PathBuf>,
    /// The open texts are what a model would have saved, and these files are
    /// what it would have taken away.
    pictured: Option<HashSet<PathBuf>>,
}

/// What the earlier changes of a step have made of the files.
#[derive(Default)]
struct Step {
    texts: HashMap<PathBuf, Text>,
    /// Where files go away, and where they go to. Nothing else happens there
    /// in the same step.
    taken: HashSet<PathBuf>,
    /// Files whose text was added to another, as they were then. If one is
    /// deleted after that, it is this text that goes.
    added: HashMap<PathBuf, (Rope, bool, Seen)>,
}

impl Step {
    /// Whether something happens at this place already.
    fn has(&self, real: &Path) -> bool {
        self.texts.contains_key(real) || self.taken.contains(real)
    }
}

fn another_change(path: &str) -> Failure {
    format!("{path} has another change in this reply. Do one of them in the next step").into()
}

#[derive(Clone)]
struct Text {
    text: Rope,
    seen: Seen,
    /// The model wrote all of it.
    own: bool,
}

struct Failure {
    /// For the model.
    error: String,
    why: Option<&'static str>,
    tells: bool,
}

impl From<String> for Failure {
    fn from(error: String) -> Self {
        Self {
            error,
            why: None,
            tells: false,
        }
    }
}

/// An error that depends on what is in a file.
fn telling(error: String) -> Failure {
    Failure {
        tells: true,
        ..error.into()
    }
}

type Found = Result<String, Failure>;

/// Runs the calls of a step. If it is cancelled, the outcomes mean nothing.
///
/// Changes to one file build on each other. If one fails, none is made.
/// Everything else sees the texts as they are now. A toolbox that is opened is
/// open for the calls after it.
pub fn run(
    workspace: Option<&Workspace>,
    servers: &Servers,
    allowed: &mut Allowed,
    calls: &[Call],
    cancel: &AtomicBool,
) -> Vec<Outcome> {
    let mut step = Step::default();
    let mut outcomes = Vec::new();
    for call in calls {
        if let Some(tool) = allowed.server_tool(&call.name) {
            outcomes.push(servers.run(&tool, call, workspace, cancel));
            continue;
        }
        let arguments = Arguments::of(call, allowed);
        outcomes.push(match (arguments, workspace) {
            (Ok(arguments), Some(workspace)) if is_edit(call) => {
                let change = match call.name.as_str() {
                    CREATE => workspace.create(&arguments, &mut step, cancel),
                    REPLACE => workspace.replace(&arguments, &mut step, cancel),
                    DELETE => workspace.delete(&arguments, &mut step, cancel),
                    MOVE => workspace.relocate(&arguments, &mut step, cancel),
                    APPEND => workspace.append(&arguments, &mut step, cancel),
                    _ => workspace.edit(&arguments, &mut step, cancel),
                };
                changed(call, change)
            }
            (arguments, _) => {
                let found = arguments.and_then(|a| run_one(workspace, allowed, call, &a, cancel));
                outcome(call, found)
            }
        });
    }
    let edits = calls.iter().zip(&mut outcomes);
    let edits = edits.filter(|(call, _)| is_edit(call));
    let mut edits: Vec<_> = edits.collect();
    if let Some(workspace) = workspace {
        workspace.keep_what_is_unsaved(&mut edits);
    }
    if edits.iter().any(|(_, outcome)| outcome.failed) {
        for (call, outcome) in edits.into_iter().filter(|(_, o)| !o.failed) {
            *outcome = Outcome::refused(call, NOT_MADE);
        }
    }
    outcomes
}

fn run_one(
    workspace: Option<&Workspace>,
    allowed: &mut Allowed,
    call: &Call,
    arguments: &Arguments,
    cancel: &AtomicBool,
) -> Found {
    if is_opening(call) {
        return allowed.open(arguments.needed("name")?);
    }
    let name = call.name.as_str();
    if time::has(name) {
        return Ok(time::Clock::system().run(name, arguments)?);
    }
    let workspace = workspace.ok_or_else(|| NO_WORKSPACE.to_owned())?;
    match name {
        LIST => workspace.list(arguments, cancel),
        READ => workspace.read(arguments, cancel),
        _ => workspace.search(arguments, cancel),
    }
}

fn outcome(call: &Call, found: Found) -> Outcome {
    match found {
        Ok(result) => Outcome::good(call, result),
        Err(Failure { error, why, tells }) => Outcome {
            why: why.map(str::to_owned),
            tells,
            ..Outcome::refused(call, &error)
        },
    }
}

impl Workspace {
    pub fn new(
        root: &Path,
        private: &[PathBuf],
        open: HashMap<PathBuf, OpenText>,
    ) -> io::Result<Self> {
        let private: Vec<_> = private.iter().filter_map(|path| place(path).ok()).collect();
        let root = root.canonicalize()?;
        let gone = |path: &&PathBuf| path.starts_with(&root) && path.symlink_metadata().is_err();
        let mut tabs: Vec<PathBuf> = open.keys().filter(gone).cloned().collect();
        if !tabs.is_empty() {
            let mut rules = Rules::new(&root);
            tabs.retain(|tab| !is_private(tab, &root, &private) && rules.allow(tab));
            tabs.sort();
        }
        Ok(Self {
            root,
            private,
            open,
            unsaved: Vec::new(),
            edits: false,
            tabs,
            known: Known::default(),
            held: HashSet::new(),
            pictured: None,
        })
    }

    /// These are neither deleted nor moved, as their tabs have more than the
    /// disk.
    pub fn with_held(mut self, held: HashSet<PathBuf>) -> Self {
        self.held = held;
        self
    }

    /// Nothing is changed on disk, but the model sees it as if it was: the open
    /// texts are saved, and these files are gone.
    pub fn pictured_without(mut self, gone: HashSet<PathBuf>) -> Self {
        self.tabs.retain(|tab| !gone.contains(tab));
        self.pictured = Some(gone);
        self
    }

    fn is_gone(&self, real: &Path) -> bool {
        self.pictured
            .as_ref()
            .is_some_and(|gone| gone.contains(real))
    }

    /// A file that is on no disk yet, but only in a tab.
    fn is_only_a_tab(&self, real: &Path) -> bool {
        self.pictured.is_none() && self.tabs.iter().any(|tab| tab == real)
    }

    /// What the model has read, which decides what it may replace.
    pub fn with_known(mut self, known: Known) -> Self {
        self.known = known;
        self
    }

    /// The model may propose changes, but not to files with unsaved text from
    /// an earlier session: the user has to say first what is to become of that.
    pub fn with_edits(mut self, unsaved: Vec<PathBuf>) -> Self {
        self.edits = true;
        self.unsaved = unsaved;
        self
    }

    /// Runs the calls of a step, for a model that has only the tools for files.
    pub fn run(&self, calls: &[Call], cancel: &AtomicBool) -> Vec<Outcome> {
        run(
            Some(self),
            &Servers::default(),
            &mut Allowed::workspace(self.edits),
            calls,
            cancel,
        )
    }

    /// Whether a model may have anything at all at a real path, or why not.
    fn may_hold(&self, real: &Path) -> Result<(), &'static str> {
        if !real.starts_with(&self.root) {
            return Err("outside the workspace");
        }
        if is_in(real, &self.private) {
            return Err("yoke's own files are private");
        }
        if is_private(real, &self.root, &self.private) {
            return Err("it is in a trash");
        }
        Ok(())
    }

    /// Where a path of the model's leads, and the files there that it may see.
    fn reach(
        &self,
        path: &str,
        cancel: &AtomicBool,
    ) -> Result<(PathBuf, Vec<PathBuf>), &'static str> {
        let real = place(&self.root.join(path)).map_err(|_| "not there")?;
        self.may_hold(&real)?;
        let tabs = self.tabs.iter().filter(|tab| tab.starts_with(&real));
        let mut found: Vec<_> = tabs.cloned().collect();
        if real.exists() && !self.is_gone(&real) {
            found.extend(files(&self.root, &real, cancel));
            found
                .retain(|file| !is_private(file, &self.root, &self.private) && !self.is_gone(file));
            found.sort();
        } else if found.is_empty() {
            return Err("not there");
        }
        if found.is_empty() {
            return Err("ignored by Git, empty, or not a file");
        }
        Ok((real, found))
    }

    /// A folder or a single file. The model is not told why there is nothing, or
    /// it might ask the user to change it.
    fn folder(
        &self,
        arguments: &Arguments,
        cancel: &AtomicBool,
    ) -> Result<(PathBuf, Vec<PathBuf>), Failure> {
        let folder = arguments.text("path")?.unwrap_or(".");
        let (real, found) = self.reach(folder, cancel).map_err(|why| Failure {
            error: format!("there are no files in {folder} in the workspace"),
            why: Some(why),
            tells: false,
        })?;
        Ok((real, found))
    }

    fn name(&self, path: &Path) -> String {
        let path = path.strip_prefix(&self.root).unwrap_or(path);
        path.to_string_lossy().into_owned()
    }

    /// A file in a list: its name, its size, and whether it is binary.
    fn entry(&self, path: &Path) -> String {
        let name = self.name(path);
        let known = match self.open.get(path) {
            Some(open) => Ok((open.text.len_bytes() as u64, false)),
            None => glance(path),
        };
        match known {
            Ok((bytes, false)) => format!("{name} ({})", size(bytes)),
            Ok((bytes, true)) => format!("{name} ({}, binary)", size(bytes)),
            Err(_) => name,
        }
    }

    /// Some of these files, for a note.
    fn some(&self, mut files: Vec<PathBuf>) -> String {
        files.sort();
        let names: Vec<_> = files.iter().map(|f| self.name(f)).collect();
        named(&names)
    }

    fn list(&self, arguments: &Arguments, cancel: &AtomicBool) -> Found {
        let (folder, found) = self.folder(arguments, cancel)?;
        if found == [folder.clone()] {
            let name = arguments.text("path")?.unwrap_or(".");
            return Err(format!("{name} is a file, not a folder").into());
        }
        let mut names = Vec::new();
        let mut total = found.len();
        if found.len() > FILES {
            // Folders are counted, and stand among the files in order.
            let mut direct: BTreeMap<PathBuf, usize> = BTreeMap::new();
            for file in &found {
                let inside = file.strip_prefix(&folder).unwrap_or(file);
                let mut parts = inside.components();
                let first = parts.next().map(|part| folder.join(part));
                let below = usize::from(parts.next().is_some());
                *direct.entry(first.unwrap_or_default()).or_default() += below;
            }
            let name = |(path, below): (&PathBuf, &usize)| match below {
                0 => self.entry(path),
                _ => format!("{}/ ({})", self.name(path), count(*below, "file", "files")),
            };
            // Only what is shown is looked at.
            names.extend(direct.iter().take(FILES).map(name));
            total = direct.len();
        } else {
            names.extend(found.iter().map(|file| self.entry(file)));
        }
        let (mut list, shown) = lines(names.into_iter());
        if shown < total {
            list +=
                &format!("[the first {shown} of {total}. Use {SEARCH}, or the path of a folder]");
        } else if found.len() > FILES {
            list += &format!(
                "[{} files in all. Use the path of a folder to see what is in it]",
                found.len()
            );
        }
        Ok(list)
    }

    /// Where a file is that the model may see.
    fn file(&self, path: &str, cancel: &AtomicBool) -> Result<PathBuf, Failure> {
        let (real, found) = self.reach(path, cancel).map_err(|why| missing(path, why))?;
        if found != [real.clone()] {
            return Err(format!("{path} is a folder: use {LIST}").into());
        }
        Ok(real)
    }

    /// Also whether it is not valid UTF-8.
    fn text(&self, real: &Path, path: &str) -> Result<(Rope, bool, Seen), Failure> {
        if let Some(open) = self.open.get(real) {
            let (id, version) = (open.id, open.version);
            return Ok((open.text.clone(), open.lossy, Seen::Open { id, version }));
        }
        match load(real) {
            Ok(loaded) if loaded.binary => Err(telling(format!("{path} is a binary file"))),
            Ok(loaded) => Ok((loaded.text, loaded.lossy, Seen::Disk(loaded.print))),
            Err(error @ LoadError::TooLarge) => Err(telling(format!("{path} is {error}"))),
            Err(_) => Err(missing(path, "it cannot be read")),
        }
    }

    /// A file that is to be changed, and its text after the earlier changes of
    /// the step. `done` is what is to be done to it.
    fn target(
        &self,
        path: &str,
        done: &str,
        step: &Step,
        cancel: &AtomicBool,
    ) -> Result<(PathBuf, Text), Failure> {
        // One that the step creates is not there yet.
        if let Ok(real) = place(&self.root.join(path)) {
            if step.taken.contains(&real) {
                return Err(another_change(path));
            }
            if let Some(text) = step.texts.get(&real) {
                return Ok((real, text.clone()));
            }
        }
        let real = self.file(path, cancel)?;
        let never = |why| Failure {
            error: format!("{path} cannot be {done}"),
            why: Some(why),
            tells: true,
        };
        // It says what a model may see.
        if is_rules(&real) {
            return Err(never("it says which files are private"));
        }
        if !self.tabs.contains(&real) && !is_writable(&real) {
            return Err(never("it is read-only"));
        }
        if self.unsaved.contains(&real) {
            return Err(never("it has unsaved text from earlier: open it first"));
        }
        let added = step.added.get(&real).cloned();
        match added.map_or_else(|| self.text(&real, path), Ok)? {
            (_, true, _) => Err(never("it is not valid UTF-8")),
            (text, false, seen) => {
                let own = false;
                Ok((real, Text { text, seen, own }))
            }
        }
    }

    /// Works out a new file.
    fn create(
        &self,
        arguments: &Arguments,
        step: &mut Step,
        cancel: &AtomicBool,
    ) -> Result<Change, Failure> {
        let path = arguments.needed("path")?;
        let text = arguments.whole_text()?;
        let real = place(&self.root.join(path));
        if real.as_ref().is_ok_and(|real| step.taken.contains(real)) {
            return Err(another_change(path));
        }
        let earlier = real
            .as_ref()
            .is_ok_and(|real| step.texts.contains_key(real));
        if earlier || self.file(path, cancel).is_ok() {
            return Err(telling(format!(
                "{path} exists already. Use {EDIT} or {REPLACE} to change it"
            )));
        }
        self.new_file(path, &text, true, step)
    }

    /// Works out a new file. `own` is whether the model wrote its text.
    fn new_file(
        &self,
        path: &str,
        text: &str,
        own: bool,
        step: &mut Step,
    ) -> Result<Change, Failure> {
        // The model is told the same for every reason, also if there is a
        // hidden file.
        let never = |why| Failure {
            error: format!("{path} cannot be created"),
            why: Some(why),
            tells: true,
        };
        let (real, folder) = self.free(path).map_err(never)?;
        let change = edit::create((real.clone(), &self.name(&real)), text, folder);
        let text = Text {
            text: change.text.clone(),
            seen: change.seen,
            own,
        };
        step.texts.insert(real, text);
        Ok(change)
    }

    /// A place where a file can be created that the model may see: its real
    /// path, and the highest folder that is created with it. Or why not, for
    /// the user.
    fn free(&self, path: &str) -> Result<(PathBuf, Option<String>), &'static str> {
        let real = place(&self.root.join(path))
            .map_err(|_| "the path leads nowhere, or a name in it is too long")?;
        if path.ends_with('/') {
            return Err("it is the name of a folder");
        }
        self.may_hold(&real)?;
        if real
            .to_str()
            .is_none_or(|text| text.contains(char::is_control))
        {
            return Err("there are control characters in the path");
        }
        if is_rules(&real) {
            return Err("it says which files are private");
        }
        if !Rules::new(&self.root).allow(&real) {
            return Err("it is ignored by Git, or part of it");
        }
        if real.symlink_metadata().is_ok() && !self.is_gone(&real) {
            return Err("there is something at that place");
        }
        if self.open.contains_key(&real) || self.unsaved.contains(&real) {
            return Err("there is unsaved text for it: save or discard it first");
        }
        let above: Vec<_> = real.ancestors().skip(1).collect();
        let there = above.iter().position(|folder| folder.exists());
        let there = there.unwrap_or_default();
        if !above[there].is_dir() || !is_writable(above[there]) {
            return Err("its folder is read-only");
        }
        let folder = (there > 0).then(|| self.name(above[there - 1]) + "/");
        Ok((real, folder))
    }

    /// Whether a file can go away from its place. The error is for the user.
    fn may_go(&self, path: &str, real: &Path) -> Result<(), &'static str> {
        // What it leads to would go, and the link would stay.
        let link = self.root.join(path).symlink_metadata();
        if link.is_ok_and(|meta| meta.is_symlink()) {
            return Err("it is a link");
        }
        if is_rules(real) {
            return Err("it says which files are private");
        }
        if self.is_only_a_tab(real) {
            return Err("it is not saved yet");
        }
        if self.held.contains(real) {
            return Err("its tab has text that is not saved");
        }
        if self.unsaved.iter().any(|file| file == real) {
            return Err("it has unsaved text from earlier: open it first");
        }
        let folder = real.parent();
        if folder.is_some_and(|folder| folder.exists() && !is_writable(folder)) {
            return Err("its folder is read-only");
        }
        Ok(())
    }

    /// Works out how a file goes to the trash.
    fn delete(
        &self,
        arguments: &Arguments,
        step: &mut Step,
        cancel: &AtomicBool,
    ) -> Result<Change, Failure> {
        let path = arguments.needed("path")?;
        if place(&self.root.join(path)).is_ok_and(|real| step.has(&real)) {
            return Err(another_change(path));
        }
        let (real, Text { text, seen, .. }) = self.target(path, "deleted", step, cancel)?;
        self.may_go(path, &real).map_err(|why| Failure {
            error: format!("{path} cannot be deleted"),
            why: Some(why),
            tells: true,
        })?;
        let name = self.name(&real);
        let change = edit::delete((&text, seen), (real.clone(), &name)).map_err(telling)?;
        step.taken.insert(real);
        Ok(change)
    }

    /// Works out how a file gets another place.
    fn relocate(
        &self,
        arguments: &Arguments,
        step: &mut Step,
        cancel: &AtomicBool,
    ) -> Result<Change, Failure> {
        let (path, to) = (arguments.needed("from")?, arguments.needed("to")?);
        let places = [path, to].map(|path| place(&self.root.join(path)));
        for (path, real) in [path, to].iter().zip(&places) {
            if real.as_ref().is_ok_and(|real| step.has(real)) {
                return Err(another_change(path));
            }
        }
        let real = self.file(path, cancel)?;
        let never = |error: String| {
            move |why| Failure {
                error,
                why: Some(why),
                tells: true,
            }
        };
        self.may_go(path, &real)
            .map_err(never(format!("{path} cannot be moved")))?;
        if places[1].as_ref().is_ok_and(|to| *to == real) {
            return Err("from and to are the same path".to_owned().into());
        }
        if let Ok((folder, files)) = self.reach(to, cancel) {
            if files == [folder] {
                let error = format!("{to} exists already, and nothing is replaced");
                return Err(telling(error));
            }
            return Err(is_folder(to, &real));
        }
        let (target, folder) = self
            .free(to)
            .map_err(never(format!("{path} cannot be moved to {to}")))?;
        // One that is only pictured is on no disk.
        let item = item(&real).unwrap_or_default();
        let target = (target.clone(), self.name(&target));
        let change = edit::relocate(
            (real.clone(), &self.name(&real)),
            target.clone(),
            folder,
            item,
        );
        step.taken.extend([real, target.0]);
        Ok(change)
    }

    /// Works out how all of a file is added to the end of another, or to a new
    /// one.
    fn append(
        &self,
        arguments: &Arguments,
        step: &mut Step,
        cancel: &AtomicBool,
    ) -> Result<Change, Failure> {
        let (path, to) = (arguments.needed("from")?, arguments.needed("to")?);
        if place(&self.root.join(path)).is_ok_and(|real| step.has(&real)) {
            return Err(another_change(path));
        }
        let from = self.file(path, cancel)?;
        let added = step.added.get(&from).cloned();
        let added = added.map_or_else(|| self.text(&from, path), Ok)?;
        let (text, lossy, _) = &added;
        if *lossy {
            let error = format!("{path} is not valid UTF-8, so it cannot be added to a file");
            return Err(telling(error));
        }
        if text.len_chars() == 0 {
            return Err(telling(format!(
                "{path} is empty, so there is nothing to add"
            )));
        }
        let there = place(&self.root.join(to));
        let earlier = there.is_ok_and(|real| step.has(&real));
        let change = if !earlier && self.file(to, cancel).is_err() {
            if self.reach(to, cancel).is_ok() {
                return Err(is_folder(to, &from));
            }
            edit::is_small(text, path).map_err(telling)?;
            self.new_file(to, &text.to_string(), false, step)?
        } else {
            let (
                real,
                Text {
                    text: old, seen, ..
                },
            ) = self.target(to, "changed", step, cancel)?;
            if real == from {
                return Err("from and to are the same file".to_owned().into());
            }
            let name = self.name(&real);
            let change = edit::append((&old, seen), (real.clone(), &name), (text, path));
            let change = change.map_err(telling)?;
            let text = Text {
                text: change.text.clone(),
                seen,
                own: false,
            };
            step.texts.insert(real, text);
            change
        };
        step.added.insert(from, added);
        Ok(change)
    }

    /// If a change of a step stays in a tab that has unsaved text, nothing of
    /// that step goes to the trash: it could be the only copy of what the
    /// change has put into the tab.
    fn keep_what_is_unsaved(&self, edits: &mut [(&Call, &mut Outcome)]) {
        let stays = |change: &Change| {
            let writes = !matches!(change.kind, Kind::Delete | Kind::Move);
            writes && self.held.contains(&change.path)
        };
        let changes = edits.iter().filter_map(|(_, o)| o.change.as_ref());
        let Some(name) = changes.filter(|c| stays(c)).map(|c| c.name.clone()).next() else {
            return;
        };
        for (call, outcome) in edits {
            if outcome
                .change
                .as_ref()
                .is_some_and(|c| c.kind == Kind::Delete)
            {
                let error = format!(
                    "{name} has unsaved text of the user, so nothing can be deleted in the same \
                     reply"
                );
                **outcome = self::outcome(call, Err(telling(error)));
            }
        }
    }

    /// Works out a new text for a file that the model has read in full.
    fn replace(
        &self,
        arguments: &Arguments,
        step: &mut Step,
        cancel: &AtomicBool,
    ) -> Result<Change, Failure> {
        let path = arguments.needed("path")?;
        let new = arguments.whole_text()?;
        let real = place(&self.root.join(path));
        let changed = real.is_ok_and(|real| step.texts.contains_key(&real));
        let (real, Text { text, seen, own }) = self.target(path, "changed", step, cancel)?;
        let known = own || !changed && self.known.has(&self.root, &real, &text);
        if !known {
            return Err(unread(path, &text));
        }
        let name = self.name(&real);
        let change = edit::replace_all((&text, seen), (real.clone(), &name), &new);
        let mut change = change.map_err(telling)?;
        if seen == Seen::New {
            // It is still one new file.
            change.kind = Kind::Edit;
        }
        let text = Text {
            text: change.text.clone(),
            seen,
            own: true,
        };
        step.texts.insert(real, text);
        Ok(change)
    }

    /// Works out a change. `step` has what the earlier ones made.
    fn edit(
        &self,
        arguments: &Arguments,
        step: &mut Step,
        cancel: &AtomicBool,
    ) -> Result<Change, Failure> {
        let path = arguments.needed("path")?;
        let old = arguments.needed("old_text")?;
        let new = arguments.text("new_text")?;
        let new = new.ok_or_else(|| "new_text is missing".to_owned())?;
        not_too_long("old_text", old)?;
        not_too_long("new_text", new)?;
        let (real, Text { text, seen, .. }) = self.target(path, "changed", step, cancel)?;
        let name = self.name(&real);
        let change =
            edit::replace((&text, seen), (real.clone(), &name), old, new).map_err(telling)?;
        let text = Text {
            text: change.text.clone(),
            seen,
            own: false,
        };
        step.texts.insert(real, text);
        Ok(change)
    }

    fn read(&self, arguments: &Arguments, cancel: &AtomicBool) -> Found {
        let path = arguments.needed("path")?;
        let first = arguments.number("first_line")?.unwrap_or(1);
        let count = arguments.number("line_count")?.unwrap_or(usize::MAX);
        let real = self.file(path, cancel)?;
        let (text, lossy, _) = self.text(&real, path)?;
        let from = arguments.number("first_character")?.unwrap_or(1);
        let mut result = numbered(&text, first, count, from)
            .map_err(|error| telling(format!("{path} {error}")))?;
        if lossy {
            result += "[not valid UTF-8: some characters are replaced]";
        }
        Ok(result)
    }

    fn search(&self, arguments: &Arguments, cancel: &AtomicBool) -> Found {
        let pattern = arguments.needed("pattern")?;
        let regex = arguments.flag("regex")?;
        let query = Query::new(pattern, regex, arguments.flag("match_case")?, false);
        let query = query.map_err(|error| explain(&error))?;
        let (_, seen) = self.folder(arguments, cancel)?;
        let mut found = self.find(&query, &seen, cancel);
        let mut note = "";
        if found.files.is_empty() && !regex && pattern.contains('|') {
            note = "[the pattern was taken literally, with its |. To find any of several texts, \
                    set regex to true]\n";
            // With nothing between two of them, as in code or a table, it is
            // not meant so.
            let alternatives = !pattern.split('|').any(|part| part.trim().is_empty());
            if alternatives && !arguments.0.contains_key("regex") {
                let again = Query::new(pattern, true, arguments.flag("match_case")?, false);
                if let Ok(query) = again {
                    found = self.find(&query, &seen, cancel);
                    note = "[nothing has this pattern literally, so it was taken as a regular \
                            expression]\n";
                }
            }
        }
        Ok(self.lines_found(found) + note)
    }

    /// Searches these files, which are in order.
    fn find(&self, query: &Query, seen: &[PathBuf], cancel: &AtomicBool) -> Lines {
        // The search takes in every tab whose file is gone, also one that Git
        // would ignore.
        let shown = |path: &PathBuf| path.exists() || self.tabs.contains(path);
        let open = self.open.iter().filter(|(path, _)| shown(path));
        let open = open.map(|(path, open)| {
            let open = OpenText {
                text: open.text.clone(),
                ..*open
            };
            (path.clone(), open)
        });
        let events = Mutex::new(Vec::new());
        // From the top, as the rules of a folder do not say whether the folder
        // itself is ignored.
        Search {
            folder: &self.root,
            query,
            template: None,
            open: open.collect(),
            cancel,
        }
        .run(|event| {
            if let Ok(mut events) = events.lock() {
                events.push(event);
            }
        });
        let mut found = Lines::default();
        let visible = |path: &Path| seen.binary_search_by(|s| s.as_path().cmp(path)).is_ok();
        for event in events.into_inner().unwrap_or_default() {
            match event {
                SearchEvent::File(file) if visible(&file.path) => found.files.push(file),
                SearchEvent::File(_) => {}
                SearchEvent::Finished {
                    incomplete,
                    binary,
                    cut_short,
                    ..
                } => {
                    let unread = incomplete.into_iter().map(|(path, _)| path);
                    found.unread = unread.filter(|path| visible(path)).collect();
                    found.skipped = binary;
                    found.skipped.retain(|path| visible(path));
                    found.cut_short = cut_short;
                }
            }
        }
        // They come in any order.
        found.files.sort_by(|a, b| a.path.cmp(&b.path));
        found
    }

    /// What was found, for a model.
    fn lines_found(&self, found: Lines) -> String {
        let (mut all, mut cut, mut more) = (Vec::new(), Vec::new(), Vec::new());
        for file in found.files {
            let name = self.name(&file.path);
            let matches = file.matches;
            for of_line in matches.chunk_by(|a, b| a.line == b.line) {
                let first = &of_line[0];
                let place = format!("{name}:{}", first.line + 1);
                all.push(format!("{place}: {}", first.excerpt));
                cut.push(first.cut);
                // Where the excerpt ends in the line.
                let end = first.range.start.saturating_sub(first.shown.start) + first.excerpt.len();
                let hidden = of_line.iter().filter(|m| m.range.end > end).count();
                // The first one can be longer than its excerpt.
                let hidden = hidden - usize::from(first.range.end > end);
                more.push((hidden > 0).then(|| format!("{place} ({hidden} more)")));
            }
        }
        let total = all.len();
        let (mut result, shown) = lines(all.into_iter().take(LINES));
        if total == 0 {
            result += "[nothing found]\n";
        } else if shown < total {
            result += &format!(
                "[the first {shown} of {total} lines. Use a longer pattern, or the path of a \
                 folder or file]\n"
            );
        }
        more.truncate(shown);
        let more: Vec<_> = more.into_iter().flatten().collect();
        if cut[..shown].contains(&true) {
            let more = match more[..] {
                [] => String::new(),
                _ => format!(". Not shown are more matches in {}", named(&more)),
            };
            result += &format!(
                "[long lines are shown only in part. Call {READ} with first_line to see all of \
                 one{more}]\n"
            );
        }
        if found.cut_short {
            result += "[the search stopped early: there were too many matches]\n";
        }
        if !found.unread.is_empty() {
            result += &format!("[not searched completely: {}]\n", self.some(found.unread));
        }
        if !found.skipped.is_empty() {
            result += &format!("[not searched, as binary: {}]\n", self.some(found.skipped));
        }
        result
    }
}

fn is_in(path: &Path, folders: &[PathBuf]) -> bool {
    folders.iter().any(|folder| path.starts_with(folder))
}

/// Files that no model may see: yoke's own, and what is in a trash, or a model
/// could find there what it has deleted.
fn is_private(path: &Path, root: &Path, private: &[PathBuf]) -> bool {
    // Each disk has its own trash at the top.
    let is_trash = |name: &str| {
        let user = name.strip_prefix(".Trash-");
        name == ".Trash" || user.is_some_and(|user| user.parse::<u32>().is_ok())
    };
    let inside = path.strip_prefix(root).unwrap_or(path);
    let mut names = inside.iter().filter_map(|name| name.to_str());
    is_in(path, private) || names.any(is_trash)
}

/// Whether a file says what a model may see.
fn is_rules(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == ".gitignore")
}

/// The lines of a call that is an edit, as the model wrote them.
pub fn asked(call: &Call) -> Option<(Vec<String>, Vec<String>)> {
    let arguments = Arguments::of(call, &Allowed::workspace(true)).ok()?;
    let lines = |name| {
        let text = arguments.text(name).ok()??;
        Some(text.lines().map(str::to_owned).collect())
    };
    if call.name == EDIT {
        Some((lines("old_text")?, lines("new_text")?))
    } else {
        Some((Vec::new(), lines("text")?))
    }
}

/// The model has not read all of a file that it has to know.
fn unread(path: &str, text: &Rope) -> Failure {
    let cut = |result: String| result.lines().any(|line| line.starts_with(CUT_OFF));
    let whole = |number| numbered(text, number, 1, 1).is_ok_and(|result| !cut(result));
    telling(if (1..=line_count(text)).all(whole) {
        format!("read all of {path} first, as it is now. Several calls count together")
    } else {
        format!("{path} has a line that is too long to read whole, so it cannot be replaced")
    })
}

/// The place for a file is a folder.
fn is_folder(to: &str, file: &Path) -> Failure {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let whole = Path::new(to).join(&*name);
    telling(format!(
        "{to} is a folder. Give the whole new path, such as {}",
        whole.display()
    ))
}

fn missing(path: &str, why: &'static str) -> Failure {
    Failure {
        error: format!("there is no file {path} in the workspace"),
        why: Some(why),
        tells: false,
    }
}

/// What the model gets for a change that was made.
pub fn made(change: &Change, saved: bool) -> String {
    let then = if saved {
        ", and saved it"
    } else {
        ", in the editor. It is not saved yet, and the user may still change it"
    };
    let Change { name, line, .. } = change;
    match change.kind {
        Kind::Create => format!("created {name}"),
        Kind::Edit => format!("changed {name} at line {line}{then}"),
        Kind::Replace => format!("replaced the text of {name}{then}"),
        Kind::Delete => format!("moved {name} to the trash"),
        Kind::Move => format!("moved {name} to {}", change.destination()),
    }
}

/// What the model gets if the change is made.
fn changed(call: &Call, change: Result<Change, Failure>) -> Outcome {
    let change = match change {
        Ok(change) => change,
        Err(failure) => return outcome(call, Err(failure)),
    };
    let mut outcome = Outcome::good(call, made(&change, true));
    outcome.label += &match change.kind {
        _ if call.name == EDIT => format!(", line {}", change.line),
        Kind::Move => String::new(),
        _ if call.name == APPEND => {
            let added = change.shown.iter().filter(|line| line.starts_with('+'));
            format!(", {}", count(added.count(), "line", "lines"))
        }
        Kind::Delete if change.shown == ["(empty)"] => " (empty)".into(),
        Kind::Delete => format!(", {}", count(change.shown.len(), "line", "lines")),
        _ => format!(", {}", count(line_count(&change.text), "line", "lines")),
    };
    outcome.change = Some(change);
    outcome
}

/// As many lines as fit, and how many those are.
fn lines(all: impl Iterator<Item = String>) -> (String, usize) {
    let (mut text, mut length, mut count) = (String::new(), 0, 0);
    for line in all {
        length += line.chars().count() + 1;
        if length > LONGEST {
            break;
        }
        text += &line;
        text.push('\n');
        count += 1;
    }
    (text, count)
}

/// A size as the user sees it, but exact if it is small, so that the model can
/// tell an empty file from a short one.
fn size(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} B"),
        _ => words::size(bytes),
    }
}

/// What is after the last line end counts only if there is something.
fn line_count(text: &Rope) -> usize {
    let count = text.len_lines();
    count - usize::from(text.line(count - 1).len_chars() == 0)
}

/// A line of a file as a model sees it, counting from 1.
fn line(text: &Rope, number: usize) -> String {
    let line = text.line(number - 1).to_string();
    line.trim_end_matches(['\n', '\r']).to_owned()
}

/// Lines of a file with their numbers, from `first` on, and in that one from the
/// character `from` on. The error says what the file has instead.
fn numbered(text: &Rope, first: usize, count: usize, from: usize) -> Result<String, String> {
    let total = line_count(text);
    if total == 0 && first == 1 {
        return Ok(EMPTY.into());
    }
    if first > total {
        return Err(format!("has only {total} lines"));
    }
    let long = text.line(first - 1);
    let end = long.chars_at(long.len_chars()).reversed();
    let end = end.take_while(|c| matches!(c, '\n' | '\r')).count();
    let length = long.len_chars() - end;
    if from > length.max(1) {
        return Err(format!("has only {length} characters in line {first}"));
    }
    let wanted = count.min(total - first + 1);
    let line = |number: usize| {
        let skipped = if number == first { from - 1 } else { 0 };
        let rest = text.line(number - 1);
        // More could not be shown, and a line can be very long.
        let rest = rest.slice(skipped..).chars().take(LONGEST + 2);
        let start: String = rest.collect();
        format!("{number}: {}", start.trim_end_matches(['\n', '\r']))
    };
    let (mut result, mut shown) = lines((first..first + wanted).map(line));
    if shown == 0 {
        result = line(first).chars().take(LONGEST).collect();
        let last = from - 1 + result.chars().count() - format!("{first}: ").len();
        result.push('\n');
        if last < length {
            result += &format!(
                "{CUT_OFF}: characters {from}-{last} of {length}. Call {READ} again with \
                 first_line {first} and first_character {} for more]\n",
                last + 1
            );
        }
        shown = 1;
    }
    let last = first + shown - 1;
    if shown < wanted {
        let next = last + 1;
        result += &format!(
            "[lines {first}-{last} of {total}. Call {READ} again with first_line {next} for more]\n"
        );
    } else if shown < total {
        result += &format!("[lines {first}-{last} of {total}]\n");
    }
    Ok(result)
}

/// The first of these, for a note, and how many others there are.
fn named(all: &[String]) -> String {
    let names = all[..all.len().min(NAMED)].join(", ");
    match all.len().saturating_sub(NAMED) {
        0 => names,
        more => format!("{names} and {more} more"),
    }
}

fn not_too_long(name: &str, text: &str) -> Result<(), String> {
    if text.chars().count() <= WRITTEN {
        return Ok(());
    }
    let then = match name {
        "text" => format!("Give the beginning, and add the rest with {EDIT} in the same reply"),
        _ => "Make several smaller changes in the same reply".to_owned(),
    };
    Err(format!(
        "{name} is longer than {WRITTEN} characters. {then}"
    ))
}

/// What a search found in the files that a model may see.
#[derive(Default)]
struct Lines {
    files: Vec<FileMatches>,
    /// Perhaps not searched to the end.
    unread: Vec<PathBuf>,
    /// Left out, as they are binary.
    skipped: Vec<PathBuf>,
    /// There were too many matches.
    cut_short: bool,
}

/// The arguments of a call, which are only known to have the right names.
struct Arguments(Map<String, Value>);

impl Arguments {
    fn of(call: &Call, allowed: &Allowed) -> Result<Self, Failure> {
        let tools = if is_opening(call) && allowed.has_boxes() {
            boxes::every()
        } else {
            allowed.tools()
        };
        match tools.iter().find(|tool| tool.name == call.name) {
            Some(tool) => Self::for_tool(call, tool),
            None => Err(allowed.missing(&call.name).into()),
        }
    }

    fn for_tool(call: &Call, tool: &Tool) -> Result<Self, Failure> {
        // Some models send nothing if there is nothing to say.
        let text = match call.arguments.trim() {
            "" => "{}",
            text => text,
        };
        let Ok(Value::Object(mut given)) = serde_json::from_str(text) else {
            return Err("the arguments must be a JSON object".to_owned().into());
        };
        given.retain(|_, value| !value.is_null());
        let known = &tool.parameters["properties"];
        if let Some(name) = given.keys().find(|name| known.get(name).is_none()) {
            let names = known.as_object().into_iter().flat_map(Map::keys);
            let names: Vec<_> = names.map(String::as_str).collect();
            let names = names.join(", ");
            return Err(format!("{} has no argument {name}. It has: {names}", call.name).into());
        }
        Ok(Self(given))
    }

    fn text(&self, name: &str) -> Result<Option<&str>, String> {
        let text = |value: &'_ Value| format!("{name} must be text, not {value}");
        let value = self.0.get(name);
        value
            .map(|value| value.as_str().ok_or_else(|| text(value)))
            .transpose()
    }

    /// All of a file, with LF at the end of each line.
    fn whole_text(&self) -> Result<String, String> {
        let text = self.text("text")?.ok_or("text is missing")?;
        not_too_long("text", text)?;
        Ok(with_line_ends(text, false))
    }

    fn needed(&self, name: &str) -> Result<&str, String> {
        let given = self.text(name)?.filter(|text| !text.is_empty());
        given.ok_or_else(|| format!("{name} is missing"))
    }

    /// An argument that `read` has to understand, if it is there.
    fn read<T>(
        &self,
        name: &str,
        what: &str,
        read: impl Fn(&Value) -> Option<T>,
    ) -> Result<Option<T>, String> {
        let value = self.0.get(name);
        let read = |value| read(value).ok_or_else(|| format!("{name} must be {what}, not {value}"));
        value.map(read).transpose()
    }

    fn number(&self, name: &str) -> Result<Option<usize>, String> {
        let read = |value: &Value| whole(value).filter(|n| (1.0..1e15).contains(n));
        let number = self.read(name, "a whole number of at least 1", read)?;
        Ok(number.map(|n| n as usize))
    }

    /// A whole number that may be negative.
    fn signed(&self, name: &str) -> Result<Option<i64>, String> {
        let read = |value: &Value| whole(value).filter(|n| n.abs() <= 1e10);
        let number = self.read(name, "a whole number", read)?;
        Ok(number.map(|n| n as i64))
    }

    fn flag(&self, name: &str) -> Result<bool, String> {
        let flag = self.read(name, "true or false", truth)?;
        Ok(flag.unwrap_or(false))
    }
}

/// A number from a model. Some send it as text.
fn number(value: &Value) -> Option<f64> {
    let text = || value.as_str()?.trim().parse().ok();
    value.as_f64().or_else(text)
}

/// The same for a whole one, which some send with a point.
fn whole(value: &Value) -> Option<f64> {
    number(value).filter(|n| n.fract() == 0.0)
}

/// The same for true and false.
fn truth(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(on) => Some(*on),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

/// A call in a few words.
fn label(call: &Call) -> String {
    const MOST: usize = 60;
    let short = |text: &str| match text.char_indices().nth(MOST) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    };
    let mut label = short(&call.name);
    let tools = boxes::every();
    let Some(tool) = tools.iter().find(|tool| tool.name == call.name) else {
        return label + &short(&servers::label(call));
    };
    let Ok(arguments) = Arguments::for_tool(call, tool) else {
        return label;
    };
    let text = |name| arguments.text(name).ok().flatten().map(short);
    if let Some(pattern) = text("pattern") {
        label += &format!(" \"{pattern}\"");
    }
    if let Some(path) = text("path") {
        label += &format!(" {path}");
    }
    for name in ["name", "date", "from", "to", "unit", "time_zone"] {
        if let Some(value) = text(name) {
            let word = if name == "to" { "to " } else { "" };
            label += &format!(" {word}{value}");
        }
    }
    for name in time::PARTS {
        if let Ok(Some(number)) = arguments.signed(name) {
            label += &format!(" {number:+} {name}");
        }
    }
    let first = arguments.number("first_line").ok().flatten();
    let count = arguments.number("line_count").ok().flatten();
    match (first, count) {
        (None, None) => {}
        (first, None) => label += &format!(", from line {}", first.unwrap_or(1)),
        (first, Some(count)) => {
            let first = first.unwrap_or(1);
            label += &format!(", lines {first}-{}", first + count - 1);
        }
    }
    if let Ok(Some(from)) = arguments.number("first_character") {
        label += &format!(", from character {from}");
    }
    label
}

#[cfg(test)]
pub(crate) mod tests;

//! The running editor: turns input and finished background work into changes.

mod dialog;
mod edges;
mod find;
mod menu;
mod messages;
mod preview;
mod settings;
mod tree;
mod workspace;

use std::collections::{HashSet, VecDeque};
use std::env;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use yoke_core::{Format, Motion, NextMatch, Rope, Selection, with_line_ends};
use yoke_syntax::Highlights;
use yoke_tui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use yoke_tui::ratatui::Frame;
use yoke_tui::ratatui::layout::Rect;
use yoke_tui::{
    Clipboard, ClipboardReply, Event, Field, Input, LineEnds, Session, Sheet, Theme, copyable,
    printable, send_to_terminal,
};
use yoke_workspace::{
    Contents, Copy, Fingerprint, LoadError, Loaded, SaveError, SearchEvent, Store, absolute_var,
};

use crate::approval::{self, Approval, Judge};
use crate::command::{Command, Key, Keymap, Movement, page};
use crate::config::{self, Files, Settings, expand};
use crate::dialogs;
use crate::disk::{self, Done, Id, Job, Keep, Opened, Save, Trash, Watched};
use crate::document::Document;
use crate::draw::{Places, Scene, draw};
use crate::last::is_passing;
use crate::prompt::{Action, FindBar, Item, List, PathField, Prompt, parse_line};
use crate::tools::{Limit, servers};
use crate::words::count;
use crate::{llm, themes, tries};
pub use dialog::{AttachedRow, Dialog, ROWS};
pub use edges::{Edges, Side, tree_moves};
use find::{Edits, Find, Key as FindKey};
pub use preview::{Page, Preview};
use settings::ConfigFile;
pub use tree::{Tree, below};
pub use workspace::{Results, Row};

/// How long to wait for the desktop's clipboard.
const PASTE_WAIT: Duration = Duration::from_secs(1);

/// Other programs may still be writing when the first report arrives.
const CHECK_AFTER: Duration = Duration::from_millis(100);

/// How long to ignore answers to a question that appears by itself, because
/// they may be text that the user was typing.
const UNEXPECTED: Duration = Duration::from_millis(500);

/// How long to wait for the last recovery copies when the program must end.
const LAST_COPIES: Duration = Duration::from_secs(10);

/// How long quitting waits for a change to the settings file, and for the
/// last location.
const LAST_SETTING: Duration = Duration::from_secs(2);

pub enum Message {
    Input(Input),
    Colours(Id, Highlights),
    Done(Done),
    Clipboard(ClipboardReply),
    KeepFailed(io::Error),
    Found(FindKey, Vec<Range<usize>>),
    /// The next match of the selection in a document.
    NextMatch(Id, NextMatch, Option<Selection>),
    Edits(Edits),
    Search(u64, SearchEvent),
    Preview(Id, Sheet),
    Dialog(Id, dialog::Update),
    Dialogs(dialogs::Done),
    /// An address that could not be opened.
    NoBrowser(String),
}

/// Rows for each step of the mouse wheel.
const WHEEL: isize = 3;

const SAVING: &str = "still saving: try again";
const NO_WRITER: &str = "the part of yoke that writes files has failed";
const NO_HOME: &str = "there is no home folder for settings";

/// Where key presses go, unless a prompt is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Editor,
    Tree,
    Preview,
    Results,
}

#[derive(Clone, Copy)]
enum Bar {
    Text,
    Preview,
}

/// The handle of a scroll bar that the mouse holds.
struct HeldBar {
    bar: Bar,
    document: Id,
    /// Which row of the handle.
    row: u16,
    /// Where the mouse was.
    y: u16,
}

/// The smallest window that everything is meant to fit in.
const SMALLEST: (u16, u16) = (80, 24);

/// Whether to ask the user for a larger window. It still works meanwhile.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Enlarge {
    No,
    Ask,
    /// It is still too small, but the user has seen the message.
    Asked,
}

/// Something that must arrive before more input is used.
enum Wait {
    Paste(Instant),
    /// The same for the message box of this dialog. The answer has this number.
    Take(u64, Id, Instant),
    /// The terminal has pasted this for the message box of this dialog, and it
    /// may be paths of files. The answer has this number.
    Paths(u64, Id, Instant, String),
    /// The terminal has pasted this, and tmux may know better what it was. It
    /// was for the message box of this dialog, if there is one.
    Original(Instant, String, Option<Id>),
    /// A right-click there waits to know whether there is something to paste.
    Menu(Instant, (u16, u16)),
    Open(u64),
    /// Keys typed after it are for the cursor that it adds, too.
    NextMatch,
    Restore,
    Themes,
    Dialogs,
    Models,
}

/// Documents being saved, closed or both, one after another.
struct Flow {
    documents: Vec<Id>,
    /// Save without asking.
    save_all: bool,
    discarded: Vec<Id>,
    then: Then,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Then {
    Nothing,
    Close,
    Quit,
}

pub struct App {
    pub documents: Vec<Document>,
    pub current: usize,
    pub prompt: Option<Prompt>,
    pub notice: String,
    settings: Settings,
    /// The settings file as it was last read or written.
    settings_seen: Result<Option<String>, String>,
    /// What it said when it was last valid.
    settings_in_file: Settings,
    /// When to read the settings file again.
    settings_due: Option<Instant>,
    /// Changes on their way to the settings file.
    settings_changing: usize,
    /// Exports on their way to their files.
    exporting: usize,
    /// Threads that end what tool servers keep for closed dialogs.
    ending: Vec<JoinHandle<()>>,
    theme: Theme,
    /// The file of the theme that the settings name, even if it is not valid.
    theme_file: Option<PathBuf>,
    /// Why that theme is not in use.
    theme_error: Option<String>,
    /// The last theme that was asked for.
    theme_asked: Option<settings::Asked>,
    /// When to read the theme file again.
    theme_due: Option<Instant>,
    keys: Keymap,
    files: Files,
    clipboard: Clipboard,
    /// Questions that the clipboard has not answered yet.
    clipboard_asked: usize,
    sender: Sender<Message>,
    disk: Sender<Job>,
    keeper: Option<Sender<Keep>>,
    /// Keeps dialogs. None if there is no folder for them.
    dialogs: Option<Sender<dialogs::Job>>,
    /// yoke's own files, which no model may see.
    private: Vec<PathBuf>,
    /// The last tabs of each sort that were in front.
    last_file: Option<Id>,
    last_dialog: Option<Id>,
    /// Paths still to be opened.
    to_open: VecDeque<PathBuf>,
    /// The user has not done anything yet.
    starting: bool,
    /// What is being opened is from an earlier start.
    reopening: bool,
    /// The last location may still be on its way to its file.
    remembering: bool,
    /// Where other programs have their temporary files.
    temporary: Vec<PathBuf>,
    wait: Option<Wait>,
    held: VecDeque<Event>,
    flow: Option<Flow>,
    /// Copies left by editors that have ended.
    copies: Vec<Copy>,
    /// Who approves what a model does, in every dialog.
    approval: Approval,
    /// What the settings said about that when they were last read.
    approval_set: Approval,
    /// How many steps a question may have, in every dialog. None for no limit.
    limit: Limit,
    /// How much all images of a dialog may have, in bytes of base64.
    most_images: usize,
    /// What yolo mode took the place of.
    before_yolo: Approval,
    judge: Judge,
    /// Where files go that a model deletes.
    trash: Trash,
    /// How long that may take.
    patience: Duration,
    /// The first pause before a server is asked again.
    pause: Duration,
    places: Places,
    pub focus: Focus,
    find: Find,
    pub results: Option<Results>,
    pub tree: Option<Tree>,
    destination: Option<workspace::Destination>,
    dragging: bool,
    /// The mouse selects in the messages of a dialog.
    selecting: bool,
    held_bar: Option<HeldBar>,
    /// Of the tree, and between a text and its preview.
    edges: Edges,
    redraw: bool,
    enlarge: Enlarge,
    last_id: u64,
    pub quit: bool,
    /// Ended from outside, so unsaved text must stay in its copies.
    stopped: bool,
    /// When a question appeared that the user did not ask for.
    asked_at: Option<Instant>,
}

pub struct Setup {
    pub paths: Vec<PathBuf>,
    pub files: Files,
    /// The text of each file, none if there is no file, or why it cannot be read.
    pub settings_text: Result<Option<String>, String>,
    pub keys_text: Result<Option<String>, String>,
    pub store: io::Result<Store>,
    /// Files in these folders are not opened again at the next start.
    pub temporary: Vec<PathBuf>,
}

impl App {
    pub fn new(setup: Setup, clipboard: Clipboard, sender: Sender<Message>) -> Self {
        let mut notice = String::new();
        let settings_seen = setup.settings_text;
        let settings = settings_seen.clone().and_then(|text| {
            let parse = |text: String| config::parse_settings(&text);
            text.map_or(Ok(Settings::default()), parse)
        });
        let settings = settings.unwrap_or_else(|error| {
            notice = format!("default settings used: {error}");
            Settings::default()
        });
        let found = themes::find(setup.files.themes.as_deref(), &settings.theme);
        let theme_error = found.theme.as_ref().err().cloned();
        if let Some(error) = &theme_error {
            notice = settings::theme_notice(&settings.theme, error);
        }
        let keys = setup.keys_text.and_then(|text| {
            let parse = |text: String| config::parse_keys(&text);
            text.map_or(Ok(Keymap::default()), parse)
        });
        let keys = keys.unwrap_or_else(|error| {
            notice = format!("default keys used: {error}");
            Keymap::default()
        });
        let store = match setup.store {
            Ok(store) => Some(store),
            Err(error) => {
                notice = format!("unsaved text will NOT be kept after a crash: {error}");
                None
            }
        };
        let last = store.as_ref().filter(|_| setup.paths.is_empty());
        let last = last.and_then(Store::last_location);
        let done = sender.clone();
        let failed = sender.clone();
        let disk = disk::start_disk(store.clone(), move |d| {
            let _ = done.send(Message::Done(d));
        });
        let kept = sender.clone();
        let dialogs = store.as_ref().map(|store| {
            dialogs::start(store.folder().join("dialogs"), move |done| {
                let _ = kept.send(Message::Dialogs(done));
            })
        });
        let state = store.as_ref().map(|store| store.folder());
        let private = llm::private(setup.files.folder.as_deref(), state);
        let keeper = store.map(|store| {
            disk::start_keeper(store, move |error| {
                let _ = failed.send(Message::KeepFailed(error));
            })
        });
        let mut app = Self {
            documents: Vec::new(),
            current: 0,
            prompt: None,
            notice,
            settings_in_file: settings.clone(),
            settings,
            settings_seen,
            settings_due: None,
            theme: found.theme.map_or(Theme::TERMINAL, |theme| *theme),
            theme_file: found.file,
            theme_error,
            theme_asked: None,
            theme_due: None,
            settings_changing: 0,
            exporting: 0,
            ending: Vec::new(),
            keys,
            files: setup.files,
            clipboard,
            clipboard_asked: 0,
            sender,
            disk,
            keeper,
            dialogs,
            private,
            last_file: None,
            last_dialog: None,
            to_open: setup.paths.into(),
            starting: true,
            reopening: false,
            remembering: false,
            temporary: setup.temporary,
            wait: None,
            held: VecDeque::new(),
            flow: None,
            copies: Vec::new(),
            approval: Approval::Settings,
            approval_set: Approval::Settings,
            limit: Limit::default(),
            most_images: llm::Common::default().images,
            before_yolo: Approval::Settings,
            judge: approval::judge(),
            trash: Arc::new(yoke_workspace::tree::trash),
            patience: approval::PATIENCE,
            pause: tries::PAUSE,
            places: Places::default(),
            focus: Focus::Editor,
            find: Find::default(),
            results: None,
            tree: None,
            destination: None,
            dragging: false,
            selecting: false,
            held_bar: None,
            edges: Edges::default(),
            redraw: false,
            enlarge: Enlarge::No,
            last_id: 0,
            quit: false,
            stopped: false,
            asked_at: None,
        };
        app.add_untitled(Rope::new());
        app.send(Job::FindCopies);
        app.watch();
        match last {
            Some(path) => app.open_as(path, false, true),
            None => app.open_next(),
        }
        app
    }

    pub fn run(&mut self, session: &mut Session, messages: &Receiver<Message>) -> io::Result<()> {
        while !self.quit {
            if std::mem::take(&mut self.redraw) {
                session.redraw()?;
            }
            session.0.draw(|frame| self.draw(frame))?;
            self.ask_for_colours();
            self.ask_for_preview();
            self.ask_for_dialog();
            // Waits without using the processor, then handles all that is ready.
            if let Some(first) = self.next(messages)? {
                self.handle(first);
                for message in messages.try_iter() {
                    self.handle(message);
                }
            }
            self.tick(Instant::now());
        }
        Ok(())
    }

    /// The next message, or none if it is time to do something.
    pub fn next(&self, messages: &Receiver<Message>) -> io::Result<Option<Message>> {
        let Some(deadline) = self.deadline() else {
            return messages.recv().map(Some).map_err(io::Error::other);
        };
        let left = deadline.saturating_duration_since(Instant::now());
        match messages.recv_timeout(left) {
            Ok(message) => Ok(Some(message)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(error) => Err(io::Error::other(error)),
        }
    }

    pub fn draw(&mut self, frame: &mut Frame) {
        for document in &mut self.documents {
            document.view.wrap = self.settings.soft_wrap || document.dialog.is_some();
            document.view.tab = self.settings.tab_width;
        }
        let (width, height) = SMALLEST;
        let area = frame.area();
        if area.width >= width && area.height >= height {
            self.enlarge = Enlarge::No;
        } else if self.enlarge == Enlarge::No {
            self.enlarge = Enlarge::Ask;
        }
        let request = match self.enlarge {
            Enlarge::Ask => format!(" window too small: enlarge to {width}x{height} "),
            _ => String::new(),
        };
        let found = self.marked();
        let summary = self.find_summary();
        let drag = self.tree.as_ref().and_then(Tree::drag_status);
        let notice = drag.unwrap_or(&self.notice).to_owned();
        let workspace = self.root();
        self.places = draw(
            frame,
            Scene {
                found: &found,
                summary: &summary,
                focus: self.focus,
                tree: self.tree.as_mut().filter(|tree| tree.visible),
                results: self.results.as_mut(),
                edges: &self.edges,
                documents: &mut self.documents,
                current: self.current,
                prompt: self.prompt.as_mut(),
                notice: &notice,
                workspace: workspace.as_deref(),
                request: &request,
                theme: &self.theme,
            },
        );
    }

    pub fn ask_for_colours(&mut self) {
        if !self.document().ask_for_colours() {
            self.notice = "highlighting stopped".into();
        }
    }

    // ---- time ----

    fn deadline(&self) -> Option<Instant> {
        let paste = match self.wait {
            Some(
                Wait::Paste(until)
                | Wait::Take(_, _, until)
                | Wait::Paths(_, _, until, _)
                | Wait::Menu(until, _)
                | Wait::Original(until, ..),
            ) => Some(until),
            _ => None,
        };
        let documents = self.documents.iter();
        let documents = documents
            .flat_map(|d| {
                // Also if another tab is in front.
                let reading = d.dialog.as_ref().and_then(|d| d.reading_until());
                [d.keep_due(), d.check_due, reading]
            })
            .flatten();
        let tree = self.tree.as_ref().and_then(Tree::due);
        let scroll = self.tree.as_ref().and_then(Tree::scroll_due);
        let dialog = self.documents[self.current].dialog.as_ref();
        let dialog = dialog.and_then(|dialog| dialog.due());
        let others = [
            paste,
            tree,
            scroll,
            self.settings_due,
            self.theme_due,
            dialog,
        ];
        documents.chain(others.into_iter().flatten()).min()
    }

    pub fn tick(&mut self, now: Instant) {
        if let Some(Wait::Paste(until)) = self.wait
            && until <= now
        {
            self.paste(None);
        }
        if matches!(self.wait, Some(Wait::Original(until, ..)) if until <= now) {
            self.paste_original(None);
        }
        self.end_slow_reading(now);
        if let Some(Wait::Menu(until, at)) = self.wait
            && until <= now
        {
            self.open_text_menu(at, menu::Answer::Late);
        }
        let tree = self.tree.as_ref().and_then(Tree::due);
        if tree.is_some_and(|due| due <= now) {
            self.refresh_stale();
        }
        self.scroll_while_dragging(now);
        self.read_settings(now);
        self.read_theme(now);
        for i in 0..self.documents.len() {
            let document = &mut self.documents[i];
            document.notice_edits(now);
            if document.keep_due().is_some_and(|due| due <= now) {
                self.keep(i);
            }
            let document = &mut self.documents[i];
            if document.check_due.is_some_and(|due| due <= now) {
                document.check_due = None;
                self.check(i);
            }
        }
    }

    // ---- recovery copies ----

    /// Brings the recovery copy of a document up to date.
    fn keep(&mut self, index: usize) {
        let document = &mut self.documents[index];
        document.copy_is_current();
        let Some(keeper) = &self.keeper else { return };
        let contents = document.buffer.contents();
        // A copy only has the text, and not what is attached.
        let nothing = document.dialog.is_some() && document.is_empty();
        if nothing || !document.modified() {
            if document.kept.take().is_some() {
                let _ = keeper.send(Keep::Remove { id: document.id });
            }
        } else if document.kept != Some(contents) {
            document.kept = Some(contents);
            let _ = keeper.send(Keep::Text {
                id: document.id,
                details: document.details(),
                text: document.buffer.rope().clone(),
            });
        }
    }

    /// Copies all unsaved text, because the program is about to end.
    pub fn keep_all(&mut self) {
        for i in 0..self.documents.len() {
            self.keep(i);
            self.end_dialog(i);
        }
        self.finish_keeping();
    }

    fn finish_keeping(&self) {
        let (done, finished) = channel();
        if let Some(keeper) = &self.keeper
            && keeper.send(Keep::Finish(done)).is_ok()
        {
            let _ = finished.recv_timeout(LAST_COPIES);
        }
        let (done, finished) = channel();
        if self.keep_dialogs(dialogs::Job::Finish(done)) {
            let _ = finished.recv_timeout(LAST_COPIES);
        }
        servers::finish(&self.ending);
    }

    /// Ends. Unless stopped from outside, everything was saved or discarded.
    pub fn close(mut self) {
        for i in 0..self.documents.len() {
            self.end_dialog(i);
        }
        for document in &self.documents {
            if let Some(keeper) = &self.keeper
                && !self.stopped
            {
                let _ = keeper.send(Keep::Remove { id: document.id });
            }
        }
        self.finish_keeping();
        if (self.settings_changing > 0 || self.remembering) && !self.stopped {
            let (done, finished) = channel();
            self.send(Job::Finish(done));
            let _ = finished.recv_timeout(LAST_SETTING);
        }
        self.clipboard.close();
    }

    // ---- documents ----

    fn document(&mut self) -> &mut Document {
        &mut self.documents[self.current]
    }

    fn index(&self, id: Id) -> Option<usize> {
        self.documents.iter().position(|d| d.id == id)
    }

    /// The tab of a file, if it is open.
    fn index_of(&self, path: &Path) -> Option<usize> {
        let mut all = self.documents.iter();
        all.position(|d| d.path.as_deref() == Some(path))
    }

    /// The workspace's folder, if one is open.
    fn root(&self) -> Option<PathBuf> {
        self.tree.as_ref().map(|tree| tree.root.clone())
    }

    fn send(&self, job: Job) {
        // The thread only ends if it fails, and then saving must not be silent.
        // Dropping the sender here would lose that, so `save` checks.
        let _ = self.disk.send(job);
    }

    fn add(&mut self, mut document: Document) {
        document.follow = true;
        if self.documents.len() == 1 && self.documents[0].is_unused() {
            self.documents.clear();
            self.current = 0;
            self.documents.push(document);
        } else {
            self.current = (self.current + 1).min(self.documents.len());
            self.documents.insert(self.current, document);
        }
        self.start_painter(self.current);
        self.watch();
    }

    fn add_untitled(&mut self, text: Rope) {
        self.last_id += 1;
        let mut document = Document::new(self.last_id, text, self.settings.indent);
        let used = |n: usize| {
            let mut all = self.documents.iter();
            all.any(|d| d.path.is_none() && d.number == n)
        };
        document.number = (1..).find(|&n| !used(n)).unwrap_or(1);
        // One that is asked for is wanted, even beside another empty one.
        self.current = (self.current + 1).min(self.documents.len());
        self.documents.insert(self.current, document);
    }

    fn start_painter(&mut self, index: usize) {
        let document = &mut self.documents[index];
        let (id, sender) = (document.id, self.sender.clone());
        document.set_painter(document.language().map(|language| {
            yoke_syntax::spawn(language, move |colours| {
                let _ = sender.send(Message::Colours(id, colours));
            })
        }));
    }

    fn watch(&self) {
        let files = self.documents.iter().filter_map(|d| d.path.clone());
        let folders = self.tree.as_ref().map_or(HashSet::new(), Tree::folders);
        self.send(Job::Watch(Watched {
            files: files
                .chain(self.files.settings.clone())
                .chain(self.theme_file.clone())
                .collect(),
            folders,
        }));
    }

    fn show(&mut self, index: usize) {
        self.current = index;
        // Watching can miss changes, and ends if the folder is deleted.
        self.check(index);
        self.watch();
    }

    fn check(&mut self, index: usize) {
        let document = &mut self.documents[index];
        if document.saving.is_some() {
            document.check_due = Some(Instant::now() + CHECK_AFTER);
            return;
        }
        if let Some(path) = document.path.clone() {
            let (id, known) = (document.id, document.print);
            self.send(Job::Check { id, path, known });
        }
    }

    // ---- messages ----

    pub fn handle(&mut self, message: Message) {
        match message {
            Message::Input(Input::Resized) => {}
            Message::Input(Input::Stop) => {
                self.keep_all();
                self.stopped = true;
                self.quit = true;
            }
            Message::Input(Input::Event(event)) => self.input(event),
            Message::Colours(id, colours) => {
                if let Some(i) = self.index(id)
                    && self.documents[i].buffer.version() == colours.version
                {
                    self.documents[i].colours = colours;
                }
            }
            Message::Clipboard(reply) => match reply {
                ClipboardReply::Copied(result) => self.notice = result,
                ClipboardReply::SendToTerminal(text) => {
                    self.notice = match send_to_terminal(&text) {
                        Ok(()) => "copy sent to terminal".into(),
                        Err(error) => format!("copied inside yoke only: {error}"),
                    };
                }
                ClipboardReply::Desktop(text) => {
                    self.clipboard_asked -= 1;
                    // Otherwise it answers an earlier question.
                    let last = self.clipboard_asked == 0;
                    match self.wait {
                        Some(Wait::Paste(_)) if last => self.paste(text),
                        Some(Wait::Menu(_, at)) if last => {
                            self.open_text_menu(at, menu::Answer::Text(text));
                        }
                        _ => {}
                    }
                }
                ClipboardReply::Taken(number, taken) => self.taken(number, taken),
                ClipboardReply::Original(text) => {
                    self.clipboard_asked -= 1;
                    let last = self.clipboard_asked == 0;
                    if last && matches!(self.wait, Some(Wait::Original(..))) {
                        self.paste_original(text);
                    }
                }
            },
            Message::KeepFailed(error) => {
                self.notice = format!("unsaved text could not be copied for recovery: {error}");
                // Do not believe that there is a copy, so that the next edit tries again.
                for document in &mut self.documents {
                    document.kept = None;
                }
            }
            Message::Done(done) => self.done(done),
            Message::Found(key, ranges) => self.found(key, ranges),
            Message::NextMatch(id, search, found) => self.next_match_found(id, &search, found),
            Message::Preview(id, sheet) => self.previewed(id, sheet),
            Message::Dialog(id, update) => self.dialog_update(id, update),
            Message::Dialogs(done) => self.dialogs_done(done),
            Message::NoBrowser(address) => {
                self.notice = format!("no browser here for {}", printable(&address));
            }
            Message::Search(number, event) => self.search_event(number, event),
            Message::Edits(edits) if edits.workspace.is_some() => self.workspace_edits(edits),
            Message::Edits(edits) => {
                self.notice = match self.apply_edits(edits) {
                    Ok(0) => "nothing to replace".into(),
                    Ok(number) => {
                        let what = count(number, "match", "matches");
                        format!("replaced {what}")
                    }
                    Err(why) => format!("nothing replaced: {why}"),
                };
            }
        }
        self.refresh_matches();
        self.open_next();
        self.ask_about_tools(false);
        let document = &self.documents[self.current];
        if document.dialog.is_some() {
            self.last_dialog = Some(document.id);
        } else {
            self.last_file = Some(document.id);
        }
        if self.focus == Focus::Preview && self.document().page().is_none() {
            self.focus = Focus::Editor;
        }
        if self.prompt.is_some() {
            self.stop_tree_drag();
            self.let_go();
        }
        self.release();
    }

    /// Uses the input that was held back, as far as possible.
    fn release(&mut self) {
        while self.wait.is_none()
            && !self.quit
            && let Some(event) = self.held.pop_front()
        {
            self.event(event);
            self.open_next();
        }
    }

    fn done(&mut self, done: Done) {
        match done {
            Done::Opened {
                request,
                path,
                result,
            } => {
                // The user may have stopped waiting for it.
                if !matches!(self.wait, Some(Wait::Open(r)) if r == request) {
                    return;
                }
                self.wait = None;
                self.opened(path, result);
            }
            Done::Reloaded {
                id,
                path,
                contents,
                result,
            } => self.reloaded(id, &path, contents, result),
            Done::Saved {
                id,
                contents,
                path,
                result,
                save_as,
            } => self.saved(id, contents, path, result, save_as),
            Done::Exported { path, text, result } => self.exported(&path, text, result),
            Done::SavedAll {
                dialog,
                number,
                made,
                result,
            } => self.saved_all(dialog, number, &made, result),
            Done::Checked {
                id,
                path,
                known,
                found,
            } => self.checked(id, &path, known, found),
            Done::Completed { typed, names } => {
                if let Some(path) = self.prompt.as_mut().and_then(Prompt::path_mut) {
                    if names.is_empty() {
                        self.notice = "nothing to complete".into();
                    }
                    path.complete(&typed, names);
                }
            }
            Done::Copies(copies) => {
                self.copies = copies;
                if !self.copies.is_empty() && self.notice.is_empty() {
                    self.notice = format!(
                        "{} with unsaved text: use {} in the palette ({})",
                        count(self.copies.len(), "recovery copy", "recovery copies"),
                        Command::Recover.title(),
                        self.keys.keys(Command::Palette)
                    );
                }
            }
            Done::Claimed { id, copy, result } => {
                self.wait = None;
                self.claimed(id, copy, result);
            }
            Done::FoldersChanged(folders) => self.folders_changed(folders),
            Done::Listed { folder, result } => self.listed(folder, result),
            Done::Tree { job, result } => self.tree_changed(job, result),
            Done::Replaced { number, report } => {
                if self.results.as_ref().is_some_and(|r| r.number == number) {
                    self.replaced(Some(report));
                }
            }
            Done::Theme {
                request,
                name,
                found,
            } => self.theme_found(request, name, found),
            Done::Themes(names) => {
                // The user may have stopped waiting for them.
                if matches!(self.wait, Some(Wait::Themes)) {
                    self.wait = None;
                    self.choose_theme(names);
                }
            }
            Done::Settings(read) => self.settings_read(read),
            Done::SettingChanged { notice, result } => self.setting_changed(&notice, result),
            Done::Changed(paths) => {
                let due = Some(Instant::now() + CHECK_AFTER);
                for document in &mut self.documents {
                    if document.path.as_ref().is_some_and(|p| paths.contains(p)) {
                        document.check_due = due;
                    }
                }
                if self
                    .files
                    .settings
                    .as_ref()
                    .is_some_and(|p| paths.contains(p))
                {
                    self.settings_due = due;
                }
                if self.theme_file.as_ref().is_some_and(|p| paths.contains(p)) {
                    self.theme_due = due;
                }
            }
        }
    }

    // ---- opening ----

    fn open_next(&mut self) {
        if self.wait.is_none()
            && self.prompt.is_none()
            && let Some(path) = self.to_open.pop_front()
        {
            self.open(path, false);
        }
    }

    fn open(&mut self, path: PathBuf, accept_binary: bool) {
        self.open_as(path, accept_binary, false);
    }

    /// `again` is for what was open at an earlier start, and must still exist.
    fn open_as(&mut self, path: PathBuf, accept_binary: bool, again: bool) {
        self.reopening = again;
        self.last_id += 1;
        let request = self.last_id;
        let template = self.config_file(&path).map(|file| match file {
            ConfigFile::Settings => self.settings.file(),
            ConfigFile::Keys => config::keys_template(),
            ConfigFile::Llm => llm::TEMPLATE.to_owned(),
            ConfigFile::Theme(_) => themes::template(),
        });
        self.send(Job::Open {
            request,
            path,
            open: self.other_paths(None),
            accept_binary,
            must_exist: again,
            template,
        });
        self.wait = Some(Wait::Open(request));
    }

    /// Opens this again at the next start, if no file or folder is given then.
    fn remember(&mut self, path: PathBuf) {
        self.remembering = true;
        self.send(Job::Remember(path));
    }

    /// The same for a file, unless a workspace is open: that is worth more.
    fn remember_file(&mut self, path: &Path) {
        if self.tree.is_none()
            && !is_passing(path, &self.temporary)
            && self.config_file(path).is_none()
        {
            self.remember(path.to_owned());
        }
    }

    fn other_paths(&self, except: Option<Id>) -> Vec<PathBuf> {
        let others = self.documents.iter().filter(|d| Some(d.id) != except);
        others.filter_map(|d| d.path.clone()).collect()
    }

    fn opened(&mut self, path: PathBuf, result: Opened) {
        match result {
            Opened::Folder => self.open_folder(path),
            Opened::Already => {
                if let Some(index) = self.index_of(&path) {
                    self.show(index);
                    self.focus = Focus::Editor;
                    self.arrive();
                    if self.documents[index].print != Fingerprint::Absent {
                        self.remember_file(&path);
                    }
                }
            }
            Opened::Binary => {
                self.ask(
                    format!("{} looks like a binary file.", shown(&path)),
                    vec![('o', "Open anyway", Action::OpenBinary(path))],
                );
            }
            // The user did not ask for this, so other messages matter more.
            Opened::Failed(_) if self.reopening && !self.notice.is_empty() => {}
            Opened::Failed(error) => {
                self.notice = format!("cannot open {}: {error}", shown(&path));
            }
            Opened::Loaded {
                loaded,
                format,
                copies,
                template,
            } => {
                if self.index_of(&path).is_some() {
                    // A model has changed it meanwhile.
                    self.opened(path, Opened::Already);
                    return;
                }
                self.last_id += 1;
                let id = self.last_id;
                if loaded.print == Fingerprint::Absent && !template && self.notice.is_empty() {
                    self.notice = "new file".into();
                }
                if loaded.print != Fingerprint::Absent {
                    self.remember_file(&path);
                }
                let document = self.loaded(id, path, *loaded, format);
                self.add(document);
                self.focus = Focus::Editor;
                self.arrive();
                self.offer(copies, id);
            }
        }
    }

    fn loaded(&self, id: Id, path: PathBuf, loaded: Loaded, format: Format) -> Document {
        let mut document = Document::new(id, loaded.text.clone(), self.settings.indent);
        document.describe(&loaded, format);
        document.path = Some(path);
        document
    }

    /// Offers the newest copy of a document that was just opened.
    fn offer(&mut self, copies: Vec<Copy>, id: Id) {
        let Some(copy) = copies.into_iter().next() else {
            return;
        };
        let age = age(copy.written);
        let question = match copy.details.contents {
            Contents::Text => format!("Unsaved text from {age} was found."),
            Contents::Previous => {
                format!("A save was interrupted {age}. The file's contents before it were kept.")
            }
        };
        self.ask(
            question,
            vec![
                ('r', "Restore", Action::Restore(Some(id), copy.clone())),
                ('d', "Delete it", Action::DeleteCopy(copy)),
            ],
        );
    }

    fn claimed(&mut self, id: Option<Id>, copy: Copy, result: io::Result<(PathBuf, Rope)>) {
        self.copies.retain(|c| c.file != copy.file);
        let (file, text) = match result {
            Ok(found) => found,
            Err(error) => {
                self.notice = format!("cannot restore: {error}");
                return;
            }
        };
        let index = match id {
            Some(id) => self.index(id),
            None => {
                self.add_untitled(Rope::new());
                Some(self.current)
            }
        };
        let Some(index) = index else {
            // Its tab was closed meanwhile. Leave the copy for the next time.
            return;
        };
        self.current = index;
        self.focus = Focus::Editor;
        let document = &mut self.documents[index];
        document.buffer.replace_all(&text);
        document.bom = copy.details.bom;
        document.lossy = false;
        document.follow = true;
        if id.is_none() {
            document.lay_out(Format::of(&text));
        }
        let same = document.print.same_text(&copy.details.print);
        self.notice = if id.is_none() || same {
            "unsaved text restored".into()
        } else {
            "unsaved text restored. The file has changed since then".into()
        };
        document.kept = Some(document.buffer.contents());
        if let Some(keeper) = &self.keeper {
            let id = document.id;
            let _ = keeper.send(Keep::Adopt { id, file });
        }
    }

    fn list_copies(&mut self) {
        if self.copies.is_empty() {
            self.notice = "there is no unsaved text to recover".into();
            return;
        }
        let item = |copy: &Copy| match &copy.details.path {
            Some(path) => Item {
                title: shown(path),
                note: age(copy.written),
                action: match self.index_of(path) {
                    Some(index) => Action::Restore(Some(self.documents[index].id), copy.clone()),
                    // The copy is offered again once its file is open.
                    None => Action::OpenFile(path.clone()),
                },
            },
            None => Item {
                title: "untitled".into(),
                note: age(copy.written),
                action: Action::Restore(None, copy.clone()),
            },
        };
        let items = self.copies.iter().map(item).collect();
        self.prompt = Some(Prompt::List(List::new("Recover", items)));
    }

    // ---- changes on disk ----

    fn checked(&mut self, id: Id, path: &Path, known: Fingerprint, found: Fingerprint) {
        let Some(index) = self.index(id) else { return };
        let document = &mut self.documents[index];
        if document.path.as_deref() != Some(path) {
            // Renamed meanwhile, so this says nothing about its file.
            self.check(index);
            return;
        }
        if document.print != known || document.saving.is_some() {
            return;
        }
        if found.same_text(&known) {
            document.print = found;
            return;
        }
        if found == Fingerprint::Absent {
            self.file_deleted(index);
            return;
        }
        let contents = document.buffer.contents();
        if document.saved == Some(contents) {
            self.reload(index);
        } else {
            document.conflict = true;
            document.gone = false;
        }
    }

    fn file_deleted(&mut self, index: usize) {
        let document = &mut self.documents[index];
        document.file_deleted(Instant::now());
        self.notice = format!("{} was deleted on disk", document.name());
    }

    fn reload(&mut self, index: usize) {
        let document = &self.documents[index];
        match document.path.clone() {
            Some(path) => self.send(Job::Reload {
                id: document.id,
                path,
                contents: document.buffer.contents(),
            }),
            None => self.notice = "this text has no file yet".into(),
        }
    }

    fn reloaded(
        &mut self,
        id: Id,
        path: &Path,
        contents: u64,
        result: Result<(Loaded, Format), LoadError>,
    ) {
        let Some(index) = self.index(id) else { return };
        let document = &mut self.documents[index];
        if document.path.as_deref() != Some(path) {
            // Renamed meanwhile. Do not lose what was typed since.
            if document.buffer.contents() == contents && document.saving.is_none() {
                self.reload(index);
            } else {
                self.check(index);
            }
            return;
        }
        let name = document.name();
        let (loaded, format) = match result {
            Ok(loaded) => loaded,
            Err(error) => {
                document.conflict = true;
                self.notice = format!("cannot reload {name}: {error}");
                return;
            }
        };
        if document.saving.is_some() {
            return;
        }
        if document.buffer.contents() != contents {
            // Edited meanwhile.
            document.conflict = true;
            return;
        }
        if loaded.print == Fingerprint::Absent {
            self.file_deleted(index);
            return;
        }
        document.buffer.replace_all(&loaded.text);
        document.saved = Some(document.buffer.contents());
        document.describe(&loaded, format);
        document.gone = false;
        document.conflict = false;
        document.keep_soon(Instant::now());
        // What changed there has its own message.
        if !self.is_settings(path) {
            self.notice = format!("{name} was reloaded");
        }
    }

    // ---- saving ----

    fn save(&mut self, index: usize) {
        let document = &mut self.documents[index];
        let Some(path) = document.path.clone() else {
            self.current = index;
            self.ask_where();
            return;
        };
        if self.refuse_lossy(index) {
            return;
        }
        let document = &mut self.documents[index];
        if document.saving.is_some() {
            document.save_again = true;
            return;
        }
        let expected = document.print;
        self.start_save(index, path, expected, false);
    }

    /// A lossy document would replace what could not be read.
    fn refuse_lossy(&mut self, index: usize) -> bool {
        let lossy = self.documents[index].lossy;
        if lossy {
            self.flow = None;
            self.notice = "not saved: the bytes that are not valid UTF-8 would be lost".into();
        }
        lossy
    }

    fn start_save(&mut self, index: usize, path: PathBuf, expected: Fingerprint, save_as: bool) {
        let others = save_as.then(|| self.other_paths(Some(self.documents[index].id)));
        let workspace = self.root();
        let document = &mut self.documents[index];
        // Undo can then come back to exactly what was saved.
        document.buffer.end_step();
        let contents = document.buffer.contents();
        document.saving = Some(contents);
        let own = document.path.clone().map(|path| (path, document.print));
        let job = Job::Save(Save {
            id: document.id,
            contents,
            path,
            text: document.buffer.rope().clone(),
            bom: document.bom,
            expected,
            others,
            own,
            workspace,
        });
        if self.disk.send(job).is_err() {
            document.saving = None;
            self.cannot_write();
        }
    }

    /// The file that the user has typed, or says why it cannot be one.
    fn named(&mut self, path: &PathField) -> Option<PathBuf> {
        let text = path.field.text();
        if text.is_empty() || text.ends_with('/') {
            self.notice = "not saved: the file needs a name".into();
            self.flow = None;
            return None;
        }
        Some(expand(&text))
    }

    fn not_saved(&mut self, path: &Path, error: &SaveError) {
        self.flow = None;
        self.notice = format!("NOT saved: {}: {error}", shown(path));
    }

    /// Something else is where the user wants to save.
    fn exists_already(&mut self, path: &Path, overwrite: Action) {
        let question = format!("{} already exists.", shown(path));
        self.ask(question, vec![('o', "Overwrite it", overwrite)]);
    }

    fn cannot_write(&mut self) {
        self.flow = None;
        self.notice = format!("NOT saved: {NO_WRITER}");
    }

    fn ask_where(&mut self) {
        let document = self.document();
        let id = document.id;
        let start = match &document.path {
            Some(path) => shown(path),
            None => shown_folder(&env::current_dir().unwrap_or_default()),
        };
        self.ask_where_from(id, &start);
    }

    fn ask_where_from(&mut self, id: Id, start: &str) {
        self.prompt = Some(Prompt::SaveAs(id, PathField::new("Save as", start)));
    }

    fn saved(
        &mut self,
        id: Id,
        contents: u64,
        path: PathBuf,
        result: Result<Fingerprint, SaveError>,
        save_as: bool,
    ) {
        let Some(index) = self.index(id) else { return };
        let document = &mut self.documents[index];
        document.saving = None;
        let again = std::mem::take(&mut document.save_again);
        let moved_from = document.moved_from.take();
        match result {
            Ok(print) => {
                let moved = document.path.as_ref() != Some(&path);
                let new = document.print == Fingerprint::Absent;
                document.print = print;
                document.saved = Some(contents);
                document.gone = false;
                document.conflict = false;
                document.path = Some(path.clone());
                // What was typed meanwhile needs a copy that knows this file.
                document.copy_is_outdated();
                self.notice = format!("saved {}", shown(&path));
                self.keep(index);
                if moved {
                    self.start_painter(index);
                    self.watch();
                }
                // Not at each save: another yoke may have opened something since.
                if moved || new {
                    self.remember_file(&path);
                }
                self.apply_config(index, &path);
                if again && self.documents[index].modified() {
                    self.save(index);
                }
                self.advance();
            }
            Err(SaveError::Changed(Fingerprint::Absent))
                if !save_as && moved_from.as_ref() == Some(&path) =>
            {
                // Renamed just before the save, so save it where it is now.
                self.save(index);
            }
            Err(SaveError::Changed(Fingerprint::Absent)) => {
                // Deleted. There is nothing to overwrite.
                self.start_save(index, path, Fingerprint::Absent, false);
            }
            Err(SaveError::Changed(found)) => {
                self.current = index;
                let overwrite = Action::Overwrite(id, path.clone(), found);
                let own = self.documents[index].path.as_ref() == Some(&path);
                if save_as || !own {
                    self.exists_already(&path, overwrite);
                    return;
                }
                self.documents[index].conflict = true;
                self.ask(
                    format!("{} was changed by another program.", shown(&path)),
                    vec![
                        ('o', "Overwrite it", overwrite),
                        ('r', "Reload it, losing your changes", Action::Reload(id)),
                    ],
                );
            }
            Err(error) => self.not_saved(&path, &error),
        }
    }

    fn apply_config(&mut self, index: usize, path: &Path) {
        let Some(file) = self.config_file(path) else {
            return;
        };
        let text = || self.documents[index].buffer.rope().to_string();
        let result = match file {
            ConfigFile::Settings => {
                let text = text();
                let result = config::parse_settings(&text).map(|settings| {
                    self.settings = settings.clone();
                    self.settings_in_file = settings;
                });
                self.settings_seen = Ok(Some(text));
                self.tree_follows_settings();
                if result.is_ok() && !self.use_theme(settings::Why::Saved) {
                    // The message comes when the theme does.
                    return;
                }
                result
            }
            ConfigFile::Keys => config::parse_keys(&text()).map(|keys| self.keys = keys),
            ConfigFile::Llm => llm::check(&text()).map(|set| self.llm_settings_saved(set)),
            ConfigFile::Theme(name) => match self.theme_saved(&name, &text()) {
                Some(result) => result,
                None => return,
            },
        };
        self.notice = match result {
            Ok(()) => "saved and applied".into(),
            Err(error) => format!("saved, but not applied: {error}"),
        };
    }

    // ---- closing ----

    fn start_flow(&mut self, documents: Vec<Id>, save_all: bool, then: Then) {
        self.flow = Some(Flow {
            documents,
            save_all,
            discarded: Vec::new(),
            then,
        });
        self.advance();
    }

    /// Deals with the next modified document, or finishes.
    fn advance(&mut self) {
        let Some(flow) = &self.flow else { return };
        let next = flow.documents.iter().find_map(|id| {
            let index = self.index(*id)?;
            let modified = self.documents[index].modified();
            (modified && !flow.discarded.contains(id)).then_some(index)
        });
        let (save_all, several) = (flow.save_all, flow.documents.len() > 1);
        if let Some(index) = next {
            if self.documents[index].saving.is_some() {
                // Continues when that ends.
                return;
            }
            self.current = index;
            let id = self.documents[index].id;
            if self.documents[index].dialog.is_some() {
                self.prompt = Some(Prompt::Choice {
                    question: "The message was not sent.".into(),
                    options: vec![('d', "Discard it", Action::Discard(id))],
                });
                return;
            }
            if save_all {
                self.save(index);
                return;
            }
            let mut options = vec![
                ('s', "Save", Action::Save(id)),
                ('d', "Discard changes", Action::Discard(id)),
            ];
            if several {
                options.push(('a', "Save all", Action::SaveAll));
            }
            self.prompt = Some(Prompt::Choice {
                question: format!("{} has unsaved changes.", self.documents[index].name()),
                options,
            });
            return;
        }
        let saving = |id: &Id| {
            let index = self.index(*id);
            index.is_some_and(|i| self.documents[i].saving.is_some())
        };
        if flow.documents.iter().any(saving) {
            // Ending now could cut a write short.
            return;
        }
        let quits = self.flow.as_ref().is_some_and(|f| f.then == Then::Quit);
        if quits && (self.is_replacing() || self.exporting > 0) {
            return;
        }
        let Some(flow) = self.flow.take() else { return };
        match flow.then {
            Then::Nothing => {}
            Then::Quit => self.quit = true,
            Then::Close => {
                for id in flow.documents {
                    self.close_document(id);
                }
            }
        }
    }

    fn close_document(&mut self, id: Id) {
        let Some(index) = self.index(id) else { return };
        self.end_dialog(index);
        self.documents.remove(index);
        if let Some(keeper) = &self.keeper {
            let _ = keeper.send(Keep::Remove { id });
        }
        if self.documents.is_empty() {
            self.current = 0;
            self.add_untitled(Rope::new());
        } else if index < self.current || self.current == self.documents.len() {
            self.current -= 1;
        }
        self.watch();
    }

    // ---- input ----

    fn input(&mut self, event: Event) {
        if self.wait.is_none() {
            self.event(event);
            return;
        }
        // Escape stops waiting for a slow disk.
        let escape = matches!(&event, Event::Key(key) if key.code == KeyCode::Esc);
        if escape && matches!(self.wait, Some(Wait::Themes | Wait::Dialogs | Wait::Models)) {
            self.wait = None;
            self.held.clear();
            return;
        }
        if escape && matches!(self.wait, Some(Wait::Open(_))) {
            self.wait = None;
            self.held.clear();
            self.to_open.clear();
            self.notice = "stopped opening".into();
            return;
        }
        self.held.push_back(event);
    }

    fn event(&mut self, event: Event) {
        self.starting = false;
        match event {
            Event::Key(key) => {
                // It is only on screen when nothing else is.
                if self.enlarge == Enlarge::Ask && self.prompt.is_none() && self.notice.is_empty() {
                    self.enlarge = Enlarge::Asked;
                }
                self.notice.clear();
                self.let_go();
                // While something is dragged, a key only puts it back.
                if !self.stop_tree_drag() {
                    self.key(key);
                }
            }
            Event::Paste(text) => {
                self.notice.clear();
                self.pasted(text);
            }
            Event::PasteBroke => {
                self.notice = "the paste broke off: what comes next is lost until you pause".into();
            }
            Event::Mouse(mouse) => self.mouse(mouse),
        }
        let leaves = self.focus != Focus::Preview;
        let document = self.document();
        document.notice_edits(Instant::now());
        if let Some(dialog) = &mut document.dialog {
            // Copying would now take something else.
            if leaves {
                dialog.page.mark = None;
            }
            dialog.scrolled();
        }
    }

    fn mouse(&mut self, mouse: MouseEvent) {
        if matches!(self.prompt, Some(Prompt::Menu(_))) {
            self.mouse_with_menu(mouse);
            return;
        }
        if let Some(prompt) = &self.prompt {
            if prompt.is_about_tools() {
                self.wheel_in_messages(mouse);
            }
            return;
        }
        if self.mouse_with_tree_drag(mouse) {
            return;
        }
        if matches!(mouse.kind, MouseEventKind::Down(_) | MouseEventKind::Moved) {
            // The release was missed.
            self.held_bar = None;
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
            // The end of an earlier selection may never have been reported.
            self.dragging = false;
            self.selecting = false;
        }
        let (x, y) = (mouse.column, mouse.row);
        if mouse.kind == MouseEventKind::Down(MouseButton::Right)
            && self.places.tree.contains((x, y).into())
        {
            self.dragging = false;
            self.open_menu(x, y);
            return;
        }
        if self.mouse_on_edge(mouse)
            || self.mouse_on_scroll_bar(mouse)
            || self.click_on_more(mouse)
            || self.click_on_cross(mouse)
            || self.mouse_in_messages(mouse)
        {
            return;
        }
        let tab = self.places.tabs.iter();
        let tab = tab.clone().find(|(place, _)| place.contains(&x));
        let tab = tab
            .filter(|_| y == self.places.tab_row)
            .map(|(_, index)| *index);
        if self.mouse_in_panel(mouse) {
            return;
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Right) {
            self.dragging = false;
            if self.document().view.contains(x, y) {
                self.right_click_in_text(x, y);
            }
            return;
        }
        let dragging = std::mem::take(&mut self.dragging);
        let mut drag = dragging;
        let document = self.document();
        let at = document.view.position(&document.buffer, x, y);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                drag = false;
                if let Some(index) = tab {
                    // A click held back while a file opened may be out of date.
                    if index < self.documents.len() {
                        self.show(index);
                        self.focus = Focus::Editor;
                    }
                } else if document.view.contains(x, y) {
                    document.buffer.set_selections(vec![Selection::at(at)]);
                    drag = true;
                    self.focus = Focus::Editor;
                }
            }
            MouseEventKind::Drag(MouseButton::Left) if dragging => {
                let anchor = document.buffer.primary().anchor;
                let selection = Selection { anchor, head: at };
                document.buffer.set_selections(vec![selection]);
                document.follow = true;
            }
            MouseEventKind::Up(MouseButton::Left) => drag = false,
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let up = mouse.kind == MouseEventKind::ScrollUp;
                document.follow = false;
                document
                    .view
                    .scroll(&document.buffer, if up { -WHEEL } else { WHEEL });
            }
            _ => {}
        }
        self.dragging = drag;
    }

    /// The bar and its handle, if it is on screen and not all is visible.
    fn scroll_bar(&mut self, bar: Bar) -> Option<(Rect, Rect)> {
        let (text, preview) = (self.places.handle, self.places.preview);
        let document = self.document();
        match bar {
            Bar::Text => {
                text?;
                let handle = document.view.handle(&document.buffer)?;
                Some((document.view.scroll_bar(), handle))
            }
            Bar::Preview => {
                preview?;
                let page = document.page()?;
                Some((page.bar?, page.handle()?))
            }
        }
    }

    fn move_handle(&mut self, bar: Bar, y: u16) {
        let document = self.document();
        match bar {
            Bar::Text => {
                document.follow = false;
                document.view.move_handle(&document.buffer, y);
            }
            Bar::Preview => {
                if let Some(page) = document.page() {
                    page.move_handle(y);
                }
            }
        }
    }

    fn mouse_on_scroll_bar(&mut self, mouse: MouseEvent) -> bool {
        let (x, y) = (mouse.column, mouse.row);
        let id = self.document().id;
        let held = self.held_bar.take().filter(|held| held.document == id);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                for bar in [Bar::Text, Bar::Preview] {
                    let Some((column, handle)) = self.scroll_bar(bar) else {
                        continue;
                    };
                    if !column.contains((x, y).into()) {
                        continue;
                    }
                    let row = if handle.contains((x, y).into()) {
                        y - handle.y
                    } else {
                        // Its middle comes to the mouse.
                        let row = handle.height / 2;
                        self.move_handle(bar, y.saturating_sub(row));
                        row
                    };
                    self.held_bar = Some(HeldBar {
                        bar,
                        document: id,
                        row,
                        y,
                    });
                    return true;
                }
                false
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                let Some(held) = held else { return false };
                let Some((_, handle)) = self.scroll_bar(held.bar) else {
                    return false;
                };
                // Its place is rounded, so only a move may scroll.
                if y != held.y {
                    let row = held.row.min(handle.height - 1);
                    self.move_handle(held.bar, y.saturating_sub(row));
                }
                self.held_bar = Some(HeldBar { y, ..held });
                true
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                self.held_bar = held;
                false
            }
            _ => false,
        }
    }

    /// Ends dragging an edge or a scroll bar.
    fn let_go(&mut self) {
        self.edges.let_go();
        self.held_bar = None;
    }

    /// Uses a click or a scroll outside the text.
    fn mouse_in_panel(&mut self, mouse: MouseEvent) -> bool {
        let at = (mouse.column, mouse.row).into();
        if let Some(area) = self.places.preview
            && area.contains(at)
            && !self.dragging
        {
            match (mouse.kind, self.document().page()) {
                (MouseEventKind::Down(MouseButton::Left), _) => {
                    self.click_in_preview(mouse.column, mouse.row);
                }
                (MouseEventKind::ScrollUp, Some(page)) => page.scroll(-WHEEL),
                (MouseEventKind::ScrollDown, Some(page)) => page.scroll(WHEEL),
                _ => {}
            }
            return true;
        }
        let (focus, area) = if self.places.tree.contains(at) {
            (Focus::Tree, self.places.tree)
        } else if self.places.results.contains(at) {
            (Focus::Results, self.places.results)
        } else {
            return false;
        };
        // The end of a selection made in the text.
        if self.dragging {
            return false;
        }
        let row = usize::from(mouse.row - area.y);
        let (top, chosen, rows) = match (focus, &mut self.tree, &mut self.results) {
            (Focus::Tree, Some(tree), _) => (&mut tree.top, &mut tree.chosen, tree.rows.len()),
            (_, _, Some(results)) => {
                let rows = results.rows();
                (&mut results.top, &mut results.chosen, rows)
            }
            _ => return true,
        };
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.focus = focus;
                if *top + row < rows {
                    *chosen = *top + row;
                    match focus {
                        // Acts on release, as this may be a drag.
                        Focus::Tree => self.press_in_tree(mouse),
                        _ => self.open_result(),
                    }
                }
            }
            MouseEventKind::ScrollUp => *chosen = chosen.saturating_sub(WHEEL as usize),
            MouseEventKind::ScrollDown => {
                *chosen = (*chosen + WHEEL as usize).min(rows.saturating_sub(1))
            }
            _ => {}
        }
        true
    }

    fn next_panel(&mut self) {
        let tree = self.tree.as_ref().is_some_and(|tree| tree.visible);
        let results = self.results.is_some();
        let preview = self.document().page().is_some();
        self.focus = match self.focus {
            Focus::Editor if tree => Focus::Tree,
            Focus::Editor | Focus::Tree if preview => Focus::Preview,
            Focus::Editor | Focus::Tree | Focus::Preview if results => Focus::Results,
            _ => Focus::Editor,
        };
    }

    /// A key was pressed outside the text.
    fn panel_key(&mut self, command: Option<Command>, typed: Option<char>) {
        if command.is_some_and(|command| self.select_in_messages(command)) {
            return;
        }
        let used = match (self.focus, command) {
            (Focus::Preview, Some(Command::Cancel)) if self.is_replying() => {
                self.stop_reply();
                true
            }
            (_, Some(Command::Cancel)) => {
                self.focus = Focus::Editor;
                true
            }
            (Focus::Tree, Some(command)) => self.tree_key(command),
            (Focus::Preview, Some(command)) => self.preview_key(command),
            (Focus::Results, Some(command)) => self.results_key(command),
            (Focus::Results, None) if typed == Some(' ') => {
                self.toggle_result();
                true
            }
            _ => false,
        };
        let types = match command {
            Some(command) => command.changes_text(),
            None => typed.is_some(),
        };
        if !used && types && self.leave_messages() {
            match (command, typed) {
                (Some(command), _) => self.run_command(command),
                (None, Some(c)) => self.document().buffer.insert(&c.to_string()),
                (None, None) => {}
            }
            return;
        }
        // Anything meant for the text would be done out of sight.
        if let Some(command) = command
            && !used
            && !command.is_for_text()
        {
            self.run_command(command);
        }
    }

    fn key(&mut self, event: KeyEvent) {
        let command = self.keys.command(Key::pressed(event));
        let typed = match event.code {
            KeyCode::Char(c)
                if !event
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                Some(c)
            }
            _ => None,
        };
        if self.prompt.is_some() {
            self.prompt_key(event.code, command, typed);
            return;
        }
        if self.focus != Focus::Editor {
            self.panel_key(command, typed);
            return;
        }
        if let Some(command) = command {
            self.run_command(command);
        } else if let Some(c) = typed
            && self.may_edit()
        {
            self.document().buffer.insert(&c.to_string());
        }
    }

    fn may_edit(&mut self) -> bool {
        let document = self.document();
        document.follow = true;
        if !document.lossy {
            return true;
        }
        let title = Command::EditAnyway.title();
        self.notice = format!("read-only: use {title} in the palette");
        false
    }

    pub fn run_command(&mut self, command: Command) {
        if self.select_in_messages(command) {
            return;
        }
        // These need the source, which the preview may be covering.
        if self.focus == Focus::Preview && command.needs_text() {
            self.focus = Focus::Editor;
        }
        let in_dialog = self.document().dialog.is_some();
        if in_dialog && command.needs_file() {
            self.notice = format!("{} does nothing in an LLM dialog", command.title());
            return;
        }
        let current = self.current;
        match command {
            Command::NewDialog => self.new_dialog(),
            Command::OpenDialog => self.ask_dialogs(dialogs::Job::List),
            Command::ClearDialogs => self.ask_dialogs(dialogs::Job::Count),
            Command::SendMessage => self.send_message(),
            Command::Newline if in_dialog => self.send_message(),
            Command::AddLine => self.add_line(),
            Command::StopReply => self.stop_reply(),
            Command::ChangeServer => self.change_server(),
            Command::ChangeModel => self.change_model(),
            Command::ChangeThinking => self.change_thinking(),
            Command::ChangeTools => self.change_tools(),
            Command::ToggleEdits => self.toggle_edits(),
            Command::TogglePrograms => self.toggle_programs(),
            Command::ChangeApproval => self.change_approval(),
            Command::ToggleYolo => self.toggle_yolo(),
            Command::DeleteLeft if self.detach() => {}
            Command::Attach => self.attach(),
            Command::AttachFile => self.ask_for_file(),
            Command::RemoveAttachment => self.choose_attachment(false),
            Command::PutAttachment => self.choose_attachment(true),
            Command::CopyReply => {
                if let Some(reply) = self.last_reply() {
                    self.copy(vec![copyable(&reply)]);
                }
            }
            Command::CopyDialog => self.copy_dialog(),
            Command::ExportDialog => self.choose_export(),
            Command::ShowSystem => {
                if let Some(prompt) = self.system_prompt() {
                    self.add_untitled(Rope::from_str(&prompt));
                    self.focus = Focus::Editor;
                }
            }
            Command::OpenReply => {
                if let Some(reply) = self.last_reply() {
                    self.add_untitled(Rope::from_str(&reply));
                    self.focus = Focus::Editor;
                }
            }
            Command::LlmSettings => self.open_config(self.files.llm.clone()),
            Command::Cancel if self.is_replying() => self.stop_reply(),
            Command::New => {
                self.add_untitled(Rope::new());
                self.focus = Focus::Editor;
            }
            Command::Open => {
                let path = self.document().path.clone();
                let folder = path.as_deref().and_then(Path::parent).map(Path::to_owned);
                let folder = folder.unwrap_or_else(|| self.workspace_folder());
                let field = PathField::new("Open", &shown_folder(&folder));
                self.prompt = Some(Prompt::Open(field));
            }
            Command::Save => self.save(current),
            Command::SaveAs => {
                if !self.refuse_lossy(current) {
                    self.ask_where();
                }
            }
            Command::SaveAll => {
                let files = self.documents.iter().filter(|d| d.dialog.is_none());
                let modified = files.filter(|d| d.modified());
                let modified = modified.map(|d| d.id).collect();
                self.start_flow(modified, true, Then::Nothing);
            }
            Command::CloseTab => {
                let id = self.document().id;
                self.start_flow(vec![id], false, Then::Close);
            }
            Command::Quit => {
                let all = self.documents.iter().map(|d| d.id).collect();
                self.start_flow(all, false, Then::Quit);
            }
            Command::Reload => {
                if self.document().modified() && self.document().path.is_some() {
                    let id = self.document().id;
                    let name = self.document().name();
                    self.prompt = Some(Prompt::Choice {
                        question: format!("{name} has unsaved changes."),
                        options: vec![('r', "Reload, losing them", Action::Reload(id))],
                    });
                } else {
                    self.reload(current);
                }
            }
            Command::EditAnyway => {
                if self.document().lossy {
                    let id = self.document().id;
                    self.prompt = Some(Prompt::Choice {
                        question: "Saving will lose the bytes that are not valid UTF-8.".into(),
                        options: vec![('e', "Edit anyway", Action::EditAnyway(id))],
                    });
                } else {
                    self.notice = "this file is not read-only".into();
                }
            }
            Command::Recover => self.list_copies(),
            Command::Find => self.open_find(false, false),
            Command::Replace => self.open_find(true, false),
            Command::FindInWorkspace => self.open_find(false, true),
            Command::ReplaceInWorkspace => self.open_find(true, true),
            Command::FindNext => self.find_next(false),
            Command::FindPrevious => self.find_next(true),
            Command::ReplaceAll => self.replace_all_in_document(),
            Command::ToggleCase | Command::ToggleWord | Command::ToggleRegex => {
                self.toggle_option(command);
            }
            Command::StopSearch => self.stop_search(),
            Command::CloseResults => self.close_results(),
            Command::NextPanel => self.next_panel(),
            Command::TogglePreview => self.toggle_preview(),
            Command::EdgeLeft => self.move_preview_edge(Some(false)),
            Command::EdgeRight => self.move_preview_edge(Some(true)),
            Command::EdgeMiddle => self.move_preview_edge(None),
            Command::NarrowTree => self.move_tree_edge(Some(false)),
            Command::WidenTree => self.move_tree_edge(Some(true)),
            Command::UsualTree => self.move_tree_edge(None),
            Command::ToggleTree => self.toggle_tree(),
            Command::ToggleGit => {
                let show = !self.settings.show_git;
                self.settings.show_git = show;
                self.tree_follows_settings();
                let now = if show { "shown" } else { "hidden" };
                let notice = format!(".git is now {now} in the workspace tree");
                self.change_setting("show-git", show.to_string(), notice);
            }
            Command::RefreshTree => self.refresh_tree(),
            Command::TreeNewFile | Command::TreeNewFolder | Command::TreeRename => {
                self.ask_tree_name(command, self.tree_choice());
            }
            Command::TreeMove => self.ask_where_to_move(self.tree_choice()),
            Command::TreeDelete => self.ask_to_trash(self.tree_choice()),
            Command::TreeCopyPath | Command::TreeCopyRelativePath => {
                self.copy_path(command, self.tree_choice());
            }
            Command::Palette => self.prompt = Some(Prompt::List(List::palette(&self.keys))),
            Command::GoToLine => {
                self.prompt = Some(Prompt::Line(Field::new("Go to line", "")));
            }
            Command::NextTab => self.show((current + 1) % self.documents.len()),
            Command::PreviousTab => {
                let count = self.documents.len();
                self.show((current + count - 1) % count);
            }
            Command::ToggleWrap => {
                let wrap = !self.settings.soft_wrap;
                self.settings.soft_wrap = wrap;
                self.document().follow = true;
                let notice = format!("soft wrap {}", if wrap { "on" } else { "off" });
                self.change_setting("soft-wrap", wrap.to_string(), notice);
            }
            Command::ToggleLineEnds => {
                let (ends, name) = match self.settings.copy_line_ends {
                    LineEnds::Linux => (LineEnds::Windows, "Windows"),
                    LineEnds::Windows => (LineEnds::Linux, "Linux"),
                };
                self.settings.copy_line_ends = ends;
                let notice = format!("copies now have {name} line ends");
                self.change_setting("copy-line-ends", config::line_ends(ends).into(), notice);
            }
            Command::Redraw => {
                #[cfg(debug_assertions)]
                assert!(env::var_os("YOKE_TEST_PANIC").is_none(), "test panic");
                self.redraw = true;
            }
            Command::ChangeTheme => {
                self.send(Job::ListThemes(self.files.themes.clone()));
                self.wait = Some(Wait::Themes);
            }
            Command::Settings => self.open_config(self.files.settings.clone()),
            Command::Keys => self.open_config(self.files.keys.clone()),
            _ => self.edit(command),
        }
    }

    fn open_config(&mut self, file: Option<PathBuf>) {
        match file {
            Some(path) => self.open(path, false),
            None => self.notice = NO_HOME.into(),
        }
    }

    /// Commands that act on the text at the cursors.
    fn edit(&mut self, command: Command) {
        if command.changes_text() && !self.may_edit() {
            return;
        }
        let document = self.document();
        document.follow = true;
        let page = page(document.view.height()) as isize;
        let (movement, extend) = match command {
            Command::Move(movement) => (Some(movement), false),
            Command::Select(movement) => (Some(movement), true),
            _ => (None, false),
        };
        match movement {
            Some(Movement::Step(motion)) => document.buffer.move_all(motion, extend),
            Some(Movement::Up) => document.move_rows(-1, extend),
            Some(Movement::Down) => document.move_rows(1, extend),
            Some(Movement::PageUp) => document.move_rows(-page, extend),
            Some(Movement::PageDown) => document.move_rows(page, extend),
            None => {}
        }
        match command {
            Command::Undo if !document.buffer.undo() => self.notice = "nothing to undo".into(),
            Command::Redo if !document.buffer.redo() => self.notice = "nothing to redo".into(),
            Command::Copy => {
                let pieces = document.buffer.copy();
                self.copy(pieces);
            }
            Command::Cut => {
                let pieces = document.buffer.cut();
                self.copy(pieces);
            }
            Command::Paste => self.start_paste(),
            Command::SelectAll => {
                document.buffer.select_all();
                // Selecting everything should not scroll to the end.
                document.follow = false;
            }
            Command::SelectNext => self.select_next(),
            Command::CursorAbove => document.add_cursor(false),
            Command::CursorBelow => document.add_cursor(true),
            Command::Cancel => document.buffer.single_cursor(),
            Command::Newline => document.new_line(),
            Command::Indent => document.indent(),
            Command::Outdent => document.outdent(),
            Command::DeleteLeft => document.buffer.delete(Motion::Left),
            Command::DeleteRight => document.buffer.delete(Motion::Right),
            _ => {}
        }
    }

    /// Copies for this and other programs, or says that there is nothing.
    fn copy(&mut self, pieces: Vec<String>) {
        if !self.clipboard.copy(pieces, self.settings.copy_line_ends) {
            self.notice = "nothing to copy".into();
        }
    }

    /// Returns false if there will be no answer.
    fn ask_clipboard(&mut self) -> bool {
        let asked = self.clipboard.ask();
        self.clipboard_asked += usize::from(asked);
        asked
    }

    fn start_paste(&mut self) {
        if let Some(dialog) = self.message_box() {
            self.start_take(dialog);
        } else if self.ask_clipboard() {
            self.wait = Some(Wait::Paste(Instant::now() + PASTE_WAIT));
        } else {
            self.paste(None);
        }
    }

    fn paste(&mut self, desktop: Option<String>) {
        self.wait = None;
        let pieces = self.clipboard.paste(desktop);
        if pieces.iter().all(String::is_empty) {
            // Going on would only delete what is selected.
            self.notice = "nothing to paste".into();
        } else {
            self.insert_pieces(&pieces);
        }
        self.release();
    }

    /// Text that the terminal has pasted. A prompt takes only its first line.
    fn pasted(&mut self, text: String) {
        let dialog = self.message_box();
        let in_text = self.prompt.is_none() && {
            self.leave_messages();
            self.focus == Focus::Editor && !self.document().lossy
        };
        if in_text && self.clipboard.ask_for_original(&text) {
            self.clipboard_asked += 1;
            self.wait = Some(Wait::Original(Instant::now() + PASTE_WAIT, text, dialog));
        } else {
            self.insert_from_terminal(&text, dialog);
        }
    }

    /// Pastes what tmux says it was, or else what has arrived.
    fn paste_original(&mut self, original: Option<String>) {
        if let Some(Wait::Original(_, arrived, dialog)) = self.wait.take() {
            self.insert_from_terminal(&original.unwrap_or(arrived), dialog);
        }
        self.release();
    }

    /// Terminals can paste a line end as a CR. `dialog` is given if it was for
    /// its message box.
    fn insert_from_terminal(&mut self, text: &str, dialog: Option<Id>) {
        let text = with_line_ends(text, false).replace('\r', "\n");
        match dialog {
            Some(id) => self.take_from_terminal(id, text),
            None => self.insert_pieces(&[text]),
        }
    }

    /// Pastes, with line endings changed to match the document.
    fn insert_pieces(&mut self, pieces: &[String]) {
        match &mut self.prompt {
            Some(Prompt::Choice { .. } | Prompt::Menu(_)) => {}
            Some(prompt) => {
                if let Some(field) = field(prompt) {
                    field.insert(&pieces.concat());
                }
                self.field_changed();
            }
            None => {
                self.leave_messages();
                if self.focus != Focus::Editor || !self.may_edit() {
                    return;
                }
                let document = self.document();
                let convert = |text: &String| with_line_ends(text, document.crlf);
                let pieces: Vec<_> = pieces.iter().map(convert).collect();
                document.buffer.paste(&pieces, document.line_ending());
            }
        }
    }

    // ---- prompts ----

    /// Asks a question that the user may not be expecting.
    fn ask(&mut self, question: String, options: Vec<(char, &'static str, Action)>) {
        self.held.clear();
        self.asked_at = Some(Instant::now());
        self.prompt = Some(Prompt::Choice { question, options });
    }

    fn prompt_key(&mut self, code: KeyCode, command: Option<Command>, typed: Option<char>) {
        let Some(prompt) = &mut self.prompt else {
            return;
        };
        if code == KeyCode::Esc {
            if prompt.is_about_tools() {
                self.notice = "Enter in the message box asks again, and Esc stops".into();
            }
            self.prompt = None;
            self.asked_at = None;
            self.flow = None;
            return;
        }
        if let Prompt::Choice { options, .. } = prompt {
            if self.asked_at.is_some_and(|at| at.elapsed() < UNEXPECTED) {
                // Whoever is typing goes on doing so for a while.
                self.asked_at = Some(Instant::now());
                return;
            }
            self.asked_at = None;
            let chosen = options
                .iter()
                .find(|option| typed.is_some_and(|typed| typed.eq_ignore_ascii_case(&option.0)));
            if let Some((_, _, action)) = chosen {
                let action = action.clone();
                self.prompt = None;
                self.act(action);
            }
            return;
        }
        match (code, &mut *prompt) {
            (KeyCode::Enter, _) => {
                self.accept();
                return;
            }
            (KeyCode::Up | KeyCode::Down, Prompt::List(list)) => {
                list.step(code == KeyCode::Down);
                return;
            }
            (KeyCode::Up | KeyCode::Down, Prompt::Menu(menu)) => {
                menu.step(code == KeyCode::Down);
                return;
            }
            (KeyCode::Tab | KeyCode::BackTab, Prompt::Find(bar)) => {
                bar.second = bar.replacement.is_some() && !bar.second;
                return;
            }
            (KeyCode::Tab, prompt) => {
                let folders_only = matches!(prompt, Prompt::Move(..));
                let in_workspace = folders_only || matches!(prompt, Prompt::Attach(..));
                let typed = prompt.path_mut().map(|path| path.field.text());
                if let Some(typed) = typed {
                    let path = if in_workspace {
                        self.in_workspace(&typed)
                    } else {
                        expand(&typed)
                    };
                    self.send(Job::Complete {
                        typed,
                        path,
                        folders_only,
                    });
                }
                return;
            }
            (KeyCode::BackTab, _) => return,
            _ => {}
        }
        if let (Prompt::Find(bar), Some(command)) = (&*prompt, command) {
            let in_workspace = bar.in_workspace;
            match command {
                Command::FindNext | Command::FindPrevious if !in_workspace => {
                    self.find_next(command == Command::FindPrevious);
                    return;
                }
                Command::ReplaceAll
                | Command::ToggleCase
                | Command::ToggleWord
                | Command::ToggleRegex => {
                    self.run_command(command);
                    return;
                }
                Command::Find
                | Command::Replace
                | Command::FindInWorkspace
                | Command::ReplaceInWorkspace => {
                    self.prompt = None;
                    self.run_command(command);
                    return;
                }
                _ => {}
            }
        }
        let Some(field) = field(prompt) else { return };
        let before = field.buffer.version();
        let mut copied = None;
        match command {
            Some(Command::Move(Movement::Step(motion))) => field.buffer.move_all(motion, false),
            Some(Command::Select(Movement::Step(motion))) => field.buffer.move_all(motion, true),
            Some(Command::SelectAll) => field.buffer.select_all(),
            Some(Command::DeleteLeft) => field.buffer.delete(Motion::Left),
            Some(Command::DeleteRight) => field.buffer.delete(Motion::Right),
            Some(Command::Undo) => {
                field.buffer.undo();
            }
            Some(Command::Redo) => {
                field.buffer.redo();
            }
            Some(Command::Copy) => {
                copied = Some(field.buffer.copy());
            }
            Some(Command::Cut) => {
                copied = Some(field.buffer.cut());
            }
            Some(Command::Paste) => {
                self.start_paste();
                return;
            }
            None => {
                if let Some(c) = typed {
                    field.insert(&c.to_string());
                }
            }
            Some(_) => {}
        }
        let changed = field.buffer.version() != before;
        if let Some(pieces) = copied {
            self.copy(pieces);
        }
        if changed {
            self.field_changed();
        }
    }

    /// The text of the prompt is different now.
    fn field_changed(&mut self) {
        if let Some(path) = self.prompt.as_mut().and_then(Prompt::path_mut) {
            path.names.clear();
        }
        match &mut self.prompt {
            Some(Prompt::List(list)) => list.typed(),
            Some(Prompt::Find(bar)) => {
                if bar.second {
                    let template = bar.replacement.as_ref().map(Field::text);
                    self.find.template = template.unwrap_or_default();
                } else {
                    self.pattern_changed();
                }
            }
            _ => {}
        }
    }

    /// Enter was pressed.
    fn accept(&mut self) {
        if matches!(self.prompt, Some(Prompt::Find(_))) {
            self.accept_find();
            return;
        }
        match self.prompt.take() {
            Some(Prompt::Open(path)) => {
                let text = path.field.text();
                if !text.is_empty() {
                    self.open(expand(&text), false);
                }
            }
            Some(Prompt::SaveAs(id, path)) => {
                if let (Some(path), Some(index)) = (self.named(&path), self.index(id)) {
                    if self.documents[index].saving.is_some() {
                        self.notice = SAVING.into();
                        self.flow = None;
                        return;
                    }
                    self.start_save(index, path, Fingerprint::Absent, true);
                }
            }
            Some(Prompt::ExportTo(text, path)) => {
                if let Some(path) = self.named(&path) {
                    self.save_export(path, Fingerprint::Absent, text);
                }
            }
            Some(Prompt::Attach(id, path)) => self.attach_typed(id, &path.field.text()),
            Some(Prompt::Line(field)) => match parse_line(&field.text()) {
                Some((line, column)) => {
                    let document = self.document();
                    let rope = document.buffer.rope();
                    let line = (line - 1).min(rope.len_lines() - 1);
                    let at = rope.line_to_char(line).saturating_add(column - 1);
                    let at = at.min(document.buffer.line_end(line));
                    let at = document.buffer.boundary(at);
                    document.buffer.set_selections(vec![Selection::at(at)]);
                    document.follow = true;
                }
                None => self.notice = "type a line number, or line:column".into(),
            },
            Some(Prompt::Name(naming, field)) => self.accept_name(naming, &field.text()),
            Some(Prompt::Move(from, path)) => self.accept_move(&from, &path.field.text()),
            Some(Prompt::List(list)) => {
                if let Some(action) = list.action() {
                    self.act(action);
                }
            }
            Some(Prompt::Menu(menu)) => {
                if let Some(item) = menu.items.into_iter().nth(menu.chosen) {
                    self.act(item.action);
                }
            }
            other => self.prompt = other,
        }
    }

    fn act(&mut self, action: Action) {
        match action {
            Action::Run(command) => self.run_command(command),
            Action::OpenFile(path) => self.open(path, false),
            Action::OpenBinary(path) => self.open(path, true),
            Action::EditAnyway(id) => {
                if let Some(index) = self.index(id) {
                    self.documents[index].lossy = false;
                }
            }
            Action::Overwrite(id, path, found) => {
                if let Some(index) = self.index(id) {
                    self.start_save(index, path, found, false);
                }
            }
            Action::Reload(id) => {
                self.flow = None;
                if let Some(index) = self.index(id) {
                    self.reload(index);
                }
            }
            Action::Save(id) => {
                if let Some(index) = self.index(id) {
                    self.save(index);
                }
            }
            Action::SaveAll => {
                if let Some(flow) = &mut self.flow {
                    flow.save_all = true;
                }
                self.advance();
            }
            Action::Discard(id) => {
                if let Some(flow) = &mut self.flow {
                    flow.discarded.push(id);
                }
                self.advance();
            }
            Action::OpenDialog(file) => self.open_dialog(file),
            Action::RemoveAttachment(number) => {
                self.remove_row(number);
            }
            Action::PutAttachment(number) => self.put_in_box(number),
            Action::LlmServer(kind) => self.use_server(kind),
            Action::LlmModel(model) => self.use_model(model),
            Action::LlmThinking(think) => self.use_thinking(think),
            Action::LlmTools(tools) => self.use_tools(tools),
            Action::Approval(approval) => self.set_approval(approval),
            Action::Tools(id, answer) => self.answer_about_tools(id, answer),
            Action::Edits(id, agreed) => self.answer_about_changes(id, agreed),
            Action::Programs(id, places, agreed) => {
                self.answer_about_programs(id, &places, agreed);
            }
            Action::Outside(id, asks, agreed) => {
                self.answer_about_question(id, &asks, agreed);
            }
            Action::Browse(address) => self.browse(address),
            Action::Export(format, version) => self.export(format, version),
            Action::OverwriteExport(path, found, text) => self.save_export(path, found, text),
            Action::ClearDialogs => {
                self.keep_dialogs(dialogs::Job::Clear);
            }
            Action::Theme(name) => {
                self.ask_for_theme(name, settings::Why::Chosen);
            }
            Action::Restore(id, copy) => {
                self.send(Job::Claim { id, copy });
                self.wait = Some(Wait::Restore);
            }
            Action::ReplaceInWorkspace => self.replace_in_workspace(),
            Action::Tree(command, path, kind) => self.act_on_clicked(command, path, kind),
            Action::Move(from, folder) => self.move_into(&from, &folder),
            Action::Trash(path) => self.send(Job::Tree(disk::TreeJob::Trash(path))),
            Action::DeleteForever(path) => self.send(Job::Tree(disk::TreeJob::Delete(path))),
            Action::DeleteCopy(copy) => {
                self.copies.retain(|c| c.file != copy.file);
                self.send(Job::DeleteCopy(copy));
            }
        }
    }
}

fn field(prompt: &mut Prompt) -> Option<&mut Field> {
    Some(match prompt {
        Prompt::Open(path)
        | Prompt::SaveAs(_, path)
        | Prompt::ExportTo(_, path)
        | Prompt::Attach(_, path)
        | Prompt::Move(_, path) => &mut path.field,
        Prompt::Line(field) | Prompt::Name(_, field) => field,
        Prompt::Find(FindBar {
            replacement: Some(field),
            second: true,
            ..
        }) => field,
        Prompt::Find(bar) => &mut bar.pattern,
        Prompt::List(list) => &mut list.field,
        Prompt::Choice { .. } | Prompt::Menu(_) => return None,
    })
}

fn home() -> Option<PathBuf> {
    absolute_var("HOME")
}

/// A path as the user would write it.
fn shown(path: &Path) -> String {
    let short = home().and_then(|home| Some(path.strip_prefix(home).ok()?.to_owned()));
    printable(&match short {
        Some(rest) => format!("~/{}", rest.to_string_lossy()),
        None => path.to_string_lossy().into_owned(),
    })
}

fn shown_folder(path: &Path) -> String {
    let text = shown(path);
    if text.ends_with('/') || text.is_empty() {
        text
    } else {
        text + "/"
    }
}

fn age(time: SystemTime) -> String {
    let seconds = time.elapsed().unwrap_or_default().as_secs();
    let (number, one, many) = match seconds {
        0..60 => return "less than a minute ago".into(),
        60..3_600 => (seconds / 60, "minute", "minutes"),
        3_600..86_400 => (seconds / 3_600, "hour", "hours"),
        _ => (seconds / 86_400, "day", "days"),
    };
    format!("{} ago", count(number as usize, one, many))
}

#[cfg(test)]
mod tests;

//! The settings and the key for language models, and `--ask`.

mod workspaces;

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, BufRead, BufReader, IsTerminal, Write, stdin, stdout};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;
use std::{env, fs, thread};

use signal_hook::consts::SIGINT;
use signal_hook::iterator::Signals;
use toml::{Table, Value};
use yoke_core::Rope;
use yoke_llm::{Call, Ending, Event, Key, Kind, Message, Phase, Request, Server, Stop};
use yoke_llm::{Details, ask, details, models};
use yoke_tui::printable;
use yoke_workspace::{OpenText, Store, absolute_var};

use self::workspaces::{Instructions, Toolboxes};
use crate::approval::{Approval, Classifier, Decision};
use crate::config;
use crate::notes;
use crate::round::Round;
use crate::system;
use crate::tools::servers::Programs;
use crate::tools::{self, Allowed, Asking, Asks, Boxes, Known, Limit, Outcome, Servers, Workspace};
use crate::tries::{self, Tries};
use crate::words::{kept, like_a_key, names};

const KEY_VARIABLE: &str = "DEEPSEEK_API_KEY";
const KEY_FILE: &str = "deepseek.key";

/// `--ask` gives up when the server was away for so long. A script must not
/// hang for ever because of a wrong address.
const PATIENCE: Duration = Duration::from_secs(600);

/// What `llm.toml` says. It is not part of `settings.toml`, as older versions
/// refuse a file with a setting that they do not know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// For new dialogs.
    server: Kind,
    deepseek: Choice,
    ollama: Choice,
    address: String,
    context: Option<u32>,
    toolboxes: Toolboxes,
    instructions: Instructions,
    /// New sessions begin with it.
    common: Common,
    /// The user's, for tool servers. They pass it on to sites that ask programs
    /// for one.
    email: Option<String>,
}

/// What a server is doing before a reply begins.
pub fn phase_text(phase: Phase) -> &'static str {
    match phase {
        Phase::Sent => "waiting",
        Phase::LoadingModel => "loading the model",
        Phase::ReadingMessages => "reading the messages",
    }
}

/// What counts for all dialogs, also those that have begun.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Common {
    pub approval: Approval,
    pub limit: Limit,
    /// The most that all images of a dialog may have together, in bytes of
    /// base64.
    pub images: usize,
}

/// `image-mb` is so many bytes, and by default this number.
const MB: usize = 1_000_000;
const IMAGE_MB: usize = 10;

impl Default for Common {
    fn default() -> Self {
        Self {
            approval: Approval::Settings,
            limit: Limit::default(),
            images: IMAGE_MB * MB,
        }
    }
}

/// Whether a model may use tools.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tools {
    #[default]
    Off,
    /// What they find is sent if the user agrees.
    Ask,
    On,
}

names! { Tools { Off: "off", Ask: "ask", On: "on" } }

/// What a new dialog starts with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Choice {
    /// Empty if the user has not chosen one.
    model: String,
    think: Option<String>,
    tools: Tools,
    /// The model may propose changes to files.
    edits: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            server: Kind::DeepSeek,
            deepseek: Choice {
                model: "deepseek-flash".into(),
                think: Some("high".into()),
                tools: Tools::Off,
                edits: false,
            },
            ollama: Choice::default(),
            address: "http://localhost:11434".into(),
            context: None,
            toolboxes: Toolboxes::default(),
            instructions: Instructions::default(),
            common: Common::default(),
            email: None,
        }
    }
}

impl Settings {
    fn read(folder: &Path) -> Result<Self, String> {
        let text = config::read(&folder.join("llm.toml"))
            .and_then(|text| text.map_or(Ok(Self::default()), |text| Self::parse(&text)));
        text.map_err(|error| format!("llm.toml: {error}"))
    }

    fn parse(text: &str) -> Result<Self, String> {
        let mut settings = Self::default();
        let mut stand_in = Decision::Ask;
        for (section, values) in config::table(text)? {
            if section == "server" {
                let kind = values.as_str().and_then(kind);
                settings.server = kind.ok_or("server must be \"ollama\" or \"deepseek\"")?;
                continue;
            }
            if section == "email" {
                let email = values.as_str().filter(|text| is_email(text));
                settings.email = Some(email.ok_or("email must be an address for mail")?.into());
                continue;
            }
            if section == "max-steps" {
                settings.common.limit.most = steps(&section, &values, "unlimited")?;
                continue;
            }
            if section == "warn-steps" {
                settings.common.limit.warn = steps(&section, &values, "off")?;
                continue;
            }
            if section == "image-mb" {
                let size = values.as_integer().and_then(|n| usize::try_from(n).ok());
                let size = size.filter(|size| (1..=100).contains(size));
                let size = size.ok_or("image-mb must be a whole number from 1 to 100")?;
                settings.common.images = size * MB;
                continue;
            }
            if section == "approval" {
                settings.common.approval = match values.as_str() {
                    Some("settings") => Approval::Settings,
                    Some("classifier") => Approval::Classifier(Classifier::StandIn(stand_in)),
                    Some("yolo") => Approval::Yolo,
                    _ => {
                        let error = "approval must be \"settings\", \"classifier\" or \"yolo\"";
                        return Err(error.into());
                    }
                };
                continue;
            }
            let Value::Table(values) = values else {
                return Err(format!("there is no setting \"{section}\""));
            };
            match section.as_str() {
                "toolboxes" => {
                    let read = Toolboxes::read(values);
                    settings.toolboxes = read.map_err(|e| format!("toolboxes: {e}"))?;
                }
                "prompt" => {
                    let read = Instructions::read(values);
                    settings.instructions = read.map_err(|e| format!("prompt: {e}"))?;
                }
                "classifier" => {
                    for (name, value) in values {
                        if name != "stand-in" {
                            return Err(unknown(&name));
                        }
                        let answer = value.as_str().and_then(Decision::parse);
                        stand_in = answer.ok_or("stand-in must be ask, allow or refuse")?;
                    }
                }
                "deepseek" => settings
                    .deepseek
                    .set(values, |name, _| Err(unknown(name)))?,
                "ollama" => settings.ollama.set(values, |name, value| {
                    match name {
                        "address" => {
                            let address = value.as_str().ok_or("address must be text")?;
                            Server::ollama(address)?;
                            settings.address = address.to_owned();
                        }
                        "num-ctx" => {
                            let size = value.as_integer().and_then(|n| u32::try_from(n).ok());
                            let size = size.filter(|size| *size > 0);
                            settings.context =
                                Some(size.ok_or("num-ctx must be a number of tokens")?);
                        }
                        _ => return Err(unknown(name)),
                    }
                    Ok(())
                })?,
                _ => return Err(format!("there is no section \"{section}\"")),
            }
        }
        // In whichever order they are in the file.
        if let Approval::Classifier(Classifier::StandIn(answer)) = &mut settings.common.approval {
            *answer = stand_in;
        }
        if !matches!(
            settings.deepseek.think.as_deref(),
            None | Some("off" | "low" | "high" | "max")
        ) {
            return Err("think for deepseek must be off, low, high or max".into());
        }
        Ok(settings)
    }

    fn server(&self, kind: Kind, folder: &Path) -> Result<Server, String> {
        match kind {
            Kind::Ollama => Server::ollama(&self.address),
            Kind::DeepSeek => {
                read_key(env::var(KEY_VARIABLE).ok(), &key_file(folder)).map(Server::deepseek)
            }
        }
    }
}

/// What a dialog starts with.
#[derive(Clone)]
pub struct Start {
    pub server: Server,
    pub model: String,
    pub think: Option<String>,
    pub tools: Tools,
    pub edits: bool,
    /// For the first question of a dialog, which then keeps what they say.
    pub toolboxes: Toolboxes,
    pub instructions: Instructions,
    /// The user's address, for tool servers.
    pub email: Option<String>,
    pub common: Common,
    context: Option<u32>,
}

impl Start {
    /// `allowed` is what the model may use, if it may use anything. `last` if
    /// it has to answer now.
    pub fn request(
        &self,
        system: String,
        messages: Vec<Message>,
        allowed: Option<&Allowed>,
        last: bool,
    ) -> Request {
        Request {
            server: self.server.clone(),
            model: self.model.clone(),
            think: self.think.clone(),
            context: self.context,
            system,
            messages,
            tools: allowed.map(Allowed::tools).unwrap_or_default(),
            last: last && allowed.is_some(),
        }
    }

    /// What the server says about the model, or why it says nothing. Waits for
    /// its answer.
    pub fn details(&self) -> Result<Details, String> {
        let mut details = details(&self.server, &self.model)?;
        // Ollama is told to use this size instead.
        details.context = self.context.map(u64::from).or(details.context);
        Ok(details)
    }
}

/// The server that a dialog is to use, and perhaps the rest.
pub type Want = (Kind, Option<Wanted>);

/// What a dialog had when it was last used.
#[derive(Clone)]
pub struct Wanted {
    pub model: String,
    pub think: Option<String>,
    /// None for what the settings say.
    pub tools: Option<Tools>,
    pub edits: Option<bool>,
}

/// Reads what is needed to ask the server that is wanted, or else the one in
/// the settings. The model is empty if none is set.
pub fn start(folder: &Path, want: Option<Want>) -> Result<Start, String> {
    let settings = Settings::read(folder)?;
    let (kind, wanted) = want.unwrap_or((settings.server, None));
    let server = settings.server(kind, folder)?;
    let (choice, context) = match kind {
        Kind::Ollama => (settings.ollama, settings.context),
        Kind::DeepSeek => (settings.deepseek, None),
    };
    let wanted = wanted.unwrap_or(Wanted {
        model: choice.model,
        think: choice.think,
        tools: None,
        edits: None,
    });
    Ok(Start {
        server,
        model: wanted.model,
        think: wanted.think,
        tools: wanted.tools.unwrap_or(choice.tools),
        edits: wanted.edits.unwrap_or(choice.edits),
        toolboxes: settings.toolboxes,
        instructions: settings.instructions,
        email: settings.email,
        common: settings.common,
        context,
    })
}

/// What `llm.toml` begins with.
pub const TEMPLATE: &str = "\
# Settings for dialogs with language models. New dialogs use them.

# The server: \"deepseek\", or \"ollama\" for your own.
server = \"deepseek\"

# Who approves what a model does: \"settings\" for what is set below,
# \"classifier\", or \"yolo\" to allow everything without a question, also what is
# off below.
# approval = \"yolo\"

# How many steps a model may make for one question. In a step it uses one or
# more tools, and gets the results. A number, or \"unlimited\": then only Esc, an
# error or a full context stops it. With DeepSeek, every step costs money.
# max-steps = 20
# So many steps before that, the model is told, so that it can finish, or stop at
# a good place. A number, or \"off\"
# warn-steps = 5

# How many MB all images of one dialog may have together, from 1 to 100. They are
# sent again with each request. DeepSeek takes no more than about 45.
# image-mb = 10

# Your email address, for tool servers. They give it only to the few sites that
# refuse programs without one, such as Wikipedia. The model never sees it.
# email = \"me@example.com\"

[deepseek]
# The key does not go here, but in deepseek.key beside this file, which only
# you may be able to read, or in the variable DEEPSEEK_API_KEY.
model = \"deepseek-flash\"
# off, low, high or max
think = \"high\"
# Whether the model may list, read and search the files of the open workspace.
# What it finds is sent to DeepSeek. off, ask (before each step) or on
tools = \"off\"
# Whether it may also propose to change, create and replace files. Each is shown
# first, and made and saved only if you agree. off or ask
edits = \"off\"

[ollama]
address = \"http://localhost:11434\"
# Leave out to choose from the models that the server has.
# model = \"\"
# off, on, or a level that the model has. Leave out for the model's own default.
# think = \"on\"
# The size of the context, in tokens. Leave out for the model's own.
# num-ctx = 32768
# The same as above, for this server.
tools = \"off\"
edits = \"off\"

# The tools come in toolboxes: off, offer (the model opens it when it needs it)
# or open.
[toolboxes]
# List, read and search the files of the open workspace
workspace = \"open\"
# The clock, and sums with dates
time = \"offer\"
# Those of tool servers, which are programs of their own. yoke finds them while
# they run. yoke-query-proxy has:
# Ask another model, brave.ai, which can search the web. You see and agree to
# each question
# external-llm = \"off\"
# yoke-web-service has:
# Search the web and fetch pages. You see and agree to each search and address
# web = \"off\"
# Read PDF and HTML files as text: those in the workspace, and with offer or
# open also those that you attach to a message
# pdf = \"off\"

# Other states for a workspace, or for all below a folder
# [[toolboxes.workspaces]]
# folder = \"~/code/example\"
# time = \"open\"

# There is no real classifier yet. With approval = \"classifier\", a stand-in
# gives the same answer to everything that you would be asked, without looking
# at it: ask (you decide, as with the settings), allow or refuse.
# [classifier]
# stand-in = \"ask\"

# What you want every model to know, or every model in a workspace. It
# is told already which model it is, and that it works with a user in yoke.
# [prompt]
# instructions = \"Use British spelling.\"
# [[prompt.workspaces]]
# folder = \"~/code/example\"
# instructions = \"Explain each change.\"
";

/// What the settings say for all dialogs, if they can be read.
pub fn check(text: &str) -> Result<Common, String> {
    Settings::parse(text).map(|settings| settings.common)
}

pub fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Ollama => "ollama",
        Kind::DeepSeek => "deepseek",
    }
}

pub fn kind(name: &str) -> Option<Kind> {
    let mut kinds = [Kind::Ollama, Kind::DeepSeek].into_iter();
    kinds.find(|kind| kind_name(*kind) == name)
}

/// A number of steps, or a word for no limit.
fn steps(name: &str, value: &Value, none: &str) -> Result<Option<usize>, String> {
    let number = value.as_integer().and_then(|n| usize::try_from(n).ok());
    match number {
        Some(steps) if steps > 0 => Ok(Some(steps)),
        None if value.as_str() == Some(none) => Ok(None),
        _ => Err(format!("{name} must be a number from 1, or \"{none}\"")),
    }
}

impl Choice {
    fn set(
        &mut self,
        values: Table,
        mut other: impl FnMut(&str, &Value) -> Result<(), String>,
    ) -> Result<(), String> {
        for (name, value) in values {
            let text = || value.as_str().map(str::to_owned);
            match name.as_str() {
                "model" => self.model = text().ok_or("model must be the name of a model")?,
                "think" => self.think = Some(text().ok_or("think must be a level, as text")?),
                "tools" => {
                    let tools = value.as_str().and_then(Tools::parse);
                    self.tools = tools.ok_or("tools must be off, ask or on, as text")?;
                }
                "edits" => {
                    self.edits = match value.as_str() {
                        Some("off") => false,
                        Some("ask") => true,
                        _ => return Err("edits must be off or ask, as text".into()),
                    };
                }
                _ => other(&name, &value)?,
            }
        }
        Ok(())
    }
}

/// Whether it can be an address for mail. It becomes part of a header, so it has
/// only what is harmless there.
fn is_email(text: &str) -> bool {
    let plain = |part: &str, more: &str| {
        let good = |c: char| c.is_ascii_alphanumeric() || more.contains(c);
        !part.is_empty() && part.chars().all(good)
    };
    text.len() <= 254
        && text
            .split_once('@')
            .is_some_and(|(name, host)| plain(name, ".!#$%&'*+/=?^_`{|}~-") && plain(host, ".-"))
}

fn unknown(name: &str) -> String {
    format!("there is no setting \"{name}\" there")
}

/// The key from the environment or, failing that, from a file that only the
/// user can read.
fn read_key(variable: Option<String>, file: &Path) -> Result<Key, String> {
    if let Some(text) = variable.filter(|text| !text.trim().is_empty()) {
        return Key::new(&text).ok_or(format!("{KEY_VARIABLE} does not hold a key"));
    }
    let shown = printable(&file.to_string_lossy());
    let missing = || format!("there is no DeepSeek key: put it in {shown}, or in {KEY_VARIABLE}");
    let details = match fs::metadata(file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(missing()),
        details => details.map_err(|error| format!("cannot read {shown}: {error}"))?,
    };
    if details.permissions().mode() & 0o077 != 0 {
        return Err(format!("others can read the key: run chmod 600 {shown}"));
    }
    let text = fs::read_to_string(file).map_err(|e| format!("cannot read {shown}: {e}"))?;
    if text.trim().is_empty() {
        return Err(missing());
    }
    Key::new(&text).ok_or(format!("{shown} does not hold a key"))
}

/// What `--ask` waits for.
enum Next {
    Question(String),
    NoMore,
    Reply(Event),
    /// What came of the calls in the question with this number.
    Results(usize, Vec<Outcome>, Allowed),
    /// What a third party answered, for the question with this number.
    Answered(usize, Box<Outcome>),
    /// A line from the terminal, or none if there will be no more.
    Agreed(Option<String>),
    /// The pause is over.
    Again,
    Interrupt,
}

/// What `--ask` is doing about a question.
enum Doing {
    Asking(Stop),
    /// Set to stop the tools.
    Running(Arc<AtomicBool>),
    /// The user has to agree to what goes to a third party.
    Agreeing,
    /// The server is away, and is asked again soon.
    Pausing(#[expect(dead_code, reason = "it stops when it is dropped")] Sender<()>),
    Outside(#[expect(dead_code, reason = "it stops when it is dropped")] Asking),
}

/// Asks the user whether something may go to a third party. That is on
/// the terminal itself, as the input holds questions, and what is shown there
/// may go to a file.
struct Terminal {
    /// The input is the terminal, so its lines can be answers.
    is_input: bool,
    /// Its lines are being read already.
    reads: bool,
}

impl Terminal {
    fn ask(&mut self, asks: &Asks, lines: &Sender<Next>) -> io::Result<()> {
        let mut terminal = fs::OpenOptions::new();
        let mut terminal = terminal.read(true).write(true).open("/dev/tty")?;
        if let Some(look) = like_a_key(&asks.text) {
            writeln!(terminal, "{look}")?;
        }
        let (heading, text) = (asks.heading(), &asks.text);
        write!(terminal, "{heading}\n  {text}\nw sends, r refuses: ")?;
        terminal.flush()?;
        if !self.is_input && !self.reads {
            self.reads = true;
            let send = lines.clone();
            thread::spawn(move || {
                for line in BufReader::new(terminal).lines().map_while(Result::ok) {
                    let _ = send.send(Next::Agreed(Some(line)));
                }
                let _ = send.send(Next::Agreed(None));
            });
        }
        Ok(())
    }
}

/// Ends what tool servers keep for `--ask`, however it ends.
struct EndsContexts(Servers);

impl Drop for EndsContexts {
    fn drop(&mut self) {
        tools::servers::finish(&self.0.end());
    }
}

/// The toolboxes for a workspace, as the settings are now.
pub fn boxes(folder: &Path, workspace: Option<&Path>) -> Result<Boxes, String> {
    Settings::read(folder).map(|settings| settings.toolboxes.boxes(workspace))
}

/// Where the API key is, in the folder of the settings.
pub fn key_file(folder: &Path) -> PathBuf {
    folder.join(KEY_FILE)
}

/// yoke's own files, which no model may see.
pub fn private(settings: Option<&Path>, state: Option<&Path>) -> Vec<PathBuf> {
    // The key may be a link to somewhere else.
    let key = settings.map(key_file);
    let folders = [settings, state].into_iter().flatten();
    let data =
        absolute_var("XDG_DATA_HOME").or_else(|| Some(absolute_var("HOME")?.join(".local/share")));
    // What a model has deleted is not to be found there.
    let trash = data.map(|data| data.join("Trash"));
    let folders = folders.map(Path::to_owned);
    folders.chain(key).chain(trash).collect()
}

/// Asks each line of the input, as one dialog. This tries a server without the
/// editor. The model may use what is allowed, in the folder if there is one.
/// `system` replaces the system prompt.
pub fn ask_each_line(
    server: &str,
    workspace: Option<&Path>,
    mut allowed: Allowed,
    system: Option<String>,
) -> io::Result<()> {
    let kind = kind(server);
    let kind = kind.ok_or_else(|| io::Error::other("the server must be ollama or deepseek"))?;
    let folder = config::folder().ok_or_else(|| io::Error::other("HOME is not set"))?;
    let failed = |error: String| io::Error::other(printable(&error));
    let own = private(Some(&folder), Store::place().as_deref());
    let workspace = match workspace {
        Some(path) if !path.is_dir() => {
            return Err(failed("the workspace must be a folder".into()));
        }
        Some(path) => Some(path.canonicalize()?),
        None => None,
    };
    // What the model has changed, which is only here.
    let mut changed: HashMap<PathBuf, Rope> = HashMap::new();
    let mut gone: HashSet<PathBuf> = HashSet::new();
    let start = start(&folder, Some((kind, None))).map_err(failed)?;
    if start.model.is_empty() {
        let names = models(&start.server).map_err(failed)?.into_iter();
        let names = names.map(|m| m.name).collect::<Vec<_>>().join(", ");
        return Err(failed(format!(
            "set the model in llm.toml, to one of: {names}"
        )));
    }
    let system = system.unwrap_or_else(|| system::prompt(&start.model, ""));
    let remote = if start.server.is_remote() {
        " (remote)"
    } else {
        ""
    };
    eprintln!("{}{remote}, {}", start.server, printable(&start.model));
    let details = allowed.any().then(|| start.details()).and_then(Result::ok);
    let context = details.as_ref().and_then(|details| details.context);
    if details.is_some_and(|details| details.tools == Some(false)) {
        return Err(failed(format!("{} cannot use tools", start.model)));
    }

    let servers = Servers {
        folder: config::servers(),
        email: start.email.clone(),
        // The user has named the boxes, and nobody is asked.
        programs: Programs::anywhere(),
        ..Servers::default()
    };
    let _ends = EndsContexts(servers.clone());
    let others = allowed.boxes.others().map(|(name, _)| name.to_owned());
    let others: Vec<_> = others.collect();
    if !others.is_empty() {
        let found = servers.find(&others, &allowed.served);
        for notice in found.notices {
            eprintln!("[{}]", printable(&notice));
        }
        allowed.served = found.served;
        for name in others.iter().filter(|name| !allowed.served.has(name)) {
            eprintln!("[{}: no server]", printable(name));
        }
        let places = servers.places(&allowed.served.that_run());
        if !places.is_empty() {
            let places = tools::servers::shown_places(&places);
            eprintln!("[the model may run programs {places}, without a question]");
        }
    }

    let (send, next) = channel();
    let mut signals = Signals::new([SIGINT])?;
    let interrupts = send.clone();
    thread::spawn(move || {
        for _ in signals.forever() {
            let _ = interrupts.send(Next::Interrupt);
        }
    });
    let questions = send.clone();
    thread::spawn(move || {
        for line in stdin().lock().lines().map_while(Result::ok) {
            let _ = questions.send(Next::Question(line));
        }
        let _ = questions.send(Next::NoMore);
    });

    let ask = |dialog: &[Message], allowed: &Allowed, last| {
        // The system prompt is the same for the whole dialog, also if the model
        // opens a toolbox.
        let may = Some(allowed).filter(|allowed| allowed.any());
        let request = start.request(system.clone(), dialog.to_vec(), may, last);
        let events = send.clone();
        Doing::Asking(ask(request, move |event| {
            events.send(Next::Reply(event)).is_ok()
        }))
    };
    let mut dialog = Vec::new();
    let mut questions = VecDeque::new();
    let mut more = true;
    let mut doing: Option<Doing> = None;
    let mut failed = false;
    let mut out = stdout();
    // About the present question.
    let (mut number, mut begun, mut steps, mut told) = (0, 0, 0, false);
    let mut round = Round::new(start.common.limit, context);
    let (mut reply, mut thinking) = (String::new(), String::new());
    let mut calls: Vec<Call> = Vec::new();
    // What came of the calls, while something of it is asked elsewhere.
    let mut outcomes: Vec<Outcome> = Vec::new();
    let mut asked = None;
    let mut terminal = Terminal {
        is_input: stdin().is_terminal(),
        reads: false,
    };
    // Up to here, all calls have results that the model may know.
    let mut complete = 0;
    let mut tries = Tries::default();
    let mut outside = false;
    // For the next question, about an earlier one.
    let mut note: Option<String> = None;
    loop {
        if doing.is_none() {
            if let Some(text) = questions.pop_front() {
                (number, begun, steps, told) = (number + 1, dialog.len(), 0, false);
                round = Round::new(start.common.limit, context);
                complete = begun;
                tries = Tries::default();
                dialog.push(Message::user(notes::before(note.as_deref(), text)));
                doing = Some(ask(&dialog, &allowed, round.last));
            } else if !more {
                break;
            }
        }
        let event = match next.recv().map_err(io::Error::other)? {
            Next::Question(text)
                if terminal.is_input
                    && matches!(doing, Some(Doing::Agreeing))
                    && matches!(text.trim(), "w" | "r") =>
            {
                let _ = send.send(Next::Agreed(Some(text)));
                continue;
            }
            Next::Question(text) => {
                if !text.trim().is_empty() {
                    questions.push_back(text);
                }
                continue;
            }
            Next::NoMore => {
                more = false;
                continue;
            }
            Next::Interrupt => match &doing {
                Some(Doing::Asking(stop)) => {
                    stop.stop();
                    continue;
                }
                Some(Doing::Running(cancel)) => {
                    cancel.store(true, Ordering::Relaxed);
                    Event::Stopped
                }
                Some(Doing::Agreeing | Doing::Outside(_) | Doing::Pausing(_)) => Event::Stopped,
                None => break,
            },
            Next::Again => {
                if matches!(doing, Some(Doing::Pausing(_))) {
                    doing = Some(ask(&dialog, &allowed, round.last));
                }
                continue;
            }
            // They may be for a question that was stopped.
            Next::Results(of, ..) | Next::Answered(of, _) if of != number || doing.is_none() => {
                continue;
            }
            Next::Agreed(_) if !matches!(doing, Some(Doing::Agreeing)) => continue,
            next @ (Next::Results(..) | Next::Answered(..) | Next::Agreed(_)) => {
                let waits = outcomes.iter().position(|o| o.asks.is_some());
                match next {
                    Next::Results(_, found, now) => {
                        allowed = now;
                        outcomes = found;
                    }
                    Next::Answered(_, answer) => {
                        if let Some(place) = asked {
                            outcomes[place] = *answer;
                            if !round.takes(&outcomes) {
                                outcomes[place] = Outcome::refused(&calls[place], tools::FULL);
                            }
                        }
                    }
                    Next::Agreed(line) => {
                        let Some(place) = waits else { continue };
                        let call = &calls[place];
                        terminal.reads &= line.is_some();
                        match line.as_deref().map(str::trim) {
                            Some("w") => {
                                let Some(asks) = outcomes[place].asks.clone() else {
                                    continue;
                                };
                                let send = send.clone();
                                let report = move |outcome| {
                                    let _ = send.send(Next::Answered(number, Box::new(outcome)));
                                };
                                let asking = tools::send(
                                    call,
                                    &mut outcomes[place],
                                    &asks,
                                    &allowed.served,
                                    &servers,
                                    report,
                                );
                                if let Some(asking) = asking {
                                    asked = Some(place);
                                    outside = true;
                                    eprintln!("[{}]", asks.doing());
                                    doing = Some(Doing::Outside(asking));
                                    continue;
                                }
                            }
                            Some("r") | None => {
                                outcomes[place] = Outcome::refused(call, tools::servers::REFUSED);
                            }
                            // Not an answer, so it is asked again.
                            Some(_) => {}
                        }
                    }
                    _ => {}
                }
                outcomes = round.take(&calls, outcomes);
                let waits = outcomes.iter().position(|o| o.asks.is_some());
                if let Some(place) = waits {
                    let Some(asks) = outcomes[place].asks.clone() else {
                        continue;
                    };
                    doing = Some(Doing::Agreeing);
                    if let Err(error) = terminal.ask(&asks, &send) {
                        eprintln!("[no terminal to ask you: {error}]");
                        let _ = send.send(Next::Agreed(None));
                    }
                    continue;
                }
                for outcome in &outcomes {
                    if let Some(change) = &outcome.change {
                        let name = printable(&change.name);
                        match change.kind {
                            tools::Kind::Edit => eprintln!("[change in {name}:{}]", change.line),
                            tools::Kind::Create => eprintln!("[new file {name}]"),
                            tools::Kind::Replace => {
                                eprintln!("[new text for {name}:{}]", change.line)
                            }
                            tools::Kind::Delete => eprintln!("[to the trash: {name}]"),
                            tools::Kind::Move => {
                                eprintln!("[moved: {name} to {}]", printable(change.destination()))
                            }
                        }
                        for line in &change.shown {
                            eprintln!("{}", printable(line));
                        }
                        picture(change, &mut changed, &mut gone);
                    }
                    let why = outcome.why.as_deref().map(printable);
                    let why = why.map(|why| format!(" ({why})"));
                    let size = outcome.result.chars().count();
                    let what = if outcome.failed {
                        printable(outcome.result.trim_end()) + &why.unwrap_or_default()
                    } else {
                        format!("{size} characters")
                    };
                    eprintln!("[{}: {what}]", printable(&outcome.label));
                }
                let left = round.note(steps, told);
                told |= left.is_some();
                dialog.extend(results(&calls, &outcomes, left.as_deref()));
                calls.clear();
                outcomes.clear();
                complete = dialog.len();
                outside = false;
                doing = Some(ask(&dialog, &allowed, round.last));
                continue;
            }
            Next::Reply(event) => event,
        };
        let by_user = event == Event::Stopped;
        let ended = match event {
            Event::Waiting(phase) => {
                eprintln!("[{}]", phase_text(phase));
                continue;
            }
            // Not part of the reply, so it can be left out with 2>/dev/null.
            Event::Thinking(text) => {
                eprint!("{}", lines(&text));
                thinking += &text;
                continue;
            }
            Event::Text(text) => {
                if reply.is_empty() {
                    eprintln!("\n[reply]");
                }
                write!(out, "{}", lines(&text))?;
                out.flush()?;
                reply += &text;
                continue;
            }
            Event::Call(call) => {
                calls.push(call);
                continue;
            }
            Event::Done(usage, ending) => {
                round.usage = usage;
                tries = Tries::default();
                let again = ending == Ending::Calls && !round.last;
                if !again {
                    calls.clear();
                }
                dialog.push(Message::Model {
                    text: std::mem::take(&mut reply),
                    thinking: std::mem::take(&mut thinking),
                    calls: calls.clone(),
                });
                let cut = match ending {
                    Ending::Whole => "",
                    Ending::Calls if again => ", tools wanted",
                    Ending::Calls => ", stopped as it still wanted tools",
                    Ending::CutOff => ", cut off by a limit on its length",
                };
                let count = format!("{} tokens read, {} written{cut}", usage.read, usage.written);
                if !again {
                    count
                } else {
                    writeln!(out)?;
                    eprintln!("[{count}]");
                    let may_run = round.may_run(steps);
                    steps += 1;
                    let cancel = Arc::new(AtomicBool::new(false));
                    doing = Some(Doing::Running(Arc::clone(&cancel)));
                    let (send, calls) = (send.clone(), calls.clone());
                    let workspace = match &workspace {
                        Some(path) => {
                            let workspace = Workspace::new(path, &own, open(&changed))?;
                            let workspace = workspace.pictured_without(gone.clone());
                            Some(workspace.with_known(Known::of(&dialog)))
                        }
                        None => None,
                    };
                    let (servers, mut allowed) = (servers.clone(), allowed.clone());
                    thread::spawn(move || {
                        let outcomes = if may_run {
                            tools::run(workspace.as_ref(), &servers, &mut allowed, &calls, &cancel)
                        } else {
                            tools::refuse_all(&calls, tools::NO_MORE)
                        };
                        let _ = send.send(Next::Results(number, outcomes, allowed));
                    });
                    continue;
                }
            }
            Event::Stopped => "stopped".into(),
            Event::Failed(failure) => {
                let why = match tries.after(&failure, tries::PAUSE) {
                    Ok(pause) if tries.time() + pause <= PATIENCE => {
                        let seconds = pause.as_secs();
                        let why = printable(&failure.why);
                        eprintln!("\n[{why}. Trying again in {seconds} s]");
                        reply.clear();
                        thinking.clear();
                        let send = send.clone();
                        let again = move || drop(send.send(Next::Again));
                        doing = Some(Doing::Pausing(tries::later(pause, again)));
                        continue;
                    }
                    Ok(_) => failure.why,
                    Err(why) => why,
                };
                failed = true;
                printable(&why)
            }
        };
        let replied =
            matches!(dialog.last(), Some(Message::Model { calls, .. }) if calls.is_empty());
        // The last one only had its calls refused.
        let limited = steps > 0 && !start.common.limit.may_go_on(steps - 1);
        let limited = limited.then(|| steps - 1);
        let mut done = 0;
        if !replied {
            if outside {
                // The model has to know that it asked.
                for (call, outcome) in calls.iter().zip(&mut outcomes) {
                    outcome.stop(call);
                }
                let left = round.note(steps, told);
                dialog.extend(results(&calls, &outcomes, left.as_deref()));
                complete = dialog.len();
                outside = false;
            }
            // Its steps count, and a half reply does not.
            dialog.truncate(complete);
            let calls_made = |message: &&Message| matches!(message, Message::Model { .. });
            done = dialog[begun..].iter().filter(calls_made).count();
            if limited.is_none() && done > 0 {
                eprintln!("\n[{} for the next question]", kept(done));
            }
            reply.clear();
            thinking.clear();
            calls.clear();
            outcomes.clear();
        }
        // Otherwise nothing of it is sent, and the note is still about the one
        // before it.
        if replied || done > 0 {
            note = notes::after_steps(limited, done, by_user);
        }
        writeln!(out)?;
        eprintln!("[{ended}]");
        doing = None;
    }
    if failed {
        return Err(io::Error::other("not every question was answered"));
    }
    Ok(())
}

/// What the model gets for its calls, with a note from yoke below one result.
fn results(calls: &[Call], outcomes: &[Outcome], note: Option<&str>) -> Vec<Message> {
    let place = notes::place(outcomes.iter());
    let results = calls.iter().zip(outcomes).enumerate();
    let note = |i| note.filter(|_| i == place);
    let results = results.map(|(i, (call, outcome))| outcome.message(call, note(i)));
    results.collect()
}

/// Makes a change only in the picture that the model has of the files: their
/// texts, and those that are gone.
fn picture(
    change: &tools::Change,
    texts: &mut HashMap<PathBuf, Rope>,
    gone: &mut HashSet<PathBuf>,
) {
    let from = &change.path;
    match change.kind {
        tools::Kind::Edit | tools::Kind::Create | tools::Kind::Replace => {
            gone.remove(from);
            texts.insert(from.clone(), change.text.clone());
        }
        tools::Kind::Delete => {
            texts.remove(from);
            gone.insert(from.clone());
        }
        tools::Kind::Move => {
            let text = texts.remove(from).or_else(|| {
                let loaded = yoke_workspace::load(from).ok()?;
                (!loaded.binary && !loaded.lossy).then_some(loaded.text)
            });
            gone.insert(from.clone());
            match (&change.to, text) {
                (Some((to, _)), Some(text)) => {
                    gone.remove(to);
                    texts.insert(to.clone(), text);
                }
                _ => eprintln!("[it is no text, so the model does not see it at its new place]"),
            }
        }
    }
}

/// As if they were open in the editor.
fn open(texts: &HashMap<PathBuf, Rope>) -> HashMap<PathBuf, OpenText> {
    let open = |(path, text): (&PathBuf, &Rope)| {
        let text = OpenText {
            text: text.clone(),
            id: 0,
            version: 0,
            lossy: false,
        };
        (path.clone(), text)
    };
    texts.iter().map(open).collect()
}

/// Text from a model, made safe for the terminal.
fn lines(text: &str) -> String {
    let lines: Vec<_> = text.split('\n').map(printable).collect();
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::Boxes;

    #[test]
    fn the_settings_for_models_are_read_and_mistakes_explained() {
        assert_eq!(Settings::parse(""), Ok(Settings::default()));
        let mut template = Settings::parse(TEMPLATE).unwrap();
        assert_eq!(template.toolboxes.boxes(None), Boxes::default());
        template.toolboxes = Toolboxes::default();
        assert_eq!(template, Settings::default());
        // Those that are comments are the defaults as well.
        let steps = TEMPLATE.lines().filter_map(|line| line.strip_prefix("# "));
        let steps: Vec<_> = steps.filter(|l| l.contains("-steps = ")).collect();
        assert_eq!(steps.len(), 2);
        assert_eq!(Settings::parse(&steps.join("\n")), Ok(Settings::default()));
        let text = "[deepseek]\nmodel = 'x'\nthink = 'off'\n\
            [ollama]\naddress = 'http://server.local:11434'\nmodel = 'y'\nthink = 'on'\nnum-ctx = 8192";
        let settings = Settings::parse(text).unwrap();
        let choice = |model: &str, think: &str| Choice {
            model: model.into(),
            think: Some(think.into()),
            tools: Tools::Off,
            edits: false,
        };
        assert_eq!(settings.deepseek, choice("x", "off"));
        assert_eq!(settings.ollama, choice("y", "on"));
        assert_eq!(settings.address, "http://server.local:11434");
        assert_eq!(settings.context, Some(8192));
        assert_eq!(settings.server, Kind::DeepSeek);
        let text = "[deepseek]\ntools = 'ask'\n[ollama]\ntools = 'on'";
        let both = Settings::parse(text).unwrap();
        assert_eq!(
            (both.deepseek.tools, both.ollama.tools),
            (Tools::Ask, Tools::On)
        );
        let settings = Settings::parse("server = 'ollama'").unwrap();
        assert_eq!(settings.server, Kind::Ollama);
        assert_eq!(settings.common, Common::default());
        assert_eq!(settings.email, None);
        let settings = Settings::parse("email = 'me+x@mail.example.com'").unwrap();
        assert_eq!(settings.email.as_deref(), Some("me+x@mail.example.com"));
        for wrong in [
            "",
            "me",
            "@a.b",
            "me@",
            "a@b@c",
            "a b@c",
            "a@b\\r\\nX: y",
            "é@b",
            "a@b)",
        ] {
            let error = Settings::parse(&format!("email = \"{wrong}\"")).unwrap_err();
            assert_eq!(error, "email must be an address for mail", "{wrong}");
        }
        let stand_in = |answer| Ok(Approval::Classifier(Classifier::StandIn(answer)));
        for (text, expected) in [
            ("approval = 'yolo'", Ok(Approval::Yolo)),
            ("approval = 'classifier'", stand_in(Decision::Ask)),
            (
                "approval = 'classifier'\n[classifier]\nstand-in = 'allow'",
                stand_in(Decision::Allow),
            ),
            ("[classifier]\nstand-in = 'refuse'", Ok(Approval::Settings)),
        ] {
            assert_eq!(check(text).map(|set| set.approval), expected, "{text}");
        }
        let steps = |text: &str| check(text).map(|set| set.limit.most);
        assert_eq!(steps(""), Ok(Some(20)));
        assert_eq!(steps("max-steps = 1"), Ok(Some(1)));
        assert_eq!(steps("max-steps = 5000"), Ok(Some(5000)));
        assert_eq!(steps("max-steps = 'unlimited'"), Ok(None));
        for wrong in ["0", "-1", "2.5", "true", "'20'", "'none'", "[1]"] {
            let error = "max-steps must be a number from 1, or \"unlimited\"";
            let found = steps(&format!("max-steps = {wrong}"));
            assert_eq!(found, Err(error.into()), "{wrong}");
        }
        let warn = |text: &str| check(text).map(|set| set.limit.warn);
        assert_eq!(warn(""), Ok(Some(5)));
        assert_eq!(warn("warn-steps = 1"), Ok(Some(1)));
        assert_eq!(warn("warn-steps = 'off'"), Ok(None));
        for wrong in ["0", "-1", "true", "'none'"] {
            let error = "warn-steps must be a number from 1, or \"off\"";
            let found = warn(&format!("warn-steps = {wrong}"));
            assert_eq!(found, Err(error.into()), "{wrong}");
        }
        let images = |text: &str| check(text).map(|set| set.images);
        assert!(TEMPLATE.contains("\n# image-mb = 10\n"));
        for (text, expected) in [
            ("", 10_000_000),
            ("image-mb = 1", 1_000_000),
            ("image-mb = 100", 100_000_000),
        ] {
            assert_eq!(images(text), Ok(expected), "{text}");
        }
        for wrong in ["0", "-1", "101", "2.5", "true", "'20'", "'unlimited'"] {
            let error = "image-mb must be a whole number from 1 to 100";
            let found = images(&format!("image-mb = {wrong}"));
            assert_eq!(found, Err(error.into()), "{wrong}");
        }
        for (text, expected) in [
            ("[ollama]\nx =", "line 2"),
            ("model = 'x'", "no setting \"model\""),
            ("[ollama]\nmax-steps = 5", "no setting \"max-steps\""),
            ("approval = 'on'", "approval must be"),
            ("email = 1", "email must be"),
            ("[classifier]\nstand-in = 'yes'", "stand-in must be"),
            ("[classifier]\nmodel = 'x'", "no setting \"model\""),
            ("server = 'other'", "server must be"),
            ("[other]", "no section \"other\""),
            ("[external-llm]", "no section \"external-llm\""),
            ("[deepseek]\naddress = 'http://x'", "no setting \"address\""),
            ("[deepseek]\nkey = 'x'", "no setting \"key\""),
            ("[deepseek]\nthink = 'xhigh'", "think for deepseek"),
            ("[ollama]\nmodel = 1", "model must be"),
            ("[ollama]\naddress = 'server'", "not an address"),
            ("[ollama]\nnum-ctx = 0", "num-ctx must be"),
            ("[ollama]\ntools = true", "tools must be"),
        ] {
            let error = Settings::parse(text).unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn the_box_of_a_server_is_off_unless_the_user_turns_it_on() {
        let settings = Settings::parse("[toolboxes]\nexternal-llm = 'offer'").unwrap();
        let boxes = settings.toolboxes.boxes(None);
        let others: Vec<_> = boxes.others().collect();
        assert_eq!(others, [("external-llm", tools::State::Offer)]);
        let boxes = Settings::parse(TEMPLATE).unwrap().toolboxes.boxes(None);
        assert_eq!(boxes.others().count(), 0);
    }

    #[test]
    fn the_key_must_be_private() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join(KEY_FILE);
        let error = |variable: Option<&str>| {
            let result = read_key(variable.map(str::to_owned), &file);
            result.err().unwrap_or_default()
        };
        assert!(error(None).contains("there is no DeepSeek key"));
        fs::write(&file, "secret\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        assert!(error(None).contains("chmod 600"));
        // The environment comes first, unless it is empty.
        assert_eq!(error(Some("other")), "");
        assert!(error(Some("")).contains("chmod 600"));
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(error(None), "");
        fs::write(&file, "se cret").unwrap();
        let message = error(None);
        assert!(message.contains("does not hold a key") && !message.contains("cret "));
        fs::write(&file, "\n").unwrap();
        assert!(error(None).contains("there is no DeepSeek key"));
    }

    #[test]
    fn what_a_model_moves_is_only_pictured() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        fs::write(root.join("a"), "a\n").unwrap();
        let (mut texts, mut gone) = (HashMap::new(), HashSet::new());
        let mut dialog = Vec::new();
        let mut run = |name: &str, arguments: serde_json::Value| {
            let calls = [Call {
                id: String::new(),
                name: name.into(),
                arguments: arguments.to_string(),
            }];
            let workspace = Workspace::new(&root, &[], open(&texts)).unwrap();
            let workspace = workspace
                .pictured_without(gone.clone())
                .with_known(Known::of(&dialog));
            let workspace = workspace.with_edits(Vec::new());
            let outcome = workspace.run(&calls, &AtomicBool::new(false)).remove(0);
            if let Some(change) = &outcome.change {
                picture(change, &mut texts, &mut gone);
            }
            dialog.push(Message::Model {
                text: String::new(),
                thinking: String::new(),
                calls: calls.to_vec(),
            });
            dialog.push(outcome.message(&calls[0], None));
            outcome.result
        };
        let path = |path: &str| serde_json::json!({ "path": path });
        let moved = |from: &str, to: &str| serde_json::json!({ "from": from, "to": to });
        assert_eq!(run("move_file", moved("a", "new/b")), "moved a to new/b");
        assert!(run("read_file", path("a")).starts_with("error: there is no file a"));
        assert_eq!(run("list_files", serde_json::json!({})), "new/b (2 B)\n");
        let search = run("search_files", serde_json::json!({ "pattern": "a" }));
        assert_eq!(search, "new/b:1: a\n");
        // Something else can be created there.
        let new = serde_json::json!({ "path": "a", "text": "new\n" });
        assert_eq!(run("create_file", new), "created a");
        assert_eq!(run("move_file", moved("a", "c")), "moved a to c");
        assert_eq!(run("read_file", path("c")), "1: new\n");
        assert_eq!(run("delete_file", path("c")), "moved c to the trash");
        assert_eq!(run("read_file", path("new/b")), "1: a\n");
        assert_eq!(
            run("delete_file", path("new/b")),
            "moved new/b to the trash"
        );
        assert!(run("list_files", serde_json::json!({})).starts_with("error: "));
        assert_eq!(fs::read_to_string(root.join("a")).unwrap(), "a\n");
        assert!(!root.join("new").exists());
    }
}

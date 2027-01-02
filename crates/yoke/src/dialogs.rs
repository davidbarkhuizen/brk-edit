//! Dialogs with language models, kept in files. All of it happens on a thread
//! of its own.
//!
//! A file has a line of JSON for each message, and is locked while its dialog
//! is open.

use std::collections::HashMap;
use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use jiff::Timestamp;
use serde_json::{Value, json};
use yoke_llm::{Call, Kind, Usage};
use yoke_tui::printable;

use crate::approval::{By, Decision, Verdict};
use crate::disk::Id;
use crate::llm::{self, Tools};
use crate::notes;
use crate::tools::{Allowed, Asks, Boxes, Outcome, Served};
use crate::words::{block, names, size, stopped_after};

const EXTENSION: &str = "jsonl";

/// Raised when an older yoke could not read the files, or this one could not
/// read older files. Only this one is read.
const VERSION: u64 = 4;

/// The note of an image that is not in the file, as after a power cut.
const NOT_KEPT: &str = "it was not kept";

/// Something that goes with a question, as it was when it was attached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
    /// Such as the file and the lines.
    pub name: String,
    /// Such as "text" or "zip", for the user and the model.
    pub what: String,
    /// The size of the file, not of what is sent.
    pub bytes: u64,
    pub content: Content,
    /// What is missing of it, or why nothing is sent.
    pub note: Option<String>,
}

/// What is kept of an attachment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Text(String),
    Image(Image),
    Nothing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub format: ImageFormat,
    pub width: u32,
    pub height: u32,
    /// Shared, as it is large.
    pub base64: Arc<str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
}

names! { ImageFormat { Png: "png", Jpeg: "jpeg" } }

impl ImageFormat {
    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
        }
    }
}

impl Attachment {
    pub fn text(name: String, text: String) -> Self {
        Self {
            name,
            what: "text".into(),
            bytes: text.len() as u64,
            content: Content::Text(text),
            note: None,
        }
    }

    pub fn image(&self) -> Option<&Image> {
        match &self.content {
            Content::Image(image) => Some(image),
            _ => None,
        }
    }

    /// As the model gets it. An image that goes with the message has a number.
    pub fn sent(&self, number: Option<usize>) -> String {
        let Self { what, .. } = self;
        // A name with a line end could look like other text.
        let name = printable(&self.name);
        match (&self.content, self.note.as_deref()) {
            (Content::Text(text), _) => format!("{name}:\n{}", block("", text)),
            (Content::Image(_), _) => match number {
                Some(number) => format!("{name}: image {number} of this message"),
                None => format!("{name} ({what}): this model cannot see it"),
            },
            (Content::Nothing, Some(NOT_KEPT)) => format!("{name} ({what}): {NOT_KEPT}"),
            (Content::Nothing, note) => {
                let size = size(self.bytes);
                let note = note.map(|note| format!(" {note}")).unwrap_or_default();
                format!("{name} ({what}, {size}): yoke did not send the content.{note}")
            }
        }
    }

    fn to_json(&self) -> Value {
        let (sent, text, image) = match &self.content {
            Content::Text(text) => ("text", Some(text), None),
            Content::Image(image) => ("image", None, Some(image)),
            Content::Nothing => ("name only", None, None),
        };
        json!({
            "name": self.name,
            "what": self.what,
            "bytes": self.bytes,
            "sent": sent,
            "text": text,
            "note": self.note,
            "width": image.map(|image| image.width),
            "height": image.map(|image| image.height),
        })
    }

    /// An image is empty until its own line is read.
    fn from_json(value: &Value) -> Option<Self> {
        let text = |value: &Value| value.as_str().map(str::to_owned);
        let pixels = |value: &Value| value.as_u64()?.try_into().ok();
        Some(Self {
            name: text(&value["name"])?,
            what: text(&value["what"])?,
            bytes: value["bytes"].as_u64()?,
            content: match value["sent"].as_str()? {
                "text" => Content::Text(text(&value["text"])?),
                "image" => Content::Image(Image {
                    format: ImageFormat::Png,
                    width: pixels(&value["width"])?,
                    height: pixels(&value["height"])?,
                    base64: "".into(),
                }),
                "name only" => Content::Nothing,
                _ => return None,
            },
            note: text(&value["note"]),
        })
    }
}

/// A question and what came back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exchange {
    pub question: String,
    /// In whole seconds, as in the file. None if that does not say.
    pub asked: Option<SystemTime>,
    pub attached: Vec<Attachment>,
    pub kind: Kind,
    pub model: String,
    pub think: Option<String>,
    pub tools: Tools,
    /// The model could propose changes.
    pub edits: bool,
    /// It was asked in yolo mode, so the three above and the toolboxes are not
    /// what the user has set.
    pub yolo: bool,
    /// Whether the model takes images, as it was when this was asked. It holds
    /// for all images of the dialog. None if there were none.
    pub takes_images: Option<bool>,
    /// What yoke told the model before the question.
    pub note: Option<String>,
    /// The toolboxes when it was asked.
    pub boxes: Boxes,
    /// What tool servers have for this dialog. It counts from here on.
    pub served: Served,
    /// The system prompt of the dialog. Only the first question has it, and
    /// those that went to another model than the one before.
    pub system: String,
    /// What came before the reply, if the model used tools.
    pub steps: Vec<Step>,
    pub thinking: String,
    pub reply: String,
    pub usage: Option<Usage>,
    /// None while the reply arrives.
    pub end: Option<End>,
}

/// A request that ended in calls, and what came of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub thinking: String,
    pub text: String,
    pub calls: Vec<(Call, Outcome)>,
    pub usage: Usage,
    /// The model knows what came of the calls.
    pub sent: bool,
    /// What yoke told the model below the results.
    pub note: Option<String>,
}

fn call_to_json((call, outcome): &(Call, Outcome)) -> Value {
    json!({
        "id": call.id,
        "name": call.name,
        "arguments": call.arguments,
        "result": outcome.result,
        "failed": outcome.failed,
        "why": outcome.why,
        "by": outcome.by.map(By::name),
        "verdict": outcome.verdict.as_ref().map(|verdict| json!({
            "from": verdict.from,
            "answer": verdict.answer.name(),
            "reason": verdict.reason,
        })),
    })
}

impl Step {
    /// The note below the result of the call with this place, if it is there.
    pub fn note_at(&self, place: usize) -> Option<&str> {
        let note = self.note.as_deref()?;
        let outcomes = self.calls.iter().map(|(_, outcome)| outcome);
        (notes::place(outcomes) == place).then_some(note)
    }

    pub fn line(&self) -> String {
        let calls = self.calls.iter().map(call_to_json);
        let line = json!({
            "from": "step",
            "time": time(SystemTime::now()),
            "thinking": self.thinking,
            "text": self.text,
            "calls": calls.collect::<Vec<_>>(),
            "note": self.note,
            "tokens_read": self.usage.read,
            "tokens_written": self.usage.written,
        });
        format!("{line}\n")
    }

    /// For something that goes to a third party now, as it may be the last
    /// that is heard of this step.
    pub fn asked_line(&self, place: usize, asks: &Asks) -> String {
        let call = &self.calls[place];
        let line = json!({
            "from": "asked",
            "time": time(SystemTime::now()),
            "thinking": "",
            "text": "",
            "to": asks.to,
            "question": asks.text,
            "calls": [call_to_json(call)],
            "tokens_read": self.usage.read,
            "tokens_written": self.usage.written,
        });
        format!("{line}\n")
    }

    fn read(line: &Value) -> Option<Self> {
        let text = |value: &Value| value.as_str().map(str::to_owned);
        let calls = line["calls"].as_array()?.iter().map(|line| {
            let call = Call {
                id: text(&line["id"])?,
                name: text(&line["name"])?,
                arguments: text(&line["arguments"])?,
            };
            let failed = line["failed"].as_bool()?;
            let result = text(&line["result"])?;
            let mut outcome = Outcome::again(&call, result, failed, text(&line["why"]));
            outcome.by = line["by"].as_str().and_then(By::parse);
            let verdict = &line["verdict"];
            outcome.verdict = verdict["answer"]
                .as_str()
                .and_then(Decision::parse)
                .zip(text(&verdict["from"]).zip(text(&verdict["reason"])))
                .map(|(answer, (from, reason))| {
                    Box::new(Verdict {
                        from,
                        answer,
                        reason,
                    })
                });
            Some((call, outcome))
        });
        Some(Self {
            thinking: text(&line["thinking"])?,
            text: text(&line["text"])?,
            calls: calls.collect::<Option<_>>()?,
            usage: Usage {
                read: line["tokens_read"].as_u64()?,
                written: line["tokens_written"].as_u64()?,
            },
            sent: true,
            note: text(&line["note"]),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    Whole,
    CutOff,
    Stopped,
    Failed(String),
}

impl Exchange {
    /// The toolboxes, with those that the model has opened since.
    pub fn boxes_now(&self) -> Boxes {
        let mut boxes = self.boxes.clone();
        boxes.open_as_in(self.steps.iter().flat_map(|step| &step.calls));
        boxes
    }

    /// What the model may use now.
    pub fn allowed(&self) -> Allowed {
        Allowed {
            boxes: self.boxes_now(),
            edits: self.edits,
            served: self.served.clone(),
        }
    }

    /// The toolboxes that are on, but that no server has.
    pub fn without_server(&self) -> Vec<String> {
        let others = self.boxes.others().map(|(name, _)| name);
        let missing = others.filter(|name| !self.served.has(name));
        missing.map(str::to_owned).collect()
    }

    /// How many steps the model knows the results of. The one in which it was
    /// told that there are no more does not count.
    pub fn completed(&self) -> usize {
        let sent = self.steps.iter().filter(|step| step.sent).count();
        stopped_after(self).unwrap_or(sent)
    }

    pub fn is_replied(&self) -> bool {
        matches!(self.end, Some(End::Whole | End::CutOff))
    }

    /// It was interrupted, but its steps count, and it can go on.
    pub fn is_held(&self) -> bool {
        let ended = self.end.is_some() && !self.is_replied();
        ended && self.steps.iter().any(|step| step.sent)
    }

    /// Whether it goes with later questions. Without a reply, there are only
    /// steps, and they need a model that may use tools.
    pub fn counts(&self, tools: bool) -> bool {
        // If it does not know what it changed, it may do that again.
        self.is_replied() || (tools && self.is_held())
    }

    /// The question with what yoke says before it, which is about steps.
    /// `images` if they go with it.
    pub fn sent_with_note(&self, tools: bool, images: bool) -> String {
        let note = self.note.as_deref().filter(|_| tools);
        notes::before(note, self.sent(images))
    }

    /// The question as the model gets it, after what is attached.
    pub fn sent(&self, images: bool) -> String {
        let mut sent = String::new();
        for (attachment, number) in self.numbered(images) {
            sent += &format!("{}\n\n", attachment.sent(number));
        }
        sent + &self.question
    }

    /// What is attached. Images have the number with which they are sent, if
    /// they are.
    pub fn numbered(&self, images: bool) -> impl Iterator<Item = (&Attachment, Option<usize>)> {
        let mut count = 0;
        self.attached.iter().map(move |attachment| {
            let sent = images && attachment.image().is_some();
            count += usize::from(sent);
            (attachment, sent.then_some(count))
        })
    }

    /// In the order in which they are sent.
    pub fn images(&self) -> impl Iterator<Item = &Image> {
        self.attached.iter().filter_map(Attachment::image)
    }

    /// Whether it is part of what is sent, or can be later.
    pub fn stays(&self) -> bool {
        self.end.is_none() || self.counts(true)
    }

    /// The line of the question, and one for each image.
    pub fn question_lines(&self) -> String {
        let attached = self.attached.iter().map(Attachment::to_json);
        let images = self.images().zip(1..).map(|(image, number)| {
            let line = json!({
                "from": "image",
                "number": number,
                "format": image.format.name(),
                "base64": &*image.base64,
            });
            format!("{line}\n")
        });
        let images: Vec<_> = images.collect();
        let line = json!({
            "from": "user",
            "time": self.asked.map(time),
            "server": llm::kind_name(self.kind),
            "model": self.model,
            "think": self.think,
            "tools": self.tools.name(),
            "edits": self.edits,
            "yolo": self.yolo,
            "takes_images": self.takes_images,
            "images": images.len(),
            "note": self.note,
            "boxes": self.boxes.to_json(),
            "system": self.system,
            "text": self.question,
            "attached": attached.collect::<Vec<_>>(),
        });
        format!("{line}\n{}", images.concat())
    }

    /// For what was found about tool servers.
    pub fn servers_line(&self) -> String {
        let line = json!({
            "from": "servers",
            "time": time(SystemTime::now()),
            "servers": self.served.to_json(),
        });
        format!("{line}\n")
    }

    pub fn reply_line(&self) -> String {
        let (end, why) = match &self.end {
            Some(End::Whole) => ("whole", None),
            Some(End::CutOff) => ("cut off", None),
            Some(End::Stopped) | None => ("stopped", None),
            Some(End::Failed(why)) => ("failed", Some(why)),
        };
        let line = json!({
            "from": "model",
            "time": time(SystemTime::now()),
            "thinking": self.thinking,
            "text": self.reply,
            "end": end,
            "why": why,
            "tokens_read": self.usage.map(|usage| usage.read),
            "tokens_written": self.usage.map(|usage| usage.written),
        });
        format!("{line}\n")
    }

    fn from_question(line: &Value) -> Option<Self> {
        let attached = line["attached"].as_array().into_iter().flatten();
        let attached = attached.map(Attachment::from_json);
        Some(Self {
            question: line["text"].as_str()?.to_owned(),
            asked: line["time"].as_str().and_then(parse_time),
            attached: attached.collect::<Option<_>>()?,
            kind: llm::kind(line["server"].as_str()?)?,
            model: line["model"].as_str()?.to_owned(),
            think: line["think"].as_str().map(str::to_owned),
            tools: Tools::parse(line["tools"].as_str()?)?,
            edits: line["edits"].as_bool().unwrap_or(false),
            yolo: line["yolo"].as_bool().unwrap_or(false),
            takes_images: line["takes_images"].as_bool(),
            note: line["note"].as_str().map(str::to_owned),
            boxes: Boxes::from_json(&line["boxes"]),
            served: Served::default(),
            system: line["system"].as_str().unwrap_or("").to_owned(),
            steps: Vec::new(),
            thinking: String::new(),
            reply: String::new(),
            usage: None,
            end: Some(End::Failed("no reply was kept".into())),
        })
    }

    /// Fills the image with this number, which has to be empty.
    fn add_image(&mut self, line: &Value) -> Option<()> {
        let place = usize::try_from(line["number"].as_u64()?).ok()?;
        let attached = self.attached.iter_mut();
        let mut images = attached.filter_map(|a| match &mut a.content {
            Content::Image(image) => Some(image),
            _ => None,
        });
        let image = images.nth(place.checked_sub(1)?)?;
        if !image.base64.is_empty() {
            return None;
        }
        image.format = ImageFormat::parse(line["format"].as_str()?)?;
        image.base64 = line["base64"].as_str()?.into();
        Some(())
    }

    /// The file ended before all images were in it.
    fn leave_out_missing_images(&mut self) {
        for attachment in &mut self.attached {
            if matches!(&attachment.content, Content::Image(image) if image.base64.is_empty()) {
                attachment.content = Content::Nothing;
                attachment.note = Some(NOT_KEPT.into());
            }
        }
    }

    fn add_reply(&mut self, line: &Value) -> Option<()> {
        self.reply = line["text"].as_str()?.to_owned();
        self.thinking = line["thinking"].as_str()?.to_owned();
        self.end = Some(match line["end"].as_str()? {
            "whole" => End::Whole,
            "cut off" => End::CutOff,
            "stopped" => End::Stopped,
            _ => End::Failed(line["why"].as_str().unwrap_or("failed").to_owned()),
        });
        let read = line["tokens_read"].as_u64();
        let written = line["tokens_written"].as_u64();
        self.usage = read
            .zip(written)
            .map(|(read, written)| Usage { read, written });
        Some(())
    }
}

/// A file in the list.
#[derive(Debug)]
pub struct Entry {
    pub file: PathBuf,
    /// The first question.
    pub question: String,
    pub workspace: PathBuf,
    pub used: SystemTime,
}

pub enum Job {
    /// Adds a line, and creates the file for the first one.
    Add {
        id: Id,
        workspace: PathBuf,
        line: String,
    },
    Close(Id),
    List,
    Open {
        id: Id,
        file: PathBuf,
    },
    /// How many could be cleared?
    Count,
    Clear,
    /// Answers once all before it is done.
    Finish(Sender<()>),
}

pub enum Done {
    /// This dialog is not being kept.
    NotKept(Id, io::Error),
    Listed(Vec<Entry>),
    Opened(Id, Vec<Exchange>),
    /// It is open here, as this one.
    AlreadyOpen(Id),
    NotOpened(String),
    Counted {
        files: usize,
        bytes: u64,
    },
    Cleared {
        deleted: usize,
        /// They are open, or cannot be deleted.
        left: usize,
    },
}

/// Starts the thread. It ends when the sender is dropped.
pub fn start(folder: PathBuf, respond: impl Fn(Done) + Send + 'static) -> Sender<Job> {
    let (sender, jobs) = channel();
    thread::spawn(move || {
        // None if writing failed: a file with a gap would mislead.
        let mut open: HashMap<Id, Option<Log>> = HashMap::new();
        for job in jobs {
            match job {
                Job::Add {
                    id,
                    workspace,
                    line,
                } => {
                    let log = match open.remove(&id) {
                        Some(None) => Ok(None),
                        Some(log) => Ok(log),
                        None => Log::create(&folder, &workspace).map(Some),
                    };
                    let log = log.and_then(|mut log| {
                        if let Some(log) = &mut log {
                            log.add(&line)?;
                        }
                        Ok(log)
                    });
                    open.insert(
                        id,
                        log.unwrap_or_else(|error| {
                            respond(Done::NotKept(id, error));
                            None
                        }),
                    );
                }
                Job::Close(id) => drop(open.remove(&id)),
                Job::List => respond(Done::Listed(list(&folder))),
                Job::Open { id, file } => {
                    let same = |log: &Option<Log>| log.as_ref().is_some_and(|l| l.path == file);
                    let here = open.iter().find(|(_, log)| same(log));
                    respond(if let Some((id, _)) = here {
                        Done::AlreadyOpen(*id)
                    } else {
                        match Log::open(file) {
                            Ok((log, exchanges)) => {
                                open.insert(id, Some(log));
                                Done::Opened(id, exchanges)
                            }
                            Err(why) => Done::NotOpened(why),
                        }
                    });
                }
                Job::Count => {
                    let sizes = files(&folder).into_iter().filter_map(|file| {
                        let file = File::open(file).ok()?;
                        file.try_lock().ok()?;
                        Some(file.metadata().ok()?.len())
                    });
                    let sizes: Vec<_> = sizes.collect();
                    respond(Done::Counted {
                        files: sizes.len(),
                        bytes: sizes.iter().sum(),
                    });
                }
                Job::Clear => {
                    let (mut deleted, mut left) = (0, 0);
                    for path in files(&folder) {
                        // Nobody can open it while it is locked here.
                        let locked = File::open(&path).is_ok_and(|file| {
                            file.try_lock().is_ok() && fs::remove_file(&path).is_ok()
                        });
                        if locked {
                            deleted += 1;
                        } else {
                            left += 1;
                        }
                    }
                    respond(Done::Cleared { deleted, left });
                }
                Job::Finish(done) => drop(done.send(())),
            }
        }
    });
    sender
}

/// The file of an open dialog. The lock ends with it.
struct Log {
    file: File,
    path: PathBuf,
}

impl Log {
    fn create(folder: &Path, workspace: &Path) -> io::Result<Self> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)?;
        let start = file_name(SystemTime::now());
        let mut number = 1;
        loop {
            let name = match number {
                1 => format!("{start}.{EXTENSION}"),
                _ => format!("{start}-{number}.{EXTENSION}"),
            };
            number += 1;
            let path = folder.join(name);
            let mut options = OpenOptions::new();
            let options = options.append(true).create_new(true).mode(0o600);
            let file = match options.open(&path) {
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                file => file?,
            };
            // Another yoke may clear it before it is locked.
            if file.try_lock().is_err() || file.metadata()?.nlink() == 0 {
                continue;
            }
            let mut log = Self { file, path };
            let first = json!({
                "yoke_dialog": VERSION,
                "time": time(SystemTime::now()),
                "workspace": workspace.to_string_lossy(),
            });
            log.add(&format!("{first}\n"))?;
            return Ok(log);
        }
    }

    fn add(&mut self, line: &str) -> io::Result<()> {
        self.file.write_all(line.as_bytes())?;
        self.file.sync_data()
    }

    fn open(path: PathBuf) -> Result<(Self, Vec<Exchange>), String> {
        let failed = |error: io::Error| format!("cannot open the dialog: {error}");
        let options = OpenOptions::new().read(true).append(true).open(&path);
        let mut file = options.map_err(failed)?;
        file.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => "this dialog is open in another yoke".into(),
            TryLockError::Error(error) => failed(error),
        })?;
        if file.metadata().map_err(failed)?.nlink() == 0 {
            return Err("this dialog was just deleted".into());
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(failed)?;
        // The last line is cut off if the program or the computer failed.
        let whole = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        let mut exchanges = parse(&bytes[..whole])?;
        if whole < bytes.len() {
            file.set_len(whole as u64).map_err(failed)?;
        }
        let mut log = Self { file, path };
        // Something went to a third party, and then yoke ended. The model has
        // to know that it asked.
        if let Some(last) = exchanges.last_mut()
            && let Some(step) = last.steps.last_mut().filter(|step| !step.sent)
        {
            step.sent = true;
            log.add(&step.line()).map_err(failed)?;
        }
        Ok((log, exchanges))
    }
}

fn parse(bytes: &[u8]) -> Result<Vec<Exchange>, String> {
    let mut exchanges: Vec<Exchange> = Vec::new();
    let mut started = false;
    for (i, line) in bytes.split_inclusive(|b| *b == b'\n').enumerate() {
        let bad = || format!("line {} of the dialog's file cannot be read", i + 1);
        let line: Value = serde_json::from_slice(line).map_err(|_| bad())?;
        if !started {
            match line["yoke_dialog"].as_u64() {
                Some(VERSION) => started = true,
                Some(..VERSION) => return Err("this dialog is from an older yoke".into()),
                Some(_) => return Err("this dialog is from a newer yoke".into()),
                None => return Err(bad()),
            }
        } else if line["from"] == "user" {
            let mut next = Exchange::from_question(&line).ok_or_else(bad)?;
            if let Some(last) = exchanges.last() {
                next.served = last.served.clone();
            }
            exchanges.push(next);
        } else {
            let last = exchanges.last_mut().ok_or_else(bad)?;
            if line["from"] == "step" {
                // It has all that was asked in it.
                last.steps.pop_if(|step| !step.sent);
                last.steps.push(Step::read(&line).ok_or_else(bad)?);
                // It went on after an interruption.
                last.reply.clear();
                last.thinking.clear();
                last.usage = None;
            } else if line["from"] == "image" {
                last.add_image(&line).ok_or_else(bad)?;
            } else if line["from"] == "servers" {
                last.served = Served::from_json(&line["servers"]).ok_or_else(bad)?;
            } else if line["from"] == "asked" {
                let mut step = Step::read(&line).ok_or_else(bad)?;
                step.sent = false;
                match last.steps.last_mut().filter(|step| !step.sent) {
                    Some(before) => before.calls.append(&mut step.calls),
                    None => last.steps.push(step),
                }
            } else {
                last.add_reply(&line).ok_or_else(bad)?;
            }
        }
    }
    if exchanges.is_empty() {
        return Err("there is nothing in this dialog".into());
    }
    for exchange in &mut exchanges {
        exchange.leave_out_missing_images();
    }
    Ok(exchanges)
}

fn files(folder: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(folder).into_iter().flatten();
    let files = entries.filter_map(|entry| Some(entry.ok()?.path()));
    files
        .filter(|file| file.extension().is_some_and(|e| e == EXTENSION))
        .collect()
}

/// All of this version, the last used first.
fn list(folder: &Path) -> Vec<Entry> {
    let entry = |path: PathBuf| {
        let file = File::open(&path).ok()?;
        let used = file.metadata().ok()?.modified().ok()?;
        let mut lines = BufReader::new(file).lines();
        let mut next = || serde_json::from_str::<Value>(&lines.next()?.ok()?).ok();
        let first = next().filter(|first| first["yoke_dialog"] == VERSION)?;
        let second = next()?;
        Some(Entry {
            file: path,
            question: second["text"].as_str()?.to_owned(),
            workspace: first["workspace"].as_str()?.into(),
            used,
        })
    };
    let mut all: Vec<_> = files(folder).into_iter().filter_map(entry).collect();
    all.sort_by_key(|entry| std::cmp::Reverse(entry.used));
    all
}

/// In UTC, without the part of a second.
fn time(time: SystemTime) -> String {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = i64::try_from(since.as_secs()).ok();
    let time = seconds.and_then(|seconds| Timestamp::from_second(seconds).ok());
    time.unwrap_or_default().to_string()
}

fn parse_time(text: &str) -> Option<SystemTime> {
    text.parse::<Timestamp>().ok()?.try_into().ok()
}

/// Without the part of a second that files do not have.
pub fn now() -> SystemTime {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    UNIX_EPOCH + Duration::from_secs(since.unwrap_or_default().as_secs())
}

/// The same without marks, for names.
fn file_name(at: SystemTime) -> String {
    time(at).replace(['-', ':'], "")
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::mpsc::Receiver;

    /// With a small model on this machine, and nothing else that matters.
    pub fn plain(question: &str, reply: &str, end: Option<End>) -> Exchange {
        Exchange {
            question: question.into(),
            asked: None,
            attached: Vec::new(),
            kind: Kind::Ollama,
            model: "small".into(),
            think: None,
            tools: Tools::Off,
            edits: false,
            yolo: false,
            takes_images: None,
            note: None,
            boxes: Boxes::default(),
            served: Served::default(),
            system: String::new(),
            steps: Vec::new(),
            thinking: String::new(),
            reply: reply.into(),
            usage: None,
            end,
        }
    }

    fn exchange(question: &str, reply: &str, end: End) -> Exchange {
        Exchange {
            asked: Some(UNIX_EPOCH + Duration::from_secs(1_798_553_002)),
            attached: vec![Attachment::text("a.rs, line 2".into(), "x\n".into())],
            think: Some("low".into()),
            note: Some("[yoke: before]".into()),
            system: "be kind".into(),
            thinking: "hm".into(),
            usage: Some(Usage {
                read: 1,
                written: 2,
            }),
            ..plain(question, reply, Some(end))
        }
    }

    /// The first line of a file.
    const HEAD: &str = "{\"yoke_dialog\":4,\"workspace\":\"/p\"}\n";

    struct Keeper(Sender<Job>, Receiver<Done>);

    fn keeper(folder: &Path) -> Keeper {
        let (send, done) = channel();
        let jobs = start(folder.to_owned(), move |d| drop(send.send(d)));
        Keeper(jobs, done)
    }

    impl Keeper {
        fn add(&self, id: Id, exchange: &Exchange) {
            let steps = exchange.steps.iter().map(Step::line);
            let lines = [exchange.question_lines()].into_iter().chain(steps);
            for line in lines.chain([exchange.reply_line()]) {
                let workspace = "/p".into();
                self.0
                    .send(Job::Add {
                        id,
                        workspace,
                        line,
                    })
                    .unwrap();
            }
            self.finish();
        }

        fn finish(&self) {
            let (send, done) = channel();
            self.0.send(Job::Finish(send)).unwrap();
            done.recv_timeout(Duration::from_secs(10)).unwrap();
        }

        fn ask(&self, job: Job) -> Done {
            self.0.send(job).unwrap();
            self.1.recv_timeout(Duration::from_secs(10)).unwrap()
        }

        fn open(&self, id: Id, file: &Path) -> Result<Vec<Exchange>, String> {
            let file = file.to_owned();
            match self.ask(Job::Open { id, file }) {
                Done::Opened(opened, exchanges) => {
                    assert_eq!(opened, id);
                    Ok(exchanges)
                }
                Done::NotOpened(why) => Err(why),
                _ => panic!("not an answer to that"),
            }
        }
    }

    #[test]
    fn dialogs_come_back_whole_and_go_on() {
        let place = tempfile::tempdir().unwrap();
        let folder = place.path().join("state/dialogs");
        let first = keeper(&folder);
        let one = exchange("a\n\"é\"", "b\u{1b}", End::Whole);
        first.add(1, &one);
        // Another one in the same second has another name.
        first.add(2, &exchange("other", "", End::Stopped));
        let all = files(&folder);
        assert_eq!(all.len(), 2);
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&folder), mode(&all[0])), (0o700, 0o600));
        let Done::Listed(entries) = first.ask(Job::List) else {
            panic!();
        };
        let entry = entries.iter().find(|e| e.question == one.question).unwrap();
        assert_eq!(entry.workspace, Path::new("/p"));
        let file = &entry.file;

        // It is open in one, and so not in another.
        let second = keeper(&folder);
        let open = first.ask(Job::Open {
            id: 9,
            file: file.clone(),
        });
        assert!(matches!(open, Done::AlreadyOpen(1)));
        assert!(second.open(1, file).unwrap_err().contains("another"));
        first.0.send(Job::Close(1)).unwrap();
        first.finish();
        assert_eq!(second.open(1, file).unwrap(), std::slice::from_ref(&one));
        let two = exchange("c", "d", End::Failed("why".into()));
        second.add(1, &two);
        second.0.send(Job::Close(1)).unwrap();
        second.finish();

        // The end of a line is missing, and then a whole reply.
        let good = fs::read(file).unwrap();
        fs::write(file, [&good[..], b"{\"from\": \"us"].concat()).unwrap();
        assert_eq!(first.open(1, file).unwrap(), [one.clone(), two]);
        assert_eq!(fs::read(file).unwrap(), good);
        first.0.send(Job::Close(1)).unwrap();
        first.finish();
        let lines: Vec<_> = good.split_inclusive(|b| *b == b'\n').collect();
        fs::write(file, lines[..4].concat()).unwrap();
        let exchanges = first.open(1, file).unwrap();
        assert_eq!(exchanges[0], one);
        assert_eq!(
            exchanges[1].end,
            Some(End::Failed("no reply was kept".into()))
        );
    }

    #[test]
    fn steps_come_back_as_they_were_sent() {
        let place = tempfile::tempdir().unwrap();
        let keeper = keeper(place.path());
        let call = |id: &str, name: &str| Call {
            id: id.into(),
            name: name.into(),
            arguments: r#"{"path":"é\"\n"}"#.into(),
        };
        let ran = |id, result: &str, why: Option<&str>| {
            let call = call(id, "read_file");
            let why = why.map(str::to_owned);
            let outcome = Outcome::again(&call, result.into(), why.is_some(), why);
            (call, outcome)
        };
        let step = Step {
            thinking: "hm".into(),
            text: "I'll look".into(),
            calls: vec![
                ran("x", "1: a\n", None),
                ran("y", "error: no", Some("outside")),
            ],
            usage: Usage {
                read: 3,
                written: 4,
            },
            sent: true,
            note: Some("[yoke: soon]".into()),
        };
        let mut one = exchange("a", "b", End::Whole);
        one.tools = Tools::Ask;
        one.steps = vec![step.clone(), step];
        keeper.add(1, &one);
        keeper.0.send(Job::Close(1)).unwrap();
        let file = files(place.path()).remove(0);
        assert_eq!(keeper.open(2, &file).unwrap(), [one.clone()]);
        keeper.0.send(Job::Close(2)).unwrap();
        keeper.finish();

        // It failed between two steps.
        let text = fs::read_to_string(&file).unwrap();
        let lines: Vec<_> = text.split_inclusive('\n').collect();
        fs::write(&file, lines[..3].concat()).unwrap();
        let cut = keeper.open(3, &file).unwrap().remove(0);
        assert_eq!(cut.steps, one.steps[..1]);
        assert_eq!(cut.end, Some(End::Failed("no reply was kept".into())));
        keeper.0.send(Job::Close(3)).unwrap();
    }

    #[test]
    fn every_end_comes_back() {
        let place = tempfile::tempdir().unwrap();
        let keeper = keeper(place.path());
        let ends = [
            End::Whole,
            End::CutOff,
            End::Stopped,
            End::Failed("why".into()),
        ];
        let all = ends.map(|end| exchange("a", "b", end));
        for one in &all {
            keeper.add(1, one);
        }
        keeper.0.send(Job::Close(1)).unwrap();
        let file = files(place.path()).remove(0);
        assert_eq!(keeper.open(2, &file).unwrap(), all);
    }

    #[test]
    fn a_question_for_others_is_known_even_if_nothing_came_of_it() {
        let place = tempfile::tempdir().unwrap();
        let keeper = keeper(place.path());
        let ask = |question: &str| {
            let call = Call {
                id: question.into(),
                name: "query_external_llm".into(),
                arguments: json!({ "question": question }).to_string(),
            };
            let outcome = Outcome::on_its_way(&call);
            (call, outcome)
        };
        let asks = |question: &str| Asks {
            text: question.into(),
            to: "brave.ai".into(),
            tool: "query_external_llm".into(),
        };
        let mut step = Step {
            thinking: String::new(),
            text: String::new(),
            calls: vec![ask("one"), ask("two")],
            usage: Usage {
                read: 3,
                written: 4,
            },
            sent: false,
            note: None,
        };
        let mut asked = exchange("a", "b", End::Whole);
        asked.tools = Tools::Ask;
        let start = [
            asked.question_lines(),
            step.asked_line(0, &asks("one")),
            step.asked_line(1, &asks("two")),
        ];
        assert!(start[1].contains(r#""question":"one""#) && start[1].contains("brave.ai"));
        let head = HEAD.to_owned() + &start.concat();
        let file = place.path().join("a.jsonl");
        let read = |id, more: &str| {
            fs::write(&file, head.clone() + more).unwrap();
            let exchange = keeper.open(id, &file).unwrap().remove(0);
            keeper.0.send(Job::Close(id)).unwrap();
            keeper.finish();
            exchange
        };
        // It ended while the second one was on its way. The step counts from
        // now on, and is in the file.
        step.sent = true;
        let after = read(1, "");
        assert!(after.is_held());
        assert_eq!(after.steps, [step.clone()]);
        assert!(
            fs::read_to_string(&file)
                .unwrap()
                .contains(r#""from":"step""#)
        );
        // The step has both, and is not there twice.
        asked.steps = vec![step.clone()];
        assert_eq!(read(2, &(step.line() + &asked.reply_line())), asked);
    }

    #[test]
    fn files_that_are_no_dialog_are_refused() {
        let place = tempfile::tempdir().unwrap();
        let file = place.path().join("a.jsonl");
        let keeper = keeper(place.path());
        for (text, expected) in [
            ("", "nothing"),
            ("{}\n", "line 1"),
            ("{\"yoke_dialog\":3}\n", "this dialog is from an older yoke"),
            ("{\"yoke_dialog\":4}\n", "nothing"),
            ("{\"yoke_dialog\":4}\nx\n", "line 2"),
            ("{\"yoke_dialog\":4}\n{\"from\":\"model\"}\n", "line 2"),
            ("{\"yoke_dialog\":4}\n{\"from\":\"step\"}\n", "line 2"),
            ("{\"yoke_dialog\":4}\n{\"from\":\"image\"}\n", "line 2"),
            ("{\"yoke_dialog\":5}\n", "newer"),
        ] {
            fs::write(&file, text).unwrap();
            let error = keeper.open(1, &file).unwrap_err();
            assert!(error.contains(expected), "{error}");
            assert_eq!(fs::read_to_string(&file).unwrap(), text);
        }
    }

    #[test]
    fn clearing_leaves_open_dialogs_and_other_files() {
        let place = tempfile::tempdir().unwrap();
        let folder = place.path();
        let (one, two) = (keeper(folder), keeper(folder));
        for id in 1..=3 {
            one.add(id, &exchange("a", "b", End::Whole));
        }
        two.add(1, &exchange("a", "b", End::Whole));
        fs::write(folder.join("notes.txt"), "").unwrap();
        for id in 1..=2 {
            one.0.send(Job::Close(id)).unwrap();
        }
        let Done::Counted { files: 2, bytes } = one.ask(Job::Count) else {
            panic!();
        };
        assert!(bytes > 100);
        let cleared = two.ask(Job::Clear);
        assert!(matches!(
            cleared,
            Done::Cleared {
                deleted: 2,
                left: 2
            }
        ));
        assert!(folder.join("notes.txt").exists());
        // The open ones go on.
        one.add(3, &exchange("c", "d", End::Whole));
        assert_eq!(files(folder).len(), 2);
    }

    #[test]
    fn a_dialog_that_cannot_be_kept_says_so_once() {
        let place = tempfile::tempdir().unwrap();
        let file = place.path().join("file");
        fs::write(&file, "").unwrap();
        let keeper = keeper(&file.join("dialogs"));
        keeper.add(1, &exchange("a", "b", End::Whole));
        assert!(matches!(keeper.1.try_recv(), Ok(Done::NotKept(1, _))));
        assert!(keeper.1.try_recv().is_err());
    }

    #[test]
    fn attachments_come_before_the_question() {
        let mut exchange = exchange("why?", "", End::Whole);
        let text = "```\ncode\n````".into();
        exchange
            .attached
            .push(Attachment::text("b.md".into(), text));
        assert_eq!(
            exchange.sent_with_note(true, false),
            "[yoke: before]\n\na.rs, line 2:\n```\nx\n```\n\n\
             b.md:\n`````\n```\ncode\n````\n`````\n\nwhy?"
        );
    }

    #[test]
    fn a_name_cannot_look_like_other_text() {
        for end in [
            '\n', '\r', '\u{85}', '\u{2028}', '\u{2029}', '\u{1b}', '\u{202e}',
        ] {
            let name = format!("a:{end}```{end}b");
            let text = Attachment::text(name.clone(), "x".into());
            let other = Attachment {
                content: Content::Nothing,
                ..text.clone()
            };
            let first = text.sent(None);
            let first = first.strip_suffix("\n```\nx\n```").unwrap();
            for sent in [first, &other.sent(None)] {
                assert!(!sent.contains(end) && sent.starts_with("a:"), "{sent:?}");
                assert_eq!(sent.lines().count(), 1, "{sent:?}");
            }
        }
    }

    fn image(name: &str, format: ImageFormat, base64: &str) -> Attachment {
        Attachment {
            name: name.into(),
            what: "image".into(),
            bytes: 410_000,
            content: Content::Image(Image {
                format,
                width: 2048,
                height: 1152,
                base64: base64.into(),
            }),
            note: None,
        }
    }

    /// A text, two images, and a file of which only the name is sent.
    fn with_everything(question: &str, reply: &str) -> Exchange {
        let mut one = exchange(question, reply, End::Whole);
        one.takes_images = Some(true);
        one.attached[0].note = Some("pages 1-5 of 12".into());
        one.attached.extend([
            image("a.png", ImageFormat::Png, "AAAA"),
            Attachment {
                name: "data.zip".into(),
                what: "zip".into(),
                bytes: 3_100_000,
                content: Content::Nothing,
                note: None,
            },
            image("b.jpg", ImageFormat::Jpeg, "BBBB"),
        ]);
        one
    }

    #[test]
    fn every_kind_of_attachment_comes_back() {
        let place = tempfile::tempdir().unwrap();
        let keeper = keeper(place.path());
        let mut without = with_everything("c", "d");
        without.takes_images = Some(false);
        let all = [with_everything("a", "b"), without];
        for one in &all {
            keeper.add(1, one);
        }
        keeper.0.send(Job::Close(1)).unwrap();
        let file = files(place.path()).remove(0);
        assert_eq!(keeper.open(2, &file).unwrap(), all);
        let text = fs::read_to_string(&file).unwrap();
        let lines = text.lines().map(|line| serde_json::from_str(line).unwrap());
        let lines: Vec<Value> = lines.collect();
        let from = lines.iter().map(|line| line["from"].as_str().unwrap_or(""));
        let one = ["user", "image", "image", "model"];
        assert_eq!(from.collect::<Vec<_>>(), [&[""], &one[..], &one].concat());
        assert_eq!(lines[1]["images"], 2);
        let sent = lines[1]["attached"].as_array().unwrap().iter();
        let sent: Vec<_> = sent.map(|a| a["sent"].as_str().unwrap()).collect();
        assert_eq!(sent, ["text", "image", "name only", "image"]);
    }

    #[test]
    fn an_image_that_is_missing_was_not_kept() {
        let place = tempfile::tempdir().unwrap();
        let keeper = keeper(place.path());
        let file = place.path().join("a.jsonl");
        let one = with_everything("a", "b");
        let text = one.question_lines();
        let lines: Vec<_> = text.split_inclusive('\n').collect();
        let (question, first, second) = (lines[0], lines[1], lines[2]);
        let reply = one.reply_line();
        let mut expected = one.clone();
        expected.attached[3].content = Content::Nothing;
        expected.attached[3].note = Some("it was not kept".into());

        // The second one is cut off, and then the dialog went on.
        let begun = [HEAD, question, first].concat();
        fs::write(&file, begun.clone() + &second[..20]).unwrap();
        let read = keeper.open(1, &file).unwrap().remove(0);
        assert_eq!(read.attached, expected.attached);
        assert_eq!(read.end, Some(End::Failed("no reply was kept".into())));
        assert!(
            read.sent(false)
                .contains("\n\nb.jpg (image): it was not kept\n\n")
        );
        keeper.0.send(Job::Close(1)).unwrap();
        keeper.finish();
        assert_eq!(fs::read_to_string(&file).unwrap(), begun);
        fs::write(&file, begun + &reply + question + first + second + &reply).unwrap();
        assert_eq!(keeper.open(2, &file).unwrap(), [expected, one]);
        keeper.0.send(Job::Close(2)).unwrap();

        // No image of the question has this number, or it is there already.
        for wrong in [first.replace(":1", ":3"), first.replace(":1", ":0")] {
            fs::write(&file, [HEAD, question, &wrong].concat()).unwrap();
            assert!(keeper.open(3, &file).unwrap_err().contains("line 3"));
        }
        fs::write(&file, [HEAD, question, first, first].concat()).unwrap();
        assert!(keeper.open(3, &file).unwrap_err().contains("line 4"));
    }

    #[test]
    fn the_model_hears_what_it_does_not_get() {
        let mut one = with_everything("why?", "");
        one.attached.remove(0);
        one.attached[2].content = Content::Nothing;
        one.attached[2].note = Some("The image cannot be read.".into());
        assert_eq!(
            one.sent(false),
            "a.png (image): this model cannot see it\n\n\
             data.zip (zip, 3.1 MB): yoke did not send the content.\n\n\
             b.jpg (image, 410 KB): yoke did not send the content. The image cannot be read.\n\n\
             why?"
        );
    }

    #[test]
    fn dialogs_of_other_versions_are_not_listed_but_cleared() {
        let place = tempfile::tempdir().unwrap();
        let keeper = keeper(place.path());
        let question = exchange("a", "b", End::Whole).question_lines();
        for version in 3..=5 {
            let head = HEAD.replace('4', &version.to_string());
            let file = place.path().join(format!("{version}.jsonl"));
            fs::write(file, head + &question).unwrap();
        }
        let Done::Listed(entries) = keeper.ask(Job::List) else {
            panic!();
        };
        let listed: Vec<_> = entries.iter().map(|entry| &entry.file).collect();
        assert_eq!(listed, [&place.path().join("4.jsonl")]);
        let counted = keeper.ask(Job::Count);
        assert!(matches!(counted, Done::Counted { files: 3, .. }));
        let cleared = keeper.ask(Job::Clear);
        assert!(matches!(
            cleared,
            Done::Cleared {
                deleted: 3,
                left: 0
            }
        ));
    }

    #[test]
    fn a_question_that_went_on_has_only_its_last_reply() {
        let place = tempfile::tempdir().unwrap();
        let keeper = keeper(place.path());
        let mut one = exchange("a", "half", End::Failed("gone".into()));
        one.tools = Tools::On;
        let step = Step {
            thinking: "hm".into(),
            text: String::new(),
            calls: Vec::new(),
            usage: Usage::default(),
            sent: true,
            note: Some("[yoke: soon]".into()),
        };
        let head = HEAD.to_owned();
        let begun = head + &one.question_lines() + &step.line() + &one.reply_line() + &step.line();
        let file = place.path().join("a.jsonl");
        // yoke ended after the second step.
        fs::write(&file, &begun).unwrap();
        let read = keeper.open(1, &file).unwrap().remove(0);
        assert!(read.is_held() && read.steps.len() == 2);
        assert_eq!((read.reply.as_str(), read.usage), ("", None));
        keeper.0.send(Job::Close(1)).unwrap();
        // It went on to its end.
        (one.reply, one.end) = ("all".into(), Some(End::Whole));
        fs::write(&file, begun + &one.reply_line()).unwrap();
        one.steps = vec![step.clone(), step];
        assert_eq!(keeper.open(2, &file).unwrap(), [one]);
    }

    #[test]
    fn times_are_in_utc() {
        for (seconds, expected) in [
            (0, "1970-01-01T00:00:00Z"),
            (951_782_399, "2000-02-28T23:59:59Z"),
            (951_782_400, "2000-02-29T00:00:00Z"),
            (1_798_553_002, "2026-12-29T14:03:22Z"),
            (1_798_761_599, "2026-12-31T23:59:59Z"),
            (4_107_542_400, "2100-03-01T00:00:00Z"),
        ] {
            let at = UNIX_EPOCH + Duration::from_secs(seconds);
            assert_eq!(time(at), expected);
            assert_eq!(parse_time(expected), Some(at));
        }
        let at = UNIX_EPOCH + Duration::from_secs(1_798_553_002);
        assert_eq!(file_name(at), "20261229T140322Z");
    }
}

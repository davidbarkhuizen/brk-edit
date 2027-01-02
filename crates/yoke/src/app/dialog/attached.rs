//! What goes with the next message of a dialog: the rows above the box, the
//! ways into them, and the clipboard for the box.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
use yoke_core::{Selection, join, with_line_ends};
use yoke_tui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use yoke_tui::{Taken, printable};

use super::{Dialog, Update};
use crate::app::{App, Focus, PASTE_WAIT, Wait, shown, shown_folder};
use crate::attach::{self, Found, HTML_SOURCE, Stays, Way};
use crate::config::expand;
use crate::dialogs::{Attachment, Content, Image};
use crate::disk::Id;
use crate::llm;
use crate::prompt::{Action, Item, List, PathField, Prompt};
use crate::tools::servers::Trouble;
use crate::tools::{self, Boxes, Servers};
use crate::words::{count, label, pixels, size};

/// A paste with more characters or lines than this becomes an attachment.
const LONG: usize = 2_000;
const HIGH: usize = 20;

/// The most attachments of a message.
const MOST: usize = 10;

/// The most text in them together, in bytes.
const LARGEST: usize = 256_000;

/// The most rows, without the one that says how many more there are.
pub const ROWS: usize = 4;

/// How long the desktop's clipboard, or a look at paths, may take once it has a
/// row.
const SLOW: Duration = Duration::from_secs(14);

/// How long reading one file may take.
const FILE: Duration = Duration::from_secs(10);

/// The most and the least of a folder in a row that is cut, in columns.
const PLACE: usize = 31;
const PLACE_LEAST: usize = 10;

/// The toolbox with the tools that turn files into text.
const TOOLBOX: &str = "pdf";

const PASTED: &str = "pasted text";
const PASTED_IMAGE: &str = "pasted image";
const CLIPBOARD: &str = "clipboard";
const PATHS: &str = "paths";
const NO_ANSWER: &str = "the clipboard does not answer";
const NOTHING: &str = "nothing to paste here";

/// Something that goes with the next message.
pub struct Pending {
    /// Of the row, and of the question to the clipboard that it waits for. No
    /// two in yoke are the same, so a late answer finds its row, or none.
    number: u64,
    origin: Origin,
    state: State,
}

/// Where it comes from. The model hears nothing of this.
enum Origin {
    /// From a tab, or with a question that came back.
    Elsewhere,
    Pasted(String),
    /// Copied in another program, and perhaps nowhere else.
    Image {
        was: Option<(u32, u32)>,
    },
    File {
        path: PathBuf,
        way: Way,
        /// What the row says about where it is.
        place: Option<Place>,
        /// Why not all of it is sent, as the user is told.
        why: Option<String>,
        /// How wide and high an image was.
        was: Option<(u32, u32)>,
    },
}

/// Where a file is, safe to show.
#[derive(Clone)]
pub struct Place {
    /// How it is there, such as "in".
    says: &'static str,
    path: String,
}

impl Place {
    /// The end of it, which says the most, in so many columns. Nothing if too
    /// little would be seen.
    pub fn within(&self, room: usize) -> String {
        let Self { says, path } = self;
        let room = room.saturating_sub(says.len() + " ( )".len()).min(PLACE);
        if path.width() <= room {
            return format!(" ({says} {path})");
        }
        if room < PLACE_LEAST {
            return String::new();
        }
        let mut width = 1;
        let hidden = path.char_indices().rev().find(|(_, c)| {
            width += c.width().unwrap_or(0);
            width > room
        });
        let end = hidden.map_or(0, |(at, c)| at + c.len_utf8());
        format!(" ({says} …{})", &path[end..])
    }
}

enum State {
    /// It is given up then. What a tool server does ends by itself.
    Reading {
        what: Reading,
        until: Option<Instant>,
    },
    Ready(Attachment),
}

enum Reading {
    Clipboard,
    /// Whether this text, which was pasted, is only paths of files.
    Paths(String),
    /// Files with the same number are read one after the other.
    File {
        batch: u64,
        name: String,
        /// The other machine on which that happens.
        machine: Option<String>,
        /// Ends with the row, and so with the dialog.
        _stop: Stop,
    },
}

/// Tells the thread that reads a file to stop, when it is dropped.
struct Stop(Arc<AtomicBool>);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl Reading {
    fn says(&self) -> String {
        match self {
            Self::Paths(_) => "looking …".into(),
            Self::File {
                machine: Some(machine),
                ..
            } => format!("reading on {} …", printable(machine)),
            Self::Clipboard | Self::File { .. } => "reading …".into(),
        }
    }
}

/// How one of them is shown, safe to show.
pub struct AttachedRow {
    pub number: u64,
    pub name: String,
    /// What it is, and what the model gets.
    pub says: String,
    /// Goes on with why that is not all.
    pub more: String,
    /// Comes last, if there is room.
    pub place: Option<Place>,
}

impl Pending {
    fn ready(number: u64, origin: Origin, attachment: Attachment) -> Self {
        Self {
            number,
            origin,
            state: State::Ready(attachment),
        }
    }

    /// One that comes back with its question.
    pub fn again(number: u64, attachment: Attachment) -> Self {
        let origin = match &attachment.content {
            Content::Text(text) if is_pasted(&attachment.name, PASTED) => {
                Origin::Pasted(text.clone())
            }
            Content::Image(_) if is_pasted(&attachment.name, PASTED_IMAGE) => {
                Origin::Image { was: None }
            }
            _ => Origin::Elsewhere,
        };
        Self::ready(number, origin, attachment)
    }

    /// None if it is still being read.
    pub fn attachment(self) -> Option<Attachment> {
        match self.state {
            State::Ready(attachment) => Some(attachment),
            State::Reading { .. } => None,
        }
    }

    fn name(&self) -> &str {
        match &self.state {
            State::Reading { what, .. } => match what {
                Reading::Clipboard => CLIPBOARD,
                Reading::Paths(_) => PATHS,
                Reading::File { name, .. } => name,
            },
            State::Ready(attachment) => &attachment.name,
        }
    }

    /// What goes into the box instead. None if it was not pasted.
    fn for_box(&self) -> Option<String> {
        match &self.origin {
            Origin::Pasted(text) => Some(text.clone()),
            Origin::File { way, .. } if *way == Way::Chosen => None,
            Origin::File { path, .. } => Some(path.to_string_lossy().into_owned()),
            Origin::Elsewhere | Origin::Image { .. } => None,
        }
    }

    /// How much an image takes of what a dialog may have.
    fn image_size(&self) -> usize {
        match &self.state {
            State::Ready(attachment) => attachment.image().map_or(0, |image| image.base64.len()),
            State::Reading { .. } => 0,
        }
    }

    /// The text that the model gets.
    fn text(&self) -> &str {
        match &self.state {
            State::Ready(Attachment {
                content: Content::Text(text),
                ..
            }) => text,
            _ => "",
        }
    }

    fn until(&self) -> Option<Instant> {
        match self.state {
            State::Reading { until, .. } => until,
            State::Ready(_) => None,
        }
    }

    fn is_reading(&self) -> bool {
        matches!(self.state, State::Reading { .. })
    }
}

/// The bytes of text in all of them.
fn text_in(all: &[Pending]) -> usize {
    all.iter().map(|pending| pending.text().len()).sum()
}

/// Whether more can go with a message, or why not. Every way in asks this.
fn room(waiting: &[Pending], new: &[Pending], name: &str) -> Result<(), String> {
    if waiting.len() + new.len() > MOST {
        return Err(too_many());
    }
    let (before, more) = (text_in(waiting), text_in(new));
    let most = size(LARGEST as u64);
    if more > LARGEST {
        Err(format!("not attached: {name} is over {most}"))
    } else if before + more > LARGEST {
        let all = "with what is attached already";
        Err(format!("not attached: {name} is over {most} {all}"))
    } else {
        Ok(())
    }
}

/// Whether the user lets a tool server turn files into text, by the settings as
/// they are now. What a model may use does not matter, as no model asks for it.
fn may_convert(settings: Option<&Path>, workspace: Option<&Path>) -> Result<(), Trouble> {
    let boxes = settings.map_or(Ok(Boxes::NONE), |s| llm::boxes(s, workspace));
    let why = match boxes {
        Ok(boxes) if boxes.state_named(TOOLBOX) != tools::State::Off => return Ok(()),
        Ok(_) => format!("turn on the toolbox {TOOLBOX}"),
        Err(why) => why,
    };
    Err(("there is no tool for it".into(), Some(why)))
}

fn too_many() -> String {
    format!("not attached: {MOST} are the most for a message")
}

/// Whether a paste is too long for the box. A line end at the very end begins
/// no new line.
fn is_long(text: &str) -> bool {
    let text = with_line_ends(text, false).replace('\r', "\n");
    text.chars().count() > LONG || text.lines().count() > HIGH
}

/// The first name for something pasted that none of these has.
fn free_name(waiting: &[Pending], first: &str) -> String {
    // One of them is free, as there is one more than there are rows.
    let mut names = (1..=waiting.len() + 1).map(|number| match number {
        1 => first.to_owned(),
        _ => format!("{first} {number}"),
    });
    let is_free = |name: &String| waiting.iter().all(|p| p.name() != name);
    names.find(is_free).unwrap_or_default()
}

fn is_pasted(name: &str, first: &str) -> bool {
    let rest = name.strip_prefix(first);
    let is_number = |rest: &str| {
        rest.strip_prefix(' ')
            .is_some_and(|n| n.parse::<u8>().is_ok())
    };
    rest.is_some_and(|rest| rest.is_empty() || is_number(rest))
}

impl Dialog {
    /// Whether the model takes images: yes, no, or not known yet. What was
    /// decided last counts until the server has answered.
    pub(super) fn takes_images(&self) -> Option<bool> {
        if let Some(details) = &self.details {
            return Some(details.images);
        }
        let Some(Ok(start)) = &self.start else {
            return None;
        };
        let last = self.exchanges.last()?;
        let same = last.kind == start.server.kind() && last.model == start.model;
        last.takes_images.filter(|_| same)
    }

    /// The bytes of base64 in all images: those that are part of the dialog, and
    /// those that wait.
    fn image_size(&self) -> usize {
        let kept = self.exchanges.iter().filter(|exchange| exchange.stays());
        let kept = kept.flat_map(|exchange| exchange.images());
        let kept: usize = kept.map(|image| image.base64.len()).sum();
        kept + self.attached.iter().map(Pending::image_size).sum::<usize>()
    }

    pub(super) fn has_images(&self) -> bool {
        self.image_size() > 0
    }

    /// Whether there is room for more images in the dialog, or why not.
    fn image_room(&self, new: &[Pending]) -> Result<(), String> {
        let more: usize = new.iter().map(Pending::image_size).sum();
        if more == 0 || self.image_size() + more <= self.most_images {
            return Ok(());
        }
        let most = self.most_images / 1_000_000;
        let setting = "(image-mb in llm.toml)";
        Err(format!(
            "not attached: over {most} MB of images in this dialog {setting}"
        ))
    }

    /// What the row of an image says, after that it is one.
    fn says_of_image(&self, image: &Image, bytes: u64, was: Option<(u32, u32)>) -> String {
        let bytes = size(bytes);
        let model = match &self.start {
            Some(Ok(start)) if !start.model.is_empty() => printable(&start.model),
            _ => return format!("{bytes} → sent if the model takes images"),
        };
        match self.takes_images() {
            Some(true) => {
                let now = (image.width, image.height);
                let was = was.unwrap_or(now);
                let sent = match was == now {
                    true => "as an image".into(),
                    false => pixels(now),
                };
                // Never less than it is.
                let used = self.image_size().div_ceil(100_000) as f64 / 10.0;
                let most = self.most_images / 1_000_000;
                format!("{} → {sent}, images {used:.1} of {most} MB", pixels(was))
            }
            Some(false) => format!("{bytes} → not sent to {model}: no images"),
            None if self.no_details.is_some() => {
                format!("{bytes} → {model} could not be looked up. Enter tries again")
            }
            None => format!("{bytes} → asking whether {model} takes images"),
        }
    }

    /// A row for each attachment of the next message.
    pub fn attached_rows(&self) -> Vec<AttachedRow> {
        let context = self.context();
        let used = self.usage().map_or(0, tools::used);
        let mut all = 0;
        let row = |pending: &Pending| {
            let mut more = String::new();
            let says = match &pending.state {
                State::Reading { what, .. } => format!("→ {}", what.says()),
                State::Ready(attachment) => {
                    let what = printable(&attachment.what);
                    let bytes = size(attachment.bytes);
                    let why = match &pending.origin {
                        Origin::File { why, .. } => why.as_ref(),
                        _ => None,
                    };
                    if let Some(why) = why.or(attachment.note.as_ref()) {
                        more = format!(": {}", printable(why.trim_end_matches('.')));
                    }
                    match &attachment.content {
                        Content::Text(text) => {
                            let lines = count(text.lines().count(), "line", "lines");
                            // The same estimate as for what tools find.
                            let tokens = text.chars().count() as u64 / 3;
                            all += tokens;
                            let share = match context {
                                // Those above it are sent too.
                                Some(size) if all > size.saturating_sub(used) => {
                                    ", more than fits".into()
                                }
                                Some(size) => {
                                    let percent = tokens * 100 / size.max(1);
                                    format!(", about {}%", percent.max(1))
                                }
                                None => String::new(),
                            };
                            match &*attachment.what {
                                "text" => format!("{what}, {lines}, {bytes} → as text{share}"),
                                HTML_SOURCE => {
                                    format!("HTML, {lines}, {bytes} → as source{share}")
                                }
                                // A tool has made it, so its size is another one.
                                _ => {
                                    let made = size(text.len() as u64);
                                    format!("{what}, {bytes} → as text, {made}{share}")
                                }
                            }
                        }
                        Content::Image(image) => {
                            let was = match pending.origin {
                                Origin::File { was, .. } | Origin::Image { was } => was,
                                _ => None,
                            };
                            let says = self.says_of_image(image, attachment.bytes, was);
                            format!("{what}, {says}")
                        }
                        Content::Nothing => {
                            format!("{what}, {bytes} → only name, type and size")
                        }
                    }
                }
            };
            let place = match &pending.origin {
                Origin::File { place, .. } => place.clone(),
                _ => None,
            };
            AttachedRow {
                number: pending.number,
                name: printable(pending.name()),
                says,
                more,
                place,
            }
        };
        self.attached.iter().map(row).collect()
    }

    /// The same in one line, if there is no room for rows, or nothing.
    pub fn attached_line(&self) -> String {
        let label = |pending: &Pending| match &pending.state {
            State::Reading { what, .. } => {
                format!("{} ({})", printable(pending.name()), what.says())
            }
            State::Ready(attachment) => label(attachment),
        };
        let labels: Vec<_> = self.attached.iter().map(label).collect();
        if labels.is_empty() {
            return String::new();
        }
        format!("─ attached: {} ", labels.join("; "))
    }

    /// The name of what is still being read, safe to show.
    pub(in crate::app) fn is_reading(&self) -> Option<String> {
        let mut reading = self.attached.iter().filter(|p| p.is_reading());
        reading.next().map(|pending| printable(pending.name()))
    }

    /// When to give up what is being read.
    pub fn reading_until(&self) -> Option<Instant> {
        self.attached.iter().filter_map(Pending::until).min()
    }

    /// The next of these files is being read, and has all the time for itself.
    pub(super) fn reads(&mut self, files: u64) {
        self.give_time(files, Some(Instant::now() + FILE));
    }

    /// A tool server has one of them now, and takes as long as it needs. The
    /// others wait for it.
    pub(super) fn converts(&mut self, files: u64, number: u64, on: Option<String>) {
        self.give_time(files, None);
        if let Some(place) = self.place(number)
            && let State::Reading {
                what: Reading::File { machine, .. },
                ..
            } = &mut self.attached[place].state
        {
            *machine = on;
        }
    }

    fn give_time(&mut self, files: u64, time: Option<Instant>) {
        for row in &mut self.attached {
            if let State::Reading {
                what: Reading::File { batch, .. },
                until,
            } = &mut row.state
                && *batch == files
            {
                *until = time;
            }
        }
    }

    pub fn has_attached(&self) -> bool {
        !self.attached.is_empty()
    }

    /// Whether something attached can go into the box instead.
    pub fn has_for_box(&self) -> bool {
        self.attached.iter().any(|p| p.for_box().is_some())
    }

    /// Whether there is something pasted, which may be nowhere else. Files are.
    pub fn has_pasted(&self) -> bool {
        let mut origins = self.attached.iter().map(|p| &p.origin);
        origins.any(|origin| matches!(origin, Origin::Pasted(_) | Origin::Image { .. }))
    }

    fn place(&self, number: u64) -> Option<usize> {
        self.attached.iter().position(|p| p.number == number)
    }
}

impl App {
    // ---- pasting into the message box ----

    /// The dialog whose message box is in front, without a prompt. Its messages
    /// give way to the box.
    pub(in crate::app) fn message_box(&mut self) -> Option<Id> {
        if self.prompt.is_some() {
            return None;
        }
        self.leave_messages();
        let in_text = self.focus == Focus::Editor;
        let document = self.document();
        (in_text && document.dialog.is_some()).then_some(document.id)
    }

    /// Asks the desktop's clipboard for the message box. What is typed
    /// meanwhile is held back for a moment.
    pub(in crate::app) fn start_take(&mut self, id: Id) {
        self.last_id += 1;
        let number = self.last_id;
        self.wait = Some(Wait::Take(number, id, Instant::now() + PASTE_WAIT));
        if !self.clipboard.take(number) {
            self.taken(number, Taken::Unreachable { remote: false });
        }
    }

    /// The desktop's clipboard has answered the question with this number.
    pub(in crate::app) fn taken(&mut self, number: u64, taken: Taken) {
        let result = self.take(number, taken);
        self.say_if_refused(result);
    }

    /// Says why a paste went nowhere. Keys that were held back come first, as
    /// they would take the notice away.
    fn say_if_refused(&mut self, result: Result<(), String>) {
        if let Err(why) = result {
            self.release();
            self.notice = why;
        }
    }

    fn take(&mut self, number: u64, taken: Taken) -> Result<(), String> {
        // The place of its row, if it is late.
        let (id, late) = match self.wait {
            Some(Wait::Take(asked, id, _)) if asked == number => {
                self.wait = None;
                (id, None)
            }
            _ => match self.remove_row(number) {
                Some((id, place, _)) => (id, Some(place)),
                // The row was removed, or its dialog was closed.
                None => return Ok(()),
            },
        };
        let pieces = match taken {
            Taken::Files(files) => {
                return self.attach_files(id, late.unwrap_or(usize::MAX), files, Way::Copied);
            }
            Taken::Text(text) => self.clipboard.paste(Some(text)),
            Taken::Image {
                width,
                height,
                pixels,
            } => {
                let place = late.unwrap_or(usize::MAX);
                return self.attach_image(id, place, (width, height), pixels);
            }
            Taken::BadImage => {
                return Err("not attached: the image in the clipboard cannot be read".into());
            }
            Taken::Nothing => return Err(NOTHING.into()),
            Taken::Failed => return Err(NO_ANSWER.into()),
            Taken::Unreachable { remote } => {
                let own = self.clipboard.paste(None);
                if own.iter().all(String::is_empty) {
                    return Err(match remote {
                        true => "over SSH, only text and files of this machine".into(),
                        false => NOTHING.into(),
                    });
                }
                own
            }
        };
        match late {
            None => self.take_in_time(id, &pieces),
            Some(place) => self.attach_text(id, number, place, &pieces),
        }
    }

    /// Takes text that the terminal has pasted for the box of this dialog. Files
    /// that are dragged into the terminal come as their paths.
    pub(in crate::app) fn take_from_terminal(&mut self, id: Id, text: String) {
        let Some(paths) = attach::paths(&text) else {
            let result = self.take_in_time(id, &[text]);
            self.say_if_refused(result);
            return;
        };
        self.last_id += 1;
        let number = self.last_id;
        self.wait = Some(Wait::Paths(number, id, Instant::now() + PASTE_WAIT, text));
        let key = self.key_file();
        self.in_background(id, move |send| {
            let files = attach::look(&paths, MOST, key.as_deref());
            send(Update::Looked(number, files));
        });
    }

    /// It is known what the paths in a paste are. What is text after all goes
    /// where other text would.
    pub(in crate::app) fn looked(&mut self, number: u64, files: Result<Vec<PathBuf>, Stays>) {
        let (id, text, late) = match self.wait.take() {
            Some(Wait::Paths(asked, id, _, text)) if asked == number => (id, text, None),
            other => {
                self.wait = other;
                let Some((id, place, row)) = self.remove_row(number) else {
                    return;
                };
                let State::Reading {
                    what: Reading::Paths(text),
                    ..
                } = row.state
                else {
                    return;
                };
                (id, text, Some(place))
            }
        };
        let attached = match files {
            Ok(files) => {
                let place = late.unwrap_or(usize::MAX);
                let attached = self.attach_files(id, place, files, Way::Pasted);
                if attached.is_ok() {
                    return;
                }
                attached
            }
            Err(Stays::NoFiles) => Ok(()),
            Err(Stays::Private(why)) => Err(format!("not attached: {why}. Use Attach File")),
            Err(Stays::Key) => Err(format!("not attached: it {}", attach::IS_KEY)),
            Err(Stays::TooMany) => Err(too_many()),
        };
        let pasted = match late {
            None => self.take_in_time(id, &[text]),
            Some(place) => self.attach_text(id, number, place, &[text]),
        };
        self.say_if_refused(pasted.and(attached));
    }

    fn take_in_time(&mut self, id: Id, pieces: &[String]) -> Result<(), String> {
        if self.message_box() == Some(id) && !is_long(&join(pieces, "\n")) {
            self.insert_pieces(pieces);
            return Ok(());
        }
        self.last_id += 1;
        self.attach_text(id, self.last_id, usize::MAX, pieces)
    }

    /// Attaches pasted text, as the row with this number and at this place.
    fn attach_text(
        &mut self,
        id: Id,
        number: u64,
        place: usize,
        pieces: &[String],
    ) -> Result<(), String> {
        let Some(dialog) = self.dialog(id) else {
            return Ok(());
        };
        let text = with_line_ends(&join(pieces, "\n"), false);
        let name = free_name(&dialog.attached, PASTED);
        let origin = Origin::Pasted(text.clone());
        let new = Pending::ready(number, origin, Attachment::text(name, text));
        self.add_rows(id, place, vec![new], "the pasted text")
    }

    /// Attaches an image of these pixels, once it is made anew.
    fn attach_image(
        &mut self,
        id: Id,
        place: usize,
        (width, height): (usize, usize),
        pixels: Vec<u8>,
    ) -> Result<(), String> {
        self.last_id += 1;
        let number = self.last_id;
        let Some(dialog) = self.dialog(id) else {
            return Ok(());
        };
        let name = free_name(&dialog.attached, PASTED_IMAGE);
        let stop = Arc::new(AtomicBool::new(false));
        let row = Pending {
            number,
            origin: Origin::Image { was: None },
            state: State::Reading {
                what: Reading::File {
                    batch: number,
                    name: name.clone(),
                    machine: None,
                    _stop: Stop(Arc::clone(&stop)),
                },
                // It ends by itself.
                until: None,
            },
        };
        self.add_rows(id, place, vec![row], "")?;
        // No image has so many.
        let side = |size: usize| u32::try_from(size).unwrap_or(u32::MAX);
        let sides = (side(width), side(height));
        self.in_background(id, move |send| {
            let image = attach::copied_image(name, sides, pixels);
            send(Update::Read(number, Box::new(image)));
        });
        Ok(())
    }

    /// Adds all of them at this place, or says why there is no room.
    fn add_rows(
        &mut self,
        id: Id,
        place: usize,
        new: Vec<Pending>,
        name: &str,
    ) -> Result<(), String> {
        let Some(dialog) = self.dialog(id) else {
            return Ok(());
        };
        room(&dialog.attached, &new, name)?;
        dialog.image_room(&new)?;
        let place = place.min(dialog.attached.len());
        dialog.attached.splice(place..place, new);
        Ok(())
    }

    /// Lets the user go on without a clipboard or a disk that is slow, and gives
    /// up one that is silent.
    pub(in crate::app) fn end_slow_reading(&mut self, now: Instant) {
        let slow = match self.wait.take() {
            Some(Wait::Take(number, id, until)) if until <= now => {
                Some((number, id, until, Reading::Clipboard))
            }
            Some(Wait::Paths(number, id, until, text)) if until <= now => {
                Some((number, id, until, Reading::Paths(text)))
            }
            other => {
                self.wait = other;
                None
            }
        };
        if let Some((number, id, until, what)) = slow {
            let until = Some(until + SLOW);
            let row = Pending {
                number,
                origin: Origin::Elsewhere,
                state: State::Reading { what, until },
            };
            let result = self.add_rows(id, usize::MAX, vec![row], "");
            // After its row is there, as `Enter` has to wait for that.
            self.release();
            self.say_if_refused(result);
        }
        let dialogs = self.documents.iter().filter_map(|d| d.dialog.as_ref());
        let rows = dialogs.flat_map(|dialog| &dialog.attached);
        let over = rows.filter(|row| row.until().is_some_and(|until| until <= now));
        let over: Vec<_> = over.map(|row| row.number).collect();
        let mut files = Vec::new();
        for number in over {
            let Some((id, place, row)) = self.remove_row(number) else {
                continue;
            };
            let State::Reading { what, .. } = row.state else {
                continue;
            };
            match what {
                Reading::Clipboard => self.notice = NO_ANSWER.into(),
                // It counts as text then. A later answer must not find its row.
                Reading::Paths(text) => {
                    self.last_id += 1;
                    let result = self.attach_text(id, self.last_id, place, &[text]);
                    self.say_if_refused(result);
                }
                Reading::File { name, .. } => files.push(printable(&name)),
            }
        }
        // Those after a slow one have not begun, and go with it.
        let what = match &files[..] {
            [] => return,
            [name] => name.clone(),
            _ => count(files.len(), "file", "files"),
        };
        self.notice = format!("not attached: {what} cannot be read in time");
    }

    // ---- files ----

    /// Asks for the path of a file.
    pub(in crate::app) fn ask_for_file(&mut self) {
        if self.need_dialog().is_some() {
            let id = self.document().id;
            let field = PathField::new("Attach", &shown_folder(&self.workspace_folder()));
            self.prompt = Some(Prompt::Attach(id, field));
        }
    }

    /// Attaches the file with this path, which may start at the workspace folder.
    pub(in crate::app) fn attach_typed(&mut self, id: Id, typed: &str) {
        if typed.is_empty() {
            return;
        }
        let path = self.workspace_folder().join(expand(typed));
        self.focus = Focus::Editor;
        let result = self.attach_files(id, usize::MAX, vec![path], Way::Chosen);
        self.say_if_refused(result);
    }

    fn key_file(&self) -> Option<PathBuf> {
        self.files.folder.as_deref().map(llm::key_file)
    }

    /// Gives each file a row, and reads them one after the other.
    fn attach_files(
        &mut self,
        id: Id,
        place: usize,
        files: Vec<PathBuf>,
        way: Way,
    ) -> Result<(), String> {
        if self.dialog(id).is_none() {
            return Ok(());
        }
        self.last_id += 1;
        let batch = self.last_id;
        let stop = || Arc::new(AtomicBool::new(false));
        let files = (batch + 1..).zip(files);
        let files: Vec<_> = files.map(|(number, path)| (number, path, stop())).collect();
        self.last_id += files.len() as u64;
        let until = Some(Instant::now() + FILE);
        let row = |(number, path, stop): &(u64, PathBuf, Arc<AtomicBool>)| Pending {
            number: *number,
            origin: Origin::File {
                path: path.clone(),
                way,
                place: None,
                why: None,
                was: None,
            },
            state: State::Reading {
                what: Reading::File {
                    batch,
                    name: path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy()
                        .into_owned(),
                    machine: None,
                    _stop: Stop(Arc::clone(stop)),
                },
                until,
            },
        };
        self.add_rows(id, place, files.iter().map(row).collect(), "")?;
        let key = self.key_file();
        let settings = self.files.folder.clone();
        let workspace = self.root();
        // It gets nothing else of the user's, such as their address.
        let servers = Servers {
            folder: self.files.servers.clone(),
            ..Servers::default()
        };
        self.in_background(id, move |send| {
            for (number, path, stop) in files {
                send(Update::Reads(batch));
                let convert = |tool: &str, name: &str, bytes: &[u8]| {
                    may_convert(settings.as_deref(), workspace.as_deref())?;
                    send(Update::Converts(batch, number, None));
                    let begins = |machine| send(Update::Converts(batch, number, machine));
                    servers.convert((TOOLBOX, tool), name, bytes, &stop, begins)
                };
                // Others can be before it, and it may be large.
                let draws = || send(Update::Converts(batch, number, None));
                // Without its row, nobody waits for it.
                let read = match stop.load(Ordering::Relaxed) {
                    true => Err(String::new()),
                    false => attach::read(&path, way, key.as_deref(), &convert, &draws),
                };
                send(Update::Read(number, Box::new(read)));
            }
        });
        Ok(())
    }

    /// A file has been read, or cannot be.
    pub(in crate::app) fn file_read(&mut self, number: u64, found: Result<Found, String>) {
        // The row was removed, or it took too long.
        let Some((id, at, row)) = self.remove_row(number) else {
            return;
        };
        let name = printable(row.name());
        let result = match found {
            Ok(found) => {
                let was = found.was;
                let origin = match row.origin {
                    Origin::File { path, way, .. } => Origin::File {
                        place: self.place_shown(&path, &found.real),
                        why: found.why.clone(),
                        path,
                        way,
                        was,
                    },
                    _ => Origin::Image { was },
                };
                let waiting = self.dialog(id).map_or(0, |d| text_in(&d.attached));
                let attachment = found.within(LARGEST.saturating_sub(waiting));
                // The file itself can be small.
                let name = match &*attachment.what {
                    "PDF" | "HTML" => format!("the text of {name}"),
                    _ => name,
                };
                let new = Pending::ready(number, origin, attachment);
                self.add_rows(id, at, vec![new], &name)
            }
            Err(why) => Err(format!("not attached: {name} {why}")),
        };
        self.say_if_refused(result);
    }

    /// Where a file is, if the user may not expect it there. Safe to show.
    fn place_shown(&self, given: &Path, real: &Path) -> Option<Place> {
        let (says, path) = if given != real {
            ("leads to", shown(real))
        } else if given.starts_with(self.workspace_folder()) {
            return None;
        } else {
            ("in", given.parent().map(shown).unwrap_or_default())
        };
        Some(Place { says, path })
    }

    // ---- attaching and removing ----

    /// Attaches the selections of a file, or all of it, to a dialog. One of
    /// the two is in front, and the other was so last.
    pub(in crate::app) fn attach(&mut self) {
        let in_dialog = self.document().dialog.is_some();
        let index = |id: Option<Id>| id.and_then(|id| self.index(id));
        let (file, dialog) = if in_dialog {
            (index(self.last_file), Some(self.current))
        } else {
            (Some(self.current), index(self.last_dialog))
        };
        let Some(file) = file else {
            self.notice = "there is no tab to attach from".into();
            return;
        };
        let attachments = self.attachments(file);
        let name = self.documents[file].name();
        let path = self.documents[file].path.as_deref();
        if path.is_some_and(|path| attach::is_key(path, self.key_file().as_deref())) {
            self.notice = format!("not attached: {name} {}", attach::IS_KEY);
            return;
        }
        if attachments.iter().all(|a| a.bytes == 0) {
            self.notice = format!("not attached: {name} is empty");
            return;
        }
        let new: Vec<_> = attachments
            .into_iter()
            .map(|attachment| {
                self.last_id += 1;
                Pending::ready(self.last_id, Origin::Elsewhere, attachment)
            })
            .collect();
        let waiting = dialog.and_then(|index| self.documents[index].dialog.as_ref());
        let waiting = waiting.map_or(&[][..], |dialog| &dialog.attached);
        if let Err(why) = room(waiting, &new, &name) {
            self.notice = why;
            return;
        }
        if !in_dialog {
            match dialog {
                Some(index) => self.show(index),
                None => self.new_dialog(),
            }
        }
        self.focus = Focus::Editor;
        if let Some(dialog) = &mut self.document().dialog {
            dialog.attached.extend(new);
        }
    }

    fn attachments(&self, index: usize) -> Vec<Attachment> {
        let document = &self.documents[index];
        // Where it is outside the workspace is nobody's business.
        let name = match &document.path {
            Some(path) => match path.strip_prefix(self.workspace_folder()) {
                Ok(path) => path.to_string_lossy().into_owned(),
                Err(_) => document.name(),
            },
            None => document.name(),
        };
        let rope = document.buffer.rope();
        let selected = document.buffer.selections().iter().map(|s| s.range());
        let selected: Vec<_> = selected.filter(|range| !range.is_empty()).collect();
        if selected.is_empty() {
            return vec![Attachment::text(name, rope.to_string())];
        }
        let part = |range: std::ops::Range<usize>| {
            let first = rope.char_to_line(range.start) + 1;
            let last = rope.char_to_line(range.end - 1) + 1;
            let lines = if first == last {
                format!("line {first}")
            } else {
                format!("lines {first}-{last}")
            };
            Attachment::text(format!("{name}, {lines}"), rope.slice(range).to_string())
        };
        selected.into_iter().map(part).collect()
    }

    /// Removes the last attachment, if the cursor is where there is nothing
    /// else to delete.
    pub(in crate::app) fn detach(&mut self) -> bool {
        let document = self.document();
        let at_start = document.buffer.selections() == [Selection::at(0)];
        let dialog = document.dialog.as_mut().filter(|_| at_start);
        dialog.is_some_and(|dialog| dialog.attached.pop().is_some())
    }

    /// Lets the user choose which attachment to remove, or to put into the box
    /// as text. There is no question about a single one.
    pub(in crate::app) fn choose_attachment(&mut self, into_box: bool) {
        let Some(dialog) = self.need_dialog() else {
            return;
        };
        let rows = dialog.attached_rows().into_iter().zip(&dialog.attached);
        let rows = rows.filter(|(_, pending)| !into_box || pending.for_box().is_some());
        let item = |(row, _): (AttachedRow, _)| Item {
            title: row.name,
            note: row.says,
            action: if into_box {
                Action::PutAttachment(row.number)
            } else {
                Action::RemoveAttachment(row.number)
            },
        };
        // The newest first.
        let mut items: Vec<_> = rows.rev().map(item).collect();
        match items.len() {
            0 if into_box && dialog.has_attached() => {
                self.notice = "nothing that was pasted is attached".into();
            }
            0 => self.notice = "nothing is attached".into(),
            1 => self.act(items.remove(0).action),
            _ => {
                let label = if into_box { "Put in box" } else { "Remove" };
                self.prompt = Some(Prompt::List(List::new(label, items)));
            }
        }
    }

    /// Also ends the wait for it. Returns where it was.
    pub(in crate::app) fn remove_row(&mut self, number: u64) -> Option<(Id, usize, Pending)> {
        self.documents.iter_mut().find_map(|document| {
            let dialog = document.dialog.as_mut()?;
            let place = dialog.place(number)?;
            let pending = dialog.attached.remove(place);
            Some((document.id, place, pending))
        })
    }

    /// Puts what was pasted into the box after all. Undo takes it out again.
    pub(in crate::app) fn put_in_box(&mut self, number: u64) {
        let document = self.document();
        let Some(dialog) = &mut document.dialog else {
            return;
        };
        if let Some(place) = dialog.place(number)
            && let Some(text) = dialog.attached[place].for_box()
        {
            dialog.attached.remove(place);
            document.buffer.paste(&[text], "\n");
            document.follow = true;
            self.focus = Focus::Editor;
        }
    }

    /// A click on the cross of a row. Nothing else may get it.
    pub(in crate::app) fn click_on_cross(&mut self, mouse: MouseEvent) -> bool {
        if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return false;
        }
        let at = (mouse.column, mouse.row).into();
        let mut crosses = self.places.crosses.iter();
        let Some(&(_, number)) = crosses.find(|(place, _)| place.contains(at)) else {
            return false;
        };
        self.remove_row(number);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_is_more_than_the_box_can_show() {
        for end in ["\n", "\r", "\r\n"] {
            let lines = |count| format!("x{end}").repeat(count);
            assert!(!is_long(&lines(20)), "{end:?}");
            assert!(!is_long(&format!("{}x", lines(19))), "{end:?}");
            assert!(is_long(&format!("{}x", lines(20))), "{end:?}");
            assert!(is_long(&lines(21)), "{end:?}");
            // A line end is one character.
            let text = format!("{}{end}", "é".repeat(1_999));
            assert!(!is_long(&text), "{end:?}");
            assert!(is_long(&format!("é{text}")), "{end:?}");
        }
    }

    #[test]
    fn only_names_that_yoke_gives_are_of_pasted_text() {
        for (name, expected) in [
            ("pasted text", true),
            ("pasted text 12", true),
            ("pasted text, line 2", false),
            ("pasted text.md", false),
            ("a pasted text", false),
        ] {
            assert_eq!(is_pasted(name, PASTED), expected, "{name}");
        }
    }

    #[test]
    fn the_limits_are_for_all_of_a_message() {
        let texts = |sizes: &[usize]| {
            let text = |size: &usize| Attachment::text("a".into(), "é".repeat(size / 2));
            let all = sizes.iter().map(text);
            all.map(|a| Pending::again(0, a)).collect::<Vec<_>>()
        };
        let ask = |waiting: &[usize], new: &[usize]| room(&texts(waiting), &texts(new), "a.txt");
        assert_eq!(ask(&[200_000, 50_000], &[6_000]), Ok(()));
        let why = ask(&[200_000, 50_000], &[6_002]).unwrap_err();
        assert!(why.ends_with("a.txt is over 256 KB with what is attached already"));
        let why = ask(&[], &[256_002]).unwrap_err();
        assert_eq!(why, "not attached: a.txt is over 256 KB");
        assert_eq!(ask(&[2; 9], &[2]), Ok(()));
        let why = ask(&[2; 9], &[2, 2]).unwrap_err();
        assert_eq!(why, "not attached: 10 are the most for a message");
        // What counts is the text, and not the size of the file.
        let mut large = texts(&[2]);
        let State::Ready(attachment) = &mut large[0].state else {
            unreachable!()
        };
        attachment.bytes = 50_000_000;
        assert_eq!(room(&large, &texts(&[2]), ""), Ok(()));
    }
}

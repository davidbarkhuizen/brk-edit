//! Files that are attached to a message: what is a path in a paste, what may be
//! attached by one, and what the model gets of a file.
//!
//! Disks can be slow, so all but `paths` is for a thread of its own.

mod image;

use std::ffi::OsString;
use std::io::ErrorKind;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::{fs, io};

use yoke_workspace::{LoadError, Rules, glance};

use crate::dialogs::{Attachment, Content};
use crate::tools::servers::Trouble;

use self::image::Made;

/// The largest file that is read, in bytes.
const LARGEST: u64 = 50_000_000;
const LARGEST_HTML: u64 = 5_000_000;
const LARGEST_IMAGE: u64 = 20_000_000;

/// The least room for the text of a PDF that is cut, in bytes.
const LEAST: usize = 1_000;

/// What an HTML file is that no tool has turned into text.
pub const HTML_SOURCE: &str = "HTML source";

/// The longest path on Linux, in bytes.
const LONGEST: usize = 4_096;

/// Follows the name of a file.
pub const IS_KEY: &str = "is yoke's API key";

const BOM: &str = "\u{feff}";

/// How a file was named.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// By the command.
    Chosen,
    /// As a file that was copied in another program.
    Copied,
    /// By its path in pasted text. That may be other text than the user thinks,
    /// so nothing private is attached.
    Pasted,
}

/// What pasted text may name.
#[derive(Debug, PartialEq, Eq)]
pub struct Paths {
    /// All of it is one path, which can have blanks in it.
    whole: Option<PathBuf>,
    /// The paths in it, as a shell would read them.
    parts: Vec<PathBuf>,
}

/// Why pasted text stays text.
#[derive(Debug, PartialEq, Eq)]
pub enum Stays {
    /// It is not only files that can be read.
    NoFiles,
    /// A pasted path must not lead there. This says what is wrong with it.
    Private(&'static str),
    /// One is yoke's API key, which is never attached.
    Key,
    TooMany,
}

/// Turns a file into text, with a tool of this name. Gets the name of the file
/// and its content, and returns notes too.
pub type Convert<'a> = &'a dyn Fn(&str, &str, &[u8]) -> Result<(String, Vec<String>), Trouble>;

/// A file that was read.
pub struct Found {
    attachment: Attachment,
    /// What a tool says about its text.
    notes: Vec<String>,
    /// Why a tool has made no text of it, for the user alone.
    pub why: Option<String>,
    /// How wide and high an image was before it was made anew.
    pub was: Option<(u32, u32)>,
    /// Where it is, behind all links. Empty if it is no file.
    pub real: PathBuf,
}

// ---- paths in pasted text ----

/// The paths in a text, if it may be nothing else. Does not look at the disk.
pub fn paths(text: &str) -> Option<Paths> {
    let text = text.trim_ascii();
    // Two slashes begin a comment.
    let is_path = text.starts_with('/') && !text.starts_with("//");
    let whole = is_path && !text.contains('\n') && text.len() <= LONGEST;
    let whole = whole.then(|| PathBuf::from(text));
    let parts = parts(text).unwrap_or_default();
    (whole.is_some() || !parts.is_empty()).then_some(Paths { whole, parts })
}

/// Splits a text as a shell does. None if one part is not a path.
fn parts(text: &str) -> Option<Vec<PathBuf>> {
    let mut paths = Vec::new();
    let mut chars = text.chars().peekable();
    loop {
        while chars.next_if(char::is_ascii_whitespace).is_some() {}
        if chars.peek().is_none() {
            return Some(paths);
        }
        let mut part = String::new();
        while let Some(c) = chars.next_if(|c| !c.is_ascii_whitespace()) {
            match c {
                '\'' => loop {
                    match chars.next()? {
                        '\'' => break,
                        c => part.push(c),
                    }
                },
                '"' => loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => {
                            // It only means something before these.
                            let next = chars.next_if(|c| "\"\\$`".contains(*c));
                            part.push(next.unwrap_or('\\'));
                        }
                        c => part.push(c),
                    }
                },
                '\\' => part.push(chars.next()?),
                c => part.push(c),
            }
        }
        // Ends at the first word of ordinary text.
        paths.push(path(&part)?);
    }
}

fn path(part: &str) -> Option<PathBuf> {
    let Some(address) = part.strip_prefix("file://") else {
        let is_path = part.starts_with('/') && !part.starts_with("//");
        return is_path.then(|| part.into());
    };
    let path = address.strip_prefix("localhost").unwrap_or(address);
    // Otherwise it is on another machine.
    path.starts_with('/').then(|| decoded(path))?
}

/// The path in an address, where `%20` is a blank.
fn decoded(path: &str) -> Option<PathBuf> {
    let mut bytes = path.bytes();
    let mut decoded = Vec::new();
    while let Some(byte) = bytes.next() {
        decoded.push(if byte == b'%' {
            let mut digit = || char::from(bytes.next()?).to_digit(16);
            (digit()? * 16 + digit()?) as u8
        } else {
            byte
        });
    }
    Some(OsString::from_vec(decoded).into())
}

/// The files that pasted text names, if it names nothing else, and all of them
/// may be attached. `key` is where yoke's API key would be.
pub fn look(paths: &Paths, most: usize, key: Option<&Path>) -> Result<Vec<PathBuf>, Stays> {
    let is_file = |path: &PathBuf| regular(path).is_ok();
    let files = match &paths.whole {
        Some(whole) if is_file(whole) => vec![whole.clone()],
        _ if !paths.parts.is_empty() && paths.parts.iter().all(is_file) => paths.parts.clone(),
        _ => return Err(Stays::NoFiles),
    };
    if files.len() > most {
        return Err(Stays::TooMany);
    }
    for file in &files {
        let real = regular(file).map_err(|_| Stays::NoFiles)?;
        if is_key(&real, key) {
            return Err(Stays::Key);
        }
        if let Some(why) = private(file, &real) {
            return Err(Stays::Private(why));
        }
        // Without the right to read it, its path is worth more as text.
        glance(&real).map_err(|_| Stays::NoFiles)?;
    }
    Ok(files)
}

/// Whether this is the file with yoke's API key, by whatever name. Reads
/// neither of them.
pub fn is_key(path: &Path, key: Option<&Path>) -> bool {
    let place = |path: &Path| fs::metadata(path).map(|meta| (meta.dev(), meta.ino())).ok();
    let key = key.and_then(place);
    key.is_some() && place(path) == key
}

// ---- what a pasted path must not lead to ----

/// What is wrong with a file for a mere paste, if anything is. That counts for
/// the path as it was given and for the real one.
fn private(given: &Path, real: &Path) -> Option<&'static str> {
    let both = [given, real];
    if both.into_iter().any(is_of_system) {
        Some("in a folder of the system")
    } else if both
        .into_iter()
        .any(|path| is_hidden(path) || is_ignored(path))
    {
        Some("hidden or ignored")
    } else {
        None
    }
}

/// What is there is not really a file, and can have keys in it.
fn is_of_system(path: &Path) -> bool {
    let folders = ["/proc", "/sys", "/dev", "/run"];
    folders.iter().any(|folder| path.starts_with(folder))
}

fn is_hidden(path: &Path) -> bool {
    path.components().any(|part| match part {
        Component::Normal(name) => name.as_bytes().starts_with(b"."),
        _ => false,
    })
}

/// Whether Git ignores it, also outside the workspace.
fn is_ignored(path: &Path) -> bool {
    let mut folders = path.ancestors().skip(1);
    let Some(top) = folders.find(|folder| folder.join(".git").exists()) else {
        return false;
    };
    let (Ok(real), Ok(inside)) = (top.canonicalize(), path.strip_prefix(top)) else {
        return true;
    };
    !Rules::new(&real).allow(&real.join(inside))
}

// ---- reading ----

/// The real place of a regular file.
fn regular(path: &Path) -> Result<PathBuf, String> {
    let real = path.canonicalize().map_err(|error| cannot(&error))?;
    let meta = fs::metadata(&real).map_err(|error| cannot(&error))?;
    if !meta.is_file() {
        return Err("is not a regular file".into());
    }
    Ok(real)
}

fn cannot(error: &io::Error) -> String {
    match error.kind() {
        ErrorKind::NotFound => "does not exist".into(),
        ErrorKind::PermissionDenied => "cannot be read: permission denied".into(),
        _ => format!("cannot be read: {error}"),
    }
}

/// Reads a file to attach it, or says why not, in words that follow its name.
/// `key` is where yoke's API key would be. `draws` is called before an image is
/// worked on, which can take longer than reading.
pub fn read(
    path: &Path,
    way: Way,
    key: Option<&Path>,
    convert: Convert,
    draws: &dyn Fn(),
) -> Result<Found, String> {
    let real = regular(path)?;
    if is_key(&real, key) {
        return Err(IS_KEY.into());
    }
    // It may be another file than a moment ago.
    if way == Way::Pasted
        && let Some(why) = private(path, &real)
    {
        return Err(format!("is {why}"));
    }
    let (_, bytes) = yoke_workspace::read(&real, LARGEST).map_err(|error| match error {
        LoadError::TooLarge => format!("is over {} MB", LARGEST / 1_000_000),
        LoadError::Io(error) => cannot(&error),
    })?;
    if bytes.is_empty() || bytes == BOM.as_bytes() {
        return Err("is empty".into());
    }
    // The model does not get to know the folder.
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    found(name.into_owned(), real, bytes, convert, draws)
}

/// The same for an image that was copied in another program, as its pixels.
pub fn copied_image(
    name: String,
    (width, height): (u32, u32),
    pixels: Vec<u8>,
) -> Result<Found, String> {
    let made = image::from_pixels(width, height, pixels)?;
    let size = made.bytes;
    Ok(Sent::image(made).found(name, size, PathBuf::new()))
}

/// What the model gets. The content says what it is. The name only decides
/// about text.
fn found(
    name: String,
    real: PathBuf,
    bytes: Vec<u8>,
    convert: Convert,
    draws: &dyn Fn(),
) -> Result<Found, String> {
    let size = bytes.len() as u64;
    let start = &bytes[..bytes.len().min(1_024)];
    let has_mark = start.windows(5).any(|part| part == b"%PDF-");
    let is_image = is_image(&bytes);
    let ending = ending(&name);
    let text = match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => Ok(text),
        Ok(text) => Err(text.into_bytes()),
        Err(error) => Err(error.into_bytes()),
    };
    let with = |tool: &str, bytes: &[u8]| {
        let (text, notes) = convert(tool, &name, bytes)?;
        if text.trim().is_empty() {
            return Err(("there is no text in it".to_owned(), None));
        }
        Ok((text, notes))
    };
    let pdf = |bytes: &[u8]| match with("read_pdf", bytes) {
        Ok(text) => Sent::converted("PDF", text),
        Err(trouble) => Sent::not_converted("PDF", Content::Nothing, trouble),
    };
    let sent = match text {
        // Source code can have that mark in it too.
        Ok(text) if has_mark && ending.as_deref() == Some("pdf") => pdf(text.as_bytes()),
        Ok(text) if matches!(ending.as_deref(), Some("html" | "htm")) => {
            if size > LARGEST_HTML {
                return Err(format!("is over {} MB", LARGEST_HTML / 1_000_000));
            }
            match with("read_html", text.as_bytes()) {
                Ok(text) => Sent::converted("HTML", text),
                Err(trouble) => Sent::not_converted(HTML_SOURCE, whole(text), trouble),
            }
        }
        Ok(text) => Sent::new("text", whole(text), None),
        Err(bytes) if has_mark => pdf(&bytes),
        Err(_) if is_image && size > LARGEST_IMAGE => {
            return Err(format!("is over {} MB", LARGEST_IMAGE / 1_000_000));
        }
        Err(bytes) if is_image => {
            draws();
            match image::from_file(&bytes) {
                Ok(made) => Sent::image(made),
                Err(why) => Sent {
                    why: Some(format!("the image {why}")),
                    ..Sent::only_name("image", &format!("The image {why}."))
                },
            }
        }
        Err(_) => {
            let ending = ending.filter(|ending| !KNOWN.contains(&ending.as_str()));
            let what = ending.as_deref().unwrap_or("binary");
            Sent::only_name(what, "yoke can only send text in UTF-8.")
        }
    };
    Ok(sent.found(name, size, real))
}

fn whole(mut text: String) -> Content {
    if text.starts_with(BOM) {
        text.drain(..BOM.len());
    }
    Content::Text(text)
}

/// What is sent of a file, as in `Attachment` and `Found`.
struct Sent {
    what: String,
    content: Content,
    note: Option<String>,
    notes: Vec<String>,
    why: Option<String>,
    was: Option<(u32, u32)>,
}

impl Sent {
    fn new(what: &str, content: Content, note: Option<String>) -> Self {
        Self {
            what: what.into(),
            content,
            note,
            notes: Vec::new(),
            why: None,
            was: None,
        }
    }

    fn image(made: Made) -> Self {
        Self {
            was: Some(made.was),
            ..Self::new("image", Content::Image(made.image), None)
        }
    }

    fn found(self, name: String, bytes: u64, real: PathBuf) -> Found {
        Found {
            attachment: Attachment {
                name,
                what: self.what,
                bytes,
                content: self.content,
                note: self.note,
            },
            notes: self.notes,
            why: self.why,
            was: self.was,
            real,
        }
    }

    fn only_name(what: &str, why: &str) -> Self {
        Self::new(what, Content::Nothing, Some(why.into()))
    }

    fn converted(what: &str, (text, notes): (String, Vec<String>)) -> Self {
        Self {
            notes,
            ..Self::new(what, Content::Text(text), None)
        }
    }

    /// The model hears less than the user, who may be told about servers.
    fn not_converted(what: &str, content: Content, (error, why): Trouble) -> Self {
        let error = error.trim_end_matches('.');
        let note = format!("It could not be read as text: {error}.");
        Self {
            why: Some(why.unwrap_or_else(|| error.into())),
            ..Self::new(what, content, Some(note))
        }
    }
}

impl Found {
    /// What is attached, with the notes of a tool before its text. Text from a
    /// PDF is cut, so that all of it has at most so many bytes.
    pub fn within(self, most: usize) -> Attachment {
        let mut attachment = self.attachment;
        let Content::Text(text) = &mut attachment.content else {
            return attachment;
        };
        if self.notes.is_empty() && attachment.what != "PDF" {
            return attachment;
        }
        let line = |note: &str| format!("[{note}]\n");
        let mut before: String = self.notes.iter().map(|note| line(note)).collect();
        // The last one is there for every file, and says nothing about this one.
        let first = self.notes.first().filter(|_| self.notes.len() > 1).cloned();
        let mut for_row: Vec<_> = first.into_iter().collect();
        if attachment.what == "PDF" && before.len() + text.len() > most && most >= LEAST {
            // Enough for the line about it too.
            let room = most.saturating_sub(before.len() + 60);
            text.truncate(text.floor_char_boundary(room));
            let cut = format!("cut off after {} characters", text.chars().count());
            before.insert_str(0, &line(&cut));
            for_row.insert(0, cut);
        }
        text.insert_str(0, &before);
        attachment.note = (!for_row.is_empty()).then(|| for_row.join("; "));
        attachment
    }
}

/// Endings of what is known by its content. Another file with one of these is
/// something else.
const KNOWN: [&str; 6] = ["pdf", "png", "jpg", "jpeg", "gif", "webp"];

/// By the first bytes. None of these is text.
fn is_image(bytes: &[u8]) -> bool {
    let starts: [&[u8]; 4] = [b"\x89PNG\r\n\x1a\n", b"\xff\xd8\xff", b"GIF87a", b"GIF89a"];
    let is_webp = bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP");
    is_webp || starts.iter().any(|start| bytes.starts_with(start))
}

/// The ending of a name, if it is short and plain.
fn ending(name: &str) -> Option<String> {
    let ending = Path::new(name).extension()?.to_str()?;
    let is_plain = ending.chars().all(|c| c.is_ascii_alphanumeric());
    let has_letter = ending.chars().any(|c| c.is_ascii_alphabetic());
    let fits = ending.len() <= 8 && is_plain && has_letter;
    fits.then(|| ending.to_lowercase())
}

#[cfg(test)]
pub use self::image::tests as images;
#[cfg(test)]
mod tests;

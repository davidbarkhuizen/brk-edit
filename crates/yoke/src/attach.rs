//! Files that are attached to a message: what is a path in a paste, what may be
//! attached by one, and what the model gets of a file.
//!
//! Disks can be slow, so all but `paths` is for a thread of its own.

use std::ffi::OsString;
use std::io::ErrorKind;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::{fs, io};

use yoke_workspace::{LoadError, Rules, glance};

use crate::dialogs::{Attachment, Content};

/// The largest file that is read, in bytes.
const LARGEST: u64 = 50_000_000;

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

/// A file that was read.
pub struct Found {
    pub attachment: Attachment,
    /// Where it is, behind all links.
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
/// `key` is where yoke's API key would be.
pub fn read(path: &Path, way: Way, key: Option<&Path>) -> Result<Found, String> {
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
    let attachment = attachment(name.into_owned(), bytes);
    Ok(Found { attachment, real })
}

/// What the model gets. The content says what it is, and not the name.
fn attachment(name: String, bytes: Vec<u8>) -> Attachment {
    let size = bytes.len() as u64;
    let start = &bytes[..bytes.len().min(1_024)];
    let has_mark = start.windows(5).any(|part| part == b"%PDF-");
    let is_image = is_image(&bytes);
    let text = String::from_utf8(bytes).ok();
    let text = text.filter(|text| !text.contains('\0'));
    let (what, content, note) = match text {
        // Source code can have that mark in it too.
        Some(_) if has_mark && ending(&name).as_deref() == Some("pdf") => pdf(),
        Some(mut text) => {
            if text.starts_with(BOM) {
                text.drain(..BOM.len());
            }
            ("text".into(), Content::Text(text), None)
        }
        None if has_mark => pdf(),
        None if is_image => only_name("image", "yoke cannot send images."),
        None => {
            let ending = ending(&name).filter(|ending| !KNOWN.contains(&ending.as_str()));
            let what = ending.as_deref().unwrap_or("binary");
            only_name(what, "yoke can only send text in UTF-8.")
        }
    };
    Attachment {
        name,
        what,
        bytes: size,
        content,
        note: note.map(str::to_owned),
    }
}

type Sent = (String, Content, Option<&'static str>);

fn pdf() -> Sent {
    only_name("PDF", "yoke cannot read PDF files.")
}

fn only_name(what: &str, why: &'static str) -> Sent {
    (what.into(), Content::Nothing, Some(why))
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
mod tests;

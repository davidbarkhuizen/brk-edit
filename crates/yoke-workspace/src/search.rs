//! Searching and replacing in all files of a workspace.

use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::ErrorKind;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use ignore::{IncrementalIgnore, WalkBuilder, WalkState};
use yoke_core::{Query, Replacement, Rope, find_all, replace_all};

use crate::file::{BOM, Fingerprint, LARGEST, LoadError, SaveError, is_binary, load, read, save};
use crate::recovery::Store;

/// More matches than this are of no use in a list.
const MOST: usize = 100_000;

/// Why nothing was replaced in a file.
pub const CHANGED: &str = "changed since the search";
pub const NOT_UTF8: &str = "not valid UTF-8";

/// How much of a line is shown before a match, and in all, in bytes.
const BEFORE: usize = 40;
const EXCERPT: usize = 240;

/// The contents of a file that is open in the editor.
pub struct OpenText {
    pub text: Rope,
    pub id: u64,
    pub version: u64,
    /// Not valid UTF-8 on disk, so read-only.
    pub lossy: bool,
}

pub struct Search<'a> {
    pub folder: &'a Path,
    pub query: &'a Query,
    /// Work out replacements, too.
    pub template: Option<&'a str>,
    /// Searched instead of the files on disk.
    pub open: HashMap<PathBuf, OpenText>,
    pub cancel: &'a AtomicBool,
}

pub enum SearchEvent {
    File(FileMatches),
    /// Always the last, unless cancelled.
    Finished {
        files: usize,
        /// Stopped early because there were too many matches.
        cut_short: bool,
        /// Files that may hold more matches, and why.
        incomplete: Vec<(PathBuf, String)>,
        /// Files that were left out as they are binary.
        binary: Vec<PathBuf>,
    },
}

#[derive(Debug)]
pub struct FileMatches {
    pub path: PathBuf,
    pub print: Fingerprint,
    /// The document and its version, if the file is open.
    pub open: Option<(u64, u64)>,
    pub matches: Vec<LineMatch>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct LineMatch {
    /// Counting from 0.
    pub line: usize,
    /// Bytes within the line.
    pub range: Range<usize>,
    /// Part of the line, for showing.
    pub excerpt: String,
    /// The match within the excerpt.
    pub shown: Range<usize>,
    /// The line has more text than the excerpt.
    pub cut: bool,
    pub replacement: Option<String>,
}

/// Goes through what Git would track in a folder or, if `inside` is given, only
/// through that part of it.
fn walk(folder: &Path, inside: Option<&Path>) -> WalkBuilder {
    let inside = inside.map(Path::to_owned);
    let mut walk = WalkBuilder::new(folder);
    walk.hidden(false)
        // Only Git's own rules count.
        .ignore(false)
        .filter_entry(move |entry| {
            let path = entry.path();
            let on_the_way =
                |inside: &PathBuf| inside.starts_with(path) || path.starts_with(inside);
            entry.file_name() != ".git" && inside.as_ref().is_none_or(on_the_way)
        });
    walk
}

/// The files that a search of `folder` would visit and that are in `inside`, or
/// are `inside` itself. In order. Both paths must be resolved.
pub fn files(folder: &Path, inside: &Path, cancel: &AtomicBool) -> Vec<PathBuf> {
    let entries = walk(folder, Some(inside)).build();
    let entries = entries.take_while(|_| !cancel.load(Ordering::Relaxed));
    let files = entries.filter_map(|entry| {
        let entry = entry.ok()?;
        entry.file_type()?.is_file().then(|| entry.into_path())
    });
    let mut files: Vec<_> = files.filter(|file| file.starts_with(inside)).collect();
    files.sort();
    files
}

/// Git's rules for a path, whether or not there is a file. They are those of
/// `files`, and are read once, so this is only for a short time.
pub struct Rules {
    folder: PathBuf,
    matcher: Option<IncrementalIgnore>,
}

impl Rules {
    /// The path must be resolved.
    pub fn new(folder: &Path) -> Self {
        Self {
            folder: folder.to_owned(),
            matcher: walk(folder, None).build_matchers().pop(),
        }
    }

    /// Whether Git would track a file at this path, which must be resolved.
    pub fn allow(&mut self, file: &Path) -> bool {
        let (Ok(inside), Some(matcher)) = (file.strip_prefix(&self.folder), &mut self.matcher)
        else {
            return false;
        };
        let plain = |part: Component| matches!(part, Component::Normal(name) if name != ".git");
        if inside.as_os_str().is_empty() || !inside.components().all(plain) {
            return false;
        }
        !matcher.matched(inside, false).is_ignore() && !has_unread_rules(file)
    }
}

/// Whether there are rules for a path that cannot be read. The matcher does not
/// say so, and would take them for none.
fn has_unread_rules(file: &Path) -> bool {
    let unread = |path: PathBuf| {
        let missing = [ErrorKind::NotFound, ErrorKind::NotADirectory];
        File::open(path).is_err_and(|error| !missing.contains(&error.kind()))
    };
    for folder in file.ancestors().skip(1) {
        if unread(folder.join(".gitignore")) || unread(folder.join(".git/info/exclude")) {
            return true;
        }
        // The top of the repository.
        if folder.join(".git").exists() {
            break;
        }
    }
    false
}

impl Search<'_> {
    pub fn run(&self, send: impl Fn(SearchEvent) + Sync) {
        let incomplete = Mutex::new(Vec::new());
        let binary = Mutex::new(Vec::new());
        let files = AtomicUsize::new(0);
        let count = AtomicUsize::new(0);
        let report = |path: &Path, why: String| {
            if let Ok(mut incomplete) = incomplete.lock() {
                incomplete.push((path.to_owned(), why));
            }
        };
        let full = || count.load(Ordering::Relaxed) >= MOST;
        let add = |found: FileMatches| {
            if !found.matches.is_empty() {
                count.fetch_add(found.matches.len(), Ordering::Relaxed);
                send(SearchEvent::File(found));
            }
        };
        let walk = walk(self.folder, None).build_parallel();
        walk.run(|| {
            Box::new(|entry| {
                if self.cancel.load(Ordering::Relaxed) || full() {
                    return WalkState::Quit;
                }
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(error) => {
                        report(self.folder, error.to_string());
                        return WalkState::Continue;
                    }
                };
                // Links are not followed, so nothing is searched twice.
                if !entry.file_type().is_some_and(|t| t.is_file()) {
                    return WalkState::Continue;
                }
                let path = entry.path();
                files.fetch_add(1, Ordering::Relaxed);
                if let Some(open) = self.open.get(path) {
                    if open.lossy {
                        report(path, NOT_UTF8.into());
                    }
                    add(self.open_file(path, open));
                    return WalkState::Continue;
                }
                match self.file(path) {
                    Ok(Some((found, lossy))) => {
                        if lossy {
                            report(path, NOT_UTF8.into());
                        }
                        add(found);
                    }
                    Ok(None) => {
                        if let Ok(mut binary) = binary.lock() {
                            binary.push(path.to_owned());
                        }
                    }
                    Err(error) => report(path, error.to_string()),
                }
                WalkState::Continue
            })
        });
        // Those not saved yet are not on disk to be found.
        for (path, open) in &self.open {
            if path.starts_with(self.folder) && !path.exists() {
                add(self.open_file(path, open));
            }
        }
        if !self.cancel.load(Ordering::Relaxed) {
            send(SearchEvent::Finished {
                files: files.into_inner(),
                cut_short: full(),
                incomplete: incomplete.into_inner().unwrap_or_default(),
                binary: binary.into_inner().unwrap_or_default(),
            });
        }
    }

    /// None if the file is binary.
    fn file(&self, path: &Path) -> Result<Option<(FileMatches, bool)>, LoadError> {
        let (meta, bytes) = read(path, LARGEST)?;
        if is_binary(&bytes) {
            return Ok(None);
        }
        let text = bytes.strip_prefix(BOM.as_bytes()).unwrap_or(&bytes);
        let mut matches = Vec::new();
        let mut position = Position::default();
        let mut add = |range: Range<usize>, new: Option<String>| {
            if matches.len() < MOST {
                matches.push(position.describe(text, range, new));
            }
        };
        match self.template {
            Some(t) => self.query.replace(text, t, |(m, new)| add(m, Some(new))),
            None => self.query.find(text, |m| add(m, None)),
        }
        let lossy = std::str::from_utf8(&bytes).is_err();
        let print = if matches.is_empty() {
            Fingerprint::Absent
        } else {
            Fingerprint::of_bytes(&meta, &bytes)
        };
        let found = FileMatches {
            path: path.to_owned(),
            print,
            open: None,
            matches,
        };
        Ok(Some((found, lossy)))
    }

    fn open_file(&self, path: &Path, open: &OpenText) -> FileMatches {
        let rope = &open.text;
        let found: Vec<(Range<usize>, Option<String>)> = match self.template {
            Some(template) => {
                let found = replace_all(rope, self.query, template, self.cancel);
                let found = found.unwrap_or_default().into_iter();
                found.take(MOST).map(|(m, new)| (m, Some(new))).collect()
            }
            None => {
                let found = find_all(rope, self.query, self.cancel).unwrap_or_default();
                found.into_iter().take(MOST).map(|m| (m, None)).collect()
            }
        };
        let matches = found.into_iter().map(|(range, new)| {
            let line = rope.byte_to_line(range.start);
            let start = rope.line_to_byte(line);
            let range = range.start - start..range.end - start;
            // Copy only what is shown, as the line may be very long.
            let from = range.start.saturating_sub(BEFORE + 4);
            let to = (range.start + EXCERPT + 4).min(rope.len_bytes() - start);
            let piece: Vec<u8> = rope
                .byte_slice(
                    rope.char_to_byte(rope.byte_to_char(start + from))
                        ..rope.char_to_byte(rope.byte_to_char(start + to)),
                )
                .bytes()
                .collect();
            let from = rope.char_to_byte(rope.byte_to_char(start + from)) - start;
            let local = range.start - from..range.end - from;
            let (excerpt, shown, cut) = excerpt(&piece, local);
            LineMatch {
                line,
                range,
                excerpt,
                shown,
                cut,
                replacement: new,
            }
        });
        FileMatches {
            path: path.to_owned(),
            print: Fingerprint::Absent,
            open: Some((open.id, open.version)),
            matches: matches.collect(),
        }
    }
}

/// Counts lines up to each match, in order.
#[derive(Default)]
struct Position {
    counted: usize,
    line: usize,
    line_start: usize,
}

impl Position {
    fn describe(&mut self, text: &[u8], m: Range<usize>, new: Option<String>) -> LineMatch {
        for (i, &byte) in text[self.counted..m.start].iter().enumerate() {
            if byte == b'\n' {
                self.line += 1;
                self.line_start = self.counted + i + 1;
            }
        }
        self.counted = m.start;
        let range = m.start - self.line_start..m.end - self.line_start;
        let (excerpt, shown, cut) = excerpt(&text[self.line_start..], range.clone());
        LineMatch {
            line: self.line,
            range,
            excerpt,
            shown,
            cut,
            replacement: new,
        }
    }
}

/// The part of a line around a match, where the match is in it, and whether the
/// line has more.
fn excerpt(line: &[u8], m: Range<usize>) -> (String, Range<usize>, bool) {
    let mut from = m.start.saturating_sub(BEFORE);
    while from < m.start && line[from] & 0xc0 == 0x80 {
        from += 1;
    }
    let mut cut = from > 0;
    // Whitespace before the text says nothing here.
    if from == 0 {
        let blank = line.iter().take_while(|b| matches!(b, b' ' | b'\t'));
        from = blank.count().min(m.start);
    }
    let mut to = line.len().min(from + EXCERPT);
    if let Some(end) = line[from..to].iter().position(|&b| b == b'\n') {
        to = from + end;
    }
    cut |= !matches!(line[to..], [] | [b'\r'] | [b'\n', ..] | [b'\r', b'\n', ..]);
    let end = m.end.min(to);
    let before = String::from_utf8_lossy(&line[from..m.start]).into_owned();
    let middle = String::from_utf8_lossy(&line[m.start..end.max(m.start)]);
    let after = String::from_utf8_lossy(&line[end.max(m.start)..to.max(m.start)]);
    let shown = before.len()..before.len() + middle.len();
    let after = after.trim_end_matches(['\r', '\u{fffd}']);
    (before + &middle + after, shown, cut)
}

/// All replacements but those with these numbers.
pub fn replace_most(
    rope: &Rope,
    query: &Query,
    template: &str,
    excluded: &BTreeSet<usize>,
) -> Vec<Replacement> {
    let all = replace_all(rope, query, template, &AtomicBool::new(false)).unwrap_or_default();
    let all = all.into_iter().enumerate();
    all.filter(|(number, _)| !excluded.contains(number))
        .map(|(_, edit)| edit)
        .collect()
}

/// Replacements in one file that is not open.
pub struct Replace {
    pub path: PathBuf,
    /// The file when it was searched.
    pub print: Fingerprint,
    /// Matches to leave alone, by number.
    pub excluded: BTreeSet<usize>,
}

/// What happened to each file, with reasons.
#[derive(Debug, Default)]
pub struct Report {
    pub changed: Vec<(PathBuf, usize)>,
    pub skipped: Vec<(PathBuf, String)>,
    pub failed: Vec<(PathBuf, String)>,
}

/// Loads each file again, finds its matches afresh and saves it safely.
pub fn replace_files(
    files: Vec<Replace>,
    query: &Query,
    template: &str,
    store: Option<&Store>,
) -> Report {
    let mut report = Report::default();
    for file in files {
        let path = file.path.clone();
        match replace_file(file, query, template, store) {
            Ok(count) => report.changed.push((path, count)),
            Err(Refusal::Skipped(why)) => report.skipped.push((path, why)),
            Err(Refusal::Failed(why)) => report.failed.push((path, why)),
        }
    }
    report
}

enum Refusal {
    Skipped(String),
    Failed(String),
}

fn replace_file(
    file: Replace,
    query: &Query,
    template: &str,
    store: Option<&Store>,
) -> Result<usize, Refusal> {
    let changed = || Refusal::Skipped(CHANGED.into());
    let mut loaded = load(&file.path).map_err(|e| Refusal::Failed(e.to_string()))?;
    if !loaded.print.same_text(&file.print) {
        return Err(changed());
    }
    if loaded.lossy {
        return Err(Refusal::Skipped(NOT_UTF8.into()));
    }
    let edits = replace_most(&loaded.text, query, template, &file.excluded);
    let text = &mut loaded.text;
    for (range, new) in edits.iter().rev() {
        let (start, end) = (text.byte_to_char(range.start), text.byte_to_char(range.end));
        text.remove(start..end);
        text.insert(start, new);
    }
    match save(&file.path, text, loaded.bom, &loaded.print, store) {
        Ok(_) => Ok(edits.len()),
        Err(SaveError::Changed(_)) => Err(changed()),
        Err(SaveError::Io(error)) if error.kind() == ErrorKind::PermissionDenied => {
            Err(Refusal::Skipped("read-only".into()))
        }
        Err(error) => Err(Refusal::Failed(error.to_string())),
    }
}

#[cfg(test)]
mod tests;

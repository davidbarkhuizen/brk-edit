//! What a model has read of the files, or written itself, in a dialog. It may
//! replace only a file that it knows in full, or it could drop parts that it
//! never saw.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use yoke_core::{Rope, with_line_ends};
use yoke_llm::{Call, Message};

use super::{CREATE, CUT_OFF, EMPTY, ERROR, READ, REPLACE, line, line_count};
use crate::notes;

/// The calls that succeeded, in order: the path as the model gave it, and what
/// it got to know.
#[derive(Default)]
pub struct Known(Vec<(String, Part)>);

enum Part {
    /// Lines with their numbers, and how many the file had.
    Lines(BTreeMap<usize, String>, usize),
    Whole(String),
}

impl Known {
    /// Only what was sent counts, so this looks at the messages.
    pub fn of(messages: &[Message]) -> Self {
        let mut known = Vec::new();
        let mut calls: &[Call] = &[];
        for message in messages {
            match message {
                Message::Model { calls: next, .. } => calls = next,
                Message::Result { text, .. } => {
                    let Some((call, rest)) = calls.split_first() else {
                        continue;
                    };
                    calls = rest;
                    known.extend(part(call, text));
                }
                Message::User { .. } => {}
            }
        }
        Self(known)
    }

    /// Whether the model knows all of this text, which a file has now.
    pub fn has(&self, root: &Path, file: &Path, text: &Rope) -> bool {
        let mut lines = BTreeMap::new();
        let mut total = None;
        for (path, part) in &self.0 {
            if real(root, path).as_deref() != Some(file) {
                continue;
            }
            match part {
                Part::Lines(part, count) => {
                    lines.extend(part.iter().map(|(number, text)| (*number, text.clone())));
                    total = Some(*count);
                }
                Part::Whole(text) => {
                    let text = Rope::from_str(text);
                    let count = line_count(&text);
                    lines = (1..=count).map(|n| (n, line(&text, n))).collect();
                    total = Some(count);
                }
            }
        }
        let count = line_count(text);
        let same = |number| lines.get(&number) == Some(&line(text, number));
        total == Some(count) && (1..=count).all(same)
    }
}

fn real(root: &Path, path: &str) -> Option<PathBuf> {
    yoke_workspace::place(&root.join(path)).ok()
}

fn part(call: &Call, result: &str) -> Option<(String, Part)> {
    let result = notes::without(result);
    let arguments: serde_json::Value = serde_json::from_str(&call.arguments).ok()?;
    let text = |name: &str| Some(arguments[name].as_str()?.to_owned());
    let path = text("path")?;
    if result.starts_with(ERROR) {
        return None;
    }
    let part = match call.name.as_str() {
        CREATE | REPLACE => Part::Whole(with_line_ends(&text("text")?, false)),
        // It may have only the end of a line.
        READ if !arguments["first_character"].is_null() => return None,
        READ if result == EMPTY => Part::Lines(BTreeMap::new(), 0),
        READ => lines(result)?,
        _ => return None,
    };
    Some((path, part))
}

/// The lines of a result of `read_file`. None if one is not whole.
fn lines(result: &str) -> Option<Part> {
    let mut lines = BTreeMap::new();
    let mut total = None;
    for line in result.lines() {
        // Every line of the file has its number first.
        if line.starts_with('[') {
            if line.starts_with(CUT_OFF) {
                return None;
            }
            // [lines 1-20 of 300...
            let of = line
                .strip_prefix("[lines ")
                .and_then(|l| l.split(' ').nth(2));
            let digits = |of: &str| of.trim_end_matches(['.', ']']).parse().ok();
            total = total.or(of.and_then(digits));
            continue;
        }
        let (number, text) = line.split_once(": ")?;
        lines.insert(number.parse().ok()?, text.to_owned());
    }
    let last = lines.last_key_value().map(|(number, _)| *number)?;
    Some(Part::Lines(lines, total.unwrap_or(last)))
}

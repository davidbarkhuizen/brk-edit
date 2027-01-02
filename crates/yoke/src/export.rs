//! A dialog as one document, to read or to pass on. All that a model or a file
//! brought in is from outside: here it is made safe for each format.

mod html;

use std::fmt::Write;

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use yoke_llm::Call;
use yoke_syntax::markdown::{apart, quoted};
use yoke_tui::{copyable, printable};

use crate::dialogs::{self, End, Exchange, Image};
use crate::notes;
use crate::tools::{self, Outcome};
use crate::words::{self, block, first_words, fitting, kind, row, ticks, told, total};

/// The most characters of the first question in the title and in the name.
const TITLE: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    /// The conversation, and what tools were called.
    Summary,
    /// With all that the models were sent and thought.
    Detail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Markdown,
    Html,
}

/// What a dialog is made of, in order. Both formats are written from this, so
/// that they have the same contents.
enum Piece {
    /// For the detail.
    System(String),
    /// Who says what follows. None is the user.
    Speaker(Option<String>),
    /// What yoke told the model, for the detail.
    Note(String),
    Question(String),
    /// Its name, its type and size, and its content for the detail.
    Attached(String, String, Option<Content>),
    /// For the detail.
    Thinking(String),
    Reply(String),
    /// What it did in one line, and the rest for the detail.
    Tool(String, Option<Inside>),
    /// How a reply ended, if there is something to say about that.
    End(String),
    /// For the detail.
    Total(String),
}

/// What a tool was asked, and what the model got.
struct Inside {
    asked: Asked,
    found: String,
}

/// What is attached, as it is shown.
enum Content {
    Text(String),
    /// Its address, which has all of it.
    Image(String),
}

enum Asked {
    /// As the model wrote them.
    Arguments(String),
    /// Lines that go and come, with their marks.
    Change(Vec<String>),
}

pub struct Export {
    /// The first words of the first question.
    title: String,
    /// When that was asked.
    date: Option<Date>,
    name: String,
    version: Version,
    pieces: Vec<Piece>,
}

/// The time zone of the user.
pub fn zone() -> TimeZone {
    TimeZone::system()
}

impl Export {
    pub fn of(exchanges: &[Exchange], version: Version, zone: &TimeZone) -> Self {
        let first = exchanges.first();
        let question = first.map_or("", |exchange| &exchange.question);
        let asked = first.and_then(|exchange| exchange.asked);
        let asked = asked.and_then(|time| Timestamp::try_from(time).ok());
        let mut pieces = Vec::new();
        for exchange in exchanges {
            add(&mut pieces, exchange, version == Version::Detail);
        }
        Self {
            title: first_words(question, TITLE),
            date: asked.map(|time| zone.to_datetime(time).date()),
            name: name(question),
            version,
            pieces,
        }
    }

    /// For the file.
    pub fn name(&self, extension: &str) -> String {
        let date = self.date.as_ref();
        let date = date.map(|date| date.strftime("%Y-%m-%d-").to_string());
        let detail = match self.version {
            Version::Summary => "",
            // It is not to be passed on by mistake.
            Version::Detail => "-detail",
        };
        let date = date.unwrap_or_default();
        format!("{date}{}{detail}.{extension}", self.name)
    }

    fn date(&self) -> Option<String> {
        let date = self.date.as_ref()?;
        Some(date.strftime("%-d %B %Y").to_string())
    }

    pub fn markdown(&self) -> String {
        let mut text = format!("# {}\n", escaped(&self.title));
        if let Some(date) = self.date() {
            let _ = write!(text, "\n*{date}*\n");
        }
        let mut in_list = false;
        for piece in &self.pieces {
            let (part, item) = match piece {
                Piece::System(system) => (
                    format!("*System prompt*\n\n{}", block("text", system)),
                    false,
                ),
                Piece::Speaker(None) => ("## You".into(), false),
                Piece::Speaker(Some(model)) => (format!("## {}", escaped(model)), false),
                Piece::Question(question) => (quoted(question), false),
                Piece::Attached(name, kind, content) => {
                    let (more, text) = match content {
                        Some(Content::Text(text)) => ("", format!("\n\n{}", block("text", text))),
                        Some(Content::Image(_)) => ("; image, not included", String::new()),
                        None => ("", String::new()),
                    };
                    let name = code(name);
                    (format!("*Attached: {name} ({kind}{more})*{text}"), false)
                }
                Piece::Thinking(text) => (format!("*Thinking*\n\n{}", block("text", text)), false),
                Piece::Note(note) => (
                    format!("*{}*\n\n{}", escaped(&told(note)), block("text", note)),
                    false,
                ),
                Piece::Reply(reply) => (apart(reply.trim_end()), false),
                Piece::Tool(row, None) => (format!("- {}", code(row)), true),
                Piece::Tool(row, Some(inside)) => {
                    let asked = match &inside.asked {
                        Asked::Arguments(arguments) => block("json", arguments),
                        Asked::Change(lines) => block("diff", &lines.join("\n")),
                    };
                    let found = block("text", &inside.found);
                    (format!("- {}\n\n{asked}\n\n{found}", code(row)), false)
                }
                Piece::End(end) => (format!("*[{}]*", escaped(end)), false),
                Piece::Total(total) => (format!("*{total}*"), false),
            };
            if !(item && in_list) {
                text.push('\n');
            }
            in_list = item;
            text += &part;
            text.push('\n');
        }
        text
    }
}

fn add(pieces: &mut Vec<Piece>, exchange: &Exchange, detail: bool) {
    let some = |text: &str| !text.trim().is_empty();
    let thinking = |text: &str| (detail && some(text)).then(|| Piece::Thinking(copyable(text)));
    let reply = |text: &str| {
        // Blank lines at the start would have no meaning.
        let start = text.len() - text.trim_start().len();
        let start = text[..start].rfind('\n').map_or(0, |i| i + 1);
        some(text).then(|| Piece::Reply(copyable(&text[start..])))
    };
    if detail && !exchange.system.is_empty() {
        pieces.push(Piece::System(copyable(&exchange.system)));
    }
    pieces.push(Piece::Speaker(None));
    if let Some(note) = exchange.note.as_ref().filter(|_| detail) {
        pieces.push(Piece::Note(copyable(note)));
    }
    pieces.push(Piece::Question(copyable(&exchange.question)));
    for attachment in &exchange.attached {
        let content = match &attachment.content {
            dialogs::Content::Text(text) if detail => Some(Content::Text(copyable(text))),
            dialogs::Content::Image(image) if detail => Some(Content::Image(address(image))),
            _ => None,
        };
        pieces.push(Piece::Attached(
            printable(&attachment.name),
            kind(attachment),
            content,
        ));
    }
    pieces.push(Piece::Speaker(Some(printable(&exchange.model))));
    for step in &exchange.steps {
        pieces.extend(thinking(&step.thinking));
        pieces.extend(reply(&step.text));
        for (i, (call, outcome)) in step.calls.iter().enumerate() {
            let inside = detail.then(|| inside(call, outcome, step.note_at(i)));
            pieces.push(Piece::Tool(row(call, outcome), inside));
        }
    }
    pieces.extend(thinking(&exchange.thinking));
    pieces.extend(reply(&exchange.reply));
    pieces.extend(end(exchange).map(Piece::End));
    if detail && (exchange.usage.is_some() || !exchange.steps.is_empty()) {
        pieces.push(Piece::Total(total(exchange)));
    }
}

fn address(image: &Image) -> String {
    format!("data:{};base64,{}", image.format.mime(), image.base64)
}

fn inside(call: &Call, outcome: &Outcome, note: Option<&str>) -> Inside {
    // From the call, as a dialog that was opened again has nothing else.
    let change = Some(call).filter(|call| tools::is_edit(call));
    let asked = match change.and_then(tools::asked) {
        Some((old, new)) => {
            let marked = |mark| move |line: &String| copyable(&format!("{mark} {line}"));
            let old = old.iter().map(marked('-'));
            Asked::Change(old.chain(new.iter().map(marked('+'))).collect())
        }
        None => Asked::Arguments(copyable(&call.arguments)),
    };
    Inside {
        asked,
        found: copyable(&notes::below(&outcome.result, note)),
    }
}

fn end(exchange: &Exchange) -> Option<String> {
    let end = words::end(exchange);
    match exchange.end {
        None => Some("still arriving".into()),
        Some(End::Failed(_)) => end.map(|why| format!("failed: {}", without_addresses(&why))),
        _ => end,
    }
}

/// Where the user's server is concerns nobody else.
fn without_addresses(text: &str) -> String {
    let words = text.split(' ').map(|word| match word.contains("://") {
        true => "(address left out)",
        false => word,
    });
    words.collect::<Vec<_>>().join(" ")
}

/// The first words of a question, as the name of a file.
fn name(question: &str) -> String {
    let lower = question.to_lowercase();
    let words = lower.split(|c: char| !c.is_alphanumeric());
    let words = words.filter(|word| !word.is_empty()).map(str::to_owned);
    let (name, _) = fitting(words, '-', TITLE);
    if name.is_empty() {
        "dialog".into()
    } else {
        name
    }
}

// ---- Markdown ----

/// Words that are not Markdown.
fn escaped(text: &str) -> String {
    let mut safe = String::new();
    for c in text.chars() {
        if "\\`*_[]<>&~#$|".contains(c) {
            safe.push('\\');
        }
        safe.push(c);
    }
    safe
}

/// One line, exactly as it is.
fn code(text: &str) -> String {
    let marks = "`".repeat(ticks(text) + 1);
    let ends = |c| text.starts_with(c) || text.ends_with(c);
    // One space on each side does not count.
    let space = if ends('`') || ends(' ') { " " } else { "" };
    format!("{marks}{space}{text}{space}{marks}")
}

#[cfg(test)]
mod tests;

//! Words about parts of a dialog, which are the same on screen and in an export.

use yoke_llm::Call;
use yoke_tui::printable;

use crate::approval::By;
use crate::dialogs::{Attachment, End, Exchange, Image};
use crate::tools::{self, Outcome};

/// The most characters of a note in its row.
const NOTE: usize = 50;

/// After how many steps a question had to end, if it did for that reason. The
/// limit may have been another one then, so the steps themselves have to tell.
pub fn stopped_after(exchange: &Exchange) -> Option<usize> {
    let (last, before) = exchange.steps.split_last()?;
    let refused = |(_, outcome): &(Call, Outcome)| outcome.error() == Some(tools::NO_MORE);
    (!last.calls.is_empty() && last.calls.iter().all(refused)).then_some(before.len())
}

/// Names the values of an enum, for settings and files.
macro_rules! names {
    ($kind:ident { $($value:ident: $name:literal),+ }) => {
        impl $kind {
            pub const ALL: [Self; [$($name),+].len()] = [$(Self::$value),+];

            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$value => $name),+
                }
            }

            pub fn parse(name: &str) -> Option<Self> {
                Self::ALL.into_iter().find(|value| value.name() == name)
            }
        }
    };
}
pub(crate) use names;

/// How an exchange ended, if there is something to say about that, safe to show.
pub fn end(exchange: &Exchange) -> Option<String> {
    Some(match exchange.end.as_ref()? {
        End::Whole if let Some(done) = stopped_after(exchange) => {
            format!("stopped after {}", count(done, "step", "steps"))
        }
        End::Whole if exchange.reply.trim().is_empty() => "the model gave no answer".into(),
        End::Whole => return None,
        End::CutOff => "cut off by a limit on its length".into(),
        End::Stopped => "stopped".into(),
        End::Failed(why) => printable(why),
    })
}

/// The steps of a question without a reply.
pub fn kept(steps: usize) -> String {
    format!("{} kept", count(steps, "step is", "steps are"))
}

/// Marks words in a question for others that could be a secret, if there are any.
pub fn like_a_key(question: &str) -> Option<String> {
    let look = tools::long_words(question);
    let look = Some(look.join(" ")).filter(|look| !look.is_empty());
    look.map(|look| format!("[could be a key or encoded text: {look}]"))
}

/// The row for a note from yoke to the model.
pub fn told(note: &str) -> String {
    let words = note.trim_start_matches("[yoke: ").trim_end_matches(']');
    format!("yoke told the model: {}", first_words(words, NOTE))
}

/// A call and what came of it, safe to show.
pub fn row(call: &Call, outcome: &Outcome) -> String {
    let mut label = printable(&outcome.label);
    match (outcome.by, &outcome.verdict) {
        (Some(By::Yolo), _) => label += " [yolo]",
        (Some(By::Classifier), Some(verdict)) => {
            label += &format!(" [{}]", printable(&verdict.from));
        }
        _ => {}
    }
    if outcome.asks.is_some() {
        return label;
    }
    if !outcome.failed && tools::is_edit(call) {
        return label;
    }
    if !outcome.failed {
        return format!("{label} ({})", size(outcome.result.len() as u64));
    }
    let error = outcome.error().unwrap_or(&outcome.result);
    let why = outcome.why.as_deref().unwrap_or(error);
    format!("{label}: {}", printable(why))
}

pub fn label(attachment: &Attachment) -> String {
    let name = printable(&attachment.name);
    format!("{name} ({})", kind(attachment))
}

/// The type and the size, safe to show.
pub fn kind(attachment: &Attachment) -> String {
    let what = printable(&attachment.what);
    format!("{what}, {}", size(attachment.bytes))
}

/// How an image is kept.
pub fn image(image: &Image) -> String {
    let format = image.format.name().to_uppercase();
    format!("{format}, {}", pixels((image.width, image.height)))
}

pub fn pixels((width, height): (u32, u32)) -> String {
    format!("{width} × {height}")
}

pub fn size(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{} KB", bytes.div_ceil(1_000)),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

pub fn count(number: usize, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}

/// A number of tokens, in few characters.
pub fn tokens(count: u64) -> String {
    match count {
        0..1_000 => count.to_string(),
        1_000..1_000_000 => format!("{}k", count / 1_000),
        _ => format!("{}M", count / 1_000_000),
    }
}

/// How much of a context is used. It never says that nothing is used, nor that
/// all is if there is room. None if that makes no sense.
pub fn share(used: u64, size: u64) -> Option<String> {
    if used == 0 {
        return None;
    }
    let percent = (u128::from(used) * 100).checked_div(size.into())?;
    Some(match percent {
        0 => "<1%".into(),
        1..1_000 => format!("{percent}%"),
        _ => ">999%".into(),
    })
}

/// The first words of a message, safe to show.
pub fn first_words(text: &str, most: usize) -> String {
    let (words, all) = fitting(text.split_whitespace().map(printable), ' ', most);
    if all { words } else { words + "…" }
}

/// As many whole words as fit, and whether those are all. The first one is cut
/// off if it is too long.
pub fn fitting(words: impl Iterator<Item = String>, between: char, most: usize) -> (String, bool) {
    let mut text = String::new();
    for word in words {
        let gap = usize::from(!text.is_empty());
        if text.chars().count() + gap + word.chars().count() > most {
            if text.is_empty() {
                text.extend(word.chars().take(most));
            }
            return (text, false);
        }
        if gap > 0 {
            text.push(between);
        }
        text += &word;
    }
    (text, true)
}

/// The most backticks in a row.
pub fn ticks(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}

/// Any text as a block of Markdown, exactly as it is. It cannot end the block.
pub fn block(language: &str, text: &str) -> String {
    let fence = "`".repeat(ticks(text).max(2) + 1);
    let end = if text.is_empty() || text.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    format!("{fence}{language}\n{text}{end}{fence}")
}

/// What all the requests for a reply have read and written.
pub fn total(exchange: &Exchange) -> String {
    let all = exchange.steps.iter().map(|step| step.usage);
    let all = all.chain(exchange.usage);
    let (read, written) = all.fold((0, 0), |(r, w), u| (r + u.read, w + u.written));
    let (read, written) = (tokens(read), tokens(written));
    let requests = count(exchange.steps.len() + 1, "request", "requests");
    format!("{requests}, {read} tokens read, {written} written")
}

pub fn thought(text: &str) -> String {
    format!("thinking: {} characters", text.chars().count())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_percentage_is_never_too_good() {
        for (used, size, expected) in [
            (1, 1_000_000, "<1%"),
            (9_999, 1_000_000, "<1%"),
            (10_000, 1_000_000, "1%"),
            (4, 5, "80%"),
            (99_999, 100_000, "99%"),
            (100_000, 100_000, "100%"),
            (5, 4, "125%"),
            (9_999, 1_000, "999%"),
            (10_000, 1_000, ">999%"),
            (u64::MAX, u64::MAX, "100%"),
            (u64::MAX, 1, ">999%"),
        ] {
            assert_eq!(share(used, size).as_deref(), Some(expected), "{used}");
        }
        assert_eq!((share(1, 0), share(0, 1), share(0, 0)), (None, None, None));
    }
}

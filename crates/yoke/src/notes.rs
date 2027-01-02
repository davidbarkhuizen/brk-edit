//! What yoke tells a model by itself. It is always shown to the user, and what
//! was sent once stays the same.

use crate::dialogs::{End, Exchange};
use crate::tools::Outcome;
use crate::words::{count, stopped_after};

/// For the user who only wants the model to go on.
pub const GO_ON: &str = "Go on.";

const KEPT: &str = "The tool calls above and their results are yours, and still count: do not repeat them without a reason.";

/// For the message after a question that was interrupted.
fn interrupted(steps: usize, by_user: bool) -> String {
    let why = if by_user {
        "as the user stopped you"
    } else {
        "by an error that had nothing to do with your work"
    };
    let steps = count(steps, "step", "steps");
    format!(
        "[yoke: you were interrupted after {steps}, {why}. {KEPT} What you wrote after them is not here. The user now writes:]"
    )
}

/// For the message after a question that reached the limit.
fn limited(steps: usize) -> String {
    let steps = count(steps, "step", "steps");
    format!(
        "[yoke: the limit for one question stopped you after {steps}. You can use tools again now. {KEPT} The user now writes:]"
    )
}

/// How the note about the limit begins.
const LEFT: &str = "[yoke: you can use tools in ";

/// For the results after which only so many steps are left.
pub fn left(steps: usize) -> String {
    let steps = count(steps, "more step", "more steps");
    format!(
        "{LEFT}{steps} for this question. Finish within them, or stop at a good place and say what is done and what is left. The user can then let you go on.]"
    )
}

/// The result that a note goes to: the last one, but not in the text of a
/// stranger if there is another.
pub fn place<'a>(
    outcomes: impl DoubleEndedIterator<Item = &'a Outcome> + ExactSizeIterator,
) -> usize {
    let last = outcomes.len().saturating_sub(1);
    let mut outcomes = outcomes.enumerate();
    let own = outcomes.rfind(|(_, outcome)| !outcome.is_by_stranger());
    own.map_or(last, |(place, _)| place)
}

/// A result with a note after it.
pub fn below(result: &str, note: Option<&str>) -> String {
    let Some(note) = note else {
        return result.to_owned();
    };
    let end = if result.ends_with('\n') { "" } else { "\n" };
    format!("{result}{end}\n{note}")
}

/// A result without the note after it.
pub fn without(result: &str) -> &str {
    let note = result.rfind(LEFT);
    let note = note.filter(|note| result[..*note].ends_with("\n\n"));
    note.map_or(result, |note| &result[..note - 1])
}

/// What the next question begins with, if something has to be said about this
/// one.
pub fn after(exchange: &Exchange) -> Option<String> {
    let by_user = matches!(exchange.end, Some(End::Stopped));
    let kept = if exchange.is_held() {
        exchange.completed()
    } else {
        0
    };
    after_steps(stopped_after(exchange), kept, by_user)
}

/// The same for a question that the limit stopped after so many steps, or of
/// which these steps are kept without a reply.
pub fn after_steps(stopped: Option<usize>, kept: usize, by_user: bool) -> Option<String> {
    match stopped {
        Some(steps) => Some(limited(steps)),
        None => (kept > 0).then(|| interrupted(kept, by_user)),
    }
}

/// A message with a note before it.
pub fn before(note: Option<&str>, text: String) -> String {
    match note {
        Some(note) => format!("{note}\n\n{text}"),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::servers;
    use yoke_llm::Call;

    #[test]
    fn a_note_goes_below_a_result_and_can_be_taken_off() {
        let note = left(1);
        assert!(note.starts_with("[yoke: you can use tools in 1 more step for"));
        for result in ["1: a\n", "1: a"] {
            let below = below(result, Some(&note));
            assert_eq!(below, format!("1: a\n\n{note}"));
            assert_eq!(without(&below), "1: a\n");
        }
        assert_eq!(below("a", None), "a");
        // A line of a file has its number first.
        let imitated = format!("1: {note}\n");
        assert_eq!(without(&imitated), imitated);
    }

    #[test]
    fn the_limit_is_named_before_an_interruption() {
        let note = |stopped, kept, by_user| after_steps(stopped, kept, by_user).unwrap();
        assert!(note(Some(2), 0, false).contains("the limit for one question stopped you after 2"));
        // Stopped while it answered for the last time.
        assert!(note(Some(2), 3, true).contains("the limit for one question"));
        assert!(note(None, 1, true).contains("after 1 step, as the user stopped you"));
        assert!(note(None, 2, false).contains("after 2 steps, by an error"));
        assert_eq!(after_steps(None, 0, true), None);
    }

    #[test]
    fn a_note_is_not_in_the_text_of_a_stranger_if_there_is_another() {
        let call = Call {
            id: "x".into(),
            name: "read_file".into(),
            arguments: "{}".into(),
        };
        let outcome = |result: &str| Outcome::again(&call, result.into(), false, None);
        let own = outcome("1: a\n");
        let page = outcome(&format!("[from x]\n{}text", servers::STRANGER));
        for (outcomes, expected) in [
            (vec![&own, &own], 1),
            (vec![&own, &page], 0),
            (vec![&page, &own, &page], 1),
            (vec![&page, &page], 1),
        ] {
            assert_eq!(place(outcomes.into_iter()), expected);
        }
    }
}

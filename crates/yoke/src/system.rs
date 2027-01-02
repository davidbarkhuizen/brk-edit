//! The system prompt: what a model is told before a dialog begins.
//!
//! It is one line on purpose. In trials, more did not help. What concerns a
//! tool is in the description of that tool.

/// The line that every dialog begins with. The name is as the server has it.
fn line(model: &str) -> String {
    format!(
        "You are an LLM, {model}, working with a user in Yoke, an LLM-integrated work \
         environment."
    )
}

pub fn prompt(model: &str, instructions: &str) -> String {
    let line = line(model);
    if instructions.is_empty() {
        return line;
    }
    format!("{line}\n\nInstructions of the user:\n{instructions}")
}

/// The prompt of a dialog that goes on with another model. Only the name
/// changes.
pub fn renamed(prompt: &str, before: &str, now: &str) -> String {
    match prompt.strip_prefix(&line(before)) {
        Some(rest) => line(now) + rest,
        None => prompt.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_name_of_the_model_changes() {
        let told = prompt("a:1", "Say a:1.");
        let line = "You are an LLM, a:1, working with a user in Yoke, an LLM-integrated \
                    work environment.";
        assert_eq!(prompt("a:1", ""), line);
        assert_eq!(
            told,
            format!("{line}\n\nInstructions of the user:\nSay a:1.")
        );
        assert_eq!(renamed(&told, "a:1", "b"), prompt("b", "Say a:1."));
        assert_eq!(renamed("You are here.", "a:1", "b"), "You are here.");
    }
}

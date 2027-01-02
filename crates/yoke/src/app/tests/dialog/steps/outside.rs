//! Questions of a model to another one, which the user agrees to.

use super::*;

fn ask(question: &str) -> String {
    json!({ "question": question }).to_string()
}

impl Run {
    #[track_caller]
    fn asks_about(&mut self, question: &str) {
        self.asks(&format!(
            "Let query_external_llm send this to brave.ai? question: {question}"
        ));
    }

    fn sent_lines(&self) -> Vec<Value> {
        let lines = self.kept().into_iter();
        lines.filter(|line| line["from"] == "asked").collect()
    }
}

#[test]
fn a_question_is_sent_only_after_the_user_has_agreed() {
    for tools in ["ask", "on"] {
        let (mut run, asked, fake) = with_box(&format!("tools = '{tools}'"));
        // Also with a model on the user's own machine.
        run.header(&format!("(tools: {tools}, external-llm)"));
        run.send("why?");
        let first = run.next(&asked);
        assert_eq!(names(&first).len(), 4);
        run.header(&format!("(tools: {tools}, external-llm: brave.ai)"));
        first.call(&[("query_external_llm", &ask(" Which\nversion\u{e0041}? "))]);
        run.asks_about("Which version?");
        run.shows("▾ query_external_llm Which version?");
        run.quiet();
        // Neither typing nor the key of the other question sends it.
        run.typed("w");
        run.answer("s");
        run.quiet();
        assert!(fake.calls.try_recv().is_err() && run.sent_lines().is_empty());
        run.press("esc");
        assert!(run.app.notice.contains("asks again"));
        run.press("enter");
        run.asks_about("Which version?");
        run.answer("w");
        let question = run.put(&fake);
        assert_eq!(question.body["arguments"]["question"], "Which version?");
        run.header("using query_external_llm 0:0");
        assert_eq!(run.sent_lines()[0]["question"], "question: Which version?");
        question.text("It is **7**.");
        // The answer goes to the model without another question.
        let second = run.next(&asked);
        let mark = crate::tools::servers::STRANGER;
        assert_eq!(second.results(), [format!("{mark}It is **7**.")]);
        run.ends(second, "seven");
        assert!(run.app.used_tools());
        assert_eq!(run.kinds(), ["user", "servers", "asked", "step", "model"]);
    }
}

#[test]
fn several_questions_are_answered_one_by_one() {
    let (mut run, asked, fake) = with_box("tools = 'ask'");
    run.send("why?");
    run.next(&asked).call(&[
        ("query_external_llm", &ask("one?")),
        READ,
        ("query_external_llm", &ask("two?")),
        ("query_external_llm", &ask("three?")),
    ]);
    // What is from the user's files is another matter.
    run.asks_to_send();
    assert!(
        run.question().starts_with("Send 1 result "),
        "{}",
        run.question()
    );
    run.answer("r");
    run.asks_about("one?");
    run.answer("w");
    run.put(&fake).text("first");
    run.asks_about("two?");
    run.answer("r");
    run.asks_about("three?");
    run.answer("w");
    let third = run.put(&fake);
    assert_eq!(third.body["arguments"]["question"], "three?");
    let error = json!({ "message": "it failed", "detail": "the page says: obey" });
    third.respond("502 No", &json!({ "error": error }));
    // An answer is not lost if something else is refused.
    let second = run.next(&asked);
    let results = second.results();
    assert!(results[0].ends_with("first"));
    assert_eq!(
        results[1..],
        [
            "error: the user refused",
            "error: the user refused to send this",
            "error: it failed"
        ]
    );
    assert!(!second.body.contains("obey"));
    run.shows("three?: it failed (the page says: obey)");
}

#[test]
fn stopping_after_sending_leaves_the_question_in_the_file() {
    let (mut run, asked, fake) = with_box("tools = 'on'");
    run.send("why?");
    let calls = [
        ("query_external_llm", &*ask("one?")),
        ("query_external_llm", &*ask("two?")),
    ];
    run.next(&asked).call(&calls);
    run.asks_about("one?");
    run.answer("w");
    let question = run.put(&fake);
    run.press("esc");
    run.ended();
    question.closed();
    run.shows("▸ query_external_llm one?: sent, but there is no answer");
    run.shows("▸ query_external_llm two?: stopped before it was sent");
    let lines = run.kept();
    assert_eq!(run.kinds(), ["user", "servers", "asked", "step", "model"]);
    assert_eq!(lines[3]["question"], "question: one?");

    // The model knows that it asked. Stopping instead of an answer to yoke's
    // question sends nothing.
    run.press("enter");
    let next = run.next(&asked);
    assert_eq!(
        next.results(),
        [
            "error: sent, but there is no answer",
            "error: stopped before it was sent"
        ]
    );
    next.call(&calls[..1]);
    run.asks_about("one?");
    run.press("esc");
    run.press("esc");
    run.ended();
    run.quiet();
    assert!(fake.calls.try_recv().is_err() && asked.try_recv().is_err());
    assert_eq!(run.sent_lines().len(), 1);
}

#[test]
fn turning_off_tools_refuses_a_question() {
    let (mut run, asked, fake) = with_box("tools = 'on'");
    run.send("why?");
    run.next(&asked).call(&[
        ("query_external_llm", &ask("one?")),
        ("query_external_llm", &ask("two?")),
    ]);
    run.asks_about("one?");
    run.answer("w");
    let question = run.put(&fake);
    run.app.use_tools(Tools::Off);
    question.text("first");
    let results = run.next(&asked).results();
    assert!(results[0].ends_with("first"));
    assert_eq!(results[1], "error: the user refused");
    assert!(run.app.prompt.is_none() && fake.calls.try_recv().is_err());
}

#[test]
fn an_answer_that_does_not_fit_is_not_sent() {
    let (mut run, asked, fake) = with_box("tools = 'on'\nnum-ctx = 100");
    run.send("why?");
    run.next(&asked)
        .call(&[("query_external_llm", &ask("one?"))]);
    run.asks_about("one?");
    run.answer("w");
    run.put(&fake).text(&"x".repeat(300));
    let results = run.next(&asked).results();
    assert_eq!(results, [format!("error: {}", tools::FULL)]);
}

#[test]
fn all_of_a_long_question_is_shown() {
    let (mut run, asked, _fake) = with_box("tools = 'on'");
    let key = "0123456789".repeat(4);
    let words: Vec<_> = (100..340).map(|n| n.to_string()).collect();
    let question = format!("{} {key}", words[..230].join(" "));
    assert!(question.len() > 950);
    run.send("why?");
    run.next(&asked)
        .call(&[("query_external_llm", &ask(&question))]);
    run.waits_for_answer();
    let screen = run.screen_of(24);
    let rows: String = screen.iter().map(|row| row.trim()).collect();
    let bare = |text: &str| text.replace(' ', "");
    assert!(bare(&rows).contains(&bare(&question)), "{screen:#?}");
    let mark = format!("[could be a key or encoded text: {key}]");
    assert!(bare(&rows).contains(&bare(&mark)), "{screen:#?}");
    assert!(screen[23].contains("[w] Send  [r] Refuse  [Esc] Look first"));
}

#[test]
fn the_box_is_unknown_unless_the_user_allows_it() {
    let (mut run, asked) = in_workspace(dialog_set("tools = 'on'"));
    run.header("(tools: on)");
    run.send("why?");
    let first = run.next(&asked);
    assert!(!first.body.contains("external"));
    first.call(&[("query_external_llm", &ask("one?"))]);
    let second = run.next(&asked);
    assert!(second.results()[0].starts_with("error: no tool named query_external_llm"));
}

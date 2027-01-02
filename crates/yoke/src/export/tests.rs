use std::time::{Duration, UNIX_EPOCH};

use jiff::tz::Offset;
use yoke_llm::Usage;
use yoke_syntax::markdown::{BlockKind, parse};

use super::*;
use crate::approval::By;
use crate::dialogs::tests::plain;
use crate::dialogs::{Attachment, Step};
use crate::tools;

fn exchange(question: &str, reply: &str, end: Option<End>) -> Exchange {
    Exchange {
        // Late in the evening of 30 December in UTC.
        asked: Some(UNIX_EPOCH + Duration::from_secs(1_798_673_400)),
        ..plain(question, reply, end)
    }
}

fn call(name: &str, arguments: &str, result: &str, why: Option<&str>) -> (Call, Outcome) {
    let call = tools::tests::call(name, arguments);
    let why = why.map(str::to_owned);
    let outcome = Outcome::again(&call, result.into(), why.is_some(), why);
    (call, outcome)
}

fn step(thinking: &str, text: &str, calls: Vec<(Call, Outcome)>) -> Step {
    Step {
        thinking: thinking.into(),
        text: text.into(),
        calls,
        usage: Usage {
            read: 1_000,
            written: 10,
        },
        sent: true,
        note: None,
    }
}

/// One with everything in it.
fn dialog() -> Vec<Exchange> {
    let mut one = exchange(
        "Why does\nthis lock?",
        "The *second* one:\n\n```rust\nlock()\n```\n",
        Some(End::Whole),
    );
    one.system = "You are small.".into();
    one.note = Some("[yoke: you were <b>]".into());
    let name = "src/app.rs, lines 1-2".into();
    let attachment = Attachment::text(name, "a\n```\nb".into());
    one.attached.push(attachment);
    let mut edit = call(
        "edit_file",
        r#"{"path":"a.rs","old_text":"one\ntwo","new_text":"three"}"#,
        "changed a.rs",
        None,
    );
    edit.1.by = Some(By::Yolo);
    one.steps = vec![
        step(
            "where?",
            "I'll look.",
            vec![
                call("read_file", r#"{"path":"a.rs"}"#, "1: <b>\n", None),
                call(
                    "read_file",
                    r#"{"path":"b"}"#,
                    "error: no",
                    Some("outside the workspace"),
                ),
            ],
        ),
        step(
            "",
            "",
            vec![edit, call("edit_file", "{", "error: bad", Some("bad"))],
        ),
    ];
    one.thinking = "aha".into();
    one.usage = Some(Usage {
        read: 3_000,
        written: 20,
    });
    let mut two = exchange("And then?", "Then it wor", Some(End::Stopped));
    two.model = "big_one".into();
    two.system = "You are big.".into();
    let failed = "cannot reach Ollama at http://10.0.0.7:11434";
    vec![
        one,
        two,
        exchange("Go on", "a", Some(End::CutOff)),
        exchange("Go on", "", Some(End::Failed(failed.into()))),
        exchange("Go on", "", Some(End::Whole)),
    ]
}

fn zone() -> TimeZone {
    TimeZone::fixed(Offset::constant(2))
}

fn markdown(exchanges: &[Exchange], version: Version) -> String {
    Export::of(exchanges, version, &zone()).markdown()
}

const ENDS: &str = "
## You

> Go on

## small

a

*[cut off by a limit on its length]*

## You

> Go on

## small

*[failed: cannot reach Ollama at (address left out)]*

## You

> Go on

## small

*[the model gave no answer]*
";

#[test]
fn the_summary_is_the_conversation() {
    let expected = "# Why does this lock?

*31 December 2026*

## You

> Why does  \n> this lock?

*Attached: `src/app.rs, lines 1-2` (text, 1 KB)*

## small

I'll look.

- `read_file a.rs (1 KB)`
- `read_file b: outside the workspace`
- `edit_file a.rs [yolo]`
- `edit_file: bad`

The *second* one:

```rust
lock()
```

## You

> And then?

## big\\_one

Then it wor

*[stopped]*
";
    let text = markdown(&dialog(), Version::Summary);
    assert_eq!(text, format!("{expected}{ENDS}"));
}

#[test]
fn the_detail_has_all_of_it() {
    let expected = "# Why does this lock?

*31 December 2026*

*System prompt*

```text
You are small.
```

## You

*yoke told the model: you were \\<b\\>*

```text
[yoke: you were <b>]
```

> Why does  \n> this lock?

*Attached: `src/app.rs, lines 1-2` (text, 1 KB)*

````text
a
```
b
````

## small

*Thinking*

```text
where?
```

I'll look.

- `read_file a.rs (1 KB)`

```json
{\"path\":\"a.rs\"}
```

```text
1: <b>
```

- `read_file b: outside the workspace`

```json
{\"path\":\"b\"}
```

```text
error: no
```

- `edit_file a.rs [yolo]`

```diff
- one
- two
+ three
```

```text
changed a.rs
```

- `edit_file: bad`

```json
{
```

```text
error: bad
```

*Thinking*

```text
aha
```

The *second* one:

```rust
lock()
```

*3 requests, 5k tokens read, 40 written*

*System prompt*

```text
You are big.
```

## You

> And then?

## big\\_one

Then it wor

*[stopped]*
";
    let text = markdown(&dialog(), Version::Detail);
    assert_eq!(text, format!("{expected}{ENDS}"));
}

/// Everything that could be misunderstood, wherever it can come from.
const HOSTILE: &str =
    "```\n<pre>\n<!-- `a` \u{1b}[2J \u{202e}<script>alert(1)</script> [x](javascript:y)";

fn hostile() -> Vec<Exchange> {
    let line = HOSTILE.replace('\n', " ");
    let mut one = exchange(HOSTILE, HOSTILE, Some(End::Failed(line.clone())));
    one.model = line.clone();
    one.system = HOSTILE.into();
    one.thinking = HOSTILE.into();
    let attachment = Attachment::text(line.clone(), HOSTILE.into());
    one.attached.push(attachment);
    let calls = vec![
        call(&line, HOSTILE, HOSTILE, None),
        call("read_file", HOSTILE, HOSTILE, Some(&line)),
    ];
    one.steps = vec![step(HOSTILE, HOSTILE, calls)];
    vec![one.clone(), one]
}

#[test]
fn no_message_changes_those_after_it() {
    for version in [Version::Summary, Version::Detail] {
        let text = markdown(&hostile(), version);
        assert!(!text.contains(['\u{1b}', '\u{202e}']), "{text}");
        let blocks = parse(&text).blocks;
        let count = |wanted: fn(&BlockKind) -> bool| {
            let blocks = blocks.iter().filter(|block| wanted(&block.kind));
            blocks.count()
        };
        assert_eq!(
            count(|kind| matches!(kind, BlockKind::Heading(2, _))),
            4,
            "{text}"
        );
        assert_eq!(
            count(|kind| matches!(kind, BlockKind::Quote(_))),
            2,
            "{text}"
        );
        let shown = format!("{blocks:?}");
        assert!(!shown.contains("[html]"), "{shown}");
    }
}

#[test]
fn a_reply_that_arrives_is_marked() {
    let mut one = exchange("a", "par", None);
    let text = markdown(std::slice::from_ref(&one), Version::Summary);
    assert!(
        text.ends_with("## small\n\npar\n\n*[still arriving]*\n"),
        "{text}"
    );
    one.reply.clear();
    one.thinking = "hm".into();
    let text = markdown(&[one], Version::Summary);
    assert!(text.ends_with("## small\n\n*[still arriving]*\n"), "{text}");
}

#[test]
fn the_end_says_after_how_many_steps_a_question_was_stopped() {
    let end = |steps: usize, last: &str, failed: Option<&str>| {
        let mut one = exchange("a", "b", Some(End::Whole));
        let read = |result, why| step("", "", vec![call("read_file", "{}", result, why)]);
        one.steps = (0..steps).map(|_| read("x", None)).collect();
        one.steps.push(read(last, failed));
        let text = markdown(&[one], Version::Summary);
        text.contains("stopped after").then(|| {
            let rest = text.split("stopped after ").nth(1).unwrap();
            rest.split(']').next().unwrap().to_owned()
        })
    };
    let refused = "error: no more tools for this question: answer with what you have";
    // As 0.2.4 wrote it, when there was only one limit.
    assert_eq!(end(20, refused, Some("")).as_deref(), Some("20 steps"));
    assert_eq!(end(1, refused, Some("")).as_deref(), Some("1 step"));
    // It ended by itself, or a file has the same text in it.
    assert_eq!(end(25, "x", None), None);
    assert_eq!(end(3, refused, None), None);
}

#[test]
fn names_come_from_the_first_question() {
    let long = "a".repeat(60);
    let cut = "a".repeat(50);
    for (question, expected) in [
        ("Why does this lock?", "why-does-this-lock"),
        ("  Größe,\n\n日本語/../x", "größe-日本語-x"),
        ("?!", "dialog"),
        (&long, &cut),
        (
            "one two three four five six seven eight nine ten eleven",
            "one-two-three-four-five-six-seven-eight-nine-ten",
        ),
    ] {
        let exchanges = [exchange(question, "", None)];
        let export = |version| Export::of(&exchanges, version, &zone());
        let name = export(Version::Summary).name("md");
        assert_eq!(name, format!("2026-12-31-{expected}.md"));
        let name = export(Version::Detail).name("md");
        assert_eq!(name, format!("2026-12-31-{expected}-detail.md"));
    }
    // The file did not say when.
    let mut one = exchange("a", "", None);
    one.asked = None;
    let export = Export::of(&[one], Version::Summary, &zone());
    assert_eq!(export.name("md"), "a.md");
    assert!(export.markdown().starts_with("# a\n\n## You"));
}

#[test]
fn text_in_a_line_is_exactly_as_it_is() {
    for (text, expected) in [
        ("a", "`a`"),
        ("a `b` c", "``a `b` c``"),
        ("``a", "``` ``a ```"),
        (" a", "`  a `"),
    ] {
        assert_eq!(code(text), expected);
        let blocks = parse(expected).blocks;
        let BlockKind::Paragraph(spans) = &blocks[0].kind else {
            panic!();
        };
        assert_eq!((spans.len(), spans[0].text.as_str()), (1, text));
    }
}

fn page(exchanges: &[Exchange], version: Version) -> String {
    Export::of(exchanges, version, &zone()).html()
}

/// What comes after the styles, without white space between the tags.
fn body(page: &str) -> String {
    let body = page.split_once("<body>\n").unwrap().1;
    body.replace(">\n", ">")
}

#[test]
fn the_html_has_the_same_parts_in_the_same_order() {
    let summary = body(&page(&dialog(), Version::Summary));
    let expected = "<h1 class=\"title\">Why does this lock?</h1>\
        <p class=\"note\">31 December 2026</p>\
        <section class=\"you\"><h2 class=\"speaker\">You</h2>\
        <p class=\"question\">Why does\nthis lock?</p>\
        <p class=\"note\">attached: src/app.rs, lines 1-2 (text, 1 KB)</p></section>\
        <section class=\"model\"><h2 class=\"speaker\">small</h2>\
        <div class=\"reply\"><p>I&#39;ll look.</p></div>\
        <p class=\"tool\"><code>read_file a.rs (1 KB)</code></p>\
        <p class=\"tool\"><code>read_file b: outside the workspace</code></p>\
        <p class=\"tool\"><code>edit_file a.rs [yolo]</code></p>\
        <p class=\"tool\"><code>edit_file: bad</code></p>\
        <div class=\"reply\"><p>The <em>second</em> one:</p>\
        <div class=\"language\">rust</div><pre><code>lock()\n</code></pre></div></section>\
        <section class=\"you\"><h2 class=\"speaker\">You</h2>\
        <p class=\"question\">And then?</p></section>\
        <section class=\"model\"><h2 class=\"speaker\">big_one</h2>\
        <div class=\"reply\"><p>Then it wor</p></div><p class=\"note\">[stopped]</p></section>";
    assert!(summary.starts_with(expected), "{summary}");
    assert!(summary.ends_with("</section></body></html>"));
    for private in [
        "You are",
        "where?",
        "aha",
        "&lt;b&gt;",
        "three",
        "requests",
        "10.0.0.7",
    ] {
        assert!(!summary.contains(private), "{private}");
    }

    let detail = body(&page(&dialog(), Version::Detail));
    let mut rest = detail.as_str();
    for part in [
        "With file contents, thinking and the system prompt",
        "<details><summary>system prompt: 14 characters</summary><pre>You are small.</pre></details>",
        "<summary>attached: src/app.rs, lines 1-2 (text, 1 KB)</summary><pre>a\n```\nb</pre>",
        "<summary>thinking: 6 characters</summary><pre>where?</pre>",
        "<p>I&#39;ll look.</p>",
        "<summary><code>read_file a.rs (1 KB)</code></summary>\
         <pre>{&quot;path&quot;:&quot;a.rs&quot;}</pre><pre>1: &lt;b&gt;\n</pre>",
        "<summary><code>edit_file a.rs [yolo]</code> (2 lines go, 1 come)</summary>\
         <pre><span class=\"gone\">- one\n</span><span class=\"gone\">- two\n</span>\
         <span class=\"new\">+ three\n</span></pre><pre>changed a.rs</pre>",
        "<pre>{</pre><pre>error: bad</pre>",
        "<pre>aha</pre>",
        "<p>The <em>second</em>",
        "<p class=\"note\">3 requests, 5k tokens read, 40 written</p></section>",
        "<pre>You are big.</pre></details><section class=\"you\">",
        "(address left out)",
    ] {
        let at = rest.find(part);
        rest = &rest[at.unwrap_or_else(|| panic!("no {part} in {rest}"))..];
    }
}

#[test]
fn nothing_from_outside_acts_in_the_html() {
    for version in [Version::Summary, Version::Detail] {
        let page = page(&hostile(), version);
        assert!(!page.contains(['\u{1b}', '\u{202e}']), "{page}");
        let mut open = Vec::new();
        for part in page.split('<').skip(2) {
            let tag = part.split_once('>').unwrap().0;
            if let Some(end) = tag.strip_prefix('/') {
                assert_eq!(open.pop(), Some(end), "{page}");
                continue;
            }
            let name = tag.split(' ').next().unwrap();
            let alone = ["meta", "br"].contains(&name);
            let known = [
                "html", "head", "title", "style", "body", "h1", "h2", "section", "p", "div",
                "code", "pre", "details", "summary",
            ];
            assert!(alone || known.contains(&name), "{tag}: {page}");
            // The words of the messages are nowhere in a tag.
            assert!(
                !["alert", "javascript", "[x]"]
                    .iter()
                    .any(|w| tag.contains(w)),
                "{tag}"
            );
            if !alone {
                open.push(name);
            }
        }
        assert!(open.is_empty(), "{open:?}");
        assert_eq!(page.matches("<section").count(), 4);
        // It refers to nothing else.
        assert!(
            !["src=", "href=", "url(", "@import"]
                .iter()
                .any(|w| page.contains(w))
        );
        assert!(page.contains("default-src 'none'"));
    }
}

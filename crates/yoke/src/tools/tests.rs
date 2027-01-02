use super::*;
use std::fs;
use std::os::unix::fs::symlink;

struct Place {
    folder: tempfile::TempDir,
    open: Vec<(&'static str, &'static str)>,
}

impl Place {
    /// A Git repository with these files, in a folder with others.
    fn new(files: &[(&str, &[u8])]) -> Self {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir_all(folder.path().join("workspace/.git")).unwrap();
        yoke_test::fill(&folder.path().join("workspace"), files);
        Self {
            folder,
            open: Vec::new(),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join("workspace").join(name)
    }

    fn call(&self, name: &str, arguments: &str) -> Outcome {
        self.step(&[(name, arguments)]).remove(0)
    }

    fn step(&self, calls: &[(&str, &str)]) -> Vec<Outcome> {
        let open = self.open.iter().map(|(name, text)| {
            let path = self.folder.path().canonicalize().unwrap();
            let text = OpenText {
                text: Rope::from_str(text),
                id: 1,
                version: 1,
                lossy: false,
            };
            (path.join("workspace").join(name), text)
        });
        let private = [self.path("private")];
        let workspace = Workspace::new(&self.path(""), &private, open.collect()).unwrap();
        let calls: Vec<_> = calls.iter().map(|(name, all)| call(name, all)).collect();
        workspace
            .with_edits(vec![
                self.path("unsaved").canonicalize().unwrap_or_default(),
            ])
            .run(&calls, &AtomicBool::new(false))
    }

    #[track_caller]
    fn good(&self, name: &str, arguments: &str) -> String {
        let outcome = self.call(name, arguments);
        assert!(!outcome.failed, "{outcome:?}");
        outcome.result
    }

    #[track_caller]
    fn bad(&self, name: &str, arguments: &str) -> String {
        let outcome = self.call(name, arguments);
        assert!(outcome.failed, "{outcome:?}");
        outcome.result
    }
}

#[test]
fn files_are_listed_read_and_searched() {
    let mut place = Place::new(&[
        ("b.txt", b"one\ntwo\r\nTwo two\n"),
        ("src/deep/a.rs", b"fn two() {}"),
        ("empty", b""),
        (".hidden", b"x"),
    ]);
    assert_eq!(
        place.good("list_files", ""),
        ".hidden (1 B)\nb.txt (17 B)\nempty (0 B)\nsrc/deep/a.rs (11 B)\n"
    );
    assert_eq!(
        place.good("list_files", r#"{"path":"./src/"}"#),
        "src/deep/a.rs (11 B)\n"
    );
    let read = |arguments| place.good("read_file", arguments);
    assert_eq!(read(r#"{"path":"b.txt"}"#), "1: one\n2: two\n3: Two two\n");
    // Some models send numbers in odd ways, and null for nothing.
    let part = read(r#"{"path":"src/../b.txt","first_line":"2","line_count":1.0}"#);
    assert_eq!(part, "2: two\n[lines 2-2 of 3]\n");
    assert_eq!(
        read(r#"{"path":"empty","first_line":null}"#),
        "[the file is empty]\n"
    );
    let search = |arguments| place.good("search_files", arguments);
    assert_eq!(
        search(r#"{"pattern":"two"}"#),
        "b.txt:2: two\nb.txt:3: Two two\nsrc/deep/a.rs:1: fn two() {}\n"
    );
    assert_eq!(
        search(r#"{"pattern":"^T.o","regex":true,"match_case":"true"}"#),
        "b.txt:3: Two two\n"
    );
    assert_eq!(
        search(r#"{"pattern":"two","path":"src"}"#),
        "src/deep/a.rs:1: fn two() {}\n"
    );
    assert_eq!(search(r#"{"pattern":"T.o"}"#), "[nothing found]\n");

    // Text that is not saved yet counts.
    place.open.push(("b.txt", "new two"));
    assert_eq!(
        place.good("read_file", r#"{"path":"b.txt"}"#),
        "1: new two\n"
    );
    assert_eq!(
        place.good("search_files", r#"{"pattern":"TWO"}"#),
        "b.txt:1: new two\nsrc/deep/a.rs:1: fn two() {}\n"
    );
}

#[test]
fn a_call_that_makes_no_sense_is_explained() {
    let place = Place::new(&[
        ("a", b"one\n"),
        ("zero", b"a\0b"),
        ("latin", b"caf\xe9\n"),
        ("folder/b", b""),
    ]);
    for (name, arguments, expected) in [
        (
            "grep",
            "{}",
            "no tool named grep; available: list_files, read_file, search_files, edit_file, \
             create_file, replace_file, \
             delete_file, move_file, append_file_contents",
        ),
        ("read_file", "[1]", "the arguments must be a JSON object"),
        (
            "read_file",
            "{\"path",
            "the arguments must be a JSON object",
        ),
        ("read_file", "", "path is missing"),
        ("read_file", r#"{"path":1}"#, "path must be text, not 1"),
        (
            "read_file",
            r#"{"path":"a","line":1}"#,
            "read_file has no argument line. It has: first_character, first_line, line_count, path",
        ),
        (
            "read_file",
            r#"{"path":"a","first_line":"abc"}"#,
            "first_line must be a whole number of at least 1, not \"abc\"",
        ),
        (
            "read_file",
            r#"{"path":"a","first_line":true}"#,
            "first_line must be a whole number of at least 1, not true",
        ),
        (
            "read_file",
            r#"{"path":"a","line_count":0}"#,
            "line_count must be a whole number of at least 1, not 0",
        ),
        (
            "read_file",
            r#"{"path":"a","first_line":2}"#,
            "a has only 1 lines",
        ),
        ("read_file", r#"{"path":"zero"}"#, "zero is a binary file"),
        (
            "read_file",
            r#"{"path":"folder"}"#,
            "folder is a folder: use list_files",
        ),
        ("list_files", r#"{"path":"a"}"#, "a is a file, not a folder"),
        (
            "search_files",
            r#"{"pattern":"x","regex":1}"#,
            "regex must be true or false, not 1",
        ),
        (
            "search_files",
            r#"{"pattern":"(","regex":true}"#,
            "unclosed group",
        ),
    ] {
        let expected = format!("error: {expected}");
        assert_eq!(place.bad(name, arguments), expected, "{name} {arguments}");
    }
    let latin = place.good("read_file", r#"{"path":"latin"}"#);
    assert_eq!(
        latin,
        "1: caf\u{fffd}\n[not valid UTF-8: some characters are replaced]"
    );
}

#[test]
fn nothing_private_is_reached() {
    let mut place = Place::new(&[
        (".gitignore", b"/.env\ntarget/\n"),
        (".env", b"secret"),
        ("target/out", b"secret"),
        ("sub/.gitignore", b"local\n"),
        ("sub/local", b"secret"),
        ("sub/seen", b"public"),
        (".git/config", b"secret"),
        ("private/deepseek.key", b"secret"),
        ("../outside", b"secret"),
    ]);
    symlink("../outside", place.path("link")).unwrap();
    symlink("..", place.path("up")).unwrap();
    symlink(".env", place.path("alias")).unwrap();
    symlink("sub/seen", place.path("fine")).unwrap();
    // Being open in a tab does not make a file less private, nor does being gone.
    place.open.push((".env", "secret"));
    place.open.push(("target/gone", "secret"));

    let listed = place.good("list_files", "{}");
    assert_eq!(
        listed,
        ".gitignore (14 B)\nsub/.gitignore (6 B)\nsub/seen (6 B)\n"
    );
    let found = place.good("search_files", r#"{"pattern":"secret"}"#);
    assert_eq!(found, "[nothing found]\n");
    // One rule for all three.
    for line in listed.lines() {
        let (file, _) = line.split_once(' ').unwrap();
        place.good("read_file", &format!(r#"{{"path":"{file}"}}"#));
    }
    assert_eq!(place.good("read_file", r#"{"path":"fine"}"#), "1: public\n");

    let outside = place.folder.path().join("outside");
    let outside = outside.to_str().unwrap();
    for path in [
        ".env",
        "./sub/../.env",
        "alias",
        "target/out",
        "sub/local",
        ".git/config",
        "private/deepseek.key",
        "../outside",
        outside,
        "link",
        "up/outside",
        "target/gone",
        "/etc/passwd",
    ] {
        // The same as for a file that does not exist.
        assert_eq!(
            place.bad("read_file", &format!(r#"{{"path":"{path}"}}"#)),
            format!("error: there is no file {path} in the workspace")
        );
    }
    for folder in ["target", ".git", "private", "..", "up", "/", "nowhere"] {
        let expected = format!("error: there are no files in {folder} in the workspace");
        let folder = format!(r#""path":"{folder}""#);
        assert_eq!(place.bad("list_files", &format!("{{{folder}}}")), expected);
        let search = format!(r#"{{"pattern":"secret",{folder}}}"#);
        assert_eq!(place.bad("search_files", &search), expected);
    }
    // Only the user gets the reason.
    let outcome = place.call("read_file", r#"{"path":"link"}"#);
    assert_eq!(outcome.why.as_deref(), Some("outside the workspace"));
}

#[test]
fn long_results_are_cut_and_say_how_to_go_on() {
    let long: String = (1..=5_000).map(|i| format!("line {i}\n")).collect();
    let wide = "é".repeat(50_000) + "\nnext\n";
    let mut place = Place::new(&[("long", long.as_bytes()), ("wide", wide.as_bytes())]);
    let first = place.good("read_file", r#"{"path":"long"}"#);
    assert!(first.chars().count() < LONGEST + 200);
    let (text, note) = first.trim_end().rsplit_once('\n').unwrap();
    let last = text.lines().count();
    assert_eq!(
        note,
        format!(
            "[lines 1-{last} of 5000. Call read_file again with first_line {} for more]",
            last + 1
        )
    );
    let second = format!(r#"{{"path":"long","first_line":{}}}"#, last + 1);
    let second = place.good("read_file", &second);
    assert!(second.starts_with(&format!("{0}: line {0}\n", last + 1)));
    let cut = place.good("read_file", r#"{"path":"wide"}"#);
    assert!(cut.starts_with("1: éé") && cut.chars().count() < LONGEST + 200);
    assert!(cut.ends_with(
        "\n[this line is cut off: characters 1-15997 of 50000. Call read_file again with \
         first_line 1 and first_character 15998 for more]\n\
         [lines 1-1 of 2. Call read_file again with first_line 2 for more]\n"
    ));

    let found = place.good("search_files", r#"{"pattern":"line"}"#);
    assert_eq!(found.lines().count(), 101);
    assert!(found.ends_with(
        "long:100: line 100\n\
         [the first 100 of 5000 lines. Use a longer pattern, or the path of a \
         folder or file]\n"
    ));

    for i in 0..FILES {
        let folder = place.path("many/deep");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(format!("{i}")), "").unwrap();
    }
    fs::create_dir(place.path("one")).unwrap();
    fs::write(place.path("one/x"), "").unwrap();
    assert_eq!(
        place.good("list_files", "{}"),
        "long (49 KB)\nmany/ (300 files)\none/ (1 file)\nwide (101 KB)\n\
         [303 files in all. Use the path of a folder to see what is in it]"
    );
    let many = place.good("list_files", r#"{"path":"many"}"#);
    assert_eq!(many.lines().count(), FILES);
    place.open.clear();
}

#[test]
fn all_of_a_very_long_line_can_be_read() {
    let text: String = (0..40_000).map(|i| ['a', 'é', '日'][i % 3]).collect();
    let place = Place::new(&[
        ("wide", format!("{text}\r\nnext\n").as_bytes()),
        ("fits", "x".repeat(LONGEST - 3).as_bytes()),
    ]);
    let read = |from: usize| {
        let arguments = json!({ "path": "wide", "first_line": 1, "first_character": from });
        place.good("read_file", &arguments.to_string())
    };
    let (mut whole, mut from) = (String::new(), 1);
    let rest = loop {
        let result = read(from);
        assert!(result.chars().count() < LONGEST + 300);
        let (line, rest) = result.split_once('\n').unwrap();
        whole += line.strip_prefix("1: ").unwrap();
        let Some((_, next)) = rest.split_once("first_character ") else {
            break rest.to_owned();
        };
        from = next.split(' ').next().unwrap().parse().unwrap();
    };
    assert!(whole == text);
    // The lines after it follow.
    assert_eq!(rest, "2: next\n");
    let place = |arguments| place.call("read_file", arguments);
    assert_eq!(
        place(r#"{"path":"wide","first_character":40001}"#).result,
        "error: wide has only 40000 characters in line 1"
    );
    // One that just fits is not cut off.
    assert!(!place(r#"{"path":"fits"}"#).result.contains('['));
}

#[test]
fn a_search_says_what_it_left_out() {
    let mut pdf = b"%PDF-1.1\n".to_vec();
    pdf.resize(10_000, b'x');
    let place = Place::new(&[
        (".gitignore", b"hidden*\n"),
        ("docs/a", b"one\ntwo\n"),
        ("docs/b.pdf", &pdf),
        ("docs/latin", b"one \xe9\n"),
        ("hidden.pdf", &pdf),
        ("zero", b"one\0"),
    ]);
    let search = |arguments| place.good("search_files", arguments);
    assert_eq!(
        search(r#"{"pattern":"two"}"#),
        "docs/a:2: two\n[not searched completely: docs/latin]\n\
         [not searched, as binary: docs/b.pdf, zero]\n"
    );
    // A single file.
    assert_eq!(
        search(r#"{"pattern":"one","path":"docs/a"}"#),
        "docs/a:1: one\n"
    );
    assert_eq!(
        search(r#"{"pattern":"one","path":"docs/b.pdf"}"#),
        "[nothing found]\n[not searched, as binary: docs/b.pdf]\n"
    );
    // A model that forgets to say that it is a regular expression.
    let again = "[nothing has this pattern literally, so it was taken as a regular expression]\n";
    assert_eq!(
        search(r#"{"pattern":"ONE|two","path":"docs/a"}"#),
        format!("docs/a:1: one\ndocs/a:2: two\n{again}")
    );
    assert_eq!(
        search(r#"{"pattern":"six|ten","path":"docs/a"}"#),
        format!("[nothing found]\n{again}")
    );
    // It said that it is none, it cannot be one, or it is code or a table.
    for arguments in [
        r#"{"pattern":"one|two","regex":false,"path":"docs/a"}"#,
        r#"{"pattern":"one|(two","path":"docs/a"}"#,
        r#"{"pattern":"one || two","path":"docs/a"}"#,
        r#"{"pattern":"| one | two |","path":"docs/a"}"#,
    ] {
        let literal = search(arguments);
        let expected = "[nothing found]\n[the pattern was taken literally";
        assert!(literal.starts_with(expected), "{arguments}: {literal}");
    }
    let regex = search(r#"{"pattern":"one|two","regex":true,"path":"docs/a"}"#);
    assert_eq!(regex, "docs/a:1: one\ndocs/a:2: two\n");
    assert_eq!(
        search(r#"{"pattern":"six|ten","regex":true,"path":"docs/a"}"#),
        "[nothing found]\n"
    );
    assert_eq!(
        place.good("list_files", r#"{"path":"docs"}"#),
        "docs/a (8 B)\ndocs/b.pdf (10 KB, binary)\ndocs/latin (6 B)\n"
    );

    for i in 0..NAMED {
        fs::write(place.path(&format!("zero{i}")), b"\0").unwrap();
    }
    let many = place.good("search_files", r#"{"pattern":"two"}"#);
    assert!(many.ends_with("zero7 and 2 more]\n"), "{many}");
}

#[test]
fn a_search_says_which_lines_have_more_matches() {
    let far = format!("{}one", "x".repeat(400));
    let mut files = vec![
        ("near", "one one\n".to_owned()),
        ("wide", format!("a\none one{far}{far}\none\n")),
        ("wide2", format!("one{far}")),
        ("whole", "z".repeat(400)),
    ];
    let search = |files: &[(&str, String)], arguments| {
        let files: Vec<_> = files.iter().map(|(n, t)| (*n, t.as_bytes())).collect();
        Place::new(&files).good("search_files", arguments)
    };
    // What the line shows is not counted.
    let found = search(&files, r#"{"pattern":"one"}"#);
    let (lines, note) = found.split_once("[long").unwrap();
    assert_eq!(lines.lines().count(), 4);
    assert_eq!(
        note,
        " lines are shown only in part. Call read_file with first_line to see all of one. Not \
         shown are more matches in wide:2 (2 more), wide2:1 (1 more)]\n"
    );
    // One match that is longer than what is shown is no other one.
    let found = search(&files, r#"{"pattern":"z+","regex":true}"#);
    assert!(
        found.ends_with("first_line to see all of one]\n"),
        "{found}"
    );
    // A line that is shown whole needs no note.
    let found = search(&files[..1], r#"{"pattern":"one"}"#);
    assert_eq!(found, "near:1: one one\n");

    let names: Vec<_> = (0..NAMED + 2).map(|i| format!("wide{i:02}")).collect();
    files = names.iter().map(|n| (&**n, format!("one{far}"))).collect();
    let found = search(&files, r#"{"pattern":"one"}"#);
    assert!(found.contains("wide09:1 (1 more) and 2 more]"), "{found}");
}

#[test]
fn calls_have_short_labels() {
    let label = |name: &str, arguments: &str| {
        label(&Call {
            id: String::new(),
            name: name.into(),
            arguments: arguments.into(),
        })
    };
    assert_eq!(label("list_files", ""), "list_files");
    assert_eq!(
        label("search_files", r#"{"pattern":"a b","path":"src"}"#),
        "search_files \"a b\" src"
    );
    let read = |rest: &str| label("read_file", &format!(r#"{{"path":"a"{rest}}}"#));
    assert_eq!(read(""), "read_file a");
    assert_eq!(read(r#","first_line":5"#), "read_file a, from line 5");
    assert_eq!(read(r#","line_count":5"#), "read_file a, lines 1-5");
    assert_eq!(
        read(r#","first_line":"5","line_count":2"#),
        "read_file a, lines 5-6"
    );
    assert_eq!(
        read(r#","first_line":5,"first_character":9"#),
        "read_file a, from line 5, from character 9"
    );
    assert_eq!(label(&"é".repeat(99), "{bad").chars().count(), 61);
}

#[test]
fn the_model_is_told_the_real_limits() {
    let tools = Allowed::workspace(true).tools();
    let told = |name| {
        let tool = tools.iter().find(|tool| tool.name == name).unwrap();
        tool.description.clone()
    };
    assert!(told("read_file").contains(&format!("most {LONGEST} characters")));
    assert!(told(SEARCH).contains(&format!("most {LINES} lines")));
    // What is written can be longer, and several calls in a reply are one step.
    for (name, argument) in [(EDIT, "new_text"), (CREATE, "text"), (REPLACE, "text")] {
        let tool = tools.iter().find(|tool| tool.name == name).unwrap();
        let what = tool.parameters["properties"][argument]["description"].as_str();
        assert!(
            what.unwrap()
                .contains(&format!("at most {WRITTEN} characters"))
        );
    }
    assert!(told(EDIT).contains("in one reply: each builds on the one before"));
    let limit = |most, warn| Limit { most, warn };
    let five = limit(Some(5), None);
    assert!(five.may_go_on(4) && !five.may_go_on(5));
    assert!(limit(None, Some(5)).may_go_on(usize::MAX));
    // The model is told when these are left.
    let told = |limit: Limit| {
        (1..=9)
            .filter_map(|steps| limit.left(steps))
            .collect::<Vec<_>>()
    };
    assert_eq!(told(limit(Some(8), Some(3))), [3, 2, 1]);
    // Too many: after the first step.
    assert_eq!(told(limit(Some(3), Some(5))), [2, 1]);
    for never in [(Some(1), Some(5)), (Some(5), None), (None, Some(5))] {
        assert!(told(limit(never.0, never.1)).is_empty());
    }
}

#[test]
fn results_must_leave_room_in_the_context() {
    let outcome = Outcome {
        label: String::new(),
        result: "é".repeat(3_000),
        failed: false,
        why: None,
        tells: false,
        change: None,
        asks: None,
        harmless: false,
        by: None,
        verdict: None,
    };
    let used = |read| Usage { read, written: 100 };
    let outcomes = [outcome.clone(), outcome];
    assert!(fits(Some(10_000), used(5_900), &outcomes));
    assert!(!fits(Some(10_000), used(5_901), &outcomes));
    assert!(fits(None, used(1_000_000), &outcomes));
}

pub(crate) fn edit(path: &str, old: &str, new: &str) -> String {
    json!({ "path": path, "old_text": old, "new_text": new }).to_string()
}

#[test]
fn a_change_is_worked_out_but_not_made() {
    let text = "one\ntwo\n\tthree \nfour\nfive\nsix\n";
    // Old, new, the first line, what is shown, and all of it afterwards.
    let cases = [
        (
            "two",
            "2",
            2,
            "  one|- two|+ 2|  →three |  four",
            "one\n2\n\tthree \nfour\nfive\nsix\n",
        ),
        (
            "four\n",
            "",
            4,
            "  two|  →three |- four|  five|  six",
            "one\ntwo\n\tthree \nfive\nsix\n",
        ),
        (
            "four\n",
            "four\nnew\n",
            5,
            "  →three |  four|+ new|  five|  six",
            "one\ntwo\n\tthree \nfour\nnew\nfive\nsix\n",
        ),
        (
            "\tthree \n",
            "\tthree\n",
            3,
            "  one|  two|- →three·|+ →three|  four|  five",
            "one\ntwo\n\tthree\nfour\nfive\nsix\n",
        ),
        (
            "one",
            "0\none",
            1,
            "+ 0|  one|  two",
            "0\none\ntwo\n\tthree \nfour\nfive\nsix\n",
        ),
        (
            "six\n",
            "six\nseven\n",
            7,
            "  five|  six|+ seven",
            "one\ntwo\n\tthree \nfour\nfive\nsix\nseven\n",
        ),
        (
            "five\nsix",
            "5\nsix",
            5,
            "  →three |  four|- five|+ 5|  six",
            "one\ntwo\n\tthree \nfour\n5\nsix\n",
        ),
        (
            text,
            "x",
            1,
            "- one|- two|- →three·|- four|- five|- six|- |+ x",
            "x",
        ),
    ];
    for crlf in [false, true] {
        let ends = |text: &str| {
            if crlf {
                text.replace('\n', "\r\n")
            } else {
                text.to_owned()
            }
        };
        let place = Place::new(&[("a.txt", ends(text).as_bytes())]);
        for (old, new, line, shown, after) in &cases {
            let outcome = place.call("edit_file", &edit("a.txt", old, new));
            let change = outcome
                .change
                .as_ref()
                .unwrap_or_else(|| panic!("{outcome:?}"));
            assert_eq!(
                (change.line, change.name.as_str()),
                (*line, "a.txt"),
                "{old:?}"
            );
            let lines = change.shown.join("|").replace('\t', "→");
            assert_eq!(lines, *shown, "{old:?}");
            assert_eq!(change.text.to_string(), ends(after), "{old:?}");
            let place = format!("changed a.txt at line {line}, and saved it");
            assert!(outcome.result.starts_with(&place), "{outcome:?}");
            assert_eq!(outcome.label, format!("edit_file a.txt, line {line}"));
        }
        assert_eq!(fs::read_to_string(place.path("a.txt")).unwrap(), ends(text));
    }
    // Each line keeps its own end, and new ones get the usual one.
    let place = Place::new(&[("mixed", b"a\r\nb\nc\r\nd\xe6\x97\xa5")]);
    let after = |old, new| {
        let outcome = place.call("edit_file", &edit("mixed", old, new));
        outcome.change.unwrap().text.to_string()
    };
    assert_eq!(
        after("a\nb\nc", "a\nb\nx\ny\nc"),
        "a\r\nb\nx\r\ny\r\nc\r\nd日"
    );
    assert_eq!(after("b\r\nc", "b\nC"), "a\r\nb\nC\r\nd日");
    assert_eq!(after("日", "日\n"), "a\r\nb\nc\r\nd日\r\n");
}

#[test]
fn a_change_that_does_not_fit_is_explained() {
    let many = "x\n".repeat(12);
    let place = Place::new(&[("a.txt", b"aaa\nb\nb\n"), ("many", many.as_bytes())]);
    for (path, old, new, wanted) in [
        ("a.txt", "zz", "y", "old_text is not in a.txt. Read"),
        ("a.txt", "1: aaa", "y", "without the line numbers"),
        ("a.txt", "b ", "y", "old_text is not in a.txt"),
        ("a.txt", "b", "y", "in a.txt 2 times, at line 2, 3. Add"),
        ("a.txt", "aa", "y", "in a.txt 2 times, at line 1. Add"),
        (
            "many",
            "x",
            "y",
            "12 times, at line 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, ...",
        ),
        ("a.txt", "aaa\n", "aaa\r\n", "are the same"),
        ("a.txt", "", "y", "old_text is missing"),
        ("b.txt", "a", "y", "there is no file b.txt"),
        (".", "a", "y", ". is a folder"),
    ] {
        let error = place.bad("edit_file", &edit(path, old, new));
        assert!(
            error.starts_with("error: ") && error.contains(wanted),
            "{error}"
        );
    }
    place.good("edit_file", &edit("a.txt", "aaa", &"x".repeat(WRITTEN)));
    let long = "x".repeat(WRITTEN + 1);
    let error = place.bad("edit_file", &edit("a.txt", "aaa", &long));
    assert_eq!(
        error,
        "error: new_text is longer than 64000 characters. Make several smaller changes in the \
         same reply"
    );
    let error = place.bad("edit_file", r#"{"path":"a.txt","old_text":"aaa"}"#);
    assert_eq!(error, "error: new_text is missing");
}

#[test]
fn changes_of_a_step_belong_together() {
    let mut place = Place::new(&[("a", b"one\n"), ("b", b"one\n")]);
    place.open = vec![("b", "tab\n")];
    let two = [
        edit("a", "one", "two"),
        edit("a", "two", "three"),
        edit("b", "tab", "x"),
    ];
    let read = r#"{"path":"a"}"#;
    let step = place.step(&[
        ("edit_file", &two[0]),
        ("read_file", read),
        ("edit_file", &two[1]),
        ("edit_file", &two[2]),
    ]);
    let text = |i: usize| step[i].change.as_ref().unwrap().text.to_string();
    assert_eq!([text(0), text(2), text(3)], ["two\n", "three\n", "x\n"]);
    // Reading is about what there is now.
    assert_eq!(step[1].result, "1: one\n");
    let wrong = edit("b", "one", "x");
    let step = place.step(&[
        ("edit_file", &two[0]),
        ("read_file", read),
        ("edit_file", &wrong),
    ]);
    assert!(
        step[0]
            .result
            .contains("another change in this step failed")
    );
    assert!(step[0].change.is_none() && step[0].failed && !step[1].failed);
    assert!(step[2].result.contains("not in b"));
}

#[test]
fn what_is_private_or_read_only_is_not_changed() {
    use std::os::unix::fs::PermissionsExt;
    let place = Place::new(&[
        (".gitignore", b"secret\n"),
        ("sub/.gitignore", b"secret\n"),
        ("secret", b"secret\n"),
        (".git/config", b"secret\n"),
        ("private/key", b"secret\n"),
        ("fixed", b"secret\n"),
        ("bytes", b"secret\xff\n"),
        ("binary", b"secret\0\n"),
        ("../outside", b"secret\n"),
    ]);
    symlink(place.path(".gitignore"), place.path("rules")).unwrap();
    symlink(place.path("../outside"), place.path("out")).unwrap();
    fs::set_permissions(place.path("fixed"), fs::Permissions::from_mode(0o444)).unwrap();
    let run = |path| place.call("edit_file", &edit(path, "secret", "x"));
    for path in ["secret", ".git/config", "private/key", "../outside", "out"] {
        let outcome = run(path);
        assert_eq!(
            outcome.result,
            format!("error: there is no file {path} in the workspace")
        );
        assert!(outcome.why.is_some());
    }
    for path in [".gitignore", "sub/.gitignore", "rules", "bytes"] {
        assert_eq!(run(path).result, format!("error: {path} cannot be changed"));
    }
    assert!(run("binary").result.contains("is a binary file"));
    // Everything is writable for root.
    if !rustix::process::geteuid().is_root() {
        assert_eq!(run("fixed").why.unwrap(), "it is read-only");
    }
}

#[test]
fn edits_are_only_offered_if_they_are_allowed() {
    let names = |edits| {
        Allowed::workspace(edits)
            .tools()
            .iter()
            .map(|tool| tool.name.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(false), ["list_files", "read_file", "search_files"]);
    assert_eq!(
        names(true)[3..],
        [
            "edit_file",
            "create_file",
            "replace_file",
            "delete_file",
            "move_file",
            "append_file_contents"
        ]
    );
    let place = Place::new(&[("a", b"a")]);
    let workspace = Workspace::new(&place.path(""), &[], HashMap::new()).unwrap();
    let call = Call {
        id: String::new(),
        name: "edit_file".into(),
        arguments: edit("a", "a", "b"),
    };
    let outcome = workspace.run(&[call], &AtomicBool::new(false)).remove(0);
    assert!(outcome.result.contains("no tool named edit_file"));
}

pub(crate) fn call(name: &str, arguments: &str) -> Call {
    Call {
        id: "x".into(),
        name: name.into(),
        arguments: arguments.into(),
    }
}

pub(crate) fn names(allowed: &Allowed) -> Vec<String> {
    allowed
        .tools()
        .iter()
        .map(|tool| tool.name.to_string())
        .collect()
}

/// Without a workspace and tool servers.
pub(crate) fn outcomes(allowed: &mut Allowed, calls: &[Call]) -> Vec<Outcome> {
    let never = AtomicBool::new(false);
    run(None, &Servers::default(), allowed, calls, &never)
}

fn step(allowed: &mut Allowed, calls: &[Call]) -> Vec<String> {
    let outcomes = outcomes(allowed, calls);
    outcomes.into_iter().map(|o| o.result).collect()
}

const DAY: &str = r#"{"date":"2026-12-30"}"#;
const TIME: &str = r#"{"name":"time"}"#;

#[test]
fn a_box_on_offer_is_opened_by_the_model() {
    let mut allowed = Allowed::workspace(false);
    allowed.set(Toolbox::Time, State::Offer);
    let before = allowed.tools();
    let opener = before.last().unwrap();
    assert_eq!(before.len(), 4);
    assert_eq!(opener.name, "open_toolbox");
    let line = "\n- time: The current date and time, and sums with dates";
    assert!(opener.description.ends_with(line));
    assert_eq!(
        opener.parameters["properties"]["name"]["enum"],
        json!(["time"])
    );

    // The calls after it in the same step can use what it opened.
    let day = || call("get_day_of_week", DAY);
    let calls = [day(), call("open_toolbox", TIME), day()];
    let opened = "Opened time. New tools: get_current_date, get_current_time, \
                  get_current_datetime, add_to_date, time_span, get_day_of_week";
    let first = "error: open the toolbox time first";
    assert_eq!(step(&mut allowed, &calls), [first, opened, "Wednesday"]);
    let after = names(&allowed);
    assert_eq!(after.len(), 9);
    assert!(!after.contains(&"open_toolbox".to_owned()));
    let again = step(&mut allowed, &[call("open_toolbox", TIME)]);
    assert!(again[0].starts_with("time is open already. Its tools: get_current_date"));
}

#[test]
fn a_box_that_is_off_is_not_given_away() {
    let mut allowed = Allowed::workspace(false);
    assert_eq!(names(&allowed), ["list_files", "read_file", "search_files"]);
    let results = step(
        &mut allowed,
        &[call("get_day_of_week", DAY), call("open_toolbox", TIME)],
    );
    let available = "available: list_files, read_file, search_files";
    assert_eq!(
        results[0],
        format!("error: no tool named get_day_of_week; {available}")
    );
    assert_eq!(
        results[1],
        format!("error: no tool named open_toolbox; {available}")
    );
    assert!(!Allowed::default().any());

    let mut allowed = Allowed::default();
    allowed.set(Toolbox::Time, State::Offer);
    let results = step(
        &mut allowed,
        &[
            call("open_toolbox", r#"{"name":"workspace"}"#),
            call("open_toolbox", "{}"),
        ],
    );
    assert_eq!(
        results,
        [
            "error: no toolbox named workspace; on offer: time",
            "error: name is missing"
        ]
    );
}

#[test]
fn an_opened_box_is_known_also_if_nothing_else_fits() {
    let mut allowed = Allowed::default();
    allowed.set(Toolbox::Time, State::Offer);
    let calls = [call("open_toolbox", TIME), call("get_day_of_week", DAY)];
    let outcomes = outcomes(&mut allowed, &calls);
    let outcomes = refuse_found(&calls, outcomes, FULL);
    assert!(outcomes[0].result.starts_with("Opened time."));
    assert_eq!(outcomes[1].result, format!("error: {FULL}"));
    assert_eq!(allowed.state(Toolbox::Time), State::Open);
}

#[test]
fn calls_about_time_have_labels() {
    let label = |name, arguments| label(&call(name, arguments));
    assert_eq!(label("open_toolbox", TIME), "open_toolbox time");
    assert_eq!(
        label(
            "time_span",
            r#"{"from":"2026-12-30","to":"2027-02-28","unit":"hours"}"#
        ),
        "time_span 2026-12-30 to 2027-02-28 hours"
    );
    assert_eq!(
        label(
            "add_to_date",
            r#"{"date":"2026-12-30","months":1,"days":"-2"}"#
        ),
        "add_to_date 2026-12-30 +1 months -2 days"
    );
}

#[test]
fn errors_about_what_is_in_a_file_are_known() {
    let place = Place::new(&[("a", b"one\n"), ("binary", b"\0"), (".gitignore", b"")]);
    let read = |arguments| place.call("read_file", arguments);
    let edit = |path, old| place.call("edit_file", &edit(path, old, "x"));
    for outcome in [
        read(r#"{"path":"a","first_line":9}"#),
        read(r#"{"path":"binary"}"#),
        edit("a", "two"),
        edit("binary", "two"),
    ] {
        assert!(outcome.failed && outcome.tells, "{outcome:?}");
    }
    for outcome in [
        read(r#"{"path":"b"}"#),
        read(r#"{"path":"a","first_line":"x"}"#),
        edit("a", ""),
        edit("b", "one"),
    ] {
        assert!(outcome.failed && !outcome.tells, "{outcome:?}");
    }
}

#[test]
fn changes_to_one_file_are_one_replacement() {
    let place = Place::new(&[("a", "日one two three\r\nfour\r\n".as_bytes())]);
    let made = |edits: &[(&str, &str)]| {
        let calls: Vec<_> = edits.iter().map(|(old, new)| edit("a", old, new)).collect();
        let calls: Vec<_> = calls
            .iter()
            .map(|call| ("edit_file", call.as_str()))
            .collect();
        let changes = place.step(&calls).into_iter().map(|o| o.change.unwrap());
        let changes: Vec<_> = changes.collect();
        let text = changes.last().unwrap().text.to_string();
        let all = together(&changes.iter().collect::<Vec<_>>());
        if let Some(edits) = &all {
            let mut buffer = yoke_core::Buffer::new(Rope::from_str("日one two three\r\nfour\r\n"));
            buffer.replace(edits.clone());
            assert_eq!(buffer.rope().to_string(), text);
        }
        (text, all.map(|edits| edits.len()))
    };
    // Before, after and right beside each other.
    let (text, number) = made(&[
        ("two", "2222"),
        ("one", "x"),
        ("four\n", "a\nb\n"),
        (" three", ""),
    ]);
    assert_eq!((text.as_str(), number), ("日x 2222\r\na\r\nb\r\n", Some(4)));
    let (text, number) = made(&[("one", ""), ("日 two", "日2"), ("three", "3")]);
    assert_eq!((text.as_str(), number), ("日2 3\r\nfour\r\n", Some(3)));
    // One in the text of another.
    let (text, number) = made(&[("two", "a b c"), ("a b", "x")]);
    assert_eq!(
        (text.as_str(), number),
        ("日one x c three\r\nfour\r\n", None)
    );
}

#[test]
fn a_file_with_unsaved_text_from_earlier_is_not_changed() {
    let place = Place::new(&[("unsaved", b"a\n")]);
    let outcome = place.call("edit_file", &edit("unsaved", "a", "b"));
    assert_eq!(outcome.result, "error: unsaved cannot be changed");
    assert!(outcome.why.unwrap().contains("open it first"));
}

#[test]
fn nothing_that_a_model_or_user_reads_says_project() {
    let mut texts: Vec<String> = boxes::every()
        .iter()
        .map(|tool| format!("{} {} {}", tool.name, tool.description, tool.parameters))
        .collect();
    texts.extend(
        crate::command::COMMANDS
            .iter()
            .map(|c| format!("{} {}", c.name, c.title)),
    );
    texts.push(crate::llm::TEMPLATE.into());
    for text in texts {
        assert!(!text.to_lowercase().contains("project"), "{text}");
    }
}

pub(crate) fn whole(path: &str, text: &str) -> String {
    json!({ "path": path, "text": text }).to_string()
}

const EXISTS: &str = "exists already. Use edit_file or replace_file to change it";

#[test]
fn a_new_file_is_worked_out_but_not_made() {
    let place = Place::new(&[("src/a.rs", b"a\n")]);
    let outcome = place.call(
        "create_file",
        &whole("src/new/deep/b.rs", "one\r\n\ttwo \n"),
    );
    assert_eq!(outcome.result, "created src/new/deep/b.rs");
    assert_eq!(outcome.label, "create_file src/new/deep/b.rs, 2 lines");
    let change = outcome.change.unwrap();
    assert_eq!(change.shown, ["+ one", "+ →two·"]);
    assert_eq!(change.text.to_string(), "one\n\ttwo \n");
    assert_eq!(change.folder.as_deref(), Some("src/new/"));
    assert_eq!((change.kind, change.seen), (Kind::Create, Seen::New));
    assert!(!place.path("src/new").exists());

    let change = place.call("create_file", &whole("src/./empty", ""));
    let change = change.change.unwrap();
    assert_eq!(
        (change.shown, change.folder),
        (vec!["(empty)".into()], None)
    );
    assert_eq!(change.name, "src/empty");

    let long = "é".repeat(WRITTEN);
    place.good("create_file", &whole("long", &long));
    for (arguments, expected) in [
        (
            whole("long", &(long + "x")),
            "text is longer than 64000 characters. Give the beginning, and add the rest with \
             edit_file in the same reply",
        ),
        (r#"{"path":"a"}"#.into(), "text is missing"),
        (r#"{"text":"a"}"#.into(), "path is missing"),
        (whole("src/a.rs", "x"), &format!("src/a.rs {EXISTS}")),
    ] {
        assert_eq!(
            place.bad("create_file", &arguments),
            format!("error: {expected}")
        );
    }
}

#[test]
fn a_file_is_not_created_where_it_could_not_be_seen() {
    use std::os::unix::fs::PermissionsExt;
    let mut place = Place::new(&[
        (".gitignore", b"*.env\ntarget/\n"),
        ("there.env", b"secret"),
        ("target/out", b"secret"),
        ("private/key", b"secret"),
        ("folder/a", b"a"),
        ("unsaved", b"a"),
        ("fixed/a", b"a"),
        ("../outside/a", b"a"),
    ]);
    symlink("../outside", place.path("out")).unwrap();
    symlink("nowhere", place.path("dangling")).unwrap();
    fs::set_permissions(place.path("fixed"), fs::Permissions::from_mode(0o555)).unwrap();
    place.open = vec![("tab.env", "secret")];
    let long = "x".repeat(300);
    let mut wrong = vec![
        // Nothing tells the model whether there is a file.
        "there.env",
        "new.env",
        "sub/new.env",
        "target/out",
        "target/new",
        "tab.env",
        ".git/config",
        ".git/new",
        "sub/.git/config",
        "private/key",
        "private/new",
        "sub/.gitignore",
        "../new",
        "../outside/a",
        "/etc/new",
        "out/new",
        "new/../b",
        "dangling",
        "dangling/a",
        "folder",
        "folder/",
        "new/",
        "folder/a/b",
        "a\nb",
        &long,
    ];
    // Everything is writable for root.
    if !rustix::process::geteuid().is_root() {
        wrong.extend(["fixed/new", "fixed/new/deep"]);
    }
    for path in wrong {
        let outcome = place.call("create_file", &whole(path, "x"));
        assert_eq!(outcome.result, format!("error: {path} cannot be created"));
        assert!(outcome.why.is_some() && outcome.tells, "{path}");
    }
    let error = place.bad("create_file", &whole(".gitignore", "x"));
    assert_eq!(error, format!("error: .gitignore {EXISTS}"));
    // The rules that hold without a repository.
    fs::remove_dir_all(place.path(".git")).unwrap();
    place.good("create_file", &whole("new.env", "x"));
    place.bad("create_file", &whole(".git/config", "x"));
}

#[test]
fn a_file_that_is_only_in_a_tab_is_seen_like_any_other() {
    let mut place = Place::new(&[("a.txt", b"one\n"), (".gitignore", b"hidden\n")]);
    place.open = vec![
        ("new/b.txt", "one two\n"),
        ("hidden", "one\n"),
        ("c", "one\n"),
    ];
    let listed = place.good("list_files", "{}");
    assert_eq!(
        listed,
        ".gitignore (7 B)\na.txt (4 B)\nc (4 B)\nnew/b.txt (8 B)\n"
    );
    assert_eq!(
        place.good("list_files", r#"{"path":"new"}"#),
        "new/b.txt (8 B)\n"
    );
    assert_eq!(
        place.good("read_file", r#"{"path":"new/b.txt"}"#),
        "1: one two\n"
    );
    assert_eq!(
        place.good("search_files", r#"{"pattern":"one"}"#),
        "a.txt:1: one\nc:1: one\nnew/b.txt:1: one two\n"
    );
    let search = place.good("search_files", r#"{"pattern":"one","path":"new"}"#);
    assert_eq!(search, "new/b.txt:1: one two\n");
    place.good("edit_file", &edit("new/b.txt", "two", "three"));
    let error = place.bad("create_file", &whole("new/b.txt", "x"));
    assert_eq!(error, format!("error: new/b.txt {EXISTS}"));
    // The same as if it was not there.
    for name in ["read_file", "edit_file"] {
        let arguments = match name {
            "read_file" => r#"{"path":"hidden"}"#.to_owned(),
            _ => edit("hidden", "one", "x"),
        };
        let error = place.bad(name, &arguments);
        assert_eq!(error, "error: there is no file hidden in the workspace");
    }
    // After closing it.
    place.open.clear();
    let error = place.bad("read_file", r#"{"path":"new/b.txt"}"#);
    assert_eq!(error, "error: there is no file new/b.txt in the workspace");
}

#[test]
fn a_new_file_and_changes_to_it_are_one_step() {
    let place = Place::new(&[("a", b"one\n")]);
    let create = whole("b", "one\n");
    let change = edit("b", "one", "one\ntwo");
    let step = place.step(&[
        ("create_file", &create),
        ("read_file", r#"{"path":"b"}"#),
        ("edit_file", &change),
        ("replace_file", &whole("./b", "three\n")),
    ]);
    // Only the changes build on each other.
    assert_eq!(step[1].result, "error: there is no file b in the workspace");
    assert_eq!(
        step[3].result,
        "error: read all of ./b first, as it is now. Several calls count together"
    );
    assert!([0, 2].iter().all(|i| step[*i].change.is_none()));

    let step = place.step(&[("create_file", &create), ("edit_file", &change)]);
    let last = step[1].change.as_ref().unwrap();
    assert_eq!(
        (last.seen, last.text.to_string()),
        (Seen::New, "one\ntwo\n".into())
    );

    // The model knows what it has just written.
    let whole = whole("b", "three\n");
    let step = place.step(&[("create_file", &create), ("replace_file", &whole)]);
    let last = step[1].change.as_ref().unwrap();
    assert_eq!(
        (last.seen, last.text.to_string()),
        (Seen::New, "three\n".into())
    );

    let step = place.step(&[("create_file", &create), ("create_file", &create)]);
    assert!(step[0].result.ends_with(NOT_MADE));
    assert_eq!(step[1].result, format!("error: b {EXISTS}"));
    let step = place.step(&[
        ("create_file", &create),
        ("edit_file", &edit("a", "x", "y")),
    ]);
    assert!(step[0].result.ends_with(NOT_MADE) && step[0].change.is_none());
}

impl Place {
    /// Replaces a file after these calls, whose results the model got.
    fn replace_after(&self, before: &[(&str, &str)], path: &str, text: &str) -> Outcome {
        let calls = [("replace_file", &*whole(path, text))];
        self.step_after(before, &calls, &[]).remove(0)
    }

    /// Runs a step after these calls. Some files are held by their tabs.
    fn step_after(
        &self,
        before: &[(&str, &str)],
        calls: &[(&str, &str)],
        held: &[&str],
    ) -> Vec<Outcome> {
        let mut messages = vec![Message::User("go".into())];
        for (name, arguments) in before {
            let call = call(name, arguments);
            let outcome = self.call(name, arguments);
            messages.push(Message::Model {
                text: String::new(),
                thinking: String::new(),
                calls: vec![call.clone()],
            });
            messages.push(outcome.message(&call, None));
        }
        let workspace = Workspace::new(&self.path(""), &[], HashMap::new()).unwrap();
        let workspace = workspace.with_known(Known::of(&messages));
        let calls: Vec<_> = calls.iter().map(|(name, all)| call(name, all)).collect();
        let held = held
            .iter()
            .map(|name| self.path(name).canonicalize().unwrap());
        workspace
            .with_edits(vec![
                self.path("unsaved").canonicalize().unwrap_or_default(),
            ])
            .with_held(held.collect())
            .run(&calls, &AtomicBool::new(false))
    }
}

#[test]
fn only_a_file_that_was_read_in_full_is_replaced() {
    let text: String = (1..=2000).map(|i| format!("this is line {i}\n")).collect();
    let place = Place::new(&[
        ("a.txt", b"one\r\ntwo \r\nthree"),
        ("empty", b""),
        ("long", text.as_bytes()),
        ("wide", "x".repeat(20_000).as_bytes()),
    ]);
    let read = |path: &str, first: usize, count: usize| {
        json!({ "path": path, "first_line": first, "line_count": count }).to_string()
    };
    let all = ("read_file", r#"{"path":"a.txt"}"#);
    let refused = |outcome: Outcome| {
        assert!(
            outcome.result.starts_with("error: read all of "),
            "{outcome:?}"
        );
        assert!(outcome.tells && outcome.change.is_none());
    };
    refused(place.replace_after(&[], "a.txt", "x"));
    refused(place.replace_after(&[("read_file", &read("a.txt", 1, 2))], "a.txt", "x"));
    refused(place.replace_after(&[("search_files", r#"{"pattern":"o"}"#)], "a.txt", "x"));
    let wide = place.replace_after(&[("read_file", r#"{"path":"wide"}"#)], "wide", "x");
    assert_eq!(
        wide.result,
        "error: wide has a line that is too long to read whole, so it cannot be replaced"
    );

    let outcome = place.replace_after(&[all], "./a.txt", "one\n2\nthree\n");
    assert_eq!(outcome.result, "replaced the text of a.txt, and saved it");
    assert_eq!(outcome.label, "replace_file ./a.txt, 3 lines");
    let change = outcome.change.unwrap();
    assert_eq!(change.text.to_string(), "one\r\n2\r\nthree\r\n");
    let shown = [
        "  one",
        "- two·",
        "+ 2",
        "  three",
        "[the last line has a line end now]",
    ];
    assert_eq!(
        (change.line, change.shown),
        (2, shown.map(str::to_owned).to_vec())
    );
    place.replace_after(&[all], "a.txt", "").change.unwrap();
    let same = place.replace_after(&[all], "a.txt", "one\r\ntwo \nthree");
    assert_eq!(same.result, "error: a.txt has this text already");
    let empty = place.replace_after(&[("read_file", r#"{"path":"empty"}"#)], "empty", "x");
    empty.change.unwrap();

    // In several calls, in any order.
    let parts = [read("long", 700, 2000), read("long", 1, 700)];
    let parts = parts.each_ref().map(|part| ("read_file", &**part));
    refused(place.replace_after(&parts, "long", "x"));
    let rest = read("long", 1350, 651);
    let rest = [parts[0], parts[1], ("read_file", &rest)];
    place.replace_after(&rest, "long", "x").change.unwrap();

    // The end of a line is not the line.
    fs::write(place.path("ends"), "one two\n").unwrap();
    let end = r#"{"path":"ends","first_character":5}"#;
    assert_eq!(place.good("read_file", end), "1: two\n");
    refused(place.replace_after(&[("read_file", end)], "ends", "x"));

    // Whether the model knows a text of a file from what came of a call.
    let knows = |call: &Call, outcome: &Outcome, name: &str, text: &str| {
        let model = Message::Model {
            text: String::new(),
            thinking: String::new(),
            calls: vec![call.clone()],
        };
        let known = Known::of(&[model, outcome.message(call, None)]);
        let root = place.path("").canonicalize().unwrap();
        known.has(&root, &root.join(name), &Rope::from_str(text))
    };
    // It is not what the model read.
    let known = |changed: &str| {
        let outcome = place.call(all.0, all.1);
        knows(&call(all.0, all.1), &outcome, "a.txt", changed)
    };
    assert!(known("one\ntwo \nthree\n"));
    for changed in [
        "one\ntwo \n",
        "one\ntwo \nthree\nfour",
        "one\ntwo\nthree",
        "",
    ] {
        assert!(!known(changed), "{changed:?}");
    }

    // What it wrote itself counts, but not what came of a change.
    let written = json!({ "path": "b", "text": "one\n" }).to_string();
    fs::write(place.path("c"), "one\n").unwrap();
    let place_with = |name: &str, result: &str| {
        let call = call(name, &written.replace("\"b\"", "\"c\""));
        let result = Outcome::again(&call, result.into(), false, None);
        knows(&call, &result, "c", "one\n")
    };
    assert!(place_with("create_file", "created c") && place_with("replace_file", "replaced c"));
    assert!(!place_with("create_file", "error: the user refused"));
}

#[test]
fn a_replacement_reaches_no_further_than_a_change() {
    let place = Place::new(&[
        (".gitignore", b"hidden\n"),
        ("hidden", b"secret\n"),
        ("bytes", b"a\xff\n"),
        ("private/key", b"secret\n"),
    ]);
    for path in ["hidden", "private/key", ".git/config", "../a", "nowhere"] {
        let error = place.bad("replace_file", &whole(path, "x"));
        assert_eq!(
            error,
            format!("error: there is no file {path} in the workspace")
        );
    }
    for path in [".gitignore", "bytes"] {
        let error = place.bad("replace_file", &whole(path, "x"));
        assert_eq!(error, format!("error: {path} cannot be changed"));
    }
}

#[test]
fn a_replacement_shows_every_line_that_goes_or_comes() {
    let old: Vec<String> = (1..=30).map(|i| format!("line {i}")).collect();
    let mut new = old.clone();
    new[2] = "new\t".into();
    new.remove(19);
    new.push("end ".into());
    let (old, new) = (old.join("\n") + "\n", new.join("\n") + "\n");
    let seen = Seen::Open { id: 1, version: 1 };
    let change = |old: &str, new: &str| {
        let rope = Rope::from_str(old);
        edit::replace_all((&rope, seen), ("/a".into(), "a"), new).unwrap()
    };
    let shown = change(&old, &new).shown.join("|");
    let expected = "  line 1|  line 2|- line 3|+ new→|  line 4|  line 5|[line 18]|  line 18|  line 19\
                    |- line 20|  line 21|  line 22|[line 29]|  line 29|  line 30|+ end·";
    assert_eq!(shown, expected);
    // Too much to compare is shown as replaced.
    let many = |word: &str| {
        (0..3_000)
            .map(|i| format!("{word}{i}\n"))
            .collect::<String>()
    };
    assert_eq!(change(&many("a"), &many("b")).shown.len(), 6_000);
}

fn gone(path: &str) -> String {
    json!({ "path": path }).to_string()
}

fn moved(from: &str, to: &str) -> String {
    json!({ "from": from, "to": to }).to_string()
}

#[test]
fn a_file_is_deleted_without_reading_it_if_it_could_be_replaced() {
    use std::os::unix::fs::PermissionsExt;
    let mut place = Place::new(&[
        (".gitignore", b"*.env\n"),
        ("a.txt", b"one\r\ntwo\r\n"),
        ("empty", b""),
        ("there.env", b"secret"),
        ("held", b"a\n"),
        ("unsaved", b"a\n"),
        ("binary", b"a\0b"),
        ("fixed/a", b"a\n"),
        (".Trash-1000/files/old", b"a\n"),
        ("wide", "x".repeat(20_000).as_bytes()),
    ]);
    symlink("a.txt", place.path("link")).unwrap();
    fs::set_permissions(place.path("fixed"), fs::Permissions::from_mode(0o555)).unwrap();
    let delete = |place: &Place, path: &str| {
        let step = [("delete_file", &*gone(path))];
        place.step_after(&[], &step, &["held"]).remove(0)
    };
    let outcome = delete(&place, "./a.txt");
    assert_eq!(outcome.result, "moved a.txt to the trash");
    assert_eq!(outcome.label, "delete_file ./a.txt, 2 lines");
    let change = outcome.change.unwrap();
    assert_eq!(
        (change.kind, change.shown),
        (Kind::Delete, vec!["- one".into(), "- two".into()])
    );
    assert_eq!(delete(&place, "empty").label, "delete_file empty (empty)");

    let mut wrong = vec![
        ("link", "it is a link"),
        (".gitignore", "it says which files are private"),
        ("held", "its tab has text that is not saved"),
        ("unsaved", "it has unsaved text from earlier: open it first"),
    ];
    // Everything is writable for root.
    if !is_writable(&place.path("fixed")) {
        wrong.push(("fixed/a", "its folder is read-only"));
    }
    for (path, why) in wrong {
        let outcome = delete(&place, path);
        assert_eq!(outcome.result, format!("error: {path} cannot be deleted"));
        assert_eq!(outcome.why.as_deref(), Some(why));
    }
    for (path, error) in [
        ("there.env", "there is no file there.env in the workspace"),
        (
            ".Trash-1000/files/old",
            "there is no file .Trash-1000/files/old in the workspace",
        ),
        ("../x", "there is no file ../x in the workspace"),
        (".", ". is a folder: use list_files"),
        ("binary", "binary is a binary file"),
    ] {
        assert_eq!(delete(&place, path).result, format!("error: {error}"));
    }
    assert!(!place.good("list_files", "{}").contains("Trash"));
    // Not even one that could not be read whole.
    assert!(!delete(&place, "wide").failed);
    // There is only a tab.
    place.open = vec![("tab", "text")];
    assert_eq!(
        place.call("delete_file", &gone("tab")).why.unwrap(),
        "it is not saved yet"
    );
    fs::set_permissions(place.path("fixed"), fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn a_file_is_only_moved_to_where_nothing_is() {
    let place = Place::new(&[
        (".gitignore", b"*.env\n"),
        ("a.txt", b"one\n"),
        ("binary", b"a\0b"),
        ("docs/b.txt", b"b\n"),
        ("held", b"a\n"),
        ("secret/x.env", b"a"),
        ("../outside/a", b"a"),
    ]);
    symlink("a.txt", place.path("link")).unwrap();
    symlink("../outside", place.path("out")).unwrap();
    let relocate = |from: &str, to: &str| {
        let step = [("move_file", &*moved(from, to))];
        place.step_after(&[], &step, &["held"]).remove(0)
    };
    let outcome = relocate("a.txt", "new/deep/c.txt");
    assert_eq!(outcome.result, "moved a.txt to new/deep/c.txt");
    assert_eq!(outcome.label, "move_file a.txt to new/deep/c.txt");
    assert_eq!(outcome.change.unwrap().folder.as_deref(), Some("new/"));
    assert!(!relocate("binary", "docs/binary").failed && !relocate("a.txt", "A.txt").failed);

    for (from, to, error) in [
        (
            "a.txt",
            "docs/b.txt",
            "docs/b.txt exists already, and nothing is replaced",
        ),
        (
            "a.txt",
            "docs",
            "docs is a folder. Give the whole new path, such as docs/a.txt",
        ),
        ("a.txt", "./docs/../a.txt", "from and to are the same path"),
        ("a.txt", "x.env", "a.txt cannot be moved to x.env"),
        // It is not said that there is something.
        (
            "a.txt",
            "secret/x.env",
            "a.txt cannot be moved to secret/x.env",
        ),
        ("a.txt", "secret", "a.txt cannot be moved to secret"),
        ("a.txt", "../c", "a.txt cannot be moved to ../c"),
        ("a.txt", "out/c", "a.txt cannot be moved to out/c"),
        ("a.txt", ".git/c", "a.txt cannot be moved to .git/c"),
        (
            "a.txt",
            "docs/.gitignore",
            "a.txt cannot be moved to docs/.gitignore",
        ),
        ("a.txt", "new/", "a.txt cannot be moved to new/"),
        ("a.txt", ".Trash/c", "a.txt cannot be moved to .Trash/c"),
        (
            "secret/x.env",
            "c",
            "there is no file secret/x.env in the workspace",
        ),
        (
            "../outside/a",
            "c",
            "there is no file ../outside/a in the workspace",
        ),
        ("docs", "c", "docs is a folder: use list_files"),
        ("link", "c", "link cannot be moved"),
        ("held", "c", "held cannot be moved"),
        (".gitignore", "c", ".gitignore cannot be moved"),
    ] {
        assert_eq!(
            relocate(from, to).result,
            format!("error: {error}"),
            "{from} {to}"
        );
    }
}

#[test]
fn a_file_that_goes_away_has_no_other_change_in_the_step() {
    let place = Place::new(&[("a", b"one\n"), ("b", b"one\n"), ("c", b"one\n")]);
    let read = ["a", "b", "c"].map(gone);
    let read = read.each_ref().map(|path| ("read_file", &**path));
    let run = |calls: &[(&str, &str)], held: &[&str]| {
        let outcomes = place.step_after(&read, calls, held);
        outcomes.into_iter().map(|o| o.result).collect::<Vec<_>>()
    };
    // Merging two files is one step.
    let new = whole("new", "one\none\n");
    let merge = [
        ("create_file", &*new),
        ("delete_file", &gone("a")),
        ("delete_file", &gone("b")),
    ];
    let done = [
        "created new",
        "moved a to the trash",
        "moved b to the trash",
    ];
    assert_eq!(run(&merge, &[]), done);

    let (change, create, delete) = (edit("a", "one", "two"), whole("a", "x"), gone("a"));
    let (away, here) = (moved("a", "d"), moved("b", "a"));
    let (edits, there) = (("edit_file", &*change), whole("d", "x"));
    let (delete, away) = (("delete_file", &*delete), ("move_file", &*away));
    for (first, second, path) in [
        (edits, delete, "a"),
        (delete, edits, "a"),
        (delete, delete, "a"),
        (delete, ("create_file", &*create), "a"),
        (delete, ("move_file", &*here), "a"),
        (delete, away, "a"),
        (away, edits, "a"),
        (edits, away, "a"),
        (away, ("create_file", &*there), "d"),
        (("create_file", &*there), away, "d"),
    ] {
        let error = format!(
            "error: {path} has another change in this reply. Do one of them in the next step"
        );
        let results = run(&[first, second], &[]);
        assert_eq!(results[1], error, "{first:?} {second:?}");
        assert_eq!(results[0], format!("error: {NOT_MADE}"));
    }

    // What is merged could be in a tab only, and nowhere on disk.
    let merge = [("delete_file", &*gone("b")), edits];
    let results = run(&merge, &["a"]);
    let error =
        "error: a has unsaved text of the user, so nothing can be deleted in the same reply";
    assert_eq!(results, [error.to_owned(), format!("error: {NOT_MADE}")]);
}

#[test]
fn a_file_is_added_to_the_end_of_another() {
    let place = Place::new(&[
        (".gitignore", b"*.env\n"),
        ("a", b"one\r\ntwo"),
        ("b", b"b1\nb2\nb3"),
        ("crlf", b"x\r\n"),
        ("empty", b""),
        ("latin", b"caf\xe9\n"),
        ("binary", b"a\0b"),
        ("x.env", b"secret"),
        ("docs/c", b"c\n"),
        ("unsaved", b"a\n"),
    ]);
    symlink("a", place.path("link")).unwrap();
    let add = |from: &str, to: &str| place.call("append_file_contents", &moved(from, to));
    let text = |outcome: &Outcome| outcome.change.as_ref().unwrap().text.to_string();

    // Nothing of it was read. It begins on a line of its own.
    let outcome = add("a", "b");
    assert_eq!(outcome.result, "changed b at line 4, and saved it");
    assert_eq!(outcome.label, "append_file_contents a to b, 2 lines");
    assert_eq!(text(&outcome), "b1\nb2\nb3\none\ntwo");
    let change = outcome.change.unwrap();
    assert_eq!(change.kind, Kind::Edit);
    assert_eq!(change.shown, ["  b2", "  b3", "+ one", "+ two"]);
    assert_eq!(text(&add("b", "crlf")), "x\r\nb1\r\nb2\r\nb3");
    assert_eq!(text(&add("a", "empty")), "one\r\ntwo");
    let new = add("a", "new/d");
    assert_eq!(
        (&*new.result, &*text(&new)),
        ("created new/d", "one\r\ntwo")
    );
    assert_eq!(new.change.unwrap().folder.as_deref(), Some("new/"));

    for (from, to, error) in [
        ("a", "a", "from and to are the same file"),
        ("a", "link", "from and to are the same file"),
        ("empty", "b", "empty is empty, so there is nothing to add"),
        (
            "latin",
            "b",
            "latin is not valid UTF-8, so it cannot be added to a file",
        ),
        ("binary", "b", "binary is a binary file"),
        ("a", "binary", "binary is a binary file"),
        ("a", "latin", "latin cannot be changed"),
        ("a", "unsaved", "unsaved cannot be changed"),
        ("a", ".gitignore", ".gitignore cannot be changed"),
        ("a", "x.env", "x.env cannot be created"),
        ("a", "../d", "../d cannot be created"),
        ("x.env", "b", "there is no file x.env in the workspace"),
        ("none", "b", "there is no file none in the workspace"),
        ("docs", "b", "docs is a folder: use list_files"),
        (
            "a",
            "docs",
            "docs is a folder. Give the whole new path, such as docs/a",
        ),
    ] {
        let result = add(from, to).result;
        assert_eq!(result, format!("error: {error}"), "{from} {to}");
    }
}

#[test]
fn files_are_merged_by_adding_and_deleting_them() {
    let place = Place::new(&[("a", b"a\n"), ("b", b"b\n"), ("c", b"c\n")]);
    let run = |calls: &[(&str, &str)], held: &[&str]| place.step_after(&[], calls, held);
    let results = |outcomes: Vec<Outcome>| -> Vec<String> {
        outcomes.into_iter().map(|o| o.result).collect()
    };
    let (a, b) = (moved("a", "new"), moved("b", "new"));
    let merge = [
        ("append_file_contents", &*a),
        ("delete_file", &*gone("a")),
        ("append_file_contents", &*b),
        ("delete_file", &*gone("b")),
    ];
    let outcomes = run(&merge, &[]);
    assert!(outcomes.iter().all(|o| !o.failed), "{outcomes:?}");
    let last = outcomes[2].change.as_ref().unwrap();
    assert_eq!(
        (last.text.to_string(), last.seen),
        ("a\nb\n".into(), Seen::New)
    );

    // Into one that is there, with an edit of what was added.
    let (a, b) = (moved("a", "c"), moved("b", "c"));
    let change = edit("c", "a\nb", "a and b");
    let calls = [
        ("append_file_contents", &*a),
        ("append_file_contents", &*b),
        ("edit_file", &*change),
    ];
    let outcomes = run(&calls, &[]);
    let texts = outcomes.iter().map(|o| o.change.as_ref().unwrap());
    let texts: Vec<_> = texts.map(|c| c.text.to_string()).collect();
    assert_eq!(texts, ["c\na\n", "c\na\nb\n", "c\na and b\n"]);

    // What another call changes or takes away is not added.
    let (change, away) = (edit("a", "a", "x"), gone("a"));
    let error = "error: a has another change in this reply. Do one of them in the next step";
    for first in [("edit_file", &*change), ("delete_file", &*away)] {
        let step = results(run(&[first, ("append_file_contents", &a)], &[]));
        assert_eq!(step, [format!("error: {NOT_MADE}"), error.into()]);
    }
    let error =
        "error: c has unsaved text of the user, so nothing can be deleted in the same reply";
    let step = [("append_file_contents", &*a), ("delete_file", &*away)];
    assert_eq!(
        results(run(&step, &["c"])),
        [format!("error: {NOT_MADE}"), error.into()]
    );
}

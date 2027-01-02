use super::*;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::process::Command;

struct Workspace(tempfile::TempDir);

impl Workspace {
    fn new(files: &[(&str, &[u8])]) -> Self {
        Self(yoke_test::folder(files))
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.path().canonicalize().unwrap().join(name)
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap()
    }
}

struct Found {
    files: Vec<FileMatches>,
    incomplete: Vec<(PathBuf, String)>,
    binary: Vec<PathBuf>,
}

fn search(
    workspace: &Workspace,
    query: &Query,
    template: Option<&str>,
    open: HashMap<PathBuf, OpenText>,
) -> Found {
    let events = Mutex::new(Vec::new());
    let folder = workspace.path("");
    Search {
        folder: &folder,
        query,
        template,
        open,
        cancel: &AtomicBool::new(false),
    }
    .run(|event| events.lock().unwrap().push(event));
    let mut found = Found {
        files: Vec::new(),
        incomplete: Vec::new(),
        binary: Vec::new(),
    };
    for event in events.into_inner().unwrap() {
        match event {
            SearchEvent::File(file) => found.files.push(file),
            SearchEvent::Finished {
                incomplete, binary, ..
            } => {
                found.incomplete = incomplete;
                found.binary = binary;
            }
        }
    }
    found.files.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

fn names(workspace: &Workspace, found: &Found) -> Vec<String> {
    let root = workspace.path("");
    let name = |f: &FileMatches| f.path.strip_prefix(&root).unwrap().display().to_string();
    found.files.iter().map(name).collect()
}

fn query(pattern: &str) -> Query {
    Query::new(pattern, true, true, false).unwrap()
}

#[test]
fn searches_what_git_would_track() {
    let workspace = Workspace::new(&[
        ("a.txt", b"needle"),
        (".hidden/b.txt", b"needle"),
        ("ignored.log", b"needle"),
        ("sub/.git", b"needle"),
        ("sub/c.txt", b"x\nneedle and needle"),
        ("binary", b"needle\0"),
        ("latin", b"needle \xe9"),
        (".gitignore", b"*.log\n"),
        (".ignore", b"*.txt\n"),
    ]);
    symlink("a.txt", workspace.path("link.txt")).unwrap();
    symlink(".", workspace.path("loop")).unwrap();
    let git = Command::new("git")
        .arg("init")
        .arg("-q")
        .arg(workspace.path(""))
        .status();
    if !git.is_ok_and(|status| status.success()) {
        return;
    }
    fs::write(workspace.path(".git/x"), "needle").unwrap();
    let found = search(&workspace, &query("needle"), None, HashMap::new());
    assert_eq!(
        names(&workspace, &found),
        [".hidden/b.txt", "a.txt", "latin", "sub/c.txt"]
    );
    assert_eq!(found.incomplete.len(), 1);
    assert!(found.incomplete[0].0.ends_with("latin"));
    assert_eq!(found.binary, [workspace.path("binary")]);
    let lines: Vec<_> = found.files[3]
        .matches
        .iter()
        .map(|m| (m.line, m.range.clone()))
        .collect();
    assert_eq!(lines, [(1, 0..6), (1, 11..17)]);
}

#[test]
fn open_buffers_are_searched_instead_of_their_files() {
    let workspace = Workspace::new(&[("a", b"on disk"), ("b", b"\xef\xbb\xbfword\n")]);
    let open = |text: &str| OpenText {
        text: Rope::from_str(text),
        id: 7,
        version: 3,
        lossy: false,
    };
    let long = format!("é{}\n\tword é\n", "x".repeat(5_000));
    let buffers = HashMap::from([
        (workspace.path("a"), open(&long)),
        (workspace.path("new"), open("word")),
    ]);
    let found = search(&workspace, &query("^\\s*word|disk"), None, buffers);
    assert_eq!(names(&workspace, &found), ["a", "b", "new"]);
    assert_eq!(found.files[0].open, Some((7, 3)));
    let first = &found.files[0].matches[0];
    assert_eq!((first.line, first.range.clone()), (1, 0..5));
    assert_eq!(first.excerpt, "\tword é");
    // The byte-order mark is not part of the text.
    assert_eq!(found.files[1].matches[0].range, 0..4);
}

#[test]
fn excerpts_show_the_match() {
    let long = "é".repeat(1_000) + "needle" + &"日本".repeat(1_000);
    let workspace = Workspace::new(&[("a", b"   fn needle()\r\n"), ("b", long.as_bytes())]);
    let found = search(&workspace, &query("needle"), Some("pin"), HashMap::new());
    for file in &found.files {
        let m = &file.matches[0];
        assert_eq!(&m.excerpt[m.shown.clone()], "needle");
        assert_eq!(m.replacement.as_deref(), Some("pin"));
        assert!(m.excerpt.len() <= EXCERPT && !m.excerpt.contains('\u{fffd}'));
    }
    assert_eq!(found.files[0].matches[0].excerpt, "fn needle()");
}

#[test]
fn an_excerpt_says_if_the_line_has_more() {
    let fits = format!("needle{}", "x".repeat(EXCERPT - 6));
    let lines = [
        (format!("  {fits}\n"), false),
        (format!("{fits}\r\n"), false),
        (fits.clone(), false),
        (format!("{fits}x\n"), true),
        (format!("{fits}é"), true),
        (format!("{}needle\n", "x".repeat(BEFORE)), false),
        (format!("{}needle\n", "x".repeat(BEFORE + 1)), true),
        (format!("{}needle", "x".repeat(1_000)), true),
    ];
    for (line, cut) in &lines {
        let workspace = Workspace::new(&[("a", line.as_bytes()), ("open", b"")]);
        let text = OpenText {
            text: Rope::from_str(line),
            id: 1,
            version: 1,
            lossy: false,
        };
        let open = HashMap::from([(workspace.path("open"), text)]);
        let found = search(&workspace, &query("needle"), None, open);
        assert_eq!(found.files.len(), 2);
        for file in &found.files {
            assert_eq!(
                file.matches[0].cut,
                *cut,
                "{} {line:?}",
                file.path.display()
            );
        }
    }
}

fn plan(found: Found) -> Vec<Replace> {
    let plan = |f: FileMatches| Replace {
        path: f.path,
        print: f.print,
        excluded: BTreeSet::new(),
    };
    found.files.into_iter().map(plan).collect()
}

#[test]
fn replaces_safely_and_reports() {
    let workspace = Workspace::new(&[
        ("a", b"\xef\xbb\xbfone two\r\ntwo one\nx"),
        ("changed", b"one two"),
        ("latin", b"one two \xe9"),
        ("locked", b"one two"),
        ("gone", b"one two"),
        ("unrelated", b"three"),
    ]);
    let query = query(r"(one|two) (\w+)");
    let mut files = plan(search(&workspace, &query, Some(""), HashMap::new()));
    assert_eq!(files.len(), 5);
    files[0].excluded.insert(1);
    fs::write(workspace.path("changed"), "one two!").unwrap();
    fs::set_permissions(workspace.path("locked"), fs::Permissions::from_mode(0o444)).unwrap();
    fs::remove_file(workspace.path("gone")).unwrap();
    let report = replace_files(files, &query, "$2 $1", None);
    assert_eq!(workspace.read("a"), "\u{feff}two one\r\ntwo one\nx");
    assert_eq!(workspace.read("changed"), "one two!");
    assert_eq!(fs::read(workspace.path("latin")).unwrap(), b"one two \xe9");
    assert!(!workspace.path("gone").exists());
    let reason = |name: &str| {
        let all = report.skipped.iter().chain(&report.failed);
        all.into_iter()
            .find(|(p, _)| p.ends_with(name))
            .map(|(_, why)| &**why)
    };
    assert_eq!(reason("changed"), Some("changed since the search"));
    assert_eq!(reason("gone"), Some("changed since the search"));
    assert_eq!(reason("latin"), Some("not valid UTF-8"));
    if !rustix::process::geteuid().is_root() {
        assert_eq!(reason("locked"), Some("read-only"));
        assert_eq!(report.changed, [(workspace.path("a"), 1)]);
    }
}

#[test]
fn a_cancelled_search_reports_nothing() {
    let workspace = Workspace::new(&[("a", b"needle")]);
    let count = AtomicUsize::new(0);
    Search {
        folder: &workspace.path(""),
        query: &query("needle"),
        template: None,
        open: HashMap::new(),
        cancel: &AtomicBool::new(true),
    }
    .run(|_| {
        count.fetch_add(1, Ordering::Relaxed);
    });
    assert_eq!(count.into_inner(), 0);
}

#[test]
fn a_file_too_large_to_open_is_not_searched_either() {
    let folder = tempfile::tempdir().unwrap();
    let large = std::fs::File::create(folder.path().join("large")).unwrap();
    large.set_len(crate::LARGEST + 1).unwrap();
    let query = Query::new("x", false, true, false).unwrap();
    let reasons = Mutex::new(Vec::new());
    let search = Search {
        folder: folder.path(),
        query: &query,
        template: None,
        open: HashMap::new(),
        cancel: &AtomicBool::new(false),
    };
    search.run(|event| {
        if let SearchEvent::Finished { incomplete, .. } = event {
            reasons.lock().unwrap().extend(incomplete);
        }
    });
    let reasons = reasons.into_inner().unwrap();
    assert_eq!(reasons.len(), 1);
    assert_eq!(reasons[0].1, "larger than 100 MB");
}

/// There are two ways to find out what Git ignores. If they disagreed, a model
/// could create what it may not see.
#[test]
fn a_path_is_judged_as_when_going_through_the_folder() {
    let deep = "*.log\n!keep.log\n/only-top\nbuild/\ndocs/**/draft\n**/cache\na/**\n!a/b\n\
                \\#odd\n[z-a]\nspace\\ \n";
    let names = [
        "x.log",
        "keep.log",
        "only-top",
        "sub/only-top",
        "build/x",
        "sub/build/keep.log",
        "sub/build2",
        "docs/draft",
        "docs/1/2/draft",
        "docs/1/draft/x",
        "docs/1/plain",
        "sub/cache",
        "sub2/cache/x",
        "a/b",
        "a/c",
        "a/b2/c",
        "#odd",
        "space ",
        "sub/lifted.log",
        "sub/x.log",
        "sub/own",
        "sub/deep/own",
        "sub/deep/x",
        ".hidden",
        "excluded",
        "sub/excluded",
        "repo/x.log",
        "repo/inner",
        "repo/a/c",
        "repo/plain",
        "repo/.gitignore",
        "sub/.gitignore",
        ".gitignore",
        ".ignore",
        "odd name",
        "日本",
        "tracked/.git/x",
        ".git/config",
    ];
    let mut files: Vec<(&str, &[u8])> = names.iter().map(|name| (*name, &b"x"[..])).collect();
    files.extend([
        (".gitignore", deep.as_bytes()),
        (".ignore", b"*\n"),
        ("sub/.gitignore", b"!lifted.log\nown\n!deep/own\n"),
        ("repo/.gitignore", b"inner\n"),
        ("repo/.git/HEAD", b"x"),
        (".git/info/exclude", b"excluded\n"),
        (".git/HEAD", b"ref: refs/heads/main\n"),
    ]);
    let workspace = Workspace::new(&files);
    symlink("a", workspace.path("link")).unwrap();
    // Also below the top of the repository.
    for folder in ["", "sub", "repo", "docs/1"] {
        let folder = workspace.path(folder).canonicalize().unwrap();
        let seen = super::files(&folder, &folder, &AtomicBool::new(false));
        let mut rules = Rules::new(&folder);
        let mut both = [0, 0];
        for name in names {
            let path = workspace.path(name);
            if !path.starts_with(&folder) {
                continue;
            }
            let expected = seen.contains(&path);
            assert_eq!(rules.allow(&path), expected, "{name} in {folder:?}");
            both[usize::from(expected)] += 1;
        }
        assert!(both[1] > 0, "{folder:?}");
        // It makes no difference whether it is there.
        for name in names {
            let gone = workspace.path(name);
            if gone.starts_with(&folder) && !name.contains(".git") && gone.is_file() {
                fs::remove_file(&gone).unwrap();
                let (now, expected) = (Rules::new(&folder).allow(&gone), seen.contains(&gone));
                fs::write(&gone, "x").unwrap();
                assert_eq!(now, expected, "{name} in {folder:?}");
            }
        }
        assert!(!rules.allow(&folder) && !rules.allow(Path::new("/etc/hostname")));
        assert!(!rules.allow(&folder.join("new/../../x")));
    }

    // Without a repository nothing is ignored, but `.git` stays out of reach.
    let plain = Workspace::new(&[(".gitignore", b"*.log\n")]);
    let mut rules = Rules::new(&plain.path("").canonicalize().unwrap());
    assert!(rules.allow(&plain.path("x.log")) && !rules.allow(&plain.path(".git/config")));

    // If the rules cannot be read, nothing is allowed.
    let odd = Workspace::new(&[(".git/HEAD", b"x")]);
    fs::write(odd.path(".gitignore"), "x").unwrap();
    fs::set_permissions(odd.path(".gitignore"), fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(odd.path(".gitignore")).is_err() {
        let mut rules = Rules::new(&odd.path("").canonicalize().unwrap());
        assert!(!rules.allow(&odd.path("a")) && !rules.allow(&odd.path("a")));
    }
}

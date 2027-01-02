use super::*;
use std::fs::File;
use std::os::unix::fs::{PermissionsExt, symlink};
use tempfile::TempDir;

/// Its name is not hidden, unlike that of other temporary folders.
fn folder(files: &[(&str, &[u8])]) -> (TempDir, PathBuf) {
    let folder = tempfile::Builder::new().prefix("yoke-").tempdir().unwrap();
    yoke_test::fill(folder.path(), files);
    let path = folder.path().canonicalize().unwrap();
    (folder, path)
}

fn look_at(text: &str) -> Result<Vec<PathBuf>, Stays> {
    look(&paths(text).expect("no path"), 10, None)
}

fn refused(path: &Path, way: Way) -> String {
    read(path, way, None).err().expect("was read")
}

#[test]
fn paths_are_split_as_a_shell_does() {
    for (text, expected) in [
        ("/a/b.txt", &["/a/b.txt"][..]),
        ("/a /b\n/c\t/d ", &["/a", "/b", "/c", "/d"]),
        ("'/a b.txt' '/c'", &["/a b.txt", "/c"]),
        (r"'/it'\''s' /a\ b \/c", &["/it's", "/a b", "/c"]),
        (r#""/a \"b\" \c" /d"#, &[r#"/a "b" \c"#, "/d"]),
        ("file:///a%20b%C3%A9 file://localhost/c", &["/a bé", "/c"]),
        ("'file:///a%20b'", &["/a b"]),
        // Only an address has such signs.
        ("/a%20b", &["/a%20b"]),
    ] {
        let found = paths(text).unwrap().parts;
        assert_eq!(
            found,
            expected.iter().map(PathBuf::from).collect::<Vec<_>>()
        );
    }
    let whole = |text: &str| paths(text).and_then(|paths| paths.whole);
    assert_eq!(whole(" /a b's.txt \n"), Some("/a b's.txt".into()));
    assert_eq!(whole("'/a b.txt'"), None);
    assert_eq!(whole("/a\n/b"), None);
    let long = format!("/{}", "x ".repeat(2_048));
    assert_eq!(whole(&long[..4_096]), Some(long[..4_096].trim_end().into()));
    assert_eq!(whole(&format!("{long}xx")), None);
}

#[test]
fn ordinary_text_is_not_looked_up() {
    for text in [
        "",
        " \n",
        "text",
        "a /b",
        "/a b\nc",
        "'/a",
        "\"/a",
        "/a\n/b\\",
        "// a comment",
        "https://example.org/a",
        "file://other/a",
        "file:///a%2",
        "file:///a%zz",
        "~/a",
        "./a",
        "'' /a",
    ] {
        assert_eq!(paths(text), None, "{text:?}");
    }
}

#[test]
fn only_files_that_are_there_are_taken() {
    let (_folder, place) = folder(&[("my notes.txt", b"x"), ("b", b"x")]);
    let (notes, b) = (place.join("my notes.txt"), place.join("b"));
    let at = place.display();
    assert_eq!(
        look_at(&format!("{at}/my notes.txt ")),
        Ok(vec![notes.clone()])
    );
    let both = format!("'{at}/my notes.txt' file://{at}/b");
    assert_eq!(look_at(&both), Ok(vec![notes, b]));
    for text in [
        format!("{at}/b is wrong"),
        format!("{at}/b {at}/c"),
        format!("{at}/b {at}"),
        format!("{at}"),
        format!("{at}/my notes.txt {at}/b"),
        "/dev/null".into(),
    ] {
        assert_eq!(look_at(&text), Err(Stays::NoFiles), "{text}");
    }
    let many = |count| format!("{at}/b ").repeat(count);
    assert_eq!(look_at(&many(10)).unwrap().len(), 10);
    assert_eq!(look_at(&many(11)), Err(Stays::TooMany));
    // Without the right to read it, the path may be worth more.
    fs::set_permissions(place.join("b"), fs::Permissions::from_mode(0o000)).unwrap();
    assert_eq!(look_at(&many(1)), Err(Stays::NoFiles));
    let why = refused(&place.join("b"), Way::Chosen);
    assert_eq!(why, "cannot be read: permission denied");
}

#[test]
fn a_pasted_path_never_leads_to_something_private() {
    let (_folder, place) = folder(&[
        (".keys/id", b"secret"),
        ("open/.env", b"secret"),
        ("open/plain", b"x"),
        ("repo/.gitignore", b"*.log\nout/\nlink\n"),
        ("repo/.git/info/exclude", b"notes\n"),
        ("repo/a.rs", b"x"),
        ("repo/a.log", b"secret"),
        ("repo/out/b/c", b"secret"),
        ("repo/notes", b"secret"),
    ]);
    symlink(place.join(".keys"), place.join("keys")).unwrap();
    symlink(place.join(".keys/id"), place.join("id")).unwrap();
    symlink(place.join("open"), place.join(".way")).unwrap();
    symlink(place.join("repo"), place.join("linked")).unwrap();
    symlink(place.join("open/plain"), place.join("repo/link")).unwrap();
    symlink(place.join("repo/a.log"), place.join("log")).unwrap();
    symlink("/proc/self/environ", place.join("environ")).unwrap();
    let hidden = Err(Stays::Private("hidden or ignored"));
    for name in [
        ".keys/id",
        "open/.env",
        // Links into a hidden folder, and out of one.
        "keys/id",
        "id",
        ".way/plain",
        "repo/a.log",
        "repo/out/b/c",
        "repo/notes",
        "repo/.git/info/exclude",
        // Links to an ignored file, from one, and by another name of the folder.
        "log",
        "repo/link",
        "linked/a.log",
    ] {
        let path = place.join(name);
        assert_eq!(look_at(&path.display().to_string()), hidden, "{name}");
        // The same if it has changed since.
        assert_eq!(refused(&path, Way::Pasted), "is hidden or ignored");
        for way in [Way::Chosen, Way::Copied] {
            assert!(read(&path, way, None).is_ok(), "{name}");
        }
    }
    let system = Err(Stays::Private("in a folder of the system"));
    let environ = place.join("environ").display().to_string();
    for path in ["/proc/self/environ", "/tmp/../proc/self/environ", &environ] {
        assert_eq!(look_at(path), system, "{path}");
    }
    // One is enough for all.
    let both = format!("{0}/open/plain {0}/.keys/id", place.display());
    assert_eq!(look_at(&both), hidden);
    for name in ["open/plain", "repo/a.rs", "linked/a.rs"] {
        let path = place.join(name);
        assert!(look_at(&path.display().to_string()).is_ok(), "{name}");
        assert!(read(&path, Way::Pasted, None).is_ok(), "{name}");
    }
}

#[test]
fn what_cannot_be_attached_says_why() {
    let (_folder, place) = folder(&[("empty", b""), ("bom", b"\xef\xbb\xbf")]);
    let why = |name: &str| refused(&place.join(name), Way::Chosen);
    assert_eq!(why("empty"), "is empty");
    assert_eq!(why("bom"), "is empty");
    assert_eq!(why("none"), "does not exist");
    assert_eq!(why("."), "is not a regular file");
    // Nobody writes into it, and nobody waits for that.
    let pipe = place.join("pipe");
    let (kind, rights) = (rustix::fs::FileType::Fifo, 0o600.into());
    rustix::fs::mknodat(rustix::fs::CWD, &pipe, kind, rights, 0).unwrap();
    assert_eq!(why("pipe"), "is not a regular file");
    assert_eq!(look_at(&pipe.display().to_string()), Err(Stays::NoFiles));
    assert_eq!(
        refused(Path::new("/dev/zero"), Way::Chosen),
        "is not a regular file"
    );
    let large = File::create(place.join("large")).unwrap();
    large.set_len(50_000_001).unwrap();
    assert_eq!(why("large"), "is over 50 MB");
    large.set_len(50_000_000).unwrap();
    let found = read(&place.join("large"), Way::Chosen, None).unwrap();
    assert_eq!(found.attachment.bytes, 50_000_000);
}

#[test]
fn the_content_says_what_a_file_is() {
    let pdf = "yoke cannot read PDF files.";
    let image = "yoke cannot send images.";
    let other = "yoke can only send text in UTF-8.";
    for (name, bytes, what, note) in [
        ("a.pdf", &b"%PDF-1.7\n\xff"[..], "PDF", Some(pdf)),
        ("a.txt", b"junk %PDF-1.7\n\0", "PDF", Some(pdf)),
        // Source code that has the mark in it is text.
        ("a.PDF", b"%PDF-1.7\n", "PDF", Some(pdf)),
        ("a.rs", b"\"%PDF-\"", "text", None),
        ("a.txt", b"\x89PNG\r\n\x1a\n\0", "image", Some(image)),
        ("a", b"\xff\xd8\xff\xe0", "image", Some(image)),
        ("a.gif", b"GIF89a\x01\0", "image", Some(image)),
        ("a.webp", b"RIFF\x01\0\0\0WEBPVP8 ", "image", Some(image)),
        ("a.gif", b"GIF89a is a format", "text", None),
        ("a.png", "é\n".as_bytes(), "text", None),
        ("a.html", b"<p>", "text", None),
        ("a.ZIP", b"PK\x03\x04\0", "zip", Some(other)),
        ("latin.txt", b"\xe9", "txt", Some(other)),
        // A program is not what its name says.
        ("photo.png", b"\x7fELF\0", "binary", Some(other)),
        ("a.1", b"\0", "binary", Some(other)),
        ("a.b c", b"\0", "binary", Some(other)),
        ("a.verylongname", b"\0", "binary", Some(other)),
        ("a", b"\0", "binary", Some(other)),
    ] {
        let found = attachment(name.into(), bytes.into());
        assert_eq!(found.what, what, "{name}");
        assert_eq!(found.note.as_deref(), note, "{name}");
        assert_eq!(found.bytes, bytes.len() as u64);
        let expected = match std::str::from_utf8(bytes) {
            Ok(text) if what == "text" => Content::Text(text.into()),
            _ => Content::Nothing,
        };
        assert_eq!(found.content, expected, "{name}");
    }
    // Zero bytes count wherever they are, and the mark only near the start.
    let late = [&[b'x'; 9_000][..], b"\0"].concat();
    assert_eq!(attachment("a".into(), late).what, "binary");
    let late = [&[b'x'; 1_020][..], b"%PDF-\xff"].concat();
    assert_eq!(attachment("a".into(), late).what, "binary");
    let bom = attachment("a".into(), b"\xef\xbb\xbfx\n".into());
    assert_eq!(bom.content, Content::Text("x\n".into()));
    assert_eq!(bom.bytes, 5);
}

#[test]
fn the_model_gets_no_folder() {
    let (_folder, place) = folder(&[("sub/real.txt", b"x")]);
    symlink(place.join("sub/real.txt"), place.join("link")).unwrap();
    let found = read(&place.join("link"), Way::Chosen, None).unwrap();
    assert_eq!(found.attachment.sent(), "link:\n```\nx\n```");
    assert_eq!(found.real, place.join("sub/real.txt"));
}

#[test]
fn the_key_is_never_attached() {
    // The folder of the settings need not be hidden.
    let (_folder, place) = folder(&[("config/deepseek.key", b"made-up"), ("other", b"x")]);
    let key = place.join("config/deepseek.key");
    symlink(&key, place.join("link")).unwrap();
    symlink(place.join("config"), place.join("linked")).unwrap();
    fs::hard_link(&key, place.join("same")).unwrap();
    for name in ["config/deepseek.key", "link", "linked/deepseek.key", "same"] {
        let path = place.join(name);
        for way in [Way::Chosen, Way::Copied, Way::Pasted] {
            let why = read(&path, way, Some(&key)).err();
            assert_eq!(why.as_deref(), Some("is yoke's API key"), "{name}");
        }
        let pasted = paths(&path.display().to_string()).unwrap();
        assert_eq!(look(&pasted, 10, Some(&key)), Err(Stays::Key), "{name}");
    }
    // The key itself can be a link, and need not be there.
    assert!(is_key(&key, Some(&place.join("link"))));
    for key in [&key, &place.join("none")] {
        assert!(read(&place.join("other"), Way::Chosen, Some(key)).is_ok());
    }
    assert!(!is_key(&place.join("none"), Some(&place.join("none"))));
}

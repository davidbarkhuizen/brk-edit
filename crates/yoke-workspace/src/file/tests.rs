use super::*;
use std::os::unix::fs::symlink;

struct Place {
    folder: tempfile::TempDir,
    store: Store,
}

impl Place {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::at(&folder.path().join("state")).unwrap();
        Self { folder, store }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().canonicalize().unwrap().join(name)
    }

    fn file(&self, name: &str, contents: impl AsRef<[u8]>) -> PathBuf {
        fs::write(self.path(name), contents).unwrap();
        self.path(name)
    }

    fn save(&self, path: &Path, text: &str, expected: &Fingerprint) -> Result<Saved, SaveError> {
        save(
            path,
            &Rope::from_str(text),
            false,
            expected,
            Some(&self.store),
        )
    }

    fn copies(&self) -> usize {
        fs::read_dir(self.path("state")).unwrap().count()
    }

    /// Nothing but the named files is left behind.
    fn holds(&self, names: &[&str]) {
        let entries = fs::read_dir(self.folder.path()).unwrap();
        let mut found: Vec<_> = entries
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|name| name != "state")
            .collect();
        found.sort();
        assert_eq!(found, names);
    }
}

fn print(path: &Path) -> Fingerprint {
    Fingerprint::of(path, &Fingerprint::Absent).unwrap()
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

/// Loads a file and saves it with one more character.
fn edit(place: &Place, path: &Path) -> Result<Saved, SaveError> {
    let loaded = load(path).unwrap();
    let mut text = loaded.text;
    text.insert(text.len_chars(), "!");
    save(path, &text, loaded.bom, &loaded.print, Some(&place.store))
}

#[test]
fn bytes_survive_loading_and_saving() {
    let place = Place::new();
    for contents in [
        "",
        "a",
        "a\n",
        "a\r\nb\nc\rd\r\n",
        "\u{feff}a\r\n",
        "\u{feff}",
        "é日🙂\u{85}\u{2028}\u{c}x",
    ] {
        let path = place.file("a", contents);
        let loaded = load(&path).unwrap();
        assert!(!loaded.lossy);
        assert_eq!(loaded.print, print(&path));
        let saved = save(
            &path,
            &loaded.text,
            loaded.bom,
            &loaded.print,
            Some(&place.store),
        )
        .unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), contents);
        assert_eq!(saved.print, print(&path));
    }
    // Large enough to be hashed and written in several blocks.
    let large = "some text, é\r\n".repeat(100_000);
    let path = place.file("a", &large);
    let saved = edit(&place, &path).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), large + "!");
    assert!(saved.print.same_text(&print(&path)));
    assert!(saved.print.same_text(&load(&path).unwrap().print));
}

#[test]
fn unusual_files_are_recognised() {
    let place = Place::new();
    let loaded = load(&place.file("a", b"a\xffb")).unwrap();
    assert!(loaded.lossy);
    assert_eq!(loaded.text.to_string(), "a\u{fffd}b");
    assert!(load(&place.file("a", b"a\0b")).unwrap().binary);
    // A PDF can begin with a lot of text.
    let pdf = place.file("pdf", [b"%PDF-1.1\n".as_slice(), &[b'x'; 9_000]].concat());
    assert!(load(&pdf).unwrap().binary);
    assert_eq!(glance(&pdf).unwrap(), (9_009, true));
    assert_eq!(
        glance(&place.file("text", b"100%PDF-")).unwrap(),
        (8, false)
    );
    assert_eq!(
        load(&place.path("none")).unwrap().print,
        Fingerprint::Absent
    );
    assert!(matches!(load(place.folder.path()), Err(LoadError::Io(_))));
    assert!(load(Path::new("/dev/zero")).is_err());
    rustix::fs::mknodat(
        CWD,
        place.path("pipe"),
        rustix::fs::FileType::Fifo,
        0o600.into(),
        0,
    )
    .unwrap();
    assert!(load(&place.path("pipe")).is_err());
    // Also if the pipe takes the place of a file at the last moment.
    assert!(open_now(&place.path("pipe")).is_err());
    assert!(open_now(Path::new("/dev/zero")).is_err());
    let large = File::create(place.path("large")).unwrap();
    large.set_len(LARGEST + 1).unwrap();
    assert!(matches!(
        load(&place.path("large")),
        Err(LoadError::TooLarge)
    ));
    let small = place.file("small", "1234");
    assert_eq!(read(&small, 4).unwrap().1, b"1234");
    assert!(matches!(read(&small, 3), Err(LoadError::TooLarge)));
    // This one has more in it than its size says, like one that grows.
    let grows = Path::new("/proc/self/status");
    assert!(matches!(read(grows, 3), Err(LoadError::TooLarge)));
}

#[test]
fn new_files_get_ordinary_permissions() {
    let place = Place::new();
    let path = place.path("new");
    place.save(&path, "x", &Fingerprint::Absent).unwrap();
    assert_eq!(mode(&path), mode(&place.file("ordinary", "")));
    place.holds(&["new", "ordinary"]);
}

#[test]
fn permissions_links_and_attributes_are_kept() {
    let place = Place::new();
    let path = place.file("real", "a");
    fs::set_permissions(&path, Permissions::from_mode(0o751)).unwrap();
    let attribute = rustix::fs::setxattr(&path, "user.note", b"n", XattrFlags::empty()).is_ok();
    symlink("real", place.path("link")).unwrap();
    symlink("link", place.path("link2")).unwrap();
    let resolved = resolve(&place.path("link2")).unwrap();
    assert_eq!(resolved, path);
    let before = fs::metadata(&path).unwrap().ino();
    edit(&place, &resolved).unwrap();
    assert_ne!(fs::metadata(&path).unwrap().ino(), before, "renamed over");
    assert_eq!(mode(&path), 0o751);
    assert!(
        fs::symlink_metadata(place.path("link"))
            .unwrap()
            .is_symlink()
    );
    assert_eq!(fs::read_to_string(place.path("link2")).unwrap(), "a!");
    if attribute {
        let mut value = [0; 8];
        let size = rustix::fs::getxattr(&path, "user.note", &mut value[..]).unwrap();
        assert_eq!(&value[..size], b"n");
    }
}

#[test]
fn paths_resolve_before_the_file_exists() {
    let place = Place::new();
    fs::create_dir(place.path("folder")).unwrap();
    symlink("folder", place.path("link")).unwrap();
    symlink("folder/later", place.path("dangling")).unwrap();
    symlink("loop", place.path("loop")).unwrap();
    let real = place.path("folder/later");
    assert_eq!(resolve(&place.path("link/later")).unwrap(), real);
    assert_eq!(resolve(&place.path("dangling")).unwrap(), real);
    assert_eq!(resolve(&place.path("link/../folder/later")).unwrap(), real);
    assert!(resolve(&place.path("loop")).is_err());
}

#[test]
fn hard_links_stay_together() {
    let place = Place::new();
    let path = place.file("a", "a long line");
    fs::hard_link(&path, place.path("b")).unwrap();
    let loaded = load(&path).unwrap();
    let saved = place.save(&path, "short", &loaded.print).unwrap();
    assert_eq!(fs::read_to_string(place.path("b")).unwrap(), "short");
    assert_eq!(saved.print, print(&path));
    assert_eq!(place.copies(), 0);
}

/// Tests of permissions mean nothing to a user who ignores them.
fn is_root() -> bool {
    rustix::process::geteuid().is_root()
}

#[test]
fn a_read_only_file_is_not_replaced() {
    if is_root() {
        return;
    }
    let place = Place::new();
    let path = place.file("a", "a");
    fs::set_permissions(&path, Permissions::from_mode(0o444)).unwrap();
    assert!(matches!(edit(&place, &path), Err(SaveError::Io(_))));
    assert_eq!(fs::read_to_string(&path).unwrap(), "a");
    place.holds(&["a"]);
}

#[test]
fn a_read_only_folder_is_written_in_place() {
    if is_root() {
        return;
    }
    let place = Place::new();
    fs::create_dir(place.path("folder")).unwrap();
    let path = place.file("folder/a", "a");
    fs::set_permissions(place.path("folder"), Permissions::from_mode(0o555)).unwrap();
    let result = edit(&place, &path);
    fs::set_permissions(place.path("folder"), Permissions::from_mode(0o755)).unwrap();
    result.unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "a!");
}

#[test]
fn changes_by_others_are_noticed() {
    let place = Place::new();
    // Changed, with the same size.
    let path = place.file("a", "one");
    let old = print(&path);
    fs::write(&path, "two").unwrap();
    let Err(SaveError::Changed(found)) = place.save(&path, "x", &old) else {
        panic!("saved over a change");
    };
    assert_eq!(fs::read_to_string(&path).unwrap(), "two");
    // Saving over what was found is then allowed.
    place.save(&path, "x", &found).unwrap();
    // Touched, but with the same text.
    let old = print(&path);
    let file = File::options().write(true).open(&path).unwrap();
    file.set_modified(std::time::SystemTime::UNIX_EPOCH)
        .unwrap();
    place.save(&path, "y", &old).unwrap();
    // Created since, and deleted since.
    let new = place.file("b", "theirs");
    let result = place.save(&new, "mine", &Fingerprint::Absent);
    assert!(matches!(result, Err(SaveError::Changed(_))));
    assert_eq!(fs::read_to_string(&new).unwrap(), "theirs");
    let old = print(&new);
    fs::remove_file(&new).unwrap();
    let result = place.save(&new, "mine", &old);
    assert!(matches!(
        result,
        Err(SaveError::Changed(Fingerprint::Absent))
    ));
    place.holds(&["a"]);
}

/// Fails at one step, or at several.
fn failing(steps: &'static [Step]) -> impl FnMut(Step) -> io::Result<()> {
    move |step| {
        if steps.contains(&step) {
            return Err(io::Error::other("forced"));
        }
        Ok(())
    }
}

#[test]
fn a_failed_rename_save_changes_nothing() {
    for steps in [
        &[Step::CreateTemporary][..],
        &[Step::WriteTemporary],
        &[Step::FlushTemporary],
        &[Step::Rename],
    ] {
        let place = Place::new();
        let path = place.file("a", "old");
        let text = Rope::from_str("new");
        let result = save_with(
            &path,
            &text,
            false,
            &print(&path),
            Some(&place.store),
            &mut failing(steps),
        );
        assert!(matches!(result, Err(SaveError::Io(_))), "{steps:?}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "old", "{steps:?}");
        place.holds(&["a"]);
    }
}

#[test]
fn a_failed_save_in_place_never_loses_the_old_contents() {
    for steps in [
        &[Step::KeepPrevious][..],
        &[Step::KeepText],
        &[Step::WriteInPlace],
        &[Step::FlushInPlace],
        &[Step::WriteInPlace, Step::Restore],
    ] {
        let place = Place::new();
        let path = place.file("a", "the old contents");
        fs::hard_link(&path, place.path("b")).unwrap();
        let text = Rope::from_str("new");
        let result = save_with(
            &path,
            &text,
            false,
            &print(&path),
            Some(&place.store),
            &mut failing(steps),
        );
        match result {
            Err(SaveError::Damaged { copy, .. }) => {
                assert!(steps.contains(&Step::Restore));
                let mut old = String::new();
                let mut copy = place.store.open_contents(&copy).unwrap();
                copy.read_to_string(&mut old).unwrap();
                assert_eq!(old, "the old contents");
                // The new text is kept too.
                assert_eq!(place.copies(), 2);
            }
            Err(SaveError::Io(_)) => {
                assert_eq!(fs::read_to_string(&path).unwrap(), "the old contents");
                assert_eq!(place.copies(), 0, "{steps:?}");
            }
            other => panic!("{steps:?}: {other:?}"),
        }
    }
}

#[test]
fn a_new_file_has_a_place_before_its_folders_exist() {
    let there = Place::new();
    fs::create_dir(there.path("folder")).unwrap();
    symlink("folder", there.path("link")).unwrap();
    symlink("nowhere", there.path("dangling")).unwrap();
    there.file("file", "x");
    let place = |name: &str| super::place(&there.path(name));
    assert_eq!(place("link/a/b").unwrap(), there.path("folder/a/b"));
    assert_eq!(place("file").unwrap(), there.path("file"));
    assert_eq!(place("link/../new").unwrap(), there.path("new"));
    // Opening such a path finds the same.
    assert_eq!(
        resolve(&there.path("link/a/b")).unwrap(),
        there.path("folder/a/b")
    );
    for wrong in ["new/../b", "dangling", "dangling/a", "file/a"] {
        assert!(place(wrong).is_err(), "{wrong}");
    }
    assert!(place(&"x".repeat(256)).is_err() && place(&"x".repeat(255)).is_ok());

    assert!(is_free(&there.path("folder/a/b")) && is_free(&there.path("new")));
    for taken in ["file", "folder", "dangling", "link/a"] {
        assert!(!is_free(&there.path(taken)), "{taken}");
    }
}

#[test]
fn a_new_file_gets_its_folders() {
    let place = Place::new();
    let save = |root: Option<&Path>, name: &str| {
        let text = Rope::from_str("x");
        let path = place.path(name);
        save_with_folders(root, &path, &text, false, &Fingerprint::Absent, None)
    };
    let root = place.path("");
    let (_, made) = save(Some(&root), "a/b/c").unwrap();
    assert_eq!(made, [place.path("a"), place.path("a/b")]);
    assert_eq!(fs::read(place.path("a/b/c")).unwrap(), b"x");
    assert!(save(Some(&root), "a/b/d").unwrap().1.is_empty());

    // Not outside, and nothing stays if it fails.
    assert!(save(None, "e/f").is_err() && save(Some(&place.path("a")), "e/f").is_err());
    let long = format!("e/f/{}", "x".repeat(300));
    assert!(save(Some(&root), &long).is_err());
    assert!(!place.path("e").exists());
    assert!(matches!(
        save(Some(&root), "a/b/c"),
        Err(SaveError::Changed(_))
    ));

    // A folder has become a link, or a file.
    fs::create_dir(place.path("other")).unwrap();
    symlink("other", place.path("moved")).unwrap();
    symlink("nowhere", place.path("dangling")).unwrap();
    for name in ["moved/x", "moved/new/x", "dangling/x", "a/b/c/x"] {
        assert!(save(Some(&root), name).is_err(), "{name}");
    }
    assert_eq!(fs::read_dir(place.path("other")).unwrap().count(), 0);

    // Something of somebody else's in a new folder keeps that.
    let (_, made) = save(Some(&root), "g/h/i").unwrap();
    fs::remove_file(place.path("g/h/i")).unwrap();
    place.file("g/other", "x");
    remove_folders(&made);
    assert!(!place.path("g/h").exists() && place.path("g/other").exists());
}

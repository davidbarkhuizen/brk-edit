use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File, Metadata, OpenOptions, Permissions};
use std::hash::{DefaultHasher, Hasher};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, fchown};
use std::path::{Component, Path, PathBuf};

use rustix::fs::{Access, AtFlags, CWD, OFlags, XattrFlags};
use tempfile::NamedTempFile;
use yoke_core::Rope;

use crate::recovery::{Contents, Details, Store};

/// The largest file that can be opened, in bytes.
pub const LARGEST: u64 = 100 << 20;

pub(crate) const BOM: &str = "\u{feff}";

/// How a file looked when it was last loaded or saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fingerprint {
    Absent,
    File {
        size: u64,
        /// In nanoseconds.
        modified: i128,
        inode: u64,
        hash: u64,
    },
}

impl Fingerprint {
    /// Reads the file, unless it plainly has not changed since `known`.
    pub fn of(path: &Path, known: &Self) -> io::Result<Self> {
        let mut file = match open_regular(path) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Self::Absent),
            other => other?,
        };
        let meta = file.metadata()?;
        if known.same_details(&meta) {
            return Ok(*known);
        }
        let mut hasher = DefaultHasher::new();
        let mut block = vec![0; 1 << 16];
        loop {
            match file.read(&mut block)? {
                0 => break,
                count => hasher.write(&block[..count]),
            }
        }
        Ok(Self::new(&meta, hasher.finish()))
    }

    /// Describes a file whose contents have just been read.
    pub(crate) fn of_bytes(meta: &Metadata, bytes: &[u8]) -> Self {
        let mut hasher = DefaultHasher::new();
        hasher.write(bytes);
        Self::new(meta, hasher.finish())
    }

    fn new(meta: &Metadata, hash: u64) -> Self {
        Self::File {
            size: meta.size(),
            modified: modified(meta),
            inode: meta.ino(),
            hash,
        }
    }

    fn same_details(&self, meta: &Metadata) -> bool {
        matches!(self, Self::File { size, modified: at, inode, .. }
            if *size == meta.size() && *at == modified(meta) && *inode == meta.ino())
    }

    /// Whether both describe the same text, whatever the file's date.
    pub fn same_text(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Absent, Self::Absent) => true,
            (
                Self::File {
                    size: a, hash: b, ..
                },
                Self::File {
                    size: c, hash: d, ..
                },
            ) => a == c && b == d,
            _ => false,
        }
    }
}

fn modified(meta: &Metadata) -> i128 {
    i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec())
}

/// Opens a file without waiting, as opening a pipe otherwise could.
fn open_regular(path: &Path) -> io::Result<File> {
    // Opening some devices already does something.
    must_be_regular(&fs::metadata(path)?)?;
    open_now(path)
}

/// The same if something else may be there by now.
fn open_now(path: &Path) -> io::Result<File> {
    let flags = OFlags::NONBLOCK | OFlags::NOCTTY;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits().cast_signed())
        .open(path)?;
    must_be_regular(&file.metadata()?)?;
    Ok(file)
}

fn must_be_regular(meta: &Metadata) -> io::Result<()> {
    match meta.is_file() {
        true => Ok(()),
        false => Err(io::Error::other("not a regular file")),
    }
}

/// The real location of a file, which need not exist yet.
pub fn resolve(path: &Path) -> io::Result<PathBuf> {
    let mut path = std::path::absolute(path)?;
    // A symbolic link may point to a file that does not exist.
    for _ in 0..40 {
        match fs::canonicalize(&path) {
            Ok(real) => return Ok(real),
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            Err(_) => {}
        }
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return Ok(path);
        };
        let folder = match fs::canonicalize(folder) {
            Ok(folder) => folder,
            // Saving creates the folder, or explains that it is missing.
            Err(_) => return Ok(place(&path).unwrap_or(path)),
        };
        match fs::read_link(folder.join(name)) {
            Ok(target) => path = folder.join(target),
            Err(_) => return Ok(folder.join(name)),
        }
    }
    Err(io::Error::other("too many symbolic links"))
}

/// Where a new file would be: the nearest folder that exists is resolved, and
/// the rest is as it was given. Nothing needs to be there yet.
pub fn place(path: &Path) -> io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    for folder in path.ancestors() {
        let real = match fs::canonicalize(folder) {
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            real => real?,
        };
        let rest = path.strip_prefix(folder).unwrap_or(Path::new(""));
        let mut place = real.clone();
        for part in rest.components() {
            // `..` cannot be resolved in a folder that is not there.
            if !matches!(part, Component::Normal(_)) {
                return Err(io::Error::other("the path makes no sense"));
            }
            place.push(part);
            if part.as_os_str().len() > LONGEST_NAME {
                return Err(ErrorKind::InvalidFilename.into());
            }
        }
        let first = rest.components().next();
        if first.is_some_and(|first| real.join(first).symlink_metadata().is_ok()) {
            return Err(io::Error::other("a link there leads nowhere"));
        }
        return Ok(place);
    }
    Err(ErrorKind::NotFound.into())
}

/// The most that Linux allows, in bytes.
const LONGEST_NAME: usize = 255;

/// Whether a new file can still be created at a place that was found before.
pub fn is_free(file: &Path) -> bool {
    file.symlink_metadata().is_err() && place(file).is_ok_and(|now| now == file)
}

/// Creates a folder with those above it, and returns the new ones. Fails if
/// links lead elsewhere by now.
pub fn create_folders(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let elsewhere = || io::Error::other("a folder on the way leads elsewhere now");
    let missing = folder.ancestors().take_while(|f| !f.exists());
    let missing: Vec<_> = missing.collect();
    let mut made = Vec::new();
    let result = (|| {
        for folder in missing.into_iter().rev() {
            match fs::create_dir(folder) {
                Ok(()) => made.push(folder.to_owned()),
                // Another program was faster, or it is a link.
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        if folder.canonicalize()? != folder {
            return Err(elsewhere());
        }
        Ok(())
    })();
    if let Err(error) = result {
        remove_folders(&made);
        return Err(error);
    }
    Ok(made)
}

/// Removes folders that were created, unless something is in them by now.
pub fn remove_folders(made: &[PathBuf]) {
    for folder in made.iter().rev() {
        let _ = fs::remove_dir(folder);
    }
}

pub struct Loaded {
    pub text: Rope,
    pub bom: bool,
    /// Some bytes were not UTF-8 and appear as replacement characters.
    pub lossy: bool,
    /// Has zero bytes near the start, so is probably not text.
    pub binary: bool,
    pub print: Fingerprint,
}

#[derive(Debug)]
pub enum LoadError {
    TooLarge,
    Io(io::Error),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::TooLarge => write!(f, "larger than {} MB", LARGEST >> 20),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl From<io::Error> for LoadError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// How much of a file says whether it is binary, in bytes.
const HEAD: usize = 8192;

/// Whether there are zero bytes near the start, or it is a PDF. Those can begin
/// with a lot of text, but what they say is not in it.
pub(crate) fn is_binary(bytes: &[u8]) -> bool {
    bytes.starts_with(b"%PDF-") || bytes[..bytes.len().min(HEAD)].contains(&0)
}

/// The size of a file in bytes, and whether it is binary. Reads only its start.
pub fn glance(path: &Path) -> Result<(u64, bool), LoadError> {
    let file = open_regular(path)?;
    let size = file.metadata()?.len();
    let mut head = Vec::with_capacity(HEAD);
    file.take(HEAD as u64).read_to_end(&mut head)?;
    Ok((size, is_binary(&head)))
}

/// Reads a file, unless it has more bytes than `largest`.
pub fn read(path: &Path, largest: u64) -> Result<(Metadata, Vec<u8>), LoadError> {
    let file = open_regular(path)?;
    let meta = file.metadata()?;
    if meta.len() > largest {
        return Err(LoadError::TooLarge);
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize + 1);
    // The file may be growing.
    file.take(largest + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > largest {
        return Err(LoadError::TooLarge);
    }
    Ok((meta, bytes))
}

fn may_write(path: &Path) -> io::Result<()> {
    Ok(rustix::fs::accessat(
        CWD,
        path,
        Access::WRITE_OK,
        AtFlags::EACCESS,
    )?)
}

/// Whether the user may change a file.
pub fn is_writable(path: &Path) -> bool {
    may_write(path).is_ok()
}

/// Loads a file. One that does not exist gives an empty text.
pub fn load(path: &Path) -> Result<Loaded, LoadError> {
    let (meta, bytes) = match read(path, LARGEST) {
        Err(LoadError::Io(error)) if error.kind() == ErrorKind::NotFound => {
            return Ok(Loaded {
                text: Rope::new(),
                bom: false,
                lossy: false,
                binary: false,
                print: Fingerprint::Absent,
            });
        }
        other => other?,
    };
    // If the file changed while being read, the size or time will not match
    // later, and the hash then shows the difference.
    let print = Fingerprint::of_bytes(&meta, &bytes);
    let binary = is_binary(&bytes);
    let (text, lossy) = match std::str::from_utf8(&bytes) {
        Ok(text) => (std::borrow::Cow::from(text), false),
        Err(_) => (String::from_utf8_lossy(&bytes), true),
    };
    let bom = text.starts_with(BOM);
    let text = Rope::from_str(text.strip_prefix(BOM).unwrap_or(&text));
    Ok(Loaded {
        text,
        bom,
        lossy,
        binary,
        print,
    })
}

#[derive(Debug)]
pub enum SaveError {
    /// The file on disk is not the one last loaded or saved.
    Changed(Fingerprint),
    Io(io::Error),
    /// Writing in place failed, and so did putting the old contents back.
    Damaged {
        error: io::Error,
        copy: PathBuf,
    },
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Changed(_) => write!(f, "changed on disk"),
            Self::Io(error) => error.fmt(f),
            Self::Damaged { error, copy } => write!(
                f,
                "{error}. The previous contents are in {}",
                copy.display()
            ),
        }
    }
}

impl From<io::Error> for SaveError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<rustix::io::Errno> for SaveError {
    fn from(error: rustix::io::Errno) -> Self {
        Self::Io(error.into())
    }
}

#[derive(Debug)]
pub struct Saved {
    pub print: Fingerprint,
}

/// Saves a text over the file described by `expected`, and nothing else.
///
/// `path` must be resolved. The file always holds either its previous contents
/// or the new ones, or else its previous contents are kept in `store`.
pub fn save(
    path: &Path,
    text: &Rope,
    bom: bool,
    expected: &Fingerprint,
    store: Option<&Store>,
) -> Result<Saved, SaveError> {
    save_with(path, text, bom, expected, store, &mut |_| Ok(()))
}

/// Like `save`. A new file below `root` gets the folders that it needs, and
/// those are returned. If it cannot be saved, they are removed again.
pub fn save_with_folders(
    root: Option<&Path>,
    path: &Path,
    text: &Rope,
    bom: bool,
    expected: &Fingerprint,
    store: Option<&Store>,
) -> Result<(Saved, Vec<PathBuf>), SaveError> {
    let root = root.and_then(|root| root.canonicalize().ok());
    let inside = root.is_some_and(|root| path.starts_with(root));
    let made = match path.parent() {
        Some(folder) if inside && *expected == Fingerprint::Absent => create_folders(folder)?,
        _ => Vec::new(),
    };
    match save(path, text, bom, expected, store) {
        Ok(saved) => Ok((saved, made)),
        Err(error) => {
            remove_folders(&made);
            Err(error)
        }
    }
}

/// A point at which tests can make saving fail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    CreateTemporary,
    WriteTemporary,
    FlushTemporary,
    Rename,
    KeepPrevious,
    KeepText,
    WriteInPlace,
    FlushInPlace,
    Restore,
}

type Fail<'a> = &'a mut dyn FnMut(Step) -> io::Result<()>;

/// Fails if the file has another text than expected.
fn is_unchanged(path: &Path, expected: &Fingerprint) -> Result<(), SaveError> {
    match Fingerprint::of(path, expected)? {
        found if found.same_text(expected) => Ok(()),
        found => Err(SaveError::Changed(found)),
    }
}

fn save_with(
    path: &Path,
    text: &Rope,
    bom: bool,
    expected: &Fingerprint,
    store: Option<&Store>,
    fail: Fail,
) -> Result<Saved, SaveError> {
    let check = || is_unchanged(path, expected);
    check()?;
    let old = match fs::metadata(path) {
        Ok(meta) => {
            // A rename needs no permission on the file itself, so ask.
            may_write(path)?;
            Some(meta)
        }
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    if old.as_ref().is_some_and(|old| old.nlink() > 1) {
        return save_in_place(path, text, bom, expected, store, fail);
    }

    let folder = path.parent().unwrap_or(Path::new("/"));
    let mut name = OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(".");
    let temporary = fail(Step::CreateTemporary).and_then(|()| {
        tempfile::Builder::new()
            .prefix(&name)
            // The user's umask applies, as for any new file.
            .permissions(Permissions::from_mode(0o666))
            .tempfile_in(folder)
    });
    let mut temporary = match temporary {
        Ok(temporary) => temporary,
        Err(error) if old.is_some() && is_refusal(&error) => {
            return save_in_place(path, text, bom, expected, store, fail);
        }
        Err(error) => return Err(error.into()),
    };
    if let Some(old) = &old
        && copy_details(path, old, &temporary).is_err()
    {
        drop(temporary);
        return save_in_place(path, text, bom, expected, store, fail);
    }
    fail(Step::WriteTemporary)?;
    let hash = write(temporary.as_file_mut(), text, bom)?;
    fail(Step::FlushTemporary)?;
    temporary.as_file().sync_all()?;
    let print = Fingerprint::new(&temporary.as_file().metadata()?, hash);
    check()?;
    fail(Step::Rename)?;
    if old.is_some() {
        temporary.persist(path).map_err(|e| e.error)?;
    } else if let Err(e) = temporary.persist_noclobber(path) {
        if e.error.kind() == ErrorKind::AlreadyExists {
            return Err(SaveError::Changed(Fingerprint::of(path, expected)?));
        }
        return Err(e.error.into());
    }
    // The new contents are in place. If this fails, a power cut could at worst
    // bring the previous ones back.
    let _ = File::open(folder).and_then(|folder| folder.sync_all());
    Ok(Saved { print })
}

/// The folder cannot hold a temporary file, though the file may be writable.
fn is_refusal(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem | ErrorKind::InvalidFilename
    )
}

/// Gives the new file the old one's owner, permissions and attributes.
fn copy_details(path: &Path, old: &Metadata, new: &NamedTempFile) -> io::Result<()> {
    let file = new.as_file();
    let now = file.metadata()?;
    if (now.uid(), now.gid()) != (old.uid(), old.gid()) {
        fchown(file, Some(old.uid()), Some(old.gid()))?;
    }
    // The most that Linux allows, for the names and for each value.
    let mut names = vec![0; 1 << 16];
    let mut value = vec![0; 1 << 16];
    let size = match rustix::fs::listxattr(path, &mut names[..]) {
        Err(rustix::io::Errno::NOTSUP) => 0,
        other => other?,
    };
    for name in names[..size]
        .split(|&b| b == 0)
        .filter(|name| !name.is_empty())
    {
        let size = rustix::fs::getxattr(path, name, &mut value[..])?;
        rustix::fs::fsetxattr(file, name, &value[..size], XattrFlags::empty())?;
    }
    // Last, because changing the owner can clear some permissions.
    file.set_permissions(old.permissions())
}

fn write(file: &mut File, text: &Rope, bom: bool) -> io::Result<u64> {
    let mut hasher = DefaultHasher::new();
    let mut block = Vec::with_capacity(1 << 17);
    if bom {
        block.extend_from_slice(BOM.as_bytes());
    }
    for chunk in text.chunks() {
        block.extend_from_slice(chunk.as_bytes());
        if block.len() >= 1 << 16 {
            hasher.write(&block);
            file.write_all(&block)?;
            block.clear();
        }
    }
    hasher.write(&block);
    file.write_all(&block)?;
    Ok(hasher.finish())
}

fn save_in_place(
    path: &Path,
    text: &Rope,
    bom: bool,
    expected: &Fingerprint,
    store: Option<&Store>,
    fail: Fail,
) -> Result<Saved, SaveError> {
    let Some(store) = store else {
        return Err(io::Error::other("no folder for recovery copies").into());
    };
    let details = |contents| Details {
        path: Some(path.to_owned()),
        contents,
        bom,
        print: *expected,
    };
    let mut old = open_regular(path)?;
    fail(Step::KeepPrevious)?;
    let previous = store.keep_file(&details(Contents::Previous), &mut old)?;
    let result = (|| {
        fail(Step::KeepText)?;
        store.keep_new_text(&details(Contents::Text), text)
    })();
    let new_text = match result {
        Ok(copy) => copy,
        Err(error) => {
            store.remove(&previous);
            return Err(error.into());
        }
    };
    let clean_up = || {
        store.remove(&previous);
        store.remove(&new_text);
    };
    is_unchanged(path, expected).inspect_err(|_| clean_up())?;
    let file = OpenOptions::new().write(true).open(path);
    let mut file = file.inspect_err(|_| clean_up())?;
    let written = (|| {
        let hash = write(&mut file, text, bom)?;
        fail(Step::WriteInPlace)?;
        let length = text.len_bytes() + if bom { BOM.len() } else { 0 };
        file.set_len(length as u64)?;
        fail(Step::FlushInPlace)?;
        file.sync_all()?;
        Ok(Fingerprint::new(&file.metadata()?, hash))
    })();
    let error: io::Error = match written {
        Ok(print) => {
            clean_up();
            return Ok(Saved { print });
        }
        Err(error) => error,
    };
    let restored = fail(Step::Restore).and_then(|()| {
        let mut copy = store.open_contents(&previous)?;
        let mut file = OpenOptions::new().write(true).open(path)?;
        let length = io::copy(&mut copy, &mut file)?;
        file.set_len(length)?;
        file.sync_all()
    });
    match restored {
        Ok(()) => {
            clean_up();
            Err(error.into())
        }
        Err(_) => Err(SaveError::Damaged {
            error,
            copy: previous,
        }),
    }
}

#[cfg(test)]
mod tests;

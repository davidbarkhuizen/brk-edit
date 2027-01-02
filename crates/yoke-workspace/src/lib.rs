//! Files on disk: loading, safe saving, recovery copies, the workspace's folders,
//! and searching and replacing in all its files.

mod file;
mod recovery;
mod search;
pub mod tree;

pub use file::{
    Fingerprint, LARGEST, LoadError, Loaded, SaveError, Saved, create_folders, glance, is_free,
    is_writable, load, place, read, remove_folders, resolve, save, save_with_folders,
};
pub use recovery::{Contents, Copy, Details, Store, absolute_var};
pub use search::{
    CHANGED, FileMatches, LineMatch, NOT_UTF8, OpenText, Replace, Report, Rules, Search,
    SearchEvent, files, replace_files, replace_most,
};

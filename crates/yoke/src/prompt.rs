use std::collections::BTreeSet;
use std::path::PathBuf;

use yoke_core::Rope;
use yoke_tui::Field;
use yoke_workspace::tree::Kind;
use yoke_workspace::{Copy, Fingerprint};

use crate::approval::Approval;
use crate::command::{COMMANDS, Command, Keymap, Movement};
use crate::disk::Id;
use crate::export::{Format, Version};
use crate::llm::Tools;
use crate::tools::Asks;
use crate::tools::servers::Where;

/// What a prompt can lead to.
#[derive(Clone, Debug)]
pub enum Action {
    Run(Command),
    OpenFile(PathBuf),
    OpenBinary(PathBuf),
    EditAnyway(Id),
    /// Save over what is there now.
    Overwrite(Id, PathBuf, Fingerprint),
    Reload(Id),
    Save(Id),
    SaveAll,
    Discard(Id),
    Restore(Option<Id>, Copy),
    DeleteCopy(Copy),
    /// Carry out the replacements in the results panel.
    ReplaceInWorkspace,
    /// Run a command of the workspace tree on this item, whichever is chosen.
    Tree(Command, PathBuf, Kind),
    /// Move the first path into the folder that is the second.
    Move(PathBuf, PathBuf),
    Trash(PathBuf),
    DeleteForever(PathBuf),
    Theme(String),
    OpenDialog(PathBuf),
    ClearDialogs,
    /// Export the dialog in front, in one of its forms.
    Export(Format, Version),
    /// Write it over what is there now.
    OverwriteExport(PathBuf, Fingerprint, Rope),
    /// For the dialog in front.
    LlmServer(yoke_llm::Kind),
    /// The one with this number.
    RemoveAttachment(u64),
    /// Put what was pasted into the message box as text instead.
    PutAttachment(u64),
    LlmModel(String),
    LlmThinking(Option<String>),
    LlmTools(Tools),
    /// For all dialogs.
    Approval(Approval),
    /// About what the tools found in this dialog.
    Tools(Id, ToolAnswer),
    /// Whether the changes that a model proposes in this dialog are made.
    Edits(Id, bool),
    /// Whether programs of the model in this dialog may run there.
    Programs(Id, BTreeSet<Where>, bool),
    /// Whether this is sent to a third party, for a model in this dialog.
    Outside(Id, Asks, bool),
    /// Open an address in the browser.
    Browse(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolAnswer {
    Send,
    Always,
    Refuse,
}

pub enum Prompt {
    Open(PathField),
    SaveAs(Id, PathField),
    /// Asks where to save this text, which has no tab.
    ExportTo(Rope, PathField),
    /// Asks for a file to attach in this dialog.
    Attach(Id, PathField),
    Line(Field),
    Find(FindBar),
    Name(Naming, Field),
    /// Asks for the folder to move this to.
    Move(PathBuf, PathField),
    List(List),
    Menu(Menu),
    Choice {
        question: String,
        options: Vec<(char, &'static str, Action)>,
    },
}

impl Prompt {
    /// The path that it asks for, if it is about one.
    pub fn path_mut(&mut self) -> Option<&mut PathField> {
        match self {
            Self::Open(path)
            | Self::SaveAs(_, path)
            | Self::ExportTo(_, path)
            | Self::Attach(_, path)
            | Self::Move(_, path) => Some(path),
            Self::Line(_)
            | Self::Find(_)
            | Self::Name(..)
            | Self::List(_)
            | Self::Menu(_)
            | Self::Choice { .. } => None,
        }
    }

    /// Whether it asks to run or send something for a model, or to change files.
    /// Closing that changes nothing.
    pub fn is_about_tools(&self) -> bool {
        let Self::Choice { options, .. } = self else {
            return false;
        };
        matches!(
            options[..],
            [
                (
                    _,
                    _,
                    Action::Programs(..)
                        | Action::Tools(..)
                        | Action::Edits(..)
                        | Action::Outside(..)
                ),
                ..
            ]
        )
    }
}

pub struct FindBar {
    pub pattern: Field,
    pub replacement: Option<Field>,
    /// The replacement is being typed, not the pattern.
    pub second: bool,
    pub in_workspace: bool,
    /// Where to look from while typing.
    pub origin: usize,
}

/// What a name is wanted for.
#[derive(Clone, Debug)]
pub enum Naming {
    File(PathBuf),
    Folder(PathBuf),
    Rename(PathBuf),
}

pub struct PathField {
    pub field: Field,
    /// Names that could complete the path.
    pub names: Vec<String>,
}

impl PathField {
    pub fn new(label: &str, text: &str) -> Self {
        Self {
            field: Field::new(label, text),
            names: Vec::new(),
        }
    }

    /// Adds as much as all the names agree on.
    pub fn complete(&mut self, typed: &str, names: Vec<String>) {
        if self.field.text() != typed {
            return;
        }
        let Some(first) = names.first() else {
            self.names.clear();
            return;
        };
        let mut shared = first.as_str();
        for name in &names[1..] {
            let same = shared.char_indices().zip(name.chars());
            let end = same.take_while(|((_, a), b)| a == b).last();
            shared = &shared[..end.map_or(0, |((i, c), _)| i + c.len_utf8())];
        }
        let folder = typed.rfind('/').map_or(0, |i| i + 1);
        if shared.len() > typed.len() - folder {
            self.field.set(&format!("{}{shared}", &typed[..folder]));
        }
        self.names = if names.len() > 1 { names } else { Vec::new() };
    }
}

/// A list that typing narrows down.
pub struct List {
    pub field: Field,
    items: Vec<Item>,
    chosen: usize,
}

pub struct Item {
    pub title: String,
    pub note: String,
    pub action: Action,
}

impl List {
    pub fn new(label: &str, items: Vec<Item>) -> Self {
        Self {
            field: Field::new(label, ""),
            items,
            chosen: 0,
        }
    }

    pub fn palette(keys: &Keymap) -> Self {
        let item = |entry: &crate::command::Entry| Item {
            title: entry.title.to_owned(),
            note: keys.keys(entry.command),
            action: Action::Run(entry.command),
        };
        Self::new("Command", COMMANDS.iter().map(item).collect())
    }

    /// The items that match what was typed, best first.
    pub fn matching(&self) -> Vec<&Item> {
        let typed = self.field.text().to_lowercase();
        let mut found: Vec<_> = self
            .items
            .iter()
            .filter_map(|item| Some((rank(&item.title.to_lowercase(), &typed)?, item)))
            .collect();
        found.sort_by_key(|(rank, _)| *rank);
        found.into_iter().map(|(_, item)| item).collect()
    }

    pub fn chosen(&self) -> usize {
        self.chosen.min(self.matching().len().saturating_sub(1))
    }

    pub fn action(&self) -> Option<Action> {
        Some(self.matching().get(self.chosen())?.action.clone())
    }

    pub fn step(&mut self, down: bool) {
        self.chosen = step(self.chosen(), self.matching().len(), down);
    }

    pub fn typed(&mut self) {
        self.chosen = 0;
    }
}

pub struct MenuItem {
    pub name: &'static str,
    /// The shortcuts that do the same, or empty.
    pub keys: String,
    pub action: Action,
}

/// Actions for the item that was clicked.
pub struct Menu {
    /// Where the click was.
    pub at: (u16, u16),
    pub items: Vec<MenuItem>,
    pub chosen: usize,
    /// The first item shown, if there is no room for all.
    pub top: usize,
}

impl Menu {
    pub fn new(at: (u16, u16), items: Vec<MenuItem>) -> Self {
        Self {
            at,
            items,
            chosen: 0,
            top: 0,
        }
    }

    pub fn step(&mut self, down: bool) {
        self.chosen = step(self.chosen, self.items.len(), down);
    }
}

fn step(chosen: usize, len: usize, down: bool) -> usize {
    let movement = if down { Movement::Down } else { Movement::Up };
    movement.in_list(chosen, len, 1).unwrap_or(chosen)
}

/// Lower is better. None if the letters are not all there in order.
fn rank(title: &str, typed: &str) -> Option<usize> {
    if title.starts_with(typed) {
        return Some(0);
    }
    if title.split(' ').any(|word| word.starts_with(typed)) {
        return Some(1);
    }
    if title.contains(typed) {
        return Some(2);
    }
    let mut chars = title.chars();
    let mut letters = typed.chars().filter(|c| *c != ' ');
    let same_start = title.chars().next() == typed.chars().next();
    let found = letters.all(|t| chars.any(|c| c == t));
    found.then_some(if same_start { 3 } else { 4 })
}

/// `line` or `line:column`, counting from 1.
pub fn parse_line(text: &str) -> Option<(usize, usize)> {
    let mut numbers = text.trim().split(':').map(|n| n.trim().parse::<usize>());
    let line = numbers.next()?.ok()?;
    let column = match numbers.next() {
        Some(column) => column.ok()?,
        None => 1,
    };
    (line > 0 && column > 0 && numbers.next().is_none()).then_some((line, column))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_narrows_the_palette() {
        let mut list = List::palette(&Keymap::default());
        assert_eq!(list.matching().len(), COMMANDS.len());
        for (typed, expected) in [
            ("save a", "Save As"),
            ("to line", "Go to Line"),
            ("nxt", "Next Tab"),
            ("wrap", "Turn Soft Wrap On or Off"),
        ] {
            list.field.set(typed);
            assert_eq!(list.matching()[0].title, expected);
        }
        list.field.set("save");
        list.step(true);
        list.step(true);
        list.step(false);
        assert!(matches!(list.action(), Some(Action::Run(Command::SaveAs))));
        list.field.set("zzz");
        assert!(list.action().is_none());
    }

    #[test]
    fn paths_complete_as_far_as_is_certain() {
        let names = |n: &[&str]| n.iter().map(|n| (*n).to_owned()).collect();
        let mut path = PathField::new("Open", "a/b");
        path.complete("a/b", names(&["bär.rs", "bäz/"]));
        assert_eq!(path.field.text(), "a/bä");
        assert_eq!(path.names.len(), 2);
        // An answer to something typed earlier is ignored.
        path.complete("a/b", names(&["bcd"]));
        assert_eq!(path.field.text(), "a/bä");
        path.complete("a/bä", names(&["bäz/"]));
        assert_eq!(path.field.text(), "a/bäz/");
        assert!(path.names.is_empty());
    }

    #[test]
    fn line_numbers() {
        assert_eq!(parse_line(" 12 "), Some((12, 1)));
        assert_eq!(parse_line("12:3"), Some((12, 3)));
        for bad in ["", "x", "0", "1:0", "1:2:3", "-1"] {
            assert_eq!(parse_line(bad), None, "{bad}");
        }
    }
}

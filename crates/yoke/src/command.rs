//! Every action has a name. Shortcuts and the palette use this one list.

use std::collections::HashMap;

use yoke_core::Motion;
use yoke_tui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use yoke_tui::key_name;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Movement {
    Step(Motion),
    Up,
    Down,
    PageUp,
    PageDown,
}

/// How far a page goes: one row stays in sight.
pub fn page(height: usize) -> usize {
    height.saturating_sub(1).max(1)
}

impl Movement {
    /// Where this leads in a list, of which `height` rows are in sight. None
    /// if it means nothing in a list.
    pub fn in_list(self, chosen: usize, len: usize, height: usize) -> Option<usize> {
        let last = len.saturating_sub(1);
        let to = match self {
            Self::Up => chosen.saturating_sub(1),
            Self::Down => chosen + 1,
            Self::PageUp => chosen.saturating_sub(page(height)),
            Self::PageDown => chosen + page(height),
            Self::Step(Motion::LineStart | Motion::FileStart) => 0,
            Self::Step(Motion::LineEnd | Motion::FileEnd) => last,
            Self::Step(_) => return None,
        };
        Some(to.min(last))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    New,
    Open,
    Save,
    SaveAs,
    SaveAll,
    Reload,
    EditAnyway,
    Recover,
    NewDialog,
    OpenDialog,
    ClearDialogs,
    SendMessage,
    AddLine,
    StopReply,
    ChangeServer,
    ChangeModel,
    ChangeThinking,
    ChangeTools,
    ToggleEdits,
    TogglePrograms,
    ChangeApproval,
    ToggleYolo,
    LlmSettings,
    ShowSystem,
    Attach,
    AttachFile,
    RemoveAttachment,
    PutAttachment,
    CopyReply,
    CopyDialog,
    ExportDialog,
    OpenReply,
    CloseTab,
    Quit,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    SelectNext,
    CursorAbove,
    CursorBelow,
    Cancel,
    Newline,
    Indent,
    Outdent,
    DeleteLeft,
    DeleteRight,
    Move(Movement),
    Select(Movement),
    GoToLine,
    Palette,
    NextTab,
    PreviousTab,
    ToggleWrap,
    ToggleLineEnds,
    ChangeTheme,
    Redraw,
    Settings,
    Keys,
    Find,
    Replace,
    FindNext,
    FindPrevious,
    ReplaceAll,
    ToggleCase,
    ToggleWord,
    ToggleRegex,
    FindInWorkspace,
    ReplaceInWorkspace,
    StopSearch,
    CloseResults,
    NextPanel,
    TogglePreview,
    EdgeLeft,
    EdgeRight,
    EdgeMiddle,
    NarrowTree,
    WidenTree,
    UsualTree,
    ToggleTree,
    ToggleGit,
    RefreshTree,
    TreeNewFile,
    TreeNewFolder,
    TreeRename,
    TreeMove,
    TreeDelete,
    TreeCopyPath,
    TreeCopyRelativePath,
}

impl Command {
    /// Changes the text at the cursors, so must not run on read-only text.
    pub fn changes_text(self) -> bool {
        matches!(
            self,
            Self::Undo
                | Self::Redo
                | Self::Cut
                | Self::Paste
                | Self::Newline
                | Self::AddLine
                | Self::Indent
                | Self::Outdent
                | Self::DeleteLeft
                | Self::DeleteRight
        )
    }

    /// Acts on the text at the cursors.
    pub fn is_for_text(self) -> bool {
        self.changes_text()
            || matches!(
                self,
                Self::Copy
                    | Self::SelectAll
                    | Self::SelectNext
                    | Self::CursorAbove
                    | Self::CursorBelow
                    | Self::Cancel
                    | Self::Move(_)
                    | Self::Select(_)
            )
    }

    /// Its name in the palette.
    pub fn title(self) -> &'static str {
        let entry = COMMANDS.iter().find(|entry| entry.command == self);
        entry.map_or("", |entry| entry.title)
    }
}

impl Command {
    /// Means nothing for the message in a dialog.
    pub fn needs_file(self) -> bool {
        matches!(
            self,
            Self::Save
                | Self::SaveAs
                | Self::Reload
                | Self::EditAnyway
                | Self::Find
                | Self::Replace
                | Self::FindNext
                | Self::FindPrevious
                | Self::ReplaceAll
                | Self::TogglePreview
                | Self::EdgeLeft
                | Self::EdgeRight
                | Self::EdgeMiddle
        )
    }

    /// Shows or uses the text of the document.
    pub fn needs_text(self) -> bool {
        self.is_for_text()
            || matches!(
                self,
                Self::Find
                    | Self::Replace
                    | Self::FindNext
                    | Self::FindPrevious
                    | Self::ReplaceAll
                    | Self::GoToLine
            )
    }
}

pub struct Entry {
    pub command: Command,
    /// Used in the key binding file.
    pub name: &'static str,
    pub title: &'static str,
    pub keys: &'static [&'static str],
}

const fn entry(
    command: Command,
    name: &'static str,
    title: &'static str,
    keys: &'static [&'static str],
) -> Entry {
    Entry {
        command,
        name,
        title,
        keys,
    }
}

use Command as C;
use Motion::{FileEnd, FileStart, Left, LineEnd, LineStart, Right, WordLeft, WordRight};
use Movement::{Down, PageDown, PageUp, Step, Up};

pub const COMMANDS: &[Entry] = &[
    entry(C::New, "new", "New File", &["ctrl+n"]),
    entry(C::Open, "open", "Open File", &["ctrl+o"]),
    entry(C::Save, "save", "Save", &["ctrl+s"]),
    entry(C::SaveAs, "save-as", "Save As", &["alt+s"]),
    entry(C::SaveAll, "save-all", "Save All", &[]),
    entry(C::Reload, "reload", "Reload From Disk", &[]),
    entry(
        C::EditAnyway,
        "edit-anyway",
        "Edit Read-Only File Anyway",
        &[],
    ),
    entry(C::Recover, "recover", "Recover Unsaved Text", &[]),
    entry(C::CloseTab, "close-tab", "Close Tab", &["ctrl+w"]),
    entry(C::Quit, "quit", "Quit", &["ctrl+q"]),
    entry(C::Undo, "undo", "Undo", &["ctrl+z"]),
    entry(C::Redo, "redo", "Redo", &["ctrl+y"]),
    entry(C::Cut, "cut", "Cut", &["ctrl+x"]),
    entry(C::Copy, "copy", "Copy", &["ctrl+c"]),
    entry(C::Paste, "paste", "Paste", &["ctrl+v"]),
    entry(C::SelectAll, "select-all", "Select All", &["ctrl+a"]),
    entry(
        C::SelectNext,
        "select-next",
        "Select Word or Next Match",
        &["ctrl+d"],
    ),
    entry(
        C::CursorAbove,
        "cursor-above",
        "Add Cursor Above",
        &["alt+up"],
    ),
    entry(
        C::CursorBelow,
        "cursor-below",
        "Add Cursor Below",
        &["alt+down"],
    ),
    entry(C::Cancel, "cancel", "Return to One Cursor", &["esc"]),
    entry(C::Newline, "newline", "Insert Line Break", &["enter"]),
    entry(C::Indent, "indent", "Indent", &["tab"]),
    entry(C::Outdent, "outdent", "Remove Indent", &["shift+tab"]),
    entry(C::DeleteLeft, "delete-left", "Delete Left", &["backspace"]),
    entry(C::DeleteRight, "delete-right", "Delete Right", &["delete"]),
    entry(C::GoToLine, "go-to-line", "Go to Line", &["ctrl+g"]),
    entry(C::Find, "find", "Find", &["ctrl+f"]),
    entry(C::Replace, "replace", "Replace", &["ctrl+r"]),
    entry(C::FindNext, "find-next", "Find Next", &["f3"]),
    entry(C::FindPrevious, "find-previous", "Find Previous", &["f2"]),
    entry(C::ReplaceAll, "replace-all", "Replace All", &["alt+a"]),
    entry(
        C::ToggleCase,
        "toggle-case",
        "Find: Match Case On or Off",
        &["alt+c"],
    ),
    entry(
        C::ToggleWord,
        "toggle-word",
        "Find: Whole Word On or Off",
        &["alt+w"],
    ),
    entry(
        C::ToggleRegex,
        "toggle-regex",
        "Find: Regular Expression On or Off",
        &["alt+x"],
    ),
    entry(
        C::FindInWorkspace,
        "find-in-workspace",
        "Find in Workspace",
        &["alt+f"],
    ),
    entry(
        C::ReplaceInWorkspace,
        "replace-in-workspace",
        "Replace in Workspace",
        &["alt+r"],
    ),
    entry(C::StopSearch, "stop-search", "Stop Workspace Search", &[]),
    entry(
        C::CloseResults,
        "close-results",
        "Close Workspace Search Results",
        &[],
    ),
    entry(
        C::TogglePreview,
        "toggle-preview",
        "Show or Hide Markdown Preview",
        &["alt+p"],
    ),
    entry(
        C::EdgeLeft,
        "move-preview-edge-left",
        "Move Preview Edge Left",
        &[],
    ),
    entry(
        C::EdgeRight,
        "move-preview-edge-right",
        "Move Preview Edge Right",
        &[],
    ),
    entry(
        C::EdgeMiddle,
        "split-preview-in-half",
        "Split Preview in Half",
        &[],
    ),
    entry(C::NextPanel, "next-panel", "Move to Next Panel", &["f9"]),
    entry(C::NewDialog, "new-llm-dialog", "New LLM Dialog", &["alt+y"]),
    entry(C::OpenDialog, "open-llm-dialog", "Open LLM Dialog", &[]),
    entry(
        C::ClearDialogs,
        "clear-llm-dialog-logs",
        "Clear LLM Dialog Logs",
        &[],
    ),
    entry(C::SendMessage, "send-message", "Send Message", &[]),
    entry(
        C::AddLine,
        "add-line",
        "Add Line to Message",
        &["alt+enter"],
    ),
    entry(C::StopReply, "stop-reply", "Stop Reply", &[]),
    entry(
        C::ChangeServer,
        "change-llm-server",
        "Change LLM Server",
        &[],
    ),
    entry(C::ChangeModel, "change-llm-model", "Change LLM Model", &[]),
    entry(
        C::ChangeThinking,
        "change-llm-thinking",
        "Change LLM Thinking",
        &[],
    ),
    entry(C::ChangeTools, "change-llm-tools", "Change LLM Tools", &[]),
    entry(
        C::ToggleEdits,
        "toggle-llm-edits",
        "Allow or Stop LLM Edits",
        &[],
    ),
    entry(
        C::TogglePrograms,
        "toggle-llm-programs",
        "Allow or Stop LLM Programs",
        &[],
    ),
    entry(
        C::ChangeApproval,
        "change-llm-approval",
        "Change LLM Approval",
        &[],
    ),
    entry(
        C::ToggleYolo,
        "toggle-yolo-mode",
        "Turn Yolo Mode On or Off",
        &[],
    ),
    entry(
        C::Attach,
        "attach",
        "Attach Selection or File to LLM Dialog",
        &[],
    ),
    entry(
        C::AttachFile,
        "attach-file",
        "Attach File to LLM Dialog…",
        &[],
    ),
    entry(
        C::RemoveAttachment,
        "remove-attachment",
        "Remove Attachment…",
        &[],
    ),
    entry(
        C::PutAttachment,
        "put-attachment-in-message-box",
        "Put Attachment in Message Box",
        &[],
    ),
    entry(C::CopyReply, "copy-reply", "Copy Reply", &[]),
    entry(C::CopyDialog, "copy-dialog", "Copy LLM Dialog", &[]),
    entry(
        C::ExportDialog,
        "export-llm-dialog",
        "Export LLM Dialog",
        &[],
    ),
    entry(C::OpenReply, "open-reply", "Open Reply in a Tab", &[]),
    entry(C::LlmSettings, "llm-settings", "Open LLM Settings", &[]),
    entry(
        C::ShowSystem,
        "show-llm-system-prompt",
        "Show LLM System Prompt",
        &[],
    ),
    entry(
        C::ToggleTree,
        "toggle-tree",
        "Show or Hide Workspace Tree",
        &["f6"],
    ),
    entry(
        C::ToggleGit,
        "toggle-git",
        "Workspace Tree: Show or Hide .git",
        &[],
    ),
    entry(
        C::RefreshTree,
        "refresh-tree",
        "Workspace Tree: Refresh",
        &[],
    ),
    entry(
        C::NarrowTree,
        "narrow-tree",
        "Workspace Tree: Make Narrower",
        &[],
    ),
    entry(
        C::WidenTree,
        "widen-tree",
        "Workspace Tree: Make Wider",
        &[],
    ),
    entry(
        C::UsualTree,
        "reset-tree-width",
        "Workspace Tree: Usual Width",
        &[],
    ),
    entry(
        C::TreeNewFile,
        "tree-new-file",
        "Workspace Tree: New File",
        &[],
    ),
    entry(
        C::TreeNewFolder,
        "tree-new-folder",
        "Workspace Tree: New Folder",
        &[],
    ),
    entry(C::TreeRename, "tree-rename", "Workspace Tree: Rename", &[]),
    entry(C::TreeMove, "tree-move", "Workspace Tree: Move", &[]),
    entry(C::TreeDelete, "tree-delete", "Workspace Tree: Delete", &[]),
    entry(
        C::TreeCopyPath,
        "tree-copy-path",
        "Workspace Tree: Copy File Path",
        &[],
    ),
    entry(
        C::TreeCopyRelativePath,
        "tree-copy-relative-path",
        "Workspace Tree: Copy Relative File Path",
        &[],
    ),
    entry(C::Palette, "palette", "Command Palette", &["ctrl+p"]),
    entry(C::NextTab, "next-tab", "Next Tab", &["alt+right"]),
    entry(
        C::PreviousTab,
        "previous-tab",
        "Previous Tab",
        &["alt+left"],
    ),
    entry(
        C::ToggleWrap,
        "toggle-wrap",
        "Turn Soft Wrap On or Off",
        &[],
    ),
    entry(
        C::ToggleLineEnds,
        "toggle-copy-line-ends",
        "Copy with Linux or Windows Line Ends",
        &[],
    ),
    entry(C::ChangeTheme, "change-theme", "Change Theme", &[]),
    entry(C::Redraw, "redraw", "Redraw Screen", &[]),
    entry(C::Settings, "settings", "Open Settings", &[]),
    entry(C::Keys, "keys", "Open Key Bindings", &[]),
    entry(C::Move(Step(Left)), "left", "Move Left", &["left"]),
    entry(C::Move(Step(Right)), "right", "Move Right", &["right"]),
    entry(C::Move(Up), "up", "Move Up", &["up"]),
    entry(C::Move(Down), "down", "Move Down", &["down"]),
    entry(C::Move(PageUp), "page-up", "Move Up a Page", &["pageup"]),
    entry(
        C::Move(PageDown),
        "page-down",
        "Move Down a Page",
        &["pagedown"],
    ),
    entry(
        C::Move(Step(WordLeft)),
        "word-left",
        "Move Left a Word",
        &["ctrl+left"],
    ),
    entry(
        C::Move(Step(WordRight)),
        "word-right",
        "Move Right a Word",
        &["ctrl+right"],
    ),
    entry(
        C::Move(Step(LineStart)),
        "line-start",
        "Move to Start of Line",
        &["home"],
    ),
    entry(
        C::Move(Step(LineEnd)),
        "line-end",
        "Move to End of Line",
        &["end"],
    ),
    entry(
        C::Move(Step(FileStart)),
        "file-start",
        "Move to Start of File",
        &["ctrl+home"],
    ),
    entry(
        C::Move(Step(FileEnd)),
        "file-end",
        "Move to End of File",
        &["ctrl+end"],
    ),
    entry(
        C::Select(Step(Left)),
        "select-left",
        "Select Left",
        &["shift+left"],
    ),
    entry(
        C::Select(Step(Right)),
        "select-right",
        "Select Right",
        &["shift+right"],
    ),
    entry(C::Select(Up), "select-up", "Select Up", &["shift+up"]),
    entry(
        C::Select(Down),
        "select-down",
        "Select Down",
        &["shift+down"],
    ),
    entry(
        C::Select(PageUp),
        "select-page-up",
        "Select Up a Page",
        &["shift+pageup"],
    ),
    entry(
        C::Select(PageDown),
        "select-page-down",
        "Select Down a Page",
        &["shift+pagedown"],
    ),
    entry(
        C::Select(Step(WordLeft)),
        "select-word-left",
        "Select Left a Word",
        &["ctrl+shift+left", "alt+shift+left"],
    ),
    entry(
        C::Select(Step(WordRight)),
        "select-word-right",
        "Select Right a Word",
        &["ctrl+shift+right", "alt+shift+right"],
    ),
    entry(
        C::Select(Step(LineStart)),
        "select-line-start",
        "Select to Start of Line",
        &["shift+home"],
    ),
    entry(
        C::Select(Step(LineEnd)),
        "select-line-end",
        "Select to End of Line",
        &["shift+end"],
    ),
    entry(
        C::Select(Step(FileStart)),
        "select-file-start",
        "Select to Start of File",
        &["ctrl+shift+home"],
    ),
    entry(
        C::Select(Step(FileEnd)),
        "select-file-end",
        "Select to End of File",
        &["ctrl+shift+end"],
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    code: KeyCode,
    modifiers: KeyModifiers,
}

const NAMED: [(&str, KeyCode); 14] = [
    ("left", KeyCode::Left),
    ("right", KeyCode::Right),
    ("up", KeyCode::Up),
    ("down", KeyCode::Down),
    ("home", KeyCode::Home),
    ("end", KeyCode::End),
    ("pageup", KeyCode::PageUp),
    ("pagedown", KeyCode::PageDown),
    ("enter", KeyCode::Enter),
    ("esc", KeyCode::Esc),
    ("backspace", KeyCode::Backspace),
    ("delete", KeyCode::Delete),
    ("insert", KeyCode::Insert),
    ("space", KeyCode::Char(' ')),
];

impl Key {
    pub fn pressed(event: KeyEvent) -> Self {
        let mut code = event.code;
        // Caps Lock should not change a shortcut.
        if let KeyCode::Char(c) = code
            && event.modifiers != KeyModifiers::NONE
        {
            code = KeyCode::Char(c.to_ascii_lowercase());
        }
        Self {
            code,
            modifiers: event.modifiers,
        }
    }

    pub fn event(self) -> KeyEvent {
        KeyEvent::new(self.code, self.modifiers)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let bad = |why: &str| format!("\"{text}\" {why}");
        let lower = text.to_lowercase();
        let (before, name) = match lower.rsplit_once('+') {
            // The plus key itself.
            Some((before, "")) => (before.strip_suffix('+').unwrap_or(""), "+"),
            Some((before, name)) => (before, name),
            None => ("", lower.as_str()),
        };
        let mut modifiers = KeyModifiers::NONE;
        for modifier in before.split('+').filter(|m| !m.is_empty()) {
            modifiers |= match modifier.trim() {
                "ctrl" => KeyModifiers::CONTROL,
                "alt" => KeyModifiers::ALT,
                "shift" => KeyModifiers::SHIFT,
                _ => return Err(bad("has an unknown modifier: use ctrl, alt or shift")),
            };
        }
        let name = name.trim();
        let mut chars = name.chars();
        let code = if let Some((_, code)) = NAMED.iter().find(|(n, _)| *n == name) {
            *code
        } else if name == "tab" {
            if modifiers == KeyModifiers::SHIFT {
                KeyCode::BackTab
            } else {
                KeyCode::Tab
            }
        } else if let (Some(c), None) = (chars.next(), chars.next()) {
            KeyCode::Char(c)
        } else {
            let number = name.strip_prefix('f').and_then(|n| n.parse().ok());
            match number {
                Some(n @ 1..=12) => KeyCode::F(n),
                _ => return Err(bad("is not a key")),
            }
        };
        if let KeyCode::Char(c) = code {
            if modifiers.contains(KeyModifiers::SHIFT) {
                return Err(bad("cannot be told apart from the key without shift"));
            }
            if modifiers == KeyModifiers::NONE {
                return Err(bad("types a character: add ctrl or alt"));
            }
            if modifiers.contains(KeyModifiers::CONTROL) && matches!(c, 'h' | 'i' | 'j' | 'm' | '[')
            {
                return Err(bad("is Backspace, Tab, Enter or Esc in a terminal"));
            }
        }
        Ok(Self { code, modifiers })
    }

    pub fn name(self) -> String {
        key_name(self.event())
    }
}

/// Every default shortcut, in the order of the commands.
pub fn default_keys() -> impl Iterator<Item = Key> {
    let keys = COMMANDS.iter().flat_map(|entry| entry.keys);
    keys.map(|key| Key::parse(key).expect("the default keys are valid"))
}

/// Which command each key runs.
pub struct Keymap(HashMap<Key, Command>);

impl Default for Keymap {
    fn default() -> Self {
        Self::with(&[]).expect("the default keys are valid")
    }
}

impl Keymap {
    /// The defaults, except that each command named gets only the keys given.
    pub fn with(changes: &[(String, Vec<String>)]) -> Result<Self, String> {
        let changed = |entry: &Entry| changes.iter().find(|(name, _)| name == entry.name);
        for (name, _) in changes {
            if !COMMANDS.iter().any(|entry| entry.name == name) {
                return Err(format!("there is no command \"{name}\""));
            }
        }
        let mut keys = HashMap::new();
        for entry in COMMANDS.iter().filter(|entry| changed(entry).is_none()) {
            for key in entry.keys {
                keys.insert(Key::parse(key)?, entry.command);
            }
        }
        let mut chosen: HashMap<Key, &str> = HashMap::new();
        for entry in COMMANDS {
            for key in changed(entry).iter().flat_map(|(_, keys)| keys) {
                let parsed = Key::parse(key)?;
                if let Some(other) = chosen.insert(parsed, entry.name) {
                    return Err(format!("\"{key}\" is used for {other} and {}", entry.name));
                }
                keys.insert(parsed, entry.command);
            }
        }
        Ok(Self(keys))
    }

    pub fn command(&self, key: Key) -> Option<Command> {
        self.0.get(&key).copied()
    }

    /// The keys of a command, to show in the palette.
    pub fn keys(&self, command: Command) -> String {
        let keys = self.0.iter().filter(|(_, c)| **c == command);
        let mut names: Vec<_> = keys.map(|(key, _)| key.name()).collect();
        names.sort();
        names.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn names_and_default_keys_are_unique() {
        let names: HashSet<_> = COMMANDS.iter().map(|e| e.name).collect();
        assert_eq!(names.len(), COMMANDS.len());
        let count: usize = COMMANDS.iter().map(|e| e.keys.len()).sum();
        assert_eq!(Keymap::default().0.len(), count);
    }

    #[test]
    fn keys_can_be_changed() {
        let change = |name: &str, keys: &[&str]| {
            let keys = keys.iter().map(|k| (*k).to_owned()).collect();
            (name.to_owned(), keys)
        };
        let map = Keymap::with(&[change("save", &["Ctrl+W", "f5"]), change("open", &[])]).unwrap();
        let run = |key| map.command(Key::parse(key).unwrap());
        assert_eq!(run("ctrl+w"), Some(Command::Save));
        assert_eq!(run("f5"), Some(Command::Save));
        assert_eq!((run("ctrl+s"), run("ctrl+o")), (None, None));
        assert_eq!(run("shift+tab"), Some(Command::Outdent));
        assert_eq!(map.keys(Command::Save), "Ctrl+W, F5");

        for (changes, expected) in [
            (vec![change("sav", &[])], "no command"),
            (vec![change("save", &["ctrl+shift+s"])], "without shift"),
            (vec![change("save", &["ctrl+m"])], "Enter"),
            (vec![change("save", &["s"])], "add ctrl or alt"),
            (vec![change("save", &["cmd+s"])], "modifier"),
            (vec![change("save", &["f13"])], "not a key"),
            (
                vec![change("save", &["f5"]), change("open", &["f5"])],
                "used for",
            ),
        ] {
            let error = Keymap::with(&changes).err().unwrap();
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn every_default_key_is_checked() {
        let keys: Vec<Key> = default_keys().collect();
        assert_eq!(keys.len(), Keymap::default().0.len());
        let back_tab = KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT);
        assert!(keys.iter().any(|key| key.event() == back_tab));
    }

    #[test]
    fn movements_stay_inside_a_list() {
        let to = |movement: Movement, chosen| movement.in_list(chosen, 10, 4);
        assert_eq!((to(Up, 0), to(Up, 5)), (Some(0), Some(4)));
        assert_eq!((to(Down, 9), to(Down, 5)), (Some(9), Some(6)));
        assert_eq!((to(PageUp, 2), to(PageUp, 5)), (Some(0), Some(2)));
        assert_eq!((to(PageDown, 8), to(PageDown, 5)), (Some(9), Some(8)));
        assert_eq!(
            (to(Step(FileStart), 5), to(Step(LineEnd), 5)),
            (Some(0), Some(9))
        );
        assert_eq!(to(Step(Left), 5), None);
        // Nothing in it, or no room to show more than one row.
        assert_eq!(Down.in_list(0, 0, 4), Some(0));
        assert_eq!(PageDown.in_list(0, 10, 1), Some(1));
    }
}

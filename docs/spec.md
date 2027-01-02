# yoke: specification

yoke is a small, fast, LLM-integrated work environment for the Linux terminal, written in Rust. A user and a language model work there on the same files. It brings the feel of Sublime Text to the console: modeless editing, tabs, a workspace tree, strong search, multiple cursors, and settings kept in plain text files. It also previews Markdown, using placeholders for anything a terminal cannot show.

This document says what yoke does today, and has every requirement. Other documents have the rest:

| Document | Has |
|---|---|
| [Checks](checks.md) | How each requirement is tested, and the results |
| [Architecture](architecture.md) | How yoke is built, and why so |
| [Archive](archive/README.md) | The details and reasons of single features, as they were when each was built |

A feature that is only proposed has a document of its own, and comes here once it is built. The IDs of requirements never change, so that tests and issues can refer to them. Shortcuts are defaults, and can be changed.

## Scope

**Platforms.** Linux only.

**Terminals.** yoke supports Ptyxis, the default terminal in Ubuntu, with or without tmux, locally and over SSH. Other terminals that offer UTF-8, 256 colours and xterm-style key and mouse input will probably work, but are not tested. The light and dark themes use the 256-colour palette; the terminal theme uses the terminal's own 16 colours. The minimum size is 80 columns by 24 rows; in a smaller window it asks the user to enlarge it, but goes on working (EDIT-18).

**Out of scope:**

- macOS, Windows, and a graphical version
- The bare Linux console (without a terminal emulator)
- Images in the terminal, even where a terminal supports them
- Language servers and linter integration
- Third-party plugins that run inside the editor
- Git integration, debugger, integrated terminal
- Vim emulation
- Remote or collaborative editing
- WYSIWYG Markdown editing: preview is read-only
- Split panes, apart from the Markdown preview
- Compatibility with Sublime Text packages

## Files

| ID | Requirement |
|---|---|
| FILE-1 | Create an untitled buffer (`Ctrl+N`) |
| FILE-2 | Open a file by path prompt with completion (`Ctrl+O`), command line, or workspace tree; only regular files can be opened. On the command line, a folder opens as a workspace, and a path that does not exist opens an empty buffer that is created on save. Without a path, the [last location](#the-last-location) opens |
| FILE-3 | Save (`Ctrl+S`); an untitled buffer goes to Save As |
| FILE-4 | Save As (`Alt+S`), by path prompt, confirming before replacing an existing file; a path already open in another tab is refused |
| FILE-5 | Ask to save, discard or cancel when closing a modified buffer |
| FILE-6 | A failed save keeps the buffer modified, shows the error, and never loses the file's previous contents (see Saving) |
| FILE-7 | Detect changes made by other programs: reload if the buffer is unmodified, otherwise offer reload, overwrite or cancel. A reload is one undoable edit. If the file was deleted, keep the buffer and mark it modified. Check again just before saving, because file watching can miss changes |
| FILE-8 | Preserve the byte-order mark, line endings and final newline unless the user changes them |
| FILE-9 | Keep recovery copies of modified buffers, and offer them after a crash, a closed terminal or a lost connection |
| FILE-10 | Work as `$EDITOR`: open the given file, and exit when the user quits |
| FILE-11 | Restore the terminal to its normal state on normal exit, panic, `SIGHUP`, `SIGTERM` and `SIGINT` |
| FILE-12 | Close a tab (`Ctrl+W`) and quit (`Ctrl+Q`), applying FILE-5 to each modified buffer |
| FILE-13 | One buffer per file, identified by its resolved path: opening a file again goes to its existing tab, and renaming or deleting it in the tree updates that tab without losing unsaved text |
| FILE-14 | Save All, also offered when quitting with several modified buffers |

**Saving.** Write to a temporary file in the same folder, flush it to disk, then rename it over the original. Flush the folder too, so the rename survives a power cut. Follow symbolic links to the real file, and keep its permissions. New files get the user's default permissions.

If the user has no write permission on an existing file, the save fails with a message, even where a rename would succeed. A buffer is marked unmodified only if it has not changed since the save began.

A rename breaks hard links and can lose ownership or extended attributes. Where these cannot be preserved, or the folder is not writable, write in place instead. An in-place write first copies both the file's previous contents and the buffer to the recovery folder and flushes them to disk; if either copy fails, nothing is written. If the write then fails, the previous contents are restored, or the user is told where the copy is.

**Detecting changes.** Each buffer records a fingerprint of its file when it is loaded or saved: size, modification time, inode and a content hash. The file has changed if the size, time or inode differ and the hash confirms it. A file that does not exist is recorded as absent; if it exists when the buffer is saved, it counts as changed.

**Recovery copies.** These rules define FILE-9:

- Unsaved text is copied within 2 seconds of the last edit, at least every 10 seconds during continuous typing, before an in-place write, and on `SIGHUP`, `SIGTERM` and `SIGINT`. After a panic, a copy is attempted.
- Copies are stored under `$XDG_STATE_HOME/yoke` (by default `~/.local/state/yoke`), readable only by the user.
- Each copy records the file's fingerprint and the process that owns it: process ID, start time and boot ID. A copy is offered only when that process is no longer running.
- A copy is offered when its file is opened. Other copies are announced in the status bar at start-up and opened from the command palette, so they never delay `$EDITOR` use.
- The previous contents kept by an interrupted in-place write are offered in the same way.
- A copy is restored as a modified buffer, never straight to disk. If the file has changed since, the user is told.
- A copy is removed only after an explicit discard, or a successful save of the same buffer version that has been flushed to disk.

**Encoding.** The editor reads and writes UTF-8, with or without a byte-order mark. A file that is not valid UTF-8 opens read-only, with a message. The user can accept that the invalid bytes will be lost and edit it anyway. Files that look binary are not opened without confirmation.

**Line endings.** A line ends at LF or CRLF only. Existing endings are kept line by line, so an edit never rewrites the rest of a mixed file. New lines use the file's most common ending, or LF in a new file. In pasted text, CR, LF and CRLF all become that ending, because some terminals change line endings when pasting.

## Editing

| ID | Requirement |
|---|---|
| EDIT-1 | Modeless insertion, deletion and selection by keyboard and mouse |
| EDIT-2 | Undo and redo, grouped into sensible steps, kept after saving; both restore the cursors and selections (`Ctrl+Z`, `Ctrl+Y`) |
| EDIT-3 | Cut, copy and paste through the system clipboard (`Ctrl+X`, `Ctrl+C`, `Ctrl+V`); with nothing selected, cut and copy take the whole line; a paste is one undo step |
| EDIT-4 | Multiple cursors: `Ctrl+D` selects the word at the cursor, then adds the next match; `Alt+Up` and `Alt+Down` add one above or below. Typing, deleting, moving, selecting and the clipboard act at every cursor; each such edit is one undo step; cursors that meet are merged; `Esc` returns to one cursor. Copy joins the selections with newlines. If the text was copied from the same number of cursors, paste gives each cursor its own piece; otherwise every cursor gets all of it |
| EDIT-5 | Tabs for open files, with a marker for modified ones. `yoke` and its version come before them, unless that leaves no room for the current one |
| EDIT-6 | Line numbers, current-line highlight, soft wrap that can be turned on or off |
| EDIT-7 | Automatic indentation; tabs or spaces, detected per file |
| EDIT-8 | Syntax highlighting that never blocks typing |
| EDIT-9 | Unicode-correct cursor movement, and support for wide characters and emoji; widths follow `unicode-width`, and a terminal that disagrees must not corrupt the rest of the line |
| EDIT-10 | Command palette (`Ctrl+P`), and go to line (`Ctrl+G`) |
| EDIT-11 | Move by character, word, line and page, and to the start or end of the line or file; the same keys with `Shift` select, and `Alt+Shift+Left` and `Alt+Shift+Right` also select by word; Select All (`Ctrl+A`) |
| EDIT-12 | Scroll to keep the cursor visible, including sideways when soft wrap is off |
| EDIT-13 | Switch tabs from the keyboard (`Alt+Left`, `Alt+Right`) |
| EDIT-14 | Move between editor, tree, preview (or the messages of a dialog) and search results (`F9`); `Esc` does the first that applies: close a prompt or bar, stop a reply in a dialog, return to the editor, return to one cursor |
| EDIT-15 | Status bar with file name, modified marker, line and column, and messages |
| EDIT-16 | Show control characters as visible symbols, and never send them to the terminal; this applies to file names, search results and the preview too |
| EDIT-17 | A command that redraws the whole screen |
| EDIT-18 | In a window smaller than 80 by 24, the status bar asks the user to enlarge it, until the next key press; it asks again only after the window has been large enough |
| EDIT-19 | A right-click in the text opens a menu of actions for the text: Cut, Copy, Paste and Select All, as far as they apply |
| EDIT-20 | Paste is in that menu if there is text to paste, from the desktop's clipboard or copied in yoke. In the message box of a dialog it is always there, and the menu does not wait for the clipboard |
| EDIT-21 | A scroll bar on the right of the text shows which part is visible, unless all of it is; dragging its handle or clicking elsewhere on it scrolls, and leaves the cursor where it is. A line in the handle makes it visible without colours. With soft wrap its size is approximate |
| EDIT-22 | A paste has as many line ends as the text that was copied, also with tmux's paste command where yoke can ask that tmux |
| EDIT-23 | Text that is copied for other programs has Linux line ends (LF) or Windows line ends (CRLF), as the user chooses. Linux is the default. Pasting it in yoke gives the line ends of the file it goes to |
| EDIT-24 | Copying or cutting when there is nothing to copy says so, and keeps the clipboard |
| EDIT-25 | If a paste breaks off for 2 seconds, what has arrived is pasted, and yoke says so. The rest is dropped, and never read as keys. If its end never comes, keys work again after a pause |

[The editor menu specification](archive/spec-editor-menu.md) and [that of line ends and copying](archive/spec-clipboard.md) have the details.

**Clipboard.** Copying always sets the editor's internal clipboard. In a local session it also sets the desktop clipboard, and the copied text stays available after the editor exits where the desktop supports it. Over SSH it sends the text with the OSC 52 terminal sequence. Terminals do not confirm this, and Ptyxis and tmux's default settings ignore it, so the status bar says "copy sent to terminal" without claiming success. The documentation explains the tmux setting. To paste from the desktop over SSH, use the terminal's own paste command. If the desktop does not answer within a second, or has no text, `Ctrl+V` pastes what was last copied in yoke. The message box of a dialog has stricter rules (ATT-15).

Initial highlighting covers Rust, Python, JavaScript, TypeScript, JSON, TOML, YAML, HTML, CSS, shell and Markdown. Other files open as plain text.

## Find and replace in a file

| ID | Requirement |
|---|---|
| FIND-1 | Find bar (`Ctrl+F`) with results highlighted while typing |
| FIND-2 | Next and previous match (`F3`, `F2`), with a match count |
| FIND-3 | Options for case (`Alt+C`), whole word (`Alt+W`) and regular expression (`Alt+X`); a pattern matches within a single line |
| FIND-4 | Replace one (`Ctrl+R`, then `Enter`) or all (`Alt+A`); Replace All is one undo step |
| FIND-5 | Capture groups in regular-expression replacements |
| FIND-6 | An invalid expression shows an error in the find bar |

Patterns are those of the Rust `regex` family. They match in linear time, and have no look-around or backreferences.

## Find and replace in a workspace

| ID | Requirement |
|---|---|
| PROJ-1 | Search all workspace files (`Alt+F`), with the options in FIND-3 |
| PROJ-2 | Show results as they arrive, grouped by file; selecting one opens that line |
| PROJ-3 | Cancel a running search; a new search replaces the old one |
| PROJ-4 | Search hidden files, but never a `.git` file or folder; skip binary files and files ignored by Git |
| PROJ-5 | Search the unsaved contents of open buffers, not the version on disk; report files that are not valid UTF-8 as possibly incomplete |
| PROJ-6 | Replace in all workspace files (`Alt+R`): preview replacements, including capture groups (FIND-5), and exclude individual matches or files |

Replacing across files follows these rules:

- Nothing changes until the user confirms the preview.
- Files open in the editor are changed in their buffers and left unsaved, so undo works normally.
- Other files are saved in the way described under [Files](#files).
- Each unopened file is loaded again in the normal way and its matches are found afresh. Search positions are never applied to raw bytes.
- A file whose fingerprint changed after the search is skipped and reported. It is checked again immediately before the rename. For open buffers, the buffer version is checked instead.
- Read-only files and buffers, and unopened files that are not valid UTF-8, are skipped and reported.
- The final report lists the files that were changed, skipped or failed.

There is no single undo across unopened files, and the confirmation says so.

## Workspace

**The workspace** is the folder that is open.

| ID | Requirement |
|---|---|
| WORK-1 | yoke says *workspace* for the open folder: on the screen, in commands, in settings, to the model and in the documentation |
| WORK-2 | Old names in the settings are not read any more, and get the error for an unknown name ([why](archive/spec-workspace.md#4-a-breaking-change)) |
| WORK-3 | Dialogs whose files have the form of an older yoke are refused with a message that says so, and are not listed. Their files stay where they are until they are cleared (LLM-8) |
| WORK-4 | What Git ignores is not searched, not replaced in, and not reachable for a model |

The tree shows it in a side panel.

| ID | Requirement |
|---|---|
| TREE-1 | Open a folder as a workspace and show it in a side panel |
| TREE-2 | Expand and collapse folders, reading their contents only when needed |
| TREE-3 | Open files from the tree by mouse or keyboard |
| TREE-4 | Create, rename, move and delete files and folders; creating, renaming and moving never replace an existing item; delete goes to the system trash |
| TREE-5 | Reflect changes made outside the editor, automatically where the filesystem reports them, and through a refresh command |
| TREE-6 | Toggle the panel (`F6`) |
| TREE-7 | Right-clicking in the workspace pane opens a menu of actions for the item under the pointer, or for the workspace folder if there is none |
| TREE-8 | Drag a file or folder in the workspace pane onto another folder to move it there |
| TREE-9 | Move the chosen file or folder from the keyboard, with a **Workspace Tree: Move** command |
| TREE-10 | Copy the path of a file or folder, in full or relative to the workspace folder, from the menu or the palette |
| TREE-11 | Drag the right edge of the workspace pane, or move it with the palette. No keys by default. The pane keeps at least 10 columns, and what is beside it at least 20. The width is the same for all tabs and workspaces, and is the usual one again at the next start ([its specification](archive/spec-project-pane-edge.md)) |
| TREE-12 | The tree leaves out every file and folder called `.git`. **Workspace Tree: Show or Hide .git** changes that. No key by default ([its specification](archive/spec-hide-git.md)) |
| TREE-13 | The questions before deleting and moving say when the folder has a `.git` directly in it, or when yoke cannot tell. The Move command asks too in these cases |

[The workspace pane specification](archive/spec-project-pane.md) describes the menu and moving in detail.

Creating, renaming and moving use an operation that fails if the target exists, rather than checking first. If the filesystem cannot do this for a rename or a move, it is refused with a message.

If the trash is unavailable, permanent deletion needs a separate confirmation. The tree shows all files, including hidden and ignored ones, but `.git` only if the user wants it (TREE-12). It must not loop on symbolic links that point back to a parent folder. There is one workspace folder per window.

## The last location

| ID | Requirement |
|---|---|
| LAST-1 | yoke remembers the last location: the workspace that is open, or if none is, the file that was opened last. A new file counts once it is saved |
| LAST-2 | Started without a file or folder, yoke opens the last location. With one, it opens only what was given |
| LAST-3 | Files in a `.git` folder or a folder for temporary files, and yoke's own settings, are not remembered. Other programs give such files to an editor for a moment |
| LAST-4 | If the last location is not there any more or cannot be opened, yoke starts with an empty file and says why. It never creates the file or folder anew |
| LAST-5 | Opening the last location hides no other message of the start |
| LAST-6 | The location is kept with yoke's state, readable only by the user, and never in the settings |

Other tabs, cursors and open folders do not come back. [Its specification](archive/spec-last-location.md) has the reasons.

## Markdown preview

| ID | Requirement |
|---|---|
| MD-1 | Toggle a preview beside the source (`Alt+P`), or in place of it when the window is narrow |
| MD-2 | Render the supported elements listed below |
| MD-3 | Update the preview while typing without slowing the editor; it scrolls with the source |
| MD-4 | Open web links in the browser and relative file links in the editor; show the address when no browser is available |
| MD-5 | Show a placeholder for every unsupported element |
| MD-6 | Drag the edge between the source and the preview, or move it with the palette. No keys by default. Each side keeps at least 20 columns. The share is the same for all tabs, and is a half again at the next start |
| MD-7 | A scroll bar on the right of the preview shows which part is visible, unless all of it is. Dragging its handle, or clicking elsewhere on it, scrolls the preview. The text, its cursor and the focus stay as they are ([its specification](archive/spec-preview-scroll-bar.md)) |
| MD-8 | A preview that the user has scrolled keeps its place until the user scrolls the text, also when its width changes |

**Supported elements**

| Element | Appearance |
|---|---|
| Headings | Colour, weight and underline by level, since font size cannot change |
| Bold, italic, strikethrough | Terminal text styles; colour where a style is unavailable |
| Lists and task lists | Indented, with bullets, numbers or checkboxes |
| Block quotes | Vertical bar in the margin |
| Inline and fenced code | Distinct background |
| Tables | Box-drawing borders, with cell text wrapped to fit |
| Links | Underlined; `Tab` selects the next one, `Enter` opens it, and the address appears in the status bar when selected |
| Horizontal rules | Full-width line |

**Placeholders.** Anything else is replaced by a short, dimmed label that says what was left out:

| Element | Placeholder |
|---|---|
| Image | `[image: alt text (path)]` |
| Mermaid or other diagram block | `[diagram: mermaid]` |
| Mathematics | `[math]` |
| Block of HTML | `[html]` |
| Anything else not supported | `[unsupported: type]` |

- Placeholders never hide a parsing failure: content that is not recognised as Markdown appears as ordinary text.
- For HTML tags within a line, the tags are dropped and the text between them is kept.
- Images are never opened or downloaded.
- The source is always one key away, so a placeholder does not make content unreachable.

## Configuration

| ID | Requirement |
|---|---|
| CONF-1 | Settings and key bindings are TOML files under `~/.config/yoke/`, edited in the editor itself and applied on save |
| CONF-2 | An invalid file produces an error message, and the last valid settings stay in use |
| CONF-3 | The `theme` setting names a built-in theme (`terminal`, `dark`, `light`) or one of the user's own. Colours are set only in themes |
| CONF-4 | If there is no settings file when the editor starts, it creates one that sets every setting to its default |
| CONF-5 | A setting changed by a command in the app is also changed in the settings file. Nothing else in the file changes |
| CONF-6 | A theme file overrides selected colours of a built-in theme |
| CONF-7 | A command chooses the theme |
| CONF-8 | Soft wrap is on by default |
| CONF-9 | When the settings file changes on disk, every running editor applies it at once |
| CONF-10 | The setting `show-git` says whether the tree shows `.git`. It is `false` by default |

[The settings specification](archive/spec-settings.md) has the details.

## Launcher

| ID | Requirement |
|---|---|
| DESK-1 | `yoke --install-desktop` adds yoke with its icon to the user's apps, and `yoke --remove-desktop` takes it away. Both change only the launcher and the icon in the user's own folder for data, and need no root |
| DESK-2 | With Ptyxis, the window has yoke's name and icon in the dock. Without it, yoke starts in the default terminal, and the window has that one's icon |
| DESK-3 | Files offers yoke for text files and folders. Installing it does not make it the default for anything |
| DESK-4 | The launcher starts the program that wrote it, wherever that is, and is hidden if it is not there any more |

[The launcher's specification](archive/spec-launcher.md) says why. An icon needs a terminal that lets a window have another name, so a yoke that is started by typing `yoke` has the icon of its terminal.

## Keyboard and mouse

| ID | Requirement |
|---|---|
| KEY-1 | Every action with a default shortcut has at least one that works in all the [supported terminals](#scope) |
| KEY-2 | Every action is in the command palette, so none depends on a shortcut that a terminal might intercept |
| KEY-3 | The mouse can place the cursor, select text, scroll, switch tabs, use the tree and move the edges of the tree and the preview; every mouse action has a keyboard equivalent, if only in the palette |

Many terminals cannot distinguish `Ctrl+Shift+P` from `Ctrl+P`, treat `Ctrl+H` as Backspace and `Ctrl+M` as Enter, or keep some shortcuts for themselves. This is why some defaults differ from Sublime Text. Finding and replacing use `Ctrl` for the file and `Alt` for the workspace, because Ptyxis cannot tell `Ctrl+Shift+R` from `Ctrl+R` and keeps `Ctrl+Shift+F` for itself. kitty, for example, uses `Ctrl+Shift+Left` and `Ctrl+Shift+Right` for its own tabs, so selecting by word has a second shortcut (EDIT-11).

Holding `Shift` usually bypasses the editor's mouse handling and uses the terminal's own selection.

## Working over SSH

yoke can run on a remote machine, inside an SSH session, with or without tmux.

| ID | Requirement |
|---|---|
| SSH-1 | Every requirement here works over SSH and needs no desktop on the remote machine. Copying to the local desktop and opening web links depend on the user's terminal, as described in the Clipboard paragraph and MD-4 |
| SSH-2 | A shortcut whose bytes arrive up to 50 ms apart is still recognised, and never types stray text. `Esc` alone takes effect after that wait |
| SSH-3 | If the connection is lost, unsaved text is kept as a recovery copy (FILE-9) and the program exits |

## Dialogs with language models

A tab can hold a dialog with a language model, on the user's own [Ollama](https://ollama.com) server or on DeepSeek's paid service.

| ID | Requirement |
|---|---|
| LLM-1 | A dialog opens in a tab (`Alt+Y`), with a header, the messages so far, and a box for the next message |
| LLM-2 | `Enter` sends the message. A command adds a line break instead (`Alt+Enter`) |
| LLM-3 | The reply appears as it arrives, and the editor stays usable meanwhile, in this tab and in others |
| LLM-4 | `Esc` stops a reply at once, also while the server is silent |
| LLM-5 | Ollama and DeepSeek both work, with the same commands. A dialog can change server or model between messages |
| LLM-6 | The header shows the server, the model, thinking, how much of the context is used, and what is happening. It says `remote` if messages may leave the user's network |
| LLM-7 | Dialogs are kept in the user's state folder, one file each, named by the time they began. They can be opened again and continued |
| LLM-8 | **Clear LLM Dialog Logs** deletes them, after asking |
| LLM-9 | The selection, the current file, any other file, and long text or an image that is pasted can be attached to a message. Only what the user writes or attaches is sent, unless the user has turned on tools (TOOL-2) in that dialog |
| LLM-10 | A reply can be copied, or opened in a tab of its own, where any part of it can be selected |
| LLM-11 | The API key is never shown, logged, or written by yoke |
| LLM-12 | yoke makes no network request until a dialog needs one |
| LLM-13 | Any part of the messages can be selected and copied, by mouse or keyboard, and so can the whole dialog |
| LLM-14 | A tab in the messages of a dialog is copied as a tab |
| LLM-15 | Text copied from a dialog has no control characters except line ends and tabs |
| LLM-16 | A scroll bar on the right of the messages works like that of the preview (MD-7). At its end, the messages follow a reply as it arrives, unless the user has opened something to read (LLM-55). A selection stays as it is |
| LLM-17 | The messages keep their place when their width changes, and their end stays in sight if it was |
| LLM-18 | Every dialog begins with a system prompt that says which model it is, and where |
| LLM-19 | It does not change during a dialog, also when the dialog is opened again. Only the name of the model follows when the user changes that: the server has to read the dialog again then anyway |
| LLM-20 | The user can add instructions, in general and for single workspaces. A workspace cannot add any by itself |
| LLM-21 | The user can see exactly what is sent |
| LLM-22 | It is the same for every server, except for that name |

### Attachments

| ID | Requirement |
|---|---|
| ATT-1 | Files, images, and text that is pasted into the message box and has more than 2,000 characters or 20 lines, are attached to the message. Shorter text goes into the box. An image comes as a file, or by `Ctrl+V` after copying it in another program. Files come by being dragged into the terminal, by `Ctrl+V` after copying them in another program, or by path, with **Attach File to LLM Dialog…**. Pasting anywhere else stays as it is |
| ATT-2 | Each attachment has a row above the box, with its name, type and size, and what the model will get. It also says in which folder a file outside the workspace is, and where a link leads, if there is room for a useful part of that. The last 4 are shown, and how many more there are. If the dialog has fewer than 12 rows, one line names them all |
| ATT-3 | The model's server gets nothing of it before the message is sent |
| ATT-4 | If the content, or a part of it, is not sent, the row says so and why, and the model is told too |
| ATT-5 | Each attachment can be removed before sending: with a click on its `×`, with `Backspace` at the start of the box, which takes the last one, and with **Remove Attachment…** |
| ATT-6 | What was attached by pasting can be put into the box as text instead, with **Put Attachment in Message Box**. For a file, that is its path. Undo takes the text out of the box again, and the attachment does not come back |
| ATT-7 | `Ctrl+V`, the menu and the palette are enough. There is no default shortcut for attachments |
| ATT-8 | Whether a model takes images is asked of its server, in the same way for all. If it does not, or the server answers without saying it, no image is sent. This is decided once for each question, when that is sent |
| ATT-9 | The content of a file says what its type is. The name decides only whether a text is HTML, and whether a text with `%PDF-` in it is a PDF |
| ATT-10 | Only regular files are read, of at most 50 MB, or 5 MB for HTML and 20 MB for an image. An image has at most 40 million pixels. The editor stays usable meanwhile |
| ATT-11 | An image is sent without its metadata, such as the place where it was taken |
| ATT-12 | The dialog's file has all that was attached, as it is sent. It can be opened again and continued without the original files |
| ATT-13 | **Clear LLM Dialog Logs** deletes attachments with their dialogs |
| ATT-14 | It works over SSH, with the files of the machine where yoke runs |
| ATT-15 | A late answer of the clipboard never pastes something older into the message box, and never goes to the cursor |
| ATT-16 | The user can see all text that was sent: the row of an attachment in the messages opens. For an image, it has the format and the size in pixels |
| ATT-17 | How much all images of a dialog may have together is a setting, and the row of an image says how much is used |

**Limits.** A message has at most 10 attachments, with at most 256 KB of text together. This counts for every way of attaching. What is over that is not attached, and does not go into the box either. yoke says so. Only the paths of too many files stay as text.

**What the model gets of a file.** Its name, without the folder. Only a tab of the workspace, attached with **Attach Selection or File**, is named by its path there. Line ends and control characters in a name are replaced, so that it cannot look like other text. Text in UTF-8 is sent whole. Of a PDF and of HTML it gets the text, as the next paragraph says. Images have a paragraph of their own. Of anything else, such as an archive, only the name, the type and the size are sent. A file is taken as it is on disk, without what is not saved in a tab.

**PDF and HTML.** A tool server with the toolbox `pdf` turns them into text, with `read_pdf` and `read_html`. It gets the file as soon as it is attached, before the message is sent: the content, and the name without the folder. This happens only if `pdf` is `offer` or `open` in `llm.toml` at that moment, for the workspace that is open. Whether the tools of the dialog are on does not matter, as no model asks for it. The editor does not wait. The row says `reading …`, or `reading on NAME …` if the server is on another machine, for as long as the server needs. Removing the row or closing the dialog ends the call.

The model gets the whole text, with the notes of the server before it, such as `[pages 1-5 of 12]`. The row shows the first note, if there is more than the one that every file has. A PDF whose text is over what is left of the 256 KB is cut. The text begins with `[cut off after … characters]` then, and the row says it too. HTML that is too long is refused. If the box is off, no server has it, or the server cannot read the file, a PDF gives only its name, type and size, and HTML its source. The row says why. The model is told that there is no text, but hears nothing about servers. HTML from a tab, with **Attach Selection or File**, is always sent as its source.

**Images.** PNG, JPEG, GIF and WebP are known. An image is never sent as it is: yoke decodes it, turns it as its metadata say, makes it smaller if a side has more than 2048 pixels, and writes it again. An animation gives its first picture. A JPEG stays one, and anything else becomes a PNG. If that has over 1 MB and nobody can see through it, it becomes a JPEG too. Of a file that cannot be decoded, or has too many pixels, only the name, the type and the size are sent. The size of a file and its pixels are checked before decoding. An image from the clipboard has been decoded by then, so there the pixels are checked afterwards.

An image is part of the dialog, whatever its model takes. A request has all images of the dialog, each with the question that it was attached to, or none. The model is told which is which, such as `a.png: image 1 of this message`, or that it cannot see them. So a later model that takes images gets all of them. If a model without images follows one that takes them, yoke says so below the question.

While the server has not said whether the model takes images, a message stays in the box if there is an image in it or earlier in the dialog. If the server could not be asked, the row says so, and `Enter` asks again. What was decided for the last question counts until the server answers, if the server and the model are the same.

All images of a dialog have at most 10 MB together, in the form in which they are sent. `image-mb` in `llm.toml` changes that, from 1 to 100. It counts from the next image, in open dialogs too. A lower number takes nothing out of a dialog. Images of a question that failed count only if they are in the box again.

**Paths in a paste.** Terminals paste the path of a file that is dragged into them, so yoke cannot tell dragging from pasting. If what the terminal pastes into the message box is only absolute paths of files that are there and can be read, they are attached. Quotes, `\` and `file://` are understood. But a web page can make somebody copy another path than the one they saw. So a path stays text if a name in it begins with `.`, if Git ignores the file, or if it is below `/proc`, `/sys`, `/dev` or `/run`. This counts for the path as it was pasted, and for the real one behind links. yoke then names **Attach File**, which has no such rules. Neither have files that were copied in another program. A path that comes by `Ctrl+V` as text always stays text.

**The API key.** The file with yoke's key is never attached, in no way: not by command, not from a tab, and not by pasting. This also holds through links. A pasted path to it stays text.

**Slow disks.** Files are looked at and read on a thread of their own. If it takes more than a second to find out whether pasted paths are files, there is a row `paths → looking …`, and the editor can be used again. What turns out to be text after that stays a row, and never goes to the cursor. After 15 seconds, it counts as text. Reading may take 10 seconds for each file. Then it is given up, with those that were to be read after it. While a tool server works on a file, or yoke on an image, that clock stands still.

**Closing.** A dialog with text or an image that was pasted counts as not sent, also if its box is empty: closing its tab and quitting ask first. Files and selections do not count, as they exist elsewhere. Unlike text in the box, an attachment that was not sent is not kept for recovery after a crash.

**The share of the context.** Three characters are taken for one token. The row says `about 4%`, or `more than fits` if it and those above it need more than what is left. Without a known size of the context, it says nothing.

**The clipboard of the message box.** `Ctrl+V` waits for the desktop for a second, and holds back what is typed meanwhile. After that there is a row `clipboard → reading …`, and the editor can be used again. What comes then is attached, also if it is short. Files that were copied in another program come first, then text, and an image only if there is neither. Text is also attached if it comes in time when its box is not in front any more, or a question has come up. After 15 seconds, yoke gives up and says so. Removing the row, or closing the dialog, ends the wait too. While something is being read, `Enter` keeps the message. If the desktop has none of these, yoke says `nothing to paste here`. It pastes what was copied in yoke itself only if there is no desktop to ask, as over SSH.

The file has a line for each question, with its attachments. Each has its name, its type, its size, what became of it (`text`, `image` or `name only`), and a note if something is missing. An image has a line of its own after the question. If that line is missing, as after a power cut, the dialog still opens, and the model is told that the image was not kept.

### Interruptions

LLM-35 to LLM-40 are kept free for a proposal about the size of the context.

| ID | Requirement |
|---|---|
| LLM-35 | `> ` stands before the user's text in the message box of a dialog, and not in the messages |
| LLM-36 | It is not part of the text: it is not selected, copied, exported, kept or sent, and the cursor cannot go there |
| LLM-37 | The header says right after the server which share of the context the last request and its reply used, in per cent, also while the next reply arrives |
| LLM-38 | Nothing is guessed. Without a count or a known size there is no percentage. Only the share of an attachment that is not sent yet is an estimate, and says "about" |
| LLM-39 | The percentage never says 0%, nor 100% if there is room |
| LLM-40 | A dialog that no longer fits in the context is refused by the server, and does not lose its beginning without a word |
| LLM-41 | A completed step is never lost: not by an error, `Esc`, quitting, a crash, or a change of server or model. Whether it changed a file makes no difference |
| LLM-42 | `Enter` in the empty box goes on with an interrupted question that has completed steps, in the same round and with the same earlier messages, also after the dialog is opened again. If the settings of the question have changed, it begins a new round |
| LLM-43 | If the user writes something else instead, the completed steps go with it. The model is told that they are its own, why it was interrupted, and that they still count |
| LLM-44 | What yoke tells the model by itself is shown to the user, and stays the same in later requests |
| LLM-45 | A question without a completed step comes back to the box |
| LLM-46 | If the server cannot be reached, breaks off or is busy, yoke waits and asks again by itself. No tool is run again for that |
| LLM-47 | A failure that waiting cannot heal ends the round at once, and says why. After a wrong key, the key is read again for the next request |
| LLM-48 | Of a reply that broke off, nothing is sent and no call is run |
| LLM-49 | While yoke waits, the dialog says why, how often it has tried, and when it tries next. The user can try at once, or stop. The editor stays usable |
| LLM-50 | Waiting has no end of its own, but after 5 replies in a row that broke off, yoke stops, as each may cost money. A request with images also stops after 5 failures in a row once the server was reached, as the server may never take it. The message comes back to the box with its images, and yoke names `image-mb` if they may be too large |
| LLM-51 | All servers are treated the same. `--ask` waits too, for up to 10 minutes |

### Reading the thinking

| ID | Requirement |
|---|---|
| LLM-52 | Thinking has its own colour, `thinking` in a theme, for its row and its text |
| LLM-53 | Every piece of thinking has its row from its first character, and can be opened and closed while it grows. Until then its text passes by, and folds when the piece ends |
| LLM-54 | A piece that the user has opened, or scrolled up in while it grew, stays open until the user closes it, also after the piece, the step and the reply have ended |
| LLM-55 | While the user reads an opened piece, new output does not move the view. Only the user starts following again: with `End` or `Ctrl+End` in the messages, the scroll bar, the mark of LLM-56, a new message, or by closing the piece |
| LLM-56 | If the end of the messages is not in sight, the line above the message box says so. A click there goes to the end |
| LLM-57 | While yoke asks about a tool, the wheel scrolls the messages |
| LLM-58 | The header shows before the model how much credit is left, as money, if the server can say so. If the server says that it is not enough for requests, it shows `no credit` |
| LLM-59 | yoke asks for it when a dialog gets its server, and once when a question has ended in any way. Never on a timer, never again by itself, and never for `--ask` |
| LLM-60 | The last amount stays while a new one is asked for. If there is no good answer, nothing is shown |
| LLM-61 | Asking never delays or disturbs anything: no message, no failed reply, no waiting when quitting |
| LLM-62 | Amounts are shown as the server wrote them, without calculating. An answer with anything unexpected in it is not shown at all |
| LLM-63 | The amount is only in memory and on the screen: not in kept dialogs, exports, copies, requests or error texts |
| LLM-64 | A header that does not fit ends in `…` |

### Exporting

| ID | Requirement |
|---|---|
| LLM-23 | A dialog can be exported as one Markdown text, which opens in a tab of its own and can be saved from there, or as one HTML file, which is saved without a tab |
| LLM-24 | An export has every question and reply in order, says who wrote what, and marks replies that were cut off, stopped or failed |
| LLM-25 | Each format has two versions. The summary names attachments, with type and size, and tool calls, but has neither the texts of attachments, nor what tools found, nor thinking, nor the system prompt. The detail has all of these, and as HTML also the images. As Markdown it says that they are not included |
| LLM-26 | It does not depend on what is folded on screen |
| LLM-27 | No message can change how those after it are shown |
| LLM-28 | HTML in a message is shown as text, and control characters are replaced as in copied text (LLM-15) |
| LLM-29 | yoke adds nothing that says where the dialog was held: no address of a server, no path of the workspace |
| LLM-30 | Exporting changes neither the dialog nor its file, and sends nothing |
| LLM-31 | The HTML is a single file. It has no scripts, and showing it loads nothing from anywhere. Attached images are in the file itself |
| LLM-32 | The HTML can be read on narrow and wide screens, light and dark |
| LLM-33 | Nothing that a message contains is lost in the HTML. What cannot be shown as meant, such as a formula or a diagram, is shown as its source |
| LLM-34 | **Copy LLM Dialog** copies the text of the Markdown summary. While a reply arrives, it has what is there so far, marked as still arriving |

The details and reasons are in the specifications of [dialogs](archive/spec-llm-dialog.md), [the system prompt](archive/spec-llm-system-prompt.md), [interruptions](archive/spec-llm-recovery.md) and [the export](archive/spec-llm-export.md).

## Tools of a model

Tools let the model read the workspace, and propose changes to it.

| ID | Requirement |
|---|---|
| TOOL-1 | A model can list, read and search the files of the open workspace, through tools that change nothing, unless TOOL-11 allows it |
| TOOL-2 | Tools are off, ask or on, for each dialog. New dialogs start with what `llm.toml` says, which is off unless the user changes it |
| TOOL-3 | With `ask`, nothing that a tool found is sent before the user agrees, unless [yolo mode](archive/spec-llm-approval.md#4-yolo-mode) is on |
| TOOL-4 | Tools reach only files in the workspace folder that Git does not ignore, and never yoke's own settings or dialogs |
| TOOL-5 | The dialog shows each call, what it was for, how much it returned and, unfolded, exactly what was sent |
| TOOL-6 | `Esc` stops at once, also while a tool runs. The editor stays usable meanwhile |
| TOOL-7 | A call that fails, or makes no sense, gives the model an error that it can act on |
| TOOL-8 | A question ends by itself after a number of steps that the user can set (TOOL-79), and before the context overflows |
| TOOL-9 | Tools work the same with Ollama and DeepSeek, and a dialog can still change server or model |
| TOOL-10 | Calls and results are kept in the dialog's file, and a dialog that is opened again goes on with them |
| TOOL-11 | A model can propose to replace a piece of a file in the workspace, if the user has allowed changes in that dialog. They are not allowed unless `llm.toml` says so. The same holds for [creating files and replacing all of one](archive/spec-llm-create-file.md), which has TOOL-45 to TOOL-56 |
| TOOL-12 | Nothing changes before the user agrees, whatever the setting for tools is, unless yolo mode is on. All of the change is shown first |
| TOOL-13 | A change is made in a tab, as one undo step for each file, and [saved](archive/spec-llm-create-file.md#2-requirements), unless the file has unsaved text of the user. The tab in front, the cursor and what is being typed stay as they are |
| TOOL-14 | A change is made only to the text that it was shown for. If that has changed, the change is worked out and shown again, or fails |
| TOOL-15 | All changes of a step are made, or none |
| TOOL-16 | What the tools for reading cannot reach cannot be changed, and neither can the rules that say what that is |
| TOOL-17 | The model is told of every change that was made, also after its exchange was stopped or failed, while tools are on. This is part of LLM-41 |
| TOOL-29 | Every tool is in one toolbox. A model gets only the tools of open boxes |
| TOOL-30 | Each box is `off`, `offer` or `open`, in general and for single workspaces. Unless the user changes it, `workspace` is open, `time` is on offer, and all that need another program are off |
| TOOL-31 | The boxes of a dialog are those of the settings when it began. They cannot be chosen for a single dialog |
| TOOL-32 | A model sees the name and purpose of each box on offer, and can open one by a call. It never learns of a box that is off |
| TOOL-33 | A box can be open from the first question on, so that a server never has to read a dialog again because of it |
| TOOL-34 | An open box stays open until the dialog ends, also after a question that was stopped or failed, and when the dialog is opened again |
| TOOL-35 | The header names the open boxes besides `workspace`, and the messages show when a model opened one |
| TOOL-36 | Opening a box gives no permission. Tools ask the user as they would without boxes |
| TOOL-37 | The tools for the workspace are the box `workspace`. With it open and nothing on offer, a model gets these tools and no others |
| TOOL-38 | A dialog can have tools without a workspace: `workspace` is then left out, and the other boxes work |
| TOOL-39 | The tools for time use the clock and time zone of the computer that yoke runs on, and those for the current time always say the zone |
| TOOL-40 | A result that has nothing of the user's in it does not cause the question whether to send it |
| TOOL-41 | What goes to a third party, such as a question for an external model, is shown whole, and sent only after the user has agreed. What is sent is exactly what was shown. This holds for every call, whatever the setting for tools is, unless [yolo mode](archive/spec-llm-approval.md#4-yolo-mode) is on |
| TOOL-42 | The dialog shows that a box in it can send to a third party. It names that party from the first question on, when yoke knows the server, and in each question whether to send something |
| TOOL-43 | An answer from an external model is treated as text from a stranger |
| TOOL-44 | If the proxy does not run or fails, the model and the user are told why, and the dialog goes on. The proxy is a tool server now, so SRV-7 and SRV-11 say the same |
| TOOL-45 | A model can propose a new text file in the workspace, if the user has allowed changes in that dialog |
| TOOL-46 | Nothing is created before the user agrees, whatever the setting for tools is, unless yolo mode is on. The path and all of the text are shown first |
| TOOL-47 | Once the user agrees, the file is written to disk with the folders that it needs, and its tab comes to the front, unless yolo mode is on |
| TOOL-48 | `create_file` never replaces anything that exists, neither on disk nor in a tab |
| TOOL-49 | A file that the tools could not read if it existed cannot be created, above all one that Git ignores. Neither can one that says what they may read |
| TOOL-50 | The tools see a file that is only in a tab as they would if it were saved |
| TOOL-51 | Saving a new file in the workspace creates the folders that it needs |
| TOOL-52 | A model can propose to replace the whole text of a file that exists, if the user has allowed changes in that dialog and `edit_file` could change that file |
| TOOL-53 | Nothing is replaced before the user agrees, whatever the setting for tools is, unless yolo mode is on. The difference between the old and the new text is shown first |
| TOOL-54 | Only a file that the model has read in full in that dialog can be replaced, and only if its text is still the same |
| TOOL-55 | Once the user agrees, the text is replaced in the tab as one undo step, and saved |
| TOOL-56 | Once the user agrees, a change from `edit_file` is saved too. Only a file with unsaved text of the user is changed and not saved |
| TOOL-57 | A model can search a single file as well as a folder |
| TOOL-58 | A search by a model says which files it left out because they are binary, and which it could not search completely. It names them, or the first of them if there are many |
| TOOL-59 | If a search finds nothing because a pattern with a `\|` was taken literally, it is done again as a regular expression, and the model is told so. If the model has said that it is none, or it does not look like alternatives, the model is told how to search for them instead |
| TOOL-60 | A model can read all of a line, however long it is |
| TOOL-100 | A search by a model says how many lines it found, and if lines are shown only in part |
| TOOL-61 | A list of files says how large each is, and which are binary. A PDF counts as binary, for the user too |
| TOOL-62 | A model can read the text of a PDF in the workspace, page by page, if the box `pdf` is open. The box is off unless the user changes that |
| TOOL-63 | A page without text of its own is read by OCR |
| TOOL-64 | The result says for each page where its text came from, and that text from OCR may be wrong |
| TOOL-65 | A result that is cut says how to get the rest. All text of a page can be reached |
| TOOL-66 | yoke itself does not read the PDF. It sends the file only to the user's own yoke-web-service, which reads it in a sandbox and keeps nothing |
| TOOL-67 | If the service, a program or a language for OCR is missing, the model and the user are told, and what works without it goes on working |
| TOOL-68 | `read_pdf` reaches only what `read_file` could reach, and writes nothing to the workspace |
| TOOL-70 | A model can search the public web, and fetch a page by its address and get its text |
| TOOL-71 | Each search and each address is shown whole, and sent only after the user has agreed. What is sent is exactly what was shown. This holds whatever the setting for tools is, unless [yolo mode](archive/spec-llm-approval.md#4-yolo-mode) is on |
| TOOL-72 | Only public addresses are reached. The service sees to that, in yolo mode too |
| TOOL-73 | yoke sends the service nothing but the search or the address, and the email address if the user has set one (SRV-13): no name, no path, nothing of the dialog |
| TOOL-74 | What comes back is treated as text from a stranger |
| TOOL-75 | If something was cut off, left out, or not searched, the result says so, and how to get the rest |
| TOOL-76 | If the service does not run or fails, the model and the user are told why, and the dialog goes on |
| TOOL-77 | Each page names the address that it came from, so that the model can cite it |
| TOOL-78 | If the box `web` is off, it stays off in yolo mode |
| TOOL-79 | The user can set in `llm.toml` how many steps a question may have. It is 20 unless they do. It is the same for all servers and workspaces, and `--ask` uses it too |
| TOOL-80 | The user can set that there is no limit. yoke then has no limit on the count at all, and says nothing of one |
| TOOL-81 | A change counts for all dialogs, from their next question. A question that has begun keeps the limit that it began with |
| TOOL-82 | While a question runs, the header says how many steps it has made, and of how many if there is a limit |
| TOOL-83 | A dialog and its exports say after how many steps a question was stopped. This stays true when the setting changes, and when the dialog is opened again |
| TOOL-84 | The model is told once, a number of steps before the limit, how many are left. The user can set the number, which is 5 unless they do, or turn it off |
| TOOL-85 | The notice says that it is from yoke. Imitating it changes nothing that yoke does |
| TOOL-86 | After the limit, the model is told with the next message that it can use tools again |
| TOOL-87 | The tools that change files say that several calls in one reply build on each other, and that all are made or none |
| TOOL-88 | A text that a model writes into a file can be longer than a result. The limit is in the description of each such text, and the error says how to go on |
| TOOL-89 | A model can propose to move a text file to the trash, if the user has allowed changes in that dialog and `replace_file` could replace it. It never deletes for good |
| TOOL-90 | A file can be moved to the trash without having been read by the model. It goes only if its text is still the one that was shown |
| TOOL-91 | A file with unsaved text of the user is neither moved to the trash nor moved by a model |
| TOOL-92 | A model can propose to move a file to a place where it could create one. Nothing is ever replaced |
| TOOL-93 | Nothing is moved, to the trash or elsewhere, before the user agrees, whatever the setting for tools is, unless yolo mode is on. The question names it, and all of a text that goes is shown first |
| TOOL-94 | If one change of a step fails, files that it has moved are put back, and files that went to the trash are written again. If that is not possible, the user and the model are told what is where |
| TOOL-95 | A file that was moved to the trash does not stay in a tab, unless the user has typed in it meanwhile. A tab goes along with a file that is moved |
| TOOL-96 | A model can propose to add all of a text file to the end of another, or to a new one, without having read either. The added text begins on a line of its own, and gets the line ends of the file. All of it is shown |
| TOOL-97 | Files can be merged in one step: what goes to the trash after it was added is the text that was added |
| TOOL-98 | A search by a model shows each line once. If a long line has more matches than are shown, the result says in which one, and how many |
| TOOL-99 | A model that gives an argument that a tool does not have is told which ones it has |

### Tool servers

A tool server is a program of its own that has tools for a model, such as [yoke-web-service](https://github.com/davidbarkhuizen/yoke-web-service) for the web and PDF files. yoke needs no code for a new one. [Their interface](spec-tool-servers.md) says how the two talk.

| ID | Requirement |
|---|---|
| SRV-1 | A server describes its tools, and yoke offers them without code for that server |
| SRV-2 | A server says of each tool what it does with the user's data. If something is missing or unknown there, yoke does not offer the tool |
| SRV-3 | yoke uses a server's tools only if the user has turned on their box. A server cannot turn on anything itself |
| SRV-4 | A server can neither replace nor imitate a tool or box that yoke has, or that another server has |
| SRV-5 | yoke alone asks the user, reads the workspace, and cuts results. A server gets only the arguments of a call and the files named in it, with their paths in the workspace, or a file that the user attached, with its name only |
| SRV-6 | Only a client with the secret can use a server, and no web page can. yoke sends the secret only to a program of the user's |
| SRV-7 | Each error has a code, and a text that the model may see |
| SRV-8 | A call that changes something, or sends something to a third party, is never carried out twice because an answer was lost |
| SRV-9 | A server can keep a state for a dialog. It ends with the dialog, or if it is not used |
| SRV-10 | The tools of a dialog do not change while it is open, also if the server is replaced. A box whose server did not run is added once it does |
| SRV-11 | A server that does not run, or fails, stops neither yoke nor the dialog |
| SRV-12 | A server works in the same way on this machine and, by SSH, on another |
| SRV-13 | The user can set an email address once, in yoke, for all servers. They pass it on only to a third party whose rules ask programs for one, and only encrypted |
| SRV-14 | No program that a model has written runs on a server before the user has agreed to that in the dialog, unless [yolo mode](archive/spec-llm-approval.md#4-yolo-mode) is on. One answer holds for a server and its machine until the tab closes, and can be taken back. That stops what runs |

No server uses SRV-9 and SRV-14 yet, so they were tried only with a stand-in in the tests. SRV-12 was tried by hand on 1 January 2027, with yoke-web-service and yoke-query-proxy on another machine and [`tools/tool-servers-from`](../tools/tool-servers-from) between them: that program has its own tests, and yoke has no code for it.

Some are only proposed, and are not built: TOOL-18 to TOOL-28 in [tools for assembler](spec-llm-assembler-tools.md).

The details and reasons are in the specifications of [tools](archive/spec-llm-tools.md), [toolboxes](archive/spec-llm-toolboxes.md), [the first boxes](archive/spec-llm-first-boxes.md), [changes](archive/spec-llm-edits.md), [new files](archive/spec-llm-create-file.md), [the web](archive/spec-llm-fetch.md) and [PDF files](archive/spec-llm-pdf.md).

## Approval

Approval decides what a model may do without a question.

| ID | Requirement |
|---|---|
| APPR-1 | Every action of a model that can need approval is decided in one place. A new tool cannot get around it |
| APPR-2 | The decision is to allow, to refuse, or to ask the user |
| APPR-3 | Yolo mode is turned on and off with one command, for all dialogs. While it is on, no action of a model waits for the user |
| APPR-4 | While yolo mode is on, every dialog says so, where it cannot be missed |
| APPR-5 | Yolo mode takes away questions, not limits: what tools cannot reach without it, they cannot reach with it |
| APPR-6 | Each action says in the dialog, and in its file, who allowed it |
| APPR-7 | With yolo mode off and no classifier, the settings alone decide |
| APPR-8 | Approval is by the settings, by the classifier or by yolo mode, for all dialogs. The user can change it in the palette and in `llm.toml` |
| APPR-9 | The classifier is asked only where the settings would ask the user. It can never allow what is `off`, nor what tools cannot reach |
| APPR-10 | It answers allow, refuse or ask, with a reason. The user sees the reason. The model does not |
| APPR-11 | It gets the action as yoke knows it, whole. It does not get what the model wrote to explain it |
| APPR-12 | yoke stays usable while it decides, and `Esc` stops it |
| APPR-13 | If it fails or takes too long, the user is asked |
| APPR-14 | An answer counts only for exactly what it was given, and only while the settings still allow it |
| APPR-15 | The dialog and its file say what the classifier answered, also if it refused, or asked and the user then decided |
| APPR-16 | While the classifier is a stand-in, every dialog says so and names its answer. Nobody can take it for a check |
| APPR-17 | With the answer `ask`, everything is as with the settings alone, except for what the header, the question and the file say |

The details and reasons are in the specifications of [approval](archive/spec-llm-approval.md) and [the wiring for a classifier](archive/spec-llm-classifier.md).

## Speed and size

These are targets. [The checks](checks.md#quality-targets) have the measurements, and the machine that they were made on.

| Measure | Target |
|---|---|
| Start to an editable screen, run locally | under 50 ms |
| Key press to screen update written to the terminal, 95th percentile, in a highlighted 10 MB file with one cursor | under 16 ms |
| Open a 10 MB file | under 200 ms |
| Memory with one small file open | under 50 MB |
| Largest supported file | 100 MB, using under 3 times the file's size in memory just after opening |
| Longest supported line | 10 MB on a single line, editable but exempt from the key press target |
| Complete workspace search, 10,000 source files totalling 100 MB, already in the disk cache | under 500 ms |
| CPU use when idle | about 0%; redraw only on change |
| Release binary | under 20 MB |

The terminal adds its own delay, which the editor cannot control. Only changed cells are sent, which keeps the editor responsive over SSH.

Highlighting works at every supported file size, but lines over 100 KB are left uncoloured and the status bar says so. There is no Markdown preview of a text over 10 MB, and the status bar says so. Files over the supported size are refused with a message.

The first screen never waits for the terminal to answer a query, such as which features it supports. Some terminals do not reply, and `crossterm` can wait up to 2 seconds.

## Safety, privacy and accessibility

yoke collects no telemetry. It makes no network request unless the user starts an LLM dialog (LLM-12).

Everything works from the keyboard. Colour is never the only signal. Text size is set in the terminal. Full-screen terminal programs work poorly with screen readers, and yoke does not solve this.

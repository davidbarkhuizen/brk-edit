# Architecture

How yoke is built, and why so. What it does is in [the specification](spec.md).

## Structure

A Cargo workspace separates editing logic from the interface:

| Crate | Responsibility |
|---|---|
| `yoke-core` | Buffers, selections, edits, undo, in-file search. No interface or file access |
| `yoke-workspace` | File loading and saving, file tree, watching, workspace search |
| `yoke-syntax` | Highlighting, the parsed Markdown model, and Markdown and HTML for exports |
| `yoke-tui` | Terminal input, drawing, panels, preview, the messages of a dialog |
| `yoke-llm` | Asking language models |
| `yoke-test` | What the tests of several crates have in common: files, requests and stand-ins for tool servers. It is not in the program |
| `yoke` | The program: configuration, commands, dialogs, tools and wiring |

Four rules hold the design together:

1. **The interface thread never waits** for disk, search, parsing or another process. Background work reports back by message.
2. **Every action is a named command.** Shortcuts and the palette use the same list.
3. **Every edit is a transaction against a numbered buffer version.** Undo, highlighting and multiple cursors all rely on this.
4. **Background results carry the version they were computed from,** so stale results can be discarded or adjusted.

Text is stored in a rope, a tree structure that keeps edits fast at any file size. Background tasks can take cheap snapshots of it.

Our own crates forbid `unsafe` code.

## Interface toolkit

`ratatui` does layout and drawing, and `crossterm` terminal output and modes. `ratatui` is widely used, sends only changed cells, which keeps yoke responsive over SSH, and supplies basic building blocks. The editing area, tree, input fields and Markdown preview are our own: existing text-area widgets are not designed for multiple cursors, large files or incremental highlighting.

**yoke parses terminal input itself,** because of two problems of `crossterm` 0.29:

- Several terminals, including Ptyxis, send a sequence for `Shift+F3` that it mistakes for a cursor-position report. No default shortcut uses `F3` with a modifier key.
- Terminals send `Alt+S` as `Esc` followed by `s`. If the two arrive separately, it reports an `Esc` key press and then a typed "s", which would break SSH-2.

The first screen never waits for the terminal to answer a query, such as which features it supports. Some terminals do not reply, and `crossterm` can wait up to 2 seconds.

## Highlighting

yoke highlights with its own scanner, which reads one line at a time. All it carries from one line to the next is a small state, such as "inside a block comment", and it saves that state every 64 lines. To colour the screen it starts from the nearest saved state. After an edit it rescans only until the state matches what was saved before. Scintilla, Lite XL and micro work in a similar way.

The first prototype used `tree-sitter`, which builds a syntax tree of the whole file. That took about 40 times the file's size in memory, for detail that yoke does not use. `syntect` needs little memory but was too slow ([measurements](archive/m0-results.md)).

The cost is that yoke maintains its own language rules, and colours do not depend on the deeper structure of the code.

## Searching

In a file and in a workspace, the same `grep-regex` matcher is used, so both accept the same patterns and give the same results. In a file it runs line by line on a background snapshot, which avoids copying the whole file. This is why a pattern cannot span lines.

## Tool servers

Tools that need more than the workspace are not in yoke, but in [servers of their own](spec-tool-servers.md), with HTTP on `127.0.0.1`. The reasons:

- **They read what strangers wrote.** Pages and PDF files are taken apart in another process, and PDF files in a sandbox, and never in the one with your files and keys. Images are [the exception](#attaching-files)
- **They need much that an editor does not:** a parser for HTML, Poppler, Tesseract, a search engine. yoke stays one small program
- **Other programs can use them,** and they can change without a new yoke

yoke keeps what must not be left to a server: it asks the user, reads the files, cuts long results, and marks what is by a stranger. `tools/servers/info.rs` decides what of a server is offered, and `tools/servers.rs` finds and calls it. `tools/servers/contexts.rs` is for servers that keep a state for a dialog: a thread of its own makes, repeats, stops and ends it, so the interface never waits. Only quitting does, for half a second at most. `tools/servers/programs.rs` has where programs of a model may run. It is checked there before each call, whatever the dialog has asked. A server says itself what a tool does with data. yoke cannot check that, so a server is trusted like any program that the user installs, but only its boxes that the user turned on.

## Attaching files

`attach.rs` decides what is a path in a paste, whether a mere paste may attach it, and what the model gets of a file. It knows neither the dialog nor the screen, and runs on a thread. `app/dialog/attached.rs` has the rows, and how long each wait may take. What is read carries the number of its row, so an answer without a row is dropped. A PDF or HTML file goes from that thread to a tool server, with `Servers::convert`. Each row holds a flag that is raised when the row is dropped, so removing it or closing the dialog also stops the call. `convert` takes only a tool that reads a file and does nothing else, as nobody is asked. Why no server could be used is for the row, and not for the model. A file is opened without waiting, and the open file is asked whether it is a regular one.

`attach/image.rs` makes images anew, one at a time for all dialogs, as each needs much memory. **yoke decodes them in its own process,** although strangers may have made them. This was decided for these reasons:

- **Little of it is `unsafe` code.** The crates that decode PNG, GIF and WebP forbid it. The one for JPEG, `zune-jpeg`, uses it for the vector instructions of the processor, when it makes pixels of what was read. The part that takes the file apart has none. What all four share, for checksums and for copying pixels, has some too
- **The limits hold before decoding:** 20 MB for the file, and 40 million pixels by its header
- **A panic while decoding does not end yoke.** It makes an image that cannot be read

For an image from the clipboard, `arboard` decodes the PNG of the desktop, also in yoke, before yoke can count its pixels. There, only the limit of the crate `image` holds before decoding: 512 MiB of memory.

## Dependencies

The versions are in `Cargo.toml` and `Cargo.lock`. The minimum Rust version is 1.96, which the ripgrep libraries require.

| Purpose | Crate | Notes |
|---|---|---|
| Text storage | `ropey` | 1.x, as 2.0 is in beta. Without its default `unicode_lines` and `cr_lines` features, so lines are counted as ripgrep and compilers count them |
| Layout and drawing | `ratatui` | |
| Terminal output and modes | `crossterm` | |
| Character boundaries and widths | `unicode-segmentation`, `unicode-width` | |
| Markdown | `pulldown-cmark` | Without its HTML writer: [why](archive/spec-llm-export.md#how-it-is-made) |
| Search | `grep-regex`, `grep-matcher`, `memchr`, `ignore` | Libraries behind ripgrep. `ignore` finds the files that Git would track |
| File watching | `notify` | |
| System trash | `trash` | For TREE-4 |
| Desktop clipboard | `arboard` | Local sessions only, with the `wayland-data-control` and `image-data` features |
| Images | `image` | Only for PNG, JPEG, GIF and WebP |
| Copying by X11, also on GNOME | `x11rb`, `wl-clipboard-rs` | `arboard` uses them too, but refuses formats that it offers: see [that specification](archive/spec-clipboard.md) |
| System calls | `rustix` | Renaming without replacing, for TREE-4; file attributes, for FILE-6; waiting for terminal input |
| Temporary files | `tempfile` | |
| Settings files | `toml` | |
| Signals | `signal-hook` | Handling signals needs `unsafe` code, which ours cannot have |
| Asking servers of language models, and tool servers | `ureq`, `rustls` | `rustls` with `ring`, as its default makes the program 2 MB larger |
| Messages and files of dialogs | `serde_json` | |
| Dates and time zones | `jiff` | |

## Testing

[The checks](checks.md) list the tests of each requirement, and what is checked by hand. Beyond unit tests:

- **Editing:** random edits, after which undo must restore the original text.
- **Saving:** failures forced at each step, for both ways of saving (FILE-6).
- **Recovery:** the editor is killed while typing, two run at once, and a copy is restored over a file that has changed.
- **Markdown:** the CommonMark examples are checked against the parsed model, and against what an export makes of them.
- **Terminal:** snapshots of the screen, and runs in a pseudo-terminal for start-up, resizing, crashes, lost connections, and shortcuts whose bytes arrive 50 ms apart.
- **Dialogs:** a server inside the test. No test uses a key or the network.
- **Servers on another machine:** `tools/test_tool_servers_from.py`, with a stand-in for `ssh`. CI runs it.
- **Links in the documents:** `tools/check_links.py`, also in CI. It looks at files and headings of this repository, and not at the web.
- **Speed and memory:** `tools/measure.py`, against [the targets](spec.md#speed-and-size).

CI runs formatting, `clippy`, the tests, a build with the oldest supported Rust, and a check of the licences and vulnerabilities of dependencies on every pull request.

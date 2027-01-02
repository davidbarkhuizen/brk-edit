# yoke

A lightweight, fast, LLM-integrated work environment for the Linux terminal, written in Rust. Edit, search and preview the files of a workspace, and work on them together with a language model: on your own machine or network with Ollama, or with DeepSeek. Editing works as on the desktop: type to insert, `Shift` and the arrows to select, `Ctrl+S` to save.

## Quick install

For x86-64 Linux with glibc 2.39 or newer, as in Ubuntu 24.04:

```
curl -LO https://github.com/davidbarkhuizen/yoke/releases/download/v0.15.0/yoke-0.15.0-x86_64-linux.tar.gz
tar xzf yoke-0.15.0-x86_64-linux.tar.gz
mkdir -p ~/.local/bin
cp yoke-0.15.0-x86_64-linux/yoke ~/.local/bin/
```

Then run `yoke --version`. If it is not found, add `~/.local/bin` to your `PATH`. [Installing yoke](docs/install/README.md) has the other ways, how to update, and how to remove it.

## First steps

```
yoke                # open the last workspace or file again
yoke FILE...        # edit one or more files
yoke FOLDER         # open a workspace
```

`Ctrl+P` lists every command with its keys, `Ctrl+S` saves, `Alt+Y` opens a dialog with a language model, and `Ctrl+Q` quits.

## Documents

**Install**

| | |
|---|---|
| [Installing yoke](docs/install/README.md) | Download, build or copy it, update it, remove it |
| [An icon among your apps](docs/install/desktop-icon.md) | And yoke under "Open With" |
| [Connecting a language model](docs/install/language-models.md) | Ollama or DeepSeek |
| [Installing tool servers](docs/install/tool-servers.md) | For the web and PDF files |
| [Tool servers on another machine](docs/install/tool-servers-on-another-machine.md) | By SSH |

**Use**

| | |
|---|---|
| [Starting yoke](docs/guide/starting.md) | What it opens, and which files it can edit |
| [Main shortcuts](docs/guide/shortcuts.md) | |
| [Workspaces](docs/guide/workspaces.md) | The tree, and searching and replacing in all files |
| [Markdown preview](docs/guide/markdown-preview.md) | |
| [Settings](docs/guide/settings.md) | Also key bindings and themes |
| [Unsaved text](docs/guide/unsaved-text.md) | What happens to it if yoke is killed |
| [Line ends of copied text](docs/guide/line-ends.md) | |
| [Copying over SSH](docs/guide/copying-over-ssh.md) | |

**Language models**

| | |
|---|---|
| [Dialogs](docs/models/README.md) | Writing, waiting, and the size of the context |
| [Tools](docs/models/tools.md) | What a model may read and change |
| [Approval](docs/models/approval.md) | Yolo mode, and a classifier in place of you |
| [Toolboxes](docs/models/toolboxes.md) | Which tools a model has |
| [Tool servers](docs/models/tool-servers.md) | The web, PDF files, and what they do with your data |
| [Copying, exporting and reopening dialogs](docs/models/exporting.md) | |
| [Settings for language models](docs/models/settings.md) | Also instructions of your own |
| [Asking without the interface](docs/models/asking-from-the-shell.md) | `yoke --ask` |
| [Making local models faster](docs/llm-optimizations.md) | |

**Background**

| | |
|---|---|
| [What is new](docs/releases.md) | Each version, and [what to change after 0.1](docs/models/from-0.1-to-0.2.md) |
| [Development](docs/development/README.md) | The folders, and the checks that CI runs |
| [Architecture](docs/architecture.md) | |
| [Specification](docs/spec.md) | And [that of tool servers](docs/spec-tool-servers.md) |
| [Checks and their results](docs/checks.md) | |
| [Archive](docs/archive/README.md) | Details and reasons of single features, and the prototype |

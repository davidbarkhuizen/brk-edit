# What is new

Every feature in the [specification](spec.md) works. [The checks](checks.md) say what was tested, and how. The programs are [on GitHub](https://github.com/davidbarkhuizen/yoke/releases).

| Version | Day | |
|---|---|---|
| 0.17.0 | 2 January 2027 | Sends [images](models/README.md) to models that take them: copied in a browser, taken as a screenshot, or as files. yoke writes each one anew, without its metadata. [`image-mb`](models/settings.md#images) limits how much all images of a dialog have together |
| 0.16.0 | | Turns [attached PDF and HTML files](models/README.md) into text, if a [tool server](models/tool-servers.md) with the toolbox `pdf` runs and the toolbox is not off. Without one, a model gets only the name, type and size of a PDF, and the source of an HTML file |
| 0.15.0 | | [Attaches files](models/README.md) to a message: dragged into the terminal, copied in another program, or by their path. Long text that you paste is attached too, and no longer fills the box. Dialogs of older versions do not open any more: export them with the old version first |
| 0.14.0 | | Makes searching easier for models: fewer calls fail, and they are told when a long line is shown only in part |
| 0.13.1 | | A paste that stalls no longer types its rest, which could send a half message. The question about what tools found counts only that, and after a refusal the model still sees its own errors |
| 0.13.0 | | `Alt+P` shows or hides the [Markdown preview](guide/markdown-preview.md), instead of `F8` |
| 0.12.0 | | Shows in the top row of a dialog [how much credit is left](models/README.md#the-context-and-changing-the-model), if the server can say so, as DeepSeek can |
| 0.11.0 | | Shows the thinking of a model in a colour of its own. [What you open while a reply arrives](models/README.md#writing-and-waiting) stays open and in place, until you go on yourself. The mouse wheel works while yoke asks about a tool |
| 0.10.0 | 1 January 2027 | Sends files to [tool servers](models/tool-servers.md) with their paths in the workspace, so that a model can copy a whole project into a sandbox in one step. Needs web-tool-service 0.5.0 for PDF and HTML files: update both together |
| 0.9.0 | | Hides `.git` in the workspace tree, and says when a folder that you delete or move holds a Git repository. Can use [tool servers of another machine](install/tool-servers-on-another-machine.md) by SSH. Restart every running yoke: older ones refuse the new setting |
| 0.8.0 | | Asks once in each dialog before a [tool server](models/tool-servers.md) runs programs that the model has written |
| 0.7.0 | 31 December 2026 | Asks another model through a tool server like any other. Can use servers that keep a state for a dialog |
| 0.6.0 | | `Alt+Y` opens a new dialog, instead of `F4` |
| 0.5.0 | | Opens the last workspace or file again if you start it without one |
| 0.4.2 | | Tells a model when a search shows only a part of a long line, and which arguments a tool has |
| 0.4.1 | | Marks what you write only in the box at the bottom, no longer in the messages |
| 0.4.0 | | [An icon for your apps](install/desktop-icon.md) |
| 0.3.0 | | A model can move, delete and merge files |
| 0.2.6 | | Shows in per cent how much of the context a dialog fills, and marks what you wrote |
| 0.2.5 | | Keeps the work of a model when it is interrupted, waits for a server that is away, and lets you set how many steps a question may have |
| 0.2.4 | | A model can search the web and read pages and PDF files, by [tool servers](models/tool-servers.md) |
| 0.2.3 | | [Exports dialogs](models/exporting.md) as Markdown and HTML |
| 0.2.2 | | A place for [a classifier](models/approval.md#a-classifier-in-place-of-you) that approves in place of you, with a stand-in until there is a real one |
| 0.2.1 | | A model can create and replace files, and what you agree to is saved |
| 0.2.0 | 31 December 2026 | [Yolo mode](models/approval.md#yolo-mode), and workspaces in place of projects: see [what to change](models/from-0.1-to-0.2.md) |
| 0.1.9 | 30 December 2026 | Tells a model its name |
| 0.1.8 | | Shows its version in the top left |
| 0.1.7 | | Models can query another model |
| 0.1.6 | | Toolboxes for language models |
| 0.1.5 | | Can copy to browsers on GNOME |
| 0.1.4 | | Without the keys that moved the edges |
| 0.1.3 | | A movable edge for the workspace tree |
| 0.1.2 | | Scroll bars, and a movable edge for the preview |
| 0.1.1 | | Small fixes |
| 0.1 | 30 December 2026 | The first one |

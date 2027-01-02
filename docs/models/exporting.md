# Copying, exporting and reopening dialogs

## Copying

To copy a part of the messages, drag over it and press `Ctrl+C`, or right-click for a menu with **Copy** and **Copy All**. By keyboard, press `F9`, move with `Left` and `Right`, and select with `Shift` and the arrows. **Copy All**, or **Copy LLM Dialog** in the palette, takes the whole dialog as Markdown: the questions, the replies, and a line for each tool call. What the model thought and what tools found is not in it.

**Copy Reply** copies the last reply as Markdown, and **Open Reply in a Tab** opens it as text, exactly as it came. In what you copy from a dialog, control characters are replaced by the symbols that you see, as they could do harm in a terminal.

## Exporting

**Export LLM Dialog**, in the palette and in that menu, makes a document of the dialog, in one of four forms:

| | Summary | Detail |
|---|---|---|
| **Markdown,** to go on working with | Opens in a tab, and asks where to save it | The same |
| **HTML,** one file to read or pass on in any browser | Asks where to save it | The same |

The summary is what **Copy LLM Dialog** copies. The detail also has the system prompt, the thinking, the texts that you attached, and what each tool was asked and found. In the HTML these are folded. HTML in a message is shown as text, and the HTML file runs no scripts and loads nothing. The detail as HTML also has the images that you attached. The Markdown only names them.

Before you pass an export on:

- **The detail has whole files in it,** and your own instructions. Its name ends in `-detail`, and the summary leaves all that out. But a reply can quote a file, and that is in both. You see the Markdown in the tab before you save it, and the HTML only afterwards, so open it first.
- **Both are made from the dialog.** What you take out of the Markdown is still in the HTML. To pass on a shorter version, use the Markdown.
- yoke adds neither the address of your server nor the path of your workspace.
- A dialog is readable only by you, but an export has the usual rights of a new file. In a workspace, it can be committed to Git, and models with tools can read it.
- An image that a message links to can be loaded from the Markdown by the program that shows it, which tells its server so. The HTML only has a link to it.

## Dialogs from before

Dialogs are kept as you go, in `~/.local/state/yoke/dialogs/`, readable only by you. They include what tools read from your files. **Open LLM Dialog** in the palette lists them, those of the current workspace first. A dialog goes on with the server and model that it had, but tools that were `on` ask again. **Clear LLM Dialog Logs** deletes them all, after asking, except those that are open.

Dialogs whose files have the form of an older yoke are not listed, and cannot be opened. Their files stay until you clear them.

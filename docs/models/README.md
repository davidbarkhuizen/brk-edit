# Dialogs with a language model

| | |
|---|---|
| [Connecting a model](../install/language-models.md) | Ollama or DeepSeek, from the beginning |
| [Tools](tools.md) | What a model may read and change in your workspace |
| [Approval](approval.md) | Yolo mode, and a classifier in place of you |
| [Toolboxes](toolboxes.md) | Which tools a model has |
| [Tool servers](tool-servers.md) | The web, PDF files, and other programs |
| [Copying and exporting](exporting.md) | Also opening dialogs from before |
| [Settings](settings.md) | `llm.toml`, the key, and what the model is told |
| [Without the interface](asking-from-the-shell.md) | `yoke --ask` |
| [From 0.1 to 0.2](from-0.1-to-0.2.md) | What to change in old settings |

## Writing and waiting

`Alt+Y` opens a tab for a dialog with a model on DeepSeek or on your own [Ollama](https://ollama.com) server. Write in the box at the bottom. `Enter` sends, `Alt+Enter` adds a line, and `Esc` stops a reply. A question that was stopped or failed comes back to the box, and is not part of what is sent next.

**If the model had used tools for it, that work is kept.** Press `Enter` in the empty box, and the model goes on where it was. Or write something else: the finished steps go with your message, and a note from yoke says that they are the model's own. The note is a row under *You*. This holds after `Esc`, after an error, and when you open the dialog again later. To be rid of the steps, begin a new dialog.

**If the server cannot be reached, is busy, or breaks off a reply, yoke waits and asks again by itself,** after 2 seconds at first and then up to once a minute, for as long as it takes. The dialog says why, and when it tries next. `Enter` in the empty box tries at once, and `Esc` stops. No tool runs twice for this. After 5 replies in a row that broke off halfway, yoke stops, as DeepSeek may charge for each. With images in the dialog, it also stops after 5 other failures in a row, as the server may find them too large. A wrong key, missing credit or an unknown model end the question at once.

The row at the top names the server and the model. It says `remote` if messages leave your network, and `remote?` if that is not known. Only what you write or attach in dialogs is sent, unless you turn on tools.

**Attach Selection or File to LLM Dialog**, in the palette, takes what is selected in a file, or all of it, as it is in the tab. Use it in the file, or in the dialog for the file that you were in last.

**To attach any other file,** drag it into the terminal, or copy it in your file manager and press `Ctrl+V` in the box. Or run **Attach File to LLM Dialog…**, from the palette or the menu of the right button, and type its path. Over SSH, this is the way, and it means the files of the machine where yoke runs. The model gets the name without the folder, and the text. Of anything that is neither text in UTF-8 nor an image, it gets only name, type and size. A file that is hidden or that Git ignores cannot be dragged in: its path stays text. Attach it with the command.

**A PDF or HTML file is turned into text,** if [a tool server](tool-servers.md) with the toolbox `pdf` runs, and `pdf` is `offer` or `open` in `llm.toml`. The server gets the file as soon as you attach it, before you send the message. Its row says `reading on NAME …` if that is on another machine. To stop it, remove the row. Of a scanned PDF, the server may read only the first pages: the row says which. Without such a server, the model gets only the name, type and size of a PDF, and the source of an HTML file. The row says so. HTML that you attach from a tab always goes as its source.

**To attach an image,** attach its file, or copy the picture in a browser or with a screenshot tool and press `Ctrl+V` in the box. PNG, JPEG, GIF and WebP work, up to 20 MB and 40 million pixels. yoke writes each image anew: without its metadata, such as the place where a photo was taken, and with at most 2048 pixels a side. The row says what is sent. If the model takes no images, it says that too, and the model gets only the name. Images stay in the dialog, so a model that you choose later can see them.

Images are sent again with each question, so all images of a dialog may have 10 MB together. [`image-mb`](settings.md#images) changes that.

**Long text that you paste into the box is attached too,** if it has more than 20 lines or 2,000 characters. To have it in the box, run **Put Attachment in Message Box**, from the palette or the menu of the right button.

What is attached has a row above the box and goes with the next message. The row says what the model will get, and about how much of the context that needs. To remove an attachment, click on its `×`, press `Backspace` at the start of the box for the last one, or run **Remove Attachment…**. A message can have 10 attachments with 256 KB of text together. After sending, click on the row of an attachment in the messages to see its text. Images are not shown in the terminal. Export the dialog as HTML, in detail, to see them.

If the desktop's clipboard takes longer than a second, its row says `reading …`, and you can go on writing. What comes then is attached, also if it is short.

What the model thinks is in a colour of its own, below a row such as `▸ thinking: 1204 characters`. It passes by while it grows, and then folds into that row. Click on the row to show or hide it, or press `F9`, choose it with `Tab` and press `Enter`. This works while the model is still thinking too. What you open stays open until you close it.

Drag the bar on the right of the messages to scroll them. At the end, they follow a reply as it arrives. They stop when you scroll up or open a row, so that you can read in peace. `↓ more below`, above the box, says that the end is out of sight. Click on it to go there and follow again, or press `End` or `Ctrl+End` in the messages (`F9` takes you there). While yoke asks you about a tool, you can scroll the messages with the mouse wheel.

## The context, and changing the model

The top row also shows how much of the model's context the dialog fills: in per cent after the server, then in tokens. It says when the context is nearly full. There is no percentage before the first reply, or if the server does not say how large the context is. Ollama says so once the model is loaded, and `num-ctx` in the settings sets it. **Change LLM Server**, **Change LLM Model** and **Change LLM Thinking** in the palette are for the dialog in front. The new server gets the whole dialog with the next message.

With DeepSeek, the top row also shows how much credit is left, or `no credit`. yoke asks for it when you open a dialog and after each question. It can lag a little behind, and does not see what you use elsewhere until then. If DeepSeek does not answer, it is not there. It is only on the screen, and never kept.

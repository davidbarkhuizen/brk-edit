# Toolboxes

Tools come in toolboxes. If tools are on or set to `ask`, each box is `off`, on `offer`, so that the model can open it when it needs it, or `open` from the start:

| | | At first |
|---|---|---|
| `workspace` | List, read and search files, and propose changes | `open`, if a workspace is |
| `time` | The date and time, and sums with dates | `offer` |
| `external-llm` | Ask another model, brave.ai, which can search the web | `off` |

`[toolboxes]` in [the settings](settings.md) changes that, in general or for single workspaces. A dialog keeps the boxes that it began with, and those that the model opened. The top row names the open ones besides `workspace`. What `time` finds is sent without a question, as nothing of yours is in it.

**`external-llm` sends something to a third party.** So yoke shows you each question whole and asks, also with tools `on`, unless yolo mode is on: `w` sends it, `r` refuses, `Esc` lets you look first. Read it before you agree, as a file that the model has read can mislead it into putting something private there. yoke marks long strings without a space, which can be keys. The box is best left off in workspaces with secrets. While it is open, the top row says `external-llm: brave.ai`, from your first question on. What was sent is kept in the dialog, and the answer goes to the model without another question.

It belongs to [yoke-query-proxy](https://github.com/davidbarkhuizen/yoke-query-proxy), a [tool server](tool-servers.md) that you start yourself:

```toml
[toolboxes]
external-llm = "offer"
```

yoke finds it while it runs, and needs no address. If the top row says `external-llm: no server`, yoke-query-proxy does not run, or is too old. A section `[external-llm]` in your settings, which yoke 0.6.0 had, is an error: delete it.

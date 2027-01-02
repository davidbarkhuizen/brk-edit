# From 0.1 to 0.2

What was called a project is now a workspace. The old names are not read any more:

| | 0.1 | 0.2 |
|---|---|---|
| `llm.toml`, under `[toolboxes]` | `project = …` | `workspace = …` |
| `llm.toml` | `[[toolboxes.projects]]`, `[[prompt.projects]]` | `[[toolboxes.workspaces]]`, `[[prompt.workspaces]]` |
| Commands in the settings for keys | `find-in-project`, `replace-in-project` | `find-in-workspace`, `replace-in-workspace` |
| `--boxes`, `--offer` | `project` | `workspace` |

yoke names an old setting that it finds, and does not change your files. Dialogs from older versions are not listed, and cannot be opened. They stay on disk until you delete them, also with **Clear LLM Dialog Logs**.

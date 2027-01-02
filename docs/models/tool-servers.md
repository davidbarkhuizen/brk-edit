# Tool servers

Tool servers have toolboxes too. They are programs of their own, which you install and start, on the machine where yoke runs or [on another one](../install/tool-servers-on-another-machine.md). yoke-query-proxy, for `external-llm`, is one. [yoke-web-service](https://github.com/davidbarkhuizen/yoke-web-service) has two boxes, and [its README](https://github.com/davidbarkhuizen/yoke-web-service#install) says how to install, start and update it:

| | |
|---|---|
| `web` | Search the web, and fetch pages and PDF files |
| `pdf` | Read PDF files in the workspace, also scanned ones, and HTML files as text. Also turns those into text that you [attach to a message](README.md#writing-and-waiting) |

```toml
[toolboxes]
web = "offer"
pdf = "offer"
```

They are `off` until you write that in `llm.toml`, also in yolo mode. It counts for dialogs that begin afterwards, and at once for files that you attach. yoke finds a server that runs by itself, and needs no address.

- **Each search and each address is shown whole, and sent only if you agree,** as for `external-llm`. In yolo mode nobody asks. What a model puts there can have something private in it, and so can the address of a page that seems harmless. Leave `web` off in workspaces with secrets
- **What a page says is by a stranger.** It can be wrong, or mislead the model
- **A PDF goes to the server** without a question: on your own machine, or on [the one that you have connected](../install/tool-servers-on-another-machine.md). Its text goes to the model by the same rules as other files
- **A server gets the files that the model names, with their paths in the workspace.** It learns neither the name of the workspace folder nor what is above it
- **Search engines and sites see your network address**
- **Some servers can run programs that the model has written.** yoke asks before the first one in each dialog, and says on which machine, if it is another one: `x` allows it until the tab closes, and `r` refuses. **Allow or Stop LLM Programs** in the palette takes that back and stops what runs, or agrees in advance. In yolo mode nobody asks. The sandbox of the server is what protects you, not yoke. [debug-sandbox-service](https://github.com/davidbarkhuizen/debug-sandbox-service) is such a server: with its box `python`, a model can check, test and run Python programs

**`email = "me@example.com"`,** at the top of the settings, is for sites that refuse programs without an address to write to. yoke gives it to every tool server that you use. yoke-web-service passes it on only to Wikipedia and its sister sites and to the SEC, only by `https`. The model never sees it. It is not set unless you do.

| If something is wrong | |
|---|---|
| `web: no server` in the top row | The server does not run, is too old, or the name of the box is wrong. Start the server and ask again, in the same dialog |
| The model says that it has no such tool | The box was off when the dialog began: begin a new one. On `offer`, the model opens the box itself, and only then is it in the top row. If it does not, tell it to, or set `open` |
| The bottom row names a problem, such as a program that is not installed | It comes from the server, whose README says what to do |
| `no search engine answered` | See [the README of yoke-web-service](https://github.com/davidbarkhuizen/yoke-web-service#if-something-goes-wrong) |

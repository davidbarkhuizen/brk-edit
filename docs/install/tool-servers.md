# Installing tool servers

Tool servers are programs of their own, which give models more tools. You install and start them yourself. Each has its own instructions:

| | | |
|---|---|---|
| [yoke-web-service](https://github.com/davidbarkhuizen/yoke-web-service#install) | Searches the web, fetches pages, and reads PDF and HTML files | boxes `web` and `pdf` |
| [yoke-query-proxy](https://github.com/davidbarkhuizen/yoke-query-proxy) | Asks another model, brave.ai | box `external-llm` |

Then turn on the boxes that you want, in `llm.toml`. They count for new dialogs:

```toml
[toolboxes]
web = "offer"
pdf = "offer"
external-llm = "offer"
```

yoke finds a server that runs by itself, and needs no address. Read [what the servers do with your data](../models/tool-servers.md) first.

They can also run [on another machine](tool-servers-on-another-machine.md).

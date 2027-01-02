# Tool servers on another machine

If you have another computer with Linux that is on most of the time, the tool servers can run there, and need no memory here. `tool-servers-from` makes them appear on this one, by SSH. yoke uses them as if they ran here, and the servers stay closed to the rest of the network.

**On the other machine,** install and start the servers as their READMEs say. So that they also run while nobody is logged in there:

```
sudo loginctl enable-linger $USER
```

**Here:**

1. SSH has to work by a key and without a question: `ssh -o BatchMode=yes me@server.local true` says nothing. The machine has to be known already, so connect once by hand before. A key with a passphrase works only if `ssh-agent` is there for programs of `systemd`
2. Install the program, which needs Python and `ssh`, and start it now and with each login. Put your own name and machine in place of `me@server.local`:

```
mkdir -p ~/.local/bin ~/.config/systemd/user
curl -fLo ~/.local/bin/tool-servers-from https://raw.githubusercontent.com/davidbarkhuizen/yoke/main/tools/tool-servers-from
chmod +x ~/.local/bin/tool-servers-from
curl -fLo ~/.config/systemd/user/tool-servers-from@.service https://raw.githubusercontent.com/davidbarkhuizen/yoke/main/tools/tool-servers-from@.service
systemctl --user daemon-reload
systemctl --user enable --now tool-servers-from@me@server.local
```

3. Turn off the same servers here, as **one that runs here is always used first:** `systemctl --user disable --now searxng yoke-web-service`

The unit names yoke-web-service and yoke-query-proxy. For others, add their names to its line `ExecStart`.

**debug-sandbox-service does not need this.** It runs programs that a model has written, on a machine of its own, and has its own way to connect, with SSH certificates: [its guide](https://github.com/davidbarkhuizen/debug-sandbox-service/blob/main/docs/ssh.md). Both ways can run side by side.

| | |
|---|---|
| What is connected? | `journalctl --user -u 'tool-servers-from@*'` |
| `a server with this name runs here` | Stop the one here, if you want that of the other machine |
| `port … is not free here` | Each port is the same on both sides. Stop what has it here, often the same server |
| `does not run on …` | Start the server there |
| `no connection` | It tries again by itself, at least once a minute. Meanwhile yoke says `no server`, and the rest goes on |
| Go back to servers here | `systemctl --user disable --now tool-servers-from@me@server.local`, and start those here again |

- **PDF and HTML files that a model reads from your workspace go to that machine,** encrypted, with their paths in the workspace. yoke does not ask, as for a server here. So use only a machine that you control
- Searches and pages are then fetched from there

# Installing yoke

yoke runs on Linux only. There are four ways to get it, and one is enough:

| | For |
|---|---|
| [Download](#download) | x86-64 with glibc 2.39 or newer, as in Ubuntu 24.04 |
| [Build from GitHub](#build-from-github) | Other processors, older systems, or the newest code |
| [Build from a checkout](#build-from-a-checkout) | Changing the code as well |
| [Copy the program](#copy-the-program) | A machine without Rust, such as a server |

Afterwards: [check it](#check-it), and then [an icon among your apps](desktop-icon.md), [a language model](language-models.md) or [tools for the web and PDF files](tool-servers.md), as you like.

## Download

`ldd --version` shows which glibc you have.

```
curl -LO https://github.com/davidbarkhuizen/yoke/releases/download/v0.16.0/yoke-0.16.0-x86_64-linux.tar.gz
tar xzf yoke-0.16.0-x86_64-linux.tar.gz
```

The other file of the release says whether the download is whole. This has to answer `OK`:

```
curl -LO https://github.com/davidbarkhuizen/yoke/releases/download/v0.16.0/yoke-0.16.0-x86_64-linux.tar.gz.sha256
sha256sum -c yoke-0.16.0-x86_64-linux.tar.gz.sha256
```

Then put the program where your shell finds it:

```
mkdir -p ~/.local/bin
install yoke-0.16.0-x86_64-linux/yoke ~/.local/bin/
```

**To update,** do the same with the newest version from [the releases](https://github.com/davidbarkhuizen/yoke/releases). `install` also replaces a yoke that is open.

## Build from GitHub

This needs [Rust](https://rustup.rs) 1.96 or newer, git and a C compiler (`build-essential` on Debian and Ubuntu). It builds the newest code. Run it again to update. For the release, add `--tag v0.16.0`.

```
cargo install --locked --git https://github.com/davidbarkhuizen/yoke yoke-interface
```

The package is called `yoke-interface`, and the command is `yoke`. Do not run `cargo install yoke`: on crates.io that name belongs to another library. If you installed yoke while its package was still called `yoke`, run `cargo uninstall yoke` first.

## Build from a checkout

```
git clone https://github.com/davidbarkhuizen/yoke
cd yoke
cargo install --locked --path crates/yoke
```

**To update,** run `git pull` and the last command again.

## Copy the program

It is a single file. The other machine needs the same processor type and a glibc at least as new as the build needs: 2.39 (as in Ubuntu 24.04) if built on a current system. `ldd --version` shows what it has.

```
ssh HOST mkdir -p .local/bin
scp ~/.cargo/bin/yoke HOST:.local/bin/
```

To pass it on with its licences, `python3 tools/package.py` in a checkout makes an archive in `target/package`, for x86-64 only.

## Check it

```
yoke --version
yoke --check
```

The second one checks the keys, the mouse and the clipboard of your terminal. If the command is not found, add `~/.cargo/bin`, or `~/.local/bin` if you downloaded or copied it, to your `PATH`.

After an update, a yoke that is open stays the old one until you start it again. [What is new](../releases.md) says what each version brought, and [what to change](../models/from-0.1-to-0.2.md) if you come from 0.1.

## Remove it

1. `yoke --remove-desktop`, if you have the icon
2. `cargo uninstall yoke-interface` if you built it, or delete `~/.local/bin/yoke`

Your settings stay in `~/.config/yoke/`, and your dialogs and unsaved text in `~/.local/state/yoke/`. Delete these folders too if you want none of that.

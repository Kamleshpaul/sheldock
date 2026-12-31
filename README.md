<p align="center"><img src="docs/icon.png" width="112" alt=""></p>
<h1 align="center">Sheldock</h1>
<p align="center">SSH hosts and terminals in one native window, with completion as you type. For Mac and Windows.</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/light.png">
    <img src="docs/dark.png" width="860" alt="Sheldock with coloured tiles for each host on the left, a terminal, and suggestions for a half-typed docker command">
  </picture>
</p>

## Features

- **Your hosts in one place.** Add, edit and search them, or type `user@host` to connect right away. Hosts in `~/.ssh/config` are listed too.
- **Completion from the machine you're on.** History, folders, commands, git branches, containers and services, as grey text and a list. Nothing is installed on the host.
- **Go anywhere by name.** ⌃Tab lists your sessions and hosts: type to search, Return to go.
- **Tabs.** Several hosts and local shells at once, with a notice and a Reconnect button when one drops.
- **Menu bar item** (the tray, on Windows). Jump to a session or connect to a host from anywhere. Closing the window keeps sessions running.
- **Saved passwords** (Mac only). Kept in the Keychain, never in a file. They log you in, and can be copied unseen for `sudo`.
- **Ports.** See which program is using each port on your computer, and end it after confirming. On a Mac, that's the programs you're running, not the system's own.
- **Resources.** CPU, memory, GPU, network, disk and storage as they're used, with the busiest processes.
- **Light and dark themes.** Follows the system, or pick one.
- **Plain `ssh` underneath.** Your keys, agent, `known_hosts` and config all apply. A password is only kept if you save it.

## Install

Get the latest from [Releases](https://github.com/Kamleshpaul/sheldock/releases), or build it.

### On a Mac

You need macOS 13 or later, Xcode's command line tools and [Rust](https://rustup.rs) 1.99 or later.

```sh
git clone https://github.com/Kamleshpaul/sheldock.git
cd sheldock
scripts/bundle.sh
open dist/Sheldock.app
```

Drag `dist/Sheldock.app` into Applications to keep it. The first build compiles Rune too, so it takes a few minutes.

### On Windows

You need Windows 10 (1809) or later with its OpenSSH Client, Visual Studio's C++ build tools and [Rust](https://rustup.rs) 1.99 or later.

```sh
git clone https://github.com/Kamleshpaul/sheldock.git
cd sheldock
cargo build --release
target\release\sheldock.exe
```

Windows support is new, and has one limit: Windows' OpenSSH can't share a connection, so on a remote host completion knows common commands and what you've run in that session, but not the host's own files or history. In a local PowerShell it knows those too.

## Keys

| | |
|---|---|
| ⌃Tab or ⌘P | Go to a session or host: type to search, ⌃Tab or ↑ ↓ to move, Return to go |
| Tab | Take the chosen suggestion, or the first |
| → | Take the grey text (⌥→ takes one word) |
| ↓ ↑ | Choose in the list |
| Esc | Hide the list |
| ⌘T ⌘N | Local shell, add host |
| ⌘W, ⌘1–9, ⇧⌘[ ] | Close and switch sessions |
| ⌘B | Collapse or expand the side panel |
| ⌘K, ⌘+ ⌘− ⌘0 | Clear, text size |

On Windows, ⌘ with a letter is Ctrl+Shift with it, so Ctrl+C and the rest still reach the shell. Ctrl+C copies when something is selected.

You type at the shell's own prompt, and suggestions open beside the cursor. Every other key goes to the shell or the program that's running, so ↑, ⌃R, menus, vim and password prompts work as in any terminal.

## Theme

The sun or moon above the host list switches between light and dark. **View › Match System Theme** goes back to following the system. Programs that ask the terminal for its background colour get the real one.

## What it reads and writes

| | |
|---|---|
| `~/Library/Application Support/Sheldock/`, or `%APPDATA%\Sheldock` | Hosts you add, and the theme. Readable only by you. |
| `~/.ssh/config` | Read, never written |
| `~/.sheldock/` | Control sockets for open sessions (Mac only) |
| On a host | Over the session's own connection: the shell's folder, file names, `PATH`, shell history, branches, containers, services. Kept in memory only. |

Sheldock itself sends nothing anywhere else: no telemetry, no update check.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). To report a security problem, see [SECURITY.md](SECURITY.md).

## License

[MIT](LICENSE). Built on [Rune](https://github.com/anomalyco/rune) and [alacritty_terminal](https://github.com/alacritty/alacritty); all dependencies are listed in [THIRD_PARTY.md](THIRD_PARTY.md).

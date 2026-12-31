# Changelog

## Unreleased

- Ports: what's using each port on this computer. Choose one to end its program, after confirming
- Resources: CPU, memory, GPU, network, disk and storage as they're used, and the busiest processes

## 0.2.1

- You type at the shell's prompt, with suggestions beside the cursor. The command line at the bottom is gone
- New side panel: each host has a coloured tile, with a green dot while you're connected
- The side panel collapses to just the tiles, from its button or with ⌘B, and stays that way
- Saved hosts and those from `~/.ssh/config` are one list, with git servers below
- Save a host's password, on a Mac: it's kept in the Keychain, and logs you in by itself
- Copy a saved password without seeing it, from ··· or when `sudo` asks. It leaves the clipboard after 45 seconds
- ··· or a right-click on a host: go to its session, open another, copy its address, edit
- Fixed: menus and other programs that draw in place didn't get the arrow keys, Return or single letters
- Fixed: on Debian and Ubuntu hosts, commands in the last folder on `PATH` weren't completed
- Fixed: host names stopped completing after `ssh` once a command had run
- Fixed: ⌘W with a dialog open closed the session behind it
- Fixed: file names and history from a host can't put a Return or other control characters on the command line
- Fixed: what's typed before a connection is up isn't kept in history
- Fixed: Clear Screen no longer types into a password prompt
- Fixed: Return in the search field prefers the host with exactly that name, and Go To always offers a full address
- Fixed: `[::1]:2222` is read as an address and a port
- Fixed: history from fish, and multi-line commands from zsh, no longer adds stray lines
- Fixed: completion asks again when a host didn't answer in time

## 0.2.0

- Windows, with PowerShell as the local shell
- ⌃Tab and ⌘P list sessions and hosts, to search and go to
- Fixed: the folder above the command line follows `cd` straight away

## 0.1.0

- Saved hosts, and hosts from `~/.ssh/config`
- Sessions in tabs over the system's `ssh`, and local shells
- Completion from history, files, commands, branches, containers and services
- Menu bar item with open sessions and hosts
- Light and dark themes that follow macOS

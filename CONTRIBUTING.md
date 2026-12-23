# Contributing

Bug reports, fixes and command specs are welcome. For a larger change, open an issue first so we can agree on the approach.

## Working on it

```sh
cargo run          # run it
cargo test         # unit tests, real shells, and a real sshd on a spare local port
cargo clippy --all-targets -- -D warnings
```

To keep your own hosts out of it while you work, point it at other files:

```sh
SHELDOCK_DATA=/tmp/sheldock SHELDOCK_SSH_CONFIG=/dev/null cargo run
```

The code is laid out by hand with long lines, so please don't run `cargo fmt` over it.

## Where things are

| | |
|---|---|
| `src/app.rs` | State, and what happens to it |
| `src/ui.rs`, `src/theme.rs` | Drawing, colours |
| `src/session.rs` | The pseudo-terminal and `ssh` |
| `src/screen.rs` | Terminal cells to rows, keys to bytes |
| `src/probe.rs` | Questions to the host |
| `src/complete.rs`, `src/specs.rs` | Completion, and the commands it knows |
| `src/hosts.rs` | Saved hosts, settings, `ssh_config` |
| `src/tests.rs` | The whole app, without a window |

**To teach it a command**, add it to `src/specs.rs`. Nothing else needs to change.

## Rules worth keeping

- `~/.ssh/config` is never written.
- Passwords and passphrases go from the keyboard to `ssh`, and are never stored or logged.
- Completion never opens a second connection and never changes anything on a host.
- Colours come from `src/theme.rs`, in a light and a dark version. A test checks their contrast.

## Releasing

Set `version` in `Cargo.toml`, note the changes in `CHANGELOG.md`, commit, then push a tag to match:

```sh
git tag v0.1.0
git push origin v0.1.0
```

GitHub runs the tests, builds the Mac app and attaches it to the release. Nothing runs on other pushes or pull requests, so run the checks above yourself.

By contributing you agree that your work is released under the [MIT license](LICENSE).

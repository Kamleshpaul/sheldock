# Security

Please don't open a public issue for a security problem. Use **Report a vulnerability** under this repository's Security tab, with the steps to reproduce it. Fixes go into the latest version.

Especially worth reporting:

- a host that can run something on the Mac, or read its clipboard
- a password or passphrase that ends up in a file, a log or command history
- a saved password that goes to any host but the one it was saved for
- a saved host or `ssh_config` entry that injects options into `ssh`
- completion that runs text from a host as a command

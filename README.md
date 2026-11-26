<p align="center">
  <img src="docs/_static/logo.png" alt="Comms logo" width="128">
</p>

# Comms

> **For everyone who likes truly responsive interfaces ;)**

A fast, keyboard-first terminal client for **Microsoft Teams**, **Signal** and **Slack**, built in Rust on a provider-independent core. Your work and personal chats in one terminal, without heavy desktop wrappers. Each connection has its own colour: Teams is purple, Signal is blue, Slack is green.

> [!WARNING]
> **Early software.** Teams and Signal have only been tested against mocks and the demo backend, not live services. Slack has been tried on a real workspace. See the status of each app below.

Documentation: <https://bogarrichard.github.io/Comms/> (sources in [`docs/`](docs/), built with Sphinx).

## Install

```bash
curl --proto '=https' --tlsv1.2 -sSf https://raw.githubusercontent.com/bogarrichard/Comms/main/scripts/install.sh | sh
```

Prebuilt binaries for Linux x86_64 and macOS Apple silicon, SHA-256 verified, installed to `~/.local/bin`. Windows, pinned versions and source builds: [docs/getting-started.md](docs/getting-started.md). Any modern terminal with true colour and Unicode works.

## Try it without an account

```bash
comms --demo          # fake chats and channels
comms --demo-slack    # the Slack-style layout with threads
```

Press `?` in the client for the key bindings (vim-style: `j`/`k`, `Enter`, `/`, `i`, `Esc`, `q`).

## Apps

| App | Status | Quick start | Docs |
|---|---|---|---|
| **Slack** (green) | Early, tried on a real workspace | `comms slack-login`, then `comms` | [docs/slack.md](docs/slack.md) |
| **Microsoft Teams** (purple) | Experimental, not yet run against a live tenant | register an Entra app, `comms login`, `comms` | [docs/teams.md](docs/teams.md) |
| **Signal** (blue) | Experimental, text only, not yet run against a live `signal-cli` | `comms signal-link`, then `comms` | [docs/signal.md](docs/signal.md) |

One app at a time: choose the one Comms starts with by setting `provider = "teams" | "signal" | "slack"` in `~/.config/comms/config.toml` (`comms paths` shows where) or `COMMS_PROVIDER`, and switch inside the client with `:switch <app>`. Everything about your organisation or workspace lives in that config, never in Comms itself.

## Why Comms?

- **Instant and light.** Opens straight from a local SQLite cache, and the network never blocks the interface. Runs in your terminal, over SSH and inside `tmux`.
- **Keyboard first.** Vim-style keys and a `:` command line, all configurable. No alt-tabbing between heavy web views.
- **Careful with your messages.** If a send's outcome is unclear, Comms reconciles it and **never blindly resends**.
- **Chats, channels and threads**, with unread markers and a conversation filter.
- **No server in between.** Comms polls the service directly, so your credentials go only to the service you chose.
- **Modular.** The core knows nothing about any one service. Each backend is a separate adapter crate, so adding one doesn't touch the interface ([architecture](docs/architecture.md)).

## Contributing

Bug reports, pull requests and proposals for new backends are welcome. Open an issue or a pull request. [docs/development.md](docs/development.md) covers building, testing and the commit conventions.

## More

[Architecture](docs/architecture.md), [development](docs/development.md) and the [research and decisions](docs/phase-0-plan.md).

License: Apache-2.0 (see `LICENSE`).

## Trademarks

Comms is an independent project and is not affiliated with or endorsed by Slack Technologies, LLC (a Salesforce company), Microsoft Corporation or Signal Messenger, LLC. Slack, Microsoft Teams, Microsoft Entra, Microsoft Graph and Signal are trademarks of their respective owners and are used only to name the services Comms connects to. See [docs/trademarks.md](docs/trademarks.md).

<div align="center">

<img src="assets/icons/orbit.svg" width="96" alt="Orbit logo">

# Orbit

**One terminal for all your AI agents.**

Claude Code, Codex, Antigravity, GitHub Copilot, OpenCode and Qwen Code in tabs,<br>
next to your terminal, editor, Git and notes. Native Rust, no Electron, no telemetry.

[![CI](https://github.com/cpracideli/orbit/actions/workflows/ci.yml/badge.svg)](https://github.com/cpracideli/orbit/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/cpracideli/orbit?label=release&color=5b8def)](https://github.com/cpracideli/orbit/releases/latest)
![License](https://img.shields.io/badge/license-MIT-34d399)

[**Website**](https://cpracideli.github.io/orbit/) · [**Download**](#download) · [Features](docs/FEATURES.md) · [Docs](docs/README.md) · [Sponsor](https://github.com/sponsors/cpracideli)

<br>

<img src="docs/images/readme/workspace.webp" alt="Orbit with a Claude Code session and a shell side by side, JSON shown as a table, tests passing, and a card asking to allow a command" width="100%">

</div>

## What it does

- **Shows who needs you.** Permission requests, questions and plans from Claude Code arrive on a card, and you answer them there, on the map or on your phone.
- **Runs agents in parallel.** Give each agent its own Git worktree, queue what comes next, or let **Flow** split a task into steps and run them.
- **Turns commands into blocks.** Each one has its folder, duration and exit code. Test runs and JSON become cards, and a failure goes to an agent in one click.
- **Keeps the project in one window.** Editor with LSP, a full Git client, your Obsidian vault, global search and a browser.
- **Goes with you.** Follow and answer your agents from your phone, end-to-end encrypted, through a relay you host.

### Every agent on one map

`Ctrl+Shift+Y` opens the Orbit map: each project is a planet, its agents go around it, and the ones waiting for you come first.

<img src="docs/images/readme/agent-map.webp" alt="Orbit map with six agents around three projects, and cards to allow a command or answer a question" width="100%">

<table>
<tr>
<td width="50%" valign="top"><img src="docs/images/readme/flow.webp" alt="Flow running a task as a graph of five steps, with a timeline below" width="100%"><br><b>Flow</b> plans a task, runs the steps in isolated worktrees and joins the result.</td>
<td width="50%" valign="top"><img src="docs/images/readme/git-area.webp" alt="Git area with the branch graph and the menu of a branch open" width="100%"><br><b>Git</b> with a branch graph, staging by line, interactive rebase, conflicts and statistics.</td>
</tr>
<tr>
<td width="50%" valign="top"><img src="docs/images/readme/notes.webp" alt="A note from an Obsidian vault, formatted while you write" width="100%"><br><b>Notes</b> from your Obsidian vault, formatted as you write and saved on their own.</td>
<td width="50%" valign="top"><img src="docs/images/readme/command-palette.webp" alt="Command palette with commands grouped by section and their shortcuts" width="100%"><br><b>Ctrl+K</b> finds commands, files, themes, agents and project tasks.</td>
</tr>
</table>

There is more: [undo what a request changed](docs/UNDO.md), [the same task in several agents](docs/SAME-TASK.md), [costs and limits](docs/COSTS.md), [past conversations](docs/CONVERSATIONS.md), [plugins](docs/PLUGINS.md), [a local API and MCP server](docs/API.md) and [themes](docs/THEMES.md). The full list is in [docs/FEATURES.md](docs/FEATURES.md).

## Download

| Platform | Get it |
| --- | --- |
| **Windows** (x64) | [**Installer**](https://github.com/cpracideli/orbit/releases/latest/download/orbit-windows-x86_64-setup.exe) · [portable `.exe`](https://github.com/cpracideli/orbit/releases/latest/download/orbit-windows-x86_64.exe) |
| **Linux** (x86_64) | [`.AppImage`](https://github.com/cpracideli/orbit/releases/latest/download/orbit-linux-x86_64.AppImage) · [`.deb`](https://github.com/cpracideli/orbit/releases/latest/download/orbit-linux-x86_64.deb) · [`.rpm`](https://github.com/cpracideli/orbit/releases/latest/download/orbit-linux-x86_64.rpm) · [binary](https://github.com/cpracideli/orbit/releases/latest/download/orbit-linux-x86_64) |
| **macOS** (Apple Silicon) | [`.tar.gz`](https://github.com/cpracideli/orbit/releases/latest/download/orbit-macos-arm64.tar.gz) |

The Windows and macOS builds are not signed yet, so the system may ask before the first run. [docs/INSTALL.md](docs/INSTALL.md) has the steps for each platform and how to verify a download.

**First steps:** open a folder or [clone a repository](docs/CLONE.md) from the home screen, press `Ctrl+Shift+A` to start an agent, and `Ctrl+K` for everything else. All the keys are in [docs/SHORTCUTS.md](docs/SHORTCUTS.md).

## Build from source

With stable Rust and, on Linux, the [system packages](CONTRIBUTING.md#prerequisites):

```bash
git clone https://github.com/cpracideli/orbit.git && cd orbit
cargo run --release --package orbit
```

[CONTRIBUTING.md](CONTRIBUTING.md) covers tests and pull requests, and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) explains how the code is organized.

## Support Orbit

Orbit is free and open source under the [MIT License](LICENSE). [Sponsorships](https://github.com/sponsors/cpracideli) fund ongoing work and two goals: a public relay, so phone access works without hosting your own, and native iOS and Android apps.

## Code signing policy

Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/). Authors, committers, reviewers and approvers: [Caio Pracideli (@cpracideli)](https://github.com/cpracideli). Release binaries are built from source on GitHub Actions and need manual approval before signing.

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it. Orbit collects no telemetry, analytics or crash reports. The [privacy policy](PRIVACY.md) lists every connection it can make and how to turn each one off.

# Orbit

[![CI](https://github.com/cpracideli/orbit/actions/workflows/ci.yml/badge.svg)](https://github.com/cpracideli/orbit/actions/workflows/ci.yml)
![Version](https://img.shields.io/badge/version-0.3.0-7c6df2)
![License](https://img.shields.io/badge/license-MIT-34d399)
![Stack](https://img.shields.io/badge/Rust-Iced%200.13-orange)

Orbit is a native, 100% Rust desktop terminal, workspace IDE, and local AI agent manager inspired by Warp and Zed. Built directly on **Iced 0.13**, **`alacritty_terminal`**, and **`portable-pty`** with no Electron, Tauri, or background HTTP server, it runs completely locally and adds optional native WebView2 browser integration on Windows (`--features browser`) with automatic fallback to the OS default browser on Linux.

## Highlights (v0.3.0)

- **Real Terminal Emulation (`orbit-term`)**: full VT/ANSI grid via `alacritty_terminal` with 16/256/truecolor palettes, bold/italic/underline styles, cursor shapes, scrollback, text selection, copy/paste (`Ctrl+Shift+C` / `Ctrl+Shift+V`), dynamic PTY resizing, and full interactive TUI support (`vim`, `htop`, `claude` CLI).
- **Warp-Style Command Blocks & Shell Integration**: automatic OSC 133 / OSC 633 / OSC 7 shell integration for Bash, Zsh, and PowerShell with exit codes, durations, per-block navigation (`Ctrl+Up` / `Ctrl+Down`), Copy Cmd / Copy Output / Rerun controls, and instant `BLOCKS` / `RAW` mode toggle (`Ctrl+Shift+B`, automatically disabled in alt-screen).
- **Tabs, Resizable Splits & Command Palette**: native tab bar and `pane_grid` splits (`Ctrl+T`, `Ctrl+W`, `Ctrl+Shift+D`, `Ctrl+Shift+E`, `Ctrl+Tab`, `Ctrl+1..9`) plus fuzzy-searchable Command Palette (`Ctrl+K`).
- **Workspace File Explorer (`Ctrl+B`)**: lazy-loaded directory tree with file/folder CRUD, OS trash deletion, Git status indicators, and Windows path normalization via `dunce`.
- **Native File Editor**: file tabs share the terminal tab bar, with syntax highlighting, line numbers, dirty-state indicators, save/close confirmation, `.gitignore`-aware fuzzy open (`Ctrl+P`), native file picker (`Ctrl+O`), save (`Ctrl+S`), find/navigation (`Ctrl+F`), and workspace-relative paths via `Ctrl+K`. `Ctrl+click` on a recognized `path:line[:col]` token in terminal output opens the file at the referenced line. Open file tabs are restored with workspace state.
- **Notes & Obsidian Vault Panel (`Ctrl+Shift+N`)**: indexes one or more Obsidian Markdown vaults recursively, renders Markdown preview and editing side-by-side with terminals/files, resolves `[[wikilinks]]` (including `[[note#section]]` indicators), lists backlinks, and supports quick note creation.
- **Smart Links & Project Links**: configurable regex rules in `links.toml` plus built-in detection for HTTP(S) URLs, Azure DevOps work items (`AB#1234`), GitHub issues/PRs (`#123`, `owner/repo#123`), file paths, and `[[wikilinks]]`, with terminal underlining, `Ctrl+click` opening, and a per-workspace **Links do projeto** sidebar section searchable in `Ctrl+K`.
- **Optional Integrated Browser (`Ctrl+Shift+O`)**:
  - **Windows (`--features browser`)**: launches an Orbit-managed native WebView2 window (`tao` + `wry`) synchronized with the **Navegador** panel (address bar, Back/Forward/Reload, history). Smart Links open in the integrated browser by default; `Shift+click` opens the system browser.
  - **Linux (and builds without `--features browser`)**: automatically falls back to the OS default browser while keeping navigation history in the **Navegador** panel — zero `webkit2gtk` dependency required.
- **Local AI Agent Launcher (`Ctrl+Shift+A`)**: automatically detects local CLI agents on `PATH` (`claude`, `codex`, `gemini`, `agy`), tracks live agent states (`Running`, `WaitingInput`, `Idle`, `Exited`), and surfaces pulsing waiting-for-input notification banners.
- **Persistent Workspaces, Custom TOML Themes & Settings (`Ctrl+,`)**: saves preferences (`config.toml`) and workspaces/tabs/splits/block history (`state.json`) atomically, ships 6 built-in TOML themes seeded to `themes/` with live hover preview, `Tema: <nome>` Command Palette entries, automatic hot-reload, terminal font family & size preview, and default shell override. See [docs/THEMES.md](docs/THEMES.md).
- **Native Visual Polish**: embedded **Inter** UI typography and **JetBrains Mono** terminal font (SIL OFL 1.1), vector canvas icons (zero emojis), Welcome screen with shortcuts, dynamic window title, and native Windows icon (`orbit.ico`) without a background console window in release builds.

## Known Limitations (v0.3.0)

- **Compact viewports (1280x800)**: opening Explorer, Editor, and Notes simultaneously at 1280x800 narrows the central editor pane and may degrade modal rendering; command-block `Ctrl+C` and `Rerun` buttons wrap text vertically when the Notes panel is open alongside the terminal.
- **Editor navigation**: Iced 0.13 does not expose direct cursor positioning by absolute offset. Find and path navigation scroll to any line, but cursor/selection placement is limited to the first 4,000 lines; beyond that, the target line is highlighted in the gutter without moving the editor cursor.
- **Smart Links in editor**: links are underlined in the terminal viewport; Iced 0.13's `text_editor` does not support inline underlines alongside syntax highlighting, though `Ctrl+click` at the cursor position still opens links.
- **Integrated browser**: on Windows, Orbit uses a dedicated WebView2 window rather than an embedded child view to avoid event-loop and overlay z-order conflicts with Iced 0.13. Linux intentionally uses the OS browser fallback.

## Screenshots

| Terminal & Command Blocks (OSC 133) | File Explorer & Native Editor |
| --- | --- |
| ![Orbit Terminal and Command Blocks](docs/screenshots/01-terminal-blocks.png) | ![Orbit File Explorer and Native Editor](docs/screenshots/02-explorer-editor.png) |

| Obsidian Vault Notes Panel | Custom TOML Themes & Settings |
| --- | --- |
| ![Orbit Notes Panel with Markdown and Backlinks](docs/screenshots/03-notes-panel.png) | ![Orbit Custom Themes and Settings](docs/screenshots/04-themes-settings.png) |

## Workspace Layout

```text
orbit/
├── Cargo.toml                  # Cargo workspace (v0.3.0) and shared dependencies
├── CHANGELOG.md                # Release history (Keep a Changelog)
├── assets/
│   ├── fonts/                  # Embedded Inter (UI) & JetBrains Mono (terminal) + OFL licenses
│   └── icons/                  # Orbit vector SVG, multi-size Windows .ico, and 64x64 RGBA icon
├── crates/
│   ├── orbit-core/             # Domain model, themes, links, Obsidian notes index, TOML/JSON storage
│   ├── orbit-pty/              # Local PTY manager, shell integration scripts, OSC 133 parser
│   ├── orbit-term/             # alacritty_terminal wrapper, palettes, input encoder, blocks
│   ├── orbit-remote-client/    # Orbit Remote E2EE crypto, wire protocol, desktop/device clients
│   └── orbit-relay/            # Orbit Remote WebSocket relay server (+ Dockerfile)
├── apps/
│   └── orbit/                  # Native Iced 0.13 desktop app + optional Windows WebView2 browser
├── docs/
│   ├── ARCHITECTURE.md         # Architecture overview and remote-ready design
│   ├── REMOTE.md               # Orbit Remote: security model, relay deploy, pairing (pt-BR)
│   ├── THEMES.md               # Custom TOML theme format and hot-reload guide
│   └── screenshots/            # Application screenshots (v0.3.0)
└── .github/workflows/ci.yml    # Format/Clippy/Test checks, Linux/Windows builds, tag releases
```

## Building and Running Locally

### Prerequisites

- Rust stable toolchain (`rustup`, `rustc`, `cargo`)
- On Linux (Debian/Ubuntu), install the windowing and font development headers:

```bash
sudo apt-get update
sudo apt-get install -y pkg-config libfontconfig1-dev libxkbcommon-dev \
  libwayland-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev
```

### Run checks and tests

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

### Run the desktop app

```bash
cargo run --package orbit
```

### Build a release binary

```bash
cargo build --release --package orbit
```

On Windows, enable the optional WebView2 browser integration with:

```bash
cargo build --release --package orbit --features browser
```

The compiled executable is placed at `target/release/orbit` (Linux/macOS) or `target/release/orbit.exe` (Windows).

## Architecture & Changelog

- See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for crate boundaries and the remote-ready design.
- See [docs/REMOTE.md](docs/REMOTE.md) for Orbit Remote (phone access through an end-to-end encrypted relay): security model, relay deployment and pairing.
- See [docs/THEMES.md](docs/THEMES.md) for the custom TOML theme specification and hot-reload workflow.
- See [CHANGELOG.md](CHANGELOG.md) for full release notes.

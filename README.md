# Orbit

[![CI](https://github.com/cpracideli/orbit/actions/workflows/ci.yml/badge.svg)](https://github.com/cpracideli/orbit/actions/workflows/ci.yml)
![Version](https://img.shields.io/badge/version-0.2.0-7c6df2)
![License](https://img.shields.io/badge/license-MIT-34d399)
![Stack](https://img.shields.io/badge/Rust-Iced%200.13-orange)

Orbit is a native, 100% Rust desktop terminal and local AI agent workspace manager inspired by Warp and Zed. It runs completely locally with zero browser, webview, Electron, Tauri, or background HTTP server — built directly on **Iced 0.13**, **`alacritty_terminal`**, and **`portable-pty`**.

## Highlights (v0.2.0)

- **Real Terminal Emulation (`orbit-term`)**: full VT/ANSI grid via `alacritty_terminal` with 16/256/truecolor palettes, bold/italic/underline styles, cursor shapes, scrollback, text selection, copy/paste (`Ctrl+Shift+C` / `Ctrl+Shift+V`), dynamic PTY resizing, and full interactive TUI support (`vim`, `htop`, `claude` CLI).
- **Warp-Style Command Blocks & Shell Integration**: automatic OSC 133 / OSC 633 / OSC 7 shell integration for Bash, Zsh, and PowerShell with exit codes, durations, per-block navigation (`Ctrl+Up` / `Ctrl+Down`), Copy Cmd / Copy Output / Rerun controls, and instant `BLOCKS` / `RAW` mode toggle (`Ctrl+Shift+B`, automatically disabled in alt-screen).
- **Tabs, Resizable Splits & Command Palette**: native tab bar and `pane_grid` splits (`Ctrl+T`, `Ctrl+W`, `Ctrl+Shift+D`, `Ctrl+Shift+E`, `Ctrl+Tab`, `Ctrl+1..9`) plus fuzzy-searchable Command Palette (`Ctrl+K`).
- **Native File Editor**: file tabs share the terminal tab bar, with syntax highlighting, line numbers, dirty-state indicators, save/close confirmation, workspace-aware fuzzy open (`Ctrl+P`), native file picker (`Ctrl+O`), save (`Ctrl+S`), find/navigation (`Ctrl+F`), and workspace-relative file paths through `Ctrl+K`. `Ctrl`+clicking a recognized `path:line[:col]` token in terminal output opens that file at the referenced location. Open file tabs are restored with the workspace state.
- **Local AI Agent Launcher (`Ctrl+Shift+A`)**: automatically detects local CLI agents on `PATH` (`claude`, `codex`, `gemini`, `agy`), tracks live agent states (`Running`, `WaitingInput`, `Idle`, `Exited`), and surfaces pulsing waiting-for-input notification banners.
- **Persistent Workspaces, Custom TOML Themes & Settings (`Ctrl+,`)**: saves preferences (`config.toml`) and workspaces/tabs/splits/block history (`state.json`) atomically, ships 6 built-in TOML themes seeded to `themes/` with live hover preview, `Tema: <nome>` Command Palette entries, automatic hot-reload, terminal font family & size preview, and default shell override. See [docs/THEMES.md](docs/THEMES.md).
- **Native Visual Polish**: deep graphite dark theme with violet/indigo Orbit accent and high-contrast light theme, embedded **Inter** UI typography and **JetBrains Mono** terminal font (SIL OFL 1.1), vector canvas icons (zero emojis), Welcome screen with shortcuts, dynamic window title, and native Windows icon (`orbit.ico`) without a background console window in release builds.

The Iced 0.13 text editor API does not expose direct cursor positioning by absolute offset. Find and path navigation scroll to any line, but cursor/selection placement is limited to the first 4,000 lines; beyond that, the target line is highlighted in the gutter without moving the editor cursor. Terminal path opening is based on the token under the Ctrl+click cell and only opens paths that resolve to an existing file.

## Screenshots

| Welcome & Shortcuts | Terminal & Tabs |
| --- | --- |
| ![Orbit Welcome Screen](docs/screenshots/welcome.png) | ![Orbit Terminal](docs/screenshots/terminal.png) |

| Command Blocks (OSC 133) | Settings & Live Preview |
| --- | --- |
| ![Orbit Command Blocks](docs/screenshots/blocks.png) | ![Orbit Settings](docs/screenshots/settings.png) |

## Workspace Layout

```text
orbit/
├── Cargo.toml                  # Cargo workspace (v0.2.0) and shared dependencies
├── CHANGELOG.md                # Release history (Keep a Changelog)
├── assets/
│   ├── fonts/                  # Embedded Inter (UI) & JetBrains Mono (terminal) + OFL licenses
│   └── icons/                  # Orbit vector SVG, multi-size Windows .ico, and 64x64 RGBA icon
├── crates/
│   ├── orbit-core/             # Pure domain model, agent state machine, TOML/JSON storage
│   ├── orbit-pty/              # Local PTY manager, shell integration scripts, OSC 133 parser
│   └── orbit-term/             # alacritty_terminal wrapper, palettes, input encoder, blocks
├── apps/
│   └── orbit/                  # Native Iced 0.13 desktop executable + Windows resource script
├── docs/
│   ├── ARCHITECTURE.md         # Architecture overview and remote-ready design
│   └── screenshots/            # Application screenshots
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

The compiled executable is placed at `target/release/orbit` (Linux/macOS) or `target/release/orbit.exe` (Windows).

## Architecture & Changelog

- See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for crate boundaries and the remote-ready design.
- See [docs/THEMES.md](docs/THEMES.md) for the custom TOML theme specification and hot-reload workflow.
- See [CHANGELOG.md](CHANGELOG.md) for full release notes.

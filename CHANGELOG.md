# Changelog

All notable changes to **Orbit** will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- **Smart Links & Project Links (M12)**:
  - Configurable regex rules in `links.toml` (auto-seeded with commented examples in Orbit's config directory) supporting `{0}`/`{1}`.. capture groups and `{org}`, `{project}`, `{owner}`, `{repo}` placeholders, plus live reload via Command Palette (`Ctrl+K`).
  - Built-in link detection for HTTP(S) URLs, Azure DevOps work items (`AB#1234`, with per-workspace `org`/`project`), GitHub issues/PRs (`#123` and `owner/repo#123`, auto-detecting `git remote get-url origin` over HTTPS and SSH), file paths with `:line[:col]` / `(line,col)`, and `[[note]]` wiki-links (fallback `.md` lookup ready for M11 vault integration).
  - Automatic link underlining in the terminal viewport and `Ctrl+click` opening in both terminal and editor, routed through a centralized `open_url(url, external)` helper prepared for M13's integrated browser.
  - Per-workspace **Links do projeto** sidebar section and management modal (editable name+URL list, automatic GitHub remote suggestions, Azure DevOps `org`/`project` settings, persisted in `state.json`, and searchable in `Ctrl+K`).
- **Smart Links limitations**: Iced 0.13's `text_editor` widget does not support arbitrary inline underlines alongside its built-in syntax highlighter, so smart links are underlined in the terminal but not underlined inside the editor (where `Ctrl+click` on a link at the cursor position still opens it). `[[note]]` currently falls back to matching `<note>.md` in the workspace (`./`, `notes/`, `docs/`, `vault/`) until M11 adds full vault resolution.
- **Native file editor**: mixed file and terminal tabs; Iced `text_editor` with syntax highlighting and line numbers; `Ctrl+S`, `Ctrl+F`, save/close confirmation, `.gitignore`-aware fuzzy workspace search (`Ctrl+P`), native file picker (`Ctrl+O`), Command Palette path opening (`Ctrl+K`), and Ctrl+click terminal path links. Open file tabs are persisted with workspace state.
- **Editor navigation limitation**: Iced 0.13 does not expose absolute cursor positioning, so navigation scrolls to any line but only positions/selects the cursor within the first 4,000 lines. Above that limit, the target line is indicated in the gutter while the cursor remains where it was. Ctrl+click only opens a recognized path token under the clicked terminal cell when it resolves to an existing file.

## [0.2.0] - 2026-12-10

### Added
- **Real terminal emulator (`orbit-term`)**: powered by `alacritty_terminal` with full grid emulation, 16/256/truecolor ANSI palettes, bold/italic/underline attributes, cursor rendering, scrollback, mouse selection, clipboard copy/paste (`Ctrl+Shift+C` / `Ctrl+Shift+V`), bracketed paste, dynamic PTY resizing, and full keyboard passthrough for interactive TUIs (`vim`, `htop`, `claude` CLI).
- **Warp-style command blocks & shell integration**: automatic OSC 133 / OSC 633 / OSC 7 shell integration for Bash, Zsh, and PowerShell tracking prompt boundaries, command text, exit status, duration, and working directory; per-session `BLOCKS` / `RAW` toggle (`Ctrl+Shift+B`), automatic alt-screen bypass, block navigation (`Ctrl+Up` / `Ctrl+Down`), and one-click Copy Cmd / Copy Output / Rerun actions.
- **Tabs, split panes & Command Palette**: native tab bar and resizable `pane_grid` splits (`Ctrl+T`, `Ctrl+W`, `Ctrl+Shift+D`, `Ctrl+Shift+E`, `Ctrl+Tab`, `Ctrl+Shift+Tab`, `Ctrl+1..9`), clean PTY teardown on close, and fuzzy-searchable Command Palette (`Ctrl+K`).
- **Local AI Agent Launcher**: cross-platform `PATH` discovery for local CLI agents (`claude`, `codex`, `gemini`, `agy`), dedicated agent picker (`Ctrl+Shift+A`) and palette launchers, live status inference (`Running`, `WaitingInput`, `Idle`, `Exited`), pulsing indicators, and actionable waiting-for-input notification banners.
- **Persistence & Settings modal (`Ctrl+,`)**: atomic `config.toml` preferences (dark/light theme, terminal font family & size with live preview, OS default shell override) and `state.json` session persistence restoring workspaces, tabs, split layouts, and command block history across restarts.
- **Refined native visual design & branding**:
  - Deep graphite dark theme (`#0d0e13`) with sober violet/indigo Orbit accent (`#7c6df2`) plus high-contrast light theme (`#f8f9fc` / `#5b4ce0`), WCAG AA contrast tokens, and consistent spacing/radius/hover/pressed states.
  - Embedded **Inter** UI typography and **JetBrains Mono** terminal font (SIL OFL 1.1) with zero system font dependency.
  - Native canvas vector icon catalog (zero emojis), refined sidebar, tab bar, status bar, empty states, and Welcome screen with essential keyboard shortcuts.
  - Dynamic window title, embedded multi-resolution `orbit.ico` for Windows (`winresource`), runtime window icon, and `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` in release builds.

### Changed
- Upgraded GitHub Actions CI workflows to Node 24-native action releases and added strict `cargo clippy --workspace --all-targets -- -D warnings` enforcement.

## [0.1.0] - 2026-12-09

### Added
- Initial 100% Rust local-first workspace architecture (`orbit-core`, `orbit-pty`, `apps/orbit`) built on Iced 0.13 and `portable-pty`.
- Foundational domain model (`Workspace`, `Session`, `SessionKind`, `CommandBlock`, `BlockStatus`, `OrbitEvent`), stateful `vte`-based OSC 133 parser, and baseline GitHub Actions CI/release pipeline.

[0.2.0]: https://github.com/cpracideli/orbit/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/cpracideli/orbit/releases/tag/v0.1.0

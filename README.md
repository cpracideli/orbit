# Orbit

Orbit is a native, 100% Rust desktop terminal and workspace manager inspired by modern block-based terminals. It starts 100% local-first (no browser, webview, Electron, or Tauri) with a clean separation between core domain state, PTY execution, and native GUI rendering.

## Features (v0.1 Foundation)

- **Native Rust GUI (Iced 0.13)**: dark workspace-first interface with sidebar navigation for Workspaces and Sessions (`Shell` and `Agent`), structured command blocks, and a bottom command composer.
- **Local PTY Engine (`orbit-pty`)**: cross-platform pseudo-terminal via `portable-pty` that automatically launches the OS default shell (`pwsh.exe` / `powershell.exe` / `cmd.exe` on Windows, `$SHELL` / `bash` / `sh` on Linux and macOS).
- **OSC 133 Block Parser (`vte`)**: stateful ANSI/OSC 133 parser that detects prompt boundaries, command execution, exit codes, and strips raw CSI escape sequences into clean block output.
- **Pure Domain Core (`orbit-core`)**: platform-independent types (`Workspace`, `Session`, `SessionKind`, `CommandBlock`, `BlockStatus`, `OrbitEvent`) ready for future remote session backends.

## Workspace Layout

```text
orbit/
├── Cargo.toml                  # Cargo workspace and centralized dependencies
├── crates/
│   ├── orbit-core/             # Pure domain model, events, and unit tests
│   └── orbit-pty/              # Local PTY manager + OSC 133 parser + tests
├── apps/
│   └── orbit/                  # Native Iced 0.13 desktop executable
├── docs/
│   └── ARCHITECTURE.md         # Architecture overview and remote-ready design
└── .github/workflows/ci.yml    # CI checks, Linux/Windows artifacts, and releases
```

## Building and Running Locally

### Prerequisites

- Rust stable toolchain (`rustup`, `rustc`, `cargo`)
- On Linux (Debian/Ubuntu), install the windowing/font development headers:

```bash
sudo apt-get update
sudo apt-get install -y pkg-config libfontconfig1-dev libxkbcommon-dev \
  libwayland-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev
```

### Run checks and tests

```bash
cargo fmt --all -- --check
cargo check --workspace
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

## Architecture

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for details on crate boundaries and how the local-first design prepares for future remote sessions.

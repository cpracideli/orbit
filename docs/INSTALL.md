# Installing Orbit

Every build is on the [Releases](https://github.com/cpracideli/orbit/releases) page, together with the `orbit-relay` server and the headless `orbit-server` daemon (Linux `x86_64` and `arm64`) for [Orbit Remote](REMOTE.md) and [Orbit Server](SERVER.md).

## Windows (x64)

- [**Installer**](https://github.com/cpracideli/orbit/releases/latest/download/orbit-windows-x86_64-setup.exe): needs no administrator rights and adds Orbit to the Start menu.
- [**Portable `.exe`**](https://github.com/cpracideli/orbit/releases/latest/download/orbit-windows-x86_64.exe): a single file.

Both update themselves from inside the app and share the same settings.

The builds are not code signed yet, so SmartScreen may show "Windows protected your PC" the first time: choose **More info > Run anyway**. Uninstalling keeps your settings in `%APPDATA%\Orbit`. See [packaging/windows](../packaging/windows/README.md).

Orbit is also available on winget: `winget install --id cpracideli.Orbit --exact`. See [packaging/winget](../packaging/winget/README.md).

## Linux (x86_64)

Pick the format your distribution uses: [`.AppImage`](https://github.com/cpracideli/orbit/releases/latest/download/orbit-linux-x86_64.AppImage), [`.deb`](https://github.com/cpracideli/orbit/releases/latest/download/orbit-linux-x86_64.deb), [`.rpm`](https://github.com/cpracideli/orbit/releases/latest/download/orbit-linux-x86_64.rpm) or the [binary](https://github.com/cpracideli/orbit/releases/latest/download/orbit-linux-x86_64).

```bash
# Debian / Ubuntu
sudo apt install ./orbit-linux-x86_64.deb

# Fedora
sudo dnf install ./orbit-linux-x86_64.rpm

# Any distribution
chmod +x orbit-linux-x86_64.AppImage && ./orbit-linux-x86_64.AppImage
```

The AppImage and the binary update themselves from inside the app. The `.deb` and `.rpm` update through the package.

To install and update through the package manager, add the signed Orbit repository.

Debian and Ubuntu:

```bash
sudo install -d /etc/apt/keyrings
curl -fsSL https://cpracideli.github.io/orbit/apt/orbit.asc | sudo tee /etc/apt/keyrings/orbit.asc >/dev/null
echo "deb [arch=amd64 signed-by=/etc/apt/keyrings/orbit.asc] https://cpracideli.github.io/orbit/apt stable main" | sudo tee /etc/apt/sources.list.d/orbit.list
sudo apt update
sudo apt install orbit
```

Fedora:

```bash
sudo curl -fsSL https://cpracideli.github.io/orbit/rpm/orbit.repo -o /etc/yum.repos.d/orbit.repo
sudo dnf install orbit
```

## macOS (Apple Silicon)

The [`.tar.gz`](https://github.com/cpracideli/orbit/releases/latest/download/orbit-macos-arm64.tar.gz) has a prebuilt `arm64` binary. It opens links in your system browser, because this build has no embedded one, and it is unsigned, so remove the quarantine on the first run if Gatekeeper asks:

```bash
tar -xzf orbit-macos-arm64.tar.gz && xattr -d com.apple.quarantine ./orbit && ./orbit
```

## First steps

1. Open a project folder or [clone a repository](CLONE.md) from the home screen, or start straight in a terminal with `Ctrl+T`.
2. Press `Ctrl+Shift+A` to start an agent. Orbit finds `claude`, `codex`, `agy`, `copilot`, `opencode` and `qwen` on your machine.
3. Press `Ctrl+K` for everything else: commands, files, themes, agents and project tasks.

## Verify a download

Every release publishes `SHA256SUMS` and a detached GPG signature, `SHA256SUMS.asc`. The public key is [release-key.asc](release-key.asc) (fingerprint `ABAF6722 3F22E2EA F7543702 F2D581D8 563F8510`).

```bash
gpg --import release-key.asc
gpg --verify SHA256SUMS.asc SHA256SUMS
sha256sum -c --ignore-missing SHA256SUMS
```

The updater inside the app makes both checks before it installs anything.

## Build from source

See [CONTRIBUTING.md](../CONTRIBUTING.md#build-and-run).

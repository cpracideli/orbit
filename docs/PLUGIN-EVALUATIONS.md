# Plugin platform evaluations: Wasm runtime and desktop overlay

Closes the two open evaluations of the plugin platform (E10d). Written against `main` at `101f27ca` (v0.133.0), 2026-12-31. Nothing was prototyped or benchmarked: statements come from the linked documentation or from Orbit's source, and **unverified** marks the rest.

| Topic | Recommendation |
| --- | --- |
| Wasm plugin runtime | **Defer.** Keep `wasm` reserved. |
| Desktop overlay for companions | **Defer.** Keep companions inside the Orbit window. |

## 1. Wasm plugin runtime

### Today

- Plugins are declarative, WebView pages, or a process speaking JSON-RPC over stdio (`deno`, `node`, `python`, `native`). `"runtime": "wasm"` is rejected with `WasmReserved` (`crates/orbit-plugins/src/manifest.rs`).
- `deno` is the only restricted runtime: `--no-prompt --no-remote --no-npm --no-config --no-lock` and `--allow-net` only for granted hosts (`process.rs`). The others run as the current user.
- WebView pages can already run Wasm (`'wasm-unsafe-eval'` in the CSP, `assets.rs`).
- `orbit-plugins` has a deliberately small dependency set: no async runtime, no compiler.

### Options

| Option | For | Against |
| --- | --- | --- |
| A. Wasmtime embedded, own host ABI | Smallest API surface, full control of imports | We design and keep an ABI, bindings and at least one guest SDK |
| B. [Extism](https://extism.org/docs/concepts/manifest) (built on Wasmtime) | Guest kits for [several languages](https://extism.org/docs/quickstart/plugin-quickstart); memory limits and host/path allowlists in its manifest | One more layer to track; its HTTP and WASI access would sit beside Orbit's grants |
| C. Wasm inside a Deno plugin | No change in Orbit | Needs Deno installed. **Unverified:** how a plugin loads its local `.wasm` under Orbit's Deno flags |
| D. Status quo | Nothing to maintain | No sandboxed runtime without an external program |

### Cost

- **Binary size:** **unverified for Orbit.** Wasmtime reports about 2.1 MB for a [minimal build](https://docs.wasmtime.dev/examples-minimal.html), but that build has no compiler. Running plugin `.wasm` files needs a compiler or interpreter, so expect more. For scale, a local Linux release build of `orbit` is 78 MB.
- **Dependencies:** Extism 1.42.0 [depends on](https://github.com/extism/extism/blob/main/runtime/Cargo.toml) Wasmtime 50 with Cranelift, plus WASI and, by default, an HTTP client. Wasmtime itself was at [52.0.1](https://crates.io/crates/wasmtime).
- **Maintenance:** Wasmtime ships a [new major version every month](https://docs.wasmtime.dev/stability-release.html); regular releases get 2 months of support, LTS releases 24. Depending on Extism ties us to the Wasmtime version it picks. We would also maintain a second SDK next to `sdk/plugin-sdk`.

### Platform limits

Wasmtime's compiler targets the architectures Orbit releases, but per-target support, code signing and the macOS hardened runtime entitlements for JIT were **not verified**.

### Security

- A module can only reach [what the host links in](https://docs.wasmtime.dev/security.html). This is a real sandbox, unlike `node`, `python` and `native`.
- CPU time is not bounded by default: the host must enable [fuel or epoch interruption](https://docs.wasmtime.dev/examples-interrupting-wasm.html), and cap memory.
- With Extism, `allowed_hosts` and `allowed_paths` would have to be derived from Orbit's grants. Its [manifest docs](https://extism.org/docs/concepts/manifest) say a `null` host list allows all hosts.
- A sandbox does not make a hook harmless: a plugin with `ai:pre_prompt` can still rewrite prompts.
- A runtime bug becomes a bug in Orbit's own process unless the runtime runs in a child process.

### Recommendation: defer

No plugin or request needs it yet, and the cost is permanent. Revisit when at least one of these is true:

- there is demand for untrusted third-party hooks without installing Deno;
- the gallery needs a "sandboxed" tier that `deno` cannot provide.

If it is taken up, prefer a separate host process speaking the existing JSON-RPC protocol (a `wasm` runtime in `command_line`), so the core crate, grants and supervisor stay as they are. Measure size and startup for A and B before choosing.

## 2. Desktop overlay window for companions

### Today

`sprite` and `svg` companions are drawn natively inside the Orbit window, docked or floating (`apps/orbit/src/companion_panel.rs`). An overlay would be a second window: borderless, transparent, always on top, placed and dragged by the user, click-through around the character, and visible while Orbit is in the background.

Orbit already runs as an Iced daemon with more than one window (detached panes), and Iced 0.13 exposes window level, moving and mouse passthrough. winit 0.30.13 is underneath.

### Platform limits

| Platform | Always on top | Position | Click-through | Transparency |
| --- | --- | --- | --- | --- |
| Windows | Yes | Yes | Yes | **Blocked today** |
| Linux X11 | Window manager hint ([`_NET_WM_STATE_ABOVE`](https://specifications.freedesktop.org/wm-spec/latest/ar01s05.html)) | Yes | Yes | Needs a compositor (**unverified**) |
| Linux Wayland | **No** | **No** | Yes | Per-pixel alpha already used by the main window; untested in an overlay |
| macOS | Yes ([window levels](https://developer.apple.com/documentation/appkit/nswindow/level-swift.struct)) | Yes | Yes ([`ignoresMouseEvents`](https://developer.apple.com/documentation/appkit/nswindow/ignoresmouseevents)) | Per-pixel alpha already used by the main window; untested in an overlay |

"Yes" means the API exists; none of it was tried in Orbit.

- **Windows:** the wgpu surface of Iced 0.13 is opaque only, which is why window opacity there is applied to the whole window (`WindowOpacityMode` in `app.rs`). A per-pixel overlay needs a [layered window](https://learn.microsoft.com/en-us/windows/win32/winmsg/window-features) with its own drawing code, or an Iced/wgpu upgrade (**unverified** that one fixes it).
- **Wayland:** winit documents [window level](https://docs.rs/winit/0.30.13/winit/window/enum.WindowLevel.html) and [outer position](https://docs.rs/winit/0.30.13/winit/window/struct.Window.html#method.set_outer_position) as unsupported. The [layer shell](https://github.com/wmww/gtk-layer-shell#supported-desktops) protocol solves both on KDE and wlroots compositors, but GNOME does not support it, and winit does not use it.
- **macOS:** showing the overlay on every Space and over full-screen apps needs [collection behaviors](https://developer.apple.com/documentation/appkit/nswindow/collectionbehavior-swift.struct), which means native AppKit calls.
- **Iced:** the daemon's background style is not per window, so a transparent overlay must not make the main window transparent. **Unverified** whether per-window themes are enough.

### Options

| Option | Cost | Result |
| --- | --- | --- |
| A. Second Iced window | No new runtime dependency expected; small binary change (**unverified**). Platform code for Windows and macOS | Weak on Windows and Wayland today |
| B. Own native window per system | Three or four back ends, plus layer shell bindings; high upkeep | Best behavior, still no solution on GNOME Wayland |
| C. Transparent WebView window | Uses `wry`, already a dependency; a browser process stays alive | Same platform limits, more memory and power; transparency **unverified** |
| D. Status quo | None | Works the same everywhere |

### Security and privacy

- An always-on-top window can cover other programs' dialogs. It must be drawn only by Orbit from plugin assets (`sprite`, `svg`), never from plugin code, with a size cap.
- Click-through must be the default outside the character, and "Hide" must not depend on the plugin.
- It must not show prompt text or project names: it is visible during screen sharing.
- A click may bring Orbit to the front. It must never approve anything.
- An overlay should be off by default, separate from the `ui:companion` grant already given.

### Recommendation: defer

It works poorly on Windows today and cannot work fully on Wayland, while the in-window companion already covers the use inside Orbit. For "an agent needs me" while Orbit is in the background, improving system notifications is cheaper (**unverified** against current notification coverage).

Revisit when Orbit's graphics stack offers per-pixel transparency on Windows. Then spike option A on Windows, macOS and X11 only, and keep the docked card on Wayland. Any UI needs an approved prototype first.

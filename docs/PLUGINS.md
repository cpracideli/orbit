# Plugins

Orbit supports local plugins installed under `<config>/plugins/<id>/<version>/` and approved in `<config>/plugin-grants.json`. Plugins never auto-load from repositories or working directories, and Safe Mode (`--no-plugins` or `ORBIT_NO_PLUGINS=1`) disables plugin discovery, installation, and execution.

## Manifest (`plugin.json`)

Every plugin version folder must contain a `plugin.json` file (`schemaVersion` 1, max 64 KiB). Unknown fields, unknown capabilities, duplicate keys, and symbolic links are rejected.

```json
{
  "schemaVersion": 1,
  "id": "dev.example.hello",
  "name": "Hello Plugin",
  "version": "1.0.0",
  "engines": { "orbit": ">=0.116.0", "pluginApi": "1" },
  "process": { "runtime": "deno", "entry": "main.ts" },
  "capabilities": ["commands"],
  "contributes": {
    "commands": [
      { "id": "hello.run", "title": "Say hello" }
    ]
  }
}
```

Key rules:

- `id`: lowercase reverse-DNS identifier (e.g. `dev.example.hello`, max 128 bytes).
- `version`: semantic version (`1.0.0`).
- `name` and command `title`: non-empty, max 80 characters, no control characters. Control, bidi, and invisible characters are sanitized before display.
- `process.runtime`: `deno`, `node`, `python`, or `native` (`wasm` is reserved). `node`, `python`, and `native` run unsandboxed as the current user and require the `process:unsandboxed` capability. `deno` runs with `--no-prompt --no-remote --no-npm --no-config --no-lock` plus `--allow-net=<hosts>` only when `net:allowlist` and `net.allow` are granted.
- `contributes.commands`: requires the `commands` capability. Each command `id` uses ASCII letters, digits, `.`, `-`, or `_` (max 64 bytes) and must be unique within the plugin.

## Installing and managing plugins

Use `orbit plugin` from a terminal:

```bash
orbit plugin validate ./my-plugin
orbit plugin install ./my-plugin   # shows permissions and requires typing "yes"
orbit plugin list
orbit plugin disable dev.example.hello
orbit plugin remove dev.example.hello
```

On Windows, run `install` with `start /wait orbit plugin install <folder>` from `cmd`.

Approvals are bound to the plugin `id`, `version`, SHA-256 hash of every file in the folder, and capability set. If any file changes or the plugin is disabled, Orbit stops listing and running it until it is re-approved.

## Process protocol (stdio JSON-RPC 2.0)

Plugin processes communicate with Orbit over stdin and stdout using newline-delimited JSON-RPC 2.0 objects:

- **Framing**: one JSON object per line (`\n`-terminated), UTF-8, maximum 1 MiB per message. Batches are not supported. Writing malformed JSON or an oversized line terminates the process and counts as a crash.
- **Logging**: write diagnostic logs to `stderr` (Orbit keeps the last 64 KiB). Never write non-JSON-RPC output to `stdout`.
- **Environment**: Orbit clears the environment before spawning and passes only a small platform allowlist (`PATH` with absolute entries only, `HOME`, `TMPDIR`, `TZ`, `LANG`, `LC_ALL`, `LC_CTYPE` on Unix; system/user basics on Windows). Orbit secrets, vault values, and `ORBIT_*` variables are never passed.
- **Lifecycle**: processes start lazily on first command execution (from the palette or a status bar item) and stay running to handle subsequent commands. Orbit closes `stdin` to request shutdown, then kills the entire process tree (process group on Unix, Job Object on Windows) after a 2-second grace period or immediately when Orbit exits. Three crashes within 5 minutes disable the plugin for the rest of the Orbit session.
- **Plugin-to-Orbit requests**: Orbit does not expose host RPC methods to plugins yet; incoming JSON-RPC requests from a plugin receive `-32601` (`method not found`).

## Status bar items (`contributes.statusBar`)

With the `ui:statusbar` capability a plugin can show native text items in the status strip:

```json
"capabilities": ["ui:statusbar", "commands", "process:unsandboxed"],
"contributes": {
  "commands": [{ "id": "hello.run", "title": "Say hello" }],
  "statusBar": [{ "id": "state", "text": "Hello: idle", "command": "hello.run" }]
}
```

- At most 3 items per plugin. `id` follows the command `id` rules and `text` is 1 to 32 characters.
- `command` is optional and must be one of the plugin's own commands; clicking the item runs it as described below. It is ignored for a plugin without a `process`.
- The declared `text` is shown for every approved plugin, without starting its process. Orbit does not start a process just to fill the strip.

A running process changes an item with a JSON-RPC **notification** (no `id`, no reply):

```json
{"jsonrpc":"2.0","method":"statusBar.set","params":{"id":"state","text":"Hello: 3 done"}}
```

An empty `text` hides the item. Notifications for undeclared items or with wrong types are ignored. When the process stops, times out or crashes, the declared text comes back; a plugin disabled after three crashes shows nothing.

The text is untrusted: control, bidirectional and invisible characters are removed, whitespace is collapsed to single spaces and the result is cut at 32 characters. Items are marked with an icon, name their plugin in a tooltip and only use the room left by Orbit's own status items; items that do not fit are counted as `+N`. A transient notice takes their place while it is shown.

Safe Mode shows nothing. While items are shown, Orbit checks files and approvals again every 5 seconds, so a plugin that is disabled, removed, changed or revoked disappears.

## Command Palette delivery (`command.run`)

Approved plugins with a `process` and `contributes.commands` appear in Orbit's Command Palette (`Ctrl+K`) in the **Plugins** group as `<Plugin name>: <Command title>` with a `Plugin` badge.

When the user executes a command, Orbit revalidates the plugin files and grants on disk, starts the process if it is not already running, and sends a JSON-RPC 2.0 request on `stdin`:

```json
{"jsonrpc":"2.0","id":1,"method":"command.run","params":{"command":"hello.run"}}
```

The plugin must reply on `stdout` within **10 seconds** with a JSON-RPC 2.0 response matching `id`:

- **Success**: any JSON result value (for example `null` or `{}`):
  ```json
  {"jsonrpc":"2.0","id":1,"result":null}
  ```
- **Error**: a JSON-RPC error object whose `message` is sanitized, truncated, and shown to the user as a notice:
  ```json
  {"jsonrpc":"2.0","id":1,"error":{"code":-32000,"message":"Nothing to run"}}
  ```

If the plugin does not answer within 10 seconds, Orbit stops the process and shows a timeout notice without blocking the UI.

### Minimal Python example

```python
import json
import sys

for line in sys.stdin:
    msg = json.loads(line)
    if msg.get("method") == "command.run":
        cmd = msg.get("params", {}).get("command")
        if cmd == "hello.run":
            response = {"jsonrpc": "2.0", "id": msg["id"], "result": {"ok": True}}
        else:
            response = {
                "jsonrpc": "2.0",
                "id": msg["id"],
                "error": {"code": -32601, "message": f"unknown command: {cmd}"},
            }
        print(json.dumps(response), flush=True)
```

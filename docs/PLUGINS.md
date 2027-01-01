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

## Sidebar

`contributes.sidebar` declares a panel that Orbit draws natively (no WebView). It requires the `ui:sidebar` capability. A **Plugins** button appears on the activity rail while at least one approved plugin has a sidebar; all sidebars are stacked in that panel.

```json
"contributes": {
  "commands": [{ "id": "hello.run", "title": "Say hello" }],
  "sidebar": {
    "title": "Hello",
    "nodes": [
      { "type": "markdown", "text": "**Ready.** See the [docs](https://example.com)." },
      { "type": "badge", "text": "idle", "tone": "neutral" },
      { "type": "button", "label": "Say hello", "command": "hello.run" },
      { "type": "list", "items": [{ "label": "Inbox", "badge": "3", "command": "hello.run" }] },
      { "type": "tree", "items": [{ "label": "src", "children": [{ "label": "main.ts" }] }] }
    ]
  }
}
```

| Node | Fields |
| --- | --- |
| `markdown` | `text` |
| `badge` | `text`, optional `tone`: `neutral`, `success`, `warning`, `danger` |
| `button` | `label`, `command` |
| `list` | `items` (no `children`) |
| `tree` | `items`, each with `label` and optional `badge`, `command`, `children` |

Limits: 200 nodes and items together, 4 tree levels, 80 characters per title or label, 24 per badge, 4000 per markdown node (lines starting with more than 24 characters of indentation and list or quote markers are refused). Unknown fields and node types are rejected, and `command` must be one of the plugin's own `contributes.commands`.

The process replaces the nodes (not the title) with a notification:

```json
{ "jsonrpc": "2.0", "method": "sidebar.set", "params": { "nodes": [] } }
```

The payload is capped at 32 KiB. Bursts are coalesced to the latest one, at most every 200 ms; an invalid update is dropped whole and the last valid one stays. Opening the panel does not start the process: it starts on the first command, and until then the declared nodes are shown. When the process ends, the declared nodes return; after a crash a notice is shown, and a plugin disabled for crashing repeatedly shows only the notice. Revoked, disabled or changed plugins disappear, and nothing is shown in Safe Mode.

Links in markdown must be `http` or `https` and always ask for confirmation. Images are not loaded. Code blocks are shown without syntax highlighting. Control, bidirectional and invisible characters are removed, and a title, label or badge made only of them is refused.

## Creating a plugin

```bash
orbit plugin new dev.example.hello            # creates ./hello
orbit plugin new dev.example.hello ./my-dir   # or a folder you choose
orbit plugin validate ./hello
orbit plugin install ./hello
```

`new` writes a `plugin.json`, a `main.ts` and a `README.md`: a Deno plugin with one command and no dependencies. The folder must not exist or be an empty folder; nothing is overwritten and a symbolic link is refused. The manifest asks for the Orbit version that created it or a newer one. It works in Safe Mode.

### Examples and TypeScript types

[`examples/plugins`](../examples/plugins) has six working plugins: a prompt enricher, a tool guard, a WebView tab, a Lottie animation in a tab, a VRM model viewer and a sprite companion. Each passes `orbit plugin validate`; install one with `orbit plugin install examples/plugins/<name>`.

[`sdk/plugin-sdk`](../sdk/plugin-sdk) has TypeScript types for `plugin.json`, the process protocol and hooks, and `window.orbit`, kept in step with Orbit through one JSON Schema and `cargo test` (its README lists what is not checked). It is not published: copy the types you need into your plugin folder, because Orbit requires every module to be inside it.

## Deno runtime

Install [Deno](https://deno.com) yourself and keep `deno` in the `PATH` Orbit starts with. Without it the plugin does not start, Orbit says `deno is not installed or not in PATH (install Deno to run this plugin)`, and this does not count as a crash.

Orbit runs `deno run --no-prompt --no-remote --no-npm --no-config --no-lock <entry>`, with an absolute entry path, and sets `DENO_NO_UPDATE_CHECK=1` and `NO_COLOR=1`.

- A permission that was not granted is refused without asking. Files, environment, subprocesses, FFI and system information are never granted.
- `--allow-net=<hosts>` is added only with `net:allowlist` and `net.allow`.
- Remote and npm modules are refused, because the approved hash does not cover them. `deno.json` and lock files are ignored.
- `fs:workspace_read` is not turned into `--allow-read`: the Deno flag cannot keep secret files out or stop a symbolic link from leaving the folder. The capability is reserved for a host API of Orbit, which does not exist yet.
- Every module must be inside the plugin folder. Deno needs no permission to load what a module imports statically, and that would include local files the approved hash does not cover, so Orbit checks [the imports](#imports) and refuses a plugin that leaves its folder.

A minimal `main.ts`, with no imports:

```ts
const decoder = new TextDecoder();
let buffer = "";
for await (const chunk of Deno.stdin.readable) {
  buffer += decoder.decode(chunk, { stream: true });
  const lines = buffer.split("\n");
  buffer = lines.pop()!;
  for (const line of lines) {
    const { id, method } = JSON.parse(line);
    if (id === undefined) continue;
    const reply = method === "command.run"
      ? { result: { ok: true } }
      : { error: { code: -32601, message: "method not found" } };
    console.log(JSON.stringify({ jsonrpc: "2.0", id, ...reply }));
  }
}
```

### Imports

Orbit follows the static imports of the entry, and `import()` of a plain string, and refuses the plugin when one of them is not a file of its folder. This happens in `validate`, `install` and `update`, and every time an installed plugin is read, so one that was approved before this check existed is no longer listed or started until it is fixed and installed again. The error names the file and the line:

```text
main.ts:3 imports "../shared/util.ts", which is outside the plugin folder
```

- Import your own files by a plain relative path, such as `./lib/util.ts`, with the same upper and lower case as the file. Absolute paths, `file:`, `data:` and `blob:` addresses, `\`, `%` escapes and control characters are refused.
- JSON, text and WebAssembly imports follow the same rule, and so does what a WebAssembly module imports.
- Type-only imports count too: copy the types into the folder.
- Comments and strings are not told apart from code, so `// import "../old.ts"` is refused as well. Remove it, or write it in another way.
- `node:` modules are allowed. A computed `import()`, `require` and workers need read access, which Deno refuses when they run.
- Scripts that only a WebView tab uses are not checked here: they never run in Deno.

## Installing and managing plugins

Use `orbit plugin` from a terminal:

```bash
orbit plugin validate ./my-plugin
orbit plugin install ./my-plugin   # shows permissions and requires typing "yes"
orbit plugin install ./my-plugin.zip --sha256 <hash>
orbit plugin install github:owner/repo@v1.2.0
orbit plugin gallery                # plugins of the gallery
orbit plugin gallery search mascot
orbit plugin install gallery:dev.example.hello
orbit plugin update --check        # shows newer versions, installs nothing
orbit plugin update                # asks before each update
orbit plugin list
orbit plugin disable dev.example.hello
orbit plugin remove dev.example.hello                # keeps the stored data
orbit plugin remove dev.example.hello --delete-data  # deletes it too
```

An open Orbit notices what these commands approve, update, disable or remove within a few seconds; there is no need to restart it. In Safe Mode it stays paused.

On Windows, run `install` and `update` with `start /wait`, as in `start /wait orbit plugin install <source>`, from `cmd`.

Approvals are bound to the plugin `id`, `version`, SHA-256 hash of every file in the folder, and capability set. If any file changes or the plugin is disabled, Orbit stops listing and running it until it is re-approved.

### Zip files and GitHub

`install` accepts a folder, a zip file or a pinned GitHub source:

| Source | What is installed |
| --- | --- |
| `./my-plugin.zip` | The local file. |
| `github:owner/repo@v1.2.0` | The only `.zip` asset of that release. |
| `github:owner/repo@v1.2.0#my-plugin.zip` | That asset, when the release has several. |
| `github:owner/repo@<40-digit commit id>` | The source of the repository at that commit. |

- **Pinned:** a branch, `latest` or a short commit id is refused. A commit must be in the default branch, because GitHub also serves the commits of forks under the address of the original repository.
- **SHA-256:** `--sha256 <hash>` is compared with the zip file before anything is unpacked. The hash GitHub publishes for a release asset is always checked too. With neither, as for local files and commits, `install` shows the hash and says it was not verified. A matching hash means the file was not altered; it does not make the plugin trustworthy.
- **Layout:** `plugin.json` is at the top of the zip file, or inside its only top-level folder.
- **Refused:** unsafe or absolute paths, links and special files, duplicate names (also when only the case differs), encryption, zip64, entries whose two headers differ or whose data overlaps, content that does not match its declared size or checksum, more than 2,000 files and folders, more than 16 nested folders, and more than 50 MiB, packed or unpacked.
- **Network:** HTTPS only, and every redirect must stay on the GitHub download hosts. No credentials are sent, so private repositories are not supported.
- **Review:** the files are unpacked in a temporary folder and nothing in them is run. They are installed only after you type `yes`. Another version of an installed plugin is reviewed again: `install` lists its new permissions, network hosts and hooks, and approving it disables the previous version. See [Updates](#updates).
- In Safe Mode nothing is read, downloaded or installed.

### Gallery

The gallery is a list of installable plugins kept in the Orbit repository, in [`plugins/gallery.json`](../plugins/gallery.json). It has no entries yet.

`orbit plugin gallery` lists it, and `orbit plugin gallery search <words>` shows the plugins whose id, name or description has every word. `orbit plugin install gallery:<id>` installs one. A listing is not a review of the code: read the permissions before you approve.

- **Fetching:** only `https://raw.githubusercontent.com/cpracideli/orbit/main/plugins/gallery.json`, when you ask, with a 30 second timeout and a 256 KiB limit. It is not cached, and the address cannot be changed. Safe Mode does not read it. An error about the content of the index is shortened, without control characters.
- **Installing:** the entry only chooses the GitHub release and its SHA-256. The download then goes through the same [checks](#zip-files-and-github) and the same typed `yes` as any other install. The plugin must have the `id`, `version` and permissions of the entry, or nothing is installed. `--sha256` cannot be combined with it.
- **Updates:** a plugin installed from the gallery is recorded as a GitHub install, so [`update`](#updates) looks at the releases of its repository, not at the gallery.

Format, `schemaVersion` 1:

```json
{
  "schemaVersion": 1,
  "plugins": [
    {
      "id": "dev.example.hello",
      "name": "Hello",
      "description": "Says hello.",
      "source": "github:owner/repo@v1.0.0#hello.zip",
      "version": "1.0.0",
      "sha256": "<64 hexadecimal digits of the zip file>",
      "capabilities": ["storage"]
    }
  ]
}
```

Every field is required and no other is accepted. `source` must be a release, not a commit; `#<asset>.zip` is needed only when the release has several zip files. A name has up to 80 characters, a description up to 300, and there are at most 500 entries with distinct ids. One invalid entry, or an unknown `schemaVersion`, rejects the whole index. A test fails when the file in the repository is invalid. Only list a release that exists and installs, with the hash of its asset.

### Updates

`orbit plugin update [<id>] [--check]` looks for newer releases of one plugin, or of all of them. Orbit never looks for updates or installs them on its own. `--check` only shows the installed and available versions, and does not need an interactive terminal.

- **Which plugins:** those installed from GitHub, by release or by commit, whose files did not change since. Orbit records the source in `<config>/plugin-sources.json`. Plugins from a folder or a zip file are reported as not updatable, and so are those installed before Orbit kept this record: install them from GitHub again.
- **Which release:** among the 50 most recent ones of the same repository, the one with the highest version above the installed one. The version is read from the tag: `v1.2.0`, `1.2.0`, or `name-v1.2.0` and `name/v1.2.0` when the installed tag starts with the same name. Prereleases are offered only when the installed version is one. If you chose an asset with `#<asset>.zip`, the new release must have it too; the version in its name may change.
- **Checks:** the same as for a new install, SHA-256 included. The release must also have the same plugin `id`, the version its tag says, and a version higher than the installed one.
- **Review:** every update needs a typed `yes`, because it brings new code. New permissions, network hosts and hooks are listed first, and are granted only by that answer.
- **State:** an enabled plugin stays enabled, and a disabled one gets the new files but no approval. Stored data is kept.
- **Refusal or failure:** the installed version stays as it was. The approval moves to the new version in one last step.
- **Going back:** the previous version stays on disk, disabled. Install it again from its source to return to it; this does not undo changes the new version made to the stored data.
- In Safe Mode nothing is looked up or updated.

### Settings > Plugins

The desktop app manages the same folders and approvals. Open **Settings > Plugins**, or run **Plugins: open settings** from the Command Palette. Installed plugins are read only when that page opens, off the UI thread.

Each plugin has one row (the approved version, or else the highest one) with its id, version, capabilities and state:

| State | Meaning |
| --- | --- |
| Enabled | Approved and unchanged. |
| Disabled | Not approved. |
| Needs review | Its files or capabilities changed, or it is a new version of an approved plugin. |
| Paused | Safe Mode is on. |

- **Approving** happens only in the **Permissions Review** dialog. Turning a disabled plugin on opens it. It shows the SHA-256 prefix and every requested capability, warns about `process:unsandboxed` and about `ai:pre_prompt` seeing raw prompts, and lists sensitive permissions that were not requested.
- **Install from Folder** reads the manifest of a local folder, shows the same dialog, and copies the files only after **Allow and enable**. Zip files and GitHub sources are installed with `orbit plugin install` only, for now.
- **Disable** withdraws the approval of every version. **Remove** asks for confirmation and deletes every installed version; data in `plugin-data` is kept (see `orbit plugin remove --delete-data` below).
- Folders that could not be loaded are listed with the reason and can be removed.

#### Safe Mode

The **Safe Mode** switch writes `enabled = false` to the `[plugins]` section of `config.toml` (the default, `true`, is not written). It stops the plugin processes and pauses every plugin while keeping approvals. `--no-plugins` and `ORBIT_NO_PLUGINS=1` force it, and the page then shows the reason instead of the switch. The `orbit plugin` CLI does not read this setting.

## Process protocol (stdio JSON-RPC 2.0)

Plugin processes communicate with Orbit over stdin and stdout using newline-delimited JSON-RPC 2.0 objects:

- **Framing**: one JSON object per line (`\n`-terminated), UTF-8, maximum 1 MiB per message. Batches are not supported. Writing malformed JSON or an oversized line terminates the process and counts as a crash.
- **Logging**: write diagnostic logs to `stderr` (Orbit keeps the last 64 KiB). Never write non-JSON-RPC output to `stdout`.
- **Environment**: Orbit clears the environment before spawning and passes only a small platform allowlist (`PATH` with absolute entries only, `HOME`, `TMPDIR`, `TZ`, `LANG`, `LC_ALL`, `LC_CTYPE` on Unix; system/user basics on Windows). Orbit secrets, vault values, and `ORBIT_*` variables are never passed.
- **Lifecycle**: processes start lazily on first command execution (from the palette or a status bar item) and stay running to handle subsequent commands. Orbit closes `stdin` to request shutdown, then kills the entire process tree (process group on Unix, Job Object on Windows) after a 2-second grace period or immediately when Orbit exits. Three crashes within 5 minutes disable the plugin for the rest of the Orbit session.
- **Plugin-to-Orbit requests**: the only host methods are [`storage.*`](#storage) and [`events.subscribe` / `events.unsubscribe`](#events); any other request receives `-32601` (`method not found`).

## Storage

With the `storage` capability a running process can keep JSON values between runs. Orbit stores them in `<config>/plugin-data/<id>/storage.json`, shared by all versions of the plugin id. The file is readable only by your user on Unix and is **not encrypted**: do not store secrets in it.

Send a JSON-RPC **request** (with an `id`); storage notifications are ignored.

| Method | Params | Result |
| --- | --- | --- |
| `storage.get` | `{"key": "k"}` | `{"found": true, "value": ...}`, or `{"found": false, "value": null}` |
| `storage.set` | `{"key": "k", "value": ...}` | `null` |
| `storage.delete` | `{"key": "k"}` | `{"deleted": true}` or `{"deleted": false}` |
| `storage.keys` | `{}` or none | `{"keys": ["a", "b"]}`, sorted |

```json
{"jsonrpc":"2.0","id":"s1","method":"storage.set","params":{"key":"count","value":3}}
```

Limits:

- Keys: 1 to 128 ASCII letters, digits, `.`, `-`, `_` or `:`. At most 1000 keys.
- Values: any JSON (including `null`), at most 512 KiB serialized and 64 levels of nesting.
- 5 MiB per plugin, counted as the size of the storage file (keys and JSON syntax included).

Errors: `-32602` invalid params, `-32601` unknown method, `-32001` not allowed, `-32002` limit exceeded, `-32603` storage unavailable (for example a damaged file, which Orbit never overwrites).

Approvals are read again for every request, so disabling or removing a plugin takes effect on its next call. Nothing is answered in Safe Mode or while a process is being stopped, and requests still unread when a process exits are dropped, so wait for the response before exiting. Writes are atomic and serialized across threads and Orbit processes.

`orbit plugin remove` keeps the data by default, so that reinstalling does not lose it; any plugin installed later with the same `id` and the `storage` capability can read it, and `install` says so. Use `--delete-data` to delete it, also after the plugin was already removed.

## Events

With the `events:read` capability a running process can be told when an agent changes status or a terminal closes. Events carry only statuses and ids, never terminal output, prompts, commands, titles or paths.

Send a JSON-RPC **request** (with an `id`); notifications are ignored.

| Method | Params | Result |
| --- | --- | --- |
| `events.subscribe` | `{"events": ["agent.status", "terminal.closed"]}` (at least one) | `{"events": [...]}`, everything now subscribed |
| `events.unsubscribe` | `{"events": [...]}`, or `{}` or none for all | `{"events": [...]}`, what is left |

Each event is a notification named `events.event`:

```json
{"jsonrpc":"2.0","method":"events.event","params":{"event":"agent.status","terminal":"ab12cd34","status":"waiting_input","dropped":0}}
{"jsonrpc":"2.0","method":"events.event","params":{"event":"terminal.closed","terminal":"ab12cd34","dropped":0}}
```

`status` is `idle`, `running`, `waiting_input` or `exited`. `terminal` is the same short id the local API uses.

- Subscriptions last as long as the process. A subscription does not start a plugin and no past or current state is replayed: you receive the changes that happen afterwards.
- Orbit never waits for a plugin. Each plugin has a queue of 64 events; when it is full the **oldest** event is dropped. `dropped` says how many were lost before the event that carries it.
- Delivery is best effort and may take about 100 ms.
- Errors: `-32602` invalid params or unknown event name, `-32001` not allowed.
- Approvals are read again before events are sent, so disabling or removing a plugin stops them at once. Changed files are noticed within 5 seconds and stop the process. Safe Mode runs no plugin.

## AI hooks

A hook is declared in `hooks` and needs a process and its capability:

| Point | Capability | Runs | Accepted results besides `continue` |
| --- | --- | --- | --- |
| `prompt.transform` | `ai:pre_prompt` | in order | `replace_prompt`, `add_context`, `block` |
| `prompt.context` | `ai:pre_prompt` | in order | `add_context`, `block` |
| `response.observe` | `ai:post_response` | in parallel | `actions` |
| `tool.guard` | `ai:tool_guard` | in parallel | `block`, `ask_user` |
| `flow.node.before` | `flow:hooks` | in order | `replace_prompt`, `add_context`, `block` |
| `flow.node.after` | `flow:hooks` | in order | `replace_prompt` (the node summary), `block` (fails the node) |

There is no `allow` result: a plugin can only tighten what Orbit does.

Orbit sends a `hook.run` request and the result is one object tagged by `type`:

```json
{"jsonrpc":"2.0","id":"hook-1","method":"hook.run","params":{"point":"prompt.transform","text":"Fix the bug","tool":null,"origin":null}}
{"jsonrpc":"2.0","id":"hook-1","result":{"type":"replace_prompt","text":"Fix the bug. Add a test."}}
```

Other results: `{"type":"continue"}`, `{"type":"add_context","text":"..."}`, `{"type":"block","reason":"..."}`, `{"type":"ask_user","reason":"..."}` and `{"type":"actions","items":[{"type":"queue_prompt","text":"..."}]}`. `queue_prompt` also needs `agents:prompt`.

- **Gating**: only approved plugins whose files match the approval are started or called, and nothing runs in Safe Mode. The approval is read again when an answer arrives, so revoking it drops the answer.
- **Time**: each plugin has 1 s, or its `timeoutMs` (at most 10 s). A run has 2 s in total, raised to the longest `timeoutMs` in it. Starting a process counts against the total.
- **Failure** (timeout, crash, error, unknown or invalid result): the run goes on without that plugin. With `onFailure: "ask"`, and always for `tool.guard`, the user is asked. A guard disabled after repeated crashes also asks.
- **Order**: each transform receives the text left by the previous one. The first `block` ends the run.
- **Loops**: a prompt queued by a plugin carries `origin` (`plugin`, `depth`). At depth 1, `queue_prompt` actions are ignored.
- **Limits**: text and total added context 256 KiB each, reasons 1 KiB, 4 actions per result.

### Prompt hooks

`prompt.transform` and then `prompt.context` run before Orbit writes a prompt to an agent: from the composer, the queue, the agent map, Git, diff and output card actions, agent races, the local API, paired devices and session handovers. Keystrokes in the terminal, and the raw terminal input of the local API and of paired devices, are never changed. A prompt sent from inside Claude Code only gets `prompt.context`, as described below. The agents of a Flow have [their own hooks](#flow-hooks).

- `text` is everything the agent would read, including Orbit's semantic context block. If a plugin changes that block, the prompt is sent as one paste instead of two.
- Added context goes at the end, under `[Context from plugin <id>]`. Control characters are removed from what plugins return.
- Plugins run in the order of their ids. The time limits apply to each of the two points.
- Meanwhile the tab shows **Preparing prompt…**. **Skip** sends the prompt as it was written and **Cancel** does not send it. Prompts of one session keep their order.
- A blocked or cancelled prompt goes back to the prompt composer of its tab.
- Before writing, Orbit checks again that the agent is running, has no open question and has no new text typed in it. If it cannot write, or a hook with `onFailure: "ask"` failed, the user decides.
- For an agent that was just opened, plugins may not make the prompt larger than one command-line argument (128 KiB, or 32,767 characters on Windows).
- A plugin approved while Orbit is open is noticed when the Command Palette opens.

### Prompts typed in Claude Code

Claude Code reports each prompt to Orbit before it starts, through its `UserPromptSubmit` hook. For a tab where Orbit set up that hook, `prompt.context` runs then. `prompt.transform` does not, because Claude Code cannot replace a prompt.

- `text` is what Claude Code reports. It may put `<pasted_content id="...">` tags around pasted text.
- Added context goes to Claude Code as `additionalContext`, with the same `[Context from plugin <id>]` labels and without control characters. All of it together is cut at 10,000 characters, because Claude Code moves a longer one to a file.
- `block` keeps the prompt from Claude and shows the reason in the terminal. No turn starts and no undo point is saved.
- If a hook with `onFailure: "ask"` fails, the prompt is blocked once with a message. Sending the same prompt again sends it without the check.
- A prompt that automatic tasks keep for a split does not reach the plugins at this point.
- A prompt that Orbit wrote after its plugins got it, or after **Skip**, is not given to them a second time. Orbit remembers a hash of it, never the text, for one use, for up to 30 minutes and for the last 256 prompts. Typing the same text again is a new prompt.
- **Time**: Claude Code waits 5 seconds. Orbit answers within 4.5: at most 2 for all the plugins, even if a `timeoutMs` asks for more, and then up to 3 for the undo point, within what is left. If the undo point is not ready by then, Claude starts and it is finished in the background.
- Without an approved `prompt.context` hook, or in Safe Mode, the prompt goes on at once.

Other agents only notify Orbit, so plugins do not see what is typed in them.

### Response hooks

`response.observe` runs when an agent finishes a turn, in a tab where Orbit set up its hooks (Claude Code) or its status plugin (OpenCode). GitHub Copilot CLI does not send its response, a turn that ends in an error is not observed, and Flow does not call this hook: it has [`flow.node.after`](#flow-hooks).

- `text` is the whole last message of the agent, with the secrets Orbit recognizes replaced by `••••` and without control characters. Masking follows known patterns, so it cannot promise to find every secret. After 256 KiB the text is cut at the end of a line or word.
- `origin` is `null`, or the plugin whose follow-up started the turn.
- Plugins run at the same time and never delay the agent or the window. They cannot change the response. A plugin that fails or is late is left out, without a notice, also with `onFailure: "ask"`.
- `queue_prompt` adds a prompt to the request queue of the same tab, and Orbit says which plugin did it. It is sent when the agent is free, goes through the prompt hooks with its `origin`, and can be edited or removed while it waits. A paused queue keeps it.
- If the tab closed or its agent ended, nothing is queued. Closing the tab removes the follow-ups that still wait.
- The response to a follow-up cannot queue another one, until the agent gets a prompt that is not from a plugin.
- Without an approved `response.observe` hook, or in Safe Mode, the response goes to no plugin.

### Tool guard

`tool.guard` runs before Claude Code uses a tool, also one that never asks for permission. Other agents and Flow do not call this hook.

- `tool` is the name Claude Code gives the tool (`Bash`, `Edit`, `mcp__server__action`) and `text` is its arguments as compact JSON. They are not masked, because a guard has to see what really runs, so approve only guards you trust with them.
- **Order**: a `block` from any guard, then an `ask_user`, then the autonomy level of *Settings > Agents*, then the user. A blocked tool does not run and Claude gets the reason. A tool to ask about always waits for the user, even with full autonomy.
- A guard can never allow a tool. `continue` leaves the usual rules of Claude Code and Orbit in charge.
- **When a guard cannot answer** (timeout, crash, invalid result, disabled after repeated crashes, or a worker that is gone) the user is asked. This also happens when the arguments are larger than 256 KiB, because the guards only get the beginning. A plugin that is disabled, removed or changed is no longer approved, so it guards nothing.
- **Time**: guards run at the same time, each with 1 s or its `timeoutMs` (at most 10 s). Orbit answers within 12 seconds and Claude Code waits 15. Every tool waits for the guards, so answer fast.
- Claude Code reports its tools (the `PreToolUse` hook) only in tabs opened while a plugin with `ai:tool_guard` is approved. In a tab opened before that, only the tools that ask for permission are checked, when they ask. Open the tab again to check all of them.
- A tool that was checked and then asks for permission is not checked twice. Orbit remembers a hash of the call, never its arguments, for up to 10 minutes, for the last 128 calls of each tab, until the tab closes.
- Tabs need the Claude Code hooks of Orbit (*follow agent*, Claude Code 2.1.80 or newer). A report larger than 2 MiB is not read, and Claude Code goes on by its own rules.
- Without an approved guard, or in Safe Mode, tools are not reported and nothing waits.

### Flow hooks

`flow.node.before` runs before a Flow starts an agent: for each step, the planner and the advisor. `flow.node.after` runs when a step ends well, before the steps that depend on it start. Both need `flow:hooks`, and both also run for a Flow started from a paired device.

**Before**

- `text` is everything the agent would read: the task, linked notes, semantic context, the outcomes of earlier steps and how to report the result. It is not masked. A plugin that replaces it should keep the instructions about the answer: without them the planner gives no valid plan, and a step falls back to its last paragraph as the summary.
- Added context goes at the end, under `[Context from plugin <id>]`. Control characters are removed from what plugins return.
- `block` keeps the agent from starting. A step fails with the plugin and its reason in its output, without a retry or advice. A blocked planner ends the Flow with that error. A blocked advisor counts as an advisor that failed: the plan is kept as it was, a step that asked for help stays failed, and the final result is written without it.
- A changed prompt that is empty, or larger than one command-line argument (128 KiB, or 32,767 characters on Windows), stops the agent in the same way.
- The hook runs again for each attempt of a step, but once for a planner that has to switch to another model.

**After**

- `text` is the summary of the step (at most 1,500 characters, secrets masked). `replace_prompt` changes only that. The new text gets the same limit and masking. Plugins neither see nor change the commit, the changed files, the verdict, the tests or the exit code.
- `block` turns the step into a failed one, with the reason in its output. The steps that depend on it are skipped. Its commit stays in its worktree and is not used.
- It does not run for a step that failed or was stopped, nor for the answers of the planner and the advisor, because those are a plan and advice that Orbit reads, not a result passed between steps.

**Both**

- Plugins run in the order of their ids, away from the window, with the time limits above.
- **Failure**: by default the Flow goes on without the plugin. With `onFailure: "ask"`, the step stops as **needs attention** and the steps that depend on it are skipped. Run the step again to retry it and them. The planner and the advisor have no such state, so they stop as if blocked.
- Stopping the Flow or the step does not wait for a plugin.
- A Flow uses these hooks if a plugin with `flow:hooks` is approved when it starts, also when its steps run again. One approved later counts from the next Flow. A plugin that is disabled, removed or changed stops being called at once.
- In a request that automatic tasks split, a planner that is stopped gives the whole request back to the agent of the tab, where the [prompt hooks](#prompt-hooks) apply.
- Without an approved hook, or in Safe Mode, a Flow does not wait for anything.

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

## Native companions

A companion is a small character that shows what your agents are doing. It is declared in `contributes.companions` and needs `ui:companion`:

```json
"capabilities": ["ui:companion"],
"contributes": { "companions": [{ "id": "buddy", "renderer": "sprite", "entry": "buddy/atlas.json" }] }
```

Orbit draws `sprite` and `svg` companions natively, without a WebView. Other renderers are not drawn.

There is no docked WebView companion yet. To show a Lottie animation, use a [WebView tab](#webview-tabs), as [`examples/plugins/lottie-mascot`](../examples/plugins/lottie-mascot) does. Such a page cannot follow agents, because tab pages receive no events yet. The page policy allows no remote files, so ship the player inside the plugin.

[`examples/plugins/vrm-viewer`](../examples/plugins/vrm-viewer) shows a `.vrm` model in a tab, with the same limits. The page reads the file you pick with `<input type="file">`. The policy blocks `blob:` addresses, which three.js uses for the images inside a model, so the example decodes them with `createImageBitmap` instead. There is no Live2D example: its SDK is proprietary.

- **Docked** (default): a card in the bottom-right corner of the window, over the workspace. **Floating**: drag the card anywhere between the top bar and the status bar. Menus and dialogs stay above it, and only the card takes the pointer.
- **Click** the card to open the session it is talking about; a finished or failed result is then marked as seen. Focusing that tab does the same.
- The card has *Float / Dock*, *Next* (with more than one companion) and *Hide*. The palette has `Companion: Show / Hide`, `Companion: Switch Docked / Floating` and `Companion: Next Companion`. Mode, position and visibility last until Orbit closes.
- Companions load after the startup restore. Orbit checks them again every 5 seconds, so a plugin that is disabled, revoked, changed or removed disappears. Nothing is loaded in Safe Mode.
- Only a multi-frame sprite redraws by itself. `svg` companions, a single frame, reduced motion, the software renderer and a hidden card never schedule a redraw.
- A sprite sheet may be at most 4096 pixels on each side and its frames at most 64 MiB once decoded. A frame outside the image rejects the companion. Frames larger than 256 pixels are scaled down. Orbit loads at most 32 companions.
- Embedded browser views are separate system windows and are drawn over the card.

### States

The states are `idle`, `thinking`, `working`, `finished`, `error` and `needs_approval`. With several sessions, the most urgent is shown: `needs_approval`, `error`, `finished`, `working`, `thinking`, `idle`; among equals, the one that changed last.

`finished` and `error` stay while the agent sits at its prompt, until you see them, the agent starts something new, asks for something specific or its tab closes. Agents without hooks are read from the screen: they never show `thinking`, and their state is marked as not precise.

### Files

`entry` and the paths inside JSON files use `/`, stay inside the plugin and cannot be symbolic links. A path inside a JSON file is relative to the folder of that file. Unknown fields and state names are errors. Every map of states needs `idle`, which also stands in for the states you leave out.

### `sprite`

`entry` is an atlas of at most 256 KiB over a PNG or WebP sheet of at most 8 MiB:

```json
{
  "schemaVersion": 1,
  "image": "sheet.png",
  "frameWidth": 64,
  "frameHeight": 64,
  "fpsIdle": 8,
  "fpsActive": 24,
  "states": {
    "idle": [{ "x": 0, "y": 0 }, { "x": 64, "y": 0, "durationMs": 400 }],
    "working": [{ "x": 0, "y": 64, "w": 96 }]
  }
}
```

- `x` and `y` are the top left corner of a frame, in pixels. `w` and `h` default to the frame size. Sizes go from 1 to 2048.
- `fpsIdle` (1 to 12, default 12) applies to `idle` and `fpsActive` (1 to 30, default 30) to the other states; values outside are clamped.
- `durationMs` replaces the frame rate for one frame. It cannot go faster than 12 fps in `idle` or 30 fps elsewhere, nor last more than a minute.
- Animations loop. A hidden companion, reduced motion and the software renderer show the first frame, without timers.

### `svg`

`entry` is one `.svg` file, used for every state, or a `.json` state map:

```json
{ "schemaVersion": 1, "states": { "idle": "idle.svg", "error": "error.svg" } }
```

Each SVG is UTF-8, at most 512 KiB, and starts with `<svg`, after an optional XML declaration and comments. It must be static and self-contained: no scripts, event handlers, `foreignObject`, DOCTYPE, processing instructions, CSS imports or escapes. `href`, `src` and CSS `url()` may only point inside the same document (`#id`), so embed no `data:` images.

Orbit also refuses a drawing that would be slow to draw: elements and references nested more than 64 levels deep, more than about 5,000 elements counting what `<use>` repeats (long path data, letters, filter steps, masks and clip paths count for more), patterns, markers, dashed strokes, and the `feTurbulence`, `feMorphology`, `feConvolveMatrix` and `feImage` filters. Ids must be unique, and a `<style>` may use `url()` only for gradients.

## WebView tabs

Open a tab from the Command Palette (`<plugin>: Open tab: <title>`). Tabs are not restored after a restart. Orbit embeds them on Windows (WebView2) and macOS (WKWebView, with a non-persistent data store). On Linux, where embedded WebViews do not work on Wayland, the tab shows `fallback` under an **Open in window** button that opens the page in a window of its own; closing the tab closes the window, and closing the window leaves the tab ready to open it again. Without a WebView, or if one cannot be created, the tab shows `fallback` or a notice. Disabling, revoking or changing the plugin, or Safe Mode, removes the WebView. An embedded page is hidden while an Orbit dialog or the floating terminal is open; a page in its own window stays visible. Requests for the camera and microphone are always denied. So are requests for location and clipboard reading on Windows and Linux; on macOS Orbit is not asked about those two and WebKit's own rules apply.

The page has `window.orbit` with `apiVersion`, `call(method, params)`, `commands.run(id, args)` and `theme.current()`. Only `theme.current` and `commands.run` without `args` are executed; every other method answers `not_supported`.

`contributes.tabs` requires `ui:tab`. A plugin may declare up to 8 tabs:

```json
{ "id": "main", "title": "Focus Buddy", "entry": "ui/index.html",
  "fallback": [{ "type": "markdown", "text": "The chart needs a WebView, which this system does not have." }] }
```

`entry` must be an `.html` file inside the plugin. `fallback` takes the same nodes and limits as the [sidebar](#sidebar) and is shown where there is no WebView; without it Orbit shows a notice. Hooks and commands keep working.

### Assets

A tab loads its files from `orbit-plugin://<plugin id>/<path>`, only while the plugin is approved and its files are the approved ones. Paths that leave the version folder, links, files over 8 MiB and unknown types are refused. Served types: `html`, `js`, `mjs`, `css`, `json`, `txt`, `svg`, `png`, `jpg`, `jpeg`, `gif`, `webp`, `ico`, `woff`, `woff2`, `wasm`. Every response carries:

```
Content-Security-Policy: default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'; frame-src 'none'; form-action 'none'
```

Inline scripts, inline styles and `data:` URLs are therefore blocked.

### Messages

A call and its answer are JSON texts of at most 256 KiB:

```json
{ "v": 1, "id": "1", "view": "<view id>", "method": "storage.get", "params": { "key": "count" } }
{ "v": 1, "id": "1", "ok": true, "result": 3 }
{ "v": 1, "id": "1", "ok": false, "error": { "code": "denied", "message": "capability not granted" } }
```

Events arrive as `{ "v": 1, "event": "agent.status", "payload": {} }`. Unknown fields and methods are refused, and the view, the origin of the document and the capability are checked on every call. Every call needs `ui:tab`, plus:

| Method | Params | Also needs |
|---|---|---|
| `events.subscribe`, `events.unsubscribe` | `name` | `events:read` |
| `commands.run` | `id` (own command), `args` | `commands` |
| `storage.get` | `key` | `storage` |
| `storage.set` | `key`, `value` | `storage` |
| `workspace.readText` | `path` (relative) | `fs:workspace_read` |
| `theme.current` | | |
| `net.fetch` | `url` (`https`, listed in `net.allow`), `init` | `net:allowlist` |
| `process.request` | `method`, `params` | a `process` |

`net.fetch` and `process.request` are validated and then answer `not_supported`.

### Host obligations

The message checks above do not touch the file system or the network. Whatever executes a validated call must also:

- `workspace.readText`: only the path text is validated. Refuse symlinks and junctions that resolve outside the workspace, checking the resolved path of the file that is actually read.
- `net.fetch` (before it is enabled): resolve the host and refuse private, loopback, link-local and other non-public addresses, connect only to an address that passed that check, and check every redirect again against `net.allow` and the same address rules.

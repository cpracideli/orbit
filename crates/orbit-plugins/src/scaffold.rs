//! The files of a new plugin: a Deno plugin with one command and no
//! dependencies.
//!
//! Writes only inside the folder it is given and never overwrites a file.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use semver::Version;
use serde_json::json;

use crate::manifest::{is_reserved_name, is_valid_id, MANIFEST_FILE, PLUGIN_API};

const MAIN_TS: &str = r#"// An Orbit plugin: JSON-RPC 2.0 over stdin and stdout, one JSON object per line.
// stdout is only for the protocol, so log with console.error.
// Orbit refuses remote and npm imports: keep every module inside this folder.

type Request = {
  id?: number | string;
  method?: string;
  params?: { command?: string; point?: string; text?: string };
};

type Reply =
  | { result: unknown }
  | { error: { code: number; message: string } };

function handle(request: Request): Reply {
  if (request.method === "command.run" && request.params?.command === "hello") {
    return { result: { message: "Hello from your plugin!" } };
  }
  // To run a hook, list it under "hooks" in plugin.json, add its capability
  // (for example "ai:pre_prompt") and answer "hook.run":
  //
  // if (request.method === "hook.run" && request.params?.point === "prompt.context") {
  //   return { result: { type: "add_context", text: "Run the tests before you finish." } };
  // }
  return { error: { code: -32601, message: "method not found" } };
}

const encoder = new TextEncoder();
const decoder = new TextDecoder();

async function send(message: unknown) {
  let bytes = encoder.encode(JSON.stringify(message) + "\n");
  while (bytes.length > 0) {
    bytes = bytes.subarray(await Deno.stdout.write(bytes));
  }
}

let buffer = "";
// The loop ends when Orbit closes stdin.
for await (const chunk of Deno.stdin.readable) {
  buffer += decoder.decode(chunk, { stream: true });
  const lines = buffer.split("\n");
  buffer = lines.pop() ?? "";
  for (const line of lines) {
    try {
      const request: Request = JSON.parse(line);
      // Notifications and responses need no answer.
      if (request.id === undefined || request.method === undefined) continue;
      await send({ jsonrpc: "2.0", id: request.id, ...handle(request) });
    } catch (error) {
      console.error("could not handle a message:", error);
    }
  }
}
"#;

const README: &str = "# {name}

An Orbit plugin that runs on [Deno](https://deno.com), which you need to install.

```bash
orbit plugin validate .
orbit plugin install .
```

Then run **{name}: Say hello** from the Command Palette (`Ctrl+K`).
After any change to this folder, install it again to approve it.

## Hooks

Add the hook to `hooks` and its capability to `capabilities` in `plugin.json`,
then answer `hook.run` in `main.ts`:

```json
\"capabilities\": [\"commands\", \"ai:pre_prompt\"],
\"hooks\": [{ \"point\": \"prompt.context\" }]
```

## Network

A plugin has no network access unless `plugin.json` asks for it:

```json
\"capabilities\": [\"commands\", \"net:allowlist\"],
\"net\": { \"allow\": [\"api.example.com:443\"] }
```

Keep the `commands` capability while the plugin contributes commands.
The full guide is `docs/PLUGINS.md` in the Orbit repository.
";

fn check_id(id: &str) -> Result<(), String> {
    if is_valid_id(id) {
        Ok(())
    } else {
        Err(format!(
            "invalid plugin id {id:?}: use a lowercase reverse-DNS id such as dev.example.hello"
        ))
    }
}

/// The folder name used when none is given: the last part of the id.
pub fn default_folder(id: &str) -> Result<&str, String> {
    check_id(id)?;
    let last = id.rsplit('.').next().unwrap_or(id);
    if is_reserved_name(last) {
        return Err(format!(
            "{last:?} is a reserved folder name: give the folder"
        ));
    }
    Ok(last)
}

/// `dev.example.hello-world` is named `Hello World`.
fn display_name(id: &str) -> String {
    let last = id.rsplit('.').next().unwrap_or(id);
    let words: Vec<String> = last
        .split('-')
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            let first = chars.next().map(|c| c.to_ascii_uppercase());
            first.into_iter().chain(chars).collect()
        })
        .collect();
    words.join(" ")
}

/// Refuses Windows reserved device names for the target folder and any
/// missing parent folders that [`create`] would create.
fn check_folder_name(dir: &Path) -> Result<(), String> {
    let mut current = Some(dir);
    while let Some(path) = current {
        if path != dir && fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
            break;
        }
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if is_reserved_name(name) {
                return Err(format!("{name:?} is a reserved folder name"));
            }
        }
        current = path.parent();
    }
    Ok(())
}

/// Writes a new plugin with this id into `dir`, which must be empty or not
/// exist. It asks for `orbit` or a newer version.
pub fn create(dir: &Path, id: &str, orbit: &Version) -> Result<(), String> {
    check_id(id)?;
    // Dropping a trailing separator keeps a link from being followed.
    let dir: PathBuf = dir.components().collect();
    check_folder_name(&dir)?;
    let fail = |e: io::Error| format!("{}: {e}", dir.display());
    match fs::symlink_metadata(&dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if let Some(parent) = dir.parent() {
                fs::create_dir_all(parent).map_err(fail)?;
            }
            fs::create_dir(&dir).map_err(fail)?;
        }
        Err(e) => return Err(fail(e)),
        Ok(found) if found.is_dir() => {
            if fs::read_dir(&dir).map_err(fail)?.next().is_some() {
                return Err(format!("{} is not empty", dir.display()));
            }
        }
        Ok(_) => return Err(format!("{} is not a real folder", dir.display())),
    }
    let name = display_name(id);
    let manifest = json!({
        "schemaVersion": 1,
        "id": id,
        "name": name,
        "version": "0.1.0",
        "engines": { "orbit": format!(">={orbit}"), "pluginApi": PLUGIN_API },
        "process": { "runtime": "deno", "entry": "main.ts" },
        "capabilities": ["commands"],
        "contributes": { "commands": [{ "id": "hello", "title": "Say hello" }] },
    });
    let readme = README.replace("{name}", &name);
    for (file, content) in [
        (MANIFEST_FILE, format!("{manifest:#}\n")),
        ("main.ts", MAIN_TS.to_string()),
        ("README.md", readme),
    ] {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join(file))
            .and_then(|mut f| f.write_all(content.as_bytes()))
            .map_err(fail)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::inspect;

    const ORBIT: Version = Version::new(0, 121, 0);

    #[test]
    fn a_new_plugin_is_valid() {
        let root = tempfile::tempdir().unwrap();
        // Missing parents are created; an empty folder is accepted.
        let new = root.path().join("a").join("b");
        let empty = root.path().join("empty");
        fs::create_dir(&empty).unwrap();
        for dir in [new, empty] {
            create(&dir, "dev.example.hello-world", &ORBIT).unwrap();
            let plugin = inspect(&dir, &ORBIT).unwrap();
            assert_eq!(plugin.manifest.name, "Hello World");
            assert_eq!(plugin.manifest.engines.orbit, ">=0.121.0");
            assert!(dir.join("README.md").is_file());
        }
        let pre = Version::parse("0.122.0-rc.1").unwrap();
        let dir = root.path().join("pre");
        create(&dir, "dev.example.a", &pre).unwrap();
        inspect(&dir, &pre).unwrap();
    }

    #[test]
    fn invalid_ids_write_nothing() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("x");
        for id in ["", "hello", "Dev.Example", "dev..a", "../a.b", "dev.a/b"] {
            assert!(create(&dir, id, &ORBIT).is_err(), "{id}");
            assert!(default_folder(id).is_err(), "{id}");
            assert!(!dir.exists());
        }
        assert_eq!(default_folder("dev.example.hello"), Ok("hello"));
        assert!(default_folder("dev.example.con").is_err());
    }

    #[test]
    fn nothing_is_overwritten() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("file");
        fs::write(&file, "keep").unwrap();
        assert!(create(&file, "dev.example.a", &ORBIT).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "keep");
        // The folder that holds it is not empty.
        assert!(create(root.path(), "dev.example.a", &ORBIT).is_err());
        assert!(!root.path().join(MANIFEST_FILE).exists());
    }

    #[test]
    fn reserved_folder_names_are_refused() {
        let root = tempfile::tempdir().unwrap();
        for name in ["con", "NUL.txt", "com1", "lpt9", "con "] {
            let dir = root.path().join(name);
            let err = create(&dir, "dev.example.a", &ORBIT).unwrap_err();
            assert!(err.contains("reserved"), "{name}: {err}");
        }
        let nested = root.path().join("con").join("sub");
        let err = create(&nested, "dev.example.a", &ORBIT).unwrap_err();
        assert!(err.contains("reserved"), "{err}");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn symbolic_links_are_refused() {
        let root = tempfile::tempdir().unwrap();
        let real = root.path().join("real");
        fs::create_dir(&real).unwrap();
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let slashed = PathBuf::from(format!("{}/", link.display()));
        let dotted = link.join(".");
        let dangling = root.path().join("dangling");
        std::os::unix::fs::symlink(root.path().join("missing"), &dangling).unwrap();
        for dir in [link, slashed, dotted, dangling] {
            assert!(create(&dir, "dev.example.a", &ORBIT).is_err());
        }
        assert_eq!(fs::read_dir(&real).unwrap().count(), 0);
    }
}

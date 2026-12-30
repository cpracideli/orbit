//! `orbit plugin` subcommand: creates, lists, validates, installs, disables and removes plugins without
//! opening a window and without running any plugin code.
//!
//! Installing always asks the person at the terminal; there is no flag that approves for them.
//! Safe Mode (`--no-plugins` or `ORBIT_NO_PLUGINS=1`) stops `list` from reading the installed
//! plugins and refuses `install`. `new` and `validate` only touch the folder they are given, and `disable`
//! and `remove` keep working so that a bad plugin can always be turned off. `remove` keeps the
//! data a plugin stored unless `--delete-data` is given.

use std::ffi::{OsStr, OsString};
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use orbit_plugins::safe_mode::{ENV_VAR, FLAG};
use orbit_plugins::{
    inspect, safe_mode, scaffold, scan, storage, store, Capability, GrantStatus, Plugin,
    SafeModeReason,
};
use semver::Version;

const USAGE: &str = "Usage: orbit plugin [--no-plugins] <command>\n\
     \n  new <id> [folder]\
     \n                    create a new Deno plugin, by default in ./<last part of the id>\
     \n  list              show the installed plugins and whether they are approved\
     \n  validate <path>   check a plugin folder without installing it\
     \n  install <folder>  install a local folder after you approve its permissions\
     \n  disable <id>      withdraw the approval of a plugin and keep its files\
     \n  remove <id>       delete a plugin and its approval, keeping its stored data\
     \n  remove <id> --delete-data\
     \n                    also delete everything the plugin stored";

const DELETE_DATA: &str = "--delete-data";

struct Context<'a> {
    config_dir: PathBuf,
    orbit: Version,
    safe_mode: Option<SafeModeReason>,
    /// Whether a person can be asked: input and output are both a terminal.
    interactive: bool,
    input: &'a mut dyn BufRead,
    out: &'a mut dyn Write,
}

/// Runs `orbit plugin` when that is the command. Returns `None` otherwise.
pub fn run_from_args(args: &[String]) -> Option<Result<(), String>> {
    let command = command_args(args)?;
    crate::cli_ask::attach_parent_console();
    let os_args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let env = std::env::var_os(ENV_VAR);
    let orbit = match Version::parse(env!("CARGO_PKG_VERSION")) {
        Ok(version) => version,
        Err(err) => return Some(Err(err.to_string())),
    };
    let interactive = io::stdin().is_terminal() && io::stdout().is_terminal();
    let mut context = Context {
        config_dir: orbit_core::resolve_config_dir(),
        orbit,
        safe_mode: safe_mode(&os_args, env.as_deref().map(OsStr::new), true),
        interactive,
        input: &mut io::stdin().lock(),
        out: &mut io::stdout().lock(),
    };
    Some(run(&command, &mut context))
}

/// The words after `plugin`, without the Safe Mode flag.
fn command_args(args: &[String]) -> Option<Vec<&str>> {
    let mut words = args
        .iter()
        .skip(1)
        .map(String::as_str)
        .skip_while(|a| *a == FLAG);
    (words.next()? == "plugin").then(|| words.filter(|a| *a != FLAG).collect())
}

fn run(command: &[&str], context: &mut Context) -> Result<(), String> {
    match command {
        [] | ["-h" | "--help" | "help"] => say(context.out, USAGE),
        ["new", id] => new(context, id, None),
        ["new", id, folder] => new(context, id, Some(folder)),
        ["list"] => list(context),
        ["validate", path] => {
            let plugin = inspect(&absolute(path)?, &context.orbit).map_err(|e| clean(&e))?;
            describe(context.out, &plugin)?;
            say(context.out, "The plugin is valid.")
        }
        ["install", folder] => install(context, folder),
        ["disable", id] => {
            store::disable(&context.config_dir, id).map_err(|e| clean(&e))?;
            say(context.out, &format!("Disabled {id}."))
        }
        ["remove", id] => remove(context, id, false),
        ["remove", id, DELETE_DATA] | ["remove", DELETE_DATA, id] => remove(context, id, true),
        _ => Err(format!("invalid command\n{USAGE}")),
    }
}

fn new(context: &mut Context, id: &str, folder: Option<&str>) -> Result<(), String> {
    let folder = match folder {
        Some(folder) => folder,
        None => scaffold::default_folder(id).map_err(|e| clean(&e))?,
    };
    let target = absolute(folder)?;
    scaffold::create(&target, id, &context.orbit).map_err(|e| clean(&e))?;
    let line = format!(
        "Created {id} in {}.\nNext: orbit plugin validate {}",
        clean(&target.display().to_string()),
        clean(folder)
    );
    say(context.out, &line)
}

fn remove(context: &mut Context, id: &str, delete_data: bool) -> Result<(), String> {
    let removed = store::remove(&context.config_dir, id).map_err(|e| clean(&e));
    if !storage::has_data(&context.config_dir, id) {
        removed?;
        return say(context.out, &format!("Removed {id}."));
    }
    let installed = context.config_dir.join("plugins").join(id);
    if !delete_data {
        removed?;
        let path = storage::data_dir(&context.config_dir, id);
        let line = format!(
            "Removed {id}.\nIts data was kept in {}. A plugin installed later with the same id \
             can read it. To delete it: orbit plugin remove {id} {DELETE_DATA}",
            clean(&path.display().to_string())
        );
        return say(context.out, &line);
    }
    // The data stays while the plugin could not be removed.
    if installed.symlink_metadata().is_ok() {
        return removed;
    }
    storage::delete_data(&context.config_dir, id).map_err(|e| clean(&e.to_string()))?;
    say(context.out, &format!("Deleted the data of {id}."))?;
    match removed {
        Ok(()) => say(context.out, &format!("Removed {id}.")),
        // Only the data was left.
        Err(e) if e == format!("{id} is not installed") => Ok(()),
        Err(e) => Err(e),
    }
}

fn list(context: &mut Context) -> Result<(), String> {
    if context.safe_mode.is_some() {
        return say(context.out, "Safe Mode is on: plugins are not loaded.");
    }
    let grants = store::load_grants(&context.config_dir).map_err(|e| clean(&e))?;
    let report = scan(&context.config_dir, &context.orbit, None);
    if report.plugins.is_empty() && report.rejected.is_empty() {
        return say(context.out, "No plugins are installed.");
    }
    for plugin in &report.plugins {
        let status = match grants.status(plugin) {
            GrantStatus::Approved => "approved",
            GrantStatus::NotApproved => "disabled (not approved)",
            GrantStatus::ContentChanged => "disabled (files changed)",
            GrantStatus::NewCapabilities(_) => "disabled (new permissions)",
        };
        let manifest = &plugin.manifest;
        let line = format!(
            "{} {} - {} - {status}",
            manifest.id,
            manifest.version,
            clean(&manifest.name)
        );
        say(context.out, &line)?;
    }
    for rejected in &report.rejected {
        let line = format!(
            "rejected: {} - {}",
            clean(&rejected.path.display().to_string()),
            clean(&rejected.reason)
        );
        say(context.out, &line)?;
    }
    Ok(())
}

fn install(context: &mut Context, folder: &str) -> Result<(), String> {
    if context.safe_mode.is_some() {
        return Err("Safe Mode is on: plugins cannot be installed".into());
    }
    if !context.interactive {
        return Err("installing needs an interactive terminal to approve the permissions".into());
    }
    store::load_grants(&context.config_dir).map_err(|e| clean(&e))?;
    let source = absolute(folder)?;
    let plugin = inspect(&source, &context.orbit).map_err(|e| clean(&e))?;
    describe(context.out, &plugin)?;
    let manifest = &plugin.manifest;
    if manifest.capabilities.contains(&Capability::Storage)
        && storage::has_data(&context.config_dir, &manifest.id)
    {
        say(
            context.out,
            "Data stored earlier under this id will be readable by this plugin.",
        )?;
    }
    if cfg!(windows) {
        say(
            context.out,
            "If the shell prompt came back, cancel and run this with `start /wait` from cmd.",
        )?;
    }
    write!(
        context.out,
        "Type \"yes\" to install and approve this plugin: "
    )
    .and_then(|()| context.out.flush())
    .map_err(|e| e.to_string())?;
    let mut answer = String::new();
    context
        .input
        .read_line(&mut answer)
        .map_err(|e| e.to_string())?;
    if answer.trim() != "yes" {
        return Err("not approved; nothing was installed".into());
    }
    let target = store::install(&context.config_dir, &source, &plugin, &context.orbit)
        .map_err(|e| clean(&e))?;
    let line = format!("Installed in {}.", clean(&target.display().to_string()));
    say(context.out, &line)
}

/// Shows what the plugin is and everything it asks for.
fn describe(out: &mut dyn Write, plugin: &Plugin) -> Result<(), String> {
    let manifest = &plugin.manifest;
    say(
        out,
        &format!(
            "{} ({} {})\nContent SHA-256: {}",
            clean(&manifest.name),
            manifest.id,
            manifest.version,
            plugin.sha256
        ),
    )?;
    if let Some(process) = &manifest.process {
        let runtime = format!("{:?}", process.runtime).to_lowercase();
        say(
            out,
            &format!("Process: {runtime} {}", clean(&process.entry)),
        )?;
        if process.runtime.is_unsandboxed() {
            say(
                out,
                "WARNING: Full access to your computer. This process runs as you, unsandboxed.",
            )?;
        }
    }
    if manifest.capabilities.is_empty() {
        say(out, "Requested permissions: none")?;
    } else {
        say(out, "Requested permissions:")?;
        for capability in &manifest.capabilities {
            say(out, &format!("  - {}", capability.name()))?;
        }
    }
    for rule in &manifest.net.allow {
        say(out, &format!("Network access: {rule}"))?;
    }
    for hook in &manifest.hooks {
        say(out, &format!("Hook: {:?}", hook.point))?;
    }
    Ok(())
}

/// Removes characters that could forge terminal or UI output from text a plugin controls.
pub(crate) fn clean(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            c if c.is_control() => '?',
            '\u{00ad}'
            | '\u{034f}'
            | '\u{061c}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}'
            | '\u{feff}'
            | '\u{e0000}'..='\u{e007f}' => '?',
            c => c,
        })
        .collect()
}

fn absolute(path: &str) -> Result<PathBuf, String> {
    std::path::absolute(Path::new(path)).map_err(|e| format!("{}: {e}", clean(path)))
}

fn say(out: &mut dyn Write, text: &str) -> Result<(), String> {
    match writeln!(out, "{text}") {
        Err(err) if err.kind() != io::ErrorKind::BrokenPipe => Err(err.to_string()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "dev.example.a";

    fn plugin_folder() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let json = format!(
            r#"{{"schemaVersion":1,"id":"{ID}","name":"A\u202e","version":"1.0.0",
                "engines":{{"orbit":"*","pluginApi":"1"}},"capabilities":["storage"]}}"#
        );
        std::fs::write(dir.path().join("plugin.json"), json).unwrap();
        dir
    }

    fn call(
        config: &Path,
        command: &[&str],
        answer: &str,
        interactive: bool,
        safe_mode: Option<SafeModeReason>,
    ) -> (Result<(), String>, String) {
        let mut out = Vec::new();
        let result = run(
            command,
            &mut Context {
                config_dir: config.to_path_buf(),
                orbit: Version::new(0, 116, 0),
                safe_mode,
                interactive,
                input: &mut answer.as_bytes(),
                out: &mut out,
            },
        );
        (result, String::from_utf8(out).unwrap())
    }

    #[test]
    fn only_the_plugin_command_is_taken() {
        let args = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        let flagged = args(&["orbit", "--no-plugins", "plugin", "list"]);
        assert_eq!(command_args(&flagged), Some(vec!["list"]));
        let after = args(&["orbit", "plugin", "list", "--no-plugins"]);
        assert_eq!(command_args(&after), Some(vec!["list"]));
        for other in [&["orbit"][..], &["orbit", "ask", "plugin"]] {
            assert_eq!(command_args(&args(other)), None);
        }
    }

    #[test]
    fn a_new_plugin_is_valid_even_in_safe_mode() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("hello");
        let target = target.to_str().unwrap();
        let safe = Some(SafeModeReason::Flag);
        let (result, out) = call(dir.path(), &["new", ID, target], "", false, safe);
        assert_eq!(result, Ok(()), "{out}");
        let (result, out) = call(dir.path(), &["validate", target], "", false, None);
        assert_eq!(result, Ok(()), "{out}");
        assert!(out.contains("Process: deno main.ts"), "{out}");

        for id in [ID, "Not an id", "../x"] {
            let (result, _) = call(dir.path(), &["new", id, target], "", false, None);
            assert!(result.is_err(), "{id}");
        }
        assert!(call(dir.path(), &["new", "../x"], "", false, None)
            .0
            .is_err());
    }

    #[test]
    fn installing_needs_a_typed_approval_at_a_terminal() {
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        let source = plugin_folder();
        let command = ["install", source.path().to_str().unwrap()];

        let safe = Some(SafeModeReason::Flag);
        for (answer, interactive, mode) in [
            ("", true, None),
            ("\n", true, None),
            ("y\n", true, None),
            ("no\n", true, None),
            ("yes\n", false, None),
            ("yes\n", true, safe),
        ] {
            let (result, _) = call(config, &command, answer, interactive, mode);
            assert!(result.is_err(), "{answer:?} {interactive} {mode:?}");
            assert!(!config.join("plugins").exists());
        }

        let (result, out) = call(config, &command, "yes\n", true, None);
        assert_eq!(result, Ok(()));
        assert!(out.contains("  - storage"), "{out}");
        assert!(!out.contains('\u{202e}'), "{out}");

        let (_, listed) = call(config, &["list"], "", false, None);
        assert!(listed.contains("- approved"), "{listed}");
        let (_, off) = call(config, &["list"], "", false, safe);
        assert!(!off.contains(ID), "{off}");

        assert_eq!(call(config, &["disable", ID], "", false, safe).0, Ok(()));
        let (_, listed) = call(config, &["list"], "", false, None);
        assert!(listed.contains("disabled"), "{listed}");
        assert_eq!(call(config, &["remove", ID], "", false, safe).0, Ok(()));
        let (_, listed) = call(config, &["list"], "", false, None);
        assert!(listed.contains("No plugins"), "{listed}");
    }

    #[test]
    fn stored_data_is_deleted_only_when_asked() {
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        let source = plugin_folder();
        let install = ["install", source.path().to_str().unwrap()];
        let data = storage::data_dir(config, ID);
        std::fs::create_dir_all(&data).unwrap();

        let (_, out) = call(config, &install, "yes\n", true, None);
        assert!(out.contains("stored earlier"), "{out}");
        let (result, out) = call(config, &["remove", ID], "", false, None);
        assert_eq!(result, Ok(()));
        assert!(out.contains("data was kept") && data.is_dir(), "{out}");

        // Also works once only the data is left.
        let delete = ["remove", ID, DELETE_DATA];
        assert_eq!(call(config, &delete, "", false, None).0, Ok(()));
        assert!(!data.exists());
        assert!(call(config, &delete, "", false, None).0.is_err());

        std::fs::create_dir_all(&data).unwrap();
        assert_eq!(call(config, &install, "yes\n", true, None).0, Ok(()));
        assert_eq!(call(config, &delete, "", false, None).0, Ok(()));
        assert!(!data.exists() && !config.join("plugins").join(ID).exists());
    }

    #[test]
    fn clean_replaces_control_bidi_and_invisible_characters() {
        let dirty = "A\x1b[31m\n\t\u{061c}\u{202e}\u{2066}\u{200b}\u{feff}\u{00ad}B";
        let sanitized = clean(dirty);
        assert_eq!(sanitized, "A?[31m????????B");
    }
}

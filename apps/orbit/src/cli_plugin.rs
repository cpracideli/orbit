//! `orbit plugin` subcommand: creates, lists, validates, installs, updates, disables and removes
//! plugins without opening a window and without running any plugin code.
//!
//! Installing and updating always ask the person at the terminal; there is no flag that approves for them.
//! Safe Mode (`--no-plugins` or `ORBIT_NO_PLUGINS=1`) stops `list` from reading the installed
//! plugins and refuses `install` and `update`. `new` and `validate` only touch the folder they are given, and `disable`
//! and `remove` keep working so that a bad plugin can always be turned off. `remove` keeps the
//! data a plugin stored unless `--delete-data` is given.

use std::ffi::{OsStr, OsString};
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use orbit_plugins::archive::{self, Unpacked};
use orbit_plugins::gallery::{self, Entry};
use orbit_plugins::github::{self, Http, Response, Source};
use orbit_plugins::safe_mode::{ENV_VAR, FLAG};
use orbit_plugins::{
    inspect, safe_mode, scaffold, scan, storage, store, update, Capability, GrantStatus, Plugin,
    SafeModeReason,
};
use semver::Version;

const USAGE: &str = "Usage: orbit plugin [--no-plugins] <command>\n\
     \n  new <id> [folder]\
     \n                    create a new Deno plugin, by default in ./<last part of the id>\
     \n  list              show the installed plugins and whether they are approved\
     \n  validate <path>   check a plugin folder without installing it\
     \n  install <source> [--sha256 <hash>]\
     \n                    install after you approve the permissions. The source is a folder,\
     \n                    a zip file, github:<owner>/<repo>@<release tag or commit>\
     \n                    or gallery:<id>;\
     \n                    the hash is the one expected of the zip file\
     \n  gallery [list]    show the plugins of the gallery\
     \n  gallery search <words>\
     \n                    show the gallery plugins that match every word\
     \n  update [<id>] [--check]\
     \n                    look for newer GitHub releases of one plugin or all of them, and\
     \n                    install each after you approve it; --check only shows the versions\
     \n  disable <id>      withdraw the approval of a plugin and keep its files\
     \n  remove <id>       delete a plugin and its approval, keeping its stored data\
     \n  remove <id> --delete-data\
     \n                    also delete everything the plugin stored";

const DELETE_DATA: &str = "--delete-data";
const SHA256: &str = "--sha256";
const CHECK: &str = "--check";
/// The gallery index is small, so it gets much less time than a download.
const INDEX_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);

struct Context<'a> {
    config_dir: PathBuf,
    orbit: Version,
    safe_mode: Option<SafeModeReason>,
    /// Whether a person can be asked: input and output are both a terminal.
    interactive: bool,
    input: &'a mut dyn BufRead,
    out: &'a mut dyn Write,
    http: &'a dyn Http,
}

/// Asks GitHub without credentials. Redirects are left to [`Source::download`], which checks them.
struct GitHubClient;

impl Http for GitHubClient {
    fn get(&self, url: &str) -> Result<Response, String> {
        let response = reqwest::blocking::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(if url == gallery::INDEX_URL {
                INDEX_TIMEOUT
            } else {
                DOWNLOAD_TIMEOUT
            })
            .connect_timeout(Duration::from_secs(15))
            .user_agent(concat!("orbit/", env!("CARGO_PKG_VERSION")))
            .build()
            .and_then(|client| client.get(url).send())
            .map_err(|e| format!("could not reach GitHub: {}", e.without_url()))?;
        let location = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        Ok(Response {
            status: response.status().as_u16(),
            location,
            body: Box::new(response),
        })
    }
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
        http: &GitHubClient,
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
        // Before anything else, so it is not read as a plugin that the gallery lacks.
        ["install", gallery::PREFIX]
        | ["install", gallery::PREFIX, SHA256, _]
        | ["install", SHA256, _, gallery::PREFIX] => Err(format!(
            "missing plugin id. Usage: orbit plugin install {}<id>\n\
             List the ids with: orbit plugin gallery",
            gallery::PREFIX
        )),
        ["install", SHA256, hash, source] | ["install", source, SHA256, hash] => {
            install(context, source, Some(hash))
        }
        ["install", source] if *source != SHA256 => install(context, source, None),
        ["gallery"] | ["gallery", "list"] => show_gallery(context, &[]),
        ["gallery", "search", words @ ..] if !words.is_empty() => show_gallery(context, words),
        ["update"] => update_plugins(context, None, false),
        ["update", CHECK] => update_plugins(context, None, true),
        ["update", CHECK, id] | ["update", id, CHECK] => update_plugins(context, Some(id), true),
        ["update", id] => update_plugins(context, Some(id), false),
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

fn show_gallery(context: &mut Context, words: &[&str]) -> Result<(), String> {
    if context.safe_mode.is_some() {
        return Err("Safe Mode is on: the gallery is not read".into());
    }
    let entries = gallery::fetch(context.http, context.safe_mode).map_err(|e| clean(&e))?;
    if entries.is_empty() {
        return say(context.out, "The gallery has no plugins yet.");
    }
    let mut found = entries.iter().filter(|e| e.matches(words)).peekable();
    if found.peek().is_none() {
        return say(context.out, "No plugin of the gallery matches.");
    }
    for entry in found {
        let names: Vec<_> = entry.capabilities.iter().map(|c| c.name()).collect();
        let permissions = match names.is_empty() {
            true => "none".to_string(),
            false => names.join(", "),
        };
        let line = format!(
            "{} {} - {}\n  {}\n  From: {}\n  Permissions: {permissions}",
            entry.id,
            entry.version,
            clean(&entry.name),
            clean(&entry.description),
            clean(&entry.source.to_string()),
        );
        say(context.out, &line)?;
    }
    say(
        context.out,
        &format!("Install with: orbit plugin install {}<id>", gallery::PREFIX),
    )
}

fn gallery_entry(context: &mut Context, id: &str) -> Result<Entry, String> {
    gallery::fetch(context.http, context.safe_mode)?
        .into_iter()
        .find(|e| e.id == id)
        .ok_or_else(|| format!("{id} is not in the gallery"))
}

/// Reads or downloads a zip file, checks its hash and unpacks it.
fn unpack(
    context: &mut Context,
    source: &str,
    hash: Option<&str>,
    hash_from: &str,
) -> Result<Unpacked, String> {
    // A typo is reported before anything is downloaded.
    let hash = hash.map(archive::parse_sha256).transpose()?;
    let (bytes, published, origin) = if source.starts_with(github::PREFIX) {
        let source = Source::parse(source)?;
        say(context.out, "Downloading from GitHub...")?;
        let download = source.download(context.http, context.safe_mode)?;
        (download.bytes, download.published_sha256, download.origin)
    } else {
        let bytes = archive::read_file(&absolute(source)?, context.safe_mode)?;
        (bytes, None, source.to_string())
    };
    // Both are checked: the hash the person expects never replaces the published one.
    if let (Some(hash), Some(published)) = (&hash, &published) {
        if hash != published {
            return Err(format!(
                "the SHA-256 does not match: expected {hash}, GitHub published {published}"
            ));
        }
    }
    let expected = hash.as_ref().or(published.as_ref());
    let unpacked = archive::unpack(
        &context.config_dir,
        &bytes,
        expected.map(String::as_str),
        context.safe_mode,
    )?;
    let checked = match (&hash, &published) {
        (Some(_), _) => hash_from,
        (None, Some(_)) => "matches the one published by GitHub",
        (None, None) => "not verified: compare it with the one the author published",
    };
    let line = format!(
        "From: {}\nArchive SHA-256: {} ({checked})",
        clean(&origin),
        unpacked.sha256()
    );
    say(context.out, &line)?;
    Ok(unpacked)
}

/// Says what changes when another version of the plugin is already installed.
fn describe_update(context: &mut Context, plugin: &Plugin) -> Result<(), String> {
    let grants = store::load_grants(&context.config_dir).map_err(|e| clean(&e))?;
    let report = scan(&context.config_dir, &context.orbit, context.safe_mode);
    let installed = report.plugins.iter().find(|p| {
        p.manifest.id == plugin.manifest.id
            && p.manifest.version != plugin.manifest.version
            && grants.status(p) == GrantStatus::Approved
    });
    let Some(installed) = installed else {
        return Ok(());
    };
    let line = format!(
        "This replaces the approved version {}, which will be disabled.",
        installed.manifest.version
    );
    say(context.out, &line)?;
    describe_additions(context.out, installed, plugin)?;
    Ok(())
}

/// Lists what `new` may do and `old` could not. Returns whether there is anything.
fn describe_additions(out: &mut dyn Write, old: &Plugin, new: &Plugin) -> Result<bool, String> {
    let (old, new) = (&old.manifest, &new.manifest);
    let mut lines = Vec::new();
    for capability in new.capabilities.difference(&old.capabilities) {
        lines.push(format!("  New permission: {}", capability.name()));
    }
    // The same permission can reach further than before.
    for rule in new.net.allow.iter().filter(|r| !old.net.allow.contains(r)) {
        lines.push(format!("  New network access: {rule}"));
    }
    for hook in &new.hooks {
        if !old.hooks.iter().any(|h| h.point == hook.point) {
            lines.push(format!("  New hook: {:?}", hook.point));
        }
    }
    for line in &lines {
        say(out, line)?;
    }
    Ok(!lines.is_empty())
}

/// Updates one plugin or all of them. A plugin that fails does not stop the others.
fn update_plugins(context: &mut Context, id: Option<&str>, check: bool) -> Result<(), String> {
    if context.safe_mode.is_some() {
        return Err("Safe Mode is on: plugins cannot be updated".into());
    }
    if !check && !context.interactive {
        return Err(format!(
            "updating needs an interactive terminal to approve the new version; {CHECK} does not"
        ));
    }
    let (mut plugins, mut rejected) =
        update::installed(&context.config_dir, &context.orbit, context.safe_mode)
            .map_err(|e| clean(&e))?;
    if let Some(id) = id {
        plugins.retain(|p| p.plugin.manifest.id == id);
        let folder = context.config_dir.join("plugins").join(id);
        rejected.retain(|r| plugins.is_empty() && r.path.starts_with(&folder));
        if plugins.is_empty() && rejected.is_empty() {
            return Err(format!("{} is not installed", clean(id)));
        }
    } else if plugins.is_empty() && rejected.is_empty() {
        return say(context.out, "No plugins are installed.");
    }
    let mut failed = rejected.len();
    for rejected in &rejected {
        let line = format!(
            "rejected: {} - {}",
            clean(&rejected.path.display().to_string()),
            clean(&rejected.reason)
        );
        say(context.out, &line)?;
    }
    for installed in &plugins {
        if let Err(error) = update_plugin(context, installed, check) {
            failed += 1;
            let manifest = &installed.plugin.manifest;
            let line = format!("{} {} - {}", manifest.id, manifest.version, clean(&error));
            say(context.out, &line)?;
        }
    }
    match failed {
        0 => Ok(()),
        _ if check => Err(format!("{failed} plugin(s) could not be checked")),
        _ => Err(format!("{failed} plugin(s) not updated")),
    }
}

fn update_plugin(
    context: &mut Context,
    installed: &update::Installed,
    check: bool,
) -> Result<(), String> {
    let manifest = &installed.plugin.manifest;
    let name = format!("{} {}", manifest.id, manifest.version);
    let source = match &installed.source {
        Ok(source) => source,
        Err(reason) => {
            let line = format!("{name} - not updatable: {}", clean(reason));
            return say(context.out, &line);
        }
    };
    let version = Version::parse(&manifest.version).map_err(|e| e.to_string())?;
    let Some(newer) = source.newer(&version, context.http, context.safe_mode)? else {
        return say(context.out, &format!("{name} - no newer release"));
    };
    let line = format!("{name} - {} is available ({})", newer.version, newer.source);
    say(context.out, &line)?;
    if check {
        return Ok(());
    }

    say(context.out, "Downloading from GitHub...")?;
    let update = update::prepare(
        &context.config_dir,
        installed,
        &newer,
        context.http,
        &context.orbit,
        context.safe_mode,
    )?;
    let checked = if update.verified {
        "matches the one published by GitHub"
    } else {
        "not verified: compare it with the one the author published"
    };
    let line = format!(
        "From: {}\nArchive SHA-256: {} ({checked})",
        clean(&update.origin),
        update.archive_sha256()
    );
    say(context.out, &line)?;
    describe(context.out, &update.plugin)?;
    let more = describe_additions(context.out, &installed.plugin, &update.plugin)?;
    say_windows_hint(context.out)?;
    let question = match (installed.enabled, more) {
        (true, true) => "update and grant the new access listed above",
        (true, false) => "update; it asks for no new access",
        (false, _) => "update; the plugin is disabled and stays disabled",
    };
    if !confirm(context, question)? {
        return Err("not approved; the installed version was kept".into());
    }
    update::apply(
        &context.config_dir,
        installed,
        &update,
        &context.orbit,
        context.safe_mode,
    )?;
    let line = format!("Updated {} to {}.", manifest.id, newer.version);
    say(context.out, &line)
}

fn say_windows_hint(out: &mut dyn Write) -> Result<(), String> {
    if cfg!(windows) {
        say(
            out,
            "If the shell prompt came back, cancel and run this with `start /wait` from cmd.",
        )?;
    }
    Ok(())
}

/// Asks for a typed "yes". Anything else, or the end of the input, is a no.
fn confirm(context: &mut Context, action: &str) -> Result<bool, String> {
    write!(context.out, "Type \"yes\" to {action}: ")
        .and_then(|()| context.out.flush())
        .map_err(|e| e.to_string())?;
    let mut answer = String::new();
    context
        .input
        .read_line(&mut answer)
        .map_err(|e| e.to_string())?;
    Ok(answer.trim() == "yes")
}

fn install(context: &mut Context, source: &str, hash: Option<&str>) -> Result<(), String> {
    if context.safe_mode.is_some() {
        return Err("Safe Mode is on: plugins cannot be installed".into());
    }
    if !context.interactive {
        return Err("installing needs an interactive terminal to approve the permissions".into());
    }
    store::load_grants(&context.config_dir).map_err(|e| clean(&e))?;
    // A gallery id only chooses the source and the hash. Everything below is the same.
    let entry = match source.strip_prefix(gallery::PREFIX) {
        Some(_) if hash.is_some() => {
            return Err(format!(
                "{SHA256} is not used with the gallery, which has its own"
            ))
        }
        Some(id) => Some(gallery_entry(context, id).map_err(|e| clean(&e))?),
        None => None,
    };
    let pinned = entry.as_ref().map(|e| e.source.to_string());
    let source = pinned.as_deref().unwrap_or(source);
    let hash = entry.as_ref().map(|e| e.sha256.as_str()).or(hash);
    let hash_from = match entry {
        Some(_) => "matches the gallery",
        None => "matches the one you gave",
    };
    let folder = absolute(source)?;
    // Kept until the end: dropping it deletes the unpacked files.
    let mut unpacked = None;
    let origin = if source.starts_with(github::PREFIX) {
        Some(Source::parse(source).map_err(|e| clean(&e))?)
    } else {
        None
    };
    let source = if source.starts_with(github::PREFIX) || folder.is_file() {
        let archive = unpack(context, source, hash, hash_from).map_err(|e| clean(&e))?;
        unpacked.insert(archive).dir().to_path_buf()
    } else if hash.is_some() {
        return Err(format!("{SHA256} is only for zip files and GitHub"));
    } else {
        folder
    };
    let plugin = inspect(&source, &context.orbit).map_err(|e| clean(&e))?;
    if let Some(entry) = &entry {
        entry.check(&plugin.manifest).map_err(|e| clean(&e))?;
    }
    describe(context.out, &plugin)?;
    describe_update(context, &plugin)?;
    let manifest = &plugin.manifest;
    if manifest.capabilities.contains(&Capability::Storage)
        && storage::has_data(&context.config_dir, &manifest.id)
    {
        say(
            context.out,
            "Data stored earlier under this id will be readable by this plugin.",
        )?;
    }
    say_windows_hint(context.out)?;
    if !confirm(context, "install and approve this plugin")? {
        return Err("not approved; nothing was installed".into());
    }
    let (config_dir, orbit) = (&context.config_dir, &context.orbit);
    let target = match &origin {
        Some(origin) => store::install_from_github(config_dir, &source, &plugin, origin, orbit),
        None => store::install(config_dir, &source, &plugin, orbit),
    }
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

    /// Answers with the release of `github:o/r@v1`, then with its zip file.
    struct FakeGitHub {
        zip: Vec<u8>,
        digest: String,
    }

    impl Http for FakeGitHub {
        fn get(&self, url: &str) -> Result<Response, String> {
            let body = if url.starts_with("https://api.github.com/") {
                let digest = &self.digest;
                format!(
                    r#"{{"tag_name":"v1","assets":[{{"name":"p.zip","digest":"sha256:{digest}"}}]}}"#
                )
                .into_bytes()
            } else {
                self.zip.clone()
            };
            Ok(Response {
                status: 200,
                location: None,
                body: Box::new(io::Cursor::new(body)),
            })
        }
    }

    /// Fails the test when anything is requested.
    struct NoNetwork;

    impl Http for NoNetwork {
        fn get(&self, url: &str) -> Result<Response, String> {
            panic!("unexpected request to {url}")
        }
    }

    /// A zip file with only an uncompressed `plugin.json`.
    fn plugin_zip(version: &str, capabilities: &str) -> Vec<u8> {
        plugin_zip_of(ID, version, capabilities)
    }

    fn plugin_zip_of(id: &str, version: &str, capabilities: &str) -> Vec<u8> {
        let json = format!(
            r#"{{"schemaVersion":1,"id":"{id}","name":"A","version":"{version}",
                "engines":{{"orbit":"*","pluginApi":"1"}},"capabilities":{capabilities}}}"#
        );
        let mut crc = flate2::Crc::new();
        crc.update(json.as_bytes());
        let size = (json.len() as u32).to_le_bytes();
        let mut common = vec![0; 8];
        common.extend(crc.sum().to_le_bytes());
        common.extend(size);
        common.extend(size);
        common.extend(11u16.to_le_bytes());
        common.extend([0; 2]);

        let mut zip = b"PK\x03\x04\x14\0".to_vec();
        zip.extend(&common);
        zip.extend(b"plugin.json");
        zip.extend(json.as_bytes());
        let start = zip.len() as u32;
        zip.extend(b"PK\x01\x02\x14\x03\x14\0");
        zip.extend(&common);
        zip.extend([0; 14]);
        zip.extend(b"plugin.json");
        let length = zip.len() as u32 - start;
        zip.extend(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
        zip.extend(length.to_le_bytes());
        zip.extend(start.to_le_bytes());
        zip.extend([0; 2]);
        zip
    }

    fn call(
        config: &Path,
        command: &[&str],
        answer: &str,
        interactive: bool,
        safe_mode: Option<SafeModeReason>,
    ) -> (Result<(), String>, String) {
        call_with(&NoNetwork, config, command, answer, interactive, safe_mode)
    }

    fn call_with(
        http: &dyn Http,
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
                http,
            },
        );
        (result, String::from_utf8(out).unwrap())
    }

    /// Serves a gallery with one entry, and its release like [`FakeGitHub`].
    struct FakeGallery {
        github: FakeGitHub,
        index: String,
    }

    impl Http for FakeGallery {
        fn get(&self, url: &str) -> Result<Response, String> {
            if url != gallery::INDEX_URL {
                return self.github.get(url);
            }
            Ok(Response {
                status: 200,
                location: None,
                body: Box::new(io::Cursor::new(self.index.clone())),
            })
        }
    }

    fn fake_gallery(version: &str, capabilities: &str, sha256: Option<&str>) -> FakeGallery {
        let zip = plugin_zip("1.0.0", r#"["storage"]"#);
        let scratch = tempfile::tempdir().unwrap();
        let digest = archive::unpack(scratch.path(), &zip, None, None)
            .unwrap()
            .sha256()
            .to_string();
        let index = format!(
            r#"{{"schemaVersion":1,"plugins":[{{"id":"{ID}","name":"A","description":"Test","source":"github:o/r@v1","version":"{version}","sha256":"{}","capabilities":{capabilities}}}]}}"#,
            sha256.unwrap_or(&digest)
        );
        FakeGallery {
            github: FakeGitHub { zip, digest },
            index,
        }
    }

    #[test]
    fn the_gallery_is_listed_and_searched() {
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        let http = fake_gallery("1.0.0", r#"["storage"]"#, None);
        for command in [&["gallery"][..], &["gallery", "search", "test"]] {
            let (result, out) = call_with(&http, config, command, "", false, None);
            assert_eq!(result, Ok(()));
            assert!(out.contains("Permissions: storage"), "{out}");
        }
        let (_, out) = call_with(&http, config, &["gallery", "search", "zz"], "", false, None);
        assert!(out.contains("matches"), "{out}");
        let safe = Some(SafeModeReason::Flag);
        assert!(call(config, &["gallery"], "", false, safe).0.is_err());
    }

    #[test]
    fn installing_from_the_gallery_keeps_every_check_and_the_approval() {
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        let spec = format!("gallery:{ID}");
        let command = ["install", spec.as_str()];
        let good = || fake_gallery("1.0.0", r#"["storage"]"#, None);
        let wrong = "0".repeat(64);
        for (http, answer, interactive) in [
            (good(), "no\n", true),
            (good(), "yes\n", false),
            (fake_gallery("2.0.0", r#"["storage"]"#, None), "yes\n", true),
            (fake_gallery("1.0.0", "[]", None), "yes\n", true),
            (
                fake_gallery("1.0.0", r#"["storage"]"#, Some(&wrong)),
                "yes\n",
                true,
            ),
        ] {
            let (result, _) = call_with(&http, config, &command, answer, interactive, None);
            assert!(result.is_err(), "{answer:?} {interactive} {}", http.index);
            assert!(!config.join("plugins").exists());
        }
        let hashed = ["install", spec.as_str(), "--sha256", wrong.as_str()];
        assert!(call(config, &hashed, "yes\n", true, None).0.is_err());
        let safe = Some(SafeModeReason::Flag);
        assert!(call(config, &command, "yes\n", true, safe).0.is_err());

        let (result, out) = call_with(&good(), config, &command, "yes\n", true, None);
        assert_eq!(result, Ok(()), "{out}");
        assert!(out.contains("matches the gallery"), "{out}");
        let (_, listed) = call(config, &["list"], "", false, None);
        assert!(listed.contains("- approved"), "{listed}");
    }

    #[test]
    fn an_empty_gallery_id_is_a_usage_error() {
        let config = tempfile::tempdir().unwrap();
        let hash = "0".repeat(64);
        for command in [
            &["install", "gallery:"][..],
            &["install", "gallery:", "--sha256", &hash],
            &["install", "--sha256", &hash, "gallery:"],
        ] {
            // Nothing is requested, with or without a terminal.
            for interactive in [true, false] {
                let (result, _) = call(config.path(), command, "", interactive, None);
                let error = result.unwrap_err();
                assert!(error.starts_with("missing plugin id. Usage:"), "{error}");
            }
        }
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
    fn a_zip_file_is_installed_only_after_review() {
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        let files = tempfile::tempdir().unwrap();
        let file = |name: &str, bytes: Vec<u8>| {
            let path = files.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path.to_str().unwrap().to_string()
        };
        let first = file("1.zip", plugin_zip("1.0.0", "[]"));
        let second = file("2.zip", plugin_zip("2.0.0", r#"["storage"]"#));
        let staging = config.join("plugin-staging");

        let safe = Some(SafeModeReason::Environment);
        for (answer, interactive, mode) in [
            ("no\n", true, None),
            ("yes\n", false, None),
            ("yes\n", true, safe),
        ] {
            let (result, _) = call(config, &["install", &first], answer, interactive, mode);
            assert!(result.is_err(), "{answer:?} {interactive} {mode:?}");
            assert!(!config.join("plugins").exists() && !staging.exists());
        }
        let wrong = "0".repeat(64);
        for hash in [wrong.as_str(), "abc"] {
            let command = ["install", &first, SHA256, hash];
            assert!(call(config, &command, "yes\n", true, None).0.is_err());
        }
        let folder = plugin_folder();
        let command = ["install", folder.path().to_str().unwrap(), SHA256, &wrong];
        assert!(call(config, &command, "yes\n", true, None).0.is_err());
        assert!(!config.join("plugins").exists());

        let (result, out) = call(config, &["install", &first], "yes\n", true, None);
        assert_eq!(result, Ok(()), "{out}");
        assert!(out.contains("not verified"), "{out}");

        // Refusing an update keeps the approved version.
        let update = ["install", second.as_str()];
        let (result, out) = call(config, &update, "no\n", true, None);
        assert!(result.is_err());
        assert!(out.contains("replaces the approved version 1.0.0"), "{out}");
        assert!(out.contains("New permission: storage"), "{out}");
        let (_, listed) = call(config, &["list"], "", false, None);
        assert!(listed.contains("1.0.0 - A - approved"), "{listed}");
        assert!(!listed.contains("2.0.0"), "{listed}");

        assert_eq!(call(config, &update, "yes\n", true, None).0, Ok(()));
        let (_, listed) = call(config, &["list"], "", false, None);
        assert!(listed.contains("1.0.0 - A - disabled"), "{listed}");
        assert!(listed.contains("2.0.0 - A - approved"), "{listed}");
        assert!(!staging.exists());
    }

    #[test]
    fn an_update_points_out_new_hosts_and_hooks() {
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        let install = |version: &str, hosts: &str, hooks: &str| {
            let folder = tempfile::tempdir().unwrap();
            let json = format!(
                r#"{{"schemaVersion":1,"id":"{ID}","name":"A","version":"{version}",
                    "engines":{{"orbit":"*","pluginApi":"1"}},
                    "process":{{"runtime":"deno","entry":"main.ts"}},
                    "capabilities":["net:allowlist","ai:pre_prompt","ai:post_response"],
                    "net":{{"allow":[{hosts}]}},"hooks":[{hooks}]}}"#
            );
            std::fs::write(folder.path().join("plugin.json"), json).unwrap();
            std::fs::write(folder.path().join("main.ts"), "").unwrap();
            let command = ["install", folder.path().to_str().unwrap()];
            let (result, out) = call(config, &command, "yes\n", true, None);
            assert_eq!(result, Ok(()), "{out}");
            out
        };
        let (host, hook) = (r#""a.example.com:443""#, r#"{"point":"response.observe"}"#);
        let out = install("1.0.0", host, hook);
        assert!(!out.contains("New "), "{out}");
        let hosts = format!(r#"{host},"b.example.com:443""#);
        let hooks = format!(r#"{hook},{{"point":"prompt.transform"}}"#);
        let out = install("2.0.0", &hosts, &hooks);
        assert!(!out.contains("New permission"), "{out}");
        assert!(
            out.contains("New network access: b.example.com:443"),
            "{out}"
        );
        assert!(!out.contains("New network access: a."), "{out}");
        assert!(out.contains("New hook: PromptTransform"), "{out}");
        assert!(!out.contains("New hook: ResponseObserve"), "{out}");
    }

    #[test]
    fn a_github_release_must_match_its_hashes() {
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        let zip = plugin_zip("1.0.0", "[]");
        let unpacked = archive::unpack(config, &zip, None, None).unwrap();
        let digest = unpacked.sha256().to_string();
        drop(unpacked);
        let wrong = "0".repeat(64);
        let install = ["install", "github:o/r@v1"];
        let good = FakeGitHub {
            zip: zip.clone(),
            digest,
        };
        let bad = FakeGitHub {
            zip,
            digest: wrong.clone(),
        };

        let (result, _) = call_with(&bad, config, &install, "yes\n", true, None);
        assert!(result.unwrap_err().contains("does not match"));
        let expecting = ["install", SHA256, &wrong, "github:o/r@v1"];
        let (result, _) = call_with(&good, config, &expecting, "yes\n", true, None);
        assert!(result.unwrap_err().contains("does not match"));
        // Nothing is requested in Safe Mode, without a terminal or for an unpinned source.
        let safe = Some(SafeModeReason::Flag);
        assert!(call(config, &install, "yes\n", true, safe).0.is_err());
        assert!(call(config, &install, "yes\n", false, None).0.is_err());
        let unpinned = ["install", "github:o/r"];
        assert!(call(config, &unpinned, "yes\n", true, None).0.is_err());
        assert!(!config.join("plugins").exists());

        let (result, out) = call_with(&good, config, &install, "yes\n", true, None);
        assert_eq!(result, Ok(()), "{out}");
        assert!(out.contains("o/r, release v1, p.zip"), "{out}");
        assert!(out.contains("published by GitHub"), "{out}");
    }

    /// Serves the releases of `o/r`: a tag, its zip file and whether its hash is wrong.
    struct Releases(Vec<(&'static str, Vec<u8>, bool)>);

    impl Http for Releases {
        fn get(&self, url: &str) -> Result<Response, String> {
            let json = |(tag, zip, wrong): &(&str, Vec<u8>, bool)| {
                let folder = tempfile::tempdir().unwrap();
                let hash = archive::unpack(folder.path(), zip, None, None).unwrap();
                let hash = if *wrong {
                    "0".repeat(64)
                } else {
                    hash.sha256().to_string()
                };
                format!(
                    r#"{{"tag_name":"{tag}","assets":[{{"name":"p.zip","digest":"sha256:{hash}"}}]}}"#
                )
            };
            let api = "https://api.github.com/repos/o/r/releases";
            let tagged = |tag: &str| self.0.iter().find(|r| r.0 == tag).unwrap();
            let body = if url.starts_with(&format!("{api}?")) {
                let all: Vec<_> = self.0.iter().map(json).collect();
                format!("[{}]", all.join(",")).into_bytes()
            } else if let Some(tag) = url.strip_prefix(&format!("{api}/tags/")) {
                json(tagged(tag)).into_bytes()
            } else {
                tagged(url.rsplit('/').nth(1).unwrap()).1.clone()
            };
            Ok(Response {
                status: 200,
                location: None,
                body: Box::new(io::Cursor::new(body)),
            })
        }
    }

    /// A configuration folder with 1.0.0 installed from GitHub and some stored data.
    fn installed_from_github() -> tempfile::TempDir {
        let config = tempfile::tempdir().unwrap();
        let http = Releases(vec![("v1.0.0", plugin_zip("1.0.0", "[]"), false)]);
        let install = ["install", "github:o/r@v1.0.0"];
        let (result, out) = call_with(&http, config.path(), &install, "yes\n", true, None);
        assert_eq!(result, Ok(()), "{out}");
        let data = storage::data_dir(config.path(), ID);
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("storage.json"), "{}").unwrap();
        config
    }

    /// Every file under `dir` with its content.
    fn snapshot(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
        let mut found = std::collections::BTreeMap::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                found.extend(snapshot(&path));
            } else {
                found.insert(path.clone(), std::fs::read(&path).unwrap());
            }
        }
        found
    }

    #[test]
    fn an_update_is_shown_reviewed_and_keeps_the_data() {
        let config = installed_from_github();
        let config = config.path();
        let http = Releases(vec![
            ("v1.0.0", plugin_zip("1.0.0", "[]"), false),
            ("v1.1.0", plugin_zip("1.1.0", r#"["storage"]"#), false),
        ]);
        let before = snapshot(config);
        for command in [
            &["update", CHECK][..],
            &["update", CHECK, ID],
            &["update", ID, CHECK],
        ] {
            let (result, out) = call_with(&http, config, command, "", false, None);
            assert_eq!(result, Ok(()), "{out}");
            assert!(out.contains("1.0.0 - 1.1.0 is available"), "{out}");
        }
        for answer in ["", "y\n", "no\n"] {
            let (result, out) = call_with(&http, config, &["update"], answer, true, None);
            assert!(result.is_err(), "{answer:?}");
            assert!(out.contains("New permission: storage"), "{out}");
            assert!(out.contains("grant the new access"), "{out}");
            assert!(out.contains("installed version was kept"), "{out}");
        }
        assert_eq!(snapshot(config), before);

        let (result, out) = call_with(&http, config, &["update", ID], "yes\n", true, None);
        assert_eq!(result, Ok(()), "{out}");
        assert!(out.contains("published by GitHub"), "{out}");
        let (_, listed) = call(config, &["list"], "", false, None);
        assert!(listed.contains("1.0.0 - A - disabled"), "{listed}");
        assert!(listed.contains("1.1.0 - A - approved"), "{listed}");
        assert!(storage::has_data(config, ID));
        // The new version remembers its source too.
        let (result, out) = call_with(&http, config, &["update"], "", true, None);
        assert_eq!(result, Ok(()));
        assert!(out.contains("1.1.0 - no newer release"), "{out}");
    }

    #[test]
    fn a_disabled_plugin_is_updated_without_an_approval() {
        let config = installed_from_github();
        let config = config.path();
        assert_eq!(call(config, &["disable", ID], "", false, None).0, Ok(()));
        let http = Releases(vec![("v1.1.0", plugin_zip("1.1.0", "[]"), false)]);
        let (result, out) = call_with(&http, config, &["update"], "yes\n", true, None);
        assert_eq!(result, Ok(()), "{out}");
        assert!(out.contains("stays disabled"), "{out}");
        let (_, listed) = call(config, &["list"], "", false, None);
        assert!(listed.contains("1.1.0 - A - disabled"), "{listed}");
        assert!(!store::load_grants(config).unwrap().has_any(ID));
    }

    #[test]
    fn a_bad_update_changes_nothing() {
        let config = installed_from_github();
        let config = config.path();
        let before = snapshot(config);
        for (zip, wrong, expected) in [
            (plugin_zip("1.1.0", "[]"), true, "does not match"),
            (
                plugin_zip_of("dev.example.b", "1.1.0", "[]"),
                false,
                "another plugin",
            ),
            (plugin_zip("0.9.0", "[]"), false, "not newer"),
            (plugin_zip("1.0.0", "[]"), false, "not newer"),
            (plugin_zip("1.2.0", "[]"), false, "tagged 1.1.0"),
            (
                plugin_zip("1.1.0", r#"["everything"]"#),
                false,
                "everything",
            ),
        ] {
            let http = Releases(vec![("v1.1.0", zip, wrong)]);
            let (result, out) = call_with(&http, config, &["update"], "yes\n", true, None);
            assert!(
                result.is_err() && out.contains(expected),
                "{expected}: {out}"
            );
            assert_eq!(snapshot(config), before, "{expected}");
            assert!(!config.join("plugin-staging").exists());
        }
        // An older release is not offered at all.
        let http = Releases(vec![("v0.9.0", plugin_zip("0.9.0", "[]"), false)]);
        let (result, out) = call_with(&http, config, &["update"], "yes\n", true, None);
        assert_eq!(result, Ok(()));
        assert!(out.contains("no newer release"), "{out}");
        // Nothing is requested in Safe Mode, without a terminal or for an unknown id.
        let safe = Some(SafeModeReason::Flag);
        assert!(call(config, &["update"], "yes\n", true, safe).0.is_err());
        assert!(call(config, &["update", CHECK], "", true, safe).0.is_err());
        assert!(call(config, &["update"], "yes\n", false, None).0.is_err());
        let unknown = ["update", "dev.example.z"];
        assert!(call(config, &unknown, "yes\n", true, None).0.is_err());
        assert_eq!(snapshot(config), before);
    }

    #[test]
    fn only_unchanged_plugins_from_github_are_updatable() {
        let config = installed_from_github();
        let config = config.path();
        let folder = tempfile::tempdir().unwrap();
        let zip = folder.path().join("p.zip");
        std::fs::write(&zip, plugin_zip_of("dev.example.b", "1.0.0", "[]")).unwrap();
        let install = ["install", zip.to_str().unwrap()];
        assert_eq!(call(config, &install, "yes\n", true, None).0, Ok(()));
        let extra = config.join("plugins").join(ID).join("1.0.0/extra");
        std::fs::write(extra, "").unwrap();

        // No request is made for either.
        let (result, out) = call(config, &["update"], "", true, None);
        assert_eq!(result, Ok(()), "{out}");
        assert!(
            out.contains("dev.example.b 1.0.0 - not updatable: it was not installed from GitHub"),
            "{out}"
        );
        assert!(out.contains("not updatable: its files changed"), "{out}");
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

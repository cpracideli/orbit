//! Changes to the installed plugins: install, update, disable and remove.
//!
//! Plugins live in `<config>/plugins/<id>/<version>/` and approvals in
//! `<config>/plugin-grants.json`; `<config>/plugin-sources.json` remembers which GitHub source
//! a version came from. Nothing here runs plugin code. Links are never
//! followed out of the configuration folder. Nothing asks the user: the caller
//! must show the plugin and get an explicit approval before [`install`].

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use semver::Version;
use serde::{Deserialize, Serialize};

use crate::github::Source;
use crate::grants::{GrantStatus, GrantStore};
use crate::manifest::{is_valid_id, is_valid_version};
use crate::scan::{inspect, list_files, Plugin};

/// File name of the approvals inside the configuration folder.
pub const GRANTS_FILE: &str = "plugin-grants.json";
/// File name of the record of where installed plugins were downloaded from.
pub const SOURCES_FILE: &str = "plugin-sources.json";
const PLUGINS_DIR: &str = "plugins";
/// Copies are prepared here, where [`crate::scan()`] never looks.
pub(crate) const STAGING_DIR: &str = "plugin-staging";

/// Reads the approvals. A damaged file is an error, so it is never overwritten.
pub fn load_grants(config_dir: &Path) -> Result<GrantStore, String> {
    require_absolute(config_dir)?;
    let path = config_dir.join(GRANTS_FILE);
    match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| {
            format!(
                "could not read plugin approvals from {} ({e}). Fix the JSON or delete that file to disable all plugins until re-approved",
                path.display()
            )
        }),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(GrantStore::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Replaces the approvals file, readable only by the user on Unix.
fn save_grants(config_dir: &Path, grants: &GrantStore) -> Result<(), String> {
    save_json(config_dir, GRANTS_FILE, grants)
}

/// Replaces a file of the configuration folder in one step.
fn save_json(config_dir: &Path, name: &str, value: &impl Serialize) -> Result<(), String> {
    static NEXT_TMP: AtomicU64 = AtomicU64::new(0);
    let seq = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
    let path = config_dir.join(name);
    let temporary = config_dir.join(format!("{name}.{}.{seq}.tmp", std::process::id()));
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    let write = || -> io::Result<()> {
        // A leftover or a link with this name is removed, never written through.
        let _ = fs::remove_file(&temporary);
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&temporary)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, &path)
    };
    write().map_err(|e| {
        let _ = fs::remove_file(&temporary);
        format!("{}: {e}", path.display())
    })
}

/// Where an installed version was downloaded from. It is bound to the installed files, so it
/// says nothing about a folder that was changed or replaced later.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SourceRecord {
    id: String,
    version: String,
    /// Lowercase hexadecimal SHA-256 of the plugin folder.
    sha256: String,
    /// The text [`Source::parse`] takes.
    source: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct SourceRecords {
    #[serde(default)]
    sources: Vec<SourceRecord>,
}

impl SourceRecords {
    fn load(config_dir: &Path) -> Result<Self, String> {
        let path = config_dir.join(SOURCES_FILE);
        match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| {
                format!(
                    "could not read where plugins came from in {} ({e}). Delete that file and install the plugins from GitHub again to update them",
                    path.display()
                )
            }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    /// Records the source of one version, or forgets it.
    fn set(&mut self, plugin: &Plugin, source: Option<&Source>) {
        let manifest = &plugin.manifest;
        self.sources
            .retain(|r| r.id != manifest.id || r.version != manifest.version);
        if let Some(source) = source {
            self.sources.push(SourceRecord {
                id: manifest.id.clone(),
                version: manifest.version.clone(),
                sha256: plugin.sha256.clone(),
                source: source.to_string(),
            });
        }
    }
}

/// The GitHub source `plugin` was installed from, or why there is none to look at.
pub(crate) fn source_of(config_dir: &Path, plugin: &Plugin) -> Result<Source, String> {
    let manifest = &plugin.manifest;
    let records = SourceRecords::load(config_dir)?;
    let record = records
        .sources
        .iter()
        .find(|r| r.id == manifest.id && r.version == manifest.version)
        .ok_or("it was not installed from GitHub, or was installed before Orbit recorded that")?;
    if record.sha256 != plugin.sha256 {
        return Err("its files changed since it was installed".into());
    }
    Source::parse(&record.source)
}

pub(crate) fn require_absolute(config_dir: &Path) -> Result<(), String> {
    if config_dir.is_absolute() {
        Ok(())
    } else {
        Err("the configuration folder must be an absolute path".into())
    }
}

/// Whether `path` is a real folder. A link or a file is an error.
pub(crate) fn real_dir(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(format!("{} is not a real folder", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

pub(crate) fn ensure_dir(path: &Path) -> Result<(), String> {
    if !real_dir(path)? {
        fs::create_dir_all(path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// Installs the folder `source` and records the user's approval of it.
///
/// `approved` is what [`inspect`] returned for `source` and the user accepted.
/// The installed copy must have the same content, so files changed after the
/// approval are refused. An installed version is never overwritten.
pub fn install(
    config_dir: &Path,
    source: &Path,
    approved: &Plugin,
    orbit: &Version,
) -> Result<PathBuf, String> {
    // Read first: a damaged approvals file stops before anything is copied.
    let grants = load_grants(config_dir)?;
    commit(config_dir, source, approved, orbit, None, Some(grants))
}

/// Like [`install`], for files downloaded from `origin`, which is recorded for updates.
pub fn install_from_github(
    config_dir: &Path,
    source: &Path,
    approved: &Plugin,
    origin: &Source,
    orbit: &Version,
) -> Result<PathBuf, String> {
    let grants = load_grants(config_dir)?;
    commit(
        config_dir,
        source,
        approved,
        orbit,
        Some(origin),
        Some(grants),
    )
}

/// Installs a newer version of `installed`, which the user reviewed as `approved`.
///
/// `enabled` is whether `installed` was approved when the user was asked. An enabled plugin
/// moves its approval to the new version; a disabled one gets the files and no approval.
/// On any error the installed version, its approval and its data are as they were.
pub(crate) fn update(
    config_dir: &Path,
    source: &Path,
    approved: &Plugin,
    installed: &Plugin,
    enabled: bool,
    origin: &Source,
    orbit: &Version,
) -> Result<PathBuf, String> {
    let grants = load_grants(config_dir)?;
    let current = inspect(&installed.dir, orbit)?;
    if current != *installed || (grants.status(&current) == GrantStatus::Approved) != enabled {
        return Err("the installed plugin changed during the update; try again".into());
    }
    let grants = enabled.then_some(grants);
    commit(config_dir, source, approved, orbit, Some(origin), grants)
}

/// Puts the files in place, then approves them when `grants` is given.
///
/// Replacing the approvals file is the last step and the only one that changes which version
/// runs. A failure before it undoes the others; after a crash the previous version is still
/// the approved one.
fn commit(
    config_dir: &Path,
    source: &Path,
    approved: &Plugin,
    orbit: &Version,
    origin: Option<&Source>,
    grants: Option<GrantStore>,
) -> Result<PathBuf, String> {
    require_absolute(config_dir)?;
    let previous = match SourceRecords::load(config_dir) {
        Ok(records) => Some(records),
        Err(e) if origin.is_some() => return Err(e),
        // A local install does not need this file.
        Err(_) => None,
    };
    let (target, created) = place(config_dir, source, approved, orbit)?;
    let finish = || {
        if let Some(previous) = &previous {
            let mut records = previous.clone();
            records.set(approved, origin);
            if records != *previous {
                save_json(config_dir, SOURCES_FILE, &records)?;
            }
        }
        if let Some(mut grants) = grants {
            let mut installed = approved.clone();
            installed.dir = target.clone();
            // Only one version of a plugin id is approved at a time, so upgrading or
            // downgrading does not leave stale capability grants behind.
            grants.revoke_all(&approved.manifest.id);
            grants.approve(&installed);
            save_grants(config_dir, &grants)?;
        }
        Ok(())
    };
    if let Err(error) = finish() {
        if let Some(previous) = &previous {
            if SourceRecords::load(config_dir).is_ok_and(|now| now != *previous) {
                let _ = save_json(config_dir, SOURCES_FILE, previous);
            }
        }
        if created {
            let _ = fs::remove_dir_all(&target);
            if let Some(id_dir) = target.parent() {
                // Only succeeds when no other version is installed.
                let _ = fs::remove_dir(id_dir);
            }
        }
        return Err(error);
    }
    Ok(target)
}

/// Copies the reviewed files to their version folder. Returns it and whether it is new.
fn place(
    config_dir: &Path,
    source: &Path,
    approved: &Plugin,
    orbit: &Version,
) -> Result<(PathBuf, bool), String> {
    let manifest = &approved.manifest;
    if !is_valid_id(&manifest.id) {
        return Err(format!("{:?} is not a plugin id", manifest.id));
    }
    if !is_valid_version(&manifest.version) {
        return Err(format!("{:?} is not a plugin version", manifest.version));
    }
    let plugins = config_dir.join(PLUGINS_DIR);
    let id_dir = plugins.join(&manifest.id);
    let target = id_dir.join(&manifest.version);
    // Also refuses a linked source, or one that changed since the approval.
    let current = inspect(source, orbit)?;
    if current.sha256 != approved.sha256 || current.manifest != *manifest {
        return Err("the plugin files changed after the approval".into());
    }
    ensure_dir(config_dir)?;
    ensure_dir(&plugins)?;
    ensure_dir(&id_dir)?;
    if real_dir(&target)? {
        let existing = inspect(&target, orbit)?;
        if existing.sha256 != approved.sha256 || existing.manifest != *manifest {
            return Err(format!(
                "{} {} is already installed with different files; remove it first",
                manifest.id, manifest.version
            ));
        }
        return Ok((target, false));
    }
    let staging = config_dir.join(STAGING_DIR);
    ensure_dir(&staging)?;
    let copy = staging.join(std::process::id().to_string());
    if real_dir(&copy)? {
        fs::remove_dir_all(&copy).map_err(|e| e.to_string())?;
    }
    let result = copy_verified(source, &copy, approved, orbit)
        .and_then(|()| fs::rename(&copy, &target).map_err(|e| e.to_string()));
    if result.is_err() {
        let _ = fs::remove_dir_all(&copy);
    }
    let _ = fs::remove_dir(&staging);
    result?;
    Ok((target, true))
}

fn copy_verified(
    source: &Path,
    copy: &Path,
    approved: &Plugin,
    orbit: &Version,
) -> Result<(), String> {
    let mut files = Vec::new();
    list_files(source, "", 0, &mut 0, &mut files)?;
    fs::create_dir(copy).map_err(|e| e.to_string())?;
    for (relative, path) in files {
        let to = copy.join(&relative);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        // Keeps the executable bit that a native entry needs.
        fs::copy(path, to).map_err(|e| format!("{relative}: {e}"))?;
    }
    let copied = inspect(copy, orbit)?;
    if copied.sha256 != approved.sha256 || copied.manifest != approved.manifest {
        return Err("the plugin files changed after the approval".into());
    }
    Ok(())
}

/// Approves, or approves again, a plugin that is already installed.
///
/// `approved` is what the user was shown. Its folder must be
/// `<config>/plugins/<id>/<version>`, reached through real folders only, and its
/// files are read again so that a change made meanwhile is refused.
pub fn approve(config_dir: &Path, approved: &Plugin, orbit: &Version) -> Result<(), String> {
    let manifest = &approved.manifest;
    let id_dir = installed_dir(config_dir, &manifest.id)?
        .ok_or_else(|| format!("{} is not installed", manifest.id))?;
    // The version comes from a parsed manifest, but the value is public: it has to be one
    // plain folder name.
    if !is_valid_version(&manifest.version) {
        return Err(format!("{:?} is not a plugin version", manifest.version));
    }
    let target = id_dir.join(&manifest.version);
    if approved.dir != target || !real_dir(&target)? {
        return Err(format!(
            "{} is not the installed folder",
            approved.dir.display()
        ));
    }
    let mut grants = load_grants(config_dir)?;
    let current = inspect(&target, orbit)?;
    if current.sha256 != approved.sha256 {
        return Err("the plugin files changed after the approval".into());
    }
    if current.manifest.id != manifest.id || current.manifest.version != manifest.version {
        return Err("the manifest does not match its folder".into());
    }
    if current.manifest != *manifest {
        return Err("the plugin manifest changed after the approval".into());
    }
    // What was just read is what is approved, never what the caller says it holds.
    grants.revoke_all(&manifest.id);
    grants.approve(&current);
    save_grants(config_dir, &grants)
}

/// The folder of an installed plugin id, if there is one.
fn installed_dir(config_dir: &Path, id: &str) -> Result<Option<PathBuf>, String> {
    // A valid id is one plain folder name, so this cannot leave `plugins`.
    if !is_valid_id(id) {
        return Err(format!("{id:?} is not a plugin id"));
    }
    require_absolute(config_dir)?;
    let plugins = config_dir.join(PLUGINS_DIR);
    if !real_dir(&plugins)? {
        return Ok(None);
    }
    let dir = plugins.join(id);
    Ok(real_dir(&dir)?.then_some(dir))
}

/// Withdraws the approval of every version of `id`. The files stay.
pub fn disable(config_dir: &Path, id: &str) -> Result<(), String> {
    if !is_valid_id(id) {
        return Err(format!("{id:?} is not a plugin id"));
    }
    // Revoked before the folders are looked at, so a linked one cannot stop it.
    let mut grants = load_grants(config_dir)?;
    if grants.revoke_all(id) {
        save_grants(config_dir, &grants)
    } else if installed_dir(config_dir, id)?.is_some() {
        Ok(())
    } else {
        Err(format!("{id} is not installed"))
    }
}

/// Withdraws the approvals of `id` and deletes its installed versions.
///
/// Links inside the folder are deleted, not followed. If the approvals file is
/// damaged, the installed folder is still deleted so a bad plugin can always be
/// removed, while the damaged file is kept untouched and reported.
pub fn remove(config_dir: &Path, id: &str) -> Result<(), String> {
    let dir = installed_dir(config_dir, id)?;
    let mut grants = match load_grants(config_dir) {
        Ok(grants) => grants,
        Err(grants_err) => {
            if let Some(dir) = dir {
                fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                return Err(format!(
                    "removed {} from disk, but {grants_err}",
                    dir.display()
                ));
            }
            return Err(grants_err);
        }
    };
    let revoked = grants.revoke_all(id);
    if revoked {
        save_grants(config_dir, &grants)?;
    }
    // Best effort: a record left behind only ever matches the same files.
    if let Ok(mut records) = SourceRecords::load(config_dir) {
        let before = records.sources.len();
        records.sources.retain(|r| r.id != id);
        if records.sources.len() != before {
            let _ = save_json(config_dir, SOURCES_FILE, &records);
        }
    }
    match dir {
        Some(dir) => fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display())),
        None if revoked => Ok(()),
        None => Err(format!("{id} is not installed")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::MANIFEST_FILE;
    use crate::scan::scan;

    const ID: &str = "dev.example.a";

    fn orbit() -> Version {
        Version::new(0, 116, 0)
    }

    fn source(dir: &Path) -> Plugin {
        fs::create_dir_all(dir.join("lib")).unwrap();
        let json = format!(
            r#"{{"schemaVersion":1,"id":"{ID}","name":"A","version":"1.0.0",
                "engines":{{"orbit":"*","pluginApi":"1"}},"capabilities":["storage"]}}"#
        );
        fs::write(dir.join(MANIFEST_FILE), json).unwrap();
        fs::write(dir.join("lib/a.js"), "1").unwrap();
        inspect(dir, &orbit()).unwrap()
    }

    fn status(config: &Path) -> Vec<GrantStatus> {
        let grants = load_grants(config).unwrap();
        let report = scan(config, &orbit(), None);
        report.plugins.iter().map(|p| grants.status(p)).collect()
    }

    #[test]
    fn installs_disables_reinstalls_and_removes() {
        let (config, from) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (config, from) = (config.path(), from.path());
        let plugin = source(from);

        let target = install(config, from, &plugin, &orbit()).unwrap();
        assert_eq!(target, config.join("plugins").join(ID).join("1.0.0"));
        assert_eq!(status(config), [GrantStatus::Approved]);
        assert!(!config.join(STAGING_DIR).exists());

        disable(config, ID).unwrap();
        assert_eq!(status(config), [GrantStatus::NotApproved]);
        assert!(target.join("lib/a.js").is_file());

        install(config, from, &plugin, &orbit()).unwrap();
        assert_eq!(status(config), [GrantStatus::Approved]);

        remove(config, ID).unwrap();
        assert!(!config.join("plugins").join(ID).exists());
        assert_eq!(load_grants(config).unwrap(), GrantStore::default());
        assert!(remove(config, ID).is_err());
        assert!(disable(config, ID).is_err());
    }

    #[test]
    fn an_update_needs_the_plugin_as_it_was_reviewed() {
        let (config, from) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (config, from) = (config.path(), from.path());
        let origin = Source::parse("github:o/r@v1.0.0").unwrap();
        let first = source(from);
        let target = install_from_github(config, from, &first, &origin, &orbit()).unwrap();
        let installed = inspect(&target, &orbit()).unwrap();
        assert_eq!(source_of(config, &installed), Ok(origin.clone()));

        let json = fs::read_to_string(from.join(MANIFEST_FILE)).unwrap();
        fs::write(from.join(MANIFEST_FILE), json.replace("1.0.0", "1.1.0")).unwrap();
        let second = inspect(from, &orbit()).unwrap();
        let next = Source::parse("github:o/r@v1.1.0").unwrap();
        let run = |enabled| update(config, from, &second, &installed, enabled, &next, &orbit());

        // Disabled in another window while the person was reading.
        disable(config, ID).unwrap();
        assert!(run(true).is_err());
        assert_eq!(status(config), [GrantStatus::NotApproved]);
        approve(config, &installed, &orbit()).unwrap();
        assert!(run(false).is_err());

        // A step that fails after the files are in place undoes them.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |m| fs::set_permissions(config, fs::Permissions::from_mode(m)).unwrap();
            fs::create_dir(config.join(STAGING_DIR)).unwrap();
            mode(0o500);
            // Permissions do not stop root.
            let enforced = fs::write(config.join("probe"), "").is_err();
            let result = enforced.then(|| run(true));
            mode(0o700);
            assert!(result.is_none_or(|r| r.is_err()));
            assert!(!target.with_file_name("1.1.0").exists());
        }
        assert_eq!(status(config), [GrantStatus::Approved]);
        assert_eq!(source_of(config, &installed), Ok(origin));

        run(true).unwrap();
        let expected = [GrantStatus::NotApproved, GrantStatus::Approved];
        assert_eq!(status(config), expected);

        // The same version from a folder is no longer from GitHub.
        install(config, from, &second, &orbit()).unwrap();
        let mut local = second.clone();
        local.dir = target.with_file_name("1.1.0");
        assert!(source_of(config, &local).is_err());
        remove(config, ID).unwrap();
        assert_eq!(SourceRecords::load(config), Ok(SourceRecords::default()));
    }

    /// Turns the plugin in `dir` into a Deno one with this `main.ts`.
    fn deno(dir: &Path, version: &str, code: &str) {
        let json = format!(
            r#"{{"schemaVersion":1,"id":"{ID}","name":"A","version":"{version}",
                "engines":{{"orbit":"*","pluginApi":"1"}},
                "process":{{"runtime":"deno","entry":"main.ts"}}}}"#
        );
        fs::write(dir.join(MANIFEST_FILE), json).unwrap();
        fs::write(dir.join("main.ts"), code).unwrap();
    }

    #[test]
    fn install_and_update_refuse_imports_from_outside_the_folder() {
        let (config, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (config, from) = (config.path(), root.path().join("plugin"));
        fs::create_dir(&from).unwrap();
        fs::write(root.path().join("outside.ts"), "").unwrap();
        let (good, bad) = ("import 'node:path';", "import '../outside.ts';");
        let refused = |result: Result<PathBuf, String>| {
            let error = result.unwrap_err();
            assert!(error.contains("outside the plugin folder"), "{error}");
        };

        // The files are checked again, whatever the caller approved.
        deno(&from, "1.0.0", good);
        let mut approved = inspect(&from, &orbit()).unwrap();
        deno(&from, "1.0.0", bad);
        assert!(inspect(&from, &orbit()).is_err());
        refused(install(config, &from, &approved, &orbit()));
        assert!(!config.join("plugins").join(ID).exists());
        assert!(!config.join(GRANTS_FILE).exists());

        deno(&from, "1.0.0", good);
        let origin = Source::parse("github:o/r@v1.0.0").unwrap();
        let target = install_from_github(config, &from, &approved, &origin, &orbit()).unwrap();
        let installed = inspect(&target, &orbit()).unwrap();
        deno(&from, "1.1.0", bad);
        approved.manifest.version = "1.1.0".into();
        let next = Source::parse("github:o/r@v1.1.0").unwrap();
        refused(update(
            config,
            &from,
            &approved,
            &installed,
            true,
            &next,
            &orbit(),
        ));
        // The installed version stays as it was.
        assert_eq!(status(config), [GrantStatus::Approved]);
        assert_eq!(source_of(config, &installed), Ok(origin));
    }

    #[test]
    fn approves_an_installed_plugin_again() {
        let (config, from) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (config, from) = (config.path(), from.path());
        let target = install(config, from, &source(from), &orbit()).unwrap();
        disable(config, ID).unwrap();
        let installed = inspect(&target, &orbit()).unwrap();

        approve(config, &installed, &orbit()).unwrap();
        assert_eq!(status(config), [GrantStatus::Approved]);

        disable(config, ID).unwrap();
        fs::write(target.join("lib/a.js"), "2").unwrap();
        assert!(approve(config, &installed, &orbit()).is_err());
        assert_eq!(status(config), [GrantStatus::NotApproved]);
    }

    #[test]
    fn approve_refuses_folders_outside_the_plugins_folder() {
        let (config, from) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (config, from) = (config.path(), from.path());
        let outside = source(from);
        assert!(approve(config, &outside, &orbit()).is_err());

        install(config, from, &outside, &orbit()).unwrap();
        disable(config, ID).unwrap();
        // Same id and content, but not the installed folder.
        assert!(approve(config, &outside, &orbit()).is_err());
        let mut escaping = outside.clone();
        escaping.manifest.version = "../..".into();
        assert!(approve(config, &escaping, &orbit()).is_err());
        assert_eq!(status(config), [GrantStatus::NotApproved]);
    }

    #[cfg(unix)]
    #[test]
    fn approve_refuses_a_linked_version_folder() {
        let (config, from) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (config, from) = (config.path(), from.path());
        let mut plugin = source(from);
        let id_dir = config.join(PLUGINS_DIR).join(ID);
        fs::create_dir_all(&id_dir).unwrap();
        std::os::unix::fs::symlink(from, id_dir.join("1.0.0")).unwrap();
        plugin.dir = id_dir.join("1.0.0");

        assert!(approve(config, &plugin, &orbit()).is_err());
        assert!(!config.join(GRANTS_FILE).exists());
    }

    #[test]
    fn refuses_files_changed_after_the_approval() {
        let (config, from) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (config, from) = (config.path(), from.path());
        let plugin = source(from);
        fs::write(from.join("lib/a.js"), "2").unwrap();

        assert!(install(config, from, &plugin, &orbit()).is_err());
        assert_eq!(status(config), []);
        assert!(!config.join(GRANTS_FILE).exists());
        assert!(!config.join(STAGING_DIR).exists());
    }

    #[test]
    fn never_overwrites_an_installed_version() {
        let (config, from) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (config, from) = (config.path(), from.path());
        let target = install(config, from, &source(from), &orbit()).unwrap();
        fs::write(from.join("lib/a.js"), "2").unwrap();
        let changed = inspect(from, &orbit()).unwrap();

        assert!(install(config, from, &changed, &orbit()).is_err());
        assert_eq!(fs::read_to_string(target.join("lib/a.js")).unwrap(), "1");
    }

    #[test]
    fn ids_cannot_leave_the_plugins_folder() {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("config");
        let outside = root.path().join("outside.dir");
        fs::create_dir_all(config.join("plugins")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        for id in ["..", "../..", "../../outside.dir", "a.b/../..", ""] {
            assert!(remove(&config, id).is_err(), "{id:?}");
            assert!(disable(&config, id).is_err(), "{id:?}");
        }
        assert!(remove(&config, outside.to_str().unwrap()).is_err());
        assert!(outside.is_dir() && config.is_dir());
    }

    #[test]
    fn a_damaged_approvals_file_is_kept() {
        let (config, from) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (config, from) = (config.path(), from.path());
        let plugin = source(from);
        let grants_path = config.join(GRANTS_FILE);
        fs::write(&grants_path, "not json").unwrap();

        let install_err = install(config, from, &plugin, &orbit()).unwrap_err();
        assert!(install_err.contains(GRANTS_FILE), "{install_err}");
        assert!(install_err.contains("delete"), "{install_err}");

        let disable_err = disable(config, ID).unwrap_err();
        assert!(disable_err.contains(GRANTS_FILE), "{disable_err}");
        assert!(disable_err.contains("delete"), "{disable_err}");

        let remove_err = remove(config, ID).unwrap_err();
        assert!(remove_err.contains(GRANTS_FILE), "{remove_err}");
        assert_eq!(fs::read_to_string(&grants_path).unwrap(), "not json");
        assert!(!config.join("plugins").exists());
    }

    #[test]
    fn remove_deletes_installed_files_even_when_approvals_file_is_damaged() {
        let (config, from) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (config, from) = (config.path(), from.path());
        let plugin = source(from);
        install(config, from, &plugin, &orbit()).unwrap();

        let grants_path = config.join(GRANTS_FILE);
        fs::write(&grants_path, "{damaged").unwrap();

        let err = remove(config, ID).unwrap_err();
        assert!(err.contains("removed "), "{err}");
        assert!(err.contains(GRANTS_FILE), "{err}");
        assert!(err.contains("delete"), "{err}");
        assert!(!config.join("plugins").join(ID).exists());
        assert_eq!(fs::read_to_string(&grants_path).unwrap(), "{damaged");
    }

    #[cfg(unix)]
    #[test]
    fn refuses_links_on_install_and_never_follows_them_on_remove() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("config");
        let from = root.path().join("from");
        let secrets = root.path().join("secrets");
        fs::create_dir_all(&config).unwrap();
        fs::create_dir_all(&secrets).unwrap();
        fs::write(secrets.join("key"), "secret").unwrap();
        let plugin = source(&from);

        // A linked source folder, with or without a trailing separator.
        let link = root.path().join("link");
        symlink(&from, &link).unwrap();
        for path in [link.clone(), link.join("")] {
            assert!(inspect(&path, &orbit()).is_err());
            assert!(install(&config, &path, &plugin, &orbit()).is_err());
        }

        // A link added to the source after the approval.
        symlink(secrets.join("key"), from.join("key")).unwrap();
        assert!(install(&config, &from, &plugin, &orbit()).is_err());
        fs::remove_file(from.join("key")).unwrap();

        // Linked destination folders are not written through.
        for place in [
            "plugins".to_string(),
            format!("plugins/{ID}"),
            STAGING_DIR.into(),
        ] {
            let path = config.join(&place);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let _ = fs::remove_dir_all(&path);
            symlink(&secrets, &path).unwrap();
            assert!(
                install(&config, &from, &plugin, &orbit()).is_err(),
                "{place}"
            );
            if place != STAGING_DIR {
                assert!(remove(&config, ID).is_err(), "{place}");
            }
            fs::remove_file(&path).unwrap();
        }

        // A link inside an installed plugin is deleted, its target is not.
        let target = install(&config, &from, &plugin, &orbit()).unwrap();
        symlink(&secrets, target.join("linked")).unwrap();
        remove(&config, ID).unwrap();
        assert!(!target.exists());
        assert_eq!(fs::read_dir(&secrets).unwrap().count(), 1);
    }

    #[test]
    fn approve_and_install_refuse_tampered_manifests_and_invalid_ids() {
        let (config, from) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (config, from) = (config.path(), from.path());
        let valid = source(from);

        let mut escaping = valid.clone();
        escaping.manifest.id = "../../outside".into();
        assert!(install(config, from, &escaping, &orbit()).is_err());

        let mut mismatched = valid.clone();
        mismatched.manifest.capabilities.clear();
        assert!(install(config, from, &mismatched, &orbit()).is_err());

        let target = install(config, from, &valid, &orbit()).unwrap();
        disable(config, ID).unwrap();
        let mut installed = inspect(&target, &orbit()).unwrap();
        installed.manifest.capabilities.clear();
        assert!(approve(config, &installed, &orbit()).is_err());
        assert_eq!(status(config), [GrantStatus::NotApproved]);
    }

    #[test]
    fn upgrade_supersedes_prior_version_grant_and_remove_keeps_plugin_data() {
        use crate::manifest::Capability;

        let config = tempfile::tempdir().unwrap();
        let v1 = tempfile::tempdir().unwrap();
        let v2 = tempfile::tempdir().unwrap();
        let config = config.path();

        let write_version = |dir: &Path, version: &str, caps: &str| -> Plugin {
            let json = format!(
                r#"{{"schemaVersion":1,"id":"{ID}","name":"A","version":"{version}",
                    "engines":{{"orbit":"*","pluginApi":"1"}},"capabilities":{caps}}}"#
            );
            fs::write(dir.join(MANIFEST_FILE), json).unwrap();
            inspect(dir, &orbit()).unwrap()
        };

        let p1 = write_version(v1.path(), "1.0.0", r#"["ai:tool_guard"]"#);
        let p2 = write_version(v2.path(), "2.0.0", r#"["storage"]"#);

        install(config, v1.path(), &p1, &orbit()).unwrap();
        assert!(load_grants(config)
            .unwrap()
            .any_with(Capability::AiToolGuard));

        // Upgrading revokes the old grant so dropped capabilities are no longer active.
        install(config, v2.path(), &p2, &orbit()).unwrap();
        let grants = load_grants(config).unwrap();
        assert!(!grants.any_with(Capability::AiToolGuard));
        assert!(grants.any_with(Capability::Storage));
        assert_eq!(
            status(config),
            [GrantStatus::NotApproved, GrantStatus::Approved]
        );

        // Removing deletes every installed version while keeping plugin-data/<id>.
        let data = config.join("plugin-data").join(ID).join("storage.json");
        fs::create_dir_all(data.parent().unwrap()).unwrap();
        fs::write(&data, r#"{"k":1}"#).unwrap();

        remove(config, ID).unwrap();
        assert!(!config.join("plugins").join(ID).exists());
        assert_eq!(fs::read_to_string(&data).unwrap(), r#"{"k":1}"#);
    }
}

//! Discovery of installed plugins under `<config>/plugins/<id>/<version>/`.
//!
//! The user's configuration folder is the only source: nothing is read from a
//! repository or a working directory, and symbolic links are refused so that an
//! installed folder cannot point into one. Scanning reads files and may be
//! slow; call it off the UI thread.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use semver::Version;
use sha2::{Digest, Sha256};

use crate::imports;
use crate::manifest::{is_valid_id, is_valid_version, Manifest, Runtime, MANIFEST_FILE};
use crate::safe_mode::SafeModeReason;

pub(crate) const MAX_ENTRIES: usize = 2_000;
pub(crate) const MAX_TOTAL_BYTES: u64 = 50 * 1024 * 1024;
pub(crate) const MAX_DEPTH: usize = 16;

/// A plugin with a valid manifest. It still needs a grant before it can run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plugin {
    pub manifest: Manifest,
    pub dir: PathBuf,
    /// Lowercase hexadecimal SHA-256 of every file in the folder.
    pub sha256: String,
}

/// A folder that was not accepted, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected {
    pub path: PathBuf,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanReport {
    /// Sorted by id, then version folder name.
    pub plugins: Vec<Plugin>,
    pub rejected: Vec<Rejected>,
}

impl ScanReport {
    fn reject(&mut self, path: &Path, reason: impl ToString) {
        self.rejected.push(Rejected {
            path: path.to_path_buf(),
            reason: reason.to_string(),
        });
    }
}

/// Scans the plugins installed in `config_dir` for this Orbit version.
///
/// In Safe Mode the file system is not touched. A relative `config_dir` is
/// refused because it would depend on the working directory.
pub fn scan(config_dir: &Path, orbit: &Version, safe_mode: Option<SafeModeReason>) -> ScanReport {
    let mut report = ScanReport::default();
    if safe_mode.is_some() {
        return report;
    }
    if !config_dir.is_absolute() {
        report.reject(
            config_dir,
            "the configuration folder must be an absolute path",
        );
        return report;
    }
    let root = config_dir.join("plugins");
    if fs::symlink_metadata(&root).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
        return report;
    }
    for id_dir in folders(&root, &mut report) {
        let Some(id) = name_of(&id_dir).filter(|n| is_valid_id(n)) else {
            report.reject(&id_dir, "the folder name is not a plugin id");
            continue;
        };
        for dir in folders(&id_dir, &mut report) {
            match load(&dir, &id, orbit) {
                Ok(plugin) => report.plugins.push(plugin),
                Err(reason) => report.reject(&dir, reason),
            }
        }
    }
    report
}

fn name_of(path: &Path) -> Option<String> {
    path.file_name()?.to_str().map(str::to_string)
}

/// The real folders directly inside `parent`, sorted. Links are reported.
fn folders(parent: &Path, report: &mut ScanReport) -> Vec<PathBuf> {
    let entries = match fs::symlink_metadata(parent) {
        Ok(meta) if meta.is_dir() => fs::read_dir(parent),
        Ok(_) => {
            report.reject(parent, "not a real folder");
            return Vec::new();
        }
        Err(e) => Err(e),
    };
    let entries = match entries {
        Ok(entries) => entries,
        Err(e) => {
            report.reject(parent, e);
            return Vec::new();
        }
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => found.push(path),
            Ok(kind) if kind.is_symlink() => report.reject(&path, "symbolic links are not loaded"),
            // Stray files such as .DS_Store are ignored.
            _ => {}
        }
    }
    found.sort();
    found
}

/// Reads an installed plugin again, applying the same checks as [`scan`].
///
/// The result describes the files as they are now, not as they were scanned.
pub(crate) fn reload(dir: &Path, orbit: &Version) -> Result<Plugin, String> {
    if !dir.is_absolute()
        || dir
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err("the plugin folder must be an absolute path".into());
    }
    // The version, id and plugins folders may have become links since the scan.
    for folder in dir.ancestors().take(3) {
        if !fs::symlink_metadata(folder).is_ok_and(|m| m.is_dir()) {
            return Err(format!("{} is not a real folder", folder.display()));
        }
    }
    let id = dir
        .parent()
        .and_then(name_of)
        .ok_or("the folder name is not a plugin id")?;
    load(dir, &id, orbit)
}

fn load(dir: &Path, id: &str, orbit: &Version) -> Result<Plugin, String> {
    let version = name_of(dir)
        .filter(|n| is_valid_version(n))
        .ok_or("the folder name is not a version")?;
    let plugin = inspect(dir, orbit)?;
    if plugin.manifest.id != id || plugin.manifest.version != version {
        return Err("the manifest id and version do not match the folders".into());
    }
    Ok(plugin)
}

/// Checks a plugin folder of any name, such as one that is about to be
/// installed. Nothing in it is run.
///
/// Links are refused, including `dir` itself, and so is a Deno plugin that imports a file the
/// hash does not cover.
pub fn inspect(dir: &Path, orbit: &Version) -> Result<Plugin, String> {
    // Dropping a trailing separator keeps a link from being followed.
    let dir: PathBuf = dir.components().collect();
    let dir = dir.as_path();
    if !fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
        return Err(format!("{} is not a real folder", dir.display()));
    }
    // The manifest is parsed from the same bytes that are hashed.
    let (sha256, manifest, files) = hash_folder(dir)?;
    let manifest = manifest.ok_or_else(|| format!("{MANIFEST_FILE} is missing"))?;
    let manifest = Manifest::parse(&manifest).map_err(|e| e.to_string())?;
    if !manifest.supports_orbit(orbit) {
        return Err(format!("requires Orbit {}", manifest.engines.orbit));
    }
    let declared = manifest
        .process
        .iter()
        .map(|p| &p.entry)
        .chain(manifest.contributes.tabs.iter().map(|t| &t.entry))
        .chain(manifest.contributes.companions.iter().map(|c| &c.entry));
    for entry in declared {
        if !dir.join(entry).is_file() {
            return Err(format!("{entry} is missing"));
        }
    }
    if let Some(process) = manifest
        .process
        .as_ref()
        .filter(|p| p.runtime == Runtime::Deno)
    {
        // Read again, not kept since the hash. Files that change in between cannot get through:
        // the copy Orbit installs is made before it is inspected, and must have the same hash.
        let is_file = |path: &str| {
            files
                .binary_search_by(|(f, _)| f.as_str().cmp(path))
                .is_ok()
        };
        imports::check(&process.entry, is_file, |path| {
            read(&dir.join(path), MAX_TOTAL_BYTES).map_err(|e| format!("{path}: {e}"))
        })?;
    }
    Ok(Plugin {
        manifest,
        dir: dir.to_path_buf(),
        sha256,
    })
}

/// Lists every file as (path with forward slashes, location).
pub(crate) fn list_files(
    dir: &Path,
    prefix: &str,
    depth: usize,
    entries: &mut usize,
    files: &mut Vec<(String, PathBuf)>,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("folders are nested too deeply".into());
    }
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        *entries += 1;
        if *entries > MAX_ENTRIES {
            return Err("too many files".into());
        }
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "a file name is not valid UTF-8")?;
        let relative = format!("{prefix}{name}");
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if kind.is_dir() {
            let prefix = format!("{relative}/");
            list_files(&entry.path(), &prefix, depth + 1, entries, files)?;
        } else if kind.is_file() {
            files.push((relative, entry.path()));
        } else {
            return Err(format!("{relative} is a link or a special file"));
        }
    }
    Ok(())
}

/// The start of a file, up to `limit` bytes.
fn read(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(limit).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The hash, the bytes of the manifest and the sorted files.
type Hashed = (String, Option<Vec<u8>>, Vec<(String, PathBuf)>);

/// Hashes the folder and returns the manifest bytes, if there is a manifest.
fn hash_folder(dir: &Path) -> Result<Hashed, String> {
    let mut files = Vec::new();
    list_files(dir, "", 0, &mut 0, &mut files)?;
    files.sort();
    let mut hasher = Sha256::new();
    let mut left = MAX_TOTAL_BYTES;
    let mut manifest = None;
    for (relative, path) in &files {
        let bytes = read(path, left + 1).map_err(|e| format!("{relative}: {e}"))?;
        left = left
            .checked_sub(bytes.len() as u64)
            .ok_or("the plugin is too large")?;
        // Length prefixes keep different trees from hashing the same.
        for part in [relative.as_bytes(), &bytes] {
            hasher.update((part.len() as u64).to_le_bytes());
            hasher.update(part);
        }
        if relative == MANIFEST_FILE {
            manifest = Some(bytes);
        }
    }
    let hex = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok((hex, manifest, files))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grants::{GrantStatus, GrantStore};

    const ID: &str = "dev.example.a";

    fn install(root: &Path, id: &str, version: &str, engines: &str) -> PathBuf {
        let dir = root.join(id).join(version);
        fs::create_dir_all(&dir).unwrap();
        let json = format!(
            r#"{{"schemaVersion":1,"id":"{ID}","name":"A","version":"1.0.0",
                "engines":{{"orbit":"{engines}","pluginApi":"1"}}}}"#
        );
        fs::write(dir.join(MANIFEST_FILE), json).unwrap();
        dir
    }

    fn run(config: &Path) -> ScanReport {
        scan(config, &Version::new(0, 114, 0), None)
    }

    #[test]
    fn finds_an_installed_plugin() {
        let config = tempfile::tempdir().unwrap();
        let dir = install(&config.path().join("plugins"), ID, "1.0.0", "*");
        let report = run(config.path());
        assert_eq!(report.rejected, []);
        assert_eq!(report.plugins.len(), 1);
        assert_eq!(report.plugins[0].dir, dir);
        assert_eq!(report.plugins[0].sha256.len(), 64);
    }

    #[test]
    fn a_missing_folder_is_not_an_error() {
        let config = tempfile::tempdir().unwrap();
        assert_eq!(run(config.path()), ScanReport::default());
    }

    #[test]
    fn safe_mode_and_relative_folders_load_nothing() {
        let config = tempfile::tempdir().unwrap();
        install(&config.path().join("plugins"), ID, "1.0.0", "*");
        let version = Version::new(0, 114, 0);
        let off = scan(config.path(), &version, Some(SafeModeReason::Flag));
        assert_eq!(off, ScanReport::default());
        let relative = scan(Path::new("."), &version, None);
        assert_eq!(relative.plugins, []);
        assert_eq!(relative.rejected.len(), 1);
    }

    #[test]
    fn ignores_plugins_in_repository_folders() {
        let repo = tempfile::tempdir().unwrap();
        install(&repo.path().join(".orbit/plugins"), ID, "1.0.0", "*");
        install(&repo.path().join("plugins-src"), ID, "1.0.0", "*");
        let config = tempfile::tempdir().unwrap();
        assert_eq!(run(config.path()), ScanReport::default());
    }

    #[test]
    fn rejects_mismatched_folders_and_old_orbit() {
        let config = tempfile::tempdir().unwrap();
        let root = config.path().join("plugins");
        install(&root, "dev.example.other", "1.0.0", "*");
        install(&root, ID, "2.0.0", "*");
        install(&root, ID, "1.0.0", ">=9.0.0");
        install(&root, "NotAnId", "1.0.0", "*");
        let report = run(config.path());
        assert_eq!(report.plugins, []);
        assert_eq!(report.rejected.len(), 4);
    }

    #[test]
    fn changed_files_need_a_new_approval() {
        let config = tempfile::tempdir().unwrap();
        let dir = install(&config.path().join("plugins"), ID, "1.0.0", "*");
        let mut grants = GrantStore::default();
        grants.approve(&run(config.path()).plugins[0]);
        assert_eq!(
            grants.status(&run(config.path()).plugins[0]),
            GrantStatus::Approved
        );

        fs::create_dir(dir.join("lib")).unwrap();
        fs::write(dir.join("lib/extra.js"), "1").unwrap();
        assert_eq!(
            grants.status(&run(config.path()).plugins[0]),
            GrantStatus::ContentChanged
        );
    }

    #[test]
    fn rejects_oversized_plugins() {
        let config = tempfile::tempdir().unwrap();
        let dir = install(&config.path().join("plugins"), ID, "1.0.0", "*");
        let file = fs::File::create(dir.join("big.bin")).unwrap();
        file.set_len(MAX_TOTAL_BYTES).unwrap();
        let report = run(config.path());
        assert_eq!(report.plugins, []);
        assert_eq!(report.rejected[0].reason, "the plugin is too large");
    }

    #[test]
    fn rejects_a_missing_entry() {
        let config = tempfile::tempdir().unwrap();
        let dir = install(&config.path().join("plugins"), ID, "1.0.0", "*");
        let text = fs::read_to_string(dir.join(MANIFEST_FILE)).unwrap();
        for (extra, entry) in [
            (
                r#""process":{"runtime":"deno","entry":"main.ts"}"#,
                "main.ts",
            ),
            (
                r#""capabilities":["ui:tab"],"contributes":{"tabs":[{"id":"a","title":"A","entry":"ui/a.html"}]}"#,
                "ui/a.html",
            ),
            (
                r#""capabilities":["ui:companion"],"contributes":{"companions":[{"id":"a","renderer":"sprite","entry":"a.json"}]}"#,
                "a.json",
            ),
        ] {
            let json = text.replacen('{', &format!("{{{extra},"), 1);
            fs::write(dir.join(MANIFEST_FILE), json).unwrap();
            let report = run(config.path());
            assert_eq!(report.plugins, []);
            assert_eq!(report.rejected[0].reason, format!("{entry} is missing"));

            let file = dir.join(entry);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "").unwrap();
            assert_eq!(run(config.path()).plugins.len(), 1, "{entry}");
        }
    }

    #[test]
    fn rejects_deno_plugins_that_import_files_outside_the_folder() {
        let config = tempfile::tempdir().unwrap();
        let dir = install(&config.path().join("plugins"), ID, "1.0.0", "*");
        let text = fs::read_to_string(dir.join(MANIFEST_FILE)).unwrap();
        let runtime = |name: &str| {
            let extra = format!(
                r#""process":{{"runtime":"{name}","entry":"src/main.ts"}},
                    "capabilities":["process:unsandboxed"]"#
            );
            let json = text.replacen('{', &format!("{{{extra},"), 1);
            fs::write(dir.join(MANIFEST_FILE), json).unwrap();
        };
        runtime("deno");
        fs::create_dir(dir.join("src")).unwrap();
        fs::write(dir.join("src/main.ts"), "import '../lib.ts';").unwrap();
        fs::write(dir.join("lib.ts"), "export {};").unwrap();
        // A script of a tab is not a module of the process.
        fs::write(dir.join("page.js"), "import '/shared.js';").unwrap();
        assert_eq!(run(config.path()).rejected, []);

        // The file exists, so Deno would load it.
        fs::write(dir.parent().unwrap().join("outside.ts"), "").unwrap();
        fs::write(dir.join("lib.ts"), "\nexport * from '../outside.ts';").unwrap();
        let report = run(config.path());
        assert_eq!(report.plugins, []);
        assert_eq!(
            report.rejected[0].reason,
            r#"lib.ts:2 imports "../outside.ts", which is outside the plugin folder"#
        );

        // The other runtimes can read any file anyway, which their permission says.
        runtime("node");
        assert_eq!(run(config.path()).plugins.len(), 1);
    }

    #[test]
    fn limits_the_number_of_files() {
        let config = tempfile::tempdir().unwrap();
        let dir = install(&config.path().join("plugins"), ID, "1.0.0", "*");
        // The manifest is one of the entries.
        for i in 1..MAX_ENTRIES {
            fs::write(dir.join(format!("f{i}")), "").unwrap();
        }
        assert_eq!(run(config.path()).plugins.len(), 1);
        fs::write(dir.join("one-more"), "").unwrap();
        let report = run(config.path());
        assert_eq!(report.plugins, []);
        assert_eq!(report.rejected[0].reason, "too many files");
    }

    #[test]
    fn limits_the_folder_depth() {
        let config = tempfile::tempdir().unwrap();
        let dir = install(&config.path().join("plugins"), ID, "1.0.0", "*");
        let deepest = dir.join(["d"; MAX_DEPTH].join("/"));
        fs::create_dir_all(&deepest).unwrap();
        assert_eq!(run(config.path()).plugins.len(), 1);
        fs::create_dir(deepest.join("d")).unwrap();
        let report = run(config.path());
        assert_eq!(report.plugins, []);
        assert_eq!(report.rejected[0].reason, "folders are nested too deeply");
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symbolic_links_at_every_level() {
        use std::os::unix::fs::symlink;

        let repo = tempfile::tempdir().unwrap();
        let outside = install(repo.path(), ID, "1.0.0", "*");

        // A linked version folder, id folder and plugins folder.
        for (link, target) in [
            (format!("plugins/{ID}/1.0.0"), outside.clone()),
            (format!("plugins/{ID}"), repo.path().join(ID)),
            ("plugins".to_string(), repo.path().to_path_buf()),
        ] {
            let config = tempfile::tempdir().unwrap();
            let link = config.path().join(link);
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            symlink(target, &link).unwrap();
            let report = run(config.path());
            assert_eq!(report.plugins, [], "{}", link.display());
            assert_eq!(report.rejected.len(), 1, "{}", link.display());
        }

        // A linked file inside an installed plugin.
        let config = tempfile::tempdir().unwrap();
        let dir = install(&config.path().join("plugins"), ID, "1.0.0", "*");
        symlink(outside.join(MANIFEST_FILE), dir.join("linked")).unwrap();
        assert_eq!(run(config.path()).plugins, []);
    }
}

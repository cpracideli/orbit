//! Updates of plugins installed from GitHub.
//!
//! Nothing here happens on its own: the caller asks for each step. [`installed`] says which
//! plugins can be updated, [`Source::newer`] looks for a release, [`prepare`] downloads and
//! checks it like a new install, and [`apply`] replaces the installed version. The caller must
//! show the prepared plugin and get an explicit approval before [`apply`].

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use semver::Version;

use crate::archive::{self, refuse_in_safe_mode, Unpacked};
use crate::github::{Http, Newer, Source};
use crate::grants::GrantStatus;
use crate::safe_mode::SafeModeReason;
use crate::scan::{inspect, scan, Plugin, Rejected};
use crate::store;

/// The version of a plugin that an update would replace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub plugin: Plugin,
    /// Whether this version is approved.
    pub enabled: bool,
    /// Where it came from, or why it cannot be updated.
    pub source: Result<Source, String>,
}

/// A downloaded and checked update, not installed yet. Dropping it deletes its files.
#[derive(Debug)]
pub struct Update {
    /// What the user has to review.
    pub plugin: Plugin,
    /// Where it came from, for the person who reviews it.
    pub origin: String,
    /// Whether GitHub published the SHA-256 the archive was checked against.
    pub verified: bool,
    source: Source,
    unpacked: Unpacked,
}

impl Update {
    /// Lowercase hexadecimal SHA-256 of the zip file.
    pub fn archive_sha256(&self) -> &str {
        self.unpacked.sha256()
    }
}

fn version(plugin: &Plugin) -> Option<Version> {
    Version::parse(&plugin.manifest.version).ok()
}

/// One entry per installed plugin id, sorted: the approved version, or else the highest one.
/// Folders that could not be read are returned too.
pub fn installed(
    config_dir: &Path,
    orbit: &Version,
    safe_mode: Option<SafeModeReason>,
) -> Result<(Vec<Installed>, Vec<Rejected>), String> {
    refuse_in_safe_mode(safe_mode)?;
    let grants = store::load_grants(config_dir)?;
    let report = scan(config_dir, orbit, None);
    let mut found: Vec<Installed> = Vec::new();
    for plugin in report.plugins {
        let enabled = grants.status(&plugin) == GrantStatus::Approved;
        let candidate = Installed {
            source: store::source_of(config_dir, &plugin),
            enabled,
            plugin,
        };
        match found.last_mut() {
            Some(last) if last.plugin.manifest.id == candidate.plugin.manifest.id => {
                let rank = |i: &Installed| (i.enabled, version(&i.plugin));
                if rank(&candidate) > rank(last) {
                    *last = candidate;
                }
            }
            _ => found.push(candidate),
        }
    }
    Ok((found, report.rejected))
}

/// Downloads `newer` and applies every check of a new install to it. It must also be the same
/// plugin, in the version its tag announced and above the installed one. Blocking.
pub fn prepare(
    config_dir: &Path,
    installed: &Installed,
    newer: &Newer,
    http: &dyn Http,
    orbit: &Version,
    safe_mode: Option<SafeModeReason>,
) -> Result<Update, String> {
    let download = newer.source.download(http, safe_mode)?;
    let expected = download.published_sha256.as_deref();
    let unpacked = archive::unpack(config_dir, &download.bytes, expected, safe_mode)?;
    let plugin = inspect(unpacked.dir(), orbit)?;
    check(&installed.plugin, &plugin)?;
    if plugin.manifest.version != newer.version.to_string() {
        return Err(format!(
            "the release is tagged {} but has version {}",
            newer.version, plugin.manifest.version
        ));
    }
    Ok(Update {
        plugin,
        origin: download.origin,
        verified: download.published_sha256.is_some(),
        source: newer.source.clone(),
        unpacked,
    })
}

/// Refuses another plugin, and a version that is not higher.
fn check(old: &Plugin, new: &Plugin) -> Result<(), String> {
    if new.manifest.id != old.manifest.id {
        return Err(format!(
            "the release has another plugin: {}",
            new.manifest.id
        ));
    }
    let order = version(new)
        .zip(version(old))
        .map(|(new, old)| new.cmp_precedence(&old));
    if order != Some(Ordering::Greater) {
        return Err(format!(
            "the release has version {}, which is not newer",
            new.manifest.version
        ));
    }
    Ok(())
}

/// Installs an update the user approved.
///
/// An enabled plugin stays enabled, with what the new version asks for, and a disabled one
/// stays disabled. The previous version keeps its files, without an approval. On any error it
/// is left as it was. Data the plugin stored is not touched.
pub fn apply(
    config_dir: &Path,
    installed: &Installed,
    update: &Update,
    orbit: &Version,
    safe_mode: Option<SafeModeReason>,
) -> Result<PathBuf, String> {
    refuse_in_safe_mode(safe_mode)?;
    check(&installed.plugin, &update.plugin)?;
    store::update(
        config_dir,
        update.unpacked.dir(),
        &update.plugin,
        &installed.plugin,
        installed.enabled,
        &update.source,
        orbit,
    )
}

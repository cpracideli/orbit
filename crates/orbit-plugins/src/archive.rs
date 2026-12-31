//! Unpacks a plugin zip file into a private staging folder.
//!
//! The archive is untrusted. It is read strictly from its central directory, and anything
//! unusual is refused instead of guessed: unsafe or duplicate names, links, special files,
//! encryption, zip64, data that does not match its declared size or CRC, and archives over the
//! limits of an installed plugin. Every name is checked before the first file is written.
//! Nothing is run, enabled or approved here: the unpacked folder still goes through
//! [`crate::inspect`], the user's review and [`crate::store::install`].

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use flate2::read::DeflateDecoder;
use flate2::Crc;
use sha2::{Digest, Sha256};

use crate::manifest::{is_safe_path, MANIFEST_FILE};
use crate::safe_mode::SafeModeReason;
use crate::scan::{MAX_DEPTH, MAX_ENTRIES, MAX_TOTAL_BYTES};
use crate::store::{ensure_dir, real_dir, require_absolute, STAGING_DIR};

/// Largest zip file that is read or downloaded.
pub const MAX_ARCHIVE_BYTES: u64 = MAX_TOTAL_BYTES;
const UNPACK_PREFIX: &str = "unpack-";
/// Folders left by an interrupted install are deleted after this long.
const STALE: Duration = Duration::from_secs(24 * 60 * 60);

const END_SIGNATURE: &[u8] = b"PK\x05\x06";
const CENTRAL_SIGNATURE: &[u8] = b"PK\x01\x02";
const LOCAL_SIGNATURE: &[u8] = b"PK\x03\x04";
const END_LEN: usize = 22;
const CENTRAL_LEN: usize = 46;
const LOCAL_LEN: usize = 30;

const FLAG_UTF8: u16 = 1 << 11;
/// The local header may leave the CRC and sizes as zero: they follow the data.
const FLAG_DESCRIPTOR: u16 = 1 << 3;
/// Encryption, patch data, strong encryption and masked headers.
const FLAGS_REFUSED: u16 = 1 | 1 << 5 | 1 << 6 | 1 << 13;

/// An unpacked archive. Its folder is deleted when this is dropped.
#[derive(Debug)]
pub struct Unpacked {
    dir: PathBuf,
    sha256: String,
}

impl Unpacked {
    /// The folder with `plugin.json`, ready for [`crate::inspect`].
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Lowercase hexadecimal SHA-256 of the zip file.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
}

impl Drop for Unpacked {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
        if let Some(staging) = self.dir.parent() {
            // Only succeeds when no other install is using it.
            let _ = fs::remove_dir(staging);
        }
    }
}

/// Parses a SHA-256 typed by a person or published by GitHub, with or without `sha256:`.
pub fn parse_sha256(text: &str) -> Result<String, String> {
    let text = text.trim();
    let hex = text.strip_prefix("sha256:").unwrap_or(text);
    if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(hex.to_ascii_lowercase())
    } else {
        Err("a SHA-256 has 64 hexadecimal digits".into())
    }
}

/// Reads a local zip file, up to [`MAX_ARCHIVE_BYTES`].
pub fn read_file(path: &Path, safe_mode: Option<SafeModeReason>) -> Result<Vec<u8>, String> {
    refuse_in_safe_mode(safe_mode)?;
    let failed = |e: io::Error| format!("{}: {e}", path.display());
    // Checked before opening, so that a pipe does not block.
    if !fs::metadata(path).map_err(failed)?.is_file() {
        return Err(format!("{} is not a file", path.display()));
    }
    read_capped(fs::File::open(path).map_err(failed)?, MAX_ARCHIVE_BYTES)
}

pub(crate) fn read_capped(reader: impl Read, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(format!("larger than the limit of {limit} bytes"));
    }
    Ok(bytes)
}

pub(crate) fn refuse_in_safe_mode(safe_mode: Option<SafeModeReason>) -> Result<(), String> {
    match safe_mode {
        Some(_) => Err("Safe Mode is on: plugins cannot be installed".into()),
        None => Ok(()),
    }
}

/// Verifies the SHA-256 of `archive`, when one is expected, and unpacks it in `config_dir`.
///
/// `plugin.json` must be at the top of the archive or inside its only top-level folder.
pub fn unpack(
    config_dir: &Path,
    archive: &[u8],
    expected_sha256: Option<&str>,
    safe_mode: Option<SafeModeReason>,
) -> Result<Unpacked, String> {
    refuse_in_safe_mode(safe_mode)?;
    require_absolute(config_dir)?;
    if archive.len() as u64 > MAX_ARCHIVE_BYTES {
        return Err("the archive is too large".into());
    }
    let sha256: String = Sha256::digest(archive)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if let Some(expected) = expected_sha256 {
        let expected = parse_sha256(expected)?;
        if expected != sha256 {
            return Err(format!(
                "the SHA-256 does not match: expected {expected}, got {sha256}"
            ));
        }
    }
    let entries = plan(read_directory(archive)?)?;

    ensure_dir(config_dir)?;
    let staging = config_dir.join(STAGING_DIR);
    ensure_dir(&staging)?;
    remove_stale(&staging);
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = staging.join(format!("{UNPACK_PREFIX}{}-{seq}", std::process::id()));
    if real_dir(&dir)? {
        // Left by an earlier process that had the same number.
        fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    create_private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // From here on a failure deletes the folder.
    let unpacked = Unpacked { dir, sha256 };
    for entry in &entries {
        write_entry(archive, entry, &unpacked.dir).map_err(|e| format!("{:?}: {e}", entry.name))?;
    }
    Ok(unpacked)
}

fn create_private_dir(dir: &Path) -> io::Result<()> {
    #[allow(unused_mut)]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

fn remove_stale(staging: &Path) {
    for entry in fs::read_dir(staging).into_iter().flatten().flatten() {
        let ours = entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with(UNPACK_PREFIX));
        // Not following links: a link is not a folder here.
        let old = entry.metadata().is_ok_and(|m| {
            m.is_dir()
                && m.modified()
                    .is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|d| d > STALE))
        });
        if ours && old {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

#[derive(Debug)]
struct Entry {
    /// Path with forward slashes. Folders have no trailing slash.
    name: String,
    folder: bool,
    executable: bool,
    deflated: bool,
    crc: u32,
    packed: usize,
    size: u64,
    /// Where the local header starts.
    offset: usize,
    /// Where the compressed data starts.
    data: usize,
}

fn slice(bytes: &[u8], start: usize, len: usize) -> Result<&[u8], String> {
    start
        .checked_add(len)
        .and_then(|end| bytes.get(start..end))
        .ok_or_else(|| "the zip file is damaged".into())
}

/// `bytes` is a header whose full length was already checked.
fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// Reads and checks every entry of the central directory.
fn read_directory(zip: &[u8]) -> Result<Vec<Entry>, String> {
    // The end record is last, followed only by its comment.
    let last = zip.len().checked_sub(END_LEN).ok_or("not a zip file")?;
    let end = (last.saturating_sub(usize::from(u16::MAX))..=last)
        .rev()
        .find(|&at| {
            zip[at..].starts_with(END_SIGNATURE) && usize::from(u16_at(&zip[at..], 20)) == last - at
        })
        .ok_or("not a zip file")?;
    let record = &zip[end..];
    let count = u16_at(record, 10);
    if u16_at(record, 4) != 0 || u16_at(record, 6) != 0 || u16_at(record, 8) != count {
        return Err("zip files split in parts are not supported".into());
    }
    if usize::from(count) > MAX_ENTRIES {
        return Err("too many files".into());
    }
    let mut at = u32_at(record, 16) as usize;
    // Also refuses zip64 and data hidden before or after the directory.
    if at.checked_add(u32_at(record, 12) as usize) != Some(end) {
        return Err("the zip file is damaged or uses zip64".into());
    }
    let start = at;
    let directory = &zip[..end];
    let mut entries = Vec::new();
    let mut total = 0u64;
    for _ in 0..count {
        let header = slice(directory, at, CENTRAL_LEN)?;
        if !header.starts_with(CENTRAL_SIGNATURE) {
            return Err("the zip file is damaged".into());
        }
        let name_len = usize::from(u16_at(header, 28));
        let name = slice(directory, at + CENTRAL_LEN, name_len)?;
        let entry = read_entry(zip, header, name)?;
        total += entry.size;
        if total > MAX_TOTAL_BYTES {
            return Err("the plugin is too large".into());
        }
        entries.push(entry);
        at += CENTRAL_LEN
            + name_len
            + usize::from(u16_at(header, 30))
            + usize::from(u16_at(header, 32));
    }
    if at != end {
        return Err("the zip file is damaged".into());
    }
    // Entries that share bytes, or reach into the directory, read differently elsewhere.
    let mut ranges: Vec<_> = entries
        .iter()
        .map(|e| (e.offset, e.data + e.packed))
        .collect();
    ranges.sort_unstable();
    let starts = ranges.iter().skip(1).map(|r| r.0).chain([start]);
    if ranges
        .iter()
        .zip(starts)
        .any(|(range, next)| range.1 > next)
    {
        return Err("the zip file has overlapping entries".into());
    }
    Ok(entries)
}

fn read_entry(zip: &[u8], header: &[u8], raw_name: &[u8]) -> Result<Entry, String> {
    let flags = u16_at(header, 8);
    let name = std::str::from_utf8(raw_name)
        .ok()
        .filter(|n| n.is_ascii() || flags & FLAG_UTF8 != 0)
        .ok_or("a file name is not UTF-8")?;
    let fail = |reason: &str| Err(format!("{name:?}: {reason}"));
    if flags & FLAGS_REFUSED != 0 {
        return fail("encrypted entries are not supported");
    }
    let method = u16_at(header, 10);
    if method != 0 && method != 8 {
        return fail("unsupported compression method");
    }
    let (path, slash) = match name.strip_suffix('/') {
        Some(path) => (path, true),
        None => (name, false),
    };
    // Refuses `..`, absolute paths, drives, backslashes and names Windows reserves.
    if !is_safe_path(path) {
        return fail("unsafe path");
    }
    let mode = u32_at(header, 38) >> 16;
    let folder = match mode & 0o170_000 {
        0 => slash,
        0o040_000 if slash => true,
        0o100_000 if !slash => false,
        0o120_000 => return fail("links are not allowed"),
        _ => return fail("special files are not allowed"),
    };
    let packed = u32_at(header, 20) as usize;
    let size = u64::from(u32_at(header, 24));
    if folder && size != 0 {
        return fail("a folder has content");
    }
    let offset = u32_at(header, 42) as usize;
    let local = slice(zip, offset, LOCAL_LEN)?;
    let name_len = usize::from(u16_at(local, 26));
    // The CRC, packed size and size, in the same order in both headers.
    let same_content = [0, 4, 8].iter().all(|field| {
        let value = u32_at(local, 14 + field);
        value == u32_at(header, 16 + field) || (value == 0 && flags & FLAG_DESCRIPTOR != 0)
    });
    // A reader that trusts the local header must see the same file.
    if !local.starts_with(LOCAL_SIGNATURE)
        || u16_at(local, 6) != flags
        || u16_at(local, 8) != method
        || !same_content
        || slice(zip, offset + LOCAL_LEN, name_len)? != raw_name
    {
        return fail("the two headers of the entry differ");
    }
    let data = offset + LOCAL_LEN + name_len + usize::from(u16_at(local, 28));
    slice(zip, data, packed)?;
    Ok(Entry {
        name: path.to_string(),
        folder,
        executable: mode & 0o100 != 0,
        deflated: method == 8,
        crc: u32_at(header, 16),
        packed,
        size,
        offset,
        data,
    })
}

/// Drops a wrapping folder and refuses names that would collide on any platform.
fn plan(mut entries: Vec<Entry>) -> Result<Vec<Entry>, String> {
    if !entries.iter().any(|e| e.name == MANIFEST_FILE) {
        let missing = || format!("{MANIFEST_FILE} is missing");
        let first = entries.first().ok_or_else(missing)?;
        let top = first.name.split('/').next().unwrap_or_default().to_string();
        let prefix = format!("{top}/");
        entries.retain(|e| !(e.folder && e.name == top));
        for entry in &mut entries {
            entry.name = entry
                .name
                .strip_prefix(&prefix)
                .ok_or_else(missing)?
                .to_string();
        }
        if !entries.iter().any(|e| e.name == MANIFEST_FILE) {
            return Err(missing());
        }
    }
    // Lowercase path -> (path as written, is a folder, has its own entry).
    let mut seen: BTreeMap<String, (&str, bool, bool)> = BTreeMap::new();
    for entry in &entries {
        let duplicate = || format!("{:?}: duplicate entry", entry.name);
        if entry.name.matches('/').count() > MAX_DEPTH {
            return Err("folders are nested too deeply".into());
        }
        for (at, _) in entry.name.match_indices('/') {
            let parent = &entry.name[..at];
            let known = seen
                .entry(parent.to_lowercase())
                .or_insert((parent, true, false));
            if known.0 != parent || !known.1 {
                return Err(duplicate());
            }
        }
        let known =
            seen.entry(entry.name.to_lowercase())
                .or_insert((&entry.name, entry.folder, false));
        if known.0 != entry.name || known.1 != entry.folder || known.2 {
            return Err(duplicate());
        }
        known.2 = true;
        // Counts the folders that have no entry of their own.
        if seen.len() > MAX_ENTRIES {
            return Err("too many files".into());
        }
    }
    Ok(entries)
}

fn write_entry(zip: &[u8], entry: &Entry, root: &Path) -> Result<(), String> {
    let target = root.join(&entry.name);
    let folder = if entry.folder {
        Some(target.as_path())
    } else {
        target.parent()
    };
    if let Some(folder) = folder {
        fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    if entry.folder {
        return Ok(());
    }
    let packed = slice(zip, entry.data, entry.packed)?;
    let mut content = Vec::new();
    // One byte more than declared is enough to notice a lie.
    let limit = entry.size + 1;
    let used = if entry.deflated {
        let mut decoder = DeflateDecoder::new(packed).take(limit);
        decoder
            .read_to_end(&mut content)
            .map_err(|e| e.to_string())?;
        decoder.get_ref().total_in()
    } else {
        packed
            .take(limit)
            .read_to_end(&mut content)
            .map_err(|e| e.to_string())? as u64
    };
    let mut crc = Crc::new();
    crc.update(&content);
    // `used` also refuses data hidden after the end of the compressed stream.
    if content.len() as u64 != entry.size || crc.sum() != entry.crc || used != entry.packed as u64 {
        return Err("the content does not match its size or checksum".into());
    }
    let mut options = fs::OpenOptions::new();
    // Never writes over a file, or through a link.
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(
        &mut options,
        if entry.executable { 0o755 } else { 0o644 },
    );
    #[cfg(not(unix))]
    let _ = entry.executable;
    options
        .open(&target)
        .and_then(|mut file| file.write_all(&content))
        .map_err(|e| e.to_string())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::grants::GrantStatus;
    use crate::{inspect, scan, store};
    use semver::Version;

    const FILE: u32 = 0o100_644;

    #[derive(Clone)]
    pub(crate) struct Item {
        name: String,
        content: Vec<u8>,
        mode: u32,
        flags: u16,
        deflate: bool,
        /// Declared size, when it is a lie.
        size: Option<u32>,
        local_name: Option<String>,
    }

    pub(crate) fn item(name: &str, content: &str) -> Item {
        Item {
            name: name.into(),
            content: content.into(),
            mode: FILE,
            flags: 0,
            deflate: true,
            size: None,
            local_name: None,
        }
    }

    pub(crate) fn manifest(version: &str, capabilities: &str) -> Item {
        let json = format!(
            r#"{{"schemaVersion":1,"id":"dev.example.a","name":"A","version":"{version}",
                "engines":{{"orbit":"*","pluginApi":"1"}},"capabilities":{capabilities}}}"#
        );
        item(MANIFEST_FILE, &json)
    }

    pub(crate) fn zip(items: &[Item]) -> Vec<u8> {
        let (mut out, mut central) = (Vec::new(), Vec::new());
        for item in items {
            let mut crc = Crc::new();
            crc.update(&item.content);
            let packed = if item.deflate {
                let level = flate2::Compression::default();
                let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), level);
                encoder.write_all(&item.content).unwrap();
                encoder.finish().unwrap()
            } else {
                item.content.clone()
            };
            let offset = out.len() as u32;
            // From the flags to the uncompressed size: the same in both headers.
            let mut common = Vec::new();
            common.extend(item.flags.to_le_bytes());
            common.extend((if item.deflate { 8u16 } else { 0 }).to_le_bytes());
            common.extend([0; 4]);
            common.extend(crc.sum().to_le_bytes());
            common.extend((packed.len() as u32).to_le_bytes());
            let size = item.size.unwrap_or(item.content.len() as u32);
            common.extend(size.to_le_bytes());

            let local_name = item.local_name.as_ref().unwrap_or(&item.name);
            out.extend(LOCAL_SIGNATURE);
            out.extend(20u16.to_le_bytes());
            out.extend(&common);
            out.extend((local_name.len() as u16).to_le_bytes());
            out.extend([0; 2]);
            out.extend(local_name.as_bytes());
            out.extend(packed);

            central.extend(CENTRAL_SIGNATURE);
            central.extend([20, 3, 20, 0]);
            central.extend(&common);
            central.extend((item.name.len() as u16).to_le_bytes());
            central.extend([0; 8]);
            central.extend((item.mode << 16).to_le_bytes());
            central.extend(offset.to_le_bytes());
            central.extend(item.name.as_bytes());
        }
        let start = out.len() as u32;
        out.extend(&central);
        out.extend(END_SIGNATURE);
        out.extend([0; 4]);
        out.extend((items.len() as u16).to_le_bytes());
        out.extend((items.len() as u16).to_le_bytes());
        out.extend((central.len() as u32).to_le_bytes());
        out.extend(start.to_le_bytes());
        out.extend([0; 2]);
        out
    }

    fn orbit() -> Version {
        Version::new(0, 128, 0)
    }

    /// Unpacks a valid manifest plus `extra`, and checks that a refusal leaves nothing behind.
    fn refused(extra: &[Item]) -> String {
        let mut items = vec![manifest("1.0.0", "[]")];
        items.extend_from_slice(extra);
        refused_bytes(&zip(&items))
    }

    fn refused_bytes(bytes: &[u8]) -> String {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("config");
        let error = unpack(&config, bytes, None, None).unwrap_err();
        assert!(!config.join(STAGING_DIR).exists(), "{error}");
        assert!(fs::read_dir(root.path()).unwrap().count() <= 1, "{error}");
        error
    }

    #[test]
    fn unpacks_reviews_and_installs() {
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        let mut tool = item("bin/tool", "run");
        tool.mode = 0o104_755;
        tool.deflate = false;
        let mut folder = item("bin/", "");
        folder.mode = 0o040_755;
        folder.deflate = false;
        let bytes = zip(&[manifest("1.0.0", r#"["storage"]"#), folder, tool]);

        let unpacked = unpack(config, &bytes, None, None).unwrap();
        let sha256 = unpacked.sha256().to_string();
        let dir = unpacked.dir().to_path_buf();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &str| fs::metadata(dir.join(p)).unwrap().permissions().mode();
            // Executable, but never setuid.
            assert_eq!(mode("bin/tool") & 0o7100, 0o100);
            assert_eq!(mode(MANIFEST_FILE) & 0o7111, 0);
        }
        // Unpacking alone installs and approves nothing.
        assert_eq!(scan(config, &orbit(), None).plugins, []);
        assert!(!config.join(store::GRANTS_FILE).exists());

        let plugin = inspect(&dir, &orbit()).unwrap();
        store::install(config, &dir, &plugin, &orbit()).unwrap();
        drop(unpacked);
        assert!(!config.join(STAGING_DIR).exists());
        let installed = scan(config, &orbit(), None).plugins;
        assert_eq!(installed[0].sha256, plugin.sha256);

        // The hash is checked in any case, with or without the prefix.
        let upper = format!("sha256:{}", sha256.to_uppercase());
        assert!(unpack(config, &bytes, Some(&upper), None).is_ok());
    }

    #[test]
    fn a_new_version_is_not_approved_by_the_old_one() {
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        let install = |version: &str, capabilities: &str| {
            let bytes = zip(&[manifest(version, capabilities)]);
            let unpacked = unpack(config, &bytes, None, None).unwrap();
            let plugin = inspect(unpacked.dir(), &orbit()).unwrap();
            let before = store::load_grants(config).unwrap().status(&plugin);
            store::install(config, unpacked.dir(), &plugin, &orbit()).unwrap();
            before
        };
        install("1.0.0", "[]");
        assert_ne!(install("2.0.0", r#"["storage"]"#), GrantStatus::Approved);
        let grants = store::load_grants(config).unwrap();
        let plugins = scan(config, &orbit(), None).plugins;
        let status: Vec<_> = plugins.iter().map(|p| grants.status(p)).collect();
        assert_eq!(status, [GrantStatus::NotApproved, GrantStatus::Approved]);
    }

    #[test]
    fn accepts_one_wrapping_folder() {
        let config = tempfile::tempdir().unwrap();
        let mut wrapped = manifest("1.0.0", "[]");
        wrapped.name = "repo-abc/plugin.json".into();
        let mut folder = item("repo-abc/", "");
        folder.mode = 0;
        folder.deflate = false;
        let inner = item("repo-abc/lib/a.js", "1");
        let bytes = zip(&[folder, wrapped.clone(), inner]);
        let unpacked = unpack(config.path(), &bytes, None, None).unwrap();
        assert!(inspect(unpacked.dir(), &orbit()).is_ok());
        assert!(unpacked.dir().join("lib/a.js").is_file());

        for items in [
            vec![wrapped.clone(), item("other/a.js", "1")],
            vec![item("a.js", "1")],
            vec![],
        ] {
            assert!(refused_bytes(&zip(&items)).contains("missing"));
        }
    }

    #[test]
    fn refuses_a_wrong_hash_before_unpacking() {
        let config = tempfile::tempdir().unwrap();
        let bytes = zip(&[manifest("1.0.0", "[]")]);
        let wrong = "0".repeat(64);
        let error = unpack(config.path(), &bytes, Some(&wrong), None).unwrap_err();
        assert!(error.contains("does not match"), "{error}");
        for bad in ["", "abc", &"g".repeat(64)] {
            assert!(unpack(config.path(), &bytes, Some(bad), None).is_err());
        }
        assert_eq!(fs::read_dir(config.path()).unwrap().count(), 0);
    }

    #[test]
    fn refuses_safe_mode() {
        let config = tempfile::tempdir().unwrap();
        let bytes = zip(&[manifest("1.0.0", "[]")]);
        let path = config.path().join("a.zip");
        fs::write(&path, &bytes).unwrap();
        let safe = Some(SafeModeReason::Flag);
        assert!(unpack(config.path(), &bytes, None, safe).is_err());
        assert!(read_file(&path, safe).is_err());
        assert_eq!(read_file(&path, None).unwrap(), bytes);
        assert!(!config.path().join(STAGING_DIR).exists());
    }

    #[test]
    fn refuses_unsafe_paths() {
        for name in [
            "../evil",
            "a/../../evil",
            "a/..",
            "/evil",
            "//host/evil",
            "C:/evil",
            "C:evil",
            "..\\evil",
            "a\\b",
            "./a",
            "a//b",
            "",
            "/",
            "nul",
            "a/CON.txt",
            "a. ",
            "a\0b",
        ] {
            let error = refused(&[item(name, "x")]);
            assert!(error.contains("unsafe path"), "{name:?}: {error}");
        }
    }

    #[test]
    fn refuses_links_and_special_files() {
        let mut entry = item("link", "/etc/passwd");
        entry.mode = 0o120_777;
        assert!(refused(&[entry.clone()]).contains("links"));
        for mode in [0o010_644, 0o020_644, 0o060_644, 0o140_644, 0o040_755] {
            entry.mode = mode;
            assert!(refused(&[entry.clone()]).contains("special"), "{mode:o}");
        }
    }

    #[test]
    fn refuses_duplicate_and_colliding_entries() {
        for names in [
            ["a", "a"],
            ["a", "A"],
            ["lib/a", "LIB/b"],
            ["a", "a/b"],
            ["a/b", "a"],
        ] {
            let error = refused(&names.map(|n| item(n, "x")));
            assert!(error.contains("duplicate"), "{names:?}: {error}");
        }
        let error = refused(&[manifest("2.0.0", "[]")]);
        assert!(error.contains("duplicate"), "{error}");
    }

    #[test]
    fn refuses_archives_over_the_limits() {
        let many: Vec<_> = (0..MAX_ENTRIES)
            .map(|n| item(&format!("f{n}"), ""))
            .collect();
        assert!(refused(&many).contains("too many"));
        // Fewer entries, but too many folders.
        let folders: Vec<_> = (0..MAX_ENTRIES / 2)
            .map(|n| item(&format!("d{n}/f"), ""))
            .collect();
        assert!(refused(&folders).contains("too many"));

        let deep = format!("{}f", "d/".repeat(MAX_DEPTH + 1));
        assert!(refused(&[item(&deep, "x")]).contains("deeply"));

        let mut big = item("big", "x");
        big.size = Some(MAX_TOTAL_BYTES as u32 + 1);
        assert!(refused(&[big.clone()]).contains("too large"));
        // The limit is for all the files together.
        big.size = Some(MAX_TOTAL_BYTES as u32 / 2 + 1);
        let mut other = big.clone();
        other.name = "other".into();
        assert!(refused(&[big, other]).contains("too large"));

        assert!(read_capped(&[0u8; 9][..], 8).is_err());
        assert_eq!(read_capped(&[0u8; 8][..], 8).unwrap().len(), 8);
    }

    #[test]
    fn refuses_content_that_does_not_match_its_headers() {
        // A bomb: more content than declared.
        for size in [10, 200_000] {
            let mut entry = item("a", &"x".repeat(100_000));
            entry.size = Some(size);
            assert!(refused(&[entry.clone()]).contains("does not match"));
            entry.deflate = false;
            assert!(refused(&[entry]).contains("does not match"));
        }
        let mut stored = item("a", "content");
        stored.deflate = false;
        let mut bytes = zip(&[manifest("1.0.0", "[]"), stored]);
        let at = bytes.windows(7).position(|w| w == b"content").unwrap();
        bytes[at] = b'C';
        assert!(refused_bytes(&bytes).contains("does not match"));

        let mut entry = item("a", "x");
        entry.local_name = Some("b".into());
        assert!(refused(&[entry]).contains("headers"));
    }

    /// Where the local and central headers of the last entry start.
    fn last_headers(bytes: &[u8]) -> (usize, usize) {
        let last = |signature: &[u8]| {
            let mut windows = bytes.windows(4);
            windows.rposition(|w| w == signature).unwrap()
        };
        (last(LOCAL_SIGNATURE), last(CENTRAL_SIGNATURE))
    }

    #[test]
    fn refuses_a_local_header_that_describes_another_file() {
        let good = zip(&[manifest("1.0.0", "[]"), item("a", "x")]);
        let (local, central) = last_headers(&good);
        // Flags, method, CRC, packed size and size.
        for field in [6, 8, 14, 18, 22] {
            let mut bytes = good.clone();
            bytes[local + field] ^= 2;
            let error = refused_bytes(&bytes);
            assert!(error.contains("headers"), "{field}: {error}");
        }
        // Zeros are fine only when both headers say that the values follow the data.
        let mut bytes = good.clone();
        bytes[local + 14..local + 26].fill(0);
        assert!(refused_bytes(&bytes).contains("headers"));
        bytes[local + 6] |= FLAG_DESCRIPTOR as u8;
        bytes[central + 8] |= FLAG_DESCRIPTOR as u8;
        let config = tempfile::tempdir().unwrap();
        assert!(unpack(config.path(), &bytes, None, None).is_ok());
    }

    #[test]
    fn refuses_overlapping_entries_and_hidden_data() {
        // The data of "a" is a complete entry named "b".
        let inner = zip(&[item("b", "x")]);
        let inner = inner[..last_headers(&inner).1].to_vec();
        let mut outer = item("a", "");
        outer.deflate = false;
        outer.content = inner.clone();
        let mut bytes = zip(&[manifest("1.0.0", "[]"), outer, item("b", "x")]);
        let at = bytes.windows(inner.len()).position(|w| w == inner).unwrap();
        let (_, central) = last_headers(&bytes);
        bytes[central + 42..central + 46].copy_from_slice(&(at as u32).to_le_bytes());
        assert!(refused_bytes(&bytes).contains("overlapping"));

        // One more byte in the packed data than the compressed stream uses.
        let mut bytes = zip(&[manifest("1.0.0", "[]"), item("a", "x")]);
        let (local, central) = last_headers(&bytes);
        bytes[local + 18] += 1;
        bytes[central + 20] += 1;
        let end = bytes.len() - END_LEN;
        let start = u32_at(&bytes[end..], 16) + 1;
        bytes.insert(start as usize - 1, 0);
        let end = end + 1;
        bytes[end + 16..end + 20].copy_from_slice(&start.to_le_bytes());
        assert!(refused_bytes(&bytes).contains("does not match"));
    }

    #[test]
    fn refuses_encryption_unknown_encodings_and_damaged_files() {
        let mut entry = item("a", "x");
        entry.flags = 1;
        assert!(refused(&[entry]).contains("encrypted"));
        let mut entry = item("é", "x");
        assert!(refused(&[entry.clone()]).contains("UTF-8"));
        entry.flags = FLAG_UTF8;
        entry.name = "a\u{0}".into();
        assert!(refused(&[entry]).contains("unsafe path"));

        let good = zip(&[manifest("1.0.0", "[]"), item("a", "x")]);
        // No truncation or prefix is accepted, and none panics.
        for len in 0..good.len() {
            refused_bytes(&good[..len]);
        }
        let mut prefixed = b"#!/bin/sh\n".to_vec();
        prefixed.extend(&good);
        refused_bytes(&prefixed);
        // Any single damaged byte is either refused or harmless, never a panic.
        let config = tempfile::tempdir().unwrap();
        for at in 0..good.len() {
            let mut damaged = good.clone();
            damaged[at] ^= 0xff;
            let _ = unpack(config.path(), &damaged, None, None);
        }
        assert_eq!(fs::read_dir(config.path()).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_staging_folder_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let (config, outside) = (root.path().join("config"), root.path().join("outside"));
        fs::create_dir_all(&config).unwrap();
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, config.join(STAGING_DIR)).unwrap();
        let bytes = zip(&[manifest("1.0.0", "[]")]);
        assert!(unpack(&config, &bytes, None, None).is_err());
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    }
}

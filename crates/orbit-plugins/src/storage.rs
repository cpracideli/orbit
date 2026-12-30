//! Per-plugin JSON key and value storage.
//!
//! Each plugin has one file, `<config>/plugin-data/<id>/storage.json`, of at
//! most [`QUOTA_BYTES`]. Keys are entries of that JSON object and never become
//! paths. Every operation holds a per-plugin file lock, so threads and Orbit
//! processes cannot lose each other's writes, and a write replaces the file
//! atomically. Nothing here checks permissions: see
//! [`Supervisor::answer_storage`](crate::Supervisor::answer_storage).

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::manifest::is_valid_id;
use crate::rpc::RpcError;

/// Largest storage file of one plugin, keys and JSON syntax included.
pub const QUOTA_BYTES: usize = 5 * 1024 * 1024;
/// Largest value, serialized, so that it always fits in one message.
pub const MAX_VALUE_BYTES: usize = 512 * 1024;
pub const MAX_KEY_BYTES: usize = 128;
pub const MAX_KEYS: usize = 1000;
/// Deepest nesting of arrays and objects in a value.
pub const MAX_DEPTH: usize = 64;

/// JSON-RPC error code: the plugin may not use storage now.
pub const DENIED: i64 = -32001;
/// JSON-RPC error code: the write would exceed a limit.
pub const QUOTA_EXCEEDED: i64 = -32002;
const INVALID_PARAMS: i64 = -32602;
const METHOD_NOT_FOUND: i64 = -32601;
const INTERNAL: i64 = -32603;

const DATA_DIR: &str = "plugin-data";
const FILE: &str = "storage.json";
const TEMPORARY: &str = "storage.json.tmp";

type Entries = BTreeMap<String, Value>;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("invalid request: {0}")]
    Invalid(&'static str),
    #[error("storage quota exceeded: {0}")]
    Quota(&'static str),
    #[error("the plugin may not use storage")]
    Denied,
    #[error("unknown storage method")]
    UnknownMethod,
    /// The message may name local paths; it is not sent to plugins.
    #[error("{0}")]
    Io(String),
}

impl From<StorageError> for RpcError {
    fn from(error: StorageError) -> Self {
        let (code, message) = match &error {
            StorageError::Invalid(_) => (INVALID_PARAMS, error.to_string()),
            StorageError::Quota(_) => (QUOTA_EXCEEDED, error.to_string()),
            StorageError::Denied => (DENIED, error.to_string()),
            StorageError::UnknownMethod => (METHOD_NOT_FOUND, error.to_string()),
            StorageError::Io(_) => (INTERNAL, "storage is unavailable".to_string()),
        };
        Self {
            code,
            message,
            data: None,
        }
    }
}

/// A valid request.
enum Operation {
    Get(String),
    Set(String, Value),
    Delete(String),
    Keys,
}

fn parse(method: &str, params: Option<Value>) -> Result<Operation, StorageError> {
    let mut params = match params {
        Some(Value::Object(params)) => params,
        None => Default::default(),
        Some(_) => return Err(StorageError::Invalid("params must be an object")),
    };
    let value = params.remove("value");
    let raw_key = params.remove("key");
    let has_key = raw_key.is_some();
    if !params.is_empty() {
        return Err(StorageError::Invalid("unknown parameter"));
    }
    let key = || match raw_key {
        Some(Value::String(key)) if is_valid_key(&key) => Ok(key),
        _ => Err(StorageError::Invalid(
            "key must be 1 to 128 ASCII letters, digits, '.', '-', '_' or ':'",
        )),
    };
    match method {
        "storage.set" => {
            let key = key()?;
            let value = value.ok_or(StorageError::Invalid("value is missing"))?;
            if !within_depth(&value, MAX_DEPTH) {
                return Err(StorageError::Invalid("value is nested too deeply"));
            }
            if value.to_string().len() > MAX_VALUE_BYTES {
                return Err(StorageError::Quota("value is larger than 512 KiB"));
            }
            Ok(Operation::Set(key, value))
        }
        _ if value.is_some() => Err(StorageError::Invalid("unknown parameter")),
        "storage.get" => Ok(Operation::Get(key()?)),
        "storage.delete" => Ok(Operation::Delete(key()?)),
        "storage.keys" => {
            if has_key {
                Err(StorageError::Invalid("unknown parameter"))
            } else {
                Ok(Operation::Keys)
            }
        }
        _ => Err(StorageError::UnknownMethod),
    }
}

fn is_valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAX_KEY_BYTES
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':'))
}

fn within_depth(value: &Value, left: usize) -> bool {
    match value {
        Value::Array(items) => left > 0 && items.iter().all(|v| within_depth(v, left - 1)),
        Value::Object(map) => left > 0 && map.values().all(|v| within_depth(v, left - 1)),
        _ => true,
    }
}

/// Runs one `storage.*` request of the plugin `id` and returns its result.
///
/// `allowed` is checked before touching disk and checked again while the lock
/// is held, so a denied plugin creates no lock file and a plugin revoked before
/// its data was deleted cannot write it back.
pub fn call(
    config_dir: &Path,
    id: &str,
    method: &str,
    params: Option<Value>,
    mut allowed: impl FnMut() -> bool,
) -> Result<Value, StorageError> {
    if !allowed() {
        return Err(StorageError::Denied);
    }
    let operation = parse(method, params)?;
    let _lock = lock(config_dir, id)?;
    if !allowed() {
        return Err(StorageError::Denied);
    }
    let dir = data_dir(config_dir, id);
    let mut entries = read(&dir)?;
    Ok(match operation {
        Operation::Get(key) => {
            let value = entries.remove(&key);
            json!({ "found": value.is_some(), "value": value })
        }
        Operation::Keys => json!({ "keys": entries.keys().collect::<Vec<_>>() }),
        Operation::Set(key, value) => {
            if !entries.contains_key(&key) && entries.len() >= MAX_KEYS {
                return Err(StorageError::Quota("too many keys"));
            }
            entries.insert(key, value);
            write(&dir, &entries)?;
            Value::Null
        }
        Operation::Delete(key) => {
            let deleted = entries.remove(&key).is_some();
            if deleted {
                write(&dir, &entries)?;
            }
            json!({ "deleted": deleted })
        }
    })
}

/// Where the data of `id` is kept. The id must already be validated.
pub fn data_dir(config_dir: &Path, id: &str) -> PathBuf {
    config_dir.join(DATA_DIR).join(id)
}

/// Whether anything is stored under `id`.
pub fn has_data(config_dir: &Path, id: &str) -> bool {
    is_valid_id(id) && fs::symlink_metadata(data_dir(config_dir, id)).is_ok()
}

/// Deletes everything stored by `id`, returning whether there was anything.
/// Links are deleted, never followed. Revoke the plugin first.
pub fn delete_data(config_dir: &Path, id: &str) -> Result<bool, StorageError> {
    check(config_dir, id)?;
    if !has_data(config_dir, id) {
        return Ok(false);
    }
    let _lock = lock(config_dir, id)?;
    let dir = data_dir(config_dir, id);
    let meta = match fs::symlink_metadata(&dir) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(failed(&dir, e)),
    };
    if meta.is_dir() {
        // Does not follow links inside the folder.
        fs::remove_dir_all(&dir)
    } else {
        fs::remove_file(&dir)
    }
    .map_err(|e| failed(&dir, e))?;
    Ok(true)
}

fn failed(path: &Path, error: io::Error) -> StorageError {
    StorageError::Io(format!("{}: {error}", path.display()))
}

fn check(config_dir: &Path, id: &str) -> Result<(), StorageError> {
    // A valid id is one plain folder name, so this cannot leave `plugin-data`.
    if !is_valid_id(id) {
        return Err(StorageError::Invalid("not a plugin id"));
    }
    if !config_dir.is_absolute() {
        return Err(StorageError::Io(
            "the configuration folder must be an absolute path".into(),
        ));
    }
    // A linked data root would take reads, writes and deletes somewhere else.
    let root = config_dir.join(DATA_DIR);
    match fs::symlink_metadata(&root) {
        Ok(meta) if !meta.is_dir() => Err(StorageError::Io(format!(
            "{} is not a real folder",
            root.display()
        ))),
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(failed(&root, e)),
        _ => Ok(()),
    }
}

/// Creates a folder readable only by the user, refusing links and files.
fn ensure_dir(path: &Path) -> Result<(), StorageError> {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    match builder.create(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            if fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
                Ok(())
            } else {
                Err(StorageError::Io(format!(
                    "{} is not a real folder",
                    path.display()
                )))
            }
        }
        Err(e) => Err(failed(path, e)),
    }
}

/// Whether `path` is a regular file; a link or a folder is an error.
fn regular_file(path: &Path) -> Result<bool, StorageError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => Err(StorageError::Io(format!(
            "{} is not a regular file",
            path.display()
        ))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(failed(path, e)),
    }
}

/// Holds the lock of one plugin until dropped. The lock file sits outside the
/// data folder and is never deleted, so that deleting data cannot split it. Its
/// leading dot keeps it apart from every plugin id.
fn lock(config_dir: &Path, id: &str) -> Result<File, StorageError> {
    check(config_dir, id)?;
    fs::create_dir_all(config_dir).map_err(|e| failed(config_dir, e))?;
    let root = config_dir.join(DATA_DIR);
    ensure_dir(&root)?;
    let path = root.join(format!(".{id}.lock"));
    regular_file(&path)?;
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(&path).map_err(|e| failed(&path, e))?;
    file.lock().map_err(|e| failed(&path, e))?;
    Ok(file)
}

/// The stored entries. A damaged file is an error, so it is never overwritten.
fn read(dir: &Path) -> Result<Entries, StorageError> {
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_dir() => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Entries::new()),
        Ok(_) => {
            return Err(StorageError::Io(format!(
                "{} is not a real folder",
                dir.display()
            )))
        }
        Err(e) => return Err(failed(dir, e)),
    }
    let path = dir.join(FILE);
    if !regular_file(&path)? {
        return Ok(Entries::new());
    }
    let mut bytes = Vec::new();
    File::open(&path)
        .and_then(|f| f.take(QUOTA_BYTES as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| failed(&path, e))?;
    if bytes.len() > QUOTA_BYTES {
        return Err(StorageError::Io(format!("{} is too large", path.display())));
    }
    serde_json::from_slice(&bytes).map_err(|e| StorageError::Io(format!("{}: {e}", path.display())))
}

/// Replaces the file, readable only by the user on Unix.
fn write(dir: &Path, entries: &Entries) -> Result<(), StorageError> {
    let bytes = serde_json::to_vec(entries).map_err(|e| StorageError::Io(e.to_string()))?;
    if bytes.len() > QUOTA_BYTES {
        return Err(StorageError::Quota("more than 5 MiB stored"));
    }
    ensure_dir(dir)?;
    let temporary = dir.join(TEMPORARY);
    // Left by an interrupted write; removing a link does not touch its target.
    let _ = fs::remove_file(&temporary);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let path = dir.join(FILE);
    options
        .open(&temporary)
        .and_then(|mut file| {
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, &path)
        })
        .map_err(|e| {
            let _ = fs::remove_file(&temporary);
            failed(&path, e)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "dev.example.a";

    fn run(config: &Path, method: &str, params: Value) -> Result<Value, StorageError> {
        call(config, ID, method, Some(params), || true)
    }

    fn set(config: &Path, key: &str, value: Value) -> Result<Value, StorageError> {
        run(config, "storage.set", json!({ "key": key, "value": value }))
    }

    fn keys(config: &Path) -> Value {
        run(config, "storage.keys", json!({})).unwrap()["keys"].clone()
    }

    #[test]
    fn stores_reads_lists_and_deletes() {
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        let get = |key: &str| run(config, "storage.get", json!({ "key": key })).unwrap();
        assert_eq!(get("a"), json!({ "found": false, "value": null }));
        set(config, "b", Value::Null).unwrap();
        set(config, "a:x.y-z_1", json!({ "n": [1] })).unwrap();
        assert_eq!(get("b"), json!({ "found": true, "value": null }));
        assert_eq!(get("a:x.y-z_1")["value"], json!({ "n": [1] }));
        assert_eq!(keys(config), json!(["a:x.y-z_1", "b"]));
        let delete = || run(config, "storage.delete", json!({ "key": "b" })).unwrap();
        assert_eq!(delete(), json!({ "deleted": true }));
        assert_eq!(delete(), json!({ "deleted": false }));
        assert!(!data_dir(config, ID).join(TEMPORARY).exists());
    }

    #[test]
    fn refuses_bad_requests() {
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        let long = "k".repeat(MAX_KEY_BYTES + 1);
        for key in [
            json!(""),
            json!("../a"),
            json!("a/b"),
            json!("a\\b"),
            json!(long),
            json!(1),
        ] {
            let result = run(config, "storage.set", json!({ "key": key, "value": 1 }));
            assert!(matches!(result, Err(StorageError::Invalid(_))), "{key}");
        }
        let mut deep = json!(1);
        for _ in 0..=MAX_DEPTH {
            deep = json!([deep]);
        }
        for (method, params) in [
            ("storage.set", json!({ "key": "a" })),
            ("storage.set", json!({ "key": "a", "value": deep })),
            ("storage.get", json!({ "key": "a", "value": 1 })),
            (
                "storage.get",
                json!({ "key": "a", "plugin": "dev.example.b" }),
            ),
            ("storage.keys", json!({ "key": "a" })),
            ("storage.keys", json!({ "key": "" })),
            ("storage.keys", json!({ "key": 123 })),
            ("storage.keys", json!({ "key": null })),
            ("storage.get", json!([])),
        ] {
            let result = run(config, method, params);
            assert!(matches!(result, Err(StorageError::Invalid(_))), "{method}");
        }
        assert!(matches!(
            run(config, "storage.clear", json!({})),
            Err(StorageError::UnknownMethod)
        ));
        assert!(matches!(
            call(config, ID, "storage.keys", None, || false),
            Err(StorageError::Denied)
        ));
        assert!(matches!(
            call(
                config,
                ID,
                "storage.set",
                Some(json!({ "key": "" })),
                || false
            ),
            Err(StorageError::Denied)
        ));
        assert!(!config.join(DATA_DIR).exists());
        for id in ["..", "../a.b", "a.b/c", ""] {
            assert!(call(config, id, "storage.keys", None, || true).is_err());
            assert!(delete_data(config, id).is_err());
        }
    }

    #[test]
    fn keeps_the_quota() {
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        let big = json!("x".repeat(MAX_VALUE_BYTES - 2));
        assert!(matches!(
            set(config, "a", json!("x".repeat(MAX_VALUE_BYTES))),
            Err(StorageError::Quota(_))
        ));
        let mut stored = 0;
        while set(config, &format!("k{stored}"), big.clone()).is_ok() {
            stored += 1;
            assert!(stored < 20);
        }
        assert_eq!(stored, 9);
        let file = data_dir(config, ID).join(FILE);
        assert!(fs::metadata(&file).unwrap().len() <= QUOTA_BYTES as u64);
        // Still usable: smaller writes and deletes work.
        set(config, "small", json!(1)).unwrap();
        run(config, "storage.delete", json!({ "key": "k0" })).unwrap();
        set(config, "k9", big).unwrap();

        let many: Entries = (0..MAX_KEYS).map(|n| (n.to_string(), json!(0))).collect();
        write(&data_dir(config, ID), &many).unwrap();
        set(config, "0", json!(1)).unwrap();
        assert!(matches!(
            set(config, "new", json!(1)),
            Err(StorageError::Quota(_))
        ));
    }

    #[test]
    fn concurrent_writes_are_not_lost() {
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        std::thread::scope(|scope| {
            for thread in 0..8 {
                scope.spawn(move || {
                    for n in 0..10 {
                        set(config, &format!("{thread}.{n}"), json!(n)).unwrap();
                    }
                });
            }
        });
        assert_eq!(keys(config).as_array().unwrap().len(), 80);
    }

    #[test]
    fn a_damaged_file_is_kept() {
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        set(config, "a", json!(1)).unwrap();
        let file = data_dir(config, ID).join(FILE);
        for bad in [
            b"not json".to_vec(),
            b"[]".to_vec(),
            Vec::new(),
            vec![b' '; QUOTA_BYTES + 1],
        ] {
            fs::write(&file, &bad).unwrap();
            assert!(matches!(
                set(config, "a", json!(2)),
                Err(StorageError::Io(_))
            ));
            assert_eq!(fs::read(&file).unwrap().len(), bad.len());
        }
        assert!(delete_data(config, ID).unwrap());
        assert!(!delete_data(config, ID).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn links_are_never_followed() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let (config, outside) = (root.path().join("config"), root.path().join("outside"));
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join(FILE), r#"{"secret":1}"#).unwrap();
        set(&config, "a", json!(1)).unwrap();
        let dir = data_dir(&config, ID);

        // A linked file, then a leftover linked temporary file.
        fs::remove_file(dir.join(FILE)).unwrap();
        symlink(outside.join(FILE), dir.join(FILE)).unwrap();
        assert!(set(&config, "a", json!(2)).is_err());
        fs::remove_file(dir.join(FILE)).unwrap();
        symlink(outside.join(FILE), dir.join(TEMPORARY)).unwrap();
        set(&config, "a", json!(2)).unwrap();

        // A linked plugin folder.
        fs::remove_dir_all(&dir).unwrap();
        symlink(&outside, &dir).unwrap();
        assert!(run(&config, "storage.keys", json!({})).is_err());
        assert!(delete_data(&config, ID).unwrap());

        // A linked data root.
        fs::remove_dir_all(config.join(DATA_DIR)).unwrap();
        symlink(root.path(), config.join(DATA_DIR)).unwrap();
        assert!(set(&config, "a", json!(1)).is_err());
        assert!(delete_data(&config, ID).is_err());
        assert_eq!(
            fs::read_to_string(outside.join(FILE)).unwrap(),
            r#"{"secret":1}"#
        );
    }
}

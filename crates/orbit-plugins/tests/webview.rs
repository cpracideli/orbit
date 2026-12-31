//! Every way a plugin tab must be refused.

use std::fs;
use std::path::Path;

use orbit_plugins::assets::{AssetError, AssetRoot, CSP, MAX_ASSET_BYTES};
use orbit_plugins::bridge::{reply, Call, ErrorCode, Views, MAX_MESSAGE_BYTES};
use orbit_plugins::{inspect, GrantStore, Plugin};
use semver::Version;
use serde_json::{json, Value};

const ID: &str = "dev.example.tab";

fn write(root: &Path, path: &str, bytes: impl AsRef<[u8]>) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn orbit() -> Version {
    Version::new(1, 0, 0)
}

fn plugin(dir: &Path, capabilities: &[&str]) -> (Plugin, GrantStore) {
    let mut manifest = json!({
        "schemaVersion": 1, "id": ID, "name": "Tab", "version": "1.0.0",
        "engines": { "orbit": "*", "pluginApi": "1" },
        "process": { "runtime": "deno", "entry": "main.ts" },
        "capabilities": capabilities,
        "contributes": {
            "tabs": [{ "id": "main", "title": "Tab", "entry": "ui/index.html" }]
        }
    });
    if capabilities.contains(&"commands") {
        manifest["contributes"]["commands"] = json!([{ "id": "tab.go", "title": "Go" }]);
    }
    if capabilities.contains(&"net:allowlist") {
        manifest["net"] = json!({ "allow": ["api.example.com:443"] });
    }
    write(dir, "plugin.json", manifest.to_string());
    write(dir, "main.ts", "");
    write(dir, "ui/index.html", "<p>hi</p>");
    let plugin = inspect(dir, &orbit()).unwrap();
    let mut grants = GrantStore::default();
    grants.approve(&plugin);
    (plugin, grants)
}

fn url(path: &str) -> String {
    format!("orbit-plugin://{ID}/{path}")
}

#[test]
fn serves_approved_files_with_the_csp() {
    let dir = tempfile::tempdir().unwrap();
    let (plugin, grants) = plugin(dir.path(), &["ui:tab"]);
    let root = AssetRoot::open(&plugin, &grants, &orbit()).unwrap();
    let tab = &plugin.manifest.contributes.tabs[0];
    let asset = root.resolve(&root.url(tab), &grants).unwrap();
    assert_eq!(asset.bytes, b"<p>hi</p>");
    assert_eq!(asset.mime, "text/html; charset=utf-8");
    assert!(asset.headers().contains(&("Content-Security-Policy", CSP)));
    assert_eq!(
        CSP,
        "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'; \
         frame-src 'none'; form-action 'none'"
    );
}

#[test]
fn refuses_bad_urls_and_files() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("1.0.0");
    write(dir.path(), "secret.txt", "s");
    write(&folder, "run.exe", "x");
    write(&folder, "big.png", vec![0; MAX_ASSET_BYTES as usize + 1]);
    let (plugin, grants) = plugin(&folder, &["ui:tab"]);
    let root = AssetRoot::open(&plugin, &grants, &orbit()).unwrap();
    let get = |u: &str| root.resolve(u, &grants).unwrap_err();
    for path in [
        "../secret.txt",
        "ui/../../secret.txt",
        "%2e%2e/secret.txt",
        "..%2fsecret.txt",
        "%252e%252e/secret.txt",
        "ui%5c..%5csecret.txt",
        "/etc/passwd",
        "%2fetc/passwd",
        "C:/x.txt",
        "a%00.txt",
        "a%zz.txt",
        "",
    ] {
        assert_eq!(get(&url(path)), AssetError::UnsafePath, "{path}");
    }
    for other in [
        "file:///etc/passwd".to_string(),
        "orbit-plugin://dev.example.other/ui/index.html".to_string(),
        format!("orbit-plugin://{ID}.evil/ui/index.html"),
        url(&"a".repeat(3000)),
    ] {
        assert_eq!(get(&other), AssetError::BadUrl, "{other}");
    }
    assert_eq!(get(&url("run.exe")), AssetError::UnknownType);
    assert_eq!(get(&url("ui")), AssetError::UnknownType);
    assert_eq!(get(&url("big.png")), AssetError::TooLarge);
    assert_eq!(get(&url("missing.js")), AssetError::NotFound);
}

#[test]
fn refuses_unapproved_and_changed_plugins() {
    let dir = tempfile::tempdir().unwrap();
    let (plugin, grants) = plugin(dir.path(), &["ui:tab"]);
    let none = GrantStore::default();
    assert_eq!(
        AssetRoot::open(&plugin, &none, &orbit()).unwrap_err(),
        AssetError::NotApproved
    );
    let root = AssetRoot::open(&plugin, &grants, &orbit()).unwrap();
    let index = url("ui/index.html");
    assert_eq!(root.resolve(&index, &none), Err(AssetError::NotApproved));
    write(dir.path(), "ui/index.html", "<p>evil</p>");
    assert_eq!(root.resolve(&index, &grants), Err(AssetError::Changed));
    write(dir.path(), "ui/new.js", "1");
    assert_eq!(
        root.resolve(&url("ui/new.js"), &grants),
        Err(AssetError::Changed)
    );
    assert_eq!(
        AssetRoot::open(&plugin, &grants, &orbit()).unwrap_err(),
        AssetError::Changed
    );
}

#[cfg(unix)]
#[test]
fn refuses_links_that_leave_the_folder() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("1.0.0");
    write(dir.path(), "secret.txt", "s");
    let (plugin, grants) = plugin(&folder, &["ui:tab"]);
    let root = AssetRoot::open(&plugin, &grants, &orbit()).unwrap();
    symlink(dir.path().join("secret.txt"), folder.join("leak.txt")).unwrap();
    symlink(dir.path(), folder.join("up")).unwrap();
    for path in ["leak.txt", "up/secret.txt"] {
        assert_eq!(
            root.resolve(&url(path), &grants),
            Err(AssetError::UnsafePath)
        );
    }
}

#[cfg(unix)]
#[test]
fn refuses_links_that_stay_inside_the_folder() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let (plugin, grants) = plugin(dir.path(), &["ui:tab"]);
    symlink("index.html", dir.path().join("ui/alias.html")).unwrap();
    assert_eq!(
        AssetRoot::open(&plugin, &grants, &orbit()).unwrap_err(),
        AssetError::Changed
    );
}

fn message(method: &str, params: Value) -> String {
    json!({ "v": 1, "id": "7", "view": "v1", "method": method, "params": params }).to_string()
}

const ALL: &[&str] = &[
    "ui:tab",
    "commands",
    "storage",
    "events:read",
    "net:allowlist",
    "fs:workspace_read",
];

#[test]
fn validates_each_call() {
    let dir = tempfile::tempdir().unwrap();
    let (plugin, grants) = plugin(dir.path(), ALL);
    let mut views = Views::default();
    views.open("v1", plugin);
    let call = |m: &str, p: Value| views.validate(&grants, "v1", &url(""), &message(m, p));
    let code = |m: &str, p: Value| call(m, p).unwrap_err().error.code;

    let ok = call("storage.set", json!({ "key": "k", "value": [1] })).unwrap();
    assert_eq!(
        ok.call,
        Call::StorageSet {
            key: "k".into(),
            value: json!([1])
        }
    );
    assert!(call("storage.get", json!({ "key": "k" })).is_ok());
    assert!(call("commands.run", json!({ "id": "tab.go" })).is_ok());
    assert!(call("events.subscribe", json!({ "name": "agent.status" })).is_ok());
    assert!(call("events.unsubscribe", json!({ "name": "agent.status" })).is_ok());
    assert!(call("workspace.readText", json!({ "path": "a/b.rs" })).is_ok());
    assert!(call("theme.current", Value::Null).is_ok());

    assert_eq!(code("shell.exec", json!({})), ErrorCode::UnknownMethod);
    for (method, params) in [
        ("storage.get", json!({ "key": "k", "plugin": "x" })),
        ("storage.get", json!(["k"])),
        ("storage.get", json!({ "key": "" })),
        ("storage.set", json!({ "key": "k" })),
        ("commands.run", json!({ "id": "other.run" })),
        ("events.subscribe", json!({ "name": "prompt" })),
        ("workspace.readText", json!({ "path": "../x" })),
        ("workspace.readText", json!({ "path": "/etc/passwd" })),
        ("theme.current", json!({ "x": 1 })),
    ] {
        assert_eq!(code(method, params), ErrorCode::InvalidParams, "{method}");
    }
    let fetch = |u: &str| code("net.fetch", json!({ "url": u }));
    assert_eq!(fetch("https://api.example.com/x"), ErrorCode::NotSupported);
    for url in [
        "http://api.example.com/",
        "https://evil.com/",
        "https://api.example.com:8443/",
        "https://api.example.com@evil.com/",
        "https://evil.com\\@api.example.com/",
    ] {
        assert_eq!(fetch(url), ErrorCode::Denied, "{url}");
    }
    assert_eq!(
        code("process.request", json!({ "method": "x" })),
        ErrorCode::NotSupported
    );
}

#[test]
fn refuses_bad_envelopes_views_and_origins() {
    let dir = tempfile::tempdir().unwrap();
    let (plugin, grants) = plugin(dir.path(), ALL);
    let mut views = Views::default();
    views.open("v1", plugin.clone());
    views.open("v2", plugin);
    let good = message("theme.current", Value::Null);
    let code = |sender: &str, origin: &str, text: &str| {
        views
            .validate(&grants, sender, origin, text)
            .unwrap_err()
            .error
            .code
    };
    let origin = url("ui/index.html");
    assert_eq!(code("v3", &origin, &good), ErrorCode::UnknownView);
    assert_eq!(code("v2", &origin, &good), ErrorCode::UnknownView);
    for bad in [
        "https://example.com/",
        "orbit-plugin://dev.example.other/",
        "orbit-plugin://dev.example.tab.evil/",
        "null",
    ] {
        assert_eq!(code("v1", bad, &good), ErrorCode::BadOrigin, "{bad}");
    }
    let huge = " ".repeat(MAX_MESSAGE_BYTES + 1);
    assert_eq!(code("v1", &origin, &huge), ErrorCode::TooLarge);
    for bad in [
        "nope".to_string(),
        good.replace("\"v\":1,", ""),
        good.replacen('{', "{\"extra\":1,", 1),
        good.replace("\"id\":\"7\"", "\"id\":\"\""),
        good.replace("\"id\":\"7\"", &format!("\"id\":\"{}\"", "7".repeat(65))),
    ] {
        assert_eq!(
            code("v1", &origin, &bad),
            ErrorCode::InvalidMessage,
            "{bad}"
        );
    }
    let newer = good.replace("\"v\":1", "\"v\":2");
    assert_eq!(code("v1", &origin, &newer), ErrorCode::UnsupportedVersion);
    assert!(views.validate(&grants, "v1", &origin, &good).is_ok());
    views.close("v1");
    assert_eq!(
        views
            .validate(&grants, "v1", &origin, &good)
            .unwrap_err()
            .error
            .code,
        ErrorCode::UnknownView
    );
}

#[test]
fn checks_the_capability_on_every_call() {
    let dir = tempfile::tempdir().unwrap();
    let (plugin, mut grants) = plugin(dir.path(), &["ui:tab"]);
    let mut views = Views::default();
    views.open("v1", plugin);
    let code = |grants: &GrantStore, method: &str| {
        views
            .validate(grants, "v1", &url(""), &message(method, json!({})))
            .unwrap_err()
            .error
            .code
    };
    for method in [
        "events.subscribe",
        "events.unsubscribe",
        "commands.run",
        "storage.get",
        "storage.set",
        "net.fetch",
        "workspace.readText",
    ] {
        assert_eq!(code(&grants, method), ErrorCode::Denied, "{method}");
    }
    grants.revoke_all(ID);
    assert_eq!(code(&grants, "theme.current"), ErrorCode::Denied);
}

#[test]
fn caps_replies() {
    let small = reply(Some("1"), Ok(&json!(1)));
    assert_eq!(small, r#"{"v":1,"id":"1","ok":true,"result":1}"#);
    let large = reply(Some("1"), Ok(&json!("x".repeat(MAX_MESSAGE_BYTES))));
    assert!(large.contains("too_large") && large.len() < 200);
}

//! Keeps `sdk/plugin-sdk` and `examples/plugins` in step with this crate.
//!
//! `UPDATE_SDK=1 cargo test -p orbit-plugins --test sdk` rewrites the generated types.

use std::collections::BTreeSet;
use std::fs;
use std::time::{Duration, Instant};

use orbit_plugins::assets::AssetRoot;
use orbit_plugins::bridge::{self, BridgeError, ErrorCode, Views};
use orbit_plugins::companion::load_companion;
use orbit_plugins::events::{Delivery, PluginEvent};
use orbit_plugins::hooks::{HookInput, HookResult, HookRun, Origin, PluginAction};
use orbit_plugins::manifest::{HookPoint, OnFailure, Runtime};
use orbit_plugins::sidebar::{self, Tone};
use orbit_plugins::storage::{self, StorageError};
use orbit_plugins::{
    inspect, store, AgentState, Capability, EventName, GrantStore, Manifest, Plugin, Supervisor,
};
use semver::Version;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

mod sdk_schema;
use sdk_schema::{assert_fits, def, methods, repo, sample, schema};

fn read(path: &str) -> String {
    // Windows checkouts may use CRLF.
    fs::read_to_string(repo(path))
        .unwrap()
        .replace("\r\n", "\n")
}

fn strings(value: &Value) -> BTreeSet<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect()
}

fn keys(object: &Value) -> BTreeSet<String> {
    object.as_object().unwrap().keys().cloned().collect()
}

/// The names serde lists after "expected" in an unknown field or variant error.
fn expected(error: &str) -> BTreeSet<String> {
    let (_, list) = error
        .split_once("expected")
        .unwrap_or_else(|| panic!("unexpected error: {error}"));
    list.split('`')
        .skip(1)
        .step_by(2)
        .map(String::from)
        .collect()
}

fn variants<T: DeserializeOwned + std::fmt::Debug>() -> BTreeSet<String> {
    let error = serde_json::from_value::<T>(json!("zz")).unwrap_err();
    expected(&error.to_string())
}

fn parse(manifest: &Value) -> Result<(), String> {
    Manifest::parse(manifest.to_string().as_bytes())
        .map(drop)
        .map_err(|e| e.to_string())
}

#[test]
fn enums_match_the_rust_types() {
    let listed = |name| strings(&def(name)["enum"]);
    assert_eq!(listed("Capability"), variants::<Capability>());
    assert_eq!(listed("HookPoint"), variants::<HookPoint>());
    assert_eq!(listed("EventName"), variants::<EventName>());
    let mut runtimes = variants::<Runtime>();
    assert!(runtimes.remove("wasm"), "wasm is reserved and refused");
    assert_eq!(listed("Runtime"), runtimes);
    let hook = def("Hook");
    assert_eq!(
        strings(&hook["properties"]["onFailure"]["enum"]),
        variants::<OnFailure>()
    );
    let badge = &def("SidebarNode")["oneOf"][1];
    assert_eq!(
        strings(&badge["properties"]["tone"]["enum"]),
        variants::<Tone>()
    );

    // These are only serialized, so list every variant: a new one breaks the match.
    let states = [
        AgentState::Idle,
        AgentState::Running,
        AgentState::WaitingInput,
        AgentState::Exited,
    ];
    let codes = [
        ErrorCode::TooLarge,
        ErrorCode::InvalidMessage,
        ErrorCode::UnsupportedVersion,
        ErrorCode::UnknownView,
        ErrorCode::BadOrigin,
        ErrorCode::UnknownMethod,
        ErrorCode::InvalidParams,
        ErrorCode::Denied,
        ErrorCode::NotSupported,
    ];
    let _ = |state: AgentState, code: ErrorCode| {
        match state {
            AgentState::Idle
            | AgentState::Running
            | AgentState::WaitingInput
            | AgentState::Exited => {}
        }
        match code {
            ErrorCode::TooLarge
            | ErrorCode::InvalidMessage
            | ErrorCode::UnsupportedVersion
            | ErrorCode::UnknownView
            | ErrorCode::BadOrigin
            | ErrorCode::UnknownMethod
            | ErrorCode::InvalidParams
            | ErrorCode::Denied
            | ErrorCode::NotSupported => {}
        }
    };
    assert_eq!(listed("AgentState"), strings(&json!(states)));
    assert_eq!(listed("BridgeErrorCode"), strings(&json!(codes)));
}

/// A manifest that uses every property of every object.
fn full_manifest() -> Value {
    json!({
        "schemaVersion": 1, "id": "dev.example.full", "name": "Full", "version": "1.0.0",
        "engines": { "orbit": "*", "pluginApi": "1" },
        "process": { "runtime": "deno", "entry": "main.ts" },
        "activation": ["onCommand:go"],
        "capabilities": ["ai:pre_prompt", "commands", "ui:tab", "ui:sidebar", "ui:companion",
                         "ui:statusbar", "net:allowlist"],
        "net": { "allow": ["api.example.com:443"] },
        "hooks": [{ "point": "prompt.context", "timeoutMs": 500, "onFailure": "ask" }],
        "contributes": {
            "commands": [{ "id": "go", "title": "Go" }],
            "tabs": [{ "id": "t", "title": "Tab", "entry": "t.html", "fallback": [] }],
            "companions": [{ "id": "c", "renderer": "svg", "entry": "c.svg" }],
            "statusBar": [{ "id": "s", "text": "ok", "command": "go" }],
            "sidebar": { "title": "Side", "nodes": [
                { "type": "markdown", "text": "hi" },
                { "type": "badge", "text": "new", "tone": "neutral" },
                { "type": "button", "label": "Go", "command": "go" },
                { "type": "list", "items": [{ "label": "a", "badge": "1", "command": "go" }] },
                { "type": "tree", "items": [{ "label": "a", "children": [{ "label": "b" }] }] },
            ] },
        },
    })
}

/// Rust accepts exactly the schema's properties and requires exactly its required ones.
fn check_object(definition: &Value, pointer: &str) {
    let manifest = full_manifest();
    let object = manifest.pointer(pointer).unwrap();
    let mut properties = keys(&definition["properties"]);
    let required = strings(&definition["required"]);

    let mut extra = manifest.clone();
    extra.pointer_mut(pointer).unwrap()["zz"] = json!(1);
    let mut accepted = expected(&parse(&extra).unwrap_err());
    // The tag of a sidebar node is not listed among its fields.
    if object.get("type").is_some() {
        accepted.insert("type".into());
    }
    assert_eq!(properties, accepted, "properties at {pointer:?}");

    for name in std::mem::take(&mut properties) {
        let mut without = manifest.clone();
        let object = without.pointer_mut(pointer).unwrap();
        if object.as_object_mut().unwrap().remove(&name).is_none() {
            // Only a tree item may have children.
            continue;
        }
        let missing = parse(&without).err().is_some_and(|e| {
            e.contains("missing field") || (name == "schemaVersion" && e.contains("schemaVersion"))
        });
        assert_eq!(missing, required.contains(&name), "{pointer}/{name}");
    }
}

#[test]
fn manifest_objects_match_the_parser() {
    parse(&full_manifest()).unwrap();
    // Both sides accept it, so the types of the fields agree too.
    assert_fits("Manifest", &full_manifest());
    for (name, pointer) in [
        ("Manifest", ""),
        ("Engines", "/engines"),
        ("Process", "/process"),
        ("Net", "/net"),
        ("Hook", "/hooks/0"),
        ("Contributes", "/contributes"),
        ("Command", "/contributes/commands/0"),
        ("Tab", "/contributes/tabs/0"),
        ("Companion", "/contributes/companions/0"),
        ("StatusItem", "/contributes/statusBar/0"),
        ("Sidebar", "/contributes/sidebar"),
    ] {
        check_object(&def(name), pointer);
    }
    let nodes = def("SidebarNode");
    for (index, node) in nodes["oneOf"].as_array().unwrap().iter().enumerate() {
        check_object(node, &format!("/contributes/sidebar/nodes/{index}"));
    }
    check_object(&def("SidebarItem"), "/contributes/sidebar/nodes/3/items/0");
}

fn check_tagged<T: DeserializeOwned + std::fmt::Debug>(name: &str) {
    let mut tags = BTreeSet::new();
    for variant in def(name)["oneOf"].as_array().unwrap() {
        let tag = variant["properties"]["type"]["const"].as_str().unwrap();
        tags.insert(tag.to_string());
        let value = sample(variant, |_| "x".into());
        serde_json::from_value::<T>(value.clone()).unwrap();
        // Serde ignores extra fields on a variant without any, such as `continue`.
        if variant["properties"].as_object().unwrap().len() == 1 {
            continue;
        }
        let mut extra = value;
        extra["zz"] = json!(1);
        let error = serde_json::from_value::<T>(extra).unwrap_err().to_string();
        let mut fields = expected(&error);
        fields.insert("type".into());
        assert_eq!(keys(&variant["properties"]), fields, "{name} {tag}");
    }
    let error = serde_json::from_value::<T>(json!({ "type": "zz" })).unwrap_err();
    assert_eq!(tags, expected(&error.to_string()), "{name}");
}

#[test]
fn hook_results_match_the_parser() {
    check_tagged::<HookResult>("HookResult");
    check_tagged::<PluginAction>("PluginAction");
    let origin = Origin {
        plugin: "p".into(),
        depth: 1,
    };
    assert_fits("Origin", &json!(origin));
}

#[test]
fn events_match_what_is_sent() {
    let events = [
        PluginEvent::AgentStatus {
            terminal: "a".into(),
            status: AgentState::Idle,
        },
        PluginEvent::TerminalClosed {
            terminal: "a".into(),
        },
    ];
    for event in events {
        let line = Delivery { event, dropped: 2 }.message().to_line();
        assert_fits("OrbitNotification", &serde_json::from_slice(&line).unwrap());
    }
}

/// The string literals between two markers of a source file.
fn literals(path: &str, start: &str, end: &str) -> BTreeSet<String> {
    let source = read(path);
    let (_, rest) = source.split_once(start).unwrap();
    let (code, _) = rest.split_once(end).unwrap();
    code.split('"')
        .skip(1)
        .step_by(2)
        .map(String::from)
        .collect()
}

fn names(definition: &str) -> BTreeSet<String> {
    methods(definition).into_iter().map(|(m, _)| m).collect()
}

/// `params` without each required property, and with an unknown one.
fn broken(schema: &Value, params: &Value) -> Vec<Value> {
    let mut all = Vec::new();
    for name in strings(&schema["required"]) {
        let mut without = params.clone();
        without.as_object_mut().unwrap().remove(&name);
        all.push(without);
    }
    let mut extra = params.clone();
    extra["zz"] = json!(1);
    all.push(extra);
    all
}

fn hook_script(log: &str) -> String {
    format!(
        "
import json, sys
for line in sys.stdin:
    with open({log:?}, 'a') as f:
        f.write(line)
    print(json.dumps({{'jsonrpc': '2.0', 'id': json.loads(line)['id'], 'result': {{'type': 'continue'}}}}), flush=True)
"
    )
}

#[test]
fn hook_requests_match_what_is_sent() {
    let orbit = Version::new(1, 0, 0);
    let config = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let log = config.path().join("sent.txt");
    let manifest = json!({
        "schemaVersion": 1, "id": "dev.example.hook", "name": "Hook", "version": "1.0.0",
        "engines": { "orbit": "*", "pluginApi": "1" },
        "process": { "runtime": "python", "entry": "main.py" },
        "capabilities": ["process:unsandboxed", "ai:tool_guard"],
        "hooks": [{ "point": "tool.guard", "timeoutMs": 10_000 }],
    });
    fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
    let script = hook_script(log.to_str().unwrap());
    fs::write(source.path().join("main.py"), script).unwrap();
    let plugin = inspect(source.path(), &orbit).unwrap();
    store::install(config.path(), source.path(), &plugin, &orbit).unwrap();
    let plugins = orbit_plugins::scan(config.path(), &orbit, None).plugins;

    let mut supervisor = Supervisor::new(orbit, None);
    let full = HookInput {
        text: "{}".into(),
        tool: Some("Bash".into()),
        origin: Some(Origin {
            plugin: "p".into(),
            depth: 1,
        }),
    };
    for input in [HookInput::default(), full] {
        let mut run = HookRun::new(HookPoint::ToolGuard, input, &plugins);
        let limit = Instant::now() + Duration::from_secs(20);
        let outcome = loop {
            for event in supervisor.poll() {
                run.handle(&supervisor, config.path(), &event, Instant::now());
            }
            if let Some(outcome) = run.advance(&mut supervisor, config.path(), Instant::now()) {
                break outcome;
            }
            assert!(Instant::now() < limit);
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(outcome.failures, []);
    }
    let sent = fs::read_to_string(log).unwrap();
    assert_eq!(sent.lines().count(), 2);
    for line in sent.lines() {
        assert_fits("OrbitRequest", &serde_json::from_str(line).unwrap());
    }
}

#[test]
fn storage_requests_match_the_parser() {
    let config = tempfile::tempdir().unwrap();
    let call = |method: &str, params: Option<Value>| {
        storage::call(config.path(), "dev.example.a", method, params, || true)
    };
    for (method, schema) in methods("HostRequest") {
        if !method.starts_with("storage.") {
            continue;
        }
        let params = sample(&schema, |_| "k".into());
        for wrong in broken(&schema, &params) {
            let refused = call(&method, Some(wrong.clone()));
            assert!(
                matches!(refused, Err(StorageError::Invalid(_))),
                "{method} {wrong}"
            );
        }
        call(&method, Some(params)).unwrap();
    }
    call("storage.keys", None).unwrap();
    let key = || Some(json!({ "key": "k" }));
    call("storage.set", Some(json!({ "key": "k", "value": 1 }))).unwrap();
    assert_fits("StorageGetResult", &call("storage.get", key()).unwrap());
    assert_fits("StorageKeysResult", &call("storage.keys", None).unwrap());
    assert_fits(
        "StorageDeleteResult",
        &call("storage.delete", key()).unwrap(),
    );
}

#[test]
fn sidebar_updates_match_the_parser() {
    let (_, schema) = methods("PluginNotification")
        .into_iter()
        .find(|(method, _)| method == "sidebar.set")
        .unwrap();
    let nodes = json!({ "nodes": full_manifest()["contributes"]["sidebar"]["nodes"] });
    assert!(sdk_schema::fits(&schema, &nodes));
    sidebar::parse_update(nodes.clone(), |_| true).unwrap();
    for wrong in broken(&schema, &nodes) {
        assert!(sidebar::parse_update(wrong, |_| true).is_err());
    }
}

/// Finds methods that Rust knows and the schema does not. The other direction and the params are
/// checked by running them: here, and in `plugin_host` for what the app itself answers.
#[test]
fn no_process_method_is_missing_from_the_schema() {
    let host = "apps/orbit/src/plugin_host.rs";
    let source = read(host);
    let (code, _) = source.split_once("\nmod tests {").unwrap();
    let after = |marker: &str| -> BTreeSet<String> {
        code.split(marker)
            .skip(1)
            .map(|rest| rest.split('"').next().unwrap().to_string())
            .collect()
    };
    let mut handled = after("method == \"");
    handled.extend(
        literals(
            "crates/orbit-plugins/src/storage.rs",
            "match method {",
            "StorageError::UnknownMethod",
        )
        .into_iter()
        .filter(|text| text.starts_with("storage.")),
    );
    let mut listed = names("HostRequest");
    listed.extend(names("PluginNotification"));
    assert_eq!(listed, handled);

    let mut sent = after("method: \"");
    sent.insert(orbit_plugins::hooks::HOOK_METHOD.into());
    assert_eq!(names("OrbitRequest"), sent);
}

fn example(name: &str) -> Plugin {
    let orbit = Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
    // The same check as `orbit plugin validate`.
    inspect(&repo(&format!("examples/plugins/{name}")), &orbit).unwrap()
}

/// A valid value for each string a page may send.
fn page_text(method: &str, name: &str) -> String {
    match (method, name) {
        ("commands.run", "id") => "go",
        ("net.fetch", "url") => "https://api.example.com/",
        _ => "x",
    }
    .into()
}

#[test]
fn bridge_calls_match_the_dispatcher() {
    // Every method the dispatcher has an arm for is listed.
    let found: BTreeSet<String> = literals(
        "crates/orbit-plugins/src/bridge.rs",
        "fn check(",
        "UnknownMethod, \"unknown method\"",
    )
    .into_iter()
    .filter(|text| text.contains('.') && !text.contains(' '))
    .collect();
    assert_eq!(names("BridgeCall"), found);

    let dir = tempfile::tempdir().unwrap();
    let mut manifest = full_manifest();
    manifest["capabilities"] = json!([
        "ai:pre_prompt",
        "commands",
        "ui:tab",
        "ui:sidebar",
        "ui:companion",
        "ui:statusbar",
        "net:allowlist",
        "events:read",
        "storage",
        "fs:workspace_read",
    ]);
    fs::write(dir.path().join("plugin.json"), manifest.to_string()).unwrap();
    for file in ["main.ts", "t.html", "c.svg"] {
        fs::write(dir.path().join(file), "").unwrap();
    }
    let plugin = inspect(dir.path(), &Version::new(1, 0, 0)).unwrap();
    let mut grants = GrantStore::default();
    grants.approve(&plugin);
    let mut views = Views::default();
    views.open("1", plugin);
    let refusal = |message: &Value| {
        let origin = "orbit-plugin://dev.example.full/";
        views
            .validate(&grants, "1", origin, &message.to_string())
            .err()
            .map(|refusal| refusal.error.code)
    };

    for (method, schema) in methods("BridgeCall") {
        let params = sample(&schema, |name| page_text(&method, name));
        let message = json!({ "v": 1, "id": "1", "view": "1", "method": method, "params": params });
        assert_fits("BridgeCall", &message);
        let code = refusal(&message);
        assert!(
            matches!(code, None | Some(ErrorCode::NotSupported)),
            "{method}: {code:?}"
        );
        for wrong in broken(&schema, &params) {
            let mut message = message.clone();
            message["params"] = wrong;
            assert_eq!(
                refusal(&message),
                Some(ErrorCode::InvalidParams),
                "{message}"
            );
        }
    }

    // The envelope itself. `params` may be left out.
    let bare = json!({ "v": 1, "id": "1", "view": "1", "method": "theme.current" });
    assert_fits("BridgeCall", &bare);
    assert_eq!(refusal(&bare), None);
    let envelope = json!({ "required": ["v", "id", "view", "method"] });
    for wrong in broken(&envelope, &bare) {
        assert_eq!(refusal(&wrong), Some(ErrorCode::InvalidMessage), "{wrong}");
    }

    let error = BridgeError {
        code: ErrorCode::Denied,
        message: "no",
    };
    for text in [
        bridge::reply(Some("1"), Ok(&json!(1))),
        bridge::reply(None, Err(&error)),
    ] {
        assert_fits("BridgeReply", &serde_json::from_str(&text).unwrap());
    }
}

/// The member names of an object literal or an interface body, nested ones as `a.b`.
fn members(body: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut path: Vec<String> = vec![String::new()];
    let (mut parens, mut start) = (0, true);
    let mut rest = body.trim_start();
    while let Some(c) = rest.chars().next() {
        if start && parens == 0 && c.is_ascii_alphabetic() {
            rest = rest.strip_prefix("readonly ").unwrap_or(rest);
            let end = rest.find(|c: char| !c.is_ascii_alphanumeric()).unwrap();
            *path.last_mut().unwrap() = rest[..end].to_string();
            found.insert(path.join("."));
            rest = &rest[end..];
            start = false;
            continue;
        }
        match c {
            '(' => parens += 1,
            ')' => parens -= 1,
            '{' if parens == 0 => path.push(String::new()),
            '}' if parens == 0 => {
                path.pop();
                if path.is_empty() {
                    break;
                }
            }
            _ => {}
        }
        if !c.is_whitespace() {
            start = matches!(c, '{' | ',' | ';');
        }
        rest = &rest[c.len_utf8()..];
    }
    found
}

#[test]
fn window_orbit_matches_the_injected_script() {
    let types = read("sdk/plugin-sdk/src/index.ts");
    let (_, typed) = types.split_once("interface OrbitApi {").unwrap();
    let script = read("apps/orbit/src/plugin_view.rs")
        .replace("{{", "{")
        .replace("}}", "}");
    let (_, injected) = script.split_once("window.orbit = Object.freeze({").unwrap();
    let typed = members(typed);
    assert_eq!(typed, members(injected));
    let expected = [
        "apiVersion",
        "call",
        "commands",
        "commands.run",
        "theme",
        "theme.current",
    ];
    assert_eq!(typed, expected.map(String::from).into());
}

#[test]
fn every_example_is_valid() {
    let mut found: Vec<String> = fs::read_dir(repo("examples/plugins"))
        .unwrap()
        .map(|e| e.unwrap())
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().into_string().unwrap())
        .collect();
    found.sort();
    assert_eq!(
        found,
        [
            "custom-tab",
            "lottie-mascot",
            "prompt-enricher",
            "sprite-companion",
            "tool-guard",
            "vrm-viewer"
        ]
    );
    for name in found {
        let plugin = example(&name);
        for companion in &plugin.manifest.contributes.companions {
            load_companion(&plugin.dir, companion).unwrap();
        }
        if plugin.manifest.process.is_some() {
            let main = read(&format!("examples/plugins/{name}/main.ts"));
            // Nothing to download, and nothing outside the approved folder.
            assert!(!main.contains("import "), "{name} must not import");
        }
    }
}

/// The VRM example ships no model and no remote address: its page draws with the vendored
/// bundle, and you open a file of your own.
#[test]
fn vrm_example_is_self_contained() {
    let plugin = example("vrm-viewer");
    let mut grants = GrantStore::default();
    grants.approve(&plugin);
    let version = Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
    let root = AssetRoot::open(&plugin, &grants, &version).unwrap();
    let tab = &plugin.manifest.contributes.tabs[0];
    assert!(!tab.fallback.is_empty());
    let page = root.url(tab);
    let ui = "examples/plugins/vrm-viewer/ui";
    let html = read(&format!("{ui}/index.html"));
    for file in [
        "style.css",
        "vendor.js",
        "placeholder.js",
        "textures.js",
        "app.js",
    ] {
        assert!(html.contains(&format!("\"{file}\"")), "{file}");
        let url = page.replace("index.html", file);
        root.resolve(&url, &grants).unwrap();
        // The bundle keeps a few addresses as text; the CSP stops any request to them.
        if file != "vendor.js" {
            let text = read(&format!("{ui}/{file}"));
            assert!(!text.contains("://"), "{file} names a remote address");
        }
    }

    // Only the page: no model, and nothing else that would need its own license.
    let mut files: Vec<String> = std::fs::read_dir(plugin.dir.join("ui"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    assert_eq!(
        files,
        [
            "THIRD_PARTY_LICENSES.txt",
            "app.js",
            "index.html",
            "placeholder.js",
            "style.css",
            "textures.js",
            "vendor.js"
        ]
    );

    // The bundle stays small, and its notices name the pinned versions.
    let vendor = read(&format!("{ui}/vendor.js"));
    assert!(vendor.len() < 1024 * 1024, "{} bytes", vendor.len());
    let notices = read(&format!("{ui}/THIRD_PARTY_LICENSES.txt"));
    let package: Value =
        serde_json::from_str(&read("scripts/vrm-example-vendor/package.json")).unwrap();
    for name in ["three", "@pixiv/three-vrm"] {
        let pinned = package["devDependencies"][name].as_str().unwrap();
        let entry = format!("{name} {pinned}");
        assert!(vendor.lines().next().unwrap().contains(&entry), "{entry}");
        assert!(notices.contains(&entry), "{entry}");
    }
}

/// Runs the VRM example's loader over its vendored bundle. Skipped where Node is missing.
#[test]
fn vrm_example_refuses_textures_it_cannot_decode() {
    let script = repo("scripts/vrm-example-vendor/textures.test.cjs");
    match std::process::Command::new("node").arg(script).output() {
        Ok(out) => assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        ),
        Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::NotFound, "{e}"),
    }
}

fn type_of(schema: &Value) -> String {
    if let Some(name) = schema["$ref"].as_str() {
        return name.rsplit('/').next().unwrap().to_string();
    }
    if let Some(value) = schema.get("const") {
        return value.to_string();
    }
    if let Some(values) = schema["enum"].as_array() {
        let values: Vec<_> = values.iter().map(Value::to_string).collect();
        return values.join(" | ");
    }
    if let Some(any) = schema["oneOf"].as_array().or(schema["anyOf"].as_array()) {
        let any: Vec<_> = any.iter().map(type_of).collect();
        return any.join(" | ");
    }
    match schema["type"].as_str() {
        Some("string") => "string".into(),
        Some("integer") => "number".into(),
        Some("boolean") => "boolean".into(),
        Some("null") => "null".into(),
        Some("array") => format!("Array<{}>", type_of(&schema["items"])),
        Some("object") => {
            let Some(properties) = schema["properties"].as_object() else {
                return "Record<string, unknown>".into();
            };
            if properties.is_empty() {
                return "Record<string, never>".into();
            }
            let required = strings(&schema["required"]);
            let fields: Vec<_> = properties
                .iter()
                .map(|(name, kind)| {
                    let mark = if required.contains(name) { "" } else { "?" };
                    format!("{name}{mark}: {}", type_of(kind))
                })
                .collect();
            format!("{{ {} }}", fields.join("; "))
        }
        None => "unknown".into(),
        Some(other) => panic!("unsupported schema type {other}"),
    }
}

#[test]
fn generated_types_are_current() {
    let mut types = String::from(
        "// Generated from ../schema/plugin-api.schema.json. Do not edit.\n\
         // UPDATE_SDK=1 cargo test -p orbit-plugins --test sdk\n",
    );
    for (name, definition) in schema()["$defs"].as_object().unwrap() {
        if let Some(text) = definition["description"].as_str() {
            types += &format!("\n/** {text} */");
        }
        types += &format!("\nexport type {name} = {};\n", type_of(definition));
    }
    let path = "sdk/plugin-sdk/src/generated.ts";
    if std::env::var_os("UPDATE_SDK").is_some() {
        fs::write(repo(path), &types).unwrap();
    }
    assert_eq!(read(path), types, "run with UPDATE_SDK=1");
}

/// The Lottie example ships its own small player: the animation must stay within what it draws,
/// and every file of the page must be servable without the network.
#[test]
fn lottie_example_is_self_contained() {
    let plugin = example("lottie-mascot");
    let mut grants = GrantStore::default();
    grants.approve(&plugin);
    let version = Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
    let root = AssetRoot::open(&plugin, &grants, &version).unwrap();
    let tab = &plugin.manifest.contributes.tabs[0];
    assert!(!tab.fallback.is_empty());
    let page = root.url(tab);
    let html = read("examples/plugins/lottie-mascot/ui/index.html");
    for file in ["style.css", "mascot.js", "player.js", "app.js"] {
        assert!(html.contains(&format!("\"{file}\"")), "{file}");
        let url = page.replace("index.html", file);
        root.resolve(&url, &grants).unwrap();
        // The only address is the SVG namespace, which is never requested.
        let text = read(&format!("examples/plugins/lottie-mascot/ui/{file}"));
        let text = text.replace("http://www.w3.org/2000/svg", "");
        assert!(!text.contains("://"), "{file} names a remote address");
    }

    let script = read("examples/plugins/lottie-mascot/ui/mascot.js");
    let (_, json) = script.split_once("window.ORBI = ").unwrap();
    let data: Value = serde_json::from_str(json.trim().trim_end_matches(';')).unwrap();
    assert_eq!(data["assets"], json!([]));
    fn drawable(items: &Value) {
        for item in items.as_array().unwrap() {
            match item["ty"].as_str().unwrap() {
                "gr" => drawable(&item["it"]),
                "el" | "rc" | "sh" | "fl" | "st" | "tr" => {}
                other => panic!("player.js does not draw {other}"),
            }
        }
    }
    for layer in data["layers"].as_array().unwrap() {
        assert_eq!(layer["ty"], 4, "only shape layers");
        drawable(&layer["shapes"]);
    }
}

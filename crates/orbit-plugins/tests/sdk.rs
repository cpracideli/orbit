//! Keeps `sdk/plugin-sdk` and `examples/plugins` in step with this crate.
//!
//! `UPDATE_SDK=1 cargo test -p orbit-plugins --test sdk` rewrites the generated types.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use orbit_plugins::bridge::{ErrorCode, Views};
use orbit_plugins::companion::load_companion;
use orbit_plugins::events::{Delivery, PluginEvent};
use orbit_plugins::hooks::{HookResult, Origin, PluginAction};
use orbit_plugins::manifest::{HookPoint, OnFailure, Runtime};
use orbit_plugins::sidebar::Tone;
use orbit_plugins::{inspect, AgentState, Capability, EventName, GrantStore, Manifest, Plugin};
use semver::Version;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

fn repo(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

fn read(path: &str) -> String {
    // Windows checkouts may use CRLF.
    fs::read_to_string(repo(path))
        .unwrap()
        .replace("\r\n", "\n")
}

fn schema() -> Value {
    serde_json::from_str(&read("sdk/plugin-sdk/schema/plugin-api.schema.json")).unwrap()
}

fn def(name: &str) -> Value {
    let found = schema()["$defs"][name].clone();
    assert!(!found.is_null(), "no definition {name}");
    found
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

/// An instance of a tagged object with every property.
fn sample(variant: &Value) -> Value {
    variant["properties"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(name, kind)| {
            let value = match kind.get("const") {
                Some(tag) => tag.clone(),
                None if kind["type"] == "array" => json!([]),
                None => json!("x"),
            };
            (name.clone(), value)
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

fn check_tagged<T: DeserializeOwned + std::fmt::Debug>(name: &str) {
    let mut tags = BTreeSet::new();
    for variant in def(name)["oneOf"].as_array().unwrap() {
        let tag = variant["properties"]["type"]["const"].as_str().unwrap();
        tags.insert(tag.to_string());
        let value = sample(variant);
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
    assert_eq!(keys(&json!(origin)), keys(&def("Origin")["properties"]));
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
    let definition = def("EventParams");
    for (event, variant) in events
        .into_iter()
        .zip(definition["oneOf"].as_array().unwrap())
    {
        let line = Delivery { event, dropped: 0 }.message().to_line();
        let sent: Value = serde_json::from_slice(&line).unwrap();
        assert_eq!(keys(&sent["params"]), keys(&variant["properties"]));
        assert_eq!(
            sent["params"]["event"],
            variant["properties"]["event"]["const"]
        );
    }
}

fn example(name: &str) -> Plugin {
    let orbit = Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
    // The same check as `orbit plugin validate`.
    inspect(&repo(&format!("examples/plugins/{name}")), &orbit).unwrap()
}

#[test]
fn bridge_methods_match_the_dispatcher() {
    let listed = strings(&def("BridgeMethod")["enum"]);

    // Every method the dispatcher has an arm for is listed.
    let source = read("crates/orbit-plugins/src/bridge.rs");
    let arms = source
        .split_once("fn check(")
        .and_then(|(_, rest)| rest.split_once("UnknownMethod, \"unknown method\""))
        .unwrap()
        .0;
    let found: BTreeSet<String> = arms
        .split('"')
        .skip(1)
        .step_by(2)
        .filter(|s| {
            s.split_once('.').is_some_and(|(a, b)| {
                !b.is_empty() && a.chars().chain(b.chars()).all(|c| c.is_ascii_alphabetic())
            }) && *s != "net.allow"
        })
        .map(String::from)
        .collect();
    assert_eq!(listed, found);

    // And every listed method is known.
    let plugin = example("custom-tab");
    let mut grants = GrantStore::default();
    grants.approve(&plugin);
    let origin = format!("orbit-plugin://{}/", plugin.manifest.id);
    let mut views = Views::default();
    views.open("1", plugin);
    for method in listed {
        let message = json!({ "v": 1, "id": "1", "view": "1", "method": method }).to_string();
        if let Err(refusal) = views.validate(&grants, "1", &origin, &message) {
            assert_ne!(refusal.error.code, ErrorCode::UnknownMethod, "{method}");
        }
    }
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
            "prompt-enricher",
            "sprite-companion",
            "tool-guard"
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
            let required = strings(&schema["required"]);
            let fields: Vec<_> = schema["properties"]
                .as_object()
                .unwrap()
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

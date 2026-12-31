//! Reads `sdk/plugin-sdk/schema/plugin-api.schema.json` and checks real messages against it.
//! Shared by the drift tests of this crate and of `apps/orbit`.

use std::path::PathBuf;

use serde_json::{json, Map, Value};

pub fn repo(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

pub fn schema() -> Value {
    let path = repo("sdk/plugin-sdk/schema/plugin-api.schema.json");
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

pub fn def(name: &str) -> Value {
    let found = schema()["$defs"][name].clone();
    assert!(!found.is_null(), "no definition {name}");
    found
}

/// The definition a `$ref` points to, or the schema itself.
pub fn resolve(schema: &Value) -> Value {
    match schema["$ref"].as_str() {
        Some(name) => def(name.rsplit('/').next().unwrap()),
        None => schema.clone(),
    }
}

/// Whether `value` has exactly the described shape. Covers the keywords the SDK schema uses.
pub fn fits(schema: &Value, value: &Value) -> bool {
    let schema = &resolve(schema);
    if let Some(expected) = schema.get("const") {
        return value == expected;
    }
    if let Some(values) = schema["enum"].as_array() {
        return values.contains(value);
    }
    if let Some(any) = schema["anyOf"].as_array() {
        return any.iter().any(|s| fits(s, value));
    }
    if let Some(one) = schema["oneOf"].as_array() {
        return one.iter().filter(|s| fits(s, value)).count() == 1;
    }
    match schema["type"].as_str() {
        None => true,
        Some("string") => value.is_string(),
        Some("integer") => value.is_i64() || value.is_u64(),
        Some("boolean") => value.is_boolean(),
        Some("null") => value.is_null(),
        Some("array") => value
            .as_array()
            .is_some_and(|items| items.iter().all(|item| fits(&schema["items"], item))),
        Some("object") => {
            let Some(object) = value.as_object() else {
                return false;
            };
            let Some(properties) = schema["properties"].as_object() else {
                return true;
            };
            let required = schema["required"].as_array().unwrap();
            required
                .iter()
                .all(|name| object.contains_key(name.as_str().unwrap()))
                && object
                    .iter()
                    .all(|(name, item)| properties.get(name).is_some_and(|s| fits(s, item)))
        }
        Some(other) => panic!("unsupported schema type {other}"),
    }
}

#[track_caller]
pub fn assert_fits(name: &str, value: &Value) {
    assert!(fits(&def(name), value), "not a {name}: {value}");
}

/// The members of a union that name a `method`, as `(method, schema of params)`.
pub fn methods(name: &str) -> Vec<(String, Value)> {
    let definition = def(name);
    let members = match definition["oneOf"].as_array() {
        Some(members) => members.clone(),
        None => vec![definition],
    };
    members
        .iter()
        .map(|member| {
            let properties = &member["properties"];
            let method = properties["method"]["const"].as_str().unwrap();
            (method.to_string(), resolve(&properties["params"]))
        })
        .collect()
}

/// An object with every property. `text` is used for the strings, by property name.
pub fn sample(object: &Value, text: impl Fn(&str) -> String) -> Value {
    let mut all = Map::new();
    for (name, kind) in object["properties"].as_object().unwrap() {
        let kind = resolve(kind);
        let value = if let Some(value) = kind.get("const") {
            value.clone()
        } else if let Some(values) = kind["enum"].as_array() {
            values[0].clone()
        } else {
            match kind["type"].as_str() {
                Some("string") => json!(text(name)),
                Some("array") => match resolve(&kind["items"])["enum"].as_array() {
                    Some(values) => json!(values),
                    None => json!([]),
                },
                Some("object") => json!({}),
                None => Value::Null,
                Some(other) => panic!("no sample for {other}"),
            }
        };
        all.insert(name.clone(), value);
    }
    Value::Object(all)
}

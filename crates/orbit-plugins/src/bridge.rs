//! The messages between a plugin tab (`window.orbit`) and Orbit.
//!
//! Every call is checked against the view that sent it, the origin of its
//! document and the current approval. This module only validates: the host
//! executes the returned [`Call`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::assets::SCHEME;
use crate::events::EventName;
use crate::grants::GrantStore;
use crate::manifest::{is_safe_path, Capability};
use crate::scan::Plugin;
use crate::storage::MAX_KEY_BYTES;

/// Version of the envelope.
pub const BRIDGE_VERSION: u64 = 1;
/// Largest message in either direction, in bytes.
pub const MAX_MESSAGE_BYTES: usize = 256 * 1024;
/// Longest message id, in bytes.
pub const MAX_MESSAGE_ID: usize = 64;

/// Why a call was refused, as the page sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    TooLarge,
    InvalidMessage,
    UnsupportedVersion,
    UnknownView,
    BadOrigin,
    UnknownMethod,
    InvalidParams,
    Denied,
    NotSupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BridgeError {
    pub code: ErrorCode,
    pub message: &'static str,
}

/// A refusal. `id` is absent when the message could not be trusted to have one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub id: Option<String>,
    pub error: BridgeError,
}

/// A validated call, ready to be executed.
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    Subscribe(EventName),
    Unsubscribe(EventName),
    RunCommand { command: String, args: Value },
    StorageGet { key: String },
    StorageSet { key: String, value: Value },
    ReadText { path: String },
    Theme,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub id: String,
    pub plugin: String,
    pub call: Call,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    v: u64,
    id: String,
    view: String,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Name {
    name: EventName,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Run {
    id: String,
    #[serde(default)]
    args: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Key {
    key: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    key: String,
    value: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FetchParams {
    url: String,
    #[serde(default, rename = "init")]
    _init: Option<serde_json::Map<String, Value>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Path {
    path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProcessParams {
    method: String,
    #[serde(default, rename = "params")]
    _params: Value,
}

fn refuse(code: ErrorCode, message: &'static str) -> BridgeError {
    BridgeError { code, message }
}

fn params<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, BridgeError> {
    // An omitted `params` means none.
    let value = match value {
        Value::Null => Value::Object(Default::default()),
        value => value,
    };
    // Serde would also accept an array for a struct.
    if !value.is_object() {
        return Err(refuse(ErrorCode::InvalidParams, "params must be an object"));
    }
    serde_json::from_value(value).map_err(|_| refuse(ErrorCode::InvalidParams, "invalid params"))
}

fn require(plugin: &Plugin, grants: &GrantStore, cap: Capability) -> Result<(), BridgeError> {
    if grants.allows(plugin, cap) {
        Ok(())
    } else {
        Err(refuse(ErrorCode::Denied, "capability not granted"))
    }
}

/// The open plugin views. Only the host adds to it.
#[derive(Debug, Default)]
pub struct Views {
    views: BTreeMap<String, Plugin>,
}

impl Views {
    /// Registers a view under an id chosen by the host.
    pub fn open(&mut self, view: impl Into<String>, plugin: Plugin) {
        self.views.insert(view.into(), plugin);
    }

    pub fn close(&mut self, view: &str) {
        self.views.remove(view);
    }

    /// Validates one message. `sender` is the view whose WebView delivered it
    /// and `origin` the URL of the document, both as the host knows them.
    pub fn validate(
        &self,
        grants: &GrantStore,
        sender: &str,
        origin: &str,
        message: &str,
    ) -> Result<Request, Refusal> {
        let anonymous = |code, text| Refusal {
            id: None,
            error: refuse(code, text),
        };
        if message.len() > MAX_MESSAGE_BYTES {
            return Err(anonymous(ErrorCode::TooLarge, "message too large"));
        }
        let plugin = self
            .views
            .get(sender)
            .ok_or_else(|| anonymous(ErrorCode::UnknownView, "unknown view"))?;
        let own = format!("{SCHEME}://{}", plugin.manifest.id);
        if !origin
            .strip_prefix(&own)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        {
            return Err(anonymous(ErrorCode::BadOrigin, "wrong origin"));
        }
        let envelope: Envelope = serde_json::from_str(message)
            .map_err(|_| anonymous(ErrorCode::InvalidMessage, "invalid message"))?;
        let id = envelope.id;
        if id.is_empty() || id.len() > MAX_MESSAGE_ID || !id.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(anonymous(ErrorCode::InvalidMessage, "invalid id"));
        }
        let fail = |error| Refusal {
            id: Some(id.clone()),
            error,
        };
        if envelope.v != BRIDGE_VERSION {
            return Err(fail(refuse(
                ErrorCode::UnsupportedVersion,
                "unsupported version",
            )));
        }
        if envelope.view != sender {
            return Err(fail(refuse(ErrorCode::UnknownView, "not this view")));
        }
        require(plugin, grants, Capability::UiTab).map_err(fail)?;
        let call = check(plugin, grants, &envelope.method, envelope.params).map_err(fail)?;
        Ok(Request {
            id,
            plugin: plugin.manifest.id.clone(),
            call,
        })
    }
}

/// The capability is checked before the params, so a denied plugin learns nothing.
fn check(
    plugin: &Plugin,
    grants: &GrantStore,
    method: &str,
    value: Value,
) -> Result<Call, BridgeError> {
    let need = |cap| require(plugin, grants, cap);
    let invalid = |text| refuse(ErrorCode::InvalidParams, text);
    let key = |key: String| {
        if key.is_empty() || key.len() > MAX_KEY_BYTES {
            Err(invalid("invalid key"))
        } else {
            Ok(key)
        }
    };
    let manifest = &plugin.manifest;
    Ok(match method {
        "events.subscribe" | "events.unsubscribe" => {
            need(Capability::EventsRead)?;
            let name = params::<Name>(value)?.name;
            if method == "events.subscribe" {
                Call::Subscribe(name)
            } else {
                Call::Unsubscribe(name)
            }
        }
        "commands.run" => {
            need(Capability::Commands)?;
            let run: Run = params(value)?;
            if !manifest.contributes.commands.iter().any(|c| c.id == run.id) {
                return Err(invalid("not a command of this plugin"));
            }
            Call::RunCommand {
                command: run.id,
                args: run.args,
            }
        }
        "storage.get" => {
            need(Capability::Storage)?;
            Call::StorageGet {
                key: key(params::<Key>(value)?.key)?,
            }
        }
        "storage.set" => {
            need(Capability::Storage)?;
            let entry: Entry = params(value)?;
            Call::StorageSet {
                key: key(entry.key)?,
                value: entry.value,
            }
        }
        "net.fetch" => {
            need(Capability::NetAllowlist)?;
            let fetch: FetchParams = params(value)?;
            if !is_allowed_url(&fetch.url, &manifest.net.allow) {
                return Err(refuse(ErrorCode::Denied, "host not in net.allow"));
            }
            return Err(refuse(
                ErrorCode::NotSupported,
                "net.fetch is not supported yet",
            ));
        }
        "workspace.readText" => {
            need(Capability::FsWorkspaceRead)?;
            let path = params::<Path>(value)?.path;
            if !is_safe_path(&path) {
                return Err(invalid("unsafe path"));
            }
            Call::ReadText { path }
        }
        "process.request" => {
            if manifest.process.is_none() {
                return Err(refuse(ErrorCode::Denied, "the plugin has no process"));
            }
            let request: ProcessParams = params(value)?;
            if request.method.is_empty() || request.method.len() > MAX_KEY_BYTES {
                return Err(invalid("invalid method"));
            }
            return Err(refuse(
                ErrorCode::NotSupported,
                "process.request is not supported yet",
            ));
        }
        "theme.current" => {
            params::<Empty>(value)?;
            Call::Theme
        }
        _ => return Err(refuse(ErrorCode::UnknownMethod, "unknown method")),
    })
}

/// An `https` URL whose `host:port` is listed. Credentials are refused.
fn is_allowed_url(url: &str, allow: &[String]) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    // Parsers disagree about backslashes, spaces and control characters.
    if url.contains(|c: char| c == '\\' || c.is_whitespace() || c.is_control()) {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let target = match authority.contains(':') {
        true => authority.to_string(),
        false => format!("{authority}:443"),
    };
    allow.contains(&target)
}

#[derive(Serialize)]
struct Reply<'a> {
    v: u64,
    id: Option<&'a str>,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a BridgeError>,
}

fn encode(reply: &Reply<'_>) -> Option<String> {
    serde_json::to_string(reply)
        .ok()
        .filter(|text| text.len() <= MAX_MESSAGE_BYTES)
}

/// The message answering a call. A result over the cap becomes an error.
pub fn reply(id: Option<&str>, outcome: Result<&Value, &BridgeError>) -> String {
    let message = |outcome: Result<_, _>| {
        encode(&Reply {
            v: BRIDGE_VERSION,
            id,
            ok: outcome.is_ok(),
            result: outcome.ok(),
            error: outcome.err(),
        })
    };
    let large = refuse(ErrorCode::TooLarge, "the result is too large");
    message(outcome)
        .or_else(|| message(Err(&large)))
        .unwrap_or_default()
}

/// The message delivering an event, or `None` when it is over the cap.
pub fn event(name: EventName, payload: &Value) -> Option<String> {
    #[derive(Serialize)]
    struct Push<'a> {
        v: u64,
        event: EventName,
        payload: &'a Value,
    }
    serde_json::to_string(&Push {
        v: BRIDGE_VERSION,
        event: name,
        payload,
    })
    .ok()
    .filter(|text| text.len() <= MAX_MESSAGE_BYTES)
}

//! JSON-RPC 2.0 messages, one JSON object per line. Batches are not supported.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// Largest message accepted or sent, in bytes, without the line break.
pub const MAX_MESSAGE_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Id {
    Number(i64),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Request {
        id: Id,
        method: String,
        params: Option<Value>,
    },
    Notification {
        method: String,
        params: Option<Value>,
    },
    Response {
        id: Id,
        result: Result<Value, RpcError>,
    },
}

impl Message {
    /// Parses one line. The error never quotes the content.
    pub fn parse(line: &[u8]) -> Result<Self, &'static str> {
        let mut map: Map<String, Value> =
            serde_json::from_slice(line).map_err(|_| "a message is not a JSON object")?;
        if map.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Err("a message is not JSON-RPC 2.0");
        }
        let id = match map.remove("id") {
            Some(id) => Some(serde_json::from_value(id).map_err(|_| "a message id is invalid")?),
            None => None,
        };
        if let Some(method) = map.remove("method") {
            let Value::String(method) = method else {
                return Err("a method is not a string");
            };
            let params = map.remove("params");
            if params
                .as_ref()
                .is_some_and(|p| !p.is_object() && !p.is_array())
            {
                return Err("params is not an object or a list");
            }
            return Ok(match id {
                Some(id) => Self::Request { id, method, params },
                None => Self::Notification { method, params },
            });
        }
        let id = id.ok_or("a message has no method and no id")?;
        let result = match (map.remove("result"), map.remove("error")) {
            (Some(result), None) => Ok(result),
            (None, Some(error)) => {
                Err(serde_json::from_value(error).map_err(|_| "an error is invalid")?)
            }
            _ => return Err("a response needs either a result or an error"),
        };
        Ok(Self::Response { id, result })
    }

    /// The message as one line, with the line break.
    pub fn to_line(&self) -> Vec<u8> {
        let (mut value, params) = match self {
            Self::Request { id, method, params } => (
                json!({ "jsonrpc": "2.0", "id": id, "method": method }),
                params.as_ref(),
            ),
            Self::Notification { method, params } => (
                json!({ "jsonrpc": "2.0", "method": method }),
                params.as_ref(),
            ),
            Self::Response { id, result } => (
                match result {
                    Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                    Err(error) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
                },
                None,
            ),
        };
        if let Some(params) = params {
            value["params"] = params.clone();
        }
        // JSON escapes line breaks inside strings, so this is always one line.
        let mut line = value.to_string().into_bytes();
        line.push(b'\n');
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip() {
        for message in [
            Message::Request {
                id: Id::Number(1),
                method: "a".into(),
                params: Some(json!({ "text": "two\nlines" })),
            },
            Message::Notification {
                method: "a".into(),
                params: None,
            },
            Message::Response {
                id: Id::Text("x".into()),
                result: Ok(Value::Null),
            },
            Message::Response {
                id: Id::Number(2),
                result: Err(RpcError {
                    code: -32601,
                    message: "no".into(),
                    data: None,
                }),
            },
        ] {
            let line = message.to_line();
            assert_eq!(line.iter().filter(|b| **b == b'\n').count(), 1);
            assert_eq!(Message::parse(&line), Ok(message));
        }
    }

    #[test]
    fn rejects_malformed_messages() {
        for line in [
            "",
            "hello",
            "[]",
            r#"{"method":"a"}"#,
            r#"{"jsonrpc":"1.0","method":"a"}"#,
            r#"{"jsonrpc":"2.0"}"#,
            r#"{"jsonrpc":"2.0","method":1}"#,
            r#"{"jsonrpc":"2.0","method":"a","params":1}"#,
            r#"{"jsonrpc":"2.0","method":"a","id":{}}"#,
            r#"{"jsonrpc":"2.0","id":1}"#,
            r#"{"jsonrpc":"2.0","id":1,"result":1,"error":{"code":1,"message":""}}"#,
            r#"{"jsonrpc":"2.0","id":1,"error":"no"}"#,
        ] {
            assert!(Message::parse(line.as_bytes()).is_err(), "{line}");
        }
    }
}

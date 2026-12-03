//! The two answers to a request, and what an incoming message is.

use serde_json::{json, Value};

/// A result for request `id`.
pub fn response(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

/// An error for request `id` (`Value::Null` when the request could not be read).
pub fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// What an incoming message is, by the members JSON-RPC 2.0 gives each kind.
#[derive(Debug, PartialEq)]
pub enum Message<'a> {
    /// A `method` with an `id`: the peer waits for an answer.
    Request {
        id: &'a Value,
        method: &'a str,
        params: &'a Value,
    },
    /// A `method` without an `id`.
    Notification { method: &'a str, params: &'a Value },
    /// No `method`: the answer to the request with this `id`. `error` is `None` when it is
    /// missing or `null`.
    Response {
        id: &'a Value,
        result: &'a Value,
        error: Option<&'a Value>,
    },
}

/// What `v` is. A `method` that is not a string reads as the empty method.
pub fn classify(v: &Value) -> Message<'_> {
    let params = &v["params"];
    match (v.get("method"), v.get("id")) {
        (Some(method), Some(id)) => Message::Request {
            id,
            method: method.as_str().unwrap_or_default(),
            params,
        },
        (Some(method), None) => Message::Notification {
            method: method.as_str().unwrap_or_default(),
            params,
        },
        (None, _) => Message::Response {
            id: &v["id"],
            result: &v["result"],
            error: v.get("error").filter(|e| !e.is_null()),
        },
    }
}

/// A request id as a map key: a string as it is, a number as JSON writes it, anything else `None`.
pub fn id_key(id: &Value) -> Option<String> {
    match id {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),

        _ => None,
    }
}

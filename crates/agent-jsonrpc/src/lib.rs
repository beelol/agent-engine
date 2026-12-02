//! JSON-RPC 2.0 over a line stream, one JSON object per line, as coding-agent harnesses speak it on
//! stdio: the Agent Client Protocol (`gemini --acp`), the Model Context Protocol's stdio
//! transport, and Codex's app server (which leaves out the `"jsonrpc"` member).
//!
//! - [`Peer`] writes requests (numbered from 1), notifications, results and errors, one line each,
//!   flushed.
//! - [`classify`] tells what an incoming message is; [`id_key`] is its id as a map key.
//! - [`read_frame`] reads one line with a bound, so a peer cannot make the reader hold an
//!   unbounded line.
//!
//! The JSON of every message is `serde_json`'s own, so its members are in the order `serde_json`
//! writes them; nothing here reorders, adds or drops a member.

use serde_json::{json, Value};
use std::io::{self, BufRead, Read, Write};

/// The error codes JSON-RPC 2.0 defines.
pub mod codes {
    pub const PARSE_ERROR: i64 = -32700;
    pub const INVALID_REQUEST: i64 = -32600;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;
    pub const INTERNAL_ERROR: i64 = -32603;
}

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

/// One line read by [`read_frame`].
#[derive(Debug, PartialEq, Eq)]
pub enum Frame {
    /// A line, with its line end when it had one.
    Line(Vec<u8>),
    /// A line longer than the bound; reading stops at the bound.
    TooLong,
    /// The stream ended.
    End,
}

/// Reads one line of at most `max` bytes.
pub fn read_frame<R: BufRead>(reader: &mut R, max: u64) -> io::Result<Frame> {
    let mut line = Vec::new();
    let n = reader.by_ref().take(max + 1).read_until(b'\n', &mut line)?;
    if n == 0 {
        return Ok(Frame::End);
    }
    if line.len() as u64 > max {
        return Ok(Frame::TooLong);
    }
    Ok(Frame::Line(line))
}

/// One side of a JSON-RPC conversation on a writer.
pub struct Peer<W: Write> {
    out: W,
    next: i64,
    versioned: bool,
}

impl<W: Write> Peer<W> {
    /// A peer whose messages carry `"jsonrpc": "2.0"`.
    pub fn new(out: W) -> Self {
        Self {
            out,
            next: 0,
            versioned: true,
        }
    }

    /// A peer whose messages leave out `"jsonrpc"`, as Codex's app server speaks.
    pub fn without_version(out: W) -> Self {
        Self {
            out,
            next: 0,
            versioned: false,
        }
    }

    /// Writes `v` as one line and flushes it.
    pub fn send(&mut self, v: &Value) -> io::Result<()> {
        writeln!(self.out, "{v}")?;
        self.out.flush()
    }

    fn message(&self, mut v: Value) -> Value {
        if self.versioned {
            v["jsonrpc"] = json!("2.0");
        }
        v
    }

    /// Sends request `method` and returns its id: 1 for the first, then one more each time.
    pub fn request(&mut self, method: &str, params: Value) -> io::Result<i64> {
        self.next += 1;
        let id = self.next;
        let v = self.message(json!({"id": id, "method": method, "params": params}));
        self.send(&v)?;
        Ok(id)
    }

    pub fn notify(&mut self, method: &str, params: Value) -> io::Result<()> {
        let v = self.message(json!({"method": method, "params": params}));
        self.send(&v)
    }

    /// Answers request `id` with `result`.
    pub fn reply(&mut self, id: &Value, result: Value) -> io::Result<()> {
        let v = self.message(json!({"id": id, "result": result}));
        self.send(&v)
    }

    /// Answers request `id` with an error.
    pub fn refuse(&mut self, id: &Value, code: i64, message: &str) -> io::Result<()> {
        let v = self.message(json!({"id": id, "error": {"code": code, "message": message}}));
        self.send(&v)
    }

    pub fn get_mut(&mut self) -> &mut W {
        &mut self.out
    }

    pub fn into_inner(self) -> W {
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(peer: Peer<Vec<u8>>) -> Vec<String> {
        String::from_utf8(peer.into_inner())
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn messages_are_written_one_per_line_as_serde_json_writes_them() {
        let mut peer = Peer::new(Vec::new());
        assert_eq!(
            peer.request(
                "initialize",
                json!({"protocolVersion": 1, "clientCapabilities": {}})
            )
            .unwrap(),
            1
        );
        assert_eq!(
            peer.request("session/new", json!({"cwd": "/w"})).unwrap(),
            2
        );
        peer.notify("session/cancel", json!({"sessionId": "s"}))
            .unwrap();
        peer.reply(&json!(7), json!({"outcome": {"outcome": "cancelled"}}))
            .unwrap();
        peer.refuse(&json!("x"), codes::METHOD_NOT_FOUND, "not offered")
            .unwrap();
        // Each line is exactly what `json!` with the same members writes, so a switch to the peer
        // changes no byte on the wire.
        assert_eq!(lines(peer), [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": 1, "clientCapabilities": {}}}).to_string(),
            json!({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {"cwd": "/w"}}).to_string(),
            json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "s"}}).to_string(),
            json!({"jsonrpc": "2.0", "id": 7, "result": {"outcome": {"outcome": "cancelled"}}}).to_string(),
            json!({"jsonrpc": "2.0", "id": "x", "error": {"code": -32601, "message": "not offered"}}).to_string(),
        ]);
        assert_eq!(
            response(json!(3), json!({})),
            json!({"jsonrpc": "2.0", "id": 3, "result": {}})
        );
        assert_eq!(
            error(Value::Null, codes::PARSE_ERROR, "invalid JSON").to_string(),
            r#"{"error":{"code":-32700,"message":"invalid JSON"},"id":null,"jsonrpc":"2.0"}"#
        );
    }

    #[test]
    fn an_unversioned_peer_leaves_out_jsonrpc() {
        let mut peer = Peer::without_version(Vec::new());
        peer.request("turn/interrupt", json!({"threadId": "t"}))
            .unwrap();
        assert_eq!(
            lines(peer),
            [r#"{"id":1,"method":"turn/interrupt","params":{"threadId":"t"}}"#]
        );
    }

    #[test]
    fn messages_are_told_apart_by_their_members() {
        let request = json!({"jsonrpc": "2.0", "id": 4, "method": "session/request_permission", "params": {"options": []}});
        assert_eq!(
            classify(&request),
            Message::Request {
                id: &json!(4),
                method: "session/request_permission",
                params: &json!({"options": []})
            }
        );
        let note = json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {}}});
        assert_eq!(
            classify(&note),
            Message::Notification {
                method: "session/update",
                params: &json!({"update": {}})
            }
        );
        let answer = json!({"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s"}});
        assert_eq!(
            classify(&answer),
            Message::Response {
                id: &json!(1),
                result: &json!({"sessionId": "s"}),
                error: None
            }
        );
        let failed = json!({"id": 2, "error": {"code": -32000, "message": "no"}, "result": null});
        assert!(
            matches!(classify(&failed), Message::Response { error: Some(e), .. } if e["code"] == -32000)
        );
        let null_error = json!({"id": 2, "error": null, "result": 5});
        assert!(matches!(
            classify(&null_error),
            Message::Response { error: None, .. }
        ));
        assert_eq!(id_key(&json!("a")), Some("a".into()));
        assert_eq!(id_key(&json!(12)), Some("12".into()));
        assert_eq!(id_key(&Value::Null), None);
    }

    #[test]
    fn frames_are_bounded() {
        let mut input = io::Cursor::new(b"{\"id\":1}\n0123456789ABCDEF\nlast".to_vec());
        assert_eq!(
            read_frame(&mut input, 16).unwrap(),
            Frame::Line(b"{\"id\":1}\n".to_vec())
        );
        assert_eq!(read_frame(&mut input, 16).unwrap(), Frame::TooLong);
        let mut rest = io::Cursor::new(b"last".to_vec());
        assert_eq!(
            read_frame(&mut rest, 16).unwrap(),
            Frame::Line(b"last".to_vec())
        );
        assert_eq!(read_frame(&mut rest, 16).unwrap(), Frame::End);
    }
}

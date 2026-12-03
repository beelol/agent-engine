//! The writing side of a conversation.

use serde_json::{json, Value};
use std::io::{self, Write};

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

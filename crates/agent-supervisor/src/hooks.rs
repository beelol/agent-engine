//! What an app adds to the supervisor: which lines are recorded, and its own control operations.

use serde_json::Value;
use std::process::ChildStdin;
use std::sync::{Arc, Mutex};

/// What becomes of one line the child printed, or of one write to its stdin.
#[derive(Debug, PartialEq, Eq)]
pub enum Line {
    /// Recorded as printed.
    Record,
    /// Recorded as these bytes instead.
    Replace(Vec<u8>),
    /// Not recorded.
    Drop,
}

/// The child as a control operation sees it.
pub struct Child {
    pub pid: u32,
    /// The child's stdin, or `None` once it is closed.
    pub stdin: Arc<Mutex<Option<ChildStdin>>>,
}

/// What an app adds to the supervisor. Every method has a default that adds nothing.
pub trait Hooks: Send + Sync + 'static {
    /// A complete line the child printed on `stream` (`o` or `e`), with its line end, or what was
    /// left without one when the stream ended, before it is recorded.
    fn line(&self, stream: &str, line: &[u8]) -> Line {
        let _ = (stream, line);
        Line::Record
    }

    /// What was written to the child's stdin (stream `i`), one write at a time: the launch's initial
    /// stdin or one `stdin` request's data, before it is recorded. The child receives `data`
    /// unchanged whatever this returns.
    fn input(&self, data: &[u8]) -> Line {
        let _ = data;
        Line::Record
    }

    /// A control request whose `op` the supervisor does not handle itself: the reply, or `None`
    /// for "unknown op".
    fn control(&self, msg: &Value, child: &Child) -> Option<Value> {
        let _ = (msg, child);
        None
    }

    /// When the launch's deadline passes: the file written to the run directory (holding the
    /// deadline) before any signal is sent, so an app that reattaches can tell this stop from an
    /// interrupt or a failure, and the note recorded on stream `x`.
    fn deadline(&self) -> (&'static str, &'static str) {
        ("deadline.requested", "execution deadline elapsed")
    }
}

/// No hooks: everything is recorded and only the supervisor's own operations are answered.
pub struct NoHooks;

impl Hooks for NoHooks {}

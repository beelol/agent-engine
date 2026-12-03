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

pub mod codes;
mod frame;
mod message;
mod peer;

pub use frame::{read_frame, Frame};
pub use message::{classify, error, id_key, response, Message};
pub use peer::Peer;

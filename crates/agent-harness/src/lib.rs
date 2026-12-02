//! What coding-agent harnesses (Codex, Claude Code, OpenCode) print, read without guessing.
//!
//! - [`limits`]: the usage limits a harness reports for an account, and nothing estimated.
//! - [`capture`]: a usage-limit turn's output, scrubbed of personal data so it can be kept as a
//!   fixture.
//! - [`redact`]: best-effort removal of secrets from text and JSON before it is stored or shown.

pub mod capture;
pub mod limits;
pub mod redact;

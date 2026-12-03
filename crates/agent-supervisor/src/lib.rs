//! A per-run supervisor process. An app starts one supervisor per child process (a coding-agent
//! harness, say). The supervisor owns the child's pipes, records its output to append-only segment
//! files, and accepts stdin and signal commands on a private control socket. Because it runs in its
//! own session, the child's work survives a crash or restart of the app, which reattaches by
//! reading the run directory.
//!
//! The run directory holds:
//! - `launch.json`, written by the app before it starts the supervisor ([`LaunchFile`]);
//! - `shim.json` once the child runs ([`ShimInfo`]) and `exit.json` when it ended ([`ExitInfo`]);
//! - the output segments, `output-000000.log` and on ([`segment_path`]), one JSON record per line:
//!   `{"t": ms, "s": stream, "d": text}`, with `"trunc": true` when a line was cut at
//!   [`MAX_LINE_BYTES`]. Streams: `o` stdout, `e` stderr, `i` what was written to stdin, `x` the
//!   supervisor's own notes;
//! - `partial-<stream>` while a short line waits for its end ([`PARTIAL_PREFIX`]).
//!
//! Every file the supervisor creates there is readable and writable by its owner only (0600).
//!
//! The control socket takes one JSON request per line and answers each with one JSON line: `ping`,
//! `stdin` (`data`), `close_stdin` and `signal` (`sig`: SIGINT, SIGTERM or SIGKILL, sent to the
//! child's process group). Only the user that runs the supervisor may connect. An app adds its own
//! operations, and decides what of the child's output and input is recorded, with [`Hooks`].

mod control_socket;
mod deadline;
mod hooks;
mod output_pump;
#[cfg(test)]
mod recording_tests;
mod run_dir;
mod segment_writer;
mod supervise;

pub use control_socket::{control, control_with_timeout, peer_uid, peer_uid_fd};
pub use hooks::{Child, Hooks, Line, NoHooks};
pub use output_pump::PARTIAL_PREFIX;
pub use run_dir::{now_ms, ExitInfo, LaunchFile, ShimInfo};
pub use segment_writer::{segment_path, MAX_LINE_BYTES, SEGMENT_BYTES};
pub use supervise::{run, run_with};

//! Stops the child when the launch's deadline passes.

use crate::run_dir::{now_ms, private_write};
use crate::segment_writer::SegmentWriter;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub(crate) fn watch_deadline(
    dir: PathBuf,
    child_pid: u32,
    deadline_ms: u64,
    out: Arc<Mutex<SegmentWriter>>,
    (marker, note): (&'static str, &'static str),
) -> std::sync::mpsc::Sender<()> {
    use std::sync::mpsc::{channel, RecvTimeoutError};
    let (done, stopped) = channel();
    std::thread::spawn(move || {
        let wait_ms = deadline_ms.saturating_sub(now_ms());
        if !matches!(
            stopped.recv_timeout(Duration::from_millis(wait_ms)),
            Err(RecvTimeoutError::Timeout)
        ) {
            return;
        }

        // The marker is written before the signal so an app that reattaches can distinguish
        // this stop from a user interrupt or a failure of the child.
        let _ = private_write(&dir.join(marker), deadline_ms.to_string().as_bytes());
        out.lock().unwrap().record("x", note.as_bytes());
        for (signal, next_wait) in [
            (libc::SIGINT, Some(10_000)),
            (libc::SIGTERM, Some(5_000)),
            (libc::SIGKILL, None),
        ] {
            let _ = unsafe { libc::kill(-(child_pid as i32), signal) };
            if let Some(wait_ms) = next_wait {
                if !matches!(
                    stopped.recv_timeout(Duration::from_millis(wait_ms)),
                    Err(RecvTimeoutError::Timeout)
                ) {
                    return;
                }
            }
        }
    });

    done
}

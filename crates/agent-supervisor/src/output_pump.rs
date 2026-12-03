//! Reads one of the child's output streams and records it line by line.

use crate::hooks::{Hooks, Line};
use crate::run_dir::private_write;
use crate::segment_writer::SegmentWriter;
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Mutex};

pub(crate) fn pump<R: Read + Send + 'static, H: Hooks>(
    reader: R,
    stream: &'static str,
    out: Arc<Mutex<SegmentWriter>>,
    hooks: Arc<H>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let dir = out.lock().unwrap().dir.clone();
        let mut reader = reader;
        let handle = |buf: &[u8]| match hooks.line(stream, buf) {
            Line::Record => out.lock().unwrap().record(stream, buf),
            Line::Replace(bytes) => out.lock().unwrap().record(stream, &bytes),
            Line::Drop => {}
        };
        // Complete lines are recorded exactly as before; what is left after the last line end
        // waits for its end (or for the stream's end).
        let mut rest: Vec<u8> = Vec::new();
        let mut chunk = vec![0u8; 64 * 1024];
        let mut shown = false;
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
                Ok(n) => {
                    rest.extend_from_slice(&chunk[..n]);
                    let mut start = 0;
                    while let Some(at) = rest[start..].iter().position(|b| *b == b'\n') {
                        handle(&rest[start..start + at + 1]);
                        start += at + 1;
                    }

                    rest.drain(..start);
                    shown = show_partial(&dir, stream, &rest, shown);
                }
            }
        }

        if !rest.is_empty() {
            handle(&rest);
        }

        show_partial(&dir, stream, &[], shown);
    })
}

/// A short line with no end yet (a prompt such as "Continue? [y/N] "), where the app can read it
/// to see that the child waits on someone. Removed once the line ends. Only short text: a long
/// JSON line still arriving is not a prompt.
pub const PARTIAL_PREFIX: &str = "partial-";
pub(crate) fn show_partial(dir: &Path, stream: &str, rest: &[u8], shown: bool) -> bool {
    let path = dir.join(format!("{PARTIAL_PREFIX}{stream}"));
    if !rest.is_empty() && rest.len() <= 1024 && rest.first() != Some(&b'{') {
        let _ = private_write(&path, rest);
        true
    } else {
        if shown {
            let _ = std::fs::remove_file(&path);
        }

        false
    }
}

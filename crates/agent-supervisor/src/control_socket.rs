//! The control socket: who may connect, the requests the supervisor answers, and the client call.

use crate::hooks::{Child, Hooks};
use crate::segment_writer::{record_input, SegmentWriter};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Effective UID of the connected peer (portable boundary: getpeereid on macOS/BSD,
/// SO_PEERCRED on Linux).
pub fn peer_uid(conn: &UnixStream) -> Option<u32> {
    peer_uid_fd(std::os::unix::io::AsRawFd::as_raw_fd(conn))
}

#[cfg(not(target_os = "linux"))]
pub fn peer_uid_fd(fd: i32) -> Option<u32> {
    let mut uid: libc::uid_t = 0;
    let mut gid: libc::gid_t = 0;
    let rc = unsafe { libc::getpeereid(fd, &mut uid, &mut gid) };

    if rc == 0 {
        Some(uid)
    } else {
        None
    }
}

#[cfg(target_os = "linux")]
pub fn peer_uid_fd(fd: i32) -> Option<u32> {
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let rc = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut cred as *mut _ as *mut libc::c_void,
            &mut len,
        )
    };

    if rc == 0 {
        Some(cred.uid)
    } else {
        None
    }
}

pub(crate) fn handle_control<H: Hooks>(
    conn: UnixStream,
    child: Child,
    out: Arc<Mutex<SegmentWriter>>,
    hooks: Arc<H>,
) {
    let mut writer = match conn.try_clone() {
        Ok(w) => w,
        Err(_) => return,
    };
    let reader = BufReader::new(conn.take(1024 * 1024));

    for line in reader.lines() {
        let Ok(line) = line else { break };
        let reply = match serde_json::from_str::<serde_json::Value>(&line) {
            Ok(msg) => match msg["op"].as_str() {
                Some("ping") => serde_json::json!({"ok": true, "child_pid": child.pid}),
                Some("stdin") => {
                    let data = msg["data"].as_str().unwrap_or_default();
                    let mut guard = child.stdin.lock().unwrap();
                    match guard.as_mut() {
                        Some(pipe) => {
                            let ok = pipe
                                .write_all(data.as_bytes())
                                .and_then(|_| pipe.flush())
                                .is_ok();
                            drop(guard);
                            if ok {
                                record_input(&out, hooks.as_ref(), data.as_bytes());
                            }

                            serde_json::json!({"ok": ok})
                        }
                        None => serde_json::json!({"ok": false, "error": "stdin closed"}),
                    }
                }
                Some("close_stdin") => {
                    child.stdin.lock().unwrap().take();
                    serde_json::json!({"ok": true})
                }
                Some("signal") => {
                    let sig = msg["sig"].as_i64().unwrap_or(libc::SIGINT as i64) as i32;
                    if ![libc::SIGINT, libc::SIGTERM, libc::SIGKILL].contains(&sig) {
                        serde_json::json!({"ok": false, "error": "signal not allowed"})
                    } else {
                        let rc = unsafe { libc::kill(-(child.pid as i32), sig) };
                        out.lock().unwrap().record(
                            "x",
                            format!("signal {sig} sent to process group").as_bytes(),
                        );
                        serde_json::json!({"ok": rc == 0})
                    }
                }
                _ => hooks
                    .control(&msg, &child)
                    .unwrap_or_else(|| serde_json::json!({"ok": false, "error": "unknown op"})),
            },
            Err(_) => serde_json::json!({"ok": false, "error": "malformed"}),
        };
        let mut text = reply.to_string();
        text.push('\n');
        if writer.write_all(text.as_bytes()).is_err() {
            break;
        }
    }
}

/// Sends one control request and reads its reply, with a 5-second timeout.
pub fn control(socket: &Path, msg: &serde_json::Value) -> anyhow::Result<serde_json::Value> {
    control_with_timeout(socket, msg, Duration::from_secs(5))
}

pub fn control_with_timeout(
    socket: &Path,
    msg: &serde_json::Value,
    timeout: Duration,
) -> anyhow::Result<serde_json::Value> {
    let mut conn = UnixStream::connect(socket)?;
    conn.set_read_timeout(Some(timeout))?;
    conn.set_write_timeout(Some(timeout))?;
    let mut text = msg.to_string();
    text.push('\n');
    conn.write_all(text.as_bytes())?;
    let mut reader = BufReader::new(conn);
    let mut line = String::new();
    reader.read_line(&mut line)?;

    Ok(serde_json::from_str(&line)?)
}

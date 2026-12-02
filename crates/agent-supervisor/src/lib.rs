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

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const SEGMENT_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_LINE_BYTES: usize = 256 * 1024;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LaunchFile {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub env: BTreeMap<String, String>,
    /// Text written to stdin immediately after spawn (for stream-json harnesses).
    #[serde(default)]
    pub initial_stdin: Option<String>,
    /// Close stdin after the initial write (one-shot CLIs).
    #[serde(default)]
    pub close_stdin: bool,
    pub control_socket: String,
    /// Absolute deadline (milliseconds since the epoch) for the child. The supervisor enforces it
    /// even when the app that started it is unavailable: it writes [`Hooks::deadline`]'s marker
    /// file, then sends SIGINT, SIGTERM and SIGKILL to the child's process group, 10 and 5 seconds
    /// apart, until the child ends.
    #[serde(default)]
    pub auto_execution_deadline_ms: Option<u64>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ShimInfo {
    pub shim_pid: u32,
    pub child_pid: u32,
    pub started_ms: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ExitInfo {
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub spawn_error: Option<String>,
    pub ended_ms: u64,
}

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

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Opens `path` for appending, created readable by its owner only: what the child printed, what it
/// was sent and how it ended can hold prompts, paths and secrets.
fn private_append(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
}

/// Writes `bytes` to `path`, created readable by its owner only.
fn private_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?
        .write_all(bytes)
}

pub fn segment_path(dir: &Path, n: u64) -> PathBuf {
    dir.join(format!("output-{n:06}.log"))
}

struct SegmentWriter {
    dir: PathBuf,
    n: u64,
    file: std::fs::File,
    len: u64,
}

impl SegmentWriter {
    fn open(dir: &Path) -> std::io::Result<Self> {
        let mut n = 0;
        while segment_path(dir, n + 1).exists() {
            n += 1;
        }
        let file = private_append(&segment_path(dir, n))?;
        let len = file.metadata()?.len();
        Ok(Self {
            dir: dir.to_path_buf(),
            n,
            file,
            len,
        })
    }

    fn record(&mut self, stream: &str, data: &[u8]) {
        let mut truncated = false;
        let slice = if data.len() > MAX_LINE_BYTES {
            truncated = true;
            &data[..MAX_LINE_BYTES]
        } else {
            data
        };
        let text = String::from_utf8_lossy(slice);
        let text = text.trim_end_matches(['\n', '\r']);
        let mut rec = serde_json::json!({"t": now_ms(), "s": stream, "d": text});
        if truncated {
            rec["trunc"] = serde_json::Value::Bool(true);
        }
        let mut line = rec.to_string();
        line.push('\n');
        if self.len + line.len() as u64 > SEGMENT_BYTES && self.len > 0 {
            if let Ok(file) = private_append(&segment_path(&self.dir, self.n + 1)) {
                self.n += 1;
                self.file = file;
                self.len = 0;
            }
        }
        if self.file.write_all(line.as_bytes()).is_ok() {
            self.len += line.len() as u64;
            let _ = self.file.flush();
        }
    }
}

/// Records what was written to the child's stdin as [`Hooks::input`] decides.
fn record_input<H: Hooks>(out: &Mutex<SegmentWriter>, hooks: &H, data: &[u8]) {
    match hooks.input(data) {
        Line::Record => out.lock().unwrap().record("i", data),
        Line::Replace(bytes) => out.lock().unwrap().record("i", &bytes),
        Line::Drop => {}
    }
}

fn write_json(path: &Path, value: &impl Serialize) {
    let tmp = path.with_extension("tmp");
    if let Ok(text) = serde_json::to_vec(value) {
        if private_write(&tmp, &text).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

fn pump<R: Read + Send + 'static, H: Hooks>(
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
fn show_partial(dir: &Path, stream: &str, rest: &[u8], shown: bool) -> bool {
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

fn watch_deadline(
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

/// Supervises the child `<dir>/launch.json` describes until it ends, with no hooks. This is what
/// the `agent-supervisor <run-dir>` binary runs.
pub fn run(dir: PathBuf) -> anyhow::Result<()> {
    run_with(dir, |_, _| Ok(NoHooks))
}

/// Supervises the child `<dir>/launch.json` describes until it ends. `hooks` is made from the run
/// directory and the launch file's bytes (so an app can read its own fields from it) before the
/// child starts.
pub fn run_with<H: Hooks>(
    dir: PathBuf,
    hooks: impl FnOnce(&Path, &[u8]) -> anyhow::Result<H>,
) -> anyhow::Result<()> {
    let bytes = std::fs::read(dir.join("launch.json"))?;
    let launch: LaunchFile = serde_json::from_slice(&bytes)?;
    let hooks = Arc::new(hooks(&dir, &bytes)?);
    unsafe {
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
        libc::signal(libc::SIGINT, libc::SIG_IGN);
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
    let out = Arc::new(Mutex::new(SegmentWriter::open(&dir)?));
    let mut cmd = Command::new(&launch.program);
    cmd.args(&launch.args)
        .current_dir(&launch.cwd)
        .env_clear()
        .envs(&launch.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    unsafe {
        cmd.pre_exec(|| {
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            libc::signal(libc::SIGHUP, libc::SIG_DFL);
            libc::signal(libc::SIGPIPE, libc::SIG_DFL);
            Ok(())
        });
    }
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(error) => {
            out.lock()
                .unwrap()
                .record("x", format!("spawn failed: {error}").as_bytes());
            write_json(
                &dir.join("exit.json"),
                &ExitInfo {
                    code: None,
                    signal: None,
                    spawn_error: Some(error.to_string()),
                    ended_ms: now_ms(),
                },
            );
            return Ok(());
        }
    };
    let child_pid = child.id();
    write_json(
        &dir.join("shim.json"),
        &ShimInfo {
            shim_pid: std::process::id(),
            child_pid,
            started_ms: now_ms(),
        },
    );
    let deadline_watch = launch.auto_execution_deadline_ms.map(|deadline| {
        watch_deadline(
            dir.clone(),
            child_pid,
            deadline,
            out.clone(),
            hooks.deadline(),
        )
    });
    let stdin = Arc::new(Mutex::new(child.stdin.take()));
    let t_out = pump(
        child.stdout.take().unwrap(),
        "o",
        out.clone(),
        hooks.clone(),
    );
    let t_err = pump(
        child.stderr.take().unwrap(),
        "e",
        out.clone(),
        hooks.clone(),
    );
    let sock_path = PathBuf::from(&launch.control_socket);
    let _ = std::fs::remove_file(&sock_path);
    let listener = UnixListener::bind(&sock_path)?;
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600));
    }
    let uid = unsafe { libc::getuid() };
    {
        let stdin = stdin.clone();
        let out = out.clone();
        let hooks = hooks.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming().flatten() {
                if peer_uid(&conn) != Some(uid) {
                    continue;
                }
                let child = Child {
                    pid: child_pid,
                    stdin: stdin.clone(),
                };
                let out = out.clone();
                let hooks = hooks.clone();
                std::thread::spawn(move || handle_control(conn, child, out, hooks));
            }
        });
    }

    // Bring supervisor control online before writing initial input. A child that does not read
    // stdin can fill the pipe; a stop must still be able to signal that child and let this write
    // return.
    if let Some(text) = &launch.initial_stdin {
        if let Some(pipe) = stdin.lock().unwrap().as_mut() {
            let _ = pipe.write_all(text.as_bytes());
            let _ = pipe.flush();
        }
        record_input(&out, hooks.as_ref(), text.as_bytes());
    }
    if launch.close_stdin {
        stdin.lock().unwrap().take();
    }

    let status = child.wait();
    if let Some(done) = deadline_watch {
        let _ = done.send(());
    }
    // Grandchildren may keep the pipes open; do not block exit on them forever.
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while (!t_out.is_finished() || !t_err.is_finished()) && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let (code, signal) = match status {
        Ok(status) => {
            use std::os::unix::process::ExitStatusExt;
            (status.code(), status.signal())
        }
        Err(_) => (None, None),
    };
    write_json(
        &dir.join("exit.json"),
        &ExitInfo {
            code,
            signal,
            spawn_error: None,
            ended_ms: now_ms(),
        },
    );
    let _ = std::fs::remove_file(&sock_path);
    Ok(())
}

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

fn handle_control<H: Hooks>(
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

#[cfg(test)]
mod tests {
    use super::*;

    struct Hide;
    impl Hooks for Hide {
        fn line(&self, stream: &str, line: &[u8]) -> Line {
            match (stream, line) {
                ("o", b"secret\n") => Line::Drop,
                ("o", b"name\n") => Line::Replace(b"[name]\n".to_vec()),
                _ => Line::Record,
            }
        }
    }

    fn records(dir: &Path) -> Vec<Value> {
        let mut out = Vec::new();
        let mut n = 0;
        while segment_path(dir, n).exists() || n == 0 {
            if let Ok(text) = std::fs::read_to_string(segment_path(dir, n)) {
                out.extend(
                    text.lines()
                        .map(|l| serde_json::from_str::<Value>(l).unwrap()),
                );
            }
            n += 1;
        }
        out
    }

    #[test]
    fn lines_are_recorded_replaced_or_dropped_and_a_short_unended_line_is_shown() {
        let dir = tempfile::tempdir().unwrap();
        let out = Arc::new(Mutex::new(SegmentWriter::open(dir.path()).unwrap()));
        let input = std::io::Cursor::new(b"one\r\nsecret\nname\nContinue? [y/N] ".to_vec());
        pump(input, "o", out.clone(), Arc::new(Hide))
            .join()
            .unwrap();
        let data: Vec<_> = records(dir.path())
            .iter()
            .map(|r| {
                (
                    r["s"].as_str().unwrap().to_string(),
                    r["d"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        assert_eq!(
            data,
            [("o", "one"), ("o", "[name]"), ("o", "Continue? [y/N] ")]
                .map(|(s, d)| (s.to_string(), d.to_string()))
        );
        assert!(
            !dir.path().join("partial-o").exists(),
            "removed once the stream ended"
        );
        assert!(show_partial(dir.path(), "e", b"Proceed? ", false));
        assert_eq!(
            std::fs::read(dir.path().join("partial-e")).unwrap(),
            b"Proceed? "
        );
        assert!(
            !show_partial(dir.path(), "e", b"{\"partial\": ", true),
            "a JSON line still arriving is not a prompt"
        );
        assert!(!dir.path().join("partial-e").exists());
    }

    struct HideInput;
    impl Hooks for HideInput {
        fn input(&self, data: &[u8]) -> Line {
            match data {
                b"token=abc\n" => Line::Replace(b"token=[redacted]\n".to_vec()),
                b"secret\n" => Line::Drop,
                _ => Line::Record,
            }
        }
    }

    #[test]
    fn stdin_is_written_unchanged_and_recorded_as_the_input_hook_decides() {
        let dir = tempfile::tempdir().unwrap();
        let out = Arc::new(Mutex::new(SegmentWriter::open(dir.path()).unwrap()));
        let mut cat = Command::new("cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let child = Child {
            pid: cat.id(),
            stdin: Arc::new(Mutex::new(cat.stdin.take())),
        };
        let (mut client, server) = UnixStream::pair().unwrap();
        let control = {
            let out = out.clone();
            std::thread::spawn(move || handle_control(server, child, out, Arc::new(HideInput)))
        };
        let mut replies = BufReader::new(client.try_clone().unwrap());
        for (op, data) in [
            ("stdin", "hello\n"),
            ("stdin", "token=abc\n"),
            ("stdin", "secret\n"),
            ("close_stdin", ""),
        ] {
            writeln!(client, "{}", serde_json::json!({"op": op, "data": data})).unwrap();
            let mut reply = String::new();
            replies.read_line(&mut reply).unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(&reply).unwrap()["ok"],
                true,
                "{op}"
            );
        }
        client.shutdown(std::net::Shutdown::Both).unwrap();
        control.join().unwrap();

        let mut echoed = String::new();
        cat.stdout
            .take()
            .unwrap()
            .read_to_string(&mut echoed)
            .unwrap();
        cat.wait().unwrap();
        assert_eq!(
            echoed, "hello\ntoken=abc\nsecret\n",
            "the child gets every write"
        );
        let recorded: Vec<_> = records(dir.path())
            .iter()
            .map(|r| r["d"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(
            recorded,
            ["hello", "token=[redacted]"],
            "line ends are trimmed"
        );
    }

    #[test]
    fn what_the_supervisor_writes_is_readable_by_its_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let mut writer = SegmentWriter::open(dir.path()).unwrap();
        writer.record("i", b"a prompt");
        writer.len = SEGMENT_BYTES;
        writer.record("o", b"next segment");
        show_partial(dir.path(), "o", b"Password: ", false);
        write_json(&dir.path().join("exit.json"), &serde_json::json!({}));
        for name in [
            "output-000000.log",
            "output-000001.log",
            "partial-o",
            "exit.json",
        ] {
            let mode = std::fs::metadata(dir.path().join(name))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "{name}");
        }
    }

    #[test]
    fn a_long_line_is_cut_and_segments_roll_over() {
        let dir = tempfile::tempdir().unwrap();
        let mut writer = SegmentWriter::open(dir.path()).unwrap();
        writer.record("o", &vec![b'a'; MAX_LINE_BYTES + 10]);
        let first = records(dir.path());
        assert_eq!(first.len(), 1);
        assert_eq!(first[0]["trunc"], true);
        assert_eq!(first[0]["d"].as_str().unwrap().len(), MAX_LINE_BYTES);
        writer.len = SEGMENT_BYTES;
        writer.record("e", b"next");
        assert!(
            segment_path(dir.path(), 1).exists(),
            "a full segment rolls over to the next file"
        );
        let reopened = SegmentWriter::open(dir.path()).unwrap();
        assert_eq!(
            reopened.n, 1,
            "a reopened writer appends to the newest segment"
        );
    }
}

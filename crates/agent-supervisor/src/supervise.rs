//! Starts the child a run directory describes and supervises it until it ends.

use crate::control_socket::{handle_control, peer_uid};
use crate::deadline::watch_deadline;
use crate::hooks::{Child, Hooks, NoHooks};
use crate::output_pump::pump;
use crate::run_dir::{now_ms, write_json, ExitInfo, LaunchFile, ShimInfo};
use crate::segment_writer::{record_input, SegmentWriter};
use std::io::Write;
use std::os::unix::net::UnixListener;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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

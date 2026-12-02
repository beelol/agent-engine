//! The supervisor binary with a real child: its output is recorded, stdin and signals go through
//! the control socket, and the run directory says how it ended.

use agent_supervisor::{control, segment_path, ExitInfo, LaunchFile, ShimInfo};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn records(dir: &Path) -> Vec<Value> {
    std::fs::read_to_string(segment_path(dir, 0))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn start(
    dir: &Path,
    script: &str,
    initial_stdin: Option<&str>,
    deadline_ms: Option<u64>,
) -> (PathBuf, std::process::Child) {
    let socket = dir.join("control.sock");
    let mut env = BTreeMap::new();
    env.insert("PATH".to_string(), "/usr/bin:/bin".to_string());
    let launch = LaunchFile {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        cwd: dir.display().to_string(),
        env,
        initial_stdin: initial_stdin.map(str::to_string),
        close_stdin: false,
        control_socket: socket.display().to_string(),
        auto_execution_deadline_ms: deadline_ms,
    };
    std::fs::write(
        dir.join("launch.json"),
        serde_json::to_vec(&launch).unwrap(),
    )
    .unwrap();
    let supervisor = Command::new(env!("CARGO_BIN_EXE_agent-supervisor"))
        .arg(dir)
        .spawn()
        .unwrap();
    wait_for("the control socket", || {
        control(&socket, &json!({"op": "ping"})).is_ok()
    });
    (socket, supervisor)
}

fn exit_info(dir: &Path) -> ExitInfo {
    serde_json::from_slice(&std::fs::read(dir.join("exit.json")).unwrap()).unwrap()
}

#[test]
fn output_stdin_and_exit_are_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let (socket, mut supervisor) = start(
        dir.path(),
        // The child waits for a second line, so it is still running while the socket is used;
        // the test sends that line last.
        "echo hello; echo oops >&2; read line; echo \"got $line\"; read done; exit 3",
        Some("first\n"),
        None,
    );
    let info: ShimInfo =
        serde_json::from_slice(&std::fs::read(dir.path().join("shim.json")).unwrap()).unwrap();
    assert_eq!(
        control(&socket, &json!({"op": "ping"})).unwrap(),
        json!({"ok": true, "child_pid": info.child_pid})
    );
    assert_eq!(
        control(&socket, &json!({"op": "teleport"})).unwrap(),
        json!({"ok": false, "error": "unknown op"})
    );
    assert_eq!(
        control(&socket, &json!({"op": "signal", "sig": 9999})).unwrap(),
        json!({"ok": false, "error": "signal not allowed"})
    );
    assert_eq!(
        control(&socket, &json!({"op": "stdin", "data": "\n"})).unwrap(),
        json!({"ok": true})
    );
    assert!(supervisor.wait().unwrap().success());
    let exit = exit_info(dir.path());
    assert_eq!(
        (exit.code, exit.signal, exit.spawn_error),
        (Some(3), None, None)
    );
    let seen: Vec<(String, String)> = records(dir.path())
        .iter()
        .map(|r| {
            (
                r["s"].as_str().unwrap().into(),
                r["d"].as_str().unwrap().into(),
            )
        })
        .collect();
    for expected in [
        ("i", "first"),
        ("o", "hello"),
        ("e", "oops"),
        ("o", "got first"),
    ] {
        assert!(
            seen.contains(&(expected.0.to_string(), expected.1.to_string())),
            "{expected:?} in {seen:?}"
        );
    }
    assert!(
        !socket.exists(),
        "the socket is removed when the child ends"
    );
}

#[test]
fn stdin_and_signals_reach_the_child_through_the_control_socket() {
    let dir = tempfile::tempdir().unwrap();
    let (socket, mut supervisor) = start(
        dir.path(),
        "read line; echo \"got $line\"; sleep 30",
        None,
        None,
    );
    assert_eq!(
        control(&socket, &json!({"op": "stdin", "data": "second\n"})).unwrap(),
        json!({"ok": true})
    );
    wait_for("the reply", || {
        records(dir.path()).iter().any(|r| r["d"] == "got second")
    });
    assert_eq!(
        control(&socket, &json!({"op": "signal", "sig": 15})).unwrap(),
        json!({"ok": true})
    );
    assert!(supervisor.wait().unwrap().success());
    assert_eq!(exit_info(dir.path()).signal, Some(15));
    assert!(records(dir.path())
        .iter()
        .any(|r| r["s"] == "x" && r["d"] == "signal 15 sent to process group"));
}

#[test]
fn the_deadline_stops_the_child_after_writing_its_marker() {
    let dir = tempfile::tempdir().unwrap();
    let deadline = agent_supervisor::now_ms() + 2_000; // after the test has reached the socket
    let (_socket, mut supervisor) = start(dir.path(), "sleep 30", None, Some(deadline));
    assert!(supervisor.wait().unwrap().success());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("deadline.requested")).unwrap(),
        deadline.to_string()
    );
    assert_eq!(exit_info(dir.path()).signal, Some(2));
    assert!(records(dir.path())
        .iter()
        .any(|r| r["s"] == "x" && r["d"] == "execution deadline elapsed"));
}

#[test]
fn a_child_that_cannot_start_is_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let launch = json!({"program": "/nonexistent/program", "args": [], "cwd": dir.path(), "env": {}, "control_socket": dir.path().join("control.sock")});
    std::fs::write(dir.path().join("launch.json"), launch.to_string()).unwrap();
    assert!(Command::new(env!("CARGO_BIN_EXE_agent-supervisor"))
        .arg(dir.path())
        .status()
        .unwrap()
        .success());
    assert!(exit_info(dir.path()).spawn_error.is_some());
    assert!(records(dir.path())[0]["d"]
        .as_str()
        .unwrap()
        .starts_with("spawn failed: "));
}

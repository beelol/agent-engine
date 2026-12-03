//! What the supervisor records and how: tests of the parts no caller can reach from outside.
use crate::control_socket::handle_control;
use crate::output_pump::{pump, show_partial};
use crate::run_dir::write_json;
use crate::segment_writer::SegmentWriter;
use crate::{segment_path, Child, Hooks, Line, MAX_LINE_BYTES, SEGMENT_BYTES};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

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

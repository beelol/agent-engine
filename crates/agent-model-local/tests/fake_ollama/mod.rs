//! A stand-in for Ollama's HTTP API on loopback. It answers every request with the reply the test
//! gives for it and keeps what it was asked.
#![allow(dead_code)]

use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// One request the stand-in received.
#[derive(Clone, Debug)]
pub struct Request {
    pub method: String,
    pub path: String,
    /// The JSON body, or `Value::Null` when there was none.
    pub body: Value,
}

/// What the stand-in answers.
pub struct Reply {
    status: u16,
    body: String,
    delay: Duration,
    cut_short: bool,
}

impl Reply {
    pub fn json(body: Value) -> Self {
        Self::text(200, &body.to_string())
    }

    /// One JSON value per line, as `/api/pull` streams them.
    pub fn lines(lines: &[Value]) -> Self {
        let mut body = String::new();
        for line in lines {
            body.push_str(&line.to_string());
            body.push('\n');
        }
        Self::text(200, &body)
    }

    pub fn text(status: u16, body: &str) -> Self {
        Self {
            status,
            body: body.to_string(),
            delay: Duration::ZERO,
            cut_short: false,
        }
    }

    pub fn not_found() -> Self {
        Self::text(404, "not found")
    }

    /// Answers only after `delay`, as a slow model load does.
    pub fn after(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    /// Promises more bytes than it sends, then closes the connection.
    pub fn cut_short(mut self) -> Self {
        self.cut_short = true;
        self
    }
}

pub struct FakeOllama {
    /// The address to give to the code under test, as `check_url` returns it.
    pub url: String,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl FakeOllama {
    /// Starts the stand-in on a free loopback port. `reply` decides the answer to each request.
    pub fn start(reply: impl Fn(&Request) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let reply = Arc::new(reply);

        let seen = requests.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let seen = seen.clone();
                let reply = reply.clone();
                std::thread::spawn(move || serve(stream, &seen, reply.as_ref()));
            }
        });

        Self { url, requests }
    }

    /// Every request received so far, in the order it arrived.
    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }

    /// The requests received for `path`.
    pub fn requests_to(&self, path: &str) -> Vec<Request> {
        let mut matching = self.requests();
        matching.retain(|request| request.path == path);
        matching
    }
}

fn serve(stream: TcpStream, seen: &Mutex<Vec<Request>>, reply: &dyn Fn(&Request) -> Reply) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let Some(request) = read_request(&mut reader) else {
        return;
    };
    seen.lock().unwrap().push(request.clone());

    let reply = reply(&request);
    std::thread::sleep(reply.delay);

    let promised = if reply.cut_short {
        reply.body.len() + 1000
    } else {
        reply.body.len()
    };
    let head = format!(
        "HTTP/1.1 {} Reply\r\nContent-Type: application/json\r\nContent-Length: {promised}\r\nConnection: close\r\n\r\n",
        reply.status
    );

    let mut stream = stream;
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(reply.body.as_bytes());
    let _ = stream.flush();
}

fn read_request(reader: &mut BufReader<TcpStream>) -> Option<Request> {
    let mut first = String::new();
    reader.read_line(&mut first).ok()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();

    let mut length = 0;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).ok()?;
        let header = header.trim();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().ok()?;
            }
        }
    }

    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;

    Some(Request {
        method,
        path,
        body: serde_json::from_slice(&body).unwrap_or(Value::Null),
    })
}

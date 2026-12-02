use agent_host::{
    CallError, Class, DeviceContext, Dispatcher, ErrorCode, Host, HostClient, HostFrame,
    LinkClient, LinkConfig, MethodTable, RequestState, Scope,
};
use agent_link_core::ClientCredential;
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

/// A stand-in for an application's dispatcher: a read method, a control method that counts, a method only
/// the Mac owner may use, and a device the app marks watch-only by name.
struct App {
    methods: MethodTable,
    turns: AtomicUsize,
    model_available: Mutex<bool>,
}

impl Dispatcher for App {
    fn methods(&self) -> &MethodTable {
        &self.methods
    }
    fn scope_of(&self, device: &DeviceContext) -> Scope {
        if device.name.contains("watch") {
            Scope::Watch
        } else {
            Scope::Full
        }
    }
    fn call(
        &self,
        device: &DeviceContext,
        method: &str,
        params: Value,
    ) -> Result<Value, CallError> {
        match method {
            "brief.get" => Ok(json!({"summary": "two notes", "for": device.client_id})),
            "request.add" => {
                let text = params["text"]
                    .as_str()
                    .ok_or_else(|| CallError::invalid_params("text required"))?;
                self.turns.fetch_add(1, Ordering::SeqCst);
                Ok(json!({"saved": text, "turn": self.turns.load(Ordering::SeqCst)}))
            }
            "big.result" => Ok(json!({"blob": "x".repeat(3_000_000)})),
            _ => Err(CallError::internal("unreachable")),
        }
    }
    fn status(&self) -> Value {
        json!({"model_available": *self.model_available.lock().unwrap(), "app": "fixture"})
    }
}

fn fixture() -> (tempfile::TempDir, Host, LinkConfig, Arc<App>) {
    let dir = tempfile::tempdir().unwrap();
    let mut config = LinkConfig::new(
        dir.path().join("host"),
        b"app-gateway-v1".to_vec(),
        "APP1",
        1,
    );
    config.bind = "127.0.0.1:0".parse().unwrap();
    let app = Arc::new(App {
        methods: MethodTable::new()
            .with("brief.get", Class::Read)
            .with("request.add", Class::Control)
            .with("big.result", Class::Read)
            .with("pairing.open", Class::LocalOnly),
        turns: AtomicUsize::new(0),
        model_available: Mutex::new(true),
    });
    let host = Host::bind_loopback(config.clone(), app.clone()).unwrap();
    (dir, host, config, app)
}

fn pair(host: &Host, config: &LinkConfig, name: &str) -> (HostClient, ClientCredential) {
    let code = host.open_pairing().unwrap();
    let credential = ClientCredential::from_pairing_code(config, &code).unwrap();
    let client = std::thread::scope(|scope| {
        let pending =
            scope.spawn(|| LinkClient::pair(host.local_addr(), config, &credential, name, 1));
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(device) = host.pending_devices().first() {
                host.confirm_pairing(&device.client_id, true).unwrap();
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        pending.join().unwrap().unwrap()
    });
    (HostClient::new(client).unwrap(), credential)
}

fn result(frame: HostFrame) -> Value {
    match frame {
        HostFrame::Result { result, .. } => result,
        other => panic!("expected a result, got {other:?}"),
    }
}

#[test]
fn paired_device_reads_status_calls_methods_and_is_classified() {
    let (_dir, host, config, app) = fixture();
    let (mut phone, _) = pair(&host, &config, "Alex iPhone");
    let status = result(phone.call("status", json!({})).unwrap());
    assert_eq!(status["host_id"], host.host_id().as_str());
    assert_eq!(status["device"]["name"], "Alex iPhone");
    assert_eq!(status["device"]["scope"], "full");
    assert_eq!(status["model_available"], true);
    assert_eq!(status["app"], "fixture");
    assert_eq!(result(phone.call("ping", json!({})).unwrap())["pong"], true);
    assert_eq!(
        result(phone.call("brief.get", json!({})).unwrap())["summary"],
        "two notes"
    );
    let saved = result(
        phone
            .call("request.add", json!({"text":"Remind me every Monday"}))
            .unwrap(),
    );
    assert_eq!(saved["saved"], "Remind me every Monday");
    assert_eq!(app.turns.load(Ordering::SeqCst), 1);
    // Unknown, local-only and malformed calls fail closed without reaching the app.
    for (method, params, code) in [
        ("model.chat", json!({}), ErrorCode::Unauthorized),
        ("pairing.open", json!({}), ErrorCode::Unauthorized),
        ("request.add", json!({}), ErrorCode::InvalidParams),
    ] {
        match phone.call(method, params).unwrap() {
            HostFrame::Error { code: got, .. } => assert_eq!(got, code, "{method}"),
            other => panic!("{method}: {other:?}"),
        }
    }
    assert_eq!(app.turns.load(Ordering::SeqCst), 1);
}

#[test]
fn watch_scope_cannot_control_and_results_are_bounded() {
    let (_dir, host, config, app) = fixture();
    let (mut watcher, _) = pair(&host, &config, "Family watch");
    assert_eq!(
        result(watcher.call("status", json!({})).unwrap())["device"]["scope"],
        "watch"
    );
    assert_eq!(
        result(watcher.call("brief.get", json!({})).unwrap())["summary"],
        "two notes"
    );
    assert!(matches!(
        watcher.call("request.add", json!({"text":"x"})).unwrap(),
        HostFrame::Error {
            code: ErrorCode::Unauthorized,
            ..
        }
    ));
    assert_eq!(app.turns.load(Ordering::SeqCst), 0);
    assert!(matches!(
        watcher.call("big.result", json!({})).unwrap(),
        HostFrame::Error { code: ErrorCode::Internal, message, .. } if message.contains("too large")
    ));
    // The session is still usable after the oversized reply was refused.
    assert_eq!(
        result(watcher.call("ping", json!({})).unwrap())["pong"],
        true
    );
}

#[test]
fn control_requests_run_exactly_once_across_reconnects() {
    let (_dir, host, config, app) = fixture();
    let (mut phone, credential) = pair(&host, &config, "Alex iPhone");
    let first = phone
        .call_with_id("once", "request.add", json!({"text":"Keep checking"}))
        .unwrap();
    assert_eq!(app.turns.load(Ordering::SeqCst), 1);
    drop(phone);
    let again = LinkClient::connect(host.local_addr(), &config, &credential, 2).unwrap();
    let mut phone = HostClient::new(again).unwrap();
    let replay = phone
        .call_with_id("once", "request.add", json!({"text":"Keep checking"}))
        .unwrap();
    assert_eq!(replay, first);
    assert_eq!(app.turns.load(Ordering::SeqCst), 1);
    assert!(matches!(
        phone
            .call_with_id("once", "request.add", json!({"text":"changed"}))
            .unwrap(),
        HostFrame::Error {
            code: ErrorCode::InvalidRequest,
            ..
        }
    ));
    let _ = RequestState::Pending;
}

#[test]
fn revoked_device_loses_the_session_and_unpaired_devices_never_connect() {
    let (_dir, host, config, _app) = fixture();
    let (mut phone, credential) = pair(&host, &config, "Alex iPhone");
    assert!(host.revoke(&credential.client_id()).unwrap());
    assert!(phone.call("ping", json!({})).is_err());
    assert!(LinkClient::connect(host.local_addr(), &config, &credential, 2).is_err());
    let stranger =
        ClientCredential::from_pairing_code(&config, &host.open_pairing().unwrap()).unwrap();
    assert!(LinkClient::connect(host.local_addr(), &config, &stranger, 1).is_err());
}

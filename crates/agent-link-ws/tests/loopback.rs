use agent_link_core::{ClientCredential, LinkConfig};
use agent_link_ws::{Link, LinkClient, LinkServer, Peer, SessionHandler};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

/// Echoes each JSON call back with the authenticated peer, until the device disconnects.
struct Echo {
    sessions: AtomicUsize,
}

impl SessionHandler for Echo {
    fn serve(&self, peer: &Peer, link: &mut Link) -> anyhow::Result<()> {
        self.sessions.fetch_add(1, Ordering::SeqCst);
        link.send(&json!({"type":"hello","host_id":link.host_id(),"name":peer.name}))?;
        while let Some(frame) = link.recv::<Value>(Some(Duration::from_secs(5)))? {
            link.send(&json!({"type":"echo","client_id":peer.client_id,"frame":frame}))?;
        }
        Ok(())
    }
}

fn config(root: &std::path::Path) -> LinkConfig {
    let mut config = LinkConfig::new(root.join("host"), b"app-gateway-v1".to_vec(), "APP1", 1);
    config.bind = "127.0.0.1:0".parse().unwrap();
    config
}

fn fixture() -> (tempfile::TempDir, LinkServer, LinkConfig, Arc<Echo>) {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path());
    let handler = Arc::new(Echo {
        sessions: AtomicUsize::new(0),
    });
    let server = LinkServer::bind_loopback(config.clone(), handler.clone()).unwrap();
    (dir, server, config, handler)
}

fn pair(
    server: &LinkServer,
    config: &LinkConfig,
    approve: bool,
) -> (anyhow::Result<LinkClient>, ClientCredential) {
    let code = server.open_pairing().unwrap();
    assert!(code.starts_with("APP1-"));
    let (credential, endpoints) =
        ClientCredential::from_pairing_code_with_endpoints(config, &code).unwrap();
    assert_eq!(endpoints.addresses, vec!["127.0.0.1".to_string()]);
    let client = std::thread::scope(|scope| {
        let pending = scope.spawn(|| {
            LinkClient::pair(
                server.local_addr(),
                config,
                &credential,
                "Fixture iPhone",
                1,
            )
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(device) = server.pending_devices().first() {
                assert_eq!(device.name, "Fixture iPhone");
                server.confirm_pairing(&device.client_id, approve).unwrap();
                break;
            }
            assert!(Instant::now() < deadline, "no pending device appeared");
            std::thread::sleep(Duration::from_millis(5));
        }
        pending.join().unwrap()
    });
    (client, credential)
}

#[test]
fn pairing_session_reconnect_and_revocation_over_websocket() {
    let (_dir, server, config, handler) = fixture();
    let (client, credential) = pair(&server, &config, true);
    let mut client = client.unwrap();
    let hello: Value = client.recv(Some(Duration::from_secs(2))).unwrap();
    assert_eq!(hello["type"], "hello");
    assert_eq!(hello["host_id"], server.host_id().as_str());
    assert_eq!(hello["name"], "Fixture iPhone");
    client.send(&json!({"method":"status"})).unwrap();
    let echo: Value = client.recv(Some(Duration::from_secs(2))).unwrap();
    assert_eq!(echo["frame"]["method"], "status");
    assert_eq!(echo["client_id"], credential.client_id());
    let devices = server.devices().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].name, "Fixture iPhone");
    drop(client);

    // A reconnect must present a higher counter; a replayed counter is refused.
    assert!(LinkClient::connect(server.local_addr(), &config, &credential, 1).is_err());
    let mut again = LinkClient::connect(server.local_addr(), &config, &credential, 2).unwrap();
    let hello: Value = again.recv(Some(Duration::from_secs(2))).unwrap();
    assert_eq!(hello["name"], "Fixture iPhone");
    assert_eq!(handler.sessions.load(Ordering::SeqCst), 2);

    // Revocation ends the live session at its next frame and refuses reconnects.
    assert!(server.revoke(&credential.client_id()).unwrap());
    again.send(&json!({"method":"status"})).unwrap();
    assert!(again.recv::<Value>(Some(Duration::from_secs(2))).is_err());
    assert!(LinkClient::connect(server.local_addr(), &config, &credential, 3).is_err());
    assert!(server.devices().unwrap()[0].revoked);
}

#[test]
fn denied_pairing_unknown_devices_and_closed_offers_are_refused() {
    let (_dir, server, config, _handler) = fixture();
    let (denied, credential) = pair(&server, &config, false);
    assert!(denied.is_err());
    assert!(server.devices().unwrap().is_empty());
    assert!(LinkClient::connect(server.local_addr(), &config, &credential, 2).is_err());
    // No open offer: pairing message 1 is refused outright.
    server.cancel_pairing();
    let stale =
        ClientCredential::from_pairing_code(&config, &server.open_pairing().unwrap()).unwrap();
    server.cancel_pairing();
    assert!(LinkClient::pair(server.local_addr(), &config, &stale, "Late", 1).is_err());
    // A code from another application's domain never pairs this host.
    let foreign = LinkConfig::new(
        config.data_dir.clone(),
        b"other-gateway-v1".to_vec(),
        "APP1",
        1,
    );
    let code = server.open_pairing().unwrap();
    let wrong = ClientCredential::from_pairing_code(&foreign, &code).unwrap();
    assert!(LinkClient::pair(server.local_addr(), &foreign, &wrong, "Foreign", 1).is_err());
}

#[test]
fn unknown_websocket_paths_are_refused() {
    let (_dir, server, _config, _handler) = fixture();
    let address = server.local_addr();
    let stream = std::net::TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    use std::io::{Read, Write};
    let mut stream = stream;
    write!(
        stream,
        "GET /v1 HTTP/1.1\r\nHost: {address}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    let _ = stream.read_to_string(&mut response);
    assert!(response.starts_with("HTTP/1.1 400"), "{response}");
}

#[test]
fn connections_past_the_handshake_cap_are_closed_until_slots_free() {
    use std::io::Read;
    let (_dir, server, config, _handler) = fixture();
    let (client, credential) = pair(&server, &config, true);
    drop(client.unwrap());

    // Fill every slot with a connection that never starts its handshake.
    let idle: Vec<_> = (0..agent_link_ws::MAX_PENDING_HANDSHAKES)
        .map(|_| std::net::TcpStream::connect(server.local_addr()).unwrap())
        .collect();

    // The next connection is closed at once instead of waiting out the handshake timeout.
    let mut refused = std::net::TcpStream::connect(server.local_addr()).unwrap();
    refused
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let started = Instant::now();
    match refused.read(&mut [0u8; 16]) {
        Ok(0) => {}
        Ok(n) => panic!("a refused connection got {n} bytes"),
        Err(error) => assert!(
            !matches!(
                error.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ),
            "the connection past the cap was held open: {error}"
        ),
    }
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(LinkClient::connect(server.local_addr(), &config, &credential, 2).is_err());

    // Closing the idle connections frees their slots, and a paired device connects again.
    drop(idle);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut counter = 3;
    let mut again = loop {
        match LinkClient::connect(server.local_addr(), &config, &credential, counter) {
            Ok(client) => break client,
            Err(error) => assert!(Instant::now() < deadline, "slots never freed: {error}"),
        }
        counter += 1;
        std::thread::sleep(Duration::from_millis(20));
    };
    let hello: Value = again.recv(Some(Duration::from_secs(2))).unwrap();
    assert_eq!(hello["name"], "Fixture iPhone");
}

mod common;
use agent_link_core::{
    base32, noise, ClientCredential, DeviceStore, HostId, HostIdentity, PairingOffer,
    PendingHandshake,
};
use common::{call, config, connect, pair, TestClientFrame, TestHostFrame};
use std::{
    os::unix::fs::{symlink, PermissionsExt},
    time::Instant,
};

#[test]
fn identity_is_persistent_private_and_symlink_safe() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("host");
    let host = HostIdentity::load_or_create(&data).unwrap();
    assert_eq!(
        HostIdentity::load_or_create(&data).unwrap().host_id(),
        host.host_id()
    );
    assert_eq!(host.host_id().as_str().len(), 64);
    assert_eq!(host.host_id(), &HostId::from_public_key(host.public_key()));
    assert_eq!(
        std::fs::metadata(&data).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        std::fs::metadata(data.join("host.key"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let fake = dir.path().join("fake");
    symlink(&data, &fake).unwrap();
    assert!(HostIdentity::load_or_create(&fake).is_err());
    std::fs::remove_file(data.join("host.key")).unwrap();
    symlink(dir.path().join("missing"), data.join("host.key")).unwrap();
    assert!(HostIdentity::load_or_create(&data).is_err());
}

#[test]
fn replay_and_revocation_survive_store_restart() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path());
    let host = HostIdentity::load_or_create(&config.data_dir).unwrap();
    let path = config.data_dir.join("devices.db");
    let store = DeviceStore::open(&path, host.host_id()).unwrap();
    let client = pair(&config, &host, &store);
    let (_, first) = client.begin_session(&config, 2).unwrap();
    PendingHandshake::session(&config, &host, &store, &first).unwrap();
    assert!(PendingHandshake::session(&config, &host, &store, &first).is_err());
    drop(store);
    let store = DeviceStore::open(&path, host.host_id()).unwrap();
    assert!(PendingHandshake::session(&config, &host, &store, &first).is_err());
    assert!(store.revoke_client(&client.client_id()).unwrap());
    assert!(!store.revoke_client(&client.client_id()).unwrap());
    drop(store);
    let store = DeviceStore::open(&path, host.host_id()).unwrap();
    let (_, first) = client.begin_session(&config, 3).unwrap();
    assert!(PendingHandshake::session(&config, &host, &store, &first).is_err());
    assert!(store.devices().unwrap()[0].revoked);
    // A revoked identity cannot re-register through a new offer either.
    let now = Instant::now();
    let mut offer = PairingOffer::open(&config, &host, now, &[]).unwrap();
    let again = ClientCredential::restore(
        *client.host_public_key(),
        *client.private_key_for_secure_storage(),
    )
    .unwrap();
    assert!(again.begin_pairing(&config, "iPad", 4).is_err());
    let fresh = ClientCredential::from_pairing_code(&config, &offer.code()).unwrap();
    let (_, first) = fresh.begin_pairing(&config, "iPad", 1).unwrap();
    let pending = PendingHandshake::pairing(&config, &host, &mut offer, &first, now).unwrap();
    pending.confirm(&store, true, now).unwrap();
    assert_eq!(store.devices().unwrap().len(), 2);
}

#[test]
fn wrong_host_and_unknown_client_fail_before_transport() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path());
    let host = HostIdentity::load_or_create(&config.data_dir).unwrap();
    let other = HostIdentity::load_or_create(&dir.path().join("other")).unwrap();
    let store = DeviceStore::open(&config.data_dir.join("devices.db"), host.host_id()).unwrap();
    let mut offer = PairingOffer::open(&config, &host, Instant::now(), &[]).unwrap();
    let unknown = ClientCredential::from_pairing_code(&config, &offer.code()).unwrap();
    let (_, first) = unknown.begin_session(&config, 1).unwrap();
    assert!(PendingHandshake::session(&config, &host, &store, &first).is_err());
    let (_, first) = unknown.begin_pairing(&config, "iPad", 1).unwrap();
    assert!(
        PendingHandshake::pairing(&config, &other, &mut offer, &first, Instant::now()).is_err()
    );
    let client = pair(&config, &host, &store);
    let (_, first) = client.begin_session(&config, 2).unwrap();
    assert!(PendingHandshake::session(&config, &other, &store, &first).is_err());
    let other_store =
        DeviceStore::open(&config.data_dir.join("devices.db"), other.host_id()).unwrap();
    assert!(PendingHandshake::session(&config, &host, &other_store, &first).is_err());
}

#[test]
fn wrong_pinned_static_key_fails_noise_in_both_handshake_patterns() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path());
    let host = HostIdentity::load_or_create(&config.data_dir).unwrap();
    let other = HostIdentity::load_or_create(&dir.path().join("other")).unwrap();
    let store = DeviceStore::open(&config.data_dir.join("devices.db"), host.host_id()).unwrap();
    let credential = pair(&config, &host, &store);
    let wrong = ClientCredential::restore(
        *other.public_key(),
        *credential.private_key_for_secure_storage(),
    )
    .unwrap();
    let (_, first) = wrong.begin_session(&config, 2).unwrap();
    let error = PendingHandshake::session(&config, &host, &store, &first)
        .err()
        .unwrap();
    assert!(
        matches!(
            error.downcast_ref::<snow::Error>(),
            Some(snow::Error::Decrypt)
        ),
        "expected Noise decryption failure, got {error}"
    );
    let now = Instant::now();
    let mut offer = PairingOffer::open(&config, &host, now, &[]).unwrap();
    let mut bytes = base32::decode(offer.code().strip_prefix("TEST1-").unwrap()).unwrap();
    bytes[1..33].copy_from_slice(other.public_key());
    let wrong =
        ClientCredential::from_pairing_code(&config, &format!("TEST1-{}", base32::encode(&bytes)))
            .unwrap();
    let (_, first) = wrong.begin_pairing(&config, "iPad", 1).unwrap();
    let error = PendingHandshake::pairing(&config, &host, &mut offer, &first, now)
        .err()
        .unwrap();
    assert!(
        matches!(
            error.downcast_ref::<snow::Error>(),
            Some(snow::Error::Decrypt)
        ),
        "expected Noise decryption failure, got {error}"
    );
    assert!(offer.accepts_attempts(now));
    connect(&config, &host, &store, &credential, 2);
}

#[test]
fn encrypted_frames_are_ordered_bound_and_poison_on_error() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path());
    let host = HostIdentity::load_or_create(&config.data_dir).unwrap();
    let store = DeviceStore::open(&config.data_dir.join("devices.db"), host.host_id()).unwrap();
    let credential = pair(&config, &host, &store);
    let (mut client, mut server) = connect(&config, &host, &store, &credential, 2);
    let request = call("1", "state", serde_json::json!({}));
    let frames = client.write_client(&request).unwrap();
    assert!(!frames[0].windows(5).any(|b| b == b"state"));
    assert_eq!(
        server.read_client::<TestClientFrame>(&frames[0]).unwrap(),
        Some(request.clone())
    );
    assert!(server.read_client::<TestClientFrame>(&frames[0]).is_err());
    assert!(server.is_closed());
    assert!(server
        .write_host(&TestHostFrame::Result {
            request_id: "1".into(),
            result: serde_json::json!({})
        })
        .is_err());
    let (mut client, mut server) = connect(&config, &host, &store, &credential, 3);
    let first = client.write_client(&request).unwrap();
    let second = client.write_client(&request).unwrap();
    assert!(server.read_client::<TestClientFrame>(&second[0]).is_err());
    assert!(server.read_client::<TestClientFrame>(&first[0]).is_err());
    let (mut client, mut server) = connect(&config, &host, &store, &credential, 4);
    let mut frames = client.write_client(&request).unwrap();
    frames[0][3] ^= 1;
    assert!(server.read_client::<TestClientFrame>(&frames[0]).is_err());
    assert!(server.read_client::<TestClientFrame>(&[]).is_err());
    let (_, mut server) = connect(&config, &host, &store, &credential, 5);
    let other = HostId::from_public_key(b"other");
    let wrong = TestHostFrame::Acknowledgement {
        host_id: other,
        request_id: "1".into(),
    };
    assert!(server.write_host(&wrong).is_err());
    let (mut client, mut server) = connect(&config, &host, &store, &credential, 6);
    let hello = TestHostFrame::Hello {
        host_id: host.host_id().clone(),
        protocol_major: 2,
    };
    assert!(server.write_host(&hello).is_err());
    let (_, mut server2) = connect(&config, &host, &store, &credential, 7);
    let frames = server2
        .write_host(&TestHostFrame::Hello {
            host_id: host.host_id().clone(),
            protocol_major: 1,
        })
        .unwrap();
    // A frame from a different session (different keys) cannot be read by this client.
    assert!(client.read_host::<TestHostFrame>(&frames[0]).is_err());
}

#[test]
fn credentials_restore_and_keys_never_enter_frames() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path());
    let host = HostIdentity::load_or_create(&config.data_dir).unwrap();
    let store = DeviceStore::open(&config.data_dir.join("devices.db"), host.host_id()).unwrap();
    let client = pair(&config, &host, &store);
    let restored = ClientCredential::restore(
        *client.host_public_key(),
        *client.private_key_for_secure_storage(),
    )
    .unwrap();
    assert_eq!(restored.public_key(), client.public_key());
    let (pending, first) = restored.begin_session(&config, 2).unwrap();
    let (mut server, second) = PendingHandshake::session(&config, &host, &store, &first).unwrap();
    let mut client_session = pending.finish(&second).unwrap();
    let host_secret = std::fs::read(config.data_dir.join("host.key")).unwrap();
    let result = TestHostFrame::Result {
        request_id: "one".into(),
        result: serde_json::json!({"ok":true}),
    };
    let frames = server.write_host(&result).unwrap();
    assert_eq!(
        client_session
            .read_host::<TestHostFrame>(&frames[0])
            .unwrap(),
        Some(result)
    );
    for bytes in [first, second, frames.concat()] {
        assert!(!bytes
            .windows(32)
            .any(|b| b == host_secret || b == client.private_key_for_secure_storage()));
    }
    assert!(restored.begin_pairing(&config, "iPad", 3).is_err());
}

#[test]
fn simultaneous_key_creation_has_one_complete_identity() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("host");
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let (data, barrier) = (data.clone(), barrier.clone());
            std::thread::spawn(move || {
                barrier.wait();
                HostIdentity::load_or_create(&data)
                    .unwrap()
                    .host_id()
                    .clone()
            })
        })
        .collect();
    let ids: Vec<_> = threads
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .collect();
    assert!(ids.iter().all(|id| id == &ids[0]));
    assert_eq!(std::fs::read_dir(data).unwrap().count(), 1);
}

#[test]
fn session_role_errors_poison_transport() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path());
    let host = HostIdentity::load_or_create(&config.data_dir).unwrap();
    let store = DeviceStore::open(&config.data_dir.join("devices.db"), host.host_id()).unwrap();
    let credential = pair(&config, &host, &store);
    let (mut client, mut server) = connect(&config, &host, &store, &credential, 2);
    assert!(server.read_host::<TestHostFrame>(b"anything").is_err());
    let frames = client
        .write_client(&call("1", "state", serde_json::json!({})))
        .unwrap();
    assert!(server.read_client::<TestClientFrame>(&frames[0]).is_err());
}

#[test]
fn wrong_secret_fails_without_consuming_a_valid_offer() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path());
    let host = HostIdentity::load_or_create(&config.data_dir).unwrap();
    let now = Instant::now();
    let mut offer = PairingOffer::open(&config, &host, now, &[]).unwrap();
    let code = offer.code();
    let mut bytes = base32::decode(code.strip_prefix("TEST1-").unwrap()).unwrap();
    bytes[33] ^= 1;
    let wrong =
        ClientCredential::from_pairing_code(&config, &format!("TEST1-{}", base32::encode(&bytes)))
            .unwrap();
    let (_, first) = wrong.begin_pairing(&config, "iPad", 1).unwrap();
    assert!(PendingHandshake::pairing(&config, &host, &mut offer, &first, now).is_err());
    assert!(offer.accepts_attempts(now));
    let right = ClientCredential::from_pairing_code(&config, &code).unwrap();
    let (_, first) = right.begin_pairing(&config, "iPad", 1).unwrap();
    PendingHandshake::pairing(&config, &host, &mut offer, &first, now).unwrap();
}

#[test]
fn authenticated_malformed_identity_version_and_counter_fail_closed() {
    use sha2::{Digest, Sha256};
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path());
    let host = HostIdentity::load_or_create(&config.data_dir).unwrap();
    let store = DeviceStore::open(&config.data_dir.join("devices.db"), host.host_id()).unwrap();
    let client = pair(&config, &host, &store);
    let hello = serde_json::json!({"host_id":host.host_id(),"client_id":noise::hex(&Sha256::digest(client.public_key())),"protocol_major":1,"counter":2,"name":"iPad"});
    let mut variants = vec![];
    for (field, value) in [
        (
            "host_id",
            serde_json::json!(HostId::from_public_key(b"other")),
        ),
        ("client_id", serde_json::json!("wrong")),
        ("protocol_major", serde_json::json!(2)),
        ("counter", serde_json::json!(0)),
        ("counter", serde_json::json!(-1)),
        ("private_key", serde_json::json!("injected")),
    ] {
        let mut bad = hello.clone();
        bad[field] = value;
        variants.push(bad.to_string());
    }
    variants.push(format!("{hello} trailing"));
    for payload in variants {
        let mut noise = snow::Builder::new(noise::PATTERN_SESSION.parse().unwrap())
            .prologue(&config.prologue)
            .unwrap()
            .local_private_key(client.private_key_for_secure_storage())
            .unwrap()
            .remote_public_key(host.public_key())
            .unwrap()
            .build_initiator()
            .unwrap();
        let mut first = [0; 4096];
        let n = noise.write_message(payload.as_bytes(), &mut first).unwrap();
        assert!(PendingHandshake::session(&config, &host, &store, &first[..n]).is_err());
    }
    connect(&config, &host, &store, &client, 2);
}

#[test]
fn large_frames_join_and_reader_size_failures_close_the_session() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path());
    let host = HostIdentity::load_or_create(&config.data_dir).unwrap();
    let store = DeviceStore::open(&config.data_dir.join("devices.db"), host.host_id()).unwrap();
    let credential = pair(&config, &host, &store);
    let (mut client, mut server) = connect(&config, &host, &store, &credential, 2);
    let request = call(
        "large",
        "state",
        serde_json::json!({"text":"x".repeat(200_000)}),
    );
    let frames = client.write_client(&request).unwrap();
    assert_eq!(frames.len(), 4);
    for frame in &frames[..3] {
        assert_eq!(server.read_client::<TestClientFrame>(frame).unwrap(), None);
    }
    assert_eq!(
        server.read_client::<TestClientFrame>(&frames[3]).unwrap(),
        Some(request.clone())
    );
    let (pending, first) = credential.begin_session(&config, 3).unwrap();
    let mut limited = config.clone();
    limited.max_message = 512;
    let (mut server, second) = PendingHandshake::session(&limited, &host, &store, &first).unwrap();
    let mut client = pending.finish(&second).unwrap();
    let frames = client.write_client(&request).unwrap();
    assert!(server.read_client::<TestClientFrame>(&frames[0]).is_err());
    assert!(server.read_client::<TestClientFrame>(&frames[1]).is_err());
    let result = TestHostFrame::Result {
        request_id: "oversize".into(),
        result: serde_json::json!("x".repeat(2_000_000)),
    };
    let (_, mut fresh_server) = connect(&config, &host, &store, &credential, 4);
    assert!(!fresh_server.frame_fits(&result).unwrap());
    assert!(fresh_server.write_host(&result).is_err());
    assert!(fresh_server
        .write_host(&TestHostFrame::Result {
            request_id: "small".into(),
            result: serde_json::json!({})
        })
        .is_err());
}

fn assert_no_credentials(bytes: &[u8], secrets: &[&[u8]]) {
    let text = std::str::from_utf8(bytes).unwrap();
    for secret in secrets {
        assert!(!bytes.windows(secret.len()).any(|window| window == *secret));
        assert!(!text.contains(&noise::hex(secret)));
        assert!(!text.contains(&base32::encode(secret)));
        assert!(!text.contains(&serde_json::to_string(secret).unwrap()));
    }
}

#[test]
fn decrypted_handshakes_and_frame_envelopes_exclude_credentials() {
    use sha2::{Digest, Sha256};
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path());
    let host = HostIdentity::load_or_create(&config.data_dir).unwrap();
    let store = DeviceStore::open(&config.data_dir.join("devices.db"), host.host_id()).unwrap();
    let now = Instant::now();
    let mut offer = PairingOffer::open(&config, &host, now, &[]).unwrap();
    let code = offer.code();
    let bytes = base32::decode(code.strip_prefix("TEST1-").unwrap()).unwrap();
    let pairing_secret = &bytes[33..49];
    let psk = noise::psk_from_secret(pairing_secret);
    let credential = ClientCredential::from_pairing_code(&config, &code).unwrap();
    let host_secret = std::fs::read(config.data_dir.join("host.key")).unwrap();
    let secrets = [
        &host_secret[..],
        &credential.private_key_for_secure_storage()[..],
        pairing_secret,
        &psk[..],
    ];
    let client_id = noise::hex(&Sha256::digest(credential.public_key()));
    let welcome =
        serde_json::json!({"host_id":host.host_id(),"client_id":client_id,"protocol_major":1});
    let hello = serde_json::json!({"host_id":host.host_id(),"client_id":client_id,"protocol_major":1,"counter":1,"name":"iPad"});
    let (pending_client, first) = credential.begin_pairing(&config, "iPad", 1).unwrap();
    let mut reference_server = snow::Builder::new(noise::PATTERN_PAIRING.parse().unwrap())
        .prologue(common::PROLOGUE)
        .unwrap()
        .local_private_key(&host_secret)
        .unwrap()
        .psk(1, &psk)
        .unwrap()
        .build_responder()
        .unwrap();
    let mut plaintext = [0; 4096];
    let n = reference_server
        .read_message(&first, &mut plaintext)
        .unwrap();
    assert_no_credentials(&plaintext[..n], &secrets);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&plaintext[..n]).unwrap(),
        hello
    );
    let mut second = [0; 4096];
    let n = reference_server
        .write_message(welcome.to_string().as_bytes(), &mut second)
        .unwrap();
    let mut client = pending_client.finish(&second[..n]).unwrap();
    let mut reference_server = reference_server.into_transport_mode().unwrap();
    let request = call("inspect-client", "state", serde_json::json!({}));
    let frames = client.write_client(&request).unwrap();
    let raw = noise::Opener::new(config.max_message)
        .open(&mut reference_server, &frames[0])
        .unwrap()
        .unwrap();
    assert_no_credentials(&raw, &secrets);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&raw).unwrap(),
        serde_json::json!({"host_id":host.host_id(),"client_id":client_id,"protocol_major":1,"frame":request})
    );
    let mut reference_client = snow::Builder::new(noise::PATTERN_PAIRING.parse().unwrap())
        .prologue(common::PROLOGUE)
        .unwrap()
        .local_private_key(credential.private_key_for_secure_storage())
        .unwrap()
        .remote_public_key(host.public_key())
        .unwrap()
        .psk(1, &psk)
        .unwrap()
        .build_initiator()
        .unwrap();
    let mut first = [0; 4096];
    let n = reference_client
        .write_message(hello.to_string().as_bytes(), &mut first)
        .unwrap();
    let pending = PendingHandshake::pairing(&config, &host, &mut offer, &first[..n], now).unwrap();
    let (mut server, second) = pending.confirm(&store, true, now).unwrap();
    let n = reference_client
        .read_message(&second, &mut plaintext)
        .unwrap();
    assert_no_credentials(&plaintext[..n], &secrets);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&plaintext[..n]).unwrap(),
        welcome
    );
    let mut reference_client = reference_client.into_transport_mode().unwrap();
    let reply = TestHostFrame::Result {
        request_id: "inspect-host".into(),
        result: serde_json::json!({"ok":true}),
    };
    let frames = server.write_host(&reply).unwrap();
    let raw = noise::Opener::new(config.max_message)
        .open(&mut reference_client, &frames[0])
        .unwrap()
        .unwrap();
    assert_no_credentials(&raw, &secrets);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&raw).unwrap(),
        serde_json::json!({"host_id":host.host_id(),"client_id":client_id,"protocol_major":1,"frame":reply})
    );
}

#[test]
fn unsafe_or_malformed_persisted_keys_are_refused_without_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("host");
    HostIdentity::load_or_create(&data).unwrap();
    let path = data.join("host.key");
    let original = std::fs::read(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(HostIdentity::load_or_create(&data).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(&path, b"short").unwrap();
    assert!(HostIdentity::load_or_create(&data).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"short");
}

#[test]
fn request_ledger_is_exactly_once_per_device_and_survives_restart() {
    use agent_link_core::Claim;
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path());
    let host = HostIdentity::load_or_create(&config.data_dir).unwrap();
    let path = config.data_dir.join("devices.db");
    let mut store = DeviceStore::open(&path, host.host_id()).unwrap();
    assert!(store.claim("device", "r1", "hash").is_err());
    store.begin_run().unwrap();
    assert_eq!(store.claim("device", "r1", "hash").unwrap(), Claim::New);
    assert_eq!(
        store.claim("device", "r1", "hash").unwrap(),
        Claim::Unfinished { same_run: true }
    );
    assert!(store.claim("device", "r1", "other-hash").is_err());
    store
        .finish_request("device", "r1", &serde_json::json!({"ok":true}))
        .unwrap();
    assert_eq!(
        store.claim("device", "r1", "hash").unwrap(),
        Claim::Recorded(serde_json::json!({"ok":true}))
    );
    assert_eq!(
        store.claim("other-device", "r1", "hash").unwrap(),
        Claim::New
    );
    assert_eq!(store.claim("device", "r2", "hash").unwrap(), Claim::New);
    drop(store);
    let mut store = DeviceStore::open(&path, host.host_id()).unwrap();
    store.begin_run().unwrap();
    assert_eq!(
        store.claim("device", "r2", "hash").unwrap(),
        Claim::Unfinished { same_run: false }
    );
    assert!(store
        .finish_request("device", "r2", &serde_json::json!({}))
        .is_err());
}

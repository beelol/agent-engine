mod common;
use agent_link_core::{
    ClientCredential, DeviceStore, HostIdentity, PairingOffer, PendingHandshake,
};
use common::config;
use std::time::{Duration, Instant};

#[test]
fn pairing_pins_identity_and_requires_owner_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path());
    let host = HostIdentity::load_or_create(&config.data_dir).unwrap();
    let store = DeviceStore::open(&config.data_dir.join("devices.db"), host.host_id()).unwrap();
    let now = Instant::now();
    let mut offer = PairingOffer::open(&config, &host, now, &["127.0.0.1".into()]).unwrap();
    let code = offer.code();
    assert!(code.starts_with("TEST1-"));
    let (client, endpoints) =
        ClientCredential::from_pairing_code_with_endpoints(&config, &code).unwrap();
    assert_eq!(endpoints.port, 47810);
    assert_eq!(endpoints.addresses, vec!["127.0.0.1".to_string()]);
    assert_eq!(client.host_id(), host.host_id());
    let (pending_client, first) = client.begin_pairing(&config, "iPad", 1).unwrap();
    let pending = PendingHandshake::pairing(&config, &host, &mut offer, &first, now).unwrap();
    assert!(PendingHandshake::pairing(&config, &host, &mut offer, &first, now).is_err());
    assert!(!store.is_active(client.public_key()).unwrap());
    let (_, second) = pending.confirm(&store, true, now).unwrap();
    pending_client.finish(&second).unwrap();
    assert!(store.is_active(client.public_key()).unwrap());
    let devices = store.devices().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].client_id, client.client_id());
    assert_eq!(devices[0].name, "iPad");
    assert!(!devices[0].revoked);
    let mut offer = PairingOffer::open(&config, &host, now, &[]).unwrap();
    let denied = ClientCredential::from_pairing_code(&config, &offer.code()).unwrap();
    let (_, first) = denied.begin_pairing(&config, "denied", 1).unwrap();
    let pending = PendingHandshake::pairing(&config, &host, &mut offer, &first, now).unwrap();
    assert!(pending.confirm(&store, false, now).is_err());
    assert!(!store.is_active(denied.public_key()).unwrap());
}

#[test]
fn expiry_and_failure_budget_close_the_offer() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = config(dir.path());
    config.pairing_window = Duration::from_millis(10);
    config.confirm_timeout = Duration::from_millis(5);
    let host = HostIdentity::load_or_create(&config.data_dir).unwrap();
    let store = DeviceStore::open(&config.data_dir.join("devices.db"), host.host_id()).unwrap();
    let now = Instant::now();
    let mut offer = PairingOffer::open(&config, &host, now, &[]).unwrap();
    let client = ClientCredential::from_pairing_code(&config, &offer.code()).unwrap();
    let (_, first) = client.begin_pairing(&config, "iPad", 1).unwrap();
    assert!(PendingHandshake::pairing(
        &config,
        &host,
        &mut offer,
        &first,
        now + config.pairing_window
    )
    .is_err());
    let mut offer = PairingOffer::open(&config, &host, now, &[]).unwrap();
    let client = ClientCredential::from_pairing_code(&config, &offer.code()).unwrap();
    let (_, first) = client.begin_pairing(&config, "iPad", 1).unwrap();
    let pending = PendingHandshake::pairing(&config, &host, &mut offer, &first, now).unwrap();
    assert!(pending
        .confirm(&store, true, now + config.confirm_timeout)
        .is_err());
    for _ in 0..5 {
        assert!(PendingHandshake::pairing(&config, &host, &mut offer, b"bad", now).is_err());
    }
    let mut offer = PairingOffer::open(&config, &host, now, &[]).unwrap();
    let client = ClientCredential::from_pairing_code(&config, &offer.code()).unwrap();
    for _ in 0..5 {
        assert!(PendingHandshake::pairing(&config, &host, &mut offer, b"bad", now).is_err());
    }
    let (_, first) = client.begin_pairing(&config, "iPad", 2).unwrap();
    assert!(PendingHandshake::pairing(&config, &host, &mut offer, &first, now).is_err());
}

#[test]
fn pairing_code_parser_refuses_malformed_foreign_or_unsupported_codes() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path());
    let host = HostIdentity::load_or_create(&config.data_dir).unwrap();
    let offer = PairingOffer::open(&config, &host, Instant::now(), &[]).unwrap();
    let code = offer.code();
    for bad in [
        code.replace("TEST1", "OTHER1"),
        code.replace("TEST1", "FOREIGN1"),
        format!("{code}A"),
        "TEST1-AAAA".into(),
        code[..code.len() - 1].into(),
    ] {
        assert!(
            ClientCredential::from_pairing_code(&config, &bad).is_err(),
            "{bad}"
        );
    }
    // A code from another application's security domain is refused even with the right prefix.
    let other = agent_link_core::LinkConfig::new(
        dir.path().join("other"),
        b"other-v1".to_vec(),
        "TEST1",
        1,
    );
    let other_host = HostIdentity::load_or_create(&other.data_dir).unwrap();
    let mut foreign = PairingOffer::open(&other, &other_host, Instant::now(), &[]).unwrap();
    let credential = ClientCredential::from_pairing_code(&config, &foreign.code()).unwrap();
    let (_, first) = credential.begin_pairing(&config, "iPad", 1).unwrap();
    assert!(
        PendingHandshake::pairing(&other, &other_host, &mut foreign, &first, Instant::now())
            .is_err()
    );
}

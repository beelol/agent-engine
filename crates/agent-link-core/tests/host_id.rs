use agent_link_core::HostId;

#[test]
fn host_id_is_sha256_hex_and_refuses_other_shapes() {
    let id = HostId::from_public_key(b"key");
    assert_eq!(id.as_str().len(), 64);
    assert_eq!(
        serde_json::from_str::<HostId>(&serde_json::to_string(&id).unwrap()).unwrap(),
        id
    );
    assert!(serde_json::from_str::<HostId>("\"abc\"").is_err());
    assert!(HostId::new("A".repeat(64)).is_err());
}

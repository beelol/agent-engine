use agent_link_core::LinkConfig;

fn config(root: &std::path::Path) -> LinkConfig {
    LinkConfig::new(root, b"test-link-v1".to_vec(), "TEST1", 1)
}

#[test]
fn lan_bind_is_allowed_but_public_bind_is_refused() {
    let root = tempfile::tempdir().unwrap();
    for address in ["0.0.0.0:47810", "192.168.1.20:47810", "127.0.0.1:47810"] {
        let mut config = config(root.path());
        config.bind = address.parse().unwrap();
        assert!(config.validate().is_ok(), "{address}");
    }
    for address in ["8.8.8.8:47810", "[::]:47810"] {
        let mut config = config(root.path());
        config.bind = address.parse().unwrap();
        assert!(config.validate().is_err(), "{address}");
    }
}

#[test]
fn security_domain_must_be_named() {
    let root = tempfile::tempdir().unwrap();
    assert!(LinkConfig::new(root.path(), Vec::new(), "X1", 1)
        .validate()
        .is_err());
    assert!(LinkConfig::new(root.path(), b"p".to_vec(), "", 1)
        .validate()
        .is_err());
    assert!(LinkConfig::new(root.path(), b"p".to_vec(), "APP-1", 1)
        .validate()
        .is_err());
    assert!(LinkConfig::new(root.path(), b"p".to_vec(), "APP1", 0)
        .validate()
        .is_err());
    assert!(config(root.path()).validate().is_ok());
}

use agent_model_core::loopback::{is_loopback_host, verified_port};

#[test]
fn verified_ports_are_numeric_ipv4_loopback_only() {
    assert_eq!(verified_port("http://127.0.0.1:11434/v1"), Some(11434));
    assert_eq!(verified_port("http://127.0.0.1:47811/v1"), Some(47811));
    assert_eq!(verified_port("http://127.0.0.1:1/a-b_c.d/e"), Some(1));
    for url in [
        "http://localhost:47811/v1",
        "http://127.0.0.1:47811@evil.test/v1",
        "https://127.0.0.1:47811/v1",
        "http://127.0.0.1:0/v1",
        "http://127.0.0.1:47811",
        "http://127.0.0.1:47811/",
        "http://127.0.0.1:/v1",
        "http://127.0.0.1:123456/v1",
        "http://127.0.0.1:65536/v1",
        "http://127.0.0.1:4781a/v1",
        "http://127.0.0.1:47811/v1?x=1",
        "http://127.0.0.1:47811/v1#x",
        "http://127.0.0.1:47811/v%31",
        "http://127.0.0.2:47811/v1",
        "http://[::1]:47811/v1",
        "",
    ] {
        assert_eq!(verified_port(url), None, "{url}");
    }
    let long = format!("http://127.0.0.1:1/{}", "a".repeat(80));
    assert_eq!(verified_port(&long), Some(1));
    let longer = format!("http://127.0.0.1:1/{}", "a".repeat(81));
    assert_eq!(verified_port(&longer), None);
}

#[test]
fn loopback_hosts_are_literal_loopback_or_localhost() {
    for host in [
        "127.0.0.1",
        "127.1.2.3",
        "::1",
        "[::1]",
        "localhost",
        "LocalHost",
    ] {
        assert!(is_loopback_host(host), "{host}");
    }
    for host in [
        "",
        "10.0.0.1",
        "192.168.1.5",
        "[fe80::1]",
        "localhost.evil.test",
        "example.com",
        "0.0.0.0",
    ] {
        assert!(!is_loopback_host(host), "{host}");
    }
}

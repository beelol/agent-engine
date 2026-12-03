use agent_link_ws::discovery::{DiscoveryBrowser, DiscoveryRecord, MdnsBrowser};
use std::{net::SocketAddr, time::Duration};

/// Why a browse with a zero timeout is refused. The service type is checked first and the timeout
/// second, both before the network is touched, so the error says whether the type passed.
fn refusal(service_type: &str) -> String {
    MdnsBrowser {
        service_type: service_type.into(),
    }
    .browse(Duration::ZERO)
    .unwrap_err()
    .to_string()
}

#[test]
fn service_types_are_checked() {
    assert_eq!(refusal("_app._tcp"), "invalid discovery timeout");
    assert_eq!(refusal("app"), "invalid service type");
    assert_eq!(refusal("_app._tcp; rm -rf"), "invalid service type");
}

#[test]
fn records_require_exact_metadata() {
    let endpoint: SocketAddr = "192.168.1.5:47810".parse().unwrap();
    let record = DiscoveryRecord::new(endpoint, 1, &[7; 32]).unwrap();
    assert_eq!(
        DiscoveryRecord::from_txt(endpoint, &record.txt()).unwrap(),
        record
    );
    assert!(DiscoveryRecord::from_txt(endpoint, &["protocol_major=1".into()]).is_err());
    assert!(DiscoveryRecord::from_txt(
        endpoint,
        &[
            "protocol_major=0".into(),
            format!("fingerprint={}", "a".repeat(64))
        ]
    )
    .is_err());
    assert!(DiscoveryRecord::from_txt("127.0.0.1:0".parse().unwrap(), &record.txt()).is_err());
}

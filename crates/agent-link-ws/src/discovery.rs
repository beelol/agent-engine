//! Local discovery records and the platform boundary. A record carries only the protocol
//! major and the host's public-key fingerprint; it never authenticates an endpoint. The
//! advertiser and browser use multicast DNS (`mdns-sd`) with the application's service type.

use agent_link_core::{noise, ClientCredential, LinkConfig};
use anyhow::{anyhow, ensure, Result};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use std::{
    collections::BTreeMap,
    net::{IpAddr, SocketAddr},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveryRecord {
    pub endpoint: SocketAddr,
    pub protocol_major: u16,
    pub fingerprint: String,
}

impl DiscoveryRecord {
    pub fn new(endpoint: SocketAddr, protocol_major: u16, public_key: &[u8; 32]) -> Result<Self> {
        Self::from_txt(
            endpoint,
            &[
                format!("protocol_major={protocol_major}"),
                format!("fingerprint={}", fingerprint(public_key)),
            ],
        )
    }

    pub fn txt(&self) -> Vec<String> {
        vec![
            format!("protocol_major={}", self.protocol_major),
            format!("fingerprint={}", self.fingerprint),
        ]
    }

    pub fn from_txt(endpoint: SocketAddr, txt: &[String]) -> Result<Self> {
        ensure!(
            endpoint.port() != 0 && txt.len() == 2,
            "invalid discovery record"
        );
        let mut fields = BTreeMap::new();
        for item in txt {
            let (key, value) = item
                .split_once('=')
                .ok_or_else(|| anyhow!("invalid TXT field"))?;
            ensure!(fields.insert(key, value).is_none(), "duplicate TXT field");
        }
        let protocol_major: u16 = fields
            .get("protocol_major")
            .ok_or_else(|| anyhow!("missing protocol"))?
            .parse()?;
        let fingerprint = fields
            .get("fingerprint")
            .ok_or_else(|| anyhow!("missing fingerprint"))?;
        ensure!(
            protocol_major > 0
                && fingerprint.len() == 64
                && fingerprint
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
            "invalid discovery metadata"
        );
        Ok(Self {
            endpoint,
            protocol_major,
            fingerprint: (*fingerprint).into(),
        })
    }
}

pub fn fingerprint(public_key: &[u8; 32]) -> String {
    noise::fingerprint(public_key)
}

pub trait Advertisement: Send + Sync {}
pub trait Advertiser {
    fn start(&self, record: &DiscoveryRecord) -> Result<Box<dyn Advertisement>>;
}
pub trait DiscoveryBrowser {
    fn browse(&self, timeout: Duration) -> Result<Vec<DiscoveryRecord>>;
}

/// A discovered endpoint that matched the pinned host key; still unauthenticated until the
/// Noise handshake completes.
pub struct EndpointCandidate {
    record: DiscoveryRecord,
    pinned_public_key: [u8; 32],
}

impl EndpointCandidate {
    pub fn new(
        record: DiscoveryRecord,
        config: &LinkConfig,
        credential: &ClientCredential,
    ) -> Result<Self> {
        DiscoveryRecord::from_txt(record.endpoint, &record.txt())?;
        ensure!(
            record.protocol_major == config.protocol_major,
            "incompatible discovery protocol"
        );
        ensure!(
            record.fingerprint == fingerprint(credential.host_public_key()),
            "unknown discovery identity"
        );
        Ok(Self {
            record,
            pinned_public_key: *credential.host_public_key(),
        })
    }

    pub fn endpoint(&self) -> SocketAddr {
        self.record.endpoint
    }

    /// Updates the saved endpoint only after the pinned-key handshake succeeds.
    pub fn connect(
        &self,
        config: &LinkConfig,
        credential: &ClientCredential,
        counter: i64,
        saved_endpoint: &mut SocketAddr,
    ) -> Result<crate::LinkClient> {
        ensure!(
            credential.host_public_key() == &self.pinned_public_key,
            "candidate belongs to another host"
        );
        let client = crate::LinkClient::connect(self.record.endpoint, config, credential, counter)?;
        *saved_endpoint = self.record.endpoint;
        Ok(client)
    }
}

struct Registration {
    daemon: ServiceDaemon,
}
impl Advertisement for Registration {}
impl Drop for Registration {
    fn drop(&mut self) {
        let _ = self.daemon.shutdown();
    }
}

fn valid_service_type(service_type: &str) -> bool {
    service_type.starts_with('_')
        && service_type.ends_with("._tcp")
        && service_type.len() <= 32
        && service_type
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'-')
}

/// Registers the service on the local network with multicast DNS.
pub struct MdnsAdvertiser {
    pub service_type: String,
    pub name_prefix: String,
}

impl Advertiser for MdnsAdvertiser {
    fn start(&self, record: &DiscoveryRecord) -> Result<Box<dyn Advertisement>> {
        DiscoveryRecord::from_txt(record.endpoint, &record.txt())?;
        ensure!(
            valid_service_type(&self.service_type),
            "invalid service type"
        );
        ensure!(
            record.endpoint.ip().is_unspecified()
                || agent_link_core::net::is_local_range(record.endpoint.ip()),
            "discovery requires a local endpoint"
        );
        let name = format!("{}-{}", self.name_prefix, &record.fingerprint[..24]);
        let properties: BTreeMap<String, String> = [
            (
                "protocol_major".to_owned(),
                record.protocol_major.to_string(),
            ),
            ("fingerprint".to_owned(), record.fingerprint.clone()),
        ]
        .into();
        let mut info = ServiceInfo::new(
            &format!("{}.local.", self.service_type),
            &name,
            &format!("{name}.local."),
            if record.endpoint.ip().is_unspecified() {
                String::new()
            } else {
                record.endpoint.ip().to_string()
            },
            record.endpoint.port(),
            properties
                .into_iter()
                .collect::<std::collections::HashMap<_, _>>(),
        )?;
        if record.endpoint.ip().is_unspecified() {
            info = info.enable_addr_auto();
        }
        let daemon = ServiceDaemon::new()?;
        let registration = Registration { daemon };
        registration.daemon.register(info)?;
        Ok(Box::new(registration))
    }
}

/// Browses the local network for the application's service type with multicast DNS.
pub struct MdnsBrowser {
    pub service_type: String,
}

impl DiscoveryBrowser for MdnsBrowser {
    fn browse(&self, timeout: Duration) -> Result<Vec<DiscoveryRecord>> {
        ensure!(
            valid_service_type(&self.service_type),
            "invalid service type"
        );
        ensure!(
            !timeout.is_zero() && timeout <= Duration::from_secs(30),
            "invalid discovery timeout"
        );
        let deadline = Instant::now() + timeout;
        let daemon = ServiceDaemon::new()?;
        let events = daemon.browse(&format!("{}.local.", self.service_type))?;
        let mut records: Vec<DiscoveryRecord> = Vec::new();
        let mut seen = 0;
        while seen < 16 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let Ok(event) = events.recv_timeout(remaining) else {
                break;
            };
            let ServiceEvent::ServiceResolved(service) = event else {
                continue;
            };
            seen += 1;
            let txt: Vec<String> = service
                .get_properties()
                .iter()
                .map(|p| format!("{}={}", p.key(), p.val_str()))
                .collect();
            for ip in service.get_addresses_v4() {
                if let Ok(record) = DiscoveryRecord::from_txt(
                    SocketAddr::new(IpAddr::V4(ip), service.get_port()),
                    &txt,
                ) {
                    if !records.contains(&record) {
                        records.push(record);
                    }
                }
            }
        }
        let _ = daemon.shutdown();
        Ok(records)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_types_are_checked() {
        assert!(valid_service_type("_app._tcp"));
        assert!(!valid_service_type("app"));
        assert!(!valid_service_type("_app._tcp; rm -rf"));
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
}

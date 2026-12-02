//! Generic phone-link security: host and device identities, owner-confirmed pairing, encrypted
//! framing bound to both identities, replay protection, revocation and limits.
//!
//! The application supplies its own frame types, method table, dispatcher and data directory.
//! The pairing code format, Noise patterns, chunking and device-store rules are the ones Overseer
//! already uses, so an app selects a prologue and prefix rather than a new format.

pub mod base32;
pub mod classes;
#[cfg(feature = "store")]
pub mod devices;
pub mod host_id;
pub mod identity;
pub mod net;
pub mod noise;
#[cfg(feature = "store")]
pub mod pairing;

pub use classes::{Class, MethodTable, Refusal, Scope};
#[cfg(feature = "store")]
pub use devices::{Claim, DeviceRecord, DeviceStore};
pub use host_id::HostId;
pub use identity::HostIdentity;
pub use noise::{FrameBinding, NoiseSession};
#[cfg(feature = "store")]
pub use pairing::{ClientCredential, ClientHandshake, PairingOffer, PendingHandshake};

use std::{net::SocketAddr, path::PathBuf, time::Duration};

/// The security domain and limits of one application's link. Prologue and prefix separate
/// applications; a code from one application never pairs a host of another and the Noise transcripts differ.
#[derive(Clone, Debug)]
pub struct LinkConfig {
    pub data_dir: PathBuf,
    pub bind: SocketAddr,
    pub prologue: Vec<u8>,
    pub pairing_prefix: String,
    pub protocol_major: u16,
    pub pairing_window: Duration,
    pub confirm_timeout: Duration,
    pub handshake_timeout: Duration,
    pub max_message: usize,
}

impl LinkConfig {
    /// `prologue` and `pairing_prefix` name the application (for example `b"app-gateway-v1"` /
    /// `"APP1"`). The bind address defaults to IPv4 loopback on port 47810.
    pub fn new(
        data_dir: impl Into<PathBuf>,
        prologue: impl Into<Vec<u8>>,
        pairing_prefix: impl Into<String>,
        protocol_major: u16,
    ) -> Self {
        Self {
            data_dir: data_dir.into(),
            bind: "127.0.0.1:47810".parse().expect("literal socket address"),
            prologue: prologue.into(),
            pairing_prefix: pairing_prefix.into(),
            protocol_major,
            pairing_window: Duration::from_secs(120),
            confirm_timeout: Duration::from_secs(60),
            handshake_timeout: Duration::from_secs(10),
            max_message: 1 << 20,
        }
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.protocol_major > 0, "unsupported protocol");
        anyhow::ensure!(
            !self.prologue.is_empty() && !self.pairing_prefix.is_empty(),
            "empty security domain"
        );
        anyhow::ensure!(
            self.pairing_prefix
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric()),
            "pairing prefix must be alphanumeric"
        );
        anyhow::ensure!(
            !self.pairing_window.is_zero()
                && !self.confirm_timeout.is_zero()
                && !self.handshake_timeout.is_zero(),
            "zero timeout"
        );
        anyhow::ensure!(
            self.max_message > 0 && self.max_message <= 16 << 20,
            "invalid message limit"
        );
        anyhow::ensure!(
            self.bind.is_ipv4()
                && (self.bind.ip().is_unspecified() || crate::net::is_local_range(self.bind.ip())),
            "link bind must stay on local IPv4 interfaces"
        );
        Ok(())
    }
}

#[cfg(test)]
mod config_tests {
    use super::*;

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
}

#![allow(dead_code)]
use agent_link_core::{
    ClientCredential, DeviceStore, FrameBinding, HostId, HostIdentity, LinkConfig, NoiseSession,
    PairingOffer, PendingHandshake,
};
use serde::{Deserialize, Serialize};
use std::{path::Path, time::Instant};

pub const PROLOGUE: &[u8] = b"test-link-v1";
pub const PREFIX: &str = "TEST1";

pub fn config(root: &Path) -> LinkConfig {
    LinkConfig::new(root.join("host"), PROLOGUE.to_vec(), PREFIX, 1)
}

/// A minimal application protocol for the tests: calls from the device, results and
/// identity-bearing acknowledgements from the host.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TestClientFrame {
    Call {
        request_id: String,
        method: String,
        params: serde_json::Value,
    },
    Subscribe {
        host_id: HostId,
    },
}

impl FrameBinding for TestClientFrame {
    fn bound_host_id(&self) -> Option<&HostId> {
        match self {
            Self::Subscribe { host_id } => Some(host_id),
            Self::Call { .. } => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TestHostFrame {
    Hello {
        host_id: HostId,
        protocol_major: u16,
    },
    Result {
        request_id: String,
        result: serde_json::Value,
    },
    Acknowledgement {
        host_id: HostId,
        request_id: String,
    },
}

impl FrameBinding for TestHostFrame {
    fn bound_host_id(&self) -> Option<&HostId> {
        match self {
            Self::Hello { host_id, .. } | Self::Acknowledgement { host_id, .. } => Some(host_id),
            Self::Result { .. } => None,
        }
    }
    fn bound_protocol_major(&self) -> Option<u16> {
        match self {
            Self::Hello { protocol_major, .. } => Some(*protocol_major),
            _ => None,
        }
    }
}

pub fn call(id: &str, method: &str, params: serde_json::Value) -> TestClientFrame {
    TestClientFrame::Call {
        request_id: id.into(),
        method: method.into(),
        params,
    }
}

pub fn pair(config: &LinkConfig, host: &HostIdentity, store: &DeviceStore) -> ClientCredential {
    let now = Instant::now();
    let mut offer = PairingOffer::open(config, host, now, &[]).unwrap();
    let credential = ClientCredential::from_pairing_code(config, &offer.code()).unwrap();
    let (client, first) = credential.begin_pairing(config, "iPad", 1).unwrap();
    let pending = PendingHandshake::pairing(config, host, &mut offer, &first, now).unwrap();
    let (_, second) = pending.confirm(store, true, now).unwrap();
    client.finish(&second).unwrap();
    credential
}

pub fn connect(
    config: &LinkConfig,
    host: &HostIdentity,
    store: &DeviceStore,
    credential: &ClientCredential,
    counter: i64,
) -> (NoiseSession, NoiseSession) {
    let (client, first) = credential.begin_session(config, counter).unwrap();
    let (server, second) = PendingHandshake::session(config, host, store, &first).unwrap();
    (client.finish(&second).unwrap(), server)
}

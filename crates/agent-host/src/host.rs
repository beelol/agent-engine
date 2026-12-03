//! The running gateway and the owner's controls.

use crate::call_handler::Handler;
use crate::dispatcher::Dispatcher;
use agent_link_core::{HostId, LinkConfig};
use agent_link_ws::{LinkServer, PendingDevice};
use anyhow::Result;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

/// A running gateway: the listener plus the owner's pairing and device controls.
pub struct Host {
    server: LinkServer,
}

impl Host {
    /// Binds IPv4 loopback for the simulator and local tools.
    pub fn bind_loopback<D: Dispatcher>(config: LinkConfig, dispatcher: Arc<D>) -> Result<Self> {
        let handler = Arc::new(Handler {
            dispatcher,
            idle_timeout: Duration::from_secs(300),
            started: Instant::now(),
        });
        Ok(Self {
            server: LinkServer::bind_loopback(config, handler)?,
        })
    }

    /// Binds a local interface for a phone on the same network.
    pub fn bind_local<D: Dispatcher>(config: LinkConfig, dispatcher: Arc<D>) -> Result<Self> {
        let handler = Arc::new(Handler {
            dispatcher,
            idle_timeout: Duration::from_secs(300),
            started: Instant::now(),
        });
        Ok(Self {
            server: LinkServer::bind_local(config, handler, Vec::new())?,
        })
    }

    pub fn server(&self) -> &LinkServer {
        &self.server
    }
    pub fn server_mut(&mut self) -> &mut LinkServer {
        &mut self.server
    }
    pub fn host_id(&self) -> &HostId {
        self.server.host_id()
    }
    pub fn local_addr(&self) -> std::net::SocketAddr {
        self.server.local_addr()
    }
    pub fn open_pairing(&self) -> Result<String> {
        self.server.open_pairing()
    }
    pub fn pending_devices(&self) -> Vec<PendingDevice> {
        self.server.pending_devices()
    }
    pub fn confirm_pairing(&self, client_id: &str, approved: bool) -> Result<()> {
        self.server.confirm_pairing(client_id, approved)
    }
    pub fn devices(&self) -> Result<Vec<agent_link_core::DeviceRecord>> {
        self.server.devices()
    }
    pub fn revoke(&self, client_id: &str) -> Result<bool> {
        self.server.revoke(client_id)
    }
}

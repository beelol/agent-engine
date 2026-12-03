//! The device side of the call protocol.

use crate::protocol::{ClientFrame, HostFrame};
use agent_link_core::HostId;
use agent_link_ws::LinkClient;
use anyhow::Result;
use serde_json::Value;
use std::time::Duration;

/// A device-side helper for the call protocol: send a call, wait for its outcome.
pub struct HostClient {
    client: LinkClient,
    next_request: u64,
}

impl HostClient {
    pub fn new(mut client: LinkClient) -> Result<Self> {
        let hello: HostFrame = client.recv(Some(Duration::from_secs(10)))?;
        anyhow::ensure!(
            matches!(&hello, HostFrame::Hello { host_id, .. } if host_id == client.host_id()),
            "missing host hello"
        );

        Ok(Self {
            client,
            next_request: 1,
        })
    }

    pub fn host_id(&self) -> &HostId {
        self.client.host_id()
    }

    /// Calls with a fresh request id. Use `call_with_id` to retry an exact earlier request.
    pub fn call(&mut self, method: &str, params: Value) -> Result<HostFrame> {
        let id = format!("r{}", self.next_request);
        self.next_request += 1;

        self.call_with_id(&id, method, params)
    }

    pub fn call_with_id(
        &mut self,
        request_id: &str,
        method: &str,
        params: Value,
    ) -> Result<HostFrame> {
        self.client.send(&ClientFrame::Call {
            request_id: request_id.into(),
            method: method.into(),
            params,
        })?;
        loop {
            let frame: HostFrame = self.client.recv(Some(Duration::from_secs(120)))?;
            match &frame {
                HostFrame::Hello { .. } => continue,
                HostFrame::Result { request_id: id, .. }
                | HostFrame::RequestState { request_id: id, .. } => {
                    anyhow::ensure!(id == request_id, "reply for another request");
                    return Ok(frame);
                }
                HostFrame::Error { request_id: id, .. } => {
                    anyhow::ensure!(
                        id.as_deref() == Some(request_id),
                        "reply for another request"
                    );
                    return Ok(frame);
                }
            }
        }
    }
}

//! One paired device's session: each call is checked against the method tables, run at most once
//! and answered.

use crate::dispatcher::{builtin_methods, DeviceContext, Dispatcher};
use crate::protocol::{ClientFrame, ErrorCode, HostFrame, RequestState};
use agent_link_core::{Claim, Scope};
use agent_link_ws::{Link, Peer, SessionHandler};
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub(crate) struct Handler<D: Dispatcher> {
    dispatcher: Arc<D>,
    idle_timeout: Duration,
    started: Instant,
}

impl<D: Dispatcher> Handler<D> {
    /// A handler that closes a session after five minutes without a frame.
    pub(crate) fn new(dispatcher: Arc<D>) -> Arc<Self> {
        Arc::new(Self {
            dispatcher,
            idle_timeout: Duration::from_secs(300),
            started: Instant::now(),
        })
    }

    fn outcome(
        &self,
        device: &DeviceContext,
        request_id: &str,
        method: &str,
        params: Value,
    ) -> HostFrame {
        let table = self.dispatcher.methods();
        if let Err(error) = builtin_methods()
            .allowed(method, device.scope)
            .or_else(|_| table.allowed(method, device.scope))
        {
            return HostFrame::error(
                Some(request_id.into()),
                ErrorCode::Unauthorized,
                error.to_string(),
            );
        }

        let result = match method {
            "ping" => Ok(json!({"pong": true})),
            "status" => Ok(self.status_value(device)),
            _ => self.dispatcher.call(device, method, params),
        };

        match result {
            Ok(result) => HostFrame::Result {
                request_id: request_id.into(),
                result,
            },
            Err(error) => HostFrame::error(Some(request_id.into()), error.code, error.message),
        }
    }

    fn status_value(&self, device: &DeviceContext) -> Value {
        let mut status = json!({
            "host_id": device.host_id,
            "device": {"client_id": device.client_id, "name": device.name, "scope": device.scope.as_str()},
            "uptime_seconds": self.started.elapsed().as_secs(),
            "host_name": agent_link_core::net::host_name(),
        });
        if let (Some(target), Value::Object(extra)) =
            (status.as_object_mut(), self.dispatcher.status())
        {
            for (key, value) in extra {
                target.insert(key, value);
            }
        }

        status
    }
}

impl<D: Dispatcher> SessionHandler for Handler<D> {
    fn serve(&self, peer: &Peer, link: &mut Link) -> Result<()> {
        let mut device = DeviceContext {
            host_id: peer.host_id.clone(),
            client_id: peer.client_id.clone(),
            name: peer.name.clone(),
            scope: Scope::Full,
        };
        device.scope = self.dispatcher.scope_of(&device);
        link.send(&HostFrame::Hello {
            host_id: peer.host_id.clone(),
            protocol_major: link.protocol_major(),
        })?;

        loop {
            let Some(frame) = link.recv::<ClientFrame>(Some(self.idle_timeout))? else {
                anyhow::bail!("idle session closed");
            };
            match frame {
                ClientFrame::Hello { protocol_major } => {
                    anyhow::ensure!(protocol_major == link.protocol_major(), "protocol changed");
                    link.send(&HostFrame::Hello {
                        host_id: peer.host_id.clone(),
                        protocol_major,
                    })?;
                }
                ClientFrame::Call {
                    request_id,
                    method,
                    params,
                } => {
                    let hash = agent_link_core::noise::fingerprint(&serde_json::to_vec(
                        &json!({"method": method, "params": params}),
                    )?);
                    let claim =
                        link.with_store(|store| store.claim(&device.client_id, &request_id, &hash));
                    let outcome = match claim {
                        Ok(Claim::Recorded(outcome)) => serde_json::from_value(outcome)?,
                        Ok(Claim::Unfinished { same_run }) => HostFrame::RequestState {
                            request_id: request_id.clone(),
                            state: if same_run {
                                RequestState::Pending
                            } else {
                                RequestState::Indeterminate
                            },
                        },
                        Err(_) => HostFrame::error(
                            Some(request_id.clone()),
                            ErrorCode::InvalidRequest,
                            "request ID reused for different intent",
                        ),
                        Ok(Claim::New) => {
                            let outcome = self.outcome(&device, &request_id, &method, params);
                            link.with_store(|store| {
                                store.finish_request(
                                    &device.client_id,
                                    &request_id,
                                    &serde_json::to_value(&outcome)?,
                                )
                            })?;
                            outcome
                        }
                    };
                    if !link.frame_fits(&outcome)? {
                        link.send(&HostFrame::error(
                            Some(request_id),
                            ErrorCode::Internal,
                            "result too large for the link",
                        ))?;
                        continue;
                    }

                    link.send(&outcome)?;
                }
            }
        }
    }
}

//! Assembles a paired-device gateway for one application: a JSON call protocol over
//! `agent-link-ws`, the application's method table and dispatcher, exactly-once request
//! execution through the device ledger, and a host status the phone can ask for.
//!
//! The application owns every method and every rule about what a method may do. The host only
//! refuses what the table does not allow and never lets a device reach the model endpoint.

pub mod protocol;

pub use agent_link_core::{
    self as link_core, Class, DeviceRecord, HostId, LinkConfig, MethodTable, Scope,
};
pub use agent_link_ws::{self as link_ws, LinkClient, LinkServer, PendingDevice};
pub use protocol::{ClientFrame, ErrorCode, HostFrame, RequestState};

use agent_link_core::{Claim, FrameBinding};
use agent_link_ws::{Link, Peer, SessionHandler};
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

/// The authenticated device a call came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceContext {
    pub host_id: HostId,
    pub client_id: String,
    pub name: String,
    pub scope: Scope,
}

/// A refusal the dispatcher returns. The host maps it to a wire error code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallError {
    pub code: ErrorCode,
    pub message: String,
}

impl CallError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidParams, message)
    }
    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Unauthorized, message)
    }
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, message)
    }
}

/// What the application implements. `methods` classifies every method a device may name;
/// anything else fails closed before `call` runs. `scope_of` decides what a device may do.
pub trait Dispatcher: Send + Sync + 'static {
    fn methods(&self) -> &MethodTable;
    fn scope_of(&self, device: &DeviceContext) -> Scope {
        let _ = device;
        Scope::Full
    }
    fn call(&self, device: &DeviceContext, method: &str, params: Value)
        -> Result<Value, CallError>;
    /// Extra fields the host adds to its `status` reply (model availability, app state).
    fn status(&self) -> Value {
        json!({})
    }
}

/// Methods every host answers itself, in addition to the application's table.
pub fn builtin_methods() -> MethodTable {
    MethodTable::new()
        .with("ping", Class::Read)
        .with("status", Class::Read)
}

struct Handler<D: Dispatcher> {
    dispatcher: Arc<D>,
    idle_timeout: Duration,
    started: Instant,
}

impl<D: Dispatcher> Handler<D> {
    fn outcome(
        &self,
        device: &DeviceContext,
        request_id: &str,
        method: &str,
        params: Value,
    ) -> HostFrame {
        let table = self.dispatcher.methods();
        let class = match builtin_methods()
            .allowed(method, device.scope)
            .or_else(|_| table.allowed(method, device.scope))
        {
            Ok(class) => class,
            Err(error) => {
                return HostFrame::error(
                    Some(request_id.into()),
                    ErrorCode::Unauthorized,
                    error.to_string(),
                )
            }
        };
        let _ = class;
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
            "device": {"client_id": device.client_id, "name": device.name, "scope": match device.scope { Scope::Full => "full", Scope::Watch => "watch" }},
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

impl FrameBinding for DeviceContext {}

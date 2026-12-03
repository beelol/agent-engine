//! Assembles a paired-device gateway for one application: a JSON call protocol over
//! `agent-link-ws`, the application's method table and dispatcher, exactly-once request
//! execution through the device ledger, and a host status the phone can ask for.
//!
//! The application owns every method and every rule about what a method may do. The host only
//! refuses what the table does not allow and never lets a device reach the model endpoint.

mod call_handler;
mod dispatcher;
mod host;
mod host_client;
pub mod protocol;

pub use agent_link_core::{
    self as link_core, Class, DeviceRecord, HostId, LinkConfig, MethodTable, Scope,
};
pub use agent_link_ws::{self as link_ws, LinkClient, LinkServer, PendingDevice};
pub use dispatcher::{builtin_methods, CallError, DeviceContext, Dispatcher};
pub use host::Host;
pub use host_client::HostClient;
pub use protocol::{ClientFrame, ErrorCode, HostFrame, RequestState};

//! WebSocket carrier for `agent-link-core`: a local listener that performs owner-confirmed
//! pairing and authenticated sessions, hands each session to an application handler, a
//! matching client, and local discovery records. The application owns every frame type.

mod carrier;
pub mod client;
pub mod discovery;
pub mod server;

pub use agent_link_core::{self as core, FrameBinding, HostId, LinkConfig};
pub use carrier::Socket;
pub use client::LinkClient;
pub use server::{Link, LinkServer, Peer, PendingDevice, SessionHandler, MAX_PENDING_HANDSHAKES};

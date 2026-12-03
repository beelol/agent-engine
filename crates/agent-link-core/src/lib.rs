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
mod link_config;
pub mod net;
pub mod noise;
#[cfg(feature = "store")]
pub mod pairing;

pub use classes::{Class, MethodTable, Refusal, Scope};
#[cfg(feature = "store")]
pub use devices::{Claim, DeviceRecord, DeviceStore};
pub use host_id::HostId;
pub use identity::HostIdentity;
pub use link_config::LinkConfig;
pub use noise::{FrameBinding, NoiseSession};
#[cfg(feature = "store")]
pub use pairing::{ClientCredential, ClientHandshake, PairingOffer, PendingHandshake};

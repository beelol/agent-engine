//! Provider-neutral model identities and chat messages, and the loopback rules for endpoints.

mod chat;
pub mod loopback;
mod model_id;
mod model_role;

pub use chat::{ChatMessage, ChatReply, ChatRequest, ChatRole, ReasoningEffort};
pub use model_id::{InvalidModelId, ModelId, ModelInfo};
pub use model_role::ModelRole;

//! OpenAI-compatible model discovery and chat for a local or HTTPS endpoint.

mod model_error;
mod openai_client;
mod openai_config;

pub use model_error::ModelError;
pub use openai_client::OpenAIClient;
pub use openai_config::OpenAIConfig;

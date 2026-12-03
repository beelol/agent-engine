//! Why a model call failed, without the service's response body.

use std::fmt;

#[derive(Debug)]
pub enum ModelError {
    InvalidConfig(&'static str),
    InvalidRequest(&'static str),
    Transport(reqwest::Error),
    Status(reqwest::StatusCode),
    ResponseTooLarge,
    InvalidResponse(&'static str),
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfig(message)
            | Self::InvalidRequest(message)
            | Self::InvalidResponse(message) => f.write_str(message),
            Self::Transport(_) => f.write_str("model service transport error"),
            Self::Status(status) => write!(f, "model service returned HTTP {status}"),

            Self::ResponseTooLarge => f.write_str("model service response exceeded 2 MiB"),
        }
    }
}

impl std::error::Error for ModelError {}

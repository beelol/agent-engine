//! The minimal call protocol between a paired device and the host. Frames are JSON inside the
//! encrypted envelope; identity-bearing frames are checked against the session binding.

use agent_link_core::{FrameBinding, HostId};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClientFrame {
    Hello {
        protocol_major: u16,
    },
    Call {
        request_id: String,
        method: String,
        #[serde(default)]
        params: Value,
    },
}

impl FrameBinding for ClientFrame {
    fn bound_protocol_major(&self) -> Option<u16> {
        match self {
            Self::Hello { protocol_major } => Some(*protocol_major),
            Self::Call { .. } => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Unauthorized,
    InvalidRequest,
    InvalidParams,
    Internal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestState {
    /// This host run is still executing the request.
    Pending,
    /// An earlier host run was interrupted; the outcome is unknown.
    Indeterminate,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum HostFrame {
    Hello {
        host_id: HostId,
        protocol_major: u16,
    },
    Result {
        request_id: String,
        result: Value,
    },
    Error {
        request_id: Option<String>,
        code: ErrorCode,
        message: String,
    },
    RequestState {
        request_id: String,
        state: RequestState,
    },
}

impl HostFrame {
    pub fn error(request_id: Option<String>, code: ErrorCode, message: impl Into<String>) -> Self {
        Self::Error {
            request_id,
            code,

            message: message.into(),
        }
    }
}

impl FrameBinding for HostFrame {
    fn bound_host_id(&self) -> Option<&HostId> {
        match self {
            Self::Hello { host_id, .. } => Some(host_id),
            _ => None,
        }
    }

    fn bound_protocol_major(&self) -> Option<u16> {
        match self {
            Self::Hello { protocol_major, .. } => Some(*protocol_major),
            _ => None,
        }
    }
}

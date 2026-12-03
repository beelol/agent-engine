//! What the application supplies: its methods, what each device may do, and the calls themselves.

use crate::protocol::ErrorCode;
use agent_link_core::{Class, FrameBinding, HostId, MethodTable, Scope};
use serde_json::{json, Value};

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

impl FrameBinding for DeviceContext {}

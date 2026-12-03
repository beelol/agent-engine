//! The stable identity of a host, derived from its public key.

use serde::{Deserialize, Serialize};
use std::fmt;

/// The full SHA-256 digest of a host's static public key, as 64 lowercase hex characters.
/// The same format Overseer uses, so a paired phone keeps its pinned identity.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct HostId(String);

impl HostId {
    pub fn new(value: impl Into<String>) -> anyhow::Result<Self> {
        let value = value.into();
        anyhow::ensure!(
            value.len() == 64
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
            "host id must be 64 lowercase hex characters"
        );

        Ok(Self(value))
    }

    pub fn from_public_key(public_key: &[u8]) -> Self {
        Self(crate::noise::fingerprint(public_key))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for HostId {
    type Error = String;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value).map_err(|error| error.to_string())
    }
}

impl From<HostId> for String {
    fn from(value: HostId) -> Self {
        value.0
    }
}

impl fmt::Display for HostId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

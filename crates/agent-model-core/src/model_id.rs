//! A model's identifier, checked when it is made, and what a provider lists about a model.

use serde::{de::Error as _, Deserialize, Deserializer, Serialize};
use std::fmt;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ModelId(String);

impl<'de> Deserialize<'de> for ModelId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(D::Error::custom)
    }
}

impl ModelId {
    pub fn new(value: impl Into<String>) -> Result<Self, InvalidModelId> {
        let value = value.into();
        if value.is_empty()
            || value.len() > 200
            || value.trim() != value
            || value.chars().any(char::is_control)
        {
            return Err(InvalidModelId);
        }

        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidModelId;

impl fmt::Display for InvalidModelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("model ID must be 1–200 printable characters without surrounding whitespace")
    }
}

impl std::error::Error for InvalidModelId {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ModelInfo {
    pub id: ModelId,
    pub owned_by: Option<String>,
}

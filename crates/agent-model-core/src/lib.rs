//! Provider-neutral model identities and chat messages, and the loopback rules for endpoints.

pub mod loopback;

use serde::{de::Error as _, Deserialize, Deserializer, Serialize};
use std::fmt;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRole {
    Conversation,
    Research,
}

impl ModelRole {
    pub const ALL: [Self; 2] = [Self::Conversation, Self::Research];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Conversation => "conversation",
            Self::Research => "research",
        }
    }
}

impl fmt::Display for ModelRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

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

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatRole {
    System,
    User,
    Assistant,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChatRequest {
    pub model: ModelId,
    pub messages: Vec<ChatMessage>,
    pub max_tokens: Option<u32>,
    pub temperature: Option<f32>,
    pub reasoning_effort: Option<ReasoningEffort>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningEffort {
    None,
    Low,
    Medium,
    High,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChatReply {
    pub model: ModelId,
    pub content: String,
    pub finish_reason: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ModelInfo {
    pub id: ModelId,
    pub owned_by: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_control_and_oversized_ids() {
        for id in ["", " model", "model ", "model\nsecret"] {
            assert!(ModelId::new(id).is_err());
        }
        assert!(ModelId::new("x".repeat(201)).is_err());
        assert_eq!(ModelId::new("qwen3.6:27b").unwrap().as_str(), "qwen3.6:27b");
        assert!(serde_json::from_str::<ModelId>("\"bad\\nname\"").is_err());
    }
}

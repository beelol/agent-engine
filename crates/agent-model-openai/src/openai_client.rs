//! The client: model discovery and chat, with bounded response bodies.

use crate::{ModelError, OpenAIConfig};
use agent_model_core::{ChatMessage, ChatReply, ChatRequest, ChatRole, ModelId, ModelInfo};
use reqwest::{Client, Response};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use url::Url;

const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone)]
pub struct OpenAIClient {
    client: Client,
    models_url: Url,
    chat_url: Url,
    api_key: Option<String>,
}

impl OpenAIClient {
    pub fn new(config: OpenAIConfig) -> Result<Self, ModelError> {
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(ModelError::Transport)?;
        let models_url = config
            .base_url
            .join("models")
            .map_err(|_| ModelError::InvalidConfig("invalid models URL"))?;
        let chat_url = config
            .base_url
            .join("chat/completions")
            .map_err(|_| ModelError::InvalidConfig("invalid chat URL"))?;
        Ok(Self {
            client,
            models_url,
            chat_url,
            api_key: config.api_key,
        })
    }

    pub async fn models(&self) -> Result<Vec<ModelInfo>, ModelError> {
        let request = self.authorize(self.client.get(self.models_url.clone()));
        let bytes = limited_body(request.send().await.map_err(ModelError::Transport)?).await?;
        let catalog: Catalog = serde_json::from_slice(&bytes)
            .map_err(|_| ModelError::InvalidResponse("invalid model catalog"))?;
        catalog
            .data
            .into_iter()
            .map(|entry| {
                Ok(ModelInfo {
                    id: ModelId::new(entry.id)
                        .map_err(|_| ModelError::InvalidResponse("invalid model ID in catalog"))?,
                    owned_by: entry.owned_by,
                })
            })
            .collect()
    }

    pub async fn chat(&self, request: &ChatRequest) -> Result<ChatReply, ModelError> {
        if request.messages.is_empty() {
            return Err(ModelError::InvalidRequest(
                "chat requires at least one message",
            ));
        }
        if request.max_tokens == Some(0) {
            return Err(ModelError::InvalidRequest("max_tokens must be positive"));
        }
        if request
            .temperature
            .is_some_and(|v| !v.is_finite() || !(0.0..=2.0).contains(&v))
        {
            return Err(ModelError::InvalidRequest(
                "temperature must be between 0 and 2",
            ));
        }
        let body = ChatBody {
            model: request.model.as_str(),
            messages: &request.messages,
            stream: false,
            max_tokens: request.max_tokens,
            temperature: request.temperature,
            reasoning_effort: request.reasoning_effort,
        };
        let send = self
            .authorize(self.client.post(self.chat_url.clone()))
            .json(&body);
        let bytes = limited_body(send.send().await.map_err(ModelError::Transport)?).await?;
        let completion: Completion = serde_json::from_slice(&bytes)
            .map_err(|_| ModelError::InvalidResponse("invalid chat completion"))?;
        let choice = completion
            .choices
            .into_iter()
            .next()
            .ok_or(ModelError::InvalidResponse(
                "chat completion had no choices",
            ))?;
        let content = choice.message.content.ok_or(ModelError::InvalidResponse(
            "chat completion had no text content",
        ))?;
        Ok(ChatReply {
            model: ModelId::new(completion.model)
                .map_err(|_| ModelError::InvalidResponse("invalid response model ID"))?,
            content,
            finish_reason: choice.finish_reason,
        })
    }

    /// Short form for one system prompt and one user turn. Callers should apply
    /// their own domain-specific prompt and input bounds before invoking this.
    pub async fn complete(
        &self,
        model: &ModelId,
        system: &str,
        user: &str,
    ) -> Result<ChatReply, ModelError> {
        self.chat(&ChatRequest {
            model: model.clone(),
            messages: vec![
                ChatMessage {
                    role: ChatRole::System,
                    content: system.to_owned(),
                },
                ChatMessage {
                    role: ChatRole::User,
                    content: user.to_owned(),
                },
            ],
            max_tokens: Some(500),
            temperature: None,
            reasoning_effort: None,
        })
        .await
    }

    fn authorize(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.api_key {
            Some(key) => request.bearer_auth(key),
            None => request,
        }
    }
}

async fn limited_body(mut response: Response) -> Result<Vec<u8>, ModelError> {
    if !response.status().is_success() {
        return Err(ModelError::Status(response.status()));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(ModelError::Transport)? {
        if body.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            return Err(ModelError::ResponseTooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[derive(Serialize)]
struct ChatBody<'a> {
    model: &'a str,
    messages: &'a [agent_model_core::ChatMessage],
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<agent_model_core::ReasoningEffort>,
}

#[derive(Deserialize)]
struct Catalog {
    data: Vec<CatalogEntry>,
}

#[derive(Deserialize)]
struct CatalogEntry {
    id: String,
    owned_by: Option<String>,
}

#[derive(Deserialize)]
struct Completion {
    model: String,
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    message: AssistantMessage,
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct AssistantMessage {
    content: Option<String>,
}

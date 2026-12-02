//! OpenAI-compatible model discovery and chat for a local or HTTPS endpoint.

use agent_model_core::{
    loopback, ChatMessage, ChatReply, ChatRequest, ChatRole, ModelId, ModelInfo,
};
use reqwest::{Client, Response};
use serde::{Deserialize, Serialize};
use std::{fmt, time::Duration};
use url::Url;

const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

pub struct OpenAIConfig {
    base_url: Url,
    api_key: Option<String>,
}

impl OpenAIConfig {
    /// `base_url` must end in `/v1`. HTTP is accepted only for literal loopback hosts or
    /// `localhost`; a non-local endpoint needs HTTPS and a nonempty API key.
    pub fn new(base_url: &str, api_key: Option<String>) -> Result<Self, ModelError> {
        let mut url =
            Url::parse(base_url).map_err(|_| ModelError::InvalidConfig("invalid base URL"))?;
        if url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(ModelError::InvalidConfig(
                "URL credentials, queries and fragments are forbidden",
            ));
        }
        if url.path().trim_end_matches('/').rsplit('/').next() != Some("v1") {
            return Err(ModelError::InvalidConfig("base URL must end in /v1"));
        }
        let loopback = url.host_str().is_some_and(loopback::is_loopback_host);
        let key = api_key.filter(|s| !s.is_empty());
        if key
            .as_ref()
            .is_some_and(|s| s.chars().any(char::is_control))
        {
            return Err(ModelError::InvalidConfig(
                "API key contains control characters",
            ));
        }
        match url.scheme() {
            "http" if loopback => {}
            "https" if loopback || key.is_some() => {}
            "https" => {
                return Err(ModelError::InvalidConfig(
                    "remote HTTPS requires an API key",
                ))
            }
            _ => {
                return Err(ModelError::InvalidConfig(
                    "only loopback HTTP or HTTPS is allowed",
                ))
            }
        }
        if !url.path().ends_with('/') {
            url.set_path(&format!("{}/", url.path()));
        }
        Ok(Self {
            base_url: url,
            api_key: key,
        })
    }
}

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

use agent_model_core::{ChatMessage, ChatRequest, ChatRole, ModelId, ReasoningEffort};
use agent_model_openai::{ModelError, OpenAIClient, OpenAIConfig};
use axum::{
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};

#[test]
fn endpoint_policy_rejects_remote_plaintext_and_missing_key() {
    assert!(OpenAIConfig::new("http://example.com/v1", Some("token".into())).is_err());
    assert!(OpenAIConfig::new("https://example.com/v1", None).is_err());
    assert!(OpenAIConfig::new("https://example.com/v1?token=abc", Some("token".into())).is_err());
    assert!(OpenAIConfig::new("https://user:pass@example.com/v1", Some("token".into())).is_err());
    assert!(OpenAIConfig::new("file:///tmp/v1", None).is_err());
    assert!(OpenAIConfig::new("http://127.0.0.1:11434/v1", None).is_ok());
    assert!(OpenAIConfig::new("https://example.com/v1", Some("token".into())).is_ok());
}

#[tokio::test]
async fn lists_models_and_completes_chat_from_local_server() {
    let app = Router::new()
        .route("/v1/models", get(|| async { Json(json!({"data":[{"id":"qwen3.6:27b","owned_by":"ollama"}]})) }))
        .route("/v1/chat/completions", post(|Json(body): Json<Value>| async move {
            assert_eq!(body["model"], "qwen3.6:27b");
            assert_eq!(body["messages"][0]["role"], "user");
            assert_eq!(body["messages"][0]["content"], "Hello");
            assert_eq!(body["stream"], false);
            assert_eq!(body["reasoning_effort"], "none");
            Json(json!({"model":"qwen3.6:27b","choices":[{"message":{"content":"Hi."},"finish_reason":"stop"}]}))
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let config = OpenAIConfig::new(&format!("http://{addr}/v1"), None).unwrap();
    let client = OpenAIClient::new(config).unwrap();
    let models = client.models().await.unwrap();
    assert_eq!(models[0].id.as_str(), "qwen3.6:27b");
    assert_eq!(models[0].owned_by.as_deref(), Some("ollama"));
    let reply = client
        .chat(&ChatRequest {
            model: ModelId::new("qwen3.6:27b").unwrap(),
            messages: vec![ChatMessage {
                role: ChatRole::User,
                content: "Hello".into(),
            }],
            max_tokens: Some(50),
            temperature: Some(0.4),
            reasoning_effort: Some(ReasoningEffort::None),
        })
        .await
        .unwrap();
    assert_eq!(reply.content, "Hi.");
    assert_eq!(reply.finish_reason.as_deref(), Some("stop"));
    server.abort();
}

#[tokio::test]
async fn reports_status_without_exposing_error_body() {
    let app = Router::new().route(
        "/v1/models",
        get(|| async { (StatusCode::UNAUTHORIZED, "secret diagnostic") }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = OpenAIClient::new(
        OpenAIConfig::new(&format!("http://{addr}/v1"), Some("private-key".into())).unwrap(),
    )
    .unwrap();
    let err = client.models().await.unwrap_err();
    assert!(matches!(err, ModelError::Status(StatusCode::UNAUTHORIZED)));
    assert!(!err.to_string().contains("secret"));
    assert!(!err.to_string().contains("private-key"));
    server.abort();
}

/// A local server whose `/v1/models` and `/v1/chat/completions` answer with `body`.
async fn serving(body: &'static str) -> (OpenAIClient, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route("/v1/models", get(move || async move { body }))
        .route("/v1/chat/completions", post(move || async move { body }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let config = OpenAIConfig::new(&format!("http://{addr}/v1"), None).unwrap();
    (OpenAIClient::new(config).unwrap(), server)
}

fn hello(model: &str) -> ChatRequest {
    ChatRequest {
        model: ModelId::new(model).unwrap(),
        messages: vec![ChatMessage {
            role: ChatRole::User,
            content: "Hello".into(),
        }],
        max_tokens: None,
        temperature: None,
        reasoning_effort: None,
    }
}

fn config_error(base_url: &str, api_key: Option<&str>) -> String {
    match OpenAIConfig::new(base_url, api_key.map(str::to_string)) {
        Ok(_) => "accepted".to_string(),
        Err(error) => error.to_string(),
    }
}

#[test]
fn endpoint_policy_says_what_is_wrong() {
    assert_eq!(config_error("not a url", None), "invalid base URL");
    assert_eq!(
        config_error("https://example.com/v1#part", Some("token")),
        "URL credentials, queries and fragments are forbidden"
    );
    assert_eq!(
        config_error("http://127.0.0.1:11434/api", None),
        "base URL must end in /v1"
    );
    assert_eq!(
        config_error("https://example.com/v1", Some("to\nken")),
        "API key contains control characters"
    );
    assert_eq!(
        config_error("https://example.com/v1", Some("")),
        "remote HTTPS requires an API key"
    );
    assert_eq!(
        config_error("http://example.com/v1", Some("token")),
        "only loopback HTTP or HTTPS is allowed"
    );
    for accepted in [
        "http://localhost:11434/v1/",
        "http://[::1]:11434/proxy/v1",
        "https://127.0.0.1:8443/v1",
    ] {
        assert_eq!(config_error(accepted, None), "accepted", "{accepted}");
    }
}

#[tokio::test]
async fn a_chat_request_is_checked_before_it_is_sent() {
    // Nothing listens here: a request that passed the checks would fail as a transport error.
    let config = OpenAIConfig::new("http://127.0.0.1:9/v1", None).unwrap();
    let client = OpenAIClient::new(config).unwrap();
    let refusal = |request: ChatRequest| {
        let client = client.clone();
        async move { client.chat(&request).await.unwrap_err().to_string() }
    };

    let mut empty = hello("local-chat");
    empty.messages.clear();
    assert_eq!(refusal(empty).await, "chat requires at least one message");

    let mut no_tokens = hello("local-chat");
    no_tokens.max_tokens = Some(0);
    assert_eq!(refusal(no_tokens).await, "max_tokens must be positive");

    for temperature in [-0.1, 2.1, f32::NAN, f32::INFINITY] {
        let mut request = hello("local-chat");
        request.temperature = Some(temperature);
        assert_eq!(
            refusal(request).await,
            "temperature must be between 0 and 2",
            "{temperature}"
        );
    }

    let mut edge = hello("local-chat");
    edge.temperature = Some(2.0);
    assert_eq!(refusal(edge).await, "model service transport error");
}

#[tokio::test]
async fn unusable_replies_are_named_without_their_content() {
    let cases = [
        (
            "not json",
            "invalid model catalog",
            "invalid chat completion",
        ),
        (
            r#"{"data":[{"id":"bad\nid"}],"model":"local-chat","choices":[]}"#,
            "invalid model ID in catalog",
            "chat completion had no choices",
        ),
        (
            r#"{"data":[],"model":"local-chat","choices":[{"message":{"content":null}}]}"#,
            "",
            "chat completion had no text content",
        ),
        (
            r#"{"data":[],"model":"bad\nid","choices":[{"message":{"content":"Hi."}}]}"#,
            "",
            "invalid response model ID",
        ),
    ];
    for (body, models_error, chat_error) in cases {
        let (client, server) = serving(body).await;
        match client.models().await {
            Ok(models) => assert!(models.is_empty() && models_error.is_empty(), "{body}"),
            Err(error) => assert_eq!(error.to_string(), models_error, "{body}"),
        }
        let error = client.chat(&hello("local-chat")).await.unwrap_err();
        assert_eq!(error.to_string(), chat_error, "{body}");
        server.abort();
    }
}

#[tokio::test]
async fn a_reply_over_two_mebibytes_is_refused() {
    let body: &'static str = Box::leak("x".repeat(2 * 1024 * 1024 + 1).into_boxed_str());
    let (client, server) = serving(body).await;
    let error = client.models().await.unwrap_err();
    assert!(matches!(error, ModelError::ResponseTooLarge));
    assert_eq!(error.to_string(), "model service response exceeded 2 MiB");
    server.abort();
}

#[tokio::test]
async fn complete_sends_a_system_and_a_user_message_with_the_key() {
    let app = Router::new().route(
        "/v1/chat/completions",
        post(
            |headers: axum::http::HeaderMap, Json(body): Json<Value>| async move {
                assert_eq!(headers["authorization"], "Bearer private-key");
                assert_eq!(
                    body,
                    json!({"model": "local-chat", "stream": false, "max_tokens": 500, "messages": [
                        {"role": "system", "content": "Be concise."},
                        {"role": "user", "content": "Hello"},
                    ]})
                );
                Json(json!({"model": "local-chat", "choices": [{"message": {"content": "Hi."}}]}))
            },
        ),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let config = OpenAIConfig::new(&format!("http://{addr}/v1"), Some("private-key".into()));
    let client = OpenAIClient::new(config.unwrap()).unwrap();

    let model = ModelId::new("local-chat").unwrap();
    let reply = client
        .complete(&model, "Be concise.", "Hello")
        .await
        .unwrap();
    assert_eq!(reply.model, model);
    assert_eq!(reply.content, "Hi.");
    assert_eq!(reply.finish_reason, None);
    server.abort();
}

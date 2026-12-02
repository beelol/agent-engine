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

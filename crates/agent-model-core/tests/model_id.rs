use agent_model_core::ModelId;

#[test]
fn rejects_empty_control_and_oversized_ids() {
    for id in ["", " model", "model ", "model\nsecret"] {
        assert!(ModelId::new(id).is_err());
    }
    assert!(ModelId::new("x".repeat(201)).is_err());
    assert_eq!(ModelId::new("qwen3.6:27b").unwrap().as_str(), "qwen3.6:27b");
    assert!(serde_json::from_str::<ModelId>("\"bad\\nname\"").is_err());
}

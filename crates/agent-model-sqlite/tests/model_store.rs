use agent_model_core::{ModelId, ModelRole};
use agent_model_sqlite::ModelStore;

#[test]
fn selections_are_independent_and_updateable() {
    let store = ModelStore::open_in_memory().unwrap();
    assert_eq!(store.get(ModelRole::Conversation).unwrap(), None);
    let chat = ModelId::new("qwen3.6:27b").unwrap();
    let research = ModelId::new("qwen3.5:9b-mlx").unwrap();
    store.set(ModelRole::Conversation, &chat).unwrap();
    store.set(ModelRole::Research, &research).unwrap();
    assert_eq!(store.get(ModelRole::Conversation).unwrap(), Some(chat));
    assert_eq!(store.get(ModelRole::Research).unwrap(), Some(research));
    store.clear(ModelRole::Conversation).unwrap();
    assert_eq!(store.selections().unwrap().len(), 1);
}

#[test]
fn selection_survives_reopening_file() {
    let path = std::env::temp_dir().join(format!(
        "agent-model-sqlite-{}-{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let id = ModelId::new("local-chat").unwrap();
    ModelStore::open(&path)
        .unwrap()
        .set(ModelRole::Conversation, &id)
        .unwrap();
    let reopened = ModelStore::open(&path).unwrap();
    assert_eq!(reopened.get(ModelRole::Conversation).unwrap(), Some(id));
    drop(reopened);
    std::fs::remove_file(path).unwrap();
}

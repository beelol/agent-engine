use agent_jsonrpc::{classify, id_key, Message};
use serde_json::{json, Value};

#[test]
fn messages_are_told_apart_by_their_members() {
    let request = json!({"jsonrpc": "2.0", "id": 4, "method": "session/request_permission", "params": {"options": []}});
    assert_eq!(
        classify(&request),
        Message::Request {
            id: &json!(4),
            method: "session/request_permission",
            params: &json!({"options": []})
        }
    );
    let note = json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {}}});
    assert_eq!(
        classify(&note),
        Message::Notification {
            method: "session/update",
            params: &json!({"update": {}})
        }
    );
    let answer = json!({"jsonrpc": "2.0", "id": 1, "result": {"sessionId": "s"}});
    assert_eq!(
        classify(&answer),
        Message::Response {
            id: &json!(1),
            result: &json!({"sessionId": "s"}),
            error: None
        }
    );
    let failed = json!({"id": 2, "error": {"code": -32000, "message": "no"}, "result": null});
    assert!(
        matches!(classify(&failed), Message::Response { error: Some(e), .. } if e["code"] == -32000)
    );
    let null_error = json!({"id": 2, "error": null, "result": 5});
    assert!(matches!(
        classify(&null_error),
        Message::Response { error: None, .. }
    ));
    assert_eq!(id_key(&json!("a")), Some("a".into()));
    assert_eq!(id_key(&json!(12)), Some("12".into()));
    assert_eq!(id_key(&Value::Null), None);
}

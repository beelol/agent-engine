use agent_jsonrpc::{codes, error, response, Peer};
use serde_json::{json, Value};

fn lines(peer: Peer<Vec<u8>>) -> Vec<String> {
    String::from_utf8(peer.into_inner())
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn messages_are_written_one_per_line_as_serde_json_writes_them() {
    let mut peer = Peer::new(Vec::new());
    assert_eq!(
        peer.request(
            "initialize",
            json!({"protocolVersion": 1, "clientCapabilities": {}})
        )
        .unwrap(),
        1
    );
    assert_eq!(
        peer.request("session/new", json!({"cwd": "/w"})).unwrap(),
        2
    );
    peer.notify("session/cancel", json!({"sessionId": "s"}))
        .unwrap();
    peer.reply(&json!(7), json!({"outcome": {"outcome": "cancelled"}}))
        .unwrap();
    peer.refuse(&json!("x"), codes::METHOD_NOT_FOUND, "not offered")
        .unwrap();
    // Each line is exactly what `json!` with the same members writes, so a switch to the peer
    // changes no byte on the wire.
    assert_eq!(lines(peer), [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": 1, "clientCapabilities": {}}}).to_string(),
        json!({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {"cwd": "/w"}}).to_string(),
        json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "s"}}).to_string(),
        json!({"jsonrpc": "2.0", "id": 7, "result": {"outcome": {"outcome": "cancelled"}}}).to_string(),
        json!({"jsonrpc": "2.0", "id": "x", "error": {"code": -32601, "message": "not offered"}}).to_string(),
    ]);
    assert_eq!(
        response(json!(3), json!({})),
        json!({"jsonrpc": "2.0", "id": 3, "result": {}})
    );
    assert_eq!(
        error(Value::Null, codes::PARSE_ERROR, "invalid JSON").to_string(),
        r#"{"error":{"code":-32700,"message":"invalid JSON"},"id":null,"jsonrpc":"2.0"}"#
    );
}

#[test]
fn an_unversioned_peer_leaves_out_jsonrpc() {
    let mut peer = Peer::without_version(Vec::new());
    peer.request("turn/interrupt", json!({"threadId": "t"}))
        .unwrap();
    assert_eq!(
        lines(peer),
        [r#"{"id":1,"method":"turn/interrupt","params":{"threadId":"t"}}"#]
    );
}

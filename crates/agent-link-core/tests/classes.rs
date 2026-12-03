use agent_link_core::{Class, MethodTable, Refusal, Scope};
use serde_json::json;

#[test]
fn unknown_local_and_watch_rules_fail_closed() {
    let table = MethodTable::new()
        .with("state", Class::Read)
        .with("chat.send", Class::Control)
        .with("gateway.pair_start", Class::LocalOnly);
    assert_eq!(table.allowed("state", Scope::Watch).unwrap(), Class::Read);
    assert_eq!(
        table.allowed("chat.send", Scope::Full).unwrap(),
        Class::Control
    );
    assert!(table.allowed("chat.send", Scope::Watch).is_err());
    assert!(table.allowed("gateway.pair_start", Scope::Full).is_err());
    assert!(table.allowed("anything.else", Scope::Full).is_err());
}

#[test]
fn refusals_are_typed_and_own_methods_reach_every_device() {
    let table = MethodTable::new()
        .with("device.rename", Class::Own)
        .with("chat.send", Class::Control)
        .with("gateway.pair_start", Class::LocalOnly);
    assert_eq!(table.check("device.rename", Scope::Watch), Ok(Class::Own));
    assert_eq!(
        table.check("chat.send", Scope::Watch),
        Err(Refusal::WatchOnly)
    );
    assert_eq!(
        table.check("gateway.pair_start", Scope::Full),
        Err(Refusal::LocalOnly)
    );
    assert_eq!(
        table.check("nope", Scope::Full),
        Err(Refusal::UnknownMethod)
    );
    assert_eq!(
        table
            .allowed("chat.send", Scope::Watch)
            .unwrap_err()
            .to_string(),
        "watch only"
    );
    assert!(
        Class::Own < Class::Read
            && Class::Read < Class::Control
            && Class::Control < Class::LocalOnly
    );
    assert_eq!(Scope::parse("watch"), Some(Scope::Watch));
    assert_eq!(Scope::parse(Scope::Full.as_str()), Some(Scope::Full));
    assert_eq!(Scope::parse("admin"), None);
}

#[test]
fn a_device_may_send_only_the_parameters_a_method_takes() {
    let table = MethodTable::new()
        .with_params("chat.send", Class::Control, &["run", "text"])
        .with("state", Class::Read);
    assert!(table
        .undeclared_params("chat.send", &json!({"run": "r", "text": "t"}))
        .is_empty());
    assert_eq!(
        table.undeclared_params("chat.send", &json!({"run": "r", "program": "/bin/sh"})),
        ["program"]
    );
    assert_eq!(
        table.undeclared_params("state", &json!({"any": 1})),
        ["any"],
        "not described field by field: nothing may be sent"
    );
    assert_eq!(table.undeclared_params("unknown", &json!({"x": 1})), ["x"]);
    assert!(table.undeclared_params("state", &json!(null)).is_empty());
}

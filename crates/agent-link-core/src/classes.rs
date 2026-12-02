//! Method classes and device scopes. Each application supplies its own table; an unknown
//! method fails closed and a watch-only device cannot run a control method. A table can also say
//! which parameters each method takes, so a device can be refused anything else.

use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Full,
    Watch,
}

impl Scope {
    /// `"full"` or `"watch"`, as a device record stores the scope.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "full" => Some(Scope::Full),
            "watch" => Some(Scope::Watch),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Scope::Full => "full",
            Scope::Watch => "watch",
        }
    }
}

/// Ordered as declared: own, read, control, local only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    /// The calling device's own session and settings; any paired device.
    Own,
    /// Reads state or subscribes; any paired device.
    Read,
    /// Changes state; a full-scope device only.
    Control,
    /// Management the local owner performs on the host; never reachable from a device.
    LocalOnly,
}

/// Why a device may not call a method, as a typed value the application turns into its own
/// error code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The table has no such method.
    UnknownMethod,
    /// The method is [`Class::LocalOnly`].
    LocalOnly,
    /// The method is [`Class::Control`] and the device's scope is [`Scope::Watch`].
    WatchOnly,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Refusal::UnknownMethod => "unknown method",
            Refusal::LocalOnly => "local owner only",
            Refusal::WatchOnly => "watch only",
        })
    }
}

impl std::error::Error for Refusal {}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MethodTable {
    classes: BTreeMap<String, Class>,
    /// The parameters each method takes, for a method described field by field.
    params: BTreeMap<String, Vec<String>>,
}

impl MethodTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, method: &str, class: Class) -> Self {
        self.classes.insert(method.into(), class);
        self
    }

    /// `method` of `class`, taking only `params`.
    pub fn with_params(mut self, method: &str, class: Class, params: &[&str]) -> Self {
        self.classes.insert(method.into(), class);
        self.params.insert(
            method.into(),
            params.iter().map(|p| p.to_string()).collect(),
        );
        self
    }

    pub fn class_of(&self, method: &str) -> Option<Class> {
        self.classes.get(method).copied()
    }

    pub fn methods(&self) -> impl Iterator<Item = (&str, Class)> {
        self.classes
            .iter()
            .map(|(name, class)| (name.as_str(), *class))
    }

    /// What a device of `scope` may call, or why not.
    pub fn check(&self, method: &str, scope: Scope) -> Result<Class, Refusal> {
        match self.class_of(method) {
            None => Err(Refusal::UnknownMethod),
            Some(Class::LocalOnly) => Err(Refusal::LocalOnly),
            Some(Class::Control) if scope == Scope::Watch => Err(Refusal::WatchOnly),
            Some(class) => Ok(class),
        }
    }

    pub fn allowed(&self, method: &str, scope: Scope) -> anyhow::Result<Class> {
        Ok(self.check(method, scope)?)
    }

    /// The members of `params` that `method` does not take, in their order. A method whose
    /// parameters are not described field by field ([`MethodTable::with_params`]) takes none, so
    /// everything a device sent to it is returned.
    pub fn undeclared_params(&self, method: &str, params: &Value) -> Vec<String> {
        let sent: Vec<String> = params
            .as_object()
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default();
        match self.params.get(method) {
            Some(declared) => sent.into_iter().filter(|k| !declared.contains(k)).collect(),
            None => sent,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
}

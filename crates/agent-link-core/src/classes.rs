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

//! Best-effort secret redaction for stored/displayed output.

use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

fn patterns() -> &'static [Regex] {
    static P: OnceLock<Vec<Regex>> = OnceLock::new();
    P.get_or_init(|| {
        [
            // At a word's start: `ask-3f…` (a question's id) is not a key.
            r"\bsk-[A-Za-z0-9_\-]{16,}",
            r"\bsk-ant-[A-Za-z0-9_\-]{16,}",
            r"eyJ[A-Za-z0-9_\-]{8,}\.[A-Za-z0-9_\-]{8,}\.[A-Za-z0-9_\-]{8,}",
            r"(?i)bearer\s+[A-Za-z0-9._\-]{16,}",
            // Consume escaped quotes/backslashes as part of the value.
            r#"(?i)"(access_token|refresh_token|id_token|api_key|apikey|password|secret)"\s*:\s*"(?:[^"\\]|\\.)*""#,
            r"gh[pousr]_[A-Za-z0-9]{20,}",
            // GitHub fine-grained tokens and AWS access key ids.
            r"\bgithub_pat_[A-Za-z0-9_]{20,}",
            r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b",
            r"xox[abprs]-[A-Za-z0-9\-]{10,}",
        ]
        .iter()
        .map(|p| Regex::new(p).unwrap())
        .collect()
    })
}

/// Secrets in `text` (API keys, JWTs, bearer tokens, credential fields of quoted JSON, GitHub
/// and Slack tokens, AWS access key ids) replaced with `[redacted]`.
pub fn redact(text: &str) -> String {
    let mut out = text.to_string();
    for re in patterns() {
        if re.is_match(&out) {
            out = re
                .replace_all(&out, |caps: &regex::Captures| {
                    if let Some(key) = caps.get(1) {
                        format!("\"{}\": \"[redacted]\"", key.as_str())
                    } else {
                        "[redacted]".to_string()
                    }
                })
                .to_string();
        }
    }

    out
}

/// [`redact`] applied to every string of a JSON value, and to its keys; a value under a key that
/// names a credential (`token`, `password`, `api_key`, ...) is replaced whole.
pub fn redact_value(v: Value) -> Value {
    match v {
        Value::String(s) => Value::String(redact(&s)),
        Value::Array(a) => Value::Array(a.into_iter().map(redact_value).collect()),
        Value::Object(o) => Value::Object(
            o.into_iter()
                .map(|(k, v)| {
                    // Classify with the original field name, then redact credentials in key text too.
                    let lower = k.to_ascii_lowercase();
                    let k = redact(&k);
                    let secret = [
                        "token",
                        "access_token",
                        "refresh_token",
                        "id_token",
                        "oauth_token",
                        "api_key",
                        "apikey",
                        "authorization",
                        "password",
                        "secret",
                        "client_secret",
                        "cookie",
                    ];
                    if secret.contains(&lower.as_str()) {
                        (k, Value::String("[redacted]".into()))
                    } else {
                        (k, redact_value(v))
                    }
                })
                .collect(),
        ),

        other => other,
    }
}

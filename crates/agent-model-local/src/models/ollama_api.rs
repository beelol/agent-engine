//! Ollama's HTTP API, only ever addressed on loopback.

use anyhow::{anyhow, bail, Result};
use serde_json::Value;
use std::time::Duration;

pub const DEFAULT_URL: &str = "http://127.0.0.1:11434";

/// `url` as an Ollama address, without a trailing `/`: plain HTTP on loopback (`127.0.0.1`,
/// `localhost` or `::1`), with no user name, password, query or fragment. Anything else is refused,
/// so that `http://localhost:11434@example.com` (a user name, then another host) never passes.
pub fn check_url(url: &str) -> Result<String> {
    let parsed = url::Url::parse(url).map_err(|_| anyhow!("{url} is not an Ollama address"))?;
    if parsed.scheme() != "http" {
        bail!("Ollama is addressed over plain HTTP on loopback, not {url}");
    }

    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        bail!("an Ollama address has no user name, password, query or fragment");
    }

    let is_loopback = match parsed.host() {
        Some(url::Host::Domain(name)) if name.eq_ignore_ascii_case("localhost") => true,
        Some(url::Host::Ipv4(ip)) => ip == std::net::Ipv4Addr::LOCALHOST,
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    };
    if !is_loopback {
        bail!(
            "Ollama is only ever addressed on this machine (loopback), not {}",
            parsed.host_str().unwrap_or_default()
        );
    }

    Ok(url.trim_end_matches('/').to_string())
}

fn agent(seconds: u64) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(2))
        .timeout(Duration::from_secs(seconds))
        .build()
}

fn http(result: std::result::Result<ureq::Response, ureq::Error>) -> Result<Value> {
    let body = answered(result)?.into_string()?;
    let json = serde_json::from_str(&body).unwrap_or(Value::Null);

    Ok(json)
}

/// Ollama's response, or why there is none: the status and start of the body it refused with, or
/// that it does not answer.
pub(crate) fn answered(
    result: std::result::Result<ureq::Response, ureq::Error>,
) -> Result<ureq::Response> {
    match result {
        Ok(response) => Ok(response),
        Err(ureq::Error::Status(code, response)) => {
            let body = response.into_string().unwrap_or_default();
            let start: String = body.chars().take(200).collect();

            bail!("Ollama answered {code}: {start}")
        }

        Err(error) => bail!("Ollama is not answering: {error}"),
    }
}

/// `GET` an Ollama endpoint at `url` (an address [`check_url`] accepted).
pub fn get(url: &str, path: &str, seconds: u64) -> Result<Value> {
    http(agent(seconds).get(&format!("{url}{path}")).call())
}

/// `POST` JSON to an Ollama endpoint at `url` (an address [`check_url`] accepted).
pub fn post(url: &str, path: &str, body: &Value, seconds: u64) -> Result<Value> {
    http(
        agent(seconds)
            .post(&format!("{url}{path}"))
            .set("content-type", "application/json")
            .send_string(&body.to_string()),
    )
}

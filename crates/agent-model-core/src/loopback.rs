//! Loopback rules for model endpoints, shared by every crate and app that decides whether an
//! endpoint is on this machine.
//!
//! Two rules, each for one decision:
//! - [`is_loopback_host`]: may plain HTTP (or HTTPS without an API key) be used? A literal loopback
//!   address or `localhost` (`agent-model-openai`'s endpoint configuration).
//! - [`verified_port`]: is this exact URL a local endpoint that may stand in for a remote one?
//!   Only `http://127.0.0.1:<port>/<path>` with a plain path qualifies, so no host name,
//!   user-info, remote URL, zero port or URL metacharacter can turn into a local route.

use std::net::IpAddr;

/// True for a URL host that is a literal loopback address (`127.0.0.0/8`, `::1`, with or without
/// IPv6 brackets) or `localhost` in any case.
pub fn is_loopback_host(host: &str) -> bool {
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    match bare.parse::<IpAddr>() {
        Ok(ip) => ip.is_loopback(),
        Err(_) => host.eq_ignore_ascii_case("localhost"),
    }
}

/// The port of a verified numeric IPv4 loopback endpoint: `http://127.0.0.1:<port>/<path>`, a
/// nonzero port of at most five digits, and a nonempty path of at most 80 ASCII letters, digits,
/// `/`, `-`, `_` and `.`. Anything else is `None`.
pub fn verified_port(url: &str) -> Option<u16> {
    let suffix = url.strip_prefix("http://127.0.0.1:")?;
    let (port, path) = suffix.split_once('/')?;
    if port.is_empty()
        || port.len() > 5
        || !port.bytes().all(|byte| byte.is_ascii_digit())
        || path.is_empty()
        || path.len() > 80
        || !path
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.'))
    {
        return None;
    }

    port.parse::<u16>().ok().filter(|value| *value > 0)
}

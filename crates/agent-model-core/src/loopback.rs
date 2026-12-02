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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verified_ports_are_numeric_ipv4_loopback_only() {
        assert_eq!(verified_port("http://127.0.0.1:11434/v1"), Some(11434));
        assert_eq!(verified_port("http://127.0.0.1:47811/v1"), Some(47811));
        assert_eq!(verified_port("http://127.0.0.1:1/a-b_c.d/e"), Some(1));
        for url in [
            "http://localhost:47811/v1",
            "http://127.0.0.1:47811@evil.test/v1",
            "https://127.0.0.1:47811/v1",
            "http://127.0.0.1:0/v1",
            "http://127.0.0.1:47811",
            "http://127.0.0.1:47811/",
            "http://127.0.0.1:/v1",
            "http://127.0.0.1:123456/v1",
            "http://127.0.0.1:65536/v1",
            "http://127.0.0.1:4781a/v1",
            "http://127.0.0.1:47811/v1?x=1",
            "http://127.0.0.1:47811/v1#x",
            "http://127.0.0.1:47811/v%31",
            "http://127.0.0.2:47811/v1",
            "http://[::1]:47811/v1",
            "",
        ] {
            assert_eq!(verified_port(url), None, "{url}");
        }
        let long = format!("http://127.0.0.1:1/{}", "a".repeat(80));
        assert_eq!(verified_port(&long), Some(1));
        let longer = format!("http://127.0.0.1:1/{}", "a".repeat(81));
        assert_eq!(verified_port(&longer), None);
    }

    #[test]
    fn loopback_hosts_are_literal_loopback_or_localhost() {
        for host in [
            "127.0.0.1",
            "127.1.2.3",
            "::1",
            "[::1]",
            "localhost",
            "LocalHost",
        ] {
            assert!(is_loopback_host(host), "{host}");
        }
        for host in [
            "",
            "10.0.0.1",
            "192.168.1.5",
            "[fe80::1]",
            "localhost.evil.test",
            "example.com",
            "0.0.0.0",
        ] {
            assert!(!is_loopback_host(host), "{host}");
        }
    }
}

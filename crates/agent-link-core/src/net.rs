//! Which peers may reach the link, and which addresses the host offers to a phone.

use std::net::{IpAddr, Ipv4Addr};

/// Loopback, private and link-local ranges. The link is for the local network only.
pub fn is_local_range(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_local_range(IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            v6.is_loopback() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
    }
}

/// A range the owner added, as `a.b.c.d/len`.
#[derive(Clone, Debug, PartialEq)]
pub struct Cidr {
    pub base: Ipv4Addr,
    pub len: u8,
}

impl Cidr {
    pub fn parse(text: &str) -> Option<Self> {
        let (addr, len) = text.trim().split_once('/')?;
        let len: u8 = len.parse().ok()?;
        if len > 32 {
            return None;
        }
        Some(Self {
            base: addr.parse().ok()?,
            len,
        })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        let v4 = match ip {
            IpAddr::V4(v4) => v4,
            IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
                Some(v4) => v4,
                None => return false,
            },
        };
        if self.len == 0 {
            return true;
        }
        let mask = u32::MAX << (32 - self.len as u32);
        (u32::from(v4) & mask) == (u32::from(self.base) & mask)
    }
}

pub fn is_allowed(ip: IpAddr, extra: &[Cidr]) -> bool {
    is_local_range(ip) || extra.iter().any(|c| c.contains(ip))
}

/// The host's own IPv4 addresses in local ranges, loopback last.
pub fn local_addresses() -> Vec<String> {
    let mut out: Vec<Ipv4Addr> = Vec::new();
    let Ok(interfaces) = if_addrs::get_if_addrs() else {
        return vec!["127.0.0.1".into()];
    };
    for interface in interfaces {
        if let IpAddr::V4(ip) = interface.ip() {
            if is_local_range(IpAddr::V4(ip)) && !out.contains(&ip) {
                out.push(ip);
            }
        }
    }
    out.sort_by_key(|ip| (ip.is_loopback(), ip.is_link_local(), *ip));
    if !out.iter().any(|ip| ip.is_loopback()) {
        out.push(Ipv4Addr::LOCALHOST);
    }
    out.into_iter().map(|ip| ip.to_string()).collect()
}

/// The host's name as people see it, for the phone's "connected to" line.
pub fn host_name() -> String {
    host_name_or("Host")
}

/// [`host_name`] with the application's own word for a host whose name cannot be read.
pub fn host_name_or(fallback: &str) -> String {
    match gethostname::gethostname().into_string() {
        Ok(name) if !name.is_empty() => name.trim_end_matches(".local").to_string(),
        _ => fallback.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_ranges_are_allowed() {
        for ok in [
            "127.0.0.1",
            "10.0.2.2",
            "10.255.1.1",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.1.20",
            "169.254.10.10",
            "::1",
            "fe80::1",
            "fd12:3456::1",
            "::ffff:192.168.1.5",
        ] {
            assert!(
                is_allowed(ok.parse().unwrap(), &[]),
                "{ok} should be allowed"
            );
        }
        for no in [
            "8.8.8.8",
            "172.32.0.1",
            "172.15.0.1",
            "192.169.0.1",
            "100.64.0.1",
            "1.1.1.1",
            "2001:4860:4860::8888",
            "::ffff:8.8.8.8",
        ] {
            assert!(
                !is_allowed(no.parse().unwrap(), &[]),
                "{no} should be refused"
            );
        }
        let vpn = [Cidr::parse("100.64.0.0/10").unwrap()];
        assert!(is_allowed("100.64.0.1".parse().unwrap(), &vpn));
        assert!(is_allowed("100.127.255.254".parse().unwrap(), &vpn));
        assert!(!is_allowed("100.128.0.1".parse().unwrap(), &vpn));
        assert!(Cidr::parse("1.2.3.4/33").is_none());
        assert!(Cidr::parse("nope").is_none());
    }

    #[test]
    fn the_host_offers_at_least_loopback() {
        let addrs = local_addresses();
        assert!(addrs.contains(&"127.0.0.1".to_string()));
        assert!(addrs.iter().all(|a| is_local_range(a.parse().unwrap())));
    }

    #[test]
    fn the_host_name_has_no_local_suffix_and_is_never_empty() {
        let name = host_name_or("Mac");
        assert!(!name.is_empty() && !name.ends_with(".local"));
        assert_eq!(host_name(), host_name_or("Host"));
    }
}

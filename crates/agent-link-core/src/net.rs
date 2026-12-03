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

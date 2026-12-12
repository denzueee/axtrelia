//! Which addresses an outbound connection may go to.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// How far a connection may reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// Addresses on the public internet only.
    Public,
    /// Private networks too. Loopback, link-local and metadata addresses stay closed.
    Private,
    /// Private networks and nothing else, for traffic that must not cross the internet.
    PrivateOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Public,
    Private,
    /// Never reachable, whatever the policy says.
    Closed,
}

fn v4(ip: Ipv4Addr) -> Class {
    let [a, b, c, _] = ip.octets();
    // Cloud platform services that sit outside the link-local range: a metadata service in
    // the shared address space and a host agent on a public address.
    if ip == Ipv4Addr::new(100, 100, 100, 200) || ip == Ipv4Addr::new(168, 63, 129, 16) {
        return Class::Closed;
    }
    match (a, b, c) {
        // "This network", loopback, link-local (cloud metadata), multicast and reserved.
        (0 | 127, _, _) | (169, 254, _) | (224..=255, _, _) => Class::Closed,
        // Protocol assignments, documentation, 6to4 relay and benchmarking.
        (192, 0, 0 | 2) | (192, 88, 99) | (198, 18 | 19, _) | (198, 51, 100) | (203, 0, 113) => {
            Class::Closed
        }
        (10, _, _) | (172, 16..=31, _) | (192, 168, _) | (100, 64..=127, _) => Class::Private,
        _ => Class::Public,
    }
}

/// Deny by default: only global unicast and unique local addresses can be reached.
fn v6(ip: Ipv6Addr) -> Class {
    let s = ip.segments();
    let embedded = |high: u16, low: u16| {
        let [a, b] = high.to_be_bytes();
        let [c, d] = low.to_be_bytes();
        v4(Ipv4Addr::new(a, b, c, d))
    };
    // IPv4 written as IPv6, directly or through the well-known NAT64 prefix.
    if s[..5] == [0; 5] && s[5] == 0xffff {
        return embedded(s[6], s[7]);
    }
    if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return embedded(s[6], s[7]);
    }
    // Cloud metadata and credential services in the unique local range.
    if s[..2] == [0xfd00, 0x0ec2] || ip == Ipv6Addr::new(0xfd20, 0xce, 0, 0, 0, 0, 0, 0x254) {
        return Class::Closed;
    }
    if s[0] & 0xfe00 == 0xfc00 {
        return Class::Private;
    }
    if s[0] & 0xe000 != 0x2000 {
        return Class::Closed;
    }
    match s[0] {
        // 6to4 carries an IPv4 address.
        0x2002 => embedded(s[1], s[2]),
        // Teredo and other protocol assignments, documentation.
        0x2001 if s[1] < 0x0200 || s[1] == 0x0db8 => Class::Closed,
        0x3fff if s[1] & 0xf000 == 0 => Class::Closed,
        _ => Class::Public,
    }
}

/// The policy applied to every address a connection would use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guard {
    reach: Reach,
    exceptions: Vec<IpAddr>,
}

impl Guard {
    pub fn new(reach: Reach) -> Self {
        Self {
            reach,
            exceptions: Vec::new(),
        }
    }

    /// Opens single addresses an operator chose, for example a service on the same host.
    pub fn allowing(mut self, addresses: impl IntoIterator<Item = IpAddr>) -> Self {
        self.exceptions.extend(addresses);
        self
    }

    pub fn permits(&self, ip: IpAddr) -> bool {
        if self.exceptions.contains(&ip) {
            return true;
        }
        let class = match ip {
            IpAddr::V4(ip) => v4(ip),
            IpAddr::V6(ip) => v6(ip),
        };
        match class {
            Class::Public => self.reach != Reach::PrivateOnly,
            Class::Private => self.reach != Reach::Public,
            Class::Closed => false,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn permits(reach: Reach, ip: &str) -> bool {
        Guard::new(reach).permits(ip.parse().unwrap())
    }

    #[test]
    fn public_addresses_are_open() {
        for ip in [
            "1.1.1.1",
            "93.184.216.34",
            "172.32.0.1",
            "192.169.0.1",
            "2606:4700:4700::1111",
            "::ffff:1.1.1.1",
            "64:ff9b::101:101",
            "2002:0101:0101::1",
        ] {
            assert!(permits(Reach::Public, ip), "{ip}");
        }
    }

    #[test]
    fn private_addresses_need_private_reach() {
        for ip in [
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.10",
            "100.64.0.1",
            "fc00::1",
            "fd12:3456::1",
            "::ffff:192.168.1.10",
            "64:ff9b::a00:1",
            "2002:0a00:0001::1",
        ] {
            assert!(!permits(Reach::Public, ip), "{ip}");
            assert!(permits(Reach::Private, ip), "{ip}");
        }
    }

    #[test]
    fn private_only_reach_closes_the_internet() {
        assert!(!permits(Reach::PrivateOnly, "1.1.1.1"));
        assert!(!permits(Reach::PrivateOnly, "2606:4700:4700::1111"));
        assert!(permits(Reach::PrivateOnly, "10.0.0.1"));
        assert!(permits(Reach::PrivateOnly, "fd12::1"));
        assert!(!permits(Reach::PrivateOnly, "127.0.0.1"));
    }

    #[test]
    fn some_addresses_are_never_open() {
        for ip in [
            "0.0.0.0",
            "127.0.0.1",
            "127.255.0.1",
            "169.254.169.254",
            "100.100.100.200",
            "168.63.129.16",
            "fd00:ec2::23",
            "fd20:ce::254",
            "192.0.2.1",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "fe80::1",
            "ff02::1",
            "fd00:ec2::254",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "64:ff9b::7f00:1",
            "64:ff9b:1::1",
            "::127.0.0.1",
            "100::1",
            "2001::1",
            "2001:db8::1",
            "2002:7f00:0001::1",
            "2002:a9fe:a9fe::1",
        ] {
            assert!(!permits(Reach::Private, ip), "{ip}");
        }
    }

    #[test]
    fn an_exception_opens_exactly_that_address() {
        let guard = Guard::new(Reach::Public).allowing(["127.0.0.1".parse().unwrap()]);
        assert!(guard.permits("127.0.0.1".parse().unwrap()));
        assert!(!guard.permits("127.0.0.2".parse().unwrap()));
        assert!(!guard.permits("::1".parse().unwrap()));
    }
}

//! Read-only view of the device network for the web setup and settings.
//!
//! The platform runs without networking capabilities, so it never queries
//! netlink itself. `rumahl-hosts.service` already publishes the addresses the
//! device uses in `/run/rumahl/ips`; the gateway and resolver come from the
//! kernel and libc files. Nothing here configures the interface.

use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NetworkMode {
    /// A routable address (usually from DHCP).
    Automatic,
    /// RFC 3927 link-local address chosen when no DHCP server answered.
    SelfAssigned,
    /// No IPv4 address yet.
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NetworkSummary {
    pub addresses: Vec<String>,
    pub gateway: Option<String>,
    pub dns: Vec<String>,
    pub mode: NetworkMode,
}

impl NetworkSummary {
    /// True when the device had to choose its own address because no DHCP
    /// server answered. The setup uses this to explain the 169.254 address
    /// instead of showing it as an error.
    pub(crate) fn self_assigned(&self) -> bool {
        self.mode == NetworkMode::SelfAssigned
    }
}

fn ips_file() -> PathBuf {
    std::env::var("RUMAHL_DEVICE_IPS_FILE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/run/rumahl/ips"))
}

pub(crate) fn summary() -> NetworkSummary {
    summary_from(
        &ips_file(),
        Path::new("/proc/net/route"),
        Path::new("/etc/resolv.conf"),
    )
}

fn summary_from(ips: &Path, routes: &Path, resolv: &Path) -> NetworkSummary {
    let mut addresses = read_addresses(ips);
    let gateway = read_gateway(routes);
    let dns = read_dns(resolv);
    addresses.sort();
    addresses.dedup();
    let self_assigned = addresses.iter().any(|address| {
        address
            .split('/')
            .next()
            .and_then(|value| value.parse::<Ipv4Addr>().ok())
            .is_some_and(|ip| ip.is_link_local())
    });
    // Link-local addresses stay in the list: they are the address the user has
    // to open in the browser.
    let mode = if addresses.is_empty() {
        NetworkMode::None
    } else if self_assigned {
        NetworkMode::SelfAssigned
    } else {
        NetworkMode::Automatic
    };
    NetworkSummary {
        addresses,
        gateway,
        dns,
        mode,
    }
}

fn read_addresses(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .map(|value| {
            value
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .filter(|line| !line.starts_with("127."))
                .filter(|line| *line != "::1")
                .filter(|line| {
                    !line.parse::<IpAddr>().is_ok_and(|ip| match ip {
                        IpAddr::V4(ip) => ip.is_loopback() || ip.is_unspecified(),
                        IpAddr::V6(ip) => {
                            ip.is_loopback()
                                || ip
                                    .segments()
                                    .first()
                                    .is_some_and(|segment| segment & 0xffc0 == 0xfe80)
                        }
                    })
                })
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn read_gateway(path: &Path) -> Option<String> {
    let table = std::fs::read_to_string(path).ok()?;
    table.lines().skip(1).find_map(|line| {
        let mut fields = line.split_whitespace();
        let _interface = fields.next()?;
        let destination = fields.next()?;
        let gateway = fields.next()?;
        if destination != "00000000" || gateway == "00000000" {
            return None;
        }
        let raw = u32::from_str_radix(gateway, 16).ok()?;
        Some(Ipv4Addr::from(raw.to_le_bytes()).to_string())
    })
}

fn read_dns(path: &Path) -> Vec<String> {
    let mut servers = Vec::new();
    if let Ok(contents) = std::fs::read_to_string(path) {
        for line in contents.lines() {
            let mut fields = line.split_whitespace();
            if fields.next() != Some("nameserver") {
                continue;
            }
            if let Some(server) = fields.next()
                && server.parse::<IpAddr>().is_ok()
                && !servers.iter().any(|item| item == server)
            {
                servers.push(server.to_owned());
            }
        }
    }
    servers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_assigned_link_local_address_is_recognised() {
        let dir = std::env::temp_dir().join(format!(
            "rumahl-network-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let ips = dir.join("ips");
        std::fs::write(&ips, "192.168.1.20\nfe80::1\n").unwrap();
        let summary = summary_from(&ips, &dir.join("route"), &dir.join("resolv"));
        assert_eq!(summary.mode, NetworkMode::Automatic);
        assert_eq!(summary.addresses, vec!["192.168.1.20"]);

        std::fs::write(&ips, "169.254.7.1\n").unwrap();
        let summary = summary_from(&ips, &dir.join("route"), &dir.join("resolv"));
        assert_eq!(summary.mode, NetworkMode::SelfAssigned);
        assert!(summary.self_assigned());

        std::fs::write(&ips, "").unwrap();
        let summary = summary_from(&ips, &dir.join("route"), &dir.join("resolv"));
        assert_eq!(summary.mode, NetworkMode::None);
        assert!(summary.addresses.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn default_route_and_resolvers_are_read() {
        let dir = std::env::temp_dir().join(format!(
            "rumahl-network-route-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let routes = dir.join("route");
        std::fs::write(
            &routes,
            "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT\n\
             eth0\t00000000\t0102A8C0\t0003\t0\t0\t0\t00000000\t0\t0\t0\n",
        )
        .unwrap();
        assert_eq!(read_gateway(&routes), Some("192.168.2.1".to_owned()));

        let resolv = dir.join("resolv");
        std::fs::write(
            &resolv,
            "# comment\nnameserver 1.1.1.1\nnameserver 9.9.9.9\nnameserver 1.1.1.1\n",
        )
        .unwrap();
        assert_eq!(read_dns(&resolv), vec!["1.1.1.1", "9.9.9.9"]);
        let _ = std::fs::remove_dir_all(dir);
    }
}

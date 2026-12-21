//! Who may reach `leeway serve`: the addresses it may listen on, the names it answers to and its lasting key.
//!
//! The server speaks plain HTTP, so it listens only where the network itself keeps the traffic private: this
//! computer, a tailnet, or Cloudflare Mesh. An address counts as a network's by the interface that carries it, never by
//! its range alone, since Mesh hands out addresses inside Tailscale's range and a LAN may use the same ranges:
//!
//! * Tailscale: an interface named `tailscale…` (Linux) or `Tailscale` (Windows), or a `utun` holding a tailnet IPv6
//!   address (`fd7a:115c:a1e0::/48`, macOS). Only tailnet addresses on it count (`100.64.0.0/10` and that IPv6 range).
//! * Mesh: the Cloudflare One Client's interface, `CloudflareWARP`, or a `utun` holding a Cloudflare IPv6 address
//!   (`2606:4700::/32`). Only private IPv4 addresses on it count (RFC 1918 and `100.64.0.0/10`), and not `172.16.0.2`,
//!   which every client shares when its organization gives devices no address of their own.
//!
//! Where the interfaces can't be listed (Windows), a tailnet address counts as Tailscale's by its range.
//!
//! A proxy in front of the server, such as `tailscale serve` or a Cloudflare tunnel, reaches it on this computer and
//! passes the name the browser asked for, which the server must be told to accept ([`Hosts`]).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};

/// A network the server may listen on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Network {
    /// This computer only.
    Loopback,
    Tailscale,
    /// Cloudflare Mesh: the Cloudflare One Client's device addresses.
    Mesh,
}

/// Every interface's addresses, by interface name.
pub type Interfaces = Vec<(String, IpAddr)>;

/// This computer's interfaces and their addresses; empty where they can't be listed.
#[cfg(unix)]
pub fn interfaces() -> Interfaces {
    let mut out = Vec::new();
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills `head` with a list that freeifaddrs releases; every pointer is checked before use and
    // nothing is read after the list is freed.
    unsafe {
        if libc::getifaddrs(&mut head) != 0 {
            return out;
        }
        let mut cur = head;
        while !cur.is_null() {
            let ifa = &*cur;
            cur = ifa.ifa_next;
            if ifa.ifa_addr.is_null() || ifa.ifa_name.is_null() {
                continue;
            }
            let name = std::ffi::CStr::from_ptr(ifa.ifa_name).to_string_lossy().into_owned();
            let ip = match i32::from((*ifa.ifa_addr).sa_family) {
                libc::AF_INET => {
                    let a = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                    IpAddr::V4(Ipv4Addr::from(u32::from_be(a.sin_addr.s_addr)))
                }
                libc::AF_INET6 => {
                    let a = &*(ifa.ifa_addr as *const libc::sockaddr_in6);
                    IpAddr::V6(Ipv6Addr::from(a.sin6_addr.s6_addr))
                }
                _ => continue,
            };
            out.push((name, ip));
        }
        libc::freeifaddrs(head);
    }
    out
}

#[cfg(not(unix))]
pub fn interfaces() -> Interfaces {
    Vec::new()
}

fn in_cgnat(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && (64..128).contains(&b)
}

fn tailnet_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0
}

fn cloudflare_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    s[0] == 0x2606 && s[1] == 0x4700
}

/// A tailnet address, by its range.
fn is_tailnet(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => in_cgnat(v4),
        IpAddr::V6(v6) => tailnet_v6(v6),
    }
}

/// The network of interface `name`, from its addresses in `all`.
fn interface_network(name: &str, all: &Interfaces) -> Option<Network> {
    let holds = |f: fn(Ipv6Addr) -> bool| all.iter().any(|(n, ip)| n == name && matches!(ip, IpAddr::V6(v6) if f(*v6)));
    if name.starts_with("tailscale") || name.starts_with("Tailscale") {
        Some(Network::Tailscale)
    } else if name == "CloudflareWARP" {
        Some(Network::Mesh)
    } else if name.starts_with("utun") && holds(tailnet_v6) {
        Some(Network::Tailscale)
    } else if name.starts_with("utun") && holds(cloudflare_v6) {
        Some(Network::Mesh)
    } else {
        None
    }
}

/// The network `ip` is on, when it is one the server may listen on.
pub fn network_of(ip: IpAddr, all: &Interfaces) -> Option<Network> {
    if ip.is_loopback() {
        return Some(Network::Loopback);
    }
    if all.is_empty() {
        return is_tailnet(ip).then_some(Network::Tailscale);
    }
    all.iter().filter(|(_, a)| *a == ip).find_map(|(name, _)| match interface_network(name, all)? {
        Network::Tailscale if is_tailnet(ip) => Some(Network::Tailscale),
        Network::Mesh => match ip {
            IpAddr::V4(v4) if v4 != Ipv4Addr::new(172, 16, 0, 2) && (v4.is_private() || in_cgnat(v4)) => {
                Some(Network::Mesh)
            }
            _ => None,
        },
        _ => None,
    })
}

/// The addresses `--listen` names: `localhost`, `tailscale` or `mesh` (this computer's addresses there), or an
/// address on one of those networks.
pub fn listen_addresses(spec: &str, all: &Interfaces) -> Result<Vec<IpAddr>, String> {
    let on = |net: Network| -> Vec<IpAddr> {
        let mut ips: Vec<IpAddr> =
            all.iter().map(|(_, ip)| *ip).filter(|ip| network_of(*ip, all) == Some(net)).collect();
        // IPv4 first: it is the address people type.
        ips.sort_by_key(|ip| (ip.is_ipv6(), *ip));
        ips.dedup();
        ips
    };
    let found = match spec.to_ascii_lowercase().as_str() {
        "localhost" => vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
        "tailscale" => on(Network::Tailscale),
        "mesh" => on(Network::Mesh),
        _ => {
            let ip: IpAddr = spec
                .trim_matches(['[', ']'])
                .parse()
                .map_err(|_| format!("--listen {spec}: give localhost, tailscale, mesh or an IP address"))?;
            if network_of(ip, all).is_none() {
                return Err(format!(
                    "--listen {spec}: not this computer's own address on Tailscale or Cloudflare Mesh; leeway serve \
                     listens only where the network keeps its traffic private"
                ));
            }
            vec![ip]
        }
    };
    if found.is_empty() {
        let net = if spec.eq_ignore_ascii_case("mesh") { "Cloudflare Mesh" } else { "Tailscale" };
        return Err(format!("--listen {spec}: this computer has no {net} address; is it connected?"));
    }
    // The first IPv4 address alone, when there is one: one address to print, and one to bookmark.
    Ok(match found.iter().find(|ip| ip.is_ipv4()) {
        Some(v4) => vec![*v4],
        None => found,
    })
}

/// A name the server answers to besides its addresses (`--allow-host`): a DNS name, with a port when the browser
/// names one.
pub fn check_host_name(name: &str) -> Result<String, String> {
    let lower = name.trim().to_ascii_lowercase();
    let (host, port) = match lower.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (lower.as_str(), None),
    };
    let ok_host = !host.is_empty()
        && host.len() <= 253
        && host
            .split('.')
            .all(|l| !l.is_empty() && l.len() <= 63 && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
    let ok_port = port.is_none_or(|p| p.parse::<u16>().is_ok_and(|n| n > 0));
    if ok_host && ok_port {
        Ok(lower)
    } else {
        Err(format!("--allow-host {name}: give a name such as mybox.tail1234.ts.net"))
    }
}

/// The `Host` values the server accepts, and the page origins that may call it.
#[derive(Clone, Debug, Default)]
pub struct Hosts(Vec<String>);

impl Hosts {
    /// The bound addresses (and `localhost` for this computer's own), and each allowed name both as given and with
    /// the server's port.
    pub fn new(bound: &[SocketAddr], names: &[String]) -> Hosts {
        let mut v = Vec::new();
        for a in bound {
            v.push(a.to_string());
            if a.ip().is_loopback() {
                v.push(format!("localhost:{}", a.port()));
            }
        }
        for n in names {
            v.push(n.clone());
            if !n.contains(':') {
                for a in bound {
                    v.push(format!("{n}:{}", a.port()));
                }
            }
        }
        v.sort();
        v.dedup();
        Hosts(v)
    }

    pub fn host(&self, host: &str) -> bool {
        let h = host.to_ascii_lowercase();
        self.0.contains(&h)
    }

    pub fn origin(&self, origin: &str) -> bool {
        let o = origin.to_ascii_lowercase();
        let rest = o.strip_prefix("https://").or_else(|| o.strip_prefix("http://"));
        rest.is_some_and(|h| self.0.iter().any(|a| a == h))
    }
}

/// The file that keeps `leeway serve`'s key between runs.
pub fn key_path(home: &Path) -> PathBuf {
    home.join("web-key")
}

/// The key every request must carry: the one kept in `home`, or a new one when there is none or `renew` asks for it.
/// Kept readable by its owner only, so a bookmarked address keeps working after a restart.
pub fn lasting_key(home: &Path, renew: bool) -> Result<String, String> {
    let path = key_path(home);
    if !renew {
        if let Ok(k) = std::fs::read_to_string(&path) {
            let k = k.trim();
            if k.len() == 64 && k.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Ok(k.to_string());
            }
        }
    }
    let key = super::new_token();
    leeway_secrets::write_private(&path, &key)?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn linux() -> Interfaces {
        vec![
            ("lo".into(), ip("127.0.0.1")),
            ("eth0".into(), ip("192.168.1.20")),
            ("eth0".into(), ip("100.70.0.5")),
            ("tailscale0".into(), ip("100.97.175.76")),
            ("tailscale0".into(), ip("fd7a:115c:a1e0::1")),
            ("CloudflareWARP".into(), ip("100.96.0.9")),
            ("CloudflareWARP".into(), ip("172.16.0.2")),
        ]
    }

    fn mac() -> Interfaces {
        vec![
            ("en0".into(), ip("10.0.0.4")),
            ("utun3".into(), ip("100.64.0.9")),
            ("utun3".into(), ip("fd7a:115c:a1e0::9")),
            ("utun5".into(), ip("10.40.0.2")),
            ("utun5".into(), ip("2606:4700:110::2")),
        ]
    }

    #[test]
    fn networks_go_by_the_interface() {
        let l = linux();
        assert_eq!(network_of(ip("127.0.0.1"), &l), Some(Network::Loopback));
        assert_eq!(network_of(ip("::1"), &l), Some(Network::Loopback));
        assert_eq!(network_of(ip("100.97.175.76"), &l), Some(Network::Tailscale));
        assert_eq!(network_of(ip("fd7a:115c:a1e0::1"), &l), Some(Network::Tailscale));
        assert_eq!(network_of(ip("100.96.0.9"), &l), Some(Network::Mesh));
        // A tailnet-looking address on the LAN, the shared WARP address, the LAN and the whole world are refused.
        assert_eq!(network_of(ip("100.70.0.5"), &l), None);
        assert_eq!(network_of(ip("172.16.0.2"), &l), None);
        assert_eq!(network_of(ip("192.168.1.20"), &l), None);
        assert_eq!(network_of(ip("0.0.0.0"), &l), None);
        assert_eq!(network_of(ip("8.8.8.8"), &l), None);
        let m = mac();
        assert_eq!(network_of(ip("100.64.0.9"), &m), Some(Network::Tailscale));
        assert_eq!(network_of(ip("10.40.0.2"), &m), Some(Network::Mesh));
        assert_eq!(network_of(ip("10.0.0.4"), &m), None);
        // Without a list of interfaces, only a tailnet range counts.
        assert_eq!(network_of(ip("100.97.0.1"), &vec![]), Some(Network::Tailscale));
        assert_eq!(network_of(ip("10.40.0.2"), &vec![]), None);
    }

    #[test]
    fn listen_names_an_address() {
        let l = linux();
        assert_eq!(listen_addresses("tailscale", &l).unwrap(), vec![ip("100.97.175.76")]);
        assert_eq!(listen_addresses("Mesh", &l).unwrap(), vec![ip("100.96.0.9")]);
        assert_eq!(listen_addresses("localhost", &l).unwrap(), vec![ip("127.0.0.1")]);
        assert_eq!(listen_addresses("[fd7a:115c:a1e0::1]", &l).unwrap(), vec![ip("fd7a:115c:a1e0::1")]);
        assert!(listen_addresses("0.0.0.0", &l).unwrap_err().contains("private"));
        assert!(listen_addresses("192.168.1.20", &l).is_err());
        assert!(listen_addresses("mybox", &l).is_err());
        assert!(listen_addresses("mesh", &vec![]).unwrap_err().contains("no Cloudflare Mesh address"));
    }

    #[test]
    fn host_names_are_checked() {
        assert_eq!(check_host_name("MyBox.tail1234.ts.net").unwrap(), "mybox.tail1234.ts.net");
        assert_eq!(check_host_name("leeway.example.com:8443").unwrap(), "leeway.example.com:8443");
        assert!(check_host_name("").is_err());
        assert!(check_host_name("a b").is_err());
        assert!(check_host_name("a..b").is_err());
        assert!(check_host_name("a.b:0").is_err());
        assert!(check_host_name("http://a.b").is_err());
    }

    #[test]
    fn hosts_and_origins() {
        let bound = [SocketAddr::new(ip("127.0.0.1"), 4870), SocketAddr::new(ip("100.97.175.76"), 4870)];
        let h = Hosts::new(&bound, &["mybox.tail1234.ts.net".into()]);
        for ok in [
            "127.0.0.1:4870",
            "localhost:4870",
            "100.97.175.76:4870",
            "MyBox.tail1234.ts.net",
            "mybox.tail1234.ts.net:4870",
        ] {
            assert!(h.host(ok), "{ok}");
        }
        for bad in ["evil.example", "127.0.0.1:80", "100.97.175.76", "localhost"] {
            assert!(!h.host(bad), "{bad}");
        }
        assert!(h.origin("https://mybox.tail1234.ts.net"));
        assert!(h.origin("http://100.97.175.76:4870"));
        assert!(!h.origin("https://evil.example"));
        assert!(!h.origin("null"));
        let v6 = Hosts::new(&[SocketAddr::new(ip("fd7a:115c:a1e0::1"), 4870)], &[]);
        assert!(v6.host("[fd7a:115c:a1e0::1]:4870"));
    }

    #[test]
    fn the_key_lasts_until_renewed() {
        let home = tempfile::tempdir().unwrap();
        let a = lasting_key(home.path(), false).unwrap();
        assert_eq!(a.len(), 64);
        assert_eq!(lasting_key(home.path(), false).unwrap(), a);
        let b = lasting_key(home.path(), true).unwrap();
        assert_ne!(a, b);
        assert_eq!(lasting_key(home.path(), false).unwrap(), b);
        std::fs::write(key_path(home.path()), "short").unwrap();
        assert_ne!(lasting_key(home.path(), false).unwrap(), b);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(key_path(home.path())).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
}

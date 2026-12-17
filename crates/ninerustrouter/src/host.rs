//! Resolve a local interface once, before starting the server or stopping a port holder.

use std::net::{IpAddr, TcpListener};

use anyhow::{Context, Result, ensure};
use router_server::state::{parse_ip, resolve_host};

fn interfaces() -> Result<Vec<(String, IpAddr)>> {
    let mut entries = Vec::new();
    for interface in if_addrs::get_if_addrs()
        .context("cannot list network interfaces, use an IP address instead")?
    {
        let ip = interface.ip();
        // A link-local IPv6 URL would need a zone identifier, which browser and
        // HTTP client URL parsers do not consistently accept.
        if ip.is_unspecified()
            || ip.is_multicast()
            || matches!(ip, IpAddr::V6(v6) if v6.is_unicast_link_local())
        {
            continue;
        }
        entries.push((interface.name, ip));
    }
    entries.sort_by(|(a, ip), (b, other)| a.cmp(b).then_with(|| rank(*ip).cmp(&rank(*other))));
    entries.dedup();
    Ok(entries)
}

// Keep the choice stable across OS enumeration order. Prefer an ordinary IPv4
// address, then IPv6, then an automatically assigned IPv4 link-local address.
fn rank(ip: IpAddr) -> (u8, IpAddr) {
    let priority = match ip {
        IpAddr::V4(v4) if v4.is_link_local() => 2,
        IpAddr::V6(_) => 1,
        _ => 0,
    };
    (priority, ip)
}

pub fn list() -> Result<()> {
    for (name, ip) in interfaces()? {
        println!("{name}\t{ip}");
    }
    Ok(())
}

fn lookup(name: &str, entries: &[(String, IpAddr)]) -> Result<IpAddr> {
    entries.iter()
        .find(|(candidate, _)| candidate == name || (cfg!(windows) && candidate.eq_ignore_ascii_case(name)))
        .map(|(_, ip)| *ip)
        .with_context(|| format!("no usable address for interface {name:?}. Run 'ninerustrouter interfaces' or use a local IP address"))
}

pub fn resolve(host: Option<&str>) -> Result<IpAddr> {
    let Some(host) = host else {
        return Ok(resolve_host());
    };
    ensure!(
        !host.trim().is_empty(),
        "--host needs an interface name or IP address"
    );
    if let Some(ip) = parse_ip(host) {
        return Ok(ip);
    }
    lookup(host, &interfaces()?)
}

/// Validate an address on a temporary port before replacing a running instance.
pub fn checked(host: Option<&str>) -> Result<IpAddr> {
    let ip = resolve(host)?;
    TcpListener::bind((ip, 0)).with_context(|| format!("cannot bind to local address {ip}"))?;
    Ok(ip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_literals_without_an_interface_lookup() {
        for host in ["127.0.0.1", "0.0.0.0", "::1", "::", "[::1]", "2001:db8::1"] {
            assert_eq!(
                resolve(Some(host)).unwrap().to_string(),
                host.trim_matches(['[', ']'])
            );
        }
        assert!(resolve(Some(" ")).is_err());
    }

    #[test]
    fn match_only_the_requested_adapter() {
        let ip = "192.0.2.3".parse().unwrap();
        let entries = [
            ("Wi-Fi 2".into(), ip),
            ("tun0".into(), "::1".parse().unwrap()),
        ];
        assert_eq!(lookup("Wi-Fi 2", &entries).unwrap(), ip);
        assert_eq!(lookup("wi-fi 2", &entries).is_ok(), cfg!(windows));
        assert_eq!(lookup("tun0", &entries).unwrap().to_string(), "::1");
        assert!(lookup("tun", &entries).is_err());
        assert!(lookup("wlan0", &[]).is_err());
    }

    #[test]
    fn selection_is_stable_on_dual_stack_and_multi_address_interfaces() {
        let mut addresses = ["169.254.0.3", "2001:db8::1", "192.0.2.10", "192.0.2.2"]
            .map(|v| v.parse::<IpAddr>().unwrap());
        addresses.sort_by_key(|ip| rank(*ip));
        assert_eq!(
            addresses.map(|ip| ip.to_string()),
            ["192.0.2.2", "192.0.2.10", "2001:db8::1", "169.254.0.3"]
        );
    }
}

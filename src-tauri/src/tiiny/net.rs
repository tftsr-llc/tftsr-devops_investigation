//! Which addresses may be treated as a Tiiny.
//!
//! A Tiiny is always a separate device on a local, VPN or directly attached
//! network. Loopback and this computer's own addresses are refused, so a local
//! OpenAI-compatible proxy cannot pose as one.

use std::net::Ipv4Addr;

/// An IPv4 address configured on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalIface {
    pub ip: Ipv4Addr,
    pub netmask: Ipv4Addr,
}

impl LocalIface {
    fn prefix(&self) -> u32 {
        u32::from(self.netmask).count_ones()
    }

    fn contains(&self, ip: Ipv4Addr) -> bool {
        let mask = u32::from(self.netmask);
        u32::from(self.ip) & mask == u32::from(ip) & mask
    }
}

/// Fails rather than returning nothing: without this list, this computer's own
/// addresses could not be refused.
pub fn local_interfaces() -> Result<Vec<LocalIface>, String> {
    let all = if_addrs::get_if_addrs()
        .map_err(|e| format!("Cannot read this computer's network interfaces: {e}"))?;
    let found: Vec<LocalIface> = all
        .into_iter()
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(v4) => Some(LocalIface {
                ip: v4.ip,
                netmask: v4.netmask,
            }),
            _ => None,
        })
        .collect();
    if found.is_empty() {
        return Err("No network interfaces found".to_string());
    }
    Ok(found)
}

/// Accepts `10.0.0.2`, `http://10.0.0.2` or `http://10.0.0.2/v1`.
/// Host names are refused: what they resolve to can change after the check.
pub fn parse_address(input: &str) -> Result<Ipv4Addr, String> {
    const HELP: &str = "Enter the Tiiny's IP address, for example 192.168.1.20";
    let input = input.trim();
    if let Ok(ip) = input.parse::<Ipv4Addr>() {
        return Ok(ip);
    }
    let url = url::Url::parse(input).map_err(|_| HELP.to_string())?;
    let plain = url.scheme() == "http"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && matches!(url.path().trim_end_matches('/'), "" | "/v1");
    // Only a bare IPv4 host passes: names, credentials, ports and other paths
    // are refused.
    match url.host() {
        Some(url::Host::Ipv4(ip)) if plain => Ok(ip),
        _ => Err(HELP.to_string()),
    }
}

/// `100.64.0.0/10`, used by Tailscale and some other overlay VPNs. A VPN that
/// numbers from another public range is accepted only as an attached subnet.
pub fn is_shared_vpn_range(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && (64..128).contains(&b)
}

pub fn check_address(ip: Ipv4Addr, ifaces: &[LocalIface]) -> Result<(), String> {
    if ip.is_loopback() || ifaces.iter().any(|i| i.ip == ip) {
        return Err(format!(
            "{ip} is this computer. A Tiiny is a separate device."
        ));
    }
    if ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() {
        return Err(format!("{ip} is not a device address"));
    }
    let on_attached_subnet = ifaces
        .iter()
        .any(|i| (8..32).contains(&i.prefix()) && i.contains(ip));
    let on_vpn = is_shared_vpn_range(ip) && ifaces.iter().any(|i| is_shared_vpn_range(i.ip));
    if ip.is_private() || ip.is_link_local() || on_vpn || on_attached_subnet {
        Ok(())
    } else {
        Err(format!(
            "{ip} is not on a local or VPN network of this computer"
        ))
    }
}

/// The other end of each point-to-point `/30` link, which is how a Tiiny
/// appears over USB.
pub fn usb_peers(ifaces: &[LocalIface]) -> Vec<Ipv4Addr> {
    ifaces
        .iter()
        .filter(|i| i.prefix() == 30 && !i.ip.is_loopback())
        .filter_map(|i| {
            let network = u32::from(i.ip) & u32::from(i.netmask);
            [network + 1, network + 2]
                .into_iter()
                .map(Ipv4Addr::from)
                .find(|peer| *peer != i.ip)
        })
        .collect()
}

pub fn broadcast_addresses(ifaces: &[LocalIface]) -> Vec<Ipv4Addr> {
    ifaces
        .iter()
        .filter(|i| (8..31).contains(&i.prefix()) && !i.ip.is_loopback())
        .map(|i| Ipv4Addr::from(u32::from(i.ip) | !u32::from(i.netmask)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iface(ip: &str, prefix: u32) -> LocalIface {
        LocalIface {
            ip: ip.parse().unwrap(),
            netmask: Ipv4Addr::from(u32::MAX << (32 - prefix)),
        }
    }

    fn ip(s: &str) -> Ipv4Addr {
        s.parse().unwrap()
    }

    #[test]
    fn parses_bare_address_and_plain_http_urls() {
        for input in [
            "10.0.0.2",
            " 10.0.0.2 ",
            "http://10.0.0.2",
            "http://10.0.0.2/v1/",
        ] {
            assert_eq!(parse_address(input), Ok(ip("10.0.0.2")), "{input}");
        }
    }

    #[test]
    fn refuses_names_credentials_ports_and_odd_paths() {
        for input in [
            "",
            "api.openai.com",
            "http://openai.api.tiiny/v1",
            "https://10.0.0.2",
            "http://user:pw@10.0.0.2",
            "http://10.0.0.2@evil.example",
            "http://10.0.0.2:4000",
            "http://10.0.0.2/v1/chat",
            "http://10.0.0.2?x=1",
        ] {
            assert!(parse_address(input).is_err(), "{input}");
        }
    }

    #[test]
    fn refuses_loopback_and_own_addresses() {
        let ifaces = [iface("192.168.1.10", 24)];
        for bad in ["127.0.0.1", "127.1.2.3", "192.168.1.10", "0.0.0.0"] {
            assert!(check_address(ip(bad), &ifaces).is_err(), "{bad}");
        }
    }

    #[test]
    fn allows_private_link_local_and_vpn_ranges() {
        for good in ["10.1.2.3", "172.20.0.1", "192.168.4.4", "169.254.3.3"] {
            assert_eq!(check_address(ip(good), &[]), Ok(()), "{good}");
        }
        assert!(check_address(ip("100.200.0.1"), &[]).is_err());
    }

    #[test]
    fn allows_the_vpn_range_only_with_a_vpn_interface() {
        // The same range is carrier NAT space on an ordinary connection.
        let vpn = [iface("100.90.1.1", 32)];
        assert_eq!(check_address(ip("100.101.102.103"), &vpn), Ok(()));
        assert!(check_address(ip("100.101.102.103"), &[]).is_err());
    }

    #[test]
    fn allows_a_non_private_range_only_when_directly_attached() {
        // A LAN numbered 172.0.0.0/16 is outside RFC 1918.
        let lan = [iface("172.0.5.10", 16)];
        assert_eq!(check_address(ip("172.0.5.20"), &lan), Ok(()));
        assert!(check_address(ip("172.0.5.20"), &[]).is_err());
        assert!(check_address(ip("8.8.8.8"), &lan).is_err());
        // A default-route-sized or host mask must not open everything up.
        assert!(check_address(ip("8.8.8.8"), &[iface("8.8.4.4", 4)]).is_err());
    }

    #[test]
    fn finds_the_peer_of_a_usb_link() {
        let ifaces = [iface("172.20.0.2", 30), iface("192.168.1.10", 24)];
        assert_eq!(usb_peers(&ifaces), vec![ip("172.20.0.1")]);
    }

    #[test]
    fn computes_broadcast_addresses() {
        let ifaces = [iface("172.0.5.10", 16), iface("127.0.0.1", 8)];
        assert_eq!(broadcast_addresses(&ifaces), vec![ip("172.0.255.255")]);
    }
}

//! Finding Tiiny devices: the far end of a USB link, a UDP broadcast and mDNS.
//!
//! The protocols are not part of Tiiny's documented API. Anyone on the network
//! can answer them, so a reply only nominates an address; each one still has to
//! pass the address rule and the keyless checks, and nothing secret is sent.

use serde::Serialize;
use std::collections::HashSet;
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::time::Instant;

use super::net::{self, LocalIface};
use super::verify::{self, DeviceInfo, Endpoints};

const UDP_PORT: u16 = 39217;
const MDNS_SERVICE: &str = "_gadget._tcp.local.";
const LISTEN_FOR: Duration = Duration::from_millis(1500);
const MAX_CANDIDATES: usize = 32;
const MAX_PER_MDNS_RECORD: usize = 4;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DiscoveredDevice {
    pub address: String,
    pub device_id: String,
    pub device_name: String,
    pub serial_number: String,
    /// `usb` or `network`.
    pub link: String,
}

/// Send the discovery token and collect the addresses that reply.
async fn udp_replies(targets: &[SocketAddr], wait: Duration) -> Vec<Ipv4Addr> {
    let mut found = Vec::new();
    let Ok(socket) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await else {
        return found;
    };
    let _ = socket.set_broadcast(true);
    for target in targets {
        let _ = socket
            .send_to(verify::DISCOVERY_TOKEN.as_bytes(), target)
            .await;
    }
    // Only the sender's address is used; the reply body is fetched again over
    // HTTP from that address. The buffer still has to hold a whole reply: on
    // Windows a truncated datagram is an error.
    let mut buffer = vec![0u8; 64 * 1024];
    let deadline = Instant::now() + wait;
    while found.len() < MAX_CANDIDATES {
        match tokio::time::timeout_at(deadline, socket.recv_from(&mut buffer)).await {
            Ok(Ok((_, SocketAddr::V4(from)))) => {
                if !found.contains(from.ip()) {
                    found.push(*from.ip());
                }
            }
            // An unreachable target is reported here on some platforms.
            Ok(_) => {
                if Instant::now() >= deadline {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    found
}

async fn mdns_replies(wait: Duration) -> Vec<Ipv4Addr> {
    let Ok(daemon) = mdns_sd::ServiceDaemon::new() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    if let Ok(events) = daemon.browse(MDNS_SERVICE) {
        let deadline = Instant::now() + wait;
        while let Ok(Ok(event)) = tokio::time::timeout_at(deadline, events.recv_async()).await {
            if let mdns_sd::ServiceEvent::ServiceResolved(info) = event {
                found.extend(
                    info.get_addresses_v4()
                        .into_iter()
                        .copied()
                        .take(MAX_PER_MDNS_RECORD),
                );
                if found.len() >= MAX_CANDIDATES {
                    break;
                }
            }
        }
    }
    let _ = daemon.shutdown();
    found
}

/// One entry per address, USB first. A device ID is public, so several
/// addresses claiming one are all shown rather than letting one win.
fn merge(mut found: Vec<(Ipv4Addr, DeviceInfo)>, usb: &[Ipv4Addr]) -> Vec<DiscoveredDevice> {
    found.sort_by_key(|(ip, _)| (!usb.contains(ip), *ip));
    found
        .into_iter()
        .map(|(ip, info)| DiscoveredDevice {
            address: ip.to_string(),
            link: if usb.contains(&ip) { "usb" } else { "network" }.to_string(),
            device_id: info.device_id,
            device_name: info.device_name,
            serial_number: info.serial_number,
        })
        .collect()
}

async fn probe(http: &reqwest::Client, ip: Ipv4Addr) -> Option<(Ipv4Addr, DeviceInfo)> {
    let endpoints = Endpoints::for_device(ip);
    let info = verify::fetch_device_info(http, &endpoints.info_url, ip)
        .await
        .ok()?;
    verify::check_unauthenticated(http, &endpoints.api_base)
        .await
        .ok()?;
    Some((ip, info))
}

pub async fn discover(ifaces: &[LocalIface]) -> Result<Vec<DiscoveredDevice>, String> {
    let http = verify::http_client(Duration::from_secs(3))?;
    let usb = net::usb_peers(ifaces);
    let targets: Vec<SocketAddr> = usb
        .iter()
        .copied()
        .chain(net::broadcast_addresses(ifaces))
        .chain([Ipv4Addr::BROADCAST])
        .map(|ip| SocketAddr::from((ip, UDP_PORT)))
        .collect();
    let (udp, mdns) = tokio::join!(udp_replies(&targets, LISTEN_FOR), mdns_replies(LISTEN_FOR));

    let mut seen = HashSet::new();
    let candidates: Vec<Ipv4Addr> = usb
        .iter()
        .copied()
        .chain(udp)
        .chain(mdns)
        .filter(|ip| seen.insert(*ip) && net::check_address(*ip, ifaces).is_ok())
        .take(MAX_CANDIDATES)
        .collect();
    let found = futures::future::join_all(candidates.into_iter().map(|ip| probe(&http, ip)))
        .await
        .into_iter()
        .flatten()
        .collect();
    Ok(merge(found, &usb))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(id: &str) -> DeviceInfo {
        DeviceInfo {
            device_id: id.into(),
            device_name: "Test Tiiny".into(),
            serial_number: "TNYM000000000000001".into(),
        }
    }

    #[test]
    fn lists_every_address_claiming_a_device_with_usb_first() {
        // Device IDs are public, so an impostor can copy one. Hiding all but
        // one address would hide the genuine device or the impostor.
        let wifi = Ipv4Addr::new(192, 168, 1, 5);
        let other = Ipv4Addr::new(192, 168, 1, 66);
        let usb = Ipv4Addr::new(172, 20, 0, 1);

        let devices = merge(
            vec![(other, info("a")), (wifi, info("a")), (usb, info("a"))],
            &[usb],
        );

        let addresses: Vec<_> = devices.iter().map(|d| d.address.as_str()).collect();
        assert_eq!(addresses, ["172.20.0.1", "192.168.1.5", "192.168.1.66"]);
        assert_eq!(devices[0].link, "usb");
    }

    #[tokio::test]
    async fn sends_the_token_and_reports_who_replies() {
        let device = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let address = device.local_addr().unwrap();
        let responder = tokio::spawn(async move {
            let mut buffer = [0u8; 64];
            let (length, from) = device.recv_from(&mut buffer).await.unwrap();
            assert_eq!(&buffer[..length], verify::DISCOVERY_TOKEN.as_bytes());
            // Real replies are a few kilobytes, sent more than once here.
            device.send_to(&[b' '; 3000], from).await.unwrap();
            device.send_to(&[b' '; 3000], from).await.unwrap();
        });

        let replies = udp_replies(&[address], Duration::from_millis(500)).await;

        responder.await.unwrap();
        assert_eq!(replies, vec![Ipv4Addr::LOCALHOST]);
    }
}

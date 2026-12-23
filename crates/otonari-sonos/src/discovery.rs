//! Finds speakers with SSDP. One is enough: it knows the others.

use std::collections::BTreeSet;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use tokio::net::UdpSocket;
use tokio::time::{Instant, timeout_at};

const GROUP: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(239, 255, 255, 250)), 1900);
const SEARCH: &str = "M-SEARCH * HTTP/1.1\r\n\
    HOST: 239.255.255.250:1900\r\n\
    MAN: \"ssdp:discover\"\r\n\
    MX: 1\r\n\
    ST: urn:schemas-upnp-org:device:ZonePlayer:1\r\n\r\n";
/// UDP loses packets, so ask more than once.
const ATTEMPTS: usize = 3;

/// The addresses that answer within `wait`.
pub async fn discover(wait: Duration) -> io::Result<BTreeSet<IpAddr>> {
    search(GROUP, wait).await
}

async fn search(target: SocketAddr, wait: Duration) -> io::Result<BTreeSet<IpAddr>> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    for _ in 0..ATTEMPTS {
        socket.send_to(SEARCH.as_bytes(), target).await?;
    }
    let deadline = Instant::now() + wait;
    let mut found = BTreeSet::new();
    let mut buffer = [0; 2048];
    while let Ok(received) = timeout_at(deadline, socket.recv_from(&mut buffer)).await {
        let (length, sender) = received?;
        // The sender's address, not the LOCATION it claims.
        if is_speaker(&buffer[..length]) {
            found.insert(sender.ip());
        }
    }
    Ok(found)
}

fn is_speaker(answer: &[u8]) -> bool {
    let answer = String::from_utf8_lossy(answer);
    answer.starts_with("HTTP/1.1 200") && answer.contains("device:ZonePlayer:1")
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn answering(answer: &'static str) -> BTreeSet<IpAddr> {
        let speaker = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let target = speaker.local_addr().unwrap();
        tokio::spawn(async move {
            let mut buffer = [0; 2048];
            let (_, asker) = speaker.recv_from(&mut buffer).await.unwrap();
            speaker.send_to(answer.as_bytes(), asker).await.unwrap();
        });
        search(target, Duration::from_millis(200)).await.unwrap()
    }

    #[tokio::test]
    async fn only_speakers_count() {
        let speaker = "HTTP/1.1 200 OK\r\nST: urn:schemas-upnp-org:device:ZonePlayer:1\r\n\r\n";
        let found = answering(speaker).await;
        assert_eq!(found, BTreeSet::from([IpAddr::from([127, 0, 0, 1])]));
        let printer = "HTTP/1.1 200 OK\r\nST: urn:schemas-upnp-org:device:Printer:1\r\n\r\n";
        assert!(answering(printer).await.is_empty());
    }
}

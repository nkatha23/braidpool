//! UDP multicast broadcaster for stratum job fan-out.
//!
//! When a node serves many miners on a trusted LAN, writing an identical
//! `mining.notify` to each miner's TCP socket is O(miners) work per job. This sends that
//! payload once to a UDP multicast group, so a single packet can reach every subscribed
//! miner on the segment.
//!
//! This is the sender only: a node with no configured group has no broadcaster and
//! delivers jobs over unicast exactly as before. Multicast is inert until a group is set.
//!
//! # Security
//! Packets are unauthenticated and scoped to the local network (the TTL defaults to 1, so
//! they never leave the segment). This is intended for a trusted datacenter or test
//! segment. A forged packet can only make a miner waste work — shares are still validated
//! on the authenticated unicast TCP channel — so it cannot cause fund loss. An integrity
//! layer (for example an HMAC over the payload, or a commitment carried on the unicast
//! channel) can be added on top when the receiving side is built.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use tokio::net::UdpSocket;
use tracing::debug;

/// Default multicast TTL. `1` keeps packets on the local network segment.
pub const DEFAULT_MULTICAST_TTL: u32 = 1;

/// Sends serialized stratum job payloads to a UDP multicast group.
///
/// Reuses the shared `Arc<String>` payload produced by the notify fan-out, so a
/// broadcast is a single `send_to` with no per-miner copy or re-serialization.
#[derive(Debug)]
pub struct MulticastBroadcaster {
    socket: UdpSocket,
    group: SocketAddr,
}

impl MulticastBroadcaster {
    /// Creates a broadcaster bound to an ephemeral local port, targeting `group`.
    ///
    /// `ttl` bounds how far packets travel; `1` keeps them on the local segment.
    ///
    /// # Errors
    /// Returns an error if `group` is not an IPv4 multicast address, or if the socket
    /// cannot be bound or configured.
    pub async fn new(group: SocketAddr, ttl: u32) -> io::Result<Self> {
        match group.ip() {
            IpAddr::V4(ip) if ip.is_multicast() => {}
            other => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{other} is not an IPv4 multicast address"),
                ));
            }
        }
        // Bind to an ephemeral port on all interfaces; this socket only sends.
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
        socket.set_multicast_ttl_v4(ttl)?;
        debug!(%group, ttl, "Multicast broadcaster bound");
        Ok(Self { socket, group })
    }

    /// Broadcasts `payload` to the group as a single UDP packet.
    ///
    /// Takes the shared `Arc<String>` so the caller's serialized bytes are reused with
    /// no copy.
    ///
    /// # Errors
    /// Returns an error if the send fails (e.g. no route to the group).
    pub async fn broadcast(&self, payload: &Arc<String>) -> io::Result<()> {
        let sent = self.socket.send_to(payload.as_bytes(), self.group).await?;
        debug!(group = %self.group, bytes = sent, "Broadcast job via multicast");
        Ok(())
    }

    /// The multicast group this broadcaster targets.
    pub fn group(&self) -> SocketAddr {
        self.group
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    use tokio::net::UdpSocket;

    #[tokio::test]
    async fn rejects_non_multicast_group() {
        // 10.0.0.1 is a unicast address, so construction must fail.
        let group = SocketAddr::from(([10, 0, 0, 1], 5000));
        let err = MulticastBroadcaster::new(group, DEFAULT_MULTICAST_TTL)
            .await
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }

    #[tokio::test]
    async fn broadcast_succeeds_without_a_receiver() {
        // A UDP multicast send is fire-and-forget: it succeeds whether or not anyone has
        // joined the group, so this exercises the send path without needing a receiver.
        let group = SocketAddr::from(([239, 255, 42, 1], 5099));
        let broadcaster = MulticastBroadcaster::new(group, DEFAULT_MULTICAST_TTL)
            .await
            .unwrap();
        let payload = Arc::new(String::from(r#"{"method":"mining.notify"}"#));
        broadcaster.broadcast(&payload).await.unwrap();
    }

    // End-to-end send -> receive over the loopback interface. Ignored by default because
    // multicast loopback depends on the host having a multicast-capable loopback and the
    // send and receive interfaces matching, which is often unavailable in CI containers.
    // Run manually with: cargo test --lib multicast -- --ignored
    #[tokio::test]
    #[ignore]
    async fn broadcast_reaches_a_joined_receiver() {
        let port = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
            .await
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let group_ip = Ipv4Addr::new(239, 255, 42, 99);
        let group = SocketAddr::from((group_ip, port));

        // Receiver: allow address reuse so it can bind the group port, enable loopback
        // delivery, and join the group on the loopback interface.
        let recv = {
            let sock = socket2::Socket::new(
                socket2::Domain::IPV4,
                socket2::Type::DGRAM,
                Some(socket2::Protocol::UDP),
            )
            .unwrap();
            sock.set_reuse_address(true).unwrap();
            sock.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)).into())
                .unwrap();
            sock.set_multicast_loop_v4(true).unwrap();
            sock.join_multicast_v4(&group_ip, &Ipv4Addr::LOCALHOST)
                .unwrap();
            sock.set_nonblocking(true).unwrap();
            UdpSocket::from_std(sock.into()).unwrap()
        };

        let broadcaster = MulticastBroadcaster::new(group, DEFAULT_MULTICAST_TTL)
            .await
            .unwrap();
        broadcaster.socket.set_multicast_loop_v4(true).unwrap();

        let payload = Arc::new(String::from(r#"{"method":"mining.notify"}"#));
        broadcaster.broadcast(&payload).await.unwrap();

        let mut buf = [0u8; 1024];
        let n = tokio::time::timeout(std::time::Duration::from_secs(2), recv.recv(&mut buf))
            .await
            .expect("receiver should get the multicast packet within 2s")
            .unwrap();
        assert_eq!(&buf[..n], payload.as_bytes());
    }
}

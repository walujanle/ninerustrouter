//! Accept on the requested address and IPv4 loopback with one Axum server.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use axum::serve::Listener;
use tokio::net::{TcpListener, TcpStream};

use crate::state::local_destination;

pub(crate) struct GatewayListener {
    primary: TcpListener,
    loopback: Option<TcpListener>,
}

impl GatewayListener {
    pub(crate) async fn bind(addr: SocketAddr) -> io::Result<Self> {
        let primary = bind_tcp(addr).await?;
        // For port zero the OS chooses the port on the first bind. Reserve
        // both addresses before serving so a conflict cannot leave half a server.
        let bound = primary.local_addr()?;
        let covers_loopback = match bound.ip().to_canonical() {
            IpAddr::V4(ip) => ip.is_unspecified() || ip == Ipv4Addr::LOCALHOST,
            // An IPv6 wildcard may already own the IPv4 port, depending on the OS.
            IpAddr::V6(ip) => ip.is_unspecified() && !socket2::SockRef::from(&primary).only_v6()?,
        };
        let loopback = if covers_loopback {
            None
        } else {
            Some(bind_tcp(local_destination(bound)).await?)
        };
        Ok(Self { primary, loopback })
    }
}

async fn bind_tcp(addr: SocketAddr) -> io::Result<TcpListener> {
    TcpListener::bind(addr)
        .await
        .map_err(|e| io::Error::new(e.kind(), format!("cannot bind {addr}: {e}")))
}

impl Listener for GatewayListener {
    type Io = TcpStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (TcpStream, SocketAddr) {
        let Some(loopback) = &mut self.loopback else {
            return Listener::accept(&mut self.primary).await;
        };
        // Preserve Axum's accept error handling and the real peer address.
        tokio::select! {
            incoming = Listener::accept(&mut self.primary) => incoming,
            incoming = Listener::accept(loopback) => incoming,
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.primary.local_addr()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv6Addr;
    use tokio::time::{Duration, timeout};

    #[tokio::test]
    async fn loopback_and_ipv4_wildcard_do_not_double_bind() {
        for ip in [Ipv4Addr::LOCALHOST, Ipv4Addr::UNSPECIFIED] {
            let listener = GatewayListener::bind((ip, 0).into()).await.unwrap();
            assert!(listener.loopback.is_none());
        }
    }

    #[tokio::test]
    async fn both_addresses_accept_on_the_same_assigned_port() {
        let mut listener = GatewayListener::bind((Ipv6Addr::LOCALHOST, 0).into())
            .await
            .unwrap();
        let selected = listener.local_addr().unwrap();
        assert_ne!(selected.port(), 0);
        for addr in [local_destination(selected), selected] {
            let client = TcpStream::connect(addr).await.unwrap();
            let (stream, peer) = timeout(Duration::from_secs(3), listener.accept())
                .await
                .unwrap();
            assert_eq!(stream.local_addr().unwrap(), addr);
            assert_eq!(peer, client.local_addr().unwrap());
        }
    }

    #[tokio::test]
    async fn loopback_conflict_releases_the_selected_socket() {
        let busy = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let addr = busy.local_addr().unwrap();
        let selected = SocketAddr::from((Ipv6Addr::LOCALHOST, addr.port()));
        let error = GatewayListener::bind(selected)
            .await
            .err()
            .expect("loopback is in use");
        assert!(error.to_string().contains(&addr.to_string()));
        let _released = TcpListener::bind(selected).await.unwrap();
    }
}

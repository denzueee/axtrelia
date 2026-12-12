//! Plain TCP connections to addresses that users configure, for protocols that are not HTTP.

use std::net::SocketAddr;
use std::time::Duration;

use tokio::net::TcpStream;
use tokio::time::Instant;

use crate::address::Guard;
use crate::http::EgressError;

/// Opens a TCP connection to `host:port`, going only to addresses the guard permits.
///
/// A name is resolved here and every answer is checked, so a second DNS answer cannot slip
/// past. The whole attempt, resolution included, takes at most `patience`. The first address
/// that accepts wins.
pub async fn connect_tcp(
    guard: &Guard,
    host: &str,
    port: u16,
    patience: Duration,
) -> Result<TcpStream, EgressError> {
    // A zone id or a stray character would make the resolver look at something else than
    // what was checked.
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".:-_".contains(&b))
    {
        return Err(EgressError::BadUrl);
    }
    let until = Instant::now() + patience;
    let found = tokio::time::timeout_at(until, tokio::net::lookup_host((host, port)))
        .await
        .map_err(|_| EgressError::Timeout)?
        .map_err(|_| EgressError::Dns)?;
    let allowed: Vec<SocketAddr> = found.filter(|a| guard.permits(a.ip())).collect();
    if allowed.is_empty() {
        return Err(EgressError::Blocked);
    }
    let mut last = EgressError::Network;
    for address in allowed {
        match tokio::time::timeout_at(until, TcpStream::connect(address)).await {
            Ok(Ok(stream)) => {
                // Requests are small and answered one at a time: do not wait to batch them.
                // Only a latency matter, so a socket that refuses it is still used.
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Ok(Err(_)) => last = EgressError::Network,
            Err(_) => return Err(EgressError::Timeout),
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::address::Reach;

    const PATIENCE: Duration = Duration::from_secs(2);

    async fn listener() -> (tokio::net::TcpListener, u16) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        (listener, port)
    }

    fn loopback() -> std::net::IpAddr {
        "127.0.0.1".parse().unwrap()
    }

    #[tokio::test]
    async fn dials_an_address_the_operator_opened() {
        let (listener, port) = listener().await;
        let guard = Guard::new(Reach::PrivateOnly).allowing([loopback()]);
        let accepted = tokio::spawn(async move { listener.accept().await.is_ok() });
        assert!(
            connect_tcp(&guard, "127.0.0.1", port, PATIENCE)
                .await
                .is_ok()
        );
        assert!(accepted.await.unwrap());
    }

    #[tokio::test]
    async fn refuses_closed_addresses_without_dialling() {
        let (listener, port) = listener().await;
        let guard = Guard::new(Reach::Private);
        for host in ["127.0.0.1", "169.254.169.254", "::1", "localhost"] {
            let result = connect_tcp(&guard, host, port, PATIENCE).await;
            assert_eq!(result.err(), Some(EgressError::Blocked), "{host}");
        }
        // Nothing reached the listener.
        let nothing = tokio::time::timeout(Duration::from_millis(100), listener.accept()).await;
        assert!(nothing.is_err());
    }

    #[tokio::test]
    async fn private_only_reach_refuses_public_addresses() {
        let guard = Guard::new(Reach::PrivateOnly);
        let result = connect_tcp(&guard, "1.1.1.1", 502, PATIENCE).await;
        assert_eq!(result.err(), Some(EgressError::Blocked));
    }

    #[tokio::test]
    async fn refuses_names_that_are_not_plain_hosts() {
        let guard = Guard::new(Reach::Private).allowing([loopback()]);
        for host in [
            "",
            "a b",
            "a/b",
            "a@b",
            "[::1]",
            "fe80::1%eth0",
            "127.0.0.1\n",
        ] {
            let result = connect_tcp(&guard, host, 502, PATIENCE).await;
            assert_eq!(result.err(), Some(EgressError::BadUrl), "{host:?}");
        }
    }

    #[tokio::test]
    async fn reports_a_closed_port_as_a_network_failure() {
        let (listener, port) = listener().await;
        drop(listener);
        let guard = Guard::new(Reach::Private).allowing([loopback()]);
        // Windows takes about two seconds to give up on a closed port.
        let result = connect_tcp(&guard, "127.0.0.1", port, Duration::from_secs(10)).await;
        assert_eq!(result.err(), Some(EgressError::Network));
    }
}

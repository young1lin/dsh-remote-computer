//! The client address of a request (the final plan of 2026-12-03, section 7): the ticket,
//! the proof and the machine cookie are bound to it, so the Hub must see the real address.
//!
//! In production TLS ends at a proxy on the same host and every socket peer is the loopback.
//! So: when the socket peer is a loopback address, the client address is `X-Real-IP`, or when
//! that is missing the last hop of `X-Forwarded-For`; from any other peer it is the socket
//! address alone - a client that connects directly and sends a forged forwarding header is
//! ignored. The proxy overwrites both headers with the address it saw (design section 6), so
//! neither carries anything the client wrote.
//!
//! One function, [`client_ip`], serves every place the address matters: the login limiter,
//! the proof routes and `whoami`'s remembered proof, the enter route, the ticket redemption
//! and the relay's checks.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use axum::http::HeaderMap;

/// The address the request came from (see the module doc). `peer` is what the listener saw
/// (`None` only in a test that inserted none: the unspecified address, and no header counts).
pub fn client_ip(peer: Option<SocketAddr>, headers: &HeaderMap) -> IpAddr {
    match peer.map(|peer| peer.ip()) {
        Some(peer) if peer.is_loopback() => forwarded_ip(headers).unwrap_or(peer),
        Some(peer) => peer,
        None => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
    }
}

/// The convenience of a handler that extracted the connection info.
pub fn peer_ip(peer: SocketAddr, headers: &HeaderMap) -> IpAddr {
    client_ip(Some(peer), headers)
}

/// `X-Real-IP`, else the last hop of `X-Forwarded-For`; a value that is not one address is
/// skipped, and a header set with nothing usable is ignored.
fn forwarded_ip(headers: &HeaderMap) -> Option<IpAddr> {
    if let Some(ip) = headers.get("x-real-ip").and_then(|value| value.to_str().ok()).and_then(|text| text.trim().parse::<IpAddr>().ok()) {
        return Some(ip);
    }
    headers.get_all("x-forwarded-for").iter().filter_map(|value| value.to_str().ok()).flat_map(|text| text.split(',')).map(str::trim).filter(|hop| !hop.is_empty()).rev().find_map(|hop| hop.parse::<IpAddr>().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.append(*name, value.parse().unwrap());
        }
        headers
    }

    #[test]
    fn a_loopback_peer_takes_the_forwarding_headers_and_any_other_peer_its_own_address() {
        let loopback = Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 5000));
        let v6 = Some(SocketAddr::new(IpAddr::V6("::1".parse().unwrap()), 5000));
        let direct = Some("192.0.2.5:5000".parse().unwrap());
        let forged = headers(&[("x-real-ip", "203.0.113.9"), ("x-forwarded-for", "198.51.100.1")]);
        assert_eq!(client_ip(loopback, &forged), "203.0.113.9".parse::<IpAddr>().unwrap(), "behind the proxy: X-Real-IP");
        assert_eq!(client_ip(v6, &headers(&[("x-forwarded-for", "198.51.100.1, 203.0.113.9, ")])), "203.0.113.9".parse::<IpAddr>().unwrap(), "no X-Real-IP: the last hop of X-Forwarded-For");
        assert_eq!(client_ip(direct, &forged), "192.0.2.5".parse::<IpAddr>().unwrap(), "a direct client's forged headers are ignored");
        assert_eq!(client_ip(loopback, &HeaderMap::new()), IpAddr::V4(Ipv4Addr::LOCALHOST), "a loopback peer without headers is itself (development without the proxy)");
        assert_eq!(client_ip(loopback, &headers(&[("x-real-ip", "not an address"), ("x-forwarded-for", "junk, 203.0.113.9")])), "203.0.113.9".parse::<IpAddr>().unwrap(), "an unusable X-Real-IP falls back to the list");
        assert_eq!(client_ip(None, &forged), IpAddr::V4(Ipv4Addr::UNSPECIFIED), "no connection info: no header counts");
    }
}

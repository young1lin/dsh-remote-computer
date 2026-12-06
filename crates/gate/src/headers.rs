//! The rewrite rules between the browser side and DSH (protocol/page-tunnel-v0.md, "Streams").
//!
//! The three pitfalls found live on 2026-12-03 live here: (1) `host`, `origin` and `referer`
//! are rewritten to the loopback listener or DSH answers 403 on POST APIs; (2) a body this side
//! frames carries either `content-length` or `transfer-encoding`, never both, or the next hop
//! fails with HPE_INVALID_CONTENT_LENGTH; (3) framing headers are left to the HTTP implementation
//! whenever the body is not passed through byte for byte.

use crate::token::Listener;
use http::header::{HeaderMap, HeaderName, HeaderValue};

/// Headers that belong to one connection hop and are never forwarded.
const HOP_BY_HOP: [&str; 9] = ["connection", "keep-alive", "proxy-authenticate", "proxy-authorization", "te", "trailer", "transfer-encoding", "upgrade", "proxy-connection"];

/// Headers that name a body's framing; the HTTP implementation of this side writes its own.
const FRAMING: [&str; 2] = ["content-length", "transfer-encoding"];

/// How the body that follows a header block is framed on the wire this side writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    /// A fixed number of bytes: `content-length` is written and `transfer-encoding` is not.
    Known(u64),
    /// A stream of unknown length: neither header is set here, the writer chunks.
    Unknown,
    /// No body.
    None,
}

/// Whether `header` (a comma-separated token list) contains `token`, case-insensitively.
fn has_token(header: Option<&HeaderValue>, token: &str) -> bool {
    header
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.split(',').any(|item| item.trim().eq_ignore_ascii_case(token)))
}

/// Whether these headers ask for a WebSocket upgrade: an `upgrade` token `websocket` and a
/// `connection` token `upgrade` (RFC 6455 section 4.2.1, both case-insensitive).
pub fn is_websocket_upgrade(headers: &HeaderMap) -> bool {
    has_token(headers.get("upgrade"), "websocket") && has_token(headers.get("connection"), "upgrade")
}

fn retained(name: &str, drop: &[&str]) -> bool {
    let lower = name.to_ascii_lowercase();
    !HOP_BY_HOP.contains(&lower.as_str()) && !drop.contains(&lower.as_str())
}

fn copy_retaining(from: &HeaderMap, drop: &[&str]) -> HeaderMap {
    let mut out = HeaderMap::new();
    for (name, value) in from {
        if retained(name.as_str(), drop) {
            out.append(name.clone(), value.clone());
        }
    }
    out
}

/// The headers of a proxied request as DSH must see them: the browser's headers without its
/// `cookie`, `host`, `origin`, `referer` and the framing headers (the HTTP implementation
/// frames the body itself from the body it is given), then `host`, `origin` and `referer` set
/// to the loopback listener whatever host the browser used, and `cookie` set to the official
/// cookie. `expect` is dropped too: this side answers the browser itself.
pub fn upstream_request_headers(browser: &HeaderMap, listener: &Listener, cookie: &str) -> HeaderMap {
    let drop: [&str; 6] = ["cookie", "host", "origin", "referer", "expect", "sec-websocket-key"];
    let mut out = copy_retaining(browser, &drop);
    for name in FRAMING {
        out.remove(name);
    }
    out.insert(http::header::HOST, HeaderValue::from_str(&listener.authority()).expect("an authority is a header value"));
    out.insert(http::header::ORIGIN, HeaderValue::from_str(&listener.origin()).expect("an origin is a header value"));
    if let Some(referer) = rewritten_referer(browser, listener) {
        out.insert(http::header::REFERER, referer);
    }
    out.insert(http::header::COOKIE, HeaderValue::from_str(cookie).expect("a cookie pair is a header value"));
    out
}

/// The browser's `referer` with its origin replaced by the listener's; the path and query
/// stay. A referer that is not an absolute url becomes the listener's origin.
fn rewritten_referer(browser: &HeaderMap, listener: &Listener) -> Option<HeaderValue> {
    let referer = browser.get(http::header::REFERER)?.to_str().ok()?;
    let origin = listener.origin();
    let rest = referer
        .find("://")
        .and_then(|at| referer[at + 3..].find(['/', '?', '#']).map(|i| &referer[at + 3 + i..]))
        .unwrap_or("/");
    let value = format!("{origin}{rest}");
    HeaderValue::from_str(&value).ok()
}

/// The headers of an upstream response as the browser side may see them: no `set-cookie`, no
/// framing or hop-by-hop headers (the body is framed again by this side's writer).
pub fn downstream_response_headers(upstream: &HeaderMap) -> HeaderMap {
    let drop: [&str; 2] = ["set-cookie", "set-cookie2"];
    let mut out = copy_retaining(upstream, &drop);
    for name in FRAMING {
        out.remove(name);
    }
    out
}

/// The headers of a 101 response for the browser side: `upgrade: websocket`, `connection:
/// Upgrade`, and DSH's `sec-websocket-accept` and `sec-websocket-protocol` when it picked one.
/// The accept value is the one DSH computed for the key this side sent upstream.
pub fn upgrade_response_headers(upstream_101: &HeaderMap) -> HeaderMap {
    let mut out = HeaderMap::new();
    for name in ["sec-websocket-accept", "sec-websocket-protocol"] {
        if let Some(value) = upstream_101.get(name) {
            out.append(HeaderName::from_static(name), value.clone());
        }
    }
    out.insert(http::header::UPGRADE, HeaderValue::from_static("websocket"));
    out.insert(http::header::CONNECTION, HeaderValue::from_static("Upgrade"));
    out
}

/// Make the framing headers agree with the body that follows. `Known` writes `content-length`
/// and drops `transfer-encoding` (pitfall 2); `Unknown` and `None` drop both and leave the
/// framing to the HTTP implementation.
pub fn apply_framing(headers: &mut HeaderMap, framing: Framing) {
    for name in FRAMING {
        headers.remove(name);
    }
    if let Framing::Known(len) = framing {
        if let Ok(value) = HeaderValue::from_str(&len.to_string()) {
            headers.insert(http::header::CONTENT_LENGTH, value);
        }
    }
}

/// The framing an upstream response announced: `Known` when it carries `content-length`.
pub fn response_framing(upstream: &HeaderMap) -> Framing {
    upstream.get(http::header::CONTENT_LENGTH).and_then(|value| value.to_str().ok()).and_then(|value| value.trim().parse::<u64>().ok()).map_or(Framing::Unknown, Framing::Known)
}

/// The framing a request body announces: `Known` by `content-length`, `Unknown` when chunked,
/// `None` when neither (a bodyless request).
pub fn request_framing(headers: &HeaderMap) -> Framing {
    match response_framing(headers) {
        Framing::Known(len) => Framing::Known(len),
        Framing::Unknown if headers.contains_key(http::header::TRANSFER_ENCODING) => Framing::Unknown,
        _ => Framing::None,
    }
}

/// The headers of a header block as the `[[name, value], ...]` pairs of the tunnel's JSON
/// payloads. A value that is not visible ASCII keeps its bytes out: it cannot travel as JSON.
pub fn header_pairs(headers: &HeaderMap) -> Vec<(String, String)> {
    headers.iter().filter_map(|(name, value)| value.to_str().ok().map(|value| (name.as_str().to_owned(), value.to_owned()))).collect()
}

/// A header block from the pairs of a JSON payload. Invalid names or values are skipped.
pub fn header_map(pairs: &[(String, String)]) -> HeaderMap {
    let mut out = HeaderMap::new();
    for (name, value) in pairs {
        if let (Ok(name), Ok(value)) = (HeaderName::from_bytes(name.as_bytes()), HeaderValue::from_str(value)) {
            out.append(name, value);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.append(HeaderName::from_static(name), HeaderValue::from_str(value).unwrap());
        }
        map
    }

    fn listener() -> Listener {
        Listener::new("127.0.0.1", 3084)
    }

    #[test]
    fn host_origin_and_referer_become_the_loopback_listener_whatever_the_browser_sent() {
        let browser = headers(&[
            ("host", "office.localhost:50591"),
            ("origin", "https://office.example.com"),
            ("referer", "https://office.example.com/session/abc?tab=1"),
            ("cookie", "hub_session=browser-side"),
            ("content-type", "application/json"),
            ("content-length", "7"),
            ("connection", "keep-alive"),
            ("accept", "*/*"),
        ]);
        let out = upstream_request_headers(&browser, &listener(), "dsh-auth-x=official");
        assert_eq!(out.get("host").unwrap(), "127.0.0.1:3084");
        assert_eq!(out.get("origin").unwrap(), "http://127.0.0.1:3084");
        assert_eq!(out.get("referer").unwrap(), "http://127.0.0.1:3084/session/abc?tab=1");
        assert_eq!(out.get("cookie").unwrap(), "dsh-auth-x=official");
        assert_eq!(out.get("content-type").unwrap(), "application/json");
        assert_eq!(out.get("accept").unwrap(), "*/*");
        for dropped in ["content-length", "connection", "keep-alive", "transfer-encoding"] {
            assert!(!out.contains_key(dropped), "{dropped} must not travel");
        }
        // The browser's cookie header is replaced, never merged.
        assert_eq!(out.get_all("cookie").into_iter().count(), 1);
        assert!(!out.get("cookie").unwrap().to_str().unwrap().contains("browser-side"));
    }

    #[test]
    fn a_referer_without_a_path_and_a_missing_one() {
        let browser = headers(&[("referer", "https://office.example.com"), ("origin", "https://office.example.com")]);
        assert_eq!(upstream_request_headers(&browser, &listener(), "c=v").get("referer").unwrap(), "http://127.0.0.1:3084/");
        let bare = headers(&[("referer", "about:client")]);
        assert_eq!(upstream_request_headers(&bare, &listener(), "c=v").get("referer").unwrap(), "http://127.0.0.1:3084/");
        let none = headers(&[("origin", "https://x")]);
        assert!(upstream_request_headers(&none, &listener(), "c=v").get("referer").is_none());
    }

    #[test]
    fn responses_lose_set_cookie_and_the_framing_headers() {
        let upstream = headers(&[
            ("content-type", "text/html"),
            ("content-length", "12"),
            ("set-cookie", "dsh-auth-x=secret; HttpOnly"),
            ("transfer-encoding", "chunked"),
            ("connection", "keep-alive"),
            ("x-dsh-remote-computer", "1"),
        ]);
        let out = downstream_response_headers(&upstream);
        assert!(out.get("set-cookie").is_none());
        assert!(out.get("content-length").is_none());
        assert!(out.get("transfer-encoding").is_none());
        assert!(out.get("connection").is_none());
        assert_eq!(out.get("content-type").unwrap(), "text/html");
        assert_eq!(out.get("x-dsh-remote-computer").unwrap(), "1");
    }

    #[test]
    fn framing_is_exclusive() {
        let mut headers = headers(&[("transfer-encoding", "chunked"), ("content-length", "3")]);
        apply_framing(&mut headers, Framing::Known(3));
        assert_eq!(headers.get("content-length").unwrap(), "3");
        assert!(!headers.contains_key("transfer-encoding"));
        apply_framing(&mut headers, Framing::Unknown);
        assert!(!headers.contains_key("content-length"));
        assert!(!headers.contains_key("transfer-encoding"));
        apply_framing(&mut headers, Framing::None);
        assert!(!headers.contains_key("content-length"));
        assert!(!headers.contains_key("transfer-encoding"));
    }

    #[test]
    fn framing_is_read_from_the_headers() {
        assert_eq!(response_framing(&headers(&[("content-length", "12")])), Framing::Known(12));
        assert_eq!(response_framing(&headers(&[("transfer-encoding", "chunked")])), Framing::Unknown);
        assert_eq!(request_framing(&headers(&[])), Framing::None);
        assert_eq!(request_framing(&headers(&[("transfer-encoding", "chunked")])), Framing::Unknown);
        assert_eq!(request_framing(&headers(&[("content-length", "0")])), Framing::Known(0));
    }

    #[test]
    fn an_upgrade_is_a_header_pair_case_insensitive() {
        assert!(is_websocket_upgrade(&headers(&[("upgrade", "WebSocket"), ("connection", "keep-alive, Upgrade")])));
        assert!(!is_websocket_upgrade(&headers(&[("upgrade", "websocket")])));
        assert!(!is_websocket_upgrade(&headers(&[("connection", "upgrade")])));
        assert!(!is_websocket_upgrade(&headers(&[("upgrade", "h2c"), ("connection", "upgrade")])));
    }

    #[test]
    fn header_pairs_and_maps_convert() {
        let mut map = headers(&[("x-a", "1"), ("x-b", "2")]);
        map.append(HeaderName::from_static("x-b"), HeaderValue::from_static("3"));
        assert_eq!(header_pairs(&map), vec![("x-a".to_owned(), "1".to_owned()), ("x-b".to_owned(), "2".to_owned()), ("x-b".to_owned(), "3".to_owned())]);
        assert_eq!(header_map(&[("x-a".to_owned(), "1".to_owned()), ("bad name".to_owned(), "2".to_owned()), ("x-c".to_owned(), "\u{1}".to_owned())]), {
            let mut only = HeaderMap::new();
            only.insert(HeaderName::from_static("x-a"), HeaderValue::from_static("1"));
            only
        });
    }

    #[test]
    fn a_101_keeps_only_the_handshake_answer() {
        let upstream = headers(&[
            ("upgrade", "websocket"),
            ("connection", "upgrade"),
            ("sec-websocket-accept", "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="),
            ("sec-websocket-protocol", "dsh.v1"),
            ("set-cookie", "dsh-auth-x=secret"),
            ("date", "x"),
        ]);
        let out = upgrade_response_headers(&upstream);
        assert_eq!(out.get("sec-websocket-accept").unwrap(), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
        assert_eq!(out.get("sec-websocket-protocol").unwrap(), "dsh.v1");
        assert_eq!(out.get("upgrade").unwrap(), "websocket");
        assert_eq!(out.get("connection").unwrap(), "Upgrade");
        assert_eq!(out.len(), 4);
        assert!(upgrade_response_headers(&headers(&[("sec-websocket-accept", "a")])).get("sec-websocket-protocol").is_none());
    }
}

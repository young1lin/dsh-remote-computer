//! The loopback reverse proxy against the fake DSH: the cookie is minted once and reused,
//! Host, Origin and Referer are rewritten so the Origin-checked POST passes, set-cookie never
//! reaches the browser, the framing is consistent on both sides of the proxy, bodies pass
//! through unchanged, WebSocket frames travel both ways and either close ends the relay, a
//! stale cookie is re-minted (once for concurrent requests), an unreachable DSH is a 502, and
//! an upstream error after the head destroys the response.

mod common;

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use common::{FakeDsh, TOKEN, cookie_name, fetch, get_request as get, post_request as post, raw, with_proxy, ws_connect};
use dsh_gate::cookie::{CookieMinter, MintError, TokenSource};
use dsh_gate::proxy::Proxy;
use dsh_gate::token::Listener;
use dsh_gate::upstream::Upstream;
use futures_util::{SinkExt, StreamExt};
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use tokio_tungstenite::tungstenite::Message;

#[tokio::test]
async fn the_official_cookie_is_minted_once_and_reused() {
    let dsh = FakeDsh::start().await;
    with_proxy(dsh.addr, TOKEN, |proxy| async move {
        for _ in 0..2 {
            let (status, headers, body) = fetch(proxy, get(proxy, "/")).await;
            assert_eq!(status, StatusCode::OK);
            assert!(headers.get("content-type").unwrap().to_str().unwrap().starts_with("text/html"));
            assert!(String::from_utf8_lossy(&body).contains("<title>DSH</title>"), "the official page comes through");
        }
    })
    .await;
    assert_eq!(dsh.mints(), 1, "one mint for two page loads");
    let page = dsh.seen_on("/").await;
    assert_eq!(page.len(), 2);
    let authority = dsh.authority();
    for seen in &page {
        assert_eq!(seen.host.as_deref(), Some(authority.as_str()), "Host is the loopback listener");
        let cookie = seen.cookie.as_deref().expect("the official cookie travels");
        assert!(cookie.starts_with(&format!("{}=", cookie_name(&authority))), "the cookie pair is DSH's own: {cookie}");
        assert!(!cookie.contains("browser-side"), "the browser's cookie never reaches DSH");
    }
}

#[tokio::test]
async fn origin_and_referer_are_rewritten_so_the_post_passes() {
    let dsh = FakeDsh::start().await;
    with_proxy(dsh.addr, TOKEN, |proxy| async move {
        let (status, _, body) = fetch(proxy, post(proxy, "/api/echo", r#"{"text":"hello"}"#)).await;
        assert_eq!(status, StatusCode::OK, "the Origin check passes through the gate");
        assert_eq!(body.as_ref(), br#"{"text":"hello"}"#, "the body is echoed");
    })
    .await;
    let authority = dsh.authority();
    let seen = dsh.seen_on("/api/echo").await;
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].origin.as_deref(), Some(format!("http://{authority}").as_str()));
    assert_eq!(seen[0].referer.as_deref(), Some(format!("http://{authority}/session/abc?tab=1").as_str()));
    assert_eq!(seen[0].host.as_deref(), Some(authority.as_str()));
    assert_eq!(seen[0].body, br#"{"text":"hello"}"#);
    assert!(seen[0].cookie.as_deref().unwrap().starts_with(&format!("{}=", cookie_name(&authority))));
}

#[tokio::test]
async fn set_cookie_is_stripped_from_responses() {
    let dsh = FakeDsh::start().await;
    with_proxy(dsh.addr, TOKEN, |proxy| async move {
        let (status, headers, body) = fetch(proxy, get(proxy, "/api/login")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body.as_ref(), b"logged in");
        assert!(headers.get("set-cookie").is_none(), "set-cookie never reaches the browser side");
        assert!(headers.get("set-cookie2").is_none());
    })
    .await;
}

#[tokio::test]
async fn framing_is_consistent_on_both_sides() {
    let dsh = FakeDsh::start().await;
    with_proxy(dsh.addr, TOKEN, |proxy| async move {
        let authority = proxy.to_string();
        let fixed = raw(proxy, &format!("GET /api/fixed HTTP/1.1\r\nHost: m1.localhost:3093\r\nConnection: close\r\n\r\n")).await;
        assert_eq!(fixed.status, 200);
        assert_eq!(fixed.header("content-length"), Some("30"), "a fixed body keeps its content-length");
        assert!(fixed.header("transfer-encoding").is_none(), "never both framing headers");
        assert_eq!(fixed.body, b"a fixed body of 32 bytes!!!!!!");
        assert!(fixed.complete);

        let chunked = raw(proxy, &format!("GET /api/chunked HTTP/1.1\r\nHost: m1.localhost:3093\r\nConnection: close\r\n\r\n")).await;
        assert_eq!(chunked.status, 200);
        assert_eq!(chunked.header("content-length"), None, "a streamed body carries no content-length");
        assert!(chunked.header("transfer-encoding").unwrap().contains("chunked"));
        assert_eq!(chunked.body, b"chunk-one-chunk-two-chunk-three");
        assert!(chunked.complete);
        let _ = authority;
    })
    .await;
    let fixed = dsh.seen_on("/api/fixed").await;
    assert!(fixed[0].transfer_encoding.is_none() && fixed[0].content_length.is_none(), "the gate framed the request itself");
}

#[tokio::test]
async fn request_bodies_pass_through_unchanged() {
    let dsh = FakeDsh::start().await;
    with_proxy(dsh.addr, TOKEN, |proxy| async move {
        // A 200 KiB JSON body is buffered (under MAX_BUFFERED_BODY) and sent with content-length.
        let big = "x".repeat(200 * 1024);
        let request = http::Request::builder()
            .method("POST")
            .uri(format!("http://{proxy}/api/echo"))
            .header("host", "m1.localhost:3093")
            .header("origin", "https://m1.hub.example")
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(big.clone())))
            .unwrap();
        let (status, _, body) = fetch(proxy, request).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body.len(), big.len());
        assert_eq!(body.as_ref(), big.as_bytes());

        // A chunked request body is read as it comes and forwarded buffered.
        let chunked_body = format!("{:x}\r\n{}\r\n0\r\n\r\n", big.len(), big);
        let answer = raw(proxy, &format!("POST /api/echo HTTP/1.1\r\nHost: m1.localhost:3093\r\nOrigin: https://m1.hub.example\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{chunked_body}")).await;
        assert_eq!(answer.status, 200);
        assert_eq!(answer.body, big.as_bytes());
    })
    .await;
    let seen = dsh.seen_on("/api/echo").await;
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].content_length.as_deref(), Some((200 * 1024).to_string().as_str()), "a buffered body goes to DSH with content-length");
    assert!(seen[0].transfer_encoding.is_none());
    assert!(seen[1].transfer_encoding.is_none(), "the gate framed the buffered chunked body itself");
    assert_eq!(seen[1].content_length.as_deref(), Some((200 * 1024).to_string().as_str()));
}

#[tokio::test]
async fn websocket_frames_travel_both_ways_and_either_close_ends_the_relay() {
    let dsh = FakeDsh::start().await;
    with_proxy(dsh.addr, TOKEN, |proxy| async move {
        // DSH closes: the close travels to the browser and the relay ends.
        let mut socket = ws_connect(proxy, "/api/remote.mux").await;
        socket.send(Message::text("hello")).await.unwrap();
        assert_eq!(socket.next().await.unwrap().unwrap(), Message::text("echo:hello"));
        socket.send(Message::binary(vec![1, 2, 3])).await.unwrap();
        assert_eq!(socket.next().await.unwrap().unwrap(), Message::binary(vec![1, 2, 3]));
        socket.send(Message::text("server-close")).await.unwrap();
        let close = socket.next().await.unwrap().unwrap();
        assert!(matches!(&close, Message::Close(Some(frame)) if u16::from(frame.code) == 4001), "DSH's close code travels: {close:?}");
        assert!(socket.next().await.is_none(), "the relay closed the browser side");

        // The browser closes: DSH sees the close and the relay ends.
        let mut socket = ws_connect(proxy, "/api/remote.mux").await;
        socket.send(Message::text("once")).await.unwrap();
        assert_eq!(socket.next().await.unwrap().unwrap(), Message::text("echo:once"));
        socket.close(None).await.unwrap();
        let mut saw_close = false;
        while let Some(Ok(message)) = socket.next().await {
            if matches!(message, Message::Close(_)) {
                saw_close = true;
            }
        }
        assert!(saw_close, "the close handshake completes");
    })
    .await;
    let authority = dsh.authority();
    let handshakes = dsh.ws_handshakes().await;
    assert_eq!(handshakes.len(), 2, "DSH accepted both upgrades: the official cookie was on the handshake");
    for headers in &handshakes {
        assert_eq!(headers.get("host").unwrap().to_str().unwrap(), authority);
        assert_eq!(headers.get("origin").unwrap().to_str().unwrap(), format!("http://{authority}"));
        assert!(headers.get("sec-websocket-key").is_some(), "a handshake key reached DSH");
    }
}

#[tokio::test]
async fn a_stale_cookie_is_reminted_and_the_request_retried() {
    let dsh = FakeDsh::start().await;
    with_proxy(dsh.addr, TOKEN, |proxy| {
        let dsh = dsh.clone();
        async move {
        assert_eq!(fetch(proxy, get(proxy, "/")).await.0, StatusCode::OK);
        dsh.rotate_cookie().await;
        let (status, _, body) = fetch(proxy, get(proxy, "/")).await;
        assert_eq!(status, StatusCode::OK, "the 401 was answered by a re-mint and a retry");
        assert!(String::from_utf8_lossy(&body).contains("<title>DSH</title>"));
        }
    })
    .await;
    assert_eq!(dsh.mints(), 2, "one mint at start, one re-mint after the rotation");
}

#[tokio::test]
async fn a_streamed_request_body_is_not_retried() {
    let dsh = FakeDsh::start().await;
    with_proxy(dsh.addr, TOKEN, |proxy| {
        let dsh = dsh.clone();
        async move {
        assert_eq!(fetch(proxy, get(proxy, "/")).await.0, StatusCode::OK);
        dsh.rotate_cookie().await;
        // Over MAX_BUFFERED_BODY: the body streams, so the 401 goes back as it came.
        let big = "y".repeat(1024 * 1024 + 16);
        let request = http::Request::builder()
            .method("POST")
            .uri(format!("http://{proxy}/api/echo"))
            .header("host", "m1.localhost:3093")
            .header("origin", "https://m1.hub.example")
            .body(Full::new(Bytes::from(big)))
            .unwrap();
        let (status, _, _) = fetch(proxy, request).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "a streamed body's 401 is not retried");
        // The re-mint still happened: the next request is fine.
        assert_eq!(fetch(proxy, get(proxy, "/")).await.0, StatusCode::OK);
        assert_eq!(dsh.mints(), 2);
        }
    })
    .await;
}

#[tokio::test]
async fn concurrent_stale_requests_share_one_remint() {
    let dsh = FakeDsh::start().await;
    with_proxy(dsh.addr, TOKEN, |proxy| {
        let dsh = dsh.clone();
        async move {
        assert_eq!(fetch(proxy, get(proxy, "/")).await.0, StatusCode::OK);
        dsh.rotate_cookie().await;
        let mut loads = tokio::task::JoinSet::new();
        for _ in 0..4 {
            let request = get(proxy, "/");
            loads.spawn(async move { fetch(proxy, request).await.0 });
        }
        let mut statuses = Vec::new();
        while let Some(status) = loads.join_next().await {
            statuses.push(status.unwrap());
        }
        assert!(statuses.iter().all(|status| *status == StatusCode::OK), "{statuses:?}");
        }
    })
    .await;
    assert_eq!(dsh.mints(), 2, "one re-mint for four concurrent stale requests");
}

#[tokio::test]
async fn an_unreachable_dsh_is_a_502() {
    // A listener that is bound but never served, then closed: connections are refused.
    let never = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead = never.local_addr().unwrap();
    drop(never);
    let minter = Arc::new(CookieMinter::new(Listener::parse(&dead.to_string()).unwrap(), TokenSource::Fixed(TOKEN.to_owned())));
    assert!(matches!(minter.ensure().await, Err(MintError::Connect(_))), "the mint refuses to connect");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_addr = listener.local_addr().unwrap();
    let proxy = Proxy::new(Arc::new(Upstream::new(Listener::parse(&dead.to_string()).unwrap(), minter)));
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let _ = proxy.serve(listener, async {
            let _ = stop_rx.await;
        }).await;
    });
    let (status, _, body) = fetch(proxy_addr, get(proxy_addr, "/")).await;
    let _ = stop_tx.send(());
    let _ = server.await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    let text = String::from_utf8_lossy(&body).to_string();
    assert!(text.starts_with("dsh-gate: "), "{text}");
    assert!(!text.contains(TOKEN), "the 502 body never carries the token");
}

#[tokio::test]
async fn an_upstream_error_after_the_head_destroys_the_response() {
    let dsh = FakeDsh::start().await;
    with_proxy(dsh.addr, TOKEN, |proxy| async move {
        let answer = raw(proxy, &format!("GET /api/broken HTTP/1.1\r\nHost: m1.localhost:3093\r\nConnection: close\r\n\r\n")).await;
        assert_eq!(answer.status, 200, "the head was already sent");
        assert_eq!(answer.header("content-length"), Some("58"), "DSH announced 58 bytes");
        assert!(!answer.complete, "the connection was destroyed before the announced body ended");
        assert_eq!(answer.body, b"partial body before the error", "nothing was written over the partial body");
    })
    .await;
}

#[tokio::test]
async fn a_slow_upstream_body_ends_with_the_client() {
    let dsh = FakeDsh::start().await;
    with_proxy(dsh.addr, TOKEN, |proxy| async move {
        let client: hyper_util::client::legacy::Client<hyper_util::client::legacy::connect::HttpConnector, Full<Bytes>> =
            hyper_util::client::legacy::Client::builder(hyper_util::rt::TokioExecutor::new()).build_http();
        let mut response = client.request(get(proxy, "/api/slow")).await.unwrap();
        let first = response.body_mut().frame().await.unwrap().unwrap().into_data().unwrap();
        assert_eq!(first.as_ref(), b"tick ");
        drop(response);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while dsh.slow_drops() == 0 && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(dsh.slow_drops() >= 1, "the endless body was cancelled on the DSH side");
    })
    .await;
}

#[tokio::test]
async fn the_page_loads_with_a_bearer_like_cookie_name_derived_from_the_host() {
    // The cookie name is a function of the Host the mint was asked with: the gate always mints
    // with the listener's authority, so the name is stable whatever host the browser used.
    let dsh = FakeDsh::start().await;
    with_proxy(dsh.addr, TOKEN, |proxy| async move {
        let request = http::Request::builder().uri(format!("http://{proxy}/")).header("host", "some.other.host:1").body(Full::new(Bytes::new())).unwrap();
        assert_eq!(fetch(proxy, request).await.0, StatusCode::OK);
    })
    .await;
    let seen = dsh.seen_on("/").await;
    assert_eq!(seen[0].host.as_deref(), Some(dsh.authority().as_str()));
}

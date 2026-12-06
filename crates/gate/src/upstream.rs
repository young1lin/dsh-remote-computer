//! Requests and WebSocket upgrades towards the official DSH listener on loopback. Every
//! request carries the official cookie, `host`, `origin` and `referer` rewritten to the
//! listener, and none of the browser's credential; a 401 or 403 re-mints the cookie and, when
//! the body was kept, retries the request once.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use bytes::Bytes;
use http::{Method, Request, Response, header};
use http_body_util::{BodyExt, Full, combinators::BoxBody};
use hyper::body::Incoming;
use hyper_util::client::legacy::{Client, connect::HttpConnector};
use hyper_util::rt::TokioExecutor;
use rand::RngCore;
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async_with_config};
use tokio_tungstenite::tungstenite::handshake::client::Response as WsResponse;

use crate::cookie::{CookieMinter, MintError};
use crate::headers::upstream_request_headers;
use crate::token::{Listener, redact};
use crate::proxy::websocket_config;

/// A body error this side can carry: anything `std::error`.
pub type BoxError = Box<dyn std::error::Error + Send + Sync>;
/// The one body type both HTTP directions of this gate use.
pub type Body = BoxBody<Bytes, BoxError>;

/// A WebSocket towards DSH over plain loopback TCP.
pub type DshWebSocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// A request body. Small bodies are kept so a 401 or 403 can be retried after a re-mint; a
/// large one streams once and its 401 or 403 is answered as it came (the cookie is still
/// re-minted for the next request).
#[derive(Debug)]
pub enum RequestBody {
    Buffered(Bytes),
    Stream(Body),
}

impl RequestBody {
    pub fn empty() -> Self {
        RequestBody::Buffered(Bytes::new())
    }

    /// The bytes to keep for a retry, when the body is kept.
    fn replay(&self) -> Option<Bytes> {
        match self {
            RequestBody::Buffered(bytes) => Some(bytes.clone()),
            RequestBody::Stream(_) => None,
        }
    }

    fn into_body(self) -> Body {
        match self {
            RequestBody::Buffered(bytes) => Full::new(bytes).map_err(|never| match never {}).boxed(),
            RequestBody::Stream(body) => body,
        }
    }
}

#[derive(Debug)]
pub enum UpstreamError {
    /// DSH could not be reached, or the connection failed before an answer.
    Connect(String),
    /// The cookie could not be minted.
    Mint(MintError),
}

impl std::fmt::Display for UpstreamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UpstreamError::Connect(e) => write!(f, "DSH did not answer: {e}"),
            UpstreamError::Mint(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for UpstreamError {}

impl From<MintError> for UpstreamError {
    fn from(e: MintError) -> Self {
        UpstreamError::Mint(e)
    }
}

/// Whether a status means the cookie is stale (a restarted DSH issues a new one).
pub fn is_stale_cookie(status: http::StatusCode) -> bool {
    status == http::StatusCode::UNAUTHORIZED || status == http::StatusCode::FORBIDDEN
}

/// A DSH WebSocket handshake that succeeded.
pub struct WsUpstream {
    pub stream: DshWebSocket,
    /// The 101 DSH answered: `sec-websocket-accept` (for the key this side sent) and the
    /// protocol DSH picked, when it did.
    pub response: WsResponse,
}

#[derive(Debug)]
pub enum WsDialError {
    /// DSH refused the upgrade with this status and headers (no 101).
    Refused(Response<()>),
    /// The handshake failed on the wire.
    Connect(String),
    Mint(MintError),
}

impl std::fmt::Display for WsDialError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WsDialError::Refused(response) => write!(f, "DSH refused the WebSocket upgrade with {}", response.status()),
            WsDialError::Connect(e) => write!(f, "the WebSocket handshake with DSH failed: {e}"),
            WsDialError::Mint(e) => write!(f, "{e}"),
        }
    }
}

impl From<MintError> for WsDialError {
    fn from(e: MintError) -> Self {
        WsDialError::Mint(e)
    }
}

/// A fresh `Sec-WebSocket-Key`: 16 random bytes, base64 (RFC 6455 section 4.1).
pub fn new_websocket_key() -> String {
    let mut bytes = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// The loopback DSH listener with its cookie.
pub struct Upstream {
    listener: Listener,
    minter: Arc<CookieMinter>,
    http: Client<HttpConnector, Body>,
}

impl Upstream {
    pub fn new(listener: Listener, minter: Arc<CookieMinter>) -> Self {
        let http = Client::builder(TokioExecutor::new()).pool_idle_timeout(Duration::from_secs(30)).pool_max_idle_per_host(8).build_http::<Body>();
        Upstream { listener, minter, http }
    }

    pub fn listener(&self) -> &Listener {
        &self.listener
    }

    pub fn minter(&self) -> &Arc<CookieMinter> {
        &self.minter
    }

    /// Send a proxied request to DSH. `browser_headers` are the request headers as the
    /// browser side sent them; the rewrite rules of [`crate::headers`] apply.
    pub async fn send(&self, method: &Method, path_and_query: &str, browser_headers: &http::HeaderMap, body: RequestBody) -> Result<Response<Incoming>, UpstreamError> {
        let replay = body.replay();
        let (cookie, generation) = self.minter.ensure().await?;
        let response = self.attempt(method, path_and_query, browser_headers, body, &cookie).await?;
        if !is_stale_cookie(response.status()) {
            return Ok(response);
        }
        // The cookie is stale: mint a fresh one, once for every concurrent caller.
        let (cookie, _) = self.minter.remint(generation).await?;
        let Some(bytes) = replay else {
            warn!("DSH answered {} to a streamed request; the cookie was re-minted for the next one", response.status());
            return Ok(response);
        };
        info!("DSH answered {}; re-minted the official cookie and retrying once", response.status());
        drop(response);
        self.attempt(method, path_and_query, browser_headers, RequestBody::Buffered(bytes), &cookie).await
    }

    async fn attempt(&self, method: &Method, path_and_query: &str, browser_headers: &http::HeaderMap, body: RequestBody, cookie: &str) -> Result<Response<Incoming>, UpstreamError> {
        let uri = format!("{}{}", self.listener.origin(), path_and_query);
        let mut builder = Request::builder().method(method.clone()).uri(&uri);
        let headers = upstream_request_headers(browser_headers, &self.listener, cookie);
        for (name, value) in headers.iter() {
            builder = builder.header(name, value);
        }
        let request = builder.body(body.into_body()).map_err(|e| UpstreamError::Connect(format!("the request to DSH could not be built: {}", redact(&e.to_string()))))?;
        self.http.request(request).await.map_err(|e| UpstreamError::Connect(redact(&e.to_string())))
    }

    /// Open a WebSocket to DSH: the browser's handshake headers with `host`, `origin` and
    /// `cookie` rewritten, the browser's key when it travelled (so DSH's accept answers it).
    pub async fn websocket(&self, path_and_query: &str, browser_headers: &http::HeaderMap) -> Result<WsUpstream, WsDialError> {
        let key = browser_headers.get("sec-websocket-key").and_then(|value| value.to_str().ok()).map(str::to_owned).unwrap_or_else(new_websocket_key);
        let (cookie, generation) = self.minter.ensure().await?;
        let refused = match self.dial(path_and_query, browser_headers, &cookie, &key).await {
            Ok(upstream) => return Ok(upstream),
            Err(WsDialError::Refused(response)) => {
                if !is_stale_cookie(response.status()) {
                    return Err(WsDialError::Refused(response));
                }
                response
            }
            Err(e) => return Err(e),
        };
        let (cookie, _) = self.minter.remint(generation).await?;
        info!("DSH refused a WebSocket upgrade with {}; re-minted the official cookie and retrying once", refused.status());
        match self.dial(path_and_query, browser_headers, &cookie, &key).await {
            Ok(upstream) => Ok(upstream),
            Err(e) => Err(e),
        }
    }

    async fn dial(&self, path_and_query: &str, browser_headers: &http::HeaderMap, cookie: &str, key: &str) -> Result<WsUpstream, WsDialError> {
        let request = self.handshake_request(path_and_query, browser_headers, cookie, key)?;
        match connect_async_with_config(request, Some(websocket_config()), false).await {
            Ok((stream, response)) => Ok(WsUpstream { stream, response }),
            Err(tokio_tungstenite::tungstenite::Error::Http(response)) => Err(WsDialError::Refused(response.map(|_| ()))),
            Err(e) => Err(WsDialError::Connect(redact(&e.to_string()))),
        }
    }

    /// The handshake request tungstenite writes: it needs `host`, `connection`, `upgrade`,
    /// `sec-websocket-version` and `sec-websocket-key` in the request and keeps every other
    /// header; `sec-websocket-extensions` is never requested (none is supported here).
    fn handshake_request(&self, path_and_query: &str, browser_headers: &http::HeaderMap, cookie: &str, key: &str) -> Result<Request<()>, WsDialError> {
        let uri = self.listener.ws_url(path_and_query);
        let mut builder = Request::builder()
            .method(Method::GET)
            .uri(&uri)
            .header(header::HOST, self.listener.authority())
            .header(header::CONNECTION, "Upgrade")
            .header(header::UPGRADE, "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", key)
            .header(header::ORIGIN, self.listener.origin())
            .header(header::COOKIE, cookie);
        if let Some(protocol) = browser_headers.get("sec-websocket-protocol").and_then(|value| value.to_str().ok()) {
            builder = builder.header("sec-websocket-protocol", protocol);
        }
        builder.body(()).map_err(|e| WsDialError::Connect(format!("the upgrade request to DSH could not be built: {}", redact(&e.to_string()))))
    }
}

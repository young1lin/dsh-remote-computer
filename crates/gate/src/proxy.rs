//! The loopback reverse proxy: HTTP and WebSocket from a local listener to DSH, with the
//! rewrite rules of [`crate::headers`]. Bodies are not rewritten: a response body is
//! passed through byte for byte, so `content-length` stays true; a request body is kept in
//! memory up to [`MAX_BUFFERED_BODY`] so a stale cookie can be retried, and streamed beyond.
//! An upstream error after the response headers were written destroys the response (hyper
//! drops the connection): nothing is written over a body already started.

use std::convert::Infallible;
use std::future::Future;
use std::sync::Arc;

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http::{Request, Response, StatusCode, Version};
use http_body::Frame;
use http_body_util::{BodyExt, Full, StreamBody};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::Message;

use crate::headers::{Framing, apply_framing, downstream_response_headers, is_websocket_upgrade, request_framing, response_framing, upgrade_response_headers};
use crate::upstream::{Body, BoxError, RequestBody, Upstream, WsDialError};

/// A request body up to this size is kept in memory (so a stale cookie can be retried); a
/// larger one streams once.
pub const MAX_BUFFERED_BODY: u64 = 1024 * 1024;

/// The WebSocket limits of every socket this gate opens (AGENTS.md: buffers and frame limits
/// are set explicitly, not inherited).
pub fn websocket_config() -> WebSocketConfig {
    let mut config = WebSocketConfig::default();
    config.read_buffer_size = 16 * 1024;
    config.write_buffer_size = 128 * 1024;
    config.max_write_buffer_size = 8 * 1024 * 1024;
    config.max_message_size = Some(16 * 1024 * 1024);
    config.max_frame_size = Some(16 * 1024 * 1024);
    config
}

/// The reverse proxy over one upstream.
#[derive(Clone)]
pub struct Proxy {
    upstream: Arc<Upstream>,
}

impl Proxy {
    pub fn new(upstream: Arc<Upstream>) -> Self {
        Proxy { upstream }
    }

    pub fn upstream(&self) -> &Arc<Upstream> {
        &self.upstream
    }

    /// Serve connections accepted on `listener` until `shutdown` resolves; the connections
    /// still open are then dropped.
    pub async fn serve(self, listener: TcpListener, shutdown: impl Future<Output = ()>) -> std::io::Result<()> {
        let mut connections = JoinSet::new();
        let mut shutdown = std::pin::pin!(shutdown);
        loop {
            tokio::select! {
                _ = &mut shutdown => break,
                accepted = listener.accept() => match accepted {
                    Ok((io, _)) => {
                        let proxy = self.clone();
                        connections.spawn(async move { proxy.connection(io).await });
                    }
                    Err(e) => {
                        warn!("listener accept failed: {e}");
                        if !matches!(e.kind(), std::io::ErrorKind::ConnectionAborted | std::io::ErrorKind::Interrupted) {
                            return Err(e);
                        }
                    }
                },
            }
        }
        connections.abort_all();
        Ok(())
    }

    async fn connection(self, io: TcpStream) {
        let service = service_fn(move |req| {
            let proxy = self.clone();
            async move { proxy.handle(req).await }
        });
        // with_upgrades: a 101 answer hands the connection over to the WebSocket relay.
        if let Err(e) = http1::Builder::new().keep_alive(true).serve_connection(TokioIo::new(io), service).with_upgrades().await {
            info!("a connection ended: {e}");
        }
    }

    /// One request: a WebSocket upgrade or a plain HTTP request.
    pub async fn handle(self, req: Request<Incoming>) -> Result<Response<Body>, Infallible> {
        if is_websocket_upgrade(req.headers()) {
            self.websocket(req).await
        } else {
            self.http(req).await
        }
    }

    async fn http(self, req: Request<Incoming>) -> Result<Response<Body>, Infallible> {
        let (parts, incoming) = req.into_parts();
        let path = path_and_query(&parts.uri);
        let body = match request_framing(&parts.headers) {
            Framing::None => RequestBody::empty(),
            Framing::Known(len) if len <= MAX_BUFFERED_BODY => RequestBody::Buffered(match collect(incoming).await {
                Ok(bytes) => bytes,
                Err(e) => return Ok(bad_gateway(&format!("the request body could not be read: {e}"))),
            }),
            Framing::Known(_) => RequestBody::Stream(stream_body(Bytes::new(), incoming)),
            // Chunked: keep it if it is small, else stream what arrived so far and the rest.
            Framing::Unknown => match collect_up_to(incoming, MAX_BUFFERED_BODY).await {
                Ok(Kept::Buffered(bytes)) => RequestBody::Buffered(bytes),
                Ok(Kept::Streamed(prefix, rest)) => RequestBody::Stream(stream_body(prefix, rest)),
                Err(e) => return Ok(bad_gateway(&format!("the request body could not be read: {e}"))),
            },
        };
        match self.upstream.send(&parts.method, &path, &parts.headers, body).await {
            Ok(response) => {
                let (mut parts, body) = response.into_parts();
                let framing = response_framing(&parts.headers);
                parts.version = Version::HTTP_11;
                parts.headers = downstream_response_headers(&parts.headers);
                apply_framing(&mut parts.headers, framing);
                // The body passes through unchanged; an upstream error after the headers
                // were sent surfaces here as a body error, which destroys the response.
                Ok(Response::from_parts(parts, body.map_err(BoxError::from).boxed()))
            }
            Err(e) => Ok(bad_gateway(&e.to_string())),
        }
    }

    async fn websocket(self, mut req: Request<Incoming>) -> Result<Response<Body>, Infallible> {
        let on_upgrade = hyper::upgrade::on(&mut req);
        let (parts, _body) = req.into_parts();
        let path = path_and_query(&parts.uri);
        match self.upstream.websocket(&path, &parts.headers).await {
            Ok(upstream) => {
                let mut response = Response::builder().status(StatusCode::SWITCHING_PROTOCOLS).body(empty_body()).expect("a 101 with no headers");
                *response.version_mut() = Version::HTTP_11;
                *response.headers_mut() = upgrade_response_headers(upstream.response.headers());
                let config = websocket_config();
                tokio::spawn(async move {
                    let upgraded = match on_upgrade.await {
                        Ok(upgraded) => upgraded,
                        Err(e) => {
                            warn!("the browser side vanished before its WebSocket upgrade completed: {e}");
                            return;
                        }
                    };
                    let browser = WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, Some(config)).await;
                    info!("websocket relay ended: {}", relay_ws(browser, upstream.stream).await);
                });
                Ok(response)
            }
            // DSH refused the upgrade (401 without the cookie, 403): its answer goes back.
            Err(WsDialError::Refused(refused)) => {
                let (mut parts, _) = refused.into_parts();
                parts.version = Version::HTTP_11;
                parts.headers = downstream_response_headers(&parts.headers);
                Ok(Response::from_parts(parts, empty_body()))
            }
            Err(e) => Ok(bad_gateway(&e.to_string())),
        }
    }
}

fn path_and_query(uri: &http::Uri) -> String {
    uri.path_and_query().map(|value| value.as_str().to_owned()).unwrap_or_else(|| "/".to_owned())
}

fn empty_body() -> Body {
    Full::new(Bytes::new()).map_err(|never| match never {}).boxed()
}

fn bad_gateway(message: &str) -> Response<Body> {
    warn!("answering 502: {message}");
    Response::builder()
        .status(StatusCode::BAD_GATEWAY)
        .header(http::header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(Full::new(Bytes::from(format!("dsh-gate: {message}\n"))).map_err(|never| match never {}).boxed())
        .expect("a 502 with valid headers")
}

async fn collect(mut body: Incoming) -> Result<Bytes, std::io::Error> {
    let mut out = Vec::new();
    while let Some(frame) = body.frame().await {
        out.extend_from_slice(&data(frame.map_err(|e| std::io::Error::other(e.to_string()))?)?);
    }
    Ok(Bytes::from(out))
}

/// The data of one body frame (a trailer is not data and is refused).
fn data(frame: Frame<Bytes>) -> Result<Bytes, std::io::Error> {
    frame.into_data().map_err(|_| std::io::Error::other("a body frame without data"))
}

/// What became of a chunked request body.
enum Kept {
    Buffered(Bytes),
    /// The prefix read so far, then the rest of the body.
    Streamed(Bytes, Incoming),
}

async fn collect_up_to(mut body: Incoming, limit: u64) -> Result<Kept, std::io::Error> {
    let mut out: Vec<u8> = Vec::new();
    while let Some(frame) = body.frame().await {
        let data = data(frame.map_err(|e| std::io::Error::other(e.to_string()))?)?;
        if out.len() as u64 + data.len() as u64 > limit {
            out.extend_from_slice(&data);
            return Ok(Kept::Streamed(Bytes::from(out), body));
        }
        out.extend_from_slice(&data);
    }
    Ok(Kept::Buffered(Bytes::from(out)))
}

/// A body of `prefix` followed by the rest of `incoming`.
fn stream_body(prefix: Bytes, incoming: Incoming) -> Body {
    let prefix = futures_util::stream::once(async move { Ok::<_, BoxError>(Frame::data(prefix)) });
    let rest = incoming.into_data_stream().map(|result| result.map(Frame::data).map_err(BoxError::from));
    BodyExt::boxed(StreamBody::new(prefix.chain(rest)))
}

/// Relay WebSocket messages between two established sockets until one side closes or
/// fails; the close is forwarded, then both sockets are closed.
async fn relay_ws<A, B>(browser: WebSocketStream<A>, upstream: WebSocketStream<B>) -> &'static str
where
    A: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    B: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let (mut browser_tx, mut browser_rx) = browser.split();
    let (mut upstream_tx, mut upstream_rx) = upstream.split();
    let outcome = loop {
        tokio::select! {
            message = browser_rx.next() => match message {
                Some(Ok(message)) => {
                    let close = matches!(message, Message::Close(_));
                    if upstream_tx.send(message).await.is_err() {
                        break "DSH closed its side";
                    }
                    if close {
                        break "the browser side closed the WebSocket";
                    }
                }
                Some(Err(e)) => {
                    warn!("browser websocket: {e}");
                    break "the browser side failed";
                }
                None => break "the browser side closed the WebSocket",
            },
            message = upstream_rx.next() => match message {
                Some(Ok(message)) => {
                    let close = matches!(message, Message::Close(_));
                    if browser_tx.send(message).await.is_err() {
                        break "the browser side closed the WebSocket";
                    }
                    if close {
                        break "DSH closed the WebSocket";
                    }
                }
                Some(Err(e)) => {
                    warn!("dsh websocket: {e}");
                    break "DSH failed";
                }
                None => break "DSH closed the WebSocket",
            },
        }
    };
    let _ = browser_tx.close().await;
    let _ = upstream_tx.close().await;
    outcome
}

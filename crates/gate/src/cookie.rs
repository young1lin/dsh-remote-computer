//! The official DSH cookie. It is minted once from the launch token with
//! `GET http://127.0.0.1:<port>/?token=<t>` (the `Host` header fixed to the loopback authority,
//! whose hash names the cookie; the 303 is not followed), stamped on every upstream request, and
//! re-minted when DSH answers 401 or 403 (a restarted DSH issues a new cookie). The token
//! never leaves this module's inputs and never reaches a log line.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use bytes::Bytes;
use http::{Method, Request, header};
use http_body_util::Full;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use tokio::sync::Mutex;

use crate::token::{Listener, read_token_file, redact};

/// Where the launch token comes from when a cookie must be minted.
#[derive(Clone, Debug)]
pub enum TokenSource {
    /// A token read once (from the child's stdout).
    Fixed(String),
    /// A file re-read on every mint, so a supervisor can rotate it (`dsh-gate proxy --token-file`).
    File(PathBuf),
}

/// Why a cookie could not be minted. The text never carries the token.
#[derive(Debug)]
pub enum MintError {
    /// The token could not be read.
    Token(String),
    /// DSH did not answer the mint request.
    Connect(String),
    /// DSH answered without a `Set-Cookie` (its status).
    NoCookie(u16),
}

impl std::fmt::Display for MintError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MintError::Token(e) => write!(f, "the launch token is unavailable: {e}"),
            MintError::Connect(e) => write!(f, "DSH did not answer the cookie mint: {e}"),
            MintError::NoCookie(status) => write!(f, "DSH answered the cookie mint with {status} and no Set-Cookie"),
        }
    }
}

impl std::error::Error for MintError {}

#[derive(Default)]
struct State {
    cookie: Option<String>,
    /// Increased on every mint; a caller that saw an older generation re-mints, one that
    /// already sees a newer one takes the new cookie as is.
    generation: u64,
}

/// Mints and holds the official cookie.
pub struct CookieMinter {
    listener: Listener,
    token: TokenSource,
    client: Client<hyper_util::client::legacy::connect::HttpConnector, Full<Bytes>>,
    state: Mutex<State>,
    mints: AtomicUsize,
}

impl CookieMinter {
    pub fn new(listener: Listener, token: TokenSource) -> Self {
        let client = Client::builder(TokioExecutor::new()).build_http::<Full<Bytes>>();
        CookieMinter { listener, token, client, state: Mutex::new(State::default()), mints: AtomicUsize::new(0) }
    }

    /// How many mints were performed.
    pub fn mint_count(&self) -> usize {
        self.mints.load(Ordering::SeqCst)
    }

    /// The official cookie as a `Cookie` header value (`name=value`), minting on the first
    /// call. The generation lets the caller later ask for a re-mint only if nobody did yet.
    pub async fn ensure(&self) -> Result<(String, u64), MintError> {
        let mut state = self.state.lock().await;
        if let Some(cookie) = &state.cookie {
            return Ok((cookie.clone(), state.generation));
        }
        let cookie = self.mint_once().await?;
        state.cookie = Some(cookie.clone());
        state.generation += 1;
        Ok((cookie, state.generation))
    }

    /// Mint a fresh cookie. Callers that all saw `saw_generation` share one mint: the first
    /// mints, the others take its cookie.
    pub async fn remint(&self, saw_generation: u64) -> Result<(String, u64), MintError> {
        let mut state = self.state.lock().await;
        if state.generation > saw_generation && let Some(cookie) = &state.cookie {
            return Ok((cookie.clone(), state.generation));
        }
        let cookie = self.mint_once().await?;
        state.cookie = Some(cookie.clone());
        state.generation += 1;
        Ok((cookie, state.generation))
    }

    /// The cookie DSH issues for this process's token.
    async fn mint_once(&self) -> Result<String, MintError> {
        let token = match &self.token {
            TokenSource::Fixed(token) => token.clone(),
            TokenSource::File(path) => read_token_file(path).map_err(MintError::Token)?,
        };
        let request = Request::builder()
            .method(Method::GET)
            .uri(format!("{}/?token={token}", self.listener.origin()))
            .header(header::HOST, self.listener.authority())
            .body(Full::new(Bytes::new()))
            .expect("a mint request with a valid authority and token");
        let response = self.client.request(request).await.map_err(|e| MintError::Connect(redact(&e.to_string())))?;
        let status = response.status();
        let set_cookie = response.headers().get(header::SET_COOKIE).and_then(|value| value.to_str().ok()).map(str::to_owned);
        drop(response);
        let Some(set_cookie) = set_cookie else {
            warn!("cookie mint answered {status} without Set-Cookie");
            return Err(MintError::NoCookie(status.as_u16()));
        };
        // The cookie pair before the first `;`: the name DSH derived from the Host header
        // and the value; the attributes (Max-Age, HttpOnly, ...) stay here.
        let pair = set_cookie.split(';').next().unwrap_or_default().trim().to_owned();
        if pair.is_empty() || !pair.contains('=') {
            warn!("cookie mint carried a Set-Cookie without a cookie pair");
            return Err(MintError::NoCookie(status.as_u16()));
        }
        self.mints.fetch_add(1, Ordering::SeqCst);
        info!("official cookie minted from the launch token (mint #{})", self.mints.load(Ordering::SeqCst));
        Ok(pair)
    }
}

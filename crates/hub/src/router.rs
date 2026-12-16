//! The Hub's HTTP surface, built here so that `main` and the tests drive the same router:
//! `GET /healthz`, `GET /tunnel`, the account API (`POST /api/v0/login`,
//! `POST /api/v0/logout`, `GET /api/v0/whoami`), the administrator routes and the embedded web
//! app on every other path, under the security headers of [`crate::web`].
//!
//! Origin boundary (design section 5): the session cookie is `SameSite=Strict`, so a cross-site
//! request never carries it; every mutating route also requires the header `x-drc: 1`, which a
//! cross-site form cannot set without a CORS preflight the Hub never answers; and a mutating
//! request that carries an `Origin` must name the configured public origin. No CORS header is
//! ever sent: the web app is same-origin with the Hub by construction.
//!
//! The login route reads at most 4 KiB of JSON (design section 6).
//!
//! The web signs in with a passkey or with the account and password: `POST /api/v0/login` sets
//! the session cookie, behind the per-IP limiter and the account lockout; the passkey stays the
//! primary action of the page. A login that names a client other than `web` is a bad request:
//! the token login of a plugin or a command line, the devices it bound and the device routes
//! (`/api/v0/devices*`) left on 2026-12-05 (owner decision, `docs/implement/hub-admin-2026-12-05.md`). TOTP (2026-12-03, record `docs/implement/hub-totp-2026-12-03.md`) is the
//! second factor of that password login: the login body may carry `totp` (6 digits; an account
//! that turned TOTP on answers 401 `totp_required` without it and 401 `totp_wrong` for a wrong
//! or replayed code, counted like a wrong password); `GET /api/v0/totp` says whether it is on or
//! pending, `POST /api/v0/totp/setup` answers a fresh secret and its `otpauth://` URI once
//! (409 `totp_enabled` while on), `POST /api/v0/totp/verify` turns it on with the first code,
//! `POST /api/v0/totp/disable` turns it off. The passkey sign-in asks for no code.
//!
//! The owner's rule of 2026-12-03 (19:37, widened at 20:35): a second factor on before the account
//! does anything else - two-step sign-in, or a registered passkey; either satisfies it. Every
//! session of an account with neither is refused 403 `second_factor_required` by the routes that
//! pair, list, invite or administer (`/api/v0/invitations`, `/api/v0/passkeys`,
//! `/api/v0/machines`, `/api/v0/account/password`, `/api/v0/admin/*`; [`locked_session`]
//! resolves the session once and applies it, no extra round trip) and by the machine enter /
//! ticket / relay gates (`tunnel::relay::second_factor_gate`). The account keeps `whoami`,
//! `logout`, the totp routes, `login` and the passkey sign-in, so it can turn a factor on by
//! itself; registering the first passkey stays invitation-based.
//!
//! The fresh proof (the owner's design review of 2026-12-03 20:05, the rules of 20:37 and the
//! refinement of 20:45): opening or removing a machine asks the session to prove a second factor
//! again, from the same IP. `POST /api/v0/prove` takes `{ code }` (an
//! authenticator code: 401 `totp_wrong` for a wrong or replayed one, counted on the lock
//! ladder; 400 `totp_off` when the factor is off) or `{ assertion }` for the challenge of `GET
//! /api/v0/prove/options` (a passkey assertion, verified as the sign-in's), with `remember`:
//! the account asks to trust this device (owner decision of 2026-12-16, which replaced the ten
//! minutes of 2026-12-03 20:45) - seven days, every gated action, kept with the session's row
//! so a Hub restart does not ask again, and ended with the session. Else single-use - sixty
//! seconds, spent by the next gated action. Without a trust and without a live proof those
//! routes answer 403 `proof_required` ([`fresh_proof`]; [`crate::proofs`] keeps the record of
//! the single-use ones). R1 of the 2026-12-04 flow review adds the routes that
//! would hand a stolen cookie's thief a factor of their own: `POST /api/v0/invitations`,
//! `POST /api/v0/totp/disable` while two-step sign-in is on, and `POST /api/v0/totp/setup`
//! while a passkey is the only factor. An account with no factor still sets up its first one
//! without a proof. The same single-use proof guards a password change (`POST
//! /api/v0/account/password`, the account's own: every other session of it ends) and every
//! administrator action. A sign-in that verified a second factor (the code of a password
//! sign-in, or a passkey) is itself the new session's proof for one Open within sixty seconds,
//! from the sign-in's IP, and for nothing else (owner decision of 2026-12-15: the code the
//! sign-in took could not be entered again, so the first Open waited for the next one);
//! `whoami` reports it as `signInProofUntil` until an Open spends it.
//!
//! Sessions (2026-12-16, owner decision; `docs/implement/hub-trusted-device-2026-12-16.md`):
//! `GET /api/v0/account/sessions` lists the account's live sessions - the browser, the address
//! of the sign-in, the latest address and the times - for the account to tell them apart, and
//! `DELETE /api/v0/account/sessions/{id}` ends another of them, `DELETE /api/v0/account/sessions`
//! every other of them at once; each sign-in keeps its address.
//!
//! Administrators (2026-12-05, owner decision; `docs/implement/hub-admin-2026-12-05.md`): the
//! first account is one, and `whoami` says `admin`. `GET /api/v0/admin/accounts` lists every
//! account with the machines only it reaches; `POST /api/v0/admin/accounts` creates one (an
//! invitation link, passkey or password as asked, and a password when given); under
//! `/api/v0/admin/accounts/{name}/`: `password` overwrites the password and ends its sessions,
//! `second-factor/reset` turns two-step sign-in off and deletes its passkeys, `invitation`
//! issues a new invitation of the method asked for (409 `account_disabled` for a disabled
//! account), `admin`
//! makes it an administrator or not, `disabled` disables it (its sessions and live invitations
//! end) or enables it, `delete` removes it with the machines only it reaches. An account that is not an administrator gets 403
//! `admin_required`; an administrator's own account is refused 409 `own_account` there (its
//! own routes do that); the last administrator stays (409 `last_admin`). Machine access keeps
//! no levels: an administrator opens only the machines it holds an access to.
//! `GET /api/v0/webauthn/options` issues the
//! sign-in challenge (no cookie needed), `POST /api/v0/webauthn/verify` verifies the assertion
//! and sets the same cookie; `POST /api/v0/webauthn/register/options` and
//! `POST /api/v0/webauthn/register` register a passkey through a one-time invitation;
//! `POST /api/v0/invitations` lets a signed-in account issue one for itself (15 minutes,
//! hashed at rest, the URL answers once; it registers a passkey, so a Hub without passkeys
//! answers 503 before the proof); `GET /api/v0/passkeys` lists the account's passkeys.
//!
//! An invitation's method (2026-12-06, `docs/implement/invitation-method-2026-12-06.md`): the
//! issuer chooses per invitation what the link does - register a passkey, or let the person set
//! the account's password (`POST /api/v0/invitation/password`, no cookie, once). A Hub reached
//! at an IP address has no passkeys, so there a password invitation is the default
//! ([`crate::passkeys::InvitationMethod::or_default`]) and one explicitly for a passkey is
//! refused 503 `passkeys_unavailable`. `POST /api/v0/invitation` with `{ account, invitation }`
//! tells the page that opens a link what it does and until when: 403 `invitation_invalid` for a
//! link that is spent, expired or unknown, and for an unknown or disabled account too (the
//! login's rule: nothing tells which names exist). The token travels in a body, never in a query
//! string, which a proxy's access log keeps.
//!
//! page-tunnel/0 (record `docs/implement/hub-tunnel-v0-2026-12-03.md`): `GET /tunnel` is the
//! gate's WebSocket (no cookie, no Origin; the hello is admitted by [`crate::conn`], then
//! `machine` and binary page-tunnel frames, see [`crate::tunnel::socket`]); `GET
//! /api/v0/machines` lists the signed-in account's machines; and a request under
//! `/m/<machine-id>/` on the Hub's own origin is relayed to that machine's tunnel
//! ([`crate::tunnel::relay`]: machine cookie, access, online; the final plan of 2026-12-03).
//! Mutual revocation (the evening decisions of 2026-12-03): `POST /api/v0/machines/{id}/grant/revoke`
//! gives the account's own access up, `POST /api/v0/machines/{id}/revoke` throws the machine
//! out, and the gate's `revoke-access` frame does the first from the machine's side
//! ([`crate::tunnel::socket`]).
//!
//! A request of a machine's open page for a path that is not one of the Hub's own files (a
//! plugin that counts its paths from the root asks for them at the Hub's root: a 404, or the web
//! app's page for an address-bar route; the owner's report of 2026-12-04) is sent back under that
//! machine. The page's `Referer` names the machine; the answer is a 307 and the browser asks
//! again there, through the relay's own checks ([`page_fallback`]). A navigation is not sent
//! back: a person's navigation gets the Hub's page, the machine list a refusal lands on among them.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::{
    body::{to_bytes, Body},
    extract::{
        ws::{DefaultOnFailedUpgrade, WebSocketUpgrade},
        ConnectInfo, DefaultBodyLimit, Path, Request, State,
    },
    handler::Handler,
    http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri},
    middleware::{from_fn_with_state, Next},
    response::{IntoResponse, Json, Response},
    routing::{delete, get, post},
    Router,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::accounts::{AccountError, Accounts};
use crate::audit::{self, kind, Actor, Event};
use crate::allowlist;
use crate::client_address::peer_ip;
use crate::conn::ConnConfig;
use crate::hub::{Hub, PeerCounts};
use crate::sessions;
use crate::store::StoreStats;
use crate::tunnel::{self, TunnelState};
use crate::passkeys::{Invitation, InvitationMethod, PasskeyError};
use crate::{log_info, log_warn, machine_grants, machine_join, proto, web};

/// Largest JSON body the login route reads.
pub const MAX_LOGIN_BODY_BYTES: usize = 4096;
/// Largest JSON body a WebAuthn route reads (a credential with its attestation object).
pub const MAX_CREDENTIAL_BODY_BYTES: usize = 16 * 1024;
/// The header every mutating account route requires.
pub const CSRF_HEADER: &str = "x-drc";
/// The header value that satisfies it.
pub const CSRF_VALUE: &str = "1";

/// The Hub's public origin: where browsers reach it, the scope of the cookie and the only
/// origin the account API and the cookie accept. Parsed from `--public-origin` /
/// `DSH_HUB_PUBLIC_ORIGIN`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicOrigin {
    pub secure: bool,
    pub host: String,
    /// None: the scheme's default port.
    pub port: Option<u16>,
}

impl PublicOrigin {
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        let (scheme, rest) = text.split_once("://").ok_or("the public origin must start with http:// or https://")?;
        let secure = match scheme {
            "http" => false,
            "https" => true,
            other => return Err(format!("unsupported scheme {other:?}: use http or https")),
        };
        if rest.is_empty() || rest.contains(['/', '?', '#', '@', ' ']) {
            return Err("the public origin is a scheme, a host and an optional port only (no path, query, fragment, credentials or spaces)".into());
        }
        let invalid_port = |p: &str| format!("invalid port {p:?}");
        let (host, port) = match rest.strip_prefix('[') {
            // A bracketed IPv6 literal: "[::1]" or "[::1]:50590".
            Some(bracketed) => {
                let (host, after) = bracketed.split_once(']').ok_or("a bracketed IPv6 host must end with ']'")?;
                let port = match after {
                    "" => None,
                    tail => Some(tail.strip_prefix(':').ok_or("only a port may follow a bracketed host")?.parse::<u16>().map_err(|_| invalid_port(tail))?),
                };
                (host.to_owned(), port)
            }
            None => match rest.split_once(':') {
                Some((host, port)) => (host.to_owned(), Some(port.parse::<u16>().map_err(|_| invalid_port(port))?)),
                None => (rest.to_owned(), None),
            },
        };
        if host.is_empty() {
            return Err("the public origin needs a host".into());
        }
        Ok(PublicOrigin { secure, host, port })
    }

    /// The host as a URL authority writes it (an IPv6 literal in brackets) with its port.
    fn authority(&self) -> String {
        let host = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        match self.port {
            Some(port) => format!("{host}:{port}"),
            None => host,
        }
    }

    /// The origin as a browser sends it in the `Origin` header.
    pub fn url(&self) -> String {
        format!("{}://{}", if self.secure { "https" } else { "http" }, self.authority())
    }

    /// The `ws:` and `wss:` forms of the origin for the CSP's `connect-src`.
    pub fn ws_origins(&self) -> String {
        format!("ws://{} wss://{}", self.authority(), self.authority())
    }

    /// `Secure` is set only when the origin is https: TLS ends at the proxy.
    pub fn cookie_secure(&self) -> bool {
        self.secure
    }
}

impl std::fmt::Display for PublicOrigin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.url())
    }
}

/// Everything the handlers share.
#[derive(Clone)]
pub struct AppState {
    pub hub: Arc<Hub>,
    pub conn: ConnConfig,
    pub origin: PublicOrigin,
    /// `None` without PostgreSQL: the account routes answer `503 accounts_unavailable`.
    pub accounts: Option<Arc<Accounts>>,
    /// The Host suffix machine hosts end with and the tunnel's limits.
    pub tunnel: TunnelState,
}

impl AppState {
    fn csp(&self) -> String {
        web::csp(&self.origin.ws_origins())
    }

}

#[derive(serde::Serialize)]
struct Healthz {
    ok: bool,
    /// The Hub binary's own version (its release line, independent of the plugin's).
    version: &'static str,
    peers: PeerCounts,
    /// Persistence counters (`enabled` is false without DRC_PG_URL).
    postgres: StoreStats,
    /// Audit records that could not be written since the Hub started.
    #[serde(rename = "auditWritesFailed")]
    audit_writes_failed: u64,
}

async fn healthz(State(state): State<AppState>) -> Json<Healthz> {
    Json(Healthz { ok: true, version: env!("CARGO_PKG_VERSION"), peers: state.hub.peer_counts(), postgres: state.hub.store().stats(), audit_writes_failed: audit::failed_writes() })
}

/// page-tunnel/0: the gate's WebSocket. It reads no cookie and takes no Origin (a browser page
/// never opens it; an `Origin` is a browser and is refused like a cross-origin `/ws`), and its
/// first frame is the hello [`tunnel::socket`] admits exactly like `/ws`. The message cap is
/// the largest frame the tunnel's limits let through, so a frame over a stream's limit closes
/// that stream with `limit` instead of the whole tunnel.
async fn tunnel_ws(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, upgrade: WebSocketUpgrade<DefaultOnFailedUpgrade>) -> Response {
    if let Some(sent) = headers.get(header::ORIGIN).and_then(|value| value.to_str().ok()) {
        return origin_not_allowed(sent, &state.origin);
    }
    let limit = state.tunnel.config.socket_message_limit();
    // The gate's address for the audit trail (the proxy's header behind the TLS proxy).
    let ip = peer_ip(peer, &headers);
    upgrade
        .read_buffer_size(8 * 1024)
        .write_buffer_size(8 * 1024)
        .max_write_buffer_size(2 * limit)
        .max_message_size(limit)
        .max_frame_size(limit)
        .on_upgrade(move |socket| tunnel::socket::handle(socket, state.hub, state.conn, state.tunnel.config, ip))
}

/// The web app: any GET path that is not a Hub route (the asset table decides; 404 otherwise).
pub(crate) async fn static_handler(State(state): State<AppState>, request: Request) -> Response {
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return api_error(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed", "Only GET is served here", None);
    }
    web::serve(request.uri().path(), &state.csp())
}

/// The security headers of [`web::base_headers`] on every response of the Hub's own. A relayed
/// answer keeps what DSH sent: the page brings its own types and policy, and the Hub's
/// `connect-src` would name the wrong origin.
async fn base_headers_middleware(State(_state): State<AppState>, request: Request, next: Next) -> Response {
    let path = request.uri().path().to_owned();
    let relayed = tunnel::relay::relays(&path);
    let mut response = next.run(request).await;
    if !relayed {
        web::base_headers(response.headers_mut());
    }
    response
}

/// The fallback: a path under `/m/<machine-id>/` is relayed to that machine's tunnel; a request
/// of a machine's open page for a path the web app has no file for is sent back under that
/// machine ([`page_fallback`]); anything else, every navigation included, is the web app.
async fn dispatch(State(state): State<AppState>, request: Request) -> Response {
    let path = request.uri().path();
    if tunnel::relay::relays(path) {
        return tunnel::relay::relay(State(state), request).await;
    }
    // The web app has a path when it is one of its files or its root page, and it serves no write.
    // Its page for an address-bar route is a guess for a human: the answer to a navigation, which
    // a person makes, and no answer to a request of a page. A request of the open machine page
    // for such a path, or for one the app has no file for (404), means the machine. A navigation
    // keeps the Hub's page: the machine list a refused navigation is sent to (its Referer is
    // still the page the navigation left) must not land under the page's machine.
    let navigation = tunnel::relay::is_navigation(request.method(), request.headers());
    if !navigation && !web::has_file(path) {
        if let Some(location) = page_fallback(request.uri(), request.headers(), &state.origin) {
            // The path only, as the relay logs it: a query may carry what no log should.
            log_info!("page fallback: a request of an open machine page is sent under its machine: {}", location.to_str().unwrap_or("").split('?').next().unwrap_or(""));
            let mut response = Response::new(Body::empty());
            *response.status_mut() = StatusCode::TEMPORARY_REDIRECT;
            // The browser asks again with the method and the body it had (a 303 would make a
            // write a read), and keeps no copy of so short-lived an answer.
            response.headers_mut().insert(header::LOCATION, location);
            response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return response;
        }
    }
    static_handler(State(state), request).await
}

/// Where a request for a path the web app has no file for goes when it comes from a machine's
/// open page: the same path and query under that machine, or `None` when it does not. The page is
/// open under `/m/<machine-id>/` of the Hub's public origin, which its `Referer` names (the
/// browser writes that header from the page's own address; a script cannot choose another). The
/// public origin, not the request's `Host`: a proxy may rewrite `Host` (nginx sends its upstream's
/// unless told otherwise), and the public origin is the one the Hub's cookie and its `Origin`
/// checks already name. A redirect, not a relay: the browser asks again under the machine with
/// the machine cookie, as for any request of that page, and the relay's own checks apply to it
/// unchanged - nothing here decides who reaches the machine. A path that does not keep its meaning
/// once written after the machine's prefix (`..`, an empty segment) is left to the 404.
fn page_fallback(uri: &Uri, headers: &HeaderMap, origin: &PublicOrigin) -> Option<HeaderValue> {
    let referer = headers.get(header::REFERER)?.to_str().ok()?;
    let referer = Uri::try_from(referer).ok()?;
    let page_origin = format!("{}://{}", referer.scheme_str()?, referer.authority()?.as_str());
    if !page_origin.eq_ignore_ascii_case(&origin.url()) {
        return None;
    }
    let machine = tunnel::machine_of_path(referer.path())?;
    let path_and_query = uri.path_and_query()?.as_str();
    if !plain_path(path_and_query) {
        return None;
    }
    let location = format!("/m/{machine}{path_and_query}", machine = machine.segment);
    // Written out, the target must still be that machine's own path.
    if tunnel::machine_of_path(&location)?.segment != machine.segment {
        return None;
    }
    HeaderValue::from_str(&location).ok()
}

/// A path and query with no dot segment, no empty segment and no fragment: one that means the
/// same wherever it is written after a prefix.
fn plain_path(path_and_query: &str) -> bool {
    let (path, query) = path_and_query.split_once('?').unwrap_or((path_and_query, ""));
    path.starts_with('/')
        && !path.contains("//")
        && !path.split('/').any(|segment| segment == "." || segment == "..")
        && !path.contains(['\\', '#', '?'])
        && !query.contains('#')
}

/// The router of the Hub: `main` serves it, the tests drive it.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/api/v0/login", post(login))
        .route("/api/v0/logout", post(logout))
        .route("/api/v0/whoami", get(whoami))
        .route("/api/v0/account/password", post(change_password))
        .route("/api/v0/account/activity", get(own_activity))
        .route("/api/v0/account/traffic", get(account_traffic))
        .route("/api/v0/account/sessions", get(own_sessions).delete(sessions_end_others))
        .route("/api/v0/account/sessions/{id}", delete(session_end))
        .route("/api/v0/admin/activity", get(admin_activity))
        .route("/api/v0/admin/traffic", get(admin_traffic))
        .route("/api/v0/invitation", post(live_invitation))
        .route("/api/v0/invitation/password", post(invitation_password))
        .route("/api/v0/admin/accounts", get(admin_accounts).post(admin_create_account))
        .route("/api/v0/admin/accounts/{name}/password", post(admin_overwrite_password))
        .route("/api/v0/admin/accounts/{name}/second-factor/reset", post(admin_reset_second_factor))
        .route("/api/v0/admin/accounts/{name}/invitation", post(admin_invitation))
        .route("/api/v0/admin/accounts/{name}/admin", post(admin_set_admin))
        .route("/api/v0/admin/accounts/{name}/disabled", post(admin_set_disabled))
        .route("/api/v0/admin/accounts/{name}/delete", post(admin_delete_account))
        .route("/api/v0/webauthn/options", get(webauthn_options))
        .route("/api/v0/webauthn/verify", post(webauthn_verify))
        .route("/api/v0/webauthn/register/options", post(webauthn_register_options))
        .route("/api/v0/webauthn/register", post(webauthn_register))
        .route("/api/v0/invitations", post(invitations))
        .route("/api/v0/passkeys", get(passkeys))
        .route("/api/v0/passkeys/{id}", delete(passkey_remove))
        .route("/api/v0/totp", get(totp_status))
        .route("/api/v0/totp/setup", post(totp_setup))
        .route("/api/v0/totp/verify", post(totp_verify))
        .route("/api/v0/totp/disable", post(totp_disable))
        .route("/api/v0/prove", post(prove))
        .route("/api/v0/prove/options", get(prove_options))
        .route("/api/v0/machines", get(tunnel::relay::machines))
        .route("/api/v0/machines/join", post(machines_join))
        .route("/api/v0/machines/join/confirm", post(machines_join_confirm))
        .route("/api/v0/machines/join/reject", post(machines_join_reject))
        .route("/api/v0/machines/{id}/renew", post(machine_renew))
        .route("/api/v0/machines/{id}/grant/revoke", post(machine_grant_revoke))
        .route("/api/v0/machines/{id}/revoke", post(machine_revoke))
        .route("/api/v0/machines/{id}/enter", get(tunnel::enter::enter))
        .route("/tunnel", get(tunnel_ws))
        .route("/api/v0/bus", get(crate::bus_ws::bus_ws))
        // A relayed request body streams under the tunnel's credit, not under the default body
        // limit (an upload is as long as the browser sends); the web app reads no body.
        .fallback(dispatch.layer(DefaultBodyLimit::disable()))
        .layer(from_fn_with_state(state.clone(), base_headers_middleware))
        .with_state(state)
}

#[derive(Deserialize)]
struct LoginBody {
    account: String,
    password: String,
    /// 30 days instead of 12 hours ("Keep me signed in").
    #[serde(rename = "keepSignedIn", default)]
    keep_signed_in: Option<bool>,
    /// The client the login is for: "web" or none. Any other is a bad request (the token
    /// login of a plugin or a command line left on 2026-12-05).
    #[serde(default)]
    client: Option<String>,
    /// The authenticator code of the second factor (6 digits), when the account turned it on.
    #[serde(default)]
    totp: Option<String>,
}

pub(crate) fn cookie_value(headers: &HeaderMap) -> Option<String> {
    headers.get(header::COOKIE).and_then(|value| value.to_str().ok()).and_then(sessions::cookie_value)
}

/// The 403 of an `Origin` that is not the Hub's public origin (`origin_not_allowed`).
pub(crate) fn origin_not_allowed(sent: &str, origin: &PublicOrigin) -> Response {
    api_error(
        StatusCode::FORBIDDEN,
        "origin_not_allowed",
        &format!("Origin {sent} is not the Hub's public origin {} (--public-origin, DSH_HUB_PUBLIC_ORIGIN)", origin.url()),
        None,
    )
}

/// The Origin half of the boundary below: an `Origin` header, when sent, must be the public
/// origin. `Some(refusal)` otherwise. A GET that writes state (the prove challenge) takes this
/// half alone: the web client marks its POSTs with the header only. The relay takes it too, for
/// a relayed request that can change state (Q7 of the 2026-12-04 flow review).
pub(crate) fn origin_allowed(headers: &HeaderMap, origin: &PublicOrigin) -> Option<Response> {
    let Some(sent) = headers.get(header::ORIGIN).and_then(|value| value.to_str().ok()) else {
        return None;
    };
    if sent != origin.url() {
        return Some(origin_not_allowed(sent, origin));
    }
    None
}

/// The Origin boundary of a mutating route: `x-drc: 1` must be present, and an `Origin`
/// header, when sent, must be the public origin. `Some(refusal)` otherwise.
fn origin_check(headers: &HeaderMap, origin: &PublicOrigin) -> Option<Response> {
    let csrf = headers.get(CSRF_HEADER).and_then(|value| value.to_str().ok());
    if csrf != Some(CSRF_VALUE) {
        return Some(api_error(StatusCode::FORBIDDEN, "csrf_header_missing", "Mutating requests must carry the header x-drc: 1", None));
    }
    origin_allowed(headers, origin)
}

pub(crate) fn api_error(status: StatusCode, code: &str, message: &str, retry_after_ms: Option<u64>) -> Response {
    let mut body = json!({ "error": code, "message": message });
    if let Some(ms) = retry_after_ms {
        body["retryAfterMs"] = json!(ms);
    }
    let mut response = (status, Json(body)).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    if let Some(ms) = retry_after_ms {
        if let Ok(value) = header::HeaderValue::from_str(&ms.div_ceil(1000).to_string()) {
            headers.insert(header::RETRY_AFTER, value);
        }
    }
    response
}

/// The message of 403 `second_factor_required` on the Hub's own API (the tunnel's gate has
/// its own).
pub(crate) const SECOND_FACTOR_REQUIRED_MESSAGE: &str = "Turn on two-step sign-in or register a passkey first (Sign-in security, /security); machines and account management stay locked until then";

/// 403 `second_factor_required`: the owner's rule of 2026-12-03 (19:37, widened at 20:35), a
/// second factor on - two-step sign-in, or a passkey - before the account does anything else.
pub(crate) fn second_factor_required() -> Response {
    api_error(StatusCode::FORBIDDEN, "second_factor_required", SECOND_FACTOR_REQUIRED_MESSAGE, None)
}

/// The message of 403 `proof_required` at the grant revoke route (2026-12-03 21:10; the
/// tunnel's gate has its own).
pub(crate) const GRANT_REVOKE_PROOF_MESSAGE: &str = "Confirm it is you before giving up a machine";
pub(crate) const MACHINE_REVOKE_PROOF_MESSAGE: &str = "Confirm it is you before revoking a machine";
/// The same at the grant renew route (2026-12-03 21:10).
pub(crate) const RENEW_PROOF_MESSAGE: &str = "Confirm it is you before renewing a machine";
/// The same at the routes that change the account's factors or invite one (R1 of the
/// 2026-12-04 flow review): each would otherwise let a stolen cookie hand its thief a factor, so
/// each takes a single-use proof only ([`single_use_proof`]).
pub(crate) const INVITATION_PROOF_MESSAGE: &str = "Confirm it is you before inviting a passkey";
pub(crate) const TOTP_SETUP_PROOF_MESSAGE: &str = "Confirm it is you before adding an authenticator";
pub(crate) const TOTP_DISABLE_PROOF_MESSAGE: &str = "Confirm it is you before turning off two-step sign-in";
/// The same at the password change of the account itself and at every administrator action
/// (2026-12-05): a password or an account handed to someone else is a way in, so these take a
/// single-use proof as well.
pub(crate) const PASSWORD_PROOF_MESSAGE: &str = "Confirm it is you before changing your password";
pub(crate) const ADMIN_PROOF_MESSAGE: &str = "Confirm it is you before changing an account";
/// The same at the removal of a passkey (2026-12-06): a way in handed to a device goes away
/// only on its account's own word.
pub(crate) const PASSKEY_REMOVE_PROOF_MESSAGE: &str = "Confirm it is you before removing a passkey";

/// The fresh proof of the signed-in session `live` for a gated action of the Hub's own API (the
/// owner's rules of 2026-12-03 20:05 and 20:37): `Ok` with the session's hash when the device
/// is trusted from `peer` (2026-12-16: seven days, kept with the session's row, spent by
/// nothing), or when a single-use proof is live from `peer` that this call spends, else 403
/// `proof_required` with `message`. Call it after [`locked_session`]: the session and the
/// second-factor lock come first. The tunnel's enter route asks the same record.
fn fresh_proof(accounts: &Accounts, live: &sessions::LiveSession, headers: &HeaderMap, peer: IpAddr, now_ms: u64, message: &str) -> Result<[u8; 32], Response> {
    let hash = sessions::token_hash(&cookie_value(headers).unwrap_or_default());
    if live.trusted_until(peer, now_ms).is_some() || accounts.proofs().spend_single_use(&hash, peer, now_ms) {
        return Ok(hash);
    }
    log_info!("api refused reason=proof_required peer={peer}");
    Err(api_error(StatusCode::FORBIDDEN, "proof_required", message, None))
}

/// The same for the routes that change the account's factors or invite one (Q1 of the
/// 2026-12-04 flow review, single-use as the owner decided): only a single-use proof from `peer`
/// passes, and this call spends it; a trusted device does not cover handing out a factor.
fn single_use_proof(accounts: &Accounts, headers: &HeaderMap, peer: IpAddr, now_ms: u64, message: &str) -> Result<[u8; 32], Response> {
    let hash = sessions::token_hash(&cookie_value(headers).unwrap_or_default());
    if accounts.proofs().spend_single_use(&hash, peer, now_ms) {
        return Ok(hash);
    }
    log_info!("api refused reason=proof_required single_use=true peer={peer}");
    Err(api_error(StatusCode::FORBIDDEN, "proof_required", message, None))
}
/// The signed-in account of a request to a route that rule locks (invitations, passkeys,
/// machines, the password change, the administrator routes): the session as the route would resolve it (503 without an
/// account store, 401 without a cookie or with a dead one), then 403 `second_factor_required`
/// while the account has no second factor on (two-step sign-in off and no registered passkey).
/// The routes a locked account still needs (whoami, logout, the totp routes, login and the
/// passkey sign-in) do not come through here, so they resolve their session themselves; an
/// invitation used without a session is not an account's doing.
pub(crate) async fn locked_session(state: &AppState, headers: &HeaderMap) -> Result<(Arc<Accounts>, sessions::LiveSession), Response> {
    let Some(accounts) = state.accounts.clone() else {
        return Err(account_error(AccountError::Unavailable, &state.origin));
    };
    let Some(value) = cookie_value(headers) else {
        return Err(account_error(AccountError::BadCredentials, &state.origin));
    };
    let live = match accounts.whoami(&value).await {
        Ok(live) => live,
        Err(error) => return Err(account_error(error, &state.origin)),
    };
    if !live.second_factor_on() {
        log_info!("api refused account_id={} reason=second_factor_required", live.account_id);
        return Err(second_factor_required());
    }
    Ok((accounts, live))
}

pub(crate) fn account_error(error: AccountError, origin: &PublicOrigin) -> Response {
    let clear = matches!(error, AccountError::BadCredentials);
    let mut response = api_error(StatusCode::from_u16(error.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), error.code(), &error.message(), error.retry_after_ms());
    if clear {
        if let Ok(value) = header::HeaderValue::from_str(&sessions::clear_cookie(origin.cookie_secure())) {
            response.headers_mut().insert(header::SET_COOKIE, value);
        }
    }
    response
}

fn no_content(set_cookie: Option<String>) -> Response {
    let mut response = Response::builder()
        .status(StatusCode::NO_CONTENT)
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::empty())
        .expect("static 204 headers are valid");
    if let Some(set_cookie) = set_cookie {
        if let Ok(value) = header::HeaderValue::from_str(&set_cookie) {
            response.headers_mut().insert(header::SET_COOKIE, value);
        }
    }
    response
}

async fn login(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, request: Request) -> Response {
    // The binary serves with connection info (main.rs), so the extractor always succeeds;
    // the tests insert it by hand.
    let Some(accounts) = state.accounts.clone() else {
        return account_error(AccountError::Unavailable, &state.origin);
    };
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let body = match to_bytes(request.into_body(), MAX_LOGIN_BODY_BYTES).await {
        Ok(bytes) => bytes,
        Err(_) => return api_error(StatusCode::PAYLOAD_TOO_LARGE, "body_too_large", "The login body must be at most 4 KiB of JSON", None),
    };
    let Ok(body) = serde_json::from_slice::<LoginBody>(&body) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected JSON { account, password, keepSignedIn?, totp? }", None);
    };
    // The web client names no client or "web"; the token login of a plugin or a command line
    // left on 2026-12-05.
    if body.client.as_deref().is_some_and(|client| client != "web") {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "client must be \"web\": this Hub signs accounts in on the web only", None);
    }
    let client = headers.get(header::USER_AGENT).and_then(|value| value.to_str().ok());
    let ip = peer_ip(peer, &headers);
    let keep = body.keep_signed_in.unwrap_or(false);
    let result = accounts.login(ip, &body.account, &body.password, body.totp.as_deref(), keep, client).await;
    record_sign_in(&state, &accounts, ip, &body.account, "password", keep, &result).await;
    match result {
        // The session cookie, and a body without the token (the cookie is HttpOnly; the token
        // never reaches the page's script); the web client reads the account and the expiry.
        Ok(login) => {
            record_sign_in_proof(&state, &accounts, &login, ip);
            let mut response = Json(json!({ "account": login.account, "expiresAt": login.session.expires_at_ms })).into_response();
            if let Ok(value) = header::HeaderValue::from_str(&sessions::set_cookie(&login.cookie, login.session.lifetime, state.origin.cookie_secure())) {
                response.headers_mut().insert(header::SET_COOKIE, value);
            }
            response.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
            response
        }
        Err(error) => account_error(error, &state.origin),
    }
}

/// A sign-in that verified a second factor proves it for the new session from `ip`: one Open
/// within sixty seconds, nothing else ([`crate::proofs::Proofs::record_sign_in`]). A password
/// alone proves nothing.
fn record_sign_in_proof(state: &AppState, accounts: &Accounts, login: &crate::accounts::Login, ip: std::net::IpAddr) {
    if let Some(factor) = login.factor {
        accounts.proofs().record_sign_in(&login.session.token_hash, ip, state.hub.now_ms());
        log_info!("proof recorded account_id={} factor={factor} sign_in=true", login.account_id);
    }
}

/// The audit record of a password sign-in: `sign_in.ok`, or `sign_in.refused` with the refusal's
/// code. Not recorded: a rate-limited attempt (a flood would write a row each), the first step
/// of a two-step sign-in (`totp_required` asks for the code; nothing failed), a Hub too busy or
/// without its store to answer, and the name typed for an account that does not exist.
async fn record_sign_in(state: &AppState, accounts: &Accounts, ip: std::net::IpAddr, name: &str, method: &str, keep: bool, result: &Result<crate::accounts::Login, AccountError>) {
    let event = match result {
        Ok(login) => Event::new(kind::SIGN_IN_OK, Actor::Account(login.account_id)).subject(login.account_id).detail(sign_in_detail(method, keep)),
        Err(AccountError::RateLimited { .. } | AccountError::Busy { .. } | AccountError::TotpRequired | AccountError::Unavailable | AccountError::Database(_)) => return,
        Err(error) => {
            let known = machine_grants::account_id(accounts.pool(), name).await.ok().flatten();
            let event = Event::new(kind::SIGN_IN_REFUSED, Actor::Visitor).detail(json!({ "method": method, "reason": error.code() }));
            match known {
                Some(id) => event.subject(id),
                None => event,
            }
        }
    };
    record(state, event.ip(ip)).await;
}

async fn logout(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap) -> Response {
    let Some(accounts) = state.accounts.clone() else {
        return account_error(AccountError::Unavailable, &state.origin);
    };
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let Some(value) = cookie_value(&headers) else {
        return no_content(Some(sessions::clear_cookie(state.origin.cookie_secure())));
    };
    match accounts.logout(&value).await {
        Ok(ended) => {
            if let Some(account_id) = ended {
                record(&state, Event::new(kind::SIGN_OUT, Actor::Account(account_id)).subject(account_id).ip(peer_ip(peer, &headers))).await;
            }
            no_content(Some(sessions::clear_cookie(state.origin.cookie_secure())))
        }
        Err(error) => account_error(error, &state.origin),
    }
}

async fn whoami(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap) -> Response {
    let Some(accounts) = state.accounts.clone() else {
        return account_error(AccountError::Unavailable, &state.origin);
    };
    let Some(value) = cookie_value(&headers) else {
        return account_error(AccountError::BadCredentials, &state.origin);
    };
    // The request's address is kept as the session's latest one (2026-12-16).
    match accounts.whoami_from(&value, peer_ip(peer, &headers)).await {
        Ok(live) => {
            let second_factor_on = live.second_factor_on();
            let now = state.hub.now_ms();
            let ip = peer_ip(peer, &headers);
            let mut response = Json(json!({
                "account": live.account,
                "sessionExpiresAt": live.expires_at_ms,
                // The account manages the Hub's accounts (2026-12-05): the web shows its Users page.
                "admin": live.admin,
                // Two-step sign-in is on for the account: the Sign-in security page shows its state.
                "totpEnabled": live.totp_enabled,
                // The account's registered passkeys, and whether a second factor is on at all:
                // either one unlocks the account (the owner's rule of 2026-12-03 20:35).
                "passkeys": live.passkeys,
                "secondFactorOn": second_factor_on,
                // Whether this Hub can register and verify a passkey at all: off on an IP origin
                // (browsers refuse an IP literal as the relying party id), where the page offers
                // two-step sign-in alone and says a domain name turns passkeys on.
                "passkeysAvailable": accounts.passkeys().is_some(),
                // When the trust of this session ends, while it covers this request's IP
                // (2026-12-16: the remembered proof, "Trust this device", seven days): the page
                // may then skip the proof dialog before a machine enter, a machine removal or a
                // renewal. Else null - a single-use proof is reported to no one (the owner's
                // refinement of 2026-12-03 20:45).
                "rememberedProofUntil": live.trusted_until(ip, now),
                // When the proof the sign-in gave lapses, while it is live, unspent and asked from
                // the sign-in's IP: the page may then skip the proof dialog before one machine
                // enter (it covers nothing else). Else null (owner decision of 2026-12-15).
                "signInProofUntil": accounts.proofs().sign_in_until(&sessions::token_hash(&value), ip, now),
            }))
            .into_response();
            response.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
            response
        }
        Err(error) => account_error(error, &state.origin),
    }
}

/// `GET /api/v0/account/sessions` (2026-12-16): the signed-in account's live sessions - the
/// browser, the address of the sign-in, the latest address, when it was signed in and last used,
/// when it ends and when its trusted device's trust ends - for the account to tell them apart
/// and to end one of them. `current` names the row of the cookie that asked.
async fn own_sessions(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (accounts, live) = match locked_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let Some(value) = cookie_value(&headers) else {
        return account_error(AccountError::BadCredentials, &state.origin);
    };
    match accounts.own_sessions(live.account_id).await {
        Ok(sessions) => no_store(Json(json!({ "current": sessions::hex(&sessions::token_hash(&value)), "sessions": sessions })).into_response()),
        Err(error) => account_error(error, &state.origin),
    }
}

/// `DELETE /api/v0/account/sessions/{id}` (2026-12-16): the signed-in account ends another of
/// its live sessions - the browser that holds it is signed out at once, its machine pages and
/// streams with it - and a record is left in the audit trail. 204; 404 `not_found` for an id
/// that is none of this account's live sessions (another account's, already ended or unknown:
/// alike); 409 `current_session` for the asking session itself (signing out is its way out);
/// 400 `invalid_request` for an id that is not 64 hex characters. It takes no proof: it ends
/// access and hands out nothing, like the command line's `account revoke-session`.
async fn session_end(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let (accounts, live) = match locked_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let current = sessions::token_hash(&cookie_value(&headers).unwrap_or_default());
    let Some(target) = crate::accounts::decode_hex32(&id) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "The session id must be 64 hex characters", None);
    };
    if target == current {
        return api_error(StatusCode::CONFLICT, "current_session", "This is the current session: sign out to end it", None);
    }
    match accounts.revoke_own_session(live.account_id, &target).await {
        Ok(true) => {
            record(&state, Event::new(kind::SESSION_REVOKED, Actor::Account(live.account_id)).subject(live.account_id).ip(peer_ip(peer, &headers)).detail(json!({ "session": sessions::hex(&target[..8]) }))).await;
            no_content(None)
        }
        Ok(false) => api_error(StatusCode::NOT_FOUND, "not_found", "No live session of this account has that id", None),
        Err(error) => account_error(error, &state.origin),
    }
}

/// `DELETE /api/v0/account/sessions` (2026-12-16): the signed-in account ends every other of
/// its live sessions at once - one button for a lost phone - and the asking one stays. `{
/// ended }`, the number of them, and a record in the audit trail for each. It takes no proof,
/// as the end by its id does: it ends access and hands out nothing.
async fn sessions_end_others(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap) -> Response {
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let (accounts, live) = match locked_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let current = sessions::token_hash(&cookie_value(&headers).unwrap_or_default());
    match accounts.revoke_own_other_sessions(live.account_id, &current).await {
        Ok(ended) => {
            for hash in &ended {
                record(&state, Event::new(kind::SESSION_REVOKED, Actor::Account(live.account_id)).subject(live.account_id).ip(peer_ip(peer, &headers)).detail(json!({ "session": sessions::hex(&hash[..8]), "allOthers": true }))).await;
            }
            no_store(Json(json!({ "ended": ended.len() })).into_response())
        }
        Err(error) => account_error(error, &state.origin),
    }
}

#[derive(Deserialize)]
struct JoinBody {
    /// A label for the machine on the allowlist (optional, at most 256 characters).
    name: Option<String>,
    /// `read`, `operate` or `admin` (the default).
    /// Read and ignored: there are no permission levels (the owner's decision of 2026-12-03), so
    /// an older page that still sends one is answered, not refused.
    level: Option<String>,
}

/// `POST /api/v0/machines/join` (2026-12-03, owner decision: one command with a pasted link
/// instead of an administrator's grant command): a signed-in account with two-step sign-in
/// on issues a join ticket - 15 minutes, one use, hashed at rest - and gets its clear value
/// once, with the URL of the web page that hands it to the gate (`/add#ticket=...`)
/// and the `joinId` the machine list repeats on the pending row the take makes. There is no
/// matching code yet (Q5 of the 2026-12-04 flow review): it depends on the key that takes the
/// ticket, and the machine list shows it once one has.
async fn machines_join(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, request: Request) -> Response {
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let (accounts, live) = match locked_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let body = match json_body(request, MAX_LOGIN_BODY_BYTES).await {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Ok(body) = serde_json::from_value::<JoinBody>(body) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected JSON { name? }", None);
    };
    let name = body.name.map(|name| name.trim().to_owned()).filter(|name| !name.is_empty());
    if name.as_ref().is_some_and(|name| name.len() > proto::MAX_HELLO_FIELD_LEN || name.chars().any(char::is_control)) {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "name must be at most 256 characters on one line", None);
    }
    match machine_join::issue(accounts.pool(), live.account_id, name.as_deref(), state.hub.now_ms()).await {
        Ok(issued) => {
            log_info!("machine join ticket issued account_id={} level_sent={}", live.account_id, body.level.is_some());
            let detail = json!({ "expiresAtMs": issued.expires_at_ms, "name": name });
            record(&state, Event::new(kind::MACHINE_LINK_ISSUED, Actor::Account(live.account_id)).subject(live.account_id).ip(peer_ip(peer, &headers)).detail(detail)).await;
            no_store(Json(json!({ "ticket": issued.ticket, "url": machine_join::url(&state.origin.url(), &issued.ticket), "expiresAt": issued.expires_at_ms, "joinId": issued.join_id })).into_response())
        }
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, "internal", &e.to_string(), None),
    }
}


/// The body of `POST /api/v0/machines/join/confirm` and `/reject` (2026-12-03 21:10): the
/// pending join by its clear ticket (the Add page) or by the machine that took it (the machines
/// list knows the hash only) - exactly one of the two.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JoinTargetBody {
    ticket: Option<String>,
    machine_id: Option<String>,
}

impl JoinTargetBody {
    fn target(&self) -> Result<machine_join::Target<'_>, Response> {
        match (self.ticket.as_deref().map(str::trim).filter(|ticket| !ticket.is_empty()), self.machine_id.as_deref().map(str::trim).filter(|id| !id.is_empty())) {
            (Some(ticket), None) => Ok(machine_join::Target::Ticket(ticket)),
            (None, Some(id)) => Ok(machine_join::Target::Machine(id)),
            _ => Err(api_error(StatusCode::BAD_REQUEST, "invalid_request", "Name the join by ticket or by machineId, not both", None)),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JoinConfirmBody {
    #[serde(flatten)]
    target: JoinTargetBody,
    /// The six digits the plugin shows.
    match_code: Option<String>,
    /// 7, 30, 90 (the default), 365 or null (never).
    #[serde(default)]
    days: Option<Option<u32>>,
}

/// `POST /api/v0/machines/join/confirm` (owner decision of 2026-12-03 21:10: the server relays
/// only after the two sides were paired on the code): the issuing account, with a second
/// factor on, confirms the pending join - by ticket or by machine - with the code the plugin
/// shows, within 15 minutes of the take; the grant is written at the ticket's level with the
/// chosen lifetime (90 days unless `days` says otherwise), and the gate is told with the text
/// frame `machine-confirmed`. The refusals: 404 `join_not_found` (unknown, junk, or not
/// pending for this account), 409 `join_not_taken` (no machine took it yet), 409
/// `join_confirmed` (before), 409 `join_expired` (past the 15 minutes), 403 `match_code_wrong`
/// (not the code of the ticket and the key that took it, or that key is off the allowlist).
/// A wrong code is not counted: the code is the human's comparison, and whoever names the
/// ticket already holds the secret link.
async fn machines_join_confirm(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, request: Request) -> Response {
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let (accounts, live) = match locked_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let body = match json_body(request, MAX_LOGIN_BODY_BYTES).await {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Ok(body) = serde_json::from_value::<JoinConfirmBody>(body) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected JSON { ticket | machineId, matchCode, days? }", None);
    };
    let target = match body.target.target() {
        Ok(target) => target,
        Err(refusal) => return refusal,
    };
    let Some(code) = body.match_code.as_deref().map(str::trim).filter(|code| !code.is_empty()) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "matchCode is required", None);
    };
    let days = match body.days {
        None => Some(machine_grants::DEFAULT_DAYS),
        Some(days) => match days {
            None => None,
            Some(days) if machine_grants::LIFETIME_DAYS.contains(&days) => Some(days),
            Some(_) => return api_error(StatusCode::BAD_REQUEST, "invalid_request", "days must be 7, 30, 90, 365 or null", None),
        },
    };
    let now = state.hub.now_ms();
    let expires_at_ms = machine_grants::expires_after(days, now);
    match machine_join::confirm(accounts.pool(), live.account_id, target, code, expires_at_ms, now).await {
        Ok(confirmed) => {
            // The gate learns it over its tunnel; offline, it learns at its next tunnel-ready.
            let frame = tunnel::ConnectionMessage::MachineConfirmed { grant_expires_at_ms: confirmed.expires_at_ms.map(|ms| ms.max(0) as u64) };
            let told = state.hub.tunnels().send_text(&confirmed.machine_id, serde_json::to_string(&frame).expect("machine-confirmed serializes"));
            log_info!("machine join confirmed machine={} account_id={} expires_at_ms={} gate_told={told}", confirmed.machine_id, live.account_id, confirmed.expires_at_ms.map(|ms| ms.to_string()).unwrap_or_default());
            let event = Event::new(kind::MACHINE_CONFIRMED, Actor::Account(live.account_id)).subject(live.account_id).machine(&confirmed.machine_id).ip(peer_ip(peer, &headers));
            record(&state, event.detail(json!({ "expiresAtMs": confirmed.expires_at_ms }))).await;
            state.hub.tunnels().publish_presence(Some(accounts.pool()), &confirmed.machine_id, json!({ "t": "machine.confirmed", "machineId": confirmed.machine_id, "expiresAtMs": confirmed.expires_at_ms, "at": now })).await;
            no_store(Json(json!({ "machineId": confirmed.machine_id, "expiresAtMs": confirmed.expires_at_ms })).into_response())
        }
        Err(machine_join::ConfirmError::NotFound) => api_error(StatusCode::NOT_FOUND, "join_not_found", "No pending join of this account for that ticket or machine", None),
        Err(machine_join::ConfirmError::NotTaken) => api_error(StatusCode::CONFLICT, "join_not_taken", "No machine has joined with this ticket yet", None),
        Err(machine_join::ConfirmError::Confirmed) => api_error(StatusCode::CONFLICT, "join_confirmed", "This join was confirmed already", None),
        Err(machine_join::ConfirmError::Expired) => api_error(StatusCode::CONFLICT, "join_expired", "The 15 minutes after the machine joined are over: reject it and issue a new link", None),
        Err(machine_join::ConfirmError::WrongCode { machine_id }) => {
            // A wrong matching code is worth a record: it is the one check between a link that
            // leaked and a stranger's machine.
            let event = Event::new(kind::MACHINE_REJECTED, Actor::Account(live.account_id)).subject(live.account_id).machine(&machine_id).ip(peer_ip(peer, &headers));
            record(&state, event.detail(json!({ "reason": "match_code_wrong" }))).await;
            api_error(StatusCode::FORBIDDEN, "match_code_wrong", "The code is not the one the machine shows", None)
        }
        Err(machine_join::ConfirmError::Store(e)) => api_error(StatusCode::INTERNAL_SERVER_ERROR, "internal", &e.to_string(), None),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JoinRejectBody {
    #[serde(flatten)]
    target: JoinTargetBody,
}

/// `POST /api/v0/machines/join/reject`: the issuing account refuses the pending join (by
/// ticket or by machine). The ticket row goes (the link is dead) and the machine that took it
/// is removed - allowlist row, grants - and forgotten; its tunnel closes 1008
/// `join_rejected`. 200 `{ machineId }` (`null` when no machine had taken it).
async fn machines_join_reject(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, request: Request) -> Response {
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let (accounts, live) = match locked_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let body = match json_body(request, MAX_LOGIN_BODY_BYTES).await {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Ok(body) = serde_json::from_value::<JoinRejectBody>(body) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected JSON { ticket | machineId }", None);
    };
    let target = match body.target.target() {
        Ok(target) => target,
        Err(refusal) => return refusal,
    };
    match machine_join::reject(accounts.pool(), live.account_id, target).await {
        Ok(removed) => {
            // The name the machine announced goes with the registry entry: read it first, for the record.
            let announced = removed.machine_id.as_deref().and_then(|id| state.hub.tunnels().machine(id)).map(|info| info.name);
            if let Some(machine_id) = &removed.machine_id {
                forget_machine(&state, machine_id, tunnel::registry::CLOSE_JOIN_REJECTED);
            }
            log_info!("machine join rejected account_id={} machine={} allowlist_rows={} grant_rows={}", live.account_id, removed.machine_id.as_deref().unwrap_or("<not taken>"), removed.allowlist_rows, removed.grant_rows);
            let mut event = Event::new(kind::MACHINE_REJECTED, Actor::Account(live.account_id)).subject(live.account_id).ip(peer_ip(peer, &headers)).detail(json!({ "reason": "rejected" }));
            if let Some(machine_id) = &removed.machine_id {
                event = event.machine(machine_id).announced_name(announced);
            }
            record(&state, event).await;
            state.hub.tunnels().publish_presence_to(&[live.account_id], json!({ "t": "machine.rejected", "machineId": removed.machine_id, "at": state.hub.now_ms() }));
            no_store(Json(json!({ "machineId": removed.machine_id })).into_response())
        }
        Err(machine_join::ConfirmError::NotFound) => api_error(StatusCode::NOT_FOUND, "join_not_found", "No pending join of this account for that ticket or machine", None),
        Err(machine_join::ConfirmError::Store(e)) => api_error(StatusCode::INTERNAL_SERVER_ERROR, "internal", &e.to_string(), None),
        Err(_) => api_error(StatusCode::INTERNAL_SERVER_ERROR, "internal", "a refusal refuses", None),
    }
}

/// Forget `machine_id` in the registry (its streams end, its cookies name nothing) and close
/// its live tunnel with 1008 `why`; the registry keeps a machine that is gone from the store
/// no longer.
fn forget_machine(state: &AppState, machine_id: &str, why: &'static str) {
    if let Some(tx) = state.hub.tunnels().forget_machine(machine_id) {
        let _ = tx.try_send(tunnel::registry::ToGate::Close { why, reason: "removed" });
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RenewBody {
    /// 7, 30, 90, 365 or null (never); required.
    days: Option<u32>,
}

/// The owner's lifetime choices as a body names them: `days` must be one of them or null.
fn lifetime_days(days: Option<u32>) -> Result<Option<u32>, Response> {
    match days {
        None | Some(7 | 30 | 90 | 365) => Ok(days),
        Some(_) => Err(api_error(StatusCode::BAD_REQUEST, "invalid_request", "days must be 7, 30, 90, 365 or null", None)),
    }
}

/// `POST /api/v0/machines/{id}/renew { days }` (owner decision of 2026-12-03 21:10): the
/// account that holds the access - with a fresh proof of a second factor - gives it a new
/// lifetime: `days` from the later of now and the current expiry (an expired access starts over
/// from now), null for never. 200 `{ machineId, expiresAtMs }`. 404 `machine_not_found`
/// without a live access; 403 `access_revoked` for a revoked pair (nothing renews it: the
/// machine leaves and joins again). There is no level (the evening decision: any holder renews).
async fn machine_renew(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, headers: HeaderMap, request: Request) -> Response {
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let (accounts, live) = match locked_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    if let Err(refusal) = fresh_proof(&accounts, &live, &headers, peer_ip(peer, &headers), state.hub.now_ms(), RENEW_PROOF_MESSAGE) {
        return refusal;
    }
    let body = match json_body(request, MAX_LOGIN_BODY_BYTES).await {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Ok(body) = serde_json::from_value::<RenewBody>(body) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected JSON { days }", None);
    };
    let days = match lifetime_days(body.days) {
        Ok(days) => days,
        Err(refusal) => return refusal,
    };
    let machine_id = state.hub.tunnels().canonical(&id);
    let now = state.hub.now_ms();
    match machine_grants::lookup(accounts.pool(), &machine_id, live.account_id, now).await {
        Ok(machine_grants::Decision::Granted { .. } | machine_grants::Decision::Expired) => {}
        Ok(machine_grants::Decision::Revoked) => return api_error(StatusCode::FORBIDDEN, "access_revoked", "This account's access to the machine was revoked: the machine has to join again", None),
        Ok(machine_grants::Decision::None) => return api_error(StatusCode::NOT_FOUND, "machine_not_found", "This account holds no access to the machine", None),
        Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, "internal", &e.to_string(), None),
    }
    // The later of now and the current expiry: a renewal never shortens a live grant.
    let current_expiry = match machine_grants::newest_expiry(accounts.pool(), &machine_id, live.account_id).await {
        Ok(expiry) => expiry.filter(|expires| *expires > now as i64).map(|expires| expires as u64),
        Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, "internal", &e.to_string(), None),
    };
    let base = current_expiry.unwrap_or(now).max(now);
    let expires_at_ms = machine_grants::expires_after(days, base);
    match machine_grants::renew(accounts.pool(), &machine_id, live.account_id, expires_at_ms, Some("web")).await {
        Ok(Some(_)) => {
            log_info!("machine access renewed machine={machine_id} account_id={} expires_at_ms={} by=web", live.account_id, expires_at_ms.map(|ms| ms.to_string()).unwrap_or_default());
            let event = Event::new(kind::ACCESS_RENEWED, Actor::Account(live.account_id)).subject(live.account_id).machine(&machine_id).ip(peer_ip(peer, &headers));
            record(&state, event.detail(json!({ "expiresAtMs": expires_at_ms }))).await;
            state.hub.tunnels().bus().publish_text(live.account_id, json!({ "t": "presence.invalidate", "machineId": machine_id.clone(), "at": now }));
            no_store(Json(json!({ "machineId": machine_id, "expiresAtMs": expires_at_ms })).into_response())
        }
        Ok(None) => api_error(StatusCode::NOT_FOUND, "machine_not_found", "This account holds no access on the machine", None),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, "internal", &e.to_string(), None),
    }
}

/// `POST /api/v0/machines/{id}/grant/revoke` (2026-12-03 21:10, the web's way; mutual
/// revocation of the evening): the signed-in account - with a fresh proof of a second factor -
/// gives up its own access to the machine. The row stays as a tombstone, so the machine's
/// page, the enter route and the relay answer 403 `access_revoked` from now on (never
/// `forbidden`: the account knows it was thrown out) and nothing renews it; the account's live
/// streams on the machine close with `revoked`, and the machine's gate is told by the text
/// frame `access-revoked`. 204. 404 `machine_not_found` without a live access.
async fn machine_grant_revoke(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, headers: HeaderMap, request: Request) -> Response {
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let (accounts, live) = match locked_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    if let Err(refusal) = fresh_proof(&accounts, &live, &headers, crate::client_address::peer_ip(peer, &headers), state.hub.now_ms(), GRANT_REVOKE_PROOF_MESSAGE) {
        return refusal;
    }
    if let Err(refusal) = json_body(request, MAX_LOGIN_BODY_BYTES).await {
        return refusal;
    }
    let machine_id = state.hub.tunnels().canonical(&id);
    match machine_grants::lookup(accounts.pool(), &machine_id, live.account_id, state.hub.now_ms()).await {
        Ok(machine_grants::Decision::Granted { .. } | machine_grants::Decision::Expired) => {}
        Ok(machine_grants::Decision::Revoked | machine_grants::Decision::None) => return api_error(StatusCode::NOT_FOUND, "machine_not_found", "This account holds no access to the machine", None),
        Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, "internal", &e.to_string(), None),
    }
    match machine_grants::revoke(accounts.pool(), &machine_id, live.account_id, Some("web")).await {
        Ok(Some(_)) => {
            access_revoked(state.hub.tunnels(), &machine_id, live.account_id, &live.account, "web");
            record(&state, Event::new(kind::ACCESS_REVOKED, Actor::Account(live.account_id)).subject(live.account_id).machine(&machine_id).ip(peer_ip(peer, &headers))).await;
            state.hub.tunnels().revoke_presence(&machine_id, live.account_id, state.hub.now_ms());
            no_content(None)
        }
        Ok(None) => api_error(StatusCode::NOT_FOUND, "machine_not_found", "This account holds no access to the machine", None),
        Err(e) => api_error(StatusCode::INTERNAL_SERVER_ERROR, "internal", &e.to_string(), None),
    }
}

/// What every revocation of one account's access does on the Hub's side (mutual revocation,
/// the evening decision of 2026-12-03): the account's open streams to the machine close with
/// the close reason `revoked`, and the machine's live gate gets the text frame
/// `access-revoked` with the account's id and display name. `by` is the log's word.
pub(crate) fn access_revoked(tunnels: &tunnel::Tunnels, machine_id: &str, account_id: i64, account: &str, by: &str) {
    let (closed, told) = tunnels.revoke_access(machine_id, account_id, account, "access revoked");
    log_info!("machine access revoked machine={machine_id} account_id={account_id} streams_closed={closed} gate_told={told} by={by}");
}

/// `POST /api/v0/machines/{id}/revoke` (the evening decision of 2026-12-03: the Hub side of
/// mutual revocation): the signed-in account - with a fresh proof of a second factor - throws
/// the machine out: its device key leaves the allowlist, every access to it is deleted, its
/// machine cookies name nothing, its live streams close with `revoked`, and its tunnel (when
/// open) closes with 1008 `machine_revoked`, which the gate answers by forgetting its pin and
/// device key and exiting without a reconnect. Allowed to the account whose ticket registered
/// the machine and to any account that holds an access to it. 204. 404 `machine_not_found`
/// for a machine neither of the two knows (offline included).
async fn machine_revoke(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, headers: HeaderMap, request: Request) -> Response {
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let (accounts, live) = match locked_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    if let Err(refusal) = fresh_proof(&accounts, &live, &headers, crate::client_address::peer_ip(peer, &headers), state.hub.now_ms(), MACHINE_REVOKE_PROOF_MESSAGE) {
        return refusal;
    }
    if let Err(refusal) = json_body(request, MAX_LOGIN_BODY_BYTES).await {
        return refusal;
    }
    let machine_id = state.hub.tunnels().canonical(&id);
    // Who may throw the machine out: the account that registered it, or any holder.
    let row = match allowlist::lookup(accounts.pool(), &machine_id).await {
        Ok(row) => row,
        Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, "internal", &e.to_string(), None),
    };
    let decision = match machine_grants::lookup(accounts.pool(), &machine_id, live.account_id, state.hub.now_ms()).await {
        Ok(decision) => decision,
        Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, "internal", &e.to_string(), None),
    };
    // A machine the allowlist does not list (a grant written by the command line, a key that
    // left) is still the holder's to give up.
    let registrar = row.as_ref().is_some_and(|row| row.added_by.as_deref() == Some(live.account.as_str()));
    let holder = matches!(decision, machine_grants::Decision::Granted { .. } | machine_grants::Decision::Expired);
    if row.is_none() && matches!(decision, machine_grants::Decision::None) {
        return api_error(StatusCode::NOT_FOUND, "machine_not_found", "No such machine", None);
    }
    if !registrar && !holder {
        return api_error(StatusCode::FORBIDDEN, "forbidden", "Only the account that registered the machine or one holding an access to it may revoke it", None);
    }
    // The label goes with the allowlist row and the announced name with the registry: read both first.
    let label = row.as_ref().map(|row| row.label.clone());
    let announced = state.hub.tunnels().machine(&machine_id).map(|info| info.name);
    // The audience BEFORE the leave deletes the grants: every former holder hears of it.
    let audience = tunnel::registry::Tunnels::presence_audience(accounts.pool(), &machine_id).await;
    match machine_join::leave(accounts.pool(), &machine_id).await {
        Ok(removed) => log_info!("machine revoked machine={machine_id} allowlist_rows={} access_rows={}", removed.allowlist_rows, removed.grant_rows),
        Err(e) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, "internal", &e.to_string(), None),
    }
    // The registry forgets it (streams `revoked`, cookies ended) and its tunnel closes.
    if let Some(tx) = state.hub.tunnels().forget_machine(&machine_id) {
        let _ = tx.try_send(tunnel::ToGate::Close { why: tunnel::CLOSE_MACHINE_REVOKED, reason: "machine-revoked" });
    }
    log_info!("machine revoked machine={machine_id} by_account={} registrar={registrar} holder={holder}", live.account_id);
    let removed = Event::new(kind::MACHINE_REMOVED, Actor::Account(live.account_id)).machine_labelled(&machine_id, label.as_deref()).announced_name(announced);
    record(&state, removed.ip(peer_ip(peer, &headers))).await;
    state.hub.tunnels().publish_presence_to(&audience, json!({ "t": "machine.removed", "machineId": machine_id.clone(), "at": state.hub.now_ms() }));
    for account in &audience {
        state.hub.tunnels().bus().revoke_machine(*account, &machine_id);
    }
    no_content(None)
}

/// The browser's `User-Agent`, stored with a session as its client.
/// Write an audit record at the Hub's clock; nothing without the account store. A failure is
/// logged and counted by [`audit::record`], and the answer stays the action's.
pub(crate) async fn record(state: &AppState, event: Event) {
    if let Some(accounts) = state.accounts.as_ref() {
        let bus = state.hub.tunnels().bus();
        audit::record(accounts.pool(), state.hub.now_ms(), audit::named_by(&state.hub, event), Some(&bus)).await;
    }
}

/// The detail of a sign-in record.
fn sign_in_detail(method: &str, keep: bool) -> Value {
    json!({ "method": method, "keepSignedIn": keep })
}

fn user_agent(headers: &HeaderMap) -> Option<&str> {
    headers.get(header::USER_AGENT).and_then(|value| value.to_str().ok())
}

/// A JSON body of at most `limit` bytes, or the refusal.
async fn json_body(request: Request, limit: usize) -> Result<Value, Response> {
    let bytes = match to_bytes(request.into_body(), limit).await {
        Ok(bytes) => bytes,
        Err(_) => return Err(api_error(StatusCode::PAYLOAD_TOO_LARGE, "body_too_large", &format!("The body must be at most {} KiB of JSON", limit / 1024), None)),
    };
    serde_json::from_slice(&bytes).map_err(|_| api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected a JSON body", None))
}

fn no_store(mut response: Response) -> Response {
    response.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    response
}

/// The sign-in challenge (`navigator.credentials.get` takes `publicKey` of the answer).
/// No cookie: the challenge proves nothing by itself, and the state lives in memory.
async fn webauthn_options(State(state): State<AppState>) -> Response {
    let Some(accounts) = state.accounts.clone() else {
        return account_error(AccountError::Unavailable, &state.origin);
    };
    match accounts.sign_in_options().await {
        Ok(options) => no_store(Json(options).into_response()),
        Err(error) => account_error(error, &state.origin),
    }
}

#[derive(Deserialize)]
struct VerifyBody {
    /// The `PublicKeyCredential` the browser's `navigator.credentials.get` resolved to, with
    /// its ArrayBuffers as unpadded base64url.
    credential: Value,
    #[serde(rename = "keepSignedIn", default)]
    keep_signed_in: Option<bool>,
}

/// Verify an assertion; success sets the session cookie of a web login (12 hours, 30 days
/// with keepSignedIn). A refusal is 401 `passkey_refused` whatever the reason (the log has it).
async fn webauthn_verify(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, request: Request) -> Response {
    let Some(accounts) = state.accounts.clone() else {
        return account_error(AccountError::Unavailable, &state.origin);
    };
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let body = match json_body(request, MAX_CREDENTIAL_BODY_BYTES).await {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Ok(body) = serde_json::from_value::<VerifyBody>(body) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected JSON { credential, keepSignedIn? }", None);
    };
    let Ok(credential) = serde_json::from_value::<webauthn_rs::prelude::PublicKeyCredential>(body.credential) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "credential must be the PublicKeyCredential navigator.credentials.get resolved to (ArrayBuffers as unpadded base64url)", None);
    };
    let keep = body.keep_signed_in.unwrap_or(false);
    let result = accounts.sign_in_with_passkey(peer_ip(peer, &headers), &credential, keep, user_agent(&headers)).await;
    let ip = peer_ip(peer, &headers);
    match &result {
        Ok(login) => record(&state, Event::new(kind::SIGN_IN_OK, Actor::Account(login.account_id)).subject(login.account_id).ip(ip).detail(sign_in_detail("passkey", keep))).await,
        Err(AccountError::Busy { .. } | AccountError::Unavailable | AccountError::Database(_)) => {}
        Err(error) => {
            // The passkey names its account when it is a stored one.
            let owner = crate::passkeys::by_credential_id(accounts.pool(), credential.get_credential_id()).await.ok().flatten().map(|stored| stored.account_id);
            let mut event = Event::new(kind::SIGN_IN_REFUSED, Actor::Visitor).ip(ip).detail(json!({ "method": "passkey", "reason": error.code() }));
            if let Some(id) = owner {
                event = event.subject(id);
            }
            record(&state, event).await;
        }
    }
    match result {
        Ok(login) => {
            record_sign_in_proof(&state, &accounts, &login, ip);
            no_content(Some(sessions::set_cookie(&login.cookie, login.session.lifetime, state.origin.cookie_secure())))
        }
        Err(error) => account_error(error, &state.origin),
    }
}

#[derive(Deserialize)]
struct RegisterOptionsBody {
    account: String,
    invitation: String,
}

/// Creation options for a passkey of `account`; the invitation must be live (it is
/// consumed only by the finish).
async fn webauthn_register_options(State(state): State<AppState>, headers: HeaderMap, request: Request) -> Response {
    let Some(accounts) = state.accounts.clone() else {
        return account_error(AccountError::Unavailable, &state.origin);
    };
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let body = match json_body(request, MAX_LOGIN_BODY_BYTES).await {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Ok(body) = serde_json::from_value::<RegisterOptionsBody>(body) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected JSON { account, invitation }", None);
    };
    match accounts.register_options(&body.account, &body.invitation).await {
        Ok(options) => no_store(Json(options).into_response()),
        Err(error) => account_error(error, &state.origin),
    }
}

#[derive(Deserialize)]
struct RegisterBody {
    account: String,
    invitation: String,
    /// The name the account gives this passkey (shown on the Sign-in security page).
    name: String,
    /// The `RegisterPublicKeyCredential` the browser's `navigator.credentials.create` resolved
    /// to, with its ArrayBuffers as unpadded base64url.
    credential: Value,
}

/// Finish a registration: the invitation is consumed (once), the credential stored; 204.
async fn webauthn_register(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, request: Request) -> Response {
    let Some(accounts) = state.accounts.clone() else {
        return account_error(AccountError::Unavailable, &state.origin);
    };
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let body = match json_body(request, MAX_CREDENTIAL_BODY_BYTES).await {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Ok(body) = serde_json::from_value::<RegisterBody>(body) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected JSON { account, invitation, name, credential }", None);
    };
    let Ok(credential) = serde_json::from_value::<webauthn_rs::prelude::RegisterPublicKeyCredential>(body.credential) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "credential must be the PublicKeyCredential navigator.credentials.create resolved to (ArrayBuffers as unpadded base64url)", None);
    };
    match accounts.register(&body.account, &body.invitation, &body.name, &credential).await {
        Ok(stored) => {
            let event = Event::new(kind::INVITATION_USED, Actor::Account(stored.account_id)).subject(stored.account_id).ip(peer_ip(peer, &headers));
            record(&state, event.detail(json!({ "method": "passkey", "passkey": stored.name }))).await;
            Response::builder().status(StatusCode::NO_CONTENT).header(header::CACHE_CONTROL, "no-store").body(Body::empty()).expect("static 204 headers are valid")
        }
        Err(error) => account_error(error, &state.origin),
    }
}

#[derive(Deserialize)]
struct InvitationMethodBody {
    /// The method asked for; none is the one this Hub can use.
    #[serde(default)]
    method: Option<InvitationMethod>,
}

#[derive(Deserialize)]
struct InvitationLookUpBody {
    account: String,
    invitation: String,
}

/// What the two no-cookie invitation routes answer for an unknown or a disabled account: the
/// invitation's own refusal, as the login answers a bare 401 for an unknown name (nothing tells
/// which names exist).
fn invitation_refusal(state: &AppState, error: AccountError) -> Response {
    match error {
        AccountError::NotFound | AccountError::Disabled => account_error(AccountError::Passkey(PasskeyError::InvitationInvalid), &state.origin),
        error => account_error(error, &state.origin),
    }
}

/// `POST /api/v0/invitation` with `{ account, invitation }`: what a live invitation does and
/// until when, `{ method, expiresAt }`, for the page that opens a link (no cookie: the token is
/// the credential). The token is in the body, never in a query string: a proxy's access log
/// keeps request lines, and a password link still sets the account's password for as long as it
/// lives. 403 `invitation_invalid` when it is unknown, spent, expired, another account's, or the
/// account is unknown or disabled.
async fn live_invitation(State(state): State<AppState>, headers: HeaderMap, request: Request) -> Response {
    let Some(accounts) = state.accounts.clone() else {
        return account_error(AccountError::Unavailable, &state.origin);
    };
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let body = match json_body(request, MAX_LOGIN_BODY_BYTES).await {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Ok(body) = serde_json::from_value::<InvitationLookUpBody>(body) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected JSON { account, invitation }", None);
    };
    match accounts.live_invitation(&body.account, &body.invitation).await {
        Ok(Some(live)) => no_store(Json(json!({ "method": live.method, "expiresAt": live.expires_at_ms })).into_response()),
        Ok(None) => account_error(AccountError::Passkey(PasskeyError::InvitationInvalid), &state.origin),
        Err(error) => invitation_refusal(&state, error),
    }
}

#[derive(Deserialize)]
struct InvitationPasswordBody {
    account: String,
    invitation: String,
    password: String,
}

/// `POST /api/v0/invitation/password` with `{ account, invitation, password }`: the person
/// holding a password invitation sets the account's password at the link; 204. The invitation is
/// spent by it, so it answers once; 403 `invitation_invalid` when it is unknown, spent,
/// expired, another account's, a passkey one, or the account is unknown or disabled
/// ([`invitation_refusal`]). No cookie: the invitation is the credential, as with a passkey's
/// registration.
async fn invitation_password(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, request: Request) -> Response {
    let Some(accounts) = state.accounts.clone() else {
        return account_error(AccountError::Unavailable, &state.origin);
    };
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let body = match json_body(request, MAX_LOGIN_BODY_BYTES).await {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Ok(body) = serde_json::from_value::<InvitationPasswordBody>(body) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected JSON { account, invitation, password }", None);
    };
    match accounts.password_through_invitation(&body.account, &body.invitation, &body.password).await {
        Ok(summary) => {
            let event = Event::new(kind::INVITATION_USED, Actor::Account(summary.id)).subject(summary.id).ip(peer_ip(peer, &headers));
            record(&state, event.detail(json!({ "method": "password" }))).await;
            record(&state, Event::new(kind::ACCOUNT_PASSWORD, Actor::Account(summary.id)).subject(summary.id).ip(peer_ip(peer, &headers)).detail(json!({ "by": "invitation" }))).await;
            no_content(None)
        }
        Err(error) => invitation_refusal(&state, error),
    }
}

#[derive(Deserialize)]
struct InvitationBody {
    account: String,
}

/// A signed-in account issues an invitation for itself: the URL (with the token, shown
/// once) and its expiry; the token is stored hashed only. An invitation registers a passkey,
/// a factor that passes every gated action, so it asks for a fresh proof (R1 of the
/// 2026-12-04 flow review), checked after the request is known to be well formed and the
/// account's own, so a refused request spends no proof. The link registers a passkey, so a Hub
/// without passkeys answers 503 before the proof too (2026-12-06; the pending Minor of the
/// 2026-12-05 review).
async fn invitations(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, request: Request) -> Response {
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let (accounts, live) = match locked_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let body = match json_body(request, MAX_LOGIN_BODY_BYTES).await {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Ok(body) = serde_json::from_value::<InvitationBody>(body) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected JSON { account }", None);
    };
    if body.account != live.account {
        return api_error(StatusCode::FORBIDDEN, "not_your_account", "An invitation can be issued for the signed-in account only", None);
    }
    if accounts.passkeys().is_none() {
        return account_error(AccountError::Passkey(PasskeyError::Unavailable), &state.origin);
    }
    if let Err(refusal) = single_use_proof(&accounts, &headers, peer_ip(peer, &headers), state.hub.now_ms(), INVITATION_PROOF_MESSAGE) {
        return refusal;
    }
    // A signed-in account invites a passkey of its own; the method is the passkey one.
    match accounts.invite_with(&live.account, &format!("account:{}", live.account_id), InvitationMethod::Passkey).await {
        Ok(issued) => {
            let event = Event::new(kind::INVITATION_ISSUED, Actor::Account(live.account_id)).subject(live.account_id).ip(peer_ip(peer, &headers));
            record(&state, event.detail(json!({ "expiresAtMs": issued.invitation.expires_at_ms, "method": issued.invitation.method }))).await;
            no_store(Json(json!({ "account": live.account, "url": invitation_url(&state, &live.account, &issued.invitation), "expiresAt": issued.invitation.expires_at_ms, "method": "passkey" })).into_response())
        }
        Err(error) => account_error(error, &state.origin),
    }
}

/// The invitation URL the browser opens: the public origin and `/register` with the token and
/// the account in the fragment (never sent to the Hub with a request). The same for both methods:
/// the page asks the Hub what the link does ([`live_invitation`]).
pub fn invitation_url(state: &AppState, account: &str, invitation: &Invitation) -> String {
    format!("{}/register#invitation={}&account={account}", state.origin.url(), invitation.token)
}

/// The TOTP state of the signed-in account (never the secret): `{ enabled, pending }`.
async fn totp_status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(accounts) = state.accounts.clone() else {
        return account_error(AccountError::Unavailable, &state.origin);
    };
    let Some(value) = cookie_value(&headers) else {
        return account_error(AccountError::BadCredentials, &state.origin);
    };
    let live = match accounts.whoami(&value).await {
        Ok(live) => live,
        Err(error) => return account_error(error, &state.origin),
    };
    match accounts.totp_status(live.account_id).await {
        Ok(status) => no_store(Json(json!({ "enabled": status.enabled, "pending": status.pending })).into_response()),
        Err(error) => account_error(error, &state.origin),
    }
}

/// `POST /api/v0/totp/setup`: a fresh pending secret with its URI, answered once. While a
/// passkey is the account's factor and two-step sign-in is off, adding an authenticator asks for
/// a fresh proof of the passkey (R1 of the 2026-12-04 flow review): a stolen cookie must not add
/// its thief's authenticator. An account with no factor sets up its first one without a proof,
/// and setup while two-step sign-in is on stays 409 `totp_enabled` without spending one.
async fn totp_setup(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap) -> Response {
    let Some(accounts) = state.accounts.clone() else {
        return account_error(AccountError::Unavailable, &state.origin);
    };
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let Some(value) = cookie_value(&headers) else {
        return account_error(AccountError::BadCredentials, &state.origin);
    };
    let live = match accounts.whoami(&value).await {
        Ok(live) => live,
        Err(error) => return account_error(error, &state.origin),
    };
    if live.passkeys > 0 && !live.totp_enabled {
        if let Err(refusal) = single_use_proof(&accounts, &headers, peer_ip(peer, &headers), state.hub.now_ms(), TOTP_SETUP_PROOF_MESSAGE) {
            return refusal;
        }
    }
    match accounts.totp_setup(live.account_id).await {
        Ok(setup) => no_store(Json(json!({ "secret": setup.secret, "uri": setup.uri, "enabled": setup.enabled })).into_response()),
        Err(error) => account_error(error, &state.origin),
    }
}

#[derive(Deserialize)]
struct TotpVerifyBody {
    code: String,
}

/// `POST /api/v0/totp/verify` with `{ code }`: the first code of the pending secret turns
/// TOTP on.
async fn totp_verify(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, request: Request) -> Response {
    let Some(accounts) = state.accounts.clone() else {
        return account_error(AccountError::Unavailable, &state.origin);
    };
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let body = match to_bytes(request.into_body(), MAX_LOGIN_BODY_BYTES).await {
        Ok(bytes) => bytes,
        Err(_) => return api_error(StatusCode::PAYLOAD_TOO_LARGE, "body_too_large", "The body must be at most 4 KiB of JSON", None),
    };
    let Ok(body) = serde_json::from_slice::<TotpVerifyBody>(&body) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected JSON { code }", None);
    };
    let Some(value) = cookie_value(&headers) else {
        return account_error(AccountError::BadCredentials, &state.origin);
    };
    let live = match accounts.whoami(&value).await {
        Ok(live) => live,
        Err(error) => return account_error(error, &state.origin),
    };
    match accounts.totp_verify(live.account_id, &body.code).await {
        Ok(status) => {
            if status.enabled && !live.totp_enabled {
                record(&state, Event::new(kind::TOTP_ENABLED, Actor::Account(live.account_id)).subject(live.account_id).ip(peer_ip(peer, &headers))).await;
            }
            no_store(Json(json!({ "enabled": status.enabled, "pending": status.pending })).into_response())
        }
        Err(error) => account_error(error, &state.origin),
    }
}

/// `GET /api/v0/prove/options`: the challenge a passkey proof answers, for the signed-in
/// session - the account's passkeys are the allow-list, and the challenge is bound to this
/// session for five minutes and one use. 409 `no_passkey` when the account has none. A GET
/// that writes state, so it takes the Origin rule alone (the web client marks its POSTs only).
async fn prove_options(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(refusal) = origin_allowed(&headers, &state.origin) {
        return refusal;
    }
    let (accounts, live) = match locked_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let Some(value) = cookie_value(&headers) else {
        return account_error(AccountError::BadCredentials, &state.origin);
    };
    match accounts.prove_options(live.account_id, &sessions::token_hash(&value)).await {
        Ok(options) => no_store(Json(options).into_response()),
        Err(error) => account_error(error, &state.origin),
    }
}

#[derive(Deserialize)]
struct ProveBody {
    /// An authenticator code (6 digits) of the account's enabled secret.
    #[serde(default)]
    code: Option<String>,
    /// The `PublicKeyCredential` the browser's `navigator.credentials.get` resolved to for the
    /// challenge of `GET /api/v0/prove/options`, with its ArrayBuffers as unpadded base64url.
    #[serde(default)]
    assertion: Option<webauthn_rs::prelude::PublicKeyCredential>,
    /// Trust this device: the proof is remembered for seven days, every gated action, kept
    /// with the session's row (owner decision of 2026-12-16, which replaced the ten minutes of
    /// 2026-12-03 20:45). The default is a single-use proof for sixty seconds.
    #[serde(default)]
    remember: Option<bool>,
}

/// `POST /api/v0/prove` with `{ code }` or `{ assertion }` (the owner's design review of
/// 2026-12-03 20:05, widened at 20:35 and refined at 20:45): a fresh proof of a second factor
/// for this session, from this IP, that opening or removing a machine asks for (a single-use one
/// also covers a factor change, an invitation, a password change and an administrator action).
/// remembered: the device is trusted for seven days, every gated action; else single-use: sixty
/// seconds, spent by the next one. A code is verified like the login's; an assertion like the sign-in's (the
/// challenge of this session, unused; the credential the account's own). The answer carries
/// the time, how long the proof holds, whether it is remembered, and which factor proved.
async fn prove(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, request: Request) -> Response {
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let (accounts, live) = match locked_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let body = match json_body(request, MAX_CREDENTIAL_BODY_BYTES).await {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Ok(body) = serde_json::from_value::<ProveBody>(body) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected JSON { code } or { assertion }, with remember? - one factor at a time", None);
    };
    let Some(value) = cookie_value(&headers) else {
        return account_error(AccountError::BadCredentials, &state.origin);
    };
    let hash = sessions::token_hash(&value);
    let proved = match (body.code.as_deref(), body.assertion.as_ref()) {
        (Some(code), None) => accounts.totp_prove(peer_ip(peer, &headers), live.account_id, code).await.map(|()| "totp"),
        (None, Some(assertion)) => accounts.prove_with_passkey(live.account_id, &hash, assertion).await.map(|()| "passkey"),
        _ => return api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected JSON { code } or { assertion }, one of the two", None),
    };
    match proved {
        Ok(factor) => {
            let now = state.hub.now_ms();
            let ip = peer_ip(peer, &headers);
            if !body.remember.unwrap_or(false) {
                let until = accounts.proofs().record(&hash, ip, now);
                log_info!("proof recorded account_id={} factor={factor} remember=false", live.account_id);
                return no_store(Json(json!({ "provedAt": now, "validForMs": until - now, "remember": false, "factor": factor })).into_response());
            }
            // The device is trusted (2026-12-16): kept with the session's row, which the trust
            // carries on, so the cookie is sent again with that longer life.
            let (until, session_end) = match accounts.trust_device(&hash, ip).await {
                Ok(trusted) => trusted,
                Err(error) => return account_error(error, &state.origin),
            };
            log_info!("proof recorded account_id={} factor={factor} remember=true", live.account_id);
            let mut response = no_store(Json(json!({ "provedAt": now, "validForMs": until - now, "remember": true, "factor": factor })).into_response());
            if let Ok(cookie) = header::HeaderValue::from_str(&sessions::set_cookie_until(&value, session_end, now, state.origin.cookie_secure())) {
                response.headers_mut().insert(header::SET_COOKIE, cookie);
            }
            response
        }
        Err(error) => account_error(error, &state.origin),
    }
}
/// `POST /api/v0/totp/disable`: TOTP off, the secret and the last step forgotten. Turning an
/// enabled factor off asks for a fresh proof (R1 of the 2026-12-04 flow review); clearing a
/// pending secret that was never turned on does not.
async fn totp_disable(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap) -> Response {
    let Some(accounts) = state.accounts.clone() else {
        return account_error(AccountError::Unavailable, &state.origin);
    };
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let Some(value) = cookie_value(&headers) else {
        return account_error(AccountError::BadCredentials, &state.origin);
    };
    let live = match accounts.whoami(&value).await {
        Ok(live) => live,
        Err(error) => return account_error(error, &state.origin),
    };
    if live.totp_enabled {
        if let Err(refusal) = single_use_proof(&accounts, &headers, peer_ip(peer, &headers), state.hub.now_ms(), TOTP_DISABLE_PROOF_MESSAGE) {
            return refusal;
        }
    }
    match accounts.totp_disable(live.account_id).await {
        Ok(_) => {
            if live.totp_enabled {
                record(&state, Event::new(kind::TOTP_DISABLED, Actor::Account(live.account_id)).subject(live.account_id).ip(peer_ip(peer, &headers))).await;
            }
            Response::builder().status(StatusCode::NO_CONTENT).header(header::CACHE_CONTROL, "no-store").body(Body::empty()).expect("static 204 headers are valid")
        }
        Err(error) => account_error(error, &state.origin),
    }
}

/// `DELETE /api/v0/passkeys/{id}`: the signed-in account removes one of its passkeys after a
/// single-use proof (the rule of turning the authenticator off); 204, and a record in the audit
/// trail. A passkey of another account is 404; the last way to sign in stays, 409 `passkey_last`.
async fn passkey_remove(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<i64>, headers: HeaderMap) -> Response {
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let (accounts, live) = match locked_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    if let Err(refusal) = single_use_proof(&accounts, &headers, peer_ip(peer, &headers), state.hub.now_ms(), PASSKEY_REMOVE_PROOF_MESSAGE) {
        return refusal;
    }
    match accounts.remove_passkey(live.account_id, id).await {
        Ok(name) => {
            record(&state, Event::new(kind::PASSKEY_REMOVED, Actor::Account(live.account_id)).subject(live.account_id).ip(peer_ip(peer, &headers)).detail(json!({ "passkey": name }))).await;
            no_content(None)
        }
        Err(error) => account_error(error, &state.origin),
    }
}

/// The signed-in account's passkeys (the Sign-in security page).
async fn passkeys(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (accounts, live) = match locked_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    match accounts.passkeys_of(live.account_id).await {
        Ok(rows) => no_store(Json(json!({ "account": live.account, "passkeys": rows.iter().map(|row| row.summary()).collect::<Vec<_>>() })).into_response()),
        Err(error) => account_error(error, &state.origin),
    }
}

#[derive(Deserialize)]
struct PasswordBody {
    password: String,
}

/// `POST /api/v0/account/password` with `{ password }` (2026-12-05): the signed-in account sets
/// or changes its own password - at least 12 characters - with a single-use proof of its second
/// factor, checked after the body is known to be well formed so a refused request spends none.
/// The lockout resets and every other session of the account ends; this one stays. Answers
/// `{ otherSessionsEnded }`.
async fn change_password(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, request: Request) -> Response {
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let (accounts, live) = match locked_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let body = match json_body(request, MAX_LOGIN_BODY_BYTES).await {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Ok(body) = serde_json::from_value::<PasswordBody>(body) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected JSON { password }", None);
    };
    if let Some(problem) = crate::accounts::password_problem(&body.password) {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", problem, None);
    }
    let hash = match single_use_proof(&accounts, &headers, peer_ip(peer, &headers), state.hub.now_ms(), PASSWORD_PROOF_MESSAGE) {
        Ok(hash) => hash,
        Err(refusal) => return refusal,
    };
    match accounts.change_own_password(live.account_id, &hash, &body.password).await {
        Ok(ended) => {
            let event = Event::new(kind::ACCOUNT_PASSWORD, Actor::Account(live.account_id)).subject(live.account_id).ip(peer_ip(peer, &headers));
            record(&state, event.detail(json!({ "by": "self", "sessionsEnded": ended }))).await;
            no_store(Json(json!({ "otherSessionsEnded": ended })).into_response())
        }
        Err(error) => account_error(error, &state.origin),
    }
}

/// The administrator behind a request to an administrator route (2026-12-05): the session and
/// the second-factor lock as [`locked_session`], then 403 `admin_required` for an account that
/// is not one. Each route checks the Origin boundary before and the proof last.
async fn admin_session(state: &AppState, headers: &HeaderMap) -> Result<(Arc<Accounts>, sessions::LiveSession), Response> {
    let (accounts, live) = locked_session(state, headers).await?;
    if !live.admin {
        log_info!("api refused account_id={} reason=admin_required", live.account_id);
        return Err(api_error(StatusCode::FORBIDDEN, "admin_required", "Only an administrator manages accounts", None));
    }
    Ok((accounts, live))
}

/// The account an administrator route names, other than the administrator's own: 404
/// `account_not_found`, or 409 `own_account` (the account's own routes change it: Sign-in
/// security). Checked before the proof, so a refused request spends none.
async fn admin_target(accounts: &Accounts, live: &sessions::LiveSession, name: &str) -> Result<crate::accounts::AccountSummary, Response> {
    if name == live.account {
        return Err(api_error(StatusCode::CONFLICT, "own_account", "Change your own account on Sign-in security; another administrator manages it here", None));
    }
    match accounts.summary_of(name).await {
        Ok(summary) => Ok(summary),
        Err(AccountError::NotFound) => Err(api_error(StatusCode::NOT_FOUND, "account_not_found", "No such account", None)),
        Err(error) => Err(api_error(StatusCode::from_u16(error.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), error.code(), &error.message(), None)),
    }
}

/// An account as the Users page shows it: the summary and the machines only it reaches (what
/// deleting it removes).
async fn admin_view(accounts: &Accounts, summary: crate::accounts::AccountSummary) -> Result<Value, AccountError> {
    let machines = accounts.machines_only_of(summary.id).await?;
    let mut value = serde_json::to_value(&summary).map_err(|e| AccountError::Database(e.to_string()))?;
    value["machines"] = serde_json::to_value(&machines).map_err(|e| AccountError::Database(e.to_string()))?;
    Ok(value)
}

/// `GET /api/v0/admin/accounts`: every account, by id, with the machines only it reaches, and
/// whether this Hub can register passkeys.
async fn admin_accounts(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (accounts, _) = match admin_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let rows = match accounts.list().await {
        Ok(rows) => rows,
        Err(error) => return account_error(error, &state.origin),
    };
    let mut views = Vec::with_capacity(rows.len());
    for row in rows {
        match admin_view(&accounts, row).await {
            Ok(view) => views.push(view),
            Err(error) => return account_error(error, &state.origin),
        }
    }
    no_store(Json(json!({ "accounts": views, "passkeysAvailable": accounts.passkeys().is_some() })).into_response())
}

#[derive(Deserialize)]
struct CreateAccountBody {
    account: String,
    /// An initial password (at least 12 characters); without one the account signs in through
    /// its invitation's passkey, or a password set at a password link, or one the administrator
    /// sets later.
    #[serde(default)]
    password: Option<String>,
    /// What the invitation does: register a passkey, or let the person set the password at the
    /// link. None is the one this Hub can use ([`InvitationMethod::or_default`]).
    #[serde(default)]
    invitation: Option<InvitationMethod>,
}

/// `POST /api/v0/admin/accounts` with `{ account, password?, invitation? }`: a new account, with
/// an invitation (the URL answers once; a passkey one unless asked otherwise, and a password one
/// by default where the Hub has no passkeys) and the password when one is given. 409
/// `account_exists` for a name in use; 503 `passkeys_unavailable` for a passkey invitation asked
/// for on a Hub without passkeys, before the proof.
async fn admin_create_account(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, request: Request) -> Response {
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let (accounts, live) = match admin_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let body = match json_body(request, MAX_LOGIN_BODY_BYTES).await {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Ok(body) = serde_json::from_value::<CreateAccountBody>(body) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected JSON { account, password?, invitation? } with invitation passkey or password", None);
    };
    if !crate::accounts::valid_name(&body.account) {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "the account name must be 1-64 characters: letters, digits, '.', '_' or '-', starting with a letter or digit", None);
    }
    let password = body.password.filter(|password| !password.is_empty());
    if let Some(problem) = password.as_deref().and_then(crate::accounts::password_problem) {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", problem, None);
    }
    let passkeys = accounts.passkeys().is_some();
    let method = InvitationMethod::or_default(body.invitation, passkeys);
    if method == InvitationMethod::Passkey && !passkeys {
        return account_error(AccountError::Passkey(PasskeyError::Unavailable), &state.origin);
    }
    match accounts.summary_of(&body.account).await {
        Ok(_) => return account_error(AccountError::Exists, &state.origin),
        Err(AccountError::NotFound) => {}
        Err(error) => return account_error(error, &state.origin),
    }
    if let Err(refusal) = single_use_proof(&accounts, &headers, peer_ip(peer, &headers), state.hub.now_ms(), ADMIN_PROOF_MESSAGE) {
        return refusal;
    }
    let created = match accounts.add_with(&body.account, &format!("account:{}", live.account_id), method).await {
        Ok(created) => created,
        Err(error) => return account_error(error, &state.origin),
    };
    let mut summary = created.account;
    if let Some(password) = password {
        summary = match accounts.set_password(&body.account, &password).await {
            Ok(summary) => summary,
            Err(error) => return account_error(error, &state.origin),
        };
    }
    log_info!("admin created account account_id={} by_account={}", summary.id, live.account_id);
    let by = Actor::Account(live.account_id);
    let ip = peer_ip(peer, &headers);
    record(&state, Event::new(kind::ACCOUNT_CREATED, by.clone()).subject(summary.id).ip(ip).detail(json!({ "admin": summary.admin, "passwordSet": summary.has_password }))).await;
    record(&state, Event::new(kind::INVITATION_ISSUED, by).subject(summary.id).ip(ip).detail(json!({ "expiresAtMs": created.invitation.expires_at_ms, "method": method }))).await;
    let url = invitation_url(&state, &summary.name, &created.invitation);
    match admin_view(&accounts, summary).await {
        Ok(view) => no_store(Json(json!({ "account": view, "invitation": { "url": url, "expiresAt": created.invitation.expires_at_ms, "method": method } })).into_response()),
        Err(error) => account_error(error, &state.origin),
    }
}

/// `POST /api/v0/admin/accounts/{name}/password` with `{ password }`: overwrite another account's
/// password; its sessions end.
async fn admin_overwrite_password(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(name): Path<String>, headers: HeaderMap, request: Request) -> Response {
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let (accounts, live) = match admin_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let body = match json_body(request, MAX_LOGIN_BODY_BYTES).await {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Ok(body) = serde_json::from_value::<PasswordBody>(body) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected JSON { password }", None);
    };
    if let Some(problem) = crate::accounts::password_problem(&body.password) {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", problem, None);
    }
    if let Err(refusal) = admin_target(&accounts, &live, &name).await {
        return refusal;
    }
    if let Err(refusal) = single_use_proof(&accounts, &headers, peer_ip(peer, &headers), state.hub.now_ms(), ADMIN_PROOF_MESSAGE) {
        return refusal;
    }
    match accounts.overwrite_password(&name, &body.password).await {
        Ok(summary) => {
            log_info!("admin overwrote password account_id={} by_account={}", summary.id, live.account_id);
            record(&state, Event::new(kind::ACCOUNT_PASSWORD, Actor::Account(live.account_id)).subject(summary.id).ip(peer_ip(peer, &headers)).detail(json!({ "by": "administrator" }))).await;
            admin_answer(&accounts, summary, &state).await
        }
        Err(error) => account_error(error, &state.origin),
    }
}

/// `POST /api/v0/admin/accounts/{name}/second-factor/reset`: two-step sign-in off, every passkey
/// deleted, every session ended, for a person who lost their factor.
async fn admin_reset_second_factor(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(name): Path<String>, headers: HeaderMap, request: Request) -> Response {
    let (accounts, live, _) = match admin_preamble(&state, &headers, request, &name).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    if let Err(refusal) = single_use_proof(&accounts, &headers, peer_ip(peer, &headers), state.hub.now_ms(), ADMIN_PROOF_MESSAGE) {
        return refusal;
    }
    match accounts.reset_second_factor(&name).await {
        Ok(summary) => {
            log_info!("admin reset second factor account_id={} by_account={}", summary.id, live.account_id);
            record(&state, Event::new(kind::ACCOUNT_SECOND_FACTOR_RESET, Actor::Account(live.account_id)).subject(summary.id).ip(peer_ip(peer, &headers))).await;
            admin_answer(&accounts, summary, &state).await
        }
        Err(error) => account_error(error, &state.origin),
    }
}

/// `POST /api/v0/admin/accounts/{name}/invitation` with `{ method? }`: a new invitation for
/// the account (the URL answers once; 15 minutes) of the method asked for, or the one this Hub
/// can use: a passkey where the browsers make them, else a password. A disabled account is
/// refused 409 `account_disabled` and a passkey on a Hub without them 503
/// `passkeys_unavailable`, both before the proof.
async fn admin_invitation(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(name): Path<String>, headers: HeaderMap, request: Request) -> Response {
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let (accounts, live) = match admin_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let body = match json_body(request, MAX_LOGIN_BODY_BYTES).await {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Ok(body) = serde_json::from_value::<InvitationMethodBody>(body) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected JSON { method? } with method passkey or password", None);
    };
    let target = match admin_target(&accounts, &live, &name).await {
        Ok(target) => target,
        Err(refusal) => return refusal,
    };
    if target.disabled_at_ms.is_some() {
        return api_error(StatusCode::CONFLICT, "account_disabled", "This account is disabled: enable it before issuing an invitation", None);
    }
    let passkeys = accounts.passkeys().is_some();
    let method = InvitationMethod::or_default(body.method, passkeys);
    if method == InvitationMethod::Passkey && !passkeys {
        return account_error(AccountError::Passkey(PasskeyError::Unavailable), &state.origin);
    }
    if let Err(refusal) = single_use_proof(&accounts, &headers, peer_ip(peer, &headers), state.hub.now_ms(), ADMIN_PROOF_MESSAGE) {
        return refusal;
    }
    match accounts.invite_with(&name, &format!("account:{}", live.account_id), method).await {
        Ok(issued) => {
            let event = Event::new(kind::INVITATION_ISSUED, Actor::Account(live.account_id)).subject(issued.account.id).ip(peer_ip(peer, &headers));
            record(&state, event.detail(json!({ "expiresAtMs": issued.invitation.expires_at_ms, "method": issued.invitation.method }))).await;
            no_store(Json(json!({ "account": issued.account.name, "url": invitation_url(&state, &issued.account.name, &issued.invitation), "expiresAt": issued.invitation.expires_at_ms, "method": method })).into_response())
        }
        Err(error) => account_error(error, &state.origin),
    }
}

#[derive(Deserialize)]
struct AdminFlagBody {
    admin: bool,
}

/// `POST /api/v0/admin/accounts/{name}/admin` with `{ admin }`: make the account an
/// administrator or not.
async fn admin_set_admin(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(name): Path<String>, headers: HeaderMap, request: Request) -> Response {
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let (accounts, live) = match admin_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let body = match json_body(request, MAX_LOGIN_BODY_BYTES).await {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Ok(body) = serde_json::from_value::<AdminFlagBody>(body) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected JSON { admin: true | false }", None);
    };
    if let Err(refusal) = admin_target(&accounts, &live, &name).await {
        return refusal;
    }
    if let Err(refusal) = single_use_proof(&accounts, &headers, peer_ip(peer, &headers), state.hub.now_ms(), ADMIN_PROOF_MESSAGE) {
        return refusal;
    }
    match accounts.set_admin(&name, body.admin).await {
        Ok(summary) => {
            log_info!("admin set admin={} account_id={} by_account={}", body.admin, summary.id, live.account_id);
            record(&state, Event::new(kind::ACCOUNT_ADMIN, Actor::Account(live.account_id)).subject(summary.id).ip(peer_ip(peer, &headers)).detail(json!({ "admin": body.admin }))).await;
            admin_answer(&accounts, summary, &state).await
        }
        Err(error) => account_error(error, &state.origin),
    }
}

#[derive(Deserialize)]
struct DisabledFlagBody {
    disabled: bool,
}

/// `POST /api/v0/admin/accounts/{name}/disabled` with `{ disabled }`: disable the account (its
/// sessions end with their machine pages, its live invitations end, and it cannot sign in) or
/// enable it again.
async fn admin_set_disabled(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(name): Path<String>, headers: HeaderMap, request: Request) -> Response {
    if let Some(refusal) = origin_check(&headers, &state.origin) {
        return refusal;
    }
    let (accounts, live) = match admin_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let body = match json_body(request, MAX_LOGIN_BODY_BYTES).await {
        Ok(body) => body,
        Err(refusal) => return refusal,
    };
    let Ok(body) = serde_json::from_value::<DisabledFlagBody>(body) else {
        return api_error(StatusCode::BAD_REQUEST, "invalid_request", "Expected JSON { disabled: true | false }", None);
    };
    if let Err(refusal) = admin_target(&accounts, &live, &name).await {
        return refusal;
    }
    if let Err(refusal) = single_use_proof(&accounts, &headers, peer_ip(peer, &headers), state.hub.now_ms(), ADMIN_PROOF_MESSAGE) {
        return refusal;
    }
    match accounts.set_disabled(&name, body.disabled).await {
        Ok(summary) => {
            log_info!("admin set disabled={} account_id={} by_account={}", body.disabled, summary.id, live.account_id);
            let kind = if body.disabled { kind::ACCOUNT_DISABLED } else { kind::ACCOUNT_ENABLED };
            record(&state, Event::new(kind, Actor::Account(live.account_id)).subject(summary.id).ip(peer_ip(peer, &headers))).await;
            admin_answer(&accounts, summary, &state).await
        }
        Err(error) => account_error(error, &state.origin),
    }
}

/// `POST /api/v0/admin/accounts/{name}/delete`: delete the account with its sessions and the
/// machines only it reaches. Answers `{ deleted, machinesRemoved, sessionsEnded }`.
async fn admin_delete_account(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(name): Path<String>, headers: HeaderMap, request: Request) -> Response {
    let (accounts, live, _) = match admin_preamble(&state, &headers, request, &name).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    if let Err(refusal) = single_use_proof(&accounts, &headers, peer_ip(peer, &headers), state.hub.now_ms(), ADMIN_PROOF_MESSAGE) {
        return refusal;
    }
    match accounts.delete(&name).await {
        Ok(deleted) => {
            log_info!("admin deleted account account_id={} by_account={}", deleted.account_id, live.account_id);
            let detail = json!({ "machinesRemoved": deleted.machines, "sessionsEnded": deleted.sessions });
            record(&state, Event::new(kind::ACCOUNT_DELETED, Actor::Account(live.account_id)).subject_named(Some(deleted.account_id), &name).ip(peer_ip(peer, &headers)).detail(detail)).await;
            no_store(Json(json!({ "deleted": name, "machinesRemoved": deleted.machines, "sessionsEnded": deleted.sessions })).into_response())
        }
        Err(error) => account_error(error, &state.origin),
    }
}

/// The query of an activity list: `before` (the last id of the previous page), `limit` (1 to
/// 200, default 50) and, for an administrator, `account` (an account id: records it did or that
/// are about it), `machine` (a machine id) and `kind` (`invitations`, `accounts`, `pairing` or
/// `connections`). Values are plain (digits, a machine id, a group name): a value that is not
/// well formed is refused 400 `invalid_request`, an unknown name is ignored.
fn activity_query(uri: &Uri, admin: bool) -> Result<audit::Filter, Response> {
    let bad = |what: &str| api_error(StatusCode::BAD_REQUEST, "invalid_request", what, None);
    let mut filter = audit::Filter { limit: audit::PAGE_DEFAULT, ..Default::default() };
    for pair in uri.query().unwrap_or_default().split('&').filter(|pair| !pair.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        match name {
            "before" => filter.before = Some(value.parse::<i64>().ok().filter(|id| *id > 0).ok_or_else(|| bad("before must be a record id"))?),
            "limit" => filter.limit = value.parse::<i64>().ok().filter(|limit| (1..=audit::PAGE_MAX).contains(limit)).ok_or_else(|| bad("limit must be 1 to 200"))?,
            "account" if admin => filter.account = Some(value.parse::<i64>().ok().filter(|id| *id > 0).ok_or_else(|| bad("account must be an account id"))?),
            "machine" if admin => {
                machine_grants::check_machine_id(value).map_err(|problem| bad(&problem))?;
                filter.machine = Some(value.to_owned());
            }
            "kind" if admin => filter.kinds = Some(audit::group_kinds(value).ok_or_else(|| bad("kind must be invitations, accounts, pairing or connections"))?),
            _ => {}
        }
    }
    Ok(filter)
}

/// `GET /api/v0/admin/activity`: every audit record, newest first (owner decision of 2026-12-05:
/// an administrator sees everything). Answers `{ events, next }`; `next` is the `before` of the
/// next page, `null` on the last.
async fn admin_activity(State(state): State<AppState>, headers: HeaderMap, uri: Uri) -> Response {
    let (accounts, _) = match admin_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let filter = match activity_query(&uri, true) {
        Ok(filter) => filter,
        Err(refusal) => return refusal,
    };
    match audit::list_all(accounts.pool(), &filter).await {
        Ok(page) => no_store(Json(page).into_response()),
        Err(e) => account_error(AccountError::Database(e.to_string()), &state.origin),
    }
}


/// `GET /api/v0/admin/traffic`: the cumulative per-account x machine byte totals (the design
/// `docs/designs/hub-traffic-2026-12-07.md`), joined with account and machine names, with
/// per-account and per-machine rollups. `total` is the wire bytes of both hops (browser wire
/// in/out + tunnel in/out); the original bytes show the compression saving beside it.
async fn admin_traffic(State(state): State<AppState>, headers: HeaderMap, uri: Uri) -> Response {
    let (accounts, _) = match admin_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let (period, tz_offset) = match traffic_query(&uri) {
        Ok(query) => query,
        Err(refusal) => return refusal,
    };
    let account_names: HashMap<i64, String> = match accounts.list().await {
        Ok(list) => list.into_iter().map(|a| (a.id, a.name)).collect(),
        Err(error) => return account_error(error, &state.origin),
    };
    let machine_names = crate::machine_names::names(accounts.pool()).await.unwrap_or_else(|e| {
        log_warn!("traffic machine names unavailable error=\"{e}\"");
        HashMap::new()
    });
    let rows = state.hub.tunnels().traffic().snapshot();
    let mut views = Vec::with_capacity(rows.len());
    let mut by_account: HashMap<i64, [u64; 6]> = HashMap::new();
    let mut by_machine: HashMap<String, [u64; 6]> = HashMap::new();
    for row in &rows {
        let v = row.values;
        let mut view = traffic_counters(v);
        view["accountId"] = json!(row.account_id);
        view["accountName"] = json!(account_names.get(&row.account_id).cloned().unwrap_or_else(|| row.account_id.to_string()));
        view["machineId"] = json!(row.machine_id);
        view["machineName"] = json!(machine_names.get(&row.machine_id).cloned().unwrap_or_else(|| row.machine_id.clone()));
        views.push(view);
        let a = by_account.entry(row.account_id).or_insert([0; 6]);
        let m = by_machine.entry(row.machine_id.clone()).or_insert([0; 6]);
        for i in 0..6 {
            a[i] += v[i];
            m[i] += v[i];
        }
    }
    let mut account_rows: Vec<Value> = by_account
        .iter()
        .map(|(id, v)| {
            let mut o = traffic_counters(*v);
            o["accountId"] = json!(id);
            o["accountName"] = json!(account_names.get(id).cloned().unwrap_or_else(|| id.to_string()));
            o
        })
        .collect();
    account_rows.sort_by_key(|o| o["accountId"].as_i64().unwrap_or(0));
    let mut machine_rows: Vec<Value> = by_machine
        .iter()
        .map(|(id, v)| {
            let mut o = traffic_counters(*v);
            o["machineId"] = json!(id);
            o["machineName"] = json!(machine_names.get(id).cloned().unwrap_or_else(|| id.clone()));
            o
        })
        .collect();
    machine_rows.sort_by(|a, b| a["machineId"].as_str().unwrap_or("").cmp(b["machineId"].as_str().unwrap_or("")));
    // Backward compatible: the rows and rollups stay; the period summary, local sums and trend
    // are added beside them (docs/designs/hub-event-bus-2026-12-07.md, section 6, T7).
    let aggregation = match crate::traffic_store::aggregate(accounts.pool(), None, period, tz_offset, state.hub.now_ms()).await {
        Ok(aggregation) => aggregation,
        Err(e) => return account_error(AccountError::Database(e.to_string()), &state.origin),
    };
    let mut body = json!({ "rows": views, "byAccount": account_rows, "byMachine": machine_rows });
    if let Value::Object(fields) = serde_json::to_value(&aggregation).unwrap_or(Value::Null) {
        for (name, value) in fields {
            body[name] = value;
        }
    }
    no_store(Json(body).into_response())
}

/// The period and tzOffset of a traffic pull route: period today|month|all (default all),
/// tzOffset minutes east of UTC (default 0, validated). The account is never a query parameter -
/// the member route binds it from the session, the admin route sums every account.
fn traffic_query(uri: &Uri) -> Result<(crate::traffic_store::Period, i64), Response> {
    let bad = |what: &str| api_error(StatusCode::BAD_REQUEST, "invalid_request", what, None);
    let mut period = crate::traffic_store::Period::All;
    let mut tz_offset = 0i64;
    for pair in uri.query().unwrap_or_default().split('&').filter(|pair| !pair.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        match name {
            "period" => period = crate::traffic_store::Period::parse(value).ok_or_else(|| bad("period must be today, month or all"))?,
            "tzOffset" => {
                let minutes = value.parse::<i64>().map_err(|_| bad("tzOffset must be minutes east of UTC"))?;
                tz_offset = crate::traffic_store::validate_tz_offset(minutes).map_err(|problem| bad(&problem))?;
            }
            _ => {}
        }
    }
    Ok((period, tz_offset))
}

/// `GET /api/v0/account/traffic`: the signed-in account's OWN traffic - the selected period's
/// summary, the local today/month/lifetime sums, the 24h/30d trend and its per-machine cumulative
/// rows. The account id is bound from the session only (a forged accountId query is ignored): a
/// member reads its own counters and nobody else's (T7, the member half of the traffic monitor).
async fn account_traffic(State(state): State<AppState>, headers: HeaderMap, uri: Uri) -> Response {
    let (accounts, live) = match locked_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let (period, tz_offset) = match traffic_query(&uri) {
        Ok(query) => query,
        Err(refusal) => return refusal,
    };
    let aggregation = match crate::traffic_store::aggregate(accounts.pool(), Some(live.account_id), period, tz_offset, state.hub.now_ms()).await {
        Ok(aggregation) => aggregation,
        Err(e) => return account_error(AccountError::Database(e.to_string()), &state.origin),
    };
    let machine_names = crate::machine_names::names(accounts.pool()).await.unwrap_or_default();
    let rows: Vec<Value> = state.hub.tunnels().traffic().snapshot().into_iter().filter(|row| row.account_id == live.account_id).map(|row| {
        let mut view = traffic_counters(row.values);
        view["machineId"] = json!(row.machine_id);
        view["machineName"] = json!(machine_names.get(&row.machine_id).cloned().unwrap_or_else(|| row.machine_id.clone()));
        view
    }).collect();
    let mut body = serde_json::to_value(&aggregation).unwrap_or(Value::Null);
    body["rows"] = json!(rows);
    no_store(Json(body).into_response())
}

/// The six traffic counters and their wire total as JSON fields (shared by rows and rollups).
fn traffic_counters(v: [u64; 6]) -> Value {
    json!({
        "browserWireIn": v[0], "browserWireOut": v[1],
        "browserOrigIn": v[2], "browserOrigOut": v[3],
        "tunnelIn": v[4], "tunnelOut": v[5],
        "total": v[0] + v[1] + v[4] + v[5],
    })
}

/// `GET /api/v0/account/activity`: the signed-in account's own records (owner decision of
/// 2026-12-05: a member sees its own and nobody else's): what it did, what was done to it, and
/// the online and offline records of the machines it holds an access to. An address shows only
/// where the account acted itself or where a visitor tried it.
async fn own_activity(State(state): State<AppState>, headers: HeaderMap, uri: Uri) -> Response {
    let (accounts, live) = match locked_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    let filter = match activity_query(&uri, false) {
        Ok(filter) => filter,
        Err(refusal) => return refusal,
    };
    match audit::list_own(accounts.pool(), live.account_id, filter.before, filter.limit).await {
        Ok(page) => no_store(Json(page).into_response()),
        Err(e) => account_error(AccountError::Database(e.to_string()), &state.origin),
    }
}

/// The common head of an administrator route without a body of its own: the Origin boundary,
/// the administrator, a body of at most 4 KiB (read and dropped: the web client sends `{}`) and
/// the target account, which it answers with.
async fn admin_preamble(state: &AppState, headers: &HeaderMap, request: Request, name: &str) -> Result<(Arc<Accounts>, sessions::LiveSession, crate::accounts::AccountSummary), Response> {
    if let Some(refusal) = origin_check(headers, &state.origin) {
        return Err(refusal);
    }
    let (accounts, live) = admin_session(state, headers).await?;
    json_body(request, MAX_LOGIN_BODY_BYTES).await?;
    let target = admin_target(&accounts, &live, name).await?;
    Ok((accounts, live, target))
}

/// The answer of an administrator route that changed an account: the account as the Users page
/// shows it.
async fn admin_answer(accounts: &Accounts, summary: crate::accounts::AccountSummary, state: &AppState) -> Response {
    match admin_view(accounts, summary).await {
        Ok(view) => no_store(Json(json!({ "account": view })).into_response()),
        Err(error) => account_error(error, &state.origin),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_origin_parses_http_and_https_with_and_without_port() {
        let plain = PublicOrigin::parse("http://127.0.0.1:50590").unwrap();
        assert_eq!((plain.secure, plain.host.as_str(), plain.port), (false, "127.0.0.1", Some(50590)));
        assert_eq!(plain.url(), "http://127.0.0.1:50590");
        assert_eq!(plain.ws_origins(), "ws://127.0.0.1:50590 wss://127.0.0.1:50590");
        assert!(!plain.cookie_secure());
        let tls = PublicOrigin::parse("https://hub.example.com").unwrap();
        assert_eq!(tls.url(), "https://hub.example.com");
        assert_eq!(tls.ws_origins(), "ws://hub.example.com wss://hub.example.com");
        assert!(tls.cookie_secure());
        let v6 = PublicOrigin::parse("http://[::1]:50590").unwrap();
        assert_eq!((v6.host.as_str(), v6.port), ("::1", Some(50590)));
        assert_eq!(v6.url(), "http://[::1]:50590", "an IPv6 literal keeps its brackets");
        assert_eq!(v6.ws_origins(), "ws://[::1]:50590 wss://[::1]:50590");
        for bad in ["127.0.0.1:50590", "ftp://h", "http://", "http://u:p@h", "http://h/x", "http://h:99999", "http://h:?q", "http://[::1", "http://[::1]50590"] {
            assert!(PublicOrigin::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn mutating_routes_need_the_header_and_an_allowed_origin() {
        let origin = PublicOrigin::parse("http://127.0.0.1:50590").unwrap();
        let mut headers = HeaderMap::new();
        let refusal = origin_check(&headers, &origin).unwrap();
        assert_eq!(refusal.status(), StatusCode::FORBIDDEN);
        assert_eq!(refusal.headers().get("cache-control").unwrap(), "no-store");
        headers.insert(CSRF_HEADER, header::HeaderValue::from_static("1"));
        assert!(origin_check(&headers, &origin).is_none(), "no Origin header: allowed (same-origin tools)");
        headers.insert(header::ORIGIN, header::HeaderValue::from_static("http://127.0.0.1:50590"));
        assert!(origin_check(&headers, &origin).is_none());
        headers.insert(header::ORIGIN, header::HeaderValue::from_static("http://evil.example"));
        let refusal = origin_check(&headers, &origin).unwrap();
        assert_eq!(refusal.status(), StatusCode::FORBIDDEN);
        headers.insert(CSRF_HEADER, header::HeaderValue::from_static("0"));
        assert!(origin_check(&headers, &origin).is_some());
    }

}
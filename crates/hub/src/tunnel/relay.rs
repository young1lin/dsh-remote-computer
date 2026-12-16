//! The browser side of page-tunnel/0: the path routing, the checks every relayed request
//! passes, and HTTP and WebSocket streams.
//!
//! A request under `/m/<machine-id>/` is relayed (the final plan of 2026-12-03: routing is by
//! path on the Hub's own origin, so it works on an IP address without a domain name). The Hub
//! strips `/m/<machine-id>` and gives DSH the rest, path and query; nothing under `/m/` is the
//! Hub's own, so `/m/<id>/api/v0/login` and the `..` and `%2e%2e` forms are DSH's paths.
//! `GET /m/<machine-id>` without the slash is 308 to `/m/<machine-id>/` (the page's relative
//! URLs need it). In order: the machine cookie (the Hub's session it names, the device, the
//! client address), the account's access to the machine (a revoked pair is `access_revoked`,
//! an expired one `grant_expired`; there are no levels), and the machine being online; else 401 `unauthenticated`, 403 `forbidden` /
//! `access_revoked` / `grant_expired` or 503 `machine_offline`.
//!
//! Those refusals are JSON for the page's own requests. A page navigation (`Sec-Fetch-Mode:
//! navigate`, or a GET that accepts `text/html` from a browser that sends no fetch metadata)
//! that the Hub refuses on its own behalf is 303 to `/machines?machine=<id>&reason=<code>`
//! instead (Q8 of the 2026-12-04 flow review), so a reload after a Hub restart, an address
//! change or an expiry lands on the machine list with the reason, not on a JSON body. What DSH
//! answers is never touched: only a [`refused`] answer, which carries a [`HubRefusal`], turns.
//!
//! An HTTP request becomes `open` (method, path and query, headers minus cookie and
//! hop-by-hop), its body as `data` frames until `end`; the gate's `head` becomes the response
//! status and headers (`set-cookie` and hop-by-hop dropped, `content-length` kept when present,
//! `transfer-encoding` dropped and the Hub re-chunks), `data` and `end` stream the body, and
//! `close` destroys it (the browser sees a truncated answer, never a second status line). A
//! WebSocket upgrade is an `open` carrying the browser's `upgrade: websocket` header and
//! handshake headers; a `head` of 101 completes the browser's upgrade and every WebSocket
//! message is then one `data` frame with the text bit, both directions; `close` ends both. A
//! message of the gate's larger than one frame arrives as `data-more` pieces closed by a `data`
//! frame (2026-12-07): the Hub joins them and the browser gets the whole as one message, text
//! or binary by the final frame's text bit; the Hub sends no pieces (a browser's message is
//! bounded by one data frame). The browser's socket is the Hub's own ([`super::ws`]): it
//! negotiates `permessage-deflate` with the browser and compresses the joined whole message
//! (2026-12-07, the record `docs/implement/hub-ws-deflate-2026-12-07.md`); DSH's own extensions
//! never pass, and the caps keep counting the original bytes.
//!
//! Credit in both directions: the Hub never sends beyond its credit (a request body waits for
//! the gate's `credit` frames) and grants the gate more as its data arrives.
//!
//! The Hub adds none of its own headers to a relayed answer: the DSH page brings its own types
//! and policy, and what DSH answered is what the browser gets. Nothing here logs a query
//! string: the browser's first page load carries the DSH launch token in one.

use std::future::poll_fn;
use std::sync::atomic::Ordering;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use std::net::{IpAddr, SocketAddr};

use axum::{
    body::{Body, BodyDataStream},
    extract::{ConnectInfo, Request, State},
    http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Json, Response},
};
use bytes::Bytes;
use futures_util::Stream;
use hyper::upgrade::{OnUpgrade, Upgraded};
use hyper_util::rt::TokioIo;
use tokio::io::{ReadHalf, WriteHalf};
use std::borrow::Cow;
use page_tunnel::{CloseCode, CloseReason, Frame, FrameType, OpenRequest, ResponseHead, StreamId};
use serde::Serialize;
use serde_json::json;
use tokio::sync::mpsc;
use tokio::time;

use super::registry::{GateSender, SendCredit, StreamEnds, StreamEvent, StreamHandle, StreamKind, StreamOver, StreamOwner, ToGate, Tunnels};
use super::ws::{self, WsConfig, WsError, WsEvent, WsReader, WsWriter};
use super::{decode_path_segment, enter, machine_of_path, MACHINE_PATH_PREFIX};
use crate::accounts::{AccountError, Accounts};
use crate::client_address::client_ip;
use crate::machine_grants::{self, Decision};
use crate::machine_join;
use crate::router::{account_error, cookie_value, origin_allowed, AppState};
use crate::sessions;
use crate::traffic::Counters;
use crate::{log_info, log_warn};

/// Request headers that never cross the Hub: the browser's cookies (the session is proven
/// here, and DSH's official cookie is the gate's to mint) and the hop-by-hop set of RFC 9110
/// section 7.6.1, except `upgrade`, which names a WebSocket.
const DROPPED_REQUEST_HEADERS: [&str; 8] = ["cookie", "connection", "keep-alive", "proxy-authenticate", "proxy-authorization", "te", "trailer", "transfer-encoding"];
/// Response headers the Hub drops: `set-cookie` (the contract) and the whole hop-by-hop set
/// (the Hub's own upgrade answer carries `upgrade` and `connection` itself).
const DROPPED_RESPONSE_HEADERS: [&str; 9] = ["set-cookie", "connection", "keep-alive", "proxy-authenticate", "proxy-authorization", "te", "trailer", "transfer-encoding", "upgrade"];

/// Whether a request is relayed: its path is under `/m/` ([`super::machine_of_path`]).
pub fn relays(path: &str) -> bool {
    machine_of_path(path).is_some()
}

/// The machine a relayed path names (the canonical id), or the refusal: a segment that does
/// not decode, or names a shape no machine id has, is not a machine (404, and DSH never sees it).
fn machine_label(state: &AppState, segment: &str) -> Result<String, Response> {
    let Some(raw) = decode_path_segment(segment) else {
        return Err(refused(StatusCode::NOT_FOUND, "not_a_machine", "No such machine"));
    };
    if machine_grants::check_machine_id(&raw).is_err() {
        return Err(refused(StatusCode::NOT_FOUND, "not_a_machine", "No such machine"));
    }
    Ok(state.hub.tunnels().canonical(&raw))
}

/// The socket address the request came from, as the listener saw it (the binary serves with
/// connection info; a test that inserts none has no peer).
fn socket_peer(parts: &axum::http::request::Parts) -> Option<SocketAddr> {
    parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|ConnectInfo(peer)| *peer)
}

/// Relay one request under `/m/<machine-id>/`: HTTP, or a WebSocket upgrade. A navigation the
/// Hub refuses goes to the machine list ([`to_machine_list`]).
pub async fn relay(State(state): State<AppState>, request: Request) -> Response {
    let navigation = is_navigation(request.method(), request.headers());
    let path = request.uri().path().to_owned();
    let response = relay_request(state.clone(), request).await;
    if !navigation {
        return response;
    }
    // The machine is named again from the path: a path that names none keeps its 404.
    match machine_of_path(&path).map(|named| machine_label(&state, named.segment)) {
        Some(Ok(machine_id)) => to_machine_list(&machine_id, response),
        _ => response,
    }
}

async fn relay_request(state: AppState, request: Request) -> Response {
    let (mut parts, body) = request.into_parts();
    // The path pieces are copied before the upgrade extraction borrows the parts.
    let path = parts.uri.path().to_owned();
    let query = parts.uri.query().map(str::to_owned);
    let Some(named) = machine_of_path(&path) else {
        return refused(StatusCode::NOT_FOUND, "not_a_machine", "No such machine");
    };
    let segment = named.segment.to_owned();
    let rest = named.rest.map(str::to_owned);
    let machine_id = match machine_label(&state, &segment) {
        Ok(machine_id) => machine_id,
        Err(refusal) => return refusal,
    };
    // The page root with the slash: without it the page's relative URLs would resolve against
    // the Hub's own root, so the bare form is a permanent redirect that keeps the query.
    let Some(rest) = rest else {
        let mut location = format!("{MACHINE_PATH_PREFIX}{segment}/");
        if let Some(query) = query.as_deref() {
            location.push('?');
            location.push_str(query);
        }
        log_info!("tunnel redirect machine={machine_id} to the page root");
        return redirect_permanent(&location);
    };
    let ip = client_ip(socket_peer(&parts), &parts.headers);
    // The page root with a ticket is the one request the Hub answers itself under /m/.
    if let Some(ticket) = enter::ticket_of(&parts.method, &rest, &parts.uri) {
        return enter::redeem(&state, &machine_id, ticket, enter::machine_cookie_value(&parts.headers), cookie_value(&parts.headers).as_deref(), ip).await;
    }
    let upgrade = take_ws_upgrade(&mut parts);
    // Q7 of the 2026-12-04 flow review: a request that can change state - any method but GET and
    // HEAD, or a WebSocket upgrade - that names another origin is refused before the session,
    // the access or the machine's tunnel is consulted (only the machine id was canonicalized), as
    // the Hub's own routes refuse it. Behind the gate DSH's own Origin check no longer sees the
    // browser's origin (R9), so this is the one place left to stop a cross-site write. A request
    // without an Origin header passes, as on the Hub's own routes.
    if upgrade.is_some() || !matches!(parts.method, Method::GET | Method::HEAD) {
        if let Some(refusal) = origin_allowed(&parts.headers, &state.origin) {
            log_info!("tunnel relay refused machine={machine_id} kind={} method={} reason=origin_not_allowed", if upgrade.is_some() { "websocket" } else { "http" }, parts.method);
            return refusal;
        }
    }
    let admitted = match admit(&state, &machine_id, &parts.headers, ip).await {
        Ok(admitted) => admitted,
        Err(refusal) => return refusal,
    };
    // DSH gets the rest of the path with its query: never an absolute URL (a proxy-style
    // request is normalised), and never the /m/<machine-id> the Hub consumed.
    let forwarded = match query {
        Some(query) => format!("{rest}?{query}"),
        None => rest.clone(),
    };
    let request = OpenRequest { method: parts.method.as_str().to_owned(), path: forwarded.to_owned(), headers: request_headers(&parts.headers) };
    // The path alone in the log: the query may carry the DSH launch token.
    log_info!("tunnel relay machine={machine_id} account={} kind={} method={} path={}", admitted.owner.account_id, if upgrade.is_some() { "websocket" } else { "http" }, request.method, rest.split('?').next().unwrap_or(rest.as_str()));
    match upgrade {
        Some(upgrade) => relay_websocket(&state, &machine_id, admitted, upgrade, request).await,
        None => relay_http(&state, &machine_id, admitted, request, body).await,
    }
}

/// What the checks proved: the browser session, the access it holds, and when each ends.
pub(super) struct Admitted {
    pub(super) owner: StreamOwner,
    pub(super) ends: StreamEnds,
}

/// 308 to `location`: the method and the body are kept, and the browser caches it.
fn redirect_permanent(location: &str) -> Response {
    Response::builder()
        .status(StatusCode::PERMANENT_REDIRECT)
        .header(header::LOCATION, location)
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::empty())
        .expect("static response parts are valid")
}

const ACCOUNTS_UNAVAILABLE: (&StatusCode, &str, &str) = (&StatusCode::SERVICE_UNAVAILABLE, "accounts_unavailable", "This Hub has no account store (DRC_PG_URL); nobody can sign in");
const UNAUTHENTICATED: (&StatusCode, &str, &str) = (&StatusCode::UNAUTHORIZED, "unauthenticated", "Sign in to the Hub first, then enter the machine");
/// The owner's rule of 2026-12-03 (19:37, widened at 20:35): opening another machine's DSH
/// through the Hub needs a second factor on for the account - two-step sign-in or a registered
/// passkey. An account with neither signs in and reads lists; the enter route, the ticket
/// redemption and every relayed request refuse it, each from the session's own flags, so a
/// machine cookie stops working the moment the last factor is turned off or removed.
const SECOND_FACTOR_REQUIRED: (&StatusCode, &str, &str) = (&StatusCode::FORBIDDEN, "second_factor_required", "Turn on two-step sign-in or register a passkey (Sign-in security, /security) before opening a machine");

/// The rule above, for a session that just resolved as live: `Ok` with a second factor on,
/// else the refusal (403 `second_factor_required`). After the session, before the grant and
/// the machine: a stranger with a grant learns nothing about machines from it.
pub(super) fn second_factor_gate(machine_id: &str, account_id: i64, second_factor_on: bool) -> Result<(), Response> {
    if second_factor_on {
        return Ok(());
    }
    log_info!("tunnel relay refused machine={machine_id} account={account_id} reason=second_factor_required");
    Err(refused(*SECOND_FACTOR_REQUIRED.0, SECOND_FACTOR_REQUIRED.1, SECOND_FACTOR_REQUIRED.2))
}

/// Session, access, machine, for a request under a machine's path. The order is the contract's,
/// so a stranger learns nothing about grants and a granted stranger nothing about machines.
///
/// The machine page takes its own cookie (`drc_machine_session`, `Path=/m/<id>/`) only: the
/// Hub's session cookie reaches the Hub under `/m/` too but is never read here, and a client
/// that sends it instead is refused like a stranger (that is why the ticket exists). The cookie names the Hub session it was issued for; that session is
/// resolved again on every request, so an ended session, a revoked device or a revoked grant
/// still refuse.
async fn admit(state: &AppState, machine_id: &str, headers: &HeaderMap, ip: IpAddr) -> Result<Admitted, Response> {
    let Some(accounts) = state.accounts.as_ref() else {
        return Err(refused(*ACCOUNTS_UNAVAILABLE.0, ACCOUNTS_UNAVAILABLE.1, ACCOUNTS_UNAVAILABLE.2));
    };
    let Some(token) = enter::machine_cookie_value(headers) else {
        return Err(refused(*UNAUTHENTICATED.0, UNAUTHENTICATED.1, UNAUTHENTICATED.2));
    };
    let Some(session) = state.hub.tunnels().machine_session(&token) else {
        return Err(refused(*UNAUTHENTICATED.0, UNAUTHENTICATED.1, UNAUTHENTICATED.2));
    };
    // The cookie's own end (the Hub session's, or the 12-hour cap of Q3): the Hub does not
    // trust the browser to drop it.
    if state.hub.now_ms() >= session.expires_at_ms {
        state.hub.tunnels().forget_machine_session(&token);
        log_info!("tunnel relay refused machine={machine_id} account={} reason=machine_cookie_expired", session.account_id);
        return Err(refused(*UNAUTHENTICATED.0, UNAUTHENTICATED.1, "The machine page's sign-in lapsed; open the machine again from the Hub"));
    }
    if !session.machine_id.eq_ignore_ascii_case(machine_id) {
        // A cookie of another machine on this Host: not this Host's, and worth forgetting.
        state.hub.tunnels().forget_machine_session(&token);
        return Err(refused(*UNAUTHENTICATED.0, UNAUTHENTICATED.1, UNAUTHENTICATED.2));
    }
    // The cookie works from the IP that entered only (2026-12-03); it is kept, the device
    // that entered may come back under its own address.
    if session.ip != ip {
        log_info!("tunnel relay refused machine={machine_id} account={} reason=ip_changed", session.account_id);
        return Err(refused(StatusCode::FORBIDDEN, "ip_changed", "Open the machine again from the device that entered it"));
    }
    // The address is kept as the session's latest one (2026-12-16).
    let live = match accounts.whoami_hash_from(&session.session_hash, ip).await {
        Ok(live) => live,
        Err(AccountError::BadCredentials) => {
            state.hub.tunnels().forget_machine_session(&token);
            return Err(refused(*UNAUTHENTICATED.0, UNAUTHENTICATED.1, UNAUTHENTICATED.2));
        }
        Err(error) => return Err(account_error(error, &state.origin)),
    };
    let owner = StreamOwner { account_id: live.account_id, session_hash: session.session_hash };
    let mut admitted = admit_owner(state, machine_id, owner, live).await?;
    // A stream lives no longer than the cookie that opened it: the session's end or the cap.
    admitted.ends.sign_in_ms = admitted.ends.sign_in_ms.min(session.expires_at_ms);
    Ok(admitted)
}

/// The owner's design review of 2026-12-03 20:05 (refined at 20:45): opening a machine needs a
/// fresh proof of a second factor of this session - an authenticator code or a passkey - from
/// this same IP (so the same device). The session's device may be trusted instead (owner
/// decision of 2026-12-16, which replaced the ten minutes of 20:45): seven days, kept with the
/// session's row, so a Hub restart does not ask again. Else single-use for sixty seconds. A
/// sign-in that verified a second factor is the session's proof for its first Open within
/// sixty seconds (owner decision of 2026-12-15).
/// The web client asks first (a request that keeps the JSON) and then follows with the navigation;
/// the ask only looks at the proof and gets no ticket, the navigation takes the proof (a
/// single-use one is spent there) and gets the ticket. Spent by the ask (until 2026-12-04), a
/// single-use proof could never cover the navigation.
const PROOF_REQUIRED: (&StatusCode, &str, &str) = (&StatusCode::FORBIDDEN, "proof_required", "Confirm it is you before opening a machine: enter an authenticator code or use a passkey");

/// The checks of the enter route, with the Hub's own cookie: the session, two-step sign-in, a
/// fresh proof from this IP, then the same grant and online checks as a relayed request,
/// in the same order.
/// `spend` says whether this request takes the proof: the navigation that hands the page over does,
/// the web client's ask only looks (and is handed nothing).
pub(super) async fn admit_session(state: &AppState, machine_id: &str, value: &str, ip: IpAddr, spend: bool) -> Result<Admitted, Response> {
    let Some(accounts) = state.accounts.as_ref() else {
        return Err(refused(*ACCOUNTS_UNAVAILABLE.0, ACCOUNTS_UNAVAILABLE.1, ACCOUNTS_UNAVAILABLE.2));
    };
    let live = match accounts.whoami(value).await {
        Ok(live) => live,
        Err(AccountError::BadCredentials) => return Err(refused(StatusCode::UNAUTHORIZED, "unauthenticated", "Sign in to the Hub first")),
        Err(error) => return Err(account_error(error, &state.origin)),
    };
    let owner = StreamOwner { account_id: live.account_id, session_hash: sessions::token_hash(value) };
    second_factor_gate(machine_id, owner.account_id, live.second_factor_on())?;
    let now = state.hub.now_ms();
    // A trusted device opens from the address that proved and spends nothing; else a proof.
    let proved = live.trusted_until(ip, now).is_some()
        || if spend {
            accounts.proofs().accepts_opening(&owner.session_hash, ip, now)
        } else {
            accounts.proofs().live_for_opening(&owner.session_hash, ip, now)
        };
    if !proved {
        log_info!("tunnel enter refused machine={machine_id} account={} reason=proof_required", owner.account_id);
        return Err(refused(*PROOF_REQUIRED.0, PROOF_REQUIRED.1, PROOF_REQUIRED.2));
    }
    admit_owner(state, machine_id, owner, live).await
}

/// A second factor, then the grant, then the machine online: the checks after the session, in
/// this order, for the enter route and a relayed request alike: the grant alone says which account
/// may open which machine.
async fn admit_owner(state: &AppState, machine_id: &str, owner: StreamOwner, live: sessions::LiveSession) -> Result<Admitted, Response> {
    second_factor_gate(machine_id, owner.account_id, live.second_factor_on())?;
    let live_account = owner.account_id;
    let sign_in_ms = live.expires_at_ms;
    let decision = match state.hub.tunnels().decide(state.hub.store().pool(), machine_id, owner.account_id, state.hub.now_ms()).await {
        Ok(decision) => decision,
        Err(e) => {
            log_warn!("tunnel relay refused machine={machine_id} account={live_account} reason=store error=\"{e}\"");
            return Err(refused(StatusCode::SERVICE_UNAVAILABLE, "store_unavailable", "The grant store could not be read"));
        }
    };
    let access_ms = match decision {
        Decision::Granted { expires_at_ms } => expires_at_ms,
        // Revoked on the Hub or by the machine (mutual revocation, the evening decision of
        // 2026-12-03): the access is gone and nothing but a new join brings it back.
        Decision::Revoked => {
            log_info!("tunnel relay refused machine={machine_id} account={live_account} reason=access_revoked");
            return Err(refused(StatusCode::FORBIDDEN, "access_revoked", "This account's access to the machine was revoked"));
        }
        // The access's lifetime ended (2026-12-03 21:10): the owning account renews it.
        Decision::Expired => {
            log_info!("tunnel relay refused machine={machine_id} account={live_account} reason=grant_expired");
            return Err(refused(StatusCode::FORBIDDEN, "grant_expired", "This account's access to the machine expired"));
        }
        Decision::None => return Err(refused(StatusCode::FORBIDDEN, "forbidden", "This account has no access to the machine")),
    };
    // The machine must be online (the contract's third check, after the grant). A machine seen
    // before but offline now is offline (the relay's open_stream would say so too; the enter
    // route must not hand out a ticket for it).
    match state.hub.tunnels().machine(machine_id) {
        Some(machine) if machine.online => {}
        Some(_) | None => return Err(refused(StatusCode::SERVICE_UNAVAILABLE, "machine_offline", "The machine's tunnel is not connected")),
    }
    Ok(Admitted { owner, ends: StreamEnds::new(sign_in_ms, access_ms) })
}

/// Open a stream, or answer the browser: 503 `machine_offline` without a tunnel, 503
/// `machine_busy` over `maxStreams` (the gate is told with `open` + `close` `limit`, the
/// contract's answer to a limit).
async fn open_stream(state: &AppState, machine_id: &str, admitted: Admitted, kind: StreamKind, request: &OpenRequest) -> Result<StreamHandle, Response> {
    let cfg = &state.tunnel.config;
    match state.hub.tunnels().open_stream(machine_id, admitted.owner, kind, admitted.ends, cfg.max_streams, cfg.initial_credit) {
        Ok(handle) => {
            if let Err(error) = cfg.limits().check_payload(FrameType::Open, open_json_len(request)) {
                let stream = handle.id.get();
                state.hub.tunnels().close_stream(&handle.machine.id, stream, CloseReason::new(CloseCode::Limit, "the request headers are over maxHeaderBytes"), true);
                return Err(refused(StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE, "headers_too_large", &format!("The request headers are over the tunnel's {error}")));
            }
            Ok(handle)
        }
        Err(super::registry::OpenError::Offline) => Err(refused(StatusCode::SERVICE_UNAVAILABLE, "machine_offline", "The machine has no tunnel right now")),
        Err(super::registry::OpenError::Limit { machine, id }) => {
            let told = send(&machine.tx, Frame::Open { stream: id, request: request.clone() }).await && send(&machine.tx, Frame::Close { stream: id, reason: CloseReason::new(CloseCode::Limit, "maxStreams reached") }).await;
            if !told {
                return Err(refused(StatusCode::SERVICE_UNAVAILABLE, "machine_offline", "The machine's tunnel ended"));
            }
            Err(refused(StatusCode::SERVICE_UNAVAILABLE, "machine_busy", "The machine's tunnel is at its stream limit, retry shortly"))
        }
    }
}

fn open_json_len(request: &OpenRequest) -> usize {
    serde_json::to_vec(request).map(|json| json.len()).unwrap_or(usize::MAX)
}

/// An HTTP request: open, the body pump, the head, the streamed answer.
async fn relay_http(state: &AppState, machine_id: &str, admitted: Admitted, request: OpenRequest, body: Body) -> Response {
    let cfg = state.tunnel.config;
    let mut handle = match open_stream(state, machine_id, admitted, StreamKind::Http, &request).await {
        Ok(handle) => handle,
        Err(refusal) => return refusal,
    };
    if !send(&handle.machine.tx, Frame::Open { stream: handle.id, request }).await {
        return refused(StatusCode::SERVICE_UNAVAILABLE, "machine_offline", "The machine's tunnel ended");
    }
    let pump = tokio::spawn(pump_body(handle.machine.tx.clone(), handle.id, handle.credit.clone(), handle.counters.clone(), body.into_data_stream(), cfg.max_data_bytes as usize));
    let head = match await_head(state, &mut handle).await {
        Ok(head) => head,
        Err(refusal) => {
            pump.abort();
            return refusal;
        }
    };
    http_response(state, handle, head)
}

/// The answer of a stream whose head arrived: status and headers relayed, the body streamed.
fn http_response(state: &AppState, handle: StreamHandle, head: ResponseHead) -> Response {
    let mut builder = Response::builder().status(StatusCode::from_u16(head.status).unwrap_or(StatusCode::BAD_GATEWAY));
    for (name, value) in response_headers(&head.headers, &handle.machine.id).iter() {
        builder = builder.header(name, value);
    }
    let body = Body::from_stream(BodyStream { rx: handle.rx, credit: handle.credit.clone(), tunnels: state.hub.tunnels().clone(), machine: handle.machine.id.clone(), id: handle.id, done: false });
    builder.body(body).unwrap_or_else(|e| refused(StatusCode::BAD_GATEWAY, "machine_protocol", &format!("The machine's answer headers are not valid HTTP: {e}")))
}

/// Wait for the gate's `head`: 504 past the timeout, 502 when the stream ended first.
async fn await_head(state: &AppState, handle: &mut StreamHandle) -> Result<ResponseHead, Response> {
    match time::timeout(state.tunnel.config.head_timeout, handle.rx.recv()).await {
        Err(_) => {
            state.hub.tunnels().close_stream(&handle.machine.id, handle.id.get(), CloseReason::new(CloseCode::Aborted, "no head within the Hub's timeout"), true);
            Err(refused(StatusCode::GATEWAY_TIMEOUT, "machine_timeout", "The machine did not start answering in time"))
        }
        Ok(None) => Err(refused(StatusCode::BAD_GATEWAY, "machine_offline", "The machine's tunnel ended before it answered")),
        // A stream the Hub itself revoked under way answers the access decision, not a machine fault
        // (the simulation of 2026-12-03 saw 502 `machine_aborted` on a page requested in the
        // same millisecond as the gate's `revoke-access`).
        Ok(Some(StreamEvent::Closed { reason, by_hub: true })) if reason.code == CloseCode::Revoked => Err(refused(StatusCode::FORBIDDEN, "access_revoked", "The access to the machine was revoked while the request was on its way")),
        Ok(Some(StreamEvent::Closed { reason, by_hub })) => Err(refused(StatusCode::BAD_GATEWAY, "machine_aborted", &format!("The {} closed the stream: {}", if by_hub { "Hub" } else { "machine" }, reason.message))),
        Ok(Some(StreamEvent::Head(head))) => Ok(head),
        Ok(Some(StreamEvent::Data { .. } | StreamEvent::DataMore { .. } | StreamEvent::End)) => {
            state.hub.tunnels().close_stream(&handle.machine.id, handle.id.get(), CloseReason::new(CloseCode::Aborted, "data before the head"), true);
            Err(refused(StatusCode::BAD_GATEWAY, "machine_protocol", "The machine sent body before its head"))
        }
    }
}

/// A browser's WebSocket upgrade: the IO hyper hands over after the 101, the key to accept,
/// and the extension offer to negotiate. `None` when the request is not a valid upgrade; it
/// relays as plain HTTP then, as before.
struct WsUpgrade {
    on_upgrade: OnUpgrade,
    key: String,
    offer: Option<String>,
}

/// The upgrade of a request, validated as RFC 6455 section 4.2.1 reads it: GET, the upgrade
/// and connection tokens, version 13, a 16-byte key. The IO future is taken from the parts
/// hyper filled; a response of 101 hands the socket over to it.
fn take_ws_upgrade(parts: &mut axum::http::request::Parts) -> Option<WsUpgrade> {
    if parts.method != Method::GET {
        return None;
    }
    let header = |name: &str| parts.headers.get(name).and_then(|value| value.to_str().ok());
    if !header("connection")?.split(',').any(|token| token.trim().eq_ignore_ascii_case("upgrade")) {
        return None;
    }
    if !header("upgrade").is_some_and(|value| value.eq_ignore_ascii_case("websocket")) {
        return None;
    }
    if header("sec-websocket-version")? != "13" {
        return None;
    }
    let key = header("sec-websocket-key")?.to_owned();
    {
        use base64::Engine as _;
        if base64::engine::general_purpose::STANDARD.decode(key.as_bytes()).ok()?.len() != 16 {
            return None;
        }
    }
    let offer = header("sec-websocket-extensions").map(str::to_owned);
    let on_upgrade = parts.extensions.remove::<OnUpgrade>()?;
    Some(WsUpgrade { on_upgrade, key, offer })
}

/// A WebSocket upgrade: open, the head, then the browser's 101 and the bridge.
async fn relay_websocket(state: &AppState, machine_id: &str, admitted: Admitted, upgrade: WsUpgrade, request: OpenRequest) -> Response {
    // Compression is the session channel's alone (the design of 2026-12-07): `/api/remote.mux`
    // carries the history pages. Match the path after the `/m/<machine-id>` prefix, without the
    // query; every other relayed WebSocket stays plain RFC 6455. Read it before `request` moves.
    let compress = request.path.split('?').next() == Some("/api/remote.mux");
    let mut handle = match open_stream(state, machine_id, admitted, StreamKind::WebSocket, &request).await {
        Ok(handle) => handle,
        Err(refusal) => return refusal,
    };
    if !send(&handle.machine.tx, Frame::Open { stream: handle.id, request }).await {
        return refused(StatusCode::SERVICE_UNAVAILABLE, "machine_offline", "The machine's tunnel ended");
    }
    let head = match await_head(state, &mut handle).await {
        Ok(head) => head,
        Err(refusal) => return refusal,
    };
    if head.status != 101 {
        // DSH refused the upgrade: its answer is a plain HTTP answer, streamed like one.
        log_info!("tunnel websocket refused machine={machine_id} status={}", head.status);
        return http_response(state, handle, head);
    }
    let protocol = page_tunnel::header_values(&head.headers, "sec-websocket-protocol").next().map(str::to_owned);
    let cfg = state.tunnel.config;
    let limit = cfg.max_data_bytes as usize;
    // The Hub's own compression with the browser (the record of 2026-12-07): DSH's extensions
    // never pass; on the mux channel the Hub negotiates permessage-deflate on this hop, joins the
    // gate's pieces, and the codec compresses the whole message. The caps count the original bytes.
    let deflate = if compress { ws::negotiate(upgrade.offer.as_deref()) } else { None };
    let mut builder = Response::builder()
        .status(StatusCode::SWITCHING_PROTOCOLS)
        .version(axum::http::Version::HTTP_11)
        .header(header::CONNECTION, "Upgrade")
        .header(header::UPGRADE, "websocket")
        .header("sec-websocket-accept", ws::accept_key(&upgrade.key));
    if let Some(protocol) = protocol {
        builder = builder.header("sec-websocket-protocol", protocol);
    }
    if let Some(deflate) = &deflate {
        builder = builder.header("sec-websocket-extensions", ws::extension_response(deflate));
    }
    let response = builder.body(Body::empty()).expect("static upgrade parts are valid");
    // A browser's message stays bounded by one data frame: the Hub sends no pieces. Outbound
    // messages fragment at the same size after compression; text of at least 1 KiB compresses
    // at level 1, as DSH's own gateway does for its direct browsers.
    let ws_cfg = WsConfig { max_message: limit, max_frame: limit, fragment: limit, threshold: 1024, level: 1 };
    let tunnels = state.hub.tunnels().clone();
    let max_data = limit;
    let max_message = cfg.max_message_bytes as usize;
    let machine = machine_id.to_owned();
    tokio::spawn(async move {
        let upgraded = match upgrade.on_upgrade.await {
            Ok(upgraded) => upgraded,
            Err(error) => {
                log_warn!("tunnel websocket upgrade failed machine={machine} error={error}");
                tunnels.close_stream(&machine, handle.id.get(), CloseReason::new(CloseCode::Aborted, "the browser upgrade failed"), true);
                return;
            }
        };
        let (read, write) = tokio::io::split(TokioIo::new(upgraded));
        let reader = WsReader::new(read, ws_cfg, deflate, handle.counters.browser_wire_in.clone());
        let writer = WsWriter::new(write, ws_cfg, deflate, handle.counters.browser_wire_out.clone());
        ws_bridge(reader, writer, handle, tunnels, max_data, max_message).await;
    });
    response
}

/// The `limit` reason of a WebSocket message over `maxMessageBytes` (the contract of
/// 2026-12-07).
pub const CLOSE_MESSAGE_OVER_LIMIT: &str = "a WebSocket message over maxMessageBytes";

/// Whether the frame `event` carries the message being assembled past `max_message` bytes: a
/// piece always counts, and a `data` frame only when it completes pieces. A `data` frame alone
/// is a whole message the gate answered for within `maxDataBytes`, as before the pieces.
fn past_cap(event: &StreamEvent, partial_len: usize, max_message: usize) -> bool {
    let payload = match event {
        StreamEvent::DataMore { payload } => payload,
        StreamEvent::Data { payload, .. } if partial_len > 0 => payload,
        _ => return false,
    };
    partial_len + payload.len() > max_message
}

/// One message of the gate's stream for the browser: text when the final `data` frame carries
/// the text bit and the WHOLE message is UTF-8, otherwise binary. The pieces may cut a
/// multi-byte character, so a message is judged whole and never a piece (the contract of
/// 2026-12-07); a text message that is not UTF-8 whole falls back to binary, as before.
fn browser_message(text: bool, whole: Vec<u8>, machine: &str, stream: StreamId) -> BrowserMessage {
    if !text {
        return BrowserMessage::Binary(whole);
    }
    match String::from_utf8(whole) {
        Ok(text) => BrowserMessage::Text(text),
        Err(e) => {
            log_warn!("tunnel websocket text frame is not UTF-8 machine={machine} stream={stream} sent as binary");
            BrowserMessage::Binary(e.into_bytes())
        }
    }
}

/// One whole message for the browser's socket, before the codec compresses it.
#[derive(Debug, PartialEq, Eq)]
enum BrowserMessage {
    Text(String),
    Binary(Vec<u8>),
}

/// The browser's WebSocket and the gate's stream as one: messages are `data` frames with the
/// text bit, in both directions; whichever side ends first closes the stream. The gate's
/// message larger than one frame comes in `data-more` pieces: nothing of it reaches the
/// browser until its final `data` frame, and an end, a close or the tunnel's end in between
/// discards it (the contract of 2026-12-07).
async fn ws_bridge(mut reader: WsReader<ReadHalf<TokioIo<Upgraded>>>, mut writer: WsWriter<WriteHalf<TokioIo<Upgraded>>>, mut handle: StreamHandle, tunnels: Tunnels, max_data: usize, max_message: usize) {
    let machine = handle.machine.clone();
    // The pieces of the gate's message still in flight, joined so far.
    let mut partial: Vec<u8> = Vec::new();
    let outcome: &str;
    loop {
        // A close by the Hub (a revoked device or grant) comes before anything still queued.
        if let Some(reason) = handle.credit.close_reason() {
            let (code, reason) = browser_close(&reason);
            let _ = writer.send_close(code, &reason).await;
            outcome = "hub-close";
            break;
        }
        tokio::select! {
            from_browser = reader.next() => match from_browser {
                Ok(Some(WsEvent::Text(text))) => {
                    handle.counters.browser_orig_in.fetch_add(text.len() as u64, Ordering::Relaxed);
                    if send_data(&machine.tx, handle.id, &handle.credit, Bytes::from(text.into_bytes()), true, max_data, &handle.counters).await.is_err() {
                        outcome = "gate-closed";
                        break;
                    }
                }
                Ok(Some(WsEvent::Binary(data))) => {
                    handle.counters.browser_orig_in.fetch_add(data.len() as u64, Ordering::Relaxed);
                    if send_data(&machine.tx, handle.id, &handle.credit, Bytes::from(data), false, max_data, &handle.counters).await.is_err() {
                        outcome = "gate-closed";
                        break;
                    }
                }
                Ok(Some(WsEvent::Close(payload))) => {
                    // The browser's close is echoed (RFC 6455 section 5.5.1), then the stream ends.
                    let code = payload.map(|(code, _)| code).unwrap_or(1000);
                    let _ = writer.send_close(code, "").await;
                    outcome = "browser-closed";
                    break;
                }
                Ok(Some(WsEvent::Ping(payload))) => {
                    let _ = writer.send_pong(&payload).await;
                }
                Ok(Some(WsEvent::Pong(_))) => {}
                Ok(None) => {
                    outcome = "browser-closed";
                    break;
                }
                Err(WsError::Protocol(code, reason)) => {
                    log_warn!("tunnel websocket browser fault machine={} stream={} code={code} reason={reason}", machine.id, handle.id);
                    let _ = writer.send_close(code, reason).await;
                    outcome = "browser-protocol";
                    break;
                }
                Err(WsError::Io(e)) => {
                    log_warn!("tunnel websocket browser error machine={} stream={} error={e}", machine.id, handle.id);
                    outcome = "browser-error";
                    break;
                }
            },
            from_gate = handle.rx.recv() => match from_gate {
                // The Hub does not trust the gate's own cap: a message past maxMessageBytes
                // ends the stream with limit, as a data frame past its credit does. Nothing
                // of the message reaches the browser.
                Some(event @ (StreamEvent::DataMore { .. } | StreamEvent::Data { .. })) if past_cap(&event, partial.len(), max_message) => {
                    let bytes = partial.len() + match &event {
                        StreamEvent::DataMore { payload } | StreamEvent::Data { payload, .. } => payload.len(),
                        _ => unreachable!("the arm matched a piece or a data frame"),
                    };
                    log_warn!("tunnel websocket message over maxMessageBytes machine={} stream={} bytes={bytes} max={max_message}", machine.id, handle.id);
                    let reason = CloseReason::new(CloseCode::Limit, CLOSE_MESSAGE_OVER_LIMIT);
                    tunnels.close_stream(&machine.id, handle.id.get(), reason.clone(), true);
                    let (code, message) = browser_close(&reason);
                    let _ = writer.send_close(code, &message).await;
                    outcome = "message-over-limit";
                    break;
                }
                Some(StreamEvent::DataMore { payload }) => partial.extend_from_slice(&payload),
                Some(StreamEvent::Data { text, payload }) => {
                    // The last piece completes the message, or the frame is the whole message.
                    let whole = if partial.is_empty() {
                        payload.to_vec()
                    } else {
                        partial.extend_from_slice(&payload);
                        std::mem::take(&mut partial)
                    };
                    // The codec compresses the joined whole, never a piece.
                    handle.counters.browser_orig_out.fetch_add(whole.len() as u64, Ordering::Relaxed);
                    let sent = match browser_message(text, whole, &machine.id, handle.id) {
                        BrowserMessage::Text(text) => writer.send_text(&text).await,
                        BrowserMessage::Binary(data) => writer.send_binary(&data).await,
                    };
                    if sent.is_err() {
                        outcome = "browser-write-error";
                        break;
                    }
                }
                Some(StreamEvent::End) => {
                    // A message the gate never completed is discarded with the direction.
                    if !partial.is_empty() {
                        log_warn!("tunnel websocket message left incomplete machine={} stream={} bytes={}", machine.id, handle.id, partial.len());
                    }
                    let _ = writer.send_close_empty().await;
                    outcome = "gate-end";
                    break;
                }
                Some(StreamEvent::Closed { reason, by_hub }) => {
                    let (code, message) = browser_close(&reason);
                    let _ = writer.send_close(code, &message).await;
                    outcome = if by_hub { "hub-close" } else { "gate-close" };
                    break;
                }
                Some(StreamEvent::Head(_)) => {}
                None => {
                    outcome = "tunnel-ended";
                    break;
                }
            },
        }
    }
    // No-op when the gate already closed it; otherwise the gate learns the browser is gone.
    tunnels.close_stream(&machine.id, handle.id.get(), CloseReason::new(CloseCode::Aborted, format!("the browser side ended ({outcome})")), true);
    log_info!("tunnel websocket ended machine={} stream={} outcome={outcome}", machine.id, handle.id);
}

/// The request body as `data` frames under the stream's credit, then `end`. A body that fails
/// closes the stream; a stream that ends stops the pump.
async fn pump_body(tx: GateSender, stream: StreamId, credit: std::sync::Arc<SendCredit>, counters: std::sync::Arc<Counters>, mut body: BodyDataStream, max_data: usize) {
    loop {
        let chunk = match poll_fn(|cx| Pin::new(&mut body).poll_next(cx)).await {
            Some(Ok(chunk)) => chunk,
            Some(Err(e)) => {
                log_warn!("tunnel request body failed stream={stream} error={e}");
                let _ = send(&tx, Frame::Close { stream, reason: CloseReason::new(CloseCode::Aborted, "the request body failed") }).await;
                return;
            }
            None => {
                let _ = send(&tx, Frame::End { stream }).await;
                return;
            }
        };
        if send_data(&tx, stream, &credit, chunk, false, max_data, &counters).await.is_err() {
            return;
        }
    }
}

/// Send `bytes` as `data` frames of at most `max_data` each, each under credit. `Err` once
/// the stream is over or the gate's tunnel ended. Only the gates send `data-more` (the
/// contract of 2026-12-07): a browser's WebSocket message is bounded by one data frame, and a
/// request body has no message boundary.
async fn send_data(tx: &GateSender, stream: StreamId, credit: &SendCredit, bytes: Bytes, text: bool, max_data: usize, counters: &Counters) -> Result<(), StreamOver> {
    counters.tunnel_out.fetch_add(bytes.len() as u64, Ordering::Relaxed);
    let mut offset = 0;
    while offset < bytes.len() {
        let end = offset.saturating_add(max_data).min(bytes.len());
        let piece = bytes.slice(offset..end);
        credit.acquire(piece.len() as u64).await?;
        send(tx, Frame::Data { stream, text, payload: piece }).await.then_some(()).ok_or(StreamOver)?;
        offset = end;
    }
    Ok(())
}

/// Queue a frame for the gate; `false` when its tunnel ended.
async fn send(tx: &GateSender, frame: Frame) -> bool {
    match tx.send(ToGate::Frame(frame)).await {
        Ok(()) => true,
        Err(_) => false,
    }
}

/// The response body of one stream, as axum streams it: data, then end; a `close` is an
/// error (the browser sees a truncated answer, never a second status line). Dropping it (the
/// browser went away, or the answer completed) closes the stream on the gate's side.
struct BodyStream {
    rx: mpsc::Receiver<StreamEvent>,
    credit: std::sync::Arc<SendCredit>,
    tunnels: Tunnels,
    machine: String,
    id: StreamId,
    done: bool,
}

/// A body that stops before its `end`: the browser sees a truncated answer, never a clean
/// end (which would pass the answer for whole).
fn truncated(reason: &CloseReason) -> io::Error {
    io::Error::new(io::ErrorKind::ConnectionReset, format!("the stream closed before its end: {} {}", reason.code.as_str(), reason.message))
}

/// The browser's close code and reason for a reason the stream was closed with.
fn browser_close(reason: &CloseReason) -> (u16, String) {
    let code = match reason.code {
        CloseCode::Revoked => 1008,
        CloseCode::Limit => 1009,
        CloseCode::Aborted => 1000,
        CloseCode::UpstreamError => 1011,
    };
    (code, reason.message.clone())
}

impl futures_util::Stream for BodyStream {
    type Item = Result<Bytes, io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = &mut *self;
        if this.done {
            return Poll::Ready(None);
        }
        // A close by the Hub (a revoked device or grant) comes before anything still queued.
        if let Some(reason) = this.credit.close_reason() {
            this.done = true;
            return Poll::Ready(Some(Err(truncated(&reason))));
        }
        loop {
            match Pin::new(&mut this.rx).poll_recv(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(None) => {
                    this.done = true;
                    return Poll::Ready(None);
                }
                Poll::Ready(Some(StreamEvent::Head(_))) => continue,
                // The registry already makes body bytes of a piece on an HTTP stream; should one
                // arrive anyway, it is body bytes here too, never a lost chunk.
                Poll::Ready(Some(StreamEvent::Data { payload, .. } | StreamEvent::DataMore { payload })) => return Poll::Ready(Some(Ok(payload))),
                Poll::Ready(Some(StreamEvent::End)) => {
                    this.done = true;
                    return Poll::Ready(None);
                }
                Poll::Ready(Some(StreamEvent::Closed { reason, .. })) => {
                    this.done = true;
                    return Poll::Ready(Some(Err(truncated(&reason))));
                }
            }
        }
    }
}

impl Drop for BodyStream {
    fn drop(&mut self) {
        // A completed answer (`end` came) and an abandoned one both free the stream; the
        // gate ignores the close of a stream it closed itself.
        self.tunnels.close_stream(&self.machine, self.id.get(), CloseReason::new(CloseCode::Aborted, if self.done { "the answer completed" } else { "the browser went away" }), true);
    }
}

/// The request headers the gate gets, in order, each as text.
fn request_headers(headers: &HeaderMap) -> page_tunnel::Headers {
    headers
        .iter()
        .filter(|(name, _)| !DROPPED_REQUEST_HEADERS.contains(&name.as_str()))
        .filter_map(|(name, value)| value.to_str().ok().map(|value| (name.as_str().to_owned(), value.to_owned())))
        .collect()
}

/// The answer's headers for the browser: `DROPPED_RESPONSE_HEADERS` gone, a `Location` that
/// is an absolute path gets the machine's prefix (the page lives under `/m/<id>/`), the rest as
/// they came; a header that is not valid HTTP is skipped (and logged by name only).
fn response_headers(headers: &page_tunnel::Headers, machine_id: &str) -> HeaderMap {
    let prefix = enter::page_url(machine_id);
    let mut out = HeaderMap::new();
    for (name, value) in headers {
        if DROPPED_RESPONSE_HEADERS.contains(&name.to_ascii_lowercase().as_str()) {
            continue;
        }
        let value = if name.eq_ignore_ascii_case("location") && value.starts_with('/') && !value.starts_with("//") { Cow::Owned(format!("{prefix}{}", &value[1..])) } else { Cow::Borrowed(value) };
        match (HeaderName::from_bytes(name.as_bytes()), HeaderValue::from_str(&value)) {
            (Ok(name), Ok(value)) => {
                out.append(name, value);
            }
            _ => log_warn!("tunnel answer header skipped name={name}"),
        }
    }
    out
}

/// A refusal of the relay (and of the enter route): the contract's error JSON, never cached.
/// It carries a [`HubRefusal`] so that a navigation can be told the Hub's answer from DSH's.
pub(super) fn refused(status: StatusCode, code: &str, message: &str) -> Response {
    let mut response = (status, Json(json!({ "error": code, "message": message }))).into_response();
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.extensions_mut().insert(HubRefusal(code.to_owned()));
    response
}

/// The error code of an answer the Hub gave on its own behalf ([`refused`]); a response
/// extension, so it never reaches the wire.
#[derive(Clone, Debug)]
pub(super) struct HubRefusal(String);

/// Whether a request is a page navigation (a document load) rather than a request of the page's
/// own (fetch, XHR, WebSocket, a subresource): `Sec-Fetch-Mode: navigate`, or, from a browser
/// that sends no fetch metadata, a GET without `Upgrade` whose `Accept` names `text/html`.
pub(crate) fn is_navigation(method: &Method, headers: &HeaderMap) -> bool {
    match headers.get("sec-fetch-mode").and_then(|value| value.to_str().ok()) {
        Some(mode) => mode.trim().eq_ignore_ascii_case("navigate"),
        None => {
            method == Method::GET
                && !headers.contains_key(header::UPGRADE)
                && headers.get(header::ACCEPT).and_then(|value| value.to_str().ok()).is_some_and(|accept| accept.to_ascii_lowercase().contains("text/html"))
        }
    }
}

/// A navigation's answer: the Hub's own refusal becomes 303 to the machine list with the
/// machine and the refusal's code (Q8 of the 2026-12-04 flow review); anything else, DSH's
/// answers included, is returned as it is.
pub(super) fn to_machine_list(machine_id: &str, response: Response) -> Response {
    let Some(HubRefusal(code)) = response.extensions().get::<HubRefusal>().cloned() else {
        return response;
    };
    log_info!("tunnel navigation refused machine={machine_id} reason={code}: to the machine list");
    let location = format!("/machines?machine={}&reason={}", query_value(machine_id), query_value(&code));
    Response::builder()
        .status(StatusCode::SEE_OTHER)
        .header(header::LOCATION, location)
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::empty())
        .expect("static response parts are valid")
}

/// A query value with every byte but the unreserved ones (RFC 3986) percent-encoded.
fn query_value(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// One machine of `GET /api/v0/machines`: the account's grant joined with what the Hub knows,
/// or - pending - a join the account issued that a machine took and nobody confirmed yet.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MachineView {
    id: String,
    name: String,
    online: bool,
    /// Free JSON of the gate's `machine` frame; `null` for a machine this Hub never saw.
    capabilities: serde_json::Value,
    last_seen_at_ms: Option<u64>,
    /// The enter URL on the Hub's own Host (the web client links to it); `None` while pending.
    enter: Option<String>,
    /// Taken, not confirmed (owner decision of 2026-12-03 21:10): the page offers the
    /// matching-code confirmation (`joinExpired` past the 15 minutes) or a refusal.
    pending: bool,
    /// The code of the ticket and the key that took it; `None` once that key is off the
    /// allowlist (a refusal only).
    match_code: Option<String>,
    /// The join's name in the issue answer (the Add page finds its row by it).
    join_id: Option<String>,
    join_expired: bool,
    /// When the grant expires (ms; `None`: never, or pending).
    expires_at_ms: Option<i64>,
    /// The lifetime ended: enter answers `grant_expired` until the owning account renews it.
    expired: bool,
}

/// `GET /api/v0/machines`: the machines the signed-in account holds a grant on (an expired
/// grant included, listed as expired) and the ones waiting for its confirmation, by id (the
/// web client's machine list).
pub async fn machines(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (accounts, live) = match crate::router::locked_session(&state, &headers).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal,
    };
    match machines_snapshot(&accounts, state.hub.tunnels(), live.account_id, state.hub.now_ms()).await {
        Ok(machines) => {
            let mut response = Json(json!({ "machines": machines })).into_response();
            response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }
        Err(refusal) => refusal,
    }
}

/// The machines list as data (the bus presence snapshot reads the SAME view the REST route
/// answers: non-revoked grants including expired, plus the account's own pending joins).
pub(crate) async fn machines_snapshot(accounts: &Accounts, tunnels: &Tunnels, account_id: i64, now_ms: u64) -> Result<Vec<MachineView>, Response> {
    let grants = match machine_grants::of_account(accounts.pool(), account_id).await {
        Ok(grants) => grants,
        Err(e) => return Err(refused(StatusCode::INTERNAL_SERVER_ERROR, "internal", &e.to_string())),
    };
    let pending = match machine_join::pending_of_account(accounts.pool(), account_id).await {
        Ok(pending) => pending,
        Err(e) => return Err(refused(StatusCode::INTERNAL_SERVER_ERROR, "internal", &e.to_string())),
    };
    let known = tunnels.machines();
    // The persisted names (machines table): a machine the in-memory registry does not hold -
    // offline, or a Hub that just restarted - keeps its announced name instead of the raw id.
    let persisted = crate::machine_names::names(accounts.pool()).await.unwrap_or_else(|e| {
        log_warn!("machines names not loaded error=\"{e}\"");
        std::collections::HashMap::new()
    });
    let view = |id: &str| -> (String, bool, serde_json::Value, Option<u64>) {
        let info = known.iter().find(|machine| machine.id.eq_ignore_ascii_case(id));
        let name = info
            .map(|machine| machine.name.clone())
            .or_else(|| persisted.get(id).cloned())
            .unwrap_or_else(|| id.to_owned());
        (
            name,
            info.is_some_and(|machine| machine.online),
            info.map(|machine| machine.capabilities.clone()).unwrap_or(serde_json::Value::Null),
            info.map(|machine| machine.last_seen_at_ms),
        )
    };
    let mut machines: Vec<MachineView> = grants
        .into_iter()
        .map(|grant| {
            let (name, online, capabilities, last_seen_at_ms) = view(&grant.machine_id);
            MachineView {
                id: grant.machine_id.clone(),
                name,
                online,
                capabilities,
                last_seen_at_ms,
                enter: Some(enter::enter_url(&grant.machine_id)),
                pending: false,
                match_code: None,
                join_id: None,
                join_expired: false,
                expires_at_ms: grant.expires_at_ms,
                expired: machine_grants::is_expired(grant.expires_at_ms, now_ms),
            }
        })
        .collect();
    let listed: Vec<String> = machines.iter().map(|row| row.id.to_ascii_lowercase()).collect();
    machines.extend(pending.into_iter().filter(|pending| !listed.iter().any(|id| id == &pending.machine_id.to_ascii_lowercase())).map(|pending| {
        let (name, online, capabilities, last_seen_at_ms) = view(&pending.machine_id);
        MachineView {
            join_expired: (pending.taken_at_ms as u64).saturating_add(machine_join::LIFETIME_MS) <= now_ms,
            id: pending.machine_id,
            name,
            online,
            capabilities,
            last_seen_at_ms,
            enter: None,
            pending: true,
            match_code: pending.match_code,
            join_id: Some(pending.join_id),
            expires_at_ms: None,
            expired: false,
        }
    }));
    machines.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(machines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_browser_s_headers_lose_the_cookie_and_the_hop_by_hop_set() {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("m1.localhost:50590"));
        headers.insert(header::COOKIE, HeaderValue::from_static("drc_session=secret"));
        headers.insert(header::CONNECTION, HeaderValue::from_static("keep-alive, Upgrade"));
        headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
        headers.insert("sec-websocket-key", HeaderValue::from_static("dGhlIHNhbXBsZSBub25jZQ=="));
        headers.insert(header::ORIGIN, HeaderValue::from_static("http://m1.localhost:50590"));
        headers.append(header::ACCEPT_ENCODING, HeaderValue::from_static("gzip"));
        headers.append(header::ACCEPT_ENCODING, HeaderValue::from_static("br"));
        let forwarded = request_headers(&headers);
        assert_eq!(forwarded, vec![
            ("host".to_owned(), "m1.localhost:50590".to_owned()),
            ("upgrade".to_owned(), "websocket".to_owned()),
            ("sec-websocket-key".to_owned(), "dGhlIHNhbXBsZSBub25jZQ==".to_owned()),
            ("origin".to_owned(), "http://m1.localhost:50590".to_owned()),
            ("accept-encoding".to_owned(), "gzip".to_owned()),
            ("accept-encoding".to_owned(), "br".to_owned()),
        ]);
    }

    #[test]
    fn the_answer_loses_set_cookie_and_the_hop_by_hop_set_and_keeps_content_length() {
        let headers = vec![
            ("content-type".to_owned(), "text/html; charset=utf-8".to_owned()),
            ("Set-Cookie".to_owned(), "dsh_auth=owner-secret; HttpOnly".to_owned()),
            ("Transfer-Encoding".to_owned(), "chunked".to_owned()),
            ("Content-Length".to_owned(), "42".to_owned()),
            ("Connection".to_owned(), "close".to_owned()),
            ("X-Repeated".to_owned(), "a".to_owned()),
            ("x-repeated".to_owned(), "b".to_owned()),
            ("Bad Name".to_owned(), "skipped".to_owned()),
        ];
        let out = response_headers(&headers, "m1");
        assert_eq!(out.get("content-type").unwrap(), "text/html; charset=utf-8");
        assert_eq!(out.get("content-length").unwrap(), "42");
        assert_eq!(out.get_all("x-repeated").into_iter().count(), 2, "repeats keep their order");
        for gone in ["set-cookie", "transfer-encoding", "connection", "upgrade", "bad name"] {
            assert!(out.get(gone).is_none(), "{gone}");
        }
    }

    #[test]
    fn a_relative_location_gets_the_machine_s_prefix_and_an_absolute_one_stays() {
        let headers = vec![("Location".to_owned(), "/login?next=1".to_owned())];
        assert_eq!(response_headers(&headers, "m1").get("location").unwrap(), "/m/m1/login?next=1");
        let headers = vec![("Location".to_owned(), "https://dsh.example/x".to_owned()), ("Location".to_owned(), "//other.example/x".to_owned())];
        let out = response_headers(&headers, "lead 1");
        let values: Vec<_> = out.get_all("location").into_iter().map(|value| value.to_str().unwrap().to_owned()).collect();
        assert_eq!(values, ["https://dsh.example/x", "//other.example/x"], "an absolute URL and a scheme-relative one are not the Hub's to rewrite");
    }

    /// The message of the gate's stream as the browser gets it (the contract of 2026-12-07):
    /// the final frame's text bit decides, the UTF-8 is judged on the whole, and a text
    /// message that is not UTF-8 whole is binary, with its bytes unchanged.
    #[test]
    fn a_message_is_text_by_its_final_frame_and_judged_whole() {
        let stream = StreamId::new(3).expect("non-zero");
        // A piece boundary cut this é: the whole is UTF-8 and arrives as text.
        const WHOLE: [u8; 6] = [0xc3, 0xa9, b'a', 0xe2, 0x82, 0xac];
        assert_eq!(browser_message(true, WHOLE.to_vec(), "m1", stream), BrowserMessage::Text("éa€".to_owned()));
        assert_eq!(browser_message(false, WHOLE.to_vec(), "m1", stream), BrowserMessage::Binary(WHOLE.to_vec()));
        // Not UTF-8 whole: the fallback keeps every byte, as before the pieces.
        assert_eq!(browser_message(true, vec![b'a', 0xc3], "m1", stream), BrowserMessage::Binary(vec![b'a', 0xc3]));
        // The cap is asked of a piece and of a final frame that completes pieces, never of a
        // data frame alone.
        let piece = StreamEvent::DataMore { payload: Bytes::from_static(&[0; 6]) };
        let last = StreamEvent::Data { text: true, payload: Bytes::from_static(&[0; 5]) };
        assert!(past_cap(&piece, 0, 5));
        assert!(!past_cap(&piece, 0, 6), "the cap itself is not past it");
        assert!(past_cap(&last, 2, 6), "2 + 5 is past 6");
        assert!(!past_cap(&last, 0, 1), "a data frame alone is the gate's to answer for, as before");
        assert!(!past_cap(&StreamEvent::End, 6, 5));
    }

    #[test]
    fn a_path_under_m_is_relayed_and_the_hub_s_own_paths_are_not() {
        for path in ["/m/m1/", "/m/m1/api/session", "/m/m1/ws", "/m/m1/api/v0/login", "/m/m1/../api/v0/whoami", "/m/m1/%2e%2e/api/v0/whoami"] {
            assert!(relays(path), "{path}");
        }
        for path in ["/", "/api/v0/machines", "/healthz", "/ws", "/tunnel", "/m", "/m/", "/mm1/"] {
            assert!(!relays(path), "{path}");
        }
    }
}

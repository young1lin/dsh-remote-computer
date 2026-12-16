//! The hand-off from the Hub's own page to a machine's page: the enter route, the one-time
//! ticket, and the machine cookie it sets (the final plan of 2026-12-03, section 3).
//!
//! A machine's page lives under `/m/<machine-id>/` on the Hub's own origin, so the machine
//! cookie is told apart by its path. `GET /api/v0/machines/<id>/enter` authenticates the Hub
//! cookie, checks the access like a relayed request and the fresh proof, and answers a navigation
//! 303 to `<public origin>/m/<id>/?ticket=<ticket>` (60 s, one use, bound to the machine, the Hub
//! session and the client address); the web client's ask before it gets 204 and no ticket.
//! `GET /m/<id>/?ticket=<ticket>` redeems it: the Hub sets the
//! machine cookie [`MACHINE_COOKIE_NAME`] (`Path=/m/<id>/`, HttpOnly, SameSite=Lax, Secure on
//! https), drops the ticket and answers 303 to `/m/<id>/`, so the ticket never stays in the
//! address bar; DSH never sees it. The cookie lives as long as the Hub session it names and at
//! most [`DEFAULT_MACHINE_COOKIE_TTL`] (12 hours; Q3 of the 2026-12-04 flow review, which
//! replaced the owner's setting of 2026-12-03 that had no cap of its own), or, on a device the
//! account trusts, until that trust ends (Q1 of 2026-12-16: seven days at most, in place of the
//! cap), the Hub checking the
//! end itself as well as the browser, and every relayed request resolves that session again: an
//! ended session, a revoked device, a revoked access or the last second factor turned off still
//! refuse ([`super::relay::second_factor_gate`]). Any other request that carries `?ticket=` is
//! relayed as it is.

use std::net::SocketAddr;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{header, HeaderMap, Method, StatusCode, Uri};
use axum::response::Response;

use std::net::IpAddr;
use crate::accounts::AccountError;
use crate::audit::{kind, Actor, Event};
use crate::router::{account_error, cookie_value, AppState};
use crate::sessions;
use crate::log_info;

use super::registry::{MachineSession, Ticket};
use super::relay::admit_session;

/// The cookie of a machine's page: no `Domain`, `Path=/m/<machine-id>/` (each machine has its
/// own, so two machines can be open at once), HttpOnly, SameSite=Lax.
pub const MACHINE_COOKIE_NAME: &str = "drc_machine_session";
/// How long an enter ticket may be redeemed after it was issued.
pub const DEFAULT_TICKET_TTL: Duration = Duration::from_secs(60);
/// The longest a machine cookie lasts on a device the account does not trust (Q3 of the
/// 2026-12-04 flow review): a 30-day Hub session ("Keep me signed in") no longer makes a 30-day
/// key to a machine's page; the page is entered again from the Hub, with a fresh proof, at least
/// twice a day. A trusted device's cookie lasts until its trust ends instead (Q1 of 2026-12-16).
pub const DEFAULT_MACHINE_COOKIE_TTL: Duration = Duration::from_secs(12 * 3600);

/// `machine_id` as one path segment (unreserved characters stay as they are).
pub fn encode_path_segment(machine_id: &str) -> String {
    let mut out = String::with_capacity(machine_id.len());
    for byte in machine_id.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The enter URL of `machine_id` on the Hub's own origin (what the machine list links to).
pub fn enter_url(machine_id: &str) -> String {
    format!("/api/v0/machines/{}/enter", encode_path_segment(machine_id))
}

/// The page of `machine_id` under the Hub's own origin, with its trailing slash: where the
/// page's relative URLs resolve, the target of the enter redirect and the path of its cookie.
/// The trailing slash matters for the cookie: a browser matches a cookie path by prefix, so
/// `/m/m1` without it would also be sent to the machine `m10`.
pub fn page_url(machine_id: &str) -> String {
    format!("{}{}/", super::MACHINE_PATH_PREFIX, encode_path_segment(machine_id))
}

/// `GET /api/v0/machines/<id>/enter`. A navigation gets 303 to the machine's page with a
/// one-time ticket, under the configured public origin (never a Host header a client could
/// spell), and takes the proof. Any other request is the web client's ask (a `fetch` that keeps
/// the JSON of a refusal): 204 when the navigation would pass, with no ticket and no proof taken,
/// so a single-use proof yields one ticket however many asks come before it. The refusals are
/// the relay's, as JSON on the Hub's own origin: 401 without a session, 403
/// `second_factor_required` with no second factor on for the account, 403 `proof_required`
/// without a fresh proof, 403 without access (no ticket is issued for any of them), 503 with
/// the machine offline. A navigation the Hub refuses goes to the machine list instead
/// ([`super::relay::to_machine_list`]).
pub async fn enter(State(state): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let machine_id = state.hub.tunnels().canonical(&id);
    let response = issue(&state, peer, &machine_id, &headers).await;
    if super::relay::is_navigation(&Method::GET, &headers) {
        return super::relay::to_machine_list(&machine_id, response);
    }
    response
}

/// The enter route's work: the checks, then, for a navigation, the ticket and its redirect.
async fn issue(state: &AppState, peer: SocketAddr, machine_id: &str, headers: &HeaderMap) -> Response {
    let Some(value) = cookie_value(headers) else {
        return refused(StatusCode::UNAUTHORIZED, "unauthenticated", "Sign in to the Hub first");
    };
    // The web client asks first (a request that keeps the JSON) and then follows with the
    // navigation: the ask only looks at a single-use proof, the navigation spends it.
    let navigation = super::relay::is_navigation(&Method::GET, headers);
    // Behind the TLS proxy the socket peer is the loopback: the address is the proxy's header.
    let ip = crate::client_address::peer_ip(peer, headers);
    let machine_id = machine_id.to_owned();
    let admitted = match admit_session(state, &machine_id, &value, ip, navigation).await {
        Ok(admitted) => admitted,
        Err(refusal) => return refusal,
    };
    if !navigation {
        // The ask spent no proof, so it gets no ticket: only the navigation that spends the proof
        // is handed the page. An ask that was handed a ticket let a script on the Hub's origin open
        // machines for sixty seconds without spending (docs/implement/hub-enter-proof-2026-12-04.md).
        log_info!("tunnel enter asked machine={machine_id} account={}", admitted.owner.account_id);
        return Response::builder().status(StatusCode::NO_CONTENT).header(header::CACHE_CONTROL, "no-store").body(Body::empty()).expect("static response parts are valid");
    }
    let ticket = state.hub.tunnels().issue_ticket(Ticket::new(&machine_id, &admitted.owner, ip), state.tunnel.config.ticket_ttl);
    // The ticket value goes into the Location and is logged nowhere.
    let location = format!("{}{}?ticket={ticket}", state.origin.url(), page_url(&machine_id));
    log_info!("tunnel enter machine={machine_id} account={}", admitted.owner.account_id);
    redirect(&location, &[])
}

/// 303 to `location` with these `Set-Cookie` headers; never cached.
fn redirect(location: &str, set_cookies: &[String]) -> Response {
    let mut builder = Response::builder()
        .status(StatusCode::SEE_OTHER)
        .header(header::LOCATION, location)
        .header(header::CACHE_CONTROL, "no-store");
    for cookie in set_cookies {
        builder = builder.header(header::SET_COOKIE, cookie);
    }
    builder.body(Body::empty()).expect("static response parts are valid")
}

/// `%XX` of a query value (the Hub issues tickets of base64url characters, so a browser that
/// percent-encodes `-` or `_` is still understood).
fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                let high = (bytes[index + 1] as char).to_digit(16)?;
                let low = (bytes[index + 2] as char).to_digit(16)?;
                out.push((high * 16 + low) as u8);
                index += 3;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// The ticket a request redeems: `GET` of the machine's page root (`rest` is the path DSH
/// would get, `/`) with `?ticket=<t>`, and nothing else (any other request that carries the
/// parameter is relayed as it is). `None` without a well-formed ticket.
pub fn ticket_of(method: &Method, rest: &str, uri: &Uri) -> Option<String> {
    if method != Method::GET || rest.split('?').next() != Some("/") {
        return None;
    }
    let query = uri.query()?;
    for pair in query.split('&') {
        let Some((name, value)) = pair.split_once('=') else { continue };
        if name == "ticket" {
            let value = percent_decode(value)?;
            return sessions::looks_like_cookie_value(&value).then_some(value);
        }
    }
    None
}

/// The machine cookie of a request, when it carries a well-formed one.
pub fn machine_cookie_value(headers: &HeaderMap) -> Option<String> {
    let header = headers.get(header::COOKIE)?.to_str().ok()?;
    header.split(';').filter_map(|part| part.trim().split_once('=')).find(|(name, _)| *name == MACHINE_COOKIE_NAME).map(|(_, value)| value.to_owned()).filter(|value| sessions::looks_like_cookie_value(value))
}

/// `GET /m/<id>/?ticket=<t>`: redeem the ticket (once), set the machine cookie, answer 303 to
/// `/m/<id>/` without the ticket. A cookie the request already carries is replaced (the browser
/// entered again, maybe under another session). The redemption must come from the Hub session
/// that asked for the ticket (`hub_cookie`, the design of 2026-12-03, section 3: a ticket that
/// leaks into a log or a history is worthless without that session), and from the IP that
/// entered; either way the ticket is spent.
pub async fn redeem(state: &AppState, machine_id: &str, ticket: String, old_cookie: Option<String>, hub_cookie: Option<&str>, ip: IpAddr) -> Response {
    let Some(ticket) = state.hub.tunnels().take_ticket(&ticket) else {
        return refused(StatusCode::FORBIDDEN, "bad_ticket", "The ticket is not valid, was used, or expired");
    };
    let same_session = hub_cookie.filter(|value| sessions::looks_like_cookie_value(value)).is_some_and(|value| sessions::token_hash(value) == ticket.session_hash);
    if !same_session {
        log_info!("tunnel redeem refused machine={machine_id} account={} reason=session_changed", ticket.account_id);
        return refused(StatusCode::FORBIDDEN, "bad_ticket", "The ticket was issued for another session");
    }
    // The ticket redeems only from the IP that entered (2026-12-03); it is spent either way.
    if ticket.ip != ip {
        log_info!("tunnel redeem refused machine={machine_id} account={} reason=ip_changed", ticket.account_id);
        return refused(StatusCode::FORBIDDEN, "ip_changed", "Open the machine again from the device that entered it");
    }
    if !ticket.machine_id.eq_ignore_ascii_case(machine_id) {
        return refused(StatusCode::FORBIDDEN, "bad_ticket", "The ticket was issued for another machine");
    }
    let Some(accounts) = state.accounts.as_ref() else {
        return refused(StatusCode::SERVICE_UNAVAILABLE, "accounts_unavailable", "This Hub has no account store (DRC_PG_URL); nobody can sign in");
    };
    // The address is kept as the session's latest one (2026-12-16).
    let live = match accounts.whoami_hash_from(&ticket.session_hash, ip).await {
        Ok(live) => live,
        Err(AccountError::BadCredentials) => return refused(StatusCode::UNAUTHORIZED, "unauthenticated", "The Hub session the ticket was issued for ended"),
        Err(error) => return account_error(error, &state.origin),
    };
    // The last second factor turned off or removed between the enter and the redemption: no
    // machine cookie (the ticket is spent either way).
    if let Err(refusal) = super::relay::second_factor_gate(&ticket.machine_id, ticket.account_id, live.second_factor_on()) {
        return refusal;
    }
    let token = sessions::new_cookie_value();
    // The shorter of the Hub session and the cap; at least one second so a browser keeps the
    // cookie at all. A trusted device (Q1 of 2026-12-16): the trust's end stands in for the cap.
    // The person is asked for no proof until then, so the cap would guard nothing the trust does
    // not already hold; the cookie never outlives the trust, which a page's own reconnect after
    // it needs again.
    let now_ms = state.hub.now_ms();
    let cap_ms = u64::try_from(state.tunnel.config.machine_cookie_ttl.as_millis()).unwrap_or(u64::MAX);
    let cap_at_ms = live.trusted_until(ticket.ip, now_ms).unwrap_or(now_ms.saturating_add(cap_ms));
    let expires_at_ms = live.expires_at_ms.min(cap_at_ms);
    let max_age = expires_at_ms.saturating_sub(now_ms).div_ceil(1000).max(1);
    if let Some(old) = &old_cookie {
        state.hub.tunnels().forget_machine_session(old);
    }
    state.hub.tunnels().bind_machine_session(
        token.clone(),
        MachineSession {
            machine_id: ticket.machine_id.clone(),
            session_hash: ticket.session_hash,
            account_id: ticket.account_id,
            ip: ticket.ip,
            expires_at_ms,
        },
    );
    let mut cookie = format!("{MACHINE_COOKIE_NAME}={token}; Path={}; HttpOnly; SameSite=Lax; Max-Age={max_age}", page_url(&ticket.machine_id));
    if state.origin.secure {
        cookie.push_str("; Secure");
    }
    log_info!("tunnel machine cookie set machine={} account={} max_age={max_age}", ticket.machine_id, ticket.account_id);
    // The page is open from here: the audit trail's connection record of the account.
    let opened = Event::new(kind::PAGE_OPENED, Actor::Account(ticket.account_id)).subject(ticket.account_id).machine(&ticket.machine_id).ip(ticket.ip);
    crate::router::record(state, opened.detail(serde_json::json!({ "cookieExpiresAtMs": expires_at_ms }))).await;
    redirect(&page_url(&ticket.machine_id), &[cookie])
}

fn refused(status: StatusCode, code: &str, message: &str) -> Response {
    super::relay::refused(status, code, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn only_the_page_root_redeems_a_well_formed_ticket() {
        let ticket = sessions::new_cookie_value();
        let uri: Uri = "/m/m1/?ticket={ticket}".replace("{ticket}", &ticket).parse().unwrap();
        // The Hub hands ticket_of the path DSH would get: the page root of the machine.
        assert_eq!(ticket_of(&Method::GET, "/", &uri).as_deref(), Some(ticket.as_str()));
        assert_eq!(ticket_of(&Method::POST, "/", &uri), None, "only GET");
        assert_eq!(ticket_of(&Method::GET, "/echo", &"/m/m1/echo?ticket=x".parse().unwrap()), None, "only the page root");
        assert_eq!(ticket_of(&Method::GET, "/", &format!("/m/m1/?a=1&ticket={ticket}&b=2").parse().unwrap()).as_deref(), Some(ticket.as_str()));
        assert_eq!(ticket_of(&Method::GET, "/", &"/m/m1/?ticket=junk".parse().unwrap()), None, "not a ticket this Hub issued");
        assert_eq!(ticket_of(&Method::GET, "/", &"/m/m1/".parse().unwrap()), None);
    }

    #[test]
    fn the_machine_cookie_is_read_by_name_and_the_enter_url_encodes_the_id() {
        let token = sessions::new_cookie_value();
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, HeaderValue::from_str(&format!("drc_session=other; drc_machine_session={token}; last=1")).unwrap());
        assert_eq!(machine_cookie_value(&headers).as_deref(), Some(token.as_str()));
        let mut junk = HeaderMap::new();
        junk.insert(header::COOKIE, HeaderValue::from_static("drc_machine_session=abc"));
        assert_eq!(machine_cookie_value(&junk), None, "not a value this Hub issued");
        assert_eq!(machine_cookie_value(&HeaderMap::new()), None);
        assert_eq!(encode_path_segment("lead-1.pc/a b"), "lead-1.pc%2Fa%20b");
        assert_eq!(enter_url("m1"), "/api/v0/machines/m1/enter");
        assert_eq!(page_url("m1"), "/m/m1/");
        assert_eq!(page_url("lead 1"), "/m/lead%201/");
        assert_eq!(page_url("m1"), "/m/m1/");
        assert_ne!(page_url("m1"), "/m/m10/", "one machine's cookie path is never the prefix of another's");
    }
}

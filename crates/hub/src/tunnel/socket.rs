//! The connection task of one gate on `/tunnel` (page-tunnel/0, "Connection").
//!
//! The first frame is the standard signed hello, run through exactly the `/ws` admission
//! ([`conn::on_text_frame`]: the credential check, closed mode, the key pin, replay and
//! replace rules), after two checks of its own: `role` is `host` and `caps` names
//! `drc.pagetunnel.v0`, else 1008. The Hub answers the standard welcome. The second frame is
//! the gate's `machine` announcement, whose id must be the hello's device id; the Hub registers
//! the machine and answers `tunnel-ready`. From then on binary frames are page-tunnel frames
//! under the heartbeat of `tunnel-ready` (a ping every interval, a pong within two, else 1008).
//! A WebSocket message of the gate's larger than one frame arrives as `data-more` pieces
//! closed by a `data` frame (2026-12-07); the Hub hands each piece to the stream's browser
//! side, which joins them ([`super::relay`]), and the text bit on a piece is an unknown type.
//!
//! The hello joins the Hub's peer table like a plugin Host, so the table may still push text
//! frames to this socket (ops addressed to the device); the gate ignores them
//! after `tunnel-ready`. The Hub sends no JSON heartbeat here.
//!
//! The join ticket (2026-12-03, owner decision: one command with a pasted link instead of an
//! administrator's grant command; [`crate::machine_join`]): a hello that carries
//! `join.ticket` and a device key that is not yet a registered machine (not on the allowlist)
//! takes the ticket before the admission sees the hello - closed mode admits allowlisted keys
//! only - and registers the key as a machine, granting nothing yet (the confirmation by matching code of 2026-12-03 21:10); then `welcome`, the
//! `machine` frame (which names it) and `tunnel-ready` follow as usual. The account confirms
//! on the Hub and the Hub sends the text frame `machine-confirmed`
//! ({"t":"machine-confirmed","grantExpiresAtMs":<ms or null>}) over the tunnel task's queue;
//! a refusal (`join_rejected`) or the machine's own `machine-leave` frame removes the machine
//! and closes its tunnel 1008. An invalid, expired or used ticket, or a ticket on a hello
//! without a key closes 1008 with a reason starting `bad_join_ticket` and
//! registers nothing. A registered key ignores the ticket (logged). A hello without `join` is
//! today's hello. A hello or a join that the account store could not decide closes 1013
//! `store_unavailable` with no error frame (R4 of the 2026-12-04 flow review): the ticket's take
//! and the key's registration are one transaction, so the gate tries again with the same ticket.
//! A hello with an account session (`auth.session`) is refused before its ticket is looked at
//! (2026-12-05, a finding of the independent review): the admission refuses it anyway, and a
//! ticket it carried stays unspent.

use std::net::IpAddr;
use std::sync::Arc;

use axum::extract::ws::{close_code, Message, WebSocket};
use base64::Engine;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::time::{self, MissedTickBehavior};

use page_tunnel::{ConnectionMessage, DecodeError, Frame, StreamId};

use super::registry::{NewMachine, StreamEvent, ToGate, CLOSE_MACHINE_LEFT, GATE_QUEUE};
use crate::audit::{self, kind, Actor, Event};
use crate::machine_grants;
use crate::machine_names;
use super::{capabilities_fit, frames, TunnelConfig, CAPABILITY};
use crate::conn::{self, ConnConfig, Heartbeat, HeartbeatAction, Outcome, Session};
use crate::hub::{close_frame, message_bytes, Hub, Outbound, CLOSE_ADMISSION, CLOSE_STORE_UNAVAILABLE, OUTBOUND_QUEUE};
use crate::proto::{self, HubError};
use crate::{allowlist, log_info, log_warn, machine_join};

/// 1008 close reason of a hello that is not a gate's (role or caps).
pub const CLOSE_HELLO: &str = "a tunnel hello must be role host with caps drc.pagetunnel.v0";
/// 1008 close reason of a `machine` frame whose id is not the hello's device id.
pub const CLOSE_MACHINE_ID: &str = "the machine id must be the hello's deviceId";
/// 1008 close reason of a binary frame that does not decode or that the Hub never opened.
pub const CLOSE_BAD_FRAME: &str = "bad tunnel frame";
/// 1008 close reason when no pong came within two heartbeats.
pub const CLOSE_HEARTBEAT: &str = "heartbeat timeout";
/// 1008 close reason when neither hello nor `machine` arrived in time.
pub const CLOSE_SILENT: &str = "no tunnel hello";

/// The close code of a text frame's refusal: 1013 (try again later) for a store that did not
/// answer, 1008 for every refusal of the peer itself.
fn refusal_code(why: &str) -> u16 {
    if why == CLOSE_STORE_UNAVAILABLE {
        close_code::AGAIN
    } else {
        close_code::POLICY
    }
}

/// What the loop does after one text frame.
enum Step {
    Continue,
    Reply(Value),
    /// Write the frame, then the 1008 close.
    Refuse(Value, &'static str),
    /// The 1008 close alone.
    Close(&'static str),
    /// The 1008 close alone, with a reason built at run time (the join ticket's).
    CloseWhy(String),
}

/// Serve one accepted `/tunnel` socket until it closes.
pub async fn handle(mut socket: WebSocket, hub: Arc<Hub>, conn: ConnConfig, cfg: TunnelConfig, ip: IpAddr) {
    let conn_id = hub.alloc_conn_id();
    let _live = hub.track();
    let tunnels = hub.tunnels().clone();
    let (out, mut peer_rx) = Outbound::channel(OUTBOUND_QUEUE);
    // The same queue's byte counter, to release the budget of every frame written.
    let queued = out.clone();
    let mut session = Session::new(conn_id, out, conn);
    let (gate_tx, mut gate_rx) = mpsc::channel::<ToGate>(GATE_QUEUE);
    // A sender of our own: the queue never reads as closed while this task runs.
    let keepalive = gate_tx.clone();
    let limits = cfg.limits();
    let mut heartbeat = Heartbeat::new(2);
    let mut ticker = time::interval(cfg.heartbeat);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    ticker.tick().await; // the first tick completes immediately
    let mut silent_ticks: u32 = 0;
    // The machine this tunnel serves, once `machine` was accepted, and since when.
    let mut machine: Option<String> = None;
    let mut online_since_ms: Option<u64> = None;
    let mut reason = "peer-closed";
    let mut close: Option<Message> = None;
    log_info!("tunnel open conn={conn_id}");

    loop {
        // `on_text` accepted the machine in the previous turn: its time online starts there.
        if machine.is_some() && online_since_ms.is_none() {
            online_since_ms = Some(hub.now_ms());
        }
        tokio::select! {
            frame = socket.recv() => {
                match frame {
                    None | Some(Ok(Message::Close(_))) => break,
                    Some(Err(e)) => {
                        log_warn!("tunnel read error conn={conn_id} error={e}");
                        reason = "read-error";
                        break;
                    }
                    // WebSocket-level ping/pong are answered by tungstenite itself.
                    Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Text(body))) => match on_text(&hub, &tunnels, &mut session, &gate_tx, &cfg, body.as_str(), &mut machine, ip).await {
                        Step::Continue => {}
                        // A reply was never queued, so it releases no budget (as conn::handle).
                        Step::Reply(reply) => {
                            if socket.send(session.encode(reply)).await.is_err() {
                                reason = "write-error";
                                break;
                            }
                        }
                        Step::Refuse(reply, why) => {
                            let _ = socket.send(session.encode(reply)).await;
                            close = Some(close_frame(refusal_code(why), why));
                            reason = "tunnel-refused";
                            break;
                        }
                        Step::Close(why) => {
                            close = Some(close_frame(refusal_code(why), why));
                            reason = "tunnel-refused";
                            break;
                        }
                        Step::CloseWhy(why) => {
                            close = Some(close_frame(refusal_code(&why), &why));
                            reason = "tunnel-refused";
                            break;
                        }
                    },
                    Some(Ok(Message::Binary(data))) => {
                        let Some(id) = machine.as_deref() else {
                            log_warn!("tunnel binary frame before tunnel-ready conn={conn_id} bytes={}", data.len());
                            close = Some(close_frame(close_code::POLICY, CLOSE_BAD_FRAME));
                            reason = "tunnel-refused";
                            break;
                        };
                        match on_binary(&tunnels, id, &data, &limits, &mut heartbeat) {
                            BinaryStep::Continue => {}
                            BinaryStep::Send(frame) => {
                                let bytes = page_tunnel::encode(&frame);
                                if socket.send(Message::Binary(bytes)).await.is_err() {
                                    reason = "write-error";
                                    break;
                                }
                            }
                            BinaryStep::Close(why) => {
                                close = Some(close_frame(close_code::POLICY, why));
                                reason = "tunnel-refused";
                                break;
                            }
                        }
                    }
                }
            }
            out = peer_rx.recv() => {
                match out {
                    // The Hub dropped this peer from the table (slow consumer).
                    None => {
                        close = Some(close_frame(close_code::POLICY, "dropped by hub"));
                        reason = "hub-dropped";
                        break;
                    }
                    Some(frame @ Message::Close(_)) => {
                        let _ = socket.send(frame).await;
                        reason = "hub-close";
                        break;
                    }
                    Some(msg) => {
                        let bytes = message_bytes(&msg);
                        if socket.send(msg).await.is_err() {
                            reason = "write-error";
                            break;
                        }
                        queued.written(bytes);
                    }
                }
            }
            to_gate = gate_rx.recv() => {
                match to_gate {
                    None => {
                        reason = "gate-queue-closed";
                        break;
                    }
                    Some(ToGate::Frame(frame)) => {
                        if socket.send(Message::Binary(page_tunnel::encode(&frame))).await.is_err() {
                            reason = "write-error";
                            break;
                        }
                    }
                    // A text frame of the connection phase the Hub sends after `tunnel-ready`:
                    // today `machine-confirmed`.
                    Some(ToGate::Text(text)) => {
                        if socket.send(Message::Text(text.into())).await.is_err() {
                            reason = "write-error";
                            break;
                        }
                    }
                    Some(ToGate::Close { why, reason: word }) => {
                        close = Some(close_frame(close_code::POLICY, why));
                        reason = word;
                        break;
                    }
                }
            }
            _ = ticker.tick() => {
                match machine.as_deref() {
                    None => {
                        silent_ticks += 1;
                        if silent_ticks >= 2 {
                            close = Some(close_frame(close_code::POLICY, CLOSE_SILENT));
                            reason = "silent";
                            break;
                        }
                    }
                    Some(_) => match heartbeat.tick() {
                        HeartbeatAction::Ping => {
                            if socket.send(Message::Binary(page_tunnel::encode(&Frame::Ping))).await.is_err() {
                                reason = "write-error";
                                break;
                            }
                        }
                        HeartbeatAction::Drop => {
                            close = Some(close_frame(close_code::POLICY, CLOSE_HEARTBEAT));
                            reason = "heartbeat-timeout";
                            break;
                        }
                    },
                }
            }
        }
    }
    let streams_before = machine.as_deref().map(|id| tunnels.stream_count(id)).unwrap_or(0);
    if let Some(id) = machine.as_deref() {
        let now_ms = hub.now_ms();
        tunnels.offline(conn_id, now_ms);
        let since = online_since_ms.unwrap_or(now_ms);
        let detail = serde_json::json!({ "reason": reason, "durationMs": now_ms.saturating_sub(since) });
        record(&hub, Event::new(kind::MACHINE_OFFLINE, Actor::Machine(id.to_owned())).ip(ip).detail(detail)).await;
        tunnels.publish_presence(hub.store().pool(), id, serde_json::json!({ "t": "machine.offline", "machineId": id, "at": now_ms })).await;
    }
    // Ask the session, not leave(): after hub.shutdown() the table is already empty.
    let was_joined = session.is_joined();
    hub.leave(conn_id);
    hub.flush_writes();
    drop(keepalive);
    log_info!("tunnel close conn={conn_id} reason={reason} was_joined={was_joined} machine={} streams={streams_before}", machine.as_deref().unwrap_or("<none>"));
    conn::finish(socket, close).await;
}

/// One text frame: the hello, then `machine`; anything else is refused or ignored.
#[allow(clippy::too_many_arguments)]
async fn on_text(hub: &Hub, tunnels: &super::registry::Tunnels, session: &mut Session, gate_tx: &super::registry::GateSender, cfg: &TunnelConfig, body: &str, machine: &mut Option<String>, ip: IpAddr) -> Step {
    if let Some(id) = machine.as_deref() {
        // After `tunnel-ready` the gate says two things in text: that it leaves, or that it
        // revokes an account's access to itself (mutual revocation, the evening of 2026-12-03).
        match serde_json::from_str::<ConnectionMessage>(body) {
            Ok(ConnectionMessage::MachineLeave) => return leave(hub, tunnels, id, ip).await,
            Ok(ConnectionMessage::RevokeAccess { account }) => return revoke_access(hub, tunnels, id, &account, ip).await,
            _ => {}
        }
        log_warn!("tunnel text frame after tunnel-ready ignored conn={} bytes={}", session.conn_id(), body.len());
        return Step::Continue;
    }
    let frame: Value = match serde_json::from_str(body) {
        Ok(frame) => frame,
        Err(_) => return Step::Refuse(HubError::bad_message("a tunnel frame must be JSON").to_frame(), CLOSE_BAD_FRAME),
    };
    if !session.is_joined() {
        if proto::frame_type(&frame) != Some(proto::T_HELLO) {
            return Step::Refuse(HubError::bad_message("the first frame on /tunnel must be the hello").to_frame(), CLOSE_BAD_FRAME);
        }
        match gate_hello(&frame) {
            Ok(()) => {}
            Err(message) => return Step::Refuse(HubError::unauthorized(message).to_frame(), CLOSE_HELLO),
        }
        // An account session in the hello is refused by the admission in every mode; refuse it
        // here first, so the ticket it may carry is not spent on a hello that cannot be admitted.
        if frame["auth"].get("session").is_some_and(|session| !session.is_null()) {
            log_warn!("tunnel hello refused conn={} reason=session", session.conn_id());
            return Step::Refuse(HubError::unauthorized(conn::SESSION_HELLO_REFUSED).to_frame(), CLOSE_ADMISSION);
        }
        // The join ticket, for a device key that is not yet a machine (the owner's decision of
        // 2026-12-03): before the admission, since closed mode admits allowlisted keys only.
        if let Some(step) = join_before_admission(hub, session.conn_id(), &frame, ip).await {
            return step;
        }
        // Exactly the /ws admission: credential, closed mode, pin, replay, replace.
        let outcome: Outcome = conn::on_text_frame(hub, session, body).await;
        let Outcome { reply, close, .. } = outcome;
        return match (reply, close) {
            // The store did not answer: the close alone, so the gate tries again later.
            (_, Some(CLOSE_STORE_UNAVAILABLE)) => Step::Close(CLOSE_STORE_UNAVAILABLE),
            (reply, Some(why)) => Step::Refuse(reply.unwrap_or_else(|| HubError::unauthorized(why).to_frame()), why),
            (Some(welcome), None) => Step::Reply(welcome),
            (None, None) => Step::Close(CLOSE_HELLO),
        };
    }
    let announced = match serde_json::from_str::<ConnectionMessage>(body) {
        Ok(ConnectionMessage::Machine { id, name, capabilities }) => (id, name, capabilities),
        _ => return Step::Refuse(HubError::bad_message("expected {\"t\":\"machine\",\"id\",\"name\",\"capabilities\"}").to_frame(), CLOSE_BAD_FRAME),
    };
    let (id, name, capabilities) = announced;
    let Some(device_id) = hub.device_of(session.conn_id()) else { return Step::Close("session ended") };
    if id.is_empty() || id.len() > proto::MAX_HELLO_FIELD_LEN || name.len() > proto::MAX_HELLO_FIELD_LEN || !capabilities_fit(&capabilities) {
        return Step::Refuse(HubError::bad_message("machine id and name must be 1 to 256 characters and capabilities at most 16 KiB").to_frame(), CLOSE_BAD_FRAME);
    }
    if id != device_id {
        log_warn!("tunnel machine refused conn={} device={device_id} reason={CLOSE_MACHINE_ID}", session.conn_id());
        return Step::Refuse(HubError::unauthorized(CLOSE_MACHINE_ID).to_frame(), CLOSE_MACHINE_ID);
    }
    tunnels.register(session.conn_id(), NewMachine { id: &id, name: &name, capabilities }, gate_tx.clone(), hub.now_ms());
    // Persist the announced name so it survives a Hub restart and shows for an offline machine
    // (docs/designs/hub-machine-name-2026-12-07.md); best-effort, the register still succeeds.
    if let Some(pool) = hub.store().pool() {
        if let Err(e) = machine_names::remember_name(pool, &id, &name, hub.now_ms()).await {
            log_warn!("tunnel machine name not persisted machine={id} error=\"{e}\"");
        }
    }
    *machine = Some(id.clone());
    log_info!("tunnel ready conn={} machine={id} heartbeat_ms={}", session.conn_id(), cfg.heartbeat.as_millis());
    tunnels.publish_presence(hub.store().pool(), &id, serde_json::json!({ "t": "machine.online", "machineId": id, "name": name.clone(), "at": hub.now_ms() })).await;
    record(hub, Event::new(kind::MACHINE_ONLINE, Actor::Machine(id.clone())).ip(ip).detail(serde_json::json!({ "name": name }))).await;
    Step::Reply(serde_json::to_value(cfg.tunnel_ready()).expect("tunnel-ready serializes"))
}

/// A hello that carries `join.ticket`: `None` when the admission should go on (no ticket, or a
/// key that is already a registered machine, which ignores it), the step to take otherwise.
///
/// The key is read from `hello.auth.pub` before the admission verifies the signature: that is
/// safe because nothing happens without a valid ticket, and whoever holds one may register any
/// key they choose (their own gate's); a forged signature then only wastes that holder's ticket.
/// The ticket's take and the key's registration are one transaction ([`machine_join::join`]): a
/// store that does not answer closes 1013 `store_unavailable`, spends nothing, and the gate
/// joins with the same ticket once it does (R4 of the 2026-12-04 flow review).
async fn join_before_admission(hub: &Hub, conn_id: proto::ConnId, frame: &Value, ip: IpAddr) -> Option<Step> {
    let ticket = frame["join"]["ticket"].as_str()?;
    let refused = |why: String| {
        log_warn!("tunnel join refused conn={conn_id} reason=bad_join_ticket {why}");
        Some(Step::CloseWhy(format!("bad_join_ticket {why}")))
    };
    let device_id = proto::str_field(frame, "deviceId").unwrap_or_default();
    let key: [u8; 32] = match frame["auth"]["pub"].as_str().and_then(|text| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(text).ok()).and_then(|bytes| bytes.try_into().ok()) {
        Some(key) => key,
        None => return refused("the hello carries no device key".to_owned()),
    };
    let Some(pool) = hub.store().pool() else {
        return refused("this Hub has no account store (DRC_PG_URL)".to_owned());
    };
    let deferred = |why: String| {
        log_warn!("tunnel join deferred conn={conn_id} reason={CLOSE_STORE_UNAVAILABLE} error=\"{why}\"");
        Some(Step::Close(CLOSE_STORE_UNAVAILABLE))
    };
    match allowlist::lookup(pool, &device_id).await {
        Ok(Some(_)) => {
            log_info!("tunnel join ticket ignored conn={conn_id} device={device_id} (a registered machine)");
            return None;
        }
        Ok(None) => {}
        Err(e) => return deferred(e.to_string()),
    }
    let taken = match machine_join::join(pool, ticket, device_id, &key, hub.now_ms()).await {
        Ok(taken) => taken,
        Err(machine_join::JoinError::Store(e)) => return deferred(e.to_string()),
        Err(error) => return refused(error.reason()),
    };
    log_info!("machine joined machine={device_id} account={} pending confirmation", taken.account_id);
    record(hub, Event::new(kind::MACHINE_JOINED, Actor::Machine(device_id.to_owned())).subject(taken.account_id).ip(ip)).await;
    let join_id = machine_join::join_id(&crate::sessions::token_hash(ticket));
    hub.tunnels().publish_presence_to(&[taken.account_id], serde_json::json!({ "t": "machine.joined", "machineId": device_id, "joinId": join_id, "matchCode": taken.match_code, "name": taken.name_hint, "at": hub.now_ms() }));
    None
}

/// Write an audit record at the Hub's clock, its machine named as the registry knows it;
/// nothing without the account store.
async fn record(hub: &Hub, event: Event) {
    if let Some(pool) = hub.store().pool() {
        let bus = hub.tunnels().bus();
        audit::record(pool, hub.now_ms(), audit::named_by(hub, event), Some(&bus)).await;
    }
}

/// The gate's `machine-leave` after `tunnel-ready` (owner decision of 2026-12-03 21:10): the
/// machine's allowlist row and grants go, the registry forgets it, and the tunnel closes 1008
/// `machine_left`. A store without PostgreSQL has nothing to remove; the machine is forgotten
/// alike. The step closes the socket: the loop's own `offline` then finds no machine to mark.
async fn leave(hub: &Hub, tunnels: &super::registry::Tunnels, machine_id: &str, ip: IpAddr) -> Step {
    match hub.store().pool() {
        Some(pool) => {
            // The label goes with the allowlist row: read it first, for the record.
            let label = audit::machine_label(pool, machine_id).await;
            // The audience BEFORE the leave deletes the grants: the former holders hear of it.
            let audience = super::registry::Tunnels::presence_audience(pool, machine_id).await;
            match machine_join::leave(pool, machine_id).await {
                Ok(removed) => {
                    log_info!("machine left machine={machine_id} allowlist_rows={} grant_rows={}", removed.allowlist_rows, removed.grant_rows);
                    // Recorded before the registry forgets the machine, so it keeps its announced name.
                    record(hub, Event::new(kind::MACHINE_LEFT, Actor::Machine(machine_id.to_owned())).machine_labelled(machine_id, label.as_deref()).ip(ip)).await;
                    tunnels.publish_presence_to(&audience, serde_json::json!({ "t": "machine.left", "machineId": machine_id, "at": hub.now_ms() }));
                }
                Err(e) => log_warn!("machine left machine={machine_id} but the store failed error=\"{e}\""),
            }
        }
        None => log_info!("machine left machine={machine_id} (no account store)"),
    }
    if let Some(tx) = tunnels.forget_machine(machine_id) {
        let _ = tx.try_send(ToGate::Close { why: CLOSE_MACHINE_LEFT, reason: "machine-left" });
    }
    Step::CloseWhy(CLOSE_MACHINE_LEFT.to_owned())
}

/// The gate's `revoke-access` after `tunnel-ready` (the evening decision of 2026-12-03): the
/// machine revokes the access of `account` (its id as a decimal string) to itself. The Hub
/// does what its own route does: the access becomes a tombstone (`access_revoked` from now
/// on), the account's streams close with `revoked`, and the gate gets `access-revoked` as the
/// answer. An account without an access changes nothing (logged and ignored); a store without
/// PostgreSQL only has the in-memory grants.
async fn revoke_access(hub: &Hub, tunnels: &super::registry::Tunnels, machine_id: &str, account: &str, ip: IpAddr) -> Step {
    let Ok(account_id) = account.parse::<i64>() else {
        log_warn!("tunnel revoke-access ignored machine={machine_id} reason=bad_account account={account:?}");
        return Step::Continue;
    };
    match hub.store().pool() {
        // The row's NOTIFY names this Hub as the writer, so its listener leaves the telling to
        // this call (the listener tells for a revoke of the command line).
        Some(pool) => match machine_grants::revoke(pool, machine_id, account_id, Some("machine")).await {
            Ok(Some(row)) => {
                crate::router::access_revoked(tunnels, machine_id, account_id, row.account.as_deref().unwrap_or(account), "machine");
                tunnels.revoke_presence(machine_id, account_id, hub.now_ms());
                record(hub, Event::new(kind::ACCESS_REVOKED, Actor::Machine(machine_id.to_owned())).subject(account_id).ip(ip)).await;
            }
            Ok(None) => log_info!("tunnel revoke-access machine={machine_id} account_id={account_id} had_access=false"),
            Err(e) => log_warn!("tunnel revoke-access machine={machine_id} account_id={account_id} failed error=\"{e}\""),
        },
        None => {
            if tunnels.revoke_memory(machine_id, account_id) {
                crate::router::access_revoked(tunnels, machine_id, account_id, account, "machine");
                tunnels.revoke_presence(machine_id, account_id, hub.now_ms());
            } else {
                log_info!("tunnel revoke-access machine={machine_id} account_id={account_id} had_access=false");
            }
        }
    }
    Step::Continue
}

/// The tunnel's own checks of a hello before the `/ws` admission sees it: role `host`, caps
/// with the tunnel capability, JSON encoding.
fn gate_hello(frame: &Value) -> Result<(), &'static str> {
    if proto::parse_hello(frame).is_err() {
        // The admission reports the exact shape problem; let it.
        return Ok(());
    }
    if frame.get("encoding").and_then(Value::as_str) == Some("protobuf") {
        return Err("a tunnel hello must use the JSON encoding");
    }
    let role = proto::str_field(frame, "role").unwrap_or_default();
    let caps = proto::parse_caps(frame).unwrap_or_default();
    if role != proto::Role::Host.as_str() || !caps.iter().any(|cap| cap == CAPABILITY) {
        return Err(CLOSE_HELLO);
    }
    Ok(())
}

/// What the loop does after one binary frame.
enum BinaryStep {
    Continue,
    Send(Frame),
    Close(&'static str),
}

/// One page-tunnel frame from the gate, for the machine `id`.
fn on_binary(tunnels: &super::registry::Tunnels, id: &str, data: &[u8], limits: &page_tunnel::Limits, heartbeat: &mut Heartbeat) -> BinaryStep {
    let conn_frame = match page_tunnel::decode_with_limits(data, limits) {
        Ok(frame) => frame,
        Err(DecodeError::Limit { ty, max, got }) => {
            // The stream is named in the header before the payload; it closes with limit.
            log_warn!("tunnel frame over the limit machine={id} type={ty} max={max} got={got}");
            if let Some(stream) = header_stream(data) {
                tunnels.close_stream(id, stream.get(), frames::CloseReason::new(frames::CloseCode::Limit, format!("{ty} payload over the limit of {max} bytes")), true);
            }
            return BinaryStep::Continue;
        }
        Err(e) => {
            log_warn!("tunnel bad frame machine={id} bytes={} error=\"{e}\"", data.len());
            return BinaryStep::Close(CLOSE_BAD_FRAME);
        }
    };
    match &conn_frame {
        Frame::Ping => BinaryStep::Send(Frame::Pong),
        Frame::Pong => {
            heartbeat.on_pong();
            BinaryStep::Continue
        }
        // The Hub opens streams; an open from the gate is a protocol error.
        Frame::Open { .. } => BinaryStep::Close(CLOSE_BAD_FRAME),
        Frame::Credit { stream, bytes } => {
            if !tunnels.credit(id, stream.get(), *bytes) {
                log_warn!("tunnel credit for no stream machine={id} stream={stream}");
            }
            BinaryStep::Continue
        }
        Frame::Head { stream, head } => delivered(tunnels, id, stream.get(), StreamEvent::Head(head.clone())),
        Frame::Data { stream, text, payload } => delivered(tunnels, id, stream.get(), StreamEvent::Data { text: *text, payload: payload.clone() }),
        // A piece of a WebSocket message (2026-12-07): the registry turns one on an HTTP stream
        // into body bytes; the browser side of a WebSocket joins the pieces.
        Frame::DataMore { stream, payload } => delivered(tunnels, id, stream.get(), StreamEvent::DataMore { payload: payload.clone() }),
        Frame::End { stream } => delivered(tunnels, id, stream.get(), StreamEvent::End),
        Frame::Close { stream, reason } => {
            // The gate's close goes through the Hub's own door: the browser side learns the reason.
            if !tunnels.close_stream(id, stream.get(), reason.clone(), false) {
                log_warn!("tunnel close for no stream machine={id} stream={stream}");
            }
            BinaryStep::Continue
        }
    }
}

fn delivered(tunnels: &super::registry::Tunnels, id: &str, stream: u32, event: StreamEvent) -> BinaryStep {
    match tunnels.inbound(id, stream, event) {
        super::registry::Inbound::Delivered => BinaryStep::Continue,
        super::registry::Inbound::Unknown => {
            log_warn!("tunnel frame for no stream machine={id} stream={stream} ignored");
            BinaryStep::Continue
        }
        super::registry::Inbound::Closed(code) => {
            log_warn!("tunnel stream closed by the Hub machine={id} stream={stream} code={}", code.as_str());
            BinaryStep::Continue
        }
    }
}

/// The stream a frame's header names (`None` for ping, pong, a truncated header or a
/// refusal before the id was validated).
fn header_stream(data: &[u8]) -> Option<StreamId> {
    let (_, _, stream) = page_tunnel::peek(data).ok()?;
    StreamId::new(stream)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tunnel::registry;

    #[test]
    fn the_stream_id_comes_from_the_header_even_when_the_payload_is_over_the_limit() {
        let frame = Frame::Data { stream: StreamId::new(517).unwrap(), text: false, payload: bytes::Bytes::from_static(&[]) };
        let bytes = page_tunnel::encode(&frame);
        assert_eq!(header_stream(&bytes).map(StreamId::get), Some(517));
        assert_eq!(header_stream(&page_tunnel::encode(&Frame::Ping)), None);
        assert_eq!(header_stream(&page_tunnel::encode(&Frame::Pong)), None);
        assert_eq!(header_stream(&[3, 0, 0]), None);
        assert_eq!(header_stream(&[]), None);
        assert_eq!(header_stream(&[3, 0, 0, 0, 0]), None, "a stream id of 0 names no stream");
    }

    /// A stream of a fake machine, as `on_binary` needs it.
    fn stream(tunnels: &registry::Tunnels, kind: registry::StreamKind) -> registry::StreamHandle {
        tunnels.register(7, registry::NewMachine { id: "m1", name: "fake", capabilities: Value::Null }, tokio::sync::mpsc::channel(registry::GATE_QUEUE).0, 0);
        tunnels.open_stream("m1", registry::StreamOwner { account_id: 1, session_hash: [1; 32] }, kind, registry::StreamEnds::new(10_000, None), 8, 65_536).expect("the stream opens")
    }

    /// The pieces of the contract of 2026-12-07 as the gate sends them: a `data-more` frame
    /// (type byte 9) reaches the stream's browser side as a piece, and on an HTTP stream as
    /// body bytes (the registry converts it there); the text bit (0x89) is an unknown type,
    /// which closes the tunnel like every other bad frame; a piece over `maxDataBytes` closes
    /// its stream with `limit`.
    #[test]
    fn a_data_more_frame_reaches_the_stream_and_the_text_bit_on_it_is_a_bad_frame() {
        let limits = page_tunnel::Limits::DEFAULT;
        let mut heartbeat = Heartbeat::new(2);
        let tunnels = registry::Tunnels::new();
        let mut socket = stream(&tunnels, registry::StreamKind::WebSocket);
        let mut body = stream(&tunnels, registry::StreamKind::Http);
        let frame = |id: u32, payload: &[u8]| -> Vec<u8> {
            let mut bytes = vec![0x09, 0, 0, 0, 0];
            bytes[1..5].copy_from_slice(&id.to_be_bytes());
            bytes.extend_from_slice(payload);
            bytes
        };
        let piece = frame(socket.id.get(), b"ab");
        let piece_http = frame(body.id.get(), b"cd");
        assert!(matches!(on_binary(&tunnels, "m1", &piece, &limits, &mut heartbeat), BinaryStep::Continue));
        assert_eq!(socket.rx.try_recv().expect("the piece"), StreamEvent::DataMore { payload: bytes::Bytes::from_static(b"ab") });
        assert!(matches!(on_binary(&tunnels, "m1", &piece_http, &limits, &mut heartbeat), BinaryStep::Continue));
        assert_eq!(body.rx.try_recv().expect("body bytes"), StreamEvent::Data { text: false, payload: bytes::Bytes::from_static(b"cd") });
        // The header of a piece names its stream, as a data frame's does.
        assert_eq!(header_stream(&piece), Some(socket.id));

        // The text bit is illegal on a piece: 0x89 is an unknown type, and the tunnel closes.
        let mut with_text = frame(socket.id.get(), b"x");
        with_text[0] = 0x89;
        assert_eq!(page_tunnel::decode(&with_text), Err(DecodeError::UnknownType(0x89)));
        assert!(matches!(on_binary(&tunnels, "m1", &with_text, &limits, &mut heartbeat), BinaryStep::Close(CLOSE_BAD_FRAME)));

        // A piece is bounded like a data frame: over it, its stream closes with limit.
        let small = page_tunnel::Limits::new(65_536, 8);
        let over = frame(socket.id.get(), &[0; 9]);
        assert_eq!(page_tunnel::decode_with_limits(&over, &small), Err(DecodeError::Limit { ty: page_tunnel::FrameType::DataMore, max: 8, got: 9 }));
        assert!(matches!(on_binary(&tunnels, "m1", &over, &small, &mut heartbeat), BinaryStep::Continue));
        let reason = match socket.rx.try_recv().expect("the Hub closed the stream") {
            StreamEvent::Closed { reason, by_hub: true } => reason,
            other => panic!("a closed event, got {other:?}"),
        };
        assert_eq!((reason.code, reason.message.as_str()), (frames::CloseCode::Limit, "data-more payload over the limit of 8 bytes"));
    }

    #[test]
    fn a_gate_hello_needs_the_host_role_and_the_tunnel_capability() {
        let base = serde_json::json!({ "t": "hello", "role": "host", "deviceId": "gate-1", "name": "gate-1", "room": "Home", "caps": ["drc.pagetunnel.v0"] });
        assert_eq!(gate_hello(&base), Ok(()));
        let mut ctrl = base.clone();
        ctrl["role"] = serde_json::json!("ctrl");
        assert_eq!(gate_hello(&ctrl), Err(CLOSE_HELLO));
        let mut caps = base.clone();
        caps["caps"] = serde_json::json!(["drc.noise.v1"]);
        assert_eq!(gate_hello(&caps), Err(CLOSE_HELLO));
        let mut none = base.clone();
        none.as_object_mut().unwrap().remove("caps");
        assert_eq!(gate_hello(&none), Err(CLOSE_HELLO));
        let mut protobuf = base;
        protobuf["encoding"] = serde_json::json!("protobuf");
        assert_eq!(gate_hello(&protobuf), Err("a tunnel hello must use the JSON encoding"));
        let mut both = serde_json::json!({ "t": "hello", "role": "both", "deviceId": "g", "name": "g", "room": "home", "caps": ["drc.pagetunnel.v0"] });
        both["role"] = serde_json::json!("host");
        assert_eq!(gate_hello(&both), Ok(()));
    }
}

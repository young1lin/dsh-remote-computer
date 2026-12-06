//! The text frames of the tunnel after the standard hello and welcome (contract:
//! "Connection"): the gate's `machine` announcement, the Hub's `tunnel-ready` answer, and
//! the two frames of the join confirmation (2026-12-03): the Hub's `machine-confirmed` once
//! the account confirmed the join by the matching code, and the gate's `machine-leave` when
//! the machine leaves this Hub; and the two frames of mutual revocation (the evening decisions
//! of 2026-12-03): the Hub's `access-revoked` once an account's access to the machine is gone,
//! and the gate's `revoke-access` by which the machine revokes an account's access itself.
//!
//! Both are JSON tagged by `t`. Unknown fields are ignored like everywhere in this codec; an
//! unknown `t` does not decode, so a reader that also expects the Hub's JSON frames (`welcome`,
//! `error`, `pong`) tries the Hub's parser first or looks at `t` itself.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::limits::Limits;
use crate::{DEFAULT_HEARTBEAT_MS, DEFAULT_MAX_DATA_BYTES, DEFAULT_MAX_HEADER_BYTES, DEFAULT_MAX_STREAMS};

/// The capability a gate lists in its hello `caps` (contract: "Connection").
pub const CAPABILITY: &str = "drc.pagetunnel.v0";

/// A text frame of the tunnel connection phase (contract: "Connection").
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum ConnectionMessage {
    /// Gate -> Hub right after the `welcome`: which machine the tunnel serves.
    Machine {
        /// The gate's device key id; the Hub keeps one tunnel per id.
        id: String,
        /// The display name.
        name: String,
        /// Free JSON the page may show; never parsed by the Hub.
        capabilities: Value,
    },
    /// Hub -> gate: the tunnel is open, with its heartbeat and limits.
    #[serde(rename_all = "camelCase")]
    TunnelReady {
        /// The heartbeat interval in milliseconds.
        heartbeat_ms: u32,
        /// Concurrent streams per tunnel.
        max_streams: u32,
        /// Header JSON at most this many bytes.
        max_header_bytes: u32,
        /// One data frame at most this many bytes.
        max_data_bytes: u32,
    },
    /// Hub -> gate after `tunnel-ready`: the account confirmed the join by the matching code,
    /// so the grant stands from now - until `grant_expires_at_ms` (never when `null`).
    #[serde(rename_all = "camelCase")]
    MachineConfirmed {
        grant_expires_at_ms: Option<u64>,
    },
    /// Gate -> Hub after `tunnel-ready`: the machine leaves this Hub; the Hub forgets it and
    /// closes the tunnel with 1008 `machine_left`.
    MachineLeave,
    /// Hub -> gate: an account's access to this machine is gone (revoked on the Hub, or by the
    /// gate's `revoke-access`); its streams are already closed with `revoked`.
    AccessRevoked {
        /// The account's id on the Hub, as a decimal string.
        account: String,
        /// The account's display name, for the machine's log.
        name: String,
    },
    /// Gate -> Hub after `tunnel-ready`: the machine revokes `account`'s access to itself; the
    /// Hub answers `access-revoked` once the access is gone.
    RevokeAccess { account: String },
}

impl ConnectionMessage {
    /// The gate's announcement.
    pub fn machine(id: impl Into<String>, name: impl Into<String>, capabilities: Value) -> ConnectionMessage {
        ConnectionMessage::Machine { id: id.into(), name: name.into(), capabilities }
    }

    /// The Hub's answer with the contract's defaults (contract: "Connection").
    pub fn tunnel_ready() -> ConnectionMessage {
        ConnectionMessage::TunnelReady {
            heartbeat_ms: DEFAULT_HEARTBEAT_MS,
            max_streams: DEFAULT_MAX_STREAMS,
            max_header_bytes: DEFAULT_MAX_HEADER_BYTES,
            max_data_bytes: DEFAULT_MAX_DATA_BYTES,
        }
    }

    /// The payload limits a `tunnel-ready` announced.
    pub fn limits(&self) -> Option<Limits> {
        match self {
            ConnectionMessage::TunnelReady { max_header_bytes, max_data_bytes, .. } => Some(Limits::new(*max_header_bytes, *max_data_bytes)),
            ConnectionMessage::Machine { .. } | ConnectionMessage::MachineConfirmed { .. } | ConnectionMessage::MachineLeave | ConnectionMessage::AccessRevoked { .. } | ConnectionMessage::RevokeAccess { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_wire_shapes_are_the_contract_strings() {
        let machine = ConnectionMessage::machine("m1", "Office PC", json!({ CAPABILITY: {} }));
        assert_eq!(serde_json::to_string(&machine).unwrap(), r#"{"t":"machine","id":"m1","name":"Office PC","capabilities":{"drc.pagetunnel.v0":{}}}"#);
        assert_eq!(serde_json::to_string(&ConnectionMessage::tunnel_ready()).unwrap(), r#"{"t":"tunnel-ready","heartbeatMs":15000,"maxStreams":256,"maxHeaderBytes":65536,"maxDataBytes":1048576}"#);
        assert_eq!(serde_json::from_str::<ConnectionMessage>(r#"{"t":"tunnel-ready","heartbeatMs":15000,"maxStreams":256,"maxHeaderBytes":65536,"maxDataBytes":1048576}"#).unwrap(), ConnectionMessage::tunnel_ready());
        assert_eq!(serde_json::from_str::<ConnectionMessage>(&serde_json::to_string(&machine).unwrap()).unwrap(), machine);
    }

    #[test]
    fn the_limits_of_a_ready_tunnel_and_the_refusal_of_other_tags() {
        assert_eq!(ConnectionMessage::tunnel_ready().limits(), Some(Limits::DEFAULT));
        assert_eq!(ConnectionMessage::machine("m", "n", json!({})).limits(), None);
        for other in [r#"{"t":"welcome","connId":1}"#, r#"{"t":"machine"}"#, r#"{"id":"m"}"#] {
            assert!(serde_json::from_str::<ConnectionMessage>(other).is_err(), "{other}");
        }
        let unknown_field = r#"{"t":"machine","id":"m","name":"n","capabilities":{},"future":1}"#;
        assert!(serde_json::from_str::<ConnectionMessage>(unknown_field).is_ok());
        assert_eq!(CAPABILITY, "drc.pagetunnel.v0");
    }

    /// The join confirmation frames (2026-12-03 21:10) in both directions: the Hub's
    /// `machine-confirmed` with and without an expiry, the gate's `machine-leave`.
    #[test]
    fn the_join_confirmation_frames_round_trip_in_both_directions() {
        let until = ConnectionMessage::MachineConfirmed { grant_expires_at_ms: Some(1_700_000_000_000) };
        assert_eq!(serde_json::to_string(&until).unwrap(), r#"{"t":"machine-confirmed","grantExpiresAtMs":1700000000000}"#);
        assert_eq!(serde_json::from_str::<ConnectionMessage>(r#"{"t":"machine-confirmed","grantExpiresAtMs":1700000000000}"#).unwrap(), until);
        let never = ConnectionMessage::MachineConfirmed { grant_expires_at_ms: None };
        assert_eq!(serde_json::to_string(&never).unwrap(), r#"{"t":"machine-confirmed","grantExpiresAtMs":null}"#);
        assert_eq!(serde_json::from_str::<ConnectionMessage>(r#"{"t":"machine-confirmed","grantExpiresAtMs":null}"#).unwrap(), never);
        assert_eq!(serde_json::to_string(&ConnectionMessage::MachineLeave).unwrap(), r#"{"t":"machine-leave"}"#);
        assert_eq!(serde_json::from_str::<ConnectionMessage>(r#"{"t":"machine-leave"}"#).unwrap(), ConnectionMessage::MachineLeave);
        // An expiry that is not a number does not decode; a missing one is null (never).
        assert!(serde_json::from_str::<ConnectionMessage>(r#"{"t":"machine-confirmed","grantExpiresAtMs":"soon"}"#).is_err());
        assert_eq!(serde_json::from_str::<ConnectionMessage>(r#"{"t":"machine-confirmed"}"#).unwrap(), never);
        // The mutual revocation frames (2026-12-03, evening): the account id is a string.
        let revoked = ConnectionMessage::AccessRevoked { account: "7".to_owned(), name: "liam".to_owned() };
        assert_eq!(serde_json::to_string(&revoked).unwrap(), r#"{"t":"access-revoked","account":"7","name":"liam"}"#);
        assert_eq!(serde_json::from_str::<ConnectionMessage>(r#"{"t":"access-revoked","account":"7","name":"liam"}"#).unwrap(), revoked);
        let revoke = ConnectionMessage::RevokeAccess { account: "7".to_owned() };
        assert_eq!(serde_json::to_string(&revoke).unwrap(), r#"{"t":"revoke-access","account":"7"}"#);
        assert_eq!(serde_json::from_str::<ConnectionMessage>(r#"{"t":"revoke-access","account":"7"}"#).unwrap(), revoke);
        assert_eq!(until.limits(), None);
        assert_eq!(ConnectionMessage::MachineLeave.limits(), None);
        assert_eq!(revoked.limits(), None);
        assert_eq!(revoke.limits(), None);
    }
}

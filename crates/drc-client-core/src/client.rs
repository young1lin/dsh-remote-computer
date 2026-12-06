//! The hello frame a gate sends: what the device says about itself and the credential it
//! carries. The gate's connection itself is the gate crate's (`crates/gate/src/tunnel.rs`);
//! nothing here opens a socket.

use crate::hello_auth::{self, HelloSigner};
use drc_protocol::Role;
use serde_json::{json, Value};

/// What the hello carries about this device.
#[derive(Clone, Debug)]
pub struct Device {
    pub role: Role,
    pub device_id: String,
    pub name: String,
    pub room: String,
    pub dsh_version: Option<String>,
    pub plugin_version: Option<String>,
    /// The device's hello credential signer (its persisted Ed25519 key). `None` sends a plain
    /// hello, which the Hub lists as `auth: false` and refuses once the device id is pinned
    /// (1008 "device key required").
    pub hello_auth: Option<HelloSigner>,
}

impl Device {
    /// The hello frame of one connection. With a signer every call carries a fresh `auth` nonce
    /// and timestamp, so a hello is never replayable onto another connection (the Hub refuses a
    /// reused nonce and pins the first key of the device id).
    pub fn hello_frame(&self) -> Value {
        let mut hello = json!({ "t": "hello", "role": self.role.as_str(), "deviceId": &self.device_id, "name": &self.name, "room": &self.room });
        if let Some(v) = &self.dsh_version {
            hello["dshVersion"] = json!(v);
        }
        if let Some(v) = &self.plugin_version {
            hello["pluginVersion"] = json!(v);
        }
        if let Some(signer) = &self.hello_auth {
            hello["auth"] = hello_auth::to_json(&signer.credential(&self.room, &self.device_id, self.role));
        }
        hello
    }

    /// The hello frame advertising `caps` (`hello.caps`, absent when empty; the Hub validates
    /// the strings, see `drc_protocol::parse_caps`).
    pub fn hello_frame_advertising(&self, caps: &[String]) -> Value {
        let mut hello = self.hello_frame();
        if !caps.is_empty() {
            hello["caps"] = json!(caps);
        }
        hello
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hello_auth::verify;
    use drc_protocol::{parse_hello, Hello, HelloAuth};

    const SEED: [u8; 32] = [7u8; 32];

    fn device() -> Device {
        Device {
            role: Role::Host,
            device_id: "dsh-0123456789ab".into(),
            name: "gate".into(),
            room: "Home".into(),
            dsh_version: None,
            plugin_version: None,
            hello_auth: Some(HelloSigner::from_seed(&SEED)),
        }
    }

    fn auth_of(frame: &Value) -> HelloAuth {
        let text = |key: &str| frame.pointer(&format!("/auth/{key}")).and_then(Value::as_str).unwrap_or_else(|| panic!("auth.{key} must be a string: {frame}")).to_owned();
        HelloAuth {
            key_id: text("keyId"),
            public_key: text("pub"),
            signature: text("sig"),
            ts: frame.pointer("/auth/ts").and_then(Value::as_u64).unwrap_or_else(|| panic!("auth.ts must be a number: {frame}")),
            nonce: text("nonce"),
            session: frame.pointer("/auth/session").and_then(Value::as_str).map(str::to_owned),
        }
    }

    fn hello_of(frame: &Value) -> Hello {
        Hello { role: Role::Host, device_id: "dsh-0123456789ab".into(), name: "gate".into(), room: "Home".into(), auth: Some(auth_of(frame)), caps: Vec::new() }
    }

    #[test]
    fn every_hello_of_one_device_carries_a_fresh_nonce_and_a_valid_credential() {
        let device = device();
        let nonce = |f: &Value| f.pointer("/auth/nonce").and_then(Value::as_str).unwrap_or_default().to_owned();
        let first = device.hello_frame();
        let second = device.hello_frame();
        assert_eq!(nonce(&first).len(), 43);
        assert_ne!(nonce(&first), nonce(&second), "a nonce is never reused across connections");
        for frame in [&first, &second] {
            let auth = auth_of(frame);
            let credential = verify(&hello_of(frame), &auth, auth.ts).expect("the hello we built verifies");
            assert_eq!(credential.key, HelloSigner::from_seed(&SEED).public_key());
        }
        // Without a signer the frame stays a plain hello: no credential, no claim of one.
        let plain = Device { hello_auth: None, ..device };
        assert!(plain.hello_frame().get("auth").is_none());
    }

    #[test]
    fn advertised_caps_ride_the_hello_only_when_given() {
        let device = device();
        assert!(device.hello_frame().get("caps").is_none(), "the plain hello is unchanged");
        assert!(device.hello_frame_advertising(&[]).get("caps").is_none(), "no key without caps");
        let caps = vec!["drc.pagetunnel.v0".to_owned(), "future.cap-2".to_owned()];
        let advertised = device.hello_frame_advertising(&caps);
        assert_eq!(advertised["caps"], json!(["drc.pagetunnel.v0", "future.cap-2"]));
        assert!(advertised.get("auth").is_some(), "the credential is still there");
        assert_eq!(parse_hello(&advertised).unwrap().caps, caps, "the Hub's parser reads them back");
    }
}

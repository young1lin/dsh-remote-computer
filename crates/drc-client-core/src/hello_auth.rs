//! The hello credential, client side: the proof that a device id is not self-declared.
//!
//! Every hello the gate sends carries `auth`: an Ed25519 signature under the device's persisted
//! signing key over the canonical statement of `drc_protocol::hello_auth_statement`. The wire
//! shape, the statement and the limits are the protocol's (`HelloAuth`); this module builds a
//! credential with a fresh nonce and timestamp per connection and verifies one the way the Hub
//! does (shape, the five-minute window, the signature), so tests can check a credential without
//! a running Hub.
//!
//! One key per device id, forever: the Hub pins the first verified key of a `deviceId` and
//! refuses another with 1008 "device key changed", so the signer always comes from the stored
//! `identity.json` (`IdentityStore`), which never re-mints over an existing file.

use crate::identity::hex;
use rand::RngCore;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use drc_protocol::{
    hello_auth_statement, hello_auth_ts_fresh, is_base64url_raw, Hello, HelloAuth, Role, HELLO_AUTH_KEY_BYTES, HELLO_AUTH_KEY_ID_MAX_CHARS,
    HELLO_AUTH_SIG_BYTES,
};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};

/// base64url (RFC 4648 section 5) without padding: the encoding of `pub`, `sig` and `nonce`.
pub fn b64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Hex characters of `sha256(pub)` the key label carries (the Node reference's `HELLO_AUTH_KEY_ID_HEX`).
pub const KEY_ID_HEX_CHARS: usize = 8;

/// The key label: the first 8 hex characters of `sha256(public_key)`. A label only, never signed:
/// the pinned public key is the identity, the label just tells keys of one device apart.
pub fn key_id(public_key: &[u8; HELLO_AUTH_KEY_BYTES]) -> String {
    hex(&Sha256::digest(public_key))[..KEY_ID_HEX_CHARS].to_owned()
}

/// A fresh 32-byte nonce from the operating system CSPRNG.
fn random_nonce32() -> [u8; 32] {
    let mut nonce = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    nonce
}

/// Milliseconds since the epoch (the `ts` of a credential).
pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// The signer a connection holds: one device key, a fresh credential per hello.
#[derive(Clone)]
pub struct HelloSigner {
    signing: SigningKey,
}

impl HelloSigner {
    pub fn new(signing: SigningKey) -> Self {
        HelloSigner { signing }
    }

    /// The signer of a stored identity seed.
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        HelloSigner { signing: SigningKey::from_bytes(seed) }
    }

    /// The 32 raw bytes of the Ed25519 verifying key: the identity the Hub pins.
    pub fn public_key(&self) -> [u8; HELLO_AUTH_KEY_BYTES] {
        self.signing.verifying_key().to_bytes()
    }

    pub fn key_id(&self) -> String {
        key_id(&self.public_key())
    }

    /// The credential of one hello: a fresh 32-byte nonce and the current time. Never reuse a
    /// credential: the Hub accepts a nonce once per device inside the window (1008 "hello auth replay").
    pub fn credential(&self, room: &str, device_id: &str, role: Role) -> HelloAuth {
        self.credential_with(room, device_id, role, random_nonce32(), now_ms())
    }

    /// The credential for a given nonce and `ts` (the fixed vector of the protocol tests passes them).
    pub fn credential_with(&self, room: &str, device_id: &str, role: Role, nonce: [u8; HELLO_AUTH_KEY_BYTES], ts: u64) -> HelloAuth {
        let public_key = self.public_key();
        let nonce = b64url(&nonce);
        let statement = hello_auth_statement(room, device_id, role, &nonce, ts);
        HelloAuth {
            key_id: key_id(&public_key),
            public_key: b64url(&public_key),
            signature: b64url(&self.signing.sign(statement.as_bytes()).to_bytes()),
            ts,
            nonce,
            // Without a session token the statement has five members (the key goes on the allowlist).
            session: None,
        }
    }
}

impl std::fmt::Debug for HelloSigner {
    /// The key label only: a signer must never print its seed or public key into a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HelloSigner").field("key_id", &self.key_id()).finish()
    }
}

/// `auth` as the JSON object of a hello (the order is the documented one; the object is not signed).
pub fn to_json(auth: &HelloAuth) -> serde_json::Value {
    serde_json::json!({
        "keyId": auth.key_id,
        "pub": auth.public_key,
        "sig": auth.signature,
        "ts": auth.ts,
        "nonce": auth.nonce
    })
}

/// A credential whose signature verified under its key. The caller still decides whether the key
/// is the trusted one; nothing here says the key is pinned or authorized.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credential {
    /// The client's label of the key (not signed, never a substitute for the key).
    pub key_id: String,
    /// The raw 32-byte Ed25519 verifying key the signature verified under.
    pub key: [u8; HELLO_AUTH_KEY_BYTES],
    /// The raw 32-byte per-connection nonce.
    pub nonce: [u8; HELLO_AUTH_KEY_BYTES],
    /// The statement's `ts`.
    pub ts: u64,
}

/// Why a credential did not verify, in the Hub's order: shape, then window, then signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthRefusal {
    /// A field is not what the wire shape allows (the field name).
    Shape(&'static str),
    /// `auth.ts` is further than `HELLO_AUTH_MAX_SKEW_MS` from the verifier's clock.
    Stale,
    /// `auth.sig` does not verify under `auth.pub` for this hello (or either does not decode).
    Signature,
}

impl AuthRefusal {
    /// A fixed sentence, safe to log (no key material).
    pub fn reason(self) -> &'static str {
        match self {
            AuthRefusal::Shape(field) => match field {
                "keyId" => "hello.auth.keyId must be 1 to 64 printable characters",
                "pub" => "hello.auth.pub must be unpadded base64url of a 32-byte Ed25519 public key",
                "sig" => "hello.auth.sig must be unpadded base64url of a 64-byte Ed25519 signature",
                "nonce" => "hello.auth.nonce must be unpadded base64url of 32 bytes",
                "ts" => "hello.auth.ts must be a non-negative integer (ms since the epoch)",
                _ => "hello.auth is malformed",
            },
            AuthRefusal::Stale => "hello.auth.ts is more than 5 minutes from the verifier clock",
            AuthRefusal::Signature => "hello.auth.sig does not verify under hello.auth.pub for this hello",
        }
    }
}

fn decode_raw(text: &str, len: usize) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok().filter(|bytes| bytes.len() == len)
}

/// Verify `auth` for `hello` at `now_ms` the way the Hub does (`dsh-remote-hub::auth::verify`):
/// the shape of every field, then the timestamp window, then the Ed25519 signature over the
/// canonical statement. RFC 8032 strict verification, as the Hub uses: a non-canonical signature
/// or a small-order key is refused. Returns the key the statement verified under.
pub fn verify(hello: &Hello, auth: &HelloAuth, now_ms: u64) -> Result<Credential, AuthRefusal> {
    if auth.key_id.is_empty() || auth.key_id.chars().count() > HELLO_AUTH_KEY_ID_MAX_CHARS || auth.key_id.chars().any(char::is_control) {
        return Err(AuthRefusal::Shape("keyId"));
    }
    if !is_base64url_raw(&auth.public_key, HELLO_AUTH_KEY_BYTES) {
        return Err(AuthRefusal::Shape("pub"));
    }
    if !is_base64url_raw(&auth.signature, HELLO_AUTH_SIG_BYTES) {
        return Err(AuthRefusal::Shape("sig"));
    }
    if !is_base64url_raw(&auth.nonce, HELLO_AUTH_KEY_BYTES) {
        return Err(AuthRefusal::Shape("nonce"));
    }
    if !hello_auth_ts_fresh(auth.ts, now_ms) {
        return Err(AuthRefusal::Stale);
    }
    let key: [u8; HELLO_AUTH_KEY_BYTES] = decode_raw(&auth.public_key, HELLO_AUTH_KEY_BYTES).ok_or(AuthRefusal::Signature)?.try_into().expect("filtered to 32 bytes");
    let signature: [u8; HELLO_AUTH_SIG_BYTES] = decode_raw(&auth.signature, HELLO_AUTH_SIG_BYTES).ok_or(AuthRefusal::Signature)?.try_into().expect("filtered to 64 bytes");
    let nonce: [u8; HELLO_AUTH_KEY_BYTES] = decode_raw(&auth.nonce, HELLO_AUTH_KEY_BYTES).ok_or(AuthRefusal::Signature)?.try_into().expect("filtered to 32 bytes");
    let key = VerifyingKey::from_bytes(&key).map_err(|_| AuthRefusal::Signature)?;
    let statement = hello_auth_statement(&hello.room, &hello.device_id, hello.role, &auth.nonce, auth.ts);
    key.verify_strict(statement.as_bytes(), &Signature::from_bytes(&signature)).map_err(|_| AuthRefusal::Signature)?;
    Ok(Credential { key_id: auth.key_id.clone(), key: key.to_bytes(), nonce, ts: auth.ts })
}

#[cfg(test)]
mod tests {
    use super::*;
    use drc_protocol::HELLO_AUTH_MAX_SKEW_MS;

    /// RFC 8032 section 7.1, test vector 1: the seed of the protocol's fixed hello vector.
    const SEED: [u8; 32] = [
        0x9d, 0x61, 0xb1, 0x9d, 0xef, 0xfd, 0x5a, 0x60, 0xba, 0x84, 0x4a, 0xf4, 0x92, 0xec, 0x2c, 0xc4, 0x44, 0x49, 0xc5, 0x69, 0x7b, 0x32, 0x69, 0x19,
        0x70, 0x3b, 0xac, 0x03, 0x1c, 0xae, 0x7f, 0x60,
    ];
    const NONCE: [u8; 32] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31];
    const TS: u64 = 1_700_000_000_000;
    const EXPECTED_PUB: &str = "11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo";
    const EXPECTED_SIG: &str = "no63v-4eML7DqJqTgvDJYDh9ME60rOh1sUGIaPgddeIUmPyFCuJ0r3YO8ncKuvQatRKtR92f_L8q9jKyDrc_BQ";
    const EXPECTED_NONCE: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8";

    fn signer() -> HelloSigner {
        HelloSigner::from_seed(&SEED)
    }

    /// The fixed hello vector: device `dsh-a`, role host, room `Home`.
    fn vector_hello() -> (Hello, HelloAuth) {
        let auth = signer().credential_with("Home", "dsh-a", Role::Host, NONCE, TS);
        let hello = Hello { role: Role::Host, device_id: "dsh-a".into(), name: "dsh-a".into(), room: "Home".into(), auth: Some(auth.clone()), caps: Vec::new() };
        (hello, auth)
    }

    #[test]
    fn the_fixed_vector_is_built_byte_for_byte_through_the_public_api() {
        let (hello, auth) = vector_hello();
        assert_eq!(auth.public_key, EXPECTED_PUB);
        assert_eq!(auth.signature, EXPECTED_SIG);
        assert_eq!(auth.nonce, EXPECTED_NONCE);
        assert_eq!(auth.ts, TS);
        assert_eq!(auth.public_key.len(), 43);
        assert_eq!(auth.signature.len(), 86);
        // keyId is the first 8 hex of sha256(pub), derived from the key, never signed.
        let expected_key_id = hex(&Sha256::digest(signer().public_key()))[..8].to_owned();
        assert_eq!(auth.key_id, expected_key_id);
        // The statement the two sides sign is the canonical literal, member order and all.
        assert_eq!(
            hello_auth_statement("Home", "dsh-a", Role::Host, EXPECTED_NONCE, TS),
            r#"{"deviceId":"dsh-a","nonce":"AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8","role":"host","room":"Home","ts":1700000000000}"#
        );
        // What the client built is what the Hub-side verifier accepts.
        let credential = verify(&hello, &auth, TS).expect("the vector verifies");
        assert_eq!(credential.key, signer().public_key());
        assert_eq!(credential.nonce, NONCE);
        assert_eq!(credential.key_id, auth.key_id);
        assert_eq!(credential.ts, TS);
    }

    #[test]
    fn a_credential_of_another_hello_is_refused() {
        let (hello, auth) = vector_hello();
        assert!(verify(&hello, &auth, TS).is_ok());
        let with = |device: &str, room: &str, role: Role| Hello { role, device_id: device.into(), name: "x".into(), room: room.into(), auth: Some(auth.clone()), caps: Vec::new() };
        for (what, other) in [
            ("deviceId", with("dsh-b", "Home", Role::Host)),
            ("room", with("dsh-a", "Office", Role::Host)),
            ("role", with("dsh-a", "Home", Role::Ctrl)),
            ("role=both", with("dsh-a", "Home", Role::Both)),
        ] {
            assert_eq!(verify(&other, &auth, TS), Err(AuthRefusal::Signature), "a changed {what} must not verify");
        }
        // `ts` is a signed member: another value inside the window is a different statement.
        let later = HelloAuth { ts: TS + 1_000, ..auth.clone() };
        assert_eq!(verify(&hello, &later, TS + 1_000), Err(AuthRefusal::Signature), "a changed ts must not verify");
        // Outside the window it is stale before the signature is looked at.
        assert_eq!(verify(&hello, &later, later.ts + HELLO_AUTH_MAX_SKEW_MS + 1), Err(AuthRefusal::Stale));
        // A changed nonce is another statement; a changed signature does not verify.
        for (what, changed) in [
            ("nonce", HelloAuth { nonce: b64url(&[7u8; 32]), ..auth.clone() }),
            ("sig", HelloAuth { signature: b64url(&[0u8; 64]), ..auth.clone() }),
        ] {
            assert_eq!(verify(&hello, &changed, TS), Err(AuthRefusal::Signature), "a changed {what} must not verify");
        }
    }

    #[test]
    fn the_shape_is_checked_before_the_window_and_the_signature() {
        let (hello, auth) = vector_hello();
        for (field, changed) in [
            ("keyId", HelloAuth { key_id: String::new(), ..auth.clone() }),
            ("keyId", HelloAuth { key_id: "k".repeat(HELLO_AUTH_KEY_ID_MAX_CHARS + 1), ..auth.clone() }),
            ("pub", HelloAuth { public_key: b64url(&[0u8; 16]), ..auth.clone() }),
            ("pub", HelloAuth { public_key: format!("{}==", auth.public_key), ..auth.clone() }),
            ("sig", HelloAuth { signature: auth.signature[..80].to_owned(), ..auth.clone() }),
            ("nonce", HelloAuth { nonce: b64url(&[1u8; 16]), ..auth.clone() }),
        ] {
            assert_eq!(verify(&hello, &changed, TS), Err(AuthRefusal::Shape(field)), "a malformed {field} is refused");
        }
    }

    #[test]
    fn the_timestamp_window_is_five_minutes_either_way() {
        let (hello, auth) = vector_hello();
        assert!(verify(&hello, &auth, TS + HELLO_AUTH_MAX_SKEW_MS).is_ok());
        assert!(verify(&hello, &auth, TS - HELLO_AUTH_MAX_SKEW_MS).is_ok());
        assert_eq!(verify(&hello, &auth, TS + HELLO_AUTH_MAX_SKEW_MS + 1), Err(AuthRefusal::Stale));
        assert_eq!(verify(&hello, &auth, TS - HELLO_AUTH_MAX_SKEW_MS - 1), Err(AuthRefusal::Stale));
    }

    #[test]
    fn the_signer_never_repeats_a_nonce_and_labels_the_key_not_the_credential() {
        let signer = signer();
        let a = signer.credential("Home", "dsh-0123456789ab", Role::Ctrl);
        let b = signer.credential("Home", "dsh-0123456789ab", Role::Ctrl);
        assert_ne!(a.nonce, b.nonce, "a nonce is used once per connection");
        assert_eq!(a.nonce.len(), 43);
        assert_eq!(a.key_id, signer.key_id());
        assert_eq!(a.public_key, EXPECTED_PUB);
        // Both verify for their own timestamp.
        let hello = |auth: &HelloAuth| Hello { role: Role::Ctrl, device_id: "dsh-0123456789ab".into(), name: "gate".into(), room: "Home".into(), auth: Some(auth.clone()), caps: Vec::new() };
        assert!(verify(&hello(&a), &a, a.ts).is_ok());
        assert!(verify(&hello(&b), &b, b.ts).is_ok());
    }

    #[test]
    fn the_debug_form_of_a_signer_carries_no_key_material() {
        let text = format!("{:?}", signer());
        assert!(text.contains(&signer().key_id()), "{text}");
        assert!(!text.contains(&b64url(&SEED)), "the seed must not be printed");
        assert!(!text.contains(EXPECTED_PUB), "the public key is not printed either");
    }
}

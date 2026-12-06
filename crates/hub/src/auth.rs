//! Verification of the hello credential: the proof that a device id is not self-declared.
//!
//! The wire shape and the canonical statement live in `drc-protocol` (`HelloAuth`,
//! `hello_auth_statement`); this module decodes the base64url fields, checks the timestamp
//! window and verifies the Ed25519 signature under the presented key. Whether that key is
//! the one pinned for its `deviceId` is the peer table's decision (`Hub::join`), taken
//! under the table lock so that two first hellos of one device cannot both pin a key.

use base64::Engine;
use ed25519_dalek::{Signature, VerifyingKey};
use drc_protocol::{HELLO_AUTH_KEY_BYTES, HELLO_AUTH_SIG_BYTES, Hello, HelloAuth, hello_auth_statement_with_session, hello_auth_ts_fresh};

/// A credential whose signature verified under its key. The Hub still decides whether the
/// key is the pinned one; nothing here says the key is trusted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credential {
    /// The client's label of the key (not signed, never a substitute for the key).
    pub key_id: String,
    /// The raw 32-byte Ed25519 verifying key the signature verified under.
    pub key: [u8; HELLO_AUTH_KEY_BYTES],
    /// The raw 32-byte per-connection nonce; the Hub accepts it once per device.
    pub nonce: [u8; HELLO_AUTH_KEY_BYTES],
    /// The statement's `ts`.
    pub ts: u64,
    /// The login token the statement signed (`auth.session`), when the hello carried
    /// one. Its text, once, for admission to resolve; never logged and never stored as is.
    pub session: Option<String>,
}

/// Why a credential did not verify. Every case answers `unauthorized` and closes with 1008;
/// the close reason is also the last part of the error message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthRefusal {
    /// `auth.ts` is further than `HELLO_AUTH_MAX_SKEW_MS` from the Hub's clock.
    Stale,
    /// `auth.sig` does not verify under `auth.pub` (or either is not a well-formed key or
    /// signature once decoded).
    Signature,
}

impl AuthRefusal {
    /// The WebSocket close reason (1008) of the refusal.
    pub const fn close_reason(self) -> &'static str {
        match self {
            AuthRefusal::Stale => "hello auth timestamp outside the window",
            AuthRefusal::Signature => "hello auth signature invalid",
        }
    }

    /// The `error` message that precedes the close.
    pub const fn message(self) -> &'static str {
        match self {
            AuthRefusal::Stale => "hello.auth.ts is more than 5 minutes from the Hub clock (hello auth timestamp outside the window)",
            AuthRefusal::Signature => "hello.auth.sig does not verify under hello.auth.pub for this hello (hello auth signature invalid)",
        }
    }
}

/// Unpadded base64url of exactly `len` bytes, or `None` (the shape was checked at ingest;
/// a decode failure is still a refusal, never a panic).
fn decode_raw(text: &str, len: usize) -> Option<Vec<u8>> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(text).ok().filter(|bytes| bytes.len() == len)
}

/// Verify `auth` for `hello` at `now_ms`: the timestamp window, then the Ed25519 signature
/// over the canonical statement (RFC 8032 verification, strict: non-canonical signatures and
/// small-order keys are refused). Returns the key the statement verified under.
pub fn verify(hello: &Hello, auth: &HelloAuth, now_ms: u64) -> Result<Credential, AuthRefusal> {
    if !hello_auth_ts_fresh(auth.ts, now_ms) {
        return Err(AuthRefusal::Stale);
    }
    let key: [u8; HELLO_AUTH_KEY_BYTES] = decode_raw(&auth.public_key, HELLO_AUTH_KEY_BYTES).ok_or(AuthRefusal::Signature)?.try_into().expect("filtered to 32 bytes");
    let signature: [u8; HELLO_AUTH_SIG_BYTES] = decode_raw(&auth.signature, HELLO_AUTH_SIG_BYTES).ok_or(AuthRefusal::Signature)?.try_into().expect("filtered to 64 bytes");
    let nonce: [u8; HELLO_AUTH_KEY_BYTES] = decode_raw(&auth.nonce, HELLO_AUTH_KEY_BYTES).ok_or(AuthRefusal::Signature)?.try_into().expect("filtered to 32 bytes");
    let key = VerifyingKey::from_bytes(&key).map_err(|_| AuthRefusal::Signature)?;
    // A hello that carries `session` signed the six-member statement; the token is
    // bound to the key that presents it.
    let statement = hello_auth_statement_with_session(&hello.room, &hello.device_id, hello.role, &auth.nonce, auth.session.as_deref(), auth.ts);
    key.verify_strict(statement.as_bytes(), &Signature::from_bytes(&signature)).map_err(|_| AuthRefusal::Signature)?;
    Ok(Credential { key_id: auth.key_id.clone(), key: key.to_bytes(), nonce, ts: auth.ts, session: auth.session.clone() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use drc_protocol::{HELLO_AUTH_MAX_SKEW_MS, Role};
    use ed25519_dalek::{Signer, SigningKey};

    /// RFC 8032 section 7.1, test vector 1: the seed, the public key and the signature the
    /// gate's client core and the TypeScript side reproduce with their own libraries.
    const SEED: [u8; 32] = [0x9d, 0x61, 0xb1, 0x9d, 0xef, 0xfd, 0x5a, 0x60, 0xba, 0x84, 0x4a, 0xf4, 0x92, 0xec, 0x2c, 0xc4, 0x44, 0x49, 0xc5, 0x69, 0x7b, 0x32, 0x69, 0x19, 0x70, 0x3b, 0xac, 0x03, 0x1c, 0xae, 0x7f, 0x60];
    const NONCE: [u8; 32] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31];
    const TS: u64 = 1_700_000_000_000;
    const EXPECTED_PUB: &str = "11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo";
    const EXPECTED_SIG: &str = "no63v-4eML7DqJqTgvDJYDh9ME60rOh1sUGIaPgddeIUmPyFCuJ0r3YO8ncKuvQatRKtR92f_L8q9jKyDrc_BQ";

    fn b64(bytes: &[u8]) -> String {
        URL_SAFE_NO_PAD.encode(bytes)
    }

    /// The vector hello: the literal public key and signature of the fixed statement.
    fn vector_hello() -> Hello {
        let auth = HelloAuth {
            key_id: "identity-1".into(),
            public_key: EXPECTED_PUB.into(),
            signature: EXPECTED_SIG.into(),
            ts: TS,
            nonce: b64(&NONCE),
            session: None,
        };
        Hello { role: Role::Host, device_id: "dsh-a".into(), name: "dsh-a".into(), room: "Home".into(), auth: Some(auth), caps: Vec::new() }
    }

    #[test]
    fn the_fixed_vector_verifies_under_ed25519_dalek() {
        let hello = vector_hello();
        let credential = verify(&hello, hello.auth.as_ref().unwrap(), TS).unwrap();
        assert_eq!(credential.key, SigningKey::from_bytes(&SEED).verifying_key().to_bytes());
        assert_eq!(credential.nonce, NONCE);
        assert_eq!(credential.key_id, "identity-1");
        // The literal vector equals what ed25519-dalek produces for the canonical statement.
        let statement = hello_auth_statement_with_session("Home", "dsh-a", Role::Host, &b64(&NONCE), None, TS);
        assert_eq!(b64(&SigningKey::from_bytes(&SEED).sign(statement.as_bytes()).to_bytes()), EXPECTED_SIG);
        assert_eq!(b64(&SigningKey::from_bytes(&SEED).verifying_key().to_bytes()), EXPECTED_PUB);
    }

    /// The second fixed vector, produced with node:crypto over the six-member statement
    /// (`session` = 32 zero bytes, base64url) under the same RFC 8032 key.
    const VECTOR_SESSION: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    const VECTOR_SESSION_SIG: &str = "nZRDSHaCqPwzxfIzirHuiMk7NTBEavnafzt1E67aLMrXXF3zoOkv74XmSzgzJvx1D5jiRnXEe86RMn4B8WUTBg";

    #[test]
    fn a_six_member_statement_verifies_and_the_five_member_one_still_does() {
        let hello = vector_hello();
        // The five-member vector verifies as before (a client without a session token is not locked out).
        assert!(verify(&hello, hello.auth.as_ref().unwrap(), TS).is_ok());
        // A stolen token cannot be added to a captured five-member hello: the statement changes.
        let mut added = hello.auth.clone().unwrap();
        added.session = Some(VECTOR_SESSION.into());
        assert_eq!(verify(&hello, &added, TS), Err(AuthRefusal::Signature), "the five-member signature does not cover a session member");
        // The six-member vector verifies and carries the token; ed25519-dalek reproduces it.
        let six = HelloAuth { session: Some(VECTOR_SESSION.into()), signature: VECTOR_SESSION_SIG.into(), ..hello.auth.clone().unwrap() };
        let credential = verify(&hello, &six, TS).unwrap();
        assert_eq!(credential.session.as_deref(), Some(VECTOR_SESSION));
        assert_eq!(credential.key, SigningKey::from_bytes(&SEED).verifying_key().to_bytes());
        let statement = hello_auth_statement_with_session("Home", "dsh-a", Role::Host, &b64(&NONCE), Some(VECTOR_SESSION), TS);
        assert_eq!(b64(&SigningKey::from_bytes(&SEED).sign(statement.as_bytes()).to_bytes()), VECTOR_SESSION_SIG);
        // Another token under the same signature is refused: the token is bound to the statement.
        let other = HelloAuth { session: Some(b64(&[7u8; 32])), ..six.clone() };
        assert_eq!(verify(&hello, &other, TS), Err(AuthRefusal::Signature));
        // Dropping the member from a six-member hello does not verify either.
        let dropped = HelloAuth { session: None, ..six };
        assert_eq!(verify(&hello, &dropped, TS), Err(AuthRefusal::Signature));
    }

    #[test]
    fn a_signature_for_another_hello_is_refused() {
        let hello = vector_hello();
        let auth = hello.auth.clone().unwrap();
        let like = |device: &str, room: &str, role: Role| Hello { role, device_id: device.into(), name: String::new(), room: room.into(), auth: Some(auth.clone()), caps: Vec::new() };
        assert_eq!(verify(&like("dsh-b", "Home", Role::Host), &auth, TS), Err(AuthRefusal::Signature), "another device id");
        assert_eq!(verify(&like("dsh-a", "Office", Role::Host), &auth, TS), Err(AuthRefusal::Signature), "another room");
        assert_eq!(verify(&like("dsh-a", "Home", Role::Ctrl), &auth, TS), Err(AuthRefusal::Signature), "another role");
        // A changed nonce or ts is a different statement; a changed signature does not verify.
        for (what, changed) in [
            ("nonce", HelloAuth { nonce: b64(&[7u8; 32]), ..auth.clone() }),
            ("ts", HelloAuth { ts: TS + 1000, ..auth.clone() }),
            ("sig", HelloAuth { signature: b64(&[0u8; 64]), ..auth.clone() }),
        ] {
            assert_eq!(verify(&hello, &changed, TS), Err(AuthRefusal::Signature), "{what}");
        }
    }

    #[test]
    fn the_timestamp_window_is_five_minutes_and_read_in_both_directions() {
        let hello = vector_hello();
        let auth = hello.auth.as_ref().unwrap();
        assert!(verify(&hello, auth, TS + HELLO_AUTH_MAX_SKEW_MS).is_ok());
        assert!(verify(&hello, auth, TS - HELLO_AUTH_MAX_SKEW_MS).is_ok());
        assert_eq!(verify(&hello, auth, TS + HELLO_AUTH_MAX_SKEW_MS + 1), Err(AuthRefusal::Stale));
        assert_eq!(verify(&hello, auth, TS - HELLO_AUTH_MAX_SKEW_MS - 1), Err(AuthRefusal::Stale));
        assert_eq!(AuthRefusal::Stale.close_reason(), "hello auth timestamp outside the window");
        assert_eq!(AuthRefusal::Signature.close_reason(), "hello auth signature invalid");
    }

    #[test]
    fn a_malformed_key_or_signature_is_a_refusal_not_a_panic() {
        let hello = vector_hello();
        for (k, v) in [("pub", b64(&[0u8; 32])), ("sig", b64(&[0xff; 64])), ("nonce", b64(&[1u8; 16]))] {
            let mut auth = hello.auth.clone().unwrap();
            match k { "pub" => auth.public_key = v.clone(), "sig" => auth.signature = v.clone(), _ => auth.nonce = v.clone() }
            assert_eq!(verify(&hello, &auth, TS), Err(AuthRefusal::Signature), "{k} {v}");
        }
        // The all-zero public key decodes (to a small-order point) and only strict verification
        // refuses it; the all-0xff signature is not a canonical encoding. Neither ever verifies.
        assert!(ed25519_dalek::VerifyingKey::from_bytes(&[0u8; 32]).is_ok());
    }
}

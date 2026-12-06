//! The Hub as a WebAuthn relying party: the crate `webauthn-rs` 0.6.2
//! (the maintained facade over `webauthn-rs-core`, RustCrypto) wrapped with the two flows the web
//! uses - the registration of a passkey through an invitation and the sign-in with one - and the
//! in-memory challenge states the crate requires the server to keep.
//!
//! Credential model (owner decisions Q3 and Q7, design section 2a; the spike of the implement
//! record): discoverable credentials - the registration asks for a client-side-discoverable
//! credential (`residentKey: "required"`, platform authenticators with synced and device-bound
//! passkeys, roaming security keys) so that the sign-in needs no account name; user verification is
//! required (a passkey is self-contained MFA); the algorithms are the crate's secure set (ES256,
//! ES384, RS256 and EdDSA where the authenticator supports it); no attestation is requested.
//! The relying party id is the host of the Hub's public origin: browsers refuse an IP literal
//! ("This is an invalid domain."), so passkeys need a host name such as http://localhost:50591.
//!
//! States: every challenge the Hub issues is kept in memory for `PENDING_TTL_MS`, at most
//! `PENDING_CAP` of them, and is dropped when it is finished. A registration or an assertion
//! whose challenge is unknown or expired is refused; the crate refuses a replayed assertion
//! (a signature counter that did not grow), a wrong origin, a wrong RP id or a missing user
//! verification. Nothing here logs a credential or a challenge.
//!
//! The proof of a signed-in session (the owner's rule of 2026-12-03 20:35) is a third flow: the
//! account is known, so its own passkeys are the allow-list whatever the sign-in's policy, and
//! the challenge is bound to the session hash that asked - only that session's assertion
//! finishes it, once, within [`PENDING_TTL_MS`].

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use webauthn_rs::prelude::*;
use webauthn_rs_core::proto::ResidentKeyRequirement;

use crate::hub::Clock;

/// The relying party's display name (the authenticator shows it).
pub const RP_NAME: &str = "DSH Remote Computer Hub";
/// How long a challenge may be answered.
pub const PENDING_TTL_MS: u64 = 5 * 60_000;
/// Challenges kept at once (older ones are dropped first).
pub const PENDING_CAP: usize = 1024;

/// What the flows ask of the authenticator. Production asks for a client-side-discoverable
/// credential and signs in without an account name; the crate's soft authenticator (unit tests)
/// keeps no resident credential and asserts from an allow list, so the tests relax both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PasskeyPolicy {
    pub resident_key_required: bool,
    pub discoverable_login: bool,
}

impl PasskeyPolicy {
    pub const PRODUCTION: PasskeyPolicy = PasskeyPolicy { resident_key_required: true, discoverable_login: true };
    pub const SOFT_AUTHENTICATOR_TESTS: PasskeyPolicy = PasskeyPolicy { resident_key_required: false, discoverable_login: false };
}

/// The state of one challenge in flight.
#[derive(Debug, Clone)]
pub enum Pending {
    Registration(PasskeyRegistration),
    /// Discoverable sign-in: the authenticator names the user.
    Discoverable(DiscoverableAuthentication),
    /// Allow-list sign-in: the account's passkeys are offered.
    AllowList(PasskeyAuthentication),
    /// The proof of a signed-in session: its account's passkeys are offered, and the challenge
    /// is bound to the session (see [`RelyingParty::start_proof`]).
    Proof(PasskeyAuthentication),
}

/// Every refusal of the relying party.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RpError {
    /// The Hub's public origin cannot be a relying party (an IP literal, a bad URL).
    Configuration(String),
    /// The browser's credential did not verify: wrong origin, RP id, challenge, user verification,
    /// a replayed counter or a malformed response (the crate's reason, without secrets).
    Verification(String),
    /// The challenge is unknown (never issued, expired or already used).
    ChallengeUnknown,
}

impl RpError {
    pub fn code(&self) -> &'static str {
        match self {
            RpError::Configuration(_) => "passkeys_unavailable",
            RpError::Verification(_) => "passkey_refused",
            RpError::ChallengeUnknown => "challenge_unknown",
        }
    }

    pub fn message(&self) -> String {
        match self {
            RpError::Configuration(m) => format!("Passkeys are not available on this Hub: {m}"),
            RpError::Verification(_) => "The passkey did not verify (wrong origin, a replayed assertion or the authenticator did not verify you)".into(),
            RpError::ChallengeUnknown => "The challenge is unknown or expired; start again".into(),
        }
    }
}

/// The relying party: the crate, the policy and the challenges in flight.
pub struct RelyingParty {
    webauthn: Webauthn,
    rp_id: String,
    policy: PasskeyPolicy,
    pending: Mutex<HashMap<String, (Pending, u64)>>,
    /// The session hash each proof challenge is bound to, and when it expires.
    proofs: Mutex<HashMap<String, ([u8; 32], u64)>>,
    now: Clock,
}

impl RelyingParty {
    /// Build the relying party for the Hub's public origin. `Err` names the configuration problem
    /// (the crate refuses an origin whose host is not a domain name; browsers refuse it too).
    pub fn new(origin: &str, policy: PasskeyPolicy, now: Clock) -> Result<Self, RpError> {
        let url = Url::parse(origin).map_err(|e| RpError::Configuration(format!("{origin:?} is not a URL: {e}")))?;
        let rp_id = url.domain().ok_or_else(|| RpError::Configuration(format!("the host of {origin} is not a domain name; browsers refuse an IP literal as the relying party id (use a host name such as http://localhost:{{port}})")))?.to_owned();
        let webauthn = WebauthnBuilder::new(&rp_id, &url)
            .and_then(|builder| builder.rp_name(RP_NAME).build())
            .map_err(|e| RpError::Configuration(format!("rp_id {rp_id:?} for {origin}: {e}")))?;
        Ok(RelyingParty { webauthn, rp_id, policy, pending: Mutex::new(HashMap::new()), proofs: Mutex::new(HashMap::new()), now })
    }

    /// The relying party id the browser must be on (the host of the public origin).
    pub fn rp_id(&self) -> &str {
        &self.rp_id
    }

    pub fn policy(&self) -> PasskeyPolicy {
        self.policy
    }

    fn now_ms(&self) -> u64 {
        (self.now)()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, (Pending, u64)>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keep the state of a challenge, dropping what expired and the oldest beyond the cap.
    fn keep(&self, challenge: &str, state: Pending) -> Result<(), RpError> {
        let now = self.now_ms();
        let mut pending = self.lock();
        pending.retain(|_, (_, expires)| *expires > now);
        if pending.len() >= PENDING_CAP {
            if let Some(oldest) = pending.iter().min_by_key(|(_, (_, expires))| *expires).map(|(key, _)| key.clone()) {
                pending.remove(&oldest);
            }
        }
        pending.insert(challenge.to_owned(), (state, now + PENDING_TTL_MS));
        Ok(())
    }

    /// Take the state of a challenge (used once).
    fn take(&self, challenge: &str) -> Result<Pending, RpError> {
        let now = self.now_ms();
        let mut pending = self.lock();
        match pending.remove(challenge) {
            Some((state, expires)) if expires > now => Ok(state),
            Some(_) => Err(RpError::ChallengeUnknown),
            None => Err(RpError::ChallengeUnknown),
        }
    }

    /// Options for registering a passkey of the account (`user_id` is the account's WebAuthn user
    /// handle); the credential ids already registered are excluded.
    pub fn start_registration(&self, user_id: Uuid, account: &str, exclude: Vec<CredentialID>) -> Result<CreationChallengeResponse, RpError> {
        let (mut options, state) = self.webauthn.start_passkey_registration(user_id, account, account, (!exclude.is_empty()).then_some(exclude)).map_err(|e| RpError::Verification(format!("registration options: {e}")))?;
        // A client-side-discoverable credential: the facade's registration leaves the resident key
        // to the authenticator, and a roaming key without one could then never sign in without an
        // account name, so the Hub asks for it explicitly.
        if self.policy.resident_key_required
            && let Some(selection) = options.public_key.authenticator_selection.as_mut()
        {
            selection.resident_key = Some(ResidentKeyRequirement::Required);
            selection.require_resident_key = true;
        }
        self.keep(&challenge_key(&options.public_key.challenge), Pending::Registration(state))?;
        Ok(options)
    }

    /// Verify a registration the browser completed; the credential as the crate parsed it.
    pub fn finish_registration(&self, request: &RegisterPublicKeyCredential) -> Result<Passkey, RpError> {
        let challenge = challenge_of(&request.response.client_data_json).ok_or(RpError::ChallengeUnknown)?;
        match self.take(&challenge)? {
            Pending::Registration(state) => self.webauthn.finish_passkey_registration(request, &state).map_err(|e| RpError::Verification(format!("registration: {e}"))),
            _ => Err(RpError::ChallengeUnknown),
        }
    }

    /// Options for signing in: no account name (discoverable) or the account's passkeys.
    pub fn start_authentication(&self, allow: &[PasskeyRowCredential]) -> Result<RequestChallengeResponse, RpError> {
        if self.policy.discoverable_login {
            let (options, state) = self.webauthn.start_discoverable_authentication().map_err(|e| RpError::Verification(format!("authentication options: {e}")))?;
            self.keep(&challenge_key(&options.public_key.challenge), Pending::Discoverable(state))?;
            Ok(options)
        } else {
            let passkeys: Vec<Passkey> = allow.iter().map(|row| row.passkey().clone()).collect();
            let (options, state) = self.webauthn.start_passkey_authentication(&passkeys).map_err(|e| RpError::Verification(format!("authentication options: {e}")))?;
            self.keep(&challenge_key(&options.public_key.challenge), Pending::AllowList(state))?;
            Ok(options)
        }
    }

    /// Verify an assertion against the stored credential of the one the browser named; the
    /// result carries the counter and the backup flags to store.
    pub fn finish_authentication(&self, request: &PublicKeyCredential, stored: &PasskeyRowCredential) -> Result<AuthenticationResult, RpError> {
        let challenge = challenge_of(&request.response.client_data_json).ok_or(RpError::ChallengeUnknown)?;
        match self.take(&challenge)? {
            // The crate checks the assertion against the stored credential the browser's id named.
            Pending::Discoverable(state) => self.webauthn.finish_discoverable_authentication_v2(request, state, stored.passkey()).map_err(|e| RpError::Verification(format!("assertion: {e}"))),
            Pending::AllowList(state) => self.webauthn.finish_passkey_authentication(request, &state).map_err(|e| RpError::Verification(format!("assertion: {e}"))),
            _ => Err(RpError::ChallengeUnknown),
        }
    }

    fn lock_proofs(&self) -> std::sync::MutexGuard<'_, HashMap<String, ([u8; 32], u64)>> {
        self.proofs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Options for proving the signed-in session `session_hash` with a passkey: `allow` is the
    /// account's own passkeys (the account is known, so no discoverable flow is needed), and the
    /// challenge is bound to that session for [`PENDING_TTL_MS`].
    pub fn start_proof(&self, allow: &[PasskeyRowCredential], session_hash: &[u8; 32]) -> Result<RequestChallengeResponse, RpError> {
        let passkeys: Vec<Passkey> = allow.iter().map(|row| row.passkey().clone()).collect();
        let (options, state) = self.webauthn.start_passkey_authentication(&passkeys).map_err(|e| RpError::Verification(format!("authentication options: {e}")))?;
        let key = challenge_key(&options.public_key.challenge);
        self.keep(&key, Pending::Proof(state))?;
        let now = self.now_ms();
        let mut proofs = self.lock_proofs();
        proofs.retain(|_, (_, expires)| *expires > now);
        while proofs.len() >= PENDING_CAP {
            let oldest = proofs.iter().min_by_key(|(_, (_, expires))| *expires).map(|(key, _)| key.clone());
            match oldest {
                Some(key) => {
                    proofs.remove(&key);
                }
                None => break,
            }
        }
        proofs.insert(key, (*session_hash, now + PENDING_TTL_MS));
        Ok(options)
    }

    /// Finish a proof of the session `session_hash`: the challenge's binding leaves first,
    /// whatever follows (a challenge is answered once; one bound to another session is not
    /// this one's, and a stray attempt leaves it to that session), then the crate verifies the
    /// assertion against the allow list the challenge
    /// offered (the browser's credential id names the one). The result carries the counter to
    /// record.
    pub fn finish_proof(&self, request: &PublicKeyCredential, session_hash: &[u8; 32]) -> Result<AuthenticationResult, RpError> {
        let challenge = challenge_of(&request.response.client_data_json).ok_or(RpError::ChallengeUnknown)?;
        let bound_to_this_session = matches!(self.lock_proofs().get(&challenge), Some((bound, _)) if bound == session_hash);
        // The binding leaves for the right session only: a stray attempt leaves the challenge
        // to the session it was issued to.
        if !bound_to_this_session {
            return Err(RpError::ChallengeUnknown);
        }
        self.lock_proofs().remove(&challenge);
        match self.take(&challenge)? {
            Pending::Proof(state) => self.webauthn.finish_passkey_authentication(request, &state).map_err(|e| RpError::Verification(format!("assertion: {e}"))),
            _ => Err(RpError::ChallengeUnknown),
        }
    }
}

/// The crate's `Passkey` of a stored passkey row (its JSON as registered, which the crate says
/// may be persisted), re-read on use.
#[derive(Debug, Clone)]
pub struct PasskeyRowCredential {
    passkey: Passkey,
}

impl PasskeyRowCredential {
    pub fn new(credential: serde_json::Value) -> Result<Self, RpError> {
        serde_json::from_value::<Passkey>(credential)
            .map(|passkey| PasskeyRowCredential { passkey })
            .map_err(|e| RpError::Verification(format!("stored credential: {e}")))
    }

    /// The crate's passkey (both sign-in flows take it).
    pub fn passkey(&self) -> &Passkey {
        &self.passkey
    }
}

/// The challenge of a client data JSON (base64url), the key of the pending states.
pub fn challenge_of(client_data_json: &[u8]) -> Option<String> {
    let client_data: serde_json::Value = serde_json::from_slice(client_data_json).ok()?;
    client_data.get("challenge")?.as_str().map(str::to_owned)
}

pub fn challenge_key(challenge: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(challenge)
}

/// A passkey as the browser's registration carried it (what the store keeps): the credential
/// (its JSON), the counter, the flags and the algorithm name.
pub struct Registration {
    pub credential: serde_json::Value,
    /// The COSE public key on its own (what the public_key column keeps).
    pub public_key: serde_json::Value,
    pub credential_id: Vec<u8>,
    pub counter: u32,
    pub user_verified: bool,
    pub backup_eligible: bool,
    pub backup_state: bool,
    pub transports: Vec<String>,
    pub algorithm: String,
}

/// Read the crate's passkey into what the store keeps.
pub fn registration_of(passkey: &Passkey) -> Result<Registration, RpError> {
    let value = serde_json::to_value(passkey).map_err(|e| RpError::Verification(format!("credential: {e}")))?;
    let field = |name: &str| value.get("cred").and_then(|cred| cred.get(name)).cloned();
    let algorithm = field("cred").and_then(|key| key.get("type_").cloned()).and_then(|t| t.as_str().map(str::to_owned)).unwrap_or_else(|| "unknown".to_owned());
    let transports = field("transports").and_then(|t| serde_json::from_value::<Vec<String>>(t).ok()).unwrap_or_default();
    let public_key = field("cred").unwrap_or(serde_json::Value::Null);
    Ok(Registration {
        public_key,
        credential_id: passkey.cred_id().clone(),
        counter: field("counter").and_then(|c| c.as_u64()).unwrap_or(0) as u32,
        user_verified: field("user_verified").and_then(|v| v.as_bool()).unwrap_or(false),
        backup_eligible: field("backup_eligible").and_then(|v| v.as_bool()).unwrap_or(false),
        backup_state: field("backup_state").and_then(|v| v.as_bool()).unwrap_or(false),
        transports,
        algorithm,
        // The whole passkey (the crate's own persisted shape), not a Hub projection of it.
        credential: value,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn the_relying_party_needs_a_domain_host() {
        let now: Clock = Arc::new(|| 0);
        assert!(RelyingParty::new("http://localhost:50591", PasskeyPolicy::PRODUCTION, now.clone()).is_ok());
        let refused = RelyingParty::new("http://127.0.0.1:50591", PasskeyPolicy::PRODUCTION, now.clone()).err().expect("an IP literal host is refused");
        assert!(matches!(refused, RpError::Configuration(_)), "{refused:?}");
        assert!(refused.message().contains("IP literal"), "{}", refused.message());
        assert!(RelyingParty::new("https://hub.example.com", PasskeyPolicy::PRODUCTION, now.clone()).is_ok());
        assert_eq!(RelyingParty::new("http://localhost:50591", PasskeyPolicy::PRODUCTION, now).unwrap().rp_id(), "localhost");
    }

    #[test]
    fn challenge_keys_and_client_data() {
        assert_eq!(challenge_key(&[0xff, 0xfe, 0xfd]), "__79");
        let client_data = br#"{"type":"webauthn.get","challenge":"__79","origin":"http://localhost:50591"}"#;
        assert_eq!(challenge_of(client_data).as_deref(), Some("__79"));
        assert_eq!(challenge_of(b"not json"), None);
        assert_eq!(challenge_of(br#"{"type":"webauthn.get"}"#), None);
        assert_eq!(RpError::ChallengeUnknown.code(), "challenge_unknown");
    }
}

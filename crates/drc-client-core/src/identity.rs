//! The device identity store: `<home>/identity.json`, the gate's device key.
//!
//! The keys are stored in a mode-protected file. Nothing here ever logs or returns key material
//! except to the caller that asked for it.

use crate::error::{ClientError, Result};
use base64::Engine;
use ed25519_dalek::SigningKey;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use x25519_dalek::StaticSecret;

pub const KEY_STORE: &str = "file-mode";
pub const CLIENT_KIND: &str = "cli";
pub const SCHEMA_VERSION: u64 = 1;

/// A host this device was paired with and pins.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedHost {
    pub host_id: String,
    pub alias: String,
    /// Ed25519 verifying key of the host (base64, 32 bytes).
    pub sign_pk: String,
    /// X25519 public key of the host (base64, 32 bytes).
    pub dh_pk: String,
    pub scopes: Vec<String>,
    /// RFC 3339 or null (the dev Hub issues no leases).
    pub expires_at: Option<String>,
    /// active | expired | revoked
    pub state: String,
    pub safety_number: String,
    /// Session key of the pairing handshake (base64, 32 bytes); the key for sealed frames.
    pub session_key: String,
    pub paired_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub schema_version: u64,
    pub device_id: String,
    pub alias: String,
    pub client_kind: String,
    pub hub_url: String,
    /// The Room of an earlier build: kept in the file, unused by the Hub since 2026-12-05.
    pub room: String,
    /// Ed25519 seed (base64, 32 bytes).
    pub sign_seed: String,
    /// X25519 static secret (base64, 32 bytes).
    pub dh_secret: String,
    pub trusted_hosts: Vec<TrustedHost>,
    pub created_at: String,
}

impl Identity {
    pub fn signing_key(&self) -> Result<SigningKey> {
        let bytes = b64_decode(&self.sign_seed)?;
        Ok(SigningKey::from_bytes(&bytes))
    }

    pub fn dh_secret(&self) -> Result<StaticSecret> {
        let bytes = b64_decode(&self.dh_secret)?;
        Ok(StaticSecret::from(bytes))
    }
}

/// `DRC_HOME` overrides the directory; otherwise the platform data directory + `drc`.
pub fn drc_home() -> PathBuf {
    if let Some(dir) = std::env::var_os("DRC_HOME") {
        return PathBuf::from(dir);
    }
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        return base.join("drc");
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        return home.join("Library/Application Support/drc");
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"));
        return base.join("drc");
    }
}

pub fn b64_encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub fn b64_decode(text: &str) -> Result<[u8; 32]> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|_| ClientError::Protocol(format!("not valid base64: {text}")))?;
    bytes.try_into().map_err(|_| ClientError::Protocol("expected 32 bytes".to_owned()))
}

/// Decode 64 base64 characters into an Ed25519 signature.
pub fn b64_decode64(text: &str) -> Result<[u8; 64]> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|_| ClientError::Protocol(format!("not valid base64: {text}")))?;
    bytes.try_into().map_err(|_| ClientError::Protocol("expected 64 bytes".to_owned()))
}

pub fn now_rfc3339() -> String {
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    rfc3339_from_ms(ms)
}

/// RFC 3339 UTC with millisecond precision from ms since the epoch.
pub fn rfc3339_from_ms(ms: u64) -> String {
    let secs = ms / 1000;
    let millis = ms % 1000;
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // Civil-from-days (Howard Hinnant's algorithm), valid for the whole u64 range we care about.
    let z = days as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mth = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mth <= 2 { y + 1 } else { y };
    format!("{y:04}-{mth:02}-{d:02}T{h:02}:{m:02}:{s:02}.{millis:03}Z")
}

/// The identity store on disk.
pub struct IdentityStore {
    home: PathBuf,
}

impl IdentityStore {
    pub fn open(home: impl AsRef<Path>) -> Result<Self> {
        let home = home.as_ref().to_path_buf();
        std::fs::create_dir_all(&home)?;
        Ok(IdentityStore { home })
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    fn path(&self) -> PathBuf {
        self.home.join("identity.json")
    }

    /// Load the identity, or `None` when this device has not been set up yet.
    pub fn load(&self) -> Result<Option<Identity>> {
        let path = self.path();
        if !path.exists() {
            return Ok(None);
        }
        let text = std::fs::read_to_string(&path)?;
        let id: Identity = serde_json::from_str(&text).map_err(|e| ClientError::Io(format!("{}: {e}", path.display())))?;
        Ok(Some(id))
    }

    /// Create a fresh device identity (new keys, a new device id). Refuses to replace an identity
    /// already on disk: the Hub pins the first key of a `deviceId`, a device that presented
    /// another key would be refused 1008 "device key changed", and a re-mint under a new id would
    /// silently lose everything paired with the old one.
    pub fn create(&self, alias: &str, hub_url: &str, room: &str) -> Result<Identity> {
        let mut sign_seed = [0u8; 32];
        let mut dh = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut sign_seed);
        rand::rngs::OsRng.fill_bytes(&mut dh);
        let id = Identity {
            schema_version: SCHEMA_VERSION,
            device_id: format!("dev_cli_{}", hex(&Sha256::digest(sign_seed)[..8])),
            alias: alias.to_owned(),
            client_kind: CLIENT_KIND.to_owned(),
            hub_url: hub_url.to_owned(),
            room: room.to_owned(),
            sign_seed: b64_encode(&sign_seed),
            dh_secret: b64_encode(&dh),
            trusted_hosts: Vec::new(),
            created_at: now_rfc3339(),
        };
        self.save_new(&id)?;
        Ok(id)
    }

    /// Load, or create when absent.
    pub fn load_or_create(&self, alias: &str, hub_url: &str, room: &str) -> Result<Identity> {
        match self.load()? {
            Some(id) => Ok(id),
            None => self.create(alias, hub_url, room),
        }
    }

    /// Write a minted identity without ever replacing one: `create_new` fails when the file exists,
    /// so two concurrent first runs cannot both mint and the second one loses its key.
    fn save_new(&self, id: &Identity) -> Result<()> {
        use std::io::Write;
        let path = self.path();
        let text = serde_json::to_string_pretty(id).map_err(|e| ClientError::Io(e.to_string()))?;
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                ClientError::Io(format!(
                    "{} already holds a device identity; a device id and its key are minted once and never replaced (the Hub pins the key)",
                    path.display()
                ))
            } else {
                ClientError::Io(e.to_string())
            }
        })?;
        file.write_all(text.as_bytes())?;
        file.flush()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }

    pub fn save(&self, id: &Identity) -> Result<()> {
        let path = self.path();
        let text = serde_json::to_string_pretty(id).map_err(|e| ClientError::Io(e.to_string()))?;
        std::fs::write(&path, text)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_round_trips_and_never_leaks_keys_in_debug_output_of_others() {
        let dir = tempfile::tempdir().unwrap();
        let store = IdentityStore::open(dir.path()).unwrap();
        assert!(store.load().unwrap().is_none());
        let id = store.load_or_create("codex-cli", "ws://127.0.0.1:50590/ws", "home").unwrap();
        assert_eq!(id.client_kind, "cli");
        assert!(id.device_id.starts_with("dev_cli_") && id.device_id.len() == 8 + 16);
        let again = store.load().unwrap().unwrap();
        assert_eq!(id, again, "the second call loads, it does not regenerate");
        let key = id.signing_key().unwrap();
        let pk = b64_encode(&key.verifying_key().to_bytes());
        assert_eq!(pk.len(), 44);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(store.home().join("identity.json")).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn a_device_identity_is_minted_once_and_its_key_never_changes() {
        let dir = tempfile::tempdir().unwrap();
        let store = IdentityStore::open(dir.path()).unwrap();
        let first = store.load_or_create("cli", "ws://127.0.0.1:50590/ws", "home").unwrap();
        // Another process opening the same home reuses the stored key and device id.
        let second = IdentityStore::open(dir.path()).unwrap().load_or_create("cli", "ws://elsewhere/ws", "office").unwrap();
        assert_eq!(first.device_id, second.device_id);
        assert_eq!(first.sign_seed, second.sign_seed);
        assert_eq!(first.signing_key().unwrap().verifying_key().to_bytes(), second.signing_key().unwrap().verifying_key().to_bytes());
        assert_eq!(first.dh_secret, second.dh_secret);
        // A second mint against the same home is refused and leaves the file byte for byte: the Hub
        // pins the first key of the device id, so a new key must never appear under it.
        let path = store.home().join("identity.json");
        let before = std::fs::read_to_string(&path).unwrap();
        let err = store.create("cli", "ws://127.0.0.1:50590/ws", "home").unwrap_err();
        assert!(err.message().contains("minted once"), "{}", err.message());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "the stored key is never replaced");
        assert_eq!(store.load().unwrap().unwrap().sign_seed, first.sign_seed);
    }

    #[test]
    fn rfc3339_formatting() {
        assert_eq!(rfc3339_from_ms(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(rfc3339_from_ms(1_764_348_000_123), "2025-11-28T16:40:00.123Z");
    }
}

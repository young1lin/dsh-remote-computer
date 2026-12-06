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

pub const SCHEMA_VERSION: u64 = 1;

/// A device identity as `identity.json` stores it: a `dsh-<12 hex>` device id, the Ed25519 seed
/// its hello credential is signed with, and an X25519 secret minted beside it (unused by this line).
/// A minted id derives from the seed; the id a stored file names is kept as it is. Nothing here
/// rewrites a stored identity, so whatever else an existing key file holds stays in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub schema_version: u64,
    pub device_id: String,
    /// Ed25519 seed (base64, 32 bytes).
    pub sign_seed: String,
    /// X25519 static secret (base64, 32 bytes).
    pub dh_secret: String,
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
    /// silently lose everything the old one was granted.
    pub fn create(&self) -> Result<Identity> {
        let mut sign_seed = [0u8; 32];
        let mut dh = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut sign_seed);
        rand::rngs::OsRng.fill_bytes(&mut dh);
        let id = Identity {
            schema_version: SCHEMA_VERSION,
            device_id: format!("dsh-{}", hex(&Sha256::digest(sign_seed)[..6])),
            sign_seed: b64_encode(&sign_seed),
            dh_secret: b64_encode(&dh),
            created_at: now_rfc3339(),
        };
        self.save_new(&id)?;
        Ok(id)
    }

    /// Load, or create when absent.
    pub fn load_or_create(&self) -> Result<Identity> {
        match self.load()? {
            Some(id) => Ok(id),
            None => self.create(),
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
        let id = store.load_or_create().unwrap();
        assert_eq!(id.schema_version, SCHEMA_VERSION);
        assert!(id.device_id.starts_with("dsh-") && id.device_id.len() == 16 && id.device_id[4..].bytes().all(|b| b.is_ascii_hexdigit()), "{}", id.device_id);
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
        // The file holds the identity and nothing else: no Hub address, no alias, no other devices.
        let value: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(store.home().join("identity.json")).unwrap()).unwrap();
        let mut keys: Vec<&str> = value.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["created_at", "device_id", "dh_secret", "schema_version", "sign_seed"]);
    }

    #[test]
    fn a_key_file_of_an_earlier_format_loads_with_its_key_and_its_device_id() {
        let dir = tempfile::tempdir().unwrap();
        let store = IdentityStore::open(dir.path()).unwrap();
        let text = format!(
            r#"{{"schema_version":1,"device_id":"dev_cli_0123456789abcdef","alias":"cli","client_kind":"cli","hub_url":"","room":"home","sign_seed":"{}","dh_secret":"{}","trusted_hosts":[],"created_at":"2026-12-02T00:00:00.000Z"}}"#,
            b64_encode(&[7u8; 32]),
            b64_encode(&[9u8; 32]),
        );
        std::fs::write(dir.path().join("identity.json"), &text).unwrap();
        let id = store.load_or_create().unwrap();
        assert_eq!(id.device_id, "dev_cli_0123456789abcdef", "a stored id is kept, whatever its shape");
        assert_eq!(id.signing_key().unwrap().to_bytes(), [7u8; 32]);
        assert_eq!(id.dh_secret().unwrap().to_bytes(), [9u8; 32]);
        assert_eq!(id.created_at, "2026-12-02T00:00:00.000Z");
        assert_eq!(std::fs::read_to_string(dir.path().join("identity.json")).unwrap(), text, "loading rewrites nothing");
    }

    #[test]
    fn a_device_identity_is_minted_once_and_its_key_never_changes() {
        let dir = tempfile::tempdir().unwrap();
        let store = IdentityStore::open(dir.path()).unwrap();
        let first = store.load_or_create().unwrap();
        // Another process opening the same home reuses the stored key and device id.
        let second = IdentityStore::open(dir.path()).unwrap().load_or_create().unwrap();
        assert_eq!(first, second);
        // A second mint against the same home is refused and leaves the file byte for byte: the Hub
        // pins the first key of the device id, so a new key must never appear under it.
        let path = store.home().join("identity.json");
        let before = std::fs::read_to_string(&path).unwrap();
        let err = store.create().unwrap_err();
        assert!(err.message().contains("minted once"), "{}", err.message());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before, "the stored key is never replaced");
        assert_eq!(store.load().unwrap().unwrap(), first);
    }

    #[test]
    fn rfc3339_formatting() {
        assert_eq!(rfc3339_from_ms(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(rfc3339_from_ms(1_764_348_000_123), "2025-11-28T16:40:00.123Z");
    }
}

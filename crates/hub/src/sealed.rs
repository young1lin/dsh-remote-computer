//! What the database must not hold in clear: an account's authenticator secret, sealed under a
//! key the Hub keeps outside the database (2026-12-06, the owner's decision: the secret of a
//! second factor is its account's alone, and an administrator resets it, never reads it).
//!
//! TOTP is a shared secret: the Hub must know it to verify a code, so it cannot be kept the way
//! a passkey is (a public key only). What the Hub can do is keep it out of the database, its
//! dumps and its backups: a database alone - a dump, a backup, a read-only copy - holds nothing
//! that verifies a code, and the Hub command line neither shows a secret nor creates one.
//!
//! - [`Sealer`] seals with AES-256-GCM (the `aes-gcm` crate) under a 256-bit key, with a fresh
//!   random 96-bit nonce at every sealing: far from the 2^32 sealed secrets per key that a
//!   random nonce allows.
//! - The key is the file [`KEY_FILE_VARIABLE`] names (`DRC_SECRETS_KEY_FILE`, the environment or
//!   `.env`): 32 bytes as base64. The Hub creates the file, readable by its user only, when it
//!   does not exist; without the variable the Hub does not start.
//! - [`Sealer::seal`] writes `v1.` followed by the base64url of the nonce and of the ciphertext
//!   with its tag; the account's id is the additional data, so a sealed value serves only in its
//!   own row. The column `accounts.totp_secret` holds that form and nothing else.
//! - [`seal_clear_totp`] seals what a Hub before this day left in clear, once at start.
//!
//! Losing the key costs every account its authenticator: the Hub cannot open the secrets any
//! more and refuses those sign-ins and logins (nothing falls back to clear); an administrator
//! resets the factor (`account totp <name> --clear`) and each account sets a new one up.

use std::fmt;
use std::path::Path;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use rand::RngCore;
use sqlx::PgPool;

use crate::log_info;

/// The environment variable (or `.env` entry) that names the key file.
pub const KEY_FILE_VARIABLE: &str = "DRC_SECRETS_KEY_FILE";
/// The size of the key, in bytes.
pub const KEY_BYTES: usize = 32;

const PREFIX: &str = "v1.";
const NONCE_BYTES: usize = 12;
/// Binds a sealed secret to its column: the start of the additional data of every sealing.
const CONTEXT: &[u8] = b"dsh-remote-hub accounts.totp_secret";

/// The key the Hub seals under. Cloning copies the key; the Hub hands one clone to the account
/// store and keeps none.
#[derive(Clone)]
pub struct Sealer {
    cipher: Aes256Gcm,
}

/// Why the Hub could not get its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyError {
    /// The variable is not set (the environment, nor `.env`).
    Unset,
    Io(String),
    /// The file is not a 256-bit key written as base64.
    Shape(String),
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyError::Unset => write!(f, "{KEY_FILE_VARIABLE} is not set (environment or .env in the working directory): the Hub seals each authenticator secret under this key. Name a file: the Hub creates it with 32 random bytes, readable by its user only, when it does not exist"),
            KeyError::Io(message) => write!(f, "the secrets key file: {message}"),
            KeyError::Shape(message) => write!(f, "the secrets key file {message}"),
        }
    }
}

/// Why a stored secret does not open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenError {
    /// The stored value is not in the sealed form (a row of a Hub before 2026-12-06).
    NotSealed,
    /// Not of the sealed form, sealed with another key, moved to another row, or changed since:
    /// one answer, so nothing about the key can be learnt from it.
    Sealed,
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpenError::NotSealed => f.write_str("is not sealed"),
            OpenError::Sealed => f.write_str("cannot be opened with this Hub's key"),
        }
    }
}

impl Sealer {
    pub fn new(key: &[u8; KEY_BYTES]) -> Self {
        Sealer { cipher: Aes256Gcm::new_from_slice(key).expect("a 32-byte key is a 256-bit one") }
    }

    /// The additional data of an account's secret: the column and the account's id.
    fn additional_data(account_id: i64) -> [u8; CONTEXT.len() + 8] {
        let mut data = [0u8; CONTEXT.len() + 8];
        data[..CONTEXT.len()].copy_from_slice(CONTEXT);
        data[CONTEXT.len()..].copy_from_slice(&account_id.to_be_bytes());
        data
    }

    /// Seal a secret for the account's row.
    pub fn seal(&self, account_id: i64, secret: &str) -> String {
        let mut nonce = [0u8; NONCE_BYTES];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let nonce = <&Nonce<_>>::try_from(nonce.as_slice()).expect("12 bytes are a nonce");
        let sealed = self.cipher.encrypt(nonce, Payload { msg: secret.as_bytes(), aad: &Self::additional_data(account_id) }).expect("AES-GCM encryption does not fail on a short secret");
        let mut wire = Vec::with_capacity(NONCE_BYTES + sealed.len());
        wire.extend_from_slice(&nonce);
        wire.extend_from_slice(&sealed);
        format!("{PREFIX}{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(wire))
    }

    /// Open the secret stored for the account's row.
    pub fn open(&self, account_id: i64, sealed: &str) -> Result<String, OpenError> {
        let Some(body) = sealed.strip_prefix(PREFIX) else { return Err(OpenError::NotSealed) };
        let Ok(mut wire) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(body) else { return Err(OpenError::Sealed) };
        if wire.len() <= NONCE_BYTES + 16 {
            return Err(OpenError::Sealed);
        }
        let ciphertext = wire.split_off(NONCE_BYTES);
        let nonce = <&Nonce<_>>::try_from(wire.as_slice()).map_err(|_| OpenError::Sealed)?;
        let plain = self.cipher.decrypt(nonce, Payload { msg: &ciphertext, aad: &Self::additional_data(account_id) }).map_err(|_| OpenError::Sealed)?;
        String::from_utf8(plain).map_err(|_| OpenError::Sealed)
    }
}

/// The key of the file `DRC_SECRETS_KEY_FILE` names ([`open_or_create`]).
pub fn load() -> Result<Sealer, KeyError> {
    let path = crate::dotenv::lookup(KEY_FILE_VARIABLE).map_err(|e| KeyError::Io(e.to_string()))?.ok_or(KeyError::Unset)?;
    open_or_create(Path::new(&path))
}

/// The key a file holds, or the file created with a fresh key when it does not exist. A file
/// that exists is never rewritten: a key that changed would leave every sealed secret closed.
pub fn open_or_create(path: &Path) -> Result<Sealer, KeyError> {
    match std::fs::read(path) {
        Ok(bytes) => Sealer::from_file(&bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Sealer::create(path),
        Err(error) => Err(KeyError::Io(format!("{}: {error}", path.display()))),
    }
}

impl Sealer {
    /// Read the key: base64, standard or URL-safe alphabet, padded or not, one line or more.
    fn from_file(bytes: &[u8]) -> Result<Sealer, KeyError> {
        // What a key file must hold, for every way it can be wrong.
        fn shape() -> KeyError {
            KeyError::Shape("must hold a 256-bit key as base64 (32 bytes, 44 characters)".to_owned())
        }
        let text = std::str::from_utf8(bytes).map_err(|_| shape())?.trim();
        let compact: String = text.chars().filter(|c| !c.is_whitespace() && *c != '=').collect();
        let standard: String = compact.chars().map(|c| match c { '-' => '+', '_' => '/', other => other }).collect();
        let key = base64::engine::general_purpose::STANDARD_NO_PAD.decode(standard.as_bytes()).map_err(|_| shape())?;
        let key: [u8; KEY_BYTES] = key.try_into().map_err(|_| shape())?;
        Ok(Sealer::new(&key))
    }

    /// Create the file with a fresh key, readable by its owner only.
    fn create(path: &Path) -> Result<Sealer, KeyError> {
        let io = |error: std::io::Error| KeyError::Io(format!("{}: {error}", path.display()));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(io)?;
        }
        let mut key = [0u8; KEY_BYTES];
        rand::rngs::OsRng.fill_bytes(&mut key);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(path).map_err(io)?;
        let text = format!("{}\n", base64::engine::general_purpose::STANDARD.encode(key));
        std::io::Write::write_all(&mut file, text.as_bytes()).map_err(io)?;
        file.sync_all().map_err(io)?;
        log_info!("secrets key created path={}", path.display());
        Ok(Sealer::new(&key))
    }
}

/// Seal the authenticator secrets the column still holds in clear (the rows of a Hub before
/// 2026-12-06): one compare-and-swap per row, so a secret changed meanwhile is left alone.
/// `only` narrows it to one account (a test, on a database other tests share); `None` is every
/// account, the Hub's start. Answers how many rows were sealed. The values never reach a log.
pub async fn seal_clear_totp(pool: &PgPool, sealer: &Sealer, only: Option<i64>) -> Result<u64, sqlx::Error> {
    let clear: Vec<(i64, String)> = sqlx::query_as("SELECT id, totp_secret FROM accounts WHERE totp_secret IS NOT NULL AND totp_secret NOT LIKE 'v1.%' AND ($1::bigint IS NULL OR id = $1)").bind(only).fetch_all(pool).await?;
    let mut sealed_rows = 0u64;
    for (id, secret) in clear {
        let sealed = sealer.seal(id, &secret);
        sealed_rows += sqlx::query("UPDATE accounts SET totp_secret = $2 WHERE id = $1 AND totp_secret = $3").bind(id).bind(&sealed).bind(&secret).execute(pool).await?.rows_affected();
    }
    Ok(sealed_rows)
}

/// What the start finds in `accounts.totp_secret`: how many rows hold a sealed secret, and how
/// many of those this key does not open (a key file replaced, a row restored from another Hub's
/// backup). The Hub logs both and warns of the second: those accounts cannot sign in with a code
/// until an administrator resets the factor, and no code of theirs is ever checked against clear.
/// `only` narrows the count to one account, for a test on a database other tests share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Survey {
    /// The rows that hold a sealed secret.
    pub sealed: u64,
    /// The sealed rows this key does not open.
    pub unopenable: u64,
}

/// Count the sealed authenticator secrets, and those of them this key does not open (the Hub's
/// start, after `seal_clear_totp`). A value never reaches a log: the answers are two numbers.
pub async fn survey(pool: &PgPool, sealer: &Sealer, only: Option<i64>) -> Result<Survey, sqlx::Error> {
    let rows: Vec<(i64, String)> = sqlx::query_as("SELECT id, totp_secret FROM accounts WHERE totp_secret IS NOT NULL AND ($1::bigint IS NULL OR id = $1)").bind(only).fetch_all(pool).await?;
    let sealed = rows.iter().filter(|(_, stored)| stored.starts_with(PREFIX)).count() as u64;
    let unopenable = rows.iter().filter(|(id, stored)| sealer.open(*id, stored).is_err()).count() as u64;
    Ok(Survey { sealed, unopenable })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("dsh-remote-hub-sealed-{}-{name}.key", std::process::id()))
    }

    #[test]
    fn a_sealed_secret_opens_for_its_account_and_nobody_else() {
        let sealer = Sealer::new(&[7; KEY_BYTES]);
        let other = Sealer::new(&[9; KEY_BYTES]);
        let secret = "JBSWY3DPEHPK3PXP";
        let sealed = sealer.seal(4, secret);
        assert!(sealed.starts_with("v1."), "{sealed}");
        assert!(!sealed.contains(secret), "the secret is not in the column");
        assert_eq!(sealer.open(4, &sealed).as_deref(), Ok(secret));
        assert_eq!(sealer.open(5, &sealed), Err(OpenError::Sealed), "another account's row");
        assert_eq!(other.open(4, &sealed), Err(OpenError::Sealed), "another key");
        assert_eq!(sealer.open(4, secret), Err(OpenError::NotSealed), "a clear secret");
        assert_eq!(sealer.open(4, "v1.!"), Err(OpenError::Sealed));
        assert_eq!(sealer.open(4, &format!("v1.{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([0u8; 40]))), Err(OpenError::Sealed));
        let mut tampered: String = sealed.chars().take(sealed.len() - 2).collect();
        tampered.push_str(if sealed.ends_with("AA") { "BB" } else { "AA" });
        assert_eq!(sealer.open(4, &tampered), Err(OpenError::Sealed), "changed since it was sealed");
    }

    #[test]
    fn every_sealing_is_its_own() {
        let sealer = Sealer::new(&[7; KEY_BYTES]);
        let first = sealer.seal(1, "ABC234");
        let second = sealer.seal(1, "ABC234");
        assert_ne!(first, second, "a fresh nonce every time");
        assert_eq!(sealer.open(1, &second).as_deref(), Ok("ABC234"));
    }

    #[test]
    fn the_key_file_is_created_once_and_read_back() {
        let path = temp_file("create");
        let _ = std::fs::remove_file(&path);
        let created = open_or_create(&path).expect("the file is created");
        let text = std::fs::read_to_string(&path).expect("written");
        assert_eq!(text.trim().len(), 44, "32 bytes as base64: {text:?}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).expect("the file").permissions().mode() & 0o777, 0o600, "readable by its owner only");
        }
        let read = open_or_create(&path).expect("the file is read");
        assert_eq!(read.open(3, &created.seal(3, "ABC234")).as_deref(), Ok("ABC234"), "the same key");
        assert_eq!(std::fs::read_to_string(&path).expect("untouched"), text, "an existing file is never rewritten");
        std::fs::remove_file(&path).expect("removed");
    }

    #[test]
    fn a_key_file_of_the_wrong_shape_is_refused() {
        for (name, content) in [("short", "AAAA
"), ("not-base64", "not base64 at all, is it?@@@@@@@@@@@@@@@@@@@@@@@@@@@@
"), ("binary", "")] {
            let path = temp_file(name);
            let bytes: Vec<u8> = if content.is_empty() { vec![0xff; 8] } else { content.as_bytes().to_vec() };
            std::fs::write(&path, bytes).expect("written");
            assert!(matches!(open_or_create(&path), Err(KeyError::Shape(_))), "{name}");
            std::fs::remove_file(&path).expect("removed");
        }
        assert!(matches!(open_or_create(Path::new("/nonexistent-directory-of-the-hub/key")), Err(KeyError::Io(_))), "a parent that cannot be created");
        let set = std::env::var_os(KEY_FILE_VARIABLE).is_some() || crate::dotenv::lookup(KEY_FILE_VARIABLE).ok().flatten().is_some();
        assert_eq!(matches!(load(), Err(KeyError::Unset)), !set, "without the variable there is no key");
    }
}

//! The device allowlist: the SSH-like list of the device keys that may join the Hub without an
//! account, table `device_allowlist` (`migrations/0001_init.sql`).
//!
//! A machine's join writes its row ([`crate::machine_join::join`]), and so does the Hub binary
//! (`dsh-remote-hub device allow|revoke`, the operator's path, like `authorized_keys`). A live row
//! is unique per device id (the Hub has no Rooms since 2026-12-05); a hello is admitted as a
//! device when its credential verified under exactly the row's key (same id, same key); a
//! different key under an allowlisted id is refused as a changed key ([`resolve`]).

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use sqlx::{PgConnection, PgPool};

use crate::store::StoreError;

/// Longest device id and label the binary accepts.
pub const MAX_DEVICE_CHARS: usize = 256;
pub const MAX_LABEL_CHARS: usize = 128;

/// One row of `device_allowlist`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AllowlistRow {
    #[serde(rename = "deviceId")]
    pub device_id: String,
    /// Unpadded base64url of the Ed25519 public key, the form the operator writes.
    #[serde(rename = "publicKey")]
    pub public_key: String,
    pub label: String,
    pub added_at_ms: i64,
    pub added_by: Option<String>,
    pub revoked_at_ms: Option<i64>,
}

/// Unpadded base64url of a key, as the operator writes it and the rows list it.
pub fn encode_key(key: &[u8; 32]) -> String {
    URL_SAFE_NO_PAD.encode(key)
}

/// A key the operator wrote: unpadded base64url of exactly 32 bytes.
pub fn decode_key(text: &str) -> Option<[u8; 32]> {
    let bytes: Vec<u8> = URL_SAFE_NO_PAD.decode(text.trim()).ok().filter(|bytes| bytes.len() == 32)?;
    bytes.try_into().ok()
}

/// Whether the given values may go into the allowlist; `Err` says what is wrong.
pub fn check(device_id: &str, label: &str, key: &str) -> Result<[u8; 32], String> {
    if device_id.is_empty() || device_id.chars().count() > MAX_DEVICE_CHARS || device_id.chars().any(char::is_control) {
        return Err(format!("device id must be 1 to {MAX_DEVICE_CHARS} printable characters"));
    }
    if label.chars().count() > MAX_LABEL_CHARS || label.chars().any(char::is_control) {
        return Err(format!("label must be at most {MAX_LABEL_CHARS} printable characters"));
    }
    decode_key(key).ok_or_else(|| "key must be unpadded base64url of a 32-byte Ed25519 public key (43 characters)".to_owned())
}

const COLUMNS: &str = "device_id, public_key, label, \
     floor(extract(epoch FROM added_at) * 1000)::bigint, added_by, \
     floor(extract(epoch FROM revoked_at) * 1000)::bigint";

type RowQuery = (String, Vec<u8>, String, i64, Option<String>, Option<i64>);

fn row_of((device_id, key, label, added_at_ms, added_by, revoked_at_ms): RowQuery) -> AllowlistRow {
    let key: [u8; 32] = key.try_into().expect("device_allowlist.public_key is 32 bytes");
    AllowlistRow { device_id, public_key: encode_key(&key), label, added_at_ms, added_by, revoked_at_ms }
}

/// Allow a device: the live row of `device_id`, if any, is revoked and a new row is inserted, so
/// a second `device allow` of the same id replaces its key on record.
pub async fn allow(pool: &PgPool, device_id: &str, public_key: &[u8; 32], label: &str, added_by: Option<&str>) -> Result<AllowlistRow, StoreError> {
    let db = |e: sqlx::Error| StoreError::Database(e.to_string());
    let mut tx = pool.begin().await.map_err(db)?;
    let row = allow_in(&mut tx, device_id, public_key, label, added_by).await?;
    tx.commit().await.map_err(db)?;
    Ok(row)
}

/// [`allow`] inside the caller's transaction: a machine's join takes its ticket and registers
/// its key in one, so a store failure between the two spends nothing
/// ([`crate::machine_join::join`]).
pub async fn allow_in(conn: &mut PgConnection, device_id: &str, public_key: &[u8; 32], label: &str, added_by: Option<&str>) -> Result<AllowlistRow, StoreError> {
    let db = |e: sqlx::Error| StoreError::Database(e.to_string());
    sqlx::query("UPDATE device_allowlist SET revoked_at = now() WHERE device_id = $1 AND revoked_at IS NULL")
        .bind(device_id)
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    let row: RowQuery = sqlx::query_as(&format!("INSERT INTO device_allowlist (device_id, public_key, label, added_by) VALUES ($1, $2, $3, $4) RETURNING {COLUMNS}"))
        .bind(device_id)
        .bind(public_key.as_slice())
        .bind(label)
        .bind(added_by)
        .fetch_one(&mut *conn)
        .await
        .map_err(db)?;
    Ok(row_of(row))
}

/// The live row of a device.
pub async fn lookup(pool: &PgPool, device_id: &str) -> Result<Option<AllowlistRow>, StoreError> {
    let row: Option<RowQuery> = sqlx::query_as(&format!("SELECT {COLUMNS} FROM device_allowlist WHERE device_id = $1 AND revoked_at IS NULL"))
        .bind(device_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| StoreError::Database(e.to_string()))?;
    Ok(row.map(row_of))
}

/// What the live row of a device id says of a hello that proves `key`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    /// The row under exactly this key.
    Admit(AllowlistRow),
    /// The id is allowlisted under another key.
    KeyChanged,
    /// No live row of the id.
    Unknown,
}

/// The admission's reading of the allowlist: the live row of `device_id` admits a hello under its
/// own key; under another key the key changed.
pub async fn resolve(pool: &PgPool, device_id: &str, key: &[u8; 32]) -> Result<Resolved, StoreError> {
    Ok(pick(lookup(pool, device_id).await?, key))
}

/// [`resolve`]'s decision on the row [`lookup`] read.
fn pick(row: Option<AllowlistRow>, key: &[u8; 32]) -> Resolved {
    match row {
        None => Resolved::Unknown,
        Some(row) if decode_key(&row.public_key) == Some(*key) => Resolved::Admit(row),
        Some(_) => Resolved::KeyChanged,
    }
}

/// Every live row, newest first.
pub async fn list(pool: &PgPool) -> Result<Vec<AllowlistRow>, StoreError> {
    let rows: Vec<RowQuery> = sqlx::query_as(&format!("SELECT {COLUMNS} FROM device_allowlist WHERE revoked_at IS NULL ORDER BY added_at DESC, id DESC"))
        .fetch_all(pool)
        .await
        .map_err(|e| StoreError::Database(e.to_string()))?;
    Ok(rows.into_iter().map(row_of).collect())
}

/// Delete every row of a device, live or revoked: a machine that left, or whose join was
/// refused, is removed rather than revoked (owner decision of 2026-12-03 21:10). Returns how
/// many rows went.
pub async fn delete(pool: &PgPool, device_id: &str) -> Result<u64, StoreError> {
    sqlx::query("DELETE FROM device_allowlist WHERE device_id = $1")
        .bind(device_id)
        .execute(pool)
        .await
        .map(|done| done.rows_affected())
        .map_err(|e| StoreError::Database(e.to_string()))
}

/// Revoke the live row of a device; `false` when there was none.
pub async fn revoke(pool: &PgPool, device_id: &str) -> Result<bool, StoreError> {
    let done = sqlx::query("UPDATE device_allowlist SET revoked_at = now() WHERE device_id = $1 AND revoked_at IS NULL")
        .bind(device_id)
        .execute(pool)
        .await
        .map_err(|e| StoreError::Database(e.to_string()))?
        .rows_affected();
    Ok(done > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 32] = [0x11; 32];

    #[test]
    fn keys_round_trip_in_one_canonical_encoding() {
        let text = encode_key(&KEY);
        assert_eq!(text.len(), 43);
        assert_eq!(decode_key(&text), Some(KEY));
        assert_eq!(decode_key(&format!("{text}=")), None, "padded is refused");
        assert_eq!(decode_key("short"), None);
        assert_eq!(decode_key(&text[..42]), None, "42 characters is not 32 bytes");
    }

    #[test]
    fn shapes_are_checked_before_the_store_is_touched() {
        assert_eq!(check("lead-1", "the lead's laptop", &encode_key(&KEY)), Ok(KEY));
        assert!(check("", "", &encode_key(&KEY)).is_err());
        assert!(check(&"d".repeat(MAX_DEVICE_CHARS + 1), "", &encode_key(&KEY)).is_err());
        assert!(check("d", &"x".repeat(MAX_LABEL_CHARS + 1), &encode_key(&KEY)).is_err());
        assert!(check("d\n", "", &encode_key(&KEY)).is_err());
        assert!(check("d", "", "not a key").is_err());
    }

    fn row(key: &[u8; 32]) -> AllowlistRow {
        AllowlistRow { device_id: "dsh-a".into(), public_key: encode_key(key), label: String::new(), added_at_ms: 0, added_by: None, revoked_at_ms: None }
    }

    #[test]
    fn the_live_row_admits_its_own_key_only() {
        assert_eq!(pick(None, &KEY), Resolved::Unknown);
        assert_eq!(pick(Some(row(&KEY)), &KEY), Resolved::Admit(row(&KEY)));
        assert_eq!(pick(Some(row(&[0x22; 32])), &KEY), Resolved::KeyChanged);
    }
}
